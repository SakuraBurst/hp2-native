//! Original logical sound requests, record ownership and request-command production.
//!
//! This module ports the reached mode-0 path through `fn_00050D90`, `fn_00050EA4`,
//! `fn_00050CBC`, `fn_00051030`, `fn_000511A0`, `fn_000513D8`, `fn_00051784`,
//! `fn_00051CC4` and `fn_00052B80`. Logical record `+0x38` is allocated from the
//! request bank's record history. It is neither a [`VoiceRecordId`] nor an SPU node index.
//! Request commands retain both payload words, including residual words not rewritten by
//! their opcode. The queue also represents the original record-less zero command with a null
//! record pointer. No SPU allocation, audible backend or sample-length completion is performed.

use std::fmt;

use crate::sound_buffer::{BufferId, ReleaseOutcome};
use crate::sound_init::{SampleTable, SelectedSample, SoundInitError};
use crate::sound_mode1::{
    BufferService, ConstructError, ConstructInput, Store, StreamContext, StreamError,
    construct_511a0,
};
use crate::sound_service::SoundResourceId;
use crate::sound_state::{SoundState, StartOutcome, StartTransition};
use crate::sound_stream::{SampleDataId, StreamRecord, StreamSample};
use crate::sound_stream_resources::{
    Mode1Descriptor, Mode1DescriptorTable, SoundStreamResourceError,
};
use crate::sound_voice::{VoiceError, VoiceRecordId};

/// Original request/record flag which makes a logical record active.
pub const RECORD_ACTIVE: u32 = 8;
/// Original opcode used for a newly allocated logical request.
pub const REQUEST_COMMAND2: u16 = 2;
/// Original opcode used for a group request whose slot remains `-1`.
pub const REQUEST_COMMAND13: u16 = 13;
/// Original opcode used before logical record recycling.
pub const REQUEST_COMMAND3: u16 = 3;
/// Default rate written by the logical record constructors.
pub const LOGICAL_RATE_DIVISOR: u32 = 0xAC44;
/// Maximum number of newly assigned logical owner slots.
pub const LOGICAL_SLOT_CAPACITY: u32 = 32;

/// Checked host identity of one logical driver record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LogicalRecordId(usize);

impl LogicalRecordId {
    /// Creates a handle for a receiving [`SoundRequestProducer`] to validate.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native storage index, never the logical owner slot.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Guest addresses used only to diagnose `50D90` stores on the native record owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalGroupLayout {
    /// Logical driver base supplied to `50D90`.
    pub driver_address: u32,
    /// Base of the driver's `0x4C`-byte record array.
    pub record_array_address: u32,
}

/// Guest diagnostic addresses for the observed mode-1 request path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode1RequestInputs {
    /// Original request word `+0x2C`, consumed only when mode-1 `511A0` is called.
    pub producer_argument_2c: u32,
    /// Driver and record addresses used by record and list stores.
    pub layout: LogicalGroupLayout,
    /// Base of the request receiving the `52BC8` signed-halfword slot store.
    pub request_guest_base: u32,
    /// Original `gp+0x1760` temporary-command base; payload words follow at `+4/+8/+0x0C`.
    pub pending_command_base: u32,
}

/// Buffer boundary required by mode-1 construction and schedule-1 cleanup.
pub trait Mode1RequestService: BufferService {
    /// Calls checked `4CD80`, including its null and disabled-mode ordinary outcomes.
    fn release_4cd80(
        &mut self,
        buffer: Option<BufferId>,
        observe: &mut dyn FnMut(crate::sound_buffer::Store),
    ) -> Result<ReleaseOutcome, Self::Error>;
}

/// Mode-1 request failure with the original helper that failed and its completed prefix intact.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode1RequestError<E> {
    /// Record/list/request production failed in the shared logical kernel.
    Request(SoundRequestError),
    /// The immutable mode-1 table rejected a resource shape other than an invalid selector.
    Resource(SoundStreamResourceError),
    /// `511A0`, `4CC7C` or `4CC68` failed after its completed stores.
    Construct(ConstructError<E>),
    /// Checked `4CD80` rejected the buffer before stream or record cleanup.
    BufferRelease(E),
    /// Stream identity or cleanup failed after the completed buffer-release prefix.
    Stream(StreamError),
}

impl<E: fmt::Display> fmt::Display for Mode1RequestError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(error) => error.fmt(f),
            Self::Resource(error) => error.fmt(f),
            Self::Construct(error) => error.fmt(f),
            Self::BufferRelease(error) => write!(f, "mode-1 buffer release failed: {error}"),
            Self::Stream(error) => error.fmt(f),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for Mode1RequestError<E> {}

impl<E> From<SoundRequestError> for Mode1RequestError<E> {
    fn from(error: SoundRequestError) -> Self {
        Self::Request(error)
    }
}

impl<E> From<SoundStreamResourceError> for Mode1RequestError<E> {
    fn from(error: SoundStreamResourceError) -> Self {
        Self::Resource(error)
    }
}

impl<E> From<ConstructError<E>> for Mode1RequestError<E> {
    fn from(error: ConstructError<E>) -> Self {
        Self::Construct(error)
    }
}

impl<E> From<StreamError> for Mode1RequestError<E> {
    fn from(error: StreamError) -> Self {
        Self::Stream(error)
    }
}

/// One completed guest-width store observed during native group construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalGroupStore {
    /// Original store instruction, including the `50E68` branch-delay store.
    pub pc: u32,
    /// Wrapping guest compatibility address.
    pub address: u32,
    /// Store width in bytes: 1, 2 or 4.
    pub width: u8,
    /// Zero-extended value stored at that width.
    pub value: u32,
}

/// One full request-command payload, including words left over from an earlier command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalCommand {
    /// Original command halfword `+0x00`.
    pub opcode: u16,
    /// Record pointer at command `+0x0C`, replaced by a checked host handle.
    /// `None` is the original null pointer of the record-less zero command.
    pub record: Option<LogicalRecordId>,
    /// Command word `+0x04`; `None` means that no reaching writer is established.
    pub value_04: Option<u32>,
    /// Command word `+0x08`; `None` means that no reaching writer is established.
    pub value_08: Option<u32>,
}

impl LogicalCommand {
    /// Constructs the record-less zero command used by `4DE54`.
    pub const fn zero() -> Self {
        Self {
            opcode: 0,
            record: None,
            value_04: Some(0x80),
            value_08: Some(0),
        }
    }
}

/// One active command and its original signed-compared relative delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveLogicalCommand {
    /// Full command payload.
    pub command: LogicalCommand,
    /// Wrapping 32-bit delay relative to the preceding command.
    pub relative_delay: u32,
}

/// Complete declared logical-driver state at one chronological boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalDriverSnapshot {
    /// Every logical record, including unwritten optional fields and both list links.
    pub records: Vec<LogicalRecord>,
    /// Free-record list in head-first order.
    pub free: Vec<LogicalRecordId>,
    /// Allocated records in head-first order; a corrupt tail is represented by the valid reachable prefix.
    pub allocated: Vec<LogicalRecordId>,
    /// Allocated-list head at driver `+0x18`.
    pub allocated_head: Option<LogicalRecordId>,
    /// Active command storage, capacity and relative delays.
    pub queue: LogicalCommandQueue,
    /// Interned resource descriptors.
    pub samples: Vec<LogicalSample>,
    /// Temporary command opcode retained by the producer.
    pub pending_opcode: u16,
    /// Temporary command record pointer.
    pub pending_record: Option<LogicalRecordId>,
    /// Temporary command word `+0x04`.
    pub pending_value_04: Option<u32>,
    /// Temporary command word `+0x08`.
    pub pending_value_08: Option<u32>,
    /// Whether the original global sound context is present.
    pub context_ready: bool,
    /// Driver word `+0x4C`.
    pub driver_mode: u32,
    /// Global word `+0x90`.
    pub global_flags_90: u32,
}

/// One actual queue insertion and the complete logical state immediately around it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalCommandTransition {
    /// Command offered to `4D418`.
    pub command: LogicalCommand,
    /// Requested signed-compared relative delay.
    pub delay: u32,
    /// Whether a free command block was available.
    pub inserted: bool,
    /// Original call instruction.
    pub call_pc: u32,
    /// State before any queue mutation.
    pub before: LogicalDriverSnapshot,
    /// State after insertion or full-queue rejection.
    pub after: LogicalDriverSnapshot,
}

/// Full-payload command storage used by the logical producer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalCommandQueue {
    capacity: usize,
    active: Vec<ActiveLogicalCommand>,
}

impl LogicalCommandQueue {
    /// Constructs an empty queue with the driver constructor's command capacity.
    pub fn new(capacity: usize) -> Result<Self, SoundRequestError> {
        let mut active = Vec::new();
        active
            .try_reserve(capacity)
            .map_err(|_| SoundRequestError::Allocation)?;
        Ok(Self { capacity, active })
    }

    /// Number of command blocks owned by active and free storage.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of currently available command blocks.
    pub fn free_len(&self) -> usize {
        self.capacity.saturating_sub(self.active.len())
    }

    /// Active commands in original delay-list order.
    pub fn active(&self) -> &[ActiveLogicalCommand] {
        &self.active
    }

    /// Removes the head after its handler succeeds. Unsupported handlers leave it queued.
    pub fn pop(&mut self) -> Option<ActiveLogicalCommand> {
        if self.active.is_empty() {
            None
        } else {
            Some(self.active.remove(0))
        }
    }

    /// Inserts a full command with signed relative-delay ordering and equal-delay FIFO order.
    /// Returns `false` without changing the queue when no command block is free.
    pub fn insert(
        &mut self,
        command: LogicalCommand,
        delay: u32,
    ) -> Result<bool, SoundRequestError> {
        if self.active.len() == self.capacity {
            return Ok(false);
        }
        self.active
            .try_reserve(1)
            .map_err(|_| SoundRequestError::Allocation)?;
        let mut remaining = delay;
        let mut position = self.active.len();
        for (index, existing) in self.active.iter_mut().enumerate() {
            if (remaining as i32) < (existing.relative_delay as i32) {
                existing.relative_delay = existing.relative_delay.wrapping_sub(remaining);
                position = index;
                break;
            }
            remaining = remaining.wrapping_sub(existing.relative_delay);
        }
        self.active.insert(
            position,
            ActiveLogicalCommand {
                command,
                relative_delay: remaining,
            },
        );
        Ok(true)
    }

    pub(crate) fn remove_record(
        &mut self,
        record: LogicalRecordId,
    ) -> Result<usize, SoundRequestError> {
        let mut removed = 0usize;
        let mut index = 0usize;
        while index < self.active.len() {
            let current = *self
                .active
                .get(index)
                .ok_or(SoundRequestError::InvalidList(
                    "command removal index escaped the active list",
                ))?;
            if current.command.record != Some(record) {
                index = index.checked_add(1).ok_or(SoundRequestError::InvalidList(
                    "command removal index overflowed",
                ))?;
                continue;
            }
            if let Some(next_index) = index.checked_add(1)
                && let Some(next) = self.active.get_mut(next_index)
            {
                next.relative_delay = next.relative_delay.wrapping_add(current.relative_delay);
            }
            self.active.remove(index);
            removed = removed
                .checked_add(1)
                .ok_or(SoundRequestError::InvalidList(
                    "removed command count overflowed",
                ))?;
        }
        Ok(removed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PendingLogicalCommand {
    opcode: u16,
    record: Option<LogicalRecordId>,
    value_04: Option<u32>,
    value_08: Option<u32>,
}

/// The actual descriptor shape retained by the logical producer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogicalSampleDescriptor {
    /// Original 20-byte mode-0 descriptor and checked sample-data range.
    Mode0(SelectedSample),
    /// Original 16-byte mode-1 stream descriptor; no mode-0 fields are synthesized.
    Mode1(crate::sound_stream_resources::Mode1Descriptor),
}

impl LogicalSampleDescriptor {
    /// Extracts a mode-0 descriptor for the existing mode-0 voice service.
    pub fn mode0(self) -> Result<SelectedSample, SoundRequestError> {
        match self {
            Self::Mode0(selected) => Ok(selected),
            Self::Mode1(_) => Err(SoundRequestError::RecordProducerMode { mode: 1 }),
        }
    }

    fn pitch_halfword(self) -> i16 {
        match self {
            Self::Mode0(selected) => selected.raw.pitch_flags as u16 as i16,
            Self::Mode1(selected) => {
                let [_, _, _, _, low, high, ..] = *selected.bytes();
                i16::from_le_bytes([low, high])
            }
        }
    }
}

/// Resource identity and transformed descriptor retained by the producer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalSample {
    /// Caller-owned resource bank identity.
    pub resource: SoundResourceId,
    /// Original signed descriptor selector.
    pub selector: i16,
    /// Selected descriptor, including its checked data offset and length.
    pub selected: LogicalSampleDescriptor,
}

/// One logical record and its original ownership/list fields.
///
/// Optional stream fields are genuinely unknown until a source writer reaches them. In
/// particular, `50D90` does not initialize retry, sample or stream-flag storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalRecord {
    /// Checked storage identity.
    pub id: LogicalRecordId,
    /// Request-bank anchor at record `+0x0C`; zero is represented by `None`.
    pub owner: Option<LogicalRecordId>,
    /// Owner-local halfword `+0x38`, not an SPU channel.
    pub logical_slot: u16,
    /// Group/list bound at byte `+0x3D`, with original byte wrapping on updates.
    pub capacity: u8,
    /// Typed mode-1 stream-slot identity at record `+0x18`.
    pub stream_slot_18: Option<crate::sound_mode1::StreamSlotId>,
    /// Whether `+0x18` has a reaching writer, independently of its null value.
    pub stream_slot_known: bool,
    /// Record word `+0x1C`.
    pub flags: u32,
    /// Record word `+0x20`.
    pub pitch: u32,
    /// Record word `+0x24`, if written by a reached constructor.
    pub rate_divisor: Option<u32>,
    /// Record word `+0x28`.
    pub volume_left: u32,
    /// Record word `+0x2C`.
    pub volume_right: u32,
    /// Record word `+0x30`, if written by a reached constructor.
    pub balance_left: Option<u32>,
    /// Record word `+0x34`, if written by a reached constructor.
    pub balance_right: Option<u32>,
    /// Record byte `+0x3A`.
    pub state: u8,
    /// Record byte `+0x3B`, if written by a reached constructor.
    pub volume_select: Option<u8>,
    /// Record byte `+0x3E`.
    pub channel_count: u8,
    /// Record byte `+0x3F`, if written by a reached constructor.
    pub retry: Option<u8>,
    /// Record halfword `+0x40`, if written by a reached constructor.
    pub schedule_mode: Option<u16>,
    /// Record halfword `+0x42`, if written by a reached constructor.
    pub stream_flag: Option<u16>,
    /// Typed sample-data handle at record `+0x44`.
    pub sample: Option<SampleDataId>,
    /// Whether `sample` is known rather than merely clear in a host fixture.
    pub sample_known: bool,
    /// Record word `+0x48`, if written by the request path.
    pub stream_offset_48: Option<u32>,
    /// Original forward list link `+0x00`, without the list-sentinel address.
    pub next: Option<LogicalRecordId>,
    /// Original backward list link `+0x04`, without the list-sentinel address.
    pub previous: Option<LogicalRecordId>,
}

impl LogicalRecord {
    /// Creates the fields established by fresh mode-0 driver construction; all other
    /// stream fields remain explicitly unwritten until a reaching constructor runs.
    pub fn fresh(id: LogicalRecordId) -> Self {
        Self {
            id,
            owner: None,
            logical_slot: 0,
            capacity: 0,
            flags: 0,
            stream_slot_18: None,
            stream_slot_known: false,
            pitch: 0x1000,
            rate_divisor: None,
            volume_left: 0x80,
            volume_right: 0x80,
            balance_left: None,
            balance_right: None,
            state: 0,
            volume_select: None,
            channel_count: 1,
            retry: None,
            schedule_mode: None,
            stream_flag: None,
            sample: None,
            sample_known: false,
            stream_offset_48: None,
            next: None,
            previous: None,
        }
    }
}

/// Explicit initial state of one logical driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalDriverConfig {
    /// Record storage in native allocation order.
    pub records: Vec<LogicalRecord>,
    /// Free-list order at driver `+0x10`; index zero is the head.
    pub free: Vec<LogicalRecordId>,
    /// Allocated-list head at driver `+0x18`.
    pub allocated_head: Option<LogicalRecordId>,
    /// Full-payload request queue and its constructor capacity.
    pub queue: LogicalCommandQueue,
    /// Resource descriptors already interned by the host adapter.
    pub samples: Vec<LogicalSample>,
    /// Whether the global sound context is present at `50EA4/51CC4/51784`.
    pub context_ready: bool,
    /// Driver word `+0x4C`; only reached mode zero is implemented.
    pub driver_mode: u32,
    /// Global word `+0x90`, updated by request bit `0x20`.
    pub global_flags_90: u32,
    /// Residual temporary-command word `+0x04` from the documented reaching history.
    pub pending_value_04: Option<u32>,
    /// Residual temporary-command word `+0x08` from the documented reaching history.
    pub pending_value_08: Option<u32>,
}

impl LogicalDriverConfig {
    /// Constructs fresh mode-0 record storage and a reverse free list as `50840` does.
    pub fn fresh(record_count: usize) -> Result<Self, SoundRequestError> {
        if record_count == 0 {
            return Err(SoundRequestError::InvalidList("zero driver records"));
        }
        let command_capacity = record_count
            .checked_mul(4)
            .ok_or(SoundRequestError::Allocation)?;
        let mut records = Vec::new();
        records
            .try_reserve(record_count)
            .map_err(|_| SoundRequestError::Allocation)?;
        for index in 0..record_count {
            records.push(LogicalRecord::fresh(LogicalRecordId::new(index)));
        }
        let mut free = Vec::new();
        free.try_reserve(record_count)
            .map_err(|_| SoundRequestError::Allocation)?;
        for index in (0..record_count).rev() {
            free.push(LogicalRecordId::new(index));
        }
        for (position, id) in free.iter().copied().enumerate() {
            let previous = position
                .checked_sub(1)
                .and_then(|index| free.get(index).copied());
            let next = free.get(position + 1).copied();
            let record = records
                .get_mut(id.index())
                .ok_or(SoundRequestError::UnknownRecord(id))?;
            record.previous = previous;
            record.next = next;
        }
        Ok(Self {
            records,
            free,
            allocated_head: None,
            queue: LogicalCommandQueue::new(command_capacity)?,
            samples: Vec::new(),
            context_ready: true,
            driver_mode: 0,
            global_flags_90: 0,
            pending_value_04: None,
            pending_value_08: None,
        })
    }
}

/// A request at `52B80`, with host-only reset identity kept separately from guest fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogicalSoundRequest {
    /// Request word `+0x00`.
    pub flags: u32,
    /// Resource identity corresponding to request `+0x04` when refresh is requested.
    pub resource: SoundResourceId,
    /// Request-bank anchor at `+0x08`; a null bank has the original failure behavior.
    pub bank: Option<LogicalRecordId>,
    /// Signed selector at `+0x0C`.
    pub selector: i16,
    /// Signed logical slot at `+0x0E`; `-1` requests allocation/group processing.
    pub slot: i16,
    /// Request word `+0x10`, clamped for command 9.
    pub volume: u32,
    /// Signed request word `+0x14`, clamped for command 10.
    pub balance_left: i32,
    /// Signed request word `+0x18`, clamped for command 10.
    pub balance_right: i32,
    /// Request word `+0x1C`, used by command 8.
    pub pitch: u32,
    /// Request word `+0x28`, copied to record `+0x48` when bit `0x10` is set.
    pub stream_offset_28: u32,
    epoch: u64,
}

impl LogicalSoundRequest {
    /// Creates a request with slot `-1`; use [`SoundRequestProducer::request`] to bind its epoch.
    pub fn new(bank: Option<LogicalRecordId>, resource: SoundResourceId) -> Self {
        Self {
            flags: 0,
            resource,
            bank,
            selector: 0,
            slot: -1,
            volume: 0x80,
            balance_left: 0,
            balance_right: 0,
            pitch: 0x1000,
            stream_offset_28: 0,
            epoch: 0,
        }
    }

    /// Host-only reset epoch; this is not stored in the original request.
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }
}

/// Successful or ordinary-failure result of the original `52B80` wrapper.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LogicalRequestOutcome {
    /// `52B80` returned a nonnegative logical slot and the owner wrapper ran.
    Started {
        /// Record selected by `51030`, which may be a reused record.
        record: LogicalRecordId,
        /// Record `+0x38` used by the owner mask.
        logical_slot: u16,
        /// Signed request `+0x0E` returned by `52B80`.
        request_slot: i16,
        /// Whether `4D418` had a free command block. Its empty-free-list return is otherwise ignored.
        command_inserted: bool,
    },
    /// `52B80` returned `-1`; earlier allocation/status/queue writes are preserved.
    Unavailable {
        /// Request `+0x0E` after the attempted allocation.
        request_slot: i16,
        /// Record selected by `51030`, if any.
        record: Option<LogicalRecordId>,
        /// Whether a command (including command 13) was inserted before the `-1` result.
        command_inserted: bool,
    },
}

/// Result of `50CBC`, including every recycled record in source order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogicalRecycleOutcome {
    /// Records unlinked and returned to the free list.
    pub records: Vec<LogicalRecordId>,
    /// Full command-3 insertion results in the same order as state-nonzero records.
    pub command_inserted: Vec<bool>,
}

/// Ordered effects of the logical producer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundRequestEvent {
    /// `50D90` initialized one record from the free list.
    GroupRecordInitialized {
        /// Initialized record.
        record: LogicalRecordId,
        /// First free record, used as the bank anchor.
        bank: LogicalRecordId,
        /// Written record `+0x38`.
        logical_slot: u16,
        /// Written record `+0x3D`.
        capacity: u8,
    },
    /// `50F50` reused an inactive matching record's existing slot.
    LogicalSlotReused {
        /// Reused record.
        record: LogicalRecordId,
        /// Returned record `+0x38`.
        logical_slot: u16,
    },
    /// `50F5C..50FC4` allocated and initialized a logical record.
    LogicalRecordAllocated {
        /// Record removed from the free list.
        record: LogicalRecordId,
        /// Owning request bank.
        bank: LogicalRecordId,
        /// Written record `+0x38`.
        logical_slot: u16,
        /// Capacity copied from the bank.
        capacity: u8,
    },
    /// `50FF0` performed its wrapping byte capacity update.
    LogicalCapacityWritten {
        /// Changed record.
        record: LogicalRecordId,
        /// Previous byte value.
        previous: u8,
        /// Written byte value.
        value: u8,
    },
    /// `52BC8` stored the logical allocator result in request `+0x0E`.
    RequestSlotWritten {
        /// Previous signed slot.
        previous: i16,
        /// Stored signed slot.
        value: i16,
    },
    /// Mode-0 `511A0` completed all of its reached record writes.
    RecordProduced {
        /// Changed record.
        record: LogicalRecordId,
        /// Stable host sample-data identity.
        sample: SampleDataId,
        /// Resource and selector supplying the descriptor.
        resource: SoundResourceId,
        /// Original descriptor selector.
        selector: i16,
        /// Actual record `+0x24` after the signed-halfword multiplication.
        rate_divisor: u32,
    },
    /// Original record flag store.
    RecordFlagsWritten {
        /// Changed record.
        record: LogicalRecordId,
        /// Previous flags.
        previous: u32,
        /// Written flags.
        value: u32,
        /// Source store instruction.
        pc: u32,
    },
    /// Request `+0x28` or zero was stored at record `+0x48`.
    RecordOffset48Written {
        /// Changed record.
        record: LogicalRecordId,
        /// Written word.
        value: u32,
    },
    /// A full-payload command reached `4D418`.
    CommandInserted {
        /// Command copied to the allocated block, or offered when free storage was empty.
        command: LogicalCommand,
        /// Zero delay used by all reached request paths.
        delay: u32,
        /// False when `4D440` returned without inserting because free storage was empty.
        inserted: bool,
        /// Original call instruction.
        call_pc: u32,
    },
    /// Global `+0x90` was updated by request bit `0x20`.
    GlobalFlags90Written {
        /// Previous value.
        previous: u32,
        /// Written value.
        value: u32,
    },
    /// The owner wrapper ORed the logical result into the owner mask.
    OwnerStarted(StartTransition),
    /// `50CBC` unlinked one record and returned it to free storage.
    LogicalRecordRecycled {
        /// Changed record.
        record: LogicalRecordId,
        /// State read before unlinking.
        previous_state: u8,
    },
}

/// First unsupported read/branch or checked host-state failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundRequestError {
    /// A record handle is outside native storage.
    UnknownRecord(LogicalRecordId),
    /// A sample handle is outside producer storage.
    UnknownSample(SampleDataId),
    /// Initial links or subsequent list operations are inconsistent.
    InvalidList(&'static str),
    /// Guest diagnostic addresses cannot describe the native driver/record layout.
    InvalidGroupLayout(&'static str),
    /// A source read requires a field not written by the supplied reaching history.
    MissingRecordField {
        /// Record being read.
        record: LogicalRecordId,
        /// Original field offset.
        offset: u16,
        /// First PC requiring the field.
        pc: u32,
    },
    /// `511B8` selected a driver mode outside the reached mode-0 producer.
    RecordProducerMode {
        /// Driver word `+0x4C`.
        mode: u32,
    },
    /// `513D8` refresh needs the request's separate 16-byte selector-record mapping.
    AllRecordRefreshMapping {
        /// First source read requiring that mapping (`0x0005146C`).
        pc: u32,
    },
    /// A request from before reset was presented to the new host epoch.
    StaleRequest {
        /// Epoch carried by the request.
        request: u64,
        /// Current producer epoch.
        current: u64,
    },
    /// Host reset epoch space is exhausted.
    ResetEpochExhausted,
    /// Resource parsing or descriptor arithmetic failed.
    Init(SoundInitError),
    /// A downstream record cannot be represented by the existing checked voice API.
    Voice(VoiceError),
    /// Host vector storage could not be reserved.
    Allocation,
}

impl fmt::Display for SoundRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRecord(record) => write!(f, "unknown logical record {}", record.index()),
            Self::UnknownSample(sample) => write!(f, "unknown logical sample {}", sample.index()),
            Self::InvalidList(what) => write!(f, "invalid logical sound list: {what}"),
            Self::InvalidGroupLayout(what) => {
                write!(f, "invalid logical sound group layout: {what}")
            }
            Self::MissingRecordField { record, offset, pc } => write!(
                f,
                "logical record {} field {offset:#x} is missing at {pc:#010x}",
                record.index()
            ),
            Self::RecordProducerMode { mode } => {
                write!(f, "logical record producer mode {mode} is not ported")
            }
            Self::AllRecordRefreshMapping { pc } => {
                write!(f, "all-record refresh mapping is missing at {pc:#010x}")
            }
            Self::StaleRequest { request, current } => {
                write!(
                    f,
                    "sound request epoch {request} is stale; current epoch is {current}"
                )
            }
            Self::ResetEpochExhausted => write!(f, "sound request reset epoch exhausted"),
            Self::Init(error) => error.fmt(f),
            Self::Voice(error) => error.fmt(f),
            Self::Allocation => write!(f, "logical sound request allocation failed"),
        }
    }
}

impl std::error::Error for SoundRequestError {}

impl From<SoundInitError> for SoundRequestError {
    fn from(error: SoundInitError) -> Self {
        Self::Init(error)
    }
}

impl From<VoiceError> for SoundRequestError {
    fn from(error: VoiceError) -> Self {
        Self::Voice(error)
    }
}

/// Native logical record/request producer with explicit reset and list ownership.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundRequestProducer {
    initial: LogicalDriverConfig,
    records: Vec<LogicalRecord>,
    free: Vec<LogicalRecordId>,
    allocated_head: Option<LogicalRecordId>,
    queue: LogicalCommandQueue,
    samples: Vec<LogicalSample>,
    context_ready: bool,
    driver_mode: u32,
    global_flags_90: u32,
    pending: PendingLogicalCommand,
    epoch: u64,
    events: Vec<SoundRequestEvent>,
    trace_commands: bool,
    command_transitions: Vec<LogicalCommandTransition>,
}

impl SoundRequestProducer {
    /// Constructs fresh mode-0 record storage and a reverse free list as `50840` does.
    pub fn fresh(record_count: usize) -> Result<Self, SoundRequestError> {
        Self::new(LogicalDriverConfig::fresh(record_count)?)
    }

    pub(crate) fn fresh_for_table(
        record_count: usize,
        mode: u32,
        context_ready: bool,
        epoch: u64,
    ) -> Result<Self, SoundRequestError> {
        let mut config = LogicalDriverConfig::fresh(record_count)?;
        config.driver_mode = mode;
        config.context_ready = context_ready;
        let mut producer = Self::new(config)?;
        producer.epoch = epoch;
        Ok(producer)
    }

    /// Starts from explicit reaching record/list state; unknown fields remain optional.
    pub fn new(config: LogicalDriverConfig) -> Result<Self, SoundRequestError> {
        validate_config(&config)?;
        Ok(Self {
            records: config.records.clone(),
            free: config.free.clone(),
            allocated_head: config.allocated_head,
            queue: config.queue.clone(),
            samples: config.samples.clone(),
            context_ready: config.context_ready,
            driver_mode: config.driver_mode,
            global_flags_90: config.global_flags_90,
            pending: PendingLogicalCommand {
                opcode: 0,
                record: None,
                value_04: config.pending_value_04,
                value_08: config.pending_value_08,
            },
            initial: config,
            epoch: 0,
            events: Vec::new(),
            trace_commands: false,
            command_transitions: Vec::new(),
        })
    }

    /// Creates a slot-`-1` request bound to the current host reset epoch.
    pub fn request(
        &self,
        bank: Option<LogicalRecordId>,
        resource: SoundResourceId,
    ) -> LogicalSoundRequest {
        let mut request = LogicalSoundRequest::new(bank, resource);
        request.epoch = self.epoch;
        request
    }

    /// Current host reset epoch.
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Number of logical records; it is independent of downstream voice-record storage.
    pub fn records_len(&self) -> usize {
        self.records.len()
    }

    /// Number of interned descriptors, indexed by stable [`SampleDataId`].
    pub fn samples_len(&self) -> usize {
        self.samples.len()
    }

    /// Returns a logical record by checked handle.
    pub fn record(&self, record: LogicalRecordId) -> Result<&LogicalRecord, SoundRequestError> {
        self.records
            .get(record.index())
            .ok_or(SoundRequestError::UnknownRecord(record))
    }

    /// Returns an interned sample by checked handle.
    pub fn sample(&self, sample: SampleDataId) -> Result<&LogicalSample, SoundRequestError> {
        self.samples
            .get(sample.index())
            .ok_or(SoundRequestError::UnknownSample(sample))
    }

    /// Free records in original head-first order.
    pub fn free(&self) -> &[LogicalRecordId] {
        &self.free
    }

    /// Allocated-list head.
    pub const fn allocated_head(&self) -> Option<LogicalRecordId> {
        self.allocated_head
    }

    /// Full-payload request command queue.
    pub const fn queue(&self) -> &LogicalCommandQueue {
        &self.queue
    }

    /// Removes a command only after its downstream handler succeeds.
    pub fn pop_command(&mut self) -> Option<ActiveLogicalCommand> {
        self.queue.pop()
    }

    pub(crate) fn trace_commands(&mut self, enabled: bool) {
        self.trace_commands = enabled;
    }

    pub(crate) fn command_transitions(&self) -> &[LogicalCommandTransition] {
        &self.command_transitions
    }

    pub(crate) fn snapshot(&self) -> Result<LogicalDriverSnapshot, SoundRequestError> {
        let mut allocated = Vec::new();
        let mut current = self.allocated_head;
        for _ in 0..self.records.len() {
            let Some(id) = current else {
                break;
            };
            let Some(record) = self.records.get(id.index()) else {
                break;
            };
            allocated.push(id);
            current = record.next;
        }
        Ok(LogicalDriverSnapshot {
            records: self.records.clone(),
            free: self.free.clone(),
            allocated,
            allocated_head: self.allocated_head,
            queue: self.queue.clone(),
            samples: self.samples.clone(),
            pending_opcode: self.pending.opcode,
            pending_record: self.pending.record,
            pending_value_04: self.pending.value_04,
            pending_value_08: self.pending.value_08,
            context_ready: self.context_ready,
            driver_mode: self.driver_mode,
            global_flags_90: self.global_flags_90,
        })
    }

    pub(crate) fn insert_command(
        &mut self,
        command: LogicalCommand,
        delay: u32,
        call_pc: u32,
    ) -> Result<bool, SoundRequestError> {
        let before = if self.trace_commands {
            Some(self.snapshot()?)
        } else {
            None
        };
        let inserted = self.queue.insert(command, delay)?;
        self.events.push(SoundRequestEvent::CommandInserted {
            command,
            delay,
            inserted,
            call_pc,
        });
        if let Some(before) = before {
            let after = self.snapshot()?;
            self.command_transitions.push(LogicalCommandTransition {
                command,
                delay,
                inserted,
                call_pc,
                before,
                after,
            });
        }
        Ok(inserted)
    }

    pub(crate) fn remove_commands(
        &mut self,
        record: LogicalRecordId,
    ) -> Result<usize, SoundRequestError> {
        self.queue.remove_record(record)
    }

    pub(crate) fn write_head_value_04(
        &mut self,
        record: LogicalRecordId,
        value: u32,
    ) -> Result<(), SoundRequestError> {
        let head = self
            .queue
            .active
            .first_mut()
            .ok_or(SoundRequestError::InvalidList(
                "command value store has no current head",
            ))?;
        if head.command.record != Some(record) {
            return Err(SoundRequestError::InvalidList(
                "command value store changed record identity",
            ));
        }
        head.command.value_04 = Some(value);
        Ok(())
    }

    /// Current global `+0x90` value.
    pub const fn global_flags_90(&self) -> u32 {
        self.global_flags_90
    }

    pub(crate) const fn driver_mode(&self) -> u32 {
        self.driver_mode
    }

    pub(crate) const fn context_ready(&self) -> bool {
        self.context_ready
    }

    /// Applies the shared context writer reached by downstream record completion.
    pub(crate) fn write_global_flags_90(&mut self, value: u32) {
        let previous = self.global_flags_90;
        self.global_flags_90 = value;
        self.events
            .push(SoundRequestEvent::GlobalFlags90Written { previous, value });
    }

    /// Ordered events since construction/reset, including writes preceding an error.
    pub fn events(&self) -> &[SoundRequestEvent] {
        &self.events
    }

    /// Converts a fully initialized record for the existing stream component without
    /// substituting its logical slot for the supplied voice-record identity.
    pub fn stream_record(
        &self,
        record: LogicalRecordId,
        voice_record: VoiceRecordId,
    ) -> Result<StreamRecord, SoundRequestError> {
        let current = *self.record(record)?;
        let missing = |offset, pc| SoundRequestError::MissingRecordField { record, offset, pc };
        let sample = if current.sample_known {
            match current.sample {
                Some(id) => Some(StreamSample::from_selected(
                    id,
                    self.sample(id)?.selected.mode0()?,
                )),
                None => None,
            }
        } else {
            return Err(missing(0x44, 0x0004_E140));
        };
        Ok(StreamRecord {
            id: voice_record,
            flags: current.flags,
            pitch: current.pitch,
            rate_divisor: current.rate_divisor.ok_or(missing(0x24, 0x0004_E158))?,
            volume_left: current.volume_left,
            volume_right: current.volume_right,
            balance_left: current.balance_left.ok_or(missing(0x30, 0x0004_E3F8))?,
            balance_right: current.balance_right.ok_or(missing(0x34, 0x0004_E3F8))?,
            state: current.state,
            volume_select: current.volume_select.ok_or(missing(0x3B, 0x0004_E144))?,
            channel_count: current.channel_count,
            retry: current.retry.ok_or(missing(0x3F, 0x0004_E100))?,
            schedule_mode: current.schedule_mode.ok_or(missing(0x40, 0x0004_DD2C))?,
            stream_flag: current.stream_flag.ok_or(missing(0x42, 0x0004_DDB0))?,
            sample,
        })
    }

    /// Ports `50D90`: constructs one bank from free records, preserving partial exhaustion.
    pub fn construct_group(
        &mut self,
        count: u32,
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        let mut observer = |_: LogicalGroupStore| {};
        self.construct_group_kernel(count, None, &mut observer)
    }

    /// Ports `50D90` and observes each completed guest store in source order.
    pub fn construct_group_observed(
        &mut self,
        count: u32,
        layout: LogicalGroupLayout,
        mut observer: impl FnMut(LogicalGroupStore),
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        validate_group_layout(layout)?;
        u32::try_from(self.records.len())
            .map_err(|_| SoundRequestError::InvalidGroupLayout("record storage exceeds u32"))?;
        self.construct_group_kernel(count, Some(layout), &mut observer)
    }

    /// Ports the unsigned count cap at `52CB4..52CC0` before group construction.
    pub fn construct_group_capped(
        &mut self,
        count: u32,
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        self.construct_group(count.min(LOGICAL_SLOT_CAPACITY))
    }

    /// Ports `52CB0` with the count cap and observes the `50D90` store sequence.
    pub fn construct_group_capped_observed(
        &mut self,
        count: u32,
        layout: LogicalGroupLayout,
        observer: impl FnMut(LogicalGroupStore),
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        self.construct_group_observed(count.min(LOGICAL_SLOT_CAPACITY), layout, observer)
    }

    /// Maps a checked native record identity to its wrapping guest compatibility address.
    pub fn record_guest_address(
        &self,
        layout: LogicalGroupLayout,
        record: LogicalRecordId,
    ) -> Result<u32, SoundRequestError> {
        validate_group_layout(layout)?;
        self.record(record)?;
        let index = u32::try_from(record.index())
            .map_err(|_| SoundRequestError::InvalidGroupLayout("record index exceeds u32"))?;
        Ok(layout
            .record_array_address
            .wrapping_add(index.wrapping_mul(0x4C)))
    }

    fn construct_group_kernel(
        &mut self,
        count: u32,
        layout: Option<LogicalGroupLayout>,
        observer: &mut dyn FnMut(LogicalGroupStore),
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        if !self.context_ready {
            return Ok(None);
        }
        let bank = self.free.first().copied();
        let mut initialized = 0u32;
        while initialized < count {
            let Some(record) = self.free.first().copied() else {
                break;
            };
            let bank = bank.ok_or(SoundRequestError::InvalidList("missing group anchor"))?;
            let snapshot = *self.record(record)?;
            if snapshot.previous.is_some() || self.free.get(1).copied() != snapshot.next {
                return Err(SoundRequestError::InvalidList(
                    "free head does not describe the driver list",
                ));
            }

            if let Some(next) = snapshot.next {
                let free_sentinel =
                    layout.map_or(0, |addresses| addresses.driver_address.wrapping_add(0x10));
                self.group_write_link(
                    next,
                    GroupWrite::new(0x0004_D2C0, 4, 4, free_sentinel),
                    None,
                    layout,
                    observer,
                )?;
            }
            let next_pointer = self.group_record_pointer(layout, snapshot.next)?;
            self.free.remove(0);
            observe_group_driver(
                layout,
                observer,
                GroupWrite::new(0x0004_D2DC, 0x10, 4, next_pointer),
            );

            let allocated_sentinel =
                layout.map_or(0, |addresses| addresses.driver_address.wrapping_add(0x18));
            self.group_write_link(
                record,
                GroupWrite::new(0x0004_D284, 4, 4, allocated_sentinel),
                None,
                layout,
                observer,
            )?;
            let old_allocated = self.allocated_head;
            let old_pointer = self.group_record_pointer(layout, old_allocated)?;
            self.group_write_link(
                record,
                GroupWrite::new(0x0004_D288, 0, 4, old_pointer),
                old_allocated,
                layout,
                observer,
            )?;
            if let Some(old) = old_allocated {
                let record_pointer = self.group_record_pointer(layout, Some(record))?;
                self.group_write_link(
                    old,
                    GroupWrite::new(0x0004_D29C, 4, 4, record_pointer),
                    Some(record),
                    layout,
                    observer,
                )?;
            }
            self.allocated_head = Some(record);
            let record_pointer = self.group_record_pointer(layout, Some(record))?;
            observe_group_driver(
                layout,
                observer,
                GroupWrite::new(0x0004_D2A4, 0x18, 4, record_pointer),
            );

            let logical_slot = initialized as u16;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E10, 0x38, 2, u32::from(logical_slot)),
                layout,
                observer,
                |target| target.logical_slot = logical_slot,
            )?;
            initialized = initialized.wrapping_add(1);
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E1C, 0x3E, 1, 1),
                layout,
                observer,
                |target| target.channel_count = 1,
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E24, 0x24, 4, LOGICAL_RATE_DIVISOR),
                layout,
                observer,
                |target| target.rate_divisor = Some(LOGICAL_RATE_DIVISOR),
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E2C, 0x3B, 1, 0x80),
                layout,
                observer,
                |target| target.volume_select = Some(0x80),
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E34, 0x40, 2, 1),
                layout,
                observer,
                |target| target.schedule_mode = Some(1),
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E3C, 0x20, 4, 0x1000),
                layout,
                observer,
                |target| target.pitch = 0x1000,
            )?;
            let driver_pointer = layout.map_or(0, |addresses| addresses.driver_address);
            self.group_observe_record(
                record,
                GroupWrite::new(0x0005_0E44, 8, 4, driver_pointer),
                layout,
                observer,
            )?;
            let bank_pointer = self.group_record_pointer(layout, Some(bank))?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E48, 0x0C, 4, bank_pointer),
                layout,
                observer,
                |target| target.owner = Some(bank),
            )?;
            let capacity = count as u8;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E4C, 0x3D, 1, u32::from(capacity)),
                layout,
                observer,
                |target| target.capacity = capacity,
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E50, 0x1C, 4, 0),
                layout,
                observer,
                |target| target.flags = 0,
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E54, 0x30, 4, 0x7F),
                layout,
                observer,
                |target| target.balance_left = Some(0x7F),
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E58, 0x34, 4, 0x7F),
                layout,
                observer,
                |target| target.balance_right = Some(0x7F),
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E5C, 0x3A, 1, 0),
                layout,
                observer,
                |target| target.state = 0,
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E60, 0x28, 4, 0x80),
                layout,
                observer,
                |target| target.volume_left = 0x80,
            )?;
            self.group_write_record(
                record,
                GroupWrite::new(0x0005_0E68, 0x2C, 4, 0x80),
                layout,
                observer,
                |target| target.volume_right = 0x80,
            )?;
            self.events.push(SoundRequestEvent::GroupRecordInitialized {
                record,
                bank,
                logical_slot,
                capacity,
            });
        }
        if initialized == count {
            Ok(bank)
        } else {
            Ok(None)
        }
    }

    /// Executes logical allocation/request production and then the owner wrapper.
    /// SPU retry is deliberately outside this method and cannot reallocate the owner slot.
    pub fn start(
        &mut self,
        request: &mut LogicalSoundRequest,
        resources: Option<&SampleTable<'_>>,
        owner: &mut SoundState,
    ) -> Result<LogicalRequestOutcome, SoundRequestError> {
        self.check_request(request)?;
        if request.slot == -1 {
            let previous = request.slot;
            let value = self.allocate_slot(request.bank)?;
            request.slot = value;
            self.events
                .push(SoundRequestEvent::RequestSlotWritten { previous, value });
        }
        let Some(record) = self.write_request(request, resources)? else {
            return Ok(LogicalRequestOutcome::Unavailable {
                request_slot: request.slot,
                record: None,
                command_inserted: false,
            });
        };
        if request.slot == -1 {
            return Ok(LogicalRequestOutcome::Unavailable {
                request_slot: -1,
                record: Some(record),
                command_inserted: self.last_command_inserted(),
            });
        }
        let logical_slot = self.record(record)?.logical_slot;
        let transition = owner.start(StartOutcome::Allocated {
            voice: request.slot as u16,
        });
        self.events
            .push(SoundRequestEvent::OwnerStarted(transition));
        Ok(LogicalRequestOutcome::Started {
            record,
            logical_slot,
            request_slot: request.slot,
            command_inserted: self.last_command_inserted(),
        })
    }

    /// Runs `51784`, including `513D8` for slot `-1`, without changing the owner mask.
    pub fn status(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&SampleTable<'_>>,
    ) -> Result<u32, SoundRequestError> {
        self.check_request(request)?;
        if !self.context_ready {
            return Ok(0);
        }
        let Some(bank) = request.bank else {
            return Ok(0);
        };
        self.record(bank)?;
        if request.slot == -1 {
            self.status_all(request)
        } else {
            self.status_single(request, resources)
        }
    }

    /// Runs the single-record mode-1 branch of `51784`, or its bounded slot-`-1` refresh error.
    /// The observer receives actual constructor/buffer stores and declared record/request/pending
    /// stores; queue storage remains represented by [`SoundRequestEvent::CommandInserted`].
    pub fn status_mode1<S: Mode1RequestService>(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&Mode1DescriptorTable>,
        stream: &mut StreamContext,
        service: &mut S,
        inputs: Mode1RequestInputs,
        mut observe: impl FnMut(Store),
    ) -> Result<u32, Mode1RequestError<S::Error>> {
        self.check_request(request)?;
        if !self.context_ready {
            return Ok(0);
        }
        let Some(bank) = request.bank else {
            return Ok(0);
        };
        self.record(bank)?;
        if request.slot == -1 {
            self.status_all_observed(request, Some(inputs), &mut observe)
                .map_err(Into::into)
        } else {
            self.status_mode1_single(request, resources, stream, service, inputs, &mut observe)
        }
    }

    /// Ports `52B80` for the mode-1 driver and returns the full signed request slot or `-1`.
    /// No owner mask is changed and queue exhaustion does not convert a successful start to `-1`.
    pub fn start_mode1<S: Mode1RequestService>(
        &mut self,
        request: &mut LogicalSoundRequest,
        resources: Option<&Mode1DescriptorTable>,
        stream: &mut StreamContext,
        service: &mut S,
        inputs: Mode1RequestInputs,
        mut observe: impl FnMut(Store),
    ) -> Result<i32, Mode1RequestError<S::Error>> {
        self.check_request(request)?;
        if request.slot == -1 {
            let previous = request.slot;
            let value = self.allocate_slot(request.bank)?;
            request.slot = value;
            self.events
                .push(SoundRequestEvent::RequestSlotWritten { previous, value });
            observe_mode1_bits(
                &mut observe,
                0x0005_2BC8,
                inputs.request_guest_base.wrapping_add(0x0E),
                2,
                value as u16 as u32,
            );
        }
        let Some(_) =
            self.write_request_mode1(request, resources, stream, service, inputs, &mut observe)?
        else {
            return Ok(-1);
        };
        if request.slot == -1 {
            Ok(-1)
        } else {
            Ok(i32::from(request.slot))
        }
    }

    /// Ports `50CBC`: command 3 precedes unlink/free for each state-nonzero record.
    pub fn recycle(
        &mut self,
        bank: Option<LogicalRecordId>,
    ) -> Result<LogicalRecycleOutcome, SoundRequestError> {
        let mut outcome = LogicalRecycleOutcome::default();
        if !self.context_ready {
            return Ok(outcome);
        }
        let Some(bank) = bank else {
            return Ok(outcome);
        };
        self.record(bank)?;
        self.pending.opcode = REQUEST_COMMAND3;
        let mut current = Some(bank);
        let mut count = 0u32;
        let mut steps = 0usize;
        while let Some(id) = current {
            steps = steps
                .checked_add(1)
                .ok_or(SoundRequestError::InvalidList("recycle step overflow"))?;
            if steps > self.records.len() {
                return Err(SoundRequestError::InvalidList("cycle during recycle"));
            }
            let snapshot = *self.record(id)?;
            let previous = snapshot.previous;
            if snapshot.owner == Some(bank) {
                if snapshot.state != 0 {
                    self.pending.record = Some(id);
                    let inserted = self.insert_pending(0, 0x0005_0D30)?;
                    outcome.command_inserted.push(inserted);
                }
                // 50D40 is the delay-slot store before the unlink helper executes.
                self.record_mut(id)?.owner = None;
                self.unlink_allocated(id)?;
                self.insert_free_front(id)?;
                self.events.push(SoundRequestEvent::LogicalRecordRecycled {
                    record: id,
                    previous_state: snapshot.state,
                });
                outcome.records.push(id);
                count = count.wrapping_add(1);
                if count == u32::from(snapshot.capacity) {
                    break;
                }
            }
            current = previous;
        }
        Ok(outcome)
    }

    /// Restores initial logical storage and invalidates requests from earlier epochs.
    pub fn reset(&mut self) -> Result<(), SoundRequestError> {
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or(SoundRequestError::ResetEpochExhausted)?;
        let events = std::mem::take(&mut self.events);
        *self = Self::new(self.initial.clone())?;
        self.epoch = epoch;
        drop(events);
        Ok(())
    }

    fn check_request(&self, request: &LogicalSoundRequest) -> Result<(), SoundRequestError> {
        if request.epoch == self.epoch {
            Ok(())
        } else {
            Err(SoundRequestError::StaleRequest {
                request: request.epoch,
                current: self.epoch,
            })
        }
    }

    fn allocate_slot(&mut self, bank: Option<LogicalRecordId>) -> Result<i16, SoundRequestError> {
        if !self.context_ready {
            return Ok(0);
        }
        let Some(bank) = bank else {
            return Ok(0);
        };
        self.record(bank)?;
        let mut current = Some(bank);
        let mut slot_count = 0u32;
        let mut steps = 0usize;
        while let Some(id) = current {
            steps += 1;
            if steps > self.records.len() {
                return Err(SoundRequestError::InvalidList(
                    "cycle during logical reuse scan",
                ));
            }
            let snapshot = *self.record(id)?;
            if snapshot.owner == Some(bank) {
                if snapshot.flags & RECORD_ACTIVE == 0 {
                    self.events.push(SoundRequestEvent::LogicalSlotReused {
                        record: id,
                        logical_slot: snapshot.logical_slot,
                    });
                    return Ok(snapshot.logical_slot as i16);
                }
                slot_count = slot_count.wrapping_add(1);
                if slot_count == u32::from(snapshot.capacity) {
                    break;
                }
            }
            current = snapshot.previous;
        }
        let Some(record) = self.free.first().copied() else {
            return Ok(-1);
        };
        if slot_count >= LOGICAL_SLOT_CAPACITY {
            return Ok(-1);
        }
        let capacity = self.record(bank)?.capacity;
        self.remove_free_head(record)?;
        self.insert_allocated_front(record)?;
        {
            let target = self.record_mut(record)?;
            target.owner = Some(bank);
            target.channel_count = 1;
            target.logical_slot = slot_count as u16;
            target.rate_divisor = Some(LOGICAL_RATE_DIVISOR);
            target.pitch = 0x1000;
            target.volume_right = 0x80;
            target.volume_left = 0x80;
            target.volume_select = Some(0x80);
            target.balance_right = Some(0x7F);
            target.balance_left = Some(0x7F);
            target.flags = 0;
            target.state = 0;
            target.schedule_mode = Some(1);
            target.capacity = capacity;
        }
        self.events.push(SoundRequestEvent::LogicalRecordAllocated {
            record,
            bank,
            logical_slot: slot_count as u16,
            capacity,
        });

        let mut current = Some(bank);
        let mut count = 0u32;
        let mut steps = 0usize;
        while let Some(id) = current {
            steps += 1;
            if steps > self.records.len() {
                return Err(SoundRequestError::InvalidList(
                    "cycle during capacity update",
                ));
            }
            let snapshot = *self.record(id)?;
            if snapshot.owner == Some(bank) {
                let value = snapshot.capacity.wrapping_add(1);
                self.record_mut(id)?.capacity = value;
                self.events.push(SoundRequestEvent::LogicalCapacityWritten {
                    record: id,
                    previous: snapshot.capacity,
                    value,
                });
                count = count.wrapping_add(1);
                if count == u32::from(value) {
                    return Ok(count.wrapping_sub(1) as u16 as i16);
                }
            }
            current = snapshot.previous;
        }
        Ok(count.wrapping_sub(1) as u16 as i16)
    }

    fn write_request(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&SampleTable<'_>>,
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        if !self.context_ready {
            return Ok(None);
        }
        let Some(record) = self.select_record(request.bank, request.slot)? else {
            return Ok(None);
        };
        if request.flags != 0 && self.status(request, resources)? == 0 {
            return Ok(None);
        }
        self.write_request_tail(request, record, None, 0, &mut |_| {})?;
        Ok(Some(record))
    }

    fn write_request_mode1<S: Mode1RequestService>(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&Mode1DescriptorTable>,
        stream: &mut StreamContext,
        service: &mut S,
        inputs: Mode1RequestInputs,
        observer: &mut dyn FnMut(Store),
    ) -> Result<Option<LogicalRecordId>, Mode1RequestError<S::Error>> {
        if !self.context_ready {
            return Ok(None);
        }
        let Some(record) = self.select_record(request.bank, request.slot)? else {
            return Ok(None);
        };
        if request.flags != 0
            && self.status_mode1(request, resources, stream, service, inputs, &mut *observer)? == 0
        {
            return Ok(None);
        }
        self.write_request_tail(request, record, Some(inputs), stream.guest_base(), observer)?;
        Ok(Some(record))
    }

    fn write_request_tail(
        &mut self,
        request: &LogicalSoundRequest,
        record: LogicalRecordId,
        inputs: Option<Mode1RequestInputs>,
        context_guest_base: u32,
        observer: &mut dyn FnMut(Store),
    ) -> Result<(), SoundRequestError> {
        if request.flags & 0x20 != 0 {
            let previous = self.record(record)?.flags;
            self.write_flags_observed(record, previous | 0x80, 0x0005_1D74, inputs, observer)?;
            let previous = self.global_flags_90;
            self.global_flags_90 |= 4;
            self.events.push(SoundRequestEvent::GlobalFlags90Written {
                previous,
                value: self.global_flags_90,
            });
            if inputs.is_some() {
                observe_mode1_bits(
                    observer,
                    0x0005_1D84,
                    context_guest_base.wrapping_add(0x90),
                    4,
                    self.global_flags_90,
                );
            }
        }
        if request.flags & 0x4000_0000 != 0 {
            let previous = self.record(record)?.flags;
            self.write_flags_observed(
                record,
                previous | 0x4000_0000,
                0x0005_1DA8,
                inputs,
                observer,
            )?;
        }
        if request.flags & 0x2000_0000 != 0 {
            let previous = self.record(record)?.flags;
            self.write_flags_observed(
                record,
                previous | 0x2000_0000,
                0x0005_1DCC,
                inputs,
                observer,
            )?;
        }
        let previous = self.record(record)?.flags;
        self.write_flags_observed(
            record,
            previous | RECORD_ACTIVE,
            0x0005_1DE8,
            inputs,
            observer,
        )?;
        self.pending.opcode = if request.slot == -1 {
            REQUEST_COMMAND13
        } else {
            REQUEST_COMMAND2
        };
        self.pending.record = Some(record);
        if let Some(inputs) = inputs {
            observe_mode1_bits(
                observer,
                0x0005_1DEC,
                inputs.pending_command_base,
                2,
                u32::from(self.pending.opcode),
            );
            observe_mode1_bits(
                observer,
                0x0005_1DF0,
                inputs.pending_command_base.wrapping_add(0x0C),
                4,
                self.record_guest_address(inputs.layout, record)?,
            );
        }
        self.insert_pending(0, 0x0005_1DF4)?;
        Ok(())
    }

    fn select_record(
        &self,
        bank: Option<LogicalRecordId>,
        slot: i16,
    ) -> Result<Option<LogicalRecordId>, SoundRequestError> {
        let Some(bank) = bank else {
            return Ok(None);
        };
        self.record(bank)?;
        let mut current = self.allocated_head;
        let mut matched = 0u32;
        let mut steps = 0usize;
        while let Some(id) = current {
            steps += 1;
            if steps > self.records.len() {
                return Err(SoundRequestError::InvalidList(
                    "cycle during record selection",
                ));
            }
            let snapshot = *self.record(id)?;
            if snapshot.owner == Some(bank) {
                if slot == -1 {
                    return Ok(Some(bank));
                }
                matched = matched.wrapping_add(1);
                if slot >= 0 && snapshot.logical_slot == slot as u16 {
                    return Ok(Some(id));
                }
                if matched == u32::from(self.record(bank)?.capacity) {
                    return Ok(None);
                }
            }
            current = snapshot.next;
        }
        Ok(None)
    }

    fn status_single(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&SampleTable<'_>>,
    ) -> Result<u32, SoundRequestError> {
        let Some(record) = self.select_record(request.bank, request.slot)? else {
            return Ok(0);
        };
        let mut requested_descriptor = None;
        if request.flags & 1 == 0 {
            let current = *self.record(record)?;
            if !current.sample_known {
                return Err(SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x44,
                    pc: 0x0005_180C,
                });
            }
            if current.sample.is_none() {
                return Ok(0);
            }
        } else {
            let Some(table) = resources else {
                return Ok(0);
            };
            if self.driver_mode != 0 {
                return Err(SoundRequestError::RecordProducerMode {
                    mode: self.driver_mode,
                });
            }
            let selected = match table.sample(request.selector) {
                Ok(selected) => selected,
                Err(SoundInitError::InvalidSelector { .. }) => return Ok(0),
                Err(error) => return Err(error.into()),
            };
            requested_descriptor = Some(LogicalSampleDescriptor::Mode0(selected));
            let offset = if request.flags & 0x10 != 0 {
                request.stream_offset_28
            } else {
                0
            };
            self.record_mut(record)?.stream_offset_48 = Some(offset);
            self.events.push(SoundRequestEvent::RecordOffset48Written {
                record,
                value: offset,
            });
            // 518FC skips construction for an already active mode-0 record.
            // $s3 nevertheless retains the requested descriptor for command8.
            if self.record(record)?.flags & RECORD_ACTIVE == 0 {
                self.produce_mode0(record, request.resource, request.selector, selected)?;
            }
            if !self.record(record)?.sample_known {
                return Err(SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x44,
                    pc: 0x0005_1920,
                });
            }
            if self.record(record)?.sample.is_none() {
                return Ok(0);
            }
        }
        if self.record(record)?.flags & RECORD_ACTIVE == 0 && request.flags & 0x8000_0000 != 0 {
            let schedule = self.record(record)?.schedule_mode.ok_or(
                SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x40,
                    pc: 0x0005_1954,
                },
            )?;
            if schedule == 1 {
                if self.driver_mode != 1 {
                    // 5196C: mode0 returns zero before the pending-command writer.
                    return Ok(0);
                }
                return Err(SoundRequestError::RecordProducerMode {
                    mode: self.driver_mode,
                });
            }
        }
        self.pending.record = Some(record);
        self.insert_request_commands(request, record, StatusPath::Single, requested_descriptor)?;
        Ok(1u32.wrapping_shl(u32::from(self.record(record)?.logical_slot)))
    }

    fn status_mode1_single<S: Mode1RequestService>(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&Mode1DescriptorTable>,
        stream: &mut StreamContext,
        service: &mut S,
        inputs: Mode1RequestInputs,
        observer: &mut dyn FnMut(Store),
    ) -> Result<u32, Mode1RequestError<S::Error>> {
        let Some(record) = self.select_record(request.bank, request.slot)? else {
            return Ok(0);
        };
        let requested_descriptor;
        if request.flags & 1 == 0 {
            let current = *self.record(record)?;
            if !current.sample_known {
                return Err(SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x44,
                    pc: 0x0005_180C,
                }
                .into());
            }
            let Some(sample) = current.sample else {
                return Ok(0);
            };
            requested_descriptor = Some(self.sample(sample)?.selected);
        } else {
            let Some(table) = resources else {
                return Ok(0);
            };
            if self.driver_mode != 1 {
                return Err(SoundRequestError::RecordProducerMode {
                    mode: self.driver_mode,
                }
                .into());
            }
            let selected = match table.select(request.selector) {
                Ok(selected) => selected,
                Err(SoundStreamResourceError::InvalidSelector { .. }) => return Ok(0),
                Err(error) => return Err(error.into()),
            };
            requested_descriptor = Some(LogicalSampleDescriptor::Mode1(selected));
            let offset = if request.flags & 0x10 != 0 {
                request.stream_offset_28
            } else {
                0
            };
            self.record_mut(record)?.stream_offset_48 = Some(offset);
            self.events.push(SoundRequestEvent::RecordOffset48Written {
                record,
                value: offset,
            });
            observe_mode1_bits(
                observer,
                if request.flags & 0x10 != 0 {
                    0x0005_18D8
                } else {
                    0x0005_18DC
                },
                self.record_guest_address(inputs.layout, record)?
                    .wrapping_add(0x48),
                4,
                offset,
            );
            if self.record(record)?.flags & RECORD_ACTIVE != 0 && self.driver_mode == 1 {
                return Ok(0);
            }
            if self.record(record)?.flags & RECORD_ACTIVE == 0 {
                let sample =
                    self.intern_mode1_sample(request.resource, request.selector, selected)?;
                let record_address = self.record_guest_address(inputs.layout, record)?;
                let driver_mode = self.driver_mode;
                let input = ConstructInput {
                    record_address,
                    driver_mode,
                    sample,
                    descriptor_address: selected.guest_address(),
                    descriptor: selected.bytes(),
                    argument_2c: inputs.producer_argument_2c,
                };
                construct_511a0(
                    self.record_mut(record)?,
                    input,
                    stream,
                    service,
                    &mut *observer,
                )?;
            }
            if !self.record(record)?.sample_known {
                return Err(SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x44,
                    pc: 0x0005_1920,
                }
                .into());
            }
            if self.record(record)?.sample.is_none() {
                return Ok(0);
            }
        }
        if self.record(record)?.flags & RECORD_ACTIVE == 0 && request.flags & 0x8000_0000 != 0 {
            let schedule = self.record(record)?.schedule_mode.ok_or(
                SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x40,
                    pc: 0x0005_1954,
                },
            )?;
            if schedule == 1 {
                if self.driver_mode != 1 {
                    return Ok(0);
                }
                let current = *self.record(record)?;
                if !current.stream_slot_known {
                    return Err(SoundRequestError::MissingRecordField {
                        record,
                        offset: 0x18,
                        pc: 0x0005_1974,
                    }
                    .into());
                }
                let Some(slot) = current.stream_slot_18 else {
                    return Ok(0);
                };
                let buffer = stream.slot(slot)?.buffer;
                let mut buffer_observer = |store: crate::sound_buffer::Store| {
                    observe_mode1_bits(observer, store.pc, store.address, store.width, store.value);
                };
                service
                    .release_4cd80(buffer, &mut buffer_observer)
                    .map_err(Mode1RequestError::BufferRelease)?;
                stream.release_5198c(slot, &mut *observer)?;
                self.record_mut(record)?.stream_slot_18 = None;
                observe_mode1_bits(
                    observer,
                    0x0005_199C,
                    self.record_guest_address(inputs.layout, record)?
                        .wrapping_add(0x18),
                    4,
                    0,
                );
                return Ok(0);
            }
        }
        self.pending.record = Some(record);
        observe_mode1_bits(
            observer,
            0x0005_19A0,
            inputs.pending_command_base.wrapping_add(0x0C),
            4,
            self.record_guest_address(inputs.layout, record)?,
        );
        self.insert_request_commands_observed(
            request,
            record,
            StatusPath::Single,
            requested_descriptor,
            Some(inputs),
            observer,
        )?;
        Ok(1u32.wrapping_shl(u32::from(self.record(record)?.logical_slot)))
    }

    fn status_all(&mut self, request: &LogicalSoundRequest) -> Result<u32, SoundRequestError> {
        self.status_all_observed(request, None, &mut |_| {})
    }

    fn status_all_observed(
        &mut self,
        request: &LogicalSoundRequest,
        inputs: Option<Mode1RequestInputs>,
        observer: &mut dyn FnMut(Store),
    ) -> Result<u32, SoundRequestError> {
        let Some(bank) = request.bank else {
            return Ok(0);
        };
        let mut current = Some(bank);
        let mut counter = 0u32;
        let mut mask = 0u32;
        let mut steps = 0usize;
        while let Some(id) = current {
            steps += 1;
            if steps > self.records.len() {
                return Err(SoundRequestError::InvalidList(
                    "cycle during all-record status",
                ));
            }
            let snapshot = *self.record(id)?;
            if counter == u32::from(self.record(bank)?.capacity) {
                break;
            }
            if snapshot.owner == Some(bank) {
                if request.flags & 1 != 0 {
                    return Err(SoundRequestError::AllRecordRefreshMapping { pc: 0x0005_146C });
                }
                if !snapshot.sample_known {
                    return Err(SoundRequestError::MissingRecordField {
                        record: id,
                        offset: 0x44,
                        pc: 0x0005_151C,
                    });
                }
                if snapshot.sample.is_none() {
                    counter = counter.wrapping_add(1);
                    current = snapshot.previous;
                    continue;
                }
                if snapshot.flags & RECORD_ACTIVE != 0 {
                    mask |= 1u32.wrapping_shl(u32::from(snapshot.logical_slot));
                } else if request.flags & 0x8000_0000 != 0 {
                    let schedule =
                        snapshot
                            .schedule_mode
                            .ok_or(SoundRequestError::MissingRecordField {
                                record: id,
                                offset: 0x40,
                                pc: 0x0005_155C,
                            })?;
                    if schedule == 1 {
                        counter = counter.wrapping_add(1);
                        current = snapshot.previous;
                        continue;
                    }
                }
                if snapshot.flags & RECORD_ACTIVE != 0 {
                    mask |= 1u32.wrapping_shl(u32::from(snapshot.logical_slot));
                }
                counter = counter.wrapping_add(1);
                if request.flags & snapshot.flags & 0x8000_0000 == 0 {
                    self.pending.record = Some(id);
                    if let Some(inputs) = inputs {
                        observe_mode1_bits(
                            observer,
                            0x0005_15B0,
                            inputs.pending_command_base.wrapping_add(0x0C),
                            4,
                            self.record_guest_address(inputs.layout, id)?,
                        );
                    }
                    self.insert_request_commands_observed(
                        request,
                        id,
                        StatusPath::All,
                        None,
                        inputs,
                        observer,
                    )?;
                }
            }
            current = snapshot.previous;
        }
        Ok(mask)
    }

    fn produce_mode0(
        &mut self,
        record: LogicalRecordId,
        resource: SoundResourceId,
        selector: i16,
        selected: SelectedSample,
    ) -> Result<(), SoundRequestError> {
        let sample = self.intern_sample(resource, selector, selected)?;
        self.record_mut(record)?.sample = Some(sample);
        self.record_mut(record)?.sample_known = true;
        if self.driver_mode != 0 {
            return Err(SoundRequestError::RecordProducerMode {
                mode: self.driver_mode,
            });
        }
        let rate_divisor = selected.rate_divisor();
        {
            let target = self.record_mut(record)?;
            target.schedule_mode = Some(selected.schedule_mode());
            target.rate_divisor = Some(rate_divisor);
            target.channel_count = 1;
            target.stream_flag = Some(selected.raw.word_08 as u16 & 1);
            target.volume_select = Some(0x80);
            target.balance_right = Some(0x7F);
            target.balance_left = Some(0x7F);
            target.volume_left = 0x80;
            target.volume_right = 0x80;
            target.pitch = 0x1000;
            target.retry = Some(0);
            target.flags = 0;
        }
        self.events.push(SoundRequestEvent::RecordProduced {
            record,
            sample,
            resource,
            selector,
            rate_divisor,
        });
        Ok(())
    }

    fn intern_sample(
        &mut self,
        resource: SoundResourceId,
        selector: i16,
        selected: SelectedSample,
    ) -> Result<SampleDataId, SoundRequestError> {
        if let Some((index, _)) = self
            .samples
            .iter()
            .enumerate()
            .find(|(_, sample)| sample.resource == resource && sample.selector == selector)
        {
            return Ok(SampleDataId::new(index));
        }
        self.samples
            .try_reserve(1)
            .map_err(|_| SoundRequestError::Allocation)?;
        let id = SampleDataId::new(self.samples.len());
        self.samples.push(LogicalSample {
            resource,
            selector,
            selected: LogicalSampleDescriptor::Mode0(selected),
        });
        Ok(id)
    }

    fn intern_mode1_sample(
        &mut self,
        resource: SoundResourceId,
        selector: i16,
        selected: Mode1Descriptor,
    ) -> Result<SampleDataId, SoundRequestError> {
        let descriptor = LogicalSampleDescriptor::Mode1(selected);
        if let Some((index, _)) = self.samples.iter().enumerate().find(|(_, sample)| {
            sample.resource == resource
                && sample.selector == selector
                && sample.selected == descriptor
        }) {
            return Ok(SampleDataId::new(index));
        }
        self.samples
            .try_reserve(1)
            .map_err(|_| SoundRequestError::Allocation)?;
        let id = SampleDataId::new(self.samples.len());
        self.samples.push(LogicalSample {
            resource,
            selector,
            selected: descriptor,
        });
        Ok(id)
    }

    fn insert_request_commands(
        &mut self,
        request: &LogicalSoundRequest,
        record: LogicalRecordId,
        path: StatusPath,
        requested_descriptor: Option<LogicalSampleDescriptor>,
    ) -> Result<(), SoundRequestError> {
        self.insert_request_commands_observed(
            request,
            record,
            path,
            requested_descriptor,
            None,
            &mut |_| {},
        )
    }

    fn insert_request_commands_observed(
        &mut self,
        request: &LogicalSoundRequest,
        record: LogicalRecordId,
        path: StatusPath,
        requested_descriptor: Option<LogicalSampleDescriptor>,
        inputs: Option<Mode1RequestInputs>,
        observer: &mut dyn FnMut(Store),
    ) -> Result<(), SoundRequestError> {
        if request.flags & 8 != 0 {
            self.pending.opcode = 9;
            self.pending.value_04 = Some(request.volume.min(0x80));
            let (opcode_pc, value_pc) = match path {
                StatusPath::Single => (0x0005_19B0, 0x0005_19CC),
                StatusPath::All => (0x0005_15C8, 0x0005_15E4),
            };
            observe_mode1_pending(inputs, observer, opcode_pc, 0, 2, 9);
            observe_mode1_pending(inputs, observer, value_pc, 4, 4, request.volume.min(0x80));
            self.insert_pending(0, path.command9_pc())?;
        }
        if request.flags & 2 != 0 {
            self.pending.opcode = 10;
            self.pending.value_04 = Some(clamp_i8(request.balance_left) as u32);
            self.pending.value_08 = Some(clamp_i8(request.balance_right) as u32);
            let (opcode_pc, left_pc, right_pc) = match path {
                StatusPath::Single => (0x0005_19F4, 0x0005_1A1C, 0x0005_1A44),
                StatusPath::All => (0x0005_1610, 0x0005_1638, 0x0005_1660),
            };
            observe_mode1_pending(inputs, observer, opcode_pc, 0, 2, 10);
            observe_mode1_pending(
                inputs,
                observer,
                left_pc,
                4,
                4,
                clamp_i8(request.balance_left) as u32,
            );
            observe_mode1_pending(
                inputs,
                observer,
                right_pc,
                8,
                4,
                clamp_i8(request.balance_right) as u32,
            );
            self.insert_pending(0, path.command10_pc())?;
        }
        if request.flags & 4 != 0 {
            let selected = if let Some(selected) = requested_descriptor {
                selected
            } else {
                let sample =
                    self.record(record)?
                        .sample
                        .ok_or(SoundRequestError::MissingRecordField {
                            record,
                            offset: 0x44,
                            pc: path.pitch_read_pc(),
                        })?;
                self.sample(sample)?.selected
            };
            let pitch = i32::from(selected.pitch_halfword());
            let rate = (pitch.wrapping_mul(44_100) as u32) >> 12;
            self.pending.opcode = 8;
            self.pending.value_04 = Some(request.pitch.wrapping_mul(rate) >> 12);
            let (opcode_pc, value_pc) = match path {
                StatusPath::Single => (0x0005_1AAC, 0x0005_1AB8),
                StatusPath::All => (0x0005_16D0, 0x0005_16DC),
            };
            observe_mode1_pending(inputs, observer, opcode_pc, 0, 2, 8);
            observe_mode1_pending(
                inputs,
                observer,
                value_pc,
                4,
                4,
                request.pitch.wrapping_mul(rate) >> 12,
            );
            self.insert_pending(0, path.command8_pc())?;
        }
        let request_high = request.flags & 0x8000_0000;
        let previous = self.record(record)?.flags;
        let record_high = previous & 0x8000_0000;
        if request_high != record_high {
            let cleared = previous & 0x7FFF_FFFF;
            match path {
                StatusPath::Single => {
                    self.write_flags_observed(
                        record,
                        cleared,
                        path.sync_clear_pc(),
                        inputs,
                        observer,
                    )?;
                    if request_high != 0 {
                        self.write_flags_observed(
                            record,
                            cleared | 0x8000_0000,
                            path.sync_set_pc(),
                            inputs,
                            observer,
                        )?;
                    }
                }
                StatusPath::All => {
                    // All-record status has one store51714, not the single path's two stores.
                    self.write_flags_observed(
                        record,
                        cleared | request_high,
                        path.sync_set_pc(),
                        inputs,
                        observer,
                    )?;
                }
            }
            let schedule = self.record(record)?.schedule_mode.ok_or(
                SoundRequestError::MissingRecordField {
                    record,
                    offset: 0x40,
                    pc: path.schedule_read_pc(),
                },
            )?;
            if schedule == 0 {
                self.pending.opcode = 12;
                let opcode_pc = match path {
                    StatusPath::Single => 0x0005_1B04,
                    StatusPath::All => 0x0005_1728,
                };
                observe_mode1_pending(inputs, observer, opcode_pc, 0, 2, 12);
                self.insert_pending(0, path.command12_pc())?;
            }
        }
        Ok(())
    }

    pub(crate) fn begin_scale_commands(&mut self) {
        self.pending.opcode = 9;
    }

    pub(crate) fn write_scale_record(&mut self, record: LogicalRecordId) {
        self.pending.record = Some(record);
    }

    pub(crate) fn write_scale_volume(&mut self, value: u8) {
        self.pending.value_04 = Some(u32::from(value));
    }

    pub(crate) fn insert_scale_command(&mut self) -> Result<bool, SoundRequestError> {
        self.insert_pending(0, 0x0005_2298)
    }

    fn insert_pending(&mut self, delay: u32, call_pc: u32) -> Result<bool, SoundRequestError> {
        let record = self.pending.record.ok_or(SoundRequestError::InvalidList(
            "pending command has no record",
        ))?;
        let command = LogicalCommand {
            opcode: self.pending.opcode,
            record: Some(record),
            value_04: self.pending.value_04,
            value_08: self.pending.value_08,
        };
        self.insert_command(command, delay, call_pc)
    }

    fn last_command_inserted(&self) -> bool {
        self.events
            .iter()
            .rev()
            .find_map(|event| match event {
                SoundRequestEvent::CommandInserted { inserted, .. } => Some(*inserted),
                _ => None,
            })
            .unwrap_or(false)
    }

    fn write_flags_observed(
        &mut self,
        record: LogicalRecordId,
        value: u32,
        pc: u32,
        inputs: Option<Mode1RequestInputs>,
        observer: &mut dyn FnMut(Store),
    ) -> Result<(), SoundRequestError> {
        let previous = self.record(record)?.flags;
        self.record_mut(record)?.flags = value;
        self.events.push(SoundRequestEvent::RecordFlagsWritten {
            record,
            previous,
            value,
            pc,
        });
        if let Some(inputs) = inputs {
            observe_mode1_bits(
                observer,
                pc,
                self.record_guest_address(inputs.layout, record)?
                    .wrapping_add(0x1C),
                4,
                value,
            );
        }
        Ok(())
    }

    fn group_record_pointer(
        &self,
        layout: Option<LogicalGroupLayout>,
        record: Option<LogicalRecordId>,
    ) -> Result<u32, SoundRequestError> {
        match (layout, record) {
            (Some(layout), Some(record)) => self.record_guest_address(layout, record),
            _ => Ok(0),
        }
    }

    fn group_write_record(
        &mut self,
        record: LogicalRecordId,
        write: GroupWrite,
        layout: Option<LogicalGroupLayout>,
        observer: &mut dyn FnMut(LogicalGroupStore),
        mutation: impl FnOnce(&mut LogicalRecord),
    ) -> Result<(), SoundRequestError> {
        let address = match layout {
            Some(layout) => Some(
                self.record_guest_address(layout, record)?
                    .wrapping_add(u32::from(write.offset)),
            ),
            None => None,
        };
        mutation(self.record_mut(record)?);
        if let Some(address) = address {
            observe_group_store(observer, write, address);
        }
        Ok(())
    }

    fn group_observe_record(
        &mut self,
        record: LogicalRecordId,
        write: GroupWrite,
        layout: Option<LogicalGroupLayout>,
        observer: &mut dyn FnMut(LogicalGroupStore),
    ) -> Result<(), SoundRequestError> {
        self.record(record)?;
        if let Some(layout) = layout {
            let address = self
                .record_guest_address(layout, record)?
                .wrapping_add(u32::from(write.offset));
            observe_group_store(observer, write, address);
        }
        Ok(())
    }

    fn group_write_link(
        &mut self,
        record: LogicalRecordId,
        write: GroupWrite,
        link: Option<LogicalRecordId>,
        layout: Option<LogicalGroupLayout>,
        observer: &mut dyn FnMut(LogicalGroupStore),
    ) -> Result<(), SoundRequestError> {
        let address = match layout {
            Some(layout) => Some(
                self.record_guest_address(layout, record)?
                    .wrapping_add(u32::from(write.offset)),
            ),
            None => None,
        };
        let target = self.record_mut(record)?;
        match write.offset {
            0 => target.next = link,
            4 => target.previous = link,
            _ => {
                return Err(SoundRequestError::InvalidList(
                    "group link store is not next or previous",
                ));
            }
        }
        if let Some(address) = address {
            observe_group_store(observer, write, address);
        }
        Ok(())
    }

    /// Returns mutable record fields for a reaching downstream writer. Callers must
    /// preserve list links and must not replace the logical slot with an SPU index.
    pub fn record_mut(
        &mut self,
        record: LogicalRecordId,
    ) -> Result<&mut LogicalRecord, SoundRequestError> {
        self.records
            .get_mut(record.index())
            .ok_or(SoundRequestError::UnknownRecord(record))
    }

    fn remove_free_head(&mut self, record: LogicalRecordId) -> Result<(), SoundRequestError> {
        if self.free.first().copied() != Some(record) {
            return Err(SoundRequestError::InvalidList(
                "record is not the free head",
            ));
        }
        self.free.remove(0);
        let next = self.record(record)?.next;
        self.record_mut(record)?.next = None;
        self.record_mut(record)?.previous = None;
        if let Some(next) = next {
            self.record_mut(next)?.previous = None;
        }
        Ok(())
    }

    fn insert_free_front(&mut self, record: LogicalRecordId) -> Result<(), SoundRequestError> {
        self.free
            .try_reserve(1)
            .map_err(|_| SoundRequestError::Allocation)?;
        let old = self.free.first().copied();
        self.free.insert(0, record);
        {
            let target = self.record_mut(record)?;
            target.previous = None;
            target.next = old;
        }
        if let Some(old) = old {
            self.record_mut(old)?.previous = Some(record);
        }
        Ok(())
    }

    fn insert_allocated_front(&mut self, record: LogicalRecordId) -> Result<(), SoundRequestError> {
        let old = self.allocated_head;
        {
            let target = self.record_mut(record)?;
            target.previous = None;
            target.next = old;
        }
        if let Some(old) = old {
            self.record_mut(old)?.previous = Some(record);
        }
        self.allocated_head = Some(record);
        Ok(())
    }

    fn unlink_allocated(&mut self, record: LogicalRecordId) -> Result<(), SoundRequestError> {
        let snapshot = *self.record(record)?;
        if self.allocated_head == Some(record) {
            self.allocated_head = snapshot.next;
        }
        if let Some(previous) = snapshot.previous {
            self.record_mut(previous)?.next = snapshot.next;
        }
        if let Some(next) = snapshot.next {
            self.record_mut(next)?.previous = snapshot.previous;
        }
        let target = self.record_mut(record)?;
        target.next = None;
        target.previous = None;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct GroupWrite {
    pc: u32,
    offset: u16,
    width: u8,
    value: u32,
}

impl GroupWrite {
    const fn new(pc: u32, offset: u16, width: u8, value: u32) -> Self {
        Self {
            pc,
            offset,
            width,
            value,
        }
    }
}

fn observe_group_driver(
    layout: Option<LogicalGroupLayout>,
    observer: &mut dyn FnMut(LogicalGroupStore),
    write: GroupWrite,
) {
    if let Some(layout) = layout {
        observe_group_store(
            observer,
            write,
            layout.driver_address.wrapping_add(u32::from(write.offset)),
        );
    }
}

fn observe_group_store(
    observer: &mut dyn FnMut(LogicalGroupStore),
    write: GroupWrite,
    address: u32,
) {
    observer(LogicalGroupStore {
        pc: write.pc,
        address,
        width: write.width,
        value: write.value,
    });
}

fn observe_mode1_bits(
    observer: &mut dyn FnMut(Store),
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
) {
    observer(Store {
        pc,
        address,
        width,
        value: crate::sound_mode1::StoreValue::Bits(value),
    });
}

fn observe_mode1_pending(
    inputs: Option<Mode1RequestInputs>,
    observer: &mut dyn FnMut(Store),
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
) {
    if let Some(inputs) = inputs {
        observe_mode1_bits(
            observer,
            pc,
            inputs.pending_command_base.wrapping_add(offset),
            width,
            value,
        );
    }
}

fn validate_group_layout(layout: LogicalGroupLayout) -> Result<(), SoundRequestError> {
    if layout.driver_address == 0 || layout.record_array_address == 0 {
        return Err(SoundRequestError::InvalidGroupLayout(
            "null driver or record array",
        ));
    }
    if layout.driver_address & 3 != 0 || layout.record_array_address & 3 != 0 {
        return Err(SoundRequestError::InvalidGroupLayout(
            "unaligned driver or record array",
        ));
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum StatusPath {
    Single,
    All,
}

impl StatusPath {
    const fn command9_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_19E0,
            Self::All => 0x0005_15F4,
        }
    }

    const fn command10_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1A54,
            Self::All => 0x0005_1670,
        }
    }

    const fn command8_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1ABC,
            Self::All => 0x0005_16E0,
        }
    }

    const fn command12_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1B14,
            Self::All => 0x0005_1738,
        }
    }

    const fn pitch_read_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1A68,
            Self::All => 0x0005_168C,
        }
    }

    const fn sync_clear_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1AE8,
            Self::All => 0x0005_1714,
        }
    }

    const fn sync_set_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1AF0,
            Self::All => 0x0005_1714,
        }
    }

    const fn schedule_read_pc(self) -> u32 {
        match self {
            Self::Single => 0x0005_1AF4,
            Self::All => 0x0005_1718,
        }
    }
}

fn clamp_i8(value: i32) -> i32 {
    value.clamp(-128, 127)
}

fn validate_config(config: &LogicalDriverConfig) -> Result<(), SoundRequestError> {
    for (index, record) in config.records.iter().enumerate() {
        if record.id.index() != index {
            return Err(SoundRequestError::InvalidList(
                "record identity does not match storage",
            ));
        }
        if let Some(next) = record.next {
            let next_record = config
                .records
                .get(next.index())
                .ok_or(SoundRequestError::UnknownRecord(next))?;
            if next_record.previous != Some(record.id) {
                return Err(SoundRequestError::InvalidList(
                    "next/previous links disagree",
                ));
            }
        }
        if let Some(previous) = record.previous {
            let previous_record = config
                .records
                .get(previous.index())
                .ok_or(SoundRequestError::UnknownRecord(previous))?;
            if previous_record.next != Some(record.id) {
                return Err(SoundRequestError::InvalidList(
                    "previous/next links disagree",
                ));
            }
        }
        if record.sample_known
            && let Some(sample) = record.sample
            && sample.index() >= config.samples.len()
        {
            return Err(SoundRequestError::UnknownSample(sample));
        }
    }
    if config.queue.active.len() > config.queue.capacity {
        return Err(SoundRequestError::InvalidList(
            "active commands exceed capacity",
        ));
    }
    for (index, id) in config.free.iter().copied().enumerate() {
        let record = config
            .records
            .get(id.index())
            .ok_or(SoundRequestError::UnknownRecord(id))?;
        let previous = index
            .checked_sub(1)
            .and_then(|position| config.free.get(position).copied());
        let next = config.free.get(index + 1).copied();
        if record.previous != previous || record.next != next {
            return Err(SoundRequestError::InvalidList(
                "free vector and links disagree",
            ));
        }
        if config
            .free
            .iter()
            .take(index)
            .any(|previous| *previous == id)
        {
            return Err(SoundRequestError::InvalidList("duplicate free record"));
        }
    }
    let mut allocated = Vec::new();
    let mut current = config.allocated_head;
    while let Some(id) = current {
        if allocated.contains(&id) || allocated.len() >= config.records.len() {
            return Err(SoundRequestError::InvalidList("allocated list cycle"));
        }
        if config.free.contains(&id) {
            return Err(SoundRequestError::InvalidList(
                "record is both free and allocated",
            ));
        }
        allocated.push(id);
        current = config
            .records
            .get(id.index())
            .ok_or(SoundRequestError::UnknownRecord(id))?
            .next;
    }
    if let Some(head) = config.allocated_head
        && config
            .records
            .get(head.index())
            .ok_or(SoundRequestError::UnknownRecord(head))?
            .previous
            .is_some()
    {
        return Err(SoundRequestError::InvalidList(
            "allocated head has a predecessor",
        ));
    }
    if allocated.len() + config.free.len() != config.records.len() {
        return Err(SoundRequestError::InvalidList(
            "record is outside both ownership lists",
        ));
    }
    for command in &config.queue.active {
        match command.command.record {
            Some(record) if record.index() >= config.records.len() => {
                return Err(SoundRequestError::UnknownRecord(record));
            }
            None if command.command.opcode != 0 => {
                return Err(SoundRequestError::InvalidList(
                    "record-less command has a nonzero opcode",
                ));
            }
            _ => {}
        }
    }
    Ok(())
}
