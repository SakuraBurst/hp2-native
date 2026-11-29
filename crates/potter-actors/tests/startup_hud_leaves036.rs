#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_hud_leaves::{
    Call, GenericOwner, execute_2c420, execute_2cc7c, execute_2ce08,
};

const GP: u32 = 0x0007_C918;
const CURRENT: u32 = 0x0007_DBD0;
const FLAGS: u32 = 0x0007_DC6C;
const HEALTH: u32 = 0x0008_4A7C;
const RESOURCE: u32 = 0x0008_034C;

const fn gp(offset: u32) -> u32 {
    GP + offset
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

fn r(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}

fn w(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

#[derive(Clone, Default)]
struct TestOwner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    mutate_calls: bool,
}

impl TestOwner {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for byte in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(byte)),
                value.wrapping_shr(u32::from(byte) * 8) as u8,
            );
        }
    }

    fn get(&self, address: u32, width: u8) -> u32 {
        let mut value = 0;
        for byte in 0..width {
            value |= u32::from(self.bytes[&address.wrapping_add(u32::from(byte))])
                .wrapping_shl(u32::from(byte) * 8);
        }
        value
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, width));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected read {pc:05X}")));
        }
        let mut value = 0;
        for byte in 0..width {
            let part = self
                .bytes
                .get(&address.wrapping_add(u32::from(byte)))
                .copied()
                .ok_or_else(|| {
                    ActorError::Range(format!(
                        "missing read {pc:05X}/{address:05X}/{width}, byte {byte}"
                    ))
                })?;
            value |= u32::from(part).wrapping_shl(u32::from(byte) * 8);
        }
        Ok(value)
    }

    fn fail_here(&self) -> bool {
        self.fail_at == Some(self.events.len() - 1)
    }
}

impl GenericOwner for TestOwner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(w(pc, address, width, value));
        if self.fail_here() {
            return Err(ActorError::Range(format!("injected write {pc:05X}")));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_here() {
            return Err(ActorError::Range(format!(
                "injected call {:05X}",
                call.pc()
            )));
        }
        if self.mutate_calls {
            match call {
                Call::Call1A340 { pc: 0x2CD30, .. } => self.put(gp(0xB64), 1, 0),
                Call::Call2C358 { .. } => {
                    let y = self.get(gp(0xB68), 2);
                    self.put(gp(0xB68), 2, y.wrapping_add(1));
                }
                _ => {}
            }
        }
        Ok(0xDEAD_BEEF)
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_us_gam_anchors_cover_arguments_delay_slots_widths_and_nested_calls() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x2C420, 0x27BD_FFE8),
        (0x2C424, 0x0080_4021),
        (0x2C428, 0x8FA4_0028),
        (0x2C42C, 0x8FA3_0030),
        (0x2C430, 0x10E0_0037),
        (0x2C438, 0x3062_0001),
        (0x2C43C, 0xA787_090C),
        (0x2C440, 0xA384_0914),
        (0x2C44C, 0xA382_093A),
        (0x2C454, 0x3062_0002),
        (0x2C458, 0xA380_093A),
        (0x2C468, 0xA382_093B),
        (0x2C474, 0xA380_093B),
        (0x2C478, 0x1480_000A),
        (0x2C47C, 0x3062_0004),
        (0x2C484, 0xA782_090C),
        (0x2C4C8, 0x8F82_0B30),
        (0x2C4D8, 0x8F82_0B34),
        (0x2C4DC, 0x8F83_0B38),
        (0x2C4E0, 0x8F84_0B3C),
        (0x2C4F0, 0xAF85_0924),
        (0x2C4F4, 0x8FA5_002C),
        (0x2C500, 0xAF86_0918),
        (0x2C504, 0xAF88_0920),
        (0x2C508, 0x0C00_B0D6),
        (0x2CC80, 0x8C42_DBD0),
        (0x2CC98, 0x8C42_DC6C),
        (0x2CCAC, 0x9382_0B65),
        (0x2CCC0, 0x8E10_DC68),
        (0x2CCC8, 0x2A02_0010),
        (0x2CCE4, 0x8C44_0088),
        (0x2CCE8, 0x0C00_68D0),
        (0x2CCEC, 0x2605_0012),
        (0x2CCF8, 0x8CC6_FA40),
        (0x2CCFC, 0x2605_0014),
        (0x2CD00, 0x0C00_B2B1),
        (0x2CD04, 0x0006_3303),
        (0x2CD08, 0x9383_0B64),
        (0x2CD24, 0x8C44_0038),
        (0x2CD28, 0x2462_FFFF),
        (0x2CD2C, 0xA382_0B64),
        (0x2CD30, 0x0C00_68D0),
        (0x2CD38, 0x9382_0B64),
        (0x2CD50, 0x94A2_1584),
        (0x2CD60, 0x9042_0000),
        (0x2CD70, 0x8C46_1B24),
        (0x2CD78, 0x0C00_B2B1),
        (0x2CD80, 0x9383_0B66),
        (0x2CD9C, 0x8C44_03E0),
        (0x2CDA4, 0xA382_0B66),
        (0x2CDB0, 0x9382_0B66),
        (0x2CE0C, 0x8CA5_DC6C),
        (0x2CE24, 0x8782_0B68),
        (0x2CE38, 0x8C44_4A7C),
        (0x2CE40, 0x0481_0002),
        (0x2CE44, 0x3403_8000),
        (0x2CE5C, 0x00A2_1024),
        (0x2CE68, 0x0064_1823),
        (0x2CE94, 0x2444_0001),
        (0x2CEBC, 0x2444_0003),
        (0x2CEC0, 0x9383_0B40),
        (0x2CED4, 0xA382_0B40),
        (0x2CED8, 0x9383_0B40),
        (0x2CEEC, 0xA382_0B40),
        (0x2CF08, 0x8C42_FA44),
        (0x2CF44, 0x0C00_AF10),
        (0x2CF58, 0x8C42_4A7C),
        (0x2CF74, 0x8C42_DC70),
        (0x2CF8C, 0x8C63_F940),
        (0x2CFAC, 0x9783_0B60),
        (0x2CFCC, 0x0C00_AF10),
        (0x2CFE8, 0x8C42_DC6C),
        (0x2D004, 0x8785_0B68),
        (0x2D018, 0x0C00_B108),
        (0x2D01C, 0x0205_2823),
        (0x2D028, 0x9385_0B40),
        (0x2D02C, 0x0C00_AEF1),
        (0x2D03C, 0x8785_0B68),
        (0x2D050, 0x0C00_B108),
        (0x2D058, 0x0C00_AEF9),
        (0x2D06C, 0x8F86_09F4),
        (0x2D084, 0x0C00_B108),
        (0x2D098, 0x9382_0B40),
        (0x2D0A0, 0x0C00_AEF1),
        (0x2D0AC, 0x8F86_09F0),
        (0x2D0CC, 0x0C00_AEF9),
        (0x2D0D4, 0x0C00_AF17),
        (0x2D0DC, 0x9782_0B62),
        (0x2D0F8, 0x0C00_AF10),
        (0x2D104, 0x8C84_FB38),
        (0x2D108, 0x0C00_AF05),
        (0x2D10C, 0x0004_2303),
        (0x2D114, 0x8F86_09FC),
        (0x2D12C, 0x0C00_B108),
        (0x2D134, 0x0C00_AF0D),
        (0x2D140, 0x8F86_0A00),
        (0x2D158, 0x0C00_B108),
        (0x2D160, 0x0C00_AF17),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}

#[test]
fn c420_has_exact_store_order_stack_arguments_and_color_override() {
    let mut owner = TestOwner::default();
    owner.put(gp(0xB30), 4, 1);
    owner.put(gp(0xB34), 4, 0x1122_3344);
    owner.put(gp(0xB38), 4, 0x5566_7788);
    owner.put(gp(0xB3C), 4, 0x99AA_BBCC);
    execute_2c420(
        &mut owner,
        [
            0xFFFF_FFF0,
            0x8000_0010,
            0xCAFE_BABE,
            0x1_007F,
            0,
            0x8765_4321,
            7,
            0x1234_5678,
        ],
    )
    .unwrap();
    assert_eq!(
        owner.events,
        [
            w(0x2C43C, gp(0x90C), 2, 0x1_007F),
            w(0x2C440, gp(0x914), 1, 0),
            w(0x2C44C, gp(0x93A), 1, 1),
            w(0x2C468, gp(0x93B), 1, 1),
            w(0x2C484, gp(0x90C), 2, 0xFF),
            w(0x2C48C, gp(0x929), 1, 1),
            w(0x2C490, gp(0x934), 4, 0x1_007F),
            w(0x2C494, gp(0x930), 4, 0x1_007F),
            w(0x2C498, gp(0x92C), 4, 0x1_007F),
            w(0x2C4BC, gp(0x934), 4, 0xFF),
            w(0x2C4C0, gp(0x930), 4, 0xFF),
            w(0x2C4C4, gp(0x92C), 4, 0xFF),
            r(0x2C4C8, gp(0xB30), 4),
            r(0x2C4D8, gp(0xB34), 4),
            r(0x2C4DC, gp(0xB38), 4),
            r(0x2C4E0, gp(0xB3C), 4),
            w(0x2C4E4, gp(0x92C), 4, 0x1122_3344),
            w(0x2C4E8, gp(0x930), 4, 0x5566_7788),
            w(0x2C4EC, gp(0x934), 4, 0x99AA_BBCC),
            w(0x2C4F0, gp(0x924), 4, 0x8000_0010),
            w(0x2C500, gp(0x918), 4, 0xCAFE_BABE),
            w(0x2C504, gp(0x920), 4, 0xFFFF_FFF0),
            Event::Call(Call::Call2C358 {
                pc: 0x2C508,
                args: [0x7D224, 0x8765_4321, 0xCAFE_BABE, 0x1_007F],
            }),
        ]
    );

    let mut skipped = TestOwner::default();
    execute_2c420(&mut skipped, [1, 2, 3, 0, 4, 5, 6, 7]).unwrap();
    assert!(skipped.events.is_empty());
}

#[test]
fn c420_zero_flag_stores_use_their_own_source_pcs() {
    let mut owner = TestOwner::default();
    owner.put(gp(0xB30), 4, 0);
    execute_2c420(&mut owner, [1, 2, 3, 4, 9, 6, 0, 0]).unwrap();
    assert_eq!(owner.events[2], w(0x2C458, gp(0x93A), 1, 0));
    assert_eq!(owner.events[3], w(0x2C474, gp(0x93B), 1, 0));
    assert_eq!(owner.events[4], w(0x2C4A4, gp(0x929), 1, 0));
    assert_eq!(
        owner.events.last(),
        Some(&Event::Call(Call::Call2C358 {
            pc: 0x2C508,
            args: [0x7D224, 6, 3, 4],
        }))
    );
}

fn cc7c_owner() -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(CURRENT, 4, 0);
    owner.put(FLAGS, 4, 0x800);
    owner.put(gp(0xB65), 1, 1);
    owner.put(0x7DC68, 4, 0x8000_0000);
    owner.put(RESOURCE, 4, 0x9000);
    owner.put(0x9088, 4, 0x1111_2222);
    owner.put(0x7FA40, 4, 0xFFFF_8000);
    owner.put(gp(0xB64), 1, 9);
    owner.put(0x9038, 4, 0x3333_4444);
    owner.put(gp(0xB66), 1, 9);
    owner.put(0x93E0, 4, 0x5555_6666);
    owner.put(0x844C4, 2, 2);
    owner.put(0x7CE56, 1, 1);
    owner.put(0x84A68, 4, 0x8000_0000);
    owner
}

#[test]
fn cc7c_full_route_preserves_signed_args_decrement_and_language_reads() {
    let mut owner = cc7c_owner();
    execute_2cc7c(&mut owner).unwrap();
    assert_eq!(
        owner.events,
        [
            r(0x2CC80, CURRENT, 4),
            r(0x2CC98, FLAGS, 4),
            r(0x2CCAC, gp(0xB65), 1),
            r(0x2CCC0, 0x7DC68, 4),
            r(0x2CCDC, RESOURCE, 4),
            r(0x2CCE4, 0x9088, 4),
            Event::Call(Call::Call1A340 {
                pc: 0x2CCE8,
                args: [0x1111_2222, 0x22]
            }),
            r(0x2CCF8, 0x7FA40, 4),
            Event::Call(Call::Call2CAC4 {
                pc: 0x2CD00,
                args: [0xE0, 0x24, 0xFFFF_FFF8]
            }),
            r(0x2CD08, gp(0xB64), 1),
            r(0x2CD1C, RESOURCE, 4),
            r(0x2CD24, 0x9038, 4),
            w(0x2CD2C, gp(0xB64), 1, 8),
            Event::Call(Call::Call1A340 {
                pc: 0x2CD30,
                args: [0x3333_4444, 0xC6]
            }),
            r(0x2CD38, gp(0xB64), 1),
            r(0x2CD50, 0x844C4, 2),
            r(0x2CD60, 0x7CE56, 1),
            r(0x2CD70, 0x84A68, 4),
            Event::Call(Call::Call2CAC4 {
                pc: 0x2CD78,
                args: [0xE0, 0xC8, 0xFFF8_0000]
            }),
            r(0x2CD80, gp(0xB66), 1),
            r(0x2CD94, RESOURCE, 4),
            r(0x2CD9C, 0x93E0, 4),
            w(0x2CDA4, gp(0xB66), 1, 8),
            Event::Call(Call::Call1A340 {
                pc: 0x2CDA8,
                args: [0x5555_6666, 0xC6]
            }),
            r(0x2CDB0, gp(0xB66), 1),
            r(0x2CDC8, 0x844C4, 2),
            r(0x2CDD8, 0x7CE56, 1),
            r(0x2CDE8, 0x84A68, 4),
            Event::Call(Call::Call2CAC4 {
                pc: 0x2CDF0,
                args: [0xE0, 0xC8, 0xFFF8_0000]
            }),
        ]
    );
}

#[test]
fn cc7c_condition_uses_counter_reloaded_after_mutating_nested_call() {
    let mut owner = TestOwner::default();
    owner.put(CURRENT, 4, 0);
    owner.put(FLAGS, 4, 0x800);
    owner.put(gp(0xB65), 1, 0);
    owner.put(gp(0xB64), 1, 9);
    owner.put(RESOURCE, 4, 0x9000);
    owner.put(0x9038, 4, 0x1234_5678);
    owner.put(gp(0xB66), 1, 0);
    owner.mutate_calls = true;
    execute_2cc7c(&mut owner).unwrap();
    assert_eq!(owner.get(gp(0xB64), 1), 0);
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Read(0x2CD50, ..)))
    );
    assert_eq!(
        &owner.events[6..9],
        &[
            w(0x2CD2C, gp(0xB64), 1, 8),
            Event::Call(Call::Call1A340 {
                pc: 0x2CD30,
                args: [0x1234_5678, 0xC6]
            }),
            r(0x2CD38, gp(0xB64), 1),
        ]
    );
}

fn ce08_owner(alternate: bool) -> TestOwner {
    let mut owner = TestOwner::default();
    owner.put(FLAGS, 4, 0x1000 | if alternate { 0x1_0000 } else { 0 });
    owner.put(gp(0xB68), 2, 0x8000);
    owner.put(HEALTH, 4, 0x8000_0000);
    owner.put(gp(0xB40), 1, 0);
    owner.put(CURRENT, 4, 1);
    owner.put(gp(0x9F4), 4, 0x1111);
    owner.put(gp(0x9F0), 4, 0x2222);
    owner.put(gp(0xB62), 2, 4);
    owner.put(0x7FB38, 4, 0x8000_0000);
    owner.put(gp(0x9FC), 4, 0x3333);
    owner.put(gp(0xA00), 4, 0x4444);
    owner.put(gp(0xB30), 4, 0);
    owner
}

#[test]
fn ce08_signed_y_and_health_reach_internal_calls_with_exact_arguments() {
    let mut owner = ce08_owner(false);
    execute_2ce08(&mut owner).unwrap();
    assert_eq!(owner.events[4], w(0x2CEEC, gp(0xB40), 1, 1));
    let sprite_calls: Vec<Call> = owner
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Call(call @ Call::Call2C358 { .. }) => Some(*call),
            _ => None,
        })
        .collect();
    assert_eq!(sprite_calls.len(), 2);
    assert_eq!(
        sprite_calls[0],
        Call::Call2C358 {
            pc: 0x2C508,
            args: [0x7D224, 0, 0, 0x7F]
        }
    );
    assert_eq!(
        sprite_calls[1],
        Call::Call2C358 {
            pc: 0x2C508,
            args: [0x7D224, 0, 1, 0x7F]
        }
    );
    assert!(owner.events.contains(&w(0x2C4F0, gp(0x924), 4, 0x8010)));
    assert!(owner.events.contains(&Event::Call(Call::Call2BBC4 {
        pc: 0x2D02C,
        args: [0, 1, 0, 0],
    })));
    assert_eq!(
        owner.events.last(),
        Some(&Event::Call(Call::Call2BC5C { pc: 0x2D160 }))
    );
}

#[test]
fn ce08_alternate_route_reloads_y_after_mutating_sprite_calls() {
    let mut owner = ce08_owner(true);
    owner.mutate_calls = true;
    execute_2ce08(&mut owner).unwrap();
    let y_stores: Vec<u32> = owner
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Write(0x2C4F0, address, 4, value) if *address == gp(0x924) => Some(*value),
            _ => None,
        })
        .collect();
    assert_eq!(y_stores, [0x8010, 0x800F, 0x800E, 0x800D]);
    assert!(owner.events.contains(&Event::Call(Call::Call2BBC4 {
        pc: 0x2D0A0,
        args: [0, 0, 0x40u32.wrapping_sub(1), 0],
    })));
    assert!(owner.events.contains(&Event::Call(Call::Call2BC40 {
        pc: 0x2D0F8,
        args: [0xFF, 0x40, 0x40],
    })));
    assert!(owner.events.contains(&Event::Call(Call::Call2BC14 {
        pc: 0x2D108,
        a0: 0xFFF8_0000,
    })));
}

#[test]
fn optional_flash_branches_keep_unsigned_delay_values_and_signed_gates() {
    let mut owner = ce08_owner(false);
    owner.put(CURRENT, 4, 0);
    owner.put(0x7FA44, 4, 1);
    owner.put(0x7DC70, 4, 0xABCD);
    owner.put(0x7D4F5, 1, 0xFF);
    execute_2ce08(&mut owner).unwrap();
    assert!(owner.events.contains(&Event::Call(Call::Call2BC40 {
        pc: 0x2CF44,
        args: [0xFFFF_FE82, 0x17F, 0x27E],
    })));

    let mut owner = ce08_owner(false);
    owner.put(CURRENT, 4, 0);
    owner.put(0x7FA44, 4, 0);
    owner.put(HEALTH, 4, 0x1000);
    owner.put(0x7DC70, 4, 4);
    execute_2ce08(&mut owner).unwrap();
    assert!(owner.events.contains(&Event::Call(Call::Call2BC40 {
        pc: 0x2CFCC,
        args: [0xFF; 3],
    })));
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Read(0x2CF8C, ..)))
    );
}

#[test]
fn missing_partial_input_preserves_prefix_and_does_not_call_renderer() {
    let mut owner = TestOwner::default();
    owner.put(CURRENT, 4, 0);
    owner.put(FLAGS, 4, 0x800);
    owner.put(gp(0xB65), 1, 1);
    owner.put(0x7DC68, 4, 16);
    owner.put(RESOURCE, 1, 0x34);
    let error = execute_2cc7c(&mut owner).unwrap_err();
    assert!(matches!(error, ActorError::Range(message) if message.contains("byte 1")));
    assert_eq!(owner.events.len(), 5);
    assert!(owner.completed_writes.is_empty());
}

fn check_failure_prefix(
    base: &TestOwner,
    execute: fn(&mut TestOwner) -> Result<(), ActorError>,
) -> usize {
    let mut reference = base.clone();
    execute(&mut reference).unwrap();
    let expected = reference.events;
    for index in 0..expected.len() {
        let mut owner = base.clone();
        owner.fail_at = Some(index);
        assert!(
            execute(&mut owner).is_err(),
            "operation {index} unexpectedly succeeded"
        );
        assert_eq!(owner.events, expected[..=index], "attempted prefix {index}");
        let completed: Vec<Event> = expected[..index]
            .iter()
            .copied()
            .filter(|event| matches!(event, Event::Write(..)))
            .collect();
        assert_eq!(
            owner.completed_writes, completed,
            "completed writes {index}"
        );
    }
    expected.len()
}

#[test]
fn every_reached_read_write_and_nested_failure_preserves_exact_prefix() {
    let c420 = {
        let mut owner = TestOwner::default();
        owner.put(gp(0xB30), 4, 0);
        owner
    };
    let c420_count = check_failure_prefix(&c420, |owner| {
        execute_2c420(owner, [1, 2, 3, 4, 0, 5, 7, 0])
    });
    assert_eq!(c420_count, 17);

    let cc7c_count = check_failure_prefix(&cc7c_owner(), execute_2cc7c);
    assert_eq!(cc7c_count, 29);

    let ce08_count = check_failure_prefix(&ce08_owner(true), execute_2ce08);
    assert_eq!(ce08_count, 82);
}
