//! Generic caller `10720..10764` from the actual `US.GAM` image.
//!
//! Stack adjustment and return-address preservation are internal to the source caller. Nested
//! functions and the two final word stores remain explicit owner operations; a failed operation
//! stops execution and preserves only the successfully completed prefix.

use crate::ActorError;

/// Typed nested calls made by `10720`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `141B8()` at source PC `10728`.
    Clear141B8,
    /// `13208(a0)` at source PC `10730`; this caller supplies zero.
    Input13208 {
        /// Source argument register `a0`.
        a0: u32,
    },
    /// `2B4D4()` at source PC `10738`.
    Fade2B4D4,
    /// `52658()` at source PC `10740`.
    Sound52658,
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Clear141B8 => 0x0001_0728,
            Self::Input13208 { .. } => 0x0001_0730,
            Self::Fade2B4D4 => 0x0001_0738,
            Self::Sound52658 => 0x0001_0740,
        }
    }
}

/// External calls and completed scalar stores required by the generic caller.
pub trait Owner {
    /// Executes one required nested call. Its return register is not consumed by this caller.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;

    /// Completes a little-endian store at its source instruction PC.
    /// `width` is in bytes and `value` is the source register value.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

/// Executes the externally visible operations of `10720..10764` in exact source order.
///
/// This is only the generic caller component, not an ordinary-frame completion routine.
pub fn execute_10720(owner: &mut impl Owner) -> Result<(), ActorError> {
    owner.call(Call::Clear141B8)?;
    owner.call(Call::Input13208 { a0: 0 })?;
    owner.call(Call::Fade2B4D4)?;
    owner.call(Call::Sound52658)?;
    owner.write(0x0001_0754, 0x0007_CDE0, 4, 1)?;
    owner.write(0x0001_075C, 0x0007_E114, 4, 0)
}
