//! Native construction of the reached sound context, bounded drivers and SPSX sample tables.
//!
//! This module contains no checkpoint import, host clock, audio callback or streaming allocator.
//! [`ContextConstruction`] describes fresh initialization only. [`DriverConstruction`] takes its
//! clock and previous callback link explicitly and ports `fn_00050840` for mode 0, including the
//! real zero-command insertion/pop. Its allocating entry also covers the common mode-1 fields;
//! the `4FC7C` return, guest allocator and stream/backend effects remain explicit inputs.
//! [`SpsxSoundResources`] reads reached original SPSX bytes,
//! including relocation-derived descriptor tables, and constructs descriptor fields without guest
//! pointers. The command-2 helper stops before its
//! first consumer that needs voice or stream state; it is not a fake command-2 implementation.

use std::fmt;
use std::ops::Range;

/// Size of one command block constructed by `fn_0004D310`.
pub const COMMAND_BLOCK_BYTES: usize = 0x1C;
/// Number of command blocks per driver record, from `fn_00050840`.
pub const COMMANDS_PER_RECORD: usize = 4;
/// Size of one driver record, from `fn_00050840`.
pub const DRIVER_RECORD_BYTES: usize = 0x4C;
/// Number of command blocks in the fresh context, from `fn_00050104`.
pub const CONTEXT_COMMAND_BLOCKS: usize = 64;
/// Size of the fresh context command-block allocation.
pub const CONTEXT_COMMAND_STORAGE_BYTES: usize = 0x700;
/// Size of a mode-0 sample descriptor.
pub const MODE0_DESCRIPTOR_BYTES: usize = 20;
/// SPSX feature bits present in the Burrow resource and covered by this parser.
pub const BURROW_SPSX_FLAGS: u32 = 0x1D;
/// Source `17F60..17F98`: only this flag selects the `52758` relocation/zone table.
pub const SPSX_RELOCATION_FLAG: u32 = 0x08;
/// Reached attic `T1L2M003` layout: Burrow bits without the relocation table.
pub const ATTIC_SPSX_FLAGS: u32 = BURROW_SPSX_FLAGS & !SPSX_RELOCATION_FLAG;

/// Errors of the bounded native constructors and resource parser.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundInitError {
    /// Input ends before a field or span required by the ported loader.
    Truncated {
        /// Structure being read.
        what: &'static str,
        /// First byte needed.
        offset: usize,
        /// Number of bytes needed at `offset`.
        needed: usize,
        /// Actual input length.
        len: usize,
    },
    /// Checked host size or offset arithmetic failed.
    SizeOverflow(&'static str),
    /// The input has a shape outside the established subset.
    Malformed(&'static str),
    /// SPSX flags select a layout not covered by the Burrow parser.
    UnsupportedSpsxFlags(u32),
    /// The driver mode requires an unported initialization path.
    UnsupportedDriverMode(u32),
    /// Original `509DC` must restore the allocator checkpoint through `10844` before returning
    /// null. That allocator lifecycle is outside this component; no table store may follow.
    AllocatorRollbackRequired {
        /// Original instruction at the unsupported rollback call.
        pc: u32,
        /// Completed driver, command and record allocation identities, zero if unavailable.
        allocations: [u32; 3],
    },
    /// The bounded driver constructor requires at least one record.
    InvalidRecordCount(u32),
    /// A signed request selector is negative or outside the table.
    InvalidSelector {
        /// Original signed request halfword.
        selector: i16,
        /// Number of descriptors in the table.
        count: u32,
    },
    /// No free command block is available for an insertion.
    CommandPoolExhausted,
    /// A zero-command operation requires the pending zero command.
    MissingZeroCommand,
    /// Host vector storage could not be reserved.
    Allocation,
}

impl fmt::Display for SoundInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Truncated {
                what,
                offset,
                needed,
                len,
            } => write!(
                f,
                "{what}: needs {needed} bytes at {offset:#x}, input length is {len:#x}"
            ),
            Self::SizeOverflow(what) => write!(f, "size overflow: {what}"),
            Self::Malformed(what) => write!(f, "malformed sound resource: {what}"),
            Self::UnsupportedSpsxFlags(flags) => {
                write!(f, "unsupported SPSX flags {flags:#x}")
            }
            Self::UnsupportedDriverMode(mode) => {
                write!(f, "unsupported sound driver mode {mode}")
            }
            Self::AllocatorRollbackRequired { pc, allocations } => write!(
                f,
                "sound allocator rollback required at {pc:#x} after {allocations:x?}"
            ),
            Self::InvalidRecordCount(count) => {
                write!(f, "invalid sound driver record count {count}")
            }
            Self::InvalidSelector { selector, count } => {
                write!(f, "sample selector {selector} is outside table of {count}")
            }
            Self::CommandPoolExhausted => write!(f, "sound command pool is exhausted"),
            Self::MissingZeroCommand => write!(f, "pending zero command is unavailable"),
            Self::Allocation => write!(f, "sound initialization allocation failed"),
        }
    }
}

impl std::error::Error for SoundInitError {}

fn add(a: usize, b: usize, what: &'static str) -> Result<usize, SoundInitError> {
    a.checked_add(b).ok_or(SoundInitError::SizeOverflow(what))
}

fn mul(a: usize, b: usize, what: &'static str) -> Result<usize, SoundInitError> {
    a.checked_mul(b).ok_or(SoundInitError::SizeOverflow(what))
}

fn usize_from_u32(value: u32, what: &'static str) -> Result<usize, SoundInitError> {
    usize::try_from(value).map_err(|_| SoundInitError::SizeOverflow(what))
}

fn slice<'a>(
    bytes: &'a [u8],
    offset: usize,
    len: usize,
    what: &'static str,
) -> Result<&'a [u8], SoundInitError> {
    let end = add(offset, len, what)?;
    bytes.get(offset..end).ok_or(SoundInitError::Truncated {
        what,
        offset,
        needed: len,
        len: bytes.len(),
    })
}

fn u16_at(bytes: &[u8], offset: usize, what: &'static str) -> Result<u16, SoundInitError> {
    let raw: [u8; 2] = slice(bytes, offset, 2, what)?
        .try_into()
        .map_err(|_| SoundInitError::Malformed("u16 read"))?;
    Ok(u16::from_le_bytes(raw))
}

fn u32_at(bytes: &[u8], offset: usize, what: &'static str) -> Result<u32, SoundInitError> {
    let raw: [u8; 4] = slice(bytes, offset, 4, what)?
        .try_into()
        .map_err(|_| SoundInitError::Malformed("u32 read"))?;
    Ok(u32::from_le_bytes(raw))
}

/// Explicit initial triple for the bounded sound allocator at guest `0x0007DD14`.
///
/// The values are component inputs, not a recovered natural initialization history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SoundAllocatorState {
    /// Unsigned lower rollback bound at descriptor `+0`.
    pub min: u32,
    /// Unsigned upper rollback bound at descriptor `+4`.
    pub max: u32,
    /// Current allocation cursor at descriptor `+8`.
    pub cursor: u32,
}

/// Move-only owner of the bounded sound allocator cursor and rollback bounds.
///
/// Retired driver records transfer their backing here until their next allocation consumes it.
/// This is not generic RAM, a free list or a deallocation API.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SoundInitAllocator {
    state: SoundAllocatorState,
    clear: Option<FreshClear>,
    retired: std::collections::BTreeMap<u32, Option<u8>>,
    incoming: std::collections::BTreeMap<u32, Option<u8>>,
}

#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct FreshClear {
    high_water: u64,
    last: Option<(u32, u64)>,
}

/// Typed cursor value returned by the `1081C` checkpoint wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SoundAllocatorCheckpoint(u32);

impl SoundAllocatorCheckpoint {
    /// Returns the checkpoint's guest cursor value without adding a host epoch gate.
    pub const fn cursor(self) -> u32 {
        self.0
    }
}

/// Result of the bounded `10844 -> 107B8` rollback path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum SoundRollbackOutcome {
    /// The inclusive unsigned bounds accepted the checkpoint and cursor was restored.
    Restored {
        /// Restored checkpoint.
        checkpoint: SoundAllocatorCheckpoint,
        /// Cursor before the completed `107E0` store.
        old_cursor: u32,
        /// Cursor after the completed `107E0` store.
        new_cursor: u32,
    },
    /// The checkpoint was outside the unsigned bounds; no cursor store occurred.
    IgnoredOutOfBounds {
        /// Rejected checkpoint.
        checkpoint: SoundAllocatorCheckpoint,
        /// Cursor before the ignored rollback.
        old_cursor: u32,
        /// Unchanged cursor after the ignored rollback.
        new_cursor: u32,
    },
}

/// Observed semantic events and completed cursor stores of the bounded allocator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum SoundAllocatorEvent {
    /// Semantic checkpoint read through `1081C`.
    Checkpoint {
        /// Source wrapper PC `1081C`.
        source_pc: u32,
        /// Caller PC supplied by the observed caller.
        caller_pc: u32,
        /// State before the checkpoint.
        before: SoundAllocatorState,
        /// Unchanged state after the checkpoint.
        after: SoundAllocatorState,
        /// Returned typed checkpoint.
        checkpoint: SoundAllocatorCheckpoint,
    },
    /// Completed allocation cursor store at `107A8`.
    Allocation {
        /// Completed store PC `107A8`.
        source_pc: u32,
        /// Allocation caller PC supplied by the observed caller.
        caller_pc: u32,
        /// Unaligned requested byte count passed to `107EC`.
        requested_bytes: u32,
        /// Wrapping four-byte-aligned byte count passed to `10798`.
        aligned_bytes: u32,
        /// State before allocation.
        before: SoundAllocatorState,
        /// State after the completed cursor store.
        after: SoundAllocatorState,
        /// Old cursor returned by `10798`.
        returned_cursor: u32,
    },
    /// Completed rollback cursor store at `107E0`.
    RollbackStore {
        /// Completed store PC `107E0`.
        source_pc: u32,
        /// Rollback caller PC supplied by the observed caller.
        caller_pc: u32,
        /// State before rollback.
        before: SoundAllocatorState,
        /// State after the completed cursor store.
        after: SoundAllocatorState,
        /// Restored checkpoint.
        checkpoint: SoundAllocatorCheckpoint,
    },
    /// Semantic rollback outcome at wrapper `10844`.
    RollbackOutcome {
        /// Source wrapper PC `10844`.
        source_pc: u32,
        /// Rollback caller PC supplied by the observed caller.
        caller_pc: u32,
        /// State before rollback.
        before: SoundAllocatorState,
        /// State after the accepted store or ignored no-op.
        after: SoundAllocatorState,
        /// Actual restored or ignored outcome.
        outcome: SoundRollbackOutcome,
    },
}

impl SoundInitAllocator {
    /// Creates an owner from explicit inputs without validating cursor against bounds.
    pub const fn new(state: SoundAllocatorState) -> Self {
        Self {
            state,
            clear: None,
            retired: std::collections::BTreeMap::new(),
            incoming: std::collections::BTreeMap::new(),
        }
    }

    /// Creates the fresh native epoch after the source startup RAM clear.
    /// `BFC0D850..D874` clears `[0x10000, 0x1FFE00)`; it is not a driver-constructor store.
    /// Only virgin allocations at/above the accepted entry cursor inherit that fact.
    /// Rollback never lowers the high-water mark; reuse inherits only actual retained bytes.
    pub const fn new_cleared_native_epoch(state: SoundAllocatorState) -> Self {
        Self {
            state,
            clear: Some(FreshClear {
                high_water: state.cursor as u64,
                last: None,
            }),
            retired: std::collections::BTreeMap::new(),
            incoming: std::collections::BTreeMap::new(),
        }
    }

    /// Moves bytes from a successfully retired allocation, preserving unknown validity.
    pub(crate) fn retain_retired_payload(
        &mut self,
        base: u32,
        bytes: impl IntoIterator<Item = Option<u8>>,
    ) {
        for (offset, byte) in bytes.into_iter().enumerate() {
            self.retired.insert(base.wrapping_add(offset as u32), byte);
        }
    }

    /// Transfers an incoming byte to the newly allocated payload's sole owner.
    pub(crate) fn take_allocation_byte(&mut self, address: u32) -> Option<u8> {
        if let Some(byte) = self.incoming.remove(&address) {
            return byte;
        }
        if self.allocation_was_cleared(address, 1) {
            if let Some(clear) = &mut self.clear
                && let Some((start, _)) = &mut clear.last
            {
                *start = address.wrapping_add(1);
            }
            return Some(0);
        }
        None
    }

    /// Whether this span belongs to the immediately preceding allocation of virgin cleared RAM.
    /// This describes its incoming bytes; subsequent mutations belong to its actual payload owner.
    pub fn allocation_was_cleared(&self, address: u32, bytes: u32) -> bool {
        self.clear
            .as_ref()
            .and_then(|clear| clear.last)
            .is_some_and(|(start, end)| {
                address >= start && u64::from(address) + u64::from(bytes) <= end
            })
    }

    /// Returns the current explicit component state.
    pub const fn state(&self) -> SoundAllocatorState {
        self.state
    }

    /// Returns the current cursor as a typed checkpoint with a silent observer.
    pub fn checkpoint(&self) -> SoundAllocatorCheckpoint {
        self.checkpoint_observed(0, &mut |_| {})
    }

    /// Returns a checkpoint and emits the semantic `1081C` event after the read.
    pub fn checkpoint_observed<F>(
        &self,
        caller_pc: u32,
        observer: &mut F,
    ) -> SoundAllocatorCheckpoint
    where
        F: FnMut(SoundAllocatorEvent),
    {
        let checkpoint = SoundAllocatorCheckpoint(self.state.cursor);
        observer(SoundAllocatorEvent::Checkpoint {
            source_pc: 0x0001_081C,
            caller_pc,
            before: self.state,
            after: self.state,
            checkpoint,
        });
        checkpoint
    }

    /// Allocates with original wrapping alignment and cursor update, without bounds checks.
    pub fn allocate_aligned(&mut self, bytes: u32) -> u32 {
        self.allocate_aligned_observed(bytes, 0, &mut |_| {})
    }

    /// Allocates and emits an event only after the actual `107A8` cursor mutation.
    pub fn allocate_aligned_observed<F>(
        &mut self,
        bytes: u32,
        caller_pc: u32,
        observer: &mut F,
    ) -> u32
    where
        F: FnMut(SoundAllocatorEvent),
    {
        let before = self.state;
        let returned_cursor = before.cursor;
        let aligned_bytes = bytes.wrapping_add(3) & !3;
        self.state.cursor = returned_cursor.wrapping_add(aligned_bytes);
        self.incoming.clear();
        let end = u64::from(returned_cursor) + u64::from(aligned_bytes);
        if end <= u64::from(u32::MAX) {
            let mut selected = self.retired.split_off(&returned_cursor);
            let after = selected.split_off(&(end as u32));
            self.retired.extend(after);
            self.incoming = selected;
        } else {
            // No wrapping allocation can preserve an untracked alias into retired backing.
            self.retired.clear();
        }
        if let Some(clear) = &mut self.clear {
            let end = u64::from(returned_cursor) + u64::from(aligned_bytes);
            clear.last = (returned_cursor >= 0x10000
                && u64::from(returned_cursor) >= clear.high_water
                && end <= 0x1FFE00)
                .then_some((returned_cursor, end));
            clear.high_water = clear.high_water.max(end);
        }
        observer(SoundAllocatorEvent::Allocation {
            source_pc: 0x0001_07A8,
            caller_pc,
            requested_bytes: bytes,
            aligned_bytes,
            before,
            after: self.state,
            returned_cursor,
        });
        returned_cursor
    }

    /// Restores a checkpoint only within unsigned inclusive bounds, with a silent observer.
    pub fn rollback(&mut self, checkpoint: SoundAllocatorCheckpoint) -> SoundRollbackOutcome {
        self.rollback_observed(checkpoint, 0, &mut |_| {})
    }

    /// Executes the same inclusive-bound rollback for a pointer computed by the original caller.
    /// Unlike a diagnostic checkpoint, 53618 passes the end of its retained descriptor prefix.
    pub(crate) fn rollback_address_observed<F>(
        &mut self,
        address: u32,
        caller_pc: u32,
        observer: &mut F,
    ) -> SoundRollbackOutcome
    where
        F: FnMut(SoundAllocatorEvent),
    {
        self.rollback_observed(SoundAllocatorCheckpoint(address), caller_pc, observer)
    }

    /// Rolls back and emits completed-store and semantic-outcome events in source order.
    pub fn rollback_observed<F>(
        &mut self,
        checkpoint: SoundAllocatorCheckpoint,
        caller_pc: u32,
        observer: &mut F,
    ) -> SoundRollbackOutcome
    where
        F: FnMut(SoundAllocatorEvent),
    {
        let before = self.state;
        let accepted = checkpoint.0 >= before.min && checkpoint.0 <= before.max;
        if accepted {
            self.state.cursor = checkpoint.0;
            self.incoming.clear();
            if let Some(clear) = &mut self.clear {
                clear.last = None;
            }
            observer(SoundAllocatorEvent::RollbackStore {
                source_pc: 0x0001_07E0,
                caller_pc,
                before,
                after: self.state,
                checkpoint,
            });
        }
        let old_cursor = before.cursor;
        let new_cursor = self.state.cursor;
        let outcome = if accepted {
            SoundRollbackOutcome::Restored {
                checkpoint,
                old_cursor,
                new_cursor,
            }
        } else {
            SoundRollbackOutcome::IgnoredOutOfBounds {
                checkpoint,
                old_cursor,
                new_cursor,
            }
        };
        observer(SoundAllocatorEvent::RollbackOutcome {
            source_pc: 0x0001_0844,
            caller_pc,
            before,
            after: self.state,
            outcome,
        });
        outcome
    }
}

/// Explicit clock words used at a construction boundary.
///
/// This is not a substitute for a checkpoint's accumulated clock and callback history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockInit {
    /// Current clock word, copied to a new driver's callback deadline.
    pub clock: u32,
    /// Increment copied to the driver's minimum delay.
    pub increment: u32,
}

/// Scalar fields and external allocation requirements of one fresh stream slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamConstruction {
    /// Zero-based slot index written at slot `+0x04`.
    pub index: u32,
    /// Slot word `+0x4C`.
    pub word_4c: u32,
    /// Slot word `+0x50`.
    pub word_50: u32,
    /// Size passed to `fn_0001086C` for the handle stored at `+0x54`.
    pub first_allocation_bytes: u32,
    /// Alignment passed to `fn_0001086C`.
    pub first_allocation_alignment: u32,
    /// Size passed to `fn_0004C6BC` for the handle stored at `+0x58`.
    pub second_allocation_bytes: u32,
}

/// Proven fresh-context fields; stream handles and auxiliary `fn_0004D5C0` state remain external.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextConstruction {
    /// Context word `+0x94`, the stream count.
    pub stream_count: u32,
    /// Context word `+0x9C`, copied from init argument `+0x04`.
    pub word_9c: u32,
    /// Context word `+0xA0`, copied from init argument `+0x08`.
    pub word_a0: u32,
    /// Fresh words written at `0x00050220..0x00050224`.
    pub fresh_clock: ClockInit,
    /// Fixed number of `0x1C`-byte context command blocks.
    pub command_block_count: usize,
    /// Scalar stream slots; their two allocation results are deliberately not invented.
    pub streams: Vec<StreamConstruction>,
}

impl ContextConstruction {
    /// Constructs the covered part of `fn_00050104` and its `fn_0004FFD4` stream loop.
    ///
    /// The three words correspond to original init argument offsets `+0x04`, `+0x08` and `+0x0C`.
    /// The returned clock is always fresh zero/60 and must not be used as a checkpoint resume.
    pub fn new(word_04: u32, word_08: u32, stream_count: u32) -> Result<Self, SoundInitError> {
        let count = usize_from_u32(stream_count, "stream count")?;
        let mut streams = Vec::new();
        streams
            .try_reserve(count)
            .map_err(|_| SoundInitError::Allocation)?;
        for index in 0..count {
            let index =
                u32::try_from(index).map_err(|_| SoundInitError::SizeOverflow("stream index"))?;
            streams.push(StreamConstruction {
                index,
                word_4c: 0x8000,
                word_50: 0x4000,
                first_allocation_bytes: 0x8000,
                first_allocation_alignment: 0x40,
                second_allocation_bytes: 0x8000,
            });
        }
        Ok(Self {
            stream_count,
            word_9c: word_04,
            word_a0: word_08,
            fresh_clock: ClockInit {
                clock: 0,
                increment: 60,
            },
            command_block_count: CONTEXT_COMMAND_BLOCKS,
            streams,
        })
    }
}

/// Native index of a command-pool block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CommandBlockId(usize);

impl CommandBlockId {
    /// Returns the native block index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// One active zero command and its signed-compared relative delay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveZeroCommand {
    /// Native pool block owning the command.
    pub block: CommandBlockId,
    /// Original wrapping 32-bit relative delay.
    pub relative_delay: u32,
}

/// Active/free command-block ownership for the proven zero-command subset.
///
/// The pending zero command is a 16-byte payload outside the pool, as in the original driver. It
/// has no record handle. Free and active vectors together own exactly `capacity` blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandPool {
    capacity: usize,
    free: Vec<CommandBlockId>,
    active: Vec<ActiveZeroCommand>,
    high_water: usize,
    pending_zero: bool,
}

impl CommandPool {
    /// Constructs free blocks; head insertion makes the last native index the first allocation.
    pub fn new(capacity: usize) -> Result<Self, SoundInitError> {
        let mut free = Vec::new();
        free.try_reserve(capacity)
            .map_err(|_| SoundInitError::Allocation)?;
        for index in 0..capacity {
            free.push(CommandBlockId(index));
        }
        Ok(Self {
            capacity,
            free,
            active: Vec::new(),
            high_water: 0,
            pending_zero: false,
        })
    }

    /// Total number of blocks owned by free and active lists.
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of currently free blocks.
    pub fn free_len(&self) -> usize {
        self.free.len()
    }

    /// Number of currently active commands.
    pub fn active_len(&self) -> usize {
        self.active.len()
    }

    /// Maximum simultaneously active count reached so far.
    pub const fn high_water(&self) -> usize {
        self.high_water
    }

    /// Whether the driver pending payload is the zero command.
    pub const fn pending_zero(&self) -> bool {
        self.pending_zero
    }

    /// Free blocks in native vector order; the last item is the next allocation.
    pub fn free_blocks(&self) -> &[CommandBlockId] {
        &self.free
    }

    /// Active commands in original delay-list order.
    pub fn active(&self) -> &[ActiveZeroCommand] {
        &self.active
    }

    /// Inserts a zero command using signed relative-delay ordering and equal-delay FIFO order.
    pub fn insert_zero(&mut self, delay: u32) -> Result<CommandBlockId, SoundInitError> {
        self.active
            .try_reserve(1)
            .map_err(|_| SoundInitError::Allocation)?;
        let block = self
            .free
            .pop()
            .ok_or(SoundInitError::CommandPoolExhausted)?;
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
            ActiveZeroCommand {
                block,
                relative_delay: remaining,
            },
        );
        self.high_water = self.high_water.max(self.active.len());
        Ok(block)
    }

    /// Pops the active head into the pending zero payload and returns its relative delay.
    ///
    /// Empty pop returns `None` without changing the pending payload, matching `fn_0004D394`.
    pub fn pop_zero(&mut self) -> Option<u32> {
        if self.active.is_empty() {
            return None;
        }
        let command = self.active.remove(0);
        self.free.push(command.block);
        self.pending_zero = true;
        Some(command.relative_delay)
    }

    /// Reinserts the pending zero command with `driver+0x58`, as opcode 0 does at `0x0004DE60`.
    pub fn requeue_zero(&mut self, delay: u32) -> Result<CommandBlockId, SoundInitError> {
        if !self.pending_zero {
            return Err(SoundInitError::MissingZeroCommand);
        }
        self.insert_zero(delay)
    }
}

/// Native record index used only by this constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DriverRecordId(usize);

impl DriverRecordId {
    /// Returns the native record index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Typed record/free-list link written by the original list helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DriverRecordLink {
    /// Original null link.
    Null,
    /// Free-list sentinel at driver `+0x10`.
    FreeListSentinel,
    /// Link to one native record.
    Record(DriverRecordId),
}

/// Fields initialized for every mode-0 driver record at `0x00050918..0x0005095C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordInit {
    /// Record byte `+0x3A`.
    pub state: u8,
    /// Record byte `+0x3E`.
    pub channel_count: u8,
    /// Record word `+0x10`.
    pub word_10: u32,
    /// Record word `+0x14`.
    pub word_14: u32,
    /// Record word `+0x18`.
    pub word_18: u32,
    /// Record word `+0x1C`.
    pub flags: u32,
    /// Record word `+0x20`.
    pub pitch: u32,
    /// Record word `+0x28`.
    pub volume_left: u32,
    /// Record word `+0x2C`.
    pub volume_right: u32,
    /// Forward list link at record `+0`, when written by the owned constructor.
    pub next: Option<DriverRecordLink>,
    /// Backward list link at record `+4`, when written by the owned constructor.
    pub previous: Option<DriverRecordLink>,
}

impl RecordInit {
    fn new() -> Self {
        Self {
            state: 0,
            channel_count: 1,
            word_10: 0,
            word_14: 0,
            word_18: 0,
            flags: 0,
            pitch: 0x1000,
            volume_left: 0x80,
            volume_right: 0x80,
            next: None,
            previous: None,
        }
    }
}

/// Native identifier of a callback-list node, distinct from command-pool storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CallbackNodeId(usize);

impl CallbackNodeId {
    /// Creates an identifier to be checked by the receiving callback list.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native callback-node index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Executable callback selected by bounded driver construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverCallback {
    /// The real command dispatcher `fn_0004F22C`, not a no-op placeholder.
    CommandDispatch,
    /// Mode-1 callback `0x4FDE8`: `509D8` delay-slot LUI overwrites any nonzero `4FC7C` return.
    Mode1(u32),
}

/// Callback node fields constructed for a driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackNodeInit {
    /// Callback stored at node `+0x0C`.
    pub callback: DriverCallback,
    /// Deadline stored at node `+0x54`.
    pub deadline: u32,
    /// Previous callback-list head supplied by the caller.
    pub next: Option<CallbackNodeId>,
}

/// Inputs of the bounded `fn_00050840` constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverInitArgs {
    /// Original init argument `+0x00`; mode 1 is available only through [`DriverConstruction::allocate`].
    pub mode: u32,
    /// Original init argument `+0x04`.
    pub record_count: u32,
    /// Whether global context `gp+0xFFC` is nonnull at `5086C..50878`.
    pub context_ready: bool,
    /// Explicit context clock words at this creation point.
    pub clock: ClockInit,
    /// Previous callback-list head inserted behind the new driver node.
    pub previous_callback: Option<CallbackNodeId>,
    /// Explicit return of mode-1 `4FC7C`; zero makes the original constructor return null.
    /// Its other stream/backend effects are outside this component.
    pub mode1_callback: u32,
}

/// One guest allocation requested by `50840`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverAllocationRequest {
    /// Allocation call site in the original constructor.
    pub call_pc: u32,
    /// Wrapping 32-bit byte count computed by the original instructions.
    pub bytes: u32,
}

/// Guest identities and native fields returned by the bounded allocating constructor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverAllocation {
    /// Result of the `0x64`-byte allocation at `5087C`.
    pub driver_address: u32,
    /// Result of the command-block allocation at `508A4`.
    pub command_address: u32,
    /// Result of the record allocation at `508D8`.
    pub record_address: u32,
    /// Native constructor state; subsequent live records have exactly one producer owner.
    pub construction: DriverConstruction,
}

/// Native result of bounded driver construction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverConstruction {
    private_address: u32,
    mode: u32,
    minimum_delay: u32,
    record_count: u32,
    volume_scale: u32,
    callback: CallbackNodeInit,
    pool: CommandPool,
    records: Vec<RecordInit>,
    record_order: Vec<DriverRecordId>,
}

impl DriverConstruction {
    /// Constructs mode-0 storage, records, callback and initial pending zero command without
    /// assigning guest allocation identities.
    ///
    /// Mode 1 remains rejected here because its allocator and `4FC7C` result are explicit inputs
    /// of [`DriverConstruction::allocate`]. Fields modified by later commands are not fresh values.
    pub fn new(args: DriverInitArgs) -> Result<Self, SoundInitError> {
        if !args.context_ready {
            return Err(SoundInitError::Malformed("driver context is absent"));
        }
        Self::construct(args, false)
    }

    /// Executes the allocation/null-return boundary of `50840` for modes zero and one.
    ///
    /// The callback supplies each guest allocation result; zero is the original failure value.
    /// Absent context and first-allocation failure return `Ok(None)`, permitting the null table
    /// store. Later allocation failures and zero mode-1 returns stop with
    /// [`SoundInitError::AllocatorRollbackRequired`], retaining allocation identities before the
    /// unported `10844` rollback; the caller must not continue to the table store. The initial
    /// `1081C` checkpoint read and allocator lifetime remain external. Mode-1 `4FC7C` is represented
    /// only by its explicit return in `args`; stream/backend effects are not marked complete.
    pub fn allocate<F>(
        args: DriverInitArgs,
        allocator: &mut F,
    ) -> Result<Option<DriverAllocation>, SoundInitError>
    where
        F: FnMut(DriverAllocationRequest) -> u32,
    {
        if !args.context_ready {
            return Ok(None);
        }
        if args.mode > 1 {
            return Err(SoundInitError::UnsupportedDriverMode(args.mode));
        }
        if args.record_count == 0 {
            return Err(SoundInitError::InvalidRecordCount(args.record_count));
        }
        let driver_address = allocator(DriverAllocationRequest {
            call_pc: 0x0005_087C,
            bytes: 0x64,
        });
        if driver_address == 0 {
            return Ok(None);
        }
        let command_address = allocator(DriverAllocationRequest {
            call_pc: 0x0005_08A4,
            bytes: args.record_count.wrapping_mul(
                u32::try_from(COMMANDS_PER_RECORD * COMMAND_BLOCK_BYTES)
                    .map_err(|_| SoundInitError::SizeOverflow("command allocation constant"))?,
            ),
        });
        if command_address == 0 {
            return Err(SoundInitError::AllocatorRollbackRequired {
                pc: 0x0005_09DC,
                allocations: [driver_address, 0, 0],
            });
        }
        let record_address = allocator(DriverAllocationRequest {
            call_pc: 0x0005_08D8,
            bytes: args.record_count.wrapping_mul(
                u32::try_from(DRIVER_RECORD_BYTES)
                    .map_err(|_| SoundInitError::SizeOverflow("record allocation constant"))?,
            ),
        });
        if record_address == 0 || (args.mode == 1 && args.mode1_callback == 0) {
            return Err(SoundInitError::AllocatorRollbackRequired {
                pc: 0x0005_09DC,
                allocations: [driver_address, command_address, record_address],
            });
        }
        let construction = Self::construct(args, true)?;
        Ok(Some(DriverAllocation {
            driver_address,
            command_address,
            record_address,
            construction,
        }))
    }

    fn construct(args: DriverInitArgs, allocating: bool) -> Result<Self, SoundInitError> {
        if args.mode != 0 && !(allocating && args.mode == 1) {
            return Err(SoundInitError::UnsupportedDriverMode(args.mode));
        }
        if args.record_count == 0 {
            return Err(SoundInitError::InvalidRecordCount(args.record_count));
        }
        let record_count = usize_from_u32(args.record_count, "driver record count")?;
        let command_count = mul(record_count, COMMANDS_PER_RECORD, "driver command count")?;
        mul(command_count, COMMAND_BLOCK_BYTES, "driver command storage")?;
        mul(record_count, DRIVER_RECORD_BYTES, "driver record storage")?;
        let mut pool = CommandPool::new(command_count)?;
        pool.insert_zero(args.clock.increment)?;
        pool.pop_zero().ok_or(SoundInitError::MissingZeroCommand)?;

        let mut records = Vec::new();
        records
            .try_reserve(record_count)
            .map_err(|_| SoundInitError::Allocation)?;
        let mut record_order = Vec::new();
        record_order
            .try_reserve(record_count)
            .map_err(|_| SoundInitError::Allocation)?;
        for index in 0..record_count {
            records.push(RecordInit::new());
            record_order.insert(0, DriverRecordId(index));
        }
        let callback = if args.mode == 0 {
            DriverCallback::CommandDispatch
        } else {
            DriverCallback::Mode1(0x0004_FDE8)
        };
        Ok(Self {
            private_address: 0,
            mode: args.mode,
            minimum_delay: args.clock.increment,
            record_count: args.record_count,
            volume_scale: 0x80,
            callback: CallbackNodeInit {
                callback,
                deadline: args.clock.clock,
                next: args.previous_callback,
            },
            pool,
            records,
            record_order,
        })
    }

    /// Actual driver word `+4`, including the nested mode-1 private allocation when executed.
    pub const fn private_address(&self) -> u32 {
        self.private_address
    }

    /// Driver word `+0x4C` at construction.
    pub const fn mode(&self) -> u32 {
        self.mode
    }

    /// Driver word `+0x58` at construction.
    pub const fn minimum_delay(&self) -> u32 {
        self.minimum_delay
    }

    /// Driver word `+0x50` at construction.
    pub const fn record_count(&self) -> u32 {
        self.record_count
    }

    /// Driver word `+0x5C` written at `50990`.
    pub const fn volume_scale(&self) -> u32 {
        self.volume_scale
    }

    /// Constructed callback node.
    pub const fn callback(&self) -> &CallbackNodeInit {
        &self.callback
    }

    /// Command pool after the initial zero insert and pop.
    pub const fn pool(&self) -> &CommandPool {
        &self.pool
    }

    /// Mutable command pool for the supported zero-command paths.
    pub fn pool_mut(&mut self) -> &mut CommandPool {
        &mut self.pool
    }

    /// Initialized records in native allocation order.
    pub fn records(&self) -> &[RecordInit] {
        &self.records
    }

    /// Record list order after repeated head insertion.
    pub fn record_order(&self) -> &[DriverRecordId] {
        &self.record_order
    }
}

/// Explicit inputs of the allocator-owned constructor, including the real context identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedDriverInputs {
    /// Existing constructor scalar/external inputs.
    pub args: DriverInitArgs,
    /// Actual context pointer stored at driver `+8`; zero must match `context_ready == false`.
    pub context_address: u32,
}

/// Last completed source stage of a partial or completed owned driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverPrefixStage {
    /// Only the `1081C` checkpoint has completed.
    CheckpointOnly,
    /// A nonnull driver allocation has returned.
    DriverAllocated,
    /// A nonnull command-storage allocation has returned, before `4D310` accesses.
    CommandAllocated,
    /// The semantic `4D310` command-pool stage has completed.
    CommandPoolInitialized,
    /// All per-record stores and free-list links have completed.
    RecordLoopCompleted,
    /// Record and driver fields preceding the callback branch have been written.
    RecordsInitialized,
    /// Callback word has been stored at `509F0`.
    CallbackStored,
    /// Semantic `4D5AC` callback-link boundary has completed.
    CallbackLinked,
    /// The initial zero command has been offered at `50A18`.
    QueueOffered,
    /// The bounded constructor/model has completed at `50A2C`.
    Complete,
}

/// Optional record fields and typed links written by `50918..5095C` and `4D280`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriverRecordPrefix {
    /// Record word `+0x10`, if written.
    pub word_10: Option<u32>,
    /// Record word `+0x14`, if written.
    pub word_14: Option<u32>,
    /// Record word `+0x18`, if written.
    pub word_18: Option<u32>,
    /// Record word `+0x1C`, if written.
    pub flags: Option<u32>,
    /// Record word `+0x20`, if written.
    pub pitch: Option<u32>,
    /// Record word `+0x28`, if written.
    pub volume_left: Option<u32>,
    /// Record word `+0x2C`, if written.
    pub volume_right: Option<u32>,
    /// Record byte `+0x3A`, if written.
    pub state: Option<u8>,
    /// Record byte `+0x3E`, if written.
    pub channel_count: Option<u8>,
    /// Typed forward link `+0`, if written.
    pub next: Option<DriverRecordLink>,
    /// Typed backward link `+4`, if written.
    pub previous: Option<DriverRecordLink>,
}

impl DriverRecordPrefix {
    fn is_complete(&self) -> bool {
        self.word_10.is_some()
            && self.word_14.is_some()
            && self.word_18.is_some()
            && self.flags.is_some()
            && self.pitch.is_some()
            && self.volume_left.is_some()
            && self.volume_right.is_some()
            && self.state.is_some()
            && self.channel_count.is_some()
            && self.next.is_some()
            && self.previous.is_some()
    }

    fn into_init(self) -> Option<RecordInit> {
        Some(RecordInit {
            state: self.state?,
            channel_count: self.channel_count?,
            word_10: self.word_10?,
            word_14: self.word_14?,
            word_18: self.word_18?,
            flags: self.flags?,
            pitch: self.pitch?,
            volume_left: self.volume_left?,
            volume_right: self.volume_right?,
            next: self.next,
            previous: self.previous,
        })
    }
}

/// Optional driver fields written by the owned source sequence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DriverFieldsPrefix {
    /// Driver word `+0x00` before the semantic callback-link boundary.
    pub word_00: Option<u32>,
    /// Driver word `+0x04`.
    pub word_04: Option<u32>,
    /// Callback word `+0x0C`, absent until `509F0`.
    pub callback_0c: Option<DriverCallback>,
    /// Actual context pointer `+0x08`.
    pub context_08: Option<u32>,
    /// Free-list head `+0x10`.
    pub free_10: Option<DriverRecordLink>,
    /// Driver word `+0x14`.
    pub word_14: Option<u32>,
    /// Allocated-list head `+0x18`.
    pub allocated_18: Option<DriverRecordLink>,
    /// Driver word `+0x1C`.
    pub word_1c: Option<u32>,
    /// Driver mode `+0x4C`.
    pub mode_4c: Option<u32>,
    /// Record count `+0x50`.
    pub record_count_50: Option<u32>,
    /// Callback deadline `+0x54`.
    pub deadline_54: Option<u32>,
    /// Minimum delay `+0x58`.
    pub minimum_delay_58: Option<u32>,
    /// Volume scale `+0x5C`.
    pub volume_scale_5c: Option<u32>,
    /// Pending command halfword at GP `+0x1760`.
    pub pending_opcode: Option<u16>,
    /// Pending command record at GP `+0x176C`.
    pub pending_record: Option<DriverRecordLink>,
}

/// Source-complete typed prefix retained on failure or consumed into the successful allocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverConstructionPrefix {
    /// Checkpoint taken before the context gate.
    pub checkpoint: SoundAllocatorCheckpoint,
    /// Exact first allocation result.
    pub driver_address: u32,
    /// Exact second allocation result.
    pub command_address: u32,
    /// Exact third allocation result.
    pub record_address: u32,
    /// Last completed source stage.
    pub stage: DriverPrefixStage,
    /// Constructor mode input.
    pub mode: u32,
    /// Constructor record-count input.
    pub record_count: u32,
    /// Explicit clock inputs for context `A8/AC`.
    pub clock: ClockInit,
    /// Explicit context pointer input.
    pub context_address: u32,
    /// Semantic command-pool storage after `4D310`; individual block stores are not instrumented.
    pub pool: Option<CommandPool>,
    /// Records and their known fields/links in allocation order.
    pub records: Vec<DriverRecordPrefix>,
    /// Free-record order after repeated `4D280` head insertion.
    pub record_order: Vec<DriverRecordId>,
    /// Optional driver fields.
    pub driver: DriverFieldsPrefix,
}

impl DriverConstructionPrefix {
    fn new(input: OwnedDriverInputs, checkpoint: SoundAllocatorCheckpoint) -> Self {
        Self {
            checkpoint,
            driver_address: 0,
            command_address: 0,
            record_address: 0,
            stage: DriverPrefixStage::CheckpointOnly,
            mode: input.args.mode,
            record_count: input.args.record_count,
            clock: input.args.clock,
            context_address: input.context_address,
            pool: None,
            records: Vec::new(),
            record_order: Vec::new(),
            driver: DriverFieldsPrefix::default(),
        }
    }

    fn success_ready(&self) -> bool {
        self.pool.is_some()
            && self.driver.word_00.is_some()
            && self.driver.word_04.is_some()
            && self.driver.callback_0c.is_some()
            && self.driver.context_08.is_some()
            && self.driver.free_10.is_some()
            && self.driver.word_14.is_some()
            && self.driver.allocated_18.is_some()
            && self.driver.word_1c.is_some()
            && self.driver.mode_4c.is_some()
            && self.driver.record_count_50.is_some()
            && self.driver.deadline_54.is_some()
            && self.driver.minimum_delay_58.is_some()
            && self.driver.volume_scale_5c.is_some()
            && self.records.iter().all(DriverRecordPrefix::is_complete)
    }

    fn into_allocation(
        mut self,
        args: DriverInitArgs,
    ) -> Result<DriverAllocation, (SoundInitError, Box<Self>)> {
        if !self.success_ready() {
            return Err((
                SoundInitError::Malformed("incomplete owned driver prefix"),
                Box::new(self),
            ));
        }
        let pool_result = self
            .pool
            .as_mut()
            .ok_or(SoundInitError::MissingZeroCommand)
            .and_then(|pool| {
                pool.insert_zero(args.clock.increment)?;
                pool.pop_zero().ok_or(SoundInitError::MissingZeroCommand)?;
                Ok(())
            });
        if let Err(error) = pool_result {
            return Err((error, Box::new(self)));
        }
        let callback = match self.driver.callback_0c {
            Some(callback) => callback,
            None => {
                return Err((
                    SoundInitError::Malformed("missing owned callback"),
                    Box::new(self),
                ));
            }
        };
        let pool = match self.pool.take() {
            Some(pool) => pool,
            None => return Err((SoundInitError::MissingZeroCommand, Box::new(self))),
        };
        let minimum_delay = match self.driver.minimum_delay_58 {
            Some(value) => value,
            None => {
                return Err((
                    SoundInitError::Malformed("missing owned delay"),
                    Box::new(self),
                ));
            }
        };
        let volume_scale = match self.driver.volume_scale_5c {
            Some(value) => value,
            None => {
                return Err((
                    SoundInitError::Malformed("missing owned scale"),
                    Box::new(self),
                ));
            }
        };
        let deadline = match self.driver.deadline_54 {
            Some(value) => value,
            None => {
                return Err((
                    SoundInitError::Malformed("missing owned deadline"),
                    Box::new(self),
                ));
            }
        };
        let private_address = match self.driver.word_04 {
            Some(address) => address,
            None => {
                return Err((
                    SoundInitError::Malformed("missing owned private pointer"),
                    Box::new(self),
                ));
            }
        };
        let construction = DriverConstruction {
            private_address,
            mode: self.mode,
            minimum_delay,
            record_count: self.record_count,
            volume_scale,
            callback: CallbackNodeInit {
                callback,
                deadline,
                next: args.previous_callback,
            },
            pool,
            records: self
                .records
                .into_iter()
                .filter_map(DriverRecordPrefix::into_init)
                .collect(),
            record_order: self.record_order,
        };
        self.stage = DriverPrefixStage::Complete;
        Ok(DriverAllocation {
            driver_address: self.driver_address,
            command_address: self.command_address,
            record_address: self.record_address,
            construction,
        })
    }
}

/// Original null return with its source-complete prefix and actual rollback outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverNullConstruction {
    /// Null reason and its source call site.
    pub reason: DriverNullReason,
    /// Partial typed owner; this is not a working handle.
    pub prefix: Box<DriverConstructionPrefix>,
    /// `None` for context/first-allocation paths, otherwise the completed rollback outcome.
    pub rollback: Option<SoundRollbackOutcome>,
}

/// Reason for an original null return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverNullReason {
    /// Null global context at `50874`.
    ContextAbsent,
    /// Null allocation at the contained call PC.
    Allocation(u32),
    /// Zero mode-1 `4FC7C` result at `509D4`.
    Mode1Callback,
}

/// Bounded owned-constructor result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedDriverConstruction {
    /// Successful existing driver allocation, produced by consuming the typed prefix.
    Complete(DriverAllocation),
    /// Original null return after any required rollback has completed.
    Null(DriverNullConstruction),
}

/// Checked owned-constructor failure; a pending rollback is never converted into normal null.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedDriverConstructionError<E = std::convert::Infallible> {
    /// The actual nested mode-1 service failed; the exact driver prefix is retained.
    Mode1Service {
        /// Source call instruction.
        pc: u32,
        /// Service-specific error.
        source: E,
        /// Actual partially constructed driver.
        prefix: Box<DriverConstructionPrefix>,
    },
    /// Input or representation error before an allocation prefix requires rollback.
    Init(SoundInitError),
    /// Host/representation failure after allocations; original rollback remains a typed dependency.
    RollbackRequired {
        /// First source PC whose required continuation could not be represented.
        pc: u32,
        /// Exact typed state before the pending continuation.
        prefix: Box<DriverConstructionPrefix>,
    },
}

/// Typed target of an instrumented source store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriverStoreTarget {
    /// Driver field target.
    Driver {
        /// Byte offset within the driver.
        offset: u16,
    },
    /// Record field target.
    Record {
        /// Record being written.
        record: DriverRecordId,
        /// Byte offset within the record.
        offset: u8,
    },
    /// Temporary command field at the reached GP slots.
    PendingCommand {
        /// Byte offset within the temporary command payload.
        offset: u16,
    },
}

/// Allocator events, actual declared stores and explicit semantic constructor boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverConstructionEvent {
    /// Event emitted by the existing borrowed allocator.
    Allocator(SoundAllocatorEvent),
    /// Typed owner mutation corresponding to a source SW/SB/SH.
    Store {
        /// Exact store instruction PC.
        pc: u32,
        /// Typed field/list target.
        target: DriverStoreTarget,
        /// Store width in bytes: 1, 2 or 4.
        width: u8,
        /// Previous raw value, or `None` when the field was previously unwritten.
        previous: Option<u32>,
        /// New raw compatibility value.
        value: u32,
    },
    /// Semantic `4D310` completion; individual command-block stores are not instrumented.
    CommandPoolInitialized {
        /// Source call PC `508B8`.
        pc: u32,
    },
    /// Actual mode-1 external result and branch gate.
    Mode1Gate {
        /// Source branch PC `509D4`.
        pc: u32,
        /// Explicit `4FC7C` return input.
        return_value: u32,
    },
    /// Semantic callback-link stage; guest previous-head mapping is not invented from IDs.
    CallbackLinked {
        /// Source call PC `509F8`.
        pc: u32,
    },
    /// Initial zero queue offer, not an insertion event.
    QueueOffer {
        /// Source call PC `50A18`.
        pc: u32,
        /// Driver minimum delay supplied to the offer.
        delay: u32,
    },
    /// Bounded constructor/model completion, not natural queue/backend equality.
    Complete {
        /// Source return-value PC `50A2C`.
        pc: u32,
    },
}

fn callback_address(callback: DriverCallback) -> u32 {
    match callback {
        DriverCallback::CommandDispatch => 0x0004_F22C,
        DriverCallback::Mode1(address) => address,
    }
}

fn link_address(driver_address: u32, record_address: u32, link: DriverRecordLink) -> u32 {
    match link {
        DriverRecordLink::Null => 0,
        DriverRecordLink::FreeListSentinel => driver_address.wrapping_add(0x10),
        DriverRecordLink::Record(record) => {
            record_address.wrapping_add((record.index() as u32).wrapping_mul(0x4C))
        }
    }
}

fn emit_store<F>(
    observer: &mut F,
    pc: u32,
    target: DriverStoreTarget,
    width: u8,
    previous: Option<u32>,
    value: u32,
) where
    F: FnMut(DriverConstructionEvent),
{
    observer(DriverConstructionEvent::Store {
        pc,
        target,
        width,
        previous,
        value,
    });
}

fn write_word<F>(
    observer: &mut F,
    pc: u32,
    target: DriverStoreTarget,
    field: &mut Option<u32>,
    value: u32,
) where
    F: FnMut(DriverConstructionEvent),
{
    let previous = *field;
    *field = Some(value);
    emit_store(observer, pc, target, 4, previous, value);
}

fn write_byte<F>(
    observer: &mut F,
    pc: u32,
    target: DriverStoreTarget,
    field: &mut Option<u8>,
    value: u8,
) where
    F: FnMut(DriverConstructionEvent),
{
    let previous = field.map(u32::from);
    *field = Some(value);
    emit_store(observer, pc, target, 1, previous, u32::from(value));
}

fn write_half<F>(
    observer: &mut F,
    pc: u32,
    target: DriverStoreTarget,
    field: &mut Option<u16>,
    value: u16,
) where
    F: FnMut(DriverConstructionEvent),
{
    let previous = field.map(u32::from);
    *field = Some(value);
    emit_store(observer, pc, target, 2, previous, u32::from(value));
}

fn write_link<F>(
    driver_address: u32,
    record_address: u32,
    observer: &mut F,
    pc: u32,
    target: DriverStoreTarget,
    field: &mut Option<DriverRecordLink>,
    value: DriverRecordLink,
) where
    F: FnMut(DriverConstructionEvent),
{
    let previous = field.map(|link| link_address(driver_address, record_address, link));
    *field = Some(value);
    emit_store(
        observer,
        pc,
        target,
        4,
        previous,
        link_address(driver_address, record_address, value),
    );
}

fn pending<T, E>(
    pc: u32,
    prefix: DriverConstructionPrefix,
) -> Result<T, OwnedDriverConstructionError<E>> {
    Err(OwnedDriverConstructionError::RollbackRequired {
        pc,
        prefix: Box::new(prefix),
    })
}

fn null_after_rollback<F, E>(
    reason: DriverNullReason,
    prefix: DriverConstructionPrefix,
    allocator: &mut SoundInitAllocator,
    observer: &mut F,
) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError<E>>
where
    F: FnMut(DriverConstructionEvent),
{
    let rollback = allocator.rollback_observed(prefix.checkpoint, 0x0005_09DC, &mut |event| {
        observer(DriverConstructionEvent::Allocator(event));
    });
    Ok(OwnedDriverConstruction::Null(DriverNullConstruction {
        reason,
        prefix: Box::new(prefix),
        rollback: Some(rollback),
    }))
}

impl DriverConstruction {
    /// Executes the bounded constructor with one borrowed natural cursor owner and a silent sink.
    pub fn allocate_owned(
        input: OwnedDriverInputs,
        allocator: &mut SoundInitAllocator,
    ) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError> {
        Self::allocate_owned_observed(input, allocator, &mut |_| {})
    }

    /// Executes staged source writes and emits them only after the corresponding typed mutations.
    pub fn allocate_owned_observed<F>(
        input: OwnedDriverInputs,
        allocator: &mut SoundInitAllocator,
        observer: &mut F,
    ) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError>
    where
        F: FnMut(DriverConstructionEvent),
    {
        Self::allocate_owned_with_mode1_observed(
            input,
            allocator,
            &mut |_, _, _| Ok::<u32, std::convert::Infallible>(input.args.mode1_callback),
            observer,
        )
    }

    /// Executes the same constructor, invoking the actual mode-1 service at `509CC` before its
    /// return-value gate. The service borrows this exact partial driver and CPU allocator.
    /// Callback linking and queue insertion retain the bounded component semantics documented above.
    pub fn allocate_owned_with_mode1_observed<F, E, M>(
        input: OwnedDriverInputs,
        allocator: &mut SoundInitAllocator,
        mode1: &mut M,
        observer: &mut F,
    ) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError<E>>
    where
        F: FnMut(DriverConstructionEvent),
        M: FnMut(
            &mut DriverConstructionPrefix,
            &mut SoundInitAllocator,
            &mut dyn FnMut(DriverConstructionEvent),
        ) -> Result<u32, E>,
    {
        let args = input.args;
        let checkpoint = allocator.checkpoint_observed(0x0005_0864, &mut |event| {
            observer(DriverConstructionEvent::Allocator(event));
        });
        let mut prefix = DriverConstructionPrefix::new(input, checkpoint);
        if args.context_ready != (input.context_address != 0) {
            return Err(OwnedDriverConstructionError::Init(
                SoundInitError::Malformed("owned context flag/address mismatch"),
            ));
        }
        if !args.context_ready {
            return Ok(OwnedDriverConstruction::Null(DriverNullConstruction {
                reason: DriverNullReason::ContextAbsent,
                prefix: Box::new(prefix),
                rollback: None,
            }));
        }
        if args.mode > 1 {
            return Err(OwnedDriverConstructionError::Init(
                SoundInitError::UnsupportedDriverMode(args.mode),
            ));
        }
        if args.record_count == 0 {
            return Err(OwnedDriverConstructionError::Init(
                SoundInitError::InvalidRecordCount(args.record_count),
            ));
        }

        prefix.driver_address =
            allocator.allocate_aligned_observed(0x64, 0x0005_087C, &mut |event| {
                observer(DriverConstructionEvent::Allocator(event));
            });
        if prefix.driver_address == 0 {
            return Ok(OwnedDriverConstruction::Null(DriverNullConstruction {
                reason: DriverNullReason::Allocation(0x0005_087C),
                prefix: Box::new(prefix),
                rollback: None,
            }));
        }
        prefix.stage = DriverPrefixStage::DriverAllocated;
        prefix.command_address = allocator.allocate_aligned_observed(
            args.record_count.wrapping_mul(112),
            0x0005_08A4,
            &mut |event| observer(DriverConstructionEvent::Allocator(event)),
        );
        if prefix.command_address == 0 {
            return null_after_rollback(
                DriverNullReason::Allocation(0x0005_08A4),
                prefix,
                allocator,
                observer,
            );
        }
        prefix.stage = DriverPrefixStage::CommandAllocated;
        if prefix.driver_address & 3 != 0 {
            return pending(0x0004_D338, prefix);
        }
        if prefix.command_address & 3 != 0 {
            return pending(0x0004_D284, prefix);
        }

        let record_count = match usize_from_u32(args.record_count, "owned driver record count") {
            Ok(count) => count,
            Err(_) => return pending(0x0005_08B8, prefix),
        };
        let command_count = match mul(record_count, COMMANDS_PER_RECORD, "owned command count") {
            Ok(count) => count,
            Err(_) => return pending(0x0005_08B8, prefix),
        };
        if mul(command_count, COMMAND_BLOCK_BYTES, "owned command storage").is_err()
            || mul(record_count, DRIVER_RECORD_BYTES, "owned record storage").is_err()
        {
            return pending(0x0005_08B8, prefix);
        }
        match CommandPool::new(command_count) {
            Ok(pool) => prefix.pool = Some(pool),
            Err(_) => return pending(0x0005_08B8, prefix),
        }
        prefix.stage = DriverPrefixStage::CommandPoolInitialized;
        observer(DriverConstructionEvent::CommandPoolInitialized { pc: 0x0005_08B8 });

        prefix.record_address = allocator.allocate_aligned_observed(
            args.record_count.wrapping_mul(76),
            0x0005_08D8,
            &mut |event| observer(DriverConstructionEvent::Allocator(event)),
        );
        if prefix.record_address == 0 {
            return null_after_rollback(
                DriverNullReason::Allocation(0x0005_08D8),
                prefix,
                allocator,
                observer,
            );
        }

        write_word(
            observer,
            0x0005_08EC,
            DriverStoreTarget::Driver { offset: 0x14 },
            &mut prefix.driver.word_14,
            0,
        );
        write_link(
            prefix.driver_address,
            prefix.record_address,
            observer,
            0x0005_08F0,
            DriverStoreTarget::Driver { offset: 0x10 },
            &mut prefix.driver.free_10,
            DriverRecordLink::Null,
        );
        write_word(
            observer,
            0x0005_08F4,
            DriverStoreTarget::Driver { offset: 0x1C },
            &mut prefix.driver.word_1c,
            0,
        );
        write_link(
            prefix.driver_address,
            prefix.record_address,
            observer,
            0x0005_08F8,
            DriverStoreTarget::Driver { offset: 0x18 },
            &mut prefix.driver.allocated_18,
            DriverRecordLink::Null,
        );

        if prefix.records.try_reserve(record_count).is_err()
            || prefix.record_order.try_reserve(record_count).is_err()
        {
            return pending(0x0005_0918, prefix);
        }
        for index in 0..record_count {
            let id = DriverRecordId(index);
            prefix.records.push(DriverRecordPrefix::default());
            let Some(record) = prefix.records.get_mut(index) else {
                return pending(0x0005_0918, prefix);
            };
            let target = |offset| DriverStoreTarget::Record { record: id, offset };
            write_byte(observer, 0x0005_0924, target(0x3A), &mut record.state, 0);
            write_byte(
                observer,
                0x0005_0928,
                target(0x3E),
                &mut record.channel_count,
                1,
            );
            write_word(observer, 0x0005_092C, target(0x1C), &mut record.flags, 0);
            write_word(observer, 0x0005_0930, target(0x18), &mut record.word_18, 0);
            write_word(observer, 0x0005_0934, target(0x10), &mut record.word_10, 0);
            write_word(observer, 0x0005_0938, target(0x14), &mut record.word_14, 0);
            write_word(
                observer,
                0x0005_093C,
                target(0x28),
                &mut record.volume_left,
                0x80,
            );
            write_word(
                observer,
                0x0005_0940,
                target(0x2C),
                &mut record.volume_right,
                0x80,
            );

            write_word(
                observer,
                0x0005_0948,
                target(0x20),
                &mut record.pitch,
                0x1000,
            );

            let old_head = prefix.driver.free_10;
            write_link(
                prefix.driver_address,
                prefix.record_address,
                observer,
                0x0004_D284,
                target(4),
                &mut record.previous,
                DriverRecordLink::FreeListSentinel,
            );
            let next = match old_head {
                Some(link) => link,
                None => return pending(0x0004_D288, prefix),
            };
            write_link(
                prefix.driver_address,
                prefix.record_address,
                observer,
                0x0004_D288,
                target(0),
                &mut record.next,
                next,
            );
            if let Some(DriverRecordLink::Record(old)) = old_head {
                let Some(old_record) = prefix.records.get_mut(old.index()) else {
                    return pending(0x0004_D29C, prefix);
                };
                write_link(
                    prefix.driver_address,
                    prefix.record_address,
                    observer,
                    0x0004_D29C,
                    DriverStoreTarget::Record {
                        record: old,
                        offset: 4,
                    },
                    &mut old_record.previous,
                    DriverRecordLink::Record(id),
                );
            } else if old_head != Some(DriverRecordLink::Null) {
                return pending(0x0004_D29C, prefix);
            }
            write_link(
                prefix.driver_address,
                prefix.record_address,
                observer,
                0x0004_D2A4,
                DriverStoreTarget::Driver { offset: 0x10 },
                &mut prefix.driver.free_10,
                DriverRecordLink::Record(id),
            );
            prefix.record_order.insert(0, id);
        }
        prefix.stage = DriverPrefixStage::RecordLoopCompleted;

        write_word(
            observer,
            0x0005_0968,
            DriverStoreTarget::Driver { offset: 0x08 },
            &mut prefix.driver.context_08,
            input.context_address,
        );
        if input.context_address & 3 != 0 {
            return pending(0x0005_0970, prefix);
        }
        write_word(
            observer,
            0x0005_0974,
            DriverStoreTarget::Driver { offset: 0x58 },
            &mut prefix.driver.minimum_delay_58,
            args.clock.increment,
        );
        write_word(
            observer,
            0x0005_0980,
            DriverStoreTarget::Driver { offset: 0x4C },
            &mut prefix.driver.mode_4c,
            args.mode,
        );
        write_word(
            observer,
            0x0005_098C,
            DriverStoreTarget::Driver { offset: 0x00 },
            &mut prefix.driver.word_00,
            0,
        );
        write_word(
            observer,
            0x0005_0990,
            DriverStoreTarget::Driver { offset: 0x5C },
            &mut prefix.driver.volume_scale_5c,
            0x80,
        );
        write_word(
            observer,
            0x0005_0994,
            DriverStoreTarget::Driver { offset: 0x50 },
            &mut prefix.driver.record_count_50,
            args.record_count,
        );
        write_word(
            observer,
            0x0005_09A0,
            DriverStoreTarget::Driver { offset: 0x04 },
            &mut prefix.driver.word_04,
            0,
        );
        write_word(
            observer,
            0x0005_09A8,
            DriverStoreTarget::Driver { offset: 0x54 },
            &mut prefix.driver.deadline_54,
            args.clock.clock,
        );
        prefix.stage = DriverPrefixStage::RecordsInitialized;

        if args.mode == 1 {
            let return_value = match mode1(&mut prefix, allocator, observer) {
                Ok(value) => value,
                Err(source) => {
                    return Err(OwnedDriverConstructionError::Mode1Service {
                        pc: 0x509CC,
                        source,
                        prefix: Box::new(prefix),
                    });
                }
            };
            observer(DriverConstructionEvent::Mode1Gate {
                pc: 0x0005_09D4,
                return_value,
            });
            if return_value == 0 {
                return null_after_rollback(
                    DriverNullReason::Mode1Callback,
                    prefix,
                    allocator,
                    observer,
                );
            }
        }
        let callback = if args.mode == 0 {
            DriverCallback::CommandDispatch
        } else {
            DriverCallback::Mode1(0x0004_FDE8)
        };
        let previous = prefix.driver.callback_0c.map(callback_address);
        prefix.driver.callback_0c = Some(callback);
        emit_store(
            observer,
            0x0005_09F0,
            DriverStoreTarget::Driver { offset: 0x0C },
            4,
            previous,
            callback_address(callback),
        );
        prefix.stage = DriverPrefixStage::CallbackStored;
        prefix.stage = DriverPrefixStage::CallbackLinked;
        observer(DriverConstructionEvent::CallbackLinked { pc: 0x0005_09F8 });
        write_half(
            observer,
            0x0005_0A04,
            DriverStoreTarget::PendingCommand { offset: 0 },
            &mut prefix.driver.pending_opcode,
            0,
        );
        write_link(
            prefix.driver_address,
            prefix.record_address,
            observer,
            0x0005_0A08,
            DriverStoreTarget::PendingCommand { offset: 12 },
            &mut prefix.driver.pending_record,
            DriverRecordLink::Null,
        );
        prefix.stage = DriverPrefixStage::QueueOffered;
        observer(DriverConstructionEvent::QueueOffer {
            pc: 0x0005_0A18,
            delay: args.clock.increment,
        });
        match prefix.into_allocation(args) {
            Ok(allocation) => {
                observer(DriverConstructionEvent::Complete { pc: 0x0005_0A2C });
                Ok(OwnedDriverConstruction::Complete(allocation))
            }
            Err((_, prefix)) => pending(0x0005_0A24, *prefix),
        }
    }
}

/// Raw 20-byte mode-0 descriptor fields used by the constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawSampleDescriptor {
    /// Original word `+0x00`, replaced by sample count during loading.
    pub source_word_00: u32,
    /// Descriptor word `+0x04`; low signed halfword is pitch.
    pub pitch_flags: u32,
    /// Descriptor word `+0x08`, preserved here without assigning unknown bits.
    pub word_08: u32,
    /// Descriptor halfword `+0x0C`.
    pub flags_0c: u16,
    /// Descriptor halfword `+0x0E`.
    pub flags_0e: u16,
    /// Descriptor word `+0x10`; low 20 bits are the data length before relocation.
    pub data_word: u32,
}

impl RawSampleDescriptor {
    /// Original loop halfword at `+0x0A` (the high half of [`word_08`](Self::word_08)).
    pub const fn loop_halfword(self) -> u16 {
        (self.word_08 >> 16) as u16
    }

    /// Original data length in bytes.
    pub fn data_len(self) -> Result<usize, SoundInitError> {
        usize_from_u32(self.data_word & 0xF_FFFF, "sample data length")
    }
}

/// A selected descriptor after the proven mode-0 loader transformations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedSample {
    /// Raw source fields.
    pub raw: RawSampleDescriptor,
    /// Computed descriptor word `+0x00`.
    pub sample_count: u32,
    /// Constructed halfword `+0x0C`.
    pub flags_0c: u16,
    /// Constructed halfword `+0x0E`.
    pub flags_0e: u16,
    /// Checked byte offset in the table's data span, replacing the guest pointer delta.
    pub data_offset: usize,
    /// Checked data length in bytes.
    pub data_len: usize,
}

impl SelectedSample {
    /// Reached mode-0 divisor `((pitch as i16) * 44100) >> 12`.
    pub fn rate_divisor(self) -> u32 {
        let pitch = (self.raw.pitch_flags & 0xFFFF) as u16 as i16 as i32;
        (pitch.wrapping_mul(44_100) >> 12) as u32
    }

    /// Reached mode-0 scheduling field: one exactly when the loop halfword is zero.
    pub fn schedule_mode(self) -> u16 {
        u16::from(self.raw.loop_halfword() == 0)
    }
}

/// One SPSX sample table and any embedded original data bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SampleTable<'a> {
    count: u32,
    descriptors: &'a [u8],
    data: &'a [u8],
    descriptor_range: Range<usize>,
    data_range: Range<usize>,
    external_data: bool,
}

impl<'a> SampleTable<'a> {
    /// Number of descriptors.
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// Raw descriptor bytes.
    pub const fn descriptors(&self) -> &'a [u8] {
        self.descriptors
    }

    /// Embedded sample-data bytes. Relocation tables with external stream data return an empty
    /// slice; inspect [`SampleTable::has_external_data`] rather than treating that as a zero stream.
    pub const fn data(&self) -> &'a [u8] {
        self.data
    }

    /// Whether this descriptor table refers to stream data outside its SPSX chunk.
    pub const fn has_external_data(&self) -> bool {
        self.external_data
    }

    /// Descriptor range relative to the SPSX chunk.
    pub fn descriptor_range(&self) -> Range<usize> {
        self.descriptor_range.clone()
    }

    /// Embedded data range relative to the SPSX chunk; external-stream tables return `0..0`.
    pub fn data_range(&self) -> Range<usize> {
        self.data_range.clone()
    }

    /// Selects a raw descriptor with the original signed request selector semantics.
    pub fn raw(&self, selector: i16) -> Result<RawSampleDescriptor, SoundInitError> {
        self.raw_at(self.selector_index(selector)?)
    }

    /// Selects and constructs a descriptor, including its cumulative data offset.
    pub fn sample(&self, selector: i16) -> Result<SelectedSample, SoundInitError> {
        let index = self.selector_index(selector)?;
        let mut data_offset = 0usize;
        for previous in 0..index {
            data_offset = add(
                data_offset,
                self.raw_at(previous)?.data_len()?,
                "sample data offset",
            )?;
        }
        let raw = self.raw_at(index)?;
        let data_len = raw.data_len()?;
        let shifted = (raw.data_word & 0xF_FFFF) >> 4;
        let sample_count = shifted
            .checked_mul(0x1C)
            .ok_or(SoundInitError::SizeOverflow("sample count"))?;
        let mut flags_0e = raw.flags_0e;
        if flags_0e & 0x1F < 4 {
            flags_0e |= 4;
        }
        let mut flags_0c = raw.flags_0c;
        if raw.loop_halfword() != 0 && (flags_0c >> 8) & 0x7F < 0x20 {
            flags_0c |= 0x2000;
        }
        Ok(SelectedSample {
            raw,
            sample_count,
            flags_0c,
            flags_0e,
            data_offset,
            data_len,
        })
    }

    fn selector_index(&self, selector: i16) -> Result<usize, SoundInitError> {
        if selector < 0 {
            return Err(SoundInitError::InvalidSelector {
                selector,
                count: self.count,
            });
        }
        let index = usize::from(selector as u16);
        if index >= usize_from_u32(self.count, "sample count")? {
            return Err(SoundInitError::InvalidSelector {
                selector,
                count: self.count,
            });
        }
        Ok(index)
    }

    fn raw_at(&self, index: usize) -> Result<RawSampleDescriptor, SoundInitError> {
        let offset = mul(index, MODE0_DESCRIPTOR_BYTES, "descriptor offset")?;
        let bytes = slice(
            self.descriptors,
            offset,
            MODE0_DESCRIPTOR_BYTES,
            "SPSX descriptor",
        )?;
        Ok(RawSampleDescriptor {
            source_word_00: u32_at(bytes, 0, "descriptor word 0")?,
            pitch_flags: u32_at(bytes, 4, "descriptor pitch")?,
            word_08: u32_at(bytes, 8, "descriptor word 8")?,
            flags_0c: u16_at(bytes, 0x0C, "descriptor flags 0c")?,
            flags_0e: u16_at(bytes, 0x0E, "descriptor flags 0e")?,
            data_word: u32_at(bytes, 0x10, "descriptor data word")?,
        })
    }

    fn validate_data_len(&self) -> Result<(), SoundInitError> {
        let count = usize_from_u32(self.count, "sample count")?;
        let mut total = 0usize;
        for index in 0..count {
            total = add(total, self.raw_at(index)?.data_len()?, "table data length")?;
        }
        if total != self.data.len() {
            return Err(SoundInitError::Malformed(
                "descriptor lengths do not equal the table data span",
            ));
        }
        Ok(())
    }
}

// Bounds of fn_00052758's known pointer arithmetic, without decoding its opaque payload.
fn validate_relocation(
    bytes: &[u8],
    start: usize,
    count: u32,
    end: usize,
) -> Result<(), SoundInitError> {
    // a1 points at the size word, four bytes after the count. Rows start at a1+0x0C;
    // 0x0005276C..0x00052780 places their payload after count * 16 bytes.
    let table = add(start, 4, "relocation table")?;
    let rows = add(table, 0x0C, "relocation rows")?;
    let payload = add(
        rows,
        mul(
            usize_from_u32(count, "relocation count")?,
            16,
            "relocation row storage",
        )?,
        "relocation payload",
    )?;
    if payload > end {
        return Err(SoundInitError::Malformed(
            "relocation rows exceed the declared span",
        ));
    }
    let mask = u32_at(bytes, add(table, 4, "relocation mask")?, "relocation mask")?;
    let mut row = rows;
    let mut total = 0usize;
    for bit in 1..16 {
        if mask & (1u32 << bit) == 0 {
            continue;
        }
        if add(row, 8, "relocation row fields")? > payload {
            return Err(SoundInitError::Malformed(
                "relocation mask exceeds row storage",
            ));
        }
        let offset = usize_from_u32(
            u32_at(bytes, row, "relocation relative pointer")?,
            "relocation pointer",
        )?;
        let entries = usize_from_u32(
            u32_at(
                bytes,
                add(row, 4, "relocation entry count")?,
                "relocation entry count",
            )?,
            "relocation entry count",
        )?;
        let entry_bytes = mul(entries, 20, "relocation entries")?;
        let pointer = add(payload, offset, "relocation pointer")?;
        if add(pointer, entry_bytes, "relocation entry span")? > end {
            return Err(SoundInitError::Malformed(
                "relocation pointer/count exceeds the declared span",
            ));
        }
        total = add(total, entry_bytes, "relocation total entries")?;
        row = add(row, 16, "relocation next row")?;
    }
    // The same summed count * 20 is added to the payload pointer at 0x000527C8..0x000527D8.
    if add(payload, total, "relocation payload end")? > end {
        return Err(SoundInitError::Malformed(
            "relocation entries exceed the declared span",
        ));
    }
    Ok(())
}

/// The auxiliary table skipped by the SPSX branch after `fn_00052A58`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuxiliaryTable {
    /// Count read by `fn_00052A58`.
    pub count: u32,
    /// Whole table range, including its two leading words when nonempty; zero count advances no bytes.
    pub range: Range<usize>,
}

/// Parsed reached SPSX resource; no guest relocation pointers are retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpsxSoundResources<'a> {
    /// Original flags word.
    pub flags: u32,
    /// Primary table passed to module slot 1 by `fn_00052A84`.
    pub primary: SampleTable<'a>,
    /// Secondary table whose byte count is divided by 20 under flag `0x10`.
    pub secondary: SampleTable<'a>,
    /// Auxiliary table whose length is `(4 * count + 2)` 32-bit words.
    pub auxiliary: AuxiliaryTable,
    /// Range processed by `fn_00052758` before the auxiliary table. It is empty, at the
    /// auxiliary-table offset, when flag `0x08` is clear and the source consumes no word.
    pub relocation_range: Range<usize>,
    source: &'a [u8],
}

impl<'a> SpsxSoundResources<'a> {
    /// Parses source `17EF4..18044` feature bits with checked spans and exact consumption.
    /// Embedded descriptor lengths must equal their data spans; external relocation payloads
    /// retain their separate stream association. Bits outside `0x1F` return a typed error.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, SoundInitError> {
        let flags = u32_at(bytes, 0, "SPSX flags")?;
        if flags & !0x1F != 0 {
            return Err(SoundInitError::UnsupportedSpsxFlags(flags));
        }
        let primary_count = u32_at(bytes, 4, "SPSX primary count")?;
        let primary_len = mul(
            usize_from_u32(primary_count, "primary count")?,
            MODE0_DESCRIPTOR_BYTES,
            "primary descriptors",
        )?;
        let primary_descriptors = slice(bytes, 8, primary_len, "SPSX primary descriptors")?;
        let mut cursor = add(8, primary_len, "secondary size offset")?;
        let (secondary_count, secondary_at, secondary_len) = if flags & 1 != 0 {
            let raw = u32_at(bytes, cursor, "SPSX secondary byte count")?;
            let len = usize_from_u32(raw, "secondary byte count")?;
            cursor = add(cursor, 4, "secondary descriptor offset")?;
            let at = cursor;
            slice(bytes, at, len, "SPSX secondary descriptor storage")?;
            cursor = add(cursor, len, "secondary descriptor end")?;
            let count = if flags & 0x10 != 0 { raw / 20 } else { raw };
            let descriptor_len = mul(
                usize_from_u32(count, "secondary count")?,
                20,
                "secondary descriptors",
            )?;
            if flags & 0x10 != 0 && !len.is_multiple_of(20) {
                return Err(SoundInitError::Malformed(
                    "secondary descriptor bytes are not a multiple of 20",
                ));
            }
            if flags & 2 != 0 {
                slice(bytes, cursor, 4, "SPSX skipped secondary word")?;
                cursor = add(cursor, 4, "secondary skipped word end")?;
            }
            (count, at, descriptor_len)
        } else {
            (0, cursor, 0)
        };
        let secondary_descriptors = slice(
            bytes,
            secondary_at,
            secondary_len,
            "SPSX secondary descriptors",
        )?;
        let relocation_at = cursor;
        let auxiliary_at = if flags & SPSX_RELOCATION_FLAG != 0 {
            let relocation_count = u32_at(bytes, relocation_at, "SPSX relocation count")?;
            if relocation_count == 0 {
                add(relocation_at, 4, "empty relocation end")?
            } else {
                let relocation_size = usize_from_u32(
                    u32_at(
                        bytes,
                        add(relocation_at, 4, "relocation size offset")?,
                        "SPSX relocation size",
                    )?,
                    "relocation size",
                )?;
                let relocation_end = add(relocation_at, 8, "relocation header")?;
                let auxiliary_at = add(relocation_end, relocation_size, "auxiliary table offset")?;
                slice(
                    bytes,
                    relocation_end,
                    relocation_size,
                    "SPSX relocation data",
                )?;
                validate_relocation(bytes, relocation_at, relocation_count, auxiliary_at)?;
                auxiliary_at
            }
        } else {
            // 17F60 skips the whole relocation block, including its count word.
            relocation_at
        };
        let auxiliary_count = if flags & 4 != 0 {
            u32_at(bytes, auxiliary_at, "SPSX auxiliary count")?
        } else {
            0
        };
        let auxiliary_words = add(
            mul(
                usize_from_u32(auxiliary_count, "auxiliary count")?,
                4,
                "auxiliary words",
            )?,
            2,
            "auxiliary words",
        )?;
        // 0x00017FB8 skips both the loader call and pointer advancement when count is zero.
        let auxiliary_len = if auxiliary_count == 0 {
            0
        } else {
            mul(auxiliary_words, 4, "auxiliary bytes")?
        };
        let auxiliary_end = add(auxiliary_at, auxiliary_len, "auxiliary table end")?;
        slice(bytes, auxiliary_at, auxiliary_len, "SPSX auxiliary table")?;

        let primary_data_len = usize_from_u32(
            u32_at(bytes, auxiliary_end, "SPSX primary data length")?,
            "primary data length",
        )?;
        let primary_data_at = add(auxiliary_end, 4, "primary data offset")?;
        let primary_data = slice(
            bytes,
            primary_data_at,
            primary_data_len,
            "SPSX primary data",
        )?;
        let primary_end = add(primary_data_at, primary_data_len, "primary data end")?;
        let (secondary_data_at, secondary_data_len) = if flags & 1 != 0 {
            let len = usize_from_u32(
                u32_at(bytes, primary_end, "SPSX secondary data length")?,
                "secondary data length",
            )?;
            (add(primary_end, 4, "secondary data offset")?, len)
        } else {
            (primary_end, 0)
        };
        let secondary_data = slice(
            bytes,
            secondary_data_at,
            secondary_data_len,
            "SPSX secondary data",
        )?;
        let end = add(secondary_data_at, secondary_data_len, "SPSX end")?;
        if end != bytes.len() {
            return Err(SoundInitError::Malformed(
                "trailing bytes after the SPSX data",
            ));
        }
        let primary = SampleTable {
            count: primary_count,
            descriptors: primary_descriptors,
            data: primary_data,
            descriptor_range: 8..add(8, primary_len, "primary descriptor range")?,
            data_range: primary_data_at..primary_end,
            external_data: false,
        };
        let secondary = SampleTable {
            count: secondary_count,
            descriptors: secondary_descriptors,
            data: secondary_data,
            descriptor_range: secondary_at
                ..add(secondary_at, secondary_len, "secondary descriptor range")?,
            data_range: secondary_data_at..end,
            external_data: false,
        };
        primary.validate_data_len()?;
        secondary.validate_data_len()?;
        Ok(Self {
            flags,
            primary,
            secondary,
            auxiliary: AuxiliaryTable {
                count: auxiliary_count,
                range: auxiliary_at..auxiliary_end,
            },
            relocation_range: relocation_at..auxiliary_at,
            source: bytes,
        })
    }

    /// Selects a descriptor table from the reached `fn_00052758` relocation rows.
    /// The table's descriptors are checked against the same resource bounds as the parser.
    /// Its sample-data association is external to this SPSX chunk and remains an explicit stream input.
    pub fn relocation_table(&self, bit: u32) -> Result<SampleTable<'a>, SoundInitError> {
        if self.flags & SPSX_RELOCATION_FLAG == 0 {
            return Err(SoundInitError::Malformed(
                "SPSX flag 0x08 is clear: source 17F60 registers no relocation table",
            ));
        }
        if bit == 0 || bit >= 16 {
            return Err(SoundInitError::Malformed(
                "relocation table bit is outside 1..15",
            ));
        }
        let start = self.relocation_range.start;
        let end = self.relocation_range.end;
        let count = u32_at(self.source, start, "relocation count")?;
        let table = add(start, 4, "relocation table")?;
        let rows = add(table, 0x0C, "relocation rows")?;
        let mask = u32_at(
            self.source,
            add(table, 4, "relocation mask")?,
            "relocation mask",
        )?;
        if mask & (1u32 << bit) == 0 {
            return Err(SoundInitError::Malformed(
                "relocation table bit is absent from the mask",
            ));
        }
        let payload = add(
            rows,
            mul(
                usize_from_u32(count, "relocation count")?,
                16,
                "relocation row storage",
            )?,
            "relocation payload",
        )?;
        let mut row = rows;
        for current in 1..16 {
            if mask & (1u32 << current) == 0 {
                continue;
            }
            let offset = usize_from_u32(
                u32_at(self.source, row, "relocation relative pointer")?,
                "relocation pointer",
            )?;
            let entries = u32_at(
                self.source,
                add(row, 4, "relocation entry count")?,
                "relocation entry count",
            )?;
            let pointer = add(payload, offset, "relocation pointer")?;
            let entry_bytes = mul(
                usize_from_u32(entries, "relocation entries")?,
                20,
                "relocation entries",
            )?;
            let entry_end = add(pointer, entry_bytes, "relocation entry span")?;
            if entry_end > end {
                return Err(SoundInitError::Malformed(
                    "relocation descriptor table exceeds its resource span",
                ));
            }
            if current == bit {
                return Ok(SampleTable {
                    count: entries,
                    descriptors: slice(
                        self.source,
                        pointer,
                        entry_bytes,
                        "relocation descriptors",
                    )?,
                    data: &[],
                    descriptor_range: pointer..entry_end,
                    data_range: 0..0,
                    external_data: true,
                });
            }
            row = add(row, 16, "relocation next row")?;
        }
        Err(SoundInitError::Malformed(
            "relocation mask has no selected row",
        ))
    }
}

/// Result of the portable command-2 prefix, before its first unported consumer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command2Prefix {
    /// Record flag `0x10` suppresses the whole command at `0x0004E0A8`.
    Suppressed,
    /// State zero with channels reaches `fn_0004DA5C` at `0x0004E0DC`.
    VoiceAllocationRequired {
        /// First channel index passed to the allocator.
        channel: u8,
    },
    /// The path reaches stream effects at `0x0004E140`.
    StreamEffectsRequired {
        /// Record state after the optional state-zero/channel-zero write at `0x0004E130`.
        state: u8,
    },
}

/// Evaluates only the command-2 prefix before voice allocation or stream-effect consumers.
///
/// No command is inserted and no record is fabricated. In particular, the F start takes the voice
/// allocation branch, so the already ported command-4 tail cannot be reached autonomously here.
pub fn command2_prefix(flags: u32, state: u8, channel_count: u8) -> Command2Prefix {
    if flags & 0x10 != 0 {
        return Command2Prefix::Suppressed;
    }
    if state == 0 && channel_count != 0 {
        return Command2Prefix::VoiceAllocationRequired { channel: 0 };
    }
    Command2Prefix::StreamEffectsRequired {
        state: if state == 0 { 2 } else { state },
    }
}

#[cfg(test)]
mod backing041_tests {
    use super::*;
    #[test]
    fn retired_bytes_move_once_and_unknown_neighbors_do_not_become_zero() {
        let mut a = SoundInitAllocator::new_cleared_native_epoch(SoundAllocatorState {
            min: 0,
            max: 0x200000,
            cursor: 0x9579C,
        });
        let before = a.checkpoint();
        let p = a.allocate_aligned(4);
        assert_eq!(a.take_allocation_byte(p), Some(0));
        assert_eq!(a.take_allocation_byte(p), None);
        a.retain_retired_payload(p, [Some(0xA5), None, Some(0x5A), Some(0xFF)]);
        a.rollback(before);
        assert_eq!(a.allocate_aligned(4), p);
        assert!(!a.allocation_was_cleared(p, 4));
        assert_eq!(
            (0..4)
                .map(|n| a.take_allocation_byte(p + n))
                .collect::<Vec<_>>(),
            vec![Some(0xA5), None, Some(0x5A), Some(0xFF)]
        );
        assert_eq!(a.take_allocation_byte(p), None);
        a.rollback(before);
        a.allocate_aligned(4);
        assert_eq!(a.take_allocation_byte(p), None);
    }
    #[test]
    fn an_intervening_allocation_replaces_retired_bytes_without_stale_fallback() {
        let mut a = SoundInitAllocator::new(SoundAllocatorState {
            min: 0,
            max: 0x200000,
            cursor: 0x10000,
        });
        let before = a.checkpoint();
        let p = a.allocate_aligned(8);
        a.retain_retired_payload(p, [Some(99); 8]);
        a.rollback(before);
        a.allocate_aligned(4);
        a.allocate_aligned(4);
        assert_eq!(a.take_allocation_byte(p + 4), Some(99));
        a.rollback(before);
        a.allocate_aligned(8);
        assert_eq!(a.take_allocation_byte(p), None);
        assert_eq!(a.take_allocation_byte(p + 4), None);
    }
}
