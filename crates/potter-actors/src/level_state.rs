//! Resource-derived level initialization, initial-global storage and the two owned-ID allocators.
//!
//! `fn_00016B9C` derives the initial counters and level-flag base from the executable table at
//! `0x0006FE08`; observed checkpoint counters are not inputs. The current state/level/progress and
//! any already-written progress bits remain explicit caller inputs. State 3 clears all three halfwords;
//! state 2 preserves an unmatched old base. Other states preserve the complete prior snapshot.
//! Integrated construction additionally owns one physical current/saved memory: interaction bytes,
//! progress flags and property 156 are typed aliases of its current words. Legacy sparse construction
//! remains available for older component tests. Neither mode is a savegame or complete progress system.

use std::collections::BTreeMap;
use std::fmt;

use hp2_potter_static_world::{Executable, WorldError};

/// Runtime address of the four-byte records consumed by `fn_00016B9C`.
pub const PROGRESS_TABLE_ADDRESS: u32 = 0x0006_FE08;
/// Entry of the table-driven initialization.
pub const PROGRESS_INIT_PC: u32 = 0x0001_6B9C;
/// Entry of `fn_00016DB8`, the progress-bit reader.
pub const PROGRESS_READ_PC: u32 = 0x0001_6DB8;
/// Entry of `fn_00016C94`, the progress-bit writer.
pub const PROGRESS_WRITE_PC: u32 = 0x0001_6C94;
/// Return site reached with preserved halfwords when initialization does not overwrite them.
pub const PROGRESS_INIT_RETURN_PC: u32 = 0x0001_6C48;

const EXECUTABLE_END: u32 = Executable::LOAD_ADDRESS + Executable::PAYLOAD_SIZE as u32;
const TABLE_BYTES_AVAILABLE: usize = (EXECUTABLE_END - PROGRESS_TABLE_ADDRESS) as usize;
const LEVEL_FLAG_FIRST: i32 = 200;
const LEVEL_FLAG_COUNT: i32 = 56;
const LEVEL_FLAG_BYTE_BASE: i32 = 0x160;

/// One non-terminator record of the executable's level table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ProgressRecord {
    /// Unsigned level byte compared with `[0x000844C2]`.
    pub level: u8,
    /// Unsigned progress byte compared with the low byte of `[0x000844C4]`.
    pub progress: u8,
    /// Unsigned increment applied to the low-half allocator after this record.
    pub owned_byte_increment: u8,
    /// Unsigned increment applied to the high-half allocator after this record.
    pub owned_flag_increment: u8,
}

/// Checked, terminated table bytes. The terminator is not a progress record.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ProgressTable {
    records: Vec<ProgressRecord>,
    encoded_len: usize,
}

impl ProgressTable {
    /// Decodes records through the first zero level byte, without imposing a 32/72/128-row limit.
    /// Bytes after the terminator are not consumed by the original function.
    pub fn decode(bytes: &[u8]) -> Result<Self, LevelStateError> {
        let mut records = Vec::new();
        for (index, chunk) in bytes.chunks_exact(4).enumerate() {
            let mut fields = chunk.iter().copied();
            let level = fields
                .next()
                .ok_or(LevelStateError::TruncatedTable { record: index })?;
            let progress = fields
                .next()
                .ok_or(LevelStateError::TruncatedTable { record: index })?;
            let owned_byte_increment = fields
                .next()
                .ok_or(LevelStateError::TruncatedTable { record: index })?;
            let owned_flag_increment = fields
                .next()
                .ok_or(LevelStateError::TruncatedTable { record: index })?;
            if level == 0 {
                let encoded_len = index
                    .checked_add(1)
                    .and_then(|count| count.checked_mul(4))
                    .ok_or(LevelStateError::TableSizeOverflow)?;
                return Ok(Self {
                    records,
                    encoded_len,
                });
            }
            records.push(ProgressRecord {
                level,
                progress,
                owned_byte_increment,
                owned_flag_increment,
            });
        }
        if !bytes.len().is_multiple_of(4) {
            return Err(LevelStateError::TruncatedTable {
                record: bytes.len() / 4,
            });
        }
        Err(LevelStateError::UnterminatedTable {
            address: PROGRESS_TABLE_ADDRESS,
            records: bytes.len() / 4,
        })
    }

    /// Reads the table from its source-backed address in the original `US.GAM` payload.
    pub fn from_executable(executable: &Executable) -> Result<Self, LevelStateError> {
        let bytes = executable
            .bytes_at(PROGRESS_TABLE_ADDRESS, TABLE_BYTES_AVAILABLE)
            .map_err(LevelStateError::Resource)?;
        Self::decode(bytes)
    }

    /// Non-terminator records in original order.
    pub fn records(&self) -> &[ProgressRecord] {
        &self.records
    }

    /// Number of bytes through and including the four-byte terminator.
    pub fn encoded_len(&self) -> usize {
        self.encoded_len
    }

    /// Whether the table terminates before any progress record.
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// A progress flag identifier before the original 20.12 conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, hp2_checkpoint::Snapshot)]
pub struct ProgressFlagId(pub i32);

/// An ID returned by `fn_00016C50`; zero and wrapping values are valid original results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedByteId(pub u16);

/// An ID returned by `fn_00016C68`; zero and wrapping values are valid original results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedFlagId(pub u16);

/// Which original byte array resolves a progress ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ProgressRegion {
    /// The global array at `0x00084710`.
    Global,
    /// The level-relative array at `0x00084870`, displaced by the current level base.
    Level,
}

/// First original current-global byte, also the base of the op-`0x86` source copy.
pub const INITIAL_CURRENT_ADDRESS: u32 = 0x0008_44C0;
/// First original saved-global byte, immediately after the 416 current words.
pub const INITIAL_SAVED_ADDRESS: u32 = 0x0008_4B40;
/// Number of words in each op-`0x86` global array.
pub const INITIAL_GLOBAL_WORDS: usize = 416;
/// Number of bytes in each op-`0x86` global array.
pub const INITIAL_GLOBAL_BYTES: u32 = INITIAL_GLOBAL_WORDS as u32 * 4;
/// Original address of the global property-156 word.
pub const INITIAL_PROPERTY_156_ADDRESS: u32 = 0x0008_485C;

/// A checked access outside the represented current-global bytes or with an invalid width alignment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialMemoryError {
    /// At least one byte has no reaching input or completed native writer.
    MissingBytes {
        /// First guest address of the attempted access.
        address: u32,
        /// Source access width.
        width: u8,
        /// Known byte lanes of the containing word, low bit first.
        known_mask: u8,
    },
    /// The addressed byte range is not part of the 416 current words.
    OutOfRange {
        /// First guest address of the attempted access.
        address: u32,
        /// Access width in bytes.
        width: u8,
    },
    /// A halfword or word access does not have the original operation's alignment.
    Unaligned {
        /// First guest address of the attempted access.
        address: u32,
        /// Access width in bytes.
        width: u8,
    },
}

impl fmt::Display for InitialMemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBytes {
                address,
                width,
                known_mask,
            } => write!(
                f,
                "initial-global {width}-byte read at {address:#010x} has missing bytes (known lanes {known_mask:#x})"
            ),
            Self::OutOfRange { address, width } => write!(
                f,
                "initial-global {width}-byte access at {address:#010x} is outside 0x{INITIAL_CURRENT_ADDRESS:08x}..0x{:08x}",
                INITIAL_CURRENT_ADDRESS + INITIAL_GLOBAL_BYTES
            ),
            Self::Unaligned { address, width } => write!(
                f,
                "initial-global {width}-byte access at {address:#010x} is unaligned"
            ),
        }
    }
}

impl std::error::Error for InitialMemoryError {}

/// The single physical storage shared by initial globals, interaction bytes and progress flags.
///
/// Values are explicit component inputs until their reaching writers are recovered. Typed accesses
/// always operate on these words; no sparse mirror is synchronized before assertions or VM calls.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialMemory {
    current: [u32; INITIAL_GLOBAL_WORDS],
    saved: [u32; INITIAL_GLOBAL_WORDS],
    current_known: [u8; INITIAL_GLOBAL_WORDS],
    saved_known: [u8; INITIAL_GLOBAL_WORDS],
}

impl InitialMemory {
    /// Takes complete current/saved arrays, including poisonable saved words for copy tests.
    pub const fn new(
        current: [u32; INITIAL_GLOBAL_WORDS],
        saved: [u32; INITIAL_GLOBAL_WORDS],
    ) -> Self {
        Self {
            current,
            saved,
            current_known: [0xF; INITIAL_GLOBAL_WORDS],
            saved_known: [0xF; INITIAL_GLOBAL_WORDS],
        }
    }

    /// Creates storage without inventing any incoming current or saved byte.
    /// Backing bits are diagnostic only until a typed source store marks their lanes known.
    pub const fn unknown() -> Self {
        Self {
            current: [0; INITIAL_GLOBAL_WORDS],
            saved: [0; INITIAL_GLOBAL_WORDS],
            current_known: [0; INITIAL_GLOBAL_WORDS],
            saved_known: [0; INITIAL_GLOBAL_WORDS],
        }
    }

    /// Known byte lanes for each diagnostic current word; low bit is the least significant byte.
    pub const fn current_known_masks(&self) -> &[u8; INITIAL_GLOBAL_WORDS] {
        &self.current_known
    }

    /// Known byte lanes for each diagnostic saved word.
    pub const fn saved_known_masks(&self) -> &[u8; INITIAL_GLOBAL_WORDS] {
        &self.saved_known
    }

    /// Current backing words; consult `current_known_masks` for diagnostics and use typed reads
    /// for execution. Unknown backing bits do not establish a value.
    /// Current source words at `0x844C0..0x84B40`.
    pub const fn current(&self) -> &[u32; INITIAL_GLOBAL_WORDS] {
        &self.current
    }

    /// Saved backing words at `0x84B40..0x851C0`; unknown lanes require `saved_known_masks`.
    pub const fn saved(&self) -> &[u32; INITIAL_GLOBAL_WORDS] {
        &self.saved
    }

    /// Supplies a complete saved-array input, marking all lanes known for controlled component
    /// fixtures. Native op86 uses the validity-preserving copy instead.
    pub fn saved_mut(&mut self) -> &mut [u32; INITIAL_GLOBAL_WORDS] {
        self.saved_known.fill(0xF);
        &mut self.saved
    }

    /// Observes the prior value for a completed-write journal, without requiring that value.
    pub fn current_byte(&self, address: u32) -> Result<Option<u8>, InitialMemoryError> {
        let offset = Self::offset(address, 1)?;
        let mask = self
            .current_known
            .get(offset / 4)
            .copied()
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        if mask & (1 << (offset % 4)) == 0 {
            return Ok(None);
        }
        self.read_current_u8(address).map(Some)
    }

    pub(crate) fn copy_current_to_saved(&mut self) {
        self.saved.copy_from_slice(&self.current);
        self.saved_known.copy_from_slice(&self.current_known);
    }

    /// Reads one saved byte on the same physical backup owner, preserving lane validity.
    pub fn read_saved_u8(&self, address: u32) -> Result<u8, InitialMemoryError> {
        let offset = address
            .checked_sub(INITIAL_SAVED_ADDRESS)
            .filter(|v| *v < INITIAL_GLOBAL_BYTES)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?
            as usize;
        let mask = self
            .saved_known
            .get(offset / 4)
            .copied()
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        if mask & (1 << (offset % 4)) == 0 {
            return Err(InitialMemoryError::MissingBytes {
                address,
                width: 1,
                known_mask: mask,
            });
        }
        self.saved
            .get(offset / 4)
            .map(|v| (*v >> ((offset % 4) * 8)) as u8)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })
    }
    /// Executes a saved byte store while leaving all neighboring byte validity unchanged.
    pub fn write_saved_u8(&mut self, address: u32, value: u8) -> Result<(), InitialMemoryError> {
        let current = address
            .checked_sub(INITIAL_SAVED_ADDRESS)
            .and_then(|i| INITIAL_CURRENT_ADDRESS.checked_add(i))
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        let offset = Self::offset(current, 1)?;
        let word = self
            .saved
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        let shift = (offset % 4) * 8;
        *word = (*word & !(0xFF << shift)) | (u32::from(value) << shift);
        let mask = self
            .saved_known
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        *mask |= 1 << (offset % 4);
        Ok(())
    }
    /// Executes a saved halfword store after checking its complete aligned span.
    pub fn write_saved_u16(&mut self, address: u32, value: u16) -> Result<(), InitialMemoryError> {
        let current = address
            .checked_sub(INITIAL_SAVED_ADDRESS)
            .and_then(|i| INITIAL_CURRENT_ADDRESS.checked_add(i))
            .ok_or(InitialMemoryError::OutOfRange { address, width: 2 })?;
        Self::offset(current, 2)?;
        for (i, b) in value.to_le_bytes().into_iter().enumerate() {
            self.write_saved_u8(address + i as u32, b)?;
        }
        Ok(())
    }
    /// Executes a complete saved word store without changing neighboring validity.
    pub fn write_saved_u32(&mut self, address: u32, value: u32) -> Result<(), InitialMemoryError> {
        let current_address = address
            .checked_sub(INITIAL_SAVED_ADDRESS)
            .and_then(|offset| INITIAL_CURRENT_ADDRESS.checked_add(offset))
            .ok_or(InitialMemoryError::OutOfRange { address, width: 4 })?;
        let offset = Self::offset(current_address, 4)?;
        let destination = self
            .saved
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 4 })?;
        *destination = value;
        let known = self
            .saved_known
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 4 })?;
        *known = 0xF;
        Ok(())
    }

    pub(crate) fn restore_saved_word(
        &mut self,
        index: usize,
    ) -> Result<(u32, u8), InitialMemoryError> {
        let address = INITIAL_CURRENT_ADDRESS.wrapping_add(index as u32 * 4);
        let missing = InitialMemoryError::OutOfRange { address, width: 4 };
        let value = *self.saved.get(index).ok_or(missing.clone())?;
        let known = *self.saved_known.get(index).ok_or(missing.clone())?;
        *self.current.get_mut(index).ok_or(missing.clone())? = value;
        *self.current_known.get_mut(index).ok_or(missing)? = known;
        Ok((value, known))
    }

    fn require_known(
        &self,
        address: u32,
        offset: usize,
        width: u8,
    ) -> Result<(), InitialMemoryError> {
        let known_mask = self
            .current_known
            .get(offset / 4)
            .copied()
            .ok_or(InitialMemoryError::OutOfRange { address, width })?;
        let required = ((1u8 << width) - 1) << (offset % 4);
        if known_mask & required != required {
            return Err(InitialMemoryError::MissingBytes {
                address,
                width,
                known_mask,
            });
        }
        Ok(())
    }

    fn mark_known(
        &mut self,
        address: u32,
        offset: usize,
        width: u8,
    ) -> Result<(), InitialMemoryError> {
        let known = self
            .current_known
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width })?;
        *known |= ((1u8 << width) - 1) << (offset % 4);
        Ok(())
    }

    fn offset(address: u32, width: u8) -> Result<usize, InitialMemoryError> {
        if width > 1 && !address.is_multiple_of(u32::from(width)) {
            return Err(InitialMemoryError::Unaligned { address, width });
        }
        let offset = address
            .checked_sub(INITIAL_CURRENT_ADDRESS)
            .ok_or(InitialMemoryError::OutOfRange { address, width })?;
        let end = offset
            .checked_add(u32::from(width))
            .ok_or(InitialMemoryError::OutOfRange { address, width })?;
        if end > INITIAL_GLOBAL_BYTES {
            return Err(InitialMemoryError::OutOfRange { address, width });
        }
        usize::try_from(offset).map_err(|_| InitialMemoryError::OutOfRange { address, width })
    }

    /// Reads one current byte without inventing a value outside the represented range.
    pub fn read_current_u8(&self, address: u32) -> Result<u8, InitialMemoryError> {
        let offset = Self::offset(address, 1)?;
        self.require_known(address, offset, 1)?;
        let word = self
            .current
            .get(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        let shift = (offset % 4) * 8;
        Ok((word >> shift) as u8)
    }

    /// Writes one current byte while preserving every other byte of its word.
    pub fn write_current_u8(&mut self, address: u32, value: u8) -> Result<(), InitialMemoryError> {
        let offset = Self::offset(address, 1)?;
        let word = self
            .current
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 1 })?;
        let shift = (offset % 4) * 8;
        let mask = 0xFFu32.wrapping_shl(shift as u32);
        *word = (*word & !mask) | (u32::from(value)).wrapping_shl(shift as u32);
        self.mark_known(address, offset, 1)?;
        Ok(())
    }

    /// Reads one little-endian current halfword.
    pub fn read_current_u16(&self, address: u32) -> Result<u16, InitialMemoryError> {
        let offset = Self::offset(address, 2)?;
        self.require_known(address, offset, 2)?;
        let word = self
            .current
            .get(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 2 })?;
        let shift = (offset % 4) * 8;
        Ok((word >> shift) as u16)
    }

    /// Writes one little-endian current halfword while preserving the adjacent halfword.
    pub fn write_current_u16(
        &mut self,
        address: u32,
        value: u16,
    ) -> Result<(), InitialMemoryError> {
        let offset = Self::offset(address, 2)?;
        let word = self
            .current
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 2 })?;
        let shift = (offset % 4) * 8;
        let mask = 0xFFFFu32.wrapping_shl(shift as u32);
        *word = (*word & !mask) | (u32::from(value)).wrapping_shl(shift as u32);
        self.mark_known(address, offset, 2)?;
        Ok(())
    }

    /// Reads one little-endian current word.
    pub fn read_current_u32(&self, address: u32) -> Result<u32, InitialMemoryError> {
        let offset = Self::offset(address, 4)?;
        self.require_known(address, offset, 4)?;
        self.current
            .get(offset / 4)
            .copied()
            .ok_or(InitialMemoryError::OutOfRange { address, width: 4 })
    }

    /// Writes one complete current word.
    pub fn write_current_u32(
        &mut self,
        address: u32,
        value: u32,
    ) -> Result<(), InitialMemoryError> {
        let offset = Self::offset(address, 4)?;
        let word = self
            .current
            .get_mut(offset / 4)
            .ok_or(InitialMemoryError::OutOfRange { address, width: 4 })?;
        *word = value;
        self.mark_known(address, offset, 4)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, hp2_checkpoint::Snapshot)]
struct FlagLocation {
    byte_offset: i32,
    bit: u8,
}

/// Initialization inputs not stored in the executable table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelInputs {
    /// Original word `[0x0007DBB8]`; only values 2 and 3 walk the table.
    pub state_index: i32,
    /// Unsigned level byte `[0x000844C2]`.
    pub level: u8,
    /// Unsigned halfword `[0x000844C4]`; values above 255 cannot match a table byte.
    pub progress: u16,
    /// Prior halfwords, required for state 2 without a matching row and for states other than 2/3.
    /// State 3 clears all three halfwords; a matching table row replaces all three.
    pub previous_state: Option<LevelStateSnapshot>,
    /// Explicitly established bits, keyed by their original IDs at the derived initial base.
    /// Missing entries remain unknown, not false.
    pub progress_flags: BTreeMap<ProgressFlagId, bool>,
}

/// Read-only diagnostic values, not a second mutable level world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LevelStateSnapshot {
    /// Next low-half owned byte ID.
    pub next_owned_byte_id: u16,
    /// Next high-half owned progress-flag ID.
    pub next_owned_flag_id: u16,
    /// Current level-relative flag base.
    pub flags_level_base: u16,
}

/// Resource, missing-input or unknown-progress failure with its original read/site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LevelStateError {
    /// The original executable could not supply the addressed table bytes.
    Resource(WorldError),
    /// A record did not provide all four bytes.
    TruncatedTable {
        /// Zero-based record index.
        record: usize,
    },
    /// No zero-level terminator occurred in the supplied finite byte range.
    UnterminatedTable {
        /// Source address of the table.
        address: u32,
        /// Complete records examined before the boundary.
        records: usize,
    },
    /// Host size arithmetic overflowed while recording the terminated span.
    TableSizeOverflow,
    /// Original control flow preserves halfwords for which no prior values were established.
    MissingPreviousState {
        /// Original return site at which the prior halfwords remain live.
        pc: u32,
        /// Original state-index input selecting the preserved fields.
        state_index: i32,
    },
    /// Two input IDs resolve to one physical bit with contradictory values.
    ConflictingProgressInputs {
        /// First ID in sorted input order.
        first: ProgressFlagId,
        /// Later ID in sorted input order.
        second: ProgressFlagId,
        /// Original region of the shared bit.
        region: ProgressRegion,
        /// Byte index before adding the region's byte base.
        byte_index: i32,
        /// Bit within that byte.
        bit: u8,
    },
    /// No reaching initial value or writer established a requested progress bit.
    MissingProgressFlag {
        /// Original ID requested by the caller.
        id: ProgressFlagId,
        /// `fn_00016DB8` read site.
        pc: u32,
        /// Original region selected by the unsigned 200..255 test.
        region: ProgressRegion,
        /// Signed byte index after the original negative-index adjustment and shift.
        byte_index: i32,
        /// Bit within that byte.
        bit: u8,
    },
    /// An integrated initial-memory access left its represented physical range.
    InitialMemory(InitialMemoryError),
    /// An integrated byte access was requested without the shared initial-memory owner.
    MissingInitialMemory {
        /// Operation that requires the physical current-global storage.
        operation: &'static str,
    },
    /// The interaction index could not be converted to its original guest address.
    Interaction(crate::interaction_state::InteractionError),
}

impl fmt::Display for LevelStateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resource(error) => write!(f, "level table resource: {error}"),
            Self::TruncatedTable { record } => {
                write!(f, "progress table record {record} is truncated")
            }
            Self::UnterminatedTable { address, records } => write!(
                f,
                "progress table at {address:#x} has no terminator after {records} records"
            ),
            Self::TableSizeOverflow => write!(f, "progress table size overflows host usize"),
            Self::MissingPreviousState { pc, state_index } => write!(
                f,
                "state {state_index} initialization preserves unknown prior halfwords at {pc:#x}"
            ),
            Self::ConflictingProgressInputs {
                first,
                second,
                region,
                byte_index,
                bit,
            } => write!(
                f,
                "progress IDs {} and {} conflict at {region:?} byte {byte_index}, bit {bit}",
                first.0, second.0
            ),
            Self::MissingProgressFlag {
                id,
                pc,
                region,
                byte_index,
                bit,
            } => write!(
                f,
                "progress flag {} has no reaching value at {pc:#x} ({region:?} byte {byte_index}, bit {bit})",
                id.0
            ),
            Self::InitialMemory(error) => error.fmt(f),
            Self::MissingInitialMemory { operation } => {
                write!(f, "{operation} requires the shared initial-memory owner")
            }
            Self::Interaction(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LevelStateError {}

impl From<InitialMemoryError> for LevelStateError {
    fn from(error: InitialMemoryError) -> Self {
        Self::InitialMemory(error)
    }
}

impl From<crate::interaction_state::InteractionError> for LevelStateError {
    fn from(error: crate::interaction_state::InteractionError) -> Self {
        Self::Interaction(error)
    }
}

/// The single owner of table-derived counters, level base and reached progress-bit values.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct LevelState {
    owner: crate::startup_lifecycle::OwnerIdentity,
    table: ProgressTable,
    next_owned_byte_id: u16,
    next_owned_flag_id: u16,
    flags_level_base: u16,
    progress_values: BTreeMap<FlagLocation, bool>,
    initial_memory: Option<InitialMemory>,
}

impl LevelState {
    /// Execute16B9C again for a source-selected room on this same current/saved owner.
    /// Progress bytes and the owner's identity survive. Each actual halfword store is observed
    /// immediately; state two preserves an unmatched flag base, as in the original loop.
    pub fn initialize_selected_observed(
        &mut self,
        state: u32,
        level: u8,
        progress: u16,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) {
        let store = |this: &mut Self,
                     pc,
                     address,
                     value: u16,
                     observe: &mut dyn FnMut(crate::effect_nodes::Store)| {
            match address {
                0x7CCB4 => this.next_owned_byte_id = value,
                0x7CCB6 => this.next_owned_flag_id = value,
                0x7CCB8 => this.flags_level_base = value,
                _ => return,
            }
            observe(crate::effect_nodes::Store {
                pc,
                address,
                width: 2,
                value: u32::from(value),
            });
        };
        if state == 3 {
            for (pc, a) in [(0x16BB0, 0x7CCB4), (0x16BB4, 0x7CCB6), (0x16BB8, 0x7CCB8)] {
                store(self, pc, a, 0, &mut observe);
            }
        }
        if state.wrapping_sub(2) >= 2 {
            return;
        }
        store(self, 0x16BD0, 0x7CCB4, 0, &mut observe);
        store(self, 0x16BD4, 0x7CCB6, 0, &mut observe);
        let (mut low, mut high, mut base) = (0x40u32, 0x100u32, 0u32);
        let mut i = 0;
        while let Some(&r) = self.table.records().get(i) {
            if r.level == level && u16::from(r.progress) == progress {
                store(self, 0x16C18, 0x7CCB8, base as u16, &mut observe);
                store(self, 0x16C1C, 0x7CCB4, low as u16, &mut observe);
                store(self, 0x16C20, 0x7CCB6, high as u16, &mut observe);
            }
            low = low.wrapping_add(u32::from(r.owned_byte_increment));
            high = high.wrapping_add(u32::from(r.owned_flag_increment));
            base = base.wrapping_add(0x38);
            i += 1;
        }
    }
    pub(crate) fn owner_key(&self) -> crate::startup_lifecycle::OwnerKey {
        self.owner.key()
    }

    /// Decodes `US.GAM` and executes the reached `fn_00016B9C` initialization formula.
    pub fn from_executable(
        executable: &Executable,
        inputs: LevelInputs,
    ) -> Result<Self, LevelStateError> {
        Self::from_table(ProgressTable::from_executable(executable)?, inputs)
    }

    /// Decodes `US.GAM` with one physical current/saved initial-memory owner.
    pub fn from_executable_with_memory(
        executable: &Executable,
        inputs: LevelInputs,
        memory: InitialMemory,
    ) -> Result<Self, LevelStateError> {
        Self::from_table_with_memory(ProgressTable::from_executable(executable)?, inputs, memory)
    }

    /// Builds the same state from a checked synthetic or original table.
    pub fn from_table(table: ProgressTable, inputs: LevelInputs) -> Result<Self, LevelStateError> {
        Self::from_table_parts(table, inputs, None)
    }

    /// Builds the integrated state from a checked table and physical current/saved arrays.
    pub fn from_table_with_memory(
        table: ProgressTable,
        inputs: LevelInputs,
        memory: InitialMemory,
    ) -> Result<Self, LevelStateError> {
        Self::from_table_parts(table, inputs, Some(memory))
    }

    fn from_table_parts(
        table: ProgressTable,
        inputs: LevelInputs,
        mut initial_memory: Option<InitialMemory>,
    ) -> Result<Self, LevelStateError> {
        let (next_owned_byte_id, next_owned_flag_id, flags_level_base) =
            initial_counters(&table, &inputs)?;
        let mut progress_values = BTreeMap::new();
        let mut input_sources = BTreeMap::new();
        let mut input_values = BTreeMap::new();
        for (id, value) in inputs.progress_flags {
            let (location, region, byte_index) = resolve_flag(id, flags_level_base);
            let previous = input_values.insert(location, value);
            if previous.is_some_and(|old| old != value) {
                let first = input_sources
                    .get(&location)
                    .copied()
                    .unwrap_or(ProgressFlagId(id.0));
                return Err(LevelStateError::ConflictingProgressInputs {
                    first,
                    second: id,
                    region,
                    byte_index,
                    bit: location.bit,
                });
            }
            input_sources.entry(location).or_insert(id);
            if let Some(memory) = initial_memory.as_mut() {
                write_flag_byte(memory, region, byte_index, location.bit, value)?;
            } else {
                progress_values.insert(location, value);
            }
        }
        Ok(Self {
            owner: Default::default(),
            table,
            next_owned_byte_id,
            next_owned_flag_id,
            flags_level_base,
            progress_values,
            initial_memory,
        })
    }

    /// Immutable source table retained for diagnostics and later reached initialization work.
    pub fn table(&self) -> &ProgressTable {
        &self.table
    }

    /// Shared current/saved storage, absent only in the legacy sparse component mode.
    pub const fn initial_memory(&self) -> Option<&InitialMemory> {
        self.initial_memory.as_ref()
    }

    /// Mutable shared storage for actual writers and controlled input changes.
    pub fn initial_memory_mut(&mut self) -> Option<&mut InitialMemory> {
        self.initial_memory.as_mut()
    }

    /// Current level-relative flag base.
    pub fn flags_level_base(&self) -> u16 {
        self.flags_level_base
    }

    /// Next low-half ID, equivalent to the original halfword at `[gp+0x39C]`.
    pub fn next_owned_byte_id(&self) -> u16 {
        self.next_owned_byte_id
    }

    /// Next high-half ID, equivalent to the original halfword at `[gp+0x39E]`.
    pub fn next_owned_flag_id(&self) -> u16 {
        self.next_owned_flag_id
    }

    /// `fn_00016C50`: return the old zero-extended halfword, then store its wrapping increment.
    /// There is no exhaustion branch; `0xFFFF -> 0` is the original behavior.
    pub fn allocate_owned_byte_id(&mut self) -> OwnedByteId {
        let id = self.next_owned_byte_id;
        self.next_owned_byte_id = self.next_owned_byte_id.wrapping_add(1);
        OwnedByteId(id)
    }

    /// `fn_00016C68`: return the old zero-extended halfword, then store its wrapping increment.
    /// There is no exhaustion branch; `0xFFFF -> 0` is the original behavior.
    pub fn allocate_owned_flag_id(&mut self) -> OwnedFlagId {
        let id = self.next_owned_flag_id;
        self.next_owned_flag_id = self.next_owned_flag_id.wrapping_add(1);
        OwnedFlagId(id)
    }

    /// `fn_00016DB8`: resolve the original global/level bit and read its reached value.
    /// Unknown bits are typed errors rather than implicit zeroes in legacy sparse mode.
    pub fn progress_flag(&self, id: ProgressFlagId) -> Result<bool, LevelStateError> {
        let (location, region, byte_index) = resolve_flag(id, self.flags_level_base);
        if let Some(memory) = &self.initial_memory {
            let address = flag_byte_address(region, byte_index);
            let byte = memory.read_current_u8(address)?;
            return Ok(byte & (1u8 << location.bit) != 0);
        }
        self.progress_values
            .get(&location)
            .copied()
            .ok_or(LevelStateError::MissingProgressFlag {
                id,
                pc: PROGRESS_READ_PC,
                region,
                byte_index,
                bit: location.bit,
            })
    }

    /// `fn_00016C94`: set or clear the resolved bit; nonzero original values mean true.
    pub fn set_progress_flag(
        &mut self,
        id: ProgressFlagId,
        value: bool,
    ) -> Result<(), LevelStateError> {
        let (location, region, byte_index) = resolve_flag(id, self.flags_level_base);
        if let Some(memory) = self.initial_memory.as_mut() {
            return write_flag_byte(memory, region, byte_index, location.bit, value);
        }
        self.progress_values.insert(location, value);
        Ok(())
    }

    /// Reads one signed interaction byte from the same current storage used by global properties.
    pub fn read_interaction_fixed(&self, fixed_index: i32) -> Result<i32, LevelStateError> {
        let address = crate::interaction_state::address_of(fixed_index >> 12)?;
        let memory = self
            .initial_memory
            .as_ref()
            .ok_or(LevelStateError::MissingInitialMemory {
                operation: "interaction-byte read",
            })?;
        Ok(i32::from(memory.read_current_u8(address)? as i8) << 12)
    }

    /// Writes one interaction byte into the shared current storage, preserving adjacent aliases.
    pub fn write_interaction_fixed(
        &mut self,
        fixed_index: i32,
        fixed_value: i32,
    ) -> Result<(), LevelStateError> {
        let address = crate::interaction_state::address_of(fixed_index >> 12)?;
        let memory = self
            .initial_memory
            .as_mut()
            .ok_or(LevelStateError::MissingInitialMemory {
                operation: "interaction-byte write",
            })?;
        memory.write_current_u8(address, (fixed_value >> 12) as u8)?;
        Ok(())
    }

    /// Clears one source-established current-memory range and returns the number of byte stores.
    pub fn clear_initial_bytes(&mut self, begin: u32, end: u32) -> Result<u32, LevelStateError> {
        self.clear_initial_bytes_observed(begin, end, |_, _| {})
    }

    /// Clears a current-memory range, observing each completed store and its previous byte.
    ///
    /// The observer runs after the mutation and before the next byte is accessed. This operation
    /// does not choose an initialization phase; the caller must establish its reaching order.
    pub fn clear_initial_bytes_observed(
        &mut self,
        begin: u32,
        end: u32,
        mut observed: impl FnMut(u32, u8),
    ) -> Result<u32, LevelStateError> {
        let count = end
            .checked_sub(begin)
            .ok_or(InitialMemoryError::OutOfRange {
                address: begin,
                width: 0,
            })?;
        if count == 0 {
            return Ok(0);
        }
        let memory = self
            .initial_memory
            .as_mut()
            .ok_or(LevelStateError::MissingInitialMemory {
                operation: "initial-memory reset",
            })?;
        InitialMemory::offset(begin, 1)?;
        InitialMemory::offset(end - 1, 1)?;
        for address in begin..end {
            let before = memory.read_current_u8(address)?;
            memory.write_current_u8(address, 0)?;
            observed(address, before);
        }
        Ok(count)
    }

    /// Copies only scalar diagnostics; progress bits and future mutations remain in this owner.
    pub fn snapshot(&self) -> LevelStateSnapshot {
        LevelStateSnapshot {
            next_owned_byte_id: self.next_owned_byte_id,
            next_owned_flag_id: self.next_owned_flag_id,
            flags_level_base: self.flags_level_base,
        }
    }
}

fn flag_byte_address(region: ProgressRegion, byte_index: i32) -> u32 {
    let base: u32 = match region {
        ProgressRegion::Global => 0x0008_4710,
        ProgressRegion::Level => 0x0008_4870,
    };
    base.wrapping_add(byte_index as u32)
}

fn write_flag_byte(
    memory: &mut InitialMemory,
    region: ProgressRegion,
    byte_index: i32,
    bit: u8,
    value: bool,
) -> Result<(), LevelStateError> {
    let address = flag_byte_address(region, byte_index);
    let old = memory.read_current_u8(address)?;
    let mask = 1u8 << bit;
    let new = if value { old | mask } else { old & !mask };
    memory.write_current_u8(address, new)?;
    Ok(())
}

fn initial_counters(
    table: &ProgressTable,
    inputs: &LevelInputs,
) -> Result<(u16, u16, u16), LevelStateError> {
    let missing_previous = || LevelStateError::MissingPreviousState {
        pc: PROGRESS_INIT_RETURN_PC,
        state_index: inputs.state_index,
    };
    // 16BA8 BNE state,3 skips the clears; 16BAC computes state-2 in its delay slot.
    if inputs.state_index != 2 && inputs.state_index != 3 {
        let previous = inputs.previous_state.ok_or_else(missing_previous)?;
        return Ok((
            previous.next_owned_byte_id,
            previous.next_owned_flag_id,
            previous.flags_level_base,
        ));
    }
    // 16BD0/16BD4 clear counters for both table-walk states; only state 3 cleared base.
    let mut low = 0u32;
    let mut high = 0u32;
    let mut matched_base = (inputs.state_index == 3).then_some(0u16);
    let mut current_low = 0x40u32;
    let mut current_high = 0x100u32;
    let mut current_base = 0u32;
    for record in table.records() {
        if record.level == inputs.level && u16::from(record.progress) == inputs.progress {
            low = current_low;
            high = current_high;
            matched_base = Some(current_base as u16);
        }
        current_low = current_low.wrapping_add(u32::from(record.owned_byte_increment));
        current_high = current_high.wrapping_add(u32::from(record.owned_flag_increment));
        current_base = current_base.wrapping_add(0x38);
    }
    let flags_level_base = match matched_base {
        Some(base) => base,
        None => {
            inputs
                .previous_state
                .ok_or_else(missing_previous)?
                .flags_level_base
        }
    };
    Ok((low as u16, high as u16, flags_level_base))
}

fn resolve_flag(id: ProgressFlagId, flags_level_base: u16) -> (FlagLocation, ProgressRegion, i32) {
    let level_relative = (id.0.wrapping_sub(LEVEL_FLAG_FIRST) as u32) < LEVEL_FLAG_COUNT as u32;
    let (region, region_byte_base, index) = if level_relative {
        (
            ProgressRegion::Level,
            LEVEL_FLAG_BYTE_BASE,
            id.0.wrapping_add(i32::from(flags_level_base))
                .wrapping_sub(LEVEL_FLAG_FIRST),
        )
    } else {
        (ProgressRegion::Global, 0, id.0)
    };
    let adjusted = if index < 0 {
        index.wrapping_add(7)
    } else {
        index
    };
    let byte_index = adjusted >> 3;
    let location = FlagLocation {
        byte_offset: region_byte_base.wrapping_add(byte_index),
        bit: (index as u32 & 7) as u8,
    };
    (location, region, byte_index)
}

#[cfg(test)]
mod saved_restore050 {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn saved_narrow_stores_preserve_unknown_lanes_and_reject_invalid_spans() {
        let mut m = InitialMemory::unknown();
        m.write_saved_u8(INITIAL_SAVED_ADDRESS + 1, 0xAB).unwrap();
        m.write_saved_u16(INITIAL_SAVED_ADDRESS + 2, 0xCDEF)
            .unwrap();
        assert!(matches!(
            m.read_saved_u8(INITIAL_SAVED_ADDRESS),
            Err(InitialMemoryError::MissingBytes { .. })
        ));
        assert_eq!(m.read_saved_u8(INITIAL_SAVED_ADDRESS + 1).unwrap(), 0xAB);
        assert_eq!(m.read_saved_u8(INITIAL_SAVED_ADDRESS + 2).unwrap(), 0xEF);
        assert_eq!(m.read_saved_u8(INITIAL_SAVED_ADDRESS + 3).unwrap(), 0xCD);
        let before = m.clone();
        assert!(m.write_saved_u8(INITIAL_SAVED_ADDRESS - 1, 0).is_err());
        assert!(
            m.write_saved_u8(INITIAL_SAVED_ADDRESS + INITIAL_GLOBAL_BYTES, 0)
                .is_err()
        );
        assert!(m.write_saved_u16(INITIAL_SAVED_ADDRESS + 1, 0).is_err());
        assert!(
            m.write_saved_u16(INITIAL_SAVED_ADDRESS + INITIAL_GLOBAL_BYTES - 1, 0)
                .is_err()
        );
        assert_eq!(m, before);
    }
    #[test]
    fn saved_copy_invalidates_old_current_lanes_and_rejects_bad_index_before_writing() {
        let mut m = InitialMemory::unknown();
        m.write_current_u32(INITIAL_CURRENT_ADDRESS, 0xAABBCCDD)
            .unwrap();
        m.saved[0] = 0x12345678;
        m.saved_known[0] = 0b0101;
        assert_eq!(m.restore_saved_word(0).unwrap(), (0x12345678, 0b0101));
        assert_eq!(
            (0..4)
                .map(|i| m.current_byte(INITIAL_CURRENT_ADDRESS + i).unwrap())
                .collect::<Vec<_>>(),
            [Some(0x78), None, Some(0x34), None]
        );
        assert!(m.read_current_u32(INITIAL_CURRENT_ADDRESS).is_err());
        let before = m.clone();
        assert!(m.restore_saved_word(INITIAL_GLOBAL_WORDS).is_err());
        assert_eq!(m, before);
    }
}
