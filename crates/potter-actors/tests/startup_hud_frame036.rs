#![allow(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::collections::BTreeMap;

use hp2_potter_actors::{
    ActorError,
    startup_hud_frame::{Call, GenericOwner, execute_2e050},
};

#[derive(Clone, Debug, PartialEq, Eq)]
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
    reads: Vec<u32>,
    fail_write_pc: Option<u32>,
    returns: BTreeMap<u32, u32>,
}

impl Fixture {
    fn seed(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..width {
            self.bytes
                .insert(address + u32::from(index), (value >> (index * 8)) as u8);
        }
    }

    fn word(&self, address: u32) -> u32 {
        (0..4).fold(0, |value, index| {
            value
                | (u32::from(self.bytes.get(&(address + index)).copied().unwrap_or(0))
                    << (index * 8))
        })
    }
}

impl GenericOwner for Fixture {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.reads.push(pc);
        Ok(self.bytes.get(&address).copied().unwrap_or(0))
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.reads.push(pc);
        Ok((0..2).fold(0, |value, index| {
            value
                | (u16::from(self.bytes.get(&(address + index)).copied().unwrap_or(0))
                    << (index * 8))
        }))
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.reads.push(pc);
        Ok((0..4).fold(0, |value, index| {
            value
                | (u32::from(self.bytes.get(&(address + index)).copied().unwrap_or(0))
                    << (index * 8))
        }))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_write_pc == Some(pc) {
            return Err(ActorError::Range(format!("injected {pc:08X}")));
        }
        assert!(matches!(width, 1 | 2 | 4));
        self.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        self.seed(address, width, value);
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.calls.push(call);
        Ok(self.returns.get(&call.pc()).copied().unwrap_or(0))
    }
}

fn captured_fixture() -> Fixture {
    let mut fixture = Fixture::default();
    let hud = "01000000100000000000000000000000400000004000000040000000000000000000000000000001500050005000500050005000500050005000500050000000000000000000000000000000000000000000000000000000101010101010101010101000000000000000000000000000";
    for (index, byte) in hud.as_bytes().chunks(2).enumerate() {
        let text = std::str::from_utf8(byte).unwrap();
        fixture.seed(
            0x0007_D458 + index as u32,
            1,
            u32::from_str_radix(text, 16).unwrap(),
        );
    }
    fixture.seed(0x0007_DC6C, 4, 0x1100);
    fixture.seed(0x0007_DC70, 4, 1);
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

fn expected_captured_stores() -> Vec<Store> {
    vec![
        store(0x2E0D8, 0x7D564, 4, 0),
        store(0x2E190, 0x7D4B0, 1, 0x10),
        store(0x2E1A4, 0x7D480, 2, 0x48),
        store(0x2E210, 0x7D468, 4, 0x3F),
        store(0x2E230, 0x7D4B1, 1, 0x10),
        store(0x2E244, 0x7D482, 2, 0x48),
        store(0x2E2BC, 0x7D46C, 4, 0),
        store(0x2E35C, 0x7D484, 2, 0x58),
        store(0x2E378, 0x7D484, 2, 0x50),
        store(0x2E3AC, 0x7D470, 4, 0x3F),
        store(0x2E3D0, 0x7D4B3, 1, 0x10),
        store(0x2E3E4, 0x7D486, 2, 0x48),
        store(0x2E46C, 0x7D4B4, 1, 0x10),
        store(0x2E480, 0x7D488, 2, 0x48),
        store(0x2E52C, 0x7D48A, 2, 0x58),
        store(0x2E544, 0x7D48A, 2, 0x50),
        store(0x2E5D8, 0x7D48C, 2, 0x58),
        store(0x2E5F0, 0x7D48C, 2, 0x50),
        store(0x2E68C, 0x7D48E, 2, 0x58),
        store(0x2E6A4, 0x7D48E, 2, 0x50),
        store(0x2EBAC, 0x7D464, 4, 0),
        store(0x2EC6C, 0x7FBD4, 4, 0x118000),
        store(0x2EDC0, 0x7D45A, 2, 0),
        store(0x2F9E4, 0x7DC70, 4, 2),
    ]
}

fn expected_captured_calls() -> Vec<Call> {
    vec![
        Call::Call2CE08 { pc: 0x2E8F0 },
        Call::Call2C918 {
            pc: 0x2EA00,
            args: [0x60, 0xFFFF_FFDA, 0, 0],
        },
        Call::Call2C420 {
            pc: 0x2EA4C,
            args: [0x40, 0xFFFF_FFC8, 3, 0x7F, 0, 0, 0, 0],
        },
        Call::Call2BC5C { pc: 0x2EA54 },
        Call::Call2CC7C { pc: 0x2EA5C },
        Call::Call2C918 {
            pc: 0x2EBD8,
            args: [0xE4, 0xFFFF_FFDA, 0, 0],
        },
        Call::Call2C420 {
            pc: 0x2EC38,
            args: [0xC0, 0xFFFF_FFC8, 0x1B, 0x7F, 0, 0, 0, 0],
        },
    ]
}

#[test]
fn first_captured_route_matches_register_arguments_and_completed_stores() {
    let mut fixture = captured_fixture();
    execute_2e050(&mut fixture).unwrap();
    assert_eq!(fixture.calls, expected_captured_calls());
    assert_eq!(fixture.stores, expected_captured_stores());
    assert_eq!(fixture.word(0x7DC70), 2);
}

#[test]
fn failed_store_preserves_only_completed_prefix() {
    let mut fixture = captured_fixture();
    fixture.fail_write_pc = Some(0x2E210);
    assert!(execute_2e050(&mut fixture).is_err());
    assert_eq!(fixture.stores, expected_captured_stores()[..3]);
    assert!(fixture.calls.is_empty());
}

#[test]
fn early_exit_preserves_nested_calls_delay_store_and_counter() {
    let mut fixture = Fixture::default();
    fixture.seed(0x7DC68, 4, 1);
    fixture.seed(0x7DC70, 4, u32::MAX);
    execute_2e050(&mut fixture).unwrap();
    assert_eq!(
        fixture.calls,
        vec![
            Call::Call2C714 { pc: 0x2E0B0, a0: 1 },
            Call::Call2D1F4 { pc: 0x2E0B8 },
        ]
    );
    assert_eq!(fixture.stores, vec![store(0x2E0C4, 0x7D564, 4, 1)]);
    assert_eq!(fixture.word(0x7DC70), u32::MAX);
}

#[test]
fn signed_byte_resource_uses_sign_extension_not_two_zero_glyphs() {
    let mut fixture = Fixture::default();
    fixture.seed(0x7DBD0, 4, 1);
    fixture.seed(0x84500, 1, 0x80);
    fixture.seed(0x7DC6C, 4, 0x2000);
    execute_2e050(&mut fixture).unwrap();
    assert_eq!(fixture.word(0x7D464), 0xFFF8_0000);
    assert_eq!(fixture.word(0x7DC70), 1);
}

#[test]
fn last_checker_counts_captured_route_and_rejects_missing_route() {
    let mut fixture = captured_fixture();
    execute_2e050(&mut fixture).unwrap();
    assert_eq!(fixture.calls.len(), 7);
    assert_eq!(fixture.stores.len(), 24);
    let mut missing = expected_captured_calls();
    missing.pop();
    assert_ne!(fixture.calls, missing);
    let mut reordered = expected_captured_stores();
    reordered.swap(0, 1);
    assert_ne!(fixture.stores, reordered);
}

fn lower_fixture(flags: u32) -> Fixture {
    let mut fixture = Fixture::default();
    fixture.seed(0x7DC6C, 4, flags);
    fixture.seed(0x7E378, 4, 0x400);
    for address in [0x7D482, 0x7D484, 0x7D486, 0x7D48A, 0x7D48C, 0x7D48E] {
        fixture.seed(address, 2, 80);
    }
    fixture
}

#[test]
fn icon960_lower_branch_uses_its_own_context_and_skips_icon964_tail() {
    let mut fixture = lower_fixture(8);
    fixture.seed(0x7D278, 4, 1);
    execute_2e050(&mut fixture).unwrap();
    for pc in [0x2F0AC, 0x2F0D4, 0x2F0E0, 0x2F108, 0x2F114, 0x2F288] {
        assert!(fixture.calls.iter().any(|call| call.pc() == pc));
    }
    for pc in [0x2F1B8, 0x2F1E0, 0x2F1F8, 0x2F230, 0x2F258, 0x2F264] {
        assert!(!fixture.calls.iter().any(|call| call.pc() == pc));
    }
    assert!(!fixture.reads.contains(&0x2F1E8));
}

#[test]
fn icon964_lower_branch_reuses_loaded_arguments_and_distinct_calls() {
    let mut fixture = lower_fixture(0x80000);
    fixture.seed(0x7D278, 4, 1);
    fixture.seed(0x7D27C, 4, 2);
    execute_2e050(&mut fixture).unwrap();
    assert!(
        fixture
            .calls
            .contains(&Call::Call2C520 { pc: 0x2F164, a0: 2 })
    );
    assert!(
        fixture
            .calls
            .contains(&Call::Call2C520 { pc: 0x2F1F8, a0: 1 })
    );
    for pc in [0x2F1B8, 0x2F1E0, 0x2F230, 0x2F258, 0x2F264, 0x2F288] {
        assert!(fixture.calls.iter().any(|call| call.pc() == pc));
    }
    for pc in [0x2F0AC, 0x2F0D4, 0x2F0E0, 0x2F108, 0x2F114] {
        assert!(!fixture.calls.iter().any(|call| call.pc() == pc));
    }
    assert!(fixture.reads.contains(&0x2F138));
    assert!(!fixture.reads.contains(&0x2F160));
}

#[test]
fn nonzero_f95c_current_skips_f978_reload_but_resets() {
    let mut fixture = Fixture::default();
    fixture.seed(0x7DC6C, 4, 0x20000);
    fixture.seed(0x7DBD0, 4, 1);
    execute_2e050(&mut fixture).unwrap();
    assert!(fixture.reads.contains(&0x2F95C));
    assert!(!fixture.reads.contains(&0x2F978));
    assert!(fixture.stores.iter().any(|store| store.pc == 0x2F98C));
}

#[test]
fn scrolling_division_reads_counter_before_typed_zero_failure() {
    let mut fixture = lower_fixture(0x10000);
    fixture.seed(0x7D310, 4, 1);
    assert!(execute_2e050(&mut fixture).is_err());
    assert!(fixture.reads.contains(&0x2F6F8));
}

#[test]
fn signed_product_center_truncates_to_32_bits_before_second_shift() {
    let mut fixture = lower_fixture(0);
    fixture.seed(0x7F710, 4, 0x1000000);
    execute_2e050(&mut fixture).unwrap();
    assert!(fixture.calls.iter().any(|call| {
        matches!(call, Call::Call2C420 { pc: 0x2F614, args } if args[0] == 0xFFFF8088)
    }));
}

#[test]
fn f7c4_uses_base_plus_26_from_f6e4_delay_slot() {
    let mut fixture = lower_fixture(0);
    execute_2e050(&mut fixture).unwrap();
    assert!(
        fixture.calls.iter().any(|call| {
            matches!(call, Call::Call2D860 { pc: 0x2F7C4, args } if args[0] == 0x86)
        })
    );
}

#[test]
fn duel049_hud_round_icons_health_blink_and_special_jinx() {
    use hp2_potter_actors::startup_hud_frame::execute_2dae8;
    let mut fixture = Fixture::default();
    let gp = 0x7C918;
    for (address, value) in [
        (gp + 0xC08, 0),
        (0x7FA84, 0x895),
        (gp + 0x974, 10),
        (gp + 0x9CC, 11),
        (gp + 0x984, 21),
        (gp + 0x988, 22),
        (gp + 0x980, 23),
        (0x7FAD8, 0x900),
        (0x7FADC, 0x700),
        (0x7FA98, 0x4000),
        (gp + 0x9A0, 30),
        (0x7FBF4, 0x10),
    ] {
        fixture.seed(address, 4, value);
    }
    fixture.returns.insert(0x2DBCC, 40);
    execute_2dae8(&mut fixture).unwrap();
    assert_eq!(fixture.word(gp + 0xC08), 1);
    assert!(fixture.calls.contains(&Call::Call2D860 {
        pc: 0x2DD94,
        args: [0x60, 0x10, 0x80, 0x900, 9]
    }));
    assert!(fixture.calls.contains(&Call::Call2D860 {
        pc: 0x2DDF0,
        args: [0x120, 0x10, 0x80, 0x700, 0x10]
    }));
    let icons: Vec<u32> = fixture
        .calls
        .iter()
        .filter_map(|c| {
            if let Call::Call2C574 { pc, a0 } = c
                && *pc != 0x2DBCC
            {
                return Some(*a0);
            }
            None
        })
        .collect();
    assert_eq!(icons, [21, 21, 22]);
    assert!(fixture.calls.contains(&Call::Call2C420 {
        pc: 0x2DEE0,
        args: [0x60, 0x28, 30, 0x7F, 0, 0, 0, 0]
    }));
    //0x800 suppresses the extra hint despite the timer bit, without suppressing the jinx icon.
    assert!(!fixture.calls.iter().any(|c| c.pc() == 0x2DF2C));
}
