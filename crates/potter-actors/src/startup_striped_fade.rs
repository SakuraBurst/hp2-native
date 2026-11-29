//! Source striped Gouraud fade `2ACF0`, with closing/opening callbacks `2B2D0/2B338`.
//! Every packet store retains its source PC and order, including intermediate halfwords.
use crate::{
    ActorError,
    startup_fade_draw::{Call, Owner},
};

fn half(o: &mut impl Owner, pc: u32, address: u32) -> Result<u32, ActorError> {
    let shift = (address & 2) * 8;
    Ok(o.read_masked_word(pc, address & !3, 0xFFFF << shift)? >> shift)
}
fn signed(v: u32) -> i32 {
    i32::from(v as i16)
}
fn scaled(v: u32, amount: i32, negate: bool) -> u32 {
    let v = amount.wrapping_mul(signed(v));
    (if negate { v.wrapping_neg() } else { v } >> 10) as u32
}
fn screen_y(v: u32) -> u32 {
    let v = signed(v);
    (v >> 1).wrapping_add(v >> 3).wrapping_add(120) as u32
}
fn link(o: &mut impl Owner, p: u32, pcs: [u32; 6]) -> Result<(), ActorError> {
    let ot = o.read32(pcs[0], 0x7FC00)?;
    let tag = o.read_masked_word(pcs[1], p, 0xFF000000)?;
    let head = o.read_masked_word(pcs[2], ot, 0xFFFFFF)?;
    o.write(pcs[3], p, 4, tag | head)?;
    let tag = o.read_masked_word(pcs[4], ot, 0xFF000000)?;
    o.write(pcs[5], ot, 4, tag | (p & 0xFFFFFF))
}
fn draw(o: &mut impl Owner) -> Result<(), ActorError> {
    let pos = half(o, 0x2ACF8, 0x7D14C)?;
    let mut amount = 256u32.wrapping_sub(pos);
    let index = o.read32(0x2AD20, 0x7DB50)?;
    let mut p = o.read32(0x2AD30, 0x7F77Cu32.wrapping_add(index.wrapping_mul(4)))?;
    if signed(amount) < 0 {
        amount = 0;
    }
    if signed(amount) > 256 {
        amount = 256;
    }
    let amount = signed(amount);
    let count = o.read32(0x2AD58, 0x7E038)?;
    let mut i = 0u32;
    if count != 0 {
        loop {
            let (a, b) = if i == 0 {
                (0, 1)
            } else {
                let count = o.read32(0x2ADA8, 0x7E038)?;
                if i == count.wrapping_sub(1) {
                    (count.wrapping_sub(2), i)
                } else {
                    (i.wrapping_sub(1), i.wrapping_add(1))
                }
            };
            let a = 0x7D170u32.wrapping_add(a.wrapping_mul(4));
            let b = 0x7D170u32.wrapping_add(b.wrapping_mul(4));
            for (pc, off, v) in [
                (0x2ADD4, 3, 8),
                (0x2ADD8, 7, 0x3A),
                (0x2ADDC, 6, 255),
                (0x2ADE0, 5, 255),
                (0x2ADE4, 4, 255),
                (0x2ADE8, 14, 255),
                (0x2ADEC, 13, 255),
                (0x2ADF0, 12, 255),
                (0x2ADF4, 22, 255),
                (0x2ADF8, 21, 255),
                (0x2ADFC, 20, 255),
                (0x2AE00, 30, 255),
                (0x2AE04, 29, 255),
                (0x2AE08, 28, 255),
            ] {
                o.write(pc, p.wrapping_add(off), 1, v)?;
            }
            let v = scaled(half(o, 0x2AE0C, a)?, amount, false);
            o.write(0x2AE20, p.wrapping_add(8), 2, v)?;
            let v = scaled(half(o, 0x2AE24, a.wrapping_add(2))?, amount, true);
            o.write(0x2AE3C, p.wrapping_add(10), 2, v)?;
            let v = scaled(half(o, 0x2AE48, b)?, amount, false);
            o.write(0x2AE5C, p.wrapping_add(16), 2, v)?;
            let v = scaled(half(o, 0x2AE60, b.wrapping_add(2))?, amount, true);
            let y = half(o, 0x2AE6C, p.wrapping_add(10))?;
            let x = half(o, 0x2AE70, p.wrapping_add(8))?;
            o.write(0x2AE78, p.wrapping_add(10), 2, y.wrapping_mul(2))?;
            o.write(0x2AE80, p.wrapping_add(8), 2, x.wrapping_mul(2))?;
            o.write(0x2AE90, p.wrapping_add(18), 2, v)?;
            let x = half(o, 0x2AE94, p.wrapping_add(16))?;
            let y = half(o, 0x2AE98, p.wrapping_add(18))?;
            o.write(0x2AEA4, p.wrapping_add(16), 2, x.wrapping_mul(2))?;
            o.write(0x2AEA8, p.wrapping_add(18), 2, y.wrapping_mul(2))?;
            let v = half(o, 0x2AEAC, a)?;
            o.write(0x2AEB4, p.wrapping_add(24), 2, v)?;
            let v = half(o, 0x2AEB8, a.wrapping_add(2))?;
            o.write(0x2AEC4, p.wrapping_add(26), 2, v.wrapping_neg())?;
            let v = half(o, 0x2AEC8, b)?;
            let x = half(o, 0x2AECC, p.wrapping_add(16))?;
            o.write(0x2AED0, p.wrapping_add(32), 2, v)?;
            let y3 = half(o, 0x2AED4, b.wrapping_add(2))?.wrapping_neg();
            let x0 = half(o, 0x2AED8, p.wrapping_add(8))?;
            o.write(0x2AEE0, p.wrapping_add(16), 2, x.wrapping_add(256))?;
            let x2 = half(o, 0x2AEE4, p.wrapping_add(24))?;
            o.write(0x2AEEC, p.wrapping_add(8), 2, x0.wrapping_add(256))?;
            let y0 = half(o, 0x2AEF0, p.wrapping_add(10))?;
            o.write(0x2AEF8, p.wrapping_add(24), 2, x2.wrapping_add(256))?;
            let y1 = half(o, 0x2AEFC, p.wrapping_add(18))?;
            o.write(0x2AF04, p.wrapping_add(34), 2, y3)?;
            o.write(0x2AF20, p.wrapping_add(10), 2, screen_y(y0))?;
            let y2 = half(o, 0x2AF30, p.wrapping_add(26))?;
            o.write(0x2AF38, p.wrapping_add(18), 2, screen_y(y1))?;
            o.write(0x2AF60, p.wrapping_add(26), 2, screen_y(y2))?;
            let x3 = half(o, 0x2AF64, p.wrapping_add(32))?;
            o.write(0x2AF70, p.wrapping_add(32), 2, x3.wrapping_add(256))?;
            let x2 = signed(half(o, 0x2AF74, p.wrapping_add(24))?);
            o.write(0x2AF84, p.wrapping_add(34), 2, screen_y(y3))?;
            if x2 < -256 {
                o.write(0x2AF88, p.wrapping_add(24), 2, (-256i32) as u32)?;
            }
            if signed(half(o, 0x2AF8C, p.wrapping_add(24))?) > 640 {
                o.write(0x2AFA0, p.wrapping_add(24), 2, 640)?;
            }
            for (off, lo_read, lo_store, hi_read, hi_store, max) in [
                (32, 0x2AFA4, 0x2AFB8, 0x2AFBC, 0x2AFD0, 640),
                (26, 0x2AFD4, 0x2AFE8, 0x2AFEC, 0x2B000, 511),
                (34, 0x2B004, 0x2B018, 0x2B01C, 0x2B030, 511),
            ] {
                if signed(half(o, lo_read, p.wrapping_add(off))?) < -256 {
                    o.write(lo_store, p.wrapping_add(off), 2, (-256i32) as u32)?;
                }
                if signed(half(o, hi_read, p.wrapping_add(off))?) > max {
                    o.write(hi_store, p.wrapping_add(off), 2, max as u32)?;
                }
            }
            link(o, p, [0x2B03C, 0x2B040, 0x2B044, 0x2B054, 0x2B058, 0x2B068])?;
            p = p.wrapping_add(36);
            for (pc, off, v) in [
                (0x2B06C, 3, 8),
                (0x2B070, 7, 0x3A),
                (0x2B074, 6, 0),
                (0x2B078, 5, 0),
                (0x2B07C, 4, 0),
                (0x2B080, 14, 0),
                (0x2B084, 13, 0),
                (0x2B088, 12, 0),
                (0x2B08C, 22, 255),
                (0x2B090, 21, 255),
                (0x2B094, 20, 255),
                (0x2B098, 30, 255),
                (0x2B09C, 29, 255),
                (0x2B0A0, 28, 255),
            ] {
                o.write(pc, p.wrapping_add(off), 1, v)?;
            }
            let v = scaled(half(o, 0x2B0A4, a)?, amount, false);
            o.write(0x2B0B8, p.wrapping_add(24), 2, v)?;
            o.write(0x2B0BC, p.wrapping_add(8), 2, v)?;
            let v = scaled(half(o, 0x2B0C0, a.wrapping_add(2))?, amount, true);
            o.write(0x2B0D8, p.wrapping_add(26), 2, v)?;
            o.write(0x2B0DC, p.wrapping_add(10), 2, v)?;
            let v = scaled(half(o, 0x2B0E0, b)?, amount, false);
            o.write(0x2B0F4, p.wrapping_add(32), 2, v)?;
            o.write(0x2B0F8, p.wrapping_add(16), 2, v)?;
            let v = scaled(half(o, 0x2B0FC, b.wrapping_add(2))?, amount, true);
            i = i.wrapping_add(1);
            let x = half(o, 0x2B10C, p.wrapping_add(24))?;
            o.write(0x2B124, p.wrapping_add(34), 2, v)?;
            o.write(0x2B128, p.wrapping_add(18), 2, v)?;
            o.write(0x2B12C, p.wrapping_add(24), 2, x.wrapping_mul(2))?;
            let y = half(o, 0x2B130, p.wrapping_add(26))?;
            let y3 = half(o, 0x2B134, p.wrapping_add(34))?;
            o.write(0x2B13C, p.wrapping_add(26), 2, y.wrapping_mul(2))?;
            let x3 = half(o, 0x2B140, p.wrapping_add(32))?;
            o.write(0x2B148, p.wrapping_add(34), 2, y3.wrapping_mul(2))?;
            let x1 = half(o, 0x2B14C, p.wrapping_add(16))?;
            o.write(0x2B154, p.wrapping_add(32), 2, x3.wrapping_mul(2))?;
            let x0 = half(o, 0x2B158, p.wrapping_add(8))?;
            o.write(0x2B160, p.wrapping_add(16), 2, x1.wrapping_add(256))?;
            let y0 = half(o, 0x2B164, p.wrapping_add(10))?;
            o.write(0x2B178, p.wrapping_add(8), 2, x0.wrapping_add(256))?;
            let x2 = half(o, 0x2B17C, p.wrapping_add(24))?;
            o.write(0x2B188, p.wrapping_add(24), 2, x2.wrapping_add(256))?;
            let y1 = half(o, 0x2B18C, p.wrapping_add(18))?;
            let x3 = half(o, 0x2B1A8, p.wrapping_add(32))?;
            o.write(0x2B1B0, p.wrapping_add(10), 2, screen_y(y0))?;
            o.write(0x2B1B4, p.wrapping_add(18), 2, screen_y(y1))?;
            let y2 = half(o, 0x2B1B8, p.wrapping_add(26))?;
            o.write(0x2B1D0, p.wrapping_add(32), 2, x3.wrapping_add(256))?;
            let y3 = half(o, 0x2B1D4, p.wrapping_add(34))?;
            o.write(0x2B1DC, p.wrapping_add(26), 2, screen_y(y2))?;
            let ot = o.read32(0x2B1E4, 0x7FC00)?;
            o.write(0x2B1FC, p.wrapping_add(34), 2, screen_y(y3))?;
            let tag = o.read_masked_word(0x2B204, p, 0xFF000000)?;
            let head = o.read_masked_word(0x2B208, ot, 0xFFFFFF)?;
            o.write(0x2B218, p, 4, tag | head)?;
            let tag = o.read_masked_word(0x2B220, ot, 0xFF000000)?;
            let count = o.read32(0x2B224, 0x7E038)?;
            o.write(0x2B238, ot, 4, tag | (p & 0xFFFFFF))?;
            p = p.wrapping_add(36);
            if i >= count {
                break;
            }
        }
    }
    o.call(Call::Call62A9C {
        pc: 0x2B250,
        args: [p, 0, 1, 0x40, 0],
    })?;
    link(o, p, [0x2B268, 0x2B26C, 0x2B270, 0x2B284, 0x2B288, 0x2B29C])?;
    let index = o.read32(0x2B2A4, 0x7DB50)?;
    o.write(
        0x2B2B4,
        0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
        4,
        p.wrapping_add(12),
    )
}
/// Draw the original stripes, then advance the closing or opening callback once.
/// Earlier stores survive a typed owner failure, as in the source instructions.
pub fn execute(o: &mut impl Owner, opening: bool) -> Result<(), ActorError> {
    draw(o)?;
    if opening {
        let pos = o.read32(0x2B348, 0x7D14C)?;
        let step = o.read32(0x2B34C, 0x7D150)?;
        let pos = pos.wrapping_sub(step);
        o.write(0x2B364, 0x7D14C, 4, pos)?;
        if (step.wrapping_mul(2).wrapping_neg() as i32) >= pos as i32 {
            o.write(0x299B8, 0x7D148, 4, 1)?;
            o.write(0x299C0, 0x7DB58, 4, 0)?;
        }
    } else {
        if o.read32(0x2B2E0, 0x7D148)? == 0 {
            let pos = o.read32(0x2B2F0, 0x7D14C)?;
            let step = o.read32(0x2B2F4, 0x7D150)?;
            o.write(0x2B300, 0x7D14C, 4, pos.wrapping_add(step))?;
        }
        let step = o.read32(0x2B304, 0x7D150)?;
        let pos = o.read32(0x2B308, 0x7D14C)?;
        if (step.wrapping_mul(2).wrapping_add(256) as i32) < pos as i32 {
            o.write(0x299D0, 0x7D148, 4, 1)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    struct Memory(BTreeMap<u32, u8>);
    impl Owner for Memory {
        fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
            self.read_masked_word(pc, a, u32::MAX)
        }
        fn read_masked_word(&mut self, pc: u32, a: u32, mask: u32) -> Result<u32, ActorError> {
            let mut v = 0;
            for i in 0..4 {
                if mask & (255 << (i * 8)) != 0 {
                    v |=
                        u32::from(*self.0.get(&(a + i)).ok_or_else(|| {
                            ActorError::Range(format!("missing {a:x} at {pc:x}"))
                        })?) << (i * 8);
                }
            }
            Ok(v & mask)
        }
        fn write(&mut self, _pc: u32, a: u32, width: u8, v: u32) -> Result<(), ActorError> {
            for i in 0..u32::from(width) {
                self.0.insert(a + i, (v >> (i * 8)) as u8);
            }
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<(), ActorError> {
            let Call::Call62A9C { pc, args } = c;
            assert_eq!((pc, args[1..].to_vec()), (0x2B250, vec![0, 1, 0x40, 0]));
            // Source62A9C's tag and GP0(E1), GP0(E2), with the same arguments.
            self.write(pc, args[0], 4, 0x02000000)?;
            self.write(pc, args[0] + 4, 4, 0xE1000240)?;
            self.write(pc, args[0] + 8, 4, 0xE2000000)
        }
    }
    fn memory(pos: u32, count: u32) -> Memory {
        let mut m = Memory(BTreeMap::new());
        for (a, v) in [
            (0x7D14C, pos),
            (0x7D150, 4),
            (0x7D148, 0),
            (0x7DB58, 0x2B2D0),
            (0x7DB50, 0),
            (0x7F77C, 0x10000),
            (0x7FC00, 0x20000),
            (0x20000, 0xFFFFFF),
            (0x7E038, count),
            (0x7D170, 0xFE00FC00),
            (0x7D174, 0x02000400),
        ] {
            m.write(0, a, 4, v).unwrap();
        }
        m
    }
    fn words(m: &mut Memory, p: u32) -> Vec<u32> {
        (0..9)
            .map(|i| {
                m.read_masked_word(
                    0,
                    p + i * 4,
                    if i == 3 || i == 5 || i == 7 {
                        0xFFFFFF
                    } else {
                        u32::MAX
                    },
                )
                .unwrap()
            })
            .collect()
    }
    #[test]
    fn source_packet_words_two_stripes_and_draw_mode_order() {
        let mut m = memory(128, 2);
        draw(&mut m).unwrap();
        //2AE20..2B030: signed scaling, doubling, screen transform and outer clamps.
        assert_eq!(
            words(&mut m, 0x10000),
            vec![
                0x08FFFFFF, 0x3AFFFFFF, 0x00C80000, 0x00FFFFFF, 0x00280200, 0x00FFFFFF, 0x01B8FF00,
                0x00FFFFFF, 0xFF380280
            ]
        );
        //2B0B8..2B1FC: black inner edge, white outer edge; linked after the solid quad.
        assert_eq!(
            words(&mut m, 0x10024),
            vec![
                0x08010000, 0x3A000000, 0x00A00080, 0, 0x00500180, 0x00FFFFFF, 0x00C80000,
                0x00FFFFFF, 0x00280200
            ]
        );
        assert_eq!(m.read32(0, 0x10048).unwrap(), 0x08010024);
        assert_eq!(m.read32(0, 0x10090).unwrap(), 0x0201006C);
        assert_eq!(m.read32(0, 0x20000).unwrap(), 0x10090);
        assert_eq!(m.read32(0, 0x7F77C).unwrap(), 0x1009C);
    }
    #[test]
    fn unsigned_position_and_source_signed_halfword_clamp() {
        let mut m = memory(257, 1);
        draw(&mut m).unwrap();
        assert_eq!(m.read32(0, 0x10024 + 8).unwrap(), 0x00780100);
        // LHU followed by sign extension of (256-pos), rather than a signed load of pos.
        let mut m = memory(0xFFFF, 1);
        draw(&mut m).unwrap();
        assert_eq!(m.read32(0, 0x10024 + 8).unwrap(), 0x00C80000);
    }
    #[test]
    fn completion_threshold_is_strict_and_opening_clears_callback() {
        let mut m = memory(260, 0);
        execute(&mut m, false).unwrap();
        assert_eq!(m.read32(0, 0x7D148).unwrap(), 0);
        execute(&mut m, false).unwrap();
        assert_eq!(m.read32(0, 0x7D148).unwrap(), 1);
        let mut m = memory(u32::MAX - 3, 0);
        execute(&mut m, true).unwrap();
        assert_eq!(m.read32(0, 0x7D14C).unwrap() as i32, -8);
        assert_eq!(m.read32(0, 0x7DB58).unwrap(), 0);
    }
    #[test]
    fn missing_cursor_or_ot_is_a_typed_error_with_completed_stores() {
        let mut m = memory(128, 1);
        m.0.remove(&0x7F77C);
        assert!(matches!(draw(&mut m), Err(ActorError::Range(_))));
        let mut m = memory(128, 1);
        m.0.remove(&0x7FC00);
        assert!(matches!(draw(&mut m), Err(ActorError::Range(_))));
        assert_eq!(m.read32(0, 0x10000 + 8).unwrap(), 0x00C80000);
        assert!(!m.0.contains_key(&0x10024));
    }
}
