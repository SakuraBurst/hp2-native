//! Native SDK reverb helpers `65F9C`, `667BC`, `66D5C`, `6EB2C` and `6EBBC`.
//!
//! Mutable SDK globals stay behind a generic view of the root ResetState/SdkTransfer owners.
//! Resource addresses and 68-byte templates are parsed only from immutable US.GAM data.

use std::convert::Infallible;
use std::fmt;

use crate::sound_sdk_control::Device;

/// US.GAM load bias used by the established source identity.
pub const US_GAM_BIAS: u32 = 0xF800;
/// Immutable ten-entry reverb address table.
pub const REVERB_ADDRESSES: u32 = 0x7A4FC;
/// Immutable ten 68-byte reverb descriptor templates.
pub const REVERB_TEMPLATES: u32 = 0x7A52C;
/// Number of resource reverb entries.
pub const REVERB_COUNT: usize = 10;
/// Byte size of one reverb descriptor.
pub const DESCRIPTOR_BYTES: usize = 68;

const REGISTER_STORE_PCS: [u32; 32] = [
    0x6EBE8, 0x6EC0C, 0x6EC30, 0x6EC54, 0x6EC78, 0x6EC9C, 0x6ECC0, 0x6ECE4, 0x6ED08, 0x6ED2C,
    0x6ED50, 0x6ED74, 0x6ED98, 0x6EDBC, 0x6EDE0, 0x6EE04, 0x6EE2C, 0x6EE54, 0x6EE7C, 0x6EEA4,
    0x6EECC, 0x6EEF4, 0x6EF1C, 0x6EF44, 0x6EF6C, 0x6EF94, 0x6EFBC, 0x6EFE4, 0x6F00C, 0x6F034,
    0x6F05C, 0x6F080,
];

/// Required view of actual ResetState/SdkTransfer globals and any owned nonzero SDK table.
pub trait Globals {
    /// View-specific access failure.
    type Error;

    /// Reads an actual aligned halfword at its source instruction.
    fn half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Reads an actual aligned word at its source instruction.
    fn word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Completes an actual 1-, 2- or 4-byte global store.
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error>;

    /// Returns the complete owned byte span of a nonzero `7A914` table, when one is represented.
    /// `None` must produce a typed boundary before the first table-entry read.
    fn table_bytes(&self, _base: u32) -> Option<u32> {
        None
    }
}

/// Required `6F08C` service used only when configure argument bit `0x100` is present.
pub trait Clear {
    /// Clear-service-specific failure.
    type Error;

    /// Executes `6F08C(index)` after all descriptor register writes.
    fn clear(&mut self, pc: u32, index: u32) -> Result<(), Self::Error>;
}

/// Clear service borrowing the caller's actual global/device owners at the source call site.
/// This permits nested DMA and SDK stores without cloning or snapshotting those owners.
pub trait ClearWithOwners<G: Globals, D: Device> {
    /// Required clear-service failure.
    type Error;
    /// Executes6F08C with the exact views used by the outer reverb operation.
    fn clear(
        &mut self,
        pc: u32,
        index: u32,
        globals: &mut G,
        device: &mut D,
    ) -> Result<(), Self::Error>;
}
impl<G: Globals, D: Device, C: Clear> ClearWithOwners<G, D> for C {
    type Error = C::Error;
    fn clear(&mut self, pc: u32, index: u32, _: &mut G, _: &mut D) -> Result<(), Self::Error> {
        Clear::clear(self, pc, index)
    }
}

/// Explicit absence of the optional clear implementation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MissingClear;

/// Typed error at the actual optional clear call, after all earlier writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingClearError {
    /// Original call instruction.
    pub pc: u32,
    /// Reverb index passed in the delay slot.
    pub index: u32,
}
impl fmt::Display for MissingClearError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "missing 6F08C reverb clear at {:#x} index {}",
            self.pc, self.index
        )
    }
}
impl std::error::Error for MissingClearError {}
impl Clear for MissingClear {
    type Error = MissingClearError;
    fn clear(&mut self, pc: u32, index: u32) -> Result<(), Self::Error> {
        Err(MissingClearError { pc, index })
    }
}

/// One completed global or device store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original storing instruction, including delay slots.
    pub pc: u32,
    /// SDK global address or SPU register offset.
    pub address: u32,
    /// Source width in bytes.
    pub width: u8,
    /// Complete scalar stored at that width.
    pub value: u32,
}

/// Source-ordered global, device and optional-clear diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Completed store through the actual Globals view.
    Global(Store),
    /// Completed SPU halfword store through the actual Device.
    Device(Store),
    /// Optional `6F08C(index)` offered after all descriptor writes.
    Clear {
        /// Original call instruction.
        pc: u32,
        /// Delay-slot index argument.
        index: u32,
    },
}

/// Immutable resource parsing failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceError {
    /// First resource byte that cannot be read completely.
    pub address: u32,
    /// Required byte width.
    pub width: u32,
}
impl fmt::Display for ResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "truncated US.GAM reverb resource at {:#x} width {}",
            self.address, self.width
        )
    }
}
impl std::error::Error for ResourceError {}

/// Reverb failure with independent global, device and clear error owners.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<G, D, C> {
    /// Globals view rejected an actual read or store.
    Globals {
        /// Original instruction.
        pc: u32,
        /// Actual global address.
        address: u32,
        /// Provider error.
        source: G,
    },
    /// Device rejected an actual read or halfword store.
    Device {
        /// Original instruction.
        pc: u32,
        /// SPU register offset.
        offset: u32,
        /// Provider error.
        source: D,
    },
    /// Optional clear failed after all descriptor writes.
    Clear {
        /// Original call instruction.
        pc: u32,
        /// Provider error.
        source: C,
    },
    /// Immutable resource table/template is truncated.
    Resource(ResourceError),
    /// Nonzero SDK table has no bounded owner view before `6EB64`.
    UnsupportedNonzeroTable {
        /// Actual nonzero table pointer.
        pointer: u32,
    },
    /// Owned SDK table is malformed or exhausts without its `0x40000000` terminator.
    TableBounds {
        /// Actual or next required `6EB64` read instruction.
        pc: u32,
        /// Actual table pointer.
        pointer: u32,
        /// Reported byte span.
        bytes: u32,
    },
}
impl<G: fmt::Display, D: fmt::Display, C: fmt::Display> fmt::Display for Error<G, D, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Globals {
                pc,
                address,
                source,
            } => {
                write!(f, "reverb global {address:#x} at {pc:#x}: {source}")
            }
            Self::Device { pc, offset, source } => {
                write!(f, "reverb device {offset:#x} at {pc:#x}: {source}")
            }
            Self::Clear { pc, source } => write!(f, "reverb clear at {pc:#x}: {source}"),
            Self::Resource(error) => error.fmt(f),
            Self::UnsupportedNonzeroTable { pointer } => {
                write!(
                    f,
                    "unbounded nonzero SDK reverb table {pointer:#x} before 6EB64"
                )
            }
            Self::TableBounds { pc, pointer, bytes } => {
                write!(
                    f,
                    "invalid SDK reverb table {pointer:#x} byte span {bytes} at {pc:#x}"
                )
            }
        }
    }
}
impl<G, D, C> std::error::Error for Error<G, D, C>
where
    G: std::error::Error + 'static,
    D: std::error::Error + 'static,
    C: std::error::Error + 'static,
{
}

/// Result with independent global, device and clear errors.
pub type ReverbResult<T, G, D, C> = Result<T, Error<G, D, C>>;
/// Result for helpers that do not use Globals or Clear.
pub type DeviceResult<T, D> = ReverbResult<T, Infallible, D, Infallible>;
/// Result for helpers that do not use Clear.
pub type GlobalDeviceResult<T, G, D> = ReverbResult<T, G, D, Infallible>;

/// Immutable parsed addresses and descriptor templates; no mutable RAM snapshot is retained.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceReverbTables {
    addresses: [u32; REVERB_COUNT],
    templates: [[u8; DESCRIPTOR_BYTES]; REVERB_COUNT],
}
impl ResourceReverbTables {
    /// Parses exactly ten addresses and ten 68-byte templates from original US.GAM bytes.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ResourceError> {
        let mut addresses = [0u32; REVERB_COUNT];
        let mut templates = [[0u8; DESCRIPTOR_BYTES]; REVERB_COUNT];
        for (index, output) in addresses.iter_mut().enumerate() {
            let offset = u32::try_from(index)
                .ok()
                .and_then(|index| index.checked_mul(4))
                .ok_or(ResourceError {
                    address: REVERB_ADDRESSES,
                    width: 4,
                })?;
            let address = REVERB_ADDRESSES.wrapping_add(offset);
            *output = u32::from_le_bytes(
                resource(source, address, 4)?
                    .try_into()
                    .map_err(|_| ResourceError { address, width: 4 })?,
            );
        }
        for (index, output) in templates.iter_mut().enumerate() {
            let offset = u32::try_from(index)
                .ok()
                .and_then(|index| index.checked_mul(DESCRIPTOR_BYTES as u32))
                .ok_or(ResourceError {
                    address: REVERB_TEMPLATES,
                    width: DESCRIPTOR_BYTES as u32,
                })?;
            let address = REVERB_TEMPLATES.wrapping_add(offset);
            output.copy_from_slice(resource(source, address, DESCRIPTOR_BYTES as u32)?);
        }
        Ok(Self {
            addresses,
            templates,
        })
    }

    /// Returns one immutable resource address by checked native index.
    pub fn address(&self, index: usize) -> Option<u32> {
        self.addresses.get(index).copied()
    }

    /// Returns one immutable 68-byte template by checked native index.
    pub fn template(&self, index: usize) -> Option<&[u8; DESCRIPTOR_BYTES]> {
        self.templates.get(index)
    }
}

fn resource(source: &[u8], address: u32, width: u32) -> Result<&[u8], ResourceError> {
    let start = address
        .checked_sub(US_GAM_BIAS)
        .and_then(|offset| usize::try_from(offset).ok())
        .ok_or(ResourceError { address, width })?;
    let end = start
        .checked_add(usize::try_from(width).map_err(|_| ResourceError { address, width })?)
        .ok_or(ResourceError { address, width })?;
    source
        .get(start..end)
        .ok_or(ResourceError { address, width })
}

/// Executes `65F9C`; arbitrary argument words are truncated to halfwords.
pub fn set_volumes_65f9c<G: Globals, D: Device>(
    globals: &mut G,
    device: &mut D,
    left: u32,
    right: u32,
    observe: &mut dyn FnMut(Event),
) -> GlobalDeviceResult<(), G::Error, D::Error> {
    device_write(device, 0x65FA8, 0x184, left as u16, observe)?;
    device_write(device, 0x65FAC, 0x186, right as u16, observe)?;
    global_store(globals, 0x65FB8, 0x75A84, 2, left, observe)?;
    global_store(globals, 0x65FC0, 0x75A86, 2, right, observe)
}

/// Executes selected `667BC` argument paths and returns actual SDK `75A70`.
pub fn set_enabled_667bc<G: Globals, D: Device>(
    globals: &mut G,
    device: &mut D,
    argument: u32,
    observe: &mut dyn FnMut(Event),
) -> GlobalDeviceResult<u32, G::Error, D::Error> {
    match argument {
        0 => {
            let control = device_read(device, 0x667F0, 0x1AA)?;
            global_store(globals, 0x667F8, 0x75A70, 4, 0, observe)?;
            device_write(device, 0x66800, 0x1AA, control & 0xFF7F, observe)?;
            device_write(device, 0x66804, 0x184, 0, observe)?;
            device_write(device, 0x66808, 0x186, 0, observe)?;
            global_store(globals, 0x66814, 0x75A84, 2, 0, observe)?;
            global_store(globals, 0x6681C, 0x75A86, 2, 0, observe)?;
        }
        1 => {
            let old = global_word(globals, 0x66824, 0x75A74)?;
            let mut enable = old == 1;
            if !enable {
                let address = global_word(globals, 0x66838, 0x75A78)?;
                enable = check_address(globals, address)? == 0;
            }
            let control = if enable {
                device_read(device, 0x66878, 0x1AA)?
            } else {
                device_read(device, 0x66858, 0x1AA)?
            };
            global_store(
                globals,
                if enable { 0x66880 } else { 0x66860 },
                0x75A70,
                4,
                u32::from(enable),
                observe,
            )?;
            let control = if enable {
                control | 0x80
            } else {
                control & 0xFF7F
            };
            device_write(device, 0x66888, 0x1AA, control, observe)?;
        }
        _ => {}
    }
    global_word(globals, 0x66890, 0x75A70)
}

/// Executes bounded `6EB2C`. A zero `7A914` pointer returns zero through the source delay slot.
pub fn check_address_6eb2c<G: Globals>(
    globals: &mut G,
    input: u32,
) -> ReverbResult<u32, G::Error, Infallible, Infallible> {
    check_address(globals, input)
}

fn check_address<G: Globals, D, C>(
    globals: &mut G,
    input: u32,
) -> ReverbResult<u32, G::Error, D, C> {
    let shift = global_word(globals, 0x6EB30, 0x7A4C4)? & 31;
    let input = input.wrapping_shl(shift);
    let table = global_word(globals, 0x6EB38, 0x7A914)?;
    if table == 0 {
        return Ok(0);
    }
    let bytes = globals
        .table_bytes(table)
        .ok_or(Error::UnsupportedNonzeroTable { pointer: table })?;
    if bytes == 0 || bytes % 8 != 0 {
        return Err(Error::TableBounds {
            pc: 0x6EB64,
            pointer: table,
            bytes,
        });
    }
    for index in 0..bytes / 8 {
        let offset = index.checked_mul(8).ok_or(Error::TableBounds {
            pc: 0x6EB64,
            pointer: table,
            bytes,
        })?;
        let address = table.wrapping_add(offset);
        let flags = global_word(globals, 0x6EB64, address)?;
        if flags & 0x8000_0000 != 0 {
            continue;
        }
        if flags & 0x4000_0000 != 0 {
            return Ok(0);
        }
        let size = flags & 0x0FFF_FFFF;
        if size >= input {
            return Ok(1);
        }
        let second = global_word(globals, 0x6EB8C, address.wrapping_add(4))?;
        if input < size.wrapping_add(second) {
            return Ok(1);
        }
    }
    Err(Error::TableBounds {
        pc: 0x6EB64,
        pointer: table,
        bytes,
    })
}

/// Executes `6EBBC`; mask zero selects all registers, otherwise the original 32 bits select them.
pub fn write_descriptor_6ebbc<D: Device>(
    descriptor: &[u8; DESCRIPTOR_BYTES],
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> DeviceResult<(), D::Error> {
    write_descriptor(descriptor, device, observe)
}

fn write_descriptor<D: Device, G, C>(
    descriptor: &[u8; DESCRIPTOR_BYTES],
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> ReverbResult<(), G, D::Error, C> {
    let mask = u32::from_le_bytes(
        descriptor
            .get(0..4)
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or([0; 4]),
    );
    for (index, store_pc) in REGISTER_STORE_PCS.iter().copied().enumerate() {
        if mask != 0 && mask & (1u32 << index) == 0 {
            continue;
        }
        let offset = 4 + index * 2;
        let bytes = descriptor
            .get(offset..offset + 2)
            .and_then(|bytes| bytes.try_into().ok())
            .unwrap_or([0; 2]);
        let value = u16::from_le_bytes(bytes);
        device_write(
            device,
            store_pc,
            0x1C0u32.wrapping_add((index as u32).wrapping_mul(2)),
            value,
            observe,
        )?;
    }
    Ok(())
}

/// Executes selected `66D5C`; invalid index/table result returns `0xFFFFFFFF` before stores.
pub fn configure_66d5c<G: Globals, D: Device, C: ClearWithOwners<G, D>>(
    globals: &mut G,
    device: &mut D,
    clear: &mut C,
    tables: &ResourceReverbTables,
    argument: u32,
    observe: &mut dyn FnMut(Event),
) -> ReverbResult<u32, G::Error, D::Error, C::Error> {
    let optional_clear = argument & 0x100 != 0;
    let index = argument & !0x100;
    if index >= REVERB_COUNT as u32 {
        return Ok(u32::MAX);
    }
    let native_index = index as usize;
    let Some(resource_address) = tables.address(native_index) else {
        return Ok(u32::MAX);
    };
    if check_address(globals, resource_address)? != 0 {
        return Ok(u32::MAX);
    }
    global_store(globals, 0x66DE0, 0x75A80, 4, index, observe)?;
    global_store(globals, 0x66DF0, 0x75A78, 4, resource_address, observe)?;
    let mut descriptor = *tables
        .template(native_index)
        .ok_or(Error::Resource(ResourceError {
            address: REVERB_TEMPLATES,
            width: DESCRIPTOR_BYTES as u32,
        }))?;
    if let Some(mask) = descriptor.get_mut(0..4) {
        mask.copy_from_slice(&[0; 4]);
    }
    match index {
        7 => {
            global_store(globals, 0x66E38, 0x75A8C, 4, 0x7F, observe)?;
            global_store(globals, 0x66E40, 0x75A88, 4, 0x7F, observe)?;
        }
        8 => {
            global_store(globals, 0x66E4C, 0x75A8C, 4, 0, observe)?;
            global_store(globals, 0x66E54, 0x75A88, 4, 0x7F, observe)?;
        }
        _ => {
            global_store(globals, 0x66E60, 0x75A8C, 4, 0, observe)?;
            global_store(globals, 0x66E64, 0x75A88, 4, 0, observe)?;
        }
    }
    let old_control = device_read(device, 0x66E74, 0x1AA)?;
    let restore_control = old_control & 0x80 != 0;
    if restore_control {
        let control = device_read(device, 0x66E8C, 0x1AA)?;
        device_write(device, 0x66E98, 0x1AA, control & 0xFF7F, observe)?;
    }
    device_write(device, 0x66EA8, 0x184, 0, observe)?;
    device_write(device, 0x66EAC, 0x186, 0, observe)?;
    global_store(globals, 0x66EB8, 0x75A84, 2, 0, observe)?;
    global_store(globals, 0x66EC0, 0x75A86, 2, 0, observe)?;
    write_descriptor(&descriptor, device, observe)?;
    if optional_clear {
        observe(Event::Clear { pc: 0x66ECC, index });
        clear
            .clear(0x66ECC, index, globals, device)
            .map_err(|source| Error::Clear {
                pc: 0x66ECC,
                source,
            })?;
    }
    device_write(device, 0x6E950, 0x1A2, resource_address as u16, observe)?;
    if restore_control {
        let control = device_read(device, 0x66EFC, 0x1AA)?;
        device_write(device, 0x66F08, 0x1AA, control | 0x80, observe)?;
    }
    Ok(0)
}

fn global_word<G: Globals, D, C>(
    globals: &mut G,
    pc: u32,
    address: u32,
) -> ReverbResult<u32, G::Error, D, C> {
    globals.word(pc, address).map_err(|source| Error::Globals {
        pc,
        address,
        source,
    })
}

fn global_store<G: Globals, D, C>(
    globals: &mut G,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> ReverbResult<(), G::Error, D, C> {
    globals
        .store(pc, address, width, value)
        .map_err(|source| Error::Globals {
            pc,
            address,
            source,
        })?;
    observe(Event::Global(Store {
        pc,
        address,
        width,
        value: match width {
            1 => value & 0xFF,
            2 => value & 0xFFFF,
            _ => value,
        },
    }));
    Ok(())
}

fn device_read<D: Device, G, C>(
    device: &mut D,
    pc: u32,
    offset: u32,
) -> ReverbResult<u16, G, D::Error, C> {
    device
        .read_half(pc, offset)
        .map_err(|source| Error::Device { pc, offset, source })
}

fn device_write<D: Device, G, C>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> ReverbResult<(), G, D::Error, C> {
    device
        .write_half(pc, offset, value)
        .map_err(|source| Error::Device { pc, offset, source })?;
    observe(Event::Device(Store {
        pc,
        address: offset,
        width: 2,
        value: u32::from(value),
    }));
    Ok(())
}
