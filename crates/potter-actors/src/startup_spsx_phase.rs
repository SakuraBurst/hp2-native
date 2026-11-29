//! Generic source kernel for the SPSX loader phase `17ED4..18048` (`US.GAM` bias `F800`).
//!
//! The owner supplies the actual allocation, physical read, registration, ordinary-load and
//! rollback boundaries. This module reads only source-reached words and owns no resource copy.

use crate::ActorError;

const PROGRESS: u32 = 0x0007_DFF4;
const FLAGS: u32 = 0x0007_DFE8;

/// Typed nested operations reached by the SPSX phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Scene allocator `107EC(chunk_len)`.
    Allocate107EC {
        /// Source `jal` PC.
        pc: u32,
        /// Unmodified chunk byte count from the caller stack.
        bytes: u32,
    },
    /// Physical resource reader `10CF4(destination, chunk_len)`.
    Read10CF4 {
        /// Source `jal` PC.
        pc: u32,
        /// Allocation returned by `107EC`.
        destination: u32,
        /// Unmodified chunk byte count from the caller stack.
        bytes: u32,
    },
    /// Relocation-zone registration `52758(count, size_word_pointer)`.
    RegisterZone52758 {
        /// Source `jal` PC.
        pc: u32,
        /// Relocation count read at `17F74`.
        count: u32,
        /// Pointer to the size word, advanced by the branch delay slot at `17F80`.
        pointer: u32,
    },
    /// Mode-1 table registration `52A58(count, count_word_pointer)`.
    RegisterMode1_52A58 {
        /// Source `jal` PC.
        pc: u32,
        /// Auxiliary count read at `17FB0`.
        count: u32,
        /// Pointer to the count word itself.
        pointer: u32,
    },
    /// Ordinary sample registration/loading `52A84`.
    LoadOrdinary52A84 {
        /// Source `jal` PC.
        pc: u32,
        /// Primary count, or the source-transformed secondary count.
        count: u32,
        /// Descriptor base saved before the optional layout tables.
        descriptors: u32,
        /// Sample-data byte count read immediately before the call.
        bytes: u32,
        /// Sample-data pointer immediately after its size word.
        samples: u32,
        /// Original fifth argument stored at `sp+0x10`: one or two.
        slot: u32,
    },
    /// Allocator rollback `10844(saved_primary_sample_pointer)`.
    Rollback10844 {
        /// Source `jal` PC.
        pc: u32,
        /// `s5` saved from the cursor by the delay slot at `1801C`.
        pointer: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Allocate107EC { pc, .. }
            | Self::Read10CF4 { pc, .. }
            | Self::RegisterZone52758 { pc, .. }
            | Self::RegisterMode1_52A58 { pc, .. }
            | Self::LoadOrdinary52A84 { pc, .. }
            | Self::Rollback10844 { pc, .. } => pc,
        }
    }
}

/// Actual scalar storage and nested services used by the phase.
pub trait Owner {
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Executes a little-endian word store at `pc` to `address`.
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
    /// Executes one nested call. Allocation and ordinary loading must return `Some(actual_v0)`;
    /// calls whose return is not consumed by this phase may return `None`.
    fn call(&mut self, call: Call) -> Result<Option<u32>, ActorError>;
}

fn consumed_return(value: Option<u32>, pc: u32) -> Result<u32, ActorError> {
    value.ok_or_else(|| ActorError::Range(format!("SPSX missing call return at {pc:#X}")))
}

/// Completed phase results whose values are observed rather than inferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Actual `107EC` result used as the resource base.
    pub allocation_base: u32,
    /// Primary sample-data pointer passed to `10844`, not the allocation base.
    pub rollback_pointer: u32,
    /// Actual primary (index zero) and secondary (index one) `52A84` returns.
    /// `None` denotes a source-skipped call; `Some(0)` is a completed zero return.
    pub ordinary_returns: [Option<u32>; 2],
}

/// Executes `17ED4..18048` in source order, including delay-slot cursor updates.
///
/// Flags are reloaded at `17F60`, `17F9C` and `1800C`, so callee mutations remain visible. Every
/// pointer addition and table-length calculation wraps as a MIPS word. An error returns directly
/// from its owner operation with only the completed prefix applied; terminal/retry state belongs
/// to the caller.
pub fn execute(owner: &mut impl Owner, chunk_len: u32) -> Result<Report, ActorError> {
    owner.write32(0x0001_7ED8, PROGRESS, 0)?;
    let allocation_base = consumed_return(
        owner.call(Call::Allocate107EC {
            pc: 0x0001_7EDC,
            bytes: chunk_len,
        })?,
        0x0001_7EDC,
    )?;
    owner.call(Call::Read10CF4 {
        pc: 0x0001_7EEC,
        destination: allocation_base,
        bytes: chunk_len,
    })?;

    let original_flags = owner.read32(0x0001_7EF4, allocation_base)?;
    let mut cursor = allocation_base.wrapping_add(4);
    owner.write32(0x0001_7EFC, FLAGS, original_flags)?;

    let primary_count = owner.read32(0x0001_7F00, cursor)?;
    cursor = cursor.wrapping_add(4);
    let primary_descriptors = cursor;
    let primary_table_bytes = primary_count
        .wrapping_shl(2)
        .wrapping_add(primary_count)
        .wrapping_shl(2);
    cursor = cursor.wrapping_add(primary_table_bytes);

    let secondary = if original_flags & 1 != 0 {
        let mut secondary_count = owner.read32(0x0001_7F28, cursor)?;
        cursor = cursor.wrapping_add(4);
        let secondary_descriptors = cursor;
        cursor = cursor.wrapping_add(secondary_count);
        if original_flags & 0x10 != 0 {
            let high = ((u64::from(secondary_count).wrapping_mul(0xCCCC_CCCDu64)) >> 32) as u32;
            secondary_count = high >> 4;
        }
        if original_flags & 2 != 0 {
            cursor = cursor.wrapping_add(4);
        }
        Some((secondary_count, secondary_descriptors))
    } else {
        None
    };

    if owner.read32(0x0001_7F60, FLAGS)? & 8 != 0 {
        let count = owner.read32(0x0001_7F74, cursor)?;
        if count != 0 {
            cursor = cursor.wrapping_add(4);
            let bytes = owner.read32(0x0001_7F88, cursor)?;
            owner.call(Call::RegisterZone52758 {
                pc: 0x0001_7F8C,
                count,
                pointer: cursor,
            })?;
            cursor = cursor.wrapping_add(4).wrapping_add(bytes);
        } else {
            cursor = cursor.wrapping_add(4);
        }
    }

    if owner.read32(0x0001_7F9C, FLAGS)? & 4 != 0 {
        let count = owner.read32(0x0001_7FB0, cursor)?;
        if count != 0 {
            owner.call(Call::RegisterMode1_52A58 {
                pc: 0x0001_7FC0,
                count,
                pointer: cursor,
            })?;
            cursor = cursor.wrapping_add(8).wrapping_add(count.wrapping_shl(4));
        }
    }

    let mut primary_return = None;
    let primary_bytes = if primary_count != 0 {
        let bytes = owner.read32(0x0001_7FDC, cursor)?;
        cursor = cursor.wrapping_add(4);
        primary_return = Some(consumed_return(
            owner.call(Call::LoadOrdinary52A84 {
                pc: 0x0001_7FF4,
                count: primary_count,
                descriptors: primary_descriptors,
                bytes,
                samples: cursor,
                slot: 1,
            })?,
            0x0001_7FF4,
        )?);
        bytes
    } else {
        let bytes = owner.read32(0x0001_8004, cursor)?;
        cursor = cursor.wrapping_add(4);
        bytes
    };

    let live_flags = owner.read32(0x0001_800C, FLAGS)?;
    let rollback_pointer = cursor;
    let mut secondary_return = None;
    if live_flags & 1 != 0 {
        let (secondary_count, secondary_descriptors) =
            secondary.ok_or_else(|| ActorError::Unsupported {
                what: "SPSX secondary arguments at 0x18024: original flag1 skipped their producers"
                    .into(),
                site: None,
            })?;
        cursor = cursor.wrapping_add(primary_bytes);
        let bytes = owner.read32(0x0001_8030, cursor)?;
        secondary_return = Some(consumed_return(
            owner.call(Call::LoadOrdinary52A84 {
                pc: 0x0001_803C,
                count: secondary_count,
                descriptors: secondary_descriptors,
                bytes,
                samples: cursor.wrapping_add(4),
                slot: 2,
            })?,
            0x0001_803C,
        )?);
    }
    owner.call(Call::Rollback10844 {
        pc: 0x0001_8044,
        pointer: rollback_pointer,
    })?;

    Ok(Report {
        allocation_base,
        rollback_pointer,
        ordinary_returns: [primary_return, secondary_return],
    })
}
