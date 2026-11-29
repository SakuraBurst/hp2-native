//! Causal reset, allocation, writer and read history for the Burrow interaction state.
//!
//! The reset is the reached `fn_00038900` sequence of three `fn_000657BC` calls. Script writes and
//! reads remain actual VM events: this component never creates a writer timetable or imports a
//! continuation value. Unknown state remains represented by the existing typed state errors.

use std::collections::BTreeMap;
use std::fmt;

use crate::actor_bootstrap::ObjectId;
use crate::interaction_state::{InteractionError, InteractionState, address_of};
use crate::level_state::{
    InitialMemory, LevelState, LevelStateError, ProgressFlagId, ProgressRegion,
};

mod boundary;
mod diagnostics;
mod runtime_binding;
mod startup;

pub use boundary::BoundaryInput;
pub use startup::PendingHistory;

/// Resource record whose script allocates and reads the tracked IDs.
pub const TARGET_RECORD_OFFSET: u32 = 0x000B_96A0;
/// Required constructed-resource prefix through the target, including the secondary record.
pub const TARGET_RESOURCE_ORDER: [u32; 6] = [
    0x000B_9560,
    0x000B_95A0,
    0x000B_95E0,
    0x000B_9620,
    0x000B_9660,
    TARGET_RECORD_OFFSET,
];
/// First interaction byte allocated by the target and read at `DPSX+0x69038`.
pub const TARGET_FIRST_BYTE_ID: i32 = 100;
/// Second interaction byte allocated by the target and read at `DPSX+0x69CDC`.
pub const TARGET_SECOND_BYTE_ID: i32 = 101;
/// Tracked flag 428, allocated by the earlier B9560 object in the complete initial sequence.
/// The historical constant name is retained; this is not the target's first allocation.
pub const TARGET_FIRST_FLAG_ID: ProgressFlagId = ProgressFlagId(428);
/// Tracked flag 429, the target's first flag after B9560 has allocated 428, read at `DPSX+0x68FD0`.
pub const TARGET_SECOND_FLAG_ID: ProgressFlagId = ProgressFlagId(429);
/// Global progress-array byte containing flags 428 and 429.
pub const TARGET_FLAG_BYTE_ADDRESS: u32 = 0x0008_4745;
/// Bit of flag 428 within [`TARGET_FLAG_BYTE_ADDRESS`].
pub const TARGET_FIRST_FLAG_BIT: u8 = 4;
/// Start of the interaction-byte reset range.
pub const INTERACTION_RESET_BEGIN: u32 = 0x0008_44DD;
/// Exclusive end of the interaction-byte reset range.
pub const INTERACTION_RESET_END: u32 = 0x0008_4710;
/// Start of the global-progress reset range.
pub const GLOBAL_FLAG_RESET_BEGIN: u32 = 0x0008_4710;
/// Exclusive end of the global-progress reset range.
pub const GLOBAL_FLAG_RESET_END: u32 = 0x0008_4850;
/// Start of the level-progress reset range.
pub const LEVEL_FLAG_RESET_BEGIN: u32 = 0x0008_4870;
/// Exclusive end of the level-progress reset range.
pub const LEVEL_FLAG_RESET_END: u32 = 0x0008_4A61;
/// `fn_000657BC`, the byte-wise memory fill called by the reset.
pub const RESET_MEMSET_PC: u32 = 0x0006_57BC;
/// Actual `SB` in the memset loop.
pub const RESET_STORE_PC: u32 = 0x0006_57D4;
/// Reset call that clears 563 interaction bytes.
pub const INTERACTION_RESET_CALL_PC: u32 = 0x0003_8978;
/// Reset call that clears 320 global-progress bytes.
pub const GLOBAL_FLAG_RESET_CALL_PC: u32 = 0x0003_8988;
/// Reset call that clears 497 level-progress bytes.
pub const LEVEL_FLAG_RESET_CALL_PC: u32 = 0x0003_8998;
/// First address of the 416-word current-global memory shared with initial execution.
pub const CURRENT_BEGIN: u32 = 0x0008_44C0;
/// Exclusive end of the current-global memory.
pub const CURRENT_END: u32 = 0x0008_4B40;
/// Number of bytes in the current-global memory.
pub const CURRENT_BYTES: usize = 1664;

/// One physical range cleared by the reached reset sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResetRange {
    /// First cleared address.
    pub begin: u32,
    /// Exclusive cleared boundary.
    pub end: u32,
    /// `JAL fn_000657BC` site, including its length in the delay slot.
    pub call_pc: u32,
}

/// Physical reset order established by `fn_00038900`.
pub const RESET_RANGES: [ResetRange; 3] = [
    ResetRange {
        begin: INTERACTION_RESET_BEGIN,
        end: INTERACTION_RESET_END,
        call_pc: INTERACTION_RESET_CALL_PC,
    },
    ResetRange {
        begin: GLOBAL_FLAG_RESET_BEGIN,
        end: GLOBAL_FLAG_RESET_END,
        call_pc: GLOBAL_FLAG_RESET_CALL_PC,
    },
    ResetRange {
        begin: LEVEL_FLAG_RESET_BEGIN,
        end: LEVEL_FLAG_RESET_END,
        call_pc: LEVEL_FLAG_RESET_CALL_PC,
    },
];

/// Actual script and native instruction identity supplied by a VM/native hook.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ActualSite {
    /// DPSX byte offset of the script instruction.
    pub script_pc: u32,
    /// Complete raw script word.
    pub script_word: u32,
    /// Reached native allocation or memory-access instruction.
    pub native_pc: u32,
}

/// Which original halfword allocator produced an ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum OwnedIdKind {
    /// `fn_00016C50`, the interaction-byte counter.
    Byte,
    /// `fn_00016C68`, the progress-flag counter.
    Flag,
}

/// One actual allocator transition in the integrated event stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct OwnedAllocationEvent {
    /// Constructed actor/resource/epoch identity.
    pub binding: HistoryBinding,
    /// Byte or flag allocator.
    pub kind: OwnedIdKind,
    /// Zero-extended old halfword returned to the script.
    pub id: u16,
    /// Counter before allocation.
    pub counter_before: u16,
    /// Wrapping counter after allocation.
    pub counter_after: u16,
    /// Actual property/opcode and native allocator site.
    pub site: ActualSite,
    /// Original load/store width; always two for these allocators.
    pub width: u8,
}

/// Completion of one full physical reset range.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResetRangeEvent {
    /// Initialization epoch.
    pub epoch: u64,
    /// Completed source range.
    pub range: ResetRange,
    /// Number of successful `SB` operations in this range.
    pub bytes: usize,
    /// `fn_000657BC` entry.
    pub memset_pc: u32,
    /// Actual `SB` instruction.
    pub store_pc: u32,
}

/// Logical ID associated with a one-byte physical access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum LogicalAccess {
    /// Interaction index before physical address formation.
    Byte(i32),
    /// Original progress ID before region/bit resolution.
    Flag(ProgressFlagId),
}

/// Physical operation in the integrated causal stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum MemoryEventKind {
    /// Reaching reset store.
    Reset,
    /// Reached script/native write.
    Write,
    /// Reached script/native read.
    Read,
}

/// Read, write or reset access in the shared current-global memory.
///
/// Arrays are little-endian and only the first `width` entries are used. `masks` identifies the
/// bits established by this event; a flag `SB` establishes one bit here while preserving the provenance
/// of the other seven. For reads, `origins` contains sparse `(bit, ActualEvent index)` causal
/// pairs. For reset/write events the event's own index is the writer identity.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct MemoryEvent {
    /// Reset, write or read.
    pub kind: MemoryEventKind,
    /// Initialization epoch, including actor-less reset events.
    pub epoch: u64,
    /// Actual constructed identity, or `None` for the global reset.
    pub binding: Option<HistoryBinding>,
    /// Actual script position when invoked from bytecode.
    pub script_pc: Option<u32>,
    /// Complete raw script word when invoked from bytecode.
    pub script_word: Option<u32>,
    /// Actual native load/store PC.
    pub native_pc: u32,
    /// Reset caller, when this is a reset store.
    pub reset_call_pc: Option<u32>,
    /// First physical address of the access.
    pub address: u32,
    /// Original access width in bytes.
    pub width: u8,
    /// Logical byte/flag ID for one-byte VM accesses.
    pub logical: Option<LogicalAccess>,
    /// Bit masks for each little-endian byte.
    pub masks: [u8; 4],
    /// Actual masked bytes before the access, or unknown for a sparse legacy owner.
    pub before: [Option<u8>; 4],
    /// Actual masked bytes after a write or returned by a read.
    pub after: [u8; 4],
    /// Sparse causal bit/index pairs for a read; empty for reset/write.
    pub origins: Vec<(u8, usize)>,
}

/// One chronological event produced by an actual VM/native hook.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ActualEvent {
    /// Explicit prewindow input, without a native writer instruction in this execution window.
    BoundaryInput(BoundaryInput),
    /// Physical current-memory access.
    Memory(MemoryEvent),
    /// Owned-ID allocator transition.
    Allocation(OwnedAllocationEvent),
    /// Completion boundary of a full reset range.
    ResetRange(ResetRangeEvent),
}

/// Width of a typed current-global write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CurrentAccessWidth {
    /// One byte.
    Byte,
    /// One little-endian halfword.
    Halfword,
    /// One little-endian word.
    Word,
}

impl CurrentAccessWidth {
    const fn bytes(self) -> usize {
        match self {
            Self::Byte => 1,
            Self::Halfword => 2,
            Self::Word => 4,
        }
    }

    const fn native_alignment(self) -> u32 {
        match self {
            Self::Byte => 1,
            Self::Halfword => 2,
            Self::Word => 4,
        }
    }
}

/// Actual typed write through the same current-memory owner used by B+D.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentWrite {
    /// Constructed actor/resource/epoch identity.
    pub binding: HistoryBinding,
    /// Actual script and native store site.
    pub site: ActualSite,
    /// First current-global guest address.
    pub address: u32,
    /// Access width and alignment.
    pub width: CurrentAccessWidth,
    /// Low little-endian bytes stored by the instruction.
    pub value: u32,
    /// Must be true only when control flow really reached the store.
    pub writer_condition: bool,
}

/// One actual indexed progress-flag write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagWrite {
    /// Constructed actor/resource/epoch identity.
    pub binding: HistoryBinding,
    /// DPSX writer instruction.
    pub script_pc: u32,
    /// `0x176` or own-flag `0x1BA`.
    pub script_word: u32,
    /// Original progress ID.
    pub id: ProgressFlagId,
    /// Boolean stored by `fn_00016C94`.
    pub value: bool,
    /// Must be true only when the writer was reached.
    pub writer_condition: bool,
}

/// Read/write access to the shared current-global bytes, implemented by the LevelState owner.
pub trait CurrentMemory {
    /// Owner-specific typed access error.
    type Error: Into<HistoryError>;

    /// Reads one actual current byte.
    fn read_current_byte(&self, address: u32) -> Result<u8, Self::Error>;
    /// Observes pre-store bytes without requiring an incoming value. Complete-memory adapters
    /// may keep the default; partial owners preserve `None` in the completed-write journal.
    fn observe_current_byte(&self, address: u32) -> Result<Option<u8>, Self::Error> {
        self.read_current_byte(address).map(Some)
    }
    /// Writes one actual current byte.
    fn write_current_byte(&mut self, address: u32, value: u8) -> Result<(), Self::Error>;
    /// Performs one typed byte/halfword/word store, not multiple logical writes.
    fn write_current(
        &mut self,
        address: u32,
        width: CurrentAccessWidth,
        value: u32,
    ) -> Result<(), Self::Error>;
}

/// Progress-flag owner used by actual VM hooks; integrated LevelState reads physical current memory.
pub trait ActualFlagOwner {
    /// Owner-specific typed access error.
    type Error: Into<HistoryError>;

    /// Current level-relative flag base.
    fn flags_level_base(&self) -> u16;
    /// Reads the actual flag, returning `None` only for a typed missing reaching value.
    fn read_progress_flag(&self, id: ProgressFlagId) -> Result<Option<bool>, Self::Error>;
    /// Performs the actual flag write.
    fn write_progress_flag(&mut self, id: ProgressFlagId, value: bool) -> Result<(), Self::Error>;
}

/// Interaction-byte owner used by actual VM hooks.
pub trait ActualByteOwner {
    /// Owner-specific typed access error.
    type Error: Into<HistoryError>;

    /// Reads signed 20.12 data, returning `None` only for a typed missing reaching value.
    fn read_interaction_fixed(&self, fixed_index: i32) -> Result<Option<i32>, Self::Error>;
    /// Writes the low byte in original 20.12 form.
    fn write_interaction_fixed(
        &mut self,
        fixed_index: i32,
        fixed_value: i32,
    ) -> Result<(), Self::Error>;
}

impl ActualFlagOwner for LevelState {
    type Error = LevelStateError;

    fn flags_level_base(&self) -> u16 {
        self.flags_level_base()
    }

    fn read_progress_flag(&self, id: ProgressFlagId) -> Result<Option<bool>, Self::Error> {
        match self.progress_flag(id) {
            Ok(value) => Ok(Some(value)),
            Err(LevelStateError::MissingProgressFlag { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write_progress_flag(&mut self, id: ProgressFlagId, value: bool) -> Result<(), Self::Error> {
        self.set_progress_flag(id, value)
    }
}

impl CurrentMemory for InitialMemory {
    type Error = LevelStateError;

    fn read_current_byte(&self, address: u32) -> Result<u8, Self::Error> {
        self.read_current_u8(address).map_err(Into::into)
    }

    fn observe_current_byte(&self, address: u32) -> Result<Option<u8>, Self::Error> {
        self.current_byte(address).map_err(Into::into)
    }

    fn write_current_byte(&mut self, address: u32, value: u8) -> Result<(), Self::Error> {
        self.write_current_u8(address, value).map_err(Into::into)
    }

    fn write_current(
        &mut self,
        address: u32,
        width: CurrentAccessWidth,
        value: u32,
    ) -> Result<(), Self::Error> {
        match width {
            CurrentAccessWidth::Byte => self.write_current_u8(address, value as u8),
            CurrentAccessWidth::Halfword => self.write_current_u16(address, value as u16),
            CurrentAccessWidth::Word => self.write_current_u32(address, value),
        }
        .map_err(Into::into)
    }
}

impl ActualByteOwner for LevelState {
    type Error = LevelStateError;

    fn read_interaction_fixed(&self, fixed_index: i32) -> Result<Option<i32>, Self::Error> {
        let address = address_of(fixed_index >> 12)?;
        self.initial_memory()
            .ok_or(LevelStateError::MissingInitialMemory {
                operation: "interaction-byte observation",
            })?
            .current_byte(address)
            .map(|byte| byte.map(|byte| i32::from(byte as i8) << 12))
            .map_err(Into::into)
    }

    fn write_interaction_fixed(
        &mut self,
        fixed_index: i32,
        fixed_value: i32,
    ) -> Result<(), Self::Error> {
        LevelState::write_interaction_fixed(self, fixed_index, fixed_value)
    }
}

impl ActualByteOwner for InteractionState {
    type Error = InteractionError;

    fn read_interaction_fixed(&self, fixed_index: i32) -> Result<Option<i32>, Self::Error> {
        match self.read_fixed(fixed_index) {
            Ok(value) => Ok(Some(value)),
            Err(InteractionError::MissingByte { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn write_interaction_fixed(
        &mut self,
        fixed_index: i32,
        fixed_value: i32,
    ) -> Result<(), Self::Error> {
        self.write_fixed(fixed_index, fixed_value)
    }
}

const INITIAL_WRITE_PC: u32 = 0x0006_9A5C;
const FIRST_BYTE_READ_PC: u32 = 0x0006_9038;
const SECOND_BYTE_READ_PC: u32 = 0x0006_9CDC;
const SECOND_FLAG_READ_PC: u32 = 0x0006_8FD0;
const LATER_WRITE_PCS: [u32; 4] = [0x0006_8260, 0x0006_8E28, 0x0006_8260, 0x0006_8E90];
const LATER_WRITE_VALUES: [u8; 4] = [0, 4, 0, 1];

/// Physical resolution of one progress ID under the current level base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FlagAddress {
    /// Original global or level array selected by the unsigned 200..255 test.
    pub region: ProgressRegion,
    /// Physical byte address before bit selection.
    pub address: u32,
    /// Signed byte index relative to the selected array base.
    pub byte_index: i32,
    /// Bit within the resolved byte.
    pub bit: u8,
}

/// Resolves a progress bit with the exact adjustment and arithmetic shift of `fn_00016DB8`.
pub fn progress_flag_address(id: ProgressFlagId, flags_level_base: u16) -> FlagAddress {
    let level_relative = (id.0.wrapping_sub(200) as u32) < 56;
    let (region, byte_base, index) = if level_relative {
        (
            ProgressRegion::Level,
            LEVEL_FLAG_RESET_BEGIN as i32,
            id.0.wrapping_add(i32::from(flags_level_base))
                .wrapping_sub(200),
        )
    } else {
        (ProgressRegion::Global, GLOBAL_FLAG_RESET_BEGIN as i32, id.0)
    };
    let adjusted = if index < 0 {
        index.wrapping_add(7)
    } else {
        index
    };
    let byte_index = adjusted >> 3;
    FlagAddress {
        region,
        address: byte_base.wrapping_add(byte_index) as u32,
        byte_index,
        bit: (index as u32 & 7) as u8,
    }
}

/// Epoch, stable actor, creation generation and resource identity required at every target event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct HistoryBinding {
    /// Caller-owned initialization epoch, not an absolute guest mark.
    pub epoch: u64,
    /// Stable native object identity supplied by the constructor owner.
    pub actor: ObjectId,
    /// DPSX creation-record offset associated with that object.
    pub record_offset: u32,
    /// Zero for legacy components; positive and strictly increasing for native actor creations.
    pub generation: u64,
}

/// One property-126/127 allocation in original script order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum AllocationSlot {
    /// `DPSX+0x61388`, the owned-flag read of the first constructed object.
    OwnedFlagB9560,
    /// `DPSX+0x69698`, property 126 into local 24.
    ByteLocal24,
    /// `DPSX+0x696A0`, property 127 into local 25.
    FlagLocal25,
    /// `DPSX+0x69734`, property 126 into local 27.
    ByteLocal27,
    /// `DPSX+0x69744`, property 127 into local 16.
    FlagLocal16,
}

impl AllocationSlot {
    const ORDER: [Self; 4] = [
        Self::ByteLocal24,
        Self::FlagLocal25,
        Self::ByteLocal27,
        Self::FlagLocal16,
    ];

    fn pc(self) -> u32 {
        match self {
            Self::OwnedFlagB9560 => 0x61388,
            Self::ByteLocal24 => 0x69698,
            Self::FlagLocal25 => 0x696A0,
            Self::ByteLocal27 => 0x69734,
            Self::FlagLocal16 => 0x69744,
        }
    }

    fn word(self) -> u32 {
        match self {
            Self::OwnedFlagB9560 => 0x0000_01B9,
            Self::ByteLocal24 | Self::ByteLocal27 => 0x007E_0007,
            Self::FlagLocal25 | Self::FlagLocal16 => 0x007F_0007,
        }
    }

    fn native_pc(self) -> u32 {
        match self {
            Self::OwnedFlagB9560 | Self::FlagLocal25 | Self::FlagLocal16 => 0x16C68,
            Self::ByteLocal24 | Self::ByteLocal27 => 0x16C50,
        }
    }
}

/// Recorded allocation, including the halfword counter transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct AllocationRecord {
    /// Source local and property site.
    pub slot: AllocationSlot,
    /// ID returned by the original allocator.
    pub id: u16,
    /// Counter value returned by the allocator.
    pub counter_before: u16,
    /// Wrapping halfword counter after allocation.
    pub counter_after: u16,
    /// DPSX property instruction.
    pub script_pc: u32,
    /// Raw property instruction word.
    pub script_word: u32,
    /// `fn_00016C50` or `fn_00016C68`.
    pub native_pc: u32,
    /// Allocator load/store width in bytes.
    pub width: u8,
}

/// One actual indexed-byte writer supplied by the VM or native-init handoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteWrite {
    /// Event identity.
    pub binding: HistoryBinding,
    /// DPSX writer instruction.
    pub script_pc: u32,
    /// `0x175` or own-byte `0x1B8` for actual events; legacy writers accept only `0x175`.
    pub script_word: u32,
    /// Byte index after the original arithmetic 20.12 shift.
    pub index: i32,
    /// Low byte stored by `fn_00016C80`.
    pub value: u8,
    /// Actual reaching branch predicate; a write is invalid when this is false.
    pub writer_condition: bool,
}

/// One actual indexed-byte read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRead {
    /// Event identity.
    pub binding: HistoryBinding,
    /// DPSX reader instruction.
    pub script_pc: u32,
    /// `0x173` or own-byte `0x1B7` for actual events; legacy readers accept only `0x173`.
    pub script_word: u32,
    /// Byte index after the original arithmetic 20.12 shift.
    pub index: i32,
}

/// One actual progress-flag read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagRead {
    /// Event identity.
    pub binding: HistoryBinding,
    /// DPSX reader instruction.
    pub script_pc: u32,
    /// `0x174` or own-flag `0x1B9` for actual events; legacy readers accept only `0x174`.
    pub script_word: u32,
    /// Progress ID after the original arithmetic 20.12 shift.
    pub id: ProgressFlagId,
}

/// Logical effect recorded for an interaction byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ByteEventKind {
    /// Zero established by the source-proven reset, not by sparse-map construction.
    Reset,
    /// Low-byte script write through `fn_00016C80`.
    Write,
    /// Signed-byte read through `fn_00016DA0`.
    Read,
}

/// One byte-history entry with its physical width and value transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ByteEvent {
    /// Reset, write or read.
    pub kind: ByteEventKind,
    /// Initialization epoch.
    pub epoch: u64,
    /// Target actor, or `None` for the global reset.
    pub actor: Option<ObjectId>,
    /// Target resource record, or `None` for the global reset.
    pub record_offset: Option<u32>,
    /// DPSX script position when the event has one.
    pub script_pc: Option<u32>,
    /// Raw script word when the event has one.
    pub script_word: Option<u32>,
    /// Actual store/load PC in US.GAM.
    pub native_pc: u32,
    /// Reset caller when applicable.
    pub reset_call_pc: Option<u32>,
    /// Physical access width in bytes.
    pub width: u8,
    /// Interaction index.
    pub index: i32,
    /// Previous signed byte, or `None` when no reaching value existed.
    pub before: Option<i8>,
    /// Signed byte after the write, or the value returned by the read.
    pub after: i8,
}

/// Logical effect recorded for a progress flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum FlagEventKind {
    /// Bit cleared by the source-proven reset.
    Reset,
    /// Bit read by `fn_00016DB8`.
    Read,
    /// Bit set or cleared by `fn_00016C94`.
    Write,
}

/// One flag-history entry with its physical address and value transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FlagEvent {
    /// Reset, read or write.
    pub kind: FlagEventKind,
    /// Initialization epoch.
    pub epoch: u64,
    /// Target actor, or `None` for the global reset.
    pub actor: Option<ObjectId>,
    /// Target resource record, or `None` for the global reset.
    pub record_offset: Option<u32>,
    /// DPSX script position when the event has one.
    pub script_pc: Option<u32>,
    /// Raw script word when the event has one.
    pub script_word: Option<u32>,
    /// Actual load/store PC in US.GAM.
    pub native_pc: u32,
    /// Reset caller when applicable.
    pub reset_call_pc: Option<u32>,
    /// Physical access width in bytes.
    pub width: u8,
    /// Original progress ID.
    pub id: ProgressFlagId,
    /// Resolved physical byte and bit.
    pub location: FlagAddress,
    /// Previous bit, or `None` when no reaching value existed.
    pub before: Option<bool>,
    /// Bit after the reset, or the value returned by the read.
    pub after: bool,
}

/// Direction of a failed physical-memory access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryOperation {
    /// Owner read failed before a write began.
    Read,
    /// Owner write failed; earlier writes remain in the ledger.
    Write,
}

/// Validation or existing-state failure at a causal-history boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HistoryError {
    /// The target cannot be reached without the exact constructed-resource prefix.
    ResourceOrder {
        /// Required records in construction order.
        expected: Vec<u32>,
        /// Records supplied by the constructor owner.
        actual: Vec<u32>,
    },
    /// The bound creation record is not the target script's record.
    Record {
        /// Required record offset.
        expected: u32,
        /// Supplied record offset.
        actual: u32,
    },
    /// An event belongs to another initialization epoch.
    Epoch {
        /// Bound epoch.
        expected: u64,
        /// Event epoch.
        actual: u64,
    },
    /// An event belongs to another stable actor.
    Actor {
        /// Bound actor.
        expected: ObjectId,
        /// Event actor.
        actual: ObjectId,
    },
    /// The same epoch cannot apply its initial reset twice.
    ResetAlreadyApplied {
        /// Epoch with an existing reset.
        epoch: u64,
    },
    /// Reset was attempted after allocations or other history had already begun.
    ResetAfterHistory {
        /// Epoch whose order was violated.
        epoch: u64,
    },
    /// An early owned-ID event was recorded without its reset or after target history began.
    ResetRequired {
        /// Script position whose causal prerequisite was violated.
        script_pc: u32,
    },
    /// Reset requires the source-derived target allocator state, not observed IDs.
    AllocatorState {
        /// Actual next low-half ID.
        next_byte: u16,
        /// Actual next high-half ID.
        next_flag: u16,
    },
    /// A requested physical address is outside the corresponding reset range.
    ResetRange {
        /// Address rejected before any reset write.
        address: u32,
    },
    /// Allocations arrived outside the four source script positions.
    AllocationOrder {
        /// Next required slot, or `None` after all four.
        expected: Option<AllocationSlot>,
        /// Supplied slot.
        actual: AllocationSlot,
    },
    /// An allocation ID differs from the source-derived counter transition.
    AllocationId {
        /// Allocation site.
        slot: AllocationSlot,
        /// Required ID.
        expected: u16,
        /// Actual returned ID.
        actual: u16,
    },
    /// A read/write was attempted before all four target allocations were recorded.
    AllocationRequired {
        /// Script position requesting the incomplete history.
        script_pc: u32,
    },
    /// A script word or position is outside the supported source-proven sites.
    UnexpectedSite {
        /// Supplied script position.
        script_pc: u32,
        /// Supplied raw script word.
        script_word: u32,
    },
    /// An event used an ID other than the one allocated for its local.
    UnexpectedId {
        /// Script position using the ID.
        script_pc: u32,
        /// Required ID.
        expected: i32,
        /// Supplied ID.
        actual: i32,
    },
    /// A constant-immediate writer carried a different value.
    UnexpectedValue {
        /// Writer position.
        script_pc: u32,
        /// Source-proven immediate byte.
        expected: u8,
        /// Actual byte.
        actual: u8,
    },
    /// The original branch did not reach the supplied writer.
    WriterCondition {
        /// Writer whose predicate was false.
        script_pc: u32,
    },
    /// Writer stages were duplicated, skipped or reordered.
    WriteOrder {
        /// Next required writer, or `None` after the complete saved path.
        expected: Option<u32>,
        /// Supplied writer.
        actual: u32,
    },
    /// The first byte-101 read was attempted without its initializing script writer.
    MissingWriter {
        /// Reader position.
        script_pc: u32,
        /// Missing writer position.
        writer_pc: u32,
    },
    /// Actual bindings must contain at least one constructed actor.
    EmptyBindings,
    /// A stable ObjectId was supplied twice in one actual epoch.
    DuplicateActor {
        /// Duplicated stable identity.
        actor: ObjectId,
    },
    /// A pending reset byte is duplicated, reordered or attributed to the wrong reset call.
    ResetObservation {
        /// Next address required by `RESET_RANGES`.
        expected_address: u32,
        /// Supplied completed-store address.
        actual_address: u32,
        /// Required `JAL fn_000657BC` site.
        expected_call_pc: u32,
        /// Supplied reset caller.
        actual_call_pc: u32,
    },
    /// Installation was requested before all three physical reset ranges completed.
    IncompleteReset {
        /// Pending initialization epoch.
        epoch: u64,
        /// Number of fully observed ranges.
        observed_ranges: usize,
        /// Required source range count.
        expected_ranges: usize,
    },
    /// A native creation used the reserved legacy generation zero.
    InvalidGeneration {
        /// Stable object identity with an invalid generation.
        actor: ObjectId,
        /// Reserved or otherwise invalid generation.
        generation: u64,
    },
    /// A new creation generation did not increase beyond every earlier generation of the object.
    NonIncreasingGeneration {
        /// Reused stable object identity.
        actor: ObjectId,
        /// Greatest generation previously registered, including retired bindings.
        previous: u64,
        /// Rejected new generation.
        actual: u64,
    },
    /// An event or retirement does not match the active creation generation.
    Generation {
        /// Stable object identity whose generation differs.
        actor: ObjectId,
        /// Active creation generation.
        expected: u64,
        /// Supplied stale or foreign generation.
        actual: u64,
    },
    /// An actual event names an actor absent from the active constructed binding set.
    UnknownActor {
        /// Unregistered stable identity.
        actor: ObjectId,
    },
    /// A typed current-memory address is misaligned or outside the 416-word array.
    CurrentAddress {
        /// First rejected address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// A current-memory owner rejected an actual access.
    Memory {
        /// Read or write direction.
        operation: MemoryOperation,
        /// Physical access address.
        address: u32,
        /// Physical width.
        width: u8,
    },
    /// The owner has a value but no reset or actual writer establishes its origin.
    MissingOrigin {
        /// Actual read site.
        script_pc: u32,
        /// Physical address lacking causal provenance.
        address: u32,
    },
    /// Causal history exists but the supplied owner has no corresponding value.
    MissingValue {
        /// Actual read site.
        script_pc: u32,
        /// Physical address missing from the owner.
        address: u32,
    },
    /// Actual owner bits differ from the reaching reset/writer chain.
    OwnerDiverged {
        /// Actual read site.
        script_pc: u32,
        /// Physical address of the mismatch.
        address: u32,
        /// Mask selecting compared bits.
        mask: u8,
        /// Masked value required by the causal chain.
        expected: u8,
        /// Masked value returned by the owner.
        actual: u8,
    },
    /// Existing sparse interaction state has no reaching value or is out of range.
    Interaction(InteractionError),
    /// Existing sparse level state has no reaching flag value.
    Level(LevelStateError),
}

impl fmt::Display for HistoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ResourceOrder { .. } => write!(f, "target resource construction order differs"),
            Self::Record { expected, actual } => {
                write!(f, "target record must be {expected:#x}, got {actual:#x}")
            }
            Self::Epoch { expected, actual } => {
                write!(f, "history epoch must be {expected}, got {actual}")
            }
            Self::Actor { expected, actual } => {
                write!(f, "history actor must be {}, got {}", expected.0, actual.0)
            }
            Self::ResetAlreadyApplied { epoch } => {
                write!(f, "initial reset was already applied for epoch {epoch}")
            }
            Self::ResetAfterHistory { epoch } => {
                write!(f, "initial reset follows other history in epoch {epoch}")
            }
            Self::ResetRequired { script_pc } => {
                write!(f, "initial reset is required before {script_pc:#x}")
            }
            Self::AllocatorState {
                next_byte,
                next_flag,
            } => write!(
                f,
                "reset requires source-derived IDs 100/428, got {next_byte}/{next_flag}"
            ),
            Self::ResetRange { address } => {
                write!(
                    f,
                    "address {address:#010x} is outside the source reset range"
                )
            }
            Self::AllocationOrder { expected, actual } => {
                write!(f, "allocation {actual:?} follows {expected:?} order")
            }
            Self::AllocationId {
                slot,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "allocation {slot:?} must return {expected}, got {actual}"
                )
            }
            Self::AllocationRequired { script_pc } => {
                write!(
                    f,
                    "four target allocations are required before {script_pc:#x}"
                )
            }
            Self::UnexpectedSite {
                script_pc,
                script_word,
            } => {
                write!(
                    f,
                    "unsupported history site {script_pc:#x} = {script_word:#010x}"
                )
            }
            Self::UnexpectedId {
                script_pc,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "history site {script_pc:#x} requires ID {expected}, got {actual}"
                )
            }
            Self::UnexpectedValue {
                script_pc,
                expected,
                actual,
            } => write!(
                f,
                "history writer {script_pc:#x} requires value {expected}, got {actual}"
            ),
            Self::WriterCondition { script_pc } => {
                write!(f, "writer {script_pc:#x} was not reached by its branch")
            }
            Self::WriteOrder { expected, actual } => {
                write!(
                    f,
                    "writer {actual:#x} does not match next writer {expected:?}"
                )
            }
            Self::MissingWriter {
                script_pc,
                writer_pc,
            } => {
                write!(
                    f,
                    "read {script_pc:#x} lacks reaching writer {writer_pc:#x}"
                )
            }
            Self::EmptyBindings => write!(f, "actual history requires constructed actor bindings"),
            Self::DuplicateActor { actor } => {
                write!(f, "actual actor {} was bound twice", actor.0)
            }
            Self::ResetObservation {
                expected_address,
                actual_address,
                expected_call_pc,
                actual_call_pc,
            } => write!(
                f,
                "reset store {actual_address:#010x} from {actual_call_pc:#x} does not match {expected_address:#010x} from {expected_call_pc:#x}"
            ),
            Self::IncompleteReset {
                epoch,
                observed_ranges,
                expected_ranges,
            } => write!(
                f,
                "epoch {epoch} reset has {observed_ranges}/{expected_ranges} complete ranges"
            ),
            Self::InvalidGeneration { actor, generation } => write!(
                f,
                "native actor {} has reserved generation {generation}",
                actor.0
            ),
            Self::NonIncreasingGeneration {
                actor,
                previous,
                actual,
            } => write!(
                f,
                "actor {} generation {actual} does not increase beyond {previous}",
                actor.0
            ),
            Self::Generation {
                actor,
                expected,
                actual,
            } => write!(
                f,
                "actor {} generation must be {expected}, got {actual}",
                actor.0
            ),
            Self::UnknownActor { actor } => {
                write!(
                    f,
                    "actual actor {} is absent from active constructor bindings",
                    actor.0
                )
            }
            Self::CurrentAddress { address, width } => write!(
                f,
                "current-memory access {address:#010x} width {width} is misaligned or out of range"
            ),
            Self::Memory {
                operation,
                address,
                width,
            } => write!(
                f,
                "current-memory {operation:?} failed at {address:#010x} width {width}"
            ),
            Self::MissingOrigin { script_pc, address } => write!(
                f,
                "read {script_pc:#x} at {address:#010x} has no reset or actual writer origin"
            ),
            Self::MissingValue { script_pc, address } => write!(
                f,
                "read {script_pc:#x} at {address:#010x} has provenance but no owner value"
            ),
            Self::OwnerDiverged {
                script_pc,
                address,
                mask,
                expected,
                actual,
            } => write!(
                f,
                "read {script_pc:#x} at {address:#010x} mask {mask:#x} expected {expected:#x}, got {actual:#x}"
            ),
            Self::Interaction(error) => error.fmt(f),
            Self::Level(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for HistoryError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Interaction(error) => Some(error),
            Self::Level(error) => Some(error),
            _ => None,
        }
    }
}

impl From<InteractionError> for HistoryError {
    fn from(error: InteractionError) -> Self {
        Self::Interaction(error)
    }
}

impl From<LevelStateError> for HistoryError {
    fn from(error: LevelStateError) -> Self {
        Self::Level(error)
    }
}

#[derive(Clone, Copy, Debug, Default, hp2_checkpoint::Snapshot)]
struct PhysicalByte {
    value: u8,
    origins: [Option<usize>; 8],
}

/// Mutable causal ledger over the existing interaction and level owners.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct ProgressHistory {
    runtime_binding: Option<runtime_binding::RuntimeBinding>,
    binding: HistoryBinding,
    reset_applied: bool,
    early_actor: Option<ObjectId>,
    early_allocations: Vec<AllocationRecord>,
    allocations: Vec<AllocationRecord>,
    next_owned_byte_id: u16,
    next_owned_flag_id: u16,
    bytes: BTreeMap<i32, Vec<ByteEvent>>,
    flags: BTreeMap<ProgressFlagId, Vec<FlagEvent>>,
    initial_write_seen: bool,
    later_write_count: usize,
    actual_bindings: Vec<HistoryBinding>,
    actual_generations: BTreeMap<ObjectId, u64>,
    actual_events: Vec<ActualEvent>,
    discarded_actual_events: usize,
    physical: BTreeMap<u32, PhysicalByte>,
    actual_reset_started: bool,
    actual_reset_complete: bool,
}

impl ProgressHistory {
    /// Binds a target only after the constructor owner proves the complete resource prefix.
    /// This is the legacy 028 component constructor; integrated execution uses [`PendingHistory`].
    pub fn new(
        epoch: u64,
        actor: ObjectId,
        record_offset: u32,
        constructed_records: &[u32],
    ) -> Result<Self, HistoryError> {
        if record_offset != TARGET_RECORD_OFFSET {
            return Err(HistoryError::Record {
                expected: TARGET_RECORD_OFFSET,
                actual: record_offset,
            });
        }
        if constructed_records != TARGET_RESOURCE_ORDER {
            return Err(HistoryError::ResourceOrder {
                expected: TARGET_RESOURCE_ORDER.to_vec(),
                actual: constructed_records.to_vec(),
            });
        }
        let binding = HistoryBinding {
            epoch,
            actor,
            record_offset,
            generation: 0,
        };
        Ok(Self::empty(binding, vec![binding]))
    }

    /// Creates a component ledger from constructed identities, without observing a startup reset.
    pub fn for_actors(epoch: u64, bindings: &[HistoryBinding]) -> Result<Self, HistoryError> {
        let primary = bindings
            .first()
            .copied()
            .ok_or(HistoryError::EmptyBindings)?;
        for binding in bindings {
            if binding.epoch != epoch {
                return Err(HistoryError::Epoch {
                    expected: epoch,
                    actual: binding.epoch,
                });
            }
            if bindings
                .iter()
                .filter(|candidate| candidate.actor == binding.actor)
                .take(2)
                .count()
                > 1
            {
                return Err(HistoryError::DuplicateActor {
                    actor: binding.actor,
                });
            }
        }
        Ok(Self::empty(primary, bindings.to_vec()))
    }

    fn from_pending(
        epoch: u64,
        bindings: &[HistoryBinding],
        actual_events: Vec<ActualEvent>,
        physical: BTreeMap<u32, PhysicalByte>,
    ) -> Result<Self, HistoryError> {
        let primary = bindings
            .first()
            .copied()
            .ok_or(HistoryError::EmptyBindings)?;
        for binding in bindings {
            if binding.epoch != epoch {
                return Err(HistoryError::Epoch {
                    expected: epoch,
                    actual: binding.epoch,
                });
            }
            if binding.generation == 0 {
                return Err(HistoryError::InvalidGeneration {
                    actor: binding.actor,
                    generation: binding.generation,
                });
            }
            if bindings
                .iter()
                .filter(|candidate| candidate.actor == binding.actor)
                .take(2)
                .count()
                > 1
            {
                return Err(HistoryError::DuplicateActor {
                    actor: binding.actor,
                });
            }
        }
        let mut history = Self::empty(primary, bindings.to_vec());
        history.actual_events = actual_events;
        history.physical = physical;
        history.actual_reset_started = true;
        history.actual_reset_complete = true;
        Ok(history)
    }

    fn empty(binding: HistoryBinding, actual_bindings: Vec<HistoryBinding>) -> Self {
        let actual_generations = actual_bindings
            .iter()
            .map(|binding| (binding.actor, binding.generation))
            .collect();
        Self {
            runtime_binding: None,
            binding,
            reset_applied: false,
            early_actor: None,
            early_allocations: Vec::new(),
            allocations: Vec::new(),
            next_owned_byte_id: 100,
            next_owned_flag_id: 428,
            bytes: BTreeMap::new(),
            flags: BTreeMap::new(),
            initial_write_seen: false,
            later_write_count: 0,
            actual_bindings,
            actual_generations,
            actual_events: Vec::new(),
            discarded_actual_events: 0,
            physical: BTreeMap::new(),
            actual_reset_started: false,
            actual_reset_complete: false,
        }
    }

    /// Legacy target identity required by the 028 component helpers.
    pub fn binding(&self) -> HistoryBinding {
        self.binding
    }

    /// Active constructor identities accepted by integrated VM/native hooks.
    pub fn actual_bindings(&self) -> &[HistoryBinding] {
        &self.actual_bindings
    }

    /// Looks up one active constructed identity for per-actor VM/bootstrap validation.
    pub fn actual_binding(&self, actor: ObjectId) -> Option<HistoryBinding> {
        self.actual_bindings
            .iter()
            .find(|binding| binding.actor == actor)
            .copied()
    }

    /// Registers a successful native creation before any of its script or native events.
    pub fn register_actual_binding(&mut self, binding: HistoryBinding) -> Result<(), HistoryError> {
        self.check_epoch(binding.epoch)?;
        if binding.generation == 0 {
            return Err(HistoryError::InvalidGeneration {
                actor: binding.actor,
                generation: binding.generation,
            });
        }
        if self.actual_binding(binding.actor).is_some() {
            return Err(HistoryError::DuplicateActor {
                actor: binding.actor,
            });
        }
        if let Some(previous) = self.actual_generations.get(&binding.actor).copied()
            && binding.generation <= previous
        {
            return Err(HistoryError::NonIncreasingGeneration {
                actor: binding.actor,
                previous,
                actual: binding.generation,
            });
        }
        self.actual_generations
            .insert(binding.actor, binding.generation);
        self.actual_bindings.push(binding);
        Ok(())
    }

    /// Retires only the exact active creation; historical memory events and generations remain.
    pub fn retire_actual_binding(&mut self, binding: HistoryBinding) -> Result<(), HistoryError> {
        self.check_actual_binding(binding)?;
        let index = self
            .actual_bindings
            .iter()
            .position(|candidate| candidate.actor == binding.actor)
            .ok_or(HistoryError::UnknownActor {
                actor: binding.actor,
            })?;
        self.actual_bindings.remove(index);
        Ok(())
    }

    /// Retained integrated events. This is complete unless `compact_diagnostics` was requested.
    /// Causal indices address this table and are valid until the next explicit compaction.
    pub fn actual_events(&self) -> &[ActualEvent] {
        &self.actual_events
    }

    /// Whether all three physical reset ranges completed in this epoch.
    pub const fn actual_reset_complete(&self) -> bool {
        self.actual_reset_complete
    }

    /// Stable identity of the first constructed object after its reached allocation, if any.
    pub const fn early_actor(&self) -> Option<ObjectId> {
        self.early_actor
    }

    /// Owned-ID effects of earlier constructed objects, before the four target allocations.
    pub fn early_allocations(&self) -> &[AllocationRecord] {
        &self.early_allocations
    }

    /// Allocation records in original script order.
    pub fn allocations(&self) -> &[AllocationRecord] {
        &self.allocations
    }

    /// Complete ledger for one interaction ID, or an empty slice before any event.
    pub fn byte_ledger(&self, index: i32) -> &[ByteEvent] {
        self.bytes.get(&index).map_or(&[], Vec::as_slice)
    }

    /// Complete ledger for one progress ID, or an empty slice before any event.
    pub fn flag_ledger(&self, id: ProgressFlagId) -> &[FlagEvent] {
        self.flags.get(&id).map_or(&[], Vec::as_slice)
    }

    /// Whether the initial writer and all four later saved-path writers actually executed.
    pub fn byte101_writer_history_complete(&self) -> bool {
        self.initial_write_seen && self.later_write_count == LATER_WRITE_PCS.len()
    }

    /// Applies only the legacy scoped effects of the three source-proven memset calls.
    ///
    /// This is not the full physical reset; integrated execution uses [`Self::apply_actual_reset`].
    /// The caller must invoke this before target allocations. Previous values are recorded but never
    /// used as reset inputs; missing previous values do not suppress the actual clear.
    pub fn apply_initial_reset(
        &mut self,
        epoch: u64,
        interaction: &mut InteractionState,
        level: &mut LevelState,
    ) -> Result<(), HistoryError> {
        self.check_epoch(epoch)?;
        if self.reset_applied {
            return Err(HistoryError::ResetAlreadyApplied { epoch });
        }
        if !self.allocations.is_empty() || !self.bytes.is_empty() || !self.flags.is_empty() {
            return Err(HistoryError::ResetAfterHistory { epoch });
        }
        let next_byte = level.next_owned_byte_id();
        let next_flag = level.next_owned_flag_id();
        if next_byte != 100 || next_flag != 428 {
            return Err(HistoryError::AllocatorState {
                next_byte,
                next_flag,
            });
        }
        for index in [TARGET_FIRST_BYTE_ID, TARGET_SECOND_BYTE_ID] {
            let address = address_of(index)?;
            if !(INTERACTION_RESET_BEGIN..INTERACTION_RESET_END).contains(&address) {
                return Err(HistoryError::ResetRange { address });
            }
        }
        for id in [TARGET_FIRST_FLAG_ID, TARGET_SECOND_FLAG_ID] {
            let location = progress_flag_address(id, level.flags_level_base());
            if !(GLOBAL_FLAG_RESET_BEGIN..GLOBAL_FLAG_RESET_END).contains(&location.address) {
                return Err(HistoryError::ResetRange {
                    address: location.address,
                });
            }
        }

        let old_first = previous_byte(interaction, TARGET_FIRST_BYTE_ID)?;
        let old_second = previous_byte(interaction, TARGET_SECOND_BYTE_ID)?;
        let old_first_flag = previous_flag(level, TARGET_FIRST_FLAG_ID)?;
        let old_second_flag = previous_flag(level, TARGET_SECOND_FLAG_ID)?;
        interaction.write_fixed(fixed_index(TARGET_FIRST_BYTE_ID)?, 0)?;
        interaction.write_fixed(fixed_index(TARGET_SECOND_BYTE_ID)?, 0)?;
        level.set_progress_flag(TARGET_FIRST_FLAG_ID, false)?;
        level.set_progress_flag(TARGET_SECOND_FLAG_ID, false)?;

        for (index, before) in [
            (TARGET_FIRST_BYTE_ID, old_first),
            (TARGET_SECOND_BYTE_ID, old_second),
        ] {
            self.bytes.entry(index).or_default().push(ByteEvent {
                kind: ByteEventKind::Reset,
                epoch,
                actor: None,
                record_offset: None,
                script_pc: None,
                script_word: None,
                native_pc: RESET_STORE_PC,
                reset_call_pc: Some(INTERACTION_RESET_CALL_PC),
                width: 1,
                index,
                before,
                after: 0,
            });
        }
        for (id, before) in [
            (TARGET_FIRST_FLAG_ID, old_first_flag),
            (TARGET_SECOND_FLAG_ID, old_second_flag),
        ] {
            let location = progress_flag_address(id, level.flags_level_base());
            self.flags.entry(id).or_default().push(FlagEvent {
                kind: FlagEventKind::Reset,
                epoch,
                actor: None,
                record_offset: None,
                script_pc: None,
                script_word: None,
                native_pc: RESET_STORE_PC,
                reset_call_pc: Some(GLOBAL_FLAG_RESET_CALL_PC),
                width: 1,
                id,
                location,
                before,
                after: false,
            });
        }
        self.reset_applied = true;
        Ok(())
    }

    /// Records the owned-ID allocation made by the first constructed object's `0x1B9`.
    /// The actual LevelState allocation has already happened; this only advances the causal ledger.
    pub fn record_early_owned_flag(
        &mut self,
        epoch: u64,
        actor: ObjectId,
        record_offset: u32,
        id: u16,
    ) -> Result<(), HistoryError> {
        self.check_epoch(epoch)?;
        if record_offset != 0xB9560 {
            return Err(HistoryError::Record {
                expected: 0xB9560,
                actual: record_offset,
            });
        }
        if !self.reset_applied || !self.allocations.is_empty() {
            return Err(HistoryError::ResetRequired { script_pc: 0x61388 });
        }
        if !self.early_allocations.is_empty() {
            return Err(HistoryError::AllocationOrder {
                expected: None,
                actual: AllocationSlot::OwnedFlagB9560,
            });
        }
        let expected = self.next_owned_flag_id;
        if id != expected {
            return Err(HistoryError::AllocationId {
                slot: AllocationSlot::OwnedFlagB9560,
                expected,
                actual: id,
            });
        }
        self.early_allocations.push(AllocationRecord {
            slot: AllocationSlot::OwnedFlagB9560,
            id,
            counter_before: expected,
            counter_after: expected.wrapping_add(1),
            script_pc: AllocationSlot::OwnedFlagB9560.pc(),
            script_word: AllocationSlot::OwnedFlagB9560.word(),
            native_pc: AllocationSlot::OwnedFlagB9560.native_pc(),
            width: 2,
        });
        self.next_owned_flag_id = expected.wrapping_add(1);
        self.early_actor = Some(actor);
        Ok(())
    }

    /// Records the already-executed B9560 flag read without reading or allocating again.
    pub fn record_early_flag_read(
        &mut self,
        epoch: u64,
        actor: ObjectId,
        record_offset: u32,
        id: u16,
        value: bool,
        level: &LevelState,
    ) -> Result<(), HistoryError> {
        self.check_epoch(epoch)?;
        if self.early_actor != Some(actor) || record_offset != 0xB9560 {
            return Err(HistoryError::Actor {
                expected: self.early_actor.unwrap_or(actor),
                actual: actor,
            });
        }
        let allocation = self
            .early_allocations
            .first()
            .ok_or(HistoryError::ResetRequired { script_pc: 0x61388 })?;
        if allocation.id != id {
            return Err(HistoryError::AllocationId {
                slot: AllocationSlot::OwnedFlagB9560,
                expected: allocation.id,
                actual: id,
            });
        }
        let id = ProgressFlagId(i32::from(id));
        if self
            .flags
            .get(&id)
            .is_some_and(|events| events.iter().any(|event| event.kind == FlagEventKind::Read))
        {
            return Err(HistoryError::WriteOrder {
                expected: None,
                actual: 0x61388,
            });
        }
        let reaching = self
            .flags
            .get(&id)
            .and_then(|events| events.last())
            .ok_or(HistoryError::ResetRequired { script_pc: 0x61388 })?
            .after;
        if value != reaching {
            return Err(HistoryError::UnexpectedValue {
                script_pc: 0x61388,
                expected: u8::from(reaching),
                actual: u8::from(value),
            });
        }
        self.flags.entry(id).or_default().push(FlagEvent {
            kind: FlagEventKind::Read,
            epoch,
            actor: Some(actor),
            record_offset: Some(record_offset),
            script_pc: Some(0x61388),
            script_word: Some(0x1B9),
            native_pc: 0x16E20,
            reset_call_pc: None,
            width: 1,
            id,
            location: progress_flag_address(id, level.flags_level_base()),
            before: Some(value),
            after: value,
        });
        Ok(())
    }

    /// Records the already-executed B9560 flag write without repeating its state transition.
    pub fn record_early_flag_write(
        &mut self,
        epoch: u64,
        actor: ObjectId,
        record_offset: u32,
        id: u16,
        value: bool,
        level: &LevelState,
    ) -> Result<(), HistoryError> {
        self.check_epoch(epoch)?;
        if self.early_actor != Some(actor) || record_offset != 0xB9560 {
            return Err(HistoryError::Actor {
                expected: self.early_actor.unwrap_or(actor),
                actual: actor,
            });
        }
        let id = ProgressFlagId(i32::from(id));
        let previous = self
            .flags
            .get(&id)
            .and_then(|events| events.last())
            .filter(|event| event.kind == FlagEventKind::Read)
            .map(|event| event.after)
            .ok_or(HistoryError::ResetRequired { script_pc: 0x6139C })?;
        // The supported branch is the false read at61388 followed by push1@61398 and1BA.
        if previous {
            return Err(HistoryError::WriterCondition { script_pc: 0x6139C });
        }
        if !value {
            return Err(HistoryError::UnexpectedValue {
                script_pc: 0x6139C,
                expected: 1,
                actual: 0,
            });
        }
        if self.flags.get(&id).is_some_and(|events| {
            events
                .iter()
                .any(|event| event.kind == FlagEventKind::Write)
        }) {
            return Err(HistoryError::WriteOrder {
                expected: None,
                actual: 0x6139C,
            });
        }
        let actual = level.progress_flag(id)?;
        if actual != value {
            return Err(HistoryError::UnexpectedValue {
                script_pc: 0x6139C,
                expected: u8::from(actual),
                actual: u8::from(value),
            });
        }
        self.flags.entry(id).or_default().push(FlagEvent {
            kind: FlagEventKind::Write,
            epoch,
            actor: Some(actor),
            record_offset: Some(record_offset),
            script_pc: Some(0x6139C),
            script_word: Some(0x1BA),
            native_pc: 0x16D64,
            reset_call_pc: None,
            width: 1,
            id,
            location: progress_flag_address(id, level.flags_level_base()),
            before: Some(previous),
            after: value,
        });
        Ok(())
    }

    /// Records an actual property-126/127 result without allocating a second ID.
    pub fn record_allocation(
        &mut self,
        binding: HistoryBinding,
        slot: AllocationSlot,
        id: u16,
    ) -> Result<(), HistoryError> {
        self.check_binding(binding)?;
        let expected_slot = AllocationSlot::ORDER.get(self.allocations.len()).copied();
        if expected_slot != Some(slot) {
            return Err(HistoryError::AllocationOrder {
                expected: expected_slot,
                actual: slot,
            });
        }
        let expected = match slot {
            AllocationSlot::ByteLocal24 | AllocationSlot::ByteLocal27 => self.next_owned_byte_id,
            AllocationSlot::FlagLocal25 | AllocationSlot::FlagLocal16 => self.next_owned_flag_id,
            AllocationSlot::OwnedFlagB9560 => {
                return Err(HistoryError::AllocationOrder {
                    expected: expected_slot,
                    actual: slot,
                });
            }
        };
        if id != expected {
            return Err(HistoryError::AllocationId {
                slot,
                expected,
                actual: id,
            });
        }
        if !self.reset_applied {
            return Err(HistoryError::ResetRequired {
                script_pc: slot.pc(),
            });
        }
        self.allocations.push(AllocationRecord {
            slot,
            id,
            counter_before: expected,
            counter_after: expected.wrapping_add(1),
            script_pc: slot.pc(),
            script_word: slot.word(),
            native_pc: slot.native_pc(),
            width: 2,
        });
        if matches!(
            slot,
            AllocationSlot::ByteLocal24 | AllocationSlot::ByteLocal27
        ) {
            self.next_owned_byte_id = expected.wrapping_add(1);
        } else {
            self.next_owned_flag_id = expected.wrapping_add(1);
        }
        Ok(())
    }

    /// Executes and records a supported indexed writer through the existing interaction owner.
    pub fn write_byte(
        &mut self,
        write: ByteWrite,
        interaction: &mut InteractionState,
    ) -> Result<(), HistoryError> {
        self.check_binding(write.binding)?;
        self.require_allocations(write.script_pc)?;
        if write.script_word != 0x175 || write.index != TARGET_SECOND_BYTE_ID {
            return Err(HistoryError::UnexpectedSite {
                script_pc: write.script_pc,
                script_word: write.script_word,
            });
        }
        if !write.writer_condition {
            return Err(HistoryError::WriterCondition {
                script_pc: write.script_pc,
            });
        }
        let expected_pc = if !self.initial_write_seen {
            Some(INITIAL_WRITE_PC)
        } else {
            LATER_WRITE_PCS.get(self.later_write_count).copied()
        };
        if expected_pc != Some(write.script_pc) {
            return Err(HistoryError::WriteOrder {
                expected: expected_pc,
                actual: write.script_pc,
            });
        }
        if self.initial_write_seen {
            let expected = LATER_WRITE_VALUES
                .get(self.later_write_count)
                .copied()
                .ok_or(HistoryError::WriteOrder {
                    expected: None,
                    actual: write.script_pc,
                })?;
            if write.value != expected {
                return Err(HistoryError::UnexpectedValue {
                    script_pc: write.script_pc,
                    expected,
                    actual: write.value,
                });
            }
        }
        let before = previous_byte(interaction, write.index)?;
        interaction.write_fixed(fixed_index(write.index)?, i32::from(write.value) << 12)?;
        let after = raw_byte(interaction.read_fixed(fixed_index(write.index)?)?);
        self.bytes.entry(write.index).or_default().push(ByteEvent {
            kind: ByteEventKind::Write,
            epoch: write.binding.epoch,
            actor: Some(write.binding.actor),
            record_offset: Some(write.binding.record_offset),
            script_pc: Some(write.script_pc),
            script_word: Some(write.script_word),
            native_pc: 0x16C90,
            reset_call_pc: None,
            width: 1,
            index: write.index,
            before,
            after,
        });
        if self.initial_write_seen {
            self.later_write_count =
                self.later_write_count
                    .checked_add(1)
                    .ok_or(HistoryError::WriteOrder {
                        expected: None,
                        actual: write.script_pc,
                    })?;
        } else {
            self.initial_write_seen = true;
        }
        Ok(())
    }

    /// Reads and records byte 100 or 101 without manufacturing missing state.
    pub fn read_byte(
        &mut self,
        read: ByteRead,
        interaction: &InteractionState,
    ) -> Result<i32, HistoryError> {
        self.check_binding(read.binding)?;
        self.require_allocations(read.script_pc)?;
        let expected_index = match read.script_pc {
            FIRST_BYTE_READ_PC => TARGET_FIRST_BYTE_ID,
            SECOND_BYTE_READ_PC => TARGET_SECOND_BYTE_ID,
            _ => {
                return Err(HistoryError::UnexpectedSite {
                    script_pc: read.script_pc,
                    script_word: read.script_word,
                });
            }
        };
        if read.script_word != 0x173 || read.index != expected_index {
            return Err(HistoryError::UnexpectedId {
                script_pc: read.script_pc,
                expected: expected_index,
                actual: read.index,
            });
        }
        if read.script_pc == SECOND_BYTE_READ_PC && !self.initial_write_seen {
            return Err(HistoryError::MissingWriter {
                script_pc: read.script_pc,
                writer_pc: INITIAL_WRITE_PC,
            });
        }
        let fixed = interaction.read_fixed(fixed_index(read.index)?)?;
        self.bytes.entry(read.index).or_default().push(ByteEvent {
            kind: ByteEventKind::Read,
            epoch: read.binding.epoch,
            actor: Some(read.binding.actor),
            record_offset: Some(read.binding.record_offset),
            script_pc: Some(read.script_pc),
            script_word: Some(read.script_word),
            native_pc: 0x16DAC,
            reset_call_pc: None,
            width: 1,
            index: read.index,
            before: Some(raw_byte(fixed)),
            after: raw_byte(fixed),
        });
        Ok(fixed)
    }

    /// Reads and records flag 429 at `DPSX+0x68FD0` without manufacturing a false default.
    /// Fresh execution proves that local 34 carries the second allocated ID here; flag 428 belongs
    /// to the earlier B9560 script at `0x61388/0x6139C`, not to this target read.
    pub fn read_flag(&mut self, read: FlagRead, level: &LevelState) -> Result<bool, HistoryError> {
        self.check_binding(read.binding)?;
        self.require_allocations(read.script_pc)?;
        if read.script_pc != SECOND_FLAG_READ_PC {
            return Err(HistoryError::UnexpectedSite {
                script_pc: read.script_pc,
                script_word: read.script_word,
            });
        }
        if read.script_word != 0x174 || read.id != TARGET_SECOND_FLAG_ID {
            return Err(HistoryError::UnexpectedId {
                script_pc: read.script_pc,
                expected: TARGET_SECOND_FLAG_ID.0,
                actual: read.id.0,
            });
        }
        let value = level.progress_flag(read.id)?;
        self.flags.entry(read.id).or_default().push(FlagEvent {
            kind: FlagEventKind::Read,
            epoch: read.binding.epoch,
            actor: Some(read.binding.actor),
            record_offset: Some(read.binding.record_offset),
            script_pc: Some(read.script_pc),
            script_word: Some(read.script_word),
            native_pc: 0x16E20,
            reset_call_pc: None,
            width: 1,
            id: read.id,
            location: progress_flag_address(read.id, level.flags_level_base()),
            before: Some(value),
            after: value,
        });
        Ok(value)
    }

    /// Applies the full physical reset through the one integrated LevelState memory owner.
    pub fn apply_actual_reset_to_level(
        &mut self,
        epoch: u64,
        level: &mut LevelState,
    ) -> Result<(), HistoryError> {
        let memory = level
            .initial_memory_mut()
            .ok_or(LevelStateError::MissingInitialMemory {
                operation: "actual progress reset",
            })?;
        self.apply_actual_reset(epoch, memory)
    }

    /// Applies all three physical memset ranges to the shared current-memory owner.
    ///
    /// This is only the three proven clears of `fn_00038900`, not its other side effects. Every
    /// successful store is logged before a later error is returned. A partial reset cannot be
    /// retried as though no writes happened. Values always come from and go to `memory`.
    pub fn apply_actual_reset<M: CurrentMemory>(
        &mut self,
        epoch: u64,
        memory: &mut M,
    ) -> Result<(), HistoryError> {
        self.check_epoch(epoch)?;
        if self.actual_reset_complete || self.reset_applied {
            return Err(HistoryError::ResetAlreadyApplied { epoch });
        }
        if self.actual_reset_started
            || !self.actual_events.is_empty()
            || !self.early_allocations.is_empty()
            || !self.allocations.is_empty()
            || !self.bytes.is_empty()
            || !self.flags.is_empty()
        {
            return Err(HistoryError::ResetAfterHistory { epoch });
        }

        let mut before_ranges = Vec::new();
        for range in RESET_RANGES {
            validate_current_range(range.begin, range.end.wrapping_sub(range.begin) as usize)?;
            let mut before = Vec::new();
            for address in range.begin..range.end {
                before.push(memory.observe_current_byte(address).map_err(Into::into)?);
            }
            before_ranges.push(before);
        }
        self.actual_reset_started = true;

        for (range, before) in RESET_RANGES.iter().zip(before_ranges.iter()) {
            for (offset, before) in before.iter().copied().enumerate() {
                let offset = u32::try_from(offset).map_err(|_| HistoryError::ResetRange {
                    address: range.begin,
                })?;
                let address = range
                    .begin
                    .checked_add(offset)
                    .ok_or(HistoryError::ResetRange {
                        address: range.begin,
                    })?;
                memory.write_current_byte(address, 0).map_err(Into::into)?;
                let logical = if (INTERACTION_RESET_BEGIN..INTERACTION_RESET_END).contains(&address)
                {
                    Some(LogicalAccess::Byte(
                        address.wrapping_sub(INTERACTION_RESET_BEGIN) as i32,
                    ))
                } else {
                    None
                };
                self.record_memory(MemoryEvent::one_byte(OneByteEvent {
                    kind: MemoryEventKind::Reset,
                    epoch,
                    binding: None,
                    site: None,
                    reset_call_pc: Some(range.call_pc),
                    address,
                    logical,
                    mask: 0xFF,
                    before,
                    after: 0,
                    origins: [None; 8],
                }));
            }
            self.actual_events
                .push(ActualEvent::ResetRange(ResetRangeEvent {
                    epoch,
                    range: *range,
                    bytes: before.len(),
                    memset_pc: RESET_MEMSET_PC,
                    store_pc: RESET_STORE_PC,
                }));
        }
        self.actual_reset_complete = true;
        Ok(())
    }

    /// Executes and records the real low-half allocator; no expected ID or allocation order is supplied.
    pub fn allocate_actual_byte(
        &mut self,
        binding: HistoryBinding,
        site: ActualSite,
        level: &mut LevelState,
    ) -> Result<u16, HistoryError> {
        self.check_actual_binding(binding)?;
        self.require_actual_reset(site.script_pc)?;
        if site.native_pc != 0x16C50 || !matches!(site.script_word, 0x007E_0007 | 0x1B7) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: site.script_pc,
                script_word: site.script_word,
            });
        }
        let before = level.next_owned_byte_id();
        let id = level.allocate_owned_byte_id().0;
        let after = level.next_owned_byte_id();
        self.actual_events
            .push(ActualEvent::Allocation(OwnedAllocationEvent {
                binding,
                kind: OwnedIdKind::Byte,
                id,
                counter_before: before,
                counter_after: after,
                site,
                width: 2,
            }));
        Ok(id)
    }

    /// Executes and records the real high-half allocator; no expected ID or allocation order is supplied.
    pub fn allocate_actual_flag(
        &mut self,
        binding: HistoryBinding,
        site: ActualSite,
        level: &mut LevelState,
    ) -> Result<u16, HistoryError> {
        self.check_actual_binding(binding)?;
        self.require_actual_reset(site.script_pc)?;
        if site.native_pc != 0x16C68 || !matches!(site.script_word, 0x007F_0007 | 0x1B9 | 0x1BA) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: site.script_pc,
                script_word: site.script_word,
            });
        }
        let before = level.next_owned_flag_id();
        let id = level.allocate_owned_flag_id().0;
        let after = level.next_owned_flag_id();
        self.actual_events
            .push(ActualEvent::Allocation(OwnedAllocationEvent {
                binding,
                kind: OwnedIdKind::Flag,
                id,
                counter_before: before,
                counter_after: after,
                site,
                width: 2,
            }));
        Ok(id)
    }

    /// Executes any reached `0x175`/`0x1B8` byte writer and records its actual transition.
    pub fn write_actual_byte<O: ActualByteOwner>(
        &mut self,
        write: ByteWrite,
        owner: &mut O,
    ) -> Result<(), HistoryError> {
        self.check_actual_binding(write.binding)?;
        if !matches!(write.script_word, 0x175 | 0x1B8) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: write.script_pc,
                script_word: write.script_word,
            });
        }
        if !write.writer_condition {
            return Err(HistoryError::WriterCondition {
                script_pc: write.script_pc,
            });
        }
        let address = address_of(write.index)?;
        let before = owner
            .read_interaction_fixed(fixed_index(write.index)?)
            .map_err(Into::into)?
            .map(|fixed| raw_byte(fixed) as u8);
        owner
            .write_interaction_fixed(fixed_index(write.index)?, i32::from(write.value) << 12)
            .map_err(Into::into)?;
        self.record_memory(MemoryEvent::one_byte(OneByteEvent {
            kind: MemoryEventKind::Write,
            epoch: write.binding.epoch,
            binding: Some(write.binding),
            site: Some(ActualSite {
                script_pc: write.script_pc,
                script_word: write.script_word,
                native_pc: 0x16C90,
            }),
            reset_call_pc: None,
            address,
            logical: Some(LogicalAccess::Byte(write.index)),
            mask: 0xFF,
            before,
            after: write.value,
            origins: [None; 8],
        }));
        Ok(())
    }

    /// Reads any reached `0x173`/`0x1B7`, requiring a causal origin rather than a golden PC or ID.
    pub fn read_actual_byte<O: ActualByteOwner>(
        &mut self,
        read: ByteRead,
        owner: &O,
    ) -> Result<i32, HistoryError> {
        self.check_actual_binding(read.binding)?;
        if !matches!(read.script_word, 0x173 | 0x1B7) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: read.script_pc,
                script_word: read.script_word,
            });
        }
        let address = address_of(read.index)?;
        let (expected, byte_origins) =
            self.causal_byte(address)
                .ok_or(HistoryError::MissingOrigin {
                    script_pc: read.script_pc,
                    address,
                })?;
        let fixed = owner
            .read_interaction_fixed(fixed_index(read.index)?)
            .map_err(Into::into)?
            .ok_or(HistoryError::MissingValue {
                script_pc: read.script_pc,
                address,
            })?;
        let actual = raw_byte(fixed) as u8;
        if actual != expected {
            return Err(HistoryError::OwnerDiverged {
                script_pc: read.script_pc,
                address,
                mask: 0xFF,
                expected,
                actual,
            });
        }
        let origins = std::array::from_fn(|index| {
            if index < 8 {
                byte_origins.get(index).copied().flatten()
            } else {
                None
            }
        });
        self.record_memory(MemoryEvent::one_byte(OneByteEvent {
            kind: MemoryEventKind::Read,
            epoch: read.binding.epoch,
            binding: Some(read.binding),
            site: Some(ActualSite {
                script_pc: read.script_pc,
                script_word: read.script_word,
                native_pc: 0x16DAC,
            }),
            reset_call_pc: None,
            address,
            logical: Some(LogicalAccess::Byte(read.index)),
            mask: 0xFF,
            before: Some(actual),
            after: actual,
            origins,
        }));
        Ok(fixed)
    }

    /// Executes any reached `0x176`/`0x1BA` flag writer without a value or PC whitelist.
    pub fn write_actual_flag<O: ActualFlagOwner>(
        &mut self,
        write: FlagWrite,
        owner: &mut O,
    ) -> Result<(), HistoryError> {
        self.check_actual_binding(write.binding)?;
        if !matches!(write.script_word, 0x176 | 0x1BA) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: write.script_pc,
                script_word: write.script_word,
            });
        }
        if !write.writer_condition {
            return Err(HistoryError::WriterCondition {
                script_pc: write.script_pc,
            });
        }
        let location = progress_flag_address(write.id, owner.flags_level_base());
        let before = owner.read_progress_flag(write.id).map_err(Into::into)?;
        owner
            .write_progress_flag(write.id, write.value)
            .map_err(Into::into)?;
        let mask = 1u8 << location.bit;
        let native_pc = match (location.region, write.value) {
            (ProgressRegion::Level, true) => 0x16CEC,
            (ProgressRegion::Level, false) => 0x16D28,
            (ProgressRegion::Global, true) => 0x16D64,
            (ProgressRegion::Global, false) => 0x16D9C,
        };
        self.record_memory(MemoryEvent::one_byte(OneByteEvent {
            kind: MemoryEventKind::Write,
            epoch: write.binding.epoch,
            binding: Some(write.binding),
            site: Some(ActualSite {
                script_pc: write.script_pc,
                script_word: write.script_word,
                native_pc,
            }),
            reset_call_pc: None,
            address: location.address,
            logical: Some(LogicalAccess::Flag(write.id)),
            mask,
            before: before.map(|value| u8::from(value) << location.bit),
            after: u8::from(write.value) << location.bit,
            origins: [None; 8],
        }));
        Ok(())
    }

    /// Reads any reached `0x174`/`0x1B9`; flag 210 at `0x69ED4` needs no special case.
    pub fn read_actual_flag<O: ActualFlagOwner>(
        &mut self,
        read: FlagRead,
        owner: &O,
    ) -> Result<bool, HistoryError> {
        self.check_actual_binding(read.binding)?;
        if !matches!(read.script_word, 0x174 | 0x1B9) {
            return Err(HistoryError::UnexpectedSite {
                script_pc: read.script_pc,
                script_word: read.script_word,
            });
        }
        let location = progress_flag_address(read.id, owner.flags_level_base());
        let (expected, origin) =
            self.causal_bit(location.address, location.bit)
                .ok_or(HistoryError::MissingOrigin {
                    script_pc: read.script_pc,
                    address: location.address,
                })?;
        let actual = owner
            .read_progress_flag(read.id)
            .map_err(Into::into)?
            .ok_or(HistoryError::MissingValue {
                script_pc: read.script_pc,
                address: location.address,
            })?;
        if actual != expected {
            return Err(HistoryError::OwnerDiverged {
                script_pc: read.script_pc,
                address: location.address,
                mask: 1u8 << location.bit,
                expected: u8::from(expected) << location.bit,
                actual: u8::from(actual) << location.bit,
            });
        }
        let mut byte_origins = [None; 8];
        if let Some(slot) = byte_origins.get_mut(location.bit as usize) {
            *slot = Some(origin);
        }
        let origins = std::array::from_fn(|index| {
            if index < 8 {
                byte_origins.get(index).copied().flatten()
            } else {
                None
            }
        });
        let native_pc = match location.region {
            ProgressRegion::Level => 0x16DF4,
            ProgressRegion::Global => 0x16E20,
        };
        let mask = 1u8 << location.bit;
        self.record_memory(MemoryEvent::one_byte(OneByteEvent {
            kind: MemoryEventKind::Read,
            epoch: read.binding.epoch,
            binding: Some(read.binding),
            site: Some(ActualSite {
                script_pc: read.script_pc,
                script_word: read.script_word,
                native_pc,
            }),
            reset_call_pc: None,
            address: location.address,
            logical: Some(LogicalAccess::Flag(read.id)),
            mask,
            before: Some(u8::from(actual) << location.bit),
            after: u8::from(actual) << location.bit,
            origins,
        }));
        Ok(actual)
    }

    /// Executes a typed byte/halfword/word write through the same current owner and records aliases.
    pub fn write_actual_current<M: CurrentMemory>(
        &mut self,
        write: CurrentWrite,
        memory: &mut M,
    ) -> Result<(), HistoryError> {
        self.check_actual_binding(write.binding)?;
        if !write.writer_condition {
            return Err(HistoryError::WriterCondition {
                script_pc: write.site.script_pc,
            });
        }
        validate_current_range(write.address, write.width.bytes())?;
        if !write.address.is_multiple_of(write.width.native_alignment()) {
            return Err(HistoryError::CurrentAddress {
                address: write.address,
                width: write.width.bytes() as u8,
            });
        }
        let mut before = Vec::new();
        for offset in 0..write.width.bytes() {
            let offset = u32::try_from(offset).map_err(|_| HistoryError::CurrentAddress {
                address: write.address,
                width: write.width.bytes() as u8,
            })?;
            let address =
                write
                    .address
                    .checked_add(offset)
                    .ok_or(HistoryError::CurrentAddress {
                        address: write.address,
                        width: write.width.bytes() as u8,
                    })?;
            before.push(memory.observe_current_byte(address).map_err(Into::into)?);
        }
        let after: Vec<_> = write
            .value
            .to_le_bytes()
            .into_iter()
            .take(write.width.bytes())
            .collect();
        memory
            .write_current(write.address, write.width, write.value)
            .map_err(Into::into)?;
        self.record_memory(MemoryEvent::typed_current(write, &before, &after));
        Ok(())
    }

    fn require_actual_reset(&self, script_pc: u32) -> Result<(), HistoryError> {
        if self.actual_reset_complete {
            Ok(())
        } else {
            Err(HistoryError::ResetRequired { script_pc })
        }
    }

    fn check_actual_binding(&self, binding: HistoryBinding) -> Result<(), HistoryError> {
        self.check_epoch(binding.epoch)?;
        let registered = self
            .actual_bindings
            .iter()
            .find(|candidate| candidate.actor == binding.actor)
            .ok_or(HistoryError::UnknownActor {
                actor: binding.actor,
            })?;
        if registered.generation != binding.generation {
            return Err(HistoryError::Generation {
                actor: binding.actor,
                expected: registered.generation,
                actual: binding.generation,
            });
        }
        if registered.record_offset != binding.record_offset {
            return Err(HistoryError::Record {
                expected: registered.record_offset,
                actual: binding.record_offset,
            });
        }
        Ok(())
    }

    fn causal_byte(&self, address: u32) -> Option<(u8, [Option<usize>; 8])> {
        let byte = self.physical.get(&address)?;
        if byte.origins.iter().any(Option::is_none) {
            return None;
        }
        Some((byte.value, byte.origins))
    }

    fn causal_bit(&self, address: u32, bit: u8) -> Option<(bool, usize)> {
        let byte = self.physical.get(&address)?;
        let origin = byte.origins.get(bit as usize).copied().flatten()?;
        let mask = 1u8 << bit;
        Some((byte.value & mask != 0, origin))
    }

    fn record_memory(&mut self, event: MemoryEvent) -> usize {
        record_memory(&mut self.actual_events, &mut self.physical, event)
    }

    fn require_allocations(&self, script_pc: u32) -> Result<(), HistoryError> {
        if self.allocations.len() == AllocationSlot::ORDER.len() {
            Ok(())
        } else {
            Err(HistoryError::AllocationRequired { script_pc })
        }
    }

    fn check_epoch(&self, epoch: u64) -> Result<(), HistoryError> {
        if self.binding.epoch == epoch {
            Ok(())
        } else {
            Err(HistoryError::Epoch {
                expected: self.binding.epoch,
                actual: epoch,
            })
        }
    }

    fn check_binding(&self, binding: HistoryBinding) -> Result<(), HistoryError> {
        self.check_epoch(binding.epoch)?;
        if binding.actor != self.binding.actor {
            return Err(HistoryError::Actor {
                expected: self.binding.actor,
                actual: binding.actor,
            });
        }
        if binding.record_offset != self.binding.record_offset {
            return Err(HistoryError::Record {
                expected: self.binding.record_offset,
                actual: binding.record_offset,
            });
        }
        Ok(())
    }
}

fn record_memory(
    actual_events: &mut Vec<ActualEvent>,
    physical: &mut BTreeMap<u32, PhysicalByte>,
    event: MemoryEvent,
) -> usize {
    let index = actual_events.len();
    if event.kind != MemoryEventKind::Read {
        for (offset, mask) in event
            .masks
            .iter()
            .copied()
            .take(event.width as usize)
            .enumerate()
        {
            if mask == 0 {
                continue;
            }
            let address = event.address.wrapping_add(offset as u32);
            let after = event.after.get(offset).copied().map_or(0, |value| value);
            let physical = physical.entry(address).or_default();
            for bit in 0..8u8 {
                let bit_mask = 1u8 << bit;
                if mask & bit_mask == 0 {
                    continue;
                }
                if after & bit_mask == 0 {
                    physical.value &= !bit_mask;
                } else {
                    physical.value |= bit_mask;
                }
                if let Some(origin) = physical.origins.get_mut(bit as usize) {
                    *origin = Some(index);
                }
            }
        }
    }
    actual_events.push(ActualEvent::Memory(event));
    index
}

struct OneByteEvent {
    kind: MemoryEventKind,
    epoch: u64,
    binding: Option<HistoryBinding>,
    site: Option<ActualSite>,
    reset_call_pc: Option<u32>,
    address: u32,
    logical: Option<LogicalAccess>,
    mask: u8,
    before: Option<u8>,
    after: u8,
    origins: [Option<usize>; 8],
}

impl MemoryEvent {
    fn one_byte(event: OneByteEvent) -> Self {
        let (script_pc, script_word, native_pc) = match event.site {
            Some(site) => (Some(site.script_pc), Some(site.script_word), site.native_pc),
            None => (None, None, RESET_STORE_PC),
        };
        Self {
            kind: event.kind,
            epoch: event.epoch,
            binding: event.binding,
            script_pc,
            script_word,
            native_pc,
            reset_call_pc: event.reset_call_pc,
            address: event.address,
            width: 1,
            logical: event.logical,
            masks: std::array::from_fn(|index| if index == 0 { event.mask } else { 0 }),
            before: std::array::from_fn(|index| if index == 0 { event.before } else { None }),
            after: std::array::from_fn(|index| if index == 0 { event.after } else { 0 }),
            origins: event
                .origins
                .iter()
                .enumerate()
                .filter_map(|(bit, origin)| {
                    let origin = (*origin)?;
                    u8::try_from(bit).ok().map(|bit| (bit, origin))
                })
                .collect(),
        }
    }

    fn typed_current(write: CurrentWrite, before: &[Option<u8>], after: &[u8]) -> Self {
        let width = write.width.bytes();
        Self {
            kind: MemoryEventKind::Write,
            epoch: write.binding.epoch,
            binding: Some(write.binding),
            script_pc: Some(write.site.script_pc),
            script_word: Some(write.site.script_word),
            native_pc: write.site.native_pc,
            reset_call_pc: None,
            address: write.address,
            width: width as u8,
            logical: None,
            masks: std::array::from_fn(|index| if index < width { 0xFF } else { 0 }),
            before: std::array::from_fn(|index| before.get(index).copied().flatten()),
            after: std::array::from_fn(|index| after.get(index).copied().map_or(0, |value| value)),
            origins: Vec::new(),
        }
    }
}

fn validate_current_range(address: u32, width: usize) -> Result<(), HistoryError> {
    let width_u32 = u32::try_from(width).map_err(|_| HistoryError::CurrentAddress {
        address,
        width: u8::MAX,
    })?;
    let end = address
        .checked_add(width_u32)
        .ok_or(HistoryError::CurrentAddress {
            address,
            width: width_u32 as u8,
        })?;
    if address < CURRENT_BEGIN || end > CURRENT_END {
        return Err(HistoryError::CurrentAddress {
            address,
            width: width_u32 as u8,
        });
    }
    Ok(())
}

fn fixed_index(index: i32) -> Result<i32, InteractionError> {
    index
        .checked_shl(12)
        .ok_or(InteractionError::AddressOutOfRange {
            index,
            address: i64::from(index) << 12,
        })
}

fn raw_byte(fixed: i32) -> i8 {
    (fixed >> 12) as i8
}

fn previous_byte(state: &InteractionState, index: i32) -> Result<Option<i8>, HistoryError> {
    match state.read_fixed(fixed_index(index)?) {
        Ok(value) => Ok(Some(raw_byte(value))),
        Err(InteractionError::MissingByte { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn previous_flag(state: &LevelState, id: ProgressFlagId) -> Result<Option<bool>, HistoryError> {
    match state.progress_flag(id) {
        Ok(value) => Ok(Some(value)),
        Err(LevelStateError::MissingProgressFlag { .. }) => Ok(None),
        Err(error) => Err(error.into()),
    }
}
