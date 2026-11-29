//! Source34464 status page and30D08/30D8C page switch tails.
use super::*;
pub(super) fn switch(o: &mut impl Owner, album: bool) -> Result<(), ActorError> {
    let (base, page) = if album { (0x30D38, 2) } else { (0x30DC0, 1) };
    if album {
        w(o, base, 0x7E480, 1, page)?;
    }
    stores(
        o,
        &[
            (if album { 0x30D44 } else { 0x30DA8 }, 0x7E484, 4, 9),
            (if album { 0x30D50 } else { 0x30DB4 }, 0x7E492, 2, u32::MAX),
        ],
    )?;
    if album {
        w(o, 0x30D58, 0x7F3B4, 1, 0)?;
    } else {
        w(o, base, 0x7E480, 1, page)?;
    }
    w(o, 0x30DC8, 0x7E494, 4, 127)?;
    o.call(Call::SoundSelect(0))?;
    o.call(Call::SoundPlay)?;
    Ok(())
}
fn label(
    o: &mut impl Owner,
    pc: u32,
    rp: u32,
    offset: u32,
    x: u32,
    y: u32,
    color: u32,
) -> Result<(), ActorError> {
    let p = pointer(o, pc, rp, offset)?;
    o.call(Call::StatusText([p, x, y, color])).map(|_| ())
}
pub(super) fn status(o: &mut impl Owner) -> Result<(), ActorError> {
    let p = pointer(o, 0x34468, 0x34488, 0xD8)?;
    let title_width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x34498, 0x344A0, 0x448)?;
    let width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x344B0, 0x344B8, 0x2C)?;
    let width = width
        .wrapping_add(o.call(Call::TextWidth(p))?)
        .wrapping_add(32);
    let x = 256u32.wrapping_sub((width as i32 >> 1) as u32);
    label(o, 0x344F8, 0x34504, 0xD8, 48, 36, 0x1C2C2E)?;
    o.call(Call::StatusLine([
        48,
        42,
        48u32.wrapping_add(title_width),
        42,
    ]))?;
    label(o, 0x34534, 0x3454C, 0x290, 48, 64, 0x111A1C)?;
    label(o, 0x34560, 0x34578, 0xDC, 48, 142, 0x111A1C)?;
    for (tp, rp, tp2, rp2, off, y) in [
        (0x34588, 0x34590, 0x345A4, 0x345BC, 0xBC, 64),
        (0x345CC, 0x345D4, 0x345E8, 0x34600, 0x8C, 142),
    ] {
        let p = pointer(o, tp, rp, off)?;
        let w = o.call(Call::TextWidth(p))?;
        label(o, tp2, rp2, off, 462u32.wrapping_sub(w), y, 0x111A1C)?;
    }
    let p = pointer(o, 0x34610, 0x34618, 0x448)?;
    o.call(Call::PlainText([p, x, 216]))?;
    let p = pointer(o, 0x34628, 0x34630, 0x448)?;
    let width = o.call(Call::TextWidth(p))?;
    let p = pointer(o, 0x34644, 0x3464C, 0x2C)?;
    o.call(Call::PlainText([
        p,
        x.wrapping_add(32).wrapping_add(width),
        216,
    ]))?;
    for i in 0..4u32 {
        let off = o.resource(0x34674, 0x6FFC0 + i * 4, 4)?;
        let grade = r(o, 0x34680, 0x844DDu32.wrapping_add(off), 1)? as i8 as i32;
        let args = if grade != 0 {
            [
                4,
                48 + i * 52,
                74,
                o.resource(
                    0x346BC,
                    0x7D648u32.wrapping_add((grade as u32).wrapping_mul(4)),
                    4,
                )?,
                0,
            ]
        } else {
            [5, 48 + i * 52, 74, 0x808080, 1]
        };
        o.call(Call::StatusIcon(args))?;
    }
    for i in 0..3u32 {
        let flag = o.resource(0x34734, 0x6FFD0 + i * 4, 4)?;
        let found = r(
            o,
            0x34744,
            0x84710u32.wrapping_add((flag as i32 >> 3) as u32),
            1,
        )? >> (flag & 7)
            & 1
            != 0;
        o.call(Call::StatusIcon([
            if found { 6 } else { 7 },
            315 + i * 50,
            74,
            0x808080,
            u32::from(!found),
        ]))?;
    }
    for (a, pc, x, base, base_x, flag, flagpc, flagx) in [
        (0x84501, 0x347CC, 132, 10, 124, 0x40, 0x3482C, 48),
        (0x84502, 0x3486C, 404, 8, 412, 0x20, 0x348CC, 312),
    ] {
        let count = r(o, pc, a, 1)? as i8 as i32;
        if count != 0 {
            o.call(Call::StatusIcon([count as u32, x, 178, 0x808080, 0]))?;
        }
        let won = count >= 3;
        o.call(Call::StatusIcon([
            if won { base } else { 0 },
            base_x,
            152,
            0x808080,
            u32::from(!won),
        ]))?;
        let won = r(o, flagpc, 0x84712, 1)? & flag != 0;
        o.call(Call::StatusIcon([
            if won {
                if flag == 0x40 { 11 } else { 9 }
            } else {
                7
            },
            flagx,
            152,
            0x808080,
            u32::from(!won),
        ]))?;
    }
    o.call(Call::SelectBorder)?;
    if r(o, 0x30D0C, EDGES, 4)? & 0x8000 != 0 {
        switch(o, true)?;
    }
    Ok(())
}
fn sound(o: &mut impl Owner, f: u32, args: [u32; 2]) -> Result<u32, ActorError> {
    o.call(Call::SelectSound(f, args))
}
pub(super) fn voice(o: &mut impl Owner, number: u32) -> Result<(), ActorError> {
    //59750 flags4: the speculative text pointer load is unused by this voice-only branch.
    if sound(o, 0x58734, [0, 0])? != 0 {
        sound(o, 0x584E8, [0, 0])?;
    }
    sound(o, 0x52B4C, [1, 1])?;
    if r(o, 0x597D0, 0x7F1AC, 4)? == 0 {
        o.call(Call::SelectActorSounds(true))?;
    }
    let language = r(o, 0x597F8, 0x802D0, 4)?;
    let voice = number.wrapping_add(language.wrapping_mul(54));
    sound(o, 0x5861C, [voice, 5])?;
    if r(o, 0x59820, 0x7F180, 4)? == u32::MAX {
        stores(
            o,
            &[
                (0x5983C, 0x7F18C, 4, 5),
                (0x59848, 0x7F184, 4, 8),
                (0x59868, 0x7F188, 4, voice),
            ],
        )?;
    }
    Ok(())
}
fn change(o: &mut impl Owner, direction: i32) -> Result<(), ActorError> {
    let selected = r(o, 0x3344C, 0x7F728, 1)? as i8 as i32;
    let mut grid = 0;
    for i in 0..24u32 {
        if o.resource(0x33464, 0x7D5EC + i, 1)?.wrapping_sub(1) == selected as u32 {
            grid = i as i32;
            break;
        }
    }
    // There is at least one owned card (the selected one). One complete traversal must find it.
    let mut chosen = None;
    for _ in 0..24 {
        grid = grid.wrapping_add(direction);
        if grid < 0 {
            grid = 23;
        }
        if grid >= 24 {
            grid = 0;
        }
        let flag = o
            .resource(0x334C4, 0x7D5EC + grid as u32, 1)?
            .wrapping_add(170);
        if r(o, 0x334D8, 0x84710 + (flag >> 3), 1)? >> (flag & 7) & 1 != 0 {
            chosen = Some(grid);
            break;
        }
    }
    let grid =
        chosen.ok_or_else(|| ActorError::Range("33438 no owned card in one traversal".into()))?;
    let selected = o
        .resource(0x33500, 0x7D5EC + grid as u32, 1)?
        .wrapping_sub(1);
    if r(o, 0x33508, 0x7F728, 1)? as i8 as i32 as u32 == selected {
        return Ok(());
    }
    stores(
        o,
        &[
            (0x3352C, 0x7E484, 4, 9),
            (0x33538, 0x7E492, 2, u32::MAX),
            (0x33544, 0x7E494, 4, 127),
        ],
    )?;
    o.call(Call::SoundSelect(0))?;
    o.call(Call::SoundPlay)?;
    stores(
        o,
        &[
            (0x3357C, 0x7F3B4, 1, 0),
            (0x33584, 0x7E374, 1, 0),
            (0x3358C, 0x7F728, 1, selected),
        ],
    )?;
    let card = o.resource(
        0x33590,
        0x7D604u32.wrapping_add(selected as i8 as i32 as u32),
        1,
    )?;
    o.call(Call::OwnedCardImage(card))?;
    w(o, 0x335BC, 0x7F3B4, 1, 1)?;
    voice(o, card.wrapping_sub(1))
}
pub(super) fn owned_page(o: &mut impl Owner) -> Result<(), ActorError> {
    if r(o, 0x33800, 0x7F728, 1)? as i8 == -1 {
        return Ok(());
    }
    if r(o, 0x33814, EDGES, 4)? & 0x80 != 0 {
        change(o, -1)?;
    }
    if r(o, 0x33834, EDGES, 4)? & 0x20 != 0 {
        change(o, 1)?;
    }
    let selected = r(o, 0x33854, 0x7F728, 1)? as i8 as i32 as u32;
    let card = o.resource(0x33864, 0x7D604u32.wrapping_add(selected), 1)?;
    o.call(Call::OwnedCardSprite)?;
    let retry = r(o, 0x596C0, 0x7F184, 4)?;
    if retry != 0 {
        let number = r(o, 0x596D8, 0x7F188, 4)?;
        let selector = r(o, 0x596E0, 0x7F18C, 4)?;
        w(o, 0x596F0, 0x7F184, 4, retry.wrapping_sub(1))?;
        sound(o, 0x5861C, [number, selector])?;
        if (r(o, 0x59700, 0x7F180, 4)? as i32) >= 0 {
            w(o, 0x59714, 0x7F184, 4, 0)?;
        }
    }
    let phase = r(o, 0x3387C, 0x7F3B4, 1)?;
    if phase < 30 {
        w(o, 0x33894, 0x7F3B4, 1, phase.wrapping_add(1))?;
    } else if sound(o, 0x58734, [0, 0])? == 0 && r(o, 0x338B4, 0x7F3B4, 1)? < 200 {
        w(o, 0x338D8, 0x7F3B4, 1, 200)?;
        voice(o, card.wrapping_add(26))?;
    }
    let phase = r(o, 0x338E8, 0x7F3B4, 1)?;
    let off = if phase == 200 { 0x44C } else { 0x4B8 };
    let p = pointer(
        o,
        if phase == 200 { 0x338FC } else { 0x33918 },
        if phase == 200 { 0x33908 } else { 0x33924 },
        off + card.wrapping_sub(1).wrapping_mul(4),
    )?;
    o.call(Call::Centered { pointer: p, y: 188 })?;
    let p = pointer(o, 0x3393C, 0x33950, 0x348)?;
    o.call(Call::CardText([p, 160, 128, 116]))?;
    Ok(())
}
pub(super) fn close(o: &mut impl Owner) -> Result<(), ActorError> {
    for _ in 0..1024 {
        if sound(o, 0x52AF8, [1, 0])? == 0 {
            sound(o, 0x52B4C, [1, 0])?;
            o.call(Call::SelectActorSounds(false))?;
            return Ok(());
        }
        sound(o, 0x52684, [0, 0])?;
    }
    crate::unsupported("585AC active stream wait budget exhausted")
}
