//! Source-ordered common SPU descriptor writes `6614C..664C4`.
//! Only selected descriptor fields are read; device errors retain all earlier register writes.
use crate::sound_sdk_control::Device;
use crate::sound_voice_init::VoiceDescriptor;

/// Checked descriptor reads at the exact original source instruction.
pub trait Descriptor {
    /// Descriptor-specific access failure.
    type Error;
    /// Reads an aligned halfword without establishing unknown neighbors.
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Reads an aligned word.
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error>;
}
/// The constructor has established only the fields represented by `VoiceDescriptor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingField {
    /// Original read instruction.
    pub pc: u32,
    /// Descriptor byte offset.
    pub offset: u32,
}
impl Descriptor for VoiceDescriptor {
    type Error = MissingField;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        match offset {
            4 => Ok(self.half_58),
            6 => Ok(self.half_5a),
            _ => Err(MissingField { pc, offset }),
        }
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        match offset {
            0 => Ok(self.word_54),
            0x14 => Ok(self.word_68),
            0x18 => Ok(self.word_6c),
            _ => Err(MissingField { pc, offset }),
        }
    }
}
/// Access failure after every preceding successful store remains visible.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<R, D> {
    /// Selected descriptor field could not be read.
    Descriptor(R),
    /// Device read or write failed at this source instruction.
    Device {
        /// Original instruction.
        pc: u32,
        /// Backend failure.
        source: D,
    },
}
/// Executes the original field masks, signed volume clamps and control-bit updates.
pub fn apply<R: Descriptor, D: Device>(
    descriptor: &R,
    device: &mut D,
) -> Result<(), Error<R::Error, D::Error>> {
    let mask = descriptor.word(0x66150, 0).map_err(Error::Descriptor)?;
    let selected = |bit| mask == 0 || mask & bit != 0;
    if selected(1) {
        let value =
            volume(descriptor, mask == 0 || mask & 4 != 0, false).map_err(Error::Descriptor)?;
        write(device, 0x6621C, 0x180, value)?;
    }
    if selected(2) {
        let value =
            volume(descriptor, mask == 0 || mask & 8 != 0, true).map_err(Error::Descriptor)?;
        write(device, 0x662DC, 0x182, value)?;
    }
    for (bit, read_pc, field, store_pc, register) in [
        (0x40, 0x662F8, 0x10, 0x66300, 0x1B0),
        (0x80, 0x6631C, 0x12, 0x66324, 0x1B2),
        (0x400, 0x66340, 0x1C, 0x66348, 0x1B4),
        (0x800, 0x66364, 0x1E, 0x6636C, 0x1B6),
    ] {
        if selected(bit) {
            let value = descriptor.half(read_pc, field).map_err(Error::Descriptor)?;
            write(device, store_pc, register, value)?;
        }
    }
    for (bit, read_pc, field, clear_pc, set_pc, store_pc, control_bit) in [
        (0x100, 0x66380, 0x14, 0x6639C, 0x663B4, 0x663C0, 4u16),
        (0x200, 0x663D4, 0x18, 0x663F0, 0x66408, 0x66414, 1),
        (0x1000, 0x66428, 0x20, 0x66444, 0x6645C, 0x66468, 8),
        (0x2000, 0x6647C, 0x24, 0x66498, 0x664B0, 0x664BC, 2),
    ] {
        if selected(bit) {
            let enabled = descriptor.word(read_pc, field).map_err(Error::Descriptor)? != 0;
            let pc = if enabled { set_pc } else { clear_pc };
            let control = device
                .read_half(pc, 0x1AA)
                .map_err(|source| Error::Device { pc, source })?;
            let next = if enabled {
                control | control_bit
            } else {
                control & !control_bit
            };
            write(device, store_pc, 0x1AA, next)?;
        }
    }
    Ok(())
}
fn volume<R: Descriptor>(descriptor: &R, read_mode: bool, right: bool) -> Result<u16, R::Error> {
    let (field, mode_pc, mode_field, fixed_pc, signed_pc, unsigned_pc) = if right {
        (6, 0x66238, 0xA, 0x6629C, 0x662AC, 0x662B0)
    } else {
        (4, 0x66178, 8, 0x661DC, 0x661EC, 0x661F0)
    };
    let mode = if read_mode {
        descriptor.half(mode_pc, mode_field)? as i16
    } else {
        0
    };
    // Resource jump tables 7C308/7C328 map 0 to fixed and 1..7 to 8000..E000.
    if !(1..=7).contains(&mode) {
        return descriptor.half(fixed_pc, field).map(|value| value & 0x7FFF);
    }
    let signed = descriptor.half(signed_pc, field)? as i16;
    let unsigned = descriptor.half(unsigned_pc, field)?;
    let level = if signed >= 0x80 {
        0x7F
    } else if signed < 0 {
        0
    } else {
        unsigned
    };
    Ok((level & 0x7FFF) | (0x7000u16.wrapping_add((mode as u16).wrapping_mul(0x1000))))
}
fn write<R, D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
) -> Result<(), Error<R, D::Error>> {
    device
        .write_half(pc, offset, value)
        .map_err(|source| Error::Device { pc, source })
}

/// Failure of SDK reverb-description readback `65A4C` into the actual context.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadbackError<R> {
    /// Actual SDK-global read failed.
    Sdk(R),
    /// Actual context write failed after retaining its completed prefix.
    Context(crate::sound_voice_init::VoiceAccessError),
}
/// Copies the five source fields from the SDK descriptor at `75A80` into the caller's context.
/// The supplied view performs source reads; no shadow context or final snapshot is installed.
pub fn read_reverb<R: Descriptor>(
    sdk: &R,
    context_offset: u32,
    payload: &mut crate::sound_voice_init::VoiceServicePayload<'_>,
) -> Result<(), ReadbackError<R::Error>> {
    for (read_pc, source, store_pc, destination, width) in [
        (0x65A54, 0, 0x65A5C, 4, 4),
        (0x65A60, 8, 0x65A68, 0xC, 4),
        (0x65A6C, 0xC, 0x65A74, 0x10, 4),
        (0x65A78, 4, 0x65A80, 8, 2),
        (0x65A84, 6, 0x65A8C, 0xA, 2),
    ] {
        let value = if width == 4 {
            sdk.word(read_pc, source).map_err(ReadbackError::Sdk)?
        } else {
            u32::from(sdk.half(read_pc, source).map_err(ReadbackError::Sdk)?)
        };
        payload
            .store_context(
                store_pc,
                context_offset.wrapping_add(destination),
                width,
                value,
            )
            .map_err(ReadbackError::Context)?;
    }
    Ok(())
}
