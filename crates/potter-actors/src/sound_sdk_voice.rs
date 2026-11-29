//! Native SDK voice-descriptor read `6696C` and pitch conversion `6F63C`.
//!
//! Hardware and SDK globals remain an explicit fallible interface. This module writes the actual
//! voice payload and preserves source-order failure prefixes; it does not seed hardware state.
use crate::sound_voice_init::{VoiceAccessError, VoiceServicePayload};

/// Original immutable pitch tables extracted from `US.GAM` resource data.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct PitchTables {
    pub(crate) semitones: [u16; 12],
    pub(crate) fractions: [u16; 128],
}
impl PitchTables {
    /// Loads only the two source-addressed little-endian tables from the supplied game resource.
    pub fn from_us_gam(bytes: &[u8]) -> Result<Self, PitchError> {
        let mut semitones = [0; 12];
        let mut fractions = [0; 128];
        for (table, address) in [
            (&mut semitones[..], 0x7A7DCu32),
            (&mut fractions[..], 0x7A7F4),
        ] {
            for (index, value) in table.iter_mut().enumerate() {
                let start = usize::try_from(address.wrapping_sub(0xF800))
                    .ok()
                    .and_then(|base| {
                        index
                            .checked_mul(2)
                            .and_then(|offset| base.checked_add(offset))
                    })
                    .ok_or(PitchError::TruncatedTables)?;
                let raw = bytes
                    .get(start..start.saturating_add(2))
                    .and_then(|slice| slice.try_into().ok())
                    .ok_or(PitchError::TruncatedTables)?;
                *value = u16::from_le_bytes(raw);
            }
        }
        Ok(Self {
            semitones,
            fractions,
        })
    }
    /// Executes the reached conversion without guessing inherited registers on unmatched searches.
    pub fn note(&self, base: u16, pitch: u16) -> Result<u32, PitchError> {
        let pitch = u32::from(pitch.min(0x3FFF));
        let mut highest = 0u32;
        for bit in 0u32..14 {
            if pitch & 1u32.wrapping_shl(bit) != 0 {
                highest = bit;
            }
        }
        let normalized = pitch.wrapping_shl(15u32.wrapping_sub(highest)) & 0xFFFF;
        let (note, divisor) = self
            .semitones
            .iter()
            .enumerate()
            .rev()
            .find(|(_, value)| normalized >= u32::from(**value))
            .ok_or(PitchError::InheritedNoteIndex { pc: 0x6F6C8 })?;
        let divisor = u32::from(*divisor);
        let quotient = normalized
            .wrapping_shl(15)
            .checked_div(divisor)
            .ok_or(PitchError::DivideByZero { pc: 0x6F6EC })?
            & 0xFFFF;
        let fraction = self
            .fractions
            .iter()
            .enumerate()
            .rev()
            .find(|(_, value)| quotient >= u32::from(**value))
            .map(|(index, _)| index)
            .ok_or(PitchError::InheritedFractionIndex { pc: 0x6F72C })?;
        let note = u32::try_from(note).map_err(|_| PitchError::TruncatedTables)?;
        let fraction = u32::try_from(fraction).map_err(|_| PitchError::TruncatedTables)?;
        let fraction = u32::from(base & 0xFF).wrapping_add(fraction.wrapping_add(1)) & 0xFFFF;
        let note = u32::from(base >> 8)
            .wrapping_add(highest.wrapping_sub(12).wrapping_mul(12))
            .wrapping_add(note)
            .wrapping_add(fraction >> 7);
        Ok(((note & 0xFFFF) << 8) | (fraction & 0x7E))
    }
}
/// Failure in the bounded pitch conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PitchError {
    /// Resource does not contain both complete source tables.
    TruncatedTables,
    /// No table match assigned `$t2`; the incoming register is outside this component's inputs.
    InheritedNoteIndex {
        /// First consuming instruction.
        pc: u32,
    },
    /// No table match assigned `$t1`; its incoming value is not guessed.
    InheritedFractionIndex {
        /// First consuming instruction.
        pc: u32,
    },
    /// The original division selected its `break 7` path.
    DivideByZero {
        /// Original trap instruction.
        pc: u32,
    },
}
/// Required actual hardware/SDK reads, with their original read instructions.
pub trait Registers {
    /// Backend-specific read failure.
    type Error;
    /// Reads an SPU halfword at an offset from the source's register base.
    fn spu_half(&mut self, offset: u32, pc: u32) -> Result<u16, Self::Error>;
    /// Reads one halfword from SDK pitch-base table `75A98`.
    fn pitch_base(&mut self, voice: u32, pc: u32) -> Result<u16, Self::Error>;
    /// Reads SDK address shift `7A4C4`.
    fn address_shift(&mut self, pc: u32) -> Result<u32, Self::Error>;
}
/// First missing input or failed read/store, after retaining every completed payload store.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Invalid payload access.
    Voice(VoiceAccessError),
    /// The voice bitmask has no reaching writer.
    MissingMask,
    /// Required backend read failed.
    Registers(E),
    /// Pitch conversion needs an unavailable input or traps.
    Pitch(PitchError),
}
/// Executes `6696C` on the exact node passed by the voice constructor.
/// Returns the selected hardware voice, or `None` when no low-24 mask bit was set.
pub fn read_voice<R: Registers>(
    index: usize,
    payload: &mut VoiceServicePayload<'_>,
    registers: &mut R,
    tables: &PitchTables,
) -> Result<Option<u32>, Error<R::Error>> {
    let node = payload
        .voices()
        .get(index)
        .ok_or(Error::Voice(VoiceAccessError::InvalidIndex { index }))?;
    let mask = node.word(0x14).flatten().ok_or(Error::MissingMask)?;
    let Some(voice) = (0u32..24).find(|bit| mask & 1u32.wrapping_shl(*bit) != 0) else {
        return Ok(None);
    };
    let base = voice.wrapping_mul(16);
    let left = registers
        .spu_half(base, 0x669D4)
        .map_err(Error::Registers)?;
    let right = registers
        .spu_half(base.wrapping_add(2), 0x669D8)
        .map_err(Error::Registers)?;
    let (left, left_mode) = volume(left);
    let (right, right_mode) = volume(right);
    let mut store = |pc, offset, width, value| {
        payload
            .store_voice(index, pc, offset, width, value)
            .map_err(Error::Voice)
    };
    let (pc, left) = signed_volume(left, 0x66BA0, 0x66B9C);
    store(pc, 0x1C, 2, left)?;
    let (pc, right) = signed_volume(right, 0x66BC0, 0x66BBC);
    store(pc, 0x1E, 2, right)?;
    store(0x66BC4, 0x22, 2, right_mode)?;
    store(0x66BD4, 0x20, 2, left_mode)?;
    let left = registers
        .spu_half(0x200u32.wrapping_add(voice.wrapping_mul(4)), 0x66BDC)
        .map_err(Error::Registers)?;
    store(0x66BE4, 0x24, 2, u32::from(left))?;
    let right = registers
        .spu_half(0x202u32.wrapping_add(voice.wrapping_mul(4)), 0x66BE8)
        .map_err(Error::Registers)?;
    store(0x66BF0, 0x26, 2, u32::from(right))?;
    let pitch = registers
        .spu_half(base.wrapping_add(4), 0x66BFC)
        .map_err(Error::Registers)?;
    store(0x66C04, 0x28, 2, u32::from(pitch))?;
    let pitch_base = registers
        .pitch_base(voice, 0x66C14)
        .map_err(Error::Registers)?;
    let note = tables.note(pitch_base, pitch).map_err(Error::Pitch)?;
    if (note as i32) < 0 {
        store(0x66C38, 0x2A, 2, 0)?;
    } else {
        store(0x66C34, 0x2A, 2, note)?;
    }
    let pitch_base = registers
        .pitch_base(voice, 0x66C48)
        .map_err(Error::Registers)?;
    store(0x66C50, 0x2C, 2, u32::from(pitch_base))?;
    let shift = registers.address_shift(0x66C60).map_err(Error::Registers)?;
    let envelope = registers
        .spu_half(base.wrapping_add(0xC), 0x66C68)
        .map_err(Error::Registers)?;
    store(0x66C70, 0x2E, 2, u32::from(envelope))?;
    let start = registers
        .spu_half(base.wrapping_add(6), 0x66C74)
        .map_err(Error::Registers)?;
    store(0x66C80, 0x30, 4, u32::from(start).wrapping_shl(shift & 31))?;
    let repeat = registers
        .spu_half(base.wrapping_add(0xE), 0x66C84)
        .map_err(Error::Registers)?;
    store(0x66C90, 0x34, 4, u32::from(repeat).wrapping_shl(shift & 31))?;
    let adsr1 = registers
        .spu_half(base.wrapping_add(8), 0x66C94)
        .map_err(Error::Registers)?;
    let adsr2 = registers
        .spu_half(base.wrapping_add(0xA), 0x66C98)
        .map_err(Error::Registers)?;
    store(0x66CAC, 0x38, 4, if adsr1 & 0x8000 != 0 { 5 } else { 1 })?;
    store(
        0x66CE4,
        0x3C,
        4,
        match adsr2 & 0xE000 {
            0xC000 => 7,
            0x8000 => 5,
            0x4000 => 3,
            _ => 1,
        },
    )?;
    store(0x66CF8, 0x40, 4, if adsr2 & 0x20 != 0 { 7 } else { 3 })?;
    for (pc, offset, value) in [
        (0x66D04, 0x44, (adsr1 >> 8) & 0x3F),
        (0x66D10, 0x46, (adsr1 >> 4) & 0xF),
        (0x66D1C, 0x48, (adsr2 >> 6) & 0x7F),
        (0x66D24, 0x4A, adsr2 & 0x1F),
        (0x66D2C, 0x4C, adsr1 & 0xF),
        (0x66D30, 0x4E, adsr1),
        (0x66D34, 0x50, adsr2),
    ] {
        store(pc, offset, 2, u32::from(value))?;
    }
    Ok(Some(voice))
}
fn volume(value: u16) -> (u16, u32) {
    if value & 0x8000 == 0 {
        return (value, 0);
    }
    let mode = match value & 0xF000 {
        0x8000 => 1,
        0x9000 => 2,
        0xA000 => 3,
        0xB000 => 4,
        0xC000 => 5,
        0xD000 => 6,
        _ => 7,
    };
    (value & 0xFFF, mode)
}
fn signed_volume(value: u16, positive_pc: u32, negative_pc: u32) -> (u32, u32) {
    if value < 0x4000 {
        (positive_pc, u32::from(value))
    } else {
        (negative_pc, u32::from(value).wrapping_sub(0x8000))
    }
}
