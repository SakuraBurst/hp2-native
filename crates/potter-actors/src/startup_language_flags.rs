//!16020/1641C/16128/165A4: live flag buffers and textured Gouraud packets in the World's OT.
use crate::{ActorError, startup_main_menu::Owner};
use hp2_potter_static_world::{draw::Screen, gte::Gte};

pub(crate) fn draw(o: &mut impl Owner, screen: Screen, args: [u32; 7]) -> Result<(), ActorError> {
    let [x, y, z, tx, ty, index, selected] = args;
    for (pc, a, v) in [
        (0x165AC, 0x7E128, x),
        (0x165B8, 0x7E12C, y),
        (0x165FC, 0x7E130, z),
    ] {
        o.write(pc, a, 4, v)?;
    }
    let vertices = o.read(0x1602C, 0x7F3AC, 4)?;
    for r in 0..9u32 {
        for c in 0..9u32 {
            let p = vertices.wrapping_add((r * 9 + c) * 8);
            o.write(
                0x16054,
                p.wrapping_add(2),
                2,
                (-0x180i32 + c as i32 * 0x60) as u32,
            )?;
            o.write(0x1605C, p, 2, (-0x200i32 + r as i32 * 0x80) as u32)?;
            let tick = o.read(
                if index == selected { 0x1606C } else { 0x160BC },
                0x7FBF4,
                4,
            )?;
            let phase = (r + c).wrapping_add(index.wrapping_shl(2)).wrapping_shl(8);
            let value = o.read(
                if index == selected { 0x16088 } else { 0x160D8 },
                0x718F8 + ((tick.wrapping_shl(5).wrapping_sub(phase)) & 0xFFF) * 2,
                2,
            )? as u16 as i16 as i32;
            let z = if index == selected {
                value / 48
            } else {
                value / 64
            };
            o.write(
                if index == selected { 0x160B0 } else { 0x160F0 },
                p.wrapping_add(4),
                2,
                z as u32,
            )?;
        }
    }
    let flash = o.read(0x16420, 0x7F424, 1)?;
    let buffer = o.read(if flash == 1 { 0x16438 } else { 0x16498 }, 0x7FBFC, 4)?;
    for r in 0..9u32 {
        for c in 0..9u32 {
            let color = if flash == 1 {
                0
            } else {
                let tick = o.read(
                    if index == selected { 0x164BC } else { 0x16514 },
                    0x7FBF4,
                    4,
                )?;
                let phase = (r + c)
                    .wrapping_add(index.wrapping_shl(2))
                    .wrapping_shl(8)
                    .wrapping_add(0x800);
                let value = o.read(
                    if index == selected { 0x164D8 } else { 0x16530 },
                    0x718F8 + ((tick.wrapping_shl(5).wrapping_sub(phase)) & 0xFFF) * 2,
                    2,
                )? as u16 as i16 as i32;
                let level = if index == selected {
                    value / 48 + 128
                } else {
                    value / 96 + 64
                } as u32;
                level.wrapping_add(level << 8).wrapping_add(level << 16)
            };
            o.write(
                if flash == 1 { 0x1644C } else { 0x16574 },
                buffer.wrapping_add(0x288 + (r * 9 + c) * 4),
                4,
                color,
            )?;
        }
    }
    let mut gte = Gte {
        ofx: screen.ofx,
        ofy: screen.ofy,
        h: screen.h,
        dqa: screen.dqa,
        dqb: screen.dqb,
        ..Gte::default()
    };
    for (i, v) in gte.rt.iter_mut().enumerate() {
        *v = o.read(0x16158, 0x7CC94 + i as u32 * 2, 2)? as u16 as i16;
    }
    for (i, v) in gte.tr.iter_mut().enumerate() {
        *v = o.read(0x16158, 0x7CC94 + 20 + i as u32 * 4, 4)? as i32;
    }
    let split = |v: u32| {
        let v = v as i32;
        if v < 0 {
            let n = v.wrapping_neg();
            ((n >> 15).wrapping_neg(), (n & 0x7FFF).wrapping_neg())
        } else {
            (v >> 15, v & 0x7FFF)
        }
    };
    let parts = [split(x), split(y), split(z)];
    gte.ir = parts.map(|p| p.0 as i16);
    let hi = gte.mvmva_rt_ir(false).map(|v| v.wrapping_shl(3));
    gte.ir = parts.map(|p| p.1 as i16);
    let lo = gte.mvmva_rt_ir(true);
    let [lx, ly, lz] = lo;
    let [hx, hy, hz] = hi;
    gte.tr = [
        lx.wrapping_add(hx),
        ly.wrapping_add(hy),
        lz.wrapping_add(hz),
    ];
    for r in 0..9u32 {
        for c in 0..9u32 {
            let p = vertices.wrapping_add((r * 9 + c) * 8);
            let v = [
                o.read(0x63E18, p, 2)? as u16 as i16,
                o.read(0x63E18, p.wrapping_add(2), 2)? as u16 as i16,
                o.read(0x63E18, p.wrapping_add(4), 2)? as u16 as i16,
            ];
            gte.rtps(v);
            let xy = gte
                .sxy
                .get(2)
                .copied()
                .ok_or_else(|| ActorError::Range("flag GTE SXY2".into()))?;
            let slot = buffer.wrapping_add((c * 9 + r) * 4);
            o.write(0x63E28, slot, 4, xy)?;
            o.write(0x63E2C, slot.wrapping_add(0x144), 4, gte.ir0 as i32 as u32)?;
            let sy = (xy >> 16) as u16 as i16 as i32;
            o.write(
                0x163DC,
                slot.wrapping_add(2),
                2,
                ((sy >> 1) + (sy >> 3)) as u32,
            )?;
        }
    }
    for r in 0..8u32 {
        for c in 0..8u32 {
            let toggle = o.read(0x1665C, 0x7DB50, 4)?;
            let pointer = 0x7F77Cu32.wrapping_add(toggle.wrapping_mul(4));
            let p = o.read(0x16670, pointer, 4)?;
            for (a, b, off, pc) in [
                (r, c, 4, 0x16680),
                (r, c + 1, 16, 0x16690),
                (r + 1, c, 28, 0x166B0),
                (r + 1, c + 1, 40, 0x166BC),
            ] {
                let color = o.read(pc - 8, buffer.wrapping_add(0x288 + (a * 9 + b) * 4), 4)?;
                o.write(pc, p.wrapping_add(off), 4, color)?;
            }
            o.write(
                0x166C8,
                p.wrapping_add(14),
                2,
                ((0x1FE << 6) | (0x200 >> 4)) & 0xFFFF,
            )?;
            for (pc, off, v) in [
                (0x166D0, 36, c * 16),
                (0x166D4, 12, c * 16),
                (0x166DC, 48, c * 16 + 16),
                (0x166E0, 24, c * 16 + 16),
                (0x166E4, 25, ty.wrapping_add(r * 8)),
                (0x166E8, 13, ty.wrapping_add(r * 8)),
                (0x166F4, 49, ty.wrapping_add(r * 8 + 8)),
                (0x166F8, 37, ty.wrapping_add(r * 8 + 8)),
            ] {
                o.write(pc, p.wrapping_add(off), 1, v)?;
            }
            let page = ((tx & 0x3FF) >> 6) | 0x80 | ((ty & 0x100) >> 4) | ((ty & 0x200) << 2);
            o.write(0x16730, p.wrapping_add(26), 2, page)?;
            for (a, b, off, pc) in [
                (r, c, 8, 0x1673C),
                (r, c + 1, 20, 0x16754),
                (r + 1, c, 32, 0x1676C),
                (r + 1, c + 1, 44, 0x16784),
            ] {
                let src = buffer.wrapping_add((a * 9 + b) * 4);
                let sx = o.read(pc - 8, src, 2)?;
                o.write(pc, p.wrapping_add(off), 2, sx)?;
                let sy = o.read(pc + 4, src.wrapping_add(2), 2)?;
                o.write(
                    if off == 44 { 0x1679C } else { pc + 12 },
                    p.wrapping_add(off + 2),
                    2,
                    sy,
                )?;
            }
            o.write(0x16790, p.wrapping_add(3), 1, 12)?;
            o.write(0x16798, p.wrapping_add(7), 1, 0x3C)?;
            if index != selected {
                o.write(0x167BC, p.wrapping_add(7), 1, 0x3E)?;
            }
            let ot = o.read(0x167DC, 0x7FC00, 4)?;
            let tag = o.masked(0x167E0, p, 0xFF000000)?;
            let head = o.masked(0x167E4, ot, 0xFFFFFF)?;
            o.write(0x167F8, p, 4, tag | head)?;
            let high = o.masked(0x16800, ot, 0xFF000000)?;
            o.write(0x1681C, ot, 4, high | (p & 0xFFFFFF))?;
            o.write(0x16828, pointer, 4, p.wrapping_add(52))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    struct Missing(BTreeMap<u32, u32>);
    impl Owner for Missing {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.0
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing flag lane {a:x}")))
        }
        fn write(&mut self, _: u32, a: u32, _: u8, v: u32) -> Result<(), ActorError> {
            self.0.insert(a, v);
            Ok(())
        }
        fn call(&mut self, c: crate::startup_main_menu::Call) -> Result<u32, ActorError> {
            Err(ActorError::Range(format!("unexpected {c:?}")))
        }
    }
    #[test]
    fn missing_mesh_pointer_preserves_only_completed_translation_stores() {
        let mut o = Missing(BTreeMap::new());
        let screen = Screen {
            ofx: 0,
            ofy: 0,
            h: 240,
            dqa: 0,
            dqb: 0,
        };
        assert!(matches!(
            draw(&mut o, screen, [0, 0, 0x800, 0x200, 0x100, 0, 0]),
            Err(ActorError::Range(_))
        ));
        assert_eq!(o.0, [(0x7E128, 0), (0x7E12C, 0), (0x7E130, 0x800)].into());
    }
}
