//! Loader tail `27FA8..280A8` from `US.GAM` (`usgam.o` load bias `F800`).
//!
//! Execution starts after the real `17644` has returned. Its actual `v0` is supplied as
//! `loader_result`; this module does not implement that loader or any nested callee. Scalar
//! storage and nested calls belong to one [`GenericOwner`] and retain their source PCs.

use crate::ActorError;

const RESOURCE: u32 = 0x0007_E51C;
const SECOND_ARGUMENT: u32 = 0x0007_F1D0;
const MODE: u32 = 0x0007_DBB8;
const FADE_BYTE: u32 = 0x0007_F3C0;

/// Typed nested operations used by the loader tail.
///
/// Argument fields contain only values consumed by the callee. In particular, `24C1C` reloads
/// caller `a0` but overwrites it with `0xA0` in the delay slot of its first nested call.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Reader `1081C`; its nested `107AC` returns allocator cursor `[7DD14 + 8]` in `v0`.
    Call1081C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Resource constructor `3BFA0`, consuming caller `a0`.
    Call3BFA0 {
        /// Source `jal` PC.
        pc: u32,
        /// Actual resource pointer loaded at `27FC4`.
        resource: u32,
    },
    /// Resource setup `1BECC`, consuming caller `a0..a1`.
    Call1BECC {
        /// Source `jal` PC.
        pc: u32,
        /// Fresh resource pointer and the word at `7F1D0`.
        args: [u32; 2],
    },
    /// Setup `24C1C`; its first delay slot replaces `a0`, so no caller argument is consumed.
    Call24C1C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Argument-less reset `38ACC`.
    Call38ACC {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Argument-less reset `12D54`.
    Call12D54 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Argument-less HUD initialization `2C7C8`.
    Call2C7C8 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Argument-less light-state initialization `1EC34`.
    Call1EC34 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Fade selection `275D0`, consuming caller `a0`.
    Call275D0 {
        /// Source `jal` PC.
        pc: u32,
        /// Two for a zero fade byte, otherwise sixteen.
        fade_steps: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call1081C { pc }
            | Self::Call3BFA0 { pc, .. }
            | Self::Call1BECC { pc, .. }
            | Self::Call24C1C { pc }
            | Self::Call38ACC { pc }
            | Self::Call12D54 { pc }
            | Self::Call2C7C8 { pc }
            | Self::Call1EC34 { pc }
            | Self::Call275D0 { pc, .. } => pc,
        }
    }
}

/// Actual owner of guest scalar storage and explicit nested loader services.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one nested call and returns its source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

/// Executes only `27FA8..280A8`, after `17644` returned `loader_result` in `v0`.
///
/// The resource path reloads `7E51C` independently before `1BECC` and `24C1C`; call-side alias
/// mutations therefore remain visible. Every discarded callee result is unused. A failed read,
/// write or call returns immediately with only the completed source prefix applied.
pub fn execute(owner: &mut impl GenericOwner, loader_result: u32) -> Result<(), ActorError> {
    owner.write(0x0002_7FAC, RESOURCE, 4, loader_result)?;
    owner.write(0x0002_7FB4, 0x0007_E160, 4, 0)?;
    let cursor = owner.call(Call::Call1081C { pc: 0x0002_7FB8 })?;
    let resource = owner.read32(0x0002_7FC4, RESOURCE)?;
    owner.write(0x0002_7FCC, 0x0007_DBCC, 4, cursor)?;
    owner.write(0x0002_7FD4, 0x0008_0224, 1, 0)?;
    if resource != 0 {
        owner.call(Call::Call3BFA0 {
            pc: 0x0002_7FE0,
            resource,
        })?;
        let resource = owner.read32(0x0002_7FEC, RESOURCE)?;
        let second = owner.read32(0x0002_7FF4, SECOND_ARGUMENT)?;
        owner.call(Call::Call1BECC {
            pc: 0x0002_7FF8,
            args: [resource, second],
        })?;
        owner.read32(0x0002_8004, RESOURCE)?;
        owner.call(Call::Call24C1C { pc: 0x0002_8008 })?;
        owner.call(Call::Call38ACC { pc: 0x0002_8010 })?;
    }
    owner.write(0x0002_801C, 0x0007_DC68, 4, 0)?;
    owner.write(0x0002_8024, 0x0007_DC64, 4, 0)?;
    owner.call(Call::Call12D54 { pc: 0x0002_8028 })?;
    owner.call(Call::Call2C7C8 { pc: 0x0002_8030 })?;
    owner.call(Call::Call1EC34 { pc: 0x0002_8038 })?;
    let mode = owner.read32(0x0002_8044, MODE)?;
    if matches!(mode, 2 | 3) {
        let fade = owner.read8(0x0002_8060, FADE_BYTE)?;
        owner.call(Call::Call275D0 {
            pc: 0x0002_8074,
            fade_steps: if fade == 0 { 2 } else { 16 },
        })?;
    }
    owner.write(0x0002_8080, 0x0007_DFF8, 4, 0)?;
    owner.write(0x0002_8088, FADE_BYTE, 1, 0)?;
    owner.write(0x0002_8090, 0x0008_03FC, 1, 0)?;
    owner.write(0x0002_8098, 0x0007_F778, 2, 0)?;
    Ok(())
}
