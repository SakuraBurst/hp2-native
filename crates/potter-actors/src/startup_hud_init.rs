//! Initial HUD setup helpers `2C714..2C7C4` and `2C7C8..2C914`.
//!
//! Scalar storage and the four leading native services belong to one [`GenericOwner`]. The full
//! numeric HUD at `2E050` and the callees `2BBE4`, `2BC08`, `2BC34` and `2BC5C` remain separate
//! dependencies; this module neither fabricates their results nor emits placeholder glyphs.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const HEALTH: u32 = 0x0008_4A7C;
const FIRST_GATE: u32 = 0x0007_E378;
const SECOND_GATE: u32 = 0x0007_F794;
const DISPLAY_FLAGS: u32 = 0x0008_4722;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// Leading native operations of `2C7C8`, with their source call sites.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Native `2BBE4`, called at `2C7D0`.
    Call2BBE4,
    /// Native `2BC08`, called at `2C7D8`.
    Call2BC08,
    /// Native `2BC34`, called at `2C7E0`.
    Call2BC34,
    /// Native `2BC5C`, called at `2C7E8`.
    Call2BC5C,
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call2BBE4 => 0x0002_C7D0,
            Self::Call2BC08 => 0x0002_C7D8,
            Self::Call2BC34 => 0x0002_C7E0,
            Self::Call2BC5C => 0x0002_C7E8,
        }
    }
}

/// Actual owner of scalar guest storage and explicit native HUD-setup calls.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;

    /// Executes one leading native boundary on this same owner.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

/// Executes the complete `2C714..2C79C` helper with source argument `a0`.
///
/// A zero argument skips both gate reads and performs the two initial stores. For a nonzero
/// argument, either nonzero gate suppresses those stores. Every loop iteration performs the
/// halfword store and both byte stores, including the byte store in the final branch delay slot.
pub fn execute_2c714(owner: &mut impl GenericOwner, argument: u32) -> Result<(), ActorError> {
    let initialize = if argument == 0 {
        true
    } else {
        owner.read32(0x0002_C720, FIRST_GATE)? == 0 && owner.read32(0x0002_C734, SECOND_GATE)? == 0
    };
    if initialize {
        owner.write(0x0002_C748, gp(0x0B42), 2, 0)?;
        owner.write(0x0002_C74C, gp(0x0B44), 1, 0x10)?;
    }
    for index in 0..11u32 {
        owner.write(
            0x0002_C774,
            0x0007_D480u32.wrapping_add(index.wrapping_mul(2)),
            2,
            0x50,
        )?;
        owner.write(0x0002_C788, 0x0007_D4B0u32.wrapping_add(index), 1, 0x10)?;
        owner.write(0x0002_C794, 0x0007_D4BCu32.wrapping_add(index), 1, 0)?;
    }
    Ok(())
}

/// Executes `2C7A0..2C7C4`, preserving the initial and conditional word stores.
pub fn execute_2c7a0(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let flags = owner.read8(0x0002_C7A4, DISPLAY_FLAGS)?;
    owner.write(0x0002_C7AC, gp(0x0B50), 4, 0x40)?;
    if flags & 0x80 != 0 {
        owner.write(0x0002_C7BC, gp(0x0B50), 4, 0)?;
    }
    Ok(())
}

fn health_output(health: i32) -> u32 {
    let health = health.clamp(0, 0x8000);
    let product = 0x8000i32.wrapping_sub(health).wrapping_mul(52);
    let adjusted = if product < 0 {
        product.wrapping_add(0x7FFF)
    } else {
        product
    };
    (adjusted >> 15).wrapping_add(1) as u32
}

/// Executes the complete HUD initializer `2C7C8..2C914` in source order.
///
/// Health is loaded as a signed word, clamped to `0..=0x8000`, and converted with wrapping
/// multiplication by 52 and the original signed division-by-32768 sequence. The store to `7E45C`
/// is an ordinary typed-owner operation, not a mirror. Internal helpers `2C714(0)` and `2C7A0`
/// execute here rather than becoming opaque calls. Errors retain the completed source prefix.
pub fn execute_2c7c8(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    owner.call(Call::Call2BBE4)?;
    owner.call(Call::Call2BC08)?;
    owner.call(Call::Call2BC34)?;
    owner.call(Call::Call2BC5C)?;

    let health = owner.read32(0x0002_C7F8, HEALTH)? as i32;
    owner.write(0x0002_C848, gp(0x0B40), 1, health_output(health))?;
    owner.write(0x0002_C854, 0x0007_E45C, 4, 0x1000)?;
    owner.write(0x0002_C860, 0x0007_F794, 4, 0)?;
    owner.write(0x0002_C868, 0x0007_E548, 4, 0)?;
    owner.write(0x0002_C870, 0x0007_E378, 4, 0)?;
    owner.write(0x0002_C878, 0x0007_F710, 4, 0)?;
    owner.write(0x0002_C87C, gp(0x0B64), 1, 0)?;
    owner.write(0x0002_C880, gp(0x0B65), 1, 0)?;
    owner.write(0x0002_C884, gp(0x0B66), 1, 0)?;
    owner.write(0x0002_C88C, 0x0007_DC6C, 4, 0x1100)?;

    execute_2c714(owner, 0)?;

    let value = owner.read32(0x0002_C898, 0x0008_4850)?;
    owner.write(0x0002_C8A0, gp(0x0B67), 1, 1)?;
    owner.write(0x0002_C8A8, gp(0x0958), 4, 0)?;
    owner.write(0x0002_C8AC, gp(0x095C), 4, 0)?;
    owner.write(0x0002_C8B0, gp(0x0960), 4, 0)?;
    owner.write(0x0002_C8B4, gp(0x0964), 4, 0)?;
    owner.write(0x0002_C8B8, gp(0x0968), 4, 0)?;
    owner.write(0x0002_C8BC, gp(0x0B5C), 2, 0)?;
    owner.write(0x0002_C8C0, gp(0x0B5E), 2, 0)?;
    owner.write(0x0002_C8C4, gp(0x0B60), 2, 0)?;
    owner.write(0x0002_C8C8, gp(0x0B62), 2, 0)?;
    owner.write(0x0002_C8CC, gp(0x0B54), 4, 0x40)?;
    owner.write(0x0002_C8D0, gp(0x0B58), 4, 0x40)?;
    owner.write(0x0002_C8D8, 0x0007_E458, 4, value)?;

    let signed = i32::from(owner.read8(0x0002_C8DC, 0x0008_4500)? as i8);
    let value = owner.read32(0x0002_C8E0, 0x0008_4860)?;
    owner.write(0x0002_C8E8, gp(0x0B4C), 4, signed.wrapping_shl(12) as u32)?;
    owner.write(0x0002_C8EC, gp(0x0B48), 4, value)?;

    execute_2c7a0(owner)?;
    owner.write(0x0002_C904, 0x0007_F714, 4, 0)?;
    owner.write(0x0002_C90C, 0x0007_E538, 4, 0)?;
    Ok(())
}
