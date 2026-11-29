//! Source-ordered TPSX phase `18054..1825C` on one physical owner.
//!
//! Allocation, archive reads, RLE decoding and GPU work remain explicit nested operations. The
//! rectangle index addresses the caller's original template copied from `7CCD8` to CPU stack+20.
//! This kernel owns no resource copy and does not substitute the immutable host parser for calls.

use crate::ActorError;

/// Nested operation selected by the actual TPSX source path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `107EC` with the unmodified caller chunk length.
    Allocate {
        /// Source JAL instruction.
        pc: u32,
        /// Original allocation size.
        bytes: u32,
    },
    /// Physical `10CF4` into the actual allocated address.
    Read {
        /// Source JAL instruction.
        pc: u32,
        /// Actual allocation base.
        destination: u32,
        /// Original read length.
        bytes: u32,
    },
    /// `17454`; its returned physical output pointer is consumed by the upload loop.
    Decode {
        /// Source JAL instruction.
        pc: u32,
        /// Advanced resource cursor.
        source: u32,
        /// Actual number of pages.
        pages: u32,
    },
    /// `5E5DC(0)`; no guessed timing or implicit completion is supplied here.
    DrawSync {
        /// Source JAL instruction; mode is always zero.
        pc: u32,
    },
    /// `5E888` with the corresponding caller-stack rectangle and actual pixel pointer.
    LoadImage {
        /// Source JAL instruction.
        pc: u32,
        /// Index into the caller's actual rectangle template.
        rectangle_index: u32,
        /// Actual source address for this page.
        pixels: u32,
    },
    /// `10844` receives the compressed/raw data cursor, not the original chunk allocation base.
    Rollback {
        /// Source JAL instruction.
        pc: u32,
        /// Original saved data cursor.
        pointer: u32,
    },
}

impl Call {
    /// Source JAL PC.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Allocate { pc, .. }
            | Self::Read { pc, .. }
            | Self::Decode { pc, .. }
            | Self::DrawSync { pc }
            | Self::LoadImage { pc, .. }
            | Self::Rollback { pc, .. } => pc,
        }
    }
}

/// Actual memory and nested-service owner; writes complete before returning success.
pub trait Owner {
    /// Source LBU, preserving missing-byte failures.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Source LW, preserving alignment, validity and aliases.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Source SW.
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
    /// Executes a real callee or fails. Allocation and Decode require their actual return word.
    fn call(&mut self, call: Call) -> Result<Option<u32>, ActorError>;
}

/// Completed source endpoint and physical allocation/cursor coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Actual 107EC return value.
    pub allocation: u32,
    /// Record pointer published at 180D0.
    pub records: u32,
    /// Page count loaded at 180BC and retained across all nested calls.
    pub pages: u32,
    /// Actual pixels before the first page upload.
    pub pixels: u32,
    /// Exact pointer passed to 10844.
    pub rollback: u32,
    /// Next loader-loop instruction.
    pub next_pc: u32,
}

fn actual_return(owner: &mut impl Owner, call: Call) -> Result<u32, ActorError> {
    owner
        .call(call)?
        .ok_or_else(|| ActorError::Range(format!("TPSX missing call return at {:#X}", call.pc())))
}

/// Executes the phase once. `upload_budget` is a finite host guard, not a source page limit.
/// An exhausted guard retains the prior source prefix; it never produces a successful rollback.
pub fn execute(
    owner: &mut impl Owner,
    chunk_len: u32,
    upload_budget: usize,
) -> Result<Report, ActorError> {
    owner.write32(0x18058, 0x7DFF4, 0)?;
    let allocation = actual_return(
        owner,
        Call::Allocate {
            pc: 0x1805C,
            bytes: chunk_len,
        },
    )?;
    owner.call(Call::Read {
        pc: 0x1806C,
        destination: allocation,
        bytes: chunk_len,
    })?;
    let flags = owner.read32(0x18074, allocation)?;
    owner.write32(0x18080, 0x7DFE4, flags)?;
    let mut cursor = allocation.wrapping_add(4);
    if flags & 0x14 != 0 {
        cursor = cursor.wrapping_add(if flags & 4 != 0 { 0x20 } else { 0x40 });
        let word = owner.read32(0x180A4, cursor)?;
        cursor = cursor.wrapping_add(0x804);
        owner.write32(0x180B0, 0x7E000, word)?;
    }
    let record_count = owner.read32(0x180B4, cursor)?;
    cursor = cursor.wrapping_add(4);
    let pages = owner.read32(0x180BC, cursor)?;
    let state = owner.read32(0x180C4, 0x7DBB8)?;
    cursor = cursor.wrapping_add(4);
    let records = cursor;
    owner.write32(0x180D0, 0x80358, records)?;
    cursor = cursor.wrapping_add(record_count.wrapping_mul(12));
    owner.write32(0x180EC, 0x7F27C, record_count.wrapping_sub(16))?;
    font_coordinates(owner, state)?;
    let data_words = owner.read32(0x18190, cursor)?;
    cursor = cursor.wrapping_add(4);
    let frames = owner.read32(0x18198, cursor)?;
    let flags = owner.read32(0x1819C, 0x7DFE4)?;
    cursor = cursor.wrapping_add(4);
    owner.write32(0x181A8, 0x7CE30, cursor)?;
    owner.write32(0x181B8, 0x7CE2C, frames)?;
    cursor = cursor.wrapping_add(data_words.wrapping_mul(4));
    if flags & 8 != 0 {
        // Five actual delay-slot increments, including the final untaken BNEZ.
        cursor = cursor.wrapping_add(5 * 0xC00);
    } else {
        owner.write32(0x181E4, 0x7DBFC, 0)?;
    }
    let flags = owner.read32(0x181E8, 0x7DFE4)?;
    let pixels = if flags & 2 != 0 {
        actual_return(
            owner,
            Call::Decode {
                pc: 0x181FC,
                source: cursor,
                pages,
            },
        )?
    } else {
        cursor
    };
    let mut current_pixels = pixels;
    for index in 0..pages {
        if u64::from(index) >= upload_budget as u64 {
            return Err(ActorError::Range(
                "TPSX upload budget exhausted at 18220".into(),
            ));
        }
        owner.call(Call::DrawSync { pc: 0x18220 })?;
        owner.call(Call::LoadImage {
            pc: 0x1822C,
            rectangle_index: index,
            pixels: current_pixels,
        })?;
        current_pixels = current_pixels.wrapping_add(0x20000);
        owner.call(Call::DrawSync { pc: 0x18238 })?;
    }
    owner.call(Call::Rollback {
        pc: 0x18250,
        pointer: cursor,
    })?;
    Ok(Report {
        allocation,
        records,
        pages,
        pixels,
        rollback: cursor,
        next_pc: 0x179B4,
    })
}

fn font_coordinates(owner: &mut impl Owner, state: u32) -> Result<(), ActorError> {
    if matches!(state, 8 | 1 | 4 | 10 | 5 | 11 | 6) {
        let again = owner.read32(0x18138, 0x7DBB8)?;
        owner.write32(0x18150, 0x7DCD8, if again == 9 { 0x3D0 } else { 0x2D0 })?;
        owner.write32(0x18158, 0x7DCDC, 0)
    } else if state == 9 {
        owner.write32(0x18150, 0x7DCD8, 0x3D0)?;
        owner.write32(0x18158, 0x7DCDC, 0)
    } else {
        let flag = owner.read8(0x18168, 0x7F1DC)?;
        owner.write32(0x18180, 0x7DCD8, if flag == 0 { 0x3D0 } else { 0x2D0 })?;
        owner.write32(0x1818C, 0x7DCDC, 0x100)
    }
}
