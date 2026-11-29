//! Native SDK reverb attribute apply `65A9C..65F6C` and its reached direct register callee.
//!
//! The attribute payload is borrowed from the caller's actual `+7C` context. Mutable SDK globals,
//! SPU registers and the optional clear remain in their established owners; only the original
//! 68-byte stack descriptor is local to this stateless operation.

use std::convert::Infallible;
use std::fmt;

use crate::sound_sdk_control::Device;
use crate::sound_sdk_reverb::{
    ClearWithOwners, DESCRIPTOR_BYTES, Error as ReverbError, Event, Globals, REVERB_COUNT,
    ResourceReverbTables, Store, check_address_6eb2c, write_descriptor_6ebbc,
};

/// Borrowed source-attribute reads at actual context offset `+7C`.
pub trait Attr {
    /// Attribute-view access failure.
    type Error;

    /// Reads an unsigned halfword at a payload offset and original instruction.
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Reads a word at a payload offset and original instruction.
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error>;
}

/// First failed source access, retaining all completed global/device writes.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<A, G, D, C> {
    /// Borrowed attribute payload rejected a read.
    Attr {
        /// Original read instruction.
        pc: u32,
        /// Offset in the actual `+7C` payload.
        offset: u32,
        /// Provider error.
        source: A,
    },
    /// Established reverb helper, global, device or clear owner failed.
    Reverb(ReverbError<G, D, C>),
    /// An old-current type would address outside the immutable ten-entry source tables.
    CurrentType {
        /// Original global-index read instruction.
        pc: u32,
        /// Actual current SDK type.
        index: u32,
    },
}

impl<A: fmt::Display, G: fmt::Display, D: fmt::Display, C: fmt::Display> fmt::Display
    for Error<A, G, D, C>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Attr { pc, offset, source } => {
                write!(f, "reverb apply attr {offset:#x} at {pc:#x}: {source}")
            }
            Self::Reverb(source) => write!(f, "reverb apply: {source}"),
            Self::CurrentType { pc, index } => write!(
                f,
                "reverb apply current type {index} outside source tables at {pc:#x}"
            ),
        }
    }
}

impl<A, G, D, C> std::error::Error for Error<A, G, D, C>
where
    A: std::error::Error + 'static,
    G: std::error::Error + 'static,
    D: std::error::Error + 'static,
    C: std::error::Error + 'static,
{
}

/// Failure from the four independently borrowed providers.
pub type ApplyError<A, G, D, C> = Error<
    <A as Attr>::Error,
    <G as Globals>::Error,
    <D as Device>::Error,
    <C as ClearWithOwners<G, D>>::Error,
>;

/// Executes `65A9C`, returning zero on completed paths and `0xFFFFFFFF` on source rejection.
/// The caller's `4D9A0` clear of the attribute mask is deliberately not performed here.
pub fn apply_65a9c<A: Attr, G: Globals, D: Device, C: ClearWithOwners<G, D>>(
    attributes: &A,
    globals: &mut G,
    device: &mut D,
    clear: &mut C,
    tables: &ResourceReverbTables,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, ApplyError<A, G, D, C>> {
    let mask = attr_word(attributes, 0x65ADC, 0)?;
    let all = mask == 0;
    let mut new_type = false;
    let mut delay_changed = false;
    let mut feedback_changed = false;
    let mut optional_clear = false;
    let mut descriptor = [0u8; DESCRIPTOR_BYTES];

    if all || mask & 1 != 0 {
        let argument = attr_word(attributes, 0x65AFC, 4)?;
        optional_clear = argument & 0x100 != 0;
        let index = argument & 0xFFFF_FEFF;
        if index >= REVERB_COUNT as u32 {
            return Ok(u32::MAX);
        }
        let Some(resource_address) = tables.address(index as usize) else {
            return Ok(u32::MAX);
        };
        if check_address(globals, resource_address)? != 0 {
            return Ok(u32::MAX);
        }
        new_type = true;
        global_store(globals, 0x65B5C, 0x75A80, 4, index, observe)?;
        let current = global_word(globals, 0x65B64, 0x75A80)?;
        let resource_address = tables.address(current as usize).ok_or(Error::CurrentType {
            pc: 0x65B64,
            index: current,
        })?;
        global_store(globals, 0x65B94, 0x75A78, 4, resource_address, observe)?;
        descriptor = source_descriptor(tables, current, 0x65B64)?;
        let current = global_word(globals, 0x65BB8, 0x75A80)?;
        match current {
            7 => {
                global_store(globals, 0x65BDC, 0x75A8C, 4, 0x7F, observe)?;
                global_store(globals, 0x65BE4, 0x75A88, 4, 0x7F, observe)?;
            }
            8 => {
                global_store(globals, 0x65BE8, 0x75A8C, 4, 0, observe)?;
                global_store(globals, 0x65BF0, 0x75A88, 4, 0x7F, observe)?;
            }
            _ => {
                global_store(globals, 0x65BFC, 0x75A8C, 4, 0, observe)?;
                global_store(globals, 0x65C00, 0x75A88, 4, 0, observe)?;
            }
        }
    }

    if (all || mask & 8 != 0) && current_type_7_or_8(globals, 0x65C18)? {
        delay_changed = true;
        if !new_type {
            descriptor = copy_descriptor(globals, tables, 0x65C48)?;
            set_word(&mut descriptor, 0, 0x0C01_1C00);
        }
        let delay = attr_word(attributes, 0x65C90, 0x0C)?;
        let high_input = delay.wrapping_shl(13);
        let low_input = delay.wrapping_shl(12);
        let high = magic_divide(high_input);
        global_store(globals, 0x65CB4, 0x75A88, 4, delay, observe)?;
        let low = magic_divide(low_input);
        let high = high as u16;
        let low = low as u16;
        let value = high.wrapping_sub(get_half(&descriptor, 4));
        set_half(&mut descriptor, 0x18, value);
        let value = low.wrapping_sub(get_half(&descriptor, 6));
        set_half(&mut descriptor, 0x1A, value);
        let value = get_half(&descriptor, 0x26).wrapping_add(low);
        set_half(&mut descriptor, 0x24, value);
        let value = get_half(&descriptor, 0x1E).wrapping_add(low);
        set_half(&mut descriptor, 0x1C, value);
        let value = get_half(&descriptor, 0x3E).wrapping_add(low);
        set_half(&mut descriptor, 0x3A, value);
        let value = get_half(&descriptor, 0x3C).wrapping_add(low);
        set_half(&mut descriptor, 0x38, value);
    }

    if (all || mask & 0x10 != 0) && current_type_7_or_8(globals, 0x65D38)? {
        feedback_changed = true;
        if !new_type {
            if !delay_changed {
                descriptor = copy_descriptor(globals, tables, 0x65D6C)?;
                set_word(&mut descriptor, 0, 0x80);
            } else {
                let flags = u32::from(get_half(&descriptor, 0))
                    | (u32::from(get_half(&descriptor, 2)) << 16);
                set_word(&mut descriptor, 0, flags | 0x80);
            }
        }
        let feedback = attr_word(attributes, 0x65DC0, 0x10)?;
        let input = feedback
            .wrapping_shl(7)
            .wrapping_add(feedback)
            .wrapping_shl(8);
        let value = magic_divide(input);
        global_store(globals, 0x65DDC, 0x75A8C, 4, feedback, observe)?;
        set_half(&mut descriptor, 0x12, value as u16);
    }

    let restore_control = if new_type {
        let control = device_read(device, 0x65E0C, 0x1AA)?;
        let restore = control & 0x80 != 0;
        if restore {
            let control = device_read(device, 0x65E24, 0x1AA)?;
            device_write(device, 0x65E34, 0x1AA, control & 0xFF7F, observe)?;
        }
        restore
    } else {
        false
    };

    if new_type {
        device_write(device, 0x65EA8, 0x184, 0, observe)?;
        device_write(device, 0x65EAC, 0x186, 0, observe)?;
        global_store(globals, 0x65EB8, 0x75A84, 2, 0, observe)?;
        global_store(globals, 0x65EBC, 0x75A86, 2, 0, observe)?;
    } else {
        if all || mask & 2 != 0 {
            let left = attr_half(attributes, 0x65E50, 8)?;
            device_write(device, 0x65E58, 0x184, left, observe)?;
            let left = attr_half(attributes, 0x65E5C, 8)?;
            global_store(globals, 0x65E64, 0x75A84, 2, u32::from(left), observe)?;
        }
        if all || mask & 4 != 0 {
            let right = attr_half(attributes, 0x65E80, 0x0A)?;
            device_write(device, 0x65E88, 0x186, right, observe)?;
            let right = attr_half(attributes, 0x65E8C, 0x0A)?;
            global_store(globals, 0x65E98, 0x75A86, 2, u32::from(right), observe)?;
        }
    }

    if new_type || delay_changed || feedback_changed {
        write_descriptor_6ebbc(&descriptor, device, observe)
            .map_err(|error| Error::Reverb(widen_descriptor_error(error)))?;
    }
    if optional_clear {
        let index = global_word(globals, 0x65EF4, 0x75A80)?;
        observe(Event::Clear { pc: 0x65EF8, index });
        clear
            .clear(0x65EF8, index, globals, device)
            .map_err(|source| {
                Error::Reverb(ReverbError::Clear {
                    pc: 0x65EF8,
                    source,
                })
            })?;
    }
    if new_type {
        let resource_address = global_word(globals, 0x65F0C, 0x75A78)?;
        device_write(device, 0x6E950, 0x1A2, resource_address as u16, observe)?;
        if restore_control {
            let control = device_read(device, 0x65F2C, 0x1AA)?;
            device_write(device, 0x65F38, 0x1AA, control | 0x80, observe)?;
        }
    }
    Ok(0)
}

fn check_address<A, G: Globals, D, C>(
    globals: &mut G,
    address: u32,
) -> Result<u32, Error<A, G::Error, D, C>> {
    check_address_6eb2c(globals, address).map_err(|error| Error::Reverb(widen_check_error(error)))
}

fn widen_descriptor_error<G, D, C>(
    error: ReverbError<Infallible, D, Infallible>,
) -> ReverbError<G, D, C> {
    match error {
        ReverbError::Globals { source, .. } => match source {},
        ReverbError::Device { pc, offset, source } => ReverbError::Device { pc, offset, source },
        ReverbError::Clear { source, .. } => match source {},
        ReverbError::Resource(error) => ReverbError::Resource(error),
        ReverbError::UnsupportedNonzeroTable { pointer } => {
            ReverbError::UnsupportedNonzeroTable { pointer }
        }
        ReverbError::TableBounds { pc, pointer, bytes } => {
            ReverbError::TableBounds { pc, pointer, bytes }
        }
    }
}

fn widen_check_error<G, D, C>(
    error: ReverbError<G, Infallible, Infallible>,
) -> ReverbError<G, D, C> {
    match error {
        ReverbError::Globals {
            pc,
            address,
            source,
        } => ReverbError::Globals {
            pc,
            address,
            source,
        },
        ReverbError::Device { source, .. } => match source {},
        ReverbError::Clear { source, .. } => match source {},
        ReverbError::Resource(error) => ReverbError::Resource(error),
        ReverbError::UnsupportedNonzeroTable { pointer } => {
            ReverbError::UnsupportedNonzeroTable { pointer }
        }
        ReverbError::TableBounds { pc, pointer, bytes } => {
            ReverbError::TableBounds { pc, pointer, bytes }
        }
    }
}

fn current_type_7_or_8<A, G: Globals, D, C>(
    globals: &mut G,
    pc: u32,
) -> Result<bool, Error<A, G::Error, D, C>> {
    let current = global_word(globals, pc, 0x75A80)? as i32;
    Ok((7..9).contains(&current))
}

fn copy_descriptor<A, G: Globals, D, C>(
    globals: &mut G,
    tables: &ResourceReverbTables,
    pc: u32,
) -> Result<[u8; DESCRIPTOR_BYTES], Error<A, G::Error, D, C>> {
    let index = global_word(globals, pc, 0x75A80)?;
    source_descriptor(tables, index, pc)
}

fn source_descriptor<A, G, D, C>(
    tables: &ResourceReverbTables,
    index: u32,
    pc: u32,
) -> Result<[u8; DESCRIPTOR_BYTES], Error<A, G, D, C>> {
    tables
        .template(index as usize)
        .copied()
        .ok_or(Error::CurrentType { pc, index })
}

fn magic_divide(input: u32) -> i32 {
    let product = i64::from(input as i32).wrapping_mul(i64::from(0x8102_0409u32 as i32));
    let high = (product >> 32) as u32;
    (high.wrapping_add(input) as i32 >> 6).wrapping_sub(input as i32 >> 31)
}

fn get_half(descriptor: &[u8; DESCRIPTOR_BYTES], offset: usize) -> u16 {
    let mut bytes = [0u8; 2];
    for (output, input) in bytes.iter_mut().zip(descriptor.iter().skip(offset).take(2)) {
        *output = *input;
    }
    u16::from_le_bytes(bytes)
}

fn set_half(descriptor: &mut [u8; DESCRIPTOR_BYTES], offset: usize, value: impl Into<u32>) {
    set_bytes(descriptor, offset, 2, value.into());
}

fn set_word(descriptor: &mut [u8; DESCRIPTOR_BYTES], offset: usize, value: u32) {
    set_bytes(descriptor, offset, 4, value);
}

fn set_bytes(descriptor: &mut [u8; DESCRIPTOR_BYTES], offset: usize, width: usize, value: u32) {
    for (output, input) in descriptor
        .iter_mut()
        .skip(offset)
        .take(width)
        .zip(value.to_le_bytes())
    {
        *output = input;
    }
}

fn attr_word<A: Attr, G, D, C>(
    attributes: &A,
    pc: u32,
    offset: u32,
) -> Result<u32, Error<A::Error, G, D, C>> {
    attributes
        .word(pc, offset)
        .map_err(|source| Error::Attr { pc, offset, source })
}

fn attr_half<A: Attr, G, D, C>(
    attributes: &A,
    pc: u32,
    offset: u32,
) -> Result<u16, Error<A::Error, G, D, C>> {
    attributes
        .half(pc, offset)
        .map_err(|source| Error::Attr { pc, offset, source })
}

fn global_word<A, G: Globals, D, C>(
    globals: &mut G,
    pc: u32,
    address: u32,
) -> Result<u32, Error<A, G::Error, D, C>> {
    globals.word(pc, address).map_err(|source| {
        Error::Reverb(ReverbError::Globals {
            pc,
            address,
            source,
        })
    })
}

fn global_store<A, G: Globals, D, C>(
    globals: &mut G,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<A, G::Error, D, C>> {
    globals.store(pc, address, width, value).map_err(|source| {
        Error::Reverb(ReverbError::Globals {
            pc,
            address,
            source,
        })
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

fn device_read<A, G, D: Device, C>(
    device: &mut D,
    pc: u32,
    offset: u32,
) -> Result<u16, Error<A, G, D::Error, C>> {
    device
        .read_half(pc, offset)
        .map_err(|source| Error::Reverb(ReverbError::Device { pc, offset, source }))
}

fn device_write<A, G, D: Device, C>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<A, G, D::Error, C>> {
    device
        .write_half(pc, offset, value)
        .map_err(|source| Error::Reverb(ReverbError::Device { pc, offset, source }))?;
    observe(Event::Device(Store {
        pc,
        address: offset,
        width: 2,
        value: u32::from(value),
    }));
    Ok(())
}
