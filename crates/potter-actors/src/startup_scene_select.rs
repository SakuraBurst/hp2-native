//! Scene selector201 /3C9B4 and its reached progress reconciliation38250.
use crate::ActorError;
/// Explicit native calls; unported alternate branches remain errors at their call sites.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Source3CAF8.
    Query24DE8,
    /// Source3CB28.
    Query19674,
    /// Source3CBB0 with original established arguments.
    Query1755C(u32, u32),
    /// Source3CBE4, including the special1/7 selector15 branch.
    Fade(u32),
}
/// Borrowed storage of the actual current/engine owners.
pub trait Owner {
    /// Read exact source bytes.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Complete one source store, retaining its prefix on failure.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Execute the named native service.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}
/// Source19464/193CC/6548C over the archive's FE1_NONS.TXT bytes at startup.
/// Only bounded decimal tokens are supported; missing delimiters/terminators are errors.
pub fn initialize_19464(
    globals: &mut crate::engine_globals::Globals,
    bytes: &[u8],
) -> Result<(), ActorError> {
    fn invalid(at: usize) -> ActorError {
        ActorError::Range(format!("FE1_NONS token at {at:#x}"))
    }
    fn token(bytes: &[u8], at: &mut usize) -> Result<i32, ActorError> {
        let start = *at;
        while bytes.get(*at).is_some_and(|b| *b > 0x20) {
            *at += 1;
        }
        let text = bytes
            .get(start..*at)
            .filter(|t| !t.is_empty() && t.len() < 8)
            .ok_or_else(|| invalid(start))?;
        let value = std::str::from_utf8(text)
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .ok_or_else(|| invalid(start))?;
        if bytes.get(*at).is_none() {
            return Err(invalid(*at));
        }
        while bytes.get(*at).is_some_and(|b| *b <= 0x20) {
            *at += 1;
        }
        Ok(value)
    }
    globals.write(0x194DC, 0x80298, 2, 0)?;
    let mut at = 0;
    loop {
        match bytes.get(at) {
            Some(b'0') => return Ok(()),
            None => return Err(invalid(at)),
            _ => {}
        }
        let a = token(bytes, &mut at)? % 100;
        let b = token(bytes, &mut at)? % 100;
        let count = globals.read(0x19584, 0x80298, 2)?;
        let base = 0x8040Cu32
            .checked_add(count * 4)
            .filter(|v| *v + 4 <= 0x80FC0)
            .ok_or_else(|| invalid(at))?;
        for (pc, offset, value) in [
            (0x195B4, 0, a % 10),
            (0x195CC, 1, a / 10),
            (0x19600, 2, b % 10),
            (0x19618, 3, b / 10),
        ] {
            globals.write(pc, base + offset, 1, value as u32)?;
        }
        globals.write(0x19630, 0x80298, 2, count + 1)?;
    }
}
/// Source19674: returns zero only for a matching transition from the startup table.
pub fn query_19674(o: &mut impl Owner) -> Result<u32, ActorError> {
    let count = o.read(0x19678, 0x80298, 2)?;
    if count == 0 {
        return Ok(1);
    }
    let old_level = o.read(0x19690, 0x844C7, 1)?;
    for i in 0..count {
        let base = 0x8040C + i * 4;
        if o.read(0x196A0, base + 1, 1)? == old_level
            && o.read(0x196B0, base, 1)? == o.read(0x196B4, 0x844C8, 1)?
            && o.read(0x196C4, base + 2, 1)? == o.read(0x196C8, 0x844C4, 2)?
            && o.read(0x196D8, base + 3, 1)? == o.read(0x196DC, 0x844C2, 1)?
        {
            return Ok(0);
        }
    }
    Ok(1)
}
/// Source F9/3CD1C: select the round transition, then request the in-scene restart state.
/// The unsigned operand has already been shifted right twelve bits by the caller.
/// State five takes precedence; a failed fade keeps its completed prefix and never writes four.
pub fn restart(owner: &mut impl Owner, encoded: u32) -> Result<(), ActorError> {
    let fade = match encoded {
        1 => 1,
        2 => 5,
        3 => 10,
        4 => 11,
        5 => 13,
        6 => 7,
        _ => 3,
    };
    owner.call(Call::Fade(fade))?;
    if owner.read(0x3CDAC, 0x7E160, 4)? != 5 {
        owner.write(0x3CDC0, 0x7E160, 4, 4)?;
    }
    Ok(())
}
/// Source FA/3CC80: complementary fade and clear the transition request after it succeeds.
pub fn resume(owner: &mut impl Owner, encoded: u32) -> Result<(), ActorError> {
    let fade = match encoded {
        1 => 2,
        3 => 9,
        4 => 12,
        5 => 14,
        _ => 4,
    };
    owner.call(Call::Fade(fade))?;
    owner.write(0x3CD10, 0x7E160, 4, 0)
}
/// The source358C8 call38334(1), after38900 and before the declared preceding-scene gap.
/// The six current bytes and maximum words are actual stores, not checkpoint values.
pub fn reset_progress(owner: &mut impl Owner) -> Result<(), ActorError> {
    reset_38334(owner, true)
}
/// Source38334(0), resetting runtime counters while retaining loaded current progress.
pub fn reset_runtime_progress(owner: &mut impl Owner) -> Result<(), ActorError> {
    reset_38334(owner, false)
}
fn reset_38334(owner: &mut impl Owner, clear_current: bool) -> Result<(), ActorError> {
    let flags = owner.read(0x38358, 0x7E110, 1)?;
    owner.write(0x3836C, 0x8022C, 1, 0)?;
    owner.write(0x38374, 0x7F3D0, 2, 0)?;
    owner.write(0x3837C, 0x7E4D4, 2, 0)?;
    owner.write(0x38388, 0x7E110, 1, flags & 0xFE)?;
    for i in 0..6 {
        owner.write(0x38390, 0x7E0A4 + i, 1, 0)?;
        owner.write(0x38394, 0x802D8 + i * 4, 4, 0)?;
        owner.write(0x38398, 0x7F1E0 + i * 2, 2, 0)?;
        owner.write(0x383A8, 0x7F3E8 + i, 1, 0)?;
    }
    if !clear_current {
        return Ok(());
    }
    // Nested16C94(0,53,0): global flag byte6, clearing bit5 in its JR delay slot.
    let flag = owner.read(0x16D8C, 0x84716, 1)?;
    owner.write(0x16D9C, 0x84716, 1, flag & !0x20)?;
    for i in 0..6 {
        owner.write(0x383E4, 0x84A91 + i, 1, 0)?;
        owner.write(0x383E8, 0x84A64 + i * 4, 4, 0)?;
    }
    Ok(())
}
/// Source38250's six progress bytes and maximum states, with live byte reloads.
pub fn reconcile(owner: &mut impl Owner) -> Result<(), ActorError> {
    if owner.read(0x38258, 0x84716, 1)? & 0x20 != 0 {
        if owner.read(0x3826C, 0x84A91, 1)? == 0 {
            owner.write(0x3827C, 0x84A91, 1, 1)?;
        }
        let flag = owner.read(0x38284, 0x7E110, 1)?;
        owner.write(0x38294, 0x7E110, 1, flag | 1)?;
    }
    owner.write(0x3829C, 0x8022C, 1, 0)?;
    for i in 0..6 {
        let mut current = owner.read(0x382BC, 0x84A91 + i, 1)?;
        if current != 0 {
            owner.write(0x382D0, 0x8022C, 1, i)?;
            current = owner.read(0x382D4, 0x84A91 + i, 1)?;
        }
        if current == 2 || owner.read(0x382E4, 0x7E0A4 + i, 1)? == 2 {
            owner.write(0x382F4, 0x84A91 + i, 1, 3)?;
            owner.write(0x382F8, 0x7E0A4 + i, 1, 3)?;
        }
        let current = owner.read(0x382FC, 0x84A91 + i, 1)?;
        let maximum = owner.read(0x38300, 0x7E0A4 + i, 1)?;
        if maximum < current {
            owner.write(0x38314, 0x7E0A4 + i, 1, current)?;
        }
    }
    Ok(())
}
/// Execute after the source operand pop; `encoded` is the raw unsigned operand>>12.
pub fn execute(owner: &mut impl Owner, encoded: u32) -> Result<(), ActorError> {
    reconcile(owner)?;
    // Keep source multiplication and byte truncations, including out-of-decimal inputs.
    let hundreds = ((u64::from(encoded) * 0x51EB851F) >> 37) as u32;
    let old_t = owner.read(0x3C9F4, 0x844C1, 1)?;
    let old_c = owner.read(0x3C9F8, 0x844C3, 1)?;
    owner.write(0x3CA04, 0x844C1, 1, hundreds)?;
    let remainder = encoded.wrapping_sub((hundreds & 0xFF).wrapping_mul(100));
    let tens = ((u64::from(remainder) * 0xCCCCCCCD) >> 35) as u32;
    let old_l = owner.read(0x3CA30, 0x844C2, 1)?;
    let old_p = owner.read(0x3CA34, 0x844C4, 1)?;
    for (pc, address, value) in [
        (0x3CA38, 0x844C3, 0),
        (0x3CA3C, 0x844C6, old_t),
        (0x3CA40, 0x844C9, old_c),
        (0x3CA44, 0x844C7, old_l),
        (0x3CA4C, 0x844C8, old_p),
    ] {
        owner.write(pc, address, 1, value)?;
    }
    let progress = remainder.wrapping_sub((tens & 0xFF).wrapping_mul(10));
    owner.write(0x3CA74, 0x844C2, 1, tens)?;
    owner.write(0x3CA90, 0x844C4, 2, progress)?;
    if hundreds & 0xFF == 0 {
        owner.write(0x3CA94, 0x844C1, 1, old_t)?;
    }
    owner.write(0x3CAA0, 0x7E160, 4, 5)?;
    if tens & 0xFF == 1 && progress & 0xFFFF == 7 {
        for (pc, address, width, value) in [
            (0x3CAC4, 0x7F3C0, 1, 1),
            (0x3CACC, 0x7E54C, 1, 1),
            (0x3CAD4, 0x803FC, 1, 1),
            (0x3CADC, 0x7F778, 2, 1),
            (0x3CAE4, 0x7F774, 1, 0),
        ] {
            owner.write(pc, address, width, value)?;
        }
        owner.call(Call::Fade(15))?;
        return Ok(());
    }
    if encoded == 1 {
        let next = if owner.call(Call::Query24DE8)? != 0 {
            8
        } else {
            6
        };
        owner.write(0x3CB10, 0x7E160, 4, next)?;
    }
    if owner.read(0x3CB18, 0x80210, 1)? != 0 {
        let gate = owner.call(Call::Query19674)?;
        if gate != 0 && owner.read(0x3CB3C, 0x7E160, 4)? == 5 {
            owner.write(0x3CB54, 0x7DB54, 1, 1)?;
        }
    }
    let previous = owner.read(0x3CB60, 0x844C7, 1)?;
    let skip = previous == 4 && owner.read(0x3CB70, 0x844C8, 1)? == 2;
    if !skip && owner.read(0x3CB80, 0x844CC, 4)? & 0xFFFF0000 == 0x01010000 {
        let last = owner.read(0x3CB98, 0x844D0, 2)?;
        if last == 9 {
            let level = owner.read(0x3CBA8, 0x844C2, 1)?;
            let progress = owner.read(0x3CBAC, 0x844C4, 2)?;
            if owner.call(Call::Query1755C(level, progress))? == 0 {
                for (pc, address, width, value) in [
                    (0x3CBC0, 0x844C1, 1, 1),
                    (0x3CBC4, 0x844C2, 1, 1),
                    (0x3CBC8, 0x844C4, 2, last),
                    (0x3CBCC, 0x844C3, 1, 0),
                ] {
                    owner.write(pc, address, width, value)?;
                }
            }
        }
    }
    if owner.read(0x3CBD4, 0x7DB58, 4)? == 0 {
        owner.call(Call::Fade(1))?;
    }
    Ok(())
}
