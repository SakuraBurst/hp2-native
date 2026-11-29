use hp2_potter_actors::sound_command_storage::Store;
use hp2_potter_actors::sound_native_spu_irq::{Error, GLOBAL_CONTEXT, WholeOwner, callback_4d840};
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

const CONTEXT: u32 = 0x0001_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TestError(&'static str);
impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for TestError {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Read(u32, u32),
    Store(u32, u32, u32),
    DeviceRead(u32, u32),
    DeviceWrite(u32, u32, u16),
}

#[derive(Default)]
struct State {
    words: BTreeMap<u32, u32>,
    ops: Vec<Op>,
    fail_read: Option<u32>,
    fail_store: Option<u32>,
    mutate_read: Option<(u32, u32, u32)>,
}

#[derive(Clone, Default)]
struct Owner(Rc<RefCell<State>>);
impl Owner {
    fn new(accumulator: u32, period: u32) -> Self {
        let owner = Self::default();
        {
            let mut state = owner.0.borrow_mut();
            state.words.insert(GLOBAL_CONTEXT, CONTEXT);
            state.words.insert(CONTEXT + 0x44, accumulator);
            state.words.insert(CONTEXT + 0x48, 9);
            state.words.insert(CONTEXT + 0x4C, period);
            state.words.insert(CONTEXT + 0x50, 0x1000);
        }
        owner
    }

    fn word(&self, offset: u32) -> Option<u32> {
        self.0.borrow().words.get(&(CONTEXT + offset)).copied()
    }

    fn set_word(&self, offset: u32, value: u32) {
        self.0.borrow_mut().words.insert(CONTEXT + offset, value);
    }

    fn ops(&self) -> Vec<Op> {
        self.0.borrow().ops.clone()
    }
}

impl WholeOwner for Owner {
    type Error = TestError;

    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        assert_eq!(width, 4);
        let mut state = self.0.borrow_mut();
        state.ops.push(Op::Read(pc, address));
        if state.fail_read == Some(pc) {
            return Err(TestError("read"));
        }
        let value = state
            .words
            .get(&address)
            .copied()
            .ok_or(TestError("missing"))?;
        if let Some((at, changed, value)) = state.mutate_read
            && at == pc
        {
            state.words.insert(changed, value);
        }
        Ok(value)
    }

    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        assert_eq!(width, 4);
        let mut state = self.0.borrow_mut();
        if state.fail_store == Some(pc) {
            return Err(TestError("store"));
        }
        let before = state
            .words
            .get(&address)
            .copied()
            .unwrap_or(0)
            .to_le_bytes();
        state.words.insert(address, value);
        state.ops.push(Op::Store(pc, address, value));
        Ok(Store {
            pc,
            address,
            width,
            before: before.map(Some),
            after: value.to_le_bytes().map(Some),
        })
    }
}

struct Io {
    owner: Owner,
    control: u16,
    fail: Option<u32>,
    mutate_count: Option<u32>,
}
impl Io {
    fn new(owner: Owner) -> Self {
        Self {
            owner,
            control: 0,
            fail: None,
            mutate_count: None,
        }
    }
}
impl Device for Io {
    type Error = TestError;

    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.owner
            .0
            .borrow_mut()
            .ops
            .push(Op::DeviceRead(pc, offset));
        if self.fail == Some(pc) {
            Err(TestError("device read"))
        } else {
            Ok(self.control)
        }
    }

    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        self.owner
            .0
            .borrow_mut()
            .ops
            .push(Op::DeviceWrite(pc, offset, value));
        if self.fail == Some(pc) {
            return Err(TestError("device write"));
        }
        if offset == 0x1AA {
            self.control = value;
        }
        if pc == 0x6EA10
            && let Some(count) = self.mutate_count
        {
            self.owner.set_word(0x48, count);
        }
        Ok(())
    }

    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err(TestError("unexpected diagnostic"))
    }
}

fn sdk() -> SdkTransfer {
    let base = (hp2_potter_actors::sound_sdk_transfer::GLOBAL_BASE - 0xF800) as usize;
    let mut source = vec![0; base + hp2_potter_actors::sound_sdk_transfer::GLOBAL_BYTES];
    source[base + 0x10] = 3;
    SdkTransfer::from_us_gam(&source).unwrap()
}

fn run(owner: &mut Owner, io: &mut Io) -> Result<u32, Error<TestError, TestError>> {
    callback_4d840(owner, &sdk(), io, &mut |_| {})
}

#[test]
fn unsigned_wrap_equality_reset_and_no_reset_match_sltu() {
    let mut wrapped = Owner::new(0xFFFF_FF00, 0x200);
    let mut io = Io::new(wrapped.clone());
    assert_eq!(run(&mut wrapped, &mut io), Ok(0));
    assert_eq!(wrapped.word(0x44), Some(0x100));
    assert_eq!(wrapped.word(0x48), Some(10));
    assert!(
        !wrapped
            .ops()
            .contains(&Op::Store(0x4D86C, CONTEXT + 0x44, 0))
    );

    let mut equal = Owner::new(0, 0x200);
    let mut io = Io::new(equal.clone());
    assert_eq!(run(&mut equal, &mut io), Ok(0));
    assert_eq!(equal.word(0x44), Some(0));

    let mut below = Owner::new(0, 0x201);
    let mut io = Io::new(below.clone());
    assert_eq!(run(&mut below, &mut io), Ok(0));
    assert_eq!(below.word(0x44), Some(0x200));
}

#[test]
fn sdk_address_wraps_and_device_calls_follow_all_source_reads_and_stores() {
    let mut owner = Owner::new(0, 0x201);
    owner.set_word(0x50, 0xFFFF_FF00);
    let mut io = Io::new(owner.clone());
    assert_eq!(run(&mut owner, &mut io), Ok(0));
    assert!(io.ops_contains(&Op::DeviceWrite(0x6EA10, 0x1A4, 0x20)));
    let ops = owner.ops();
    let address = ops
        .iter()
        .position(|op| *op == Op::DeviceWrite(0x6EA10, 0x1A4, 0x20))
        .unwrap();
    let enable = ops
        .iter()
        .position(|op| *op == Op::DeviceRead(0x65FF0, 0x1AA))
        .unwrap();
    assert!(address < enable);
    assert_eq!(
        &ops[..6],
        &[
            Op::Read(0x4D848, GLOBAL_CONTEXT),
            Op::Read(0x4D850, CONTEXT + 0x44),
            Op::Read(0x4D854, CONTEXT + 0x4C),
            Op::Store(0x4D85C, CONTEXT + 0x44, 0x200),
            Op::Read(0x4D870, CONTEXT + 0x50),
            Op::Read(0x4D874, CONTEXT + 0x44),
        ]
    );
}

#[test]
fn counter_increment_wraps_and_only_completed_stores_are_observed() {
    let mut owner = Owner::new(0, 0x201);
    owner.set_word(0x48, u32::MAX);
    owner.0.borrow_mut().fail_store = Some(0x4D894);
    let mut io = Io::new(owner.clone());
    let mut stores = Vec::new();
    assert!(callback_4d840(&mut owner, &sdk(), &mut io, &mut |store| stores.push(store)).is_err());
    assert_eq!(owner.word(0x48), Some(u32::MAX));
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0].pc, 0x4D85C);

    owner.0.borrow_mut().fail_store = None;
    assert_eq!(run(&mut owner, &mut io), Ok(0));
    assert_eq!(owner.word(0x48), Some(0));
}

#[test]
fn missing_50_preserves_completed_44_store_and_stops_before_sdk() {
    let mut owner = Owner::new(0, 0x200);
    owner.0.borrow_mut().words.remove(&(CONTEXT + 0x50));
    let mut io = Io::new(owner.clone());
    assert_eq!(
        run(&mut owner, &mut io),
        Err(Error::Access {
            pc: 0x4D870,
            address: CONTEXT + 0x50,
            width: 4,
            source: TestError("missing"),
        })
    );
    assert_eq!(owner.word(0x44), Some(0));
    assert!(
        !owner
            .ops()
            .iter()
            .any(|op| matches!(op, Op::DeviceRead(..) | Op::DeviceWrite(..)))
    );
    assert_eq!(owner.word(0x48), Some(9));
}

#[test]
fn address_failure_prevents_enable_and_counter_read() {
    let mut owner = Owner::new(0, 0x201);
    let mut io = Io::new(owner.clone());
    io.fail = Some(0x6EA10);
    assert!(matches!(
        run(&mut owner, &mut io),
        Err(Error::Address { pc: 0x4D878, .. })
    ));
    assert_eq!(owner.word(0x44), Some(0x200));
    assert_eq!(owner.word(0x48), Some(9));
    assert!(!owner.ops().contains(&Op::DeviceRead(0x65FF0, 0x1AA)));
    assert!(!owner.ops().contains(&Op::Read(0x4D888, CONTEXT + 0x48)));
}

#[test]
fn enable_failure_preserves_context_and_device_writes_without_increment() {
    let mut owner = Owner::new(0, 0x201);
    let mut io = Io::new(owner.clone());
    io.fail = Some(0x65FF0);
    assert!(matches!(
        run(&mut owner, &mut io),
        Err(Error::Enable {
            pc: 0x4D880,
            argument: 3,
            ..
        })
    ));
    assert_eq!(owner.word(0x44), Some(0x200));
    assert_eq!(owner.word(0x48), Some(9));
    assert!(
        owner
            .ops()
            .contains(&Op::DeviceWrite(0x6EA10, 0x1A4, 0x240))
    );
    assert!(!owner.ops().contains(&Op::Read(0x4D888, CONTEXT + 0x48)));
}

#[test]
fn live_44_and_48_are_reread_after_test_mutations_in_source_order() {
    let mut owner = Owner::new(0, 0x201);
    owner.0.borrow_mut().mutate_read = Some((0x4D870, CONTEXT + 0x44, 0x300));
    let mut io = Io::new(owner.clone());
    io.mutate_count = Some(41);
    assert_eq!(run(&mut owner, &mut io), Ok(0));
    assert!(
        owner
            .ops()
            .contains(&Op::DeviceWrite(0x6EA10, 0x1A4, 0x260))
    );
    assert_eq!(owner.word(0x48), Some(42));
    let ops = owner.ops();
    let read_50 = ops
        .iter()
        .position(|op| *op == Op::Read(0x4D870, CONTEXT + 0x50))
        .unwrap();
    let read_44 = ops
        .iter()
        .position(|op| *op == Op::Read(0x4D874, CONTEXT + 0x44))
        .unwrap();
    let read_48 = ops
        .iter()
        .position(|op| *op == Op::Read(0x4D888, CONTEXT + 0x48))
        .unwrap();
    let device = ops
        .iter()
        .position(|op| matches!(op, Op::DeviceWrite(0x6EA10, ..)))
        .unwrap();
    assert!(read_50 < read_44 && read_44 < device && device < read_48);
}

#[test]
fn null_global_fails_at_the_actual_44_dereference_without_a_special_case() {
    let mut owner = Owner::new(0, 0x200);
    owner.0.borrow_mut().words.insert(GLOBAL_CONTEXT, 0);
    let mut io = Io::new(owner.clone());
    assert_eq!(
        run(&mut owner, &mut io),
        Err(Error::Access {
            pc: 0x4D850,
            address: 0x44,
            width: 4,
            source: TestError("missing"),
        })
    );
    assert_eq!(owner.ops().len(), 2);
}

#[test]
fn ignored_out_of_range_address_result_still_enables_and_increments() {
    let mut owner = Owner::new(0, 0x201);
    owner.set_word(0x50, 0x0008_0000);
    let mut io = Io::new(owner.clone());
    assert_eq!(run(&mut owner, &mut io), Ok(0));
    assert!(
        !owner
            .ops()
            .iter()
            .any(|op| matches!(op, Op::DeviceWrite(0x6EA10, ..)))
    );
    assert!(owner.ops().contains(&Op::DeviceRead(0x65FF0, 0x1AA)));
    assert_eq!(owner.word(0x48), Some(10));
}

trait Ops {
    fn ops_contains(&self, op: &Op) -> bool;
}
impl Ops for Io {
    fn ops_contains(&self, op: &Op) -> bool {
        self.owner.0.borrow().ops.contains(op)
    }
}
