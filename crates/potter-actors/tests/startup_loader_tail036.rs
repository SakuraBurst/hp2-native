#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_loader_tail;

use startup_loader_tail::{Call, GenericOwner, execute};

const RESOURCE: u32 = 0x0007_E51C;
const SECOND_ARGUMENT: u32 = 0x0007_F1D0;
const MODE: u32 = 0x0007_DBB8;
const FADE_BYTE: u32 = 0x0007_F3C0;
const FONT_RESULT: u32 = 0x89AB_CDEF;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Store {
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(Store),
    Call(Call),
}

#[derive(Default)]
struct Fixture {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    attempted_calls: Vec<Call>,
    fail_call_pc: Option<u32>,
    fail_write_pc: Option<u32>,
    alias_mutations: bool,
}

impl Fixture {
    fn new(mode: u32, fade: u8) -> Self {
        let mut fixture = Self::default();
        fixture.put(MODE, 4, mode);
        fixture.put(FADE_BYTE, 1, u32::from(fade));
        fixture.put(SECOND_ARGUMENT, 4, 0x1020_3040);
        fixture
    }

    fn put(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(index)),
                value.wrapping_shr(u32::from(index) * 8) as u8,
            );
        }
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, width));
        let mut value = 0;
        for index in 0..width {
            let byte = self
                .bytes
                .get(&address.wrapping_add(u32::from(index)))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!(
                        "missing read {pc:05X}/{address:05X}/{width}, byte {index}"
                    ))
                })?;
            value |= u32::from(byte).wrapping_shl(u32::from(index) * 8);
        }
        Ok(value)
    }

    fn word(&self, address: u32) -> u32 {
        (0..4)
            .map(|index| u32::from(self.bytes[&(address + index)]).wrapping_shl(index * 8))
            .sum()
    }
}

impl GenericOwner for Fixture {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_write_pc == Some(pc) {
            return Err(ActorError::Range(format!("injected write {pc:05X}")));
        }
        self.events.push(Event::Write(Store {
            pc,
            address,
            width,
            value,
        }));
        self.put(address, width, value);
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.attempted_calls.push(call);
        if self.fail_call_pc == Some(call.pc()) {
            return Err(ActorError::Range(format!(
                "injected call {:05X}",
                call.pc()
            )));
        }
        if self.alias_mutations {
            match call {
                Call::Call3BFA0 { .. } => {
                    self.put(RESOURCE, 4, 0xA0A1_A2A3);
                    self.put(SECOND_ARGUMENT, 4, 0xB0B1_B2B3);
                }
                Call::Call1BECC { .. } => self.put(RESOURCE, 4, 0xC0C1_C2C3),
                Call::Call1EC34 { .. } => {
                    self.put(MODE, 4, 3);
                    self.put(FADE_BYTE, 1, 0xA5);
                }
                _ => {}
            }
        }
        self.events.push(Event::Call(call));
        Ok(if matches!(call, Call::Call1081C { .. }) {
            FONT_RESULT
        } else {
            0xDEAD_BEEF
        })
    }
}

const fn store(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(Store {
        pc,
        address,
        width,
        value,
    })
}

const fn read(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}

fn calls(fixture: &Fixture) -> Vec<Call> {
    fixture
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Call(call) => Some(*call),
            _ => None,
        })
        .collect()
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_binary_anchors_cover_every_tail_instruction() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x27FA8, 0x3C010008),
        (0x27FAC, 0xAC22E51C),
        (0x27FB0, 0x3C010008),
        (0x27FB4, 0xAC20E160),
        (0x27FB8, 0x0C004207),
        (0x27FBC, 0x00000000),
        (0x27FC0, 0x3C040008),
        (0x27FC4, 0x8C84E51C),
        (0x27FC8, 0x3C010008),
        (0x27FCC, 0xAC22DBCC),
        (0x27FD0, 0x3C010008),
        (0x27FD4, 0xA0200224),
        (0x27FD8, 0x1080000F),
        (0x27FDC, 0x00000000),
        (0x27FE0, 0x0C00EFE8),
        (0x27FE4, 0x00000000),
        (0x27FE8, 0x3C040008),
        (0x27FEC, 0x8C84E51C),
        (0x27FF0, 0x3C050008),
        (0x27FF4, 0x8CA5F1D0),
        (0x27FF8, 0x0C006FB3),
        (0x27FFC, 0x00000000),
        (0x28000, 0x3C040008),
        (0x28004, 0x8C84E51C),
        (0x28008, 0x0C009307),
        (0x2800C, 0x00000000),
        (0x28010, 0x0C00E2B3),
        (0x28014, 0x00000000),
        (0x28018, 0x3C010008),
        (0x2801C, 0xAC20DC68),
        (0x28020, 0x3C010008),
        (0x28024, 0xAC20DC64),
        (0x28028, 0x0C004B55),
        (0x2802C, 0x00000000),
        (0x28030, 0x0C00B1F2),
        (0x28034, 0x00000000),
        (0x28038, 0x0C007B0D),
        (0x2803C, 0x00000000),
        (0x28040, 0x3C020008),
        (0x28044, 0x8C42DBB8),
        (0x28048, 0x00000000),
        (0x2804C, 0x2442FFFE),
        (0x28050, 0x2C420002),
        (0x28054, 0x10400009),
        (0x28058, 0x00000000),
        (0x2805C, 0x3C020008),
        (0x28060, 0x9042F3C0),
        (0x28064, 0x00000000),
        (0x28068, 0x10400002),
        (0x2806C, 0x24040002),
        (0x28070, 0x24040010),
        (0x28074, 0x0C009D74),
        (0x28078, 0x00000000),
        (0x2807C, 0x3C010008),
        (0x28080, 0xAC20DFF8),
        (0x28084, 0x3C010008),
        (0x28088, 0xA020F3C0),
        (0x2808C, 0x3C010008),
        (0x28090, 0xA02003FC),
        (0x28094, 0x3C010008),
        (0x28098, 0xA420F778),
        (0x2809C, 0x8FBF0010),
        (0x280A0, 0x00000000),
        (0x280A4, 0x03E00008),
        (0x280A8, 0x27BD0018),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "PC {pc:05X}");
    }
}

#[test]
fn null_resource_skips_only_the_selected_resource_calls() {
    let mut fixture = Fixture::new(0, 0);
    execute(&mut fixture, 0).unwrap();
    assert_eq!(
        fixture.events,
        [
            store(0x27FAC, RESOURCE, 4, 0),
            store(0x27FB4, 0x7E160, 4, 0),
            Event::Call(Call::Call1081C { pc: 0x27FB8 }),
            read(0x27FC4, RESOURCE, 4),
            store(0x27FCC, 0x7DBCC, 4, FONT_RESULT),
            store(0x27FD4, 0x80224, 1, 0),
            store(0x2801C, 0x7DC68, 4, 0),
            store(0x28024, 0x7DC64, 4, 0),
            Event::Call(Call::Call12D54 { pc: 0x28028 }),
            Event::Call(Call::Call2C7C8 { pc: 0x28030 }),
            Event::Call(Call::Call1EC34 { pc: 0x28038 }),
            read(0x28044, MODE, 4),
            store(0x28080, 0x7DFF8, 4, 0),
            store(0x28088, FADE_BYTE, 1, 0),
            store(0x28090, 0x803FC, 1, 0),
            store(0x28098, 0x7F778, 2, 0),
        ]
    );
    assert_eq!(fixture.word(0x7DBCC), FONT_RESULT);
}

#[test]
fn nonnull_resource_preserves_selected_call_and_reload_order() {
    let mut fixture = Fixture::new(0, 0);
    execute(&mut fixture, 0x1122_3344).unwrap();
    assert_eq!(
        calls(&fixture),
        [
            Call::Call1081C { pc: 0x27FB8 },
            Call::Call3BFA0 {
                pc: 0x27FE0,
                resource: 0x1122_3344,
            },
            Call::Call1BECC {
                pc: 0x27FF8,
                args: [0x1122_3344, 0x1020_3040],
            },
            Call::Call24C1C { pc: 0x28008 },
            Call::Call38ACC { pc: 0x28010 },
            Call::Call12D54 { pc: 0x28028 },
            Call::Call2C7C8 { pc: 0x28030 },
            Call::Call1EC34 { pc: 0x28038 },
        ]
    );
    let selected = fixture
        .events
        .iter()
        .copied()
        .filter(|event| {
            matches!(
                event,
                Event::Call(Call::Call3BFA0 { .. })
                    | Event::Call(Call::Call1BECC { .. })
                    | Event::Call(Call::Call24C1C { .. })
                    | Event::Call(Call::Call38ACC { .. })
                    | Event::Read(0x27FEC | 0x27FF4 | 0x28004, _, _)
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        selected,
        [
            Event::Call(Call::Call3BFA0 {
                pc: 0x27FE0,
                resource: 0x1122_3344,
            }),
            read(0x27FEC, RESOURCE, 4),
            read(0x27FF4, SECOND_ARGUMENT, 4),
            Event::Call(Call::Call1BECC {
                pc: 0x27FF8,
                args: [0x1122_3344, 0x1020_3040],
            }),
            read(0x28004, RESOURCE, 4),
            Event::Call(Call::Call24C1C { pc: 0x28008 }),
            Event::Call(Call::Call38ACC { pc: 0x28010 }),
        ]
    );
}

#[test]
fn every_mode_and_fade_byte_selects_exactly_the_source_gate() {
    for mode in [0, 1, 2, 3, 4, 5, 0x8000_0002, u32::MAX] {
        for fade in [0, 1, 0xFF] {
            let mut fixture = Fixture::new(mode, fade);
            execute(&mut fixture, 0).unwrap();
            let fade_calls = calls(&fixture)
                .into_iter()
                .filter(|call| matches!(call, Call::Call275D0 { .. }))
                .collect::<Vec<_>>();
            if matches!(mode, 2 | 3) {
                assert_eq!(
                    fade_calls,
                    [Call::Call275D0 {
                        pc: 0x28074,
                        fade_steps: if fade == 0 { 2 } else { 16 },
                    }],
                    "mode {mode:08X}, fade {fade:02X}"
                );
                assert!(fixture.events.contains(&read(0x28060, FADE_BYTE, 1)));
            } else {
                assert!(fade_calls.is_empty(), "mode {mode:08X}");
                assert!(!fixture.events.contains(&read(0x28060, FADE_BYTE, 1)));
            }
            assert_eq!(fixture.bytes[&FADE_BYTE], 0);
        }
    }
}

#[test]
fn callee_alias_mutations_are_observed_by_every_later_load() {
    let mut fixture = Fixture::new(0, 0);
    fixture.alias_mutations = true;
    execute(&mut fixture, 0x0102_0304).unwrap();
    assert!(fixture.events.contains(&Event::Call(Call::Call3BFA0 {
        pc: 0x27FE0,
        resource: 0x0102_0304,
    })));
    assert!(fixture.events.contains(&Event::Call(Call::Call1BECC {
        pc: 0x27FF8,
        args: [0xA0A1_A2A3, 0xB0B1_B2B3],
    })));
    assert_eq!(fixture.word(RESOURCE), 0xC0C1_C2C3);
    assert!(fixture.events.contains(&read(0x28004, RESOURCE, 4)));
    assert!(fixture.events.contains(&read(0x28044, MODE, 4)));
    assert!(fixture.events.contains(&read(0x28060, FADE_BYTE, 1)));
    assert!(fixture.events.contains(&Event::Call(Call::Call275D0 {
        pc: 0x28074,
        fade_steps: 16,
    })));
}

#[test]
fn each_failed_call_keeps_exact_completed_prefix_and_no_after_writes() {
    let mut baseline = Fixture::new(2, 1);
    execute(&mut baseline, 0x1122_3344).unwrap();
    let call_pcs = calls(&baseline)
        .into_iter()
        .map(Call::pc)
        .collect::<Vec<_>>();
    assert_eq!(call_pcs.len(), 9);

    for (call_index, pc) in call_pcs.into_iter().enumerate() {
        let mut fixture = Fixture::new(2, 1);
        fixture.fail_call_pc = Some(pc);
        assert!(execute(&mut fixture, 0x1122_3344).is_err(), "PC {pc:05X}");
        let failed_index = baseline
            .events
            .iter()
            .position(|event| matches!(event, Event::Call(call) if call.pc() == pc))
            .unwrap();
        assert_eq!(
            fixture.events,
            baseline.events[..failed_index],
            "PC {pc:05X}"
        );
        assert_eq!(fixture.attempted_calls.len(), call_index + 1);
        assert_eq!(
            fixture.attempted_calls.last().map(|call| call.pc()),
            Some(pc)
        );
        assert!(!fixture.events.contains(&store(0x28098, 0x7F778, 2, 0)));
    }
}

#[test]
fn failed_store_does_not_run_the_following_call() {
    let mut fixture = Fixture::new(0, 0);
    fixture.fail_write_pc = Some(0x27FCC);
    assert!(execute(&mut fixture, 0).is_err());
    assert_eq!(
        fixture.events,
        [
            store(0x27FAC, RESOURCE, 4, 0),
            store(0x27FB4, 0x7E160, 4, 0),
            Event::Call(Call::Call1081C { pc: 0x27FB8 }),
            read(0x27FC4, RESOURCE, 4),
        ]
    );
    assert_eq!(fixture.attempted_calls.len(), 1);
}
