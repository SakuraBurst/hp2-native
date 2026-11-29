//! Source2B7E8..2BAC8: two screen tiles and their draw modes on the shared packet owner.
use crate::{
    ActorError,
    startup_fade_draw::{Call, Owner},
};
const GP: u32 = 0x7C918;
const CURSORS: u32 = 0x7F77C;
const OT: u32 = 0x7FC00;
const FIRST: u32 = GP + 0x854;
const SECOND: u32 = GP + 0x850;

fn at(
    owner: &mut impl Owner,
    cursor: u32,
    pcs: [u32; 2],
    offset: u32,
    width: u8,
    value: u32,
) -> Result<(), ActorError> {
    let packet = owner.read32(pcs[0], cursor)?;
    owner.write(pcs[1], packet.wrapping_add(offset), width, value)
}
fn link(owner: &mut impl Owner, cursor: u32, pcs: [u32; 8]) -> Result<(), ActorError> {
    let packet = owner.read32(pcs[0], cursor)?;
    let ot = owner.read32(pcs[1], OT)?;
    let tag = owner.read_masked_word(pcs[2], packet, 0xFF000000)?;
    let next = owner.read_masked_word(pcs[3], ot, 0xFFFFFF)?;
    owner.write(pcs[4], packet, 4, tag | next)?;
    let tag = owner.read_masked_word(pcs[5], ot, 0xFF000000)?;
    let packet = owner.read32(pcs[6], cursor)?;
    owner.write(pcs[7], ot, 4, tag | (packet & 0xFFFFFF))
}
/// Emits the exact two source tiles, DR_MODE calls and OT links, retaining every completed store.
pub fn execute_2b7e8(owner: &mut impl Owner) -> Result<(), ActorError> {
    let red = owner.read32(0x2B800, GP + 0x840)?;
    let intensity = owner.read32(0x2B804, GP + 0x84C)?;
    let green = owner.read32(0x2B808, GP + 0x844)?;
    let blue = owner.read32(0x2B80C, GP + 0x848)?;
    let index = owner.read32(0x2B81C, 0x7DB50)?;
    let packet = owner.read32(0x2B840, CURSORS.wrapping_add(index.wrapping_shl(2)))?;
    owner.write(0x2B84C, FIRST, 4, packet)?;
    owner.write(0x2B854, packet.wrapping_add(3), 1, 3)?;
    for (pcs, offset, width, value) in [
        ([0x2B858, 0x2B860], 7, 1, 0x62),
        ([0x2B864, 0x2B86C], 8, 2, 0),
        ([0x2B870, 0x2B878], 10, 2, 0),
        ([0x2B87C, 0x2B888], 12, 2, 0x200),
        ([0x2B890, 0x2B898], 14, 2, 0x100),
        ([0x2B89C, 0x2B8A4], 4, 1, red.wrapping_mul(intensity) >> 8),
        ([0x2B8A8, 0x2B8B4], 5, 1, green.wrapping_mul(intensity) >> 8),
        ([0x2B8B8, 0x2B8C4], 6, 1, blue.wrapping_mul(intensity) >> 8),
    ] {
        at(owner, FIRST, pcs, offset, width, value)?;
    }
    link(
        owner,
        FIRST,
        [
            0x2B8C8, 0x2B8D0, 0x2B8D4, 0x2B8D8, 0x2B8E8, 0x2B8EC, 0x2B8F0, 0x2B900,
        ],
    )?;
    let mode = owner.read32(0x2B904, FIRST)?.wrapping_add(0x10);
    owner.write(0x2B910, FIRST, 4, mode)?;
    owner.call(Call::Call62A9C {
        pc: 0x2B918,
        args: [mode, 0, 1, 0x128, 0],
    })?;
    link(
        owner,
        FIRST,
        [
            0x2B920, 0x2B928, 0x2B92C, 0x2B930, 0x2B940, 0x2B944, 0x2B948, 0x2B958,
        ],
    )?;
    let prior = owner.read32(0x2B95C, FIRST)?;
    let index = owner.read32(0x2B964, 0x7DB50)?;
    let next = prior.wrapping_add(12);
    owner.write(0x2B974, FIRST, 4, next)?;
    owner.write(
        0x2B978,
        CURSORS.wrapping_add(index.wrapping_shl(2)),
        4,
        next,
    )?;
    owner.write(0x2B97C, SECOND, 4, next)?;
    owner.write(0x2B980, prior.wrapping_add(15), 1, 3)?;
    for (pcs, offset, width, value) in [
        ([0x2B984, 0x2B98C], 7, 1, 0x62),
        ([0x2B990, 0x2B998], 8, 2, 0),
        ([0x2B99C, 0x2B9A4], 10, 2, 0),
        ([0x2B9A8, 0x2B9B0], 12, 2, 0x200),
        ([0x2B9B4, 0x2B9BC], 14, 2, 0x100),
    ] {
        at(owner, SECOND, pcs, offset, width, value)?;
    }
    // The original uses LBU separately for each inverse-intensity component.
    for (read_pc, cursor_pc, store_pc, offset) in [
        (0x2B9C0, 0x2B9C4, 0x2B9CC, 4),
        (0x2B9D0, 0x2B9D4, 0x2B9DC, 5),
        (0x2B9E0, 0x2B9E4, 0x2B9EC, 6),
    ] {
        let value = owner.read_masked_word(read_pc, GP + 0x84C, 0xFF)?;
        at(
            owner,
            SECOND,
            [cursor_pc, store_pc],
            offset,
            1,
            255u32.wrapping_sub(value),
        )?;
    }
    link(
        owner,
        SECOND,
        [
            0x2B9F0, 0x2B9F8, 0x2B9FC, 0x2BA00, 0x2BA10, 0x2BA14, 0x2BA18, 0x2BA28,
        ],
    )?;
    let mode = owner.read32(0x2BA2C, SECOND)?.wrapping_add(0x10);
    owner.write(0x2BA3C, SECOND, 4, mode)?;
    owner.call(Call::Call62A9C {
        pc: 0x2BA40,
        args: [mode, 0, 1, 0x148, 0],
    })?;
    link(
        owner,
        SECOND,
        [
            0x2BA48, 0x2BA50, 0x2BA54, 0x2BA58, 0x2BA68, 0x2BA6C, 0x2BA70, 0x2BA80,
        ],
    )?;
    let next = owner.read32(0x2BA84, SECOND)?.wrapping_add(12);
    let index = owner.read32(0x2BA8C, 0x7DB50)?;
    owner.write(0x2BA9C, SECOND, 4, next)?;
    owner.write(
        0x2BAA0,
        CURSORS.wrapping_add(index.wrapping_shl(2)),
        4,
        next,
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[derive(Default)]
    struct Packets {
        memory: crate::engine_globals::Globals,
        modes: Vec<Call>,
    }
    impl Owner for Packets {
        fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
            self.memory.read(pc, address, 4)
        }
        fn read_masked_word(
            &mut self,
            pc: u32,
            address: u32,
            mask: u32,
        ) -> Result<u32, ActorError> {
            let mut value = 0;
            for lane in 0..4 {
                if mask & (0xFF << (lane * 8)) != 0 {
                    value |= self.memory.read(pc, address + lane, 1)? << (lane * 8);
                }
            }
            Ok(value & mask)
        }
        fn write(
            &mut self,
            pc: u32,
            address: u32,
            width: u8,
            value: u32,
        ) -> Result<(), ActorError> {
            self.memory.write(pc, address, width, value)
        }
        fn call(&mut self, call: Call) -> Result<(), ActorError> {
            self.modes.push(call);
            let Call::Call62A9C { args, .. } = call;
            crate::startup_draw_mode::execute(self, args)
        }
    }
    impl crate::startup_draw_mode::Owner for Packets {
        fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
            self.memory.read(pc, address, 1).map(|v| v as u8)
        }
        fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
            self.memory.read(pc, address, 2).map(|v| v as u16)
        }
        fn write(
            &mut self,
            pc: u32,
            address: u32,
            width: u8,
            value: u32,
        ) -> Result<(), ActorError> {
            self.memory.write(pc, address, width, value)
        }
    }
    #[test]
    fn duel_flash_colors_dimensions_and_shared_ot_links() {
        let mut owner = Packets::default();
        for (address, value) in [
            (GP + 0x840, 180),
            (GP + 0x844, 70),
            (GP + 0x848, 255),
            (GP + 0x84C, 128),
            (0x7DB50, 1),
            (CURSORS + 4, 0x120000),
            (OT, 0x130000),
            (0x130000, 0xAB654321),
        ] {
            owner.memory.insert(address, value);
        }
        execute_2b7e8(&mut owner).unwrap();
        let read = |address| owner.memory.read(0, address, 4).unwrap();
        assert_eq!(read(0x120000), 0x03654321);
        assert_eq!(read(0x120004), 0x627F235A);
        assert_eq!(read(0x120008), 0);
        assert_eq!(read(0x12000C), 0x01000200);
        assert_eq!(read(0x120010) & 0xFFFFFF, 0x120000);
        assert_eq!(read(0x12001C), 0x03120010);
        assert_eq!(read(0x120020), 0x627F7F7F);
        assert_eq!(read(0x120024), 0);
        assert_eq!(read(0x120028), 0x01000200);
        assert_eq!(read(0x12002C) & 0xFFFFFF, 0x12001C);
        assert_eq!(read(0x130000), 0xAB12002C);
        assert_eq!(read(CURSORS + 4), 0x120038);
        assert_eq!(
            owner.modes,
            [
                Call::Call62A9C {
                    pc: 0x2B918,
                    args: [0x120010, 0, 1, 0x128, 0]
                },
                Call::Call62A9C {
                    pc: 0x2BA40,
                    args: [0x12002C, 0, 1, 0x148, 0]
                }
            ]
        );
    }
}
