//! Bounded SDK DMA helpers `6E630`, `6E8B0`, `6E574`, `6EA74` and `6EA9C`.
//!
//! Register writes and wrapper return values are not physical DMA completion. The only mutable
//! owner introduced here is the disjoint `7A4EC..7A4F7` window. Actual SDK, device and callback
//! owners are borrowed for every source operation; no SDK mirror or default success is supplied.

use crate::sound_sdk_control::Device;
use crate::sound_sdk_pio::{self as pio, BusyDevice};
use crate::sound_sdk_transfer::{Error as SdkError, SdkTransfer};

/// First address of the independent DMA state window.
pub const DMA_STATE_BASE: u32 = 0x7A4EC;
/// Number of bytes owned by `DmaState`.
pub const DMA_STATE_BYTES: usize = 12;
/// US.GAM text bias used by the established resource identity.
pub const US_GAM_BIAS: u32 = 0xF800;
/// SPU register base used by the existing SDK device API.
pub const SPU_BASE: u32 = 0x1F80_1C00;
/// DMA4 MADR register address read from initialized US.GAM pointers.
pub const DMA4_MADR: u32 = 0x1F80_10C0;
/// DMA4 BCR register address read from initialized US.GAM pointers.
pub const DMA4_BCR: u32 = 0x1F80_10C4;
/// DMA4 CHCR register address read from initialized US.GAM pointers.
pub const DMA4_CHCR: u32 = 0x1F80_10C8;
/// SPU delay register used by `6EA74` and `6EA9C`.
pub const SPU_DELAY: u32 = 0x1F80_1014;
/// Original timeout return, which is ordinary control flow rather than a typed error.
pub const DMA_TIMEOUT: u32 = 0xFFFF_FFFE;

/// Resource construction failure for the independent DMA window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// The complete 12-byte window is not present.
    TruncatedResource,
    /// An initialized pointer required by this source path differs from its established value.
    PointerMismatch {
        /// Pointer location in US.GAM.
        address: u32,
        /// Established pointer value.
        expected: u32,
        /// Actual pointer value in the supplied resource.
        actual: u32,
    },
}

/// Source-ordered accesses and actual call returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A required final service completed; its unused register return is not fabricated.
    Service {
        /// Original call instruction.
        pc: u32,
        /// Actual callback key; `None` denotes DeliverEvent(F0000009,20).
        callback: Option<u32>,
    },
    /// A store through the actual `SdkTransfer` owner.
    Sdk(crate::sound_sdk_transfer::Store),
    /// A completed device read.
    Read {
        /// Original read instruction.
        pc: u32,
        /// Actual SPU or MMIO address.
        address: u32,
        /// Read width.
        width: u8,
        /// Required bits; a masked register read makes no claim about the remaining bits.
        mask: u32,
        /// Returned or source-masked value.
        value: u32,
    },
    /// A completed device or DMA-state store.
    Store {
        /// Original store instruction, including delay slots.
        pc: u32,
        /// Actual global, SPU or MMIO address.
        address: u32,
        /// Store width.
        width: u8,
        /// Complete scalar stored at that width.
        value: u32,
    },
    /// A nested helper, callback or DeliverEvent returned.
    Return {
        /// Original call or return instruction.
        pc: u32,
        /// Actual returned value, including an ignored timeout.
        value: u32,
    },
}

/// First failed operation, retaining every completed prefix in the actual owners.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Actual SDK cursor access failed.
    Sdk(SdkError),
    /// Required device or completion service failed.
    Device {
        /// Failed source access.
        pc: u32,
        /// Required device failure.
        source: E,
    },
    /// Existing programmed I/O failed with its exact error category.
    Pio(pio::Error<E>),
}

/// Completion-specific failure retaining independent Device and Completion sources.
#[derive(Debug, PartialEq, Eq)]
pub enum CompletionError<D, C> {
    /// Actual SDK access failed.
    Sdk(SdkError),
    /// Device access or busy/poll operation failed.
    Device {
        /// Failed source access.
        pc: u32,
        /// Required device failure.
        source: D,
    },
    /// Required callback or DeliverEvent failed.
    Completion(C),
    /// Existing programmed I/O failed, preserved without erasing its source.
    Pio(pio::Error<D>),
}

/// Required physical SPU and DMA services; no default success is provided.
pub trait DmaDevice: BusyDevice {
    /// Reads an actual MMIO word at its source instruction.
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Completes an actual MMIO word store.
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error>;
}

/// Required post-DMA callback or event delivery service.
pub trait Completion<D: DmaDevice> {
    /// Service-specific failure.
    type Error;

    /// Executes the actual SDK callback after `6E5FC` rereads it as nonzero.
    fn callback_6e604(
        &mut self,
        callback: u32,
        pc: u32,
        state: &mut DmaState,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;

    /// Executes `6B610(F0000009, 0x20)` when the actual callback is null.
    fn deliver_event_6b610(
        &mut self,
        pc: u32,
        state: &mut DmaState,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}

/// Move-only owner of `7A4EC/F0/F4`; Reset and SdkTransfer windows remain separate.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct DmaState {
    bytes: [u8; DMA_STATE_BYTES],
}

impl DmaState {
    /// Loads the independent source window and validates required MMIO pointer identities.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ResourceError> {
        for (address, expected) in [
            (0x7A49C, SPU_BASE),
            (0x7A4A0, DMA4_MADR),
            (0x7A4A4, DMA4_BCR),
            (0x7A4A8, DMA4_CHCR),
            (0x7A4B0, SPU_DELAY),
        ] {
            let actual = source_word(source, address)?;
            if actual != expected {
                return Err(ResourceError::PointerMismatch {
                    address,
                    expected,
                    actual,
                });
            }
        }
        let start = usize::try_from(DMA_STATE_BASE - US_GAM_BIAS)
            .map_err(|_| ResourceError::TruncatedResource)?;
        let bytes = source
            .get(start..start.saturating_add(DMA_STATE_BYTES))
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(ResourceError::TruncatedResource)?;
        Ok(Self { bytes })
    }

    /// Current actual bytes, including every completed mode/source/block store.
    pub const fn bytes(&self) -> &[u8; DMA_STATE_BYTES] {
        &self.bytes
    }

    /// Reads a bounded aligned word from this owner.
    pub fn word(&self, offset: u32) -> Result<u32, SdkError> {
        let bytes = self.bytes.get(range(offset)?).ok_or(SdkError::Access)?;
        let mut value = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            value |= u32::from(*byte) << shift;
        }
        Ok(value)
    }

    /// Executes `6E630`; mode-specific return values are preserved exactly.
    pub fn command_6e630<D: DmaDevice>(
        &mut self,
        command: u32,
        arg1: u32,
        arg2: u32,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<D::Error>> {
        if command == 1 {
            return self.command_mode1(sdk, device, observe);
        }
        if (command as i32) < 2 {
            if command == 0 {
                return self.command_mode0(sdk, device, observe);
            }
            return Ok(0);
        }
        if command == 2 {
            let shift = sdk.word(0x10).map_err(Error::Sdk)? & 31;
            let cursor = arg1.wrapping_shr(shift) as u16;
            sdk.store(0x6E6AC, 0, 2, u32::from(cursor), &mut |store| {
                observe(Event::Sdk(store))
            })
            .map_err(Error::Sdk)?;
            device_write_half(device, 0x6E6B0, 0x1A6, cursor, observe)?;
            observe(Event::Return {
                pc: 0x6E6B8,
                value: 0,
            });
            return Ok(0);
        }
        if command == 3 {
            return self.command_mode3(arg1, arg2, device, observe);
        }
        Ok(0)
    }

    /// Executes `6E8B0`, selecting actual SDK DMA/PIO state rather than a requested mode.
    pub fn transfer_6e8b0<D: DmaDevice>(
        &mut self,
        source_address: u32,
        source: &[u8],
        bytes: u32,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<D::Error>> {
        if sdk.word(4).map_err(Error::Sdk)? == 0 {
            let cursor = sdk.half(0).map_err(Error::Sdk)?;
            let shift = sdk.word(0x10).map_err(Error::Sdk)? & 31;
            let destination = u32::from(cursor).wrapping_shl(shift);
            let first = self.command_6e630(2, destination, 0, sdk, device, observe)?;
            observe(Event::Return {
                pc: 0x6E8E8,
                value: first,
            });
            let second = self.command_6e630(1, 0, 0, sdk, device, observe)?;
            observe(Event::Return {
                pc: 0x6E8F0,
                value: second,
            });
            let third = self.command_6e630(3, source_address, bytes, sdk, device, observe)?;
            observe(Event::Return {
                pc: 0x6E900,
                value: third,
            });
        } else {
            pio::write(sdk, device, source_address, source, bytes).map_err(Error::Pio)?;
            observe(Event::Return {
                pc: 0x6E91C,
                value: bytes,
            });
        }
        observe(Event::Return {
            pc: 0x6E920,
            value: bytes,
        });
        Ok(bytes)
    }

    /// Executes `6E574` after an actual registered DMA event, including its required final service.
    pub fn complete_6e574<D, C>(
        &mut self,
        sdk: &mut SdkTransfer,
        device: &mut D,
        completion: &mut C,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), CompletionError<D::Error, C::Error>>
    where
        D: DmaDevice,
        C: Completion<D>,
    {
        if self.word(0).map_err(CompletionError::Sdk)? == 0 {
            device
                .busy_6eac4(0x6E588)
                .map_err(|source| CompletionError::Device {
                    pc: 0x6E588,
                    source,
                })?;
            observe(Event::Return {
                pc: 0x6E588,
                value: 0,
            });
        }
        let control =
            device_read_half(device, 0x6E59C, 0x1AA, observe).map_err(completion_access_error)?;
        device_write_half(device, 0x6E5A8, 0x1AA, control & !0x30, observe)
            .map_err(completion_access_error)?;
        let _ = poll_masked(device, 0x6E5AC, 0x6E5D0, 0x1AA, 0x30, 0, observe)
            .map_err(completion_access_error)?;
        let callback = sdk.word(0x20).map_err(CompletionError::Sdk)?;
        if callback != 0 {
            let callback = sdk.word(0x20).map_err(CompletionError::Sdk)?;
            completion
                .callback_6e604(callback, 0x6E604, self, sdk, device, observe)
                .map_err(CompletionError::Completion)?;
            observe(Event::Service {
                pc: 0x6E604,
                callback: Some(callback),
            });
        } else {
            completion
                .deliver_event_6b610(0x6E618, self, sdk, device, observe)
                .map_err(CompletionError::Completion)?;
            observe(Event::Service {
                pc: 0x6E618,
                callback: None,
            });
        }
        Ok(())
    }

    fn command_mode1<D: DmaDevice>(
        &mut self,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<D::Error>> {
        let cursor = sdk.half(0).map_err(Error::Sdk)?;
        let first = device_read_half(device, 0x6E6CC, 0x1A6, observe)?;
        self.store_word(0x6E6D4, 0, 0, observe)
            .map_err(Error::Sdk)?;
        if !poll_half(device, first, 0x6E6F0, 0x1A6, cursor, observe)? {
            return Ok(DMA_TIMEOUT);
        }
        let control = device_read_half(device, 0x6E70C, 0x1AA, observe)?;
        device_write_half(device, 0x6E71C, 0x1AA, (control & !0x30) | 0x20, observe)?;
        observe(Event::Return {
            pc: 0x6E724,
            value: 0,
        });
        Ok(0)
    }

    fn command_mode0<D: DmaDevice>(
        &mut self,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<D::Error>> {
        let cursor = sdk.half(0).map_err(Error::Sdk)?;
        let first = device_read_half(device, 0x6E738, 0x1A6, observe)?;
        self.store_word(0x6E740, 0, 1, observe)
            .map_err(Error::Sdk)?;
        if !poll_half(device, first, 0x6E75C, 0x1A6, cursor, observe)? {
            return Ok(DMA_TIMEOUT);
        }
        let control = device_read_half(device, 0x6E778, 0x1AA, observe)?;
        device_write_half(device, 0x6E784, 0x1AA, control | 0x30, observe)?;
        observe(Event::Return {
            pc: 0x6E78C,
            value: 0,
        });
        Ok(0)
    }

    fn command_mode3<D: DmaDevice>(
        &mut self,
        source: u32,
        bytes: u32,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<D::Error>> {
        let mode = self.word(0).map_err(Error::Sdk)?;
        let wanted = if mode == 1 { 0x30 } else { 0x20 };
        if !poll_masked(device, 0x6E7B4, 0x6E7D4, 0x1AA, 0x30, wanted, observe)? {
            return Ok(DMA_TIMEOUT);
        }
        if mode == 1 {
            delay_6ea9c(device, observe)?;
        } else {
            delay_6ea74(device, observe)?;
        }
        self.store_word(0x6E820, 4, source, observe)
            .map_err(Error::Sdk)?;
        let blocks = (bytes >> 6).wrapping_add(u32::from(bytes & 0x3F != 0));
        self.store_word(0x6E84C, 8, blocks, observe)
            .map_err(Error::Sdk)?;
        device_write_word(device, 0x6E850, DMA4_MADR, source, observe)?;
        device_write_word(device, 0x6E86C, DMA4_BCR, (blocks << 16) | 0x10, observe)?;
        let chcr = if mode == 1 { 0x0100_0200 } else { 0x0100_0201 };
        device_write_word(device, 0x6E898, DMA4_CHCR, chcr, observe)?;
        observe(Event::Return {
            pc: 0x6E89C,
            value: 0,
        });
        Ok(0)
    }

    pub(crate) fn store_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), SdkError> {
        let bytes = self.bytes.get_mut(range(offset)?).ok_or(SdkError::Access)?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = value;
        }
        observe(Event::Store {
            pc,
            address: DMA_STATE_BASE.wrapping_add(offset),
            width: 4,
            value,
        });
        Ok(())
    }
}

fn completion_access_error<D, C>(error: Error<D>) -> CompletionError<D, C> {
    match error {
        Error::Sdk(error) => CompletionError::Sdk(error),
        Error::Device { pc, source } => CompletionError::Device { pc, source },
        Error::Pio(error) => CompletionError::Pio(error),
    }
}

/// Executes `6EA74`; the returned value is the resulting SPU_DELAY word.
pub fn delay_6ea74<D: DmaDevice>(
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<D::Error>> {
    let value = device_read_word(device, 0x6EA80, SPU_DELAY, observe)?;
    let value = (value & 0xF0FF_FFFF) | 0x2000_0000;
    device_write_word(device, 0x6EA98, SPU_DELAY, value, observe)?;
    observe(Event::Return { pc: 0x6EA98, value });
    Ok(value)
}

/// Executes `6EA9C`; the returned value is the resulting SPU_DELAY word.
pub fn delay_6ea9c<D: DmaDevice>(
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<D::Error>> {
    let value = device_read_word(device, 0x6EAA8, SPU_DELAY, observe)?;
    let value = (value & 0xF0FF_FFFF) | 0x2200_0000;
    device_write_word(device, 0x6EAC0, SPU_DELAY, value, observe)?;
    observe(Event::Return { pc: 0x6EAC0, value });
    Ok(value)
}

fn source_word(source: &[u8], address: u32) -> Result<u32, ResourceError> {
    let start =
        usize::try_from(address - US_GAM_BIAS).map_err(|_| ResourceError::TruncatedResource)?;
    let bytes = source
        .get(start..start.saturating_add(4))
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ResourceError::TruncatedResource)?;
    Ok(u32::from_le_bytes(bytes))
}

fn range(offset: u32) -> Result<std::ops::Range<usize>, SdkError> {
    if !offset.is_multiple_of(4) {
        return Err(SdkError::Access);
    }
    let start = usize::try_from(offset).map_err(|_| SdkError::Access)?;
    let end = start.checked_add(4).ok_or(SdkError::Access)?;
    if end > DMA_STATE_BYTES {
        return Err(SdkError::Access);
    }
    Ok(start..end)
}

fn device_read_half<D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u16, Error<D::Error>> {
    let value = device
        .read_half(pc, offset)
        .map_err(|source| Error::Device { pc, source })?;
    observe(Event::Read {
        pc,
        address: SPU_BASE.wrapping_add(offset),
        width: 2,
        mask: 0xFFFF,
        value: u32::from(value),
    });
    Ok(value)
}

fn device_read_half_masked<D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    mask: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<u16, Error<D::Error>> {
    let value = device
        .read_half_masked(pc, offset, mask)
        .map_err(|source| Error::Device { pc, source })?;
    observe(Event::Read {
        pc,
        address: SPU_BASE.wrapping_add(offset),
        width: 2,
        mask: u32::from(mask),
        value: u32::from(value),
    });
    Ok(value)
}

fn device_write_half<D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D::Error>> {
    device
        .write_half(pc, offset, value)
        .map_err(|source| Error::Device { pc, source })?;
    observe(Event::Store {
        pc,
        address: SPU_BASE.wrapping_add(offset),
        width: 2,
        value: u32::from(value),
    });
    Ok(())
}

fn device_read_word<D: DmaDevice>(
    device: &mut D,
    pc: u32,
    address: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<D::Error>> {
    let value = device
        .read_word(pc, address)
        .map_err(|source| Error::Device { pc, source })?;
    observe(Event::Read {
        pc,
        address,
        width: 4,
        mask: u32::MAX,
        value,
    });
    Ok(value)
}

fn device_write_word<D: DmaDevice>(
    device: &mut D,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D::Error>> {
    device
        .write_word(pc, address, value)
        .map_err(|source| Error::Device { pc, source })?;
    observe(Event::Store {
        pc,
        address,
        width: 4,
        value,
    });
    Ok(())
}

fn poll_half<D: Device>(
    device: &mut D,
    first: u16,
    later: u32,
    offset: u32,
    wanted: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<bool, Error<D::Error>> {
    if first == wanted {
        return Ok(true);
    }
    let mut count = 1u32;
    loop {
        if count >= 0xF01 {
            return Ok(false);
        }
        let value = device_read_half(device, later, offset, observe)?;
        count = count.wrapping_add(1);
        if value == wanted {
            return Ok(true);
        }
    }
}

fn poll_masked<D: Device>(
    device: &mut D,
    first: u32,
    later: u32,
    offset: u32,
    mask: u16,
    wanted: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<bool, Error<D::Error>> {
    if device_read_half_masked(device, first, offset, mask, observe)? == wanted {
        return Ok(true);
    }
    let mut count = 1u32;
    loop {
        if count >= 0xF01 {
            return Ok(false);
        }
        let value = device_read_half_masked(device, later, offset, mask, observe)?;
        count = count.wrapping_add(1);
        if value == wanted {
            return Ok(true);
        }
    }
}
