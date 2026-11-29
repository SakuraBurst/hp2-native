//! TPSX frame-table scalar publication and its bounded zero-count consumer.
//!
//! Producer instructions are from `US.GAM` `18190..181C0` (`usgam.o` load bias `F800`).
//! The actual incoming TPSX guest base is an explicit component input. Consumer coverage stops
//! before the table body at `24030`; a nonzero count is therefore an error, not an empty update.

use hp2_potter_static_world::tpsx::TexturePages;

use crate::ActorError;
use crate::engine_globals::Globals;

/// Global word receiving the advanced TPSX table pointer at `181A8`.
pub const TABLE_POINTER_ADDRESS: u32 = 0x0007_CE30;
/// Global word receiving the TPSX frame count at `181B8`.
pub const FRAME_COUNT_ADDRESS: u32 = 0x0007_CE2C;

pub use crate::effect_nodes::Store;

/// One completed scalar consumer load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Read {
    /// Source instruction PC.
    pub pc: u32,
    /// Guest scalar address.
    pub address: u32,
    /// Load width in bytes; always four in this component.
    pub width: u8,
    /// Zero-extended word value.
    pub value: u32,
}

/// Values published by the reached producer instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Publication {
    /// Number of table-data words following the two header words.
    pub data_word_count: u32,
    /// Number of frame records; only zero is supported by [`run_no_work`].
    pub frame_count: u32,
    /// Wrapping guest address immediately after the two header words.
    pub table_pointer: u32,
}

/// Result of the consumer's count-zero branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoWork {
    /// Pointer loaded at `23FE8` even though the count is zero.
    pub table_pointer: u32,
}

fn resource_word(chunk: &[u8], offset: usize, pc: u32) -> Result<u32, ActorError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| ActorError::Range(format!("TPSX word offset overflow at {pc:#x}")))?;
    let bytes = chunk.get(offset..end).ok_or_else(|| {
        ActorError::Range(format!(
            "TPSX word bytes {offset:#x}..{end:#x} missing at {pc:#x}"
        ))
    })?;
    let word: [u8; 4] = bytes
        .try_into()
        .map_err(|_| ActorError::Range(format!("TPSX word width at {pc:#x}")))?;
    Ok(u32::from_le_bytes(word))
}

/// Publishes the two actual TPSX header words in original store order.
///
/// `textures.records_range.end` locates the `18190` data-word count; the following word is the
/// `18198` frame count. The pointer stored first at `181A8` is
/// `guest_base + records_end + 8`, with guest wrapping addition. Both source words are validated
/// before either store, matching the producer's completed-store prefix on malformed input.
pub fn publish(
    globals: &mut Globals,
    chunk: &[u8],
    textures: &TexturePages,
    guest_base: u32,
    mut observe: impl FnMut(Store),
) -> Result<Publication, ActorError> {
    let records_end = textures.records_range.end;
    let data_word_count = resource_word(chunk, records_end, 0x0001_8190)?;
    let count_offset = records_end
        .checked_add(4)
        .ok_or_else(|| ActorError::Range("TPSX frame-count offset overflow at 0x18198".into()))?;
    let frame_count = resource_word(chunk, count_offset, 0x0001_8198)?;
    // The source reloads the live flags before either store, even though they select only
    // the following branch outside this publication component.
    globals.read(0x1819C, 0x7DFE4, 4)?;
    let pointer_offset = records_end
        .checked_add(8)
        .ok_or_else(|| ActorError::Range("TPSX frame-table offset overflow at 0x181A0".into()))?;
    let pointer_offset = u32::try_from(pointer_offset).map_err(|_| {
        ActorError::Range("TPSX frame-table offset does not fit guest word at 0x181A0".into())
    })?;
    let table_pointer = guest_base.wrapping_add(pointer_offset);

    globals.write(0x0001_81A8, TABLE_POINTER_ADDRESS, 4, table_pointer)?;
    observe(Store {
        pc: 0x0001_81A8,
        address: TABLE_POINTER_ADDRESS,
        width: 4,
        value: table_pointer,
    });
    globals.write(0x0001_81B8, FRAME_COUNT_ADDRESS, 4, frame_count)?;
    observe(Store {
        pc: 0x0001_81B8,
        address: FRAME_COUNT_ADDRESS,
        width: 4,
        value: frame_count,
    });

    Ok(Publication {
        data_word_count,
        frame_count,
        table_pointer,
    })
}

/// Publishes the actual resource flag word at `18074/18080` before the texture walk.
/// Other effects between this store and [`publish`] remain the enclosing loader's work.
pub fn publish_flags(
    globals: &mut Globals,
    chunk: &[u8],
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let value = resource_word(chunk, 0, 0x18074)?;
    globals.write(0x18080, 0x7DFE4, 4, value)?;
    observe(Store {
        pc: 0x18080,
        address: 0x7DFE4,
        width: 4,
        value,
    });
    Ok(())
}

/// Executes only the scalar zero-count path `23FDC..24014 -> 24BEC..24C18`.
///
/// The count load at `23FDC` precedes the pointer load at `23FE8` even when the count is zero.
/// A nonzero count returns `Unsupported` before the first table-body load at `24030`. Stack
/// saves/restores have no scalar-owner effects and are outside this bounded component's result.
pub fn run_no_work(globals: &Globals, mut observe: impl FnMut(Read)) -> Result<NoWork, ActorError> {
    let frame_count = globals.read(0x0002_3FDC, FRAME_COUNT_ADDRESS, 4)?;
    observe(Read {
        pc: 0x0002_3FDC,
        address: FRAME_COUNT_ADDRESS,
        width: 4,
        value: frame_count,
    });
    let table_pointer = globals.read(0x0002_3FE8, TABLE_POINTER_ADDRESS, 4)?;
    observe(Read {
        pc: 0x0002_3FE8,
        address: TABLE_POINTER_ADDRESS,
        width: 4,
        value: table_pointer,
    });
    if frame_count != 0 {
        return Err(ActorError::Unsupported {
            what: format!(
                "TPSX frame-table body at 0x24030 with count {frame_count:#x} and pointer {table_pointer:#x}"
            ),
            site: None,
        });
    }
    Ok(NoWork { table_pointer })
}
