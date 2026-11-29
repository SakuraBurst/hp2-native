//! Native CD dispatch source branches and completed failure-prefix checks.
use std::cell::RefCell;
use std::rc::Rc;

use hp2_potter_actors::sound_context_init::{
    ContextInitAccessError, ContextInitEvent, ContextInitInput, ContextInitService,
    ContextInitState, ContextStoreTarget,
};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_read_request::ReadDispatch;
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};

use hp2_potter_actors::sound_cd_dispatch::{
    CdCall, CdDispatchError, CdPlatform, CdPosition, DescriptorLookup, NativeCdDispatch,
    cd_int_to_pos,
};

struct OuterService;
impl ContextInitService for OuterService {
    type Error = &'static str;
    fn service_62a7c(&mut self, _: &ContextInitInput) -> Result<(), Self::Error> {
        Ok(())
    }
    fn service_4d5c0(
        &mut self,
        _: &mut ContextInitState,
        _: &ContextInitInput,
        _: &mut SoundInitAllocator,
        _: &mut SpuAllocator,
        _: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn context(file_position: Option<u32>) -> ContextInitState {
    let mut state = ContextInitState::new();
    state
        .construct_with_service(
            ContextInitInput {
                existing_context: 0,
                word_00: 0,
                word_04: 1,
                word_08: 0,
                word_0c: 0,
            },
            &mut SoundInitAllocator::new(SoundAllocatorState {
                min: 0,
                max: 0x200000,
                cursor: 0x1000,
            }),
            &mut SpuAllocator::new(SpuAllocatorInput {
                guest_base: 0x7D918,
                snapshot: SpuAllocatorSnapshot {
                    min: 0,
                    max: 0,
                    cursor: 0,
                    limit: 0,
                },
            }),
            &mut OuterService,
        )
        .unwrap();
    state
        .store_command_word(0, 0, 0x18, 0x9000, &mut |_| {})
        .unwrap();
    state
        .store_command_word(0, 0, 0x14, 7, &mut |_| {})
        .unwrap();
    if let Some(file_position) = file_position {
        state
            .store_command_word(0, 0, 0xC, file_position, &mut |_| {})
            .unwrap();
    }
    state
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Descriptor { address: u32, offset: u32, pc: u32 },
    Buffer { address: u32, pc: u32 },
}

#[derive(Debug)]
struct Lookup {
    descriptor: u32,
    buffer: Option<u32>,
    word_04: Option<u32>,
    serial: Option<u32>,
    descriptor_error: Option<&'static str>,
    buffer_error: Option<&'static str>,
    reads: Rc<RefCell<Vec<Read>>>,
}
impl DescriptorLookup for Lookup {
    type Error = &'static str;
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error> {
        self.reads.borrow_mut().push(Read::Descriptor {
            address: descriptor,
            offset,
            pc,
        });
        if descriptor != self.descriptor {
            return Err("foreign descriptor");
        }
        if let Some(error) = self.descriptor_error {
            return Err(error);
        }
        match offset {
            0 => Ok(self.buffer),
            4 => Ok(self.word_04),
            _ => Err("descriptor offset out of bounds"),
        }
    }
    fn buffer_serial(&self, buffer: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        self.reads.borrow_mut().push(Read::Buffer {
            address: buffer,
            pc,
        });
        if buffer != 0x8800 {
            return Err("foreign buffer");
        }
        if let Some(error) = self.buffer_error {
            return Err(error);
        }
        Ok(self.serial)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Trace {
    Call(u32, CdCall),
    Store {
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    },
}
type SharedTrace = Rc<RefCell<Vec<Trace>>>;

#[derive(Debug)]
struct Platform {
    status: u32,
    fail_at: Option<u32>,
    calls: Vec<(u32, CdCall)>,
    trace: SharedTrace,
}
impl CdPlatform for Platform {
    type Error = &'static str;
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        _: &mut ContextInitState,
        _: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        self.calls.push((pc, call));
        self.trace.borrow_mut().push(Trace::Call(pc, call));
        if self.fail_at == Some(pc) {
            return Err("injected CD failure");
        }
        Ok(if pc == 0x4CF08 {
            self.status
        } else {
            0xA5A5_1234
        })
    }
}

struct Fixture {
    context: ContextInitState,
    lookup: Lookup,
    platform: Platform,
    trace: SharedTrace,
    reads: Rc<RefCell<Vec<Read>>>,
}
fn fixture_with_position(status: u32, file_position: Option<u32>) -> Fixture {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let reads = Rc::new(RefCell::new(Vec::new()));
    Fixture {
        context: context(file_position),
        lookup: Lookup {
            descriptor: 0x9000,
            buffer: Some(0x8800),
            word_04: Some(0x8123_4567),
            serial: Some(7),
            descriptor_error: None,
            buffer_error: None,
            reads: Rc::clone(&reads),
        },
        platform: Platform {
            status,
            fail_at: None,
            calls: Vec::new(),
            trace: Rc::clone(&trace),
        },
        trace,
        reads,
    }
}
fn fixture(status: u32) -> Fixture {
    fixture_with_position(status, Some(0x123))
}

type TestResult = Result<u32, CdDispatchError<&'static str, &'static str>>;
type TestRun = (TestResult, NativeCdDispatch<Lookup, Platform>);

fn run(fixture: &mut Fixture) -> TestRun {
    let mut adapter = NativeCdDispatch::new(
        std::mem::replace(
            &mut fixture.lookup,
            Lookup {
                descriptor: 0,
                buffer: None,
                word_04: None,
                serial: None,
                descriptor_error: None,
                buffer_error: None,
                reads: Rc::new(RefCell::new(Vec::new())),
            },
        ),
        std::mem::replace(
            &mut fixture.platform,
            Platform {
                status: 0,
                fail_at: None,
                calls: Vec::new(),
                trace: Rc::new(RefCell::new(Vec::new())),
            },
        ),
    );
    let trace = Rc::clone(&fixture.trace);
    let result = adapter.dispatch(&mut fixture.context, 0, &mut |event| {
        let ContextInitEvent::Store(store) = event else {
            panic!("unexpected context event")
        };
        let ContextStoreTarget::Context { offset } = store.target else {
            panic!("unexpected command store")
        };
        trace.borrow_mut().push(Trace::Store {
            pc: store.pc,
            offset,
            width: store.width,
            value: store.value,
        });
    });
    (result, adapter)
}

fn position() -> CdPosition {
    CdPosition {
        minute: 0,
        second: 5,
        frame: 0x66,
    }
}
fn expected_trace(status: u32) -> Vec<Trace> {
    let mut trace = vec![
        Trace::Call(0x4CED4, CdCall::Call60Ddc { argument: 0 }),
        Trace::Call(0x4CEDC, CdCall::Call666Ac),
        Trace::Store {
            pc: 0x62658,
            offset: 0xD2,
            width: 1,
            value: 0x66,
        },
        Trace::Store {
            pc: 0x62680,
            offset: 0xD1,
            width: 1,
            value: 5,
        },
        Trace::Store {
            pc: 0x626AC,
            offset: 0xD0,
            width: 1,
            value: 0,
        },
        Trace::Call(
            0x4CEFC,
            CdCall::Call627F8 {
                command: 2,
                position: Some(position()),
            },
        ),
        Trace::Call(
            0x4CF08,
            CdCall::Call65F7c {
                command: 1,
                argument: 0,
            },
        ),
    ];
    if status == 0 {
        trace.extend([
            Trace::Store {
                pc: 0x4CF24,
                offset: 0xD4,
                width: 4,
                value: 0x40,
            },
            Trace::Store {
                pc: 0x4CF34,
                offset: 0xD8,
                width: 4,
                value: 0x8123_4567,
            },
            Trace::Call(0x4CF30, CdCall::Call60B44 { callback: 0x4CE14 }),
        ]);
    } else {
        trace.extend([
            Trace::Store {
                pc: 0x4CF48,
                offset: 0xD4,
                width: 4,
                value: 0x20,
            },
            Trace::Store {
                pc: 0x4CF58,
                offset: 0xD8,
                width: 4,
                value: 0x8123_4567,
            },
            Trace::Call(0x4CF54, CdCall::Call60Ddc { argument: 0x4CDB0 }),
            Trace::Call(
                0x4CF60,
                CdCall::Call627F8 {
                    command: 6,
                    position: None,
                },
            ),
        ]);
    }
    trace
}

#[test]
fn zero_status_has_exact_calls_stores_and_delay_slot_prefix() {
    let mut f = fixture(0);
    let (result, adapter) = run(&mut f);
    assert_eq!(result.unwrap(), 0);
    assert_eq!(*f.trace.borrow(), expected_trace(0));
    assert_eq!(f.context.context_word(0xD4).unwrap(), Some(0x40));
    assert_eq!(f.context.context_word(0xD8).unwrap(), Some(0x8123_4567));
    for (offset, value) in [(0xD0, 0), (0xD1, 5), (0xD2, 0x66)] {
        assert_eq!(f.context.context().bits(offset, 1).unwrap(), Some(value));
    }
    let (_, platform) = adapter.into_parts();
    assert_eq!(platform.calls.len(), 5);
    assert_eq!(
        *f.reads.borrow(),
        [
            Read::Descriptor {
                address: 0x9000,
                offset: 0,
                pc: 0x4CEA8,
            },
            Read::Buffer {
                address: 0x8800,
                pc: 0x4CEB8,
            },
            Read::Descriptor {
                address: 0x9000,
                offset: 4,
                pc: 0x4CF28,
            },
        ]
    );
}

#[test]
fn nonzero_status_stores_delay_slot_20_and_runs_nonzero_suffix() {
    let mut f = fixture(0x8000_0001);
    let (result, adapter) = run(&mut f);
    assert_eq!(result.unwrap(), 0);
    assert_eq!(*f.trace.borrow(), expected_trace(1));
    assert_eq!(f.context.context_word(0xD4).unwrap(), Some(0x20));
    assert_eq!(f.context.context_word(0xD8).unwrap(), Some(0x8123_4567));
    assert_eq!(adapter.platform().calls.len(), 6);
    assert!(f.reads.borrow().contains(&Read::Descriptor {
        address: 0x9000,
        offset: 4,
        pc: 0x4CF4C,
    }));
}

#[test]
fn null_buffer_and_stale_serial_return_ffffffff_without_effects() {
    let mut null = fixture(0);
    null.lookup.buffer = Some(0);
    null.lookup.serial = None;
    let (result, adapter) = run(&mut null);
    assert_eq!(result.unwrap(), u32::MAX);
    assert!(null.trace.borrow().is_empty());
    assert!(adapter.platform().calls.is_empty());
    assert_eq!(
        *null.reads.borrow(),
        [Read::Descriptor {
            address: 0x9000,
            offset: 0,
            pc: 0x4CEA8,
        }]
    );

    let mut stale = fixture(0);
    stale
        .context
        .store_command_word(0, 0, 0x14, 0xDEAD_BEEF, &mut |_| {})
        .unwrap();
    let (result, adapter) = run(&mut stale);
    assert_eq!(result.unwrap(), u32::MAX);
    assert!(stale.trace.borrow().is_empty());
    assert!(adapter.platform().calls.is_empty());
    assert_eq!(
        *stale.reads.borrow(),
        [
            Read::Descriptor {
                address: 0x9000,
                offset: 0,
                pc: 0x4CEA8,
            },
            Read::Buffer {
                address: 0x8800,
                pc: 0x4CEB8,
            },
        ]
    );
}

#[test]
fn null_descriptor_and_invalid_command_are_typed_errors_without_effects() {
    let mut null = fixture(0);
    null.context
        .store_command_word(0, 0, 0x18, 0, &mut |_| {})
        .unwrap();
    let (result, adapter) = run(&mut null);
    assert!(matches!(result, Err(CdDispatchError::NullDescriptor)));
    assert!(null.trace.borrow().is_empty());
    assert!(adapter.platform().calls.is_empty());

    let mut invalid = fixture(0);
    let mut adapter = NativeCdDispatch::new(invalid.lookup, invalid.platform);
    let error = adapter
        .dispatch(&mut invalid.context, 64, &mut |_| {
            panic!("invalid command effect")
        })
        .unwrap_err();
    assert!(matches!(
        error,
        CdDispatchError::Command {
            pc: 0x4CEA0,
            source: ContextInitAccessError::InvalidCommandIndex { index: 64 },
        }
    ));
    assert!(adapter.platform().calls.is_empty());
    assert!(adapter.lookup().reads.borrow().is_empty());
}

#[test]
fn missing_and_foreign_descriptor_or_buffer_fail_at_their_source_reads() {
    let mut missing = fixture(0);
    missing.lookup.buffer = None;
    let (result, _) = run(&mut missing);
    assert!(matches!(
        result,
        Err(CdDispatchError::MissingDescriptor {
            pc: 0x4CEA8,
            descriptor: 0x9000,
            offset: 0,
        })
    ));
    assert!(missing.trace.borrow().is_empty());

    let mut foreign = fixture(0);
    foreign.lookup.descriptor = 0x9010;
    let (result, _) = run(&mut foreign);
    assert!(matches!(
        result,
        Err(CdDispatchError::Descriptor {
            pc: 0x4CEA8,
            source: "foreign descriptor",
            ..
        })
    ));
    assert!(foreign.trace.borrow().is_empty());

    let mut missing_serial = fixture(0);
    missing_serial.lookup.serial = None;
    let (result, _) = run(&mut missing_serial);
    assert!(matches!(
        result,
        Err(CdDispatchError::MissingBufferSerial { buffer: 0x8800 })
    ));
    assert!(missing_serial.trace.borrow().is_empty());

    let mut foreign_buffer = fixture(0);
    foreign_buffer.lookup.buffer = Some(0x8804);
    let (result, _) = run(&mut foreign_buffer);
    assert!(matches!(
        result,
        Err(CdDispatchError::Buffer {
            buffer: 0x8804,
            source: "foreign buffer",
        })
    ));
    assert!(foreign_buffer.trace.borrow().is_empty());
}

#[test]
fn missing_file_position_stops_after_the_first_two_required_calls() {
    let mut f = fixture_with_position(0, None);
    let (result, adapter) = run(&mut f);
    assert!(matches!(
        result,
        Err(CdDispatchError::MissingCommand {
            pc: 0x4CEE8,
            offset: 0xC,
        })
    ));
    assert_eq!(
        *f.trace.borrow(),
        [
            Trace::Call(0x4CED4, CdCall::Call60Ddc { argument: 0 }),
            Trace::Call(0x4CEDC, CdCall::Call666Ac),
        ]
    );
    assert_eq!(adapter.platform().calls.len(), 2);
}

#[test]
fn missing_callback_word_preserves_initial_stores_and_d4_but_not_d8() {
    for status in [0, 1] {
        let mut f = fixture(status);
        f.lookup.word_04 = None;
        let (result, adapter) = run(&mut f);
        let pc = if status == 0 { 0x4CF28 } else { 0x4CF4C };
        assert!(matches!(
            result,
            Err(CdDispatchError::MissingDescriptor {
                descriptor: 0x9000,
                offset: 4,
                pc: error_pc,
            }) if error_pc == pc
        ));
        let full = expected_trace(status);
        assert_eq!(
            *f.trace.borrow(),
            full[..full.len() - if status == 0 { 2 } else { 3 }]
        );
        assert_eq!(
            f.context.context_word(0xD4).unwrap(),
            Some(if status == 0 { 0x40 } else { 0x20 })
        );
        assert_eq!(f.context.context_word(0xD8).unwrap(), Some(0));
        assert_eq!(adapter.platform().calls.len(), 4);
    }
}

#[test]
fn platform_failures_preserve_exact_completed_prefix_including_delay_stores() {
    for (status, failure_pc) in [
        (0, 0x4CED4),
        (0, 0x4CEDC),
        (0, 0x4CEFC),
        (0, 0x4CF08),
        (0, 0x4CF30),
        (1, 0x4CF54),
        (1, 0x4CF60),
    ] {
        let mut f = fixture(status);
        f.platform.fail_at = Some(failure_pc);
        let (result, _) = run(&mut f);
        assert!(matches!(
            result,
            Err(CdDispatchError::Platform { pc, source: "injected CD failure" })
                if pc == failure_pc
        ));
        let full = expected_trace(status);
        let failure = full
            .iter()
            .position(|event| matches!(event, Trace::Call(pc, _) if *pc == failure_pc))
            .unwrap();
        assert_eq!(
            *f.trace.borrow(),
            full[..=failure],
            "failure {failure_pc:X}"
        );
    }
}

#[test]
fn pure_cd_int_to_pos_preserves_bcd_order_and_wrapping_add() {
    for (input, expected) in [
        (0, [0, 2, 0]),
        (75, [0, 3, 0]),
        (4500, [1, 2, 0]),
        (u32::MAX, [0, 1, 0x74]),
        (u32::MAX - 149, [0, 0, 0]),
    ] {
        assert_eq!(cd_int_to_pos(input), expected, "input {input:X}");
    }
}

#[test]
fn raw_source_words_cover_dispatch_and_cd_int_to_pos_windows() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4CE8Cusize, 0x27BDFFE0u32),
        (0x4CE90, 0xAFB00010),
        (0x4CE94, 0x00808021),
        (0x4CE98, 0xAFBF0018),
        (0x4CE9C, 0xAFB10014),
        (0x4CEA0, 0x8E110018),
        (0x4CEA4, 0x00000000),
        (0x4CEA8, 0x8E220000),
        (0x4CEAC, 0x00000000),
        (0x4CEB0, 0x10400006),
        (0x4CEB4, 0x00000000),
        (0x4CEB8, 0x8C430020),
        (0x4CEBC, 0x8E020014),
        (0x4CEC0, 0x00000000),
        (0x4CEC4, 0x10620003),
        (0x4CEC8, 0x00000000),
        (0x4CECC, 0x080133DB),
        (0x4CED0, 0x2402FFFF),
        (0x4CED4, 0x0C018377),
        (0x4CED8, 0x00002021),
        (0x4CEDC, 0x0C0199AB),
        (0x4CEE0, 0x00000000),
        (0x4CEE4, 0x8F850FFC),
        (0x4CEE8, 0x8E04000C),
        (0x4CEEC, 0x0C01896B),
        (0x4CEF0, 0x24A500D0),
        (0x4CEF4, 0x8F850FFC),
        (0x4CEF8, 0x24040002),
        (0x4CEFC, 0x0C0189FE),
        (0x4CF00, 0x24A500D0),
        (0x4CF04, 0x24040001),
        (0x4CF08, 0x0C0197DF),
        (0x4CF0C, 0x00002821),
        (0x4CF10, 0x1440000B),
        (0x4CF14, 0x24020020),
        (0x4CF18, 0x24020040),
        (0x4CF1C, 0x8F830FFC),
        (0x4CF20, 0x3C040005),
        (0x4CF24, 0xAC6200D4),
        (0x4CF28, 0x8E220004),
        (0x4CF2C, 0x2484CE14),
        (0x4CF30, 0x0C0182D1),
        (0x4CF34, 0xAC6200D8),
        (0x4CF38, 0x080133DB),
        (0x4CF3C, 0x00001021),
        (0x4CF40, 0x8F830FFC),
        (0x4CF44, 0x3C040005),
        (0x4CF48, 0xAC6200D4),
        (0x4CF4C, 0x8E220004),
        (0x4CF50, 0x2484CDB0),
        (0x4CF54, 0x0C018377),
        (0x4CF58, 0xAC6200D8),
        (0x4CF5C, 0x24040006),
        (0x4CF60, 0x0C0189FE),
        (0x4CF64, 0x00002821),
        (0x4CF68, 0x00001021),
        (0x4CF6C, 0x8FBF0018),
        (0x4CF70, 0x8FB10014),
        (0x4CF74, 0x8FB00010),
        (0x4CF78, 0x03E00008),
        (0x4CF7C, 0x27BD0020),
        (0x625AC, 0x3C031B4E),
        (0x625B0, 0x346381B5),
        (0x625B4, 0x24840096),
        (0x625B8, 0x00830018),
        (0x625BC, 0x00A01021),
        (0x625C0, 0x3C058888),
        (0x625C4, 0x34A58889),
        (0x625C8, 0x00001810),
        (0x625CC, 0x000338C3),
        (0x625D0, 0x00041FC3),
        (0x625D4, 0x00E33823),
        (0x625D8, 0x00E50018),
        (0x625DC, 0x3C096666),
        (0x625E0, 0x35296667),
        (0x625E4, 0x00072880),
        (0x625E8, 0x00A72821),
        (0x625EC, 0x00051900),
        (0x625F0, 0x00003010),
        (0x625F4, 0x00651823),
        (0x625F8, 0x00832023),
        (0x625FC, 0x00890018),
        (0x62600, 0x00071FC3),
        (0x62604, 0x00C74021),
        (0x62608, 0x00084143),
        (0x6260C, 0x01034023),
        (0x62610, 0x00081900),
        (0x62614, 0x00681823),
        (0x62618, 0x00002810),
        (0x6261C, 0x00031880),
        (0x62620, 0x00E33823),
        (0x62624, 0x00E90018),
        (0x62628, 0x00041FC3),
        (0x6262C, 0x00052883),
        (0x62630, 0x00A32823),
        (0x62634, 0x00053100),
        (0x62638, 0x00051880),
        (0x6263C, 0x00651821),
        (0x62640, 0x00031840),
        (0x62644, 0x00832023),
        (0x62648, 0x00005810),
        (0x6264C, 0x00C43021),
        (0x62650, 0x00071FC3),
        (0x62654, 0x01090018),
        (0x62658, 0xA0460002),
        (0x6265C, 0x000B2083),
        (0x62660, 0x00832023),
        (0x62664, 0x00042900),
        (0x62668, 0x00041880),
        (0x6266C, 0x00641821),
        (0x62670, 0x00031840),
        (0x62674, 0x00E33823),
        (0x62678, 0x00A72821),
        (0x6267C, 0x00081FC3),
        (0x62680, 0xA0450001),
        (0x62684, 0x00004810),
        (0x62688, 0x00092083),
        (0x6268C, 0x00832023),
        (0x62690, 0x00042900),
        (0x62694, 0x00041880),
        (0x62698, 0x00641821),
        (0x6269C, 0x00031840),
        (0x626A0, 0x01034023),
        (0x626A4, 0x00A82821),
        (0x626A8, 0x03E00008),
        (0x626AC, 0xA0450000),
    ];
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in expected {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "source {pc:X}"
        );
    }
    eprintln!("HP2_CD_DISPATCH_RAW anchors=126 dispatch=61 cd_int_to_pos=65");
}

#[test]
fn signed_position_conversion_matches_independent_source_multiply_high_arithmetic() {
    // Independent instruction arithmetic: signed HI products and the exact source shifts.
    fn hi(a: i32, b: i32) -> i32 {
        ((i64::from(a) * i64::from(b)) >> 32) as i32
    }
    fn bcd(v: i32) -> u8 {
        let q = (hi(v, 0x66666667) >> 2).wrapping_sub(v >> 31);
        q.wrapping_shl(4)
            .wrapping_add(v.wrapping_sub(q.wrapping_mul(10))) as u8
    }
    let mut positions = vec![
        0,
        1,
        74,
        75,
        4499,
        4500,
        u32::MAX,
        0x7FFFFFFF,
        0x80000000,
        0x7FFFFF69,
        0x7FFFFF6A,
    ];
    let mut v = 0x317F129Au32;
    for _ in 0..4096 {
        v = v.wrapping_mul(1664525).wrapping_add(1013904223);
        positions.push(v);
    }
    for position in positions {
        let frames = position.wrapping_add(150) as i32;
        let seconds = (hi(frames, 0x1B4E81B5) >> 3).wrapping_sub(frames >> 31);
        let minutes = (hi(seconds, 0x88888889u32 as i32).wrapping_add(seconds) >> 5)
            .wrapping_sub(seconds >> 31);
        let expected = [
            bcd(minutes),
            bcd(seconds.wrapping_sub(minutes.wrapping_mul(60))),
            bcd(frames.wrapping_sub(seconds.wrapping_mul(75))),
        ];
        assert_eq!(cd_int_to_pos(position), expected, "position{position:08X}");
    }
}
