#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{
    ActorError,
    effect_nodes::Store,
    engine_globals::Globals,
    startup_draw_mode::{self, Owner},
};
#[derive(Default)]
struct Memory {
    bytes: Globals,
    stores: Vec<Store>,
    reads: Vec<(u32, u32, u8)>,
    fail: Option<u32>,
}
impl Memory {
    fn check(&self, pc: u32) -> Result<(), ActorError> {
        if self.fail == Some(pc) {
            Err(ActorError::Range("injected source failure".into()))
        } else {
            Ok(())
        }
    }
}
impl Owner for Memory {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.check(pc)?;
        self.reads.push((pc, a, 1));
        self.bytes.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.check(pc)?;
        self.reads.push((pc, a, 2));
        self.bytes.read(pc, a, 2).map(|v| v as u16)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.check(pc)?;
        self.bytes.write(pc, a, w, v)?;
        self.stores.push(Store {
            pc,
            address: a,
            width: w,
            value: v,
        });
        Ok(())
    }
}
#[test]
fn fade_draw_mode_keeps_unknown_link_and_emits_actual_e1_and_nop() {
    let mut m = Memory::default();
    startup_draw_mode::execute(&mut m, [0x1000, 0, 1, 0x148, 0]).unwrap();
    assert_eq!(
        m.stores,
        vec![
            Store {
                pc: 0x62AB0,
                address: 0x1003,
                width: 1,
                value: 2
            },
            Store {
                pc: 0x62ACC,
                address: 0x1004,
                width: 4,
                value: 0xE1000348
            },
            Store {
                pc: 0x62B24,
                address: 0x1008,
                width: 4,
                value: 0
            }
        ]
    );
    assert!(m.reads.is_empty());
    assert!(m.bytes.read(0, 0x1000, 4).is_err());
    assert_eq!(
        m.bytes.read_masked_word(0, 0x1000, 0xFF000000).unwrap(),
        0x02000000
    );
    for dither in [0, 1, u32::MAX] {
        for display in [0, 1, u32::MAX] {
            for page in [0, 0xFFFF_FFFF, 0x1234_5678] {
                let mut m = Memory::default();
                startup_draw_mode::execute(&mut m, [0x1000, dither, display, page, 0]).unwrap();
                let expected = 0xE100_0000
                    | (page & 0x9FF)
                    | (u32::from(dither != 0) * 0x400)
                    | (u32::from(display != 0) * 0x200);
                assert_eq!(m.bytes.read(0, 0x1004, 4).unwrap(), expected);
            }
        }
    }
}
#[test]
fn optional_texture_window_reads_live_after_packet_prefix_even_when_aliased() {
    let mut m = Memory::default();
    for (a, w, v) in [
        (0x2000, 1, 0xF8),
        (0x2002, 1, 0x38),
        (0x2004, 2, 0xFFF8),
        (0x2006, 2, 0x8000),
    ] {
        m.bytes.write(0, a, w, v).unwrap();
    }
    startup_draw_mode::execute(&mut m, [0x1000, 1, 0, 0, 0x2000]).unwrap();
    assert_eq!(m.bytes.read(0, 0x1008, 4).unwrap(), 0xE203_FC01);
    assert_eq!(
        m.reads,
        [
            (0x62AD4, 0x2002, 1),
            (0x62AD8, 0x2000, 1),
            (0x62AF4, 0x2006, 2),
            (0x62AF8, 0x2004, 2)
        ]
    );
    // The rectangle aliases the two words just written. Width/height use the new E1 command.
    m.bytes.write(0, 0x1000, 1, 0x20).unwrap();
    m.bytes.write(0, 0x1002, 1, 0x10).unwrap();
    startup_draw_mode::execute(&mut m, [0x1000, 0, 1, 0x148, 0x1000]).unwrap();
    assert_eq!(m.bytes.read(0, 0x1008, 4).unwrap(), 0xE201_1017);
}
#[test]
fn every_store_or_read_failure_preserves_exact_completed_prefix() {
    for fail in [
        0x62AB0, 0x62ACC, 0x62AD4, 0x62AD8, 0x62AF4, 0x62AF8, 0x62B20,
    ] {
        let mut m = Memory {
            fail: Some(fail),
            ..Default::default()
        };
        m.bytes.insert(0x2000, 0);
        m.bytes.insert(0x2004, 0);
        assert!(startup_draw_mode::execute(&mut m, [0x1000, 0, 1, 0x148, 0x2000]).is_err());
        assert_eq!(
            m.stores.len(),
            if fail == 0x62AB0 {
                0
            } else if fail == 0x62ACC {
                1
            } else {
                2
            }
        );
        assert!(m.bytes.read(0, 0x1008, 4).is_err());
    }
    let mut m = Memory {
        fail: Some(0x62B24),
        ..Default::default()
    };
    assert!(startup_draw_mode::execute(&mut m, [0x1000, 0, 1, 0x148, 0]).is_err());
    assert_eq!(m.stores.len(), 2);
}
#[test]
fn source_store_delay_slots_and_signed_rect_loads_are_independently_anchored() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x62AB0, 0xA1020003u32),
        (0x62ACC, 0xAD020004),
        (0x62AD4, 0x91240002),
        (0x62AD8, 0x91220000),
        (0x62AF4, 0x85230006),
        (0x62AF8, 0x85220004),
        (0x62B20, 0xAD040008),
        (0x62B24, 0xAD000008),
    ] {
        let at = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
            word
        );
    }
}
