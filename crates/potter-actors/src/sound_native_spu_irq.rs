//! Stateless native SPU IRQ9 callback `4D840` over the actual context and SDK owners.
//!
//! The integrating machine invokes this body only when physical IRQ9 delivery selects the installed
//! callback. This module owns no context copy, clock, interrupt state or raster phase.

use std::fmt;

use crate::sound_command_storage::Store;
use crate::sound_sdk_control::{self, Device};
use crate::sound_sdk_transfer::SdkTransfer;

/// Original global containing the actual sound context pointer.
pub const GLOBAL_CONTEXT: u32 = 0x0007_D914;

/// Short-borrow raw access to the one actual global/context owner.
pub trait WholeOwner {
    /// Owner access failure.
    type Error;

    /// Reads source-valid bits at the exact guest address and width.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Completes a source store and returns its record only after mutation.
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
}

/// First failure; all earlier completed context and SDK/device effects remain in place.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<O, D> {
    /// Raw global/context access failed at this exact source instruction.
    Access {
        /// Original load/store instruction.
        pc: u32,
        /// Wrapping diagnostic guest address.
        address: u32,
        /// Source access width in bytes.
        width: u8,
        /// Owner failure.
        source: O,
    },
    /// Required `668AC` failed after the completed context-store prefix.
    Address {
        /// Original `jal` instruction.
        pc: u32,
        /// Address computed by the `4D87C` delay slot.
        address: u32,
        /// SDK or device failure.
        source: sound_sdk_control::Error<D>,
    },
    /// Required `65FCC(3)` failed before the counter read/increment.
    Enable {
        /// Original `jal` instruction.
        pc: u32,
        /// Original delay-slot argument, always three.
        argument: u32,
        /// SDK or device failure.
        source: sound_sdk_control::Error<D>,
    },
}

impl<O: fmt::Display, D: fmt::Debug> fmt::Display for Error<O, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native SPU IRQ access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Address {
                pc,
                address,
                source,
            } => write!(
                f,
                "native SPU IRQ 668AC({address:#010X}) at {pc:05X}: {source:?}"
            ),
            Self::Enable {
                pc,
                argument,
                source,
            } => write!(
                f,
                "native SPU IRQ 65FCC({argument}) at {pc:05X}: {source:?}"
            ),
        }
    }
}

impl<O, D> std::error::Error for Error<O, D>
where
    O: std::error::Error + 'static,
    D: std::error::Error + 'static,
{
}

/// Executes `4D840..4D8A8` and returns its actual zero result after the complete success path.
///
/// Both SDK return registers are deliberately ignored. Context fields are reread at their original
/// load instructions, so SDK/device callbacks observe and may mutate the same live owner.
pub fn callback_4d840<O: WholeOwner, D: Device>(
    owner: &mut O,
    sdk: &SdkTransfer,
    device: &mut D,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error, D::Error>> {
    let context = read(owner, 0x4D848, GLOBAL_CONTEXT)?;
    let accumulator = read(owner, 0x4D850, context.wrapping_add(0x44))?;
    let period = read(owner, 0x4D854, context.wrapping_add(0x4C))?;
    let next = accumulator.wrapping_add(0x200);
    store(owner, 0x4D85C, context.wrapping_add(0x44), next, observe)?;
    if next >= period {
        store(owner, 0x4D86C, context.wrapping_add(0x44), 0, observe)?;
    }
    let base = read(owner, 0x4D870, context.wrapping_add(0x50))?;
    let offset = read(owner, 0x4D874, context.wrapping_add(0x44))?;
    let address = base.wrapping_add(offset);
    sound_sdk_control::set_irq_address(sdk, device, address).map_err(|source| Error::Address {
        pc: 0x4D878,
        address,
        source,
    })?;
    sound_sdk_control::set_irq_enabled(device, 3).map_err(|source| Error::Enable {
        pc: 0x4D880,
        argument: 3,
        source,
    })?;
    let count = read(owner, 0x4D888, context.wrapping_add(0x48))?;
    store(
        owner,
        0x4D894,
        context.wrapping_add(0x48),
        count.wrapping_add(1),
        observe,
    )?;
    Ok(0)
}

fn read<O: WholeOwner, D>(owner: &mut O, pc: u32, address: u32) -> Result<u32, Error<O::Error, D>> {
    owner
        .read_bits(pc, address, 4)
        .map_err(|source| Error::Access {
            pc,
            address,
            width: 4,
            source,
        })
}

fn store<O: WholeOwner, D>(
    owner: &mut O,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error, D>> {
    let store = owner
        .store_bits(pc, address, 4, value)
        .map_err(|source| Error::Access {
            pc,
            address,
            width: 4,
            source,
        })?;
    observe(store);
    Ok(())
}
