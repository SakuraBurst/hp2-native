//! Source2FA08..2FBAC: textured screen quads on the shared UI packet and OT owner.
use crate::{ActorError, startup_ui_primitives::Owner};

/// Emits both original death-overlay quads, retaining source load/store order and the tail cursor.
pub fn execute(owner: &mut impl Owner) -> Result<(), ActorError> {
    let index = owner.read32(0x2FA34, 0x7DB50)?;
    let video = owner.read32(0x2FA3C, 0x7CB94)?;
    let ot = owner.read32(0x2FA44, 0x7FC00)?.wrapping_add(12);
    let amount = (owner.read32(0x2FA4C, 0x7E548)? as i32 >> 12) as u32;
    let inverse = !amount;
    let cursor = 0x7F77Cu32.wrapping_add(index.wrapping_shl(2));
    let packet = owner.read32(0x2FA64, cursor)?;
    let tpage = 0x100 | (u32::from(video != 0) << 4);
    for (pc, offset, width, value) in [
        (0x2FA6C, 0x14, 1, 255),
        (0x2FA70, 0x24, 1, 255),
        (0x2FA78, 0x10, 2, 256),
        (0x2FA7C, 0x20, 2, 256),
        (0x2FA88, 3, 1, 9),
    ] {
        owner.write(pc, packet.wrapping_add(offset), width, value)?;
    }
    let tag = owner.read_masked_word(0x2FA8C, packet, 0xFF000000)?;
    for (pc, offset, width, value) in [
        (0x2FA94, 7, 1, 0x2E),
        (0x2FA98, 0xC, 1, amount),
        (0x2FA9C, 0xD, 1, amount),
        (0x2FAA0, 0x15, 1, amount),
        (0x2FAA4, 0x1C, 1, amount),
        (0x2FAA8, 0x1D, 1, inverse),
        (0x2FAAC, 0x25, 1, inverse),
        (0x2FAB0, 8, 2, 0),
        (0x2FAB4, 10, 2, 0),
        (0x2FAB8, 0x12, 2, 0),
        (0x2FABC, 0x18, 2, 0),
        (0x2FAC0, 0x1A, 2, 255),
        (0x2FAC4, 0x22, 2, 255),
        (0x2FAC8, 6, 1, 128),
        (0x2FACC, 5, 1, 128),
        (0x2FAD0, 4, 1, 128),
        (0x2FAD4, 0xE, 2, 0),
        (0x2FAD8, 0x16, 2, tpage),
    ] {
        owner.write(pc, packet.wrapping_add(offset), width, value)?;
    }
    let prior = owner.read_masked_word(0x2FADC, ot, 0xFFFFFF)?;
    owner.write(0x2FAEC, packet, 4, tag | prior)?;
    let high = owner.read_masked_word(0x2FAF0, ot, 0xFF000000)?;
    owner.write(0x2FB04, ot, 4, high | (packet & 0xFFFFFF))?;
    for (pc, offset, width, value) in [
        (0x2FB08, 0x2B, 1, 9),
        (0x2FB0C, 0x30, 2, 256),
        (0x2FB10, 0x40, 2, 256),
    ] {
        owner.write(pc, packet.wrapping_add(offset), width, value)?;
    }
    let second = packet.wrapping_add(0x28);
    let tag = owner.read_masked_word(0x2FB14, second, 0xFF000000)?;
    for (pc, offset, width, value) in [
        (0x2FB1C, 0x2F, 1, 0x2E),
        (0x2FB20, 0x34, 1, 0),
        (0x2FB24, 0x35, 1, amount),
        (0x2FB28, 0x3C, 1, inverse),
        (0x2FB2C, 0x3D, 1, amount),
        (0x2FB30, 0x44, 1, 0),
        (0x2FB34, 0x45, 1, inverse),
        (0x2FB38, 0x4C, 1, inverse),
        (0x2FB3C, 0x4D, 1, inverse),
        (0x2FB40, 0x32, 2, 0),
        (0x2FB44, 0x38, 2, 511),
        (0x2FB48, 0x3A, 2, 0),
        (0x2FB4C, 0x42, 2, 255),
        (0x2FB50, 0x48, 2, 511),
        (0x2FB54, 0x4A, 2, 255),
        (0x2FB58, 0x2E, 1, 128),
        (0x2FB5C, 0x2D, 1, 128),
        (0x2FB60, 0x2C, 1, 128),
        (0x2FB64, 0x36, 2, 0),
        (0x2FB68, 0x3E, 2, tpage | 4),
    ] {
        owner.write(pc, packet.wrapping_add(offset), width, value)?;
    }
    let prior = owner.read_masked_word(0x2FB6C, ot, 0xFFFFFF)?;
    owner.write(0x2FB84, second, 4, tag | prior)?;
    let high = owner.read_masked_word(0x2FB88, ot, 0xFF000000)?;
    let index = owner.read32(0x2FB90, 0x7DB50)?;
    owner.write(0x2FBA4, ot, 4, high | (second & 0xFFFFFF))?;
    owner.write(
        0x2FBAC,
        0x7F77Cu32.wrapping_add(index.wrapping_shl(2)),
        4,
        packet.wrapping_add(0x50),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[derive(Default)]
    struct Packets(crate::engine_globals::Globals);
    impl Owner for Packets {
        fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
            self.0.read(pc, a, 1).map(|v| v as u8)
        }
        fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
            self.0.read(pc, a, 4)
        }
        fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.0.write(pc, a, w, v)
        }
    }
    #[test]
    fn death_quads_bytes_links_and_cursor() {
        for amount in [0x1000, 0x8000] {
            let mut p = Packets::default();
            for (a, v) in [
                (0x7DB50, 1),
                (0x7CB94, 0),
                (0x7FC00, 0x130000),
                (0x7E548, amount),
                (0x7F780, 0x120000),
                (0x13000C, 0xAB654321),
            ] {
                p.0.insert(a, v);
            }
            for a in (0x120000..0x120050).step_by(4) {
                p.0.insert(a, 0xCCCCCCCC);
            }
            execute(&mut p).unwrap();
            let u = amount >> 12;
            let inv = (!u) & 255;
            let expected = [
                0x09654321,
                0x2E808080,
                0,
                u | (u << 8),
                256,
                255 | (u << 8) | 0x1000000,
                0xFF0000,
                u | (inv << 8) | 0xCCCC0000,
                0xFF0100,
                255 | (inv << 8) | 0xCCCC0000,
                0x09120000,
                0x2E808080,
                256,
                u << 8,
                511,
                inv | (u << 8) | 0x1040000,
                0xFF0100,
                (inv << 8) | 0xCCCC0000,
                0xFF01FF,
                inv | (inv << 8) | 0xCCCC0000,
            ];
            for (i, v) in expected.into_iter().enumerate() {
                assert_eq!(p.0.read(0, 0x120000 + 4 * i as u32, 4), Ok(v), "word{i}");
            }
            assert_eq!(p.0.read(0, 0x13000C, 4), Ok(0xAB120028));
            assert_eq!(p.0.read(0, 0x7F780, 4), Ok(0x120050));
        }
    }
}
