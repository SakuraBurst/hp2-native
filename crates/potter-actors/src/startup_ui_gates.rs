//! Source helpers `283BC`, `2845C`, `28770`, `295C0`, `299A8` and `2FC7C`.
//!
//! Guest storage and nested operations belong to one [`Engine`]. Text and sound calls are typed
//! service boundaries: this module resolves their source arguments but does not implement a font,
//! renderer, HUD or audible backend. `28770` ports the optional prefix, action-selection gates and
//! tail and the triangle sound/input synchronization; other selected actions stop at their
//! first unported instruction.

use crate::ActorError;

const CURRENT: u32 = 0x0007_DBB8;
const PAUSE: u32 = 0x0007_DBD0;
const STRINGS: u32 = 0x0008_034C;
const TEXT_CURSOR: u32 = 0x0008_02B4;
const EDGES: u32 = 0x0007_DFBC;
const UI_STATUS: u32 = 0x0007_EBCC;

/// Nested native operations required by the ported helpers.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Source131AC, four synchronized physical pad polls.
    SettleInput,
    /// Source52684 on paused drivers.
    TickSound,
    /// Source58588.
    CloseSelect,
    /// Source13208 polling without frame-edge generation.
    PollInput,
    /// Source30B60, without the caller280D4 image loading.
    OptionsInit,
    /// Source3397C.
    PauseTipInit,
    /// Source28674 release wait and its action-history clears.
    ReleaseInput(u32),
    /// Source58550 stops both dialogue contexts.
    StopDialogue,
    /// Source52C14 followed by52B80 on7E484.
    Feedback,
    /// `28710 -> 52488`, pause all three sound drivers.
    Call52488,
    /// `28758 -> 524D4`, resume all three sound drivers.
    Call524D4,
    /// `284CC -> 52B2C`; its logical sound result is used by `2845C`.
    Call52B2C,
    /// One `1A340(text, y)` call with the already resolved string-table entry.
    Call1A340 {
        /// Source `jal` PC.
        pc: u32,
        /// Word read from the actual resource string table.
        text: u32,
        /// Source `a1` argument.
        y: u32,
    },
    /// `2FCC4 -> 2FD98`, with its dynamically selected zero/one argument.
    Call2FD98 {
        /// Source `a0` argument.
        value: u32,
    },
    /// `2FCF4 -> 30CCC`.
    Call30CCC,
    /// `2FD20 -> 2E050`, including the numeric-HUD frontier of that callee.
    Call2E050,
    /// `2FD58 -> 30E04(160)`.
    Call30E04 {
        /// Source `a0` argument.
        x: u32,
    },
    /// `2FD68 -> 295FC(160, 160, 96)`.
    Call295FC {
        /// Source `a0` argument.
        red: u32,
        /// Source `a1` argument.
        green: u32,
        /// Source `a2` argument.
        blue: u32,
    },
    /// Unconditional tail call `2FD80 -> 2FBB0`.
    Call2FBB0,
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::SettleInput => 0x28938,
            Self::TickSound => 0x2898C,
            Self::CloseSelect => 0x288F4,
            Self::PollInput => 0x28684,
            Self::OptionsInit => 0x28AF4,
            Self::PauseTipInit => 0x28AFC,
            Self::ReleaseInput(_) => 0x28AB8,
            Self::StopDialogue => 0x28AC8,
            Self::Feedback => 0x28A90,
            Self::Call52488 => 0x28710,
            Self::Call524D4 => 0x28758,
            Self::Call52B2C => 0x0002_84CC,
            Self::Call1A340 { pc, .. } => pc,
            Self::Call2FD98 { .. } => 0x0002_FCC4,
            Self::Call30CCC => 0x0002_FCF4,
            Self::Call2E050 => 0x0002_FD20,
            Self::Call30E04 { .. } => 0x0002_FD58,
            Self::Call295FC { .. } => 0x0002_FD68,
            Self::Call2FBB0 => 0x0002_FD80,
        }
    }
}

/// Actual owner of checked guest reads, guest writes and nested native services.
pub trait Engine {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes a nested operation on this same owner and returns its source `v0` value.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn text(
    engine: &mut impl Engine,
    resource_pc: u32,
    entry_pc: u32,
    call_pc: u32,
    offset: u32,
    y: u32,
) -> Result<(), ActorError> {
    let strings = engine.read32(resource_pc, STRINGS)?;
    let entry = engine.read32(entry_pc, strings.wrapping_add(offset))?;
    engine.call(Call::Call1A340 {
        pc: call_pc,
        text: entry,
        y,
    })?;
    Ok(())
}

/// Executes the complete `299A8` leaf and returns the actual word at `gp+0x830` (`7D148`).
pub fn execute_299a8(engine: &mut impl Engine) -> Result<u32, ActorError> {
    engine.read32(0x0002_99A8, 0x0007_D148)
}

/// Executes `295C0..295F8`, including the signed `BLTZ` and its delay-slot result.
pub fn execute_295c0(engine: &mut impl Engine) -> Result<u32, ActorError> {
    if execute_299a8(engine)? == 0 {
        return Ok(0);
    }
    let second = engine.read32(0x0002_95D8, 0x0007_D14C)? as i32;
    Ok(u32::from(second < 0))
}

/// Executes all three mode branches of `283BC..28458` for source arguments `(x, y)`.
///
/// Mode zero emits two text calls, first at vertical position `x` and then at `y`; mode one emits
/// one call at `x` (the `283E4` branch delay). Other modes return zero without resolving the resource pointer.
pub fn execute_283bc(engine: &mut impl Engine, x: u32, y: u32) -> Result<u32, ActorError> {
    match engine.read32(0x0002_83C4, 0x0007_DF68)? {
        0 => {
            let strings = engine.read32(0x0002_83F4, STRINGS)?;
            let first = engine.read32(0x0002_83FC, strings.wrapping_add(0x234))?;
            engine.write(0x0002_8404, TEXT_CURSOR, 4, 0)?;
            engine.call(Call::Call1A340 {
                pc: 0x0002_8408,
                text: first,
                y: x,
            })?;
            text(engine, 0x0002_8414, 0x0002_841C, 0x0002_8440, 0x238, y)?;
            Ok(1)
        }
        1 => {
            let strings = engine.read32(0x0002_842C, STRINGS)?;
            let entry = engine.read32(0x0002_8434, strings.wrapping_add(0x3D4))?;
            engine.write(0x0002_843C, TEXT_CURSOR, 4, 0)?;
            engine.call(Call::Call1A340 {
                pc: 0x0002_8440,
                text: entry,
                y: x,
            })?;
            Ok(1)
        }
        _ => Ok(0),
    }
}

/// Executes `2845C..28668` and returns its actual zero/one result.
///
/// Resource strings are resolved by separate checked reads of `8034C` and each selected table
/// entry. `84A88` uses wrapping word increment. Every conditional text call and all early returns
/// retain source read/call/store order.
pub fn execute_2845c(engine: &mut impl Engine) -> Result<u32, ActorError> {
    let mut result = 1_u32;
    let state = engine.read32(0x0002_8460, CURRENT)?;
    if state.wrapping_sub(2) >= 2 {
        return Ok(result);
    }
    if engine.read32(0x0002_8484, PAUSE)? == 2 {
        return Ok(result);
    }
    if execute_295c0(engine)? == 0 {
        return Ok(result);
    }
    if engine.read32(0x0002_84A8, 0x0007_DB5C)? != 0 {
        return Ok(result);
    }
    if engine.read8(0x0002_84BC, 0x0008_44C3)? == 3 {
        return Ok(result);
    }

    if engine.call(Call::Call52B2C)? == 16 && engine.read32(0x0002_84E4, 0x0007_DC68)? == 0 {
        let pause = engine.read32(0x0002_84F8, PAUSE)?;
        engine.write(0x0002_8500, TEXT_CURSOR, 4, 0)?;
        // 28508 is the delay slot of BNEZ pause: it executes on both outcomes.
        result = 0;
        if pause == 0 {
            let edges = engine.read32(0x0002_8510, EDGES)?;
            engine.write(0x0002_8520, EDGES, 4, edges | 8)?;
        }
        text(engine, 0x0002_8528, 0x0002_8530, 0x0002_8534, 0x268, 60)?;
    }

    if execute_283bc(engine, 160, 180)? != 0 {
        if engine.read32(0x0002_8554, CURRENT)? == 3 {
            return Ok(result);
        }
        if engine.read32(0x0002_8568, PAUSE)? != 0 {
            return Ok(result);
        }
        let edges = engine.read32(0x0002_857C, EDGES)?;
        engine.write(0x0002_858C, EDGES, 4, edges | 8)?;
        return Ok(result);
    }

    let mut state = engine.read32(0x0002_859C, CURRENT)?;
    if state == 3 && engine.read32(0x0002_85B0, 0x0007_DB58)? == 0 {
        if engine.read32(0x0002_85C4, 0x0007_FBF4)? & 0x20 != 0 {
            text(engine, 0x0002_85DC, 0x0002_85E4, 0x0002_85E8, 0x98, 50)?;
        }
        if engine.read32(0x0002_85F4, 0x0007_FBF4)? & 0x20 != 0 {
            text(engine, 0x0002_860C, 0x0002_8614, 0x0002_8618, 0x9C, 72)?;
        }
        state = engine.read32(0x0002_8624, CURRENT)?;
    }
    if state != 2 {
        return Ok(result);
    }
    if engine.read32(0x0002_8638, PAUSE)? == 0 {
        let current = engine.read32(0x0002_8650, 0x0008_4A88)?;
        engine.write(0x0002_865C, 0x0008_4A88, 4, current.wrapping_add(1))?;
    }
    Ok(result)
}

/// Executes all outer gates and nested-call boundaries of `2FC7C..2FD80`.
pub fn execute_2fc7c(engine: &mut impl Engine) -> Result<bool, ActorError> {
    let entry_state = engine.read32(0x0002_FC80, CURRENT)?;
    if entry_state.wrapping_sub(2) < 2 {
        let selected = if engine.read32(0x0002_FC9C, 0x0007_DC64)? != 0 {
            true
        } else {
            engine.read8(0x0002_FCB0, UI_STATUS)? as i8 != 0
        };
        engine.call(Call::Call2FD98 {
            value: u32::from(selected),
        })?;
    }

    let state = engine.read32(0x0002_FCD0, CURRENT)?;
    if state == 2 {
        let pause = engine.read32(0x0002_FCE4, PAUSE)?;
        if pause == 3 {
            if engine.call(Call::Call30CCC)? != 0 {
                return Ok(true);
            }
            return engine.call(Call::Call2FBB0).map(|_| false);
        }
        if pause != state && engine.read8(0x0002_FD10, 0x0007_E158)? == 0 {
            engine.call(Call::Call2E050)?;
        }
        let pause = engine.read32(0x0002_FD2C, PAUSE)?;
        if pause == 0 {
            engine.write(0x0002_FD78, 0x0007_D574, 4, 0)?;
            engine.write(0x0002_FD7C, 0x0007_D570, 4, 0)?;
        } else if pause != 2 {
            if engine.read32(0x0002_FD48, 0x0007_DB34)? == 0 {
                engine.call(Call::Call30E04 { x: 160 })?;
            }
            engine.call(Call::Call295FC {
                red: 160,
                green: 160,
                blue: 96,
            })?;
        }
    }
    engine.call(Call::Call2FBB0).map(|_| false)
}

/// Executes286FC: synchronize held actions and sound pause state without changing7DBD0.
pub fn execute_286fc(engine: &mut impl Engine) -> Result<(), ActorError> {
    if engine.read32(0x28700, PAUSE)? != 0 {
        engine.call(Call::Call52488)?;
        let actions = engine.read32(0x2871C, 0x7DF94)?;
        engine.write(0x28724, 0x7DBC4, 4, actions)?;
    } else {
        let actions = engine.read32(0x28734, 0x7DBC4)?;
        for (pc, address, value) in [
            (0x2873C, 0x7DF8C, 0),
            (0x28744, 0x7DF98, 0),
            (0x2874C, 0x7DF88, 0),
            (0x28754, 0x7DF94, actions),
        ] {
            engine.write(pc, address, 4, value)?;
        }
        engine.call(Call::Call524D4)?;
    }
    Ok(())
}

/// Executes28770 including Start and Select entry/exit and source tail gates.
/// A physical-input release wait retains its actual source caller and resumes without
/// starting another simulation frame.
pub fn execute_28770(
    engine: &mut impl Engine,
    gate_result: u32,
) -> Result<Option<PauseWait>, ActorError> {
    let entry_state = engine.read32(0x0002_8774, CURRENT)?;
    if entry_state.wrapping_sub(2) < 2
        && engine.read8(0x0002_879C, UI_STATUS)? as i8 != 0
        && (engine.read32(0x0002_87B0, 0x0007_F190)? as i32) > 0
        && engine.read32(0x0002_87C4, 0x0007_DF98)? & 0x8000 != 0
        && engine.read32(0x0002_87DC, 0x0007_DF94)? & 0x8000 == 0
    {
        let value = engine.read16(0x0002_87F4, 0x0007_F178)?;
        if value == 0 {
            engine.write(0x0002_8818, 0x0007_F176, 2, 0x2000)?;
        } else {
            engine.write(0x0002_8808, 0x0007_F178, 2, 0)?;
        }
    }

    if engine.read32(0x0002_8820, CURRENT)? == 2 {
        if engine.read32(0x0002_8834, EDGES)? & 0x1001 != 0
            && engine.read8(0x0002_884C, 0x0007_F3B8)? == 0
            && engine.read8(0x0002_8860, 0x0007_E159)? == 0
            && execute_295c0(engine)? != 0
            && engine.read32(0x0002_8884, 0x0007_DB5C)? == 0
        {
            let pause = engine.read32(0x0002_8898, PAUSE)?;
            if pause != 2
                && pause != 1
                && engine.read32(0x0002_88B4, 0x0007_DC64)? == 0
                && engine.read8(0x0002_88C8, UI_STATUS)? as i8 == 0
            {
                if engine.read8(0x0002_88DC, 0x0007_E480)? != 0 {
                    if engine.call(Call::ReleaseInput(0x5000))? == 0 {
                        return Ok(Some(PauseWait {
                            gate_result,
                            select: true,
                        }));
                    }
                    engine.call(Call::CloseSelect)?;
                    engine.write(0x28904, 0x7E480, 1, 0)?;
                    engine.write(0x2890C, PAUSE, 4, 0)?;
                    engine.write(0x28914, 0x7F1C4, 1, 7)?;
                    execute_286fc(engine)?;
                } else if engine.read32(0x0002_8924, EDGES)? & 1 != 0 {
                    engine.call(Call::SettleInput)?;
                    for (pc, address, width, value) in [
                        (0x28948, 0x7DF94, 4, 0),
                        (0x28950, 0x7DF98, 4, 0),
                        (0x28958, 0x7DF8C, 4, 0),
                        (0x28960, 0x7DF88, 4, 0),
                        (0x28968, 0x7E480, 1, 2),
                        (0x28970, PAUSE, 4, 3),
                        (0x28978, 0x7F3B4, 1, 0),
                    ] {
                        engine.write(pc, address, width, value)?;
                    }
                    engine.call(Call::OptionsInit)?;
                    engine.call(Call::Call52488)?;
                    engine.call(Call::TickSound)?;
                    execute_286fc(engine)?;
                } else {
                    execute_286fc(engine)?;
                }
            }
        }

        return execute_start_tail(engine, gate_result);
    }
    gate_tail(engine, false)?;
    Ok(None)
}
fn execute_start_tail(
    engine: &mut impl Engine,
    gate_result: u32,
) -> Result<Option<PauseWait>, ActorError> {
    let mut direct_pause_tail = false;
    if engine.read32(0x0002_89A0, EDGES)? & 8 != 0
        && engine.read8(0x0002_89B8, 0x0007_F3B8)? == 0
        && engine.read8(0x0002_89CC, 0x0007_E159)? == 0
        && execute_295c0(engine)? != 0
    {
        // BNEZ at 289F8 targets 28B20 directly, past the second DB5C load at 28B10.
        direct_pause_tail = engine.read32(0x0002_89F0, 0x0007_DB5C)? != 0;
        if !direct_pause_tail
            && engine.read8(0x0002_8A04, UI_STATUS)? as i8 == 0
            && engine.read32(0x0002_8A18, PAUSE)? != 2
            && engine.read8(0x0002_8A2C, 0x0007_E480)? == 0
            && engine.read8(0x0002_8A3C, 0x0008_44C3)? != 3
            && engine.read32(0x0002_8A50, 0x0007_DC68)? == 0
        {
            for (pc, address, width, value) in [
                (0x28A6C, 0x7E484, 4, 9),
                (0x28A78, 0x7E492, 2, u32::MAX),
                (0x28A8C, 0x7E494, 4, 127),
            ] {
                engine.write(pc, address, width, value)?;
            }
            engine.call(Call::Feedback)?;
            if engine.read32(0x28AA8, PAUSE)? != 0 {
                if engine.call(Call::ReleaseInput(0x4000))? == 0 {
                    return Ok(Some(PauseWait {
                        gate_result,
                        select: false,
                    }));
                }
                finish_start_exit(engine, gate_result)?;
            } else {
                engine.write(0x28AF0, PAUSE, 4, 1)?;
                engine.call(Call::OptionsInit)?;
                engine.call(Call::PauseTipInit)?;
            }
            execute_286fc(engine)?;
        }
    }
    gate_tail(engine, direct_pause_tail)?;
    Ok(None)
}
fn gate_tail(engine: &mut impl Engine, direct_pause_tail: bool) -> Result<(), ActorError> {
    if (direct_pause_tail || engine.read32(0x0002_8B10, 0x0007_DB5C)? != 0)
        && engine.read32(0x0002_8B24, PAUSE)? == 1
    {
        engine.write(0x0002_8B38, PAUSE, 4, 0)?;
    }
    if engine.read32(0x0002_8B40, 0x0007_DC64)? != 0 && engine.read32(0x0002_8B54, PAUSE)? == 1 {
        engine.write(0x0002_8B68, PAUSE, 4, 0)?;
    }
    Ok(())
}

/// CPU-local continuation of28AB8 while28674 waits for CROSS to be released.
#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
pub struct PauseWait {
    /// Source s17 retained across the wait.
    pub gate_result: u32,
    /// Whether the suspended caller is288EC (Select exit) rather than28AB8.
    pub select: bool,
}
fn finish_start_exit(engine: &mut impl Engine, gate_result: u32) -> Result<(), ActorError> {
    if gate_result != 0 {
        engine.call(Call::StopDialogue)?;
        engine.write(0x28AD8, PAUSE, 4, 0)?;
        engine.write(0x28AE0, 0x7F1C4, 1, 7)?;
    }
    Ok(())
}
/// Completes the source stack after28674's release test has succeeded.
pub fn resume_start_exit(
    engine: &mut impl Engine,
    wait: PauseWait,
) -> Result<Option<PauseWait>, ActorError> {
    if engine.call(Call::ReleaseInput(if wait.select {
        0x5000
    } else {
        0x4000
    }))? == 0
    {
        return Ok(Some(wait));
    }
    if wait.select {
        engine.call(Call::CloseSelect)?;
        engine.write(0x28904, 0x7E480, 1, 0)?;
        engine.write(0x2890C, PAUSE, 4, 0)?;
        engine.write(0x28914, 0x7F1C4, 1, 7)?;
        execute_286fc(engine)?;
        execute_start_tail(engine, wait.gate_result)
    } else {
        finish_start_exit(engine, wait.gate_result)?;
        execute_286fc(engine)?;
        gate_tail(engine, false)?;
        Ok(None)
    }
}
