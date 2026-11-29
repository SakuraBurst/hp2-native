use hp2_potter_actors::sound_native_service::{
    self, Call, Event, ServiceError, ServiceLimits, Store, StoreTarget, VoiceLocation, WholeOwner,
};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;

const BASE: u32 = 0x0001_0000;
const VOICE_BASE: u32 = 0x0002_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TestError(String);
impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TestError {}

#[derive(Clone, Debug)]
struct ExpectedCall {
    pc: u32,
    call: Call,
    result: Result<u32, TestError>,
}

#[derive(Debug)]
struct TestOwner {
    count: usize,
    context: BTreeMap<u32, u32>,
    voices: BTreeMap<(usize, u32), u32>,
    expected: VecDeque<ExpectedCall>,
    writes: Vec<(u32, u32, u8, u32)>,
    fail_store: Option<u32>,
    fail_read_pc: Option<u32>,
    omit_value: bool,
}

impl TestOwner {
    fn new() -> Self {
        let mut owner = Self {
            count: 24,
            context: BTreeMap::new(),
            voices: BTreeMap::new(),
            expected: VecDeque::new(),
            writes: Vec::new(),
            fail_store: None,
            fail_read_pc: None,
            omit_value: false,
        };
        for offset in [0x08, 0x10, 0x18, 0x24, 0x28, 0x2C, 0x7C] {
            owner.context.insert(offset, 0);
        }
        owner
    }

    fn voice(index: usize) -> u32 {
        VOICE_BASE + index as u32 * 0x54
    }

    fn set_voice(&mut self, index: usize, offset: u32, value: u32) {
        self.voices.insert((index, offset), value);
    }

    fn voice_word(&self, index: usize, offset: u32) -> Option<u32> {
        self.voices.get(&(index, offset)).copied()
    }

    fn expect(&mut self, pc: u32, call: Call, result: u32) {
        self.expected.push_back(ExpectedCall {
            pc,
            call,
            result: Ok(result),
        });
    }

    fn expect_failure(&mut self, pc: u32, call: Call, message: &str) {
        self.expected.push_back(ExpectedCall {
            pc,
            call,
            result: Err(TestError(message.to_owned())),
        });
    }

    fn expect_deferred(&mut self) {
        self.expect(0x4D8C0, Call::Deferred4C83C, 0);
    }

    fn read_context(&self, pc: u32, offset: u32) -> Result<Option<u32>, TestError> {
        let _ = pc;
        Ok(self.context.get(&offset).copied())
    }

    fn read_voice(&self, pc: u32, index: usize, offset: u32) -> Result<Option<u32>, TestError> {
        let _ = pc;
        Ok(self.voices.get(&(index, offset)).copied())
    }

    fn store(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        previous: Option<u32>,
        insert: impl FnOnce(&mut Self, u32),
    ) -> Result<Option<u32>, TestError> {
        if self.fail_store == Some(address) {
            return Err(TestError(format!("injected store at {pc:05X}")));
        }
        insert(self, value);
        self.writes.push((pc, address, 4, value));
        Ok(previous)
    }
}

impl WholeOwner for TestOwner {
    type Error = TestError;

    fn context_base(&self) -> u32 {
        BASE
    }

    fn physical_voice_count(&self) -> usize {
        self.count
    }

    fn voice_location(&self, address: u32) -> Option<VoiceLocation> {
        (0..self.count).find_map(|index| {
            let offset = address.wrapping_sub(Self::voice(index));
            (offset < 0x54).then_some(VoiceLocation { index, offset })
        })
    }

    fn context_read_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error> {
        assert_eq!(width, 4);
        if self.fail_read_pc == Some(pc) {
            return Err(TestError("read".into()));
        }
        self.read_context(pc, offset)
    }

    fn context_store_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        assert_eq!(width, 4);
        let previous = self.context.get(&offset).copied();
        self.store(pc, BASE + offset, value, previous, |owner, value| {
            owner.context.insert(offset, value);
        })
    }

    fn voice_read_bits(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error> {
        assert_eq!(width, 4);
        self.read_voice(pc, index, offset)
    }

    fn voice_store_bits(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        assert_eq!(width, 4);
        let previous = self.voices.get(&(index, offset)).copied();
        self.store(
            pc,
            Self::voice(index) + offset,
            value,
            previous,
            |owner, value| {
                owner.voices.insert((index, offset), value);
            },
        )
    }

    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, Self::Error> {
        let expected = self
            .expected
            .pop_front()
            .ok_or_else(|| TestError(format!("unexpected {call:?} at {pc:05X}")))?;
        assert_eq!((pc, call), (expected.pc, expected.call));
        expected.result.map(|value| {
            if self.omit_value {
                None
            } else {
                reported(call, value)
            }
        })
    }
}

fn run(
    owner: &mut TestOwner,
) -> (
    Result<sound_native_service::ServiceReport, ServiceError<TestError>>,
    Vec<Event>,
) {
    let mut events = Vec::new();
    let result =
        sound_native_service::service_4d8ac(owner, ServiceLimits { max_nodes: 24 }, &mut |event| {
            events.push(event)
        });
    if result.is_ok() {
        assert!(owner.expected.is_empty(), "unexecuted expected calls");
    }
    (result, events)
}

fn called(pc: u32, call: Call) -> Event {
    Event::Call { pc, call }
}

fn returned(pc: u32, call: Call, result: u32) -> Event {
    Event::Return {
        pc,
        call,
        result: reported(call, result),
    }
}

fn stored(pc: u32, target: StoreTarget, address: u32, previous: Option<u32>, value: u32) -> Event {
    Event::Store(Store {
        pc,
        target,
        address,
        width: 4,
        previous,
        value,
    })
}

fn context_store(pc: u32, offset: u32, previous: u32, value: u32) -> Event {
    stored(
        pc,
        StoreTarget::Context { offset },
        BASE + offset,
        Some(previous),
        value,
    )
}

fn voice_store(pc: u32, index: usize, offset: u32, previous: u32, value: u32) -> Event {
    stored(
        pc,
        StoreTarget::Voice { index, offset },
        TestOwner::voice(index) + offset,
        Some(previous),
        value,
    )
}

fn store_pcs(events: &[Event]) -> Vec<u32> {
    events
        .iter()
        .filter_map(|event| match event {
            Event::Store(store) => Some(store.pc),
            _ => None,
        })
        .collect()
}

#[test]
fn zero_path_has_exact_deferred_prefix() {
    let mut owner = TestOwner::new();
    owner.expect_deferred();
    let (result, events) = run(&mut owner);
    let report = result.unwrap();
    assert_eq!(report.calls, 1);
    assert_eq!(report.stores, 0);
    assert_eq!(report.active_nodes, 0);
    assert_eq!(report.recycled_nodes, 0);
    assert_eq!(
        events,
        vec![
            called(0x4D8C0, Call::Deferred4C83C),
            returned(0x4D8C0, Call::Deferred4C83C, 0),
        ]
    );
}

#[test]
fn masks_28_and_24_keep_source_order_and_failure_prefixes() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x28, 0x28);
    owner.context.insert(0x24, 0x24);
    owner.expect_deferred();
    owner.expect(
        0x4D8D8,
        Call::Key664EC {
            mode: 0,
            mask: 0x28,
        },
        0x1234,
    );
    owner.expect(
        0x4D9D8,
        Call::Key664EC {
            mode: 1,
            mask: 0x24,
        },
        0x5678,
    );
    let (result, events) = run(&mut owner);
    assert!(result.is_ok());
    assert_eq!(
        events,
        vec![
            called(0x4D8C0, Call::Deferred4C83C),
            returned(0x4D8C0, Call::Deferred4C83C, 0),
            called(
                0x4D8D8,
                Call::Key664EC {
                    mode: 0,
                    mask: 0x28
                }
            ),
            returned(
                0x4D8D8,
                Call::Key664EC {
                    mode: 0,
                    mask: 0x28
                },
                0x1234
            ),
            context_store(0x4D8E0, 0x28, 0x28, 0),
            called(
                0x4D9D8,
                Call::Key664EC {
                    mode: 1,
                    mask: 0x24
                }
            ),
            returned(
                0x4D9D8,
                Call::Key664EC {
                    mode: 1,
                    mask: 0x24
                },
                0x5678
            ),
            context_store(0x4D9E0, 0x24, 0x24, 0),
        ]
    );

    let mut owner = TestOwner::new();
    owner.context.insert(0x28, 0x28);
    owner.expect_deferred();
    owner.expect_failure(
        0x4D8D8,
        Call::Key664EC {
            mode: 0,
            mask: 0x28,
        },
        "key0",
    );
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4D8D8, .. })
    ));
    assert_eq!(owner.context.get(&0x28), Some(&0x28));
    assert_eq!(
        events.last(),
        Some(&called(
            0x4D8D8,
            Call::Key664EC {
                mode: 0,
                mask: 0x28
            }
        ))
    );

    let mut owner = TestOwner::new();
    owner.context.insert(0x28, 0x28);
    owner.context.insert(0x24, 0x24);
    owner.expect_deferred();
    owner.expect(
        0x4D8D8,
        Call::Key664EC {
            mode: 0,
            mask: 0x28,
        },
        0,
    );
    owner.expect_failure(
        0x4D9D8,
        Call::Key664EC {
            mode: 1,
            mask: 0x24,
        },
        "key1",
    );
    let (result, _) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4D9D8, .. })
    ));
    assert_eq!(owner.context.get(&0x28), Some(&0));
    assert_eq!(owner.context.get(&0x24), Some(&0x24));
}

fn active_node(owner: &mut TestOwner, index: usize, next: Option<usize>, status: u32) {
    owner.set_voice(index, 0, next.map(TestOwner::voice).unwrap_or(0));
    owner.set_voice(index, 4, 0);
    owner.set_voice(index, 0x0C, 0x100 + index as u32);
    owner.set_voice(index, 0x10, status);
    owner.set_voice(index, 0x14, 1 << index);
    owner.set_voice(index, 0x18, 0);
}

#[test]
fn active_changed_list_and_signed_status_flow() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x18, TestOwner::voice(0));
    active_node(&mut owner, 0, Some(1), 0);
    active_node(&mut owner, 1, Some(2), 0);
    active_node(&mut owner, 2, Some(3), u32::MAX);
    active_node(&mut owner, 3, None, 7);
    owner.set_voice(0, 0x18, 1);
    owner.expect_deferred();
    owner.expect(
        0x4D908,
        Call::Apply66F2C {
            address: TestOwner::voice(0) + 0x14,
        },
        0,
    );
    owner.expect(0x4DE38, Call::Status664CC { index: 0x100 }, 0);
    owner.expect(0x4DE38, Call::Status664CC { index: 0x101 }, 0x0000_8000);
    owner.expect(0x4DE38, Call::Status664CC { index: 0x103 }, 0x0000_7FFF);
    let (result, events) = run(&mut owner);
    let report = result.unwrap();
    assert_eq!(report.active_nodes, 4);
    assert_eq!(report.status_stores, 3);
    assert_eq!(owner.voice_word(0, 0x18), Some(0));
    assert_eq!(owner.voice_word(0, 0x10), Some(0));
    assert_eq!(owner.voice_word(1, 0x10), Some(0xFFFF_8000));
    assert_eq!(owner.voice_word(2, 0x10), Some(u32::MAX));
    assert_eq!(owner.voice_word(3, 0x10), Some(0x7FFF));
    assert_eq!(store_pcs(&events), vec![0x4D910, 0x4D94C, 0x4D94C, 0x4D94C]);
    let status_calls = events
        .iter()
        .filter(|event| {
            matches!(
                event,
                Event::Call {
                    call: Call::Status664CC { .. },
                    ..
                }
            )
        })
        .count();
    assert_eq!(status_calls, 3, "old -1 must skip the actual status call");
}

#[test]
fn active_apply_and_status_failures_preserve_partial_prefix() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x18, TestOwner::voice(0));
    active_node(&mut owner, 0, None, 0);
    owner.set_voice(0, 0x18, 9);
    owner.expect_deferred();
    owner.expect_failure(
        0x4D908,
        Call::Apply66F2C {
            address: TestOwner::voice(0) + 0x14,
        },
        "apply",
    );
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4D908, .. })
    ));
    assert_eq!(owner.voice_word(0, 0x18), Some(9));
    assert_eq!(owner.voice_word(0, 0x10), Some(0));
    assert!(!events.iter().any(|event| matches!(event, Event::Store(_))));

    let mut owner = TestOwner::new();
    owner.context.insert(0x18, TestOwner::voice(1));
    active_node(&mut owner, 1, None, 0);
    owner.expect_deferred();
    owner.expect_failure(0x4DE38, Call::Status664CC { index: 0x101 }, "status");
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4DE38, .. })
    ));
    assert_eq!(owner.voice_word(1, 0x10), Some(0));
    assert!(!events.iter().any(|event| matches!(event, Event::Store(_))));
}

#[test]
fn reverb_reserve_zero_and_nonzero_select_actual_branch() {
    for (reserved, expect_reverb) in [(0, false), (1, true)] {
        let mut owner = TestOwner::new();
        owner.context.insert(0x7C, 1);
        owner.context.insert(0x80, 0x105);
        owner.expect_deferred();
        owner.expect(
            0x4D988,
            Call::Reserve4C738 {
                descriptor: 0x7D918,
                selector: 0x105,
            },
            reserved,
        );
        if expect_reverb {
            owner.expect(
                0x4D998,
                Call::Reverb65A9C {
                    address: BASE + 0x7C,
                },
                0,
            );
        }
        let (result, events) = run(&mut owner);
        assert!(result.is_ok());
        assert_eq!(owner.context.get(&0x7C), Some(&0));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(
                    event,
                    Event::Call {
                        call: Call::Reverb65A9C { .. },
                        ..
                    }
                ))
                .count(),
            usize::from(expect_reverb)
        );
        assert_eq!(store_pcs(&events), vec![0x4D9A0]);
    }

    let mut owner = TestOwner::new();
    owner.context.insert(0x7C, 2);
    owner.expect_deferred();
    owner.expect(
        0x4D998,
        Call::Reverb65A9C {
            address: BASE + 0x7C,
        },
        0,
    );
    let (result, _) = run(&mut owner);
    assert!(result.is_ok());
    assert!(owner.expected.is_empty());

    let mut owner = TestOwner::new();
    owner.context.insert(0x7C, 1);
    owner.context.insert(0x80, 0x105);
    owner.expect_deferred();
    owner.expect_failure(
        0x4D988,
        Call::Reserve4C738 {
            descriptor: 0x7D918,
            selector: 0x105,
        },
        "reserve",
    );
    let (result, _) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4D988, .. })
    ));
    assert_eq!(owner.context.get(&0x7C), Some(&1));
}

#[test]
fn negative_2c_is_stored_before_mask_even_when_callee_fails() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x2C, 0x8000_0028);
    owner.expect_deferred();
    owner.expect_failure(
        0x4D9C0,
        Call::Mask6678C {
            mode: 8,
            mask: 0x28,
        },
        "mask",
    );
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Call { pc: 0x4D9C0, .. })
    ));
    assert_eq!(owner.context.get(&0x2C), Some(&0x28));
    assert_eq!(
        events,
        vec![
            called(0x4D8C0, Call::Deferred4C83C),
            returned(0x4D8C0, Call::Deferred4C83C, 0),
            context_store(0x4D9BC, 0x2C, 0x8000_0028, 0x28),
            called(
                0x4D9C0,
                Call::Mask6678C {
                    mode: 8,
                    mask: 0x28
                }
            ),
        ]
    );
}

#[test]
fn recycle_into_empty_available_uses_context_sentinels_exactly() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x10, TestOwner::voice(2));
    owner.set_voice(2, 0, 0);
    owner.set_voice(2, 4, BASE + 0x10);
    owner.expect_deferred();
    let (result, events) = run(&mut owner);
    assert_eq!(result.unwrap().recycled_nodes, 1);
    assert_eq!(owner.context.get(&0x10), Some(&0));
    assert_eq!(owner.context.get(&0x08), Some(&TestOwner::voice(2)));
    assert_eq!(owner.voice_word(2, 4), Some(BASE + 0x08));
    assert_eq!(
        events,
        vec![
            called(0x4D8C0, Call::Deferred4C83C),
            returned(0x4D8C0, Call::Deferred4C83C, 0),
            context_store(0x4D2DC, 0x10, TestOwner::voice(2), 0),
            voice_store(0x4D284, 2, 4, BASE + 0x10, BASE + 0x08),
            voice_store(0x4D288, 2, 0, 0, 0),
            context_store(0x4D2A4, 0x08, 0, TestOwner::voice(2)),
        ]
    );
}

#[test]
fn recycle_two_nodes_reuses_original_available_tail_in_exact_write_order() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x08, TestOwner::voice(0));
    owner.context.insert(0x10, TestOwner::voice(2));
    owner.set_voice(0, 0, TestOwner::voice(1));
    owner.set_voice(0, 4, BASE + 0x08);
    owner.set_voice(1, 0, 0);
    owner.set_voice(1, 4, TestOwner::voice(0));
    owner.set_voice(2, 0, TestOwner::voice(3));
    owner.set_voice(2, 4, BASE + 0x10);
    owner.set_voice(3, 0, 0);
    owner.set_voice(3, 4, TestOwner::voice(2));
    owner.expect_deferred();
    let (result, events) = run(&mut owner);
    assert_eq!(result.unwrap().recycled_nodes, 2);
    assert_eq!(
        store_pcs(&events),
        vec![
            0x4D2C0, 0x4D2DC, 0x4D284, 0x4D288, 0x4D2A4, 0x4D2DC, 0x4D284, 0x4D288, 0x4D29C,
            0x4D2A4,
        ]
    );
    assert_eq!(owner.context.get(&0x10), Some(&0));
    assert_eq!(owner.voice_word(1, 0), Some(TestOwner::voice(3)));
    assert_eq!(owner.voice_word(3, 0), Some(TestOwner::voice(2)));
    assert_eq!(owner.voice_word(3, 4), Some(TestOwner::voice(1)));
    assert_eq!(owner.voice_word(2, 4), Some(TestOwner::voice(3)));
}

#[test]
fn cyclic_and_foreign_lists_stop_at_typed_boundaries() {
    let mut owner = TestOwner::new();
    owner.context.insert(0x18, TestOwner::voice(0));
    owner.context.insert(0x24, 1);
    active_node(&mut owner, 0, Some(0), u32::MAX);
    owner.expect_deferred();
    let (result, _) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::NodeLimit {
            pc: 0x4D8F8,
            address,
            max_nodes: 24,
        }) if address == TestOwner::voice(0)
    ));

    let mut owner = TestOwner::new();
    owner.context.insert(0x08, TestOwner::voice(0));
    owner.context.insert(0x10, TestOwner::voice(2));
    owner.set_voice(0, 0, TestOwner::voice(0));
    owner.expect_deferred();
    let (result, _) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::NodeLimit { pc: 0x4DA08, .. })
    ));
    assert_eq!(owner.context.get(&0x10), Some(&TestOwner::voice(2)));

    let mut owner = TestOwner::new();
    owner.context.insert(0x18, 0xDEAD_BEEF);
    owner.expect_deferred();
    let (result, _) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Pointer {
            pc: 0x4D8F8,
            address: 0xDEAD_BEEF
        })
    ));
}

#[test]
fn missing_bits_and_failed_store_never_become_zero_or_completed_events() {
    let mut owner = TestOwner::new();
    owner.context.remove(&0x28);
    owner.expect_deferred();
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Missing {
            pc: 0x4D8C8,
            address,
            width: 4,
        }) if address == BASE + 0x28
    ));
    assert_eq!(events.len(), 2);

    let mut owner = TestOwner::new();
    owner.context.insert(0x28, 0x28);
    owner.fail_store = Some(BASE + 0x28);
    owner.expect_deferred();
    owner.expect(
        0x4D8D8,
        Call::Key664EC {
            mode: 0,
            mask: 0x28,
        },
        0,
    );
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Access {
            pc: 0x4D8E0,
            address,
            width: 4,
            ..
        }) if address == BASE + 0x28
    ));
    assert_eq!(owner.context.get(&0x28), Some(&0x28));
    assert!(!events.iter().any(|event| matches!(event, Event::Store(_))));
    assert!(owner.writes.is_empty());
}

#[test]
fn physical_voice_and_host_limits_are_checked_before_effects() {
    let mut owner = TestOwner::new();
    owner.count = 23;
    let mut events = Vec::new();
    let result = sound_native_service::service_4d8ac(
        &mut owner,
        ServiceLimits { max_nodes: 24 },
        &mut |event| events.push(event),
    );
    assert!(matches!(
        result,
        Err(ServiceError::PhysicalVoiceCount { actual: 23 })
    ));
    assert!(events.is_empty());

    let mut owner = TestOwner::new();
    let result = sound_native_service::service_4d8ac(
        &mut owner,
        ServiceLimits { max_nodes: 25 },
        &mut |event| events.push(event),
    );
    assert!(matches!(
        result,
        Err(ServiceError::InvalidNodeLimit { max_nodes: 25 })
    ));
    assert!(events.is_empty());
}

fn reported(call: Call, value: u32) -> Option<u32> {
    if matches!(call, Call::Deferred4C83C | Call::Key664EC { .. }) {
        None
    } else {
        Some(value)
    }
}

#[test]
fn recycle_rereads_head_before_first_unlink_and_required_return_is_not_fabricated() {
    let mut owner = TestOwner::new();
    owner.expect_deferred();
    owner.context.insert(0x10, TestOwner::voice(0));
    owner.fail_read_pc = Some(0x4DA34);
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::Access { pc: 0x4DA34, .. })
    ));
    assert_eq!(events.len(), 2);
    assert!(owner.writes.is_empty());

    let mut owner = TestOwner::new();
    owner.expect_deferred();
    owner.context.insert(0x7C, 1);
    owner.context.insert(0x80, 2);
    owner.expect(
        0x4D988,
        Call::Reserve4C738 {
            descriptor: 0x7D918,
            selector: 2,
        },
        1,
    );
    owner.omit_value = true;
    let (result, events) = run(&mut owner);
    assert!(matches!(
        result,
        Err(ServiceError::MissingReturn { pc: 0x4D988, .. })
    ));
    assert!(matches!(
        events.last(),
        Some(Event::Return {
            pc: 0x4D988,
            result: None,
            ..
        })
    ));
    assert_eq!(owner.context[&0x7C], 1);
    assert!(owner.writes.is_empty());
}
