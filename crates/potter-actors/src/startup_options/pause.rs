//! Source pause helpers3397C and28674.
use super::*;
fn flag(o: &mut impl Owner, value: u32) -> Result<u32, ActorError> {
    let relative = value.wrapping_sub(200) < 56;
    let value = if relative {
        value.wrapping_add(r(o, 0x16DC8, 0x7CCB8, 2)?.wrapping_sub(200))
    } else {
        value
    };
    let index = (value as i32 / 8) as u32;
    let base = if relative { 0x84870 } else { 0x84710 };
    Ok((r(o, 0x16E20, base + index, 1)? >> (value & 7)) & 1)
}
pub(super) fn tip(o: &mut impl Owner) -> Result<(), ActorError> {
    let mut result = u32::MAX;
    if r(o, 0x33A88, 0x84720, 1)? & 0x40 == 0 {
        //16DB8 overwrites a0 before using it; the33AA8 argument load has no consumer.
        let last = o.resource(0x33AAC, 0x7D630, 1)?;
        if flag(o, last)? != 0 {
            for i in 0..23u32 {
                let v = o.resource(0x33ACC, 0x7D630 + i, 1)?;
                if v != 0 && flag(o, v)? == 0 {
                    let previous = i.wrapping_sub(1);
                    result = if o.resource(0x33AF8, 0x7D630u32.wrapping_add(previous), 1)? != 0 {
                        previous
                    } else {
                        i.wrapping_sub(2)
                    };
                    break;
                }
                if i == 22 {
                    result = if v != 0 { 22 } else { 21 };
                }
            }
        }
    }
    stores(
        o,
        &[(0x33990, 0x7D628, 4, result), (0x33998, 0x7D62C, 4, 302)],
    )
}
pub(super) fn release(o: &mut impl Owner, mask: u32) -> Result<bool, ActorError> {
    //13208 polls the same physical pad without updating frame edges.
    if r(o, 0x286B8, 0x7DF14, 4)? & mask != 0 {
        return Ok(false);
    }
    stores(
        o,
        &[
            (0x286D8, 0x7DF94, 4, 0),
            (0x286E0, 0x7DF98, 4, 0),
            (0x286E8, 0x7DF8C, 4, 0),
            (0x286F0, 0x7DF88, 4, 0),
        ],
    )?;
    Ok(true)
}

pub(super) fn page(o: &mut impl Owner) -> Result<(), ActorError> {
    let selected = r(o, 0x30FB0, 0x7F1C4, 1)? as i8;
    if selected < 9 {
        draw_tip(o)?;
        text(o, [0x30FD0, 0x30FD8], 0x268, 70)?;
        text(o, [0x30FE8, 0x30FF0], 0x2E0, 224)?;
        if r(o, 0x31000, 0x7FAF8, 4)? != 0 {
            centered_choice(o, [0x31014, 0x31020], 0x2A8, 89, 5, selected as u32)?;
        }
        for (pcs, off, y, row) in [
            ([0x31034, 0x31040], 0x254, 105, 6),
            ([0x31054, 0x31060], 0x2B0, 121, 7),
            ([0x31074, 0x31080], 0x298, 137, 8),
        ] {
            centered_choice(o, pcs, off, y, row, selected as u32)?;
        }
        if r(o, 0x31090, EDGES, 4)? & 0x4000 != 0 {
            feedback(o, [0x310B8, 0x310C4, 0x310D0], 1)?;
            let row = r(o, 0x310EC, 0x7F1C4, 1)? as i8;
            w(o, 0x310F8, EDGES, 4, 0)?;
            match row {
                6 => {
                    let flags = r(o, 0x3113C, 0x7DC6C, 4)?;
                    stores(
                        o,
                        &[
                            (0x31148, 0x7F708, 1, 1),
                            (0x31154, 0x7DC6C, 4, flags & !0x100),
                        ],
                    )?;
                }
                5 | 7 => {
                    if row == 5 {
                        w(o, 0x31164, 0x7FAFC, 4, 1)?;
                    }
                    clear_input(o)?;
                    let edges = r(o, 0x31174, EDGES, 4)?;
                    w(o, 0x31184, EDGES, 4, edges | 8)?;
                }
                8 => stores(o, &[(0x31190, 0x7D5DC, 4, 0), (0x31198, 0x7F1C4, 1, 18)])?,
                _ => {}
            }
        }
        if r(o, 0x311A0, EDGES, 4)? & 0x10 != 0 {
            let row = r(o, 0x311B8, 0x7F1C4, 1)? as i8;
            let extra = r(o, 0x311D0, 0x7FAF8, 4)? != 0;
            let row = if row >= 7 || (row >= 6 && extra) {
                row - 1
            } else {
                8
            };
            w(o, 0x31218, 0x7F1C4, 1, row as u32)?;
            feedback(o, [0x31234, 0x31240, 0x3124C], 0)?;
        }
        if r(o, 0x31268, EDGES, 4)? & 0x40 != 0 {
            let row = r(o, 0x31280, 0x7F1C4, 1)? as i8;
            let row = if row < 8 {
                row + 1
            } else if r(o, 0x3129C, 0x7FAF8, 4)? != 0 {
                5
            } else {
                6
            };
            w(o, 0x312B4, 0x7F1C4, 1, row as u32)?;
            feedback(o, [0x312D0, 0x312DC, 0x312E8], 0)?;
        }
    } else if selected == 18 {
        text(o, [0x31318, 0x31320], 0x2E0, 224)?;
        text(o, [0x31330, 0x31338], 0x10, 105)?;
        text(o, [0x31348, 0x31350], 0x534, 123)?;
        let edges = r(o, 0x31360, EDGES, 4)?;
        if edges & 0x4008 != 0 {
            feedback(o, [0x313A4, 0x313B0, 0x313BC], 1)?;
            if r(o, 0x313D4, 0x7D5DC, 4)? != 0 {
                stores(o, &[(0x313E8, 0x7E160, 4, 6), (0x313F0, 0x7E030, 4, 1)])?;
            } else {
                w(o, 0x31404, 0x7F1C4, 1, 8)?;
                let edges = r(o, 0x3140C, EDGES, 4)?;
                w(o, 0x3141C, EDGES, 4, edges & !0x4000)?;
            }
        } else if r(o, 0x3142C, EDGES, 4)? & 0xA0 != 0 {
            let yes = r(o, 0x31464, 0x7D5DC, 4)? ^ 1;
            stores(
                o,
                &[
                    (0x31454, 0x7E484, 4, 9),
                    (0x31460, 0x7E492, 2, u32::MAX),
                    (0x31470, 0x7E494, 4, 127),
                    (0x31478, 0x7D5DC, 4, yes),
                ],
            )?;
            o.call(Call::SoundSelect(0))?;
            o.call(Call::SoundPlay)?;
        }
        let yes = r(o, 0x31498, 0x7D5DC, 4)?;
        choice(o, [0x314A0, 0x314B4], 0x530, [141, 1, yes, 1, 224])?;
        choice(o, [0x314CC, 0x314DC], 0x230, [141, 0, yes, 0, 288])?;
    }
    Ok(())
}
pub(super) fn auto_notice(o: &mut impl Owner) -> Result<(), ActorError> {
    text(o, [0x32254, 0x3225C], 0x524, 224)?;
    o.call(Call::CardIcon([1, 208, 56, 128]))?;
    for (pcs, offset, y) in [
        ([0x32280, 0x32288], 0x1C4, 135),
        ([0x32298, 0x322A0], 0x1C8, 152),
        ([0x322B0, 0x322B8], 0x1CC, 169),
        ([0x322C8, 0x322D0], 0x1D0, 186),
        ([0x322E0, 0x322E8], 0x1D4, 203),
    ] {
        text(o, pcs, offset, y)?;
    }
    if r(o, 0x322F8, EDGES, 4)? & 0x4000 != 0 {
        let row = r(o, 0x32334, ROW, 1)?;
        stores(
            o,
            &[
                (0x32320, 0x7E484, 4, 9),
                (0x3232C, 0x7E492, 2, u32::MAX),
                (0x32340, EDGES, 4, 0),
                (0x32348, 0x7E494, 4, 127),
                (0x32354, ROW, 1, row.wrapping_sub(10)),
            ],
        )?;
        o.call(Call::SoundSelect(1))?;
        o.call(Call::SoundPlay)?;
    }
    Ok(())
}

fn draw_tip(o: &mut impl Owner) -> Result<(), ActorError> {
    if r(o, 0x339A8, 0x7D628, 4)? == u32::MAX {
        return Ok(());
    }
    let height = r(o, 0x339C8, 0x7D486, 2)? as i16 as i32 as u32;
    o.call(Call::CardBook([100, 273u32.wrapping_sub(height), 29, 127]))?;
    o.call(Call::Clip([0, 0, 512, 240]))?;
    let offset = r(o, 0x339FC, 0x7D62C, 4)?;
    let index = r(o, 0x33A14, 0x7D628, 4)?;
    let pointer = pointer(
        o,
        0x33A24,
        0x33A30,
        index.wrapping_shl(2).wrapping_add(0x36C),
    )?;
    let end = o.call(Call::ScrollText([
        pointer, 462, 210, 255, 255, 255, 322, offset,
    ]))?;
    if (end as i32) < (r(o, 0x33A3C, 0x7D62C, 4)? as i32) {
        w(o, 0x33A50, 0x7D62C, 4, 0)?;
    }
    o.call(Call::Clip([140, 0, 462, 240]))?;
    let next = r(o, 0x33A64, 0x7D62C, 4)?.wrapping_add(1);
    w(o, 0x33A70, 0x7D62C, 4, next)
}
