use std::collections::BTreeMap;
use std::fmt;

use hp2_potter_actors::sound_command_storage::Store;

use hp2_potter_actors::sound_native_stream_start as stream_start;
use stream_start::{Call, Error, WholeOwner, stream_start_4f490};

const D: u32 = 0x1000;
const CMD: u32 = 0x2000;
const R: u32 = 0x3000;
const S: u32 = 0x4000;
const DESC: u32 = 0x5000;
const C: u32 = 0x6000;
const V0: u32 = 0x7000;
const V1: u32 = 0x7054;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure(&'static str);
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(u32, Call),
}

#[derive(Default)]
struct Mock {
    bytes: BTreeMap<u32, u8>,
    ops: Vec<Op>,
    returns: BTreeMap<u32, u32>,
    call_hooks: BTreeMap<u32, Vec<(u32, u8, u32)>>,
    fail_at: Option<usize>,
}

impl Mock {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..u32::from(width) {
            self.bytes
                .insert(address.wrapping_add(index), (value >> (index * 8)) as u8);
        }
    }

    fn get(&self, address: u32, width: u8) -> u32 {
        (0..u32::from(width))
            .map(|index| {
                u32::from(*self.bytes.get(&address.wrapping_add(index)).unwrap()) << (index * 8)
            })
            .sum()
    }

    fn hook_call(&mut self, pc: u32, address: u32, width: u8, value: u32) {
        self.call_hooks
            .entry(pc)
            .or_default()
            .push((address, width, value));
    }

    fn failing(&self) -> bool {
        self.fail_at == Some(self.ops.len().saturating_sub(1))
    }
}

impl WholeOwner for Mock {
    type Error = Failure;

    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Failure> {
        self.ops.push(Op::Read(pc, address, width));
        if self.failing() {
            return Err(Failure("injected read"));
        }
        let mut value = 0u32;
        for index in 0..u32::from(width) {
            let byte = self
                .bytes
                .get(&address.wrapping_add(index))
                .ok_or(Failure("unknown or foreign byte"))?;
            value |= u32::from(*byte) << (index * 8);
        }
        Ok(value)
    }

    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Failure> {
        self.ops.push(Op::Write(pc, address, width, value));
        if self.failing() {
            return Err(Failure("injected store"));
        }
        let mut before = [None; 4];
        let mut after = [None; 4];
        for index in 0..u32::from(width) {
            let slot = usize::try_from(index).unwrap();
            before[slot] = self.bytes.get(&address.wrapping_add(index)).copied();
            let byte = (value >> (index * 8)) as u8;
            self.bytes.insert(address.wrapping_add(index), byte);
            after[slot] = Some(byte);
        }
        Ok(Store {
            pc,
            address,
            width,
            before,
            after,
        })
    }

    fn call(&mut self, pc: u32, call: Call, _: &mut dyn FnMut(Store)) -> Result<u32, Failure> {
        self.ops.push(Op::Call(pc, call));
        if self.failing() {
            return Err(Failure("injected call"));
        }
        if let Some(hooks) = self.call_hooks.remove(&pc) {
            for (address, width, value) in hooks {
                self.put(address, width, value);
            }
        }
        Ok(self.returns.get(&pc).copied().unwrap_or(1))
    }
}

fn base(state: u32) -> Mock {
    let mut mock = Mock::default();
    mock.put(CMD + 0x0C, 4, R);
    mock.put(R + 0x18, 4, S);
    mock.put(R + 0x3A, 1, state);
    mock.put(R + 0x44, 4, DESC);
    mock.put(R + 0x3E, 1, 1);
    mock.put(R + 0x3C, 1, 0x80);
    mock.put(R + 0x3B, 1, 0x40);
    mock.put(R + 0x24, 4, 0x1000);
    mock.put(R + 0x42, 2, 0x1234);
    mock.put(R + 0x10, 4, V0);
    mock.put(R + 0x14, 4, V1);
    mock.put(D + 8, 4, C);
    mock.put(D + 0x58, 4, 0x99);
    mock.put(S + 0x50, 4, 0x100);
    mock.put(S + 0x4C, 4, 0x80);
    mock.put(S + 0x58, 4, 0x200);
    mock.put(S + 8, 4, 0xFFFF_FFFE);
    mock.put(DESC + 0x0C, 4, 0x40);
    mock
}

fn run(mock: &mut Mock) -> Result<Vec<Store>, Error<Failure>> {
    let mut events = Vec::new();
    stream_start_4f490(mock, D, CMD, &mut |store| events.push(store))?;
    Ok(events)
}

fn calls(mock: &Mock) -> Vec<(u32, Call)> {
    mock.ops
        .iter()
        .filter_map(|op| match op {
            Op::Call(pc, call) => Some((*pc, *call)),
            _ => None,
        })
        .collect()
}

fn writes(mock: &Mock) -> Vec<(u32, u32, u8, u32)> {
    mock.ops
        .iter()
        .filter_map(|op| match op {
            Op::Write(pc, address, width, value) => Some((*pc, *address, *width, *value)),
            _ => None,
        })
        .collect()
}

#[test]
fn initial_states_and_zero_channels_select_exact_successor_without_fabricated_calls() {
    let mut done = base(2);
    assert_eq!(run(&mut done).unwrap(), []);
    assert_eq!(
        done.ops,
        [
            Op::Read(0x4F4B8, CMD + 0x0C, 4),
            Op::Read(0x4F4C0, R + 0x18, 4),
            Op::Read(0x4F4C4, R + 0x3A, 1),
            Op::Read(0x4F4C8, R + 0x44, 4),
        ]
    );

    let mut empty = base(0);
    empty.put(R + 0x3E, 1, 0);
    run(&mut empty).unwrap();
    assert_eq!(empty.get(R + 0x3A, 1), 1);
    assert_eq!(calls(&empty).len(), 4);

    for state in [1, 7, 0xFF] {
        let mut mock = base(state);
        run(&mut mock).unwrap();
        assert_eq!(mock.get(R + 0x3A, 1), 1);
        assert!(!calls(&mock).iter().any(|(_, call)| {
            matches!(call, Call::Allocate4DA5C { .. } | Call::Release4F2AC { .. })
        }));
    }
}

#[test]
fn allocation_failure_releases_immediately_without_state_or_delay_stores() {
    let mut mock = base(0);
    mock.put(R + 0x3E, 1, 2);
    mock.returns.insert(0x4F4F8, 0);
    let events = run(&mut mock).unwrap();
    assert!(events.is_empty());
    assert!(writes(&mock).is_empty());
    assert_eq!(
        calls(&mock),
        [
            (
                0x4F4F8,
                Call::Allocate4DA5C {
                    context: C,
                    record: R,
                    channel: 0,
                    selector: Some(0x80),
                }
            ),
            (
                0x4F50C,
                Call::Release4F2AC {
                    driver: D,
                    command: CMD
                }
            ),
        ]
    );
    assert_eq!(mock.get(R + 0x3A, 1), 0);
    assert_eq!(mock.ops.len(), 9);
}

#[test]
fn full_path_consumes_delay_slots_unsigned_min_and_final_entry_v0() {
    let mut mock = base(0);
    mock.put(DESC + 0x0C, 4, 0xFFFF_FFFF);
    let events = run(&mut mock).unwrap();
    let calls = calls(&mock);
    assert_eq!(calls.len(), 9);
    assert_eq!(
        calls[1],
        (
            0x4F5AC,
            Call::Command5_4F308 {
                driver: D,
                command: CMD
            }
        )
    );
    assert_eq!(
        calls[2],
        (
            0x4F5C0,
            Call::Command9_4E3F8 {
                driver: D,
                command: CMD,
                volume: 0x40,
            }
        )
    );
    assert_eq!(
        calls[3],
        (
            0x4F5D4,
            Call::Command8_4E354 {
                driver: D,
                command: CMD,
                pitch: 0x1000,
            }
        )
    );
    assert_eq!(
        calls.last(),
        Some(&(
            0x4F67C,
            Call::Requeue4D418 {
                queue: D + 0x20,
                command: CMD,
                delay: 0x99,
                entry_v0: 4,
            }
        ))
    );
    assert_eq!(mock.get(S + 0x44, 4), 0x100);
    assert_eq!(mock.get(S + 8, 4), 0);
    assert_eq!(mock.get(CMD, 2), 4);
    assert!(events.iter().any(|store| store.pc == 0x4F5B0));
    assert!(events.iter().any(|store| store.pc == 0x4F674));
}

#[test]
fn nested_mutations_are_visible_to_every_later_alias_and_channel_reload() {
    let mut mock = base(1);
    mock.hook_call(0x4F5AC, R + 0x3B, 1, 0x55);
    mock.hook_call(0x4F5C0, R + 0x24, 4, 0x2222);
    mock.hook_call(0x4F5D4, R + 0x3E, 1, 2);
    mock.hook_call(0x4F5D4, S + 0x50, 4, 0x8000_0000);
    mock.hook_call(0x4F5D4, S + 0x58, 4, 0x10);
    mock.hook_call(0x4F60C, S + 0x50, 4, 0x4000_0000);
    mock.hook_call(0x4F60C, S + 0x58, 4, 0x20);
    mock.hook_call(0x4F650, R + 0x3E, 1, 1);
    run(&mut mock).unwrap();
    let calls = calls(&mock);
    assert!(calls.contains(&(
        0x4F5C0,
        Call::Command9_4E3F8 {
            driver: D,
            command: CMD,
            volume: 0x55,
        }
    )));
    assert!(calls.contains(&(
        0x4F5D4,
        Call::Command8_4E354 {
            driver: D,
            command: CMD,
            pitch: 0x2222,
        }
    )));
    let loop_calls: Vec<_> = calls
        .iter()
        .filter(|(pc, _)| *pc == 0x4F60C || *pc == 0x4F630)
        .collect();
    assert_eq!(loop_calls.len(), 2);
    assert_eq!(
        loop_calls[0],
        &(
            0x4F60C,
            Call::LoopTarget4DD2C {
                voice: V0,
                target: 0x10,
            }
        )
    );
    assert_eq!(
        loop_calls[1],
        &(
            0x4F630,
            Call::LoopPoint4DCFC {
                voice: V0,
                target: 0x20,
            }
        )
    );
    assert!(!calls.iter().any(|(_, call)| matches!(
        call,
        Call::LoopTarget4DD2C { voice: V1, .. } | Call::LoopPoint4DCFC { voice: V1, .. }
    )));
}

#[test]
fn signed_multiplication_low_and_second_channel_cursor_match_mult_mflo() {
    let mut mock = base(1);
    mock.put(R + 0x3E, 1, 2);
    mock.put(S + 0x50, 4, 0x8000_0000);
    mock.put(S + 0x58, 4, 0x10);
    run(&mut mock).unwrap();
    let calls = calls(&mock);
    assert!(calls.contains(&(
        0x4F60C,
        Call::LoopTarget4DD2C {
            voice: V1,
            target: 0x8000_0010,
        }
    )));
    assert!(calls.contains(&(
        0x4F630,
        Call::LoopPoint4DCFC {
            voice: V1,
            target: 0x8000_0010,
        }
    )));
    assert!(calls.contains(&(
        0x4F650,
        Call::Voice4DDB0 {
            context: C,
            voice: V1,
            argument: 0x1234,
        }
    )));
}

#[test]
fn delay_slot_stores_precede_failed_calls_and_failed_allocation_has_none() {
    for (pc, store_pc) in [
        (0x4F5AC, 0x4F5B0),
        (0x4F5C0, 0x4F5C4),
        (0x4F5D4, 0x4F5D8),
        (0x4F67C, 0x4F674),
    ] {
        let mut success = base(1);
        run(&mut success).unwrap();
        let fail_at = success
            .ops
            .iter()
            .position(|op| matches!(op, Op::Call(at, _) if *at == pc))
            .unwrap();
        let mut mock = base(1);
        mock.fail_at = Some(fail_at);
        assert!(matches!(run(&mut mock), Err(Error::Call { pc: at, .. }) if at == pc));
        assert_eq!(writes(&mock).last().map(|row| row.0), Some(store_pc));
    }
}

#[test]
fn every_access_failure_preserves_exact_completed_operation_prefix() {
    for (scenario, expected_len) in [(0, 48), (1, 53), (2, 9)] {
        let make = || {
            let mut mock = base(if scenario == 0 { 1 } else { 0 });
            if scenario == 2 {
                mock.put(R + 0x3E, 1, 2);
                mock.returns.insert(0x4F4F8, 0);
            }
            mock
        };
        let mut success = make();
        run(&mut success).unwrap();
        let expected = success.ops.clone();
        assert_eq!(expected.len(), expected_len);
        for fail_at in 0..expected.len() {
            let mut mock = make();
            mock.fail_at = Some(fail_at);
            assert!(
                run(&mut mock).is_err(),
                "scenario {scenario} access {fail_at} unexpectedly passed"
            );
            assert_eq!(
                mock.ops,
                expected[..=fail_at],
                "scenario {scenario} prefix at access {fail_at}"
            );
        }
    }
}

#[test]
fn raw_usgam_words_anchor_all_nested_calls_and_tricky_delay_or_branch_sites() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    let anchors = [
        (0x4F4B8, 0x8ED3_000C),
        (0x4F4BC, 0x2402_0002),
        (0x4F4C0, 0x8E72_0018),
        (0x4F4C4, 0x9263_003A),
        (0x4F4C8, 0x8E70_0044),
        (0x4F4CC, 0x1062_006D),
        (0x4F4D4, 0x1460_0017),
        (0x4F4DC, 0x9262_003E),
        (0x4F4F0, 0x8EA4_0008),
        (0x4F4F4, 0x9267_003C),
        (0x4F4F8, 0x0C01_3697),
        (0x4F500, 0x1440_0006),
        (0x4F504, 0x2631_0001),
        (0x4F50C, 0x0C01_3CAB),
        (0x4F51C, 0x9262_003E),
        (0x4F530, 0x2402_0001),
        (0x4F534, 0xA262_003A),
        (0x4F57C, 0x8E03_000C),
        (0x4F584, 0x0066_102B),
        (0x4F590, 0x0060_3021),
        (0x4F594, 0x8E42_0008),
        (0x4F59C, 0xAE46_0044),
        (0x4F5A4, 0xAE42_0008),
        (0x4F5AC, 0x0C01_3CC2),
        (0x4F5B0, 0xA6C2_0000),
        (0x4F5B8, 0x9262_003B),
        (0x4F5C0, 0x0C01_38FE),
        (0x4F5C4, 0xAEC2_0004),
        (0x4F5CC, 0x8E62_0024),
        (0x4F5D4, 0x0C01_38D5),
        (0x4F5D8, 0xAEC2_0004),
        (0x4F5DC, 0x9262_003E),
        (0x4F5F0, 0x8E42_0050),
        (0x4F5F8, 0x0222_0018),
        (0x4F5FC, 0x8E90_0010),
        (0x4F600, 0x8E45_0058),
        (0x4F60C, 0x0C01_374B),
        (0x4F610, 0x00A8_2821),
        (0x4F614, 0x8E42_0050),
        (0x4F61C, 0x0222_0018),
        (0x4F620, 0x2694_0004),
        (0x4F628, 0x8E45_0058),
        (0x4F630, 0x0C01_373F),
        (0x4F634, 0x00A8_2821),
        (0x4F63C, 0x2405_1F1F),
        (0x4F640, 0x0C01_3757),
        (0x4F644, 0x2406_1FC8),
        (0x4F648, 0x8EA4_0008),
        (0x4F64C, 0x9666_0042),
        (0x4F650, 0x0C01_376C),
        (0x4F654, 0x0200_2821),
        (0x4F658, 0x9262_003E),
        (0x4F670, 0x2402_0004),
        (0x4F674, 0xA6C2_0000),
        (0x4F678, 0x8EA6_0058),
        (0x4F67C, 0x0C01_3506),
        (0x4F680, 0x02C0_2821),
    ];
    for (pc, expected) in anchors {
        let offset = usize::try_from(pc - 0xF800).unwrap();
        let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "raw word at {pc:05X}");
    }
}
