//! Source-ordered post-state helper `0x00026568..0x00026780`.
//!
//! Nested calls are explicit service boundaries on the same owner. This component does not
//! implement their frame-heap, sound, or mode-transition behavior, and it does not supply values
//! for argument registers that the source leaves unestablished.

use crate::ActorError;

const GATE: u32 = 0x0007_DB58;
const STATE: u32 = 0x0007_E160;
const NEXT_STATE: u32 = 0x0007_DBC0;
const SAVED_STATE: u32 = 0x0007_DBB8;
const PENDING: u32 = 0x0007_FBB0;
const POST_MODE: u32 = 0x0007_DB54;
const FIELD_A0: u32 = 0x0008_44C2;
const FIELD_A1: u32 = 0x0008_44C4;
const FIELD_A0_WORD: u32 = 0x0007_DBA0;
const MODE: u32 = 0x0007_DBD0;

/// A nested source call with only the arguments established by `26568`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `2B534(a0)` from one of the five conditional state branches.
    Source2B534 {
        /// Source `jal` instruction PC.
        pc: u32,
        /// Source argument `a0 = 1`.
        a0: u32,
    },
    /// `299A8()` at `26674`; its actual `v0` controls the following branch.
    Source299A8,
    /// `17598(a0, a1)` at `266D0`; neither `a2` nor `a3` is established here.
    Source17598 {
        /// Byte loaded at `266AC` from `844C2`.
        a0: u8,
        /// Little-endian halfword loaded at `266B0` from `844C4`.
        a1: u16,
    },
    /// `52488()` at `266D8`, with no newly established argument registers.
    Source52488,
    /// `52684()` at `266E0`, with no newly established argument registers.
    Source52684,
    /// `34930()` at `266E8`, with no newly established argument registers.
    Source34930,
    /// `34EC4()` at `266F0`, with no newly established argument registers.
    Source34EC4,
    /// `2B7B0()` at `26700`, with no established argument registers.
    Source2B7B0,
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Source2B534 { pc, .. } => pc,
            Self::Source299A8 => 0x0002_6674,
            Self::Source17598 { .. } => 0x0002_66D0,
            Self::Source52488 => 0x0002_66D8,
            Self::Source52684 => 0x0002_66E0,
            Self::Source34930 => 0x0002_66E8,
            Self::Source34EC4 => 0x0002_66F0,
            Self::Source2B7B0 => 0x0002_6700,
        }
    }
}

/// Actual owner of guest storage and nested source services.
pub trait Engine {
    /// Executes an unsigned byte load at its source instruction PC.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes one unsigned little-endian halfword load at its source instruction PC.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at its source instruction PC.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one typed nested-call boundary and returns its actual `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

/// Source1755C: zero level matches immediately; otherwise compare the live level and map.
/// The map is not read after a mismatching level, including on a missing-byte failure path.
pub fn query_1755c(
    level: u32,
    map: u32,
    mut read: impl FnMut(u32, u32) -> Result<u32, ActorError>,
) -> Result<u32, ActorError> {
    if level == 0 {
        return Ok(1);
    }
    if level != read(0x17568, 0x7E4C4)? {
        return Ok(0);
    }
    Ok(u32::from(map == read(0x1757C, 0x80350)?))
}

/// Source17598: retain the previous playable entry before an autosave transition.
pub fn capture_17598(o: &mut impl Engine, level: u8, map: u16) -> Result<(), ActorError> {
    if o.read32(0x1759C, 0x7E4C4)? == 0 {
        return Ok(());
    }
    if o.read32(0x175B8, 0x844CC)? & 0xFFFF0000 == 0x01010000 && o.read8(0x175D0, 0x844D0)? == 9 {
        let same = query_1755c(u32::from(level), u32::from(map), |p, a| o.read32(p, a))? != 0;
        if same && o.read8(0x175F0, 0x844D1)? == 0 {
            return Ok(());
        }
    }
    let team = o.read8(0x17604, 0x7E4D0)?;
    let level = o.read8(0x1760C, 0x7E4C4)?;
    let map = o.read8(0x17614, 0x80350)?;
    let character = o.read8(0x1761C, 0x7F480)?;
    for (pc, a, v) in [
        (0x17624, 0x844CE, team),
        (0x17628, 0x844CF, level),
        (0x1762C, 0x844D0, map),
        (0x17630, 0x844D1, character),
    ] {
        o.write(pc, a, 1, u32::from(v))?;
    }
    Ok(())
}
fn call_2b534(engine: &mut impl Engine, pc: u32) -> Result<(), ActorError> {
    engine.call(Call::Source2B534 { pc, a0: 1 })?;
    Ok(())
}

fn execute_nonzero_gate(engine: &mut impl Engine) -> Result<u32, ActorError> {
    if engine.call(Call::Source299A8)? == 0 {
        return Ok(0);
    }
    match engine.read8(0x0002_6688, POST_MODE)? {
        0 => {
            engine.call(Call::Source2B7B0)?;
            let state = engine.read32(0x0002_670C, STATE)?;
            let next = match state {
                6 => 1,
                8 => 9,
                4 => return Ok(0),
                _ => {
                    let current = engine.read32(0x0002_675C, NEXT_STATE)?;
                    engine.write(0x0002_6764, SAVED_STATE, 4, current)?;
                    return Ok(1);
                }
            };
            engine.write(0x0002_673C, NEXT_STATE, 4, next)?;
            engine.write(0x0002_6744, SAVED_STATE, 4, next)?;
            Ok(1)
        }
        1 => {
            let a0 = engine.read8(0x0002_66AC, FIELD_A0)?;
            let a1 = engine.read16(0x0002_66B0, FIELD_A1)?;
            engine.write(0x0002_66BC, POST_MODE, 1, 2)?;
            engine.write(0x0002_66C4, FIELD_A0_WORD, 4, 0)?;
            engine.write(0x0002_66CC, MODE, 4, 2)?;
            engine.call(Call::Source17598 { a0, a1 })?;
            engine.call(Call::Source52488)?;
            engine.call(Call::Source52684)?;
            engine.call(Call::Source34930)?;
            engine.call(Call::Source34EC4)?;
            Ok(0)
        }
        _ => Ok(0),
    }
}

/// Executes `26568..26780` and returns the actual source `v0`.
///
/// All guest reloads remain live across calls and stores, including the single unsigned `LHU`
/// at `266B0`. Completed stores and calls remain committed when a later operation fails.
/// The host prologue/epilogue has no guest
/// stack effect in this component.
pub fn execute(engine: &mut impl Engine) -> Result<u32, ActorError> {
    if engine.read32(0x0002_656C, GATE)? != 0 {
        return execute_nonzero_gate(engine);
    }

    let initial = engine.read32(0x0002_6584, STATE)?;
    if initial == 1 {
        call_2b534(engine, 0x0002_6594)?;
        let pending = engine.read32(0x0002_65A0, PENDING)?;
        if pending != 0 {
            engine.write(0x0002_65B4, NEXT_STATE, 4, initial)?;
        } else {
            engine.write(0x0002_65C4, NEXT_STATE, 4, 6)?;
        }
        engine.write(0x0002_65CC, PENDING, 4, 0)?;
    }

    let mut state = engine.read32(0x0002_65D4, STATE)?;
    if state == 6 {
        call_2b534(engine, 0x0002_65E4)?;
        engine.write(0x0002_65F4, NEXT_STATE, 4, 1)?;
        state = engine.read32(0x0002_65FC, STATE)?;
    }
    if state == 8 {
        call_2b534(engine, 0x0002_660C)?;
        engine.write(0x0002_661C, NEXT_STATE, 4, 9)?;
    }

    state = engine.read32(0x0002_6624, STATE)?;
    if state == 3 {
        call_2b534(engine, 0x0002_6634)?;
        engine.write(0x0002_6644, NEXT_STATE, 4, 2)?;
    }

    state = engine.read32(0x0002_664C, STATE)?;
    if state == 7 {
        call_2b534(engine, 0x0002_665C)?;
        engine.write(0x0002_6668, NEXT_STATE, 4, state)?;
    }
    Ok(0)
}

#[cfg(test)]
mod book_query_tests {
    use super::*;
    #[test]
    fn zero_and_mismatched_levels_do_not_read_the_map() {
        assert_eq!(
            query_1755c(0, 9, |_, _| Err(ActorError::Range("unread".into()))).ok(),
            Some(1)
        );
        let mut reads = Vec::new();
        let result = query_1755c(2, 7, |p, a| {
            reads.push((p, a));
            Ok(4)
        });
        assert_eq!(result.ok(), Some(0));
        assert_eq!(reads, [(0x17568, 0x7E4C4)]);
    }
    #[test]
    fn matching_level_requires_an_established_map() {
        assert!(
            query_1755c(2, 7, |_, a| if a == 0x7E4C4 {
                Ok(2)
            } else {
                Err(ActorError::Range("missing map".into()))
            })
            .is_err()
        );
    }
}
