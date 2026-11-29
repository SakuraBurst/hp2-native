//! Source-ordered initial construction and post-loader object scheduling.
//!
//! The loader reads its creation count from `LHU(header+4)` and its relocated records from
//! `word(header+0x30)`, walks 64-byte records, skips `record+0x3C & 0x0400`, and dispatches ordinary
//! records to [`actor_bootstrap::construct`] and nonzero pool variants to the secondary branch.
//! One owner retains pool/frame effects and sparse payload ranges. Ordinary and secondary allocator
//! hooks are emitted at their native operations through the constructor observer. The separate
//! scheduler reads linked active lists, saves the next object before callbacks and
//! never treats resource order as the post-loader order. It does not run script bytecode itself or
//! import a checkpoint object/frame history.

use std::fmt;

use hp2_potter_static_world::Executable;
use hp2_potter_static_world::dpsx::DpsxWorld;

use crate::actor_bootstrap::{
    self, BootstrapError, Constructed, Construction, ConstructionInputs, CreationRecord,
    FrameAllocator, FrameId, ObjectId, ObjectPool, Resource,
};
use crate::actor_init::{DpsxOffset, Value};
use crate::initial_execution::{InitialExecution, InitialGlobals, InitialRun};
use crate::level_state::LevelState;
use crate::world::World;

#[path = "initial_pools.rs"]
mod initial_pools;

#[path = "dynamic_startup.rs"]
mod dynamic_startup;

#[path = "initial_world.rs"]
mod initial_world;
pub use initial_world::InitialWorldInputs;

#[path = "initial_pool_residue.rs"]
mod initial_pool_residue;

#[path = "initial_physical_pools.rs"]
mod initial_physical_pools;

#[path = "live_scheduler.rs"]
mod live_scheduler;

#[path = "initial_removal.rs"]
mod initial_removal;

pub use initial_pools::{
    FrameAllocation, FrameBlock, FrameBlockMetadata, FrameBlocks, FrameByteWrite, FrameError,
    FrameEvent, FramePayloadRange, FramePayloadSnapshot, FramePayloadValue, PoolError,
    ResolvedFrameAddress, SecondaryConstructed, SecondaryConstruction, SecondaryConstructionInputs,
    SecondaryError, SecondaryFrameAddress, SecondaryMatrixScaleSource, SecondaryObject,
    SecondaryPool, SecondaryTailScales, SecondaryValue,
};

/// Loader instruction that reads the creation-record count.
pub const CREATION_COUNT_READ_PC: u32 = 0x0003_BE48;
/// Loader instruction that reads the relocated creation-record pointer.
pub const CREATION_RECORDS_READ_PC: u32 = 0x0003_BE44;
/// Loader instruction that reads the skip flags of the current record.
pub const CREATION_SKIP_READ_PC: u32 = 0x0003_BE68;
/// Constructor instruction that reads `record+0x26` for the secondary-pool predicate.
pub const CONSTRUCTOR_VARIANT_READ_PC: u32 = 0x0003_966C;
/// Constructor call in the loader. Its return is `0x0003BF58`; neither is a VM entry.
pub const CONSTRUCTOR_CALL_PC: u32 = 0x0003_BF50;
/// Caller instruction that loads the explicit frame-reset capacity from `0x0007DFC0`.
pub const FRAME_CAPACITY_READ_PC: u32 = 0x0003_BFB0;
/// Caller instruction that passes that word to `fn_00048524`.
pub const FRAME_RESET_CALL_PC: u32 = 0x0003_C030;
/// Original frame release and neighbour-coalescing helper.
pub const FRAME_FREE_PC: u32 = 0x0004_82E0;
/// Object-phase call to the existing VM, after the loader and its caller have returned.
pub const OBJECT_VM_CALL_PC: u32 = 0x0003_AD88;
/// Constructor entry used by the loader.
pub const CONSTRUCTOR_ENTRY_PC: u32 = 0x0003_9618;
/// First instruction after the constructor call in the loader.
pub const CONSTRUCTOR_RETURN_PC: u32 = 0x0003_BF58;
/// Allocation wrapper entered by both constructor variants.
pub const FRAME_REQUEST_PC: u32 = 0x0004_8584;
/// First-fit allocator entered by the wrapper.
pub const FRAME_FIRST_FIT_PC: u32 = 0x0004_83DC;
/// Allocator return, whose delay slot moves the payload to `v0`.
pub const FRAME_ALLOCATION_RETURN_PC: u32 = 0x0004_851C;
/// Wrapper instruction after the allocator call.
pub const FRAME_WRAPPER_RESUME_PC: u32 = 0x0004_859C;
/// Wrapper call to the byte-wise fill, with `request << 2` in its delay slot.
pub const FRAME_ZERO_FILL_CALL_PC: u32 = 0x0004_85AC;
/// Byte-wise fill entered by the allocation wrapper.
pub const FRAME_MEMSET_PC: u32 = 0x0006_57BC;
/// Actual byte store in the fill loop.
pub const FRAME_MEMSET_STORE_PC: u32 = 0x0006_57D4;
/// Wrapper return after its zero-fill call.
pub const FRAME_ZEROED_PC: u32 = 0x0004_85C8;
/// Primary-loop save of `obj+0x0C` before all three callbacks.
pub const OBJECT_SAVE_NEXT_PC: u32 = 0x0003_ACC4;
/// Primary-loop saved-next reload after all three callbacks.
pub const OBJECT_NEXT_PC: u32 = 0x0003_AD9C;
/// Post-VM stores before the saved-next reload.
pub const OBJECT_DONE_PC: u32 = 0x0003_AD90;
/// Secondary-loop save of `obj+0x0C` before its callbacks.
pub const SECONDARY_OBJECT_SAVE_NEXT_PC: u32 = 0x0003_ADDC;
/// Secondary-loop call to the existing VM.
pub const SECONDARY_OBJECT_VM_CALL_PC: u32 = 0x0003_AE24;
/// Secondary-loop saved-next reload after its callbacks.
pub const SECONDARY_OBJECT_NEXT_PC: u32 = 0x0003_AE30;
/// Primary object record size established by the reset loop.
pub const PRIMARY_OBJECT_STRIDE: u32 = 0x16C;
/// Secondary object record size established by the reset loop.
pub const SECONDARY_OBJECT_STRIDE: u32 = 0xCC;
/// Resource identity of the initial NPC whose preceding history is reconstructed by task 027d.
pub const TARGET_RECORD: u32 = actor_bootstrap::BURROW_CREATION_RECORD;

/// Original DPSX bytes and loader-established relocations.
#[derive(Clone, Copy, Debug)]
pub struct InitialResource<'a> {
    bytes: &'a [u8],
    parsed: &'a DpsxWorld,
}

impl<'a> InitialResource<'a> {
    /// Borrows the same resource used by the ordinary constructor.
    pub const fn new(bytes: &'a [u8], parsed: &'a DpsxWorld) -> Self {
        Self { bytes, parsed }
    }

    /// Returns the existing constructor's resource view.
    pub fn constructor_resource(self) -> Resource<'a> {
        Resource::new(self.bytes, self.parsed)
    }

    fn half(self, offset: u32) -> Result<u16, InitialError> {
        let at = usize::try_from(offset).map_err(|_| InitialError::Resource { offset })?;
        let end = at.checked_add(2).ok_or(InitialError::Resource { offset })?;
        let bytes = self
            .bytes
            .get(at..end)
            .ok_or(InitialError::Resource { offset })?;
        let mut half = [0u8; 2];
        for (destination, source) in half.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(u16::from_le_bytes(half))
    }

    fn word(self, offset: u32) -> Result<u32, InitialError> {
        let at = usize::try_from(offset).map_err(|_| InitialError::Resource { offset })?;
        let end = at.checked_add(4).ok_or(InitialError::Resource { offset })?;
        let bytes = self
            .bytes
            .get(at..end)
            .ok_or(InitialError::Resource { offset })?;
        let mut word = [0u8; 4];
        for (destination, source) in word.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(u32::from_le_bytes(word))
    }

    fn byte(self, offset: u32) -> Result<u8, InitialError> {
        let at = usize::try_from(offset).map_err(|_| InitialError::Resource { offset })?;
        self.bytes
            .get(at)
            .copied()
            .ok_or(InitialError::Resource { offset })
    }

    /// Reads one actual script word without dispatching it.
    pub fn script_word(self, offset: DpsxOffset) -> Result<u32, InitialError> {
        self.word(offset.0)
    }

    /// Decodes the loader's creation table and both distinct object capacities.
    pub fn creation_table(self) -> Result<CreationTable, InitialError> {
        let header = &self.parsed.world_header_bytes;
        let count = header_half(header, 4)?;
        let secondary_capacity = header_word(header, 0x34)?;
        let primary_capacity = self.constructor_resource().primary_object_capacity()?;
        let header_offset =
            u32::try_from(self.parsed.world_header).map_err(|_| InitialError::SizeOverflow)?;
        let relocation_offset = header_offset
            .checked_add(0x30)
            .ok_or(InitialError::SizeOverflow)?;
        let records = self
            .parsed
            .relocations
            .get(&relocation_offset)
            .copied()
            .ok_or(InitialError::MissingRelocation {
                offset: relocation_offset,
            })?
            .ok_or(InitialError::NullCreationRecords {
                offset: relocation_offset,
            })?;
        let table = CreationTable {
            count,
            records: DpsxOffset(records),
            primary_capacity,
            secondary_capacity,
        };
        let byte_len = usize::from(count)
            .checked_mul(0x40)
            .ok_or(InitialError::SizeOverflow)?;
        let start =
            usize::try_from(records).map_err(|_| InitialError::Resource { offset: records })?;
        let end = start
            .checked_add(byte_len)
            .ok_or(InitialError::SizeOverflow)?;
        self.bytes
            .get(start..end)
            .ok_or(InitialError::Resource { offset: records })?;
        Ok(table)
    }

    /// Decodes one record's dispatch and frame-size fields in original widths.
    pub fn record(
        self,
        table: CreationTable,
        index: u16,
    ) -> Result<RecordDescriptor, InitialError> {
        if index >= table.count {
            return Err(InitialError::RecordIndex {
                index,
                count: table.count,
            });
        }
        let relative = u32::from(index)
            .checked_mul(0x40)
            .ok_or(InitialError::SizeOverflow)?;
        let offset = table
            .records
            .0
            .checked_add(relative)
            .ok_or(InitialError::SizeOverflow)?;
        let flags_offset = offset.checked_add(0x3C).ok_or(InitialError::SizeOverflow)?;
        let variant_offset = offset.checked_add(0x26).ok_or(InitialError::SizeOverflow)?;
        let frame_base_offset = offset.checked_add(0x24).ok_or(InitialError::SizeOverflow)?;
        let operands_offset = offset.checked_add(0x1C).ok_or(InitialError::SizeOverflow)?;
        let events_offset = offset.checked_add(0x28).ok_or(InitialError::SizeOverflow)?;
        let extra_offset = offset.checked_add(0x30).ok_or(InitialError::SizeOverflow)?;
        let flags = self.half(flags_offset)?;
        let variant = self.half(variant_offset)?;
        let frame_base_words = self.half(frame_base_offset)?;
        let operand_count = self.word(operands_offset)?;
        let event_count = self.byte(events_offset)?;
        let extra_frame_words = self.word(extra_offset)? & 0x3FFF_FFFF;
        let allocated_words = usize::from(frame_base_words)
            .checked_add(20)
            .and_then(|words| words.checked_add(usize::from(event_count) * 4))
            .and_then(|words| {
                usize::try_from(extra_frame_words)
                    .ok()
                    .and_then(|extra| words.checked_add(extra))
            })
            .ok_or(InitialError::SizeOverflow)?;
        Ok(RecordDescriptor {
            index,
            offset,
            skip: flags & 0x0400 != 0,
            variant,
            frame_base_words,
            operand_count,
            event_count,
            extra_frame_words,
            allocated_words,
        })
    }
}

fn header_half(bytes: &[u8], offset: u32) -> Result<u16, InitialError> {
    let at = usize::try_from(offset).map_err(|_| InitialError::WorldHeader { offset })?;
    let end = at
        .checked_add(2)
        .ok_or(InitialError::WorldHeader { offset })?;
    let bytes = bytes
        .get(at..end)
        .ok_or(InitialError::WorldHeader { offset })?;
    let mut half = [0u8; 2];
    for (destination, source) in half.iter_mut().zip(bytes.iter()) {
        *destination = *source;
    }
    Ok(u16::from_le_bytes(half))
}

fn header_word(bytes: &[u8], offset: u32) -> Result<u32, InitialError> {
    let at = usize::try_from(offset).map_err(|_| InitialError::WorldHeader { offset })?;
    let end = at
        .checked_add(4)
        .ok_or(InitialError::WorldHeader { offset })?;
    let bytes = bytes
        .get(at..end)
        .ok_or(InitialError::WorldHeader { offset })?;
    let mut word = [0u8; 4];
    for (destination, source) in word.iter_mut().zip(bytes.iter()) {
        *destination = *source;
    }
    Ok(u32::from_le_bytes(word))
}

/// Loader-established creation table. Primary `LHU(header+8)` and secondary `word(header+0x34)`
/// are intentionally different fields and widths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreationTable {
    /// Number of 64-byte records from `LHU(header+4)`.
    pub count: u16,
    /// Relocated first record from `word(header+0x30)`.
    pub records: DpsxOffset,
    /// Primary object capacity from `LHU(header+8)`.
    pub primary_capacity: u16,
    /// Secondary object capacity from `word(header+0x34)`.
    pub secondary_capacity: u32,
}

/// Resource fields needed before constructor dispatch. The frame base is the low halfword read by
/// `LHU(record+0x24)` at `0x0003BF44`, not the full word containing the pool predicate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordDescriptor {
    /// Zero-based resource order.
    pub index: u16,
    /// Stable DPSX identity of this record.
    pub offset: u32,
    /// Whether `record+0x3C & 0x0400` skips the constructor call.
    pub skip: bool,
    /// Value of `LHU(record+0x26)`: zero selects primary, any nonzero value selects secondary.
    pub variant: u16,
    /// Original `a3`, read as a halfword.
    pub frame_base_words: u16,
    /// Number of operands consumed by construction or its exhaustion helper.
    pub operand_count: u32,
    /// Low-byte event-slot count.
    pub event_count: u8,
    /// Extra allocation words after the original 30-bit mask.
    pub extra_frame_words: u32,
    /// Requested payload words, excluding the three-word free-block metadata.
    pub allocated_words: usize,
}

/// Object pool identity; host indices from different pools are never interchangeable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, hp2_checkpoint::Snapshot)]
pub enum PoolKind {
    /// `0x0007F430` count and `0x0007DCBC` free head.
    Primary,
    /// `0x0007F3BC` count and `0x0007DCC4` free head.
    Secondary,
}

/// One completed loader outcome. A failing record is reported by [`InitialError`] and does not get
/// a fabricated successful event.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum InitialEvent {
    /// The loader skipped this record before constructing its temporary arguments.
    Skipped {
        /// Resource index.
        index: u16,
        /// Record offset.
        record: u32,
    },
    /// Object exhaustion consumed the operands and returned zero; the loader continues.
    Exhausted {
        /// Resource index.
        index: u16,
        /// Record offset.
        record: u32,
        /// Pool that had no available record.
        pool: PoolKind,
        /// Number of consumed operands.
        consumed_operands: u32,
    },
    /// Existing native construction returned and linked an object.
    Created {
        /// Resource index.
        index: u16,
        /// Record offset.
        record: u32,
        /// Pool used by the dispatched variant.
        pool: PoolKind,
        /// Stable object handle in that pool.
        object: ObjectId,
        /// Stable frame handle.
        frame: FrameId,
    },
}

/// External inputs of the initial loader, kept separate by constructor variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitialConstructionInputs {
    /// Inputs of the existing ordinary constructor.
    pub ordinary: ConstructionInputs,
    /// Residual loader-stack input used only by the secondary branch.
    pub secondary: SecondaryConstructionInputs,
}

/// Pool-tagged stable object identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PoolObject {
    /// Pool that allocated the object.
    pub pool: PoolKind,
    /// Index within that pool.
    pub object: ObjectId,
}

/// Guest bases used only for scalar object-address compatibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct GuestObjectLayout {
    /// Address of primary `ObjectId(0)`.
    pub primary_base: u32,
    /// Address of secondary `ObjectId(0)`.
    pub secondary_base: u32,
}

impl GuestObjectLayout {
    /// Converts a typed identity using the source stride, with checked address arithmetic.
    pub fn address(self, object: PoolObject) -> Result<u32, InitialError> {
        let (base, stride) = match object.pool {
            PoolKind::Primary => (self.primary_base, PRIMARY_OBJECT_STRIDE),
            PoolKind::Secondary => (self.secondary_base, SECONDARY_OBJECT_STRIDE),
        };
        let index = u32::try_from(object.object.0).map_err(|_| InitialError::SizeOverflow)?;
        let displacement = index
            .checked_mul(stride)
            .ok_or(InitialError::SizeOverflow)?;
        base.checked_add(displacement)
            .ok_or(InitialError::SizeOverflow)
    }
}

/// Observable state of one object pool at a native stage.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialPoolSnapshot {
    /// Number of allocated records, including a partially constructed current record.
    pub active_count: u32,
    /// Current linked-list head, distinct from allocation count. The secondary list can be headed
    /// by a primary object (see [`SecondaryPool::active`]), so the head carries its own pool.
    pub active_head: Option<PoolObject>,
    /// Number of records remaining in the free list.
    pub free_count: usize,
    /// Free-list head when the pool API exposes it; outer `None` means not observed, not null.
    pub free_head: Option<Option<ObjectId>>,
}

/// Both pool snapshots captured at the same stage.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialPoolsSnapshot {
    /// Primary pool state.
    pub primary: InitialPoolSnapshot,
    /// Secondary pool state.
    pub secondary: InitialPoolSnapshot,
}

/// Frame owner state at one allocator stage.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialFrameSnapshot {
    /// Complete linked metadata owned at this point, not a final-state projection.
    pub blocks: Vec<FrameBlockMetadata>,
    /// Sum of currently free payload sizes.
    pub remaining_words: usize,
    /// First free header in link order.
    pub next_free_header_word: Option<u32>,
    /// First free payload in link order.
    pub next_free_payload_word: Option<u32>,
    /// Allocation returned by the current call, if it has returned.
    pub allocation: Option<FrameAllocation>,
    /// Number of requested payload words cleared by the wrapper, if that stage has completed.
    pub zeroed_words: Option<usize>,
    /// Known and residual payload ranges of every allocation, including older blocks.
    pub payloads: Vec<FramePayloadSnapshot>,
}

/// Observed pool, block and sparse payload state; unrepresented object/World fields are not claimed.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialStageSnapshot {
    /// Both object pools.
    pub pools: InitialPoolsSnapshot,
    /// Frame allocator, metadata and sparse payload status.
    pub frames: InitialFrameSnapshot,
}

/// Before/after state retained at a native stage.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialStageTransition {
    /// State immediately before the stage's effects.
    pub before: InitialStageSnapshot,
    /// State immediately after the stage's effects.
    pub after: InitialStageSnapshot,
}

/// Loader, constructor, allocator and standalone scheduler stages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum InitialStage {
    /// Entry to `fn_00039618` for one resource record.
    ConstructorEntry,
    /// Entry to the zeroing allocation wrapper.
    FrameRequest,
    /// Entry to first-fit allocation.
    FrameFirstFit,
    /// First-fit return after block metadata changes.
    FrameAllocationReturn,
    /// Allocation wrapper resumed with its payload result, including null on failure.
    FrameWrapperResume,
    /// Wrapper returned after zero-filling the requested payload.
    FrameZeroed,
    /// Constructor returned to the resource loader.
    ConstructorReturn,
    /// Loader skipped a record before constructor dispatch.
    Skipped,
    /// Constructor returned null through object-pool exhaustion.
    Exhausted,
    /// Standalone scheduler selected the current object and saved its original next link.
    SchedulerSelect,
    /// Caller reported successful callback completion; the scheduler advanced to saved next.
    SchedulerAdvance,
}

/// Whether an event was emitted at its original stage or retained only as a compatibility boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum InitialStageTiming {
    /// The owner emitted the event at the corresponding native operation.
    Actual,
    /// The existing ordinary constructor returned before the source block owner could commit.
    /// These primary allocator events are diagnostics, not original chronological evidence.
    DeferredPrimaryCompatibility,
}

/// Stage inputs/outputs not already represented by identity and state.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialStagePayload {
    /// Requested payload words for allocator stages.
    pub requested_words: Option<usize>,
    /// Resource script anchor for a scheduler selection.
    pub script_anchor: Option<DpsxOffset>,
    /// Saved typed next link for a scheduler selection or advance.
    pub saved_next: Option<PoolObject>,
}

/// One chronological native event. `sequence` is assigned when the owning initial state accepts it.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialStageEvent {
    /// Monotonic zero-based position in this owner's actual run.
    pub sequence: usize,
    /// Stage kind.
    pub stage: InitialStage,
    /// Whether this is an actual hook or an explicitly deferred primary compatibility event.
    pub timing: InitialStageTiming,
    /// Typed current object, or `None` when no identity is available yet.
    pub object: Option<PoolObject>,
    /// Stable resource record identity, or `None` for record-less allocator use.
    pub record: Option<u32>,
    /// Original instruction associated with this stage.
    pub pc: u32,
    /// Stage inputs/outputs.
    pub payload: InitialStagePayload,
    /// Declared before/after state; scheduler-only events do not claim a full World snapshot.
    pub state: Option<InitialStageTransition>,
}

/// One object selected from the current linked list, before any callback executes.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ScheduledObject {
    /// Typed pool/object identity.
    pub object: PoolObject,
    /// Stable resource record.
    pub record: u32,
    /// Typed frame allocated by the constructor.
    pub frame: FrameId,
    /// Constructor-established script anchor.
    pub script_anchor: DpsxOffset,
    /// Original next link saved before animation, events and VM execution.
    pub saved_next: Option<PoolObject>,
    /// Pool-specific instruction that saves the next link.
    pub select_pc: u32,
    /// Pool-specific instruction that reloads the saved next link.
    pub advance_pc: u32,
    /// Pool-specific VM call site the coordinator must use through the existing execution owner.
    pub call_pc: u32,
}

/// Scheduler misuse or loss of the constructor-established list identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SchedulerError {
    /// A source field read failed in the installed World; no value is substituted.
    LiveAccess(crate::ActorError),
    /// State, World or frame storage belongs to another host lifecycle, even if guest addresses match.
    LifecycleOwnerMismatch(PoolObject),
    /// The strict handoff was requested before the finite constructor table completed.
    ConstructionIncomplete,
    /// A prior object has not reported successful callback completion.
    Pending(PoolObject),
    /// The current typed object is absent from the constructor outputs.
    UnknownObject(PoolObject),
    /// The current typed object is no longer at its expected place in the source active list.
    NotLinked(PoolObject),
    /// The scheduler already reached the end of both lists.
    Finished,
    /// The pending completion identity does not match the selected object.
    CompletionMismatch {
        /// Object selected by the scheduler.
        expected: PoolObject,
        /// Object supplied by the caller.
        actual: PoolObject,
    },
    /// The execution has not returned through both caller-cleanup stores successfully.
    CallbackIncomplete(PoolObject),
    /// The run was produced by a different constructor/object/actor owner.
    CallbackOwnerMismatch(PoolObject),
    /// The supplied run is not the latest invocation of this execution owner.
    CallbackRunMismatch {
        /// Pending object being completed.
        object: PoolObject,
        /// Latest invocation number retained by the execution owner.
        execution_call: usize,
        /// Invocation number supplied by the caller.
        run_call: usize,
    },
    /// The successful execution belongs to another resource record.
    CompletionRecordMismatch {
        /// Pending object whose record was expected.
        object: PoolObject,
        /// Record selected by the scheduler.
        expected: u32,
        /// Record retained by the execution owner.
        actual: u32,
    },
    /// The execution's saved successor differs from the scheduler's pre-callback link.
    SavedNextMismatch {
        /// Pending object being completed.
        object: PoolObject,
        /// Link saved by the scheduler before callbacks.
        expected: Option<PoolObject>,
        /// Link returned by the execution owner.
        actual: Option<PoolObject>,
    },
    /// This execution identity was already consumed by the guarded handoff.
    ExecutionAlreadyClaimed(PoolObject),
}

impl fmt::Display for SchedulerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LiveAccess(error) => write!(f, "live scheduler: {error}"),
            Self::LifecycleOwnerMismatch(object) => {
                write!(f, "initial lifecycle owner mismatch for {object:?}")
            }
            Self::ConstructionIncomplete => {
                write!(f, "initial constructor table has not completed")
            }
            Self::Pending(object) => write!(f, "initial object {object:?} is still pending"),
            Self::UnknownObject(object) => write!(f, "initial object {object:?} has no output"),
            Self::NotLinked(object) => write!(f, "initial object {object:?} is not linked"),
            Self::Finished => write!(f, "initial object scheduler is finished"),
            Self::CompletionMismatch { expected, actual } => write!(
                f,
                "initial completion {actual:?} does not match pending {expected:?}"
            ),
            Self::CallbackIncomplete(object) => {
                write!(f, "initial callback for {object:?} has not completed")
            }
            Self::CallbackOwnerMismatch(object) => {
                write!(
                    f,
                    "callback run belongs to a different owner than {object:?}"
                )
            }
            Self::CallbackRunMismatch {
                object,
                execution_call,
                run_call,
            } => write!(
                f,
                "initial callback for {object:?} has run call {run_call}, expected {execution_call}"
            ),
            Self::CompletionRecordMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial completion for {object:?} has record {actual:#x}, expected {expected:#x}"
            ),
            Self::SavedNextMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial completion for {object:?} has saved next {actual:?}, expected {expected:?}"
            ),
            Self::ExecutionAlreadyClaimed(object) => {
                write!(f, "initial execution for {object:?} was already claimed")
            }
        }
    }
}

impl std::error::Error for SchedulerError {}

/// Validated one-shot attachment of a selected ordinary object to its existing World shell.
#[derive(Debug)]
pub enum InitialAttachmentError {
    /// Scheduler selection or claim rejected the attachment before World effects.
    Scheduler(SchedulerError),
    /// The selected object is not the scheduler's current pending selection.
    SelectionMismatch {
        /// Pending object.
        expected: PoolObject,
        /// Object requested by the caller.
        actual: PoolObject,
    },
    /// Secondary objects do not yet have an ordinary World execution representation.
    SecondaryUnsupported(PoolObject),
    /// Constructor record differs from the selected descriptor.
    RecordMismatch {
        /// Selected object.
        object: PoolObject,
        /// Selected record.
        expected: u32,
        /// Constructor record.
        actual: u32,
    },
    /// Constructor frame differs from the selected descriptor.
    FrameMismatch {
        /// Selected object.
        object: PoolObject,
        /// Selected frame.
        expected: FrameId,
        /// Constructor frame.
        actual: FrameId,
    },
    /// Constructor script anchor differs from the selected descriptor.
    ScriptAnchorMismatch {
        /// Selected object.
        object: PoolObject,
        /// Selected script anchor.
        expected: DpsxOffset,
        /// Constructor script anchor.
        actual: DpsxOffset,
    },
    /// World guest identity differs from the checked source layout.
    GuestAddressMismatch {
        /// Selected object.
        object: PoolObject,
        /// Address computed from the source layout.
        expected: u32,
        /// Current World mapping, if present.
        actual: Option<u32>,
    },
    /// No matching ported shell exists for the selected object.
    MissingWorldActor(PoolObject),
    /// The shared detached frame owner is absent from World.heap.
    MissingFrameOwner,
    /// Source-layout address calculation failed before World effects.
    ObjectAddress(InitialError),
    /// Op-CF/native attachment failed; the one-shot claim remains consumed.
    Execution(crate::initial_execution::InitialError),
    /// Live dynamic op-CF failed after its one-shot attachment claim.
    DynamicExecution(crate::ActorError),
}

impl fmt::Display for InitialAttachmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Scheduler(error) => write!(f, "initial attachment scheduler: {error}"),
            Self::SelectionMismatch { expected, actual } => {
                write!(
                    f,
                    "initial attachment {actual:?} is not pending {expected:?}"
                )
            }
            Self::SecondaryUnsupported(object) => {
                write!(
                    f,
                    "secondary object {object:?} has no ordinary World attachment"
                )
            }
            Self::RecordMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial attachment for {object:?} has record {actual:#x}, expected {expected:#x}"
            ),
            Self::FrameMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial attachment for {object:?} has frame {actual:?}, expected {expected:?}"
            ),
            Self::ScriptAnchorMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial attachment for {object:?} has anchor {actual:?}, expected {expected:?}"
            ),
            Self::GuestAddressMismatch {
                object,
                expected,
                actual,
            } => write!(
                f,
                "initial attachment for {object:?} has guest {actual:?}, expected {expected:#x}"
            ),
            Self::MissingWorldActor(object) => {
                write!(f, "initial attachment has no World actor for {object:?}")
            }
            Self::MissingFrameOwner => write!(f, "initial attachment has no World frame owner"),
            Self::ObjectAddress(error) => write!(f, "initial attachment address: {error}"),
            Self::Execution(error) => write!(f, "initial execution attachment: {error}"),
            Self::DynamicExecution(error) => write!(f, "dynamic execution attachment: {error}"),
        }
    }
}

impl std::error::Error for InitialAttachmentError {}

impl From<SchedulerError> for InitialAttachmentError {
    fn from(error: SchedulerError) -> Self {
        Self::Scheduler(error)
    }
}

#[derive(Clone, Debug, Default, hp2_checkpoint::Snapshot)]
struct SchedulerState {
    next: Option<PoolObject>,
    pending: Option<ScheduledObject>,
    started: bool,
    finished: bool,
    live_saved_next: Option<PoolObject>,
    invocation: Option<std::rc::Rc<()>>,
    decision: Option<crate::initial_scheduler::Selection>,
    gate_failure: Option<crate::ActorError>,
    secondary_phase: bool,
}

/// Representation required by the current attachment consumers, not an attachment completion claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialAttachmentRepresentation {
    /// A primary World shell still has to be attached by the coordinator.
    PrimaryShellPending,
    /// The secondary object remains represented only by [`InitialState`].
    SecondaryInitialStateOnly,
}

/// Current location of the single mutable frame payload owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum FrameOwnerLocation {
    /// The owner remains attached to [`InitialState`].
    InitialState,
    /// The owner was moved to a frame-backed World heap.
    Detached,
}

/// Constructor output that a later World attachment pass must account for explicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitialAttachment {
    /// Zero-based ordinal among retained outputs, not the original resource-record index.
    pub source_order: usize,
    /// Pool-tagged object identity, including secondary outputs.
    pub object: PoolObject,
    /// Stable resource-record identity.
    pub record: u32,
    /// Frame retained by the shared payload owner.
    pub frame: FrameId,
    /// Constructor-established script entry.
    pub script_anchor: DpsxOffset,
    /// Consumer representation required for this output.
    pub representation: InitialAttachmentRepresentation,
    /// Owner location when this descriptor was produced.
    pub frame_owner: FrameOwnerLocation,
}

/// One actual constructor output in resource order.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum InitialObject {
    /// Existing ordinary primary constructor output.
    Ordinary(Box<Constructed>),
    /// Source secondary constructor output with sparse object fields.
    Secondary(Box<SecondaryConstructed>),
}

impl InitialObject {
    /// Pool-tagged identity of this allocation.
    pub fn identity(&self) -> PoolObject {
        match self {
            Self::Ordinary(created) => PoolObject {
                pool: PoolKind::Primary,
                object: created.object,
            },
            Self::Secondary(created) => PoolObject {
                pool: PoolKind::Secondary,
                object: created.object,
            },
        }
    }

    /// Actual frame allocated to this object.
    pub fn frame(&self) -> &actor_bootstrap::NativeFrame {
        match self {
            Self::Ordinary(created) => &created.frame,
            Self::Secondary(created) => &created.frame,
        }
    }

    /// Resource record consumed by this constructor.
    pub fn record(&self) -> &CreationRecord {
        match self {
            Self::Ordinary(created) => &created.record,
            Self::Secondary(created) => &created.record,
        }
    }
}

pub(crate) struct StageSink<'a> {
    stages: &'a mut Vec<InitialStageEvent>,
    startup: &'a mut crate::startup_events::StartupJournal,
}

impl StageSink<'_> {
    pub(crate) fn new<'a>(
        stages: &'a mut Vec<InitialStageEvent>,
        startup: &'a mut crate::startup_events::StartupJournal,
    ) -> StageSink<'a> {
        StageSink { stages, startup }
    }

    pub(crate) fn drain(&mut self, frames: &mut FrameBlocks) {
        for mut event in frames.take_initial_stages() {
            event.sequence = self.stages.len();
            if self.startup.retains_events() {
                self.stages.push(event.clone());
            }
            self.startup.record_stage(event);
        }
    }
}

struct PrimaryConstructionObserver<'a> {
    frames: &'a mut FrameBlocks,
    secondary: &'a SecondaryPool,
    sink: StageSink<'a>,
    record: u32,
    plan: initial_pools::FramePlan,
}

impl PrimaryConstructionObserver<'_> {
    fn pools(&self, primary: &ObjectPool) -> InitialPoolsSnapshot {
        InitialPoolsSnapshot {
            primary: InitialPoolSnapshot {
                active_count: primary.active_count(),
                active_head: primary.active().first().copied().map(|object| PoolObject {
                    pool: PoolKind::Primary,
                    object,
                }),
                free_count: primary.free_count(),
                free_head: None,
            },
            secondary: InitialPoolSnapshot {
                active_count: self.secondary.active_count(),
                active_head: self.secondary.active().first().copied(),
                free_count: self.secondary.free_count(),
                free_head: Some(self.secondary.free_head()),
            },
        }
    }
}

impl actor_bootstrap::ConstructionObserver for PrimaryConstructionObserver<'_> {
    fn before_frame_allocation(
        &mut self,
        pool: &ObjectPool,
        object: ObjectId,
        record: &CreationRecord,
    ) -> Result<(), FrameError> {
        self.frames.begin_initial(
            self.record,
            Some(PoolObject {
                pool: PoolKind::Primary,
                object,
            }),
            self.pools(pool),
            record.allocated_words,
        );
        self.sink.drain(self.frames);
        Ok(())
    }

    fn frame_allocated(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
        _scratch: FrameId,
        base_word: u32,
    ) -> Result<FrameId, FrameError> {
        let allocation = self.frames.commit_success_deferred_zero(self.plan)?;
        self.sink.drain(self.frames);
        if allocation.payload_word != base_word {
            return Err(FrameError::Internal(
                "ordinary and source frame payload differ",
            ));
        }
        Ok(allocation.id)
    }

    fn frame_created(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        frame: &actor_bootstrap::NativeFrame,
    ) -> Result<(), FrameError> {
        self.frames.zero_initial_frame(frame)?;
        self.sink.drain(self.frames);
        self.frames.record_native_frame(frame)
    }

    fn frame_allocation_failed(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
    ) -> Result<(), FrameError> {
        let result = self.frames.commit_failure(self.plan);
        self.sink.drain(self.frames);
        result
    }
}

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
struct DynamicAttachment {
    object: PoolObject,
    frame: Option<FrameId>,
    script_anchor: DpsxOffset,
    actor: usize,
}

/// Both reset object pools, one source frame-block owner and their timed stage/scheduler history.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct InitialState {
    owner: crate::startup_lifecycle::OwnerIdentity,
    frame_key: crate::startup_lifecycle::OwnerKey,
    bound_world: Option<crate::startup_lifecycle::OwnerKey>,
    shared_vm: Option<crate::startup_lifecycle::OwnerKey>,
    startup_driver: Option<crate::startup_lifecycle::OwnerKey>,
    level_owner: Option<crate::startup_lifecycle::OwnerKey>,
    native_history_bound: bool,
    primary: ObjectPool,
    secondary: SecondaryPool,
    primary_residue: Option<initial_pool_residue::PrimaryResidue>,
    frames: FrameBlocks,
    frame_owner: FrameOwnerLocation,
    history: Vec<InitialEvent>,
    constructed: Vec<Constructed>,
    objects: Vec<InitialObject>,
    dynamic: Vec<DynamicAttachment>,
    installed_actors: Vec<(PoolObject, usize)>,
    stages: Vec<InitialStageEvent>,
    startup: crate::startup_events::StartupJournal,
    scheduler: SchedulerState,
    execution_attachments: Vec<PoolObject>,
    completed_callbacks: Vec<PoolObject>,
    traversal_started: bool,
    traversal_finished: bool,
    current_reset_started: bool,
    world_installed: bool,
    pools_reset: bool,
    // The resource-derived 3C084..3C0C4 storage reset, before object record resets. The general
    // allocator's guest result remains outside this host storage owner. 3BFA0 does not reset mask.
    initial_pairs: Option<(u32, Vec<(usize, usize)>)>,
}

impl InitialState {
    pub(crate) fn can_adopt_current_history(&self) -> bool {
        !self.traversal_started
            && !self.current_reset_started
            && self.level_owner.is_none()
            && self.startup.event_count() == 0
    }
    pub(crate) fn adopt_current_history(
        &mut self,
        level: crate::startup_lifecycle::OwnerKey,
        journal: crate::startup_events::StartupJournal,
    ) {
        self.level_owner = Some(level);
        self.current_reset_started = true;
        self.startup = journal;
    }
    pub(crate) fn claim_startup_driver(
        &mut self,
        key: &crate::startup_lifecycle::OwnerKey,
    ) -> bool {
        if let Some(bound) = &self.startup_driver {
            return bound.matches(key);
        }
        self.startup_driver = Some(key.clone());
        true
    }

    pub(crate) fn matches_execution_binding(
        &self,
        binding: &crate::initial_execution::ExecutionBinding,
        world: &World,
    ) -> bool {
        binding.guarded
            && binding.matches_world(world)
            && binding
                .state
                .as_ref()
                .is_some_and(|key| key.matches(&self.owner.key()))
            && binding
                .frames
                .as_ref()
                .is_some_and(|key| key.matches(&self.frame_key))
            && self
                .bound_world
                .as_ref()
                .is_some_and(|key| key.matches(&binding.world))
    }

    pub(crate) fn pending_callback_matches(
        &self,
        object: PoolObject,
        actor: usize,
        world: &World,
    ) -> bool {
        self.scheduler
            .pending
            .as_ref()
            .is_some_and(|pending| pending.object == object)
            && self
                .world_object_index(object)
                .ok()
                .and_then(|index| world.actor_of(index))
                == Some(actor)
            && self.execution_attachments.contains(&object)
            && self.scheduler.gate_failure.is_none()
            && self.scheduler.decision.is_none_or(|selection| {
                matches!(
                    selection.decision,
                    crate::initial_scheduler::Decision::Callbacks { .. }
                )
            })
    }

    /// List walk of the pending (or last) selection: `0x0003ACC0` primary or `0x0003ADCC`
    /// secondary. It decides the callback procedure; the object's pool decides its storage.
    pub(crate) fn pending_pass(&self) -> PoolKind {
        if self.scheduler.secondary_phase {
            PoolKind::Secondary
        } else {
            PoolKind::Primary
        }
    }

    /// Whether `object` is a member of the list walked by the pending selection.
    pub(crate) fn linked_in_pass(&self, object: PoolObject, world: &World) -> bool {
        match self.pending_pass() {
            PoolKind::Primary => {
                object.pool == PoolKind::Primary && world.object_order.contains(&object.object.0)
            }
            PoolKind::Secondary => self.secondary.active().contains(&object),
        }
    }

    pub(crate) fn pending_successor(&self) -> Option<PoolObject> {
        self.scheduler
            .pending
            .as_ref()
            .and_then(|pending| pending.saved_next)
    }

    /// Uses explicit reaching pool/frame histories for a bounded component run.
    pub fn new(primary: ObjectPool, secondary: SecondaryPool, mut frames: FrameBlocks) -> Self {
        let owner = crate::startup_lifecycle::OwnerIdentity::default();
        let frame_key = frames.owner_key();
        frames.bind_initial_owner(owner.key());
        Self {
            owner,
            frame_key,
            bound_world: None,
            shared_vm: None,
            startup_driver: None,
            level_owner: None,
            native_history_bound: false,
            primary,
            secondary,
            primary_residue: None,
            frames,
            frame_owner: FrameOwnerLocation::InitialState,
            history: Vec::new(),
            constructed: Vec::new(),
            objects: Vec::new(),
            dynamic: Vec::new(),
            installed_actors: Vec::new(),
            stages: Vec::new(),
            startup: crate::startup_events::StartupJournal::new(),
            scheduler: SchedulerState::default(),
            execution_attachments: Vec::new(),
            completed_callbacks: Vec::new(),
            traversal_started: false,
            traversal_finished: false,
            current_reset_started: false,
            world_installed: false,
            pools_reset: false,
            initial_pairs: None,
        }
    }

    /// Rebuilds both pools in original reverse free-list order and applies secondary reset fields.
    pub fn reset(resource: InitialResource<'_>, frames: FrameBlocks) -> Result<Self, InitialError> {
        let table = resource.creation_table()?;
        let n = u32::from(table.primary_capacity);
        let pair_capacity = (n << 1).wrapping_add(n >> 1);
        let pair_list = Vec::new();
        let primary = ObjectPool::reset(resource.constructor_resource())?;
        let secondary =
            SecondaryPool::reset(table.secondary_capacity).map_err(InitialError::SecondaryPool)?;
        let mut state = Self::new(primary, secondary, frames);
        state.initial_pairs = Some((pair_capacity, pair_list));
        state.pools_reset = true;
        Ok(state)
    }

    /// Resets after the source-backed TPSX scratch reuse, retaining its unwritten pool bytes.
    ///
    /// The scratch and secondary bases are explicit allocator coordinates. The caller establishes
    /// that the scratch decoder is the last writer before this reset; the values are decoded from
    /// the original resource, never imported from reference RAM.
    pub fn reset_with_tpsx_residue(
        resource: InitialResource<'_>,
        frames: FrameBlocks,
        secondary_base: u32,
        scratch_base: u32,
        pages: &hp2_potter_static_world::tpsx::TexturePages,
    ) -> Result<Self, InitialError> {
        let mut state = Self::reset(resource, frames)?;
        state.secondary = SecondaryPool::reset_with_tpsx_residue(
            resource.creation_table()?.secondary_capacity,
            secondary_base,
            scratch_base,
            pages,
        )
        .map_err(InitialError::SecondaryPool)?;
        Ok(state)
    }

    /// Resets pools and frame blocks from the explicit value supplied to the real `0x0003C030`
    /// reset call. The value's earlier writer remains an external input.
    pub fn reset_with_frame_capacity(
        resource: InitialResource<'_>,
        capacity_words: u32,
    ) -> Result<Self, InitialError> {
        Self::reset(
            resource,
            FrameBlocks::reset(capacity_words).map_err(InitialError::Frames)?,
        )
    }

    /// Resets all owners with explicit frame capacity and the original allocator's guest base.
    /// The base is used only for scalar compatibility reads; host frame storage stays handle-based.
    pub fn reset_with_frame_guest_base(
        resource: InitialResource<'_>,
        capacity_words: u32,
        guest_base_address: u32,
    ) -> Result<Self, InitialError> {
        Self::reset(
            resource,
            FrameBlocks::reset_with_guest_base(capacity_words, guest_base_address)
                .map_err(InitialError::Frames)?,
        )
    }

    /// Applies the three proven current-byte reset ranges before the constructor traversal.
    ///
    /// Every completed byte is recorded in this owner's constructor journal at the write site.
    /// A repeated, partial, or late reset is rejected. The surrounding loader/boot phases remain
    /// an explicit component boundary; this method does not establish their complete history.
    pub fn reset_current_before_constructors(
        &mut self,
        level: &mut LevelState,
        epoch: u64,
    ) -> Result<(), InitialError> {
        self.reset_current_with_history(level, epoch, None)
    }

    /// Executes the same reset once while observing its completed bytes in the live startup ledger.
    /// The ledger has no actors yet and never writes or replays current memory itself.
    pub fn reset_current_before_constructors_observed(
        &mut self,
        level: &mut LevelState,
        epoch: u64,
        history: &mut crate::progress_history::PendingHistory,
    ) -> Result<(), InitialError> {
        if history.epoch() != epoch {
            return Err(InitialError::ProgressHistory("reset epoch differs".into()));
        }
        self.reset_current_with_history(level, epoch, Some(history))
    }

    fn reset_current_with_history(
        &mut self,
        level: &mut LevelState,
        epoch: u64,
        mut history: Option<&mut crate::progress_history::PendingHistory>,
    ) -> Result<(), InitialError> {
        if self.traversal_started || self.current_reset_started {
            return Err(InitialError::CurrentResetOrder);
        }
        self.current_reset_started = true;
        self.level_owner = Some(level.owner_key());
        for range in crate::progress_history::RESET_RANGES {
            let memory = level.initial_memory_mut().ok_or({
                InitialError::CurrentReset(
                    crate::level_state::LevelStateError::MissingInitialMemory {
                        operation: "initial-memory reset",
                    },
                )
            })?;
            for address in range.begin..range.end {
                let before = memory
                    .current_byte(address)
                    .map_err(|e| InitialError::CurrentReset(e.into()))?;
                memory
                    .write_current_u8(address, 0)
                    .map_err(|e| InitialError::CurrentReset(e.into()))?;
                self.startup
                    .record_current_reset(crate::startup_events::StartupCurrentReset {
                        epoch,
                        call_pc: range.call_pc,
                        before,
                        store: crate::effect_nodes::Store {
                            pc: crate::progress_history::RESET_STORE_PC,
                            address,
                            width: 1,
                            value: 0,
                        },
                    });
                if let Some(history) = history.as_deref_mut() {
                    history
                        .observe_completed_reset(range.call_pc, address, before)
                        .map_err(|e| InitialError::ProgressHistory(e.to_string()))?;
                }
            }
        }
        Ok(())
    }

    /// Borrows the actual startup sink for resource writers preceding the first constructor.
    ///
    /// Writers record at their mutation hooks. This does not import or reorder a prior trace and
    /// does not establish the unported boot/loader phases around those bounded components.
    pub fn preconstructor_journal(
        &mut self,
    ) -> Result<&mut crate::startup_events::StartupJournal, InitialError> {
        if self.traversal_started {
            return Err(InitialError::TraversalAlreadyStarted);
        }
        Ok(&mut self.startup)
    }

    /// Primary pool, including partial allocation effects after a constructor error.
    pub const fn primary(&self) -> &ObjectPool {
        &self.primary
    }

    /// Secondary pool, including sparse partial objects after a constructor error.
    pub const fn secondary(&self) -> &SecondaryPool {
        &self.secondary
    }

    /// The attached source block allocator, or an inert empty placeholder after detachment.
    /// Consumers that need current payload must use [`Self::attached_frames`] or the detached owner.
    pub const fn frames(&self) -> &FrameBlocks {
        &self.frames
    }

    /// Current owner location; detached descriptors never refer to the inert placeholder.
    pub const fn frame_owner_location(&self) -> FrameOwnerLocation {
        self.frame_owner
    }

    /// The single attached allocator, or `None` after its ownership moved to a World heap.
    pub const fn attached_frames(&self) -> Option<&FrameBlocks> {
        if matches!(self.frame_owner, FrameOwnerLocation::InitialState) {
            Some(&self.frames)
        } else {
            None
        }
    }

    /// Borrows the attached allocator without resetting it; detached storage is not duplicated.
    pub fn frames_mut(&mut self) -> Option<&mut FrameBlocks> {
        if matches!(self.frame_owner, FrameOwnerLocation::InitialState) {
            Some(&mut self.frames)
        } else {
            None
        }
    }

    /// Moves the current frame/payload owner into a World heap without cloning its storage.
    /// Retained constructor snapshots remain history; subsequent payload access must use the
    /// returned owner rather than the now-empty placeholder in this state.
    pub fn detach_frames(&mut self) -> Result<FrameBlocks, FrameError> {
        if matches!(self.frame_owner, FrameOwnerLocation::Detached) {
            return Err(FrameError::OwnerDetached);
        }
        let placeholder = FrameBlocks::reset(3)?;
        let detached = std::mem::replace(&mut self.frames, placeholder);
        self.frame_owner = FrameOwnerLocation::Detached;
        Ok(detached)
    }

    /// Ordered successful skips/exhaustions/constructions before the current result or error.
    pub fn history(&self) -> &[InitialEvent] {
        &self.history
    }

    /// Actual ordinary outputs in resource order, ready for the later primary-script owner.
    pub fn constructed(&self) -> &[Constructed] {
        &self.constructed
    }

    /// All actual constructor outputs, including the secondary allocation, in resource order.
    pub fn objects(&self) -> &[InitialObject] {
        &self.objects
    }

    /// Complete retained-output coverage for a later World attachment pass.
    ///
    /// Inclusion here does not claim that a World actor exists; it prevents the six secondary
    /// outputs from disappearing from the handoff inventory merely because they are not in
    /// [`Self::constructed`].
    pub fn attachment_coverage(&self) -> impl ExactSizeIterator<Item = InitialAttachment> + '_ {
        let frame_owner = self.frame_owner;
        self.objects
            .iter()
            .enumerate()
            .map(move |(source_order, object)| {
                let object_identity = object.identity();
                let representation = match object_identity.pool {
                    PoolKind::Primary => InitialAttachmentRepresentation::PrimaryShellPending,
                    PoolKind::Secondary => {
                        InitialAttachmentRepresentation::SecondaryInitialStateOnly
                    }
                };
                InitialAttachment {
                    source_order,
                    object: object_identity,
                    record: object.record().offset,
                    frame: object.frame().id,
                    script_anchor: object.record().script_anchor,
                    representation,
                    frame_owner,
                }
            })
    }

    /// Constructor output by typed pool identity, never by its position in the resource table.
    pub fn object(&self, identity: PoolObject) -> Option<&InitialObject> {
        self.objects
            .iter()
            .find(|object| object.identity() == identity)
    }

    /// Whether the finite resource table completed successfully without an early target or error.
    pub const fn construction_complete(&self) -> bool {
        self.traversal_finished
    }

    /// Constructor/allocator/scheduler events, including explicitly marked compatibility events.
    pub fn stages(&self) -> &[InitialStageEvent] {
        &self.stages
    }

    /// Shared actual constructor/scheduler journal recorded at the same hooks.
    pub const fn startup_journal(&self) -> &crate::startup_events::StartupJournal {
        &self.startup
    }

    /// Observe future actual hooks without retaining their payloads or VM snapshots.
    /// This diagnostic callback follows the journal through genuine ownership transfers.
    pub fn set_startup_event_stream(&mut self, stream: Option<crate::startup_events::EventStream>) {
        self.startup.set_event_stream(stream);
    }

    /// Selects live execution without retaining complete constructor/scheduler diagnostic streams.
    /// Native owners, completed callbacks, pool state and monotonically counted journal hooks remain.
    pub fn disable_diagnostic_retention(&mut self) {
        self.startup.disable_retention();
        self.stages = Vec::new();
        self.history = Vec::new();
    }

    /// Discards optional per-frame construction observations in the already selected live mode.
    pub fn discard_live_diagnostics(&mut self) {
        if !self.startup.retains_events() {
            self.stages.clear();
            self.history.clear();
        }
    }

    /// Records an already completed outer-frame current store at the source observer hook.
    pub(crate) fn record_outer_current_store(&mut self, store: crate::effect_nodes::Store) {
        if (crate::progress_history::CURRENT_BEGIN..crate::progress_history::CURRENT_END)
            .contains(&store.address)
        {
            self.startup
                .record(crate::startup_events::StartupEventKind::OuterCurrentWrite(
                    store,
                ));
        }
    }

    /// Takes the shared journal without resetting pools, frames or constructed outputs.
    pub fn take_startup_journal(&mut self) -> crate::startup_events::StartupJournal {
        std::mem::take(&mut self.startup)
    }

    /// Resumes the actual owned sink after execution, preserving every recorded event and sequence.
    /// The destination must be empty. Any error returns the unmodified input journal to its caller.
    pub fn resume_startup_journal(
        &mut self,
        mut journal: crate::startup_events::StartupJournal,
    ) -> Result<(), Box<InitialJournalResumeError>> {
        if self.startup.event_count() != 0 {
            return Err(Box::new(InitialJournalResumeError {
                source: InitialError::JournalDestinationNotEmpty,
                journal,
            }));
        }
        if let Err((position, actual)) = journal.validate_sequence() {
            return Err(Box::new(InitialJournalResumeError {
                source: InitialError::JournalSequence { position, actual },
                journal,
            }));
        }
        self.startup = journal;
        Ok(())
    }

    /// Number of execution identities consumed by the guarded callback/attachment handoff.
    pub fn execution_attachment_count(&self) -> usize {
        self.execution_attachments.len()
    }

    /// Whether this identity was consumed by the guarded callback/attachment handoff.
    pub fn is_execution_attached(&self, identity: PoolObject) -> bool {
        self.execution_attachments.contains(&identity)
    }

    /// Actual native hooks only, excluding deferred primary allocator compatibility diagnostics.
    pub fn actual_stages(&self) -> impl Iterator<Item = &InitialStageEvent> {
        self.stages
            .iter()
            .filter(|event| event.timing == InitialStageTiming::Actual)
    }

    /// Converts a known constructor output to its checked source-layout guest address.
    pub fn guest_object_address(
        &self,
        identity: PoolObject,
        layout: GuestObjectLayout,
    ) -> Result<u32, InitialError> {
        if self.object(identity).is_none() {
            return Err(InitialError::UnknownObject(identity));
        }
        layout.address(identity)
    }

    fn pools_snapshot(&self) -> InitialPoolsSnapshot {
        InitialPoolsSnapshot {
            primary: InitialPoolSnapshot {
                active_count: self.primary.active_count(),
                active_head: self
                    .primary
                    .active()
                    .first()
                    .copied()
                    .map(|object| PoolObject {
                        pool: PoolKind::Primary,
                        object,
                    }),
                free_count: self.primary.free_count(),
                free_head: None,
            },
            secondary: InitialPoolSnapshot {
                active_count: self.secondary.active_count(),
                active_head: self.secondary.active().first().copied(),
                free_count: self.secondary.free_count(),
                free_head: Some(self.secondary.free_head()),
            },
        }
    }

    fn frame_snapshot(
        &self,
        allocation: Option<FrameAllocation>,
        zeroed_words: Option<usize>,
    ) -> InitialFrameSnapshot {
        InitialFrameSnapshot {
            blocks: self.frames.metadata().collect(),
            remaining_words: self.frames.remaining_words(),
            next_free_header_word: self.frames.next_free_header_word(),
            next_free_payload_word: self.frames.next_free_payload_word(),
            allocation,
            zeroed_words,
            payloads: self.frames.payload_snapshots(),
        }
    }

    fn snapshot(&self) -> InitialStageSnapshot {
        InitialStageSnapshot {
            pools: self.pools_snapshot(),
            frames: self.frame_snapshot(None, None),
        }
    }

    fn push_stage(&mut self, mut event: InitialStageEvent) {
        event.sequence = self.stages.len();
        if self.startup.retains_events() {
            self.stages.push(event.clone());
        }
        self.startup.record_stage(event);
    }

    fn push_simple_stage(
        &mut self,
        stage: InitialStage,
        object: Option<PoolObject>,
        record: Option<u32>,
        pc: u32,
    ) {
        let snapshot = self.snapshot();
        self.push_stage(InitialStageEvent {
            sequence: 0,
            stage,
            timing: InitialStageTiming::Actual,
            object,
            record,
            pc,
            payload: InitialStagePayload::default(),
            state: Some(InitialStageTransition {
                before: snapshot.clone(),
                after: snapshot,
            }),
        });
    }

    /// Selects the next object from the actual primary list, then the actual secondary list.
    ///
    /// The returned next link is saved before any callback. The coordinator maps `object` to the
    /// existing `InitialExecution` actor and calls [`Self::complete_object`] only after a successful
    /// `InitialExecution::run`. An error leaves the object pending and cannot advance the schedule.
    pub fn begin_next_object(&mut self) -> Result<Option<ScheduledObject>, SchedulerError> {
        self.begin_next_object_inner(None)
    }

    /// Selects initial or dynamically inserted objects from the bound World's live primary list.
    /// The original component-only selector remains available for constructor-only tests.
    pub fn begin_next_live_object(
        &mut self,
        world: &World,
    ) -> Result<Option<ScheduledObject>, SchedulerError> {
        let identity = self.scheduler.next.unwrap_or(PoolObject {
            pool: PoolKind::Primary,
            object: ObjectId(0),
        });
        if !self
            .bound_world
            .as_ref()
            .is_some_and(|key| key.matches(&world.lifecycle.key()))
            || !world.heap.frame_blocks().is_some_and(|frames| {
                self.frame_key.matches(&frames.owner_key())
                    && frames
                        .initial_owner_key()
                        .is_some_and(|key| key.matches(&self.owner.key()))
            })
        {
            return Err(SchedulerError::LifecycleOwnerMismatch(identity));
        }
        self.begin_next_object_inner(Some(world))
    }

    fn begin_next_object_inner(
        &mut self,
        world: Option<&World>,
    ) -> Result<Option<ScheduledObject>, SchedulerError> {
        if let Some(pending) = &self.scheduler.pending {
            return Err(SchedulerError::Pending(pending.object));
        }
        if self.scheduler.finished {
            return Ok(None);
        }
        if !self.scheduler.started {
            let primary_head = self
                .primary
                .active()
                .first()
                .copied()
                .map(|object| PoolObject {
                    pool: PoolKind::Primary,
                    object,
                });
            self.scheduler.next = primary_head.or_else(|| self.secondary.active().first().copied());
            self.scheduler.secondary_phase =
                primary_head.is_none() && self.scheduler.next.is_some();
            self.scheduler.started = true;
        }
        if world.is_some() && self.scheduler.next.is_none() && !self.scheduler.secondary_phase {
            // 3AD9C reloads a null saved-next before the separate secondary-head load at 3ADB0.
            // The secondary list head keeps its own pool; it can be a primary object.
            self.scheduler.secondary_phase = true;
            self.scheduler.next = self.secondary.active().first().copied();
        }
        let Some(identity) = self.scheduler.next else {
            self.scheduler.finished = true;
            return Ok(None);
        };
        // The list walk, not the object's pool, selects the procedure. A live sweep keeps its phase
        // across mixed members; a constructor-only component run has no mixed list.
        let pass = if world.is_some() {
            if self.scheduler.secondary_phase {
                PoolKind::Secondary
            } else {
                PoolKind::Primary
            }
        } else {
            identity.pool
        };
        let active: Vec<PoolObject> = match pass {
            PoolKind::Primary => match world {
                Some(world) => world
                    .object_order
                    .iter()
                    .map(|index| PoolObject {
                        pool: PoolKind::Primary,
                        object: ObjectId(*index),
                    })
                    .collect(),
                None => self
                    .primary
                    .active()
                    .iter()
                    .map(|object| PoolObject {
                        pool: PoolKind::Primary,
                        object: *object,
                    })
                    .collect(),
            },
            PoolKind::Secondary => self.secondary.active().to_vec(),
        };
        let position = active
            .iter()
            .position(|candidate| *candidate == identity)
            .ok_or(SchedulerError::NotLinked(identity))?;
        let mut saved_next = active.get(position + 1).copied().or_else(|| {
            (world.is_none() && pass == PoolKind::Primary)
                .then(|| self.secondary.active().first().copied())
                .flatten()
        });
        if let Some(world) = world {
            saved_next = self.live_object_link(world, identity, 0x0C)?;
        }
        let (record, frame, script_anchor) = if let Some(dynamic) = self
            .dynamic
            .iter()
            .rev()
            .find(|entry| entry.object == identity)
        {
            if world.is_none_or(|world| world.actor_of(identity.object.0) != Some(dynamic.actor)) {
                return Err(SchedulerError::LifecycleOwnerMismatch(identity));
            }
            (
                dynamic.script_anchor.0,
                dynamic
                    .frame
                    .ok_or(SchedulerError::UnknownObject(identity))?,
                dynamic.script_anchor,
            )
        } else {
            let constructed = self
                .object(identity)
                .ok_or(SchedulerError::UnknownObject(identity))?;
            (
                constructed.record().offset,
                constructed.frame().id,
                constructed.record().script_anchor,
            )
        };
        let (select_pc, advance_pc, call_pc) = match pass {
            PoolKind::Primary => (OBJECT_SAVE_NEXT_PC, OBJECT_NEXT_PC, OBJECT_VM_CALL_PC),
            PoolKind::Secondary => (
                SECONDARY_OBJECT_SAVE_NEXT_PC,
                SECONDARY_OBJECT_NEXT_PC,
                SECONDARY_OBJECT_VM_CALL_PC,
            ),
        };
        let selected = ScheduledObject {
            object: identity,
            record,
            frame,
            script_anchor,
            saved_next,
            select_pc,
            advance_pc,
            call_pc,
        };
        self.push_stage(InitialStageEvent {
            sequence: 0,
            stage: InitialStage::SchedulerSelect,
            timing: InitialStageTiming::Actual,
            object: Some(identity),
            record: Some(selected.record),
            pc: selected.select_pc,
            payload: InitialStagePayload {
                script_anchor: Some(selected.script_anchor),
                saved_next,
                ..InitialStagePayload::default()
            },
            state: None,
        });
        self.scheduler.pending = Some(selected.clone());
        self.scheduler.live_saved_next = saved_next;
        self.scheduler.invocation = Some(std::rc::Rc::new(()));
        self.scheduler.decision = None;
        self.scheduler.gate_failure = None;
        self.scheduler.secondary_phase = pass == PoolKind::Secondary;
        self.completed_callbacks
            .retain(|completed| *completed != identity);
        Ok(Some(selected))
    }

    /// Selects from the same owner only after every resource record completed successfully.
    /// This is the strict constructor-to-first-script handoff; bounded prefix tests use the
    /// explicitly unguarded [`Self::begin_next_object`] component instead.
    pub fn begin_next_completed_object(
        &mut self,
    ) -> Result<Option<ScheduledObject>, SchedulerError> {
        if !self.traversal_finished {
            return Err(SchedulerError::ConstructionIncomplete);
        }
        self.begin_next_object()
    }

    /// Completes the pending object after successful callbacks and advances only to its saved next.
    pub fn complete_object(
        &mut self,
        identity: PoolObject,
    ) -> Result<Option<PoolObject>, SchedulerError> {
        let next = self
            .scheduler
            .pending
            .as_ref()
            .ok_or(SchedulerError::UnknownObject(identity))?
            .saved_next;
        self.advance_object(identity, next)
    }

    fn advance_object(
        &mut self,
        identity: PoolObject,
        next: Option<PoolObject>,
    ) -> Result<Option<PoolObject>, SchedulerError> {
        let pending = self
            .scheduler
            .pending
            .as_ref()
            .ok_or(SchedulerError::UnknownObject(identity))?;
        if pending.object != identity {
            return Err(SchedulerError::CompletionMismatch {
                expected: pending.object,
                actual: identity,
            });
        }
        let pending = self
            .scheduler
            .pending
            .take()
            .ok_or(SchedulerError::UnknownObject(identity))?;
        self.scheduler.next = next;
        // The end of the secondary walk ends the sweep, whatever the pool of its last member.
        self.scheduler.finished =
            next.is_none() && (!self.world_installed || self.scheduler.secondary_phase);
        self.push_stage(InitialStageEvent {
            sequence: 0,
            stage: InitialStage::SchedulerAdvance,
            timing: InitialStageTiming::Actual,
            object: Some(identity),
            record: Some(pending.record),
            pc: pending.advance_pc,
            payload: InitialStagePayload {
                saved_next: next,
                ..InitialStagePayload::default()
            },
            state: None,
        });
        Ok(next)
    }

    /// Advances only for the actual execution owner whose latest callback completed both cleanups.
    /// Unlike [`Self::complete_object`], this natural handoff also claims the execution identity and
    /// validates its record and pre-callback saved-next link. A failure leaves the object pending.
    pub fn complete_callback(
        &mut self,
        execution: &InitialExecution,
        run: &InitialRun,
        world: &World,
    ) -> Result<Option<PoolObject>, SchedulerError> {
        let identity = execution.pool_object();
        let binding = execution.lifecycle_binding();
        if !binding.guarded
            || world.actor_of(execution.object().0) != Some(execution.actor())
            || !binding.matches_world(world)
            || !binding
                .state
                .as_ref()
                .is_some_and(|key| key.matches(&self.owner.key()))
            || !binding
                .frames
                .as_ref()
                .is_some_and(|key| key.matches(&self.frame_key))
            || self
                .bound_world
                .as_ref()
                .is_some_and(|key| !key.matches(&binding.world))
        {
            return Err(SchedulerError::LifecycleOwnerMismatch(identity));
        }
        if self.completed_callbacks.contains(&identity) {
            return Err(SchedulerError::ExecutionAlreadyClaimed(identity));
        }
        let pending = self
            .scheduler
            .pending
            .as_ref()
            .ok_or(SchedulerError::UnknownObject(identity))?;
        if pending.object != identity {
            return Err(SchedulerError::CompletionMismatch {
                expected: pending.object,
                actual: identity,
            });
        }
        if pending.record != execution.record() {
            return Err(SchedulerError::CompletionRecordMismatch {
                object: identity,
                expected: pending.record,
                actual: execution.record(),
            });
        }
        if !run.belongs_to(execution) {
            return Err(SchedulerError::CallbackOwnerMismatch(identity));
        }
        if self.world_installed && !run.matches_selection(self.scheduler.invocation.as_ref()) {
            return Err(SchedulerError::CallbackOwnerMismatch(identity));
        }
        if run.call != execution.calls() {
            return Err(SchedulerError::CallbackRunMismatch {
                object: identity,
                execution_call: execution.calls(),
                run_call: run.call,
            });
        }
        if !execution.callback_completed() || run.outcome.is_err() {
            return Err(SchedulerError::CallbackIncomplete(identity));
        }
        let actual_next = run.saved_next;
        if actual_next != pending.saved_next {
            return Err(SchedulerError::SavedNextMismatch {
                object: identity,
                expected: pending.saved_next,
                actual: actual_next,
            });
        }
        let next = self.advance_object(identity, self.scheduler.live_saved_next)?;
        self.bound_world = Some(binding.world.clone());
        if !self.execution_attachments.contains(&identity) {
            self.execution_attachments.push(identity);
        }
        self.completed_callbacks.push(identity);
        Ok(next)
    }

    fn bind_primary_guest_addresses(
        &self,
        world: &mut World,
        layout: GuestObjectLayout,
    ) -> Result<(), InitialAttachmentError> {
        // These are compatibility identities, not guest-memory writes. Every already-typed link
        // must serialize to its pool address even before that object's first VM attachment.
        let mut addresses = Vec::new();
        for object in self.primary.active() {
            let identity = PoolObject {
                pool: PoolKind::Primary,
                object: *object,
            };
            let expected = layout
                .address(identity)
                .map_err(InitialAttachmentError::ObjectAddress)?;
            let actual = world.guest.objects.get(object.0).copied();
            if actual.is_none_or(|actual| actual != 0 && actual != expected) {
                return Err(InitialAttachmentError::GuestAddressMismatch {
                    object: identity,
                    expected,
                    actual,
                });
            }
            addresses.push((object.0, expected));
        }
        for (object, address) in addresses {
            if let Some(slot) = world.guest.objects.get_mut(object) {
                *slot = address;
            }
        }
        Ok(())
    }

    /// Attaches the pending ordinary object to its existing World shell and shared frame owner.
    /// Every identity is checked before op-CF effects. The claim is consumed before
    /// [`InitialExecution::new`], so a partial attachment failure cannot be silently retried.
    pub fn attach_selected_execution(
        &mut self,
        resource: Resource<'_>,
        selected: &ScheduledObject,
        world: &mut World,
        globals: InitialGlobals,
        layout: GuestObjectLayout,
    ) -> Result<InitialExecution, InitialAttachmentError> {
        let frames = world
            .heap
            .frame_blocks()
            .ok_or(InitialAttachmentError::MissingFrameOwner)?;
        if !self.frame_key.matches(&frames.owner_key())
            || !frames
                .initial_owner_key()
                .is_some_and(|key| key.matches(&self.owner.key()))
            || self
                .bound_world
                .as_ref()
                .is_some_and(|key| !key.matches(&world.lifecycle.key()))
        {
            return Err(SchedulerError::LifecycleOwnerMismatch(selected.object).into());
        }
        if self.execution_attachments.contains(&selected.object) {
            return Err(SchedulerError::ExecutionAlreadyClaimed(selected.object).into());
        }
        let pending = self
            .scheduler
            .pending
            .as_ref()
            .ok_or(SchedulerError::UnknownObject(selected.object))?;
        if pending.object != selected.object {
            return Err(InitialAttachmentError::SelectionMismatch {
                expected: pending.object,
                actual: selected.object,
            });
        }
        if let Some(dynamic) = self
            .dynamic
            .iter()
            .rev()
            .find(|entry| entry.object == selected.object)
            .cloned()
        {
            if pending != selected
                || selected.record != dynamic.script_anchor.0
                || selected.script_anchor != dynamic.script_anchor
                || Some(selected.frame) != dynamic.frame
                || world.actor_of(selected.object.object.0) != Some(dynamic.actor)
            {
                return Err(SchedulerError::LifecycleOwnerMismatch(selected.object).into());
            }
            let expected_address = layout
                .address(selected.object)
                .map_err(InitialAttachmentError::ObjectAddress)?;
            let actual_address = world.guest.objects.get(selected.object.object.0).copied();
            if actual_address != Some(expected_address) {
                return Err(InitialAttachmentError::GuestAddressMismatch {
                    object: selected.object,
                    expected: expected_address,
                    actual: actual_address,
                });
            }
            let execution = InitialExecution::new_dynamic_attached(
                world,
                dynamic.actor,
                dynamic.object,
                dynamic.script_anchor.0,
                dynamic.script_anchor,
                globals,
            )
            .map_err(InitialAttachmentError::DynamicExecution)?;
            self.bind_primary_guest_addresses(world, layout)?;
            self.execution_attachments.push(selected.object);
            self.bound_world = Some(world.lifecycle.key());
            return Ok(execution);
        }
        if self.world_installed {
            let constructed = self
                .object(selected.object)
                .ok_or(SchedulerError::UnknownObject(selected.object))?;
            if pending != selected
                || selected.record != constructed.record().offset
                || selected.script_anchor != constructed.record().script_anchor
                || selected.frame != constructed.frame().id
            {
                return Err(SchedulerError::LifecycleOwnerMismatch(selected.object).into());
            }
            let index = self
                .world_object_index(selected.object)
                .map_err(InitialAttachmentError::DynamicExecution)?;
            let actor = world
                .actor_of(index)
                .ok_or(InitialAttachmentError::MissingWorldActor(selected.object))?;
            if !self.installed_actors.contains(&(selected.object, actor)) {
                return Err(SchedulerError::LifecycleOwnerMismatch(selected.object).into());
            }
            let expected_address = layout
                .address(selected.object)
                .map_err(InitialAttachmentError::ObjectAddress)?;
            let actual_address = world.guest.objects.get(index).copied();
            if actual_address != Some(expected_address) {
                return Err(InitialAttachmentError::GuestAddressMismatch {
                    object: selected.object,
                    expected: expected_address,
                    actual: actual_address,
                });
            }
            let execution = InitialExecution::new_dynamic_attached(
                world,
                actor,
                selected.object,
                selected.record,
                selected.script_anchor,
                globals,
            )
            .map_err(InitialAttachmentError::DynamicExecution)?;
            self.execution_attachments.push(selected.object);
            return Ok(execution);
        }
        let InitialObject::Ordinary(constructed) = self
            .objects
            .iter()
            .find(|object| object.identity() == selected.object)
            .ok_or(SchedulerError::UnknownObject(selected.object))?
        else {
            return Err(InitialAttachmentError::SecondaryUnsupported(
                selected.object,
            ));
        };
        if constructed.record.offset != selected.record {
            return Err(InitialAttachmentError::RecordMismatch {
                object: selected.object,
                expected: selected.record,
                actual: constructed.record.offset,
            });
        }
        if constructed.frame.id != selected.frame {
            return Err(InitialAttachmentError::FrameMismatch {
                object: selected.object,
                expected: selected.frame,
                actual: constructed.frame.id,
            });
        }
        if constructed.record.script_anchor != selected.script_anchor {
            return Err(InitialAttachmentError::ScriptAnchorMismatch {
                object: selected.object,
                expected: selected.script_anchor,
                actual: constructed.record.script_anchor,
            });
        }
        if pending != selected {
            return Err(InitialAttachmentError::SelectionMismatch {
                expected: pending.object,
                actual: selected.object,
            });
        }
        let expected_address = layout
            .address(selected.object)
            .map_err(InitialAttachmentError::ObjectAddress)?;
        let actual_address = world.guest.objects.get(selected.object.object.0).copied();
        if actual_address != Some(expected_address) {
            return Err(InitialAttachmentError::GuestAddressMismatch {
                object: selected.object,
                expected: expected_address,
                actual: actual_address,
            });
        }
        if world.heap.frame_blocks().is_none() {
            return Err(InitialAttachmentError::MissingFrameOwner);
        }
        let actor = world
            .actor_of(selected.object.object.0)
            .filter(|actor| {
                world
                    .actor(*actor)
                    .is_ok_and(|actor| actor.object == selected.object.object.0)
            })
            .ok_or(InitialAttachmentError::MissingWorldActor(selected.object))?;
        self.bind_primary_guest_addresses(world, layout)?;
        self.execution_attachments.push(selected.object);
        self.bound_world = Some(world.lifecycle.key());
        InitialExecution::new_attached(resource, constructed.as_ref(), world, actor, globals)
            .map_err(InitialAttachmentError::Execution)
    }

    fn secondary_record(
        resource: InitialResource<'_>,
        descriptor: RecordDescriptor,
    ) -> Result<CreationRecord, BootstrapError> {
        let word = |offset| {
            resource
                .word(offset)
                .map_err(|_| BootstrapError::Resource { offset })
        };
        let half = |offset| {
            resource
                .half(offset)
                .map_err(|_| BootstrapError::Resource { offset })
        };
        let byte = |offset| {
            resource
                .byte(offset)
                .map_err(|_| BootstrapError::Resource { offset })
        };
        let relocation = |offset| {
            resource
                .parsed
                .relocations
                .get(&offset)
                .copied()
                .map(|target| target.map(DpsxOffset))
                .ok_or(BootstrapError::MissingRelocation { offset })
        };
        let offset = descriptor.offset;
        if descriptor.operand_count > u32::from(descriptor.frame_base_words) {
            return Err(BootstrapError::OperandCountExceedsFrame {
                operands: descriptor.operand_count,
                frame_base_words: u32::from(descriptor.frame_base_words),
            });
        }
        let operand_source = if descriptor.operand_count == 0 {
            None
        } else {
            relocation(offset + 0x20)?
                .ok_or(BootstrapError::MissingOperandSource {
                    offset: offset + 0x20,
                })?
                .into()
        };
        let mut operands = Vec::with_capacity(descriptor.operand_count as usize);
        if let Some(DpsxOffset(source)) = operand_source {
            for index in 0..descriptor.operand_count {
                let at = source
                    .checked_add(index.checked_mul(4).ok_or(BootstrapError::SizeOverflow)?)
                    .ok_or(BootstrapError::SizeOverflow)?;
                operands.push(Value::Int(word(at)? as i32));
            }
        }
        let first_path = relocation(offset + 0x34)?;
        let second_path = match resource.parsed.relocations.get(&(offset + 0x38)) {
            Some(target) => target.map(DpsxOffset),
            None if first_path.is_none() => None,
            None => {
                return Err(BootstrapError::MissingRelocation {
                    offset: offset + 0x38,
                });
            }
        };
        let angle = |at| half(at).map(|value| i32::from(value as i16) << 12);
        Ok(CreationRecord {
            offset,
            angles: [angle(offset)?, angle(offset + 2)?, angle(offset + 4)?],
            position: [
                word(offset + 8)? as i32,
                word(offset + 0x0C)? as i32,
                word(offset + 0x10)? as i32,
            ],
            word_40: word(offset + 0x14)? as i32,
            script_anchor: relocation(offset + 0x18)?.ok_or(
                BootstrapError::MissingScriptAnchor {
                    offset: offset + 0x18,
                },
            )?,
            operand_count: descriptor.operand_count,
            operands,
            frame_base_words: u32::from(descriptor.frame_base_words),
            event_count: descriptor.event_count,
            extra_frame_words: descriptor.extra_frame_words,
            allocated_words: descriptor.allocated_words,
            first_path,
            second_path,
            flags_3c: half(offset + 0x3C)?,
            bytes_16_17: [byte(offset + 0x3E)?, byte(offset + 0x3F)?],
        })
    }

    fn construct_primary(
        &mut self,
        resource: InitialResource<'_>,
        executable: &Executable,
        descriptor: RecordDescriptor,
        mut inputs: ConstructionInputs,
    ) -> Result<Construction, InitialError> {
        if let Some(residue) = &self.primary_residue
            && residue.reset_complete
            && let Some(head) = self.primary.free_head()
        {
            // This is retained ObjectState metadata, not a source constructor read/store.
            // The physical path must not replace the selected record's unwritten +150 with
            // the old standalone component's common residual argument.
            let record = residue
                .records
                .get(head.0)
                .ok_or(InitialError::PrimaryResidue(PoolError::ResidueRange))?;
            let known = record
                .known_bytes()
                .is_none_or(|bits| bits.get(0x150 / 4).is_some_and(|mask| mask & 3 == 3));
            inputs.residual_half_150 = if known {
                Some(
                    record
                        .u16(0x150)
                        .map_err(|_| InitialError::PrimaryResidue(PoolError::ResidueRange))?,
                )
            } else {
                None
            };
        }
        let first_path = descriptor
            .offset
            .checked_add(0x34)
            .ok_or(InitialError::SizeOverflow)?;
        let second_path = descriptor
            .offset
            .checked_add(0x38)
            .ok_or(InitialError::SizeOverflow)?;
        let mut constructor_parsed = resource.parsed.clone();
        if matches!(constructor_parsed.relocations.get(&first_path), Some(&None))
            && !constructor_parsed.relocations.contains_key(&second_path)
        {
            constructor_parsed.relocations.insert(second_path, None);
        }
        let constructor_resource = Resource::new(resource.bytes, &constructor_parsed);
        let plan = self
            .frames
            .plan(descriptor.allocated_words)
            .map_err(InitialError::Frames)?;
        self.frames.prepare(plan).map_err(InitialError::Frames)?;
        let remaining = self.frames.remaining_words();
        let (scratch_base, scratch_remaining) = plan.scratch();
        let mut scratch = FrameAllocator::new(scratch_base, scratch_remaining);
        let result = {
            let mut observer = PrimaryConstructionObserver {
                frames: &mut self.frames,
                secondary: &self.secondary,
                sink: StageSink::new(&mut self.stages, &mut self.startup),
                record: descriptor.offset,
                plan,
            };
            actor_bootstrap::construct_observed(
                constructor_resource,
                executable,
                descriptor.offset,
                inputs,
                &mut self.primary,
                &mut scratch,
                &mut observer,
            )
        };
        result.map_err(|mut source| {
            if let BootstrapError::FrameExhausted {
                remaining: source_remaining,
                ..
            } = &mut source
            {
                *source_remaining = remaining;
            }
            InitialError::Constructor {
                index: descriptor.index,
                record: descriptor.offset,
                source,
            }
        })
    }

    fn construct_traversal(
        &mut self,
        resource: InitialResource<'_>,
        executable: &Executable,
        target: Option<u32>,
        inputs: InitialConstructionInputs,
    ) -> Result<Option<Constructed>, InitialError> {
        if self.traversal_started {
            return Err(InitialError::TraversalAlreadyStarted);
        }
        if matches!(self.frame_owner, FrameOwnerLocation::Detached) {
            return Err(InitialError::FrameOwnerDetached);
        }
        let table = resource.creation_table()?;
        self.traversal_started = true;
        for index in 0..table.count {
            let record = resource.record(table, index)?;
            if record.skip {
                self.push_simple_stage(
                    InitialStage::Skipped,
                    None,
                    Some(record.offset),
                    CREATION_SKIP_READ_PC,
                );
                self.history.push(InitialEvent::Skipped {
                    index,
                    record: record.offset,
                });
                if Some(record.offset) == target {
                    return Err(InitialError::TargetSkipped {
                        index,
                        record: record.offset,
                    });
                }
                continue;
            }
            self.push_simple_stage(
                InitialStage::ConstructorEntry,
                None,
                Some(record.offset),
                CONSTRUCTOR_ENTRY_PC,
            );
            if record.variant == 0 {
                let result = self.construct_primary(resource, executable, record, inputs.ordinary);
                match result? {
                    Construction::Created(created) => {
                        let created = *created;
                        self.history.push(InitialEvent::Created {
                            index,
                            record: record.offset,
                            pool: PoolKind::Primary,
                            object: created.object,
                            frame: created.frame.id,
                        });
                        self.constructed.push(created.clone());
                        self.objects
                            .push(InitialObject::Ordinary(Box::new(created.clone())));
                        self.push_simple_stage(
                            InitialStage::ConstructorReturn,
                            Some(PoolObject {
                                pool: PoolKind::Primary,
                                object: created.object,
                            }),
                            Some(record.offset),
                            CONSTRUCTOR_RETURN_PC,
                        );
                        if Some(record.offset) == target {
                            return Ok(Some(created));
                        }
                    }
                    Construction::Exhausted { consumed_operands } => {
                        self.push_simple_stage(
                            InitialStage::Exhausted,
                            None,
                            Some(record.offset),
                            CONSTRUCTOR_RETURN_PC,
                        );
                        self.history.push(InitialEvent::Exhausted {
                            index,
                            record: record.offset,
                            pool: PoolKind::Primary,
                            consumed_operands,
                        });
                        self.push_simple_stage(
                            InitialStage::ConstructorReturn,
                            None,
                            Some(record.offset),
                            CONSTRUCTOR_RETURN_PC,
                        );
                        if Some(record.offset) == target {
                            return Err(InitialError::TargetExhausted {
                                index,
                                record: record.offset,
                                consumed_operands,
                            });
                        }
                    }
                }
                continue;
            }

            let secondary_record = Self::secondary_record(resource, record).map_err(|source| {
                InitialError::SecondaryRecord {
                    index,
                    record: record.offset,
                    source,
                }
            })?;
            let pools = self.pools_snapshot();
            let result = initial_pools::construct_secondary(
                executable,
                secondary_record,
                inputs.secondary,
                pools,
                &mut self.secondary,
                &mut self.frames,
                &mut StageSink::new(&mut self.stages, &mut self.startup),
            );
            match result.map_err(|source| InitialError::SecondaryConstructor {
                index,
                record: record.offset,
                source,
            })? {
                SecondaryConstruction::Created(created) => {
                    let created = *created;
                    self.history.push(InitialEvent::Created {
                        index,
                        record: record.offset,
                        pool: PoolKind::Secondary,
                        object: created.object,
                        frame: created.frame.id,
                    });
                    let target_identity = (created.object, created.frame.id);
                    self.objects
                        .push(InitialObject::Secondary(Box::new(created)));
                    self.push_simple_stage(
                        InitialStage::ConstructorReturn,
                        Some(PoolObject {
                            pool: PoolKind::Secondary,
                            object: target_identity.0,
                        }),
                        Some(record.offset),
                        CONSTRUCTOR_RETURN_PC,
                    );
                    if Some(record.offset) == target {
                        return Err(InitialError::TargetSecondary {
                            index,
                            record: record.offset,
                            object: target_identity.0,
                            frame: target_identity.1,
                        });
                    }
                }
                SecondaryConstruction::Exhausted { consumed_operands } => {
                    self.push_simple_stage(
                        InitialStage::Exhausted,
                        None,
                        Some(record.offset),
                        CONSTRUCTOR_RETURN_PC,
                    );
                    self.history.push(InitialEvent::Exhausted {
                        index,
                        record: record.offset,
                        pool: PoolKind::Secondary,
                        consumed_operands,
                    });
                    self.push_simple_stage(
                        InitialStage::ConstructorReturn,
                        None,
                        Some(record.offset),
                        CONSTRUCTOR_RETURN_PC,
                    );
                    if Some(record.offset) == target {
                        return Err(InitialError::TargetExhausted {
                            index,
                            record: record.offset,
                            consumed_operands,
                        });
                    }
                }
            }
        }
        match target {
            Some(target) => Err(InitialError::TargetNotPresent {
                target,
                count: table.count,
                records: table.records,
            }),
            None => {
                self.traversal_finished = true;
                Ok(None)
            }
        }
    }

    /// Runs `fn_0003BE18` once through `target`, retaining every earlier allocation and all partial
    /// effects at an error. A second call is rejected rather than replaying the resource prefix.
    pub fn construct_until(
        &mut self,
        resource: InitialResource<'_>,
        executable: &Executable,
        target: u32,
        inputs: InitialConstructionInputs,
    ) -> Result<Constructed, InitialError> {
        self.construct_traversal(resource, executable, Some(target), inputs)?
            .ok_or(InitialError::Internal(
                "targeted traversal reached its natural end",
            ))
    }

    /// Runs the finite resource table to its actual end without a sentinel or reserved target.
    /// Constructor failures retain their exact record and all partial effects; only natural table
    /// completion enables the strict post-constructor object handoff.
    pub fn construct_all(
        &mut self,
        resource: InitialResource<'_>,
        executable: &Executable,
        inputs: InitialConstructionInputs,
    ) -> Result<(), InitialError> {
        match self.construct_traversal(resource, executable, None, inputs)? {
            None => Ok(()),
            Some(_) => Err(InitialError::Internal(
                "untargeted traversal unexpectedly returned a target",
            )),
        }
    }

    /// Describes the first later object-phase VM call without executing it. In particular,
    /// `fn_0003BE18` itself never calls `fn_0003C1BC`.
    pub fn first_script_boundary(&self) -> Option<ScriptBoundary> {
        let object = self.primary.active().first().copied()?;
        self.constructed
            .iter()
            .find(|created| created.object == object)
            .map(|created| ScriptBoundary {
                call_pc: OBJECT_VM_CALL_PC,
                object: created.object,
                record: created.record.offset,
                script_anchor: created.record.script_anchor,
            })
    }
}

/// Boundary between completed resource construction and the later object-phase script dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScriptBoundary {
    /// `JAL fn_0003C1BC` in the object loop, not a call made by the loader.
    pub call_pc: u32,
    /// First primary object in the current construction history.
    pub object: ObjectId,
    /// Its stable resource identity.
    pub record: u32,
    /// Constructor-established script anchor; the op `0xCF` header still has to be consumed.
    pub script_anchor: DpsxOffset,
}

/// Failed journal handoff; the unmodified input remains available to its caller.
#[derive(Debug)]
pub struct InitialJournalResumeError {
    /// Validation failure.
    pub source: InitialError,
    /// Original ordered journal, returned without dropping or renumbering events.
    pub journal: crate::startup_events::StartupJournal,
}

impl fmt::Display for InitialJournalResumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "initial journal resume: {}", self.source)
    }
}

impl std::error::Error for InitialJournalResumeError {}

/// Validation, explicit dispatch frontier, target outcome, or existing constructor failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialError {
    /// The live causal ledger rejected an event; completed memory stores remain committed.
    ProgressHistory(String),
    /// The destination sink still owns events and cannot accept another journal.
    JournalDestinationNotEmpty,
    /// An input event's sequence differs from its actual position.
    JournalSequence {
        /// Zero-based position of the invalid event.
        position: usize,
        /// Sequence stored in that event.
        actual: usize,
    },
    /// Current reset was already attempted or the constructor traversal has started.
    CurrentResetOrder,
    /// The shared current-memory owner rejected a reset; earlier stores remain committed.
    CurrentReset(crate::level_state::LevelStateError),
    /// This one-shot loader already started; retrying would replay allocations from record zero.
    TraversalAlreadyStarted,
    /// Checked DPSX access failed.
    Resource {
        /// Requested offset.
        offset: u32,
    },
    /// Checked world-header access failed.
    WorldHeader {
        /// Requested header offset.
        offset: u32,
    },
    /// The creation-record pointer has no loader relocation.
    MissingRelocation {
        /// Header pointer-field offset.
        offset: u32,
    },
    /// The relocated creation-record pointer is null.
    NullCreationRecords {
        /// Header pointer-field offset.
        offset: u32,
    },
    /// Record index is outside the source count.
    RecordIndex {
        /// Requested index.
        index: u16,
        /// Source count.
        count: u16,
    },
    /// Host size arithmetic failed.
    SizeOverflow,
    /// Typed identity has no completed constructor output in this owner.
    UnknownObject(PoolObject),
    /// Source-backed primary pool reset failed before the loader traversal started.
    Reset(BootstrapError),
    /// Secondary pool capacity or free-list validation failed.
    SecondaryPool(PoolError),
    /// Source-derived primary scratch span is invalid before pool construction.
    PrimaryResidue(PoolError),
    /// The constructor requires the payload owner that was already detached to a World heap.
    FrameOwnerDetached,
    /// Frame capacity/history validation or allocation failed.
    Frames(FrameError),
    /// Existing ordinary constructor failed; all earlier effects remain in [`InitialState`].
    Constructor {
        /// Resource index being dispatched.
        index: u16,
        /// Record being dispatched.
        record: u32,
        /// Exact existing error, including frame exhaustion details.
        source: BootstrapError,
    },
    /// Secondary resource validation failed before its object allocation.
    SecondaryRecord {
        /// Resource index being dispatched.
        index: u16,
        /// Record being dispatched.
        record: u32,
        /// Checked record error.
        source: BootstrapError,
    },
    /// Secondary constructor failed; sparse partial state remains in the secondary pool.
    SecondaryConstructor {
        /// Resource index being dispatched.
        index: u16,
        /// Record being dispatched.
        record: u32,
        /// Exact secondary error.
        source: SecondaryError,
    },
    /// The requested target is a valid secondary result, not an ordinary [`Constructed`] value.
    TargetSecondary {
        /// Resource index.
        index: u16,
        /// Secondary target record.
        record: u32,
        /// Actual secondary object handle.
        object: ObjectId,
        /// Actual frame handle.
        frame: FrameId,
    },
    /// The requested target was skipped before any constructor call.
    TargetSkipped {
        /// Resource index.
        index: u16,
        /// Skipped target record.
        record: u32,
    },
    /// The target returned zero through the original exhaustion path.
    TargetExhausted {
        /// Resource index.
        index: u16,
        /// Exhausted target record.
        record: u32,
        /// Operands consumed by the helper.
        consumed_operands: u32,
    },
    /// The finite resource table ended without the requested stable identity.
    TargetNotPresent {
        /// Requested record.
        target: u32,
        /// Number of records examined.
        count: u16,
        /// Relocated table base.
        records: DpsxOffset,
    },
    /// Internal output invariant failed without inventing a fallback object.
    Internal(&'static str),
}

impl fmt::Display for InitialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProgressHistory(error) => write!(f, "initial progress history: {error}"),
            Self::JournalDestinationNotEmpty => {
                write!(f, "initial journal destination is not empty")
            }
            Self::JournalSequence { position, actual } => write!(
                f,
                "initial journal event at position {position} has sequence {actual}"
            ),
            Self::CurrentResetOrder => {
                write!(f, "current reset must precede constructors exactly once")
            }
            Self::CurrentReset(error) => write!(f, "initial current reset: {error}"),
            Self::TraversalAlreadyStarted => write!(f, "initial-object traversal already started"),
            Self::Resource { offset } => {
                write!(f, "invalid initial-object DPSX read at {offset:#x}")
            }
            Self::WorldHeader { offset } => {
                write!(f, "invalid initial-object world-header read at {offset:#x}")
            }
            Self::MissingRelocation { offset } => {
                write!(f, "missing creation-table relocation at {offset:#x}")
            }
            Self::NullCreationRecords { offset } => {
                write!(f, "null creation-table relocation at {offset:#x}")
            }
            Self::RecordIndex { index, count } => {
                write!(f, "creation-record index {index} exceeds count {count}")
            }
            Self::SizeOverflow => write!(f, "initial-object size overflow"),
            Self::UnknownObject(object) => {
                write!(f, "initial object {object:?} has no constructor output")
            }
            Self::Reset(error) => write!(f, "initial-object pool reset: {error}"),
            Self::SecondaryPool(error) => write!(f, "secondary pool reset: {error}"),
            Self::PrimaryResidue(error) => write!(f, "primary pool residue: {error}"),
            Self::FrameOwnerDetached => write!(f, "initial frame owner was already detached"),
            Self::Frames(error) => write!(f, "initial frame blocks: {error}"),
            Self::Constructor {
                index,
                record,
                source,
            } => write!(
                f,
                "initial constructor record {index} at {record:#x}: {source}"
            ),
            Self::SecondaryRecord {
                index,
                record,
                source,
            } => write!(f, "secondary record {index} at {record:#x}: {source}"),
            Self::SecondaryConstructor {
                index,
                record,
                source,
            } => write!(
                f,
                "secondary constructor record {index} at {record:#x}: {source}"
            ),
            Self::TargetSecondary {
                index,
                record,
                object,
                frame,
            } => write!(
                f,
                "target record {index} ({record:#x}) is secondary object {} frame {}",
                object.0, frame.0
            ),
            Self::TargetSkipped { index, record } => {
                write!(f, "target record {index} ({record:#x}) was skipped")
            }
            Self::TargetExhausted {
                index,
                record,
                consumed_operands,
            } => write!(
                f,
                "target record {index} ({record:#x}) exhausted after {consumed_operands} operands"
            ),
            Self::TargetNotPresent {
                target,
                count,
                records,
            } => write!(
                f,
                "target {target:#x} is absent from {count} records at {:#x}",
                records.0
            ),
            Self::Internal(what) => write!(f, "initial-object internal error: {what}"),
        }
    }
}

impl std::error::Error for InitialError {}

impl From<BootstrapError> for InitialError {
    fn from(error: BootstrapError) -> Self {
        Self::Reset(error)
    }
}
