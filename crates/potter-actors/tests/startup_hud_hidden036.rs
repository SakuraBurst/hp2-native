#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;

use hp2_potter_actors::startup_hud_hidden;

use startup_hud_hidden::{Call, GenericOwner, execute};

const GP: u32 = 0x0007_C918;
const CURRENT: u32 = 0x0007_DBD0;
const UI_VALUE: u32 = 0x0007_DC68;
const FLAGS: u32 = 0x0007_DC6C;
const RESOURCE: u32 = 0x0008_034C;
const ENTRY_SP: u32 = 0x8000_1000;
const STACK: u32 = ENTRY_SP - 0x58;

const fn gp(offset: u32) -> u32 {
    GP + offset
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Store {
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
}

#[derive(Default)]
struct Fixture {
    bytes: BTreeMap<u32, u8>,
    stores: Vec<Store>,
    calls: Vec<Call>,
    reads: Vec<(u32, u32, u8)>,
    fail_write_pc: Option<u32>,
    fail_call_pc: Option<u32>,
    live_alias: bool,
    signed_draw: bool,
}

impl Fixture {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(index)),
                value.wrapping_shr(u32::from(index) * 8) as u8,
            );
        }
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.reads.push((pc, address, width));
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
}

impl GenericOwner for Fixture {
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
        if self.fail_write_pc == Some(pc) {
            return Err(ActorError::Range(format!("injected write {pc:05X}")));
        }
        assert!(matches!(width, 1 | 2 | 4));
        self.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        self.put(address, width, value);
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        if self.fail_call_pc == Some(call.pc()) {
            return Err(ActorError::Range(format!(
                "injected call {:05X}",
                call.pc()
            )));
        }
        if self.live_alias && call.pc() == 0x2D52C {
            self.put(gp(0xB7A), 2, 7);
            self.put(UI_VALUE, 4, 0x200);
        }
        if self.signed_draw && call.pc() == 0x2D4F8 {
            self.put(gp(0xB7A), 2, 0xFFFF);
            self.put(gp(0xB78), 2, 80);
            self.put(gp(0xB7C), 2, 80);
            self.put(gp(0xB6C), 2, 80);
        }
        self.calls.push(call);
        Ok(0xDEAD_BEEF)
    }
}

fn seed_fades(fixture: &mut Fixture, value: u32, step: u32) {
    for offset in [0xB6C, 0xB7C, 0xB7A, 0xB78] {
        fixture.put(gp(offset), 2, value);
    }
    for offset in [0xB9A, 0xBA2, 0xBA1, 0xBA0] {
        fixture.put(gp(offset), 1, step);
    }
    for address in [0x7FA54, 0x7FA5C, 0x7FA58] {
        fixture.put(address, 4, 0);
    }
}

fn draw_fixture() -> Fixture {
    let mut fixture = Fixture::default();
    fixture.put(CURRENT, 4, 0);
    fixture.put(FLAGS, 4, 0);
    fixture.put(UI_VALUE, 4, 0x100);
    seed_fades(&mut fixture, 0, 0);
    for (address, value) in [
        (0x7FA50, 0x3000),
        (0x7FA4C, 0x2000),
        (0x7FA48, 0x1000),
        (0x84850, 0x4000),
    ] {
        fixture.put(address, 4, value);
    }
    fixture
}

fn text_fixture(number: u32) -> Fixture {
    let mut fixture = Fixture::default();
    fixture.put(CURRENT, 4, 0);
    fixture.put(FLAGS, 4, 0x20_0000);
    fixture.put(UI_VALUE, 4, 0x20);
    seed_fades(&mut fixture, 80, 16);
    fixture.put(RESOURCE, 4, 0x9000);
    fixture.put(0x7FA40, 4, number);
    fixture.put(0x7FA90, 4, 0x4000);
    for (address, value) in [
        (0x9038, 0xA038),
        (0x9088, 0xA088),
        (0x90D0, 0xA0D0),
        (0x90CC, 0xA0CC),
    ] {
        fixture.put(address, 4, value);
    }
    fixture
}

fn store(pc: u32, address: u32, width: u8, value: u32) -> Store {
    Store {
        pc,
        address,
        width,
        value,
    }
}

#[test]
fn early_current_exit_has_no_frame_or_nested_effects() {
    let mut fixture = Fixture::default();
    fixture.put(CURRENT, 4, 1);
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert!(fixture.stores.is_empty());
    assert!(fixture.calls.is_empty());
    assert_eq!(fixture.reads, vec![(0x2D1F8, CURRENT, 4)]);
}

#[test]
fn reaching_draw_route_has_exact_call_order_and_consumed_arguments() {
    let mut fixture = draw_fixture();
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert_eq!(
        fixture.calls,
        vec![
            Call::Call2CC7C { pc: 0x2D4F8 },
            Call::Call2C918 {
                pc: 0x2D52C,
                args: [0x112, 0x112, 3],
            },
            Call::Call2C420 {
                pc: 0x2D558,
                args: [0xF2, 0x100, 0x20, 0x7F, 0, 0, 0],
            },
            Call::Call2C918 {
                pc: 0x2D58C,
                args: [0x112, 0x112, 2],
            },
            Call::Call2C420 {
                pc: 0x2D5B8,
                args: [0xF2, 0x100, 0x1F, 0x7F, 0, 0, 0],
            },
            Call::Call2C918 {
                pc: 0x2D5EC,
                args: [0x100, 0x112, 1],
            },
            Call::Call2C420 {
                pc: 0x2D618,
                args: [0xE0, 0x100, 0x1E, 0x7F, 0, 0, 0],
            },
            Call::Call2C918 {
                pc: 0x2D668,
                args: [0x100, 0x112, 4],
            },
            Call::Call2C420 {
                pc: 0x2D694,
                args: [0xE0, 0x100, 2, 0x7F, 0, 0, 0],
            },
        ]
    );
    assert_eq!(fixture.stores.len(), 22);
    assert!(fixture.stores.contains(&store(0x2D54C, STACK + 0x10, 4, 0)));
    assert!(fixture.stores.contains(&store(0x2D550, STACK + 0x14, 4, 0)));
    assert!(fixture.stores.contains(&store(0x2D554, STACK + 0x18, 4, 0)));
    assert!(fixture.stores.contains(&store(0x2D64C, 0x7E458, 4, 0x4000)));
}

#[test]
fn numeric_call_result_is_ignored_and_sprite_reloads_live_aliases() {
    let mut fixture = draw_fixture();
    fixture.live_alias = true;
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert!(fixture.calls.contains(&Call::Call2C420 {
        pc: 0x2D558,
        args: [0xF2, 0x1F9, 0x20, 0x7F, 0, 0, 0],
    }));
    assert!(fixture.reads.contains(&(0x2D53C, gp(0xB7A), 2)));
    assert!(fixture.reads.contains(&(0x2D544, UI_VALUE, 4)));
}

#[test]
fn signed_halfword_draw_input_wraps_adjustment_and_sprite_position() {
    let mut fixture = draw_fixture();
    fixture.signed_draw = true;
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert!(fixture.calls.contains(&Call::Call2C918 {
        pc: 0x2D52C,
        args: [0x112, 0x113, 3],
    }));
    assert!(fixture.calls.contains(&Call::Call2C420 {
        pc: 0x2D558,
        args: [0xF2, 0x101, 0x20, 0x7F, 0, 0, 0],
    }));
}

#[test]
fn fade_clamps_both_bounds_and_respects_step_limits() {
    let mut fixture = Fixture::default();
    fixture.put(CURRENT, 4, 0);
    fixture.put(FLAGS, 4, 0x200);
    seed_fades(&mut fixture, 80, 16);
    fixture.put(gp(0xB6C), 2, 0);
    fixture.fail_call_pc = Some(0x2D4F8);
    assert!(execute(&mut fixture, ENTRY_SP).is_err());
    assert!(fixture.calls.is_empty());
    for expected in [
        store(0x2D22C, gp(0xB54), 4, 4),
        store(0x2D244, gp(0xB54), 4, 3),
        store(0x2D268, gp(0xB9A), 1, 15),
        store(0x2D27C, gp(0xB6C), 2, 0xFFFF_FFF9),
        store(0x2D28C, gp(0xB6C), 2, 0),
        store(0x2D374, gp(0xB7C), 2, 88),
        store(0x2D38C, gp(0xB7C), 2, 80),
        store(0x2D428, gp(0xB7A), 2, 88),
        store(0x2D440, gp(0xB7A), 2, 80),
        store(0x2D4DC, gp(0xB78), 2, 88),
        store(0x2D4F4, gp(0xB78), 2, 80),
    ] {
        assert!(fixture.stores.contains(&expected), "missing {expected:?}");
    }
    assert!(!fixture.stores.iter().any(|store| store.pc == 0x2D360));
}

#[test]
fn negative_i16_uses_signed_gate_but_unsigned_halfword_subtraction() {
    let mut fixture = Fixture::default();
    fixture.put(CURRENT, 4, 0);
    fixture.put(FLAGS, 4, 0x200);
    seed_fades(&mut fixture, 0, 0);
    fixture.put(gp(0xB6C), 2, 0xFFFE);
    fixture.put(gp(0xB9A), 1, 2);
    fixture.fail_call_pc = Some(0x2D4F8);
    assert!(execute(&mut fixture, ENTRY_SP).is_err());
    assert!(!fixture.stores.iter().any(|store| store.pc == 0x2D268));
    assert!(
        fixture
            .stores
            .contains(&store(0x2D27C, gp(0xB6C), 2, 0x0000_FFFD))
    );
    assert!(fixture.stores.contains(&store(0x2D28C, gp(0xB6C), 2, 0)));
    assert!(fixture.reads.contains(&(0x2D254, gp(0xB9A), 1)));
}

#[test]
fn positive_text_route_reloads_table_and_numbers_in_source_order() {
    let mut fixture = text_fixture(0x3000);
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert_eq!(
        fixture.calls,
        vec![
            Call::Call2CC7C { pc: 0x2D4F8 },
            Call::Call1A954 {
                pc: 0x2D6EC,
                args: [0xA038, 0x100, 0xBE],
            },
            Call::Call2CBBC {
                pc: 0x2D704,
                args: [0x110, 0xBE, 3],
            },
            Call::Call1A954 {
                pc: 0x2D71C,
                args: [0xA088, 0x100, 0xCD],
            },
            Call::Call2CBBC {
                pc: 0x2D734,
                args: [0x110, 0xCD, 4],
            },
        ]
    );
}

#[test]
fn nonpositive_text_route_uses_stack_buffers_and_conditional_ascii_store() {
    let mut fixture = text_fixture(0);
    fixture.put(0x7FA90, 4, 0);
    execute(&mut fixture, ENTRY_SP).unwrap();
    assert_eq!(
        fixture.calls,
        vec![
            Call::Call2CC7C { pc: 0x2D4F8 },
            Call::Call1A954 {
                pc: 0x2D754,
                args: [0xA0D0, 0x100, 0xBE],
            },
            Call::Call393B4 {
                pc: 0x2D764,
                args: [0x7D51C, STACK + 0x20],
            },
            Call::Call1A36C {
                pc: 0x2D774,
                args: [STACK + 0x20, 0x110, 0xBE],
            },
            Call::Call1A954 {
                pc: 0x2D78C,
                args: [0xA0CC, 0x100, 0xCD],
            },
            Call::Call393B4 {
                pc: 0x2D7C4,
                args: [STACK + 0x40, STACK + 0x20],
            },
            Call::Call1A36C {
                pc: 0x2D7D4,
                args: [STACK + 0x20, 0x110, 0xCD],
            },
        ]
    );
    assert!(fixture.stores.contains(&store(0x2D7A0, STACK + 0x41, 1, 0)));
    assert!(
        fixture
            .stores
            .contains(&store(0x2D7AC, STACK + 0x40, 1, 0x44))
    );
    assert!(
        fixture
            .stores
            .contains(&store(0x2D7C0, STACK + 0x40, 1, 0x46))
    );
}

#[test]
fn failed_last_conditional_store_preserves_prefix_and_stops_final_calls() {
    let mut fixture = text_fixture(0);
    fixture.put(0x7FA90, 4, 0);
    fixture.fail_write_pc = Some(0x2D7C0);
    assert!(execute(&mut fixture, ENTRY_SP).is_err());
    assert_eq!(
        fixture.stores.last(),
        Some(&store(0x2D7AC, STACK + 0x40, 1, 0x44))
    );
    assert!(!fixture.calls.iter().any(|call| call.pc() >= 0x2D7C4));
}

#[test]
fn failed_stack_store_does_not_attempt_sprite_call() {
    let mut fixture = draw_fixture();
    fixture.fail_write_pc = Some(0x2D550);
    assert!(execute(&mut fixture, ENTRY_SP).is_err());
    assert_eq!(
        fixture.stores.last(),
        Some(&store(0x2D54C, STACK + 0x10, 4, 0))
    );
    assert!(!fixture.calls.iter().any(|call| call.pc() == 0x2D558));
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn selected_raw_us_gam_anchors_cover_widths_delay_slots_and_call_targets() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x2D1F8, 0x8C42_DBD0),
        (0x2D200, 0x1440_0176),
        (0x2D220, 0xAF80_0B54),
        (0x2D22C, 0xAF82_0B54),
        (0x2D240, 0x8782_0B6C),
        (0x2D268, 0xA382_0B9A),
        (0x2D270, 0x9782_0B6C),
        (0x2D27C, 0xA782_0B6C),
        (0x2D284, 0x0441_0015),
        (0x2D2C8, 0x0002_1403),
        (0x2D2E0, 0x8C42_FA54),
        (0x2D394, 0x8C42_FA5C),
        (0x2D448, 0x8C42_FA58),
        (0x2D4F8, 0x0C00_B31F),
        (0x2D500, 0x8783_0B7A),
        (0x2D52C, 0x0C00_B246),
        (0x2D530, 0x0006_3303),
        (0x2D54C, 0xAFA0_0010),
        (0x2D558, 0x0C00_B108),
        (0x2D55C, 0x00A2_2823),
        (0x2D634, 0x8C46_4850),
        (0x2D64C, 0xAC26_E458),
        (0x2D658, 0x0006_3302),
        (0x2D668, 0x0C00_B246),
        (0x2D6CC, 0x8C42_FA40),
        (0x2D6D4, 0x1840_001B),
        (0x2D6EC, 0x0C00_6A55),
        (0x2D704, 0x0C00_B2EF),
        (0x2D764, 0x0C00_E4ED),
        (0x2D774, 0x0C00_68DB),
        (0x2D7A0, 0xA3A0_0041),
        (0x2D7A4, 0x0002_1303),
        (0x2D7AC, 0xA3A2_0040),
        (0x2D7C0, 0xA3A2_0040),
        (0x2D7C4, 0x0C00_E4ED),
        (0x2D7D4, 0x0C00_68DB),
        (0x2D7E8, 0x27BD_0058),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw US.GAM word {pc:05X}");
    }
}
