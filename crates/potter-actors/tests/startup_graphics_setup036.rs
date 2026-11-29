#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::startup_graphics_setup as port;

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use port::{Call, execute_13b98, execute_13bf4, execute_11250};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

struct TestOwner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    fail_pc: Option<u32>,
    results: BTreeMap<u32, u32>,
    advance_display: bool,
    advance_resource: bool,
}

impl TestOwner {
    fn new() -> Self {
        Self {
            bytes: BTreeMap::new(),
            events: Vec::new(),
            fail_pc: None,
            results: BTreeMap::new(),
            advance_display: false,
            advance_resource: false,
        }
    }

    fn set(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(index)),
                (value >> (index * 8)) as u8,
            );
        }
    }

    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, address, width));
        if self.fail_pc == Some(pc) {
            return Err(ActorError::Range(format!("injected read {pc:X}")));
        }
        let mut value = 0u32;
        for index in 0..width {
            let byte = self
                .bytes
                .get(&address.wrapping_add(u32::from(index)))
                .copied()
                .unwrap_or(0);
            value |= u32::from(byte) << (index * 8);
        }
        Ok(value)
    }

    fn calls(&self) -> Vec<Call> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Call(call) => Some(*call),
                _ => None,
            })
            .collect()
    }

    fn writes(&self) -> Vec<(u32, u32, u8, u32)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Write(pc, address, width, value) => Some((*pc, *address, *width, *value)),
                _ => None,
            })
            .collect()
    }

    fn reads(&self) -> Vec<(u32, u32, u8)> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Read(pc, address, width) => Some((*pc, *address, *width)),
                _ => None,
            })
            .collect()
    }
}

impl port::Owner for TestOwner {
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
        if self.fail_pc == Some(pc) {
            return Err(ActorError::Range(format!("injected write {pc:X}")));
        }
        self.set(address, width, value);
        self.events.push(Event::Write(pc, address, width, value));
        Ok(())
    }

    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_pc == Some(call.pc()) {
            return Err(ActorError::Range(format!("injected call {:X}", call.pc())));
        }
        if self.advance_display && matches!(call, Call::DrawOt5EB78 { .. }) {
            self.set(0x7CB94, 4, 3);
        }
        if self.advance_resource && matches!(call, Call::Allocate107EC { pc: 0x13C20, .. }) {
            self.set(0x7E51C, 4, 0x91000);
        }
        Ok(self
            .results
            .get(&call.pc())
            .copied()
            .unwrap_or(0x5A00_0000 | call.pc()))
    }
}

fn source_words() -> Vec<(u32, u32)> {
    vec![
        (0x11190, 0x90820000),
        (0x11198, 0xA38214F1),
        (0x1119C, 0x90820001),
        (0x111A4, 0xA38214F2),
        (0x111A8, 0x90820002),
        (0x111B0, 0xA38214F3),
        (0x111B4, 0x90820000),
        (0x111BC, 0xA382154D),
        (0x111C0, 0x90820001),
        (0x111C8, 0xA382154E),
        (0x111CC, 0x90820002),
        (0x111D4, 0xA382154F),
        (0x111E4, 0x10800008),
        (0x111F0, 0xA382154C),
        (0x111F4, 0xA38214F0),
        (0x111F8, 0x0C004464),
        (0x11208, 0xA380154C),
        (0x1120C, 0xA38014F0),
        (0x11258, 0x00C0A821),
        (0x11260, 0x30B2FFFF),
        (0x11268, 0x3A5001E0),
        (0x1126C, 0x0010802B),
        (0x11270, 0x00108200),
        (0x1127C, 0x00E02021),
        (0x11288, 0x0C0178DD),
        (0x11290, 0x0C017951),
        (0x11298, 0x0C01793A),
        (0x112B4, 0x3231FFFF),
        (0x112BC, 0x0C01837F),
        (0x112C0, 0xAFB20010),
        (0x112D4, 0x3210FFFF),
        (0x112E0, 0x0C018AF3),
        (0x112E4, 0xAFB20010),
        (0x112FC, 0x0C01837F),
        (0x11300, 0xAFB20010),
        (0x11318, 0x0C018AF3),
        (0x1131C, 0xAFB20010),
        (0x11328, 0x0C017C59),
        (0x11338, 0x0C017C59),
        (0x11350, 0x0C017C79),
        (0x11368, 0x0C017C79),
        (0x11370, 0x97830274),
        (0x11374, 0x97850278),
        (0x1137C, 0xA78214B8),
        (0x11380, 0xA78214A4),
        (0x11384, 0xA78214BA),
        (0x11388, 0xA78214A6),
        (0x1138C, 0xA38014BD),
        (0x11390, 0xA38014A9),
        (0x11394, 0xA78314B4),
        (0x11398, 0xA78314A0),
        (0x1139C, 0xA78514B6),
        (0x113A0, 0xA78514A2),
        (0x113A4, 0x0C004478),
        (0x113AC, 0x8F82027C),
        (0x113B4, 0x00022040),
        (0x113B8, 0x00822021),
        (0x113BC, 0x000420C0),
        (0x113C0, 0x00822023),
        (0x113C4, 0x00042080),
        (0x113C8, 0x0C017ADE),
        (0x113D0, 0x8F82027C),
        (0x113D8, 0x00022080),
        (0x113DC, 0x00822021),
        (0x113E0, 0x00042080),
        (0x113E4, 0x0C017B0E),
        (0x113EC, 0x0C00506E),
        (0x113F4, 0x0C00451D),
        (0x113FC, 0x0C0050A7),
        (0x11404, 0x0C017977),
        (0x11414, 0xA7A2001C),
        (0x11418, 0x24020200),
        (0x1141C, 0xA7A00018),
        (0x11420, 0xA7A0001A),
        (0x11424, 0x0C017977),
        (0x11428, 0xA7A2001E),
        (0x1142C, 0x27A40018),
        (0x11438, 0x0C0179FC),
        (0x11440, 0x0C017977),
        (0x11448, 0x0C017951),
        (0x13B74, 0x3084FFFF),
        (0x13B78, 0x00041040),
        (0x13B7C, 0x00441021),
        (0x13B80, 0x00021042),
        (0x13B84, 0x48C2D000),
        (0x13B8C, 0xAC220230),
        (0x13BA0, 0x0C018D64),
        (0x13BA8, 0x24050100),
        (0x13BAC, 0x240600C0),
        (0x13BB0, 0x00056400),
        (0x13BB4, 0x00066C00),
        (0x13BB8, 0x48CCC000),
        (0x13BBC, 0x48CDC800),
        (0x13BC0, 0x0C004EDD),
        (0x13BC4, 0x00C02021),
        (0x13BD4, 0x8C42DB50),
        (0x13BDC, 0x00021300),
        (0x13BE0, 0x00431021),
        (0x13BE8, 0xAC22FC00),
        (0x13BFC, 0x8C42DFC4),
        (0x13C04, 0x00431024),
        (0x13C08, 0x1040000E),
        (0x13C14, 0x8C42E51C),
        (0x13C1C, 0x94440006),
        (0x13C20, 0x0C0041FB),
        (0x13C24, 0x00042280),
        (0x13C2C, 0x8C63E51C),
        (0x13C34, 0xAC220330),
        (0x13C38, 0x94640006),
        (0x13C40, 0x00042280),
        (0x13C48, 0x14820007),
        (0x13C54, 0x0C0041FB),
        (0x13C58, 0x34844000),
        (0x13C68, 0x14820005),
        (0x13C70, 0x0C0041FB),
        (0x13C74, 0x24047000),
        (0x13C80, 0x14820005),
        (0x13C88, 0x0C0041FB),
        (0x13C8C, 0x3C040002),
        (0x13C98, 0x0C0041FB),
        (0x13C9C, 0x3404A000),
        (0x13CA8, 0xAC220330),
        (0x13CAC, 0x0C0041FB),
        (0x13CB8, 0xAC220334),
    ]
}

#[test]
fn exact_us_gam_words_anchor_widths_delay_slots_and_call_targets() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in source_words() {
        let offset = (pc - 0xF800) as usize;
        let actual = u32::from_le_bytes(source[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "US.GAM instruction at {pc:05X}");
    }
}

#[test]
fn setup_11250_has_exact_calls_stores_reloads_and_actual_return() {
    let mut owner = TestOwner::new();
    owner.set(0x7CB8C, 2, 0x1234);
    owner.set(0x7CB90, 2, 0xFEDC);
    owner.set(0x7CB94, 4, 1);
    owner.set(0x7CB88, 1, 0x11);
    owner.set(0x7CB89, 1, 0x22);
    owner.set(0x7CB8A, 1, 0x33);
    owner.results.insert(0x11448, 0xFEED_1234);
    owner.advance_display = true;

    assert_eq!(
        execute_11250(&mut owner, 0x200, 0xF0, 0x7CB88, 3).unwrap(),
        0xFEED_1234
    );
    assert_eq!(
        owner.calls(),
        vec![
            Call::Reset5E374 {
                pc: 0x11288,
                mode: 3,
            },
            Call::DisplayMask5E544 {
                pc: 0x11290,
                mode: 0,
            },
            Call::DiagnosticStatus5E4E8 {
                pc: 0x11298,
                status: 0,
            },
            Call::DrawEnvironment60DFC {
                pc: 0x112BC,
                arguments: [0x7DDF0, 0, 0, 0x200, 0xF0],
            },
            Call::DisplayEnvironment62BCC {
                pc: 0x112E0,
                arguments: [0x7DDB0, 0, 0x100, 0x200, 0xF0],
            },
            Call::DrawEnvironment60DFC {
                pc: 0x112FC,
                arguments: [0x7DE4C, 0, 0x100, 0x200, 0xF0],
            },
            Call::DisplayEnvironment62BCC {
                pc: 0x11318,
                arguments: [0x7DDC4, 0, 0, 0x200, 0xF0],
            },
            Call::Function5F164 {
                pc: 0x11328,
                arguments: [0x7DDD8, 0x7DDF0],
            },
            Call::Function5F164 {
                pc: 0x11338,
                arguments: [0x7DDE4, 0x7DE4C],
            },
            Call::Function5F1E4 {
                pc: 0x11350,
                arguments: [0x7DD98, 0x7DDF8],
            },
            Call::Function5F1E4 {
                pc: 0x11368,
                arguments: [0x7DDA4, 0x7DE54],
            },
            Call::DrawOt5EB78 {
                pc: 0x113C8,
                record: 0x7DE4C,
            },
            Call::DisplayEnv5EC38 {
                pc: 0x113E4,
                display: 0x7DDEC,
            },
            Call::Function141B8 { pc: 0x113EC },
            Call::Present11474 { pc: 0x113F4 },
            Call::Function1429C { pc: 0x113FC },
            Call::DrawSync5E5DC {
                pc: 0x11404,
                mode: 0,
            },
            Call::DrawSync5E5DC {
                pc: 0x11424,
                mode: 0,
            },
            Call::ClearImage5E7F0 {
                pc: 0x11438,
                rectangle: [0, 0, 0x400, 0x200],
                color: [0, 0, 0],
            },
            Call::DrawSync5E5DC {
                pc: 0x11440,
                mode: 0,
            },
            Call::DisplayMask5E544 {
                pc: 0x11448,
                mode: 1,
            },
        ]
    );
    assert_eq!(
        owner.writes(),
        vec![
            (0x1137C, 0x7DDD0, 2, 0x100),
            (0x11380, 0x7DDBC, 2, 0x100),
            (0x11384, 0x7DDD2, 2, 0x100),
            (0x11388, 0x7DDBE, 2, 0x100),
            (0x1138C, 0x7DDD5, 1, 0),
            (0x11390, 0x7DDC1, 1, 0),
            (0x11394, 0x7DDCC, 2, 0x1234),
            (0x11398, 0x7DDB8, 2, 0x1234),
            (0x1139C, 0x7DDCE, 2, 0xFEDC),
            (0x113A0, 0x7DDBA, 2, 0xFEDC),
            (0x111F0, 0x7DE64, 1, 1),
            (0x111F4, 0x7DE08, 1, 1),
            (0x11198, 0x7DE09, 1, 0x11),
            (0x111A4, 0x7DE0A, 1, 0x22),
            (0x111B0, 0x7DE0B, 1, 0x33),
            (0x111BC, 0x7DE65, 1, 0x11),
            (0x111C8, 0x7DE66, 1, 0x22),
            (0x111D4, 0x7DE67, 1, 0x33),
        ]
    );
    assert_eq!(
        owner.reads(),
        vec![
            (0x11370, 0x7CB8C, 2),
            (0x11374, 0x7CB90, 2),
            (0x11190, 0x7CB88, 1),
            (0x1119C, 0x7CB89, 1),
            (0x111A8, 0x7CB8A, 1),
            (0x111B4, 0x7CB88, 1),
            (0x111C0, 0x7CB89, 1),
            (0x111CC, 0x7CB8A, 1),
            (0x113AC, 0x7CB94, 4),
            (0x113D0, 0x7CB94, 4),
        ]
    );
}

#[test]
fn dimensions_modes_and_null_pointer_keep_original_truncation_and_defaults() {
    for (width, height, expected_width, expected_height, vertical) in [
        (0, 0, 0, 0, 0x100),
        (u32::MAX, u32::MAX, 0xFFFF, 0xFFFF, 0x100),
        (0x12345, 0x0001_01E0, 0x2345, 0x1E0, 0),
    ] {
        let mut owner = TestOwner::new();
        execute_11250(&mut owner, width, height, 0, u32::MAX).unwrap();
        assert_eq!(
            owner.calls()[0],
            Call::Reset5E374 {
                pc: 0x11288,
                mode: u32::MAX,
            }
        );
        assert_eq!(
            owner.calls()[3],
            Call::DrawEnvironment60DFC {
                pc: 0x112BC,
                arguments: [0x7DDF0, 0, 0, expected_width, expected_height],
            }
        );
        assert_eq!(
            owner.calls()[4],
            Call::DisplayEnvironment62BCC {
                pc: 0x112E0,
                arguments: [0x7DDB0, 0, vertical, expected_width, expected_height],
            }
        );
        let writes = owner.writes();
        assert_eq!(
            &writes[10..],
            &[(0x11208, 0x7DE64, 1, 0), (0x1120C, 0x7DE08, 1, 0),]
        );
    }
}

#[test]
fn color_pointer_additions_wrap_like_the_original() {
    let mut owner = TestOwner::new();
    execute_11250(&mut owner, 0, 0, u32::MAX - 1, 0).unwrap();
    let pointer_reads: Vec<_> = owner
        .reads()
        .into_iter()
        .filter(|(_, _, width)| *width == 1)
        .map(|(_, address, _)| address)
        .collect();
    assert_eq!(
        pointer_reads,
        vec![0xFFFF_FFFE, u32::MAX, 0, 0xFFFF_FFFE, u32::MAX, 0]
    );
}

#[test]
fn setup_failures_preserve_only_the_completed_store_and_call_prefix() {
    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x11398);
    assert!(execute_11250(&mut owner, 0x200, 0xF0, 0, 3).is_err());
    assert_eq!(owner.writes().last(), Some(&(0x11394, 0x7DDCC, 2, 0)));
    assert_eq!(owner.calls().len(), 11);
    assert!(!owner.reads().iter().any(|(pc, _, _)| *pc == 0x113AC));

    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x111C0);
    assert!(execute_11250(&mut owner, 0x200, 0xF0, 0x7CB88, 3).is_err());
    assert_eq!(owner.writes().last(), Some(&(0x111BC, 0x7DE65, 1, 0)));
    assert!(!owner.writes().iter().any(|(pc, _, _, _)| *pc == 0x111C8));
    assert!(!owner.reads().iter().any(|(pc, _, _)| *pc == 0x113AC));

    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x113EC);
    assert!(execute_11250(&mut owner, 0x200, 0xF0, 0, 3).is_err());
    assert_eq!(
        owner.calls().last(),
        Some(&Call::Function141B8 { pc: 0x113EC })
    );
    assert!(!owner.calls().iter().any(|call| call.pc() == 0x113F4));

    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x11448);
    assert!(execute_11250(&mut owner, 0x200, 0xF0, 0, 3).is_err());
    assert_eq!(owner.calls().len(), 21);
    assert_eq!(owner.calls().last().map(|call| call.pc()), Some(0x11448));
}

#[test]
fn setup_13b98_transfers_exact_gte_values_and_wraps_current_ot() {
    let mut owner = TestOwner::new();
    owner.set(0x7DB50, 4, u32::MAX);
    assert_eq!(execute_13b98(&mut owner).unwrap(), 0x841C4);
    assert_eq!(
        owner.calls(),
        vec![
            Call::GteInit63590 { pc: 0x13BA0 },
            Call::GteControlWrite {
                pc: 0x13BB8,
                register: 24,
                value: 0x0100_0000,
            },
            Call::GteControlWrite {
                pc: 0x13BBC,
                register: 25,
                value: 0x00C0_0000,
            },
            Call::GteControlWrite {
                pc: 0x13B84,
                register: 26,
                value: 0x120,
            },
        ]
    );
    assert_eq!(owner.reads(), vec![(0x13BD4, 0x7DB50, 4)]);
    assert_eq!(
        owner.writes(),
        vec![(0x13B8C, 0x80230, 4, 0x120), (0x13BE8, 0x7FC00, 4, 0x841C4),]
    );
}

#[test]
fn setup_13b98_failures_stop_before_screen_or_ot_stores() {
    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x13B84);
    assert!(execute_13b98(&mut owner).is_err());
    assert!(owner.writes().is_empty());
    assert!(owner.reads().is_empty());

    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x13B8C);
    assert!(execute_13b98(&mut owner).is_err());
    assert!(owner.writes().is_empty());
    assert!(owner.reads().is_empty());

    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x13BD4);
    assert!(execute_13b98(&mut owner).is_err());
    assert_eq!(owner.writes(), vec![(0x13B8C, 0x80230, 4, 0x120)]);
}

#[test]
fn allocation_modes_use_exact_sizes_pcs_results_and_stores() {
    for (mode, size, first_pc) in [
        (0, 0xA000, 0x13C98),
        (1, 0x14000, 0x13C54),
        (2, 0x7000, 0x13C70),
        (3, 0x20000, 0x13C88),
        (4, 0xA000, 0x13C98),
        (u32::MAX, 0xA000, 0x13C98),
    ] {
        let mut owner = TestOwner::new();
        owner.results.insert(first_pc, 0);
        owner.results.insert(0x13CAC, 0xDEAD_BEEF);
        assert_eq!(execute_13bf4(&mut owner, mode).unwrap(), 0xDEAD_BEEF);
        assert_eq!(
            owner.calls(),
            vec![
                Call::Allocate107EC {
                    pc: first_pc,
                    bytes: size,
                },
                Call::Allocate107EC {
                    pc: 0x13CAC,
                    bytes: size,
                },
            ]
        );
        assert_eq!(
            owner.writes(),
            vec![(0x13CA8, 0x80330, 4, 0), (0x13CB8, 0x80334, 4, 0xDEAD_BEEF),]
        );
    }
}

#[test]
fn resource_allocation_reloads_pointer_and_preserves_store_read_order() {
    let mut owner = TestOwner::new();
    owner.set(0x7DFC4, 4, 0x20000);
    owner.set(0x7E51C, 4, 0x90000);
    owner.set(0x90006, 2, 0xFFFF);
    owner.set(0x91006, 2, 2);
    owner.results.insert(0x13C20, 0x1111_2222);
    owner.results.insert(0x13CAC, 0x3333_4444);
    owner.advance_resource = true;

    assert_eq!(execute_13bf4(&mut owner, 99).unwrap(), 0x3333_4444);
    assert_eq!(
        owner.events,
        vec![
            Event::Read(0x13BFC, 0x7DFC4, 4),
            Event::Read(0x13C14, 0x7E51C, 4),
            Event::Read(0x13C1C, 0x90006, 2),
            Event::Call(Call::Allocate107EC {
                pc: 0x13C20,
                bytes: 0x03FF_FC00,
            }),
            Event::Read(0x13C2C, 0x7E51C, 4),
            Event::Write(0x13C34, 0x80330, 4, 0x1111_2222),
            Event::Read(0x13C38, 0x91006, 2),
            Event::Call(Call::Allocate107EC {
                pc: 0x13CAC,
                bytes: 0x800,
            }),
            Event::Write(0x13CB8, 0x80334, 4, 0x3333_4444),
        ]
    );
}

#[test]
fn allocator_and_resource_failures_keep_the_exact_allocation_prefix() {
    let mut owner = TestOwner::new();
    owner.fail_pc = Some(0x13C54);
    assert!(execute_13bf4(&mut owner, 1).is_err());
    assert_eq!(owner.calls().len(), 1);
    assert!(owner.writes().is_empty());

    let mut owner = TestOwner::new();
    owner.results.insert(0x13C54, 0x1234_5678);
    owner.fail_pc = Some(0x13CAC);
    assert!(execute_13bf4(&mut owner, 1).is_err());
    assert_eq!(owner.writes(), vec![(0x13CA8, 0x80330, 4, 0x1234_5678)]);

    let mut owner = TestOwner::new();
    owner.set(0x7DFC4, 4, 0x20000);
    owner.set(0x7E51C, 4, 0x90000);
    owner.set(0x90006, 2, 4);
    owner.results.insert(0x13C20, 0xABCD_EF00);
    owner.fail_pc = Some(0x13C38);
    assert!(execute_13bf4(&mut owner, 0).is_err());
    assert_eq!(owner.writes(), vec![(0x13C34, 0x80330, 4, 0xABCD_EF00)]);
    assert_eq!(owner.calls().len(), 1);
}
