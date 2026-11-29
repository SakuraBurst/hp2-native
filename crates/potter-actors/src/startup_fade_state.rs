//! Generic fade selection and draw callbacks `275D0`, `299A8`, `299B4`, and `2B440..2B788`.
//!
//! The selector jump table is the verified constant table at `7ADD8`; no instruction stream or
//! general memory interpreter is involved. Drawing, sound, VSync, the secondary callback, and
//! unknown dynamic targets remain explicit calls on the actual owner.

use crate::ActorError;

/// GP value used by these source functions.
pub const GP: u32 = 0x0007_C918;
/// Fade-active word at `gp+0x830`.
pub const ACTIVE: u32 = GP.wrapping_add(0x830);
/// Fade position at `gp+0x834`.
pub const POSITION: u32 = GP.wrapping_add(0x834);
/// Fade step at `gp+0x838`.
pub const STEP: u32 = GP.wrapping_add(0x838);
/// Selected draw callback.
pub const CALLBACK: u32 = 0x0007_DB58;
/// Secondary-callback gate.
pub const SECONDARY_GATE: u32 = 0x0007_DB5C;
/// Pause mode checked by `2B4D4`.
pub const PAUSE: u32 = 0x0007_DBD0;
/// Additional word stored by selectors 11 through 14.
pub const SELECTOR_FLAGS: u32 = GP.wrapping_add(0x1720);

/// Exact little-endian words at `7ADD8`, indexed by the unsigned `2B534` selector.
pub const SELECTOR_JUMP_TABLE: [u32; 17] = [
    0x0002_B564,
    0x0002_B584,
    0x0002_B5A8,
    0x0002_B60C,
    0x0002_B630,
    0x0002_B77C,
    0x0002_B77C,
    0x0002_B650,
    0x0002_B674,
    0x0002_B698,
    0x0002_B6B4,
    0x0002_B6D8,
    0x0002_B704,
    0x0002_B718,
    0x0002_B744,
    0x0002_B5C8,
    0x0002_B5EC,
];

/// Completed source store, shared with the enclosing scene journal.
pub use crate::effect_nodes::Store;

/// Required external calls and dynamic callback dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `29768()` from `2B448`.
    Draw29768,
    /// `52520(a0, a1)` from `2B774`; the argument words retain their original bit patterns.
    Sound52520 {
        /// Source `a0`.
        a0: u32,
        /// Source `a1`, including sign-extended negative immediates.
        a1: u32,
    },
    /// `60EBC(0)` from `275E0` or `275F0`.
    VSync60EBC {
        /// Source call instruction PC.
        pc: u32,
    },
    /// `2B7E8()` from `2B51C`.
    Secondary2B7E8,
    /// Non-null dynamic target at `2B500` that is not internally supported here.
    Dynamic2B500 {
        /// Actual target word reloaded from `7DB58`.
        target: u32,
    },
}

impl Call {
    /// Guest PC of the source call instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Draw29768 => 0x0002_B448,
            Self::Sound52520 { .. } => 0x0002_B774,
            Self::VSync60EBC { pc } => pc,
            Self::Secondary2B7E8 => 0x0002_B51C,
            Self::Dynamic2B500 { .. } => 0x0002_B500,
        }
    }
}

/// Actual scalar owner and external native services.
pub trait Owner {
    /// Executes a little-endian word load at its source instruction PC.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2-, or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one typed call and returns its actual `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn store(
    owner: &mut impl Owner,
    observe: &mut dyn FnMut(Store),
    pc: u32,
    address: u32,
    value: u32,
) -> Result<(), ActorError> {
    owner.write(pc, address, 4, value)?;
    observe(Store {
        pc,
        address,
        width: 4,
        value,
    });
    Ok(())
}

/// Executes `299A8`, returning the live fade-active word.
pub fn execute_299a8(owner: &mut impl Owner) -> Result<u32, ActorError> {
    owner.read32(0x0002_99A8, ACTIVE)
}

/// Executes `299B4`: mark active, then clear the selected draw callback.
pub fn execute_299b4(
    owner: &mut impl Owner,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    store(owner, &mut observe, 0x0002_99B8, ACTIVE, 1)?;
    store(owner, &mut observe, 0x0002_99C0, CALLBACK, 0)
}

fn execute_advance(
    owner: &mut impl Owner,
    observe: &mut dyn FnMut(Store),
    draw: bool,
) -> Result<(), ActorError> {
    if draw {
        owner.call(Call::Draw29768)?;
    }
    let position_pc = if draw { 0x0002_B450 } else { 0x0002_B490 };
    let step_pc = if draw { 0x0002_B454 } else { 0x0002_B494 };
    let store_pc = if draw { 0x0002_B46C } else { 0x0002_B4B0 };
    let position = owner.read32(position_pc, POSITION)?;
    let step = owner.read32(step_pc, STEP)?;
    let next = position.wrapping_sub(step);
    let threshold = 0_u32.wrapping_sub(step.wrapping_shl(1));
    store(owner, observe, store_pc, POSITION, next)?;
    if (threshold as i32) < (next as i32) {
        return Ok(());
    }
    execute_299b4(owner, observe)
}

/// Executes the drawing fade callback `2B440`, including conditional `299B4` completion.
pub fn execute_2b440(
    owner: &mut impl Owner,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    execute_advance(owner, &mut observe, true)
}

/// Executes the non-drawing fade callback `2B490`, including conditional `299B4` completion.
pub fn execute_2b490(
    owner: &mut impl Owner,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    execute_advance(owner, &mut observe, false)
}

/// Source299DC: draw the current rectangle, then mark the fade complete without clearing callback.
pub fn execute_299dc(
    owner: &mut impl Owner,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    owner.call(Call::Draw29768)?;
    store(owner, &mut observe, 0x299F4, ACTIVE, 1)
}

/// Source29A00/29A68: advance a fade toward black, then freeze it at completed ACTIVE.
/// The unsigned wrapping additions feed the original signed threshold comparison.
pub fn execute_to_black(
    owner: &mut impl Owner,
    draw: bool,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    if draw {
        owner.call(Call::Draw29768)?;
    }
    if owner.read32(if draw { 0x29A10 } else { 0x29A68 }, ACTIVE)? == 0 {
        let position = owner.read32(if draw { 0x29A20 } else { 0x29A78 }, POSITION)?;
        let step = owner.read32(if draw { 0x29A24 } else { 0x29A7C }, STEP)?;
        store(
            owner,
            &mut observe,
            if draw { 0x29A30 } else { 0x29A88 },
            POSITION,
            position.wrapping_add(step),
        )?;
    }
    let step = owner.read32(if draw { 0x29A34 } else { 0x29A8C }, STEP)?;
    let position = owner.read32(if draw { 0x29A38 } else { 0x29A90 }, POSITION)?;
    if (step.wrapping_shl(1).wrapping_add(0x100) as i32) < position as i32 {
        store(owner, &mut observe, 0x299D0, ACTIVE, 1)?;
    }
    Ok(())
}

/// Executes `2B4D4`, preserving pause, dynamic-callback, and secondary-gate order.
pub fn execute_draw(
    owner: &mut impl Owner,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    if owner.read32(0x0002_B4DC, PAUSE)? == 2 {
        return Ok(());
    }
    let target = owner.read32(0x0002_B4F0, CALLBACK)?;
    match target {
        0 => {}
        0x0002_99DC => execute_299dc(owner, &mut observe)?,
        0x0002_9A00 => execute_to_black(owner, true, &mut observe)?,
        0x0002_9A68 => execute_to_black(owner, false, &mut observe)?,
        0x0002_B440 => execute_2b440(owner, &mut observe)?,
        0x0002_B490 => execute_2b490(owner, &mut observe)?,
        _ => {
            owner.call(Call::Dynamic2B500 { target })?;
        }
    }
    if owner.read32(0x0002_B50C, SECONDARY_GATE)? != 0 {
        owner.call(Call::Secondary2B7E8)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn sound(
    owner: &mut impl Owner,
    observe: &mut dyn FnMut(Store),
    callback_pc: u32,
    callback: u32,
    position_pc: u32,
    position: u32,
    step: u32,
    a0: u32,
    a1: u32,
) -> Result<(), ActorError> {
    store(owner, observe, callback_pc, CALLBACK, callback)?;
    store(owner, observe, position_pc, POSITION, position)?;
    store(owner, observe, 0x0002_B770, STEP, step)?;
    owner.call(Call::Sound52520 { a0, a1 })?;
    Ok(())
}

/// Executes all 17 unsigned selector branches of `2B534` through `2B788`.
///
/// Selectors outside `0..17` take the original no-callback exit and still clear `ACTIVE`.
/// Every store observation follows successful owner completion. An error retains the completed
/// call/store prefix and prevents every subsequent source effect.
pub fn execute_select(
    owner: &mut impl Owner,
    selector: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let target = if selector < 17 {
        SELECTOR_JUMP_TABLE.get(selector as usize).copied()
    } else {
        None
    };
    match target {
        None | Some(0x0002_B77C) => {}
        Some(0x0002_B564) => {
            store(owner, &mut observe, 0x0002_B570, CALLBACK, 0x0002_99DC)?;
            store(owner, &mut observe, 0x0002_B578, POSITION, 0xFF)?;
        }
        Some(0x0002_B584) => sound(
            owner,
            &mut observe,
            0x0002_B598,
            0x0002_9A00,
            0x0002_B59C,
            0,
            0x20,
            0x6000,
            0xFFFF_FE00,
        )?,
        Some(0x0002_B5A8) => sound(
            owner,
            &mut observe,
            0x0002_B5BC,
            0x0002_B440,
            0x0002_B768,
            0x12F,
            0x20,
            0x7000,
            0x200,
        )?,
        Some(0x0002_B60C) => sound(
            owner,
            &mut observe,
            0x0002_B620,
            0x0002_9A00,
            0x0002_B624,
            0,
            0x20,
            0x6000,
            0xFFFF_FE00,
        )?,
        Some(0x0002_B630) => sound(
            owner,
            &mut observe,
            0x0002_B644,
            0x0002_B440,
            0x0002_B768,
            0x12F,
            0x20,
            0x7000,
            0x200,
        )?,
        Some(0x0002_B650) => sound(
            owner,
            &mut observe,
            0x0002_B664,
            0x0002_9A00,
            0x0002_B668,
            0,
            3,
            0x6000,
            0xFFFF_FFD0,
        )?,
        Some(0x0002_B674) => sound(
            owner,
            &mut observe,
            0x0002_B688,
            0x0002_9AC0,
            0x0002_B68C,
            0,
            0x20,
            0x6000,
            0xFFFF_FE00,
        )?,
        Some(0x0002_B698) => sound(
            owner,
            &mut observe,
            0x0002_B6A8,
            0x0002_A298,
            0x0002_B768,
            0x14F,
            0x20,
            0x7000,
            0x200,
        )?,
        Some(0x0002_B6B4) => sound(
            owner,
            &mut observe,
            0x0002_B6C8,
            0x0002_9EAC,
            0x0002_B6CC,
            0,
            0x20,
            0x6000,
            0xFFFF_FE00,
        )?,
        Some(0x0002_B6D8) => {
            store(owner, &mut observe, 0x0002_B6EC, CALLBACK, 0x0002_B2D0)?;
            store(owner, &mut observe, 0x0002_B6F4, SELECTOR_FLAGS, 0xB)?;
            store(owner, &mut observe, 0x0002_B6F8, POSITION, 0)?;
            store(owner, &mut observe, 0x0002_B770, STEP, 0x20)?;
            owner.call(Call::Sound52520 {
                a0: 0x6000,
                a1: 0xFFFF_FE00,
            })?;
        }
        Some(0x0002_B704) => {
            store(owner, &mut observe, 0x0002_B758, CALLBACK, 0x0002_B338)?;
            store(owner, &mut observe, 0x0002_B760, SELECTOR_FLAGS, 0xB)?;
            store(owner, &mut observe, 0x0002_B768, POSITION, 0x14F)?;
            store(owner, &mut observe, 0x0002_B770, STEP, 0x20)?;
            owner.call(Call::Sound52520 {
                a0: 0x7000,
                a1: 0x200,
            })?;
        }
        Some(0x0002_B718) => {
            store(owner, &mut observe, 0x0002_B72C, CALLBACK, 0x0002_B388)?;
            store(owner, &mut observe, 0x0002_B734, SELECTOR_FLAGS, 0xB)?;
            store(owner, &mut observe, 0x0002_B738, POSITION, 0)?;
            store(owner, &mut observe, 0x0002_B770, STEP, 0x20)?;
            owner.call(Call::Sound52520 {
                a0: 0x6000,
                a1: 0xFFFF_FE00,
            })?;
        }
        Some(0x0002_B744) => {
            store(owner, &mut observe, 0x0002_B758, CALLBACK, 0x0002_B3F0)?;
            store(owner, &mut observe, 0x0002_B760, SELECTOR_FLAGS, 0xB)?;
            store(owner, &mut observe, 0x0002_B768, POSITION, 0x14F)?;
            store(owner, &mut observe, 0x0002_B770, STEP, 0x20)?;
            owner.call(Call::Sound52520 {
                a0: 0x7000,
                a1: 0x200,
            })?;
        }
        Some(0x0002_B5C8) => sound(
            owner,
            &mut observe,
            0x0002_B5DC,
            0x0002_9A68,
            0x0002_B5E0,
            0,
            0x20,
            0x6000,
            0xFFFF_FE00,
        )?,
        Some(0x0002_B5EC) => sound(
            owner,
            &mut observe,
            0x0002_B600,
            0x0002_B490,
            0x0002_B768,
            0x12F,
            0x20,
            0x7000,
            0x200,
        )?,
        Some(other) => {
            return Err(ActorError::Unsupported {
                what: format!("startup fade state selector target {other:#010x}"),
                site: None,
            });
        }
    }
    store(owner, &mut observe, 0x0002_B780, ACTIVE, 0)
}

/// Executes loader `275D0(selector)`: VSync, selection, then a second VSync.
pub fn execute_275d0(
    owner: &mut impl Owner,
    selector: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    owner.call(Call::VSync60EBC { pc: 0x0002_75E0 })?;
    execute_select(owner, selector, &mut observe)?;
    owner.call(Call::VSync60EBC { pc: 0x0002_75F0 })?;
    Ok(())
}
