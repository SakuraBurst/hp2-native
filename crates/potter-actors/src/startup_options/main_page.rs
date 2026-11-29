//! Shared main-page branches314F0..31FD0, with source mode-four row omissions.
use super::*;
pub(super) fn frame(
    o: &mut impl Owner,
    lower: u32,
    back_width: u32,
    reverse_width: u32,
) -> Result<(), ActorError> {
    let fade = r(o, 0x3150C, 0x7DB58, 4)?;
    w(o, 0x31510, 0x7D5DC, 4, 0)?;
    if fade != 0 {
        return Ok(());
    }
    if (r(o, 0x314F4, ROW, 1)? as i8) > 7 {
        w(o, 0x3152C, ROW, 1, lower)?;
    }
    let capability = r(o, 0x31534, 0x7DED9, 1)?;
    let has_vibration = capability != 0 || r(o, 0x31548, 0x802B4, 4)? != 0;
    let menu_mode = r(o, 0x315F0, 0x7DBB8, 4)? == 4;
    let selected = r(o, 0x315A8, ROW, 1)?;
    let base = if has_vibration { 80 } else { 62 };
    if has_vibration {
        choice(o, [0x31574, 0x31580], 0x2CC, [80, 1, selected, 1, 248])?;
    }
    choice(
        o,
        [0x315A0, 0x315B8],
        0x2C8,
        [base + 18, 2, selected, 1, 248],
    )?;
    choice(
        o,
        [0x315C8, 0x315E0],
        0x2C4,
        [base + 36, 3, selected, 1, 248],
    )?;
    let extra = if menu_mode {
        0
    } else {
        choice(
            o,
            [0x31608, 0x31620],
            0x1C,
            [base + 54, 4, selected, 1, 248],
        )?;
        18
    };
    choice(
        o,
        [0x31638, 0x31650],
        0x35C,
        [base + 54 + extra, 5, selected, 1, 248],
    )?;
    choice(
        o,
        [0x31660, 0x31678],
        0x44,
        [base + 72 + extra, 6, selected, 1, 248],
    )?;
    let p = pointer(o, 0x3168C, 0x31698, 0x524)?.wrapping_add(4);
    o.call(Call::RawChoice([p, base + 90 + extra, 7, selected, 1, 248]))?;
    let mut vibration_style = 4;
    if selected == 1 && has_vibration {
        vibration_style = 0;
        if r(o, 0x316EC, EDGES, 4)? & 0xA0 != 0 {
            let value = r(o, 0x31704, 0x802C4, 4)? ^ 1;
            w(o, 0x31714, 0x802C4, 4, value)?;
            let byte = r(o, 0x31720, 0x802C4, 1)?;
            stores(
                o,
                &[(0x31728, 0x844DB, 1, byte), (0x31730, 0x84B5B, 1, byte)],
            )?;
            let enabled = r(o, 0x308FC, 0x802C4, 4)? != 0;
            if enabled {
                stores(
                    o,
                    &[
                        (0x30910, 0x7DF80, 4, u32::MAX - 3),
                        (0x3091C, 0x7DF7C, 4, 255),
                    ],
                )?;
            } else {
                stores(o, &[(0x3092C, 0x7DF80, 4, 0), (0x30934, 0x7DF7C, 4, 0)])?;
            }
            feedback(o, [0x3174C, 0x31758, 0x31764], 0)?;
        }
    }
    if has_vibration {
        let vibration = r(o, 0x317B4, 0x802C4, 4)?;
        choice(
            o,
            [0x317BC, 0x317CC],
            0x250,
            [80, 1, vibration, vibration_style, 270],
        )?;
        choice(
            o,
            [0x317E8, 0x317F8],
            0x248,
            [
                80,
                0,
                vibration,
                vibration_style,
                back_width.wrapping_add(280),
            ],
        )?;
    }
    let mut style = 4;
    if selected == 2 {
        if r(o, 0x3181C, EDGES, 4)? & 0xA0 != 0 {
            stores(
                o,
                &[(0x31848, 0x7E484, 4, 9), (0x31854, 0x7E492, 2, u32::MAX)],
            )?;
            let v = r(o, 0x3185C, 0x7F3D8, 4)? ^ 1;
            stores(
                o,
                &[
                    (0x31868, 0x7E494, 4, 127),
                    (0x31874, 0x7F3D8, 4, v),
                    (0x31888, 0x84A90, 1, v),
                    (0x31890, 0x85110, 1, v),
                ],
            )?;
            o.call(Call::SoundSelect(0))?;
            o.call(Call::SoundPlay)?;
        }
        style = 0;
    }
    let view = r(o, 0x318DC, 0x7F3D8, 4)?;
    let y = base + 18;
    choice(o, [0x318E4, 0x318F4], 0x2BC, [y, 1, view, style, 270])?;
    choice(
        o,
        [0x31910, 0x31920],
        0x23C,
        [y, 0, view, style, reverse_width.wrapping_add(280)],
    )?;
    style = 4;
    if selected == 3 {
        if r(o, 0x31944, EDGES, 4)? & 0xA0 != 0 {
            stores(
                o,
                &[
                    (0x31970, 0x7E484, 4, 9),
                    (0x3197C, 0x7E492, 2, u32::MAX),
                    (0x31988, 0x7E494, 4, 127),
                ],
            )?;
            let v = r(o, 0x31994, 0x802AC, 4)? ^ 1;
            stores(
                o,
                &[
                    (0x319A4, 0x802AC, 4, v),
                    (0x319A8, 0x84A8C, 4, v),
                    (0x319B0, 0x8510C, 4, v),
                ],
            )?;
            o.call(Call::SoundSelect(0))?;
            o.call(Call::SoundPlay)?;
        }
        style = 0;
    }
    let flight = r(o, 0x319D0, 0x802AC, 4)?;
    choice(
        o,
        [0x319D8, 0x319E8],
        0x2BC,
        [base + 36, 1, flight, style, 270],
    )?;
    choice(
        o,
        [0x31A04, 0x31A14],
        0x23C,
        [base + 36, 0, flight, style, reverse_width.wrapping_add(280)],
    )?;
    if !menu_mode {
        let mut style = 4;
        if selected == 4 {
            style = 0;
            if r(o, 0x31A4C, EDGES, 4)? & 0xA0 != 0 {
                let auto = r(o, 0x31A74, 0x8021C, 4)? ^ 1;
                w(o, 0x31A84, 0x8021C, 4, auto)?;
                let byte = r(o, 0x31A8C, 0x8021C, 1)?;
                stores(
                    o,
                    &[
                        (0x31A98, EDGES, 4, 0),
                        (0x31AA0, 0x7E484, 4, 9),
                        (0x31AA8, 0x7E492, 2, u32::MAX),
                        (0x31AB0, 0x7E494, 4, 127),
                        (0x31AB8, 0x80210, 1, byte),
                    ],
                )?;
                o.call(Call::SoundSelect(0))?;
                o.call(Call::SoundPlay)?;
                if r(o, 0x31AD4, 0x80210, 1)? != 0 {
                    o.call(Call::SaveImage)?;
                    let row = r(o, 0x31AF8, ROW, 1)?;
                    stores(
                        o,
                        &[
                            (0x31B00, 0x7E484, 4, 9),
                            (0x31B08, 0x7E492, 2, u32::MAX),
                            (0x31B10, 0x7E494, 4, 127),
                            (0x31B1C, ROW, 1, row.wrapping_add(10)),
                        ],
                    )?;
                    o.call(Call::SoundSelect(1))?;
                    o.call(Call::SoundPlay)?;
                }
            }
        }
        let auto = r(o, 0x31B44, 0x8021C, 4)?;
        choice(
            o,
            [0x31B4C, 0x31B5C],
            0x250,
            [base + 54, 1, auto, style, 270],
        )?;
        choice(
            o,
            [0x31B78, 0x31B88],
            0x248,
            [base + 54, 0, auto, style, back_width.wrapping_add(280)],
        )?;
        if r(o, 0x31B98, EDGES, 4)? & 0x1000 != 0 {
            feedback(o, [0x31BD4, 0x31BE0, 0x31BEC], 2)?;
            w(o, 0x31C0C, 0x7F1C4, 1, 6)?;
            let edges = r(o, 0x31C14, EDGES, 4)?;
            stores(
                o,
                &[
                    (0x31C20, 0x7F708, 1, 0),
                    (0x31C2C, EDGES, 4, edges & !0x1000),
                ],
            )?;
            restore_main(o)?;
            w(o, 0x31C3C, EDGES, 4, 0)?;
        }
    }
    let selected = r(o, 0x31C44, ROW, 1)?;
    if selected.wrapping_sub(1) >= 4 && r(o, 0x31C60, EDGES, 4)? & 0x4000 != 0 {
        if selected != 7 {
            w(o, 0x31C98, ROW, 1, selected.wrapping_add(10))?;
            feedback(o, [0x31CA4, 0x31CB0, 0x31CBC], 1)?;
        } else if !menu_mode {
            w(o, 0x31CF4, ROW, 1, selected.wrapping_add(10))?;
        } else {
            return main_input(o, lower);
        }
        stores(o, &[(0x31CFC, 0x7DC5C, 1, 0), (0x31D04, EDGES, 4, 0)])?;
    }
    main_input(o, lower)
}
fn main_input(o: &mut impl Owner, lower: u32) -> Result<(), ActorError> {
    let menu_mode = r(o, 0x31D7C, 0x7DBB8, 4)? == 4;
    if r(o, 0x31D0C, EDGES, 4)? & 0x10 != 0 {
        stores(
            o,
            &[(0x31D34, 0x7E484, 4, 9), (0x31D40, 0x7E492, 2, u32::MAX)],
        )?;
        let selected = r(o, 0x31D48, ROW, 1)?.wrapping_sub(1);
        stores(
            o,
            &[(0x31D54, 0x7E494, 4, 127), (0x31D60, ROW, 1, selected)],
        )?;
        o.call(Call::SoundSelect(0))?;
        o.call(Call::SoundPlay)?;
        let selected = if selected == 4 && menu_mode {
            w(o, 0x31DA8, ROW, 1, 3)?;
            3
        } else {
            selected
        };
        if (selected as i8) < lower as i8 {
            w(o, 0x31DCC, ROW, 1, 7)?;
        }
    }
    if r(o, 0x31E14, EDGES, 4)? & 0x40 != 0 {
        stores(
            o,
            &[(0x31E3C, 0x7E484, 4, 9), (0x31E48, 0x7E492, 2, u32::MAX)],
        )?;
        let selected = r(o, 0x31E50, ROW, 1)?.wrapping_add(1);
        stores(
            o,
            &[(0x31E5C, 0x7E494, 4, 127), (0x31E68, ROW, 1, selected)],
        )?;
        o.call(Call::SoundSelect(0))?;
        o.call(Call::SoundPlay)?;
        let selected = if selected == 4 && menu_mode {
            w(o, 0x31EB0, ROW, 1, 5)?;
            5
        } else {
            selected
        };
        if (selected as i8) > 7 {
            w(o, 0x31F1C, ROW, 1, lower)?;
        }
    }
    let selected = r(o, 0x31F80, ROW, 1)?;
    text(
        o,
        if selected.wrapping_sub(1) < 4 {
            [0x31F9C, 0x31FA4]
        } else {
            [0x31FB4, 0x31FBC]
        },
        if selected.wrapping_sub(1) < 4 {
            0x4C
        } else {
            0x314
        },
        224,
    )
}
