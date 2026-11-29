//! Explicit native component for the stream-slot constructor `4FFD4..50100`.
//!
//! The caller supplies the context guest base, slot count, mutable partial state and allocation
//! services. Guest addresses are compatibility identities only. This module neither interprets
//! guest RAM nor implements the `4C6BC` backend allocator, `50104`, hardware or natural startup.

use std::fmt;

use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};

/// Original size of one stream slot.
pub const STREAM_SLOT_BYTES: u32 = 0x68;
/// Number of words in one stream slot.
pub const STREAM_SLOT_WORDS: usize = STREAM_SLOT_BYTES as usize / 4;
/// Host-side bound preventing an untrusted count from causing catastrophic allocation.
pub const MAX_STREAM_SLOTS: u32 = 4096;
/// Guest descriptor argument passed to the external `4C6BC` service.
pub const SPU_ALLOCATOR_DESCRIPTOR: u32 = 0x0007_D918;

/// Computes the original wrapping byte request at `4FFFC..50010`.
pub const fn stream_array_request_bytes(count: u32) -> u32 {
    count.wrapping_mul(STREAM_SLOT_BYTES)
}

/// One partially known caller-owned stream slot.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StreamSlot {
    words: [Option<u32>; STREAM_SLOT_WORDS],
}

impl StreamSlot {
    /// Creates a slot with no known bytes; construction does not zero the whole payload.
    pub const fn unknown() -> Self {
        Self {
            words: [None; STREAM_SLOT_WORDS],
        }
    }

    /// Returns all 26 words, preserving the distinction between zero and unknown.
    pub const fn words(&self) -> &[Option<u32>; STREAM_SLOT_WORDS] {
        &self.words
    }

    /// Reads one word-aligned word inside the 104-byte slot.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, StreamInitHostError> {
        let index = word_index(offset)?;
        self.words
            .get(index)
            .copied()
            .ok_or(StreamInitHostError::InvalidSlotOffset { offset })
    }
}

/// Mutable partial state modified by the source constructor.
///
/// This owner is deliberately not `Clone`. Its payload can be moved into a larger context owner
/// after construction without maintaining a second mutable slot store.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StreamInitState {
    context_98: Option<u32>,
    slots: Vec<StreamSlot>,
    started: bool,
}

impl Default for StreamInitState {
    fn default() -> Self {
        Self::new()
    }
}

impl StreamInitState {
    /// Creates unknown context `+0x98` and empty host slot storage.
    pub const fn new() -> Self {
        Self {
            context_98: None,
            slots: Vec::new(),
            started: false,
        }
    }

    /// Current known context word `+0x98`, or `None` before its first source store.
    pub const fn context_98(&self) -> Option<u32> {
        self.context_98
    }

    /// Partial slot payload allocated after a non-null slot-array result.
    pub fn slots(&self) -> &[StreamSlot] {
        &self.slots
    }

    /// Moves the context word and slot payload into an integrating owner.
    pub fn into_parts(self) -> (Option<u32>, Vec<StreamSlot>) {
        (self.context_98, self.slots)
    }

    /// Executes the bounded source function against this state and explicit services.
    pub fn construct<S>(
        &mut self,
        context_guest_base: u32,
        count: u32,
        service: &mut S,
    ) -> Result<StreamInitReport, StreamInitFailure<S::Error>>
    where
        S: StreamInitService,
    {
        self.construct_observed(context_guest_base, count, service, |_| {})
    }

    /// Executes the same constructor and reports every completed store before the next call.
    /// This observer can share a diagnostic journal with the allocator and SPU service observers.
    pub fn construct_observed<S: StreamInitService>(
        &mut self,
        context_guest_base: u32,
        count: u32,
        service: &mut S,
        mut observe: impl FnMut(StreamStore),
    ) -> Result<StreamInitReport, StreamInitFailure<S::Error>> {
        if self.started {
            return Err(StreamInitFailure::without_prefix(
                StreamInitError::AlreadyStarted,
            ));
        }
        let host_count = match host_count(count) {
            Ok(value) => value,
            Err(error) => return Err(StreamInitFailure::without_prefix(error)),
        };
        let store_capacity = host_count
            .checked_mul(7)
            .and_then(|value| value.checked_add(2))
            .ok_or_else(|| {
                StreamInitFailure::without_prefix(StreamInitError::HostSizeOverflow {
                    what: "stream store prefix",
                })
            })?;
        let mut stores = Vec::new();
        if stores.try_reserve_exact(store_capacity).is_err() {
            return Err(StreamInitFailure::without_prefix(
                StreamInitError::HostAllocation {
                    what: "stream store prefix",
                },
            ));
        }
        self.started = true;
        let mut completed_slots = 0_u32;
        if let Err(error) = write_context(
            self,
            &mut stores,
            context_guest_base,
            0x0004_FFF8,
            0,
            &mut observe,
        ) {
            return Err(StreamInitFailure::host(error, completed_slots, stores));
        }
        if count == 0 {
            return Ok(StreamInitReport {
                completed_slots,
                outcome: StreamInitOutcome::AllComplete,
                stores,
            });
        }

        let requested_bytes = stream_array_request_bytes(count);
        let array = match service.allocate_107ec(requested_bytes) {
            Ok(value) => value,
            Err(source) => {
                return Err(StreamInitFailure::service(
                    StreamInitStage::SlotArray,
                    source,
                    completed_slots,
                    stores,
                ));
            }
        };
        if let Err(error) = write_context(
            self,
            &mut stores,
            context_guest_base,
            0x0005_001C,
            array,
            &mut observe,
        ) {
            return Err(StreamInitFailure::host(error, completed_slots, stores));
        }
        if array == 0 {
            return Ok(null_report(
                StreamInitStage::SlotArray,
                completed_slots,
                stores,
            ));
        }
        if self.slots.try_reserve_exact(host_count).is_err() {
            return Err(StreamInitFailure::host(
                StreamInitError::HostAllocation {
                    what: "stream slot storage",
                },
                completed_slots,
                stores,
            ));
        }
        self.slots.resize_with(host_count, StreamSlot::unknown);

        let mut slot_offset = 0_u32;
        for (native_index, slot) in self.slots.iter_mut().enumerate() {
            let index = match u32::try_from(native_index) {
                Ok(value) => value,
                Err(_) => {
                    return Err(StreamInitFailure::host(
                        StreamInitError::HostSizeOverflow {
                            what: "stream index",
                        },
                        completed_slots,
                        stores,
                    ));
                }
            };
            let slot_base = array.wrapping_add(slot_offset);
            let initial_stores = [
                (0x0005_0044, 0x04, index),
                (0x0005_0054, 0x08, 0),
                (0x0005_0064, 0x00, 0),
                (0x0005_0074, 0x4C, 0x8000),
                (0x0005_0088, 0x50, 0x4000),
            ];
            for (pc, offset, value) in initial_stores {
                if let Err(error) = write_slot(
                    slot,
                    &mut stores,
                    slot_base,
                    pc,
                    offset,
                    value,
                    &mut observe,
                ) {
                    return Err(StreamInitFailure::host(error, completed_slots, stores));
                }
            }

            let cpu = match service.allocate_1086c(0x8000, 0x40) {
                Ok(value) => value,
                Err(source) => {
                    return Err(StreamInitFailure::service(
                        StreamInitStage::CpuBuffer { slot: index },
                        source,
                        completed_slots,
                        stores,
                    ));
                }
            };
            if cpu == 0 {
                return Ok(null_report(
                    StreamInitStage::CpuBuffer { slot: index },
                    completed_slots,
                    stores,
                ));
            }
            if let Err(error) = write_slot(
                slot,
                &mut stores,
                slot_base,
                0x0005_00B4,
                0x54,
                cpu,
                &mut observe,
            ) {
                return Err(StreamInitFailure::host(error, completed_slots, stores));
            }

            let spu = match service.allocate_4c6bc(SPU_ALLOCATOR_DESCRIPTOR, 0x8000) {
                Ok(value) => value,
                Err(source) => {
                    return Err(StreamInitFailure::service(
                        StreamInitStage::SpuBuffer { slot: index },
                        source,
                        completed_slots,
                        stores,
                    ));
                }
            };
            if spu == 0 {
                return Ok(null_report(
                    StreamInitStage::SpuBuffer { slot: index },
                    completed_slots,
                    stores,
                ));
            }
            if let Err(error) = write_slot(
                slot,
                &mut stores,
                slot_base,
                0x0005_00D8,
                0x58,
                spu,
                &mut observe,
            ) {
                return Err(StreamInitFailure::host(error, completed_slots, stores));
            }
            completed_slots = completed_slots.wrapping_add(1);
            slot_offset = slot_offset.wrapping_add(STREAM_SLOT_BYTES);
        }
        Ok(StreamInitReport {
            completed_slots,
            outcome: StreamInitOutcome::AllComplete,
            stores,
        })
    }
}

/// Allocation calls needed by the bounded constructor.
///
/// No method receives the context or mutable slot state: the source reloads its global context,
/// but this explicit component does not claim that an allocation service can mutate that global.
pub trait StreamInitService {
    /// Service-specific failure retained in the construction error.
    type Error;

    /// Calls the original `107EC` four-byte-aligned slot-array allocation boundary.
    fn allocate_107ec(&mut self, bytes: u32) -> Result<u32, Self::Error>;
    /// Calls `1086C` with the original size and alignment arguments.
    fn allocate_1086c(&mut self, bytes: u32, alignment: u32) -> Result<u32, Self::Error>;
    /// Calls the external `4C6BC` boundary without inventing its backend semantics.
    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error>;
}

/// Explicit fallible owner of the external `4C6BC` allocation behavior.
pub trait StreamSpuAllocator {
    /// Backend service failure.
    type Error;

    /// Handles the exact original arguments or returns a typed failure.
    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error>;
}

/// Adapter using the existing sound cursor owner for `107EC` and `1086C`.
///
/// The two mutable owners are borrowed, never cloned or aliased in the constructed state.
pub struct SoundInitStreamService<'a, S>
where
    S: StreamSpuAllocator,
{
    allocator: &'a mut SoundInitAllocator,
    spu: &'a mut S,
    observe: Option<&'a mut dyn FnMut(SoundAllocatorEvent)>,
}

impl<'a, S> SoundInitStreamService<'a, S>
where
    S: StreamSpuAllocator,
{
    /// Borrows the existing cursor owner and explicit external SPU service.
    pub fn new(allocator: &'a mut SoundInitAllocator, spu: &'a mut S) -> Self {
        Self {
            allocator,
            spu,
            observe: None,
        }
    }

    /// Borrows an allocator observer that runs immediately after each real cursor store.
    pub fn new_observed(
        allocator: &'a mut SoundInitAllocator,
        spu: &'a mut S,
        observe: &'a mut dyn FnMut(SoundAllocatorEvent),
    ) -> Self {
        Self {
            allocator,
            spu,
            observe: Some(observe),
        }
    }

    fn allocate_observed(&mut self, bytes: u32, call_pc: u32) -> u32 {
        self.allocator
            .allocate_aligned_observed(bytes, call_pc, &mut |event| {
                if let Some(observe) = self.observe.as_mut() {
                    observe(event);
                }
            })
    }
}

/// Adapter-only failures; original null pointers remain normal constructor outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundInitStreamServiceError<E> {
    /// The existing four-byte allocator cannot exactly represent this `1086C` alignment.
    UnsupportedAlignment {
        /// Rejected zero or non-four-byte-multiple alignment.
        alignment: u32,
    },
    /// Failure returned by the explicit `4C6BC` owner.
    Spu(E),
}

impl<S> StreamInitService for SoundInitStreamService<'_, S>
where
    S: StreamSpuAllocator,
{
    type Error = SoundInitStreamServiceError<S::Error>;

    fn allocate_107ec(&mut self, bytes: u32) -> Result<u32, Self::Error> {
        Ok(self.allocate_observed(bytes, 0x5000C))
    }

    fn allocate_1086c(&mut self, bytes: u32, alignment: u32) -> Result<u32, Self::Error> {
        if alignment == 0 || alignment & 3 != 0 {
            return Err(SoundInitStreamServiceError::UnsupportedAlignment { alignment });
        }
        let aligned_bytes = bytes.wrapping_add(3) & !3;
        let old_cursor = self.allocate_observed(aligned_bytes.wrapping_add(alignment), 0x50084);
        Ok(old_cursor
            .wrapping_add(alignment)
            .wrapping_sub(old_cursor % alignment))
    }

    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
        self.spu
            .allocate_4c6bc(descriptor, bytes)
            .map_err(SoundInitStreamServiceError::Spu)
    }
}

/// One completed original word store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StreamStore {
    /// Original storing instruction, including branch/jump delay slots.
    pub pc: u32,
    /// Wrapping guest compatibility address, not a native pointer.
    pub address: u32,
    /// Width in bytes; every reached store in this function is one word.
    pub width: u8,
    /// Complete stored word.
    pub value: u32,
}

/// Allocation stage associated with an original null return or typed service failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamInitStage {
    /// Slot-array `107EC` call at `5000C`.
    SlotArray,
    /// Per-slot CPU `1086C` call at `50084`.
    CpuBuffer {
        /// Zero-based source slot index.
        slot: u32,
    },
    /// Per-slot external `4C6BC` call at `500B0`.
    SpuBuffer {
        /// Zero-based source slot index.
        slot: u32,
    },
}

/// Normal terminal branch of the void source function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamInitOutcome {
    /// Every requested slot completed its `+0x58` store, including the count-zero path.
    AllComplete,
    /// An original null result returned early without fabricated initialization.
    EarlyNull(StreamInitStage),
}

/// Successful or normal-null execution with its exact completed-store prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInitReport {
    /// Number of slots that completed their `+0x58` store.
    pub completed_slots: u32,
    /// Normal terminal branch.
    pub outcome: StreamInitOutcome,
    /// Ordered completed stores only; attempted post-failure stores are absent.
    pub stores: Vec<StreamStore>,
}

/// Completed prefix retained inside a typed construction failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInitPrefix {
    /// Number of fully completed slots before the failure.
    pub completed_slots: u32,
    /// Ordered stores completed before the failure.
    pub stores: Vec<StreamStore>,
}

/// Host-input, host-storage or explicit allocation-service failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamInitError<E> {
    /// This state already executed the one-shot source component.
    AlreadyStarted,
    /// Source dereferenced a null context.
    NullContext {
        /// Source store.
        pc: u32,
    },
    /// Source store used an unaligned address.
    MisalignedStore {
        /// Source store.
        pc: u32,
        /// Actual target address.
        address: u32,
    },
    /// Host slot storage exceeds its explicit bound; the wrapping original request is retained.
    CountLimitExceeded {
        /// Rejected source count.
        count: u32,
        /// Maximum accepted host count.
        maximum: u32,
        /// Exact request the original wrapping calculation would have passed to `107EC`.
        requested_bytes: u32,
    },
    /// Host size arithmetic failed.
    HostSizeOverflow {
        /// Value being computed.
        what: &'static str,
    },
    /// Host vector storage could not be reserved.
    HostAllocation {
        /// Storage being reserved.
        what: &'static str,
    },
    /// An internal or requested slot offset is not a word inside the 104-byte record.
    InvalidSlotOffset {
        /// Rejected byte offset.
        offset: u32,
    },
    /// Typed service failure at the named original call.
    Service {
        /// Call whose failure stopped execution.
        stage: StreamInitStage,
        /// Original service error.
        source: E,
    },
}

/// A failure and the exact source prefix completed before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamInitFailure<E> {
    /// Terminal error.
    pub error: StreamInitError<E>,
    /// Stores retained by the caller-owned state.
    pub prefix: StreamInitPrefix,
}

impl<E> StreamInitFailure<E> {
    fn without_prefix(error: StreamInitError<E>) -> Self {
        Self {
            error,
            prefix: StreamInitPrefix {
                completed_slots: 0,
                stores: Vec::new(),
            },
        }
    }

    fn host(error: StreamInitError<E>, completed_slots: u32, stores: Vec<StreamStore>) -> Self {
        Self {
            error,
            prefix: StreamInitPrefix {
                completed_slots,
                stores,
            },
        }
    }

    fn service(
        stage: StreamInitStage,
        source: E,
        completed_slots: u32,
        stores: Vec<StreamStore>,
    ) -> Self {
        Self::host(
            StreamInitError::Service { stage, source },
            completed_slots,
            stores,
        )
    }
}

impl<E> fmt::Display for StreamInitFailure<E>
where
    E: fmt::Display,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.error {
            StreamInitError::AlreadyStarted => f.write_str("stream construction already started"),
            StreamInitError::NullContext { pc } => write!(f, "null stream context at {pc:#x}"),
            StreamInitError::MisalignedStore { pc, address } => {
                write!(f, "misaligned stream store at {pc:#x} to {address:#x}")
            }
            StreamInitError::CountLimitExceeded {
                count,
                maximum,
                requested_bytes,
            } => write!(
                f,
                "stream count {count} exceeds host bound {maximum} (original request {requested_bytes:#x})"
            ),
            StreamInitError::HostSizeOverflow { what } => {
                write!(f, "stream host size overflow: {what}")
            }
            StreamInitError::HostAllocation { what } => {
                write!(f, "stream host allocation failed: {what}")
            }
            StreamInitError::InvalidSlotOffset { offset } => {
                write!(f, "invalid stream slot word offset {offset:#x}")
            }
            StreamInitError::Service { stage, source } => {
                write!(f, "stream allocation failed at {stage:?}: {source}")
            }
        }
    }
}

impl<E> std::error::Error for StreamInitFailure<E> where E: std::error::Error + 'static {}

fn host_count<E>(count: u32) -> Result<usize, StreamInitError<E>> {
    if count > MAX_STREAM_SLOTS {
        return Err(StreamInitError::CountLimitExceeded {
            count,
            maximum: MAX_STREAM_SLOTS,
            requested_bytes: stream_array_request_bytes(count),
        });
    }
    usize::try_from(count).map_err(|_| StreamInitError::HostSizeOverflow {
        what: "stream count",
    })
}

fn word_index<E>(offset: u32) -> Result<usize, StreamInitError<E>> {
    if offset & 3 != 0 || offset >= STREAM_SLOT_BYTES {
        return Err(StreamInitError::InvalidSlotOffset { offset });
    }
    usize::try_from(offset / 4).map_err(|_| StreamInitError::HostSizeOverflow {
        what: "stream word index",
    })
}

fn null_report(
    stage: StreamInitStage,
    completed_slots: u32,
    stores: Vec<StreamStore>,
) -> StreamInitReport {
    StreamInitReport {
        completed_slots,
        outcome: StreamInitOutcome::EarlyNull(stage),
        stores,
    }
}

fn write_context<E>(
    state: &mut StreamInitState,
    stores: &mut Vec<StreamStore>,
    context_guest_base: u32,
    pc: u32,
    value: u32,
    observe: &mut impl FnMut(StreamStore),
) -> Result<(), StreamInitError<E>> {
    if context_guest_base == 0 {
        return Err(StreamInitError::NullContext { pc });
    }
    let address = context_guest_base.wrapping_add(0x98);
    if address & 3 != 0 {
        return Err(StreamInitError::MisalignedStore { pc, address });
    }
    state.context_98 = Some(value);
    let store = StreamStore {
        pc,
        address: context_guest_base.wrapping_add(0x98),
        width: 4,
        value,
    };
    stores.push(store);
    observe(store);
    Ok(())
}

fn write_slot<E>(
    slot: &mut StreamSlot,
    stores: &mut Vec<StreamStore>,
    slot_base: u32,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(StreamStore),
) -> Result<(), StreamInitError<E>> {
    let address = slot_base.wrapping_add(offset);
    if address & 3 != 0 {
        return Err(StreamInitError::MisalignedStore { pc, address });
    }
    let index = word_index(offset)?;
    let word = slot
        .words
        .get_mut(index)
        .ok_or(StreamInitError::InvalidSlotOffset { offset })?;
    *word = Some(value);
    let store = StreamStore {
        pc,
        address: slot_base.wrapping_add(offset),
        width: 4,
        value,
    };
    stores.push(store);
    observe(store);
    Ok(())
}

type StreamInitHostError = StreamInitError<std::convert::Infallible>;
