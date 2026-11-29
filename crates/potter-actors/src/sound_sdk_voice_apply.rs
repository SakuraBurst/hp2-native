//! Native `SpuSetVoiceAttr` `66F2C` and voice-status read `664CC`.
//!
//! Attribute and output pointers are fallible borrowed views. SPU registers, SDK pitch bases and
//! transfer globals remain in their existing owners; no SDK, voice or hardware snapshot is made.
use crate::sound_sdk_control::Device;
use crate::sound_sdk_transfer::{Error as TransferError, SdkTransfer};
use crate::sound_sdk_voice::{PitchError, PitchTables};

/// Source-addressed reads from the attribute payload passed at actual voice node `+0x14`.
pub trait Attr {
    /// Attribute-view access failure.
    type Error;
    /// Reads an unsigned halfword at a payload offset and original instruction.
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Reads a word at a payload offset and original instruction.
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error>;
}

/// Required access to the existing SDK pitch-base array at original address `75A98`.
pub trait Globals {
    /// SDK-owner access failure.
    type Error;
    /// Reads one pitch-base halfword by its original address.
    fn half(&self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Writes one pitch-base halfword by its original address.
    fn store_half(&mut self, pc: u32, address: u32, value: u16) -> Result<(), Self::Error>;
}

/// First failed source access, retaining every completed global/device write.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<A, G, D> {
    /// Attribute payload read failed.
    Attr(A),
    /// Actual SDK pitch-base owner rejected an access.
    Global {
        /// Original instruction.
        pc: u32,
        /// Original SDK address.
        address: u32,
        /// Owner failure.
        source: G,
    },
    /// Actual SPU register access failed.
    Device {
        /// Original instruction.
        pc: u32,
        /// Offset from the SPU register base.
        offset: u32,
        /// Device failure.
        source: D,
    },
    /// Existing transfer owner could not execute `6E978` address conversion.
    Transfer(TransferError),
    /// Source pitch tables were not complete.
    Pitch(PitchError),
}

/// Error from the three independently borrowed attribute, SDK and device owners.
pub type ApplyError<A, G, D> =
    Error<<A as Attr>::Error, <G as Globals>::Error, <D as Device>::Error>;

/// Executes all 24 source mask iterations and returns the original constant one.
/// A zero attribute mask selects every attribute; bits above the low 24 select no voice.
pub fn apply<A: Attr, G: Globals, D: Device>(
    attributes: &A,
    globals: &mut G,
    transfer: &SdkTransfer,
    pitch: &PitchTables,
    device: &mut D,
) -> Result<u32, ApplyError<A, G, D>> {
    let attributes_mask = attributes.word(0x66F54, 4).map_err(Error::Attr)?;
    let all = attributes_mask == 0;
    for voice in 0u32..24 {
        let voice_mask = attributes.word(0x66F68, 0).map_err(Error::Attr)?;
        if voice_mask & 1u32.wrapping_shl(voice) == 0 {
            continue;
        }
        let selected = |bit| all || attributes_mask & bit != 0;
        let base = voice.wrapping_mul(16);
        if selected(0x10) {
            let value = attributes.half(0x66F9C, 0x14).map_err(Error::Attr)?;
            write(device, 0x66FA4, base.wrapping_add(4), value)?;
        }
        let pitch_address = 0x75A98u32.wrapping_add(voice.wrapping_mul(2));
        if selected(0x40) {
            let value = attributes.half(0x66FB8, 0x18).map_err(Error::Attr)?;
            globals
                .store_half(0x66FC0, pitch_address, value)
                .map_err(|source| Error::Global {
                    pc: 0x66FC0,
                    address: pitch_address,
                    source,
                })?;
        }
        if selected(0x20) {
            let base_note =
                globals
                    .half(0x66FD4, pitch_address)
                    .map_err(|source| Error::Global {
                        pc: 0x66FD4,
                        address: pitch_address,
                        source,
                    })?;
            let note = attributes.half(0x66FD8, 0x16).map_err(Error::Attr)?;
            let value = pitch_6f56c(pitch, base_note, note).map_err(Error::Pitch)?;
            write(device, 0x67000, base.wrapping_add(4), value)?;
        }
        if selected(1) {
            let value = volume(attributes, all, attributes_mask, false).map_err(Error::Attr)?;
            write(device, 0x670E0, base, value)?;
        }
        if selected(2) {
            let value = volume(attributes, all, attributes_mask, true).map_err(Error::Attr)?;
            write(device, 0x671C0, base.wrapping_add(2), value)?;
        }
        if selected(0x80) {
            let address = attributes.word(0x671D4, 0x1C).map_err(Error::Attr)?;
            let value = address_units(transfer, address).map_err(Error::Transfer)?;
            write(device, 0x6EA10, base.wrapping_add(6), value)?;
        }
        if selected(0x10000) {
            let address = attributes.word(0x671F4, 0x20).map_err(Error::Attr)?;
            let value = address_units(transfer, address).map_err(Error::Transfer)?;
            write(device, 0x6EA10, base.wrapping_add(0xE), value)?;
        }
        if selected(0x20000) {
            let value = attributes.half(0x67220, 0x3A).map_err(Error::Attr)?;
            write(device, 0x67228, base.wrapping_add(8), value)?;
        }
        if selected(0x40000) {
            let value = attributes.half(0x6724C, 0x3C).map_err(Error::Attr)?;
            write(device, 0x67254, base.wrapping_add(0xA), value)?;
        }
        if selected(0x800) {
            let rate = attributes
                .half(0x67268, 0x30)
                .map_err(Error::Attr)?
                .min(0x7F);
            let mode = if selected(0x100) {
                if attributes.word(0x67294, 0x24).map_err(Error::Attr)? == 5 {
                    0x80
                } else {
                    0
                }
            } else {
                0
            };
            let offset = base.wrapping_add(8);
            let old = read(device, 0x672B8, offset)?;
            write(device, 0x672D0, offset, (old & 0xFF) | ((rate | mode) << 8))?;
        }
        if selected(0x1000) {
            let rate = attributes
                .half(0x672E4, 0x32)
                .map_err(Error::Attr)?
                .min(0xF);
            let offset = base.wrapping_add(8);
            let old = read(device, 0x6730C, offset)?;
            write(device, 0x6731C, offset, (old & 0xFF0F) | (rate << 4))?;
        }
        if selected(0x2000) {
            let rate = attributes
                .half(0x67330, 0x34)
                .map_err(Error::Attr)?
                .min(0x7F);
            let mode = if selected(0x200) {
                match attributes.word(0x6735C, 0x28).map_err(Error::Attr)? {
                    1 => 0,
                    5 => 0x200,
                    7 => 0x300,
                    _ => 0x100,
                }
            } else {
                0x100
            };
            let offset = base.wrapping_add(0xA);
            let old = read(device, 0x673BC, offset)?;
            write(device, 0x673D4, offset, (old & 0x3F) | ((rate | mode) << 6))?;
        }
        if selected(0x4000) {
            let rate = attributes
                .half(0x673E8, 0x36)
                .map_err(Error::Attr)?
                .min(0x1F);
            let mode =
                if selected(0x400) && attributes.word(0x67414, 0x2C).map_err(Error::Attr)? == 7 {
                    0x20
                } else {
                    0
                };
            let offset = base.wrapping_add(0xA);
            let old = read(device, 0x67440, offset)?;
            write(device, 0x67450, offset, (old & 0xFFC0) | rate | mode)?;
        }
        if selected(0x8000) {
            let level = attributes
                .half(0x67464, 0x38)
                .map_err(Error::Attr)?
                .min(0xF);
            let offset = base.wrapping_add(8);
            let old = read(device, 0x6748C, offset)?;
            write(device, 0x6749C, offset, (old & 0xFFF0) | level)?;
        }
    }
    Ok(1)
}

fn volume<A: Attr>(attributes: &A, all: bool, mask: u32, right: bool) -> Result<u16, A::Error> {
    let (value_pc, value_offset, mode_bit, mode_pc, mode_offset, signed_pc) = if right {
        (0x670F4, 0xA, 8, 0x67110, 0xE, 0x67184)
    } else {
        (0x67014, 8, 4, 0x67030, 0xC, 0x670A4)
    };
    let raw = attributes.half(value_pc, value_offset)?;
    if !all && mask & mode_bit == 0 {
        return Ok(raw & 0x7FFF);
    }
    let mode = attributes.half(mode_pc, mode_offset)?.wrapping_sub(1) as i16;
    if !(0..7).contains(&mode) {
        return Ok(raw & 0x7FFF);
    }
    let signed = attributes.half(signed_pc, value_offset)? as i16;
    let level = if signed >= 0x80 {
        0x7F
    } else if signed < 0 {
        0
    } else {
        raw
    };
    Ok((level & 0x7FFF) | (0x8000u16.wrapping_add((mode as u16).wrapping_mul(0x1000))))
}

fn address_units(transfer: &SdkTransfer, address: u32) -> Result<u16, TransferError> {
    Ok(transfer
        .rounded_address(address)?
        .wrapping_shr(transfer.word(0x10)? & 31) as u16)
}

fn pitch_6f56c(tables: &PitchTables, base: u16, note: u16) -> Result<u16, PitchError> {
    let sum = u32::from(base & 0xFF).wrapping_add(u32::from(note & 0xFF)) & 0xFFFF;
    let semitone = (i32::from(note >> 8))
        .wrapping_add((sum >> 7) as i32)
        .wrapping_sub(i32::from(base >> 8)) as i16;
    let semitone = i32::from(semitone);
    let octave = semitone / 12;
    let mut remainder = semitone.wrapping_sub(octave.wrapping_mul(12));
    let octave = if remainder < 0 {
        remainder = remainder.wrapping_add(12);
        octave.wrapping_sub(3)
    } else {
        octave.wrapping_sub(2)
    };
    let semitone = tables
        .semitones
        .get(remainder as usize)
        .copied()
        .ok_or(PitchError::TruncatedTables)?;
    let fraction = tables
        .fractions
        .get((sum & 0x7F) as usize)
        .copied()
        .ok_or(PitchError::TruncatedTables)?;
    let product = u32::from(semitone).wrapping_mul(u32::from(fraction));
    let high = (product as i32) >> 16;
    let octave = octave as i16;
    if octave >= 0 {
        return Ok(0x3FFF);
    }
    let shift = (-i32::from(octave)) as u32;
    let rounded = (high as u32).wrapping_add(1u32.wrapping_shl(shift.wrapping_sub(1)));
    Ok(rounded.wrapping_shr(shift) as u16)
}

fn read<A, G, D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
) -> Result<u16, Error<A, G, D::Error>> {
    device
        .read_half(pc, offset)
        .map_err(|source| Error::Device { pc, offset, source })
}

fn write<A, G, D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
) -> Result<(), Error<A, G, D::Error>> {
    device
        .write_half(pc, offset, value)
        .map_err(|source| Error::Device { pc, offset, source })
}

/// Caller-owned halfword destination for `664CC`; the helper does not retain a pointer.
pub trait StatusOutput {
    /// Output-store failure.
    type Error;
    /// Completes the original delay-slot halfword store.
    fn store_half(&mut self, pc: u32, value: u16) -> Result<(), Self::Error>;
}

/// Failure of the status register read or caller-output store.
#[derive(Debug, PartialEq, Eq)]
pub enum StatusError<D, O> {
    /// Actual SPU register read failed.
    Device {
        /// Original instruction.
        pc: u32,
        /// Offset from the SPU register base.
        offset: u32,
        /// Device failure.
        source: D,
    },
    /// Caller-owned output store failed after the completed register read.
    Output(O),
}

/// Executes `664CC`, including the `664E4` delay-slot store, for the source voice argument.
pub fn status<D: Device, O: StatusOutput>(
    voice: u32,
    device: &mut D,
    output: &mut O,
) -> Result<u16, StatusError<D::Error, O::Error>> {
    let offset = voice.wrapping_mul(16).wrapping_add(0xC);
    let value = device
        .read_half(0x664DC, offset)
        .map_err(|source| StatusError::Device {
            pc: 0x664DC,
            offset,
            source,
        })?;
    output
        .store_half(0x664E4, value)
        .map_err(StatusError::Output)?;
    Ok(value)
}
