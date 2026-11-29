//! Native SDK programmed transfer `6E3B4`, with required device time and acknowledgement.
use crate::sound_sdk_control::Device;
use crate::sound_sdk_transfer::{Error as SdkError, SdkTransfer};

/// Device that accounts for each executed original `6EAC4` busy loop.
pub trait BusyDevice: Device {
    /// Executes the delay's causal device progression; `pc` is the caller's JAL instruction.
    /// The original loop has 972 instructions. A lower bound is not an exact clock duration.
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), Self::Error>;
}
/// First failed PIO access after the completed register-write prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// The actual SDK cursor cannot be read.
    Sdk(SdkError),
    /// Required device, delay, or diagnostic failed.
    Device(E),
    /// The next source halfword at `6E418` is unavailable or unaligned.
    Source {
        /// Original source pointer, including its wrapping advancement.
        address: u32,
    },
}
/// Runs `6E3B4` using the actual CPU payload. An odd byte count still reads its final halfword.
/// It does not update the SDK cursor and does not turn a timeout diagnostic into a typed failure:
/// the original continues after the required diagnostic returns.
pub fn write<D: BusyDevice>(
    sdk: &SdkTransfer,
    device: &mut D,
    source_address: u32,
    source: &[u8],
    mut bytes: u32,
) -> Result<(), Error<D::Error>> {
    let address = sdk.half(0).map_err(Error::Sdk)?;
    let saved_status = device
        .read_half_masked(0x6E3E0, 0x1AE, 0x7FF)
        .map_err(Error::Device)?;
    device
        .write_half(0x6E3E8, 0x1A6, address)
        .map_err(Error::Device)?;
    device.busy_6eac4(0x6E3EC).map_err(Error::Device)?;
    let mut consumed = 0usize;
    let mut pointer = source_address;
    while bytes != 0 {
        let chunk = bytes.min(0x40);
        let mut in_chunk = 0u32;
        while in_chunk < chunk {
            let value = if pointer.is_multiple_of(2) {
                source
                    .get(consumed..consumed.saturating_add(2))
                    .and_then(|data| data.try_into().ok())
                    .map(u16::from_le_bytes)
            } else {
                None
            }
            .ok_or(Error::Source { address: pointer })?;
            consumed = consumed.saturating_add(2);
            pointer = pointer.wrapping_add(2);
            in_chunk = in_chunk.wrapping_add(2);
            device
                .write_half(0x6E424, 0x1A8, value)
                .map_err(Error::Device)?;
        }
        let control = device.read_half(0x6E440, 0x1AA).map_err(Error::Device)?;
        device
            .write_half(0x6E454, 0x1AA, (control & !0x30) | 0x10)
            .map_err(Error::Device)?;
        device.busy_6eac4(0x6E450).map_err(Error::Device)?;
        poll(
            device,
            Poll {
                first: 0x6E464,
                later: 0x6E4B0,
                mask: 0x400,
                wanted: 0,
                diagnostic: 0x6E494,
                argument: 0x7C8E8,
            },
        )?;
        bytes = bytes.wrapping_sub(chunk);
        device.busy_6eac4(0x6E4C4).map_err(Error::Device)?;
        device.busy_6eac4(0x6E4CC).map_err(Error::Device)?;
    }
    let control = device.read_half(0x6E4E8, 0x1AA).map_err(Error::Device)?;
    device
        .write_half(0x6E4F4, 0x1AA, control & !0x30)
        .map_err(Error::Device)?;
    poll(
        device,
        Poll {
            first: 0x6E4F8,
            later: 0x6E544,
            mask: 0x7FF,
            wanted: saved_status,
            diagnostic: 0x6E528,
            argument: 0x7C8FC,
        },
    )
}
struct Poll {
    first: u32,
    later: u32,
    mask: u16,
    wanted: u16,
    diagnostic: u32,
    argument: u32,
}
fn poll<D: Device>(device: &mut D, spec: Poll) -> Result<(), Error<D::Error>> {
    let mut value = device
        .read_half_masked(spec.first, 0x1AE, spec.mask)
        .map_err(Error::Device)?;
    let mut count = 1u32;
    while value != spec.wanted {
        if count >= 0xF01 {
            device
                .diagnostic(spec.diagnostic, 0x7C8C8, spec.argument)
                .map_err(Error::Device)?;
            return Ok(());
        }
        value = device
            .read_half_masked(spec.later, 0x1AE, spec.mask)
            .map_err(Error::Device)?;
        count = count.wrapping_add(1);
    }
    Ok(())
}
