//! Source31FD8..32238: held-pad offsets, four original corner sprites and11220.
use super::*;
pub(super) fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    text(o, [0x31FDC, 0x31FE4], 0x48, 120)?;
    text(o, [0x31FF4, 0x31FFC], 0x314, 224)?;
    for (rpc, mask, cell, vpc, limit, delta, wpc) in [
        (0x3200C, 0x80, 0x7CB8C, 0x32024, -23, -1, 0x3203C),
        (0x32044, 0x20, 0x7CB8C, 0x3205C, 24, 1, 0x32074),
        (0x3207C, 0x10, 0x7CB90, 0x32094, -15, -1, 0x320AC),
        (0x320B4, 0x40, 0x7CB90, 0x320CC, 16, 1, 0x320E4),
    ] {
        if r(o, rpc, 0x7DF14, 4)? & mask != 0 {
            let value = r(o, vpc, cell, 4)? as i32;
            if if delta < 0 {
                value >= limit
            } else {
                value < limit
            } {
                w(o, wpc, cell, 4, value.wrapping_add(delta) as u32)?;
            }
        }
    }
    let x = r(o, 0x32100, 0x7CB8C, 1)?;
    let y = r(o, 0x32108, 0x7CB90, 1)?;
    stores(
        o,
        &[
            (0x3211C, 0x844D9, 1, x),
            (0x32120, 0x84B59, 1, x),
            (0x32124, 0x844DA, 1, y),
            (0x3212C, 0x84B5A, 1, y),
        ],
    )?;
    for [x, y, flags] in [[0, 10, 0], [482, 10, 1], [0, 197, 2], [482, 197, 3]] {
        o.call(Call::OptionsSprite([x, y, 26, 127, 0, 0, flags]))?;
    }
    o.call(Call::ViewReset)?;
    if r(o, 0x321A8, EDGES, 4)? & 0x4000 != 0 {
        let x = r(o, 0x321CC, 0x7CB8C, 4)?;
        let y = r(o, 0x321D4, 0x7CB90, 4)?;
        let row = r(o, 0x321DC, ROW, 1)?;
        stores(
            o,
            &[
                (0x321E8, 0x7E484, 4, 9),
                (0x321F4, 0x7E492, 2, u32::MAX),
                (0x32200, EDGES, 4, 0),
                (0x32208, 0x7E494, 4, 127),
                (0x32214, 0x7E4FC, 4, x),
                (0x3221C, 0x7E504, 4, y),
                (0x32224, ROW, 1, row.wrapping_sub(10)),
            ],
        )?;
        o.call(Call::SoundSelect(1))?;
        o.call(Call::SoundPlay)?;
    }
    Ok(())
}
pub(super) fn cancel(o: &mut impl Owner) -> Result<(), ActorError> {
    let row = r(o, 0x32B20, ROW, 1)?;
    w(o, 0x32B30, ROW, 1, row.wrapping_sub(10))?;
    let x = r(o, 0x32B3C, 0x7E4FC, 4)?;
    let y = r(o, 0x32B44, 0x7E504, 4)?;
    stores(
        o,
        &[
            (0x32B50, EDGES, 4, 0),
            (0x32B58, 0x7CB8C, 4, x),
            (0x32B5C, 0x844D9, 1, x),
            (0x32B60, 0x84B59, 1, x),
            (0x32B68, 0x7CB90, 4, y),
            (0x32B6C, 0x844DA, 1, y),
            (0x32B74, 0x84B5A, 1, y),
        ],
    )?;
    o.call(Call::ViewReset)?;
    feedback(o, [0x32B90, 0x32B9C, 0x32BA8], 2)
}
