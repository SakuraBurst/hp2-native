//! Native source execution of CD interrupt decoding and callback dispatch.
use super::{Event, SdkCd};
use crate::sound_command_storage::CommandStorageError;

/// Required byte-wide device operations; implementations own their actual FIFO and IRQ state.
pub trait Device {
    /// Device failure retaining all completed SDK and physical effects.
    type Error;
    /// Reads one actual device byte. SDK polling does not supply a ready response.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, Self::Error>;
    /// Completes one byte write, including IRQ acknowledgements and bank selection.
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Self::Error>;
}
/// Device and real game callbacks used by the source CD interrupt handler.
pub trait InterruptServices: Device {
    /// Invokes the selected callback with the same mutable SDK and response storage.
    fn callback(
        &mut self,
        sdk: &mut SdkCd,
        pc: u32,
        target: u32,
        status: u32,
        response: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}
/// First incomplete source operation; no automatic retry or post-error bank restore is performed.
#[derive(Debug, PartialEq, Eq)]
pub enum IoError<E> {
    /// A source access lacked bytes, alignment or the required owned range.
    Storage(CommandStorageError),
    /// The actual device or indirect callback failed.
    Device {
        /// Original access or call instruction.
        pc: u32,
        /// Actual service failure.
        error: E,
    },
    /// A source polling loop exceeded an explicit diagnostic budget, without ordinary success.
    LoopBudget {
        /// Original loop instruction.
        pc: u32,
    },
}
impl<E: std::fmt::Debug> std::fmt::Display for IoError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CD SDK I/O: {self:?}")
    }
}
impl<E: std::fmt::Debug> std::error::Error for IoError<E> {}
impl<E> From<CommandStorageError> for IoError<E> {
    fn from(error: CommandStorageError) -> Self {
        Self::Storage(error)
    }
}

impl SdkCd {
    /// Executes `67A24` once: stable cause, up to eight FIFO bytes, ACK, and original SDK writers.
    /// The returned bit mask is the original dispatcher result, not the hardware interrupt cause.
    pub fn poll_67a24<D: Device>(
        &mut self,
        device: &mut D,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<D::Error>> {
        self.write_device(device, 0x67A2C, 0x758F0, 0x67A40, 1, observe)?;
        let irq_address = self.read(0x67A48, 0x758F4, 4)?;
        let mut cause = read_device(device, 0x67A50, irq_address, observe)? & 7;
        if cause == 0 {
            return Ok(0);
        }
        let mut stable = false;
        for _ in 0..loop_budget {
            if cause == read_device(device, 0x67A88, irq_address, observe)? & 7 {
                stable = true;
                break;
            }
            cause = read_device(device, 0x67A78, irq_address, observe)? & 7;
        }
        if !stable {
            return Err(IoError::LoopBudget { pc: 0x67A94 });
        }
        let mut response = [0; 8];
        let mut count = 0usize;
        for (index, slot) in response.iter_mut().enumerate() {
            let address = self.read(0x67AA4, 0x758F0, 4)?;
            if read_device(device, 0x67AAC, address, observe)? & 0x20 == 0 {
                break;
            }
            let address = self.read(0x67AC4, 0x758FC, 4)?;
            *slot = read_device(device, 0x67ACC, address, observe)?;
            observe(Event::LocalResponse {
                pc: 0x67AD4,
                index,
                value: *slot,
            });
            count = count.saturating_add(1);
        }
        for (index, value) in response.iter().enumerate().skip(count) {
            observe(Event::LocalResponse {
                pc: 0x67AF8,
                index,
                value: *value,
            });
        }
        self.write_device(device, 0x67B10, 0x758F0, 0x67B18, 1, observe)?;
        self.write_device(device, 0x67B20, 0x758F4, 0x67B28, 7, observe)?;
        self.write_device(device, 0x67B30, 0x75900, 0x67B38, 7, observe)?;

        let update_status = if cause == 3 {
            let last = self.read(0x67B50, 0x75649, 1)?;
            self.read(0x67B64, 0x757F0u32.wrapping_add(last.wrapping_mul(4)), 4)? != 0
        } else {
            true
        };
        let [first, second, ..] = response;
        let mut errors = 0;
        if update_status {
            let old = self.read(0x67B78, 0x75638, 4)?;
            if old & 0x10 == 0 && first & 0x10 != 0 {
                let count = self.read(0x67BA4, 0x75640, 4)?;
                self.store(0x67BB4, 0x75640, 4, count.wrapping_add(1), observe)?;
            }
            errors = first & 0x1D;
            self.store(0x67BCC, 0x75638, 4, u32::from(first), observe)?;
            self.store(0x67BD4, 0x7563C, 4, u32::from(second), observe)?;
        }
        if cause == 5 && (self.read(0x67BEC, 0x75634, 4)? as i32) >= 3 {
            observe(Event::Diagnostic {
                pc: 0x67C04,
                format: 0x7C520,
                args: [None; 4],
            });
            if (self.read(0x67C10, 0x75634, 4)? as i32) >= 3 {
                let last = self.read(0x67C28, 0x75649, 1)?;
                let status = self.read(0x67C30, 0x75638, 4)?;
                let error = self.read(0x67C38, 0x7563C, 4)?;
                let name = self.read(0x67C48, 0x75650u32.wrapping_add(last.wrapping_mul(4)), 4)?;
                observe(Event::Diagnostic {
                    pc: 0x67C50,
                    format: 0x7C52C,
                    args: [Some(name), Some(status), Some(error), None],
                });
            }
        }
        match cause {
            1 => {
                // The single-byte report exception is source 67DD4..67DE4, not a generic error mask.
                if errors != 0 && count == 1 {
                    errors = 0;
                }
                self.store(
                    0x67DFC,
                    0x75909,
                    1,
                    if errors == 0 { 1 } else { 5 },
                    observe,
                )?;
                self.copy_response(0x67E24, 0x8B9AC, response, observe)?;
                self.write_device(device, 0x67E34, 0x758F0, 0x67E3C, 0, observe)?;
                // Store 67E50 executes in the final jump delay slot.
                self.write_device(device, 0x67E44, 0x758F4, 0x67E50, 0, observe)?;
                Ok(4)
            }
            2 => {
                self.store(
                    0x67D98,
                    0x75908,
                    1,
                    if errors == 0 { 2 } else { 5 },
                    observe,
                )?;
                self.copy_response(0x67DC0, 0x8B9A4, response, observe)?;
                Ok(2)
            }
            3 => {
                if errors != 0 {
                    self.store(0x67C98, 0x75908, 1, 5, observe)?;
                    self.copy_response(0x67CC0, 0x8B9A4, response, observe)?;
                    return Ok(2);
                }
                let last = self.read(0x67CD8, 0x75649, 1)?;
                let second =
                    self.read(0x67CEC, 0x756F0u32.wrapping_add(last.wrapping_mul(4)), 4)?;
                let (status, pc, copy_pc, returned) = if second != 0 {
                    (3, 0x67D04, 0x67D2C, 1)
                } else {
                    (2, 0x67D4C, 0x67D74, 2)
                };
                self.store(pc, 0x75908, 1, status, observe)?;
                self.copy_response(copy_pc, 0x8B9A4, response, observe)?;
                Ok(returned)
            }
            4 => {
                self.store(0x67E68, 0x7590A, 1, 4, observe)?;
                let status = self.read(0x67E6C, 0x7590A, 1)?;
                self.store(0x67E74, 0x75909, 1, status, observe)?;
                self.copy_response(0x67E90, 0x8B9B4, response, observe)?;
                self.copy_response(0x67EC0, 0x8B9AC, response, observe)?;
                Ok(4)
            }
            5 => {
                self.store(0x67EE8, 0x75909, 1, 5, observe)?;
                let status = self.read(0x67EEC, 0x75909, 1)?;
                self.store(0x67EF4, 0x75908, 1, status, observe)?;
                self.copy_response(0x67F10, 0x8B9A4, response, observe)?;
                self.copy_response(0x67F40, 0x8B9AC, response, observe)?;
                Ok(6)
            }
            _ => {
                observe(Event::Diagnostic {
                    pc: 0x67F58,
                    format: 0x7C548,
                    args: [None; 4],
                });
                observe(Event::Diagnostic {
                    pc: 0x67F68,
                    format: 0x7C55C,
                    args: [Some(u32::from(cause)), None, None, None],
                });
                Ok(0)
            }
        }
    }

    /// Runs actual `68DF4` through the required device and callback implementations.
    /// Sector callbacks run first; the completion callback pointer is re-read after they return.
    pub fn interrupt_68df4<D: InterruptServices>(
        &mut self,
        device: &mut D,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<D::Error>> {
        let address = self.read(0x68DF8, 0x758F0, 4)?;
        let bank = read_device(device, 0x68E1C, address, observe)? & 3;
        for _ in 0..loop_budget {
            let returned = self.poll_67a24(device, loop_budget, observe)?;
            if returned == 0 {
                self.write_device(device, 0x68EA4, 0x758F0, 0x68EAC, bank, observe)?;
                return Ok(());
            }
            if returned & 4 != 0 {
                let target = self.read(0x68E48, 0x75630, 4)?;
                if target != 0 {
                    let status = self.read(0x68E58, 0x75909, 1)?;
                    callback(device, self, 0x68E60, target, status, 0x8B9AC, observe)?;
                }
            }
            if returned & 2 != 0 {
                let target = self.read(0x68E78, 0x7562C, 4)?;
                if target != 0 {
                    let status = self.read(0x68E88, 0x75908, 1)?;
                    callback(device, self, 0x68E90, target, status, 0x8B9A4, observe)?;
                }
            }
        }
        Err(IoError::LoopBudget { pc: 0x68E28 })
    }

    fn copy_response<E>(
        &mut self,
        pc: u32,
        address: u32,
        response: [u8; 8],
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<E>> {
        let mut address = address;
        for value in response {
            self.store(pc, address, 1, u32::from(value), observe)?;
            address = address.wrapping_add(1);
        }
        Ok(())
    }
    pub(super) fn write_device<D: Device>(
        &self,
        device: &mut D,
        pointer_pc: u32,
        pointer: u32,
        pc: u32,
        value: u8,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<D::Error>> {
        let address = self.read(pointer_pc, pointer, 4)?;
        write_device(device, pc, address, value, observe)
    }
}

pub(super) fn read_device<D: Device>(
    device: &mut D,
    pc: u32,
    address: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u8, IoError<D::Error>> {
    let value = device
        .read8(pc, address)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::Read { pc, address, value });
    Ok(value)
}
pub(super) fn write_device<D: Device>(
    device: &mut D,
    pc: u32,
    address: u32,
    value: u8,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<D::Error>> {
    device
        .write8(pc, address, value)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::Write { pc, address, value });
    Ok(())
}
pub(super) fn callback<D: InterruptServices>(
    device: &mut D,
    sdk: &mut SdkCd,
    pc: u32,
    target: u32,
    status: u32,
    response: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<D::Error>> {
    observe(Event::Callback {
        pc,
        target,
        status,
        response,
    });
    device
        .callback(sdk, pc, target, status, response, observe)
        .map_err(|error| IoError::Device { pc, error })
}
