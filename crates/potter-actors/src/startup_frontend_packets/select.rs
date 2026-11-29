//! Source3302C/3315C card grid and33B60 tiled frame.
use super::*;
fn stores(o: &mut impl Owner, p: u32, values: &[(u32, u32, u8, u32)]) -> Result<(), ActorError> {
    for &(pc, off, width, value) in values {
        o.write(pc, p.wrapping_add(off), width, value)?;
    }
    Ok(())
}
pub(super) fn grid(o: &mut impl Owner) -> Result<(), ActorError> {
    let mut index = 0;
    for row in 0..4u32 {
        for col in 0..6u32 {
            let card = o.resource(0x3307C, 0x7D5EC + index, 1)?;
            let flag = card.wrapping_add(170);
            let found =
                o.read(0x330A0, 0x84710u32.wrapping_add(flag >> 3), 1)? >> (flag & 7) & 1 != 0;
            let level = if found {
                let selected = o.read(0x330BC, 0x7F728, 1)? as i8 as i32;
                if selected != -1
                    && card.wrapping_sub(1) == selected as u32
                    && o.read(0x330E4, 0x7FBF4, 4)? & 0x10 != 0
                {
                    255
                } else {
                    128
                }
            } else {
                64
            };
            icon(
                o,
                [
                    if col == 5 { 396 } else { 156 + col * 40 },
                    38 + row * 18,
                    level,
                ],
            )?;
            index += 1;
        }
    }
    Ok(())
}
fn icon(o: &mut impl Owner, [x, y, level]: [u32; 3]) -> Result<(), ActorError> {
    let index = o.read(0x33178, 0x7DB50, 4)?;
    let cursor = 0x7F77Cu32.wrapping_add(index.wrapping_mul(4));
    let p = o.read(0x33198, cursor, 4)?;
    stores(
        o,
        p,
        &[
            (0x331A0, 8, 2, x),
            (0x331A8, 10, 2, y),
            (0x331B0, 3, 1, 4),
            (0x331B8, 7, 1, 0x64),
            (0x331C0, 16, 2, 32),
            (0x331C8, 18, 2, 16),
            (0x331D0, 12, 1, 64),
            (0x331D8, 4, 1, level),
            (0x331DC, 5, 1, level),
            (0x331E0, 6, 1, level),
            (0x331E8, 13, 1, 175),
            (0x3320C, 14, 2, clut(976, 415)),
        ],
    )?;
    let ot = o.read(0x33200, 0x7FC00, 4)?;
    link(o, p, ot, [0x33204, 0x33210, 0x33220, 0x33224, 0x33238])?;
    mode(o, p.wrapping_add(20), 31)?;
    let ot = o.read(0x3325C, 0x7FC00, 4)?;
    link(
        o,
        p.wrapping_add(20),
        ot,
        [0x33260, 0x33264, 0x33274, 0x33278, 0x33288],
    )?;
    o.write(0x332A0, cursor, 4, p.wrapping_add(32))
}
pub(super) fn border(o: &mut impl Owner) -> Result<(), ActorError> {
    let index = o.read(0x33B8C, 0x7DB50, 4)?;
    let cursor = 0x7F77Cu32.wrapping_add(index.wrapping_mul(4));
    let mut p = o.read(0x33BB8, cursor, 4)?;
    for y in (16..224u32).step_by(32) {
        for x in (16..496u32).step_by(32) {
            stores(
                o,
                p,
                &[
                    (0x33BD0, 3, 1, 9),
                    (0x33BD8, 7, 1, 0x2C),
                    (0x33BE0, 24, 2, x),
                    (0x33BE4, 8, 2, x),
                    (0x33BE8, 32, 2, x + 32),
                    (0x33BEC, 16, 2, x + 32),
                    (0x33BF0, 18, 2, y),
                    (0x33BF4, 10, 2, y),
                    (0x33BF8, 34, 2, y + 32),
                    (0x33C00, 26, 2, y + 32),
                ],
            )?;
            let (pcs, u0, u1) = if x == 16 {
                if y == 16 {
                    ([0x33C0C, 0x33C10, 0x33C14, 0x33C1C], 160, 191)
                } else if y == 208 {
                    ([0x33C28, 0x33C2C, 0x33C30, 0x33C38], 160, 191)
                } else {
                    ([0x33C3C, 0x33C40, 0x33C44, 0x33C48], 192, 223)
                }
            } else if x == 464 {
                if y == 16 {
                    ([0x33C8C, 0x33C94, 0x33C84, 0x33C88], 191, 160)
                } else if y == 208 {
                    ([0x33CA8, 0x33CB0, 0x33CA0, 0x33CA4], 191, 160)
                } else {
                    ([0x33CB4, 0x33CB8, 0x33CBC, 0x33CC0], 192, 223)
                }
            } else if y == 16 {
                ([0x33D00, 0x33D04, 0x33D08, 0x33D10], 192, 223)
            } else if y == 208 {
                ([0x33D1C, 0x33D20, 0x33D24, 0x33D28], 192, 223)
            } else {
                ([0x33D40, 0x33D44, 0x33D4C, 0x33D50], 128, 159)
            };
            let mut uv = [
                (pcs[0], 28, u0),
                (pcs[1], 12, u0),
                (pcs[2], 36, u1),
                (pcs[3], 20, u1),
            ];
            uv.sort_unstable_by_key(|&(pc, _, _)| pc);
            for (pc, off, value) in uv {
                o.write(pc, p.wrapping_add(off), 1, value)?;
            }
            if (x == 16 || x == 464) && y != 16 && y != 208 {
                let pcs = if x == 16 {
                    [0x33C4C, 0x33C50, 0x33C54, 0x33C58]
                } else {
                    [0x33CC4, 0x33CC8, 0x33CCC, 0x33CD0]
                };
                for (pc, off, value) in [
                    (pcs[0], 21, 160),
                    (pcs[1], 13, 160),
                    (pcs[2], 37, 191),
                    (pcs[3], 29, 191),
                ] {
                    o.write(pc, p.wrapping_add(off), 1, value)?;
                }
                for (pc, off, value) in [
                    (
                        if x == 16 { 0x33C5C } else { 0x33CD4 },
                        if x == 16 { 16 } else { 32 },
                        x,
                    ),
                    (
                        if x == 16 { 0x33C60 } else { 0x33CD8 },
                        if x == 16 { 8 } else { 24 },
                        x,
                    ),
                    (
                        if x == 16 { 0x33C64 } else { 0x33CDC },
                        if x == 16 { 32 } else { 16 },
                        x + 32,
                    ),
                    (
                        if x == 16 { 0x33C6C } else { 0x33CE0 },
                        if x == 16 { 24 } else { 8 },
                        x + 32,
                    ),
                    (0x33CE4, 34, y),
                    (0x33CE8, 18, y),
                    (0x33CEC, 26, y + 32),
                    (0x33CF4, 10, y + 32),
                ] {
                    o.write(pc, p.wrapping_add(off), 2, value)?;
                }
            } else if y == 208 {
                stores(
                    o,
                    p,
                    &[
                        (0x33D2C, 37, 1, 160),
                        (0x33D30, 29, 1, 160),
                        (0x33D34, 21, 1, 191),
                        (0x33D3C, 13, 1, 191),
                    ],
                )?;
            } else {
                stores(
                    o,
                    p,
                    &[
                        (0x33D54, 21, 1, 160),
                        (0x33D58, 13, 1, 160),
                        (0x33D5C, 37, 1, 191),
                        (0x33D60, 29, 1, 191),
                    ],
                )?;
            }
            stores(
                o,
                p,
                &[
                    (0x33D78, 4, 1, 128),
                    (0x33D7C, 5, 1, 128),
                    (0x33D80, 6, 1, 128),
                    (0x33D98, 22, 2, 31),
                    (0x33DA4, 14, 2, clut(992, 415)),
                ],
            )?;
            let ot = o.read(0x33DB8, 0x7FC00, 4)?;
            link(o, p, ot, [0x33DBC, 0x33DC0, 0x33DD4, 0x33DD8, 0x33DE8])?;
            p = p.wrapping_add(40);
        }
    }
    o.write(0x33E24, cursor, 4, p)
}
pub(super) fn status_icon(
    o: &mut impl Owner,
    [image, x, y, color, blend]: [u32; 5],
) -> Result<(), ActorError> {
    let i = o.read(0x33E5C, 0x7DB50, 4)?;
    let cursor = 0x7F77Cu32.wrapping_add(i.wrapping_mul(4));
    let p = o.read(0x33E98, cursor, 4)?;
    if (color as i32) < 4 {
        stores(
            o,
            p,
            &[
                (0x33EAC, 4, 1, 128),
                (0x33EB0, 5, 1, 128),
                (0x33EB4, 6, 1, 128),
            ],
        )?;
        let palette = match color {
            0 => Some((976, 432)),
            1 => Some((976, 433)),
            2 => Some((768u32.wrapping_add(image.wrapping_mul(16)), 255)),
            _ => None,
        };
        if let Some((cx, cy)) = palette {
            o.write(0x33F3C, p.wrapping_add(14), 2, clut(cx, cy))?;
        }
    } else {
        stores(
            o,
            p,
            &[
                (0x33F24, 5, 1, (color as i32 >> 8) as u32),
                (0x33F2C, 4, 1, color),
                (0x33F30, 6, 1, (color as i32 >> 16) as u32),
                (
                    0x33F3C,
                    14,
                    2,
                    clut(768u32.wrapping_add(image.wrapping_mul(16)), 255),
                ),
            ],
        )?;
    }
    stores(
        o,
        p,
        &[
            (0x33F44, 3, 1, 4),
            (0x33F4C, 7, 1, 0x64),
            (0x33F5C, 7, 1, if blend == 0 { 0x64 } else { 0x66 }),
            (0x33F68, 8, 2, x),
            (0x33F70, 10, 2, y),
        ],
    )?;
    let small = (1..=3).contains(&image);
    stores(
        o,
        p,
        &[
            (
                if small { 0x33F78 } else { 0x33FB8 },
                16,
                2,
                if small { 32 } else { 48 },
            ),
            (
                if small { 0x33F84 } else { 0x33FC4 },
                18,
                2,
                if small { 16 } else { 24 },
            ),
            (
                if small { 0x33F9C } else { 0x33FDC },
                12,
                1,
                (image & 3).wrapping_mul(48).wrapping_add(64),
            ),
            (
                0x33FF0,
                13,
                1,
                ((image as i32 >> 2) as u32)
                    .wrapping_mul(24)
                    .wrapping_sub(if small { 64 } else { 72 }),
            ),
        ],
    )?;
    let ot = o.read(0x34014, 0x7FC00, 4)?;
    link(o, p, ot, [0x34018, 0x3401C, 0x3402C, 0x34034, 0x34048])?;
    mode(o, p.wrapping_add(20), 31)?;
    let ot = o.read(0x34068, 0x7FC00, 4)?;
    link(
        o,
        p.wrapping_add(20),
        ot,
        [0x3406C, 0x34070, 0x34084, 0x34088, 0x3409C],
    )?;
    o.write(0x340B4, cursor, 4, p.wrapping_add(32))
}
pub(super) fn status_line(
    o: &mut impl Owner,
    [x0, y0, x1, y1]: [u32; 4],
) -> Result<(), ActorError> {
    let i = o.read(0x2BAD0, 0x7DB50, 4)?;
    let cursor = 0x7F77Cu32.wrapping_add(i.wrapping_mul(4));
    let p = o.read(0x2BB10, cursor, 4)?;
    //6575C sets the flat two-point line tag and opcode.
    stores(
        o,
        p,
        &[
            (0x65760, 3, 1, 3),
            (0x6576C, 7, 1, 0x40),
            (0x2BB2C, 4, 1, 75),
            (0x2BB34, 5, 1, 71),
            (0x2BB3C, 6, 1, 46),
            (0x2BB50, 8, 2, x0),
            (0x2BB54, 10, 2, y0),
            (0x2BB58, 12, 2, x1),
            (0x2BB5C, 14, 2, y1),
        ],
    )?;
    let ot = o.read(0x2BB44, 0x7FC00, 4)?;
    link(o, p, ot, [0x2BB48, 0x2BB60, 0x2BB74, 0x2BB7C, 0x2BB98])?;
    o.write(0x2BB9C, cursor, 4, p.wrapping_add(16))
}
pub(super) fn owned_card(o: &mut impl Owner) -> Result<(), ActorError> {
    let i = o.read(0x332DC, 0x7DB50, 4)?;
    let cursor = 0x7F77Cu32.wrapping_add(i.wrapping_mul(4));
    let p = o.read(0x33308, cursor, 4)?;
    stores(
        o,
        p,
        &[
            (0x33310, 4, 1, 128),
            (0x33314, 5, 1, 128),
            (0x33318, 6, 1, 128),
            (0x33320, 3, 1, 4),
            (0x33328, 7, 1, 0x64),
            (0x33330, 8, 2, 208),
            (0x33338, 10, 2, 112),
            (0x33340, 16, 2, 96),
            (0x33348, 18, 2, 64),
            (0x33350, 12, 1, 32),
            (0x3335C, 13, 1, 192),
            (0x33380, 14, 2, clut(768, 255)),
        ],
    )?;
    let ot = o.read(0x33374, 0x7FC00, 4)?;
    link(o, p, ot, [0x33378, 0x33384, 0x33394, 0x33398, 0x333AC])?;
    mode(o, p.wrapping_add(20), 159)?;
    let ot = o.read(0x333D0, 0x7FC00, 4)?;
    link(
        o,
        p.wrapping_add(20),
        ot,
        [0x333D4, 0x333D8, 0x333E8, 0x333EC, 0x333FC],
    )?;
    o.write(0x33414, cursor, 4, p.wrapping_add(32))
}
