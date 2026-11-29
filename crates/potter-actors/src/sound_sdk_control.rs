//! Native SDK IRQ address/callback/control operations `668AC`, `6610C` and `65FCC`.
//!
//! Register reads, writes and kernel callback installation remain required services. Readback
//! polling follows the original finite limits and does not invent hardware acknowledgement.
use crate::sound_sdk_transfer::{Error as SdkError, SdkTransfer, Store};

/// Required SPU register and diagnostic accesses.
pub trait Device {
    /// Device-specific failure.
    type Error;
    /// Reads the actual halfword register at this offset from the SPU base.
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Reads only bits consumed by the immediately following source mask. Other bits need not
    /// have a known phase when an implementation retains partial hardware validity.
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Self::Error> {
        self.read_half(pc, offset).map(|value| value & mask)
    }
    /// Completes the actual halfword register store.
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error>;
    /// Executes the reached `60D9C` timeout diagnostic with its original resource pointers.
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Self::Error>;
}
/// Required kernel callback installation through `6F22C -> 5DD5C(9, callback)`.
pub trait IrqInstaller {
    /// Installation-specific failure.
    type Error;
    /// Executes the nested installation after the caller's SDK global store.
    fn install(
        &mut self,
        callback: u32,
        sdk: &mut SdkTransfer,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}
/// Failure with all preceding SDK/device stores retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Actual SDK global access or rounding failed.
    Sdk(SdkError),
    /// Required register/diagnostic/installation operation failed.
    Service(E),
}
/// Executes `668AC`, including the unsigned range gate and `6E978(0xD2, address)`.
pub fn set_irq_address<D: Device>(
    sdk: &SdkTransfer,
    device: &mut D,
    address: u32,
) -> Result<u32, Error<D::Error>> {
    if address > 0x7FFF8 {
        return Ok(0);
    }
    let rounded = sdk.rounded_address(address).map_err(Error::Sdk)?;
    let shift = sdk.word(0x10).map_err(Error::Sdk)? & 31;
    device
        .write_half(0x6EA10, 0x1A4, rounded.wrapping_shr(shift) as u16)
        .map_err(Error::Service)?;
    Ok(rounded)
}
/// Executes `6610C`; the source delay-slot callback store precedes the required installation.
pub fn set_irq_callback<I: IrqInstaller>(
    sdk: &mut SdkTransfer,
    installer: &mut I,
    callback: u32,
    mut observe: impl FnMut(Store),
) -> Result<u32, Error<I::Error>> {
    let old = sdk.word(0x24).map_err(Error::Sdk)?;
    if old != callback {
        sdk.store(0x66130, 0x24, 4, callback, &mut observe)
            .map_err(Error::Sdk)?;
        installer
            .install(callback, sdk, &mut observe)
            .map_err(Error::Service)?;
    }
    Ok(old)
}
/// Executes `65FCC`. Zero disables IRQ, one enables it, and three clears then sets bit `0x40`.
/// Other argument words are returned untouched, without register access.
pub fn set_irq_enabled<D: Device>(device: &mut D, argument: u32) -> Result<u32, Error<D::Error>> {
    if argument == 0 || argument == 3 {
        let control = device.read_half(0x65FF0, 0x1AA).map_err(Error::Service)?;
        device
            .write_half(0x65FFC, 0x1AA, control & !0x40)
            .map_err(Error::Service)?;
        let mut value = device.read_half(0x66000, 0x1AA).map_err(Error::Service)?;
        if value & 0x40 != 0 {
            // 66014 starts at one; the 66054 delay slot increments after each later read.
            let mut count = 1u32;
            while value & 0x40 != 0 {
                if count >= 0xF01 {
                    device
                        .diagnostic(0x660C0, 0x7C2D8, 0x7C2E8)
                        .map_err(Error::Service)?;
                    return Ok(u32::MAX);
                }
                value = device.read_half(0x66044, 0x1AA).map_err(Error::Service)?;
                count = count.wrapping_add(1);
            }
        }
    }
    if argument == 1 || argument == 3 {
        let control = device.read_half(0x6607C, 0x1AA).map_err(Error::Service)?;
        device
            .write_half(0x66088, 0x1AA, control | 0x40)
            .map_err(Error::Service)?;
        let mut value = device.read_half(0x6608C, 0x1AA).map_err(Error::Service)?;
        if value & 0x40 == 0 {
            let mut count = 1u32;
            while value & 0x40 == 0 {
                if count >= 0xF01 {
                    device
                        .diagnostic(0x660C0, 0x7C2D8, 0x7C2F8)
                        .map_err(Error::Service)?;
                    return Ok(u32::MAX);
                }
                value = device.read_half(0x660DC, 0x1AA).map_err(Error::Service)?;
                count = count.wrapping_add(1);
            }
        }
    }
    Ok(argument)
}
