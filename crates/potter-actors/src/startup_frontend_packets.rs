//! Source11D7C,1208C,12654 and168A4, writing the existing native frontend packet arrays.
mod select;
use crate::{
    ActorError,
    startup_main_menu::{Call, Owner},
};
fn link(o: &mut impl Owner, p: u32, ot: u32, pcs: [u32; 5]) -> Result<(), ActorError> {
    let tag = o.masked(pcs[0], p, 0xFF000000)?;
    let head = o.masked(pcs[1], ot, 0xFFFFFF)?;
    o.write(pcs[2], p, 4, tag | head)?;
    let head = o.masked(pcs[3], ot, 0xFF000000)?;
    o.write(pcs[4], ot, 4, head | (p & 0xFFFFFF))
}
struct Draw<'a, T>(&'a mut T);
impl<T: Owner> crate::startup_draw_mode::Owner for Draw<'_, T> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.0.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.0.read(p, a, 2).map(|v| v as u16)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.write(p, a, w, v)
    }
}
fn mode(o: &mut impl Owner, p: u32, tpage: u32) -> Result<(), ActorError> {
    crate::startup_draw_mode::execute(&mut Draw(o), [p, 0, 1, tpage, 0])
}
fn clut(x: u32, y: u32) -> u32 {
    ((y << 6) | ((x as i32 >> 4) as u32 & 63)) & 0xFFFF
}
/// Source11D7C. Arguments are a0..a3 followed by the nine original stack arguments.
pub fn sprite(o: &mut impl Owner, args: [u32; 13]) -> Result<(), ActorError> {
    let [
        depth,
        order,
        width,
        height,
        tx,
        ty,
        x,
        y,
        u,
        cx,
        cy,
        blend,
        color,
    ] = args;
    let (bits, step, mut pixel_u, clut, offset) = match depth {
        16 => (2, 64, tx, 0, u),
        8 => (1, 128, 0, clut(cx, cy), (u as i32 >> 1) as u32),
        _ => (0, 256, tx, clut(cx, cy), (u as i32 >> 2) as u32),
    };
    let mut remaining = width as i32;
    let mut x = x;
    let mut page = tx;
    while remaining > 0 {
        let index = o.read(0x11E74, 0x7DB50, 4)?;
        let p = o.read(0x11E84, 0x7F77Cu32.wrapping_add(index.wrapping_mul(4)), 4)?;
        let w = remaining.min(step) as u32;
        for (pc, off, n, v) in [
            (0x11E9C, 3, 1, 4),
            (0x11EA4, 7, 1, 0x64),
            (0x11EA8, 8, 2, x),
            (0x11EB0, 16, 2, w),
            (0x11EB4, 10, 2, y),
            (0x11EC4, 12, 1, pixel_u.wrapping_add(u)),
            (0x11ED8, 18, 2, height.wrapping_sub(1)),
            (0x11EE4, 6, 1, color),
            (0x11EF0, 5, 1, color),
            (0x11EF8, 14, 2, clut),
            (0x11EFC, 4, 1, color),
            (0x11F08, 13, 1, ty),
        ] {
            o.write(pc, p.wrapping_add(off), n, v)?;
        }
        while o.read(0x11F0C, p.wrapping_add(12), 1)? >= step as u32 {
            let value = o
                .read(0x11F0C, p.wrapping_add(12), 1)?
                .wrapping_sub(step as u32);
            o.write(0x11F18, p.wrapping_add(12), 1, value)?;
        }
        if blend != 0 {
            let command = o.read(0x11F3C, p.wrapping_add(7), 1)?;
            o.write(0x11F48, p.wrapping_add(7), 1, command | 2)?;
        }
        let ot = o
            .read(0x11F60, 0x7FC00, 4)?
            .wrapping_add(order.wrapping_mul(4));
        link(o, p, ot, [0x11F64, 0x11F6C, 0x11F7C, 0x11F84, 0x11F94])?;
        let tpage = (bits << 7)
            | if blend == 0 {
                0
            } else {
                (blend.wrapping_sub(1) & 3) << 5
            }
            | ((ty & 0x100) >> 4)
            | ((ty & 0x200) << 2)
            | ((page.wrapping_add(offset) & 0x3FF) >> 6);
        mode(o, p.wrapping_add(20), tpage)?;
        let ot = o
            .read(0x11FF8, 0x7FC00, 4)?
            .wrapping_add(order.wrapping_mul(4));
        link(
            o,
            p.wrapping_add(20),
            ot,
            [0x11FFC, 0x12004, 0x12014, 0x12018, 0x12028],
        )?;
        let index = o.read(0x12034, 0x7DB50, 4)?;
        o.write(
            0x12044,
            0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
            4,
            p.wrapping_add(32),
        )?;
        x = x.wrapping_add(step as u32);
        remaining -= step;
        pixel_u = pixel_u.wrapping_add(step as u32);
        page = page.wrapping_add(64);
    }
    Ok(())
}
/// Source1208C for its reached frontend depth8, normal orientation and 8.8 scales.
/// Other depth/mode-nine clipping branches remain explicit errors.
pub fn quad(o: &mut impl Owner, args: [u32; 16]) -> Result<(), ActorError> {
    let [
        depth,
        order,
        width,
        height,
        tx,
        ty,
        x,
        y,
        u,
        cx,
        cy,
        blend,
        color,
        sx,
        sy,
        flip,
    ] = args;
    if depth != 8 || flip != 0 || o.read(0x12174, 0x7DBB8, 4)? == 9 {
        return Err(ActorError::Unsupported {
            what: "1208C frontend quad depth/orientation/clipping".into(),
            site: None,
        });
    }
    let height = (height as i32).wrapping_mul(sy as i32) >> 8;
    let bottom = y.wrapping_add(height as u32).wrapping_sub(1);
    let vbottom = ty.wrapping_add(height as u32).wrapping_sub(1);
    let tpage_base =
        0x80 | if blend == 0 {
            0
        } else {
            (blend.wrapping_sub(1) & 3) << 5
        } | ((ty & 0x100) >> 4);
    let mut remaining = width as i32;
    let mut x = x;
    let mut pixel_u = 0u32;
    let mut page = tx;
    while remaining > 0 {
        let index = o.read(0x12204, 0x7DB50, 4)?;
        let p = o.read(0x12214, 0x7F77Cu32.wrapping_add(index.wrapping_mul(4)), 4)?;
        let w = remaining.min(128) as u32;
        let dw = (w as i32).wrapping_mul(sx as i32) >> 8;
        for (pc, off, n, v) in [
            (0x12238, 3, 1, 9),
            (0x12240, 7, 1, 0x2C),
            (0x12244, 24, 2, x),
            (0x12248, 8, 2, x),
            (0x12258, 32, 2, x.wrapping_add(dw as u32)),
            (0x1225C, 16, 2, x.wrapping_add(dw as u32)),
            (0x12284, 18, 2, y),
            (0x12288, 10, 2, y),
            (0x1228C, 34, 2, bottom),
            (0x12290, 26, 2, bottom),
            (0x122B4, 6, 1, color),
            (0x122C0, 5, 1, color),
            (0x122C8, 14, 2, clut(cx, cy)),
            (
                0x122CC,
                22,
                2,
                tpage_base
                    | ((ty & 0x200) << 2)
                    | ((page.wrapping_add((u as i32 >> 1) as u32) & 0x3FF) >> 6),
            ),
            (0x122D0, 21, 1, ty),
            (0x122D4, 13, 1, ty),
            (0x122D8, 37, 1, vbottom),
            (0x122DC, 29, 1, vbottom),
            (0x122E0, 4, 1, color),
            (0x122F0, 12, 1, pixel_u.wrapping_add(u)),
            (0x122F8, 28, 1, pixel_u.wrapping_add(u)),
            (0x12304, 36, 1, pixel_u.wrapping_add(u).wrapping_add(w)),
            (0x1230C, 20, 1, pixel_u.wrapping_add(u).wrapping_add(w)),
        ] {
            o.write(pc, p.wrapping_add(off), n, v)?;
        }
        while o.read(0x12310, p.wrapping_add(12), 1)? >= 128 {
            let v = o.read(0x12310, p.wrapping_add(12), 1)?.wrapping_sub(128);
            o.write(0x1231C, p.wrapping_add(12), 1, v)?;
            let v = o.read(0x12320, p.wrapping_add(28), 1)?.wrapping_sub(128);
            o.write(0x12334, p.wrapping_add(28), 1, v)?;
        }
        let v = o.read(0x12338, p.wrapping_add(12), 1)?.wrapping_add(w);
        o.write(0x12344, p.wrapping_add(36), 1, v)?;
        o.write(0x12348, p.wrapping_add(20), 1, v)?;
        if blend != 0 {
            let c = o.read(0x1235C, p.wrapping_add(7), 1)?;
            o.write(0x12368, p.wrapping_add(7), 1, c | 2)?;
        }
        let ot = o
            .read(0x12388, 0x7FC00, 4)?
            .wrapping_add(order.wrapping_mul(4));
        link(o, p, ot, [0x12390, 0x1239C, 0x123AC, 0x123B4, 0x123D0])?;
        let index = o.read(0x123BC, 0x7DB50, 4)?;
        o.write(
            0x123D8,
            0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
            4,
            p.wrapping_add(40),
        )?;
        x = x.wrapping_add(dw as u32);
        pixel_u = pixel_u.wrapping_add(128);
        page = page.wrapping_add(64);
        remaining -= 128;
    }
    Ok(())
}
fn random(o: &mut impl Owner, ra: u32) -> Result<u32, ActorError> {
    o.call(Call::Random(ra))
}
/// Complete12654, including source motion state, shared random calls and packet order.
pub fn background(o: &mut impl Owner) -> Result<u32, ActorError> {
    let mut color = 128u32;
    if o.read(0x12658, 0x7DB58, 4)? == 0 {
        let state = o.read(0x12694, 0x7DBB8, 4)?;
        if state == 1 || state == 8 {
            let time = o.read(0x126B0, 0x7E468, 4)?;
            if time != 0 {
                let time = time.wrapping_sub(1);
                o.write(0x126C4, 0x7E468, 4, time)?;
                if time == 0 {
                    let r = random(o, 0x126D8)? & 63;
                    o.write(
                        0x12700,
                        0x7E460,
                        4,
                        if r >= 43 {
                            0x1000
                        } else if r < 22 {
                            0x3000
                        } else {
                            0x2000
                        },
                    )?;
                }
            }
            let phase = o.read(0x12708, 0x7F424, 1)?;
            match phase {
                0 => {
                    let time = o.read(0x12744, 0x7E464, 4)?;
                    if time != 0 {
                        o.write(0x12758, 0x7E464, 4, time.wrapping_sub(1))?;
                    }
                    if o.read(0x12760, 0x7DBB8, 4)? != 8 {
                        let edges = o.read(0x12774, 0x7DFBC, 4)?;
                        if edges & 0x4050 == 0 && edges != 0 {
                            let time = o.read(0x12794, 0x7E464, 4)? as i32;
                            if (6..150).contains(&time) {
                                o.write(0x127B8, 0x7E464, 4, 5)?;
                            }
                        }
                    }
                    if o.read(0x127C0, 0x7E464, 4)? == 3 {
                        let r = random(o, 0x127D8)? & 63;
                        o.write(0x127F0, 0x7E460, 4, if r < 32 { 0x5000 } else { 0x4000 })?;
                        let r = (random(o, 0x127FC)? & 63) + 30;
                        o.write(0x12808, 0x7E468, 4, r)?;
                    }
                    let time = o.read(0x12810, 0x7E464, 4)?;
                    if time.wrapping_sub(2) < 2 {
                        let language = o.read(0x1282C, 0x7DBB8, 4)? == 8;
                        let x = o.read(if language { 0x12850 } else { 0x1287C }, 0x7F6DC, 4)?;
                        let y = o.read(if language { 0x12858 } else { 0x12884 }, 0x7F6E0, 4)?;
                        sprite(
                            o,
                            [
                                8,
                                1022,
                                218,
                                128,
                                576,
                                if language { 122 } else { 378 },
                                x,
                                y,
                                0,
                                512,
                                255,
                                2,
                                128,
                            ],
                        )?;
                    }
                    if o.read(0x128CC, 0x7E464, 4)? == 0 {
                        o.write(0x128E0, 0x7F424, 1, 1)?;
                        let r = (random(o, 0x128EC)? & 63) + 250;
                        o.write(0x128F8, 0x7E464, 4, r)?;
                        let r = (random(o, 0x12904)? & 255) + 128;
                        o.write(0x12910, 0x7F6DC, 4, r)?;
                        let r = (random(o, 0x1291C)? & 127) + 64;
                        o.write(0x12928, 0x7F6E0, 4, r)?;
                    }
                }
                255 => o.write(0x12938, 0x7F424, 1, 0)?,
                _ => {
                    let phase = o.read(0x12948, 0x7F424, 1)?;
                    if (phase as i32).wrapping_sub(1) < 0 {
                        o.write(0x12994, 0x7F424, 1, 255)?;
                    } else {
                        let next = phase.wrapping_add(1);
                        o.write(0x12964, 0x7F424, 1, next)?;
                        let value = o.read(
                            0x1297C,
                            0x738F8u32.wrapping_add(((next & 255).wrapping_sub(1)).wrapping_mul(4)),
                            2,
                        )? as u16 as i16;
                        if value == -1 {
                            o.write(0x12994, 0x7F424, 1, 255)?;
                        }
                    }
                }
            }
        }
        if o.read(0x1299C, 0x7DB58, 4)? == 0 {
            let phase = o.read(0x129B0, 0x7F424, 1)?;
            if phase != 0 && phase != 255 {
                let phase = o.read(0x129E4, 0x7F424, 1)?;
                if (phase as i32).wrapping_sub(1) >= 0 {
                    let shift = o.read(0x12A04, 0x738F8 + (phase - 1) * 4, 2)? as u16 as i16;
                    color = if shift == 255 {
                        128
                    } else {
                        128 + (127u32.wrapping_shr(shift as u32))
                    };
                }
            }
        }
    }
    let state = o.read(0x12A28, 0x7DBB8, 4)?;
    if state != 5 && state != 11 {
        let scroll = (o.read(0x12A60, 0x7E520, 2)? >> 3) & 511;
        quad(
            o,
            [
                8,
                1023,
                512 - scroll,
                68,
                768,
                172,
                scroll,
                172,
                0,
                512,
                250,
                2,
                color,
                256,
                256,
                0,
            ],
        )?;
        quad(
            o,
            [
                8,
                1023,
                scroll,
                68,
                768,
                172,
                0,
                172,
                512 - scroll,
                512,
                250,
                2,
                color,
                256,
                256,
                0,
            ],
        )?;
    }
    sprite(
        o,
        [8, 1023, 512, 240, 768, 256, 0, 0, 0, 512, 251, 0, color],
    )?;
    sprite(
        o,
        [8, 1023, 0, 240, 768, 256, 0, 0, 512, 512, 251, 0, color],
    )?;
    let scroll = if state != 5 && state != 11 {
        (o.read(0x12B94, 0x7E520, 2)? >> 1) & 511
    } else {
        0
    };
    quad(
        o,
        [
            8,
            1023,
            512 - scroll,
            172,
            768,
            0,
            scroll,
            0,
            0,
            512,
            250,
            0,
            color,
            256,
            256,
            0,
        ],
    )?;
    quad(
        o,
        [
            8,
            1023,
            scroll,
            172,
            768,
            0,
            0,
            0,
            512 - scroll,
            512,
            250,
            0,
            color,
            256,
            256,
            0,
        ],
    )?;
    let scroll = o.read(0x12C48, 0x7E520, 2)?;
    o.write(0x12C7C, 0x7E520, 2, scroll.wrapping_add(2))?;
    Ok(color)
}
/// Complete168A4's 32 by32 textured modulation grid;1687C brightens one diagonal.
pub fn decoration(o: &mut impl Owner, color: u32) -> Result<(), ActorError> {
    for row in 0..32u32 {
        let mut page = 512u32;
        for column in 0..32u32 {
            let index = o.read(0x1690C, 0x7DB50, 4)?;
            let p = o.read(0x1691C, 0x7F77Cu32.wrapping_add(index.wrapping_mul(4)), 4)?;
            let time = o.read(0x16880, 0x7FBF4, 4)? & 255;
            let color = if column + row == time { 255 } else { color };
            for (pc, off, w, v) in [
                (0x1693C, 6, 1, color),
                (0x16940, 5, 1, color),
                (0x16944, 4, 1, color),
                (0x1694C, 3, 1, 4),
                (0x16954, 7, 1, 0x64),
                (0x1695C, 10, 2, row * 3 + 16),
                (0x16964, 16, 2, 10),
                (0x1696C, 8, 2, column * 10 + 16),
                (0x16970, 18, 2, 3),
                (0x16974, 12, 1, (column * 10) & 127),
                (0x1697C, 13, 1, row * 3),
                (0x169A8, 14, 2, clut(512, 511)),
            ] {
                o.write(pc, p.wrapping_add(off), w, v)?;
            }
            let ot = o.read(0x169A0, 0x7FC00, 4)?.wrapping_add(512);
            link(o, p, ot, [0x169AC, 0x169B4, 0x169C4, 0x169C8, 0x169D8])?;
            mode(o, p.wrapping_add(20), 0x90 | ((page & 0x3FF) >> 6))?;
            page = page.wrapping_add(5);
            let ot = o.read(0x169EC, 0x7FC00, 4)?.wrapping_add(512);
            link(
                o,
                p.wrapping_add(20),
                ot,
                [0x169F0, 0x169F8, 0x16A08, 0x16A0C, 0x16A20],
            )?;
            let index = o.read(0x16A28, 0x7DB50, 4)?;
            o.write(
                0x16A38,
                0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
                4,
                p.wrapping_add(32),
            )?;
        }
    }
    Ok(())
}

/// Source34A48: one save/book sprite followed by its original draw-mode packet.
pub fn card_icon(o: &mut impl Owner, args: [u32; 4]) -> Result<(), ActorError> {
    let [kind, x, y, color] = args;
    let index = o.read(0x34A6C, 0x7DB50, 4)?;
    let cursor = 0x7F77C + index * 4;
    let p = o.read(0x34A88, cursor, 4)?;
    for (pc, off, w, v) in [
        (0x34A90, 4, 1, color),
        (0x34A94, 5, 1, color),
        (0x34A9C, 6, 1, color),
        (0x34AA0, 14, 2, clut(768, 511)),
        (0x34AA8, 3, 1, 4),
        (0x34AB0, 7, 1, 0x64),
        (0x34AB8, 8, 2, x),
        (0x34AC0, 10, 2, y),
    ] {
        o.write(pc, p + off, w, v)?;
    }
    let gameplay = o.read(0x34AC8, 0x7DBB8, 4)? == 2;
    let (height, u, v) = if kind == 1 {
        (64, 32, if gameplay { 191 } else { 32 })
    } else {
        // 34B2C reuses v0=0x20 for both height and U at34B34.
        (32, 32, 159)
    };
    for (pc, off, w, value) in [
        (0x34AE0, 16, 2, 96),
        (0x34AE8, 18, 2, height),
        (0x34AF0, 12, 1, u),
        (0x34AF8, 13, 1, v),
    ] {
        o.write(pc, p + off, w, value)?;
    }
    if kind == 1 && !gameplay {
        o.write(0x34B00, p + 14, 2, clut(512, 508))?;
    }
    let ot = o.read(0x34B50, 0x7FC00, 4)?;
    link(o, p, ot, [0x34B54, 0x34B58, 0x34B6C, 0x34B70, 0x34B84])?;
    mode(o, p + 20, 0x80 | 0x10 | if gameplay { 15 } else { 11 })?;
    let ot = o.read(0x34BE0, 0x7FC00, 4)?;
    link(o, p + 20, ot, [0x34BE4, 0x34BE8, 0x34BFC, 0x34C00, 0x34C10])?;
    o.write(0x34C2C, cursor, 4, p + 32)
}

/// Source295FC: full-screen B-F tile followed by its draw-mode packet.
pub fn save_background(o: &mut impl Owner, rgb: [u32; 3]) -> Result<(), ActorError> {
    let [red, green, blue] = rgb;
    let index = o.read(0x29600, 0x7DB50, 4)?;
    let cursor = 0x7F77C + index * 4;
    let p = o.read(0x29628, cursor, 4)?;
    o.write(0x29630, 0x7D154, 4, p)?; //gp+83C
    for (pc, off, w, v) in [
        (0x29634, 3, 1, 3),
        (0x29640, 7, 1, 0x62),
        (0x2964C, 8, 2, 0),
        (0x29658, 10, 2, 0),
        (0x29664, 12, 2, 512),
        (0x29670, 14, 2, 256),
        (0x2967C, 4, 1, red),
        (0x29688, 5, 1, green),
        (0x29694, 6, 1, blue),
    ] {
        o.write(pc, p + off, w, v)?;
    }
    let ot = o.read(0x296A4, 0x7FC00, 4)?;
    link(o, p, ot, [0x296A8, 0x296AC, 0x296BC, 0x296C0, 0x296D4])?;
    o.write(0x296E8, 0x7D154, 4, p + 16)?;
    //62A9C(p+16,0,1,0x148,0), B-F mode.
    mode(o, p + 16, 0x148)?;
    let ot = o.read(0x296FC, 0x7FC00, 4)?;
    link(o, p + 16, ot, [0x29700, 0x29704, 0x29714, 0x29718, 0x2972C])?;
    o.write(0x29748, 0x7D154, 4, p + 28)?;
    o.write(0x2974C, cursor, 4, p + 28)
}

/// Source3302C card grid with the original progress flags and tiny-wizard texture.
pub fn card_grid(o: &mut impl Owner) -> Result<(), ActorError> {
    select::grid(o)
}
/// Source33B60 tiled card/status frame.
pub fn select_border(o: &mut impl Owner) -> Result<(), ActorError> {
    select::border(o)
}

struct Area<'a, T>(&'a mut T);
impl<T: Owner> crate::startup_gpu_environment::Owner for Area<'_, T> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.0.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.0.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.0.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.write(p, a, w, v)
    }
    fn call(&mut self, c: crate::startup_gpu_environment::Call) -> Result<u32, ActorError> {
        match c {}
    }
}
/// Source12C88: retain the real rectangle, SDK draw-area packet and OT link.
pub(crate) fn clip(o: &mut impl Owner, [x, y, right, bottom]: [u32; 4]) -> Result<(), ActorError> {
    let buffer = o.read(0x12C8C, 0x7CB94, 4)?;
    let index = o.read(0x12C94, 0x7E114, 4)?;
    let rectangle = 0x802F0u32
        .wrapping_add(buffer.wrapping_shl(5))
        .wrapping_add(index.wrapping_shl(3));
    let packet = 0x80234u32
        .wrapping_add(buffer.wrapping_mul(48))
        .wrapping_add(index.wrapping_mul(12));
    for (pc, off, value) in [
        (0x12CB8, 0, x),
        (0x12CC4, 2, y),
        (0x12CF8, 4, right.wrapping_sub(x.wrapping_sub(1))),
        (0x12D00, 6, bottom.wrapping_sub(y.wrapping_sub(1))),
    ] {
        o.write(pc, rectangle.wrapping_add(off), 2, value)?;
    }
    if buffer == 0 {
        let y = o.read(0x12D04, rectangle.wrapping_add(2), 2)?;
        o.write(0x12D10, rectangle.wrapping_add(2), 2, y.wrapping_add(256))?;
    }
    crate::startup_gpu_environment::execute_5f164(&mut Area(o), packet, rectangle)?;
    let ot = o.read(0x12D24, 0x7FC00, 4)?;
    link(o, packet, ot, [0x62B48, 0x62B4C, 0x62B5C, 0x62B60, 0x62B74])?;
    let index = o.read(0x12D34, 0x7E114, 4)?;
    o.write(0x12D48, 0x7E114, 4, index.wrapping_add(1))
}

/// Source33E58 status trophy/ribbon sprite and its draw mode.
pub fn status_icon(o: &mut impl Owner, args: [u32; 5]) -> Result<(), ActorError> {
    select::status_icon(o, args)
}
/// Source2BACC status underline.
pub fn status_line(o: &mut impl Owner, args: [u32; 4]) -> Result<(), ActorError> {
    select::status_line(o, args)
}

/// Source332C4 owned wizard-card image.
pub fn owned_card(o: &mut impl Owner) -> Result<(), ActorError> {
    select::owned_card(o)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[derive(Default)]
    struct InvalidPacket {
        attempts: Vec<(u32, u32, u8, u32)>,
    }
    impl Owner for InvalidPacket {
        fn read(&mut self, _: u32, address: u32, _: u8) -> Result<u32, ActorError> {
            match address {
                0x7DB50 => Ok(0),
                0x7F77C => Ok(u32::MAX),
                _ => Err(ActorError::Range("unexpected packet read".into())),
            }
        }
        fn write(
            &mut self,
            pc: u32,
            address: u32,
            width: u8,
            value: u32,
        ) -> Result<(), ActorError> {
            self.attempts.push((pc, address, width, value));
            Err(ActorError::Range("invalid packet destination".into()))
        }
        fn call(&mut self, _: Call) -> Result<u32, ActorError> {
            Err(ActorError::Range("unexpected packet service".into()))
        }
    }
    #[derive(Default)]
    struct Packet {
        stores: Vec<(u32, u8, u32)>,
    }
    impl Owner for Packet {
        fn read(&mut self, _: u32, address: u32, _: u8) -> Result<u32, ActorError> {
            Ok(match address {
                0x7DBB8 => 2,
                0x7F77C => 0x10000,
                0x7FC00 => 0x20000,
                _ => 0,
            })
        }
        fn write(&mut self, _: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
            self.stores.push((address, width, value));
            Ok(())
        }
        fn call(&mut self, _: Call) -> Result<u32, ActorError> {
            Err(ActorError::Range("unexpected packet service".into()))
        }
    }
    #[test]
    fn save_book_uses_height_register_for_u_not_width() {
        let mut packet = Packet::default();
        card_icon(&mut packet, [0, 100, 120, 128]).unwrap();
        // Source34B28 writes width96, then34B2C loads32 for height and U.
        for store in [
            (0x10010, 2, 96),
            (0x10012, 2, 32),
            (0x1000C, 1, 32),
            (0x1000D, 1, 159),
        ] {
            assert!(packet.stores.contains(&store), "missing {store:?}");
        }
    }
    #[test]
    fn malformed_packet_pointer_wraps_as_guest_then_returns_typed_error() {
        let mut owner = InvalidPacket::default();
        let result = sprite(
            &mut owner,
            [8, 1023, 1, 1, 768, 0, 0, 0, 0, 512, 250, 0, 128],
        );
        assert!(matches!(result, Err(ActorError::Range(_))));
        assert_eq!(owner.attempts, [(0x11E9C, 2, 1, 4)]);
    }
}
