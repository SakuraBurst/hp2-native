//! Source307E8/3085C and audio-page32380..329EC, including the eight glyph volume meter.
use super::*;
const AUDIO_ROW: u32 = 0x7DC5C;
fn drivers(o: &mut impl Owner, pcs: [u32; 3]) -> Result<(), ActorError> {
    for (pc, index) in pcs.into_iter().zip(0..3) {
        let volume = r(o, pc, 0x7E47C, 2)? as i16 as i32 as u32;
        o.call(Call::CardVolume([index, volume, 128]))?;
    }
    Ok(())
}
fn bars(o: &mut impl Owner, selected: bool, y: u32) -> Result<bool, ActorError> {
    let mut changed = false;
    if selected {
        if r(o, 0x30970, 0x7D5D1, 1)? != 0 && (r(o, 0x30980, 0x7E47C, 2)? as i16) < 127 {
            let v = r(o, 0x30984, 0x7E47C, 2)?.wrapping_add(16);
            w(o, 0x30994, 0x7E47C, 2, v)?;
            changed = true;
        }
        if (r(o, 0x3099C, 0x7E47C, 2)? as i16) >= 128 {
            w(o, 0x309B0, 0x7E47C, 2, 127)?;
        }
        if r(o, 0x309B4, 0x7D5D0, 1)? != 0 && (r(o, 0x309C4, 0x7E47C, 2)? as i16) > 0 {
            let v = r(o, 0x309C8, 0x7E47C, 2)?.wrapping_sub(16);
            w(o, 0x309D4, 0x7E47C, 2, v)?;
            changed = true;
        }
        if (r(o, 0x309DC, 0x7E47C, 2)? as i16) < 0 {
            w(o, 0x309EC, 0x7E47C, 2, 0)?;
        }
    }
    let mut x = 248;
    for i in 0..8 {
        let v = i32::from(r(o, 0x309F4, 0x7E47C, 2)? as i16);
        let n = v.wrapping_mul(9);
        let n = if n < 0 { n.wrapping_add(127) } else { n };
        let n = (n >> 7) as u32;
        o.call(Call::Glyph([
            if i < n { 0x26 } else { 0x24 },
            x,
            y,
            0x808080,
        ]))?;
        x = x.wrapping_add(o.call(Call::GlyphWidth(0x24))?);
    }
    Ok(changed)
}
pub(super) fn frame(
    o: &mut impl Owner,
    mono_width: u32,
    stereo_width: u32,
    layout: u32,
) -> Result<(), ActorError> {
    let current = r(o, 0x32398, AUDIO_ROW, 1)?;
    choice(o, [0x32390, 0x323A8], 0x358, [80, 0, current, 1, 224])?;
    choice(o, [0x323BC, 0x323D4], 0x354, [100, 1, current, 1, 224])?;
    centered_choice(o, [0x323EC, 0x323F8], 0x2B8, 140, 2, current)?;
    text(
        o,
        if current == 2 {
            [0x3241C, 0x32424]
        } else {
            [0x32434, 0x3243C]
        },
        if current == 2 { 0x314 } else { 0x4C },
        224,
    )?;
    let current = r(o, 0x3244C, AUDIO_ROW, 1)?;
    let style = if current == 0 {
        if r(o, 0x32460, EDGES, 4)? & 0x80 != 0 {
            stores(
                o,
                &[(0x32488, 0x7E484, 4, 9), (0x32494, 0x7E492, 2, u32::MAX)],
            )?;
            let v = r(o, 0x3249C, 0x7E550, 4)?.wrapping_sub(1);
            stores(o, &[(0x324A8, 0x7E494, 4, 127), (0x324B4, 0x7E550, 4, v)])?;
            o.call(Call::SoundSelect(0))?;
            o.call(Call::SoundPlay)?;
        }
        if r(o, 0x324D0, EDGES, 4)? & 0x20 != 0 {
            stores(
                o,
                &[(0x324F8, 0x7E484, 4, 9), (0x32504, 0x7E492, 2, u32::MAX)],
            )?;
            let v = r(o, 0x3250C, 0x7E550, 4)?.wrapping_add(1);
            stores(o, &[(0x32518, 0x7E494, 4, 127), (0x32524, 0x7E550, 4, v)])?;
            o.call(Call::SoundSelect(0))?;
            o.call(Call::SoundPlay)?;
        }
        if (r(o, 0x32540, 0x7E550, 4)? as i32) >= 3 {
            w(o, 0x32558, 0x7E550, 4, 0)?;
        }
        if (r(o, 0x32560, 0x7E550, 4)? as i32) < 0 {
            w(o, 0x32578, 0x7E550, 4, 2)?;
        }
        let mode = r(o, 0x32584, 0x7E550, 4)?;
        let byte = r(o, 0x3258C, 0x7E550, 1)?;
        stores(
            o,
            &[(0x32594, 0x844D8, 1, byte), (0x3259C, 0x84B58, 1, byte)],
        )?;
        o.call(Call::CardOutput(mode))?;
        0
    } else {
        4
    };
    let mode = r(o, 0x325B0, 0x7E550, 4)?;
    choice(o, [0x325B8, 0x325C8], 0x220, [80, 0, mode, style, 248])?;
    choice(
        o,
        [0x325E4, 0x325F4],
        0x368,
        [80, 1, mode, style, mono_width.wrapping_add(258)],
    )?;
    choice(
        o,
        [0x32610, 0x32628],
        0xA4,
        [
            80,
            2,
            mode,
            style,
            mono_width.wrapping_add(stereo_width).wrapping_add(268),
        ],
    )?;
    let selected = r(o, 0x32638, AUDIO_ROW, 1)? == 1;
    let changed = bars(o, selected, 130 - layout)?;
    if selected {
        let v = r(o, 0x32664, 0x7E47C, 1)?;
        stores(
            o,
            &[
                (0x3266C, 0x844D6, 1, v),
                (0x32670, 0x84B56, 1, v),
                (0x32674, 0x844D7, 1, v),
                (0x32678, 0x84B57, 1, v),
            ],
        )?;
        if r(o, 0x3267C, 0x7D5D0, 1)? != 0 || r(o, 0x3268C, 0x7D5D1, 1)? != 0 {
            drivers(o, [0x326A4, 0x326B8, 0x326CC])?;
            if changed {
                feedback(o, [0x326F4, 0x32700, 0x3270C], 0)?;
            }
        }
    }
    if r(o, 0x32744, EDGES, 4)? & 0x4000 != 0 {
        let current = r(o, 0x3275C, AUDIO_ROW, 1)? as i8;
        if current == 2 {
            let mode = r(o, 0x32780, 0x7E550, 4)?;
            let volume = r(o, 0x32788, 0x7E47C, 2)?;
            let row = r(o, 0x32790, ROW, 1)?;
            stores(
                o,
                &[
                    (0x3279C, 0x7E484, 4, 9),
                    (0x327A8, 0x7E492, 2, u32::MAX),
                    (0x327B4, EDGES, 4, 0),
                    (0x327BC, 0x7E494, 4, 127),
                    (0x327C8, 0x802D4, 4, mode),
                    (0x327D0, 0x7E478, 2, volume),
                    (0x327D8, ROW, 1, row.wrapping_sub(10)),
                ],
            )?;
            o.call(Call::SoundSelect(1))?;
            o.call(Call::SoundPlay)?;
        } else if current < 2 {
            stores(
                o,
                &[
                    (0x32804, 0x7E484, 4, 9),
                    (0x32810, 0x7E492, 2, u32::MAX),
                    (0x3281C, AUDIO_ROW, 1, 2),
                    (0x32824, 0x7E494, 4, 127),
                ],
            )?;
            o.call(Call::SoundSelect(1))?;
            o.call(Call::SoundPlay)?;
        }
    }
    if r(o, 0x32840, EDGES, 4)? & 0x10 != 0 && r(o, 0x32858, ROW, 1)? != 11 {
        drivers(o, [0x3286C, 0x32880, 0x32894])?;
        let current = r(o, 0x328A4, AUDIO_ROW, 1)?;
        w(
            o,
            0x328C0,
            AUDIO_ROW,
            1,
            if current == 0 {
                2
            } else {
                current.wrapping_sub(1)
            },
        )?;
        feedback(o, [0x328DC, 0x328E8, 0x328F4], 0)?;
    }
    if r(o, 0x32910, EDGES, 4)? & 0x40 != 0 && r(o, 0x32928, ROW, 1)? != 11 {
        drivers(o, [0x3293C, 0x32950, 0x32964])?;
        stores(
            o,
            &[(0x32988, 0x7E484, 4, 9), (0x32994, 0x7E492, 2, u32::MAX)],
        )?;
        let current = r(o, 0x3299C, AUDIO_ROW, 1)?.wrapping_add(1);
        stores(
            o,
            &[(0x329A8, 0x7E494, 4, 127), (0x329B4, AUDIO_ROW, 1, current)],
        )?;
        o.call(Call::SoundSelect(0))?;
        o.call(Call::SoundPlay)?;
        if (r(o, 0x329D0, AUDIO_ROW, 1)? as i8) >= 3 {
            w(o, 0x329E8, AUDIO_ROW, 1, 0)?;
        }
    }
    Ok(())
}
pub(super) fn cancel(o: &mut impl Owner) -> Result<(), ActorError> {
    let volume = r(o, 0x30870, 0x7E478, 2)?;
    let mode = r(o, 0x30878, 0x802D4, 4)?;
    stores(
        o,
        &[
            (0x30890, 0x7E550, 4, mode),
            (0x30894, 0x844D8, 1, mode),
            (0x30898, 0x84B58, 1, mode),
            (0x308A0, 0x7E47C, 2, volume),
            (0x308A4, 0x844D6, 1, volume),
            (0x308AC, 0x84B56, 1, volume),
        ],
    )?;
    o.call(Call::CardVolume([2, i32::from(volume as i16) as u32, 128]))?;
    for index in [0, 1] {
        let v = r(o, if index == 0 { 0x308B8 } else { 0x308CC }, 0x7E47C, 2)?;
        o.call(Call::CardVolume([index, i32::from(v as i16) as u32, 128]))?;
    }
    let mode = r(o, 0x308DC, 0x7E550, 4)?;
    o.call(Call::CardOutput(mode))?;
    stores(
        o,
        &[(0x32AC4, 0x7E484, 4, 9), (0x32AD0, 0x7E492, 2, u32::MAX)],
    )?;
    let row = r(o, 0x32AD8, ROW, 1)?;
    stores(
        o,
        &[
            (0x32AE4, EDGES, 4, 0),
            (0x32AEC, 0x7E494, 4, 127),
            (0x32AF8, ROW, 1, row.wrapping_sub(10)),
        ],
    )?;
    o.call(Call::SoundSelect(2))?;
    o.call(Call::SoundPlay).map(|_| ())
}
