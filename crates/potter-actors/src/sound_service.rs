//! One native sound owner from resource selection through command and backend completion.
//!
//! The service keeps logical production, voice, stream, commands and owner state together.
//! [`LogicalRecordId`] has an explicit downstream [`VoiceRecordId`] mapping; its logical slot is
//! never an SPU index. Mode-0 construction uses `fn_000511A0`, and command-4 timing is read from
//! the current record after command 2. The integrated path dispatches the record-less zero and
//! full-payload commands 9, 10, 8, 2 and 4 through the producer queue owned by this service. An
//! explicit current block is separate from active storage, including empty-pop retention; retry and
//! command-4 insertion use that same queue. Other opcodes remain queued at a typed frontier. The
//! bounded `5254C`/`52230` scale path uses explicit or constructor-owned table identities and the
//! same live list/queue. [`SoundDriverTable`] owns the three driver slots and separate six-pointer
//! neighbor through explicit initialization epochs; it does not enable a production reaching
//! bridge. Hardware calls are typed requests with host action tokens. No host clock, captured
//! completion tick or audio callback is part of this component.

use std::fmt;

use crate::sound_clock::{
    COMMAND4, Command, Command4TimingInput, Command4Transition, CommandQueue,
    DEFAULT_DISPATCH_BUDGET, DispatchTransition, RecordId, RecordState, RecordTiming, SampleData,
    SampleId, SoundClockError, command4_delay,
};
use crate::sound_init::{
    CallbackNodeId, ClockInit, DriverAllocation, DriverAllocationRequest, DriverConstruction,
    DriverConstructionEvent, DriverConstructionPrefix, DriverInitArgs, OwnedDriverConstruction,
    OwnedDriverConstructionError, OwnedDriverInputs, SampleTable, SelectedSample,
    SoundAllocatorEvent, SoundInitAllocator, SoundInitError, SoundRollbackOutcome,
};
use crate::sound_request::{
    ActiveLogicalCommand, LogicalCommand, LogicalCommandTransition, LogicalDriverSnapshot,
    LogicalRecordId, LogicalRequestOutcome, LogicalSoundRequest, SoundRequestError,
    SoundRequestEvent, SoundRequestProducer,
};
use crate::sound_state::{
    CompletionInput, OwnerState, SoundError, SoundState, StartOutcome, StartTransition,
    StatusInput, StatusTransition, VoiceRecord as OwnerVoiceRecord, complete_record,
};
use crate::sound_stream::{
    Command2Outcome, LoopTarget, SampleDataId, SoundStream, SoundStreamError, StreamContext,
    StreamDriver, StreamNode, StreamOperation, StreamRecord, StreamSample,
};
use crate::sound_voice::{
    SpuStatusRequest, VoiceError, VoiceNode, VoiceNodeId, VoicePool, VoiceRecord, VoiceRecordId,
};

/// Jump-table entry selecting the record-less `4DE54` heartbeat.
pub const COMMAND0: u16 = 0;
/// Original command-2 opcode.
pub const COMMAND2: u16 = 2;
/// Jump-table entry selecting `4E354`.
pub const COMMAND8: u16 = 8;
/// Jump-table entry selecting `4E3F8`.
pub const COMMAND9: u16 = 9;
/// Jump-table entry selecting `4E5AC`.
pub const COMMAND10: u16 = 10;

/// Typed identity of a resource bank supplied by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundResourceId(u32);

impl SoundResourceId {
    /// Creates a resource identity; it is not a guest address.
    pub const fn new(value: u32) -> Self {
        Self(value)
    }

    /// Returns the caller-owned identity value.
    pub const fn value(self) -> u32 {
        self.0
    }
}

/// Original base of the three driver pointers read by wrapper `5254C`.
pub const SCALE_DRIVER_TABLE: u32 = 0x0007_D9F4;
/// Original base of the distinct six-pointer table initialized at `52364..52394`.
pub const SIX_POINTER_TABLE: u32 = 0x0007_DA00;
/// Number of driver slots cleared for 12 bytes at `52430`.
pub const DRIVER_TABLE_SLOTS: usize = 3;
/// Number of neighboring pointers cleared separately for 24 bytes at `52444`.
pub const SIX_POINTER_SLOTS: usize = 6;
/// Allocation and clear size of each six-pointer entry.
pub const SIX_POINTER_ALLOCATION_BYTES: usize = 16;

/// Epoch-bound identity of one nonnull driver-table entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundDriverHandle {
    epoch: u64,
    slot: usize,
    address: u32,
}

impl SoundDriverHandle {
    /// Initialization epoch, not an original clock or guest field.
    pub const fn epoch(self) -> u64 {
        self.epoch
    }

    /// Zero-based index in the three-driver table.
    pub const fn slot(self) -> usize {
        self.slot
    }

    /// Guest driver identity returned by the explicit allocator.
    pub const fn address(self) -> u32 {
        self.address
    }
}

/// Explicit context, callback and clock inputs of bounded `52324` table initialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundDriverTableInput {
    /// Global context presence shared by all three calls to `50840`.
    pub context_ready: bool,
    /// Independent context clock words at each constructor call.
    pub clocks: [ClockInit; DRIVER_TABLE_SLOTS],
    /// Previous callback-list links; no callback history is invented.
    pub previous_callbacks: [Option<CallbackNodeId>; DRIVER_TABLE_SLOTS],
    /// Explicit `4FC7C` returns for driver slots 1 and 2. Slot 0 does not read these values.
    pub mode1_callbacks: [u32; 2],
}

/// Explicit context pointer and scalar inputs of allocator-owned table initialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OwnedSoundDriverTableInput {
    /// Existing context clocks, callback IDs and mode-1 return inputs.
    pub table: SoundDriverTableInput,
    /// Actual context pointer shared by all three owned constructors.
    pub context_address: u32,
}

/// Table construction failure retaining a custom nested constructor's complete typed prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum TableConstructionError<E> {
    /// Table, resource, clear or producer construction failed.
    Table(SoundServiceError),
    /// Actual nested driver construction failed before its table-pointer store.
    Constructor(OwnedDriverConstructionError<E>),
}
impl<E> From<SoundServiceError> for TableConstructionError<E> {
    fn from(error: SoundServiceError) -> Self {
        Self::Table(error)
    }
}
impl<E: fmt::Debug> fmt::Display for TableConstructionError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sound table construction: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for TableConstructionError<E> {}

/// Diagnostic null prefix and its completed rollback, never a working driver handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDriverFailure {
    /// Source-complete typed partial driver.
    pub prefix: Box<DriverConstructionPrefix>,
    /// Rollback outcome, absent only for context/first-allocation null paths.
    pub rollback: Option<SoundRollbackOutcome>,
}

/// One chronological observation of allocator-owned table initialization.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundDriverTableObservation {
    /// Nested constructor event for the selected three-driver slot.
    Driver {
        /// Zero-based driver table slot.
        slot: usize,
        /// Actual constructor or borrowed allocator event.
        event: DriverConstructionEvent,
    },
    /// Borrowed allocator event for one `5236C` six-pointer allocation.
    AllocatorSix(SoundAllocatorEvent),
    /// Table mutation with complete state immediately before and after it.
    Table(Box<SoundDriverTableEvent>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DriverTableSlot {
    allocation: Option<DriverAllocation>,
    producer: Option<SoundRequestProducer>,
    failure: Option<SoundDriverFailure>,
    attached: bool,
}

impl DriverTableSlot {
    const fn empty() -> Self {
        Self {
            allocation: None,
            producer: None,
            failure: None,
            attached: false,
        }
    }

    fn snapshot(&self) -> SoundDriverSlotSnapshot {
        SoundDriverSlotSnapshot {
            private_address: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.construction.private_address()),
            address: self
                .allocation
                .as_ref()
                .map_or(0, |allocation| allocation.driver_address),
            command_address: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.command_address),
            record_address: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.record_address),
            mode: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.construction.mode()),
            record_count: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.construction.record_count()),
            volume_scale: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.construction.volume_scale()),
            minimum_delay: self
                .allocation
                .as_ref()
                .map(|allocation| allocation.construction.minimum_delay()),
            producer_available: self.producer.is_some(),
            attached: self.attached,
        }
    }
}

/// Declared state of one driver slot at a table-event boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundDriverSlotSnapshot {
    /// Actual private payload pointer at driver `+4`; zero if the component did not execute setup.
    pub private_address: Option<u32>,
    /// Stored guest pointer; zero is the original null constructor result.
    pub address: u32,
    /// Guest command-storage allocation identity for a nonnull driver.
    pub command_address: Option<u32>,
    /// Guest record-storage allocation identity for a nonnull driver.
    pub record_address: Option<u32>,
    /// Constructor mode for a nonnull driver.
    pub mode: Option<u32>,
    /// Constructor record count for a nonnull driver.
    pub record_count: Option<u32>,
    /// Constructor scale written at `50990`, before any reaching scale setter.
    pub volume_scale: Option<u32>,
    /// Explicit clock increment copied at `50974`.
    pub minimum_delay: Option<u32>,
    /// Whether the live producer is still in this slot rather than attached to a service.
    pub producer_available: bool,
    /// Whether this slot owns the single currently attached producer.
    pub attached: bool,
}

/// Declared state of one entry in the separate six-pointer table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundSixPointerSnapshot {
    /// Stored guest pointer, including a null allocation result.
    pub address: u32,
    /// Current sixteen payload bytes, initially zero after clear; `None` is unknown storage.
    /// The historical field name is retained for the existing table evidence schema.
    pub cleared_bytes: Option<[u8; SIX_POINTER_ALLOCATION_BYTES]>,
}

/// Complete table/lifetime state used by trace events and component checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDriverTableSnapshot {
    /// Whether initialization has started but stopped before all three slot stores completed.
    /// Such an epoch preserves its diagnostic words but cannot lend a driver handle.
    pub incomplete: bool,
    /// Current host-only initialization epoch.
    pub epoch: u64,
    /// Three driver slots in guest-address order `7D9F4/F8/FC`.
    pub drivers: [SoundDriverSlotSnapshot; DRIVER_TABLE_SLOTS],
    /// Owned null prefixes and rollback outcomes in the same slot order.
    pub failures: [Option<SoundDriverFailure>; DRIVER_TABLE_SLOTS],
    /// Six distinct neighboring pointers in guest-address order starting at `7DA00`.
    pub six_pointers: [SoundSixPointerSnapshot; SIX_POINTER_SLOTS],
    /// Currently attached driver, if any.
    pub attached: Option<SoundDriverHandle>,
}

/// One ordered table operation with complete state on both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDriverTableEvent {
    /// Zero-based order since tracing was enabled.
    pub sequence: usize,
    /// Actual clear, allocation, constructor or store stage.
    pub stage: &'static str,
    /// Source call/store instruction associated with this stage.
    pub pc: u32,
    /// Typed failure after the completed prefix, if any.
    pub error: Option<SoundServiceError>,
    /// State immediately before the stage.
    pub before: SoundDriverTableSnapshot,
    /// State immediately after the stage or typed failure.
    pub after: SoundDriverTableSnapshot,
}

/// Single mutable owner of the three driver slots and their separate six-pointer neighbor.
///
/// A slot owns its live producer until that producer is moved into one [`SoundService`]. It never
/// clones a live list for scale execution. Initialization is a bounded component, not proof of a
/// natural caller handoff or of the remaining `52414`/`52324` allocations and backend effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundDriverTable {
    epoch: u64,
    incomplete: bool,
    drivers: [DriverTableSlot; DRIVER_TABLE_SLOTS],
    six_pointers: [SoundSixPointerSnapshot; SIX_POINTER_SLOTS],
    attached: Option<SoundDriverHandle>,
    trace: bool,
    events: Vec<SoundDriverTableEvent>,
}

fn resource_word_range(offset: u8) -> Result<std::ops::Range<usize>, SoundServiceError> {
    if offset > 12 || offset & 3 != 0 {
        return Err(SoundServiceError::InvalidConfig(
            "sound resource word must be aligned within sixteen bytes",
        ));
    }
    let start = usize::from(offset);
    Ok(start..start.saturating_add(4))
}

impl Default for SoundDriverTable {
    fn default() -> Self {
        Self::new()
    }
}

impl SoundDriverTable {
    /// Creates an all-null epoch-zero table without presuming that original initialization ran.
    pub fn new() -> Self {
        Self {
            epoch: 0,
            incomplete: false,
            drivers: std::array::from_fn(|_| DriverTableSlot::empty()),
            six_pointers: [SoundSixPointerSnapshot {
                address: 0,
                cleared_bytes: None,
            }; SIX_POINTER_SLOTS],
            attached: None,
            trace: false,
            events: Vec::new(),
        }
    }

    /// Current initialization epoch.
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// Complete declared table state.
    pub fn snapshot(&self) -> SoundDriverTableSnapshot {
        SoundDriverTableSnapshot {
            incomplete: self.incomplete,
            epoch: self.epoch,
            drivers: self.drivers.clone().map(|slot| slot.snapshot()),
            failures: self.drivers.clone().map(|slot| slot.failure.clone()),
            six_pointers: self.six_pointers,
            attached: self.attached,
        }
    }

    /// Enables event capture without changing table contents or timing.
    pub fn enable_trace(&mut self) {
        self.trace = true;
        self.events.clear();
    }

    /// Ordered events since tracing was enabled, including reinitialization epochs.
    pub fn events(&self) -> &[SoundDriverTableEvent] {
        &self.events
    }

    /// Raw three-word input used by wrapper `5254C`; the neighboring six pointers are excluded.
    pub fn guest_words(&self) -> [u32; DRIVER_TABLE_SLOTS] {
        self.drivers.clone().map(|slot| {
            slot.allocation
                .as_ref()
                .map_or(0, |allocation| allocation.driver_address)
        })
    }

    /// Returns the current nonnull handle for a slot, or `None` for a null constructor result.
    pub fn handle(&self, slot: usize) -> Result<Option<SoundDriverHandle>, SoundServiceError> {
        if self.incomplete {
            return Err(SoundServiceError::DriverTableInitializationIncomplete);
        }
        let current = self
            .drivers
            .get(slot)
            .ok_or(SoundServiceError::InvalidConfig(
                "driver table slot outside three slots",
            ))?;
        Ok(current
            .allocation
            .as_ref()
            .map(|allocation| SoundDriverHandle {
                epoch: self.epoch,
                slot,
                address: allocation.driver_address,
            }))
    }

    /// Returns immutable construction fields after validating epoch, slot and driver identity.
    pub fn construction(
        &self,
        handle: SoundDriverHandle,
    ) -> Result<&DriverConstruction, SoundServiceError> {
        self.resolve(handle)?
            .allocation
            .as_ref()
            .map(|allocation| &allocation.construction)
            .ok_or(SoundServiceError::StaleDriver {
                handle,
                current_epoch: self.epoch,
            })
    }

    /// Returns the slot-owned live producer, if it has not been attached to a service.
    pub fn producer(
        &self,
        handle: SoundDriverHandle,
    ) -> Result<&SoundRequestProducer, SoundServiceError> {
        self.resolve(handle)?
            .producer
            .as_ref()
            .ok_or(SoundServiceError::DriverTableAttached { handle })
    }

    /// Borrows a table-owned producer and its actual construction layout by table slot.
    /// No copied producer or caller-supplied guest address participates in this lookup.
    /// A null original constructor result remains `None`; incomplete epochs are errors.
    pub fn producer_for_slot_mut(
        &mut self,
        slot: usize,
    ) -> Result<
        Option<(
            crate::sound_request::LogicalGroupLayout,
            &mut SoundRequestProducer,
        )>,
        SoundServiceError,
    > {
        let Some(handle) = self.handle(slot)? else {
            return Ok(None);
        };
        let slot = self
            .drivers
            .get_mut(slot)
            .ok_or(SoundServiceError::InvalidConfig(
                "driver table slot outside three slots",
            ))?;
        let allocation = slot
            .allocation
            .as_ref()
            .ok_or(SoundServiceError::StaleDriver {
                handle,
                current_epoch: self.epoch,
            })?;
        let layout = crate::sound_request::LogicalGroupLayout {
            driver_address: allocation.driver_address,
            record_array_address: allocation.record_address,
        };
        let producer = slot
            .producer
            .as_mut()
            .ok_or(SoundServiceError::DriverTableAttached { handle })?;
        Ok(Some((layout, producer)))
    }

    /// Reads a pointer from the six-entry resource table owned by this initialization epoch.
    pub fn resource_address(&self, slot: usize) -> Result<u32, SoundServiceError> {
        if self.incomplete {
            return Err(SoundServiceError::DriverTableInitializationIncomplete);
        }
        self.six_pointers
            .get(slot)
            .map(|entry| entry.address)
            .ok_or(SoundServiceError::InvalidConfig(
                "sound resource slot outside six entries",
            ))
    }

    /// Reads a source-written word in one nonnull, initialized 16-byte resource record.
    pub fn resource_word(&self, slot: usize, offset: u8) -> Result<u32, SoundServiceError> {
        if self.resource_address(slot)? == 0 {
            return Err(SoundServiceError::InvalidConfig(
                "null sound resource record",
            ));
        }
        let range = resource_word_range(offset)?;
        let bytes = self
            .six_pointers
            .get(slot)
            .and_then(|entry| entry.cleared_bytes.as_ref())
            .ok_or(SoundServiceError::InvalidConfig(
                "sound resource record has no reaching clear",
            ))?;
        let word = bytes
            .get(range)
            .and_then(|word| <[u8; 4]>::try_from(word).ok())
            .ok_or(SoundServiceError::InvalidConfig(
                "sound resource word outside payload",
            ))?;
        Ok(u32::from_le_bytes(word))
    }

    /// Applies a loader word store to the same six-entry resource payload used by consumers.
    /// Returns its wrapping compatibility address after mutation; callers observe completion then.
    pub fn write_resource_word(
        &mut self,
        slot: usize,
        offset: u8,
        value: u32,
    ) -> Result<u32, SoundServiceError> {
        let address = self.resource_address(slot)?;
        if address == 0 {
            return Err(SoundServiceError::InvalidConfig(
                "null sound resource record",
            ));
        }
        let range = resource_word_range(offset)?;
        let bytes = self
            .six_pointers
            .get_mut(slot)
            .and_then(|entry| entry.cleared_bytes.as_mut())
            .ok_or(SoundServiceError::InvalidConfig(
                "sound resource record has no reaching clear",
            ))?;
        let word = bytes
            .get_mut(range)
            .ok_or(SoundServiceError::InvalidConfig(
                "sound resource word outside payload",
            ))?;
        word.copy_from_slice(&value.to_le_bytes());
        Ok(address.wrapping_add(u32::from(offset)))
    }

    /// Runs the bounded clear/allocation/constructor/store sequence in original order.
    ///
    /// Absent context and a null first driver allocation store null and continue. Later allocation
    /// failures and zero mode-1 returns stop before the unported allocator rollback. A failed clear
    /// callback declares no completed clear; guest table words change only after its success.
    /// Every completed table write is preserved, while incomplete epochs cannot lend handles.
    /// The allocator
    /// also serves `5236C`; its `call_pc` distinguishes the six 16-byte requests from `50840`.
    pub fn initialize<A, C>(
        &mut self,
        input: SoundDriverTableInput,
        allocator: &mut A,
        clear: &mut C,
    ) -> Result<(), SoundServiceError>
    where
        A: FnMut(DriverAllocationRequest) -> u32,
        C: FnMut(u32, usize) -> Result<(), SoundInitError>,
    {
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or(SoundServiceError::DriverTableEpochExhausted)?;
        let before = self.trace.then(|| self.snapshot());
        self.epoch = epoch;
        self.incomplete = true;
        if let Some(before) = before {
            self.push_event("reinit", 0x0005_2414, None, before);
        }
        self.stage("clear_drivers", 0x0005_2430, |table| {
            clear(SCALE_DRIVER_TABLE, 12)?;
            table.drivers = std::array::from_fn(|_| DriverTableSlot::empty());
            table.attached = None;
            Ok(())
        })?;
        self.stage("clear_six_pointers", 0x0005_2444, |table| {
            clear(SIX_POINTER_TABLE, 24)?;
            table.six_pointers = [SoundSixPointerSnapshot {
                address: 0,
                cleared_bytes: None,
            }; SIX_POINTER_SLOTS];
            Ok(())
        })?;

        for index in 0..SIX_POINTER_SLOTS {
            self.stage("six_pointer_store", 0x0005_2374, |table| {
                let address = allocator(DriverAllocationRequest {
                    call_pc: 0x0005_236C,
                    bytes: 16,
                });
                let slot =
                    table
                        .six_pointers
                        .get_mut(index)
                        .ok_or(SoundServiceError::InvalidConfig(
                            "six-pointer slot escaped storage",
                        ))?;
                slot.address = address;
                slot.cleared_bytes = None;
                Ok(())
            })?;
            self.stage("six_pointer_clear", 0x0005_2380, |table| {
                let address = table
                    .six_pointers
                    .get(index)
                    .ok_or(SoundServiceError::InvalidConfig(
                        "six-pointer clear escaped storage",
                    ))?
                    .address;
                clear(address, SIX_POINTER_ALLOCATION_BYTES)?;
                if address != 0 {
                    let slot = table.six_pointers.get_mut(index).ok_or(
                        SoundServiceError::InvalidConfig("six-pointer clear escaped storage"),
                    )?;
                    slot.cleared_bytes = Some([0; SIX_POINTER_ALLOCATION_BYTES]);
                }
                Ok(())
            })?;
        }

        for (index, (mode, record_count, constructor_pc, store_pc)) in [
            (0, 128, 0x0005_23A8, 0x0005_23B4),
            (1, 32, 0x0005_23C4, 0x0005_23D0),
            (1, 16, 0x0005_23DC, 0x0005_23E4),
        ]
        .into_iter()
        .enumerate()
        {
            let mut constructed = None;
            self.stage("driver_constructor", constructor_pc, |table| {
                let clock = *input
                    .clocks
                    .get(index)
                    .ok_or(SoundServiceError::InvalidConfig(
                        "driver clock escaped three slots",
                    ))?;
                let previous_callback = *input.previous_callbacks.get(index).ok_or(
                    SoundServiceError::InvalidConfig("driver callback escaped three slots"),
                )?;
                let mode1_callback = if index == 0 {
                    0
                } else {
                    let callback_index =
                        index
                            .checked_sub(1)
                            .ok_or(SoundServiceError::InvalidConfig(
                                "mode-1 callback index underflow",
                            ))?;
                    *input.mode1_callbacks.get(callback_index).ok_or(
                        SoundServiceError::InvalidConfig("mode-1 callback escaped two slots"),
                    )?
                };
                let args = DriverInitArgs {
                    mode,
                    record_count,
                    context_ready: input.context_ready,
                    clock,
                    previous_callback,
                    mode1_callback,
                };
                let Some(allocation) = DriverConstruction::allocate(args, allocator)? else {
                    return Ok(());
                };
                let count = usize::try_from(record_count).map_err(|_| {
                    SoundServiceError::InvalidConfig("driver record count does not fit host")
                })?;
                let producer = SoundRequestProducer::fresh_for_table(
                    count,
                    mode,
                    input.context_ready,
                    table.epoch,
                )?;
                constructed = Some((allocation, producer));
                Ok(())
            })?;
            self.stage("driver_store", store_pc, |table| {
                let slot = table
                    .drivers
                    .get_mut(index)
                    .ok_or(SoundServiceError::InvalidConfig(
                        "driver store escaped three slots",
                    ))?;
                if let Some((allocation, producer)) = constructed.take() {
                    slot.allocation = Some(allocation);
                    slot.producer = Some(producer);
                }
                if index == 2 {
                    table.incomplete = false;
                }
                Ok(())
            })?;
        }
        Ok(())
    }

    /// Runs owned table initialization with one borrowed allocator and a silent observer.
    pub fn initialize_owned<C>(
        &mut self,
        input: OwnedSoundDriverTableInput,
        allocator: &mut SoundInitAllocator,
        clear: &mut C,
    ) -> Result<(), SoundServiceError>
    where
        C: FnMut(u32, usize) -> Result<(), SoundInitError>,
    {
        self.initialize_owned_observed(input, allocator, clear, &mut |_| {})
    }

    /// Runs six allocations and three owned constructors in one chronological observation stream.
    pub fn initialize_owned_observed<C, F>(
        &mut self,
        input: OwnedSoundDriverTableInput,
        allocator: &mut SoundInitAllocator,
        clear: &mut C,
        observer: &mut F,
    ) -> Result<(), SoundServiceError>
    where
        C: FnMut(u32, usize) -> Result<(), SoundInitError>,
        F: FnMut(SoundDriverTableObservation),
    {
        self.initialize_owned_using_inner(
            input,
            allocator,
            clear,
            &mut |input, allocator, observe| {
                DriverConstruction::allocate_owned_observed(input, allocator, &mut |event| {
                    observe(event)
                })
            },
            observer,
            &mut |_, error| SoundServiceError::OwnedDriver(error.clone()),
        )
        .map_err(|error| match error {
            TableConstructionError::Table(error) => error,
            TableConstructionError::Constructor(error) => SoundServiceError::OwnedDriver(error),
        })
    }

    /// Runs table allocation using an actual nested driver constructor on the same CPU owner.
    /// A service failure retains the generic constructor error and leaves this table incomplete;
    /// its pointer store and following constructors do not run.
    pub fn initialize_owned_using_observed<C, F, M, E>(
        &mut self,
        input: OwnedSoundDriverTableInput,
        allocator: &mut SoundInitAllocator,
        clear: &mut C,
        construct: &mut M,
        observer: &mut F,
    ) -> Result<(), TableConstructionError<E>>
    where
        C: FnMut(u32, usize) -> Result<(), SoundInitError>,
        F: FnMut(SoundDriverTableObservation),
        M: FnMut(
            OwnedDriverInputs,
            &mut SoundInitAllocator,
            &mut dyn FnMut(DriverConstructionEvent),
        ) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError<E>>,
    {
        self.initialize_owned_using_inner(
            input,
            allocator,
            clear,
            construct,
            observer,
            &mut |pc, _| SoundServiceError::ConstructorService { pc },
        )
    }

    fn initialize_owned_using_inner<C, F, M, E, G>(
        &mut self,
        input: OwnedSoundDriverTableInput,
        allocator: &mut SoundInitAllocator,
        clear: &mut C,
        construct: &mut M,
        observer: &mut F,
        map_constructor_error: &mut G,
    ) -> Result<(), TableConstructionError<E>>
    where
        C: FnMut(u32, usize) -> Result<(), SoundInitError>,
        F: FnMut(SoundDriverTableObservation),
        M: FnMut(
            OwnedDriverInputs,
            &mut SoundInitAllocator,
            &mut dyn FnMut(DriverConstructionEvent),
        ) -> Result<OwnedDriverConstruction, OwnedDriverConstructionError<E>>,
        G: FnMut(u32, &OwnedDriverConstructionError<E>) -> SoundServiceError,
    {
        let mut sequence = 0;
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or(SoundServiceError::DriverTableEpochExhausted)?;
        let before = self.snapshot();
        self.epoch = epoch;
        self.incomplete = true;
        self.observe_owned_stage("reinit", 0x0005_2414, None, before, observer, &mut sequence);
        self.owned_stage(
            "clear_drivers",
            0x0005_2430,
            observer,
            &mut sequence,
            |table, _| {
                clear(SCALE_DRIVER_TABLE, 12)?;
                table.drivers = std::array::from_fn(|_| DriverTableSlot::empty());
                table.attached = None;
                Ok(())
            },
        )?;
        self.owned_stage(
            "clear_six_pointers",
            0x0005_2444,
            observer,
            &mut sequence,
            |table, _| {
                clear(SIX_POINTER_TABLE, 24)?;
                table.six_pointers = [SoundSixPointerSnapshot {
                    address: 0,
                    cleared_bytes: None,
                }; SIX_POINTER_SLOTS];
                Ok(())
            },
        )?;

        for index in 0..SIX_POINTER_SLOTS {
            self.owned_stage(
                "six_pointer_store",
                0x0005_2374,
                observer,
                &mut sequence,
                |table, observer| {
                    let address =
                        allocator.allocate_aligned_observed(16, 0x0005_236C, &mut |event| {
                            observer(SoundDriverTableObservation::AllocatorSix(event));
                        });
                    let slot = table.six_pointers.get_mut(index).ok_or(
                        SoundServiceError::InvalidConfig("six-pointer slot escaped storage"),
                    )?;
                    slot.address = address;
                    slot.cleared_bytes = None;
                    Ok(())
                },
            )?;
            self.owned_stage(
                "six_pointer_clear",
                0x0005_2380,
                observer,
                &mut sequence,
                |table, _| {
                    let address = table
                        .six_pointers
                        .get(index)
                        .ok_or(SoundServiceError::InvalidConfig(
                            "six-pointer clear escaped storage",
                        ))?
                        .address;
                    clear(address, SIX_POINTER_ALLOCATION_BYTES)?;
                    if address != 0 {
                        let slot = table.six_pointers.get_mut(index).ok_or(
                            SoundServiceError::InvalidConfig("six-pointer clear escaped storage"),
                        )?;
                        slot.cleared_bytes = Some([0; SIX_POINTER_ALLOCATION_BYTES]);
                    }
                    Ok(())
                },
            )?;
        }

        for (index, (mode, record_count, constructor_pc, store_pc)) in [
            (0, 128, 0x0005_23A8, 0x0005_23B4),
            (1, 32, 0x0005_23C4, 0x0005_23D0),
            (1, 16, 0x0005_23DC, 0x0005_23E4),
        ]
        .into_iter()
        .enumerate()
        {
            let mut constructed = None;
            let mut failed = None;
            let mut constructor_error = None;
            let stage_result = self.owned_stage(
                "driver_constructor",
                constructor_pc,
                observer,
                &mut sequence,
                |table, observer| {
                    let clock =
                        *input
                            .table
                            .clocks
                            .get(index)
                            .ok_or(SoundServiceError::InvalidConfig(
                                "driver clock escaped three slots",
                            ))?;
                    let previous_callback = *input.table.previous_callbacks.get(index).ok_or(
                        SoundServiceError::InvalidConfig("driver callback escaped three slots"),
                    )?;
                    let mode1_callback = if index == 0 {
                        0
                    } else {
                        let callback_index =
                            index
                                .checked_sub(1)
                                .ok_or(SoundServiceError::InvalidConfig(
                                    "mode-1 callback index underflow",
                                ))?;
                        *input.table.mode1_callbacks.get(callback_index).ok_or(
                            SoundServiceError::InvalidConfig("mode-1 callback escaped two slots"),
                        )?
                    };
                    let args = DriverInitArgs {
                        mode,
                        record_count,
                        context_ready: input.table.context_ready,
                        clock,
                        previous_callback,
                        mode1_callback,
                    };
                    let outcome = construct(
                        OwnedDriverInputs {
                            args,
                            context_address: input.context_address,
                        },
                        allocator,
                        &mut |event| {
                            observer(SoundDriverTableObservation::Driver { slot: index, event });
                        },
                    );
                    let outcome = match outcome {
                        Ok(outcome) => outcome,
                        Err(error) => {
                            let journal_error = map_constructor_error(constructor_pc, &error);
                            constructor_error = Some(error);
                            return Err(journal_error);
                        }
                    };
                    match outcome {
                        OwnedDriverConstruction::Complete(allocation) => {
                            let count = usize::try_from(record_count).map_err(|_| {
                                SoundServiceError::InvalidConfig(
                                    "driver record count does not fit host",
                                )
                            })?;
                            let producer = SoundRequestProducer::fresh_for_table(
                                count,
                                mode,
                                input.table.context_ready,
                                table.epoch,
                            )?;
                            constructed = Some((allocation, producer));
                        }
                        OwnedDriverConstruction::Null(null) => {
                            failed = Some(SoundDriverFailure {
                                prefix: null.prefix,
                                rollback: null.rollback,
                            });
                        }
                    }
                    Ok(())
                },
            );
            if let Some(error) = constructor_error {
                return Err(TableConstructionError::Constructor(error));
            }
            stage_result?;
            self.owned_stage(
                "driver_store",
                store_pc,
                observer,
                &mut sequence,
                |table, _| {
                    let slot =
                        table
                            .drivers
                            .get_mut(index)
                            .ok_or(SoundServiceError::InvalidConfig(
                                "driver store escaped three slots",
                            ))?;
                    if let Some((allocation, producer)) = constructed.take() {
                        slot.allocation = Some(allocation);
                        slot.producer = Some(producer);
                    }
                    slot.failure = failed.take();
                    if index == 2 {
                        table.incomplete = false;
                    }
                    Ok(())
                },
            )?;
        }
        Ok(())
    }

    fn owned_stage<F, O>(
        &mut self,
        stage: &'static str,
        pc: u32,
        observer: &mut O,
        sequence: &mut usize,
        operation: F,
    ) -> Result<(), SoundServiceError>
    where
        F: FnOnce(&mut Self, &mut O) -> Result<(), SoundServiceError>,
        O: FnMut(SoundDriverTableObservation),
    {
        let before = self.snapshot();
        let result = operation(self, observer);
        self.observe_owned_stage(
            stage,
            pc,
            result.as_ref().err().cloned(),
            before,
            observer,
            sequence,
        );
        result
    }

    fn observe_owned_stage<O>(
        &mut self,
        stage: &'static str,
        pc: u32,
        error: Option<SoundServiceError>,
        before: SoundDriverTableSnapshot,
        observer: &mut O,
        sequence: &mut usize,
    ) where
        O: FnMut(SoundDriverTableObservation),
    {
        let event = SoundDriverTableEvent {
            sequence: *sequence,
            stage,
            pc,
            error,
            before,
            after: self.snapshot(),
        };
        *sequence = sequence.saturating_add(1);
        if self.trace {
            self.events.push(event.clone());
        }
        observer(SoundDriverTableObservation::Table(Box::new(event)));
    }

    fn resolve(&self, handle: SoundDriverHandle) -> Result<&DriverTableSlot, SoundServiceError> {
        let stale = || SoundServiceError::StaleDriver {
            handle,
            current_epoch: self.epoch,
        };
        if handle.epoch != self.epoch {
            return Err(stale());
        }
        let slot = self.drivers.get(handle.slot).ok_or_else(stale)?;
        if slot
            .allocation
            .as_ref()
            .is_none_or(|allocation| allocation.driver_address != handle.address)
        {
            return Err(stale());
        }
        Ok(slot)
    }

    fn take_producer(
        &mut self,
        handle: SoundDriverHandle,
    ) -> Result<SoundRequestProducer, SoundServiceError> {
        self.resolve(handle)?;
        if self.attached.is_some() {
            return Err(SoundServiceError::DriverTableAttached { handle });
        }
        let slot = self
            .drivers
            .get_mut(handle.slot)
            .ok_or(SoundServiceError::StaleDriver {
                handle,
                current_epoch: self.epoch,
            })?;
        let producer = slot
            .producer
            .take()
            .ok_or(SoundServiceError::DriverTableAttached { handle })?;
        slot.attached = true;
        self.attached = Some(handle);
        Ok(producer)
    }

    fn stage<F>(
        &mut self,
        stage: &'static str,
        pc: u32,
        operation: F,
    ) -> Result<(), SoundServiceError>
    where
        F: FnOnce(&mut Self) -> Result<(), SoundServiceError>,
    {
        let before = self.trace.then(|| self.snapshot());
        let result = operation(self);
        if let Some(before) = before {
            self.push_event(stage, pc, result.as_ref().err().cloned(), before);
        }
        result
    }

    fn push_event(
        &mut self,
        stage: &'static str,
        pc: u32,
        error: Option<SoundServiceError>,
        before: SoundDriverTableSnapshot,
    ) {
        if !self.trace {
            return;
        }
        let sequence = self.events.len();
        let after = self.snapshot();
        self.events.push(SoundDriverTableEvent {
            sequence,
            stage,
            pc,
            error,
            before,
            after,
        });
    }
}

/// Explicit inputs to the bounded `5254C` scale wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundScaleInput {
    /// Guest identity of the logical driver owned by this service, used only at the compatibility boundary.
    pub attached_driver: u32,
    /// Original `a0`; both its shift and the subsequent table-address addition wrap to 32 bits.
    pub driver_index: u32,
    /// Original `a1`, shifted left seven with 32-bit wrapping before unsigned division.
    pub numerator: u32,
    /// Original `a2`; zero reaches the original `BREAK 7` boundary.
    pub divisor: u32,
}

/// One live-list record visited by setter `52230`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundScaleRecordOutcome {
    /// Record read at the current list position.
    pub record: LogicalRecordId,
    /// Whether record flag `0x100` skipped all pending-command and queue writes for this record.
    pub skipped: bool,
    /// Queue insertion result for an unskipped record; `None` for a skipped record.
    pub command_inserted: Option<bool>,
}

/// Result of the bounded scale wrapper and its live-list setter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundScaleOutcome {
    /// Null driver or absent context returned before the scale store.
    Suppressed,
    /// Scale and every reached live-list prefix completed.
    Applied {
        /// Clamped scale passed in the delay slot at `52594` and stored at `52254`.
        scale: u32,
        /// Visited records in original list order, including skipped records.
        records: Vec<SoundScaleRecordOutcome>,
    },
}

/// A resource selection and its already selected native driver record.
///
/// The request-to-record mapping is explicit because the higher-level writer is not ported here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceSoundRequest {
    /// Resource bank identity retained with the constructed record.
    pub resource: SoundResourceId,
    /// Signed original descriptor selector.
    pub selector: i16,
    /// Native record selected by the reaching request path.
    pub record: VoiceRecordId,
}

/// Initial fields of one driver record that are not written by `fn_000511A0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundRecordConfig {
    /// Record byte `+0x3C`, supplied by its reaching command writer.
    pub command_byte: u8,
    /// Initial channel storage; mode-0 construction later writes one.
    pub channel_count: u8,
    /// Legacy adapter's explicit owner-local record halfword `+0x38`.
    /// The attached logical producer derives this slot itself and never reads this field.
    pub owner_voice: Option<u16>,
}

/// Explicit construction inputs that remain outside the reached native constructors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundServiceConfig {
    /// Driver fields used by stream effects and command timing.
    pub driver: StreamDriver,
    /// Stream/global fields.
    pub context: StreamContext,
    /// Context word `+0x34` read by the mandatory `4D8C0 -> 4C83C` prefix.
    pub context_queue_34: u32,
    /// Context word `+0x7C`; its nonzero branch remains a typed frontier.
    pub context_event_7c: u32,
    /// Initial record fields in native record-index order.
    pub records: Vec<SoundRecordConfig>,
    /// Already constructed records, if a caller has a documented reaching history.
    pub constructed_records: Vec<StreamRecord>,
    /// Sample fields referenced by already constructed records.
    pub initial_samples: Vec<SampleData>,
    /// Explicit stream fields for every voice node.
    pub nodes: Vec<StreamNode>,
    /// Owner fields used by start/status operations.
    pub owner: OwnerState,
    /// Optional current block at driver `+0x3C`, separate from the active logical queue.
    /// `None` retains the legacy adapter's head-as-current behavior.
    pub logical_current: Option<ActiveLogicalCommand>,
}

/// Host lifetime identity of one backend action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SoundActionToken {
    /// Action number unique within one service reset epoch.
    pub id: u64,
    /// Native-only reset epoch; this is not a guest field.
    pub epoch: u64,
}

/// Ordered hardware observations of `fn_0004D8AC` and its helpers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundBackendRequest {
    /// `4D908 -> 66F2C`: apply all changed fields of one node.
    ApplyNode {
        /// Host action identity.
        action: SoundActionToken,
        /// Changed node.
        node: VoiceNodeId,
        /// Original voice bit.
        voice_bit: u32,
        /// Changed-field mask before the backend call.
        flags_18: u32,
        /// Current left volume.
        volume_left: u16,
        /// Current right volume.
        volume_right: u16,
        /// Current converted pitch.
        pitch: u16,
        /// Current typed sample-data handle.
        sample_data: SampleDataId,
        /// Current typed loop target.
        loop_target: LoopTarget,
        /// Current node halfword `+0x4E`.
        flags_4e: u16,
        /// Current node halfword `+0x50`.
        flags_50: u16,
    },
    /// `4D8D8 -> 664EC(0, mask)` for context `+0x28`.
    Mask28 {
        /// Host action identity.
        action: SoundActionToken,
        /// Nonzero context mask.
        mask: u32,
    },
    /// `4D9C0 -> 6678C(8, mask)` after clearing the high bit of context `+0x2C`.
    StreamMask2c {
        /// Host action identity.
        action: SoundActionToken,
        /// Mask passed to the backend.
        mask: u32,
    },
    /// `4D9D8 -> 664EC(1, mask)` for context `+0x24`.
    Mask24 {
        /// Host action identity.
        action: SoundActionToken,
        /// Nonzero context mask.
        mask: u32,
    },
    /// `4D93C -> 4DE24 -> 664CC`: read one current status halfword.
    Status {
        /// Host action identity.
        action: SoundActionToken,
        /// Existing record/node/voice/request-epoch identity.
        request: SpuStatusRequest,
    },
}

impl SoundBackendRequest {
    /// Returns the host token carried by this request.
    pub const fn action(&self) -> SoundActionToken {
        match self {
            Self::ApplyNode { action, .. }
            | Self::Mask28 { action, .. }
            | Self::StreamMask2c { action, .. }
            | Self::Mask24 { action, .. }
            | Self::Status { action, .. } => *action,
        }
    }

    /// Original call instruction that requires this backend observation.
    pub const fn call_pc(&self) -> u32 {
        match self {
            Self::ApplyNode { .. } => 0x0004_D908,
            Self::Mask28 { .. } => 0x0004_D8D8,
            Self::StreamMask2c { .. } => 0x0004_D9C0,
            Self::Mask24 { .. } => 0x0004_D9D8,
            Self::Status { .. } => 0x0004_D93C,
        }
    }
}

/// Result supplied by the host for a previously issued action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundBackendCompletion {
    /// The requested non-status hardware operation completed.
    Complete,
    /// Signed halfword returned by `664CC` for a status action.
    Status(i16),
}

/// First source operation outside the implemented service subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundFrontier {
    /// `4C850` found context `+0x34 != 0`; `4C8B4 -> 4C7D4` and its queue are required.
    ContextQueue {
        /// Pending context count.
        pending: u32,
    },
    /// `4D960` found context `+0x7C != 0`; `4C738`/`65A9C` are required.
    ContextEvent {
        /// Uninterpreted context value.
        value: u32,
    },
    /// `511C0` selected the non-mode-0 record producer.
    RecordProducerMode {
        /// Driver word `+0x4C`.
        mode: u32,
    },
    /// Owner-local record halfword `+0x38` has no established reaching writer/input.
    MissingOwnerVoice {
        /// Record whose logical owner slot is required.
        record: VoiceRecordId,
    },
    /// Sparse record history cannot be represented by the existing contiguous command driver.
    RecordHistory {
        /// First record whose native fields are missing.
        record: VoiceRecordId,
    },
    /// The existing command-4-only dispatcher reached an immediate command 2.
    ImmediateCommand2,
    /// An active node has no documented writer for original word `+0x10`.
    MissingNodeWord {
        /// Node read at `4D92C`.
        node: VoiceNodeId,
    },
    /// Legacy pending storage or an empty logical dispatch loop blocks another operation.
    CommandPending,
    /// A logical service operation was requested without its producer owner.
    LogicalProducerRequired,
    /// The legacy resource shortcut cannot bypass the attached logical producer.
    LogicalRequestRequired,
    /// Logical single/all status must use the producer's distinct source paths.
    LogicalStatusRequired,
    /// The next full-payload logical opcode has no ported handler; it remains queued.
    LogicalCommand(ActiveLogicalCommand),
    /// A reached handler needs a payload word whose reaching writer is absent.
    MissingLogicalPayload {
        /// Intact current command.
        command: ActiveLogicalCommand,
        /// Missing command word offset.
        offset: u16,
        /// First handler read requiring the word.
        pc: u32,
    },
    /// No idle downstream voice-record mapping is available for a produced logical record.
    LogicalVoiceStorage {
        /// Logical record that could not be mapped.
        record: LogicalRecordId,
    },
}

/// Checked service failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundServiceError {
    /// Resource selection or checked construction failed.
    Init(SoundInitError),
    /// Owned constructor stopped with its exact input or pending prefix.
    OwnedDriver(OwnedDriverConstructionError),
    /// A nested constructor service failed; the generic initialization result retains its typed
    /// error and complete driver prefix. This marker appears in the table-stage journal.
    ConstructorService {
        /// Outer constructor call site.
        pc: u32,
    },
    /// Stream or voice operation failed.
    Stream(SoundStreamError),
    /// Command queue/driver operation failed.
    Clock(SoundClockError),
    /// Owner transition failed.
    Owner(SoundError),
    /// Logical request/record production failed at its exact source or checked-state boundary.
    Request(SoundRequestError),
    /// Invalid explicit service configuration.
    InvalidConfig(&'static str),
    /// A request selected a record with active or unwritten history.
    RecordBusy(VoiceRecordId),
    /// Native writes are blocked until outstanding backend actions complete.
    BackendPending,
    /// A completion belongs to another reset epoch.
    StaleAction(SoundActionToken),
    /// No outstanding action has this identity.
    UnknownAction(SoundActionToken),
    /// Completion kind does not match the outstanding action.
    ActionResultMismatch(SoundActionToken),
    /// Host action number space is exhausted.
    ActionExhausted,
    /// Reset epoch space is exhausted.
    ResetEpochExhausted,
    /// Driver-table epoch space is exhausted before any table mutation.
    DriverTableEpochExhausted,
    /// A table initialization stopped before completing; old guest words are diagnostic only.
    DriverTableInitializationIncomplete,
    /// A driver handle does not identify the current epoch, slot and allocation.
    StaleDriver {
        /// Rejected handle.
        handle: SoundDriverHandle,
        /// Current table epoch.
        current_epoch: u64,
    },
    /// The slot's live producer is already attached, or another slot is attached.
    DriverTableAttached {
        /// Requested driver.
        handle: SoundDriverHandle,
    },
    /// Generic service reset cannot replace an explicitly table-owned driver lifetime.
    DriverTableReinitializationRequired,
    /// Wrapper `5254C` reached its original `BREAK 7` at `5255C` before any sound writes.
    ScaleDivideByZero,
    /// The explicit driver-table input does not cover the wrapping address computed at `52574..5257C`.
    ScaleTableAddress {
        /// Original unshifted table index.
        index: u32,
        /// Wrapping address used for the checked read.
        address: u32,
    },
    /// A nonnull table slot selects a driver other than the one owned by this service.
    ScaleDriverMismatch {
        /// Selected guest driver identity.
        selected: u32,
        /// Attached guest driver identity.
        attached: u32,
    },
    /// A source-backed but not yet connected operation is required.
    Frontier(SoundFrontier),
}

impl fmt::Display for SoundServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Init(error) => error.fmt(f),
            Self::OwnedDriver(error) => write!(f, "owned sound driver failure: {error:?}"),
            Self::ConstructorService { pc } => {
                write!(f, "nested sound constructor service failed at {pc:#x}")
            }
            Self::Stream(error) => error.fmt(f),
            Self::Clock(error) => error.fmt(f),
            Self::Owner(error) => error.fmt(f),
            Self::Request(error) => error.fmt(f),
            Self::InvalidConfig(what) => write!(f, "invalid sound service config: {what}"),
            Self::RecordBusy(record) => write!(f, "sound record {} is busy", record.index()),
            Self::BackendPending => write!(f, "sound backend actions are still pending"),
            Self::StaleAction(action) => write!(
                f,
                "sound action {} belongs to stale epoch {}",
                action.id, action.epoch
            ),
            Self::UnknownAction(action) => {
                write!(
                    f,
                    "unknown sound action {} epoch {}",
                    action.id, action.epoch
                )
            }
            Self::ActionResultMismatch(action) => {
                write!(f, "wrong result for sound action {}", action.id)
            }
            Self::ActionExhausted => write!(f, "sound action identity exhausted"),
            Self::ResetEpochExhausted => write!(f, "sound reset epoch exhausted"),
            Self::DriverTableEpochExhausted => write!(f, "sound driver-table epoch exhausted"),
            Self::DriverTableInitializationIncomplete => {
                write!(f, "sound driver-table initialization is incomplete")
            }
            Self::StaleDriver {
                handle,
                current_epoch,
            } => write!(
                f,
                "stale sound driver slot {} address {:#010x} epoch {}; current epoch {}",
                handle.slot, handle.address, handle.epoch, current_epoch
            ),
            Self::DriverTableAttached { handle } => write!(
                f,
                "sound driver slot {} epoch {} is already attached",
                handle.slot, handle.epoch
            ),
            Self::DriverTableReinitializationRequired => {
                write!(
                    f,
                    "table-attached sound service requires explicit table reinitialization"
                )
            }
            Self::ScaleDivideByZero => write!(f, "sound scale division by zero at 0x0005255c"),
            Self::ScaleTableAddress { index, address } => write!(
                f,
                "sound scale table index {index:#x} reads uncovered address {address:#010x}"
            ),
            Self::ScaleDriverMismatch { selected, attached } => write!(
                f,
                "sound scale driver {selected:#010x} is not attached driver {attached:#010x}"
            ),
            Self::Frontier(frontier) => write!(f, "sound service frontier: {frontier:?}"),
        }
    }
}

impl std::error::Error for SoundServiceError {}

impl From<SoundInitError> for SoundServiceError {
    fn from(error: SoundInitError) -> Self {
        Self::Init(error)
    }
}

impl From<OwnedDriverConstructionError> for SoundServiceError {
    fn from(error: OwnedDriverConstructionError) -> Self {
        Self::OwnedDriver(error)
    }
}

impl From<SoundStreamError> for SoundServiceError {
    fn from(error: SoundStreamError) -> Self {
        Self::Stream(error)
    }
}

impl From<VoiceError> for SoundServiceError {
    fn from(error: VoiceError) -> Self {
        Self::Stream(SoundStreamError::Voice(error))
    }
}

impl From<SoundClockError> for SoundServiceError {
    fn from(error: SoundClockError) -> Self {
        Self::Clock(error)
    }
}

impl From<SoundError> for SoundServiceError {
    fn from(error: SoundError) -> Self {
        Self::Owner(error)
    }
}

impl From<SoundRequestError> for SoundServiceError {
    fn from(error: SoundRequestError) -> Self {
        Self::Request(error)
    }
}

/// Result of command 2 and the actual stream tail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundRequestOutcome {
    /// Record flag `0x10` suppressed command 2.
    Suppressed {
        /// Selected record.
        record: VoiceRecordId,
    },
    /// The same command 2 was reinserted with the original delay.
    Retry {
        /// Selected record.
        record: VoiceRecordId,
        /// Retry byte after its unconditional wrapping store.
        retry: u8,
        /// Driver `+0x58` delay.
        delay: u32,
    },
    /// Terminal allocation failure reached `4DF84` with state zero.
    Exhausted {
        /// Selected record.
        record: VoiceRecordId,
        /// Commands removed by `4D4F8`.
        removed_commands: usize,
    },
    /// Stream start completed; command 4 was inserted only when the actual tail reaches it.
    Started {
        /// Selected record.
        record: VoiceRecordId,
        /// Computed delay, or `None` for zero channels/mode zero.
        command4_delay: Option<u32>,
    },
}

/// Result of executing one caller-selected command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundDispatchOutcome {
    /// The record-less heartbeat was reinserted with driver `+0x58`.
    RecordlessZero(LogicalCommand),
    /// A completed `4E354`, `4E3F8` or `4E5AC` handler with its full command payload.
    Parameter {
        /// Dispatched opcode and payload, including residual words.
        command: LogicalCommand,
        /// Explicit downstream record mapping.
        record: VoiceRecordId,
    },
    /// A command-2 record transition.
    Command2(SoundRequestOutcome),
    /// Existing command-4 driver transition.
    Command4(DispatchTransition),
}

/// One hardware pass over the current native state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SoundHardwarePass {
    /// New requests in original issue order.
    pub requests: Vec<SoundBackendRequest>,
    /// Recyclable nodes appended to available storage in original order.
    pub restored_nodes: usize,
    /// First later branch that remains unported, after preserving earlier requests.
    pub frontier: Option<SoundFrontier>,
}

/// Complete declared native state at one chronological boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundChronologySnapshot {
    /// Logical records, lists, samples and full-payload queue, when attached.
    pub logical: Option<LogicalDriverSnapshot>,
    /// Explicit logical-to-stream record mapping.
    pub logical_to_voice: Vec<Option<VoiceRecordId>>,
    /// Driver `+0x3C`, stored separately from active queue storage in explicit-current mode.
    pub current_logical: Option<ActiveLogicalCommand>,
    /// Retained command after an empty pop.
    pub pending_logical: Option<ActiveLogicalCommand>,
    /// Driver `+0x60` after the latest dispatch.
    pub last_delay: u32,
    /// Legacy command queue, empty on the integrated path.
    pub legacy_queue: CommandQueue,
    /// Legacy adapter's pending command.
    pub pending_command: Option<Command>,
    /// Stream driver words, including actual delay and scale inputs.
    pub driver: StreamDriver,
    /// Global stream/context fields.
    pub context: StreamContext,
    /// Explicit context queue input at `+0x34`.
    pub context_queue_34: u32,
    /// Explicit context event input at `+0x7C`.
    pub context_event_7c: u32,
    /// Owner start/status state.
    pub owner: OwnerState,
    /// All constructed stream records.
    pub records: Vec<StreamRecord>,
    /// Voice-pool record state and channel links.
    pub voice_records: Vec<VoiceRecord>,
    /// Stream fields of every declared node, including fresh nodes.
    pub nodes: Vec<StreamNode>,
    /// Voice-pool owner, hardware-word and request fields of every node.
    pub voice_nodes: Vec<VoiceNode>,
    /// Available-node list in original order.
    pub available: Vec<VoiceNodeId>,
    /// Active-node list in original order.
    pub active: Vec<VoiceNodeId>,
    /// Recyclable-node list in original order.
    pub recyclable: Vec<VoiceNodeId>,
    /// Context mask `+0x20`.
    pub mask_20: u32,
    /// Context mask `+0x24`.
    pub mask_24: u32,
    /// Context mask `+0x28`.
    pub mask_28: u32,
    /// Sample timing data owned by the service.
    pub samples: Vec<SampleData>,
    /// Resource/selector association for each stream record slot.
    pub selected_resources: Vec<Option<(SoundResourceId, i16)>>,
    /// Outstanding typed backend requests in issue order.
    pub pending_backend: Vec<SoundBackendRequest>,
    /// Whether recyclable-node restoration waits for backend completion.
    pub restore_after_backend: bool,
    /// Native reset epoch; this is not a game clock.
    pub epoch: u64,
}

/// Actual input or effect associated with one chronological stage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundChronologyPayload {
    /// Full logical request supplied to `52B80` or `51784`.
    Request(LogicalSoundRequest),
    /// Producer writes between two observed queue operations.
    ProducerState,
    /// One actual `4D418` insertion or full-queue rejection.
    QueueInsert {
        /// Full command payload.
        command: LogicalCommand,
        /// Requested relative delay.
        delay: u32,
        /// Whether insertion succeeded.
        inserted: bool,
        /// Original call instruction.
        call_pc: u32,
    },
    /// Owner start-mask update.
    OwnerStart,
    /// Synchronization from the owning logical producer into stream storage.
    ServiceSync,
    /// Driver `+0x5C` store at `52254`, before pending opcode and live-list processing.
    ScaleWrite {
        /// Previous driver scale.
        previous: u32,
        /// Delay-slot scale selected by wrapper `5254C`.
        value: u32,
    },
    /// A checked scale-setter failure after preserving every completed prefix write.
    ScaleError {
        /// Exact returned failure.
        error: SoundServiceError,
    },
    /// One logical handler before the dispatcher's next-pop.
    Handler {
        /// Command after any handler payload stores.
        command: LogicalCommand,
        /// Original jump-table target.
        handler_pc: u32,
        /// Dispatcher return address.
        return_pc: u32,
    },
    /// A handler stopped at a typed error after preserving all completed writes.
    HandlerError {
        /// Current command after any completed payload stores.
        command: LogicalCommand,
        /// Original jump-table target.
        handler_pc: u32,
        /// Dispatcher return address that was not reached.
        return_pc: u32,
        /// Exact failure returned to the caller.
        error: SoundServiceError,
    },
    /// Actual dispatcher pop after all handler insertions/removals.
    NextPop {
        /// Command whose handler just completed.
        executed: LogicalCommand,
        /// Next current block, or `None` for the retained empty-pop boundary.
        next: Option<ActiveLogicalCommand>,
    },
    /// Context `+0x2C` high-bit clear before its typed backend request.
    ContextMask2c {
        /// Previous mask.
        previous: u32,
        /// Written mask.
        value: u32,
    },
    /// Typed backend request; no audible completion is implied.
    Backend(SoundBackendRequest),
}

/// One globally ordered native event with complete state on both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundChronologyEvent {
    /// Zero-based order within one enabled run.
    pub sequence: usize,
    /// Actual stage name.
    pub stage: &'static str,
    /// Stable logical object identity, when applicable.
    pub object: Option<LogicalRecordId>,
    /// Explicit downstream record identity, when applicable.
    pub record: Option<VoiceRecordId>,
    /// Original source PC, or `None` for a host synchronization boundary.
    pub pc: Option<u32>,
    /// Actual stage input/effect.
    pub payload: SoundChronologyPayload,
    /// Complete declared state immediately before the stage.
    pub before: SoundChronologySnapshot,
    /// Complete declared state immediately after the stage.
    pub after: SoundChronologySnapshot,
}

/// Ordered service-level effects for diagnostics and evidence checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundServiceEvent {
    /// Mode-0 `511A0/51340..513C0` record construction.
    RecordConstructed {
        /// Native record.
        record: VoiceRecordId,
        /// Resource identity.
        resource: SoundResourceId,
        /// Original descriptor selector.
        selector: i16,
        /// Typed sample-data identity.
        sample: SampleDataId,
        /// Actual record `+0x24` value.
        rate_divisor: u32,
        /// Constructor default `0x80`, not an observed request override.
        volume_select: u8,
    },
    /// Driver `+0x5C` write performed by scale setter `52230`.
    LogicalScaleWritten {
        /// Previous scale.
        previous: u32,
        /// Written scale.
        value: u32,
        /// Original store instruction (`52254`).
        pc: u32,
    },
    /// The record-less `4DE54` handler completed and reinserted its current block.
    LogicalZeroDispatched {
        /// Full zero-command payload; its record pointer is null.
        command: LogicalCommand,
        /// Jump-table target for opcode zero.
        handler_pc: u32,
        /// Return address created by the dispatcher `JALR` at `4F278`.
        return_pc: u32,
    },
    /// A full-payload logical handler completed before its current block was replaced.
    LogicalCommandDispatched {
        /// Command after any handler writes to its payload.
        command: LogicalCommand,
        /// Explicit downstream record mapping.
        record: VoiceRecordId,
        /// Jump-table target for this opcode.
        handler_pc: u32,
        /// Return address created by the dispatcher `JALR` at `4F278`.
        return_pc: u32,
    },
    /// Existing native command-2 outcome.
    Command2(Command2Outcome),
    /// Actual `4E214..4E2B0` tail result.
    Command4Scheduled {
        /// Record whose command was changed to opcode 4.
        record: VoiceRecordId,
        /// Inserted delay or no insertion.
        delay: Option<u32>,
    },
    /// `4DF84` after terminal allocation failure.
    ExhaustionCompleted {
        /// Selected record.
        record: VoiceRecordId,
        /// Removed queued commands.
        removed_commands: usize,
    },
    /// Original record-state store during command-4 execution.
    RecordStateWritten {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous byte value.
        previous: u8,
        /// Written byte value.
        value: u8,
        /// Source store instruction (`4E338` or `4E044`).
        pc: u32,
    },
    /// Original owner start-mask update.
    OwnerStarted(StartTransition),
    /// Backend request issued.
    BackendRequested(SoundBackendRequest),
    /// Backend completion accepted.
    BackendCompleted(SoundActionToken),
    /// Context `+0x2C` high bit was cleared before its backend call.
    ContextMask2c {
        /// Previous mask.
        previous: u32,
        /// Mask passed to the backend.
        value: u32,
    },
    /// `4DC04` before channel recycling.
    StreamStopped {
        /// Record being completed.
        record: VoiceRecordId,
        /// Channel being stopped.
        channel: u8,
        /// Node whose loop target became `0x1000`.
        node: VoiceNodeId,
    },
    /// Existing `4DB1C` recycle completed.
    ChannelRecycled {
        /// Record being completed.
        record: VoiceRecordId,
        /// Recycled channel.
        channel: u8,
        /// Recycled node.
        node: VoiceNodeId,
    },
    /// `4D9E4..4DA40` restored recyclable nodes to available storage.
    AvailableRestored {
        /// Number of moved nodes.
        count: usize,
    },
    /// Existing command-4 dispatcher returned.
    Command4(DispatchTransition),
    /// Original owner status-mask update.
    OwnerStatus(StatusTransition),
}

struct ChronologyMetadata {
    stage: &'static str,
    object: Option<LogicalRecordId>,
    record: Option<VoiceRecordId>,
    pc: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PendingAction {
    Node {
        token: SoundActionToken,
        node: VoiceNodeId,
    },
    Mask28 {
        token: SoundActionToken,
        mask: u32,
    },
    StreamMask2c {
        token: SoundActionToken,
    },
    Mask24 {
        token: SoundActionToken,
        mask: u32,
    },
    Status {
        token: SoundActionToken,
        request: SpuStatusRequest,
    },
}

impl PendingAction {
    const fn token(&self) -> SoundActionToken {
        match self {
            Self::Node { token, .. }
            | Self::Mask28 { token, .. }
            | Self::StreamMask2c { token, .. }
            | Self::Mask24 { token, .. }
            | Self::Status { token, .. } => *token,
        }
    }
}

/// One owning native sound service.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundService {
    config: SoundServiceConfig,
    stream: SoundStream,
    owner: SoundState,
    logical: Option<SoundRequestProducer>,
    driver_table: Option<SoundDriverTable>,
    attached_driver: Option<SoundDriverHandle>,
    logical_to_voice: Vec<Option<VoiceRecordId>>,
    queue: CommandQueue,
    pending_command: Option<Command>,
    pending_logical: Option<ActiveLogicalCommand>,
    current_logical: Option<ActiveLogicalCommand>,
    last_delay: u32,
    samples: Vec<SampleData>,
    selected_resources: Vec<Option<(SoundResourceId, i16)>>,
    record_count: usize,
    voice_count: usize,
    pending_actions: Vec<PendingAction>,
    action_requests: Vec<SoundBackendRequest>,
    restore_after_backend: bool,
    next_action: u64,
    epoch: u64,
    events: Vec<SoundServiceEvent>,
    trace_chronology: bool,
    chronology: Vec<SoundChronologyEvent>,
}

impl SoundService {
    /// Constructs fresh native storage from explicit, non-checkpoint initialization inputs.
    pub fn new(config: SoundServiceConfig) -> Result<Self, SoundServiceError> {
        if config.records.is_empty() {
            return Err(SoundServiceError::InvalidConfig("at least one record"));
        }
        if config.nodes.len() > 32 {
            return Err(SoundServiceError::InvalidConfig(
                "voice mask exceeds 32 bits",
            ));
        }
        if config.driver.minimum_delay == 0 {
            return Err(SoundClockError::ZeroMinimumDelay.into());
        }
        let record_count = config.records.len();
        let voice_count = config.nodes.len();
        let mut pool = VoicePool::new(u32::try_from(voice_count).map_err(|_| {
            SoundServiceError::InvalidConfig("voice count does not fit the original word")
        })?)?;
        for record in &config.records {
            pool.add_record(crate::sound_voice::VoiceRecordInit {
                channel_count: record.channel_count,
                state: 0,
                command_byte: record.command_byte,
            })?;
        }
        let stream = SoundStream::new(
            pool,
            config.driver,
            config.context,
            config.constructed_records.clone(),
            config.nodes.clone(),
        )?;
        Ok(Self {
            owner: SoundState::new(config.owner),
            selected_resources: vec![None; record_count],
            samples: config.initial_samples.clone(),
            current_logical: config.logical_current,
            config,
            stream,
            logical: None,
            driver_table: None,
            attached_driver: None,
            logical_to_voice: Vec::new(),
            queue: CommandQueue::new(),
            pending_command: None,
            pending_logical: None,
            last_delay: 0,
            record_count,
            voice_count,
            pending_actions: Vec::new(),
            action_requests: Vec::new(),
            restore_after_backend: false,
            next_action: 0,
            epoch: 0,
            events: Vec::new(),
            trace_chronology: false,
            chronology: Vec::new(),
        })
    }

    /// Attaches the original logical request/record producer to this same stream and owner.
    pub fn new_with_logical(
        config: SoundServiceConfig,
        logical: SoundRequestProducer,
    ) -> Result<Self, SoundServiceError> {
        if config.initial_samples.len() != logical.samples_len() {
            return Err(SoundServiceError::InvalidConfig(
                "logical and stream sample histories differ",
            ));
        }
        for (index, sample) in config.initial_samples.iter().enumerate() {
            let selected = logical.sample(SampleDataId::new(index))?.selected.mode0()?;
            if sample.sample_count != selected.sample_count
                || sample.pitch_flags != selected.raw.pitch_flags
                || sample.loop_halfword != selected.raw.loop_halfword()
            {
                return Err(SoundServiceError::InvalidConfig(
                    "logical and stream sample histories differ",
                ));
            }
        }
        if config.driver.mode_4c != logical.driver_mode()
            || config.context.flags_90 != logical.global_flags_90()
        {
            return Err(SoundServiceError::InvalidConfig(
                "logical and stream shared context histories differ",
            ));
        }
        let epoch = logical.epoch();
        let logical_to_voice = vec![None; logical.records_len()];
        let mut service = Self::new(config)?;
        service.logical = Some(logical);
        service.logical_to_voice = logical_to_voice;
        service.epoch = epoch;
        Ok(service)
    }

    /// Moves one slot-owned fresh producer into a new service without cloning its live state.
    /// This is an explicit component attachment, not an enabled production initialization bridge.
    pub fn new_with_driver_table(
        config: SoundServiceConfig,
        mut table: SoundDriverTable,
        handle: SoundDriverHandle,
    ) -> Result<Self, SoundServiceError> {
        let (mode, minimum_delay, volume_scale) = {
            let construction = table.construction(handle)?;
            (
                construction.mode(),
                construction.minimum_delay(),
                construction.volume_scale(),
            )
        };
        if config.driver.mode_4c != mode
            || config.driver.minimum_delay != minimum_delay
            || config.driver.volume_scale != volume_scale
        {
            return Err(SoundServiceError::InvalidConfig(
                "service driver inputs differ from the selected constructor",
            ));
        }
        let producer = table.take_producer(handle)?;
        let mut service = Self::new_with_logical(config, producer)?;
        service.driver_table = Some(table);
        service.attached_driver = Some(handle);
        Ok(service)
    }

    /// Returns the table that moved its selected producer into this service.
    pub const fn driver_table(&self) -> Option<&SoundDriverTable> {
        self.driver_table.as_ref()
    }

    /// Returns the current stream record, constructed by a reaching request.
    pub fn record(&self, record: VoiceRecordId) -> Result<&StreamRecord, SoundServiceError> {
        Ok(self.stream.record(record)?)
    }

    /// Returns current stream fields of a voice node.
    pub fn node(&self, node: VoiceNodeId) -> Result<&StreamNode, SoundServiceError> {
        Ok(self.stream.node(node)?)
    }

    /// Returns the single voice pool used by allocation/start/recycle.
    pub const fn pool(&self) -> &VoicePool {
        self.stream.pool()
    }

    /// Returns the explicit-input legacy queue. Integrated retry and command-4 blocks instead use
    /// the full-payload queue available through [`SoundService::logical`].
    pub const fn queue(&self) -> &CommandQueue {
        &self.queue
    }

    /// Returns the pending command popped by the existing command-4 adapter.
    pub const fn pending_command(&self) -> Option<Command> {
        self.pending_command
    }

    /// Returns the current full-payload block at driver `+0x3C`, including an empty-pop retained
    /// block. The legacy adapter falls back to its active queue head.
    pub fn current_logical(&self) -> Option<ActiveLogicalCommand> {
        self.current_logical.or(self.pending_logical).or_else(|| {
            self.logical
                .as_ref()
                .and_then(|producer| producer.queue().active().first().copied())
        })
    }

    /// Returns driver `+0x60` after the latest adapter dispatch.
    pub const fn last_delay(&self) -> u32 {
        self.last_delay
    }

    /// Returns the current owner state.
    pub const fn owner(&self) -> &OwnerState {
        self.owner.owner()
    }

    /// Returns current stream/global fields.
    pub const fn context(&self) -> &StreamContext {
        self.stream.context()
    }

    /// Returns the attached logical request/record owner, if this is the source-backed path.
    pub const fn logical(&self) -> Option<&SoundRequestProducer> {
        self.logical.as_ref()
    }

    /// Supplies a controlled reaching-history mutation in focused failure tests.
    #[cfg(test)]
    #[allow(dead_code)]
    pub(crate) fn logical_mut(&mut self) -> Option<&mut SoundRequestProducer> {
        self.logical.as_mut()
    }

    /// Returns the explicit downstream mapping; logical and voice indices are not interchangeable.
    pub fn voice_record(
        &self,
        record: LogicalRecordId,
    ) -> Result<Option<VoiceRecordId>, SoundServiceError> {
        self.logical_to_voice
            .get(record.index())
            .copied()
            .ok_or(SoundRequestError::UnknownRecord(record).into())
    }

    /// Constructs a logical bank using the same producer later used by requests/status/recycle.
    pub fn construct_logical_group(
        &mut self,
        count: u32,
    ) -> Result<Option<LogicalRecordId>, SoundServiceError> {
        let event_start = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .events()
            .len();
        let result = self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .construct_group(count);
        let synchronized = self.sync_logical_events(event_start);
        let bank = result?;
        synchronized?;
        Ok(bank)
    }

    /// Creates a full request bound to the current producer reset epoch.
    pub fn logical_request(
        &self,
        bank: Option<LogicalRecordId>,
        resource: SoundResourceId,
    ) -> Result<LogicalSoundRequest, SoundServiceError> {
        self.logical
            .as_ref()
            .map(|producer| producer.request(bank, resource))
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))
    }

    /// Inserts an explicitly reconstructed driver command into the same full-payload queue.
    /// Normal resource requests use [`SoundService::execute_logical_request`] instead.
    pub fn insert_logical_command(
        &mut self,
        command: LogicalCommand,
        delay: u32,
        call_pc: u32,
    ) -> Result<bool, SoundServiceError> {
        self.ensure_no_legacy_commands()?;
        Ok(self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .insert_command(command, delay, call_pc)?)
    }

    /// Executes scale through the three slots owned by this service, never through the separate
    /// six-pointer table. The selected handle must be the producer moved into this service.
    pub fn execute_owned_scale_wrapper(
        &mut self,
        input: SoundScaleInput,
        handle: SoundDriverHandle,
    ) -> Result<SoundScaleOutcome, SoundServiceError> {
        let table = self
            .driver_table
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?;
        let words = table.guest_words();
        let (selected, _) = scale_wrapper(input, &words)?;
        let context_ready = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .context_ready();
        if !context_ready || selected == 0 {
            return Ok(SoundScaleOutcome::Suppressed);
        }
        let attached = self.attached_driver.ok_or(SoundServiceError::Frontier(
            SoundFrontier::LogicalProducerRequired,
        ))?;
        if attached != handle {
            return Err(SoundServiceError::ScaleDriverMismatch {
                selected: handle.address,
                attached: attached.address,
            });
        }
        table.construction(handle)?;
        if selected != attached.address {
            return Err(SoundServiceError::ScaleDriverMismatch {
                selected,
                attached: attached.address,
            });
        }
        self.execute_scale_wrapper(input, &words)
    }

    /// Executes bounded wrapper `5254C` and setter `52230` against this owner's logical driver.
    /// The explicit-table form remains a component API; it does not infer a caller or reaching
    /// writer. Use [`SoundService::execute_owned_scale_wrapper`] for constructor-owned slots.
    pub fn execute_scale_wrapper(
        &mut self,
        input: SoundScaleInput,
        driver_table: &[u32],
    ) -> Result<SoundScaleOutcome, SoundServiceError> {
        let (selected, scale) = scale_wrapper(input, driver_table)?;
        let context_ready = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .context_ready();
        if !context_ready || selected == 0 {
            return Ok(SoundScaleOutcome::Suppressed);
        }
        if selected != input.attached_driver {
            return Err(SoundServiceError::ScaleDriverMismatch {
                selected,
                attached: input.attached_driver,
            });
        }

        let initial = self.chronology_before()?;
        let previous = self.stream.driver().volume_scale;
        self.stream.driver_mut().volume_scale = scale;
        self.events.push(SoundServiceEvent::LogicalScaleWritten {
            previous,
            value: scale,
            pc: 0x0005_2254,
        });
        self.trace_transition(
            "scale",
            None,
            None,
            Some(0x0005_2254),
            SoundChronologyPayload::ScaleWrite {
                previous,
                value: scale,
            },
            initial,
        )?;

        let after_scale = self.chronology_before()?;
        let transition_start = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .command_transitions()
            .len();
        let result = queue_scale_records(self.logical.as_mut().ok_or(
            SoundServiceError::Frontier(SoundFrontier::LogicalProducerRequired),
        )?);
        let traced = self.merge_logical_chronology(after_scale, transition_start, None);
        match result {
            Ok(records) => {
                traced?;
                Ok(SoundScaleOutcome::Applied { scale, records })
            }
            Err(failure) => {
                traced?;
                self.trace_now(
                    "scale_error",
                    failure.object,
                    None,
                    Some(failure.pc),
                    SoundChronologyPayload::ScaleError {
                        error: failure.error.clone(),
                    },
                )?;
                Err(failure.error)
            }
        }
    }

    /// Executes logical allocation, record production, full-payload queue insertion and owner start.
    /// Command dispatch is separate and never invokes the producer or owner start a second time.
    pub fn execute_logical_request(
        &mut self,
        table: &SampleTable<'_>,
        mut request: LogicalSoundRequest,
    ) -> Result<LogicalRequestOutcome, SoundServiceError> {
        self.ensure_no_backend_pending()?;
        self.ensure_no_legacy_commands()?;
        let object = request.bank;
        // Trace metadata must not validate the request before the producer's epoch/context
        // gates. An invalid bank may be unreachable when the original sound context is absent.
        let record = object.and_then(|logical| {
            self.logical_to_voice
                .get(logical.index())
                .copied()
                .flatten()
        });
        let initial = self.chronology_before()?;
        self.trace_now(
            "request",
            object,
            record,
            Some(0x0005_2B80),
            SoundChronologyPayload::Request(request.clone()),
        )?;
        let (event_start, transition_start) = {
            let logical = self.logical.as_ref().ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?;
            (logical.events().len(), logical.command_transitions().len())
        };
        let outcome = self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .start(&mut request, Some(table), &mut self.owner);
        let synchronized = self.sync_logical_events(event_start);
        let result = (|| {
            let outcome = outcome?;
            synchronized?;
            let record = match &outcome {
                LogicalRequestOutcome::Started { record, .. } => Some(*record),
                LogicalRequestOutcome::Unavailable { record, .. } => *record,
            };
            if let Some(record) = record {
                self.sync_logical_record(record, None)?;
            }
            Ok(outcome)
        })();
        let traced = self.merge_logical_chronology(initial, transition_start, object);
        match result {
            Ok(outcome) => {
                traced?;
                Ok(outcome)
            }
            Err(error) => {
                traced?;
                Err(error)
            }
        }
    }

    /// Runs distinct single/all logical status paths without substituting the legacy status mask.
    pub fn logical_status(
        &mut self,
        request: &LogicalSoundRequest,
        resources: Option<&SampleTable<'_>>,
    ) -> Result<u32, SoundServiceError> {
        self.ensure_no_legacy_commands()?;
        let object = request.bank;
        // Trace metadata must not validate the request before the producer's epoch/context
        // gates. An invalid bank may be unreachable when the original sound context is absent.
        let record = object.and_then(|logical| {
            self.logical_to_voice
                .get(logical.index())
                .copied()
                .flatten()
        });
        let initial = self.chronology_before()?;
        self.trace_now(
            "status_request",
            object,
            record,
            Some(0x0005_1784),
            SoundChronologyPayload::Request(request.clone()),
        )?;
        let (event_start, transition_start) = {
            let logical = self.logical.as_ref().ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?;
            (logical.events().len(), logical.command_transitions().len())
        };
        let mask = self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .status(request, resources);
        let synchronized = self.sync_logical_events(event_start);
        let result = (|| {
            let mask = mask?;
            synchronized?;
            Ok(mask)
        })();
        let traced = self.merge_logical_chronology(initial, transition_start, object);
        match result {
            Ok(mask) => {
                traced?;
                Ok(mask)
            }
            Err(error) => {
                traced?;
                Err(error)
            }
        }
    }

    /// Recycles logical records only after command 3 is offered to the same full-payload queue.
    pub fn recycle_logical(
        &mut self,
        bank: Option<LogicalRecordId>,
    ) -> Result<crate::sound_request::LogicalRecycleOutcome, SoundServiceError> {
        self.ensure_no_legacy_commands()?;
        self.logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .recycle(bank)
            .map_err(Into::into)
    }

    /// Returns the resource identity selected for a record.
    pub fn selected_resource(&self, record: VoiceRecordId) -> Option<(SoundResourceId, i16)> {
        self.selected_resources
            .get(record.index())
            .copied()
            .flatten()
    }

    /// Returns ordered effects of the latest command-2 invocation.
    pub fn stream_operations(&self) -> &[StreamOperation] {
        self.stream.operations()
    }

    /// Returns service events in execution order.
    pub fn events(&self) -> &[SoundServiceEvent] {
        &self.events
    }

    /// Starts a fresh chronological stream without changing simulation state or timing.
    pub fn enable_chronology(&mut self) {
        self.trace_chronology = true;
        self.chronology.clear();
        if let Some(logical) = self.logical.as_mut() {
            logical.trace_commands(true);
        }
    }

    /// Returns actual chronological transitions captured since [`SoundService::enable_chronology`].
    pub fn chronology(&self) -> &[SoundChronologyEvent] {
        &self.chronology
    }

    /// Captures every declared logical, queue, record, context, node and backend field.
    pub fn chronology_snapshot(&self) -> Result<SoundChronologySnapshot, SoundServiceError> {
        let logical = self
            .logical
            .as_ref()
            .map(SoundRequestProducer::snapshot)
            .transpose()?;
        let mut voice_records = Vec::new();
        for index in 0..self.record_count {
            voice_records.push(
                self.stream
                    .pool()
                    .record(VoiceRecordId::new(index))?
                    .clone(),
            );
        }
        let mut voice_nodes = Vec::new();
        for index in 0..self.voice_count {
            voice_nodes.push(self.stream.pool().node(VoiceNodeId::new(index))?.clone());
        }
        Ok(SoundChronologySnapshot {
            logical,
            logical_to_voice: self.logical_to_voice.clone(),
            current_logical: self.current_logical,
            pending_logical: self.pending_logical,
            last_delay: self.last_delay,
            legacy_queue: self.queue.clone(),
            pending_command: self.pending_command,
            driver: *self.stream.driver(),
            context: *self.stream.context(),
            context_queue_34: self.config.context_queue_34,
            context_event_7c: self.config.context_event_7c,
            owner: *self.owner.owner(),
            records: self.current_records()?,
            voice_records,
            nodes: self.current_nodes()?,
            voice_nodes,
            available: self.stream.pool().available().to_vec(),
            active: self.stream.pool().active().to_vec(),
            recyclable: self.stream.pool().recyclable().to_vec(),
            mask_20: self.stream.pool().mask_20(),
            mask_24: self.stream.pool().mask_24(),
            mask_28: self.stream.pool().mask_28(),
            samples: self.samples.clone(),
            selected_resources: self.selected_resources.clone(),
            pending_backend: self.action_requests.clone(),
            restore_after_backend: self.restore_after_backend,
            epoch: self.epoch,
        })
    }

    fn chronology_before(&self) -> Result<Option<SoundChronologySnapshot>, SoundServiceError> {
        if self.trace_chronology {
            self.chronology_snapshot().map(Some)
        } else {
            Ok(None)
        }
    }

    fn trace_now(
        &mut self,
        stage: &'static str,
        object: Option<LogicalRecordId>,
        record: Option<VoiceRecordId>,
        pc: Option<u32>,
        payload: SoundChronologyPayload,
    ) -> Result<(), SoundServiceError> {
        if !self.trace_chronology {
            return Ok(());
        }
        let state = self.chronology_snapshot()?;
        self.push_chronology(
            ChronologyMetadata {
                stage,
                object,
                record,
                pc,
            },
            payload,
            state.clone(),
            state,
        );
        Ok(())
    }

    fn trace_transition(
        &mut self,
        stage: &'static str,
        object: Option<LogicalRecordId>,
        record: Option<VoiceRecordId>,
        pc: Option<u32>,
        payload: SoundChronologyPayload,
        before: Option<SoundChronologySnapshot>,
    ) -> Result<(), SoundServiceError> {
        let Some(before) = before else {
            return Ok(());
        };
        let after = self.chronology_snapshot()?;
        self.push_chronology(
            ChronologyMetadata {
                stage,
                object,
                record,
                pc,
            },
            payload,
            before,
            after,
        );
        Ok(())
    }

    fn push_chronology(
        &mut self,
        metadata: ChronologyMetadata,
        payload: SoundChronologyPayload,
        before: SoundChronologySnapshot,
        after: SoundChronologySnapshot,
    ) {
        let sequence = self.chronology.len();
        self.chronology.push(SoundChronologyEvent {
            sequence,
            stage: metadata.stage,
            object: metadata.object,
            record: metadata.record,
            pc: metadata.pc,
            payload,
            before,
            after,
        });
    }

    fn merge_logical_chronology(
        &mut self,
        initial: Option<SoundChronologySnapshot>,
        transition_start: usize,
        object: Option<LogicalRecordId>,
    ) -> Result<(), SoundServiceError> {
        let Some(mut current) = initial else {
            return Ok(());
        };
        let transitions: Vec<LogicalCommandTransition> = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .command_transitions()
            .iter()
            .skip(transition_start)
            .cloned()
            .collect();
        let final_state = self.chronology_snapshot()?;
        let record = object.and_then(|logical| {
            final_state
                .logical_to_voice
                .get(logical.index())
                .copied()
                .flatten()
        });
        for transition in transitions {
            if current.logical.as_ref() != Some(&transition.before) {
                let mut after = current.clone();
                after.logical = Some(transition.before.clone());
                self.push_chronology(
                    ChronologyMetadata {
                        stage: "producer",
                        object,
                        record,
                        pc: None,
                    },
                    SoundChronologyPayload::ProducerState,
                    current,
                    after.clone(),
                );
                current = after;
            }
            let mut before = current;
            before.logical = Some(transition.before.clone());
            let mut after = before.clone();
            after.logical = Some(transition.after.clone());
            self.push_chronology(
                ChronologyMetadata {
                    stage: "queue",
                    object: transition.command.record.or(object),
                    record,
                    pc: Some(0x0004_D418),
                },
                SoundChronologyPayload::QueueInsert {
                    command: transition.command,
                    delay: transition.delay,
                    inserted: transition.inserted,
                    call_pc: transition.call_pc,
                },
                before,
                after.clone(),
            );
            current = after;
        }
        if current.logical != final_state.logical {
            let mut after = current.clone();
            after.logical = final_state.logical.clone();
            self.push_chronology(
                ChronologyMetadata {
                    stage: "producer",
                    object,
                    record,
                    pc: None,
                },
                SoundChronologyPayload::ProducerState,
                current,
                after.clone(),
            );
            current = after;
        }
        if current.owner != final_state.owner {
            let mut after = current.clone();
            after.owner = final_state.owner;
            self.push_chronology(
                ChronologyMetadata {
                    stage: "owner",
                    object,
                    record,
                    pc: Some(0x0005_2C0C),
                },
                SoundChronologyPayload::OwnerStart,
                current,
                after.clone(),
            );
            current = after;
        }
        if current != final_state {
            self.push_chronology(
                ChronologyMetadata {
                    stage: "service",
                    object,
                    record,
                    pc: None,
                },
                SoundChronologyPayload::ServiceSync,
                current,
                final_state,
            );
        }
        Ok(())
    }

    /// Returns all outstanding backend requests in issue order.
    pub fn pending_backend(&self) -> &[SoundBackendRequest] {
        &self.action_requests
    }

    /// Legacy adapter for a preselected stream record; the logical path uses
    /// [`SoundService::execute_logical_request`] instead of this shortcut and its external slot.
    pub fn execute_resource_request(
        &mut self,
        table: &SampleTable<'_>,
        request: ResourceSoundRequest,
    ) -> Result<SoundRequestOutcome, SoundServiceError> {
        if self.logical.is_some() {
            return Err(SoundServiceError::Frontier(
                SoundFrontier::LogicalRequestRequired,
            ));
        }
        self.ensure_no_backend_pending()?;
        if self.stream.driver().mode_4c == 1 {
            return Err(SoundServiceError::Frontier(
                SoundFrontier::RecordProducerMode {
                    mode: self.stream.driver().mode_4c,
                },
            ));
        }
        let voice = self.stream.pool().record(request.record)?;
        if voice.state() != 0 || voice.channels().iter().any(Option::is_some) {
            return Err(SoundServiceError::RecordBusy(request.record));
        }
        let owner_voice = self.owner_voice(request.record)?;
        let selected = table.sample(request.selector)?;
        let sample = SampleDataId::new(self.samples.len());
        self.samples.push(SampleData {
            sample_count: selected.sample_count,
            pitch_flags: selected.raw.pitch_flags,
            loop_halfword: selected.raw.loop_halfword(),
        });
        let record = mode0_record(request.record, sample, selected, voice.state());
        self.upsert_record(record)?;
        if let Some(slot) = self.selected_resources.get_mut(request.record.index()) {
            *slot = Some((request.resource, request.selector));
        } else {
            return Err(SoundServiceError::InvalidConfig(
                "record identity outside storage",
            ));
        }
        self.events.push(SoundServiceEvent::RecordConstructed {
            record: request.record,
            resource: request.resource,
            selector: request.selector,
            sample,
            rate_divisor: selected.rate_divisor(),
            volume_select: 0x80,
        });
        // The logical request/record slot is returned before its queued command 2 executes.
        let transition = self
            .owner
            .start(StartOutcome::Allocated { voice: owner_voice });
        self.events
            .push(SoundServiceEvent::OwnerStarted(transition));
        self.execute_stream_command2(request.record)
    }

    /// Executes command 2 for an already constructed legacy record without a timing snapshot.
    /// The attached logical path must dispatch its full-payload queue instead.
    pub fn execute_command2(
        &mut self,
        record: VoiceRecordId,
    ) -> Result<SoundRequestOutcome, SoundServiceError> {
        if self.logical.is_some() {
            return Err(SoundServiceError::Frontier(
                SoundFrontier::LogicalRequestRequired,
            ));
        }
        self.execute_stream_command2(record)
    }

    fn execute_stream_command2(
        &mut self,
        record: VoiceRecordId,
    ) -> Result<SoundRequestOutcome, SoundServiceError> {
        let result = self.execute_stream_command2_inner(record);
        // Retry commands are dispatched from the downstream queue as well as the
        // logical queue. Both paths write the same original record, even on failure.
        let synchronized = if let Some(logical) = self
            .logical_to_voice
            .iter()
            .position(|mapped| *mapped == Some(record))
            .map(LogicalRecordId::new)
        {
            self.update_logical_from_voice(logical, record)
        } else {
            Ok(())
        };
        let outcome = result?;
        synchronized?;
        Ok(outcome)
    }

    fn execute_stream_command2_inner(
        &mut self,
        record: VoiceRecordId,
    ) -> Result<SoundRequestOutcome, SoundServiceError> {
        let mut command_word_4 = 0;
        let outcome = self.run_stream_command2(record, &mut command_word_4)?;
        match outcome {
            Command2Outcome::Suppressed => Ok(SoundRequestOutcome::Suppressed { record }),
            Command2Outcome::Retry { retry, delay, .. } => {
                self.queue.insert(
                    Command {
                        opcode: COMMAND2,
                        record: RecordId::new(record.index()),
                    },
                    delay,
                )?;
                Ok(SoundRequestOutcome::Retry {
                    record,
                    retry,
                    delay,
                })
            }
            Command2Outcome::RecordCompletionRequired { .. } => {
                let removed_commands = self.queue.remove_record(RecordId::new(record.index()))?;
                self.events.push(SoundServiceEvent::ExhaustionCompleted {
                    record,
                    removed_commands,
                });
                Ok(SoundRequestOutcome::Exhausted {
                    record,
                    removed_commands,
                })
            }
            Command2Outcome::Started(_) => {
                let delay = self.schedule_command4(record)?;
                self.events
                    .push(SoundServiceEvent::Command4Scheduled { record, delay });
                Ok(SoundRequestOutcome::Started {
                    record,
                    command4_delay: delay,
                })
            }
        }
    }

    fn run_stream_command2(
        &mut self,
        record: VoiceRecordId,
        command_word_4: &mut u32,
    ) -> Result<Command2Outcome, SoundServiceError> {
        self.ensure_no_backend_pending()?;
        let outcome = self.stream.execute_command2(record, command_word_4)?;
        self.events
            .push(SoundServiceEvent::Command2(outcome.clone()));
        Ok(outcome)
    }

    /// Executes one caller-selected command without interpreting captured time as completion.
    pub fn dispatch_next(&mut self) -> Result<Option<SoundDispatchOutcome>, SoundServiceError> {
        self.ensure_no_backend_pending()?;
        if let Some(pending) = self.pending_logical {
            let logical = pending
                .command
                .record
                .ok_or(SoundServiceError::InvalidConfig(
                    "record-less command reached the pending-record loop",
                ))?;
            let record = self
                .voice_record(logical)?
                .unwrap_or(VoiceRecordId::new(logical.index()));
            return Err(SoundClockError::DispatchLimit {
                pending: Command {
                    opcode: pending.command.opcode,
                    record: RecordId::new(record.index()),
                },
                budget: 1,
            }
            .into());
        }
        let logical = self.current_logical.or_else(|| {
            self.logical
                .as_ref()
                .and_then(|producer| producer.queue().active().first())
                .copied()
        });
        if let Some(active) = logical {
            return self.dispatch_logical(active).map(Some);
        }
        let active = if let Some(command) = self.pending_command {
            Some((command, self.last_delay))
        } else {
            self.queue
                .pop()
                .map(|active| (active.command, active.relative_delay))
        };
        let Some((command, delay)) = active else {
            return Ok(None);
        };
        self.pending_command = Some(command);
        self.last_delay = delay;
        match command.opcode {
            COMMAND2 => {
                self.pending_command = None;
                match self.execute_stream_command2(VoiceRecordId::new(command.record.index())) {
                    Ok(outcome) => Ok(Some(SoundDispatchOutcome::Command2(outcome))),
                    Err(error) => {
                        self.pending_command = Some(command);
                        Err(error)
                    }
                }
            }
            COMMAND4 => self
                .dispatch_command4(command)
                .map(|result| Some(SoundDispatchOutcome::Command4(result))),
            other => Err(SoundClockError::UnsupportedCommand(other).into()),
        }
    }

    fn dispatch_logical(
        &mut self,
        active: ActiveLogicalCommand,
    ) -> Result<SoundDispatchOutcome, SoundServiceError> {
        if active.command.opcode == COMMAND0 {
            return self.dispatch_logical_zero(active);
        }
        if !matches!(
            active.command.opcode,
            COMMAND2 | COMMAND4 | COMMAND8 | COMMAND9 | COMMAND10
        ) {
            return Err(SoundServiceError::Frontier(SoundFrontier::LogicalCommand(
                active,
            )));
        }
        let logical = active
            .command
            .record
            .ok_or(SoundServiceError::InvalidConfig(
                "nonzero logical command has a null record pointer",
            ))?;
        let voice = self
            .voice_record(logical)?
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalVoiceStorage { record: logical },
            ))?;
        match active.command.opcode {
            COMMAND2 => return self.dispatch_logical_command2(active, voice),
            COMMAND4 => return self.dispatch_logical_command4(active, voice),
            COMMAND8 | COMMAND9 | COMMAND10 => {}
            _ => {
                return Err(SoundServiceError::InvalidConfig(
                    "logical dispatch escaped its opcode gate",
                ));
            }
        }
        let (payload_pc, handler_pc) = match active.command.opcode {
            COMMAND8 => (0x0004_E36C, 0x0004_E354),
            COMMAND9 => (0x0004_E410, 0x0004_E3F8),
            COMMAND10 => (0x0004_E5C8, 0x0004_E5AC),
            _ => {
                return Err(SoundServiceError::InvalidConfig(
                    "parameter dispatch escaped its opcode gate",
                ));
            }
        };
        let chronology_before = self.chronology_before()?;
        let value_04 = self.logical_payload(active, 4, payload_pc)?;
        self.sync_logical_record(logical, None)?;
        let result = match active.command.opcode {
            COMMAND8 => self
                .stream
                .execute_command8(voice, value_04)
                .map_err(SoundServiceError::from),
            COMMAND9 => self
                .stream
                .execute_command9(voice, value_04)
                .map_err(SoundServiceError::from),
            COMMAND10 => (|| {
                // 4E5D0 writes +30 before the possibly unavailable payload read4E5D4.
                self.stream.execute_command10_prefix(voice, value_04)?;
                let value_08 = self.logical_payload(active, 8, 0x0004_E5D4)?;
                self.stream.execute_command10_tail(voice, value_08)?;
                Ok(())
            })(),
            _ => {
                return Err(SoundServiceError::InvalidConfig(
                    "parameter dispatch escaped its opcode gate",
                ));
            }
        };
        let synchronized = self.update_logical_from_voice(logical, voice);
        let result: Result<(), SoundServiceError> = (|| {
            result?;
            synchronized?;
            Ok(())
        })();
        if let Err(error) = &result {
            self.trace_transition(
                "handler_error",
                Some(logical),
                Some(voice),
                Some(handler_pc),
                SoundChronologyPayload::HandlerError {
                    command: active.command,
                    handler_pc,
                    return_pc: 0x0004_F280,
                    error: error.clone(),
                },
                chronology_before.clone(),
            )?;
        }
        result?;
        self.events
            .push(SoundServiceEvent::LogicalCommandDispatched {
                command: active.command,
                record: voice,
                handler_pc,
                return_pc: 0x0004_F280,
            });
        self.pop_logical(active)?;
        self.trace_transition(
            "handler",
            Some(logical),
            Some(voice),
            Some(handler_pc),
            SoundChronologyPayload::Handler {
                command: active.command,
                handler_pc,
                return_pc: 0x0004_F280,
            },
            chronology_before,
        )?;
        self.finish_logical_dispatch(active)?;
        Ok(SoundDispatchOutcome::Parameter {
            command: active.command,
            record: voice,
        })
    }

    fn dispatch_logical_zero(
        &mut self,
        active: ActiveLogicalCommand,
    ) -> Result<SoundDispatchOutcome, SoundServiceError> {
        if active.command.record.is_some() {
            return Err(SoundServiceError::InvalidConfig(
                "zero command unexpectedly has a record pointer",
            ));
        }
        let chronology_before = self.chronology_before()?;
        let delay = self.stream.driver().minimum_delay;
        self.pop_logical(active)?;
        // 4DE64 ignores a full-pool insertion failure. Only the later dispatcher pop frees a
        // queue block; the separate current block must not manufacture free capacity first.
        self.logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .insert_command(active.command, delay, 0x0004_DE64)?;
        self.events.push(SoundServiceEvent::LogicalZeroDispatched {
            command: active.command,
            handler_pc: 0x0004_DE54,
            return_pc: 0x0004_F280,
        });
        self.trace_transition(
            "handler",
            None,
            None,
            Some(0x0004_DE54),
            SoundChronologyPayload::Handler {
                command: active.command,
                handler_pc: 0x0004_DE54,
                return_pc: 0x0004_F280,
            },
            chronology_before,
        )?;
        self.finish_logical_dispatch(active)?;
        Ok(SoundDispatchOutcome::RecordlessZero(active.command))
    }

    fn dispatch_logical_command2(
        &mut self,
        mut active: ActiveLogicalCommand,
        voice: VoiceRecordId,
    ) -> Result<SoundDispatchOutcome, SoundServiceError> {
        let logical = active
            .command
            .record
            .ok_or(SoundServiceError::InvalidConfig(
                "command2 has a null record pointer",
            ))?;
        let chronology_before = self.chronology_before()?;
        self.sync_logical_record(logical, None)?;
        let mut command_word_4 = active.command.value_04.unwrap_or(0);
        let result = self.run_stream_command2(voice, &mut command_word_4);
        let command_written = self
            .stream
            .operations()
            .iter()
            .any(|operation| matches!(operation, StreamOperation::CommandValue { .. }));
        let value_written = if command_written {
            active.command.value_04 = Some(command_word_4);
            if let Some(current) = self.current_logical.as_mut() {
                if current.command.record != Some(logical) {
                    return Err(SoundServiceError::InvalidConfig(
                        "command value store changed current record identity",
                    ));
                }
                current.command.value_04 = Some(command_word_4);
                Ok(())
            } else {
                self.logical
                    .as_mut()
                    .ok_or(SoundServiceError::Frontier(
                        SoundFrontier::LogicalProducerRequired,
                    ))?
                    .write_head_value_04(logical, command_word_4)
                    .map_err(SoundServiceError::from)
            }
        } else {
            Ok(())
        };
        let synchronized = self.update_logical_from_voice(logical, voice);
        let result: Result<Command2Outcome, SoundServiceError> = (|| {
            let outcome = result?;
            value_written?;
            synchronized?;
            Ok(outcome)
        })();
        if let Err(error) = &result {
            self.trace_transition(
                "handler_error",
                Some(logical),
                Some(voice),
                Some(0x0004_E06C),
                SoundChronologyPayload::HandlerError {
                    command: active.command,
                    handler_pc: 0x0004_E06C,
                    return_pc: 0x0004_F280,
                    error: error.clone(),
                },
                chronology_before.clone(),
            )?;
        }
        let outcome = result?;
        let command4_delay = match &outcome {
            Command2Outcome::Started(_) => self.logical_command4_delay(voice)?,
            _ => None,
        };
        self.pop_logical(active)?;
        let outcome = match outcome {
            Command2Outcome::Suppressed => SoundRequestOutcome::Suppressed { record: voice },
            Command2Outcome::Retry { retry, delay, .. } => {
                self.logical
                    .as_mut()
                    .ok_or(SoundServiceError::Frontier(
                        SoundFrontier::LogicalProducerRequired,
                    ))?
                    .insert_command(active.command, delay, 0x0004_E2B0)?;
                SoundRequestOutcome::Retry {
                    record: voice,
                    retry,
                    delay,
                }
            }
            Command2Outcome::RecordCompletionRequired { .. } => {
                let removed_commands = self
                    .logical
                    .as_mut()
                    .ok_or(SoundServiceError::Frontier(
                        SoundFrontier::LogicalProducerRequired,
                    ))?
                    .remove_commands(logical)?;
                let previous = self.stream.record(voice)?.clone();
                // Direct 4DF84 is not command4: 4DFB8 skips all cleanup when state is zero.
                // In particular, exhaustion must retain active flags and global90.
                if previous.state != 0 {
                    self.apply_completion(voice, previous.state, previous.flags)?;
                    self.write_record_state(voice, 0, 0x0004_E044)?;
                    self.stream.record_mut(voice)?.flags = previous.flags & 0x9FFF_FE05;
                }
                self.update_logical_from_voice(logical, voice)?;
                self.events.push(SoundServiceEvent::ExhaustionCompleted {
                    record: voice,
                    removed_commands,
                });
                SoundRequestOutcome::Exhausted {
                    record: voice,
                    removed_commands,
                }
            }
            Command2Outcome::Started(_) => {
                let delay = command4_delay;
                if let Some(delay) = delay {
                    let mut command = active.command;
                    command.opcode = COMMAND4;
                    self.logical
                        .as_mut()
                        .ok_or(SoundServiceError::Frontier(
                            SoundFrontier::LogicalProducerRequired,
                        ))?
                        .insert_command(command, delay, 0x0004_E2B0)?;
                }
                self.events.push(SoundServiceEvent::Command4Scheduled {
                    record: voice,
                    delay,
                });
                SoundRequestOutcome::Started {
                    record: voice,
                    command4_delay: delay,
                }
            }
        };
        self.events
            .push(SoundServiceEvent::LogicalCommandDispatched {
                command: active.command,
                record: voice,
                handler_pc: 0x0004_E06C,
                return_pc: 0x0004_F280,
            });
        self.trace_transition(
            "handler",
            Some(logical),
            Some(voice),
            Some(0x0004_E06C),
            SoundChronologyPayload::Handler {
                command: active.command,
                handler_pc: 0x0004_E06C,
                return_pc: 0x0004_F280,
            },
            chronology_before,
        )?;
        self.finish_logical_dispatch(active)?;
        Ok(SoundDispatchOutcome::Command2(outcome))
    }

    fn dispatch_logical_command4(
        &mut self,
        active: ActiveLogicalCommand,
        voice: VoiceRecordId,
    ) -> Result<SoundDispatchOutcome, SoundServiceError> {
        let logical = active
            .command
            .record
            .ok_or(SoundServiceError::InvalidConfig(
                "command4 has a null record pointer",
            ))?;
        let chronology_before = self.chronology_before()?;
        let record = self.stream.record(voice)?.clone();
        let state = self.driver_record(&record)?;
        let transition = if state.stream_linked {
            self.pop_logical(active)?;
            let delay = self.stream.driver().minimum_delay;
            self.logical
                .as_mut()
                .ok_or(SoundServiceError::Frontier(
                    SoundFrontier::LogicalProducerRequired,
                ))?
                .insert_command(active.command, delay, 0x0004_E314)?;
            Command4Transition::Requeued {
                record: RecordId::new(voice.index()),
                delay,
            }
        } else if let Some(transition) = complete_record(CompletionInput {
            flags: state.flags,
            state: state.state,
            stream_linked: false,
        }) {
            self.write_record_state(voice, 3, 0x0004_E338)?;
            self.pop_logical(active)?;
            self.logical
                .as_mut()
                .ok_or(SoundServiceError::Frontier(
                    SoundFrontier::LogicalProducerRequired,
                ))?
                .remove_commands(logical)?;
            self.apply_completion(voice, 3, state.flags)?;
            self.write_record_state(voice, transition.state, 0x0004_E044)?;
            self.stream.record_mut(voice)?.flags = transition.flags;
            Command4Transition::Completed {
                record: RecordId::new(voice.index()),
                transition,
            }
        } else {
            self.pop_logical(active)?;
            Command4Transition::Suppressed {
                record: RecordId::new(voice.index()),
            }
        };
        self.update_logical_from_voice(logical, voice)?;
        self.events
            .push(SoundServiceEvent::LogicalCommandDispatched {
                command: active.command,
                record: voice,
                handler_pc: 0x0004_E2E0,
                return_pc: 0x0004_F280,
            });
        self.trace_transition(
            "handler",
            Some(logical),
            Some(voice),
            Some(0x0004_E2E0),
            SoundChronologyPayload::Handler {
                command: active.command,
                handler_pc: 0x0004_E2E0,
                return_pc: 0x0004_F280,
            },
            chronology_before,
        )?;
        let pop_before = self.chronology_before()?;
        let next = self.advance_logical_after_handler()?;
        let Some(next) = next else {
            self.last_delay = 0;
            self.pending_logical = Some(active);
            self.trace_transition(
                "next_pop",
                Some(logical),
                Some(voice),
                Some(0x0004_F284),
                SoundChronologyPayload::NextPop {
                    executed: active.command,
                    next: None,
                },
                pop_before,
            )?;
            return Err(SoundClockError::DispatchLimit {
                pending: Command {
                    opcode: COMMAND4,
                    record: RecordId::new(voice.index()),
                },
                budget: 1,
            }
            .into());
        };
        self.last_delay = next.relative_delay;
        self.trace_transition(
            "next_pop",
            Some(logical),
            Some(voice),
            Some(0x0004_F284),
            SoundChronologyPayload::NextPop {
                executed: active.command,
                next: Some(next),
            },
            pop_before,
        )?;
        let result = DispatchTransition {
            delay: next.relative_delay,
            commands: vec![transition],
        };
        self.events
            .push(SoundServiceEvent::Command4(result.clone()));
        Ok(SoundDispatchOutcome::Command4(result))
    }

    fn logical_payload(
        &self,
        active: ActiveLogicalCommand,
        offset: u16,
        pc: u32,
    ) -> Result<u32, SoundServiceError> {
        let value = match offset {
            4 => active.command.value_04,
            8 => active.command.value_08,
            _ => None,
        };
        value.ok_or(SoundServiceError::Frontier(
            SoundFrontier::MissingLogicalPayload {
                command: active,
                offset,
                pc,
            },
        ))
    }

    fn pop_logical(&mut self, active: ActiveLogicalCommand) -> Result<(), SoundServiceError> {
        if self.current_logical.is_some() {
            if self.current_logical != Some(active) {
                return Err(SoundServiceError::InvalidConfig(
                    "logical current block changed during dispatch",
                ));
            }
            // Explicit current storage is already outside the queue. Handler insertions and
            // removals precede 4F284; defer the real next-pop until the handler has finished.
            return Ok(());
        }
        let removed = self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .pop_command();
        if removed != Some(active) {
            return Err(SoundServiceError::InvalidConfig(
                "logical command changed during dispatch",
            ));
        }
        Ok(())
    }

    fn finish_logical_dispatch(
        &mut self,
        active: ActiveLogicalCommand,
    ) -> Result<(), SoundServiceError> {
        let chronology_before = self.chronology_before()?;
        let record = match active.command.record {
            Some(logical) => self.voice_record(logical)?,
            None => None,
        };
        let next = self.advance_logical_after_handler()?;
        // 4F290 stores every pop result. An empty4D394 leaves the current block unchanged;
        // the next bounded invocation must report that pending loop rather than idle success.
        self.last_delay = next.map_or(0, |next| next.relative_delay);
        if next.is_none() {
            self.pending_logical = Some(active);
        }
        self.trace_transition(
            "next_pop",
            active.command.record,
            record,
            Some(0x0004_F284),
            SoundChronologyPayload::NextPop {
                executed: active.command,
                next,
            },
            chronology_before,
        )
    }

    fn advance_logical_after_handler(
        &mut self,
    ) -> Result<Option<ActiveLogicalCommand>, SoundServiceError> {
        let producer = self.logical.as_mut().ok_or(SoundServiceError::Frontier(
            SoundFrontier::LogicalProducerRequired,
        ))?;
        if self.current_logical.is_some() {
            let next = producer.pop_command();
            if let Some(next) = next {
                self.current_logical = Some(next);
            }
            // Empty 4D394 leaves driver+3C pointing at the just-executed block.
            Ok(next)
        } else {
            // The legacy adapter removed its head-as-current before handler queue changes.
            Ok(producer.queue().active().first().copied())
        }
    }

    fn logical_command4_delay(
        &self,
        record: VoiceRecordId,
    ) -> Result<Option<u32>, SoundServiceError> {
        let current = self.stream.record(record)?;
        if current.channel_count == 0 || current.schedule_mode == 0 || current.sample.is_none() {
            return Ok(None);
        }
        let sample = current
            .sample
            .ok_or(SoundServiceError::InvalidConfig("tail sample disappeared"))?;
        let sample =
            self.samples
                .get(sample.data.index())
                .ok_or(SoundClockError::InvalidSample(SampleId::new(
                    sample.data.index(),
                )))?;
        Ok(command4_delay(Command4TimingInput {
            sample_count: sample.sample_count,
            rate_divisor: current.rate_divisor,
            schedule_mode: current.schedule_mode,
            minimum_delay: self.stream.driver().minimum_delay,
        }))
    }

    /// Runs the mandatory `4D8AC` prefix and issues its currently reachable hardware requests.
    pub fn hardware_pass(&mut self) -> Result<SoundHardwarePass, SoundServiceError> {
        if !self.pending_actions.is_empty() {
            return Err(SoundServiceError::BackendPending);
        }
        if self.config.context_queue_34 != 0 {
            return Err(SoundServiceError::Frontier(SoundFrontier::ContextQueue {
                pending: self.config.context_queue_34,
            }));
        }
        let mut pass = SoundHardwarePass::default();
        if self.restore_after_backend {
            pass.restored_nodes = self.restore_available()?;
            self.restore_after_backend = false;
            return Ok(pass);
        }
        let mask28 = self.stream.pool().mask_28();
        if mask28 != 0 {
            let action = self.next_token()?;
            let request = SoundBackendRequest::Mask28 {
                action,
                mask: mask28,
            };
            self.issue(
                request,
                PendingAction::Mask28 {
                    token: action,
                    mask: mask28,
                },
            )?;
            pass.requests.push(SoundBackendRequest::Mask28 {
                action,
                mask: mask28,
            });
        }
        for node in self.stream.pool().active().to_vec() {
            let current = self.stream.node(node)?.clone();
            if current.flags_18 != 0 {
                let action = self.next_token()?;
                let request = SoundBackendRequest::ApplyNode {
                    action,
                    node,
                    voice_bit: self.stream.pool().node(node)?.voice_bit(),
                    flags_18: current.flags_18,
                    volume_left: current.volume_left,
                    volume_right: current.volume_right,
                    pitch: current.pitch,
                    sample_data: current.sample_data,
                    loop_target: current.loop_target,
                    flags_4e: current.flags_4e,
                    flags_50: current.flags_50,
                };
                self.issue(
                    request.clone(),
                    PendingAction::Node {
                        token: action,
                        node,
                    },
                )?;
                pass.requests.push(request);
            }
            let hardware_word = self.stream.pool().node(node)?.hardware_word();
            let masked = self.stream.pool().mask_24() & self.stream.pool().node(node)?.voice_bit();
            if masked == 0 && hardware_word != Some(crate::sound_voice::STREAM_PENDING) {
                let Some(_) = hardware_word else {
                    pass.frontier = Some(SoundFrontier::MissingNodeWord { node });
                    return Ok(pass);
                };
                let request = self.status_for_node(node)?;
                let action = self.next_token()?;
                let backend = SoundBackendRequest::Status { action, request };
                self.issue(
                    backend.clone(),
                    PendingAction::Status {
                        token: action,
                        request,
                    },
                )?;
                pass.requests.push(backend);
            }
        }
        if self.config.context_event_7c != 0 {
            pass.frontier = Some(SoundFrontier::ContextEvent {
                value: self.config.context_event_7c,
            });
            return Ok(pass);
        }
        let mask2c = self.stream.context().mask_2c;
        if mask2c & 0x8000_0000 != 0 {
            let chronology_before = self.chronology_before()?;
            let value = mask2c & 0x7FFF_FFFF;
            self.stream.context_mut().mask_2c = value;
            self.events.push(SoundServiceEvent::ContextMask2c {
                previous: mask2c,
                value,
            });
            self.trace_transition(
                "context",
                None,
                None,
                Some(0x0004_D9C0),
                SoundChronologyPayload::ContextMask2c {
                    previous: mask2c,
                    value,
                },
                chronology_before,
            )?;
            let action = self.next_token()?;
            let request = SoundBackendRequest::StreamMask2c {
                action,
                mask: value,
            };
            self.issue(
                request.clone(),
                PendingAction::StreamMask2c { token: action },
            )?;
            pass.requests.push(request);
        }
        let mask24 = self.stream.pool().mask_24();
        if mask24 != 0 {
            let action = self.next_token()?;
            let request = SoundBackendRequest::Mask24 {
                action,
                mask: mask24,
            };
            self.issue(
                request.clone(),
                PendingAction::Mask24 {
                    token: action,
                    mask: mask24,
                },
            )?;
            pass.requests.push(request);
        }
        if !self.stream.pool().recyclable().is_empty() {
            if self.pending_actions.is_empty() {
                pass.restored_nodes = self.restore_available()?;
            } else {
                self.restore_after_backend = true;
            }
        }
        Ok(pass)
    }

    /// Accepts a late or out-of-order result only for the exact current action and reset epoch.
    pub fn complete_backend(
        &mut self,
        action: SoundActionToken,
        completion: SoundBackendCompletion,
    ) -> Result<(), SoundServiceError> {
        if action.epoch != self.epoch {
            return Err(SoundServiceError::StaleAction(action));
        }
        let position = self
            .pending_actions
            .iter()
            .position(|pending| pending.token() == action)
            .ok_or(SoundServiceError::UnknownAction(action))?;
        let pending = self
            .pending_actions
            .get(position)
            .cloned()
            .ok_or(SoundServiceError::UnknownAction(action))?;
        match (pending, completion) {
            (PendingAction::Node { node, .. }, SoundBackendCompletion::Complete) => {
                self.stream.node_mut(node)?.flags_18 = 0;
                self.stream.pool_mut().set_node_flags_18(node, 0)?;
            }
            (PendingAction::Mask28 { mask, .. }, SoundBackendCompletion::Complete) => {
                if mask != self.stream.pool().mask_28() {
                    return Err(SoundServiceError::UnknownAction(action));
                }
                self.stream.pool_mut().set_mask_28(0);
            }
            (PendingAction::StreamMask2c { .. }, SoundBackendCompletion::Complete) => {}
            (PendingAction::Mask24 { mask, .. }, SoundBackendCompletion::Complete) => {
                self.stream.complete_mask24(mask)?;
            }
            (PendingAction::Status { request, .. }, SoundBackendCompletion::Status(status)) => {
                self.stream.complete_spu_status(request, status)?;
            }
            (pending, _) => return Err(SoundServiceError::ActionResultMismatch(pending.token())),
        }
        self.pending_actions.remove(position);
        if let Some(index) = self
            .action_requests
            .iter()
            .position(|request| request.action() == action)
        {
            self.action_requests.remove(index);
        }
        self.events
            .push(SoundServiceEvent::BackendCompleted(action));
        Ok(())
    }

    /// Runs the legacy owner mask adapter. Logical callers use [`SoundService::logical_status`].
    pub fn owner_status(
        &mut self,
        record: VoiceRecordId,
        request_flags: u32,
    ) -> Result<Option<StatusTransition>, SoundServiceError> {
        if self.logical.is_some() {
            return Err(SoundServiceError::Frontier(
                SoundFrontier::LogicalStatusRequired,
            ));
        }
        if self.owner.owner().handle == 0 || self.owner.owner().voice_mask == 0 {
            return Ok(None);
        }
        let current = self.stream.record(record)?;
        let voice = self.owner_voice(record)?;
        let transition = self.owner.status(StatusInput {
            request_flags,
            record: OwnerVoiceRecord {
                flags: current.flags,
                voice,
                activity: u32::from(current.sample.is_some()),
            },
        })?;
        if let Some(transition) = transition {
            self.events.push(SoundServiceEvent::OwnerStatus(transition));
        }
        Ok(transition)
    }

    /// Restores the explicit fresh inputs and invalidates previous requests and backend tokens.
    pub fn reset(&mut self) -> Result<(), SoundServiceError> {
        if self.driver_table.is_some() {
            return Err(SoundServiceError::DriverTableReinitializationRequired);
        }
        let epoch = self
            .epoch
            .checked_add(1)
            .ok_or(SoundServiceError::ResetEpochExhausted)?;
        if let Some(mut logical) = self.logical.clone() {
            logical.reset()?;
            if logical.epoch() != epoch {
                return Err(SoundServiceError::InvalidConfig(
                    "logical and service reset epochs diverged",
                ));
            }
            *self = Self::new_with_logical(self.config.clone(), logical)?;
        } else {
            *self = Self::new(self.config.clone())?;
        }
        self.epoch = epoch;
        Ok(())
    }

    fn ensure_no_legacy_commands(&self) -> Result<(), SoundServiceError> {
        if self.pending_command.is_some()
            || self.pending_logical.is_some()
            || !self.queue.active().is_empty()
        {
            Err(SoundServiceError::Frontier(SoundFrontier::CommandPending))
        } else {
            Ok(())
        }
    }

    fn sync_logical_events(&mut self, event_start: usize) -> Result<(), SoundServiceError> {
        let producer = self.logical.as_ref().ok_or(SoundServiceError::Frontier(
            SoundFrontier::LogicalProducerRequired,
        ))?;
        self.stream.context_mut().flags_90 = producer.global_flags_90();
        let events: Vec<_> = producer
            .events()
            .iter()
            .skip(event_start)
            .cloned()
            .collect();
        for event in events {
            match event {
                SoundRequestEvent::RecordProduced {
                    record,
                    resource,
                    selector,
                    ..
                } => self.sync_logical_record(record, Some((resource, selector)))?,
                SoundRequestEvent::RecordFlagsWritten { record, .. }
                | SoundRequestEvent::GroupRecordInitialized { record, .. }
                | SoundRequestEvent::LogicalRecordAllocated { record, .. }
                    if self.voice_record(record)?.is_some() =>
                {
                    self.sync_logical_record(record, None)?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn sync_logical_samples(&mut self) -> Result<(), SoundServiceError> {
        let producer = self.logical.as_ref().ok_or(SoundServiceError::Frontier(
            SoundFrontier::LogicalProducerRequired,
        ))?;
        while self.samples.len() < producer.samples_len() {
            let selected = producer
                .sample(SampleDataId::new(self.samples.len()))?
                .selected
                .mode0()?;
            self.samples.push(SampleData {
                sample_count: selected.sample_count,
                pitch_flags: selected.raw.pitch_flags,
                loop_halfword: selected.raw.loop_halfword(),
            });
        }
        Ok(())
    }

    fn bind_logical_voice(
        &mut self,
        record: LogicalRecordId,
    ) -> Result<VoiceRecordId, SoundServiceError> {
        for index in 0..self.record_count {
            let voice = VoiceRecordId::new(index);
            if self
                .logical_to_voice
                .iter()
                .flatten()
                .any(|mapped| *mapped == voice)
            {
                continue;
            }
            let current = self.stream.pool().record(voice)?;
            if current.state() == 0 && current.channels().iter().all(Option::is_none) {
                let slot = self
                    .logical_to_voice
                    .get_mut(record.index())
                    .ok_or(SoundRequestError::UnknownRecord(record))?;
                *slot = Some(voice);
                return Ok(voice);
            }
        }
        Err(SoundServiceError::Frontier(
            SoundFrontier::LogicalVoiceStorage { record },
        ))
    }

    fn sync_logical_record(
        &mut self,
        record: LogicalRecordId,
        produced: Option<(SoundResourceId, i16)>,
    ) -> Result<(), SoundServiceError> {
        self.sync_logical_samples()?;
        let voice = match self.voice_record(record)? {
            Some(voice) => voice,
            None => self.bind_logical_voice(record)?,
        };
        let stream = self
            .logical
            .as_ref()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .stream_record(record, voice)?;
        let event = match (produced, stream.sample) {
            (Some((resource, selector)), Some(sample)) => {
                Some(SoundServiceEvent::RecordConstructed {
                    record: voice,
                    resource,
                    selector,
                    sample: sample.data,
                    rate_divisor: stream.rate_divisor,
                    volume_select: stream.volume_select,
                })
            }
            (Some(_), None) => {
                return Err(SoundServiceError::InvalidConfig(
                    "produced logical record has no sample",
                ));
            }
            (None, _) => None,
        };
        self.upsert_record(stream)?;
        if let (Some(slot), Some(selection)) =
            (self.selected_resources.get_mut(voice.index()), produced)
        {
            *slot = Some(selection);
        }
        if let Some(event) = event {
            self.events.push(event);
        }
        Ok(())
    }

    fn update_logical_from_voice(
        &mut self,
        record: LogicalRecordId,
        voice: VoiceRecordId,
    ) -> Result<(), SoundServiceError> {
        let current = self.stream.record(voice)?.clone();
        let target = self
            .logical
            .as_mut()
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::LogicalProducerRequired,
            ))?
            .record_mut(record)?;
        target.flags = current.flags;
        target.pitch = current.pitch;
        target.rate_divisor = Some(current.rate_divisor);
        target.volume_left = current.volume_left;
        target.volume_right = current.volume_right;
        target.balance_left = Some(current.balance_left);
        target.balance_right = Some(current.balance_right);
        target.state = current.state;
        target.volume_select = Some(current.volume_select);
        target.channel_count = current.channel_count;
        target.retry = Some(current.retry);
        target.schedule_mode = Some(current.schedule_mode);
        target.stream_flag = Some(current.stream_flag);
        target.sample = current.sample.map(|sample| sample.data);
        target.sample_known = true;
        Ok(())
    }

    fn ensure_no_backend_pending(&self) -> Result<(), SoundServiceError> {
        if self.pending_actions.is_empty() && !self.restore_after_backend {
            Ok(())
        } else {
            Err(SoundServiceError::BackendPending)
        }
    }

    fn restore_available(&mut self) -> Result<usize, SoundServiceError> {
        let count = self.stream.pool().recyclable().len();
        if count != 0 {
            self.stream.pool_mut().restore_recyclable_to_available();
            self.events
                .push(SoundServiceEvent::AvailableRestored { count });
        }
        Ok(count)
    }

    fn next_token(&mut self) -> Result<SoundActionToken, SoundServiceError> {
        let token = SoundActionToken {
            id: self.next_action,
            epoch: self.epoch,
        };
        self.next_action = self
            .next_action
            .checked_add(1)
            .ok_or(SoundServiceError::ActionExhausted)?;
        Ok(token)
    }

    fn issue(
        &mut self,
        request: SoundBackendRequest,
        pending: PendingAction,
    ) -> Result<(), SoundServiceError> {
        let chronology_before = self.chronology_before()?;
        let record = match &request {
            SoundBackendRequest::ApplyNode { node, .. } => self.stream.pool().node(*node)?.owner(),
            SoundBackendRequest::Status { request, .. } => Some(request.record),
            _ => None,
        };
        let object = record.and_then(|voice| {
            self.logical_to_voice
                .iter()
                .position(|mapped| *mapped == Some(voice))
                .map(LogicalRecordId::new)
        });
        let pc = request.call_pc();
        self.pending_actions.push(pending);
        self.action_requests.push(request.clone());
        self.events
            .push(SoundServiceEvent::BackendRequested(request.clone()));
        self.trace_transition(
            "backend",
            object,
            record,
            Some(pc),
            SoundChronologyPayload::Backend(request),
            chronology_before,
        )
    }

    fn status_for_node(&self, node: VoiceNodeId) -> Result<SpuStatusRequest, SoundServiceError> {
        let owner = self
            .stream
            .pool()
            .node(node)?
            .owner()
            .ok_or(SoundServiceError::InvalidConfig("active node has no owner"))?;
        let channels = self.stream.pool().record(owner)?.channels();
        let channel = channels
            .iter()
            .position(|candidate| *candidate == Some(node))
            .ok_or(SoundServiceError::InvalidConfig(
                "active node has no record channel",
            ))?;
        let channel = u8::try_from(channel)
            .map_err(|_| SoundServiceError::InvalidConfig("channel index exceeds u8"))?;
        match self.stream.next_boundary(owner, channel)? {
            crate::sound_voice::VoiceBoundary::SpuStatus(request) => Ok(request),
            _ => Err(SoundServiceError::InvalidConfig(
                "status gate changed during issue",
            )),
        }
    }

    fn owner_voice(&self, record: VoiceRecordId) -> Result<u16, SoundServiceError> {
        self.config
            .records
            .get(record.index())
            .and_then(|record| record.owner_voice)
            .ok_or(SoundServiceError::Frontier(
                SoundFrontier::MissingOwnerVoice { record },
            ))
    }

    fn schedule_command4(
        &mut self,
        record: VoiceRecordId,
    ) -> Result<Option<u32>, SoundServiceError> {
        let current = self.stream.record(record)?;
        if current.channel_count == 0 || current.schedule_mode == 0 || current.sample.is_none() {
            return Ok(None);
        }
        if self.pending_command.is_some() {
            return Err(SoundServiceError::Frontier(SoundFrontier::CommandPending));
        }
        let sample = current
            .sample
            .ok_or(SoundServiceError::InvalidConfig("tail sample disappeared"))?;
        let sample =
            self.samples
                .get(sample.data.index())
                .ok_or(SoundClockError::InvalidSample(SampleId::new(
                    sample.data.index(),
                )))?;
        let delay = command4_delay(Command4TimingInput {
            sample_count: sample.sample_count,
            rate_divisor: current.rate_divisor,
            schedule_mode: current.schedule_mode,
            minimum_delay: self.stream.driver().minimum_delay,
        });
        if let Some(delay) = delay {
            self.queue.insert(
                Command {
                    opcode: COMMAND4,
                    record: RecordId::new(record.index()),
                },
                delay,
            )?;
        }
        Ok(delay)
    }

    fn write_record_state(
        &mut self,
        record: VoiceRecordId,
        value: u8,
        pc: u32,
    ) -> Result<(), SoundServiceError> {
        let previous = self.stream.record(record)?.state;
        self.stream.record_mut(record)?.state = value;
        self.stream.pool_mut().set_record_state(record, value)?;
        self.events.push(SoundServiceEvent::RecordStateWritten {
            record,
            previous,
            value,
            pc,
        });
        Ok(())
    }

    fn dispatch_command4(
        &mut self,
        command: Command,
    ) -> Result<DispatchTransition, SoundServiceError> {
        self.pending_command = Some(command);
        let mut commands = Vec::new();
        loop {
            let current = self
                .pending_command
                .ok_or(SoundServiceError::InvalidConfig("missing pending command"))?;
            if commands.len() >= DEFAULT_DISPATCH_BUDGET {
                return Err(SoundClockError::DispatchLimit {
                    pending: current,
                    budget: DEFAULT_DISPATCH_BUDGET,
                }
                .into());
            }
            if current.opcode == COMMAND2 {
                return Err(SoundServiceError::Frontier(
                    SoundFrontier::ImmediateCommand2,
                ));
            }
            if current.opcode != COMMAND4 {
                return Err(SoundClockError::UnsupportedCommand(current.opcode).into());
            }
            let id = VoiceRecordId::new(current.record.index());
            let record = self.stream.record(id)?.clone();
            let state = self.driver_record(&record)?;
            commands
                .try_reserve(1)
                .map_err(|_| SoundClockError::Allocation)?;
            let transition = if state.stream_linked {
                let delay = self.stream.driver().minimum_delay;
                self.queue.insert(current, delay)?;
                Command4Transition::Requeued {
                    record: current.record,
                    delay,
                }
            } else if let Some(transition) = complete_record(CompletionInput {
                flags: state.flags,
                state: state.state,
                stream_linked: false,
            }) {
                // 4E338 precedes the 4DF84 call. Its state3 skips 4DC04, but not 4DB1C.
                self.write_record_state(id, 3, 0x4E338)?;
                self.queue.remove_record(current.record)?;
                self.apply_completion(id, 3, state.flags)?;
                self.write_record_state(id, transition.state, 0x4E044)?;
                self.stream.record_mut(id)?.flags = transition.flags;
                Command4Transition::Completed {
                    record: current.record,
                    transition,
                }
            } else {
                Command4Transition::Suppressed {
                    record: current.record,
                }
            };
            if let Some(logical) = self
                .logical_to_voice
                .iter()
                .position(|mapped| *mapped == Some(id))
                .map(LogicalRecordId::new)
            {
                self.update_logical_from_voice(logical, id)?;
            }
            commands.push(transition);
            let delay = if let Some(next) = self.queue.pop() {
                self.pending_command = Some(next.command);
                next.relative_delay
            } else {
                0
            };
            // Original delay slot4F290 stores zero as well as nonzero pop results.
            self.last_delay = delay;
            if delay != 0 {
                let result = DispatchTransition { delay, commands };
                self.events
                    .push(SoundServiceEvent::Command4(result.clone()));
                return Ok(result);
            }
        }
    }

    fn apply_completion(
        &mut self,
        record: VoiceRecordId,
        previous_state: u8,
        previous_flags: u32,
    ) -> Result<(), SoundServiceError> {
        if previous_state == 2 {
            let channels = self.stream.pool().record(record)?.channels().to_vec();
            for (channel, node) in channels.iter().copied().enumerate() {
                let channel = u8::try_from(channel)
                    .map_err(|_| SoundServiceError::InvalidConfig("channel index exceeds u8"))?;
                let Some(node) = node else {
                    continue;
                };
                let bit = self.stream.pool().node(node)?.voice_bit();
                let mask24 = self.stream.pool().mask_24() & !bit;
                let mask28 = self.stream.pool().mask_28() | bit;
                self.stream.pool_mut().set_mask_24(mask24);
                self.stream.pool_mut().set_mask_28(mask28);
                if self.stream.node(node)?.loop_target != LoopTarget::NonLoop {
                    self.stream.node_mut(node)?.loop_target = LoopTarget::NonLoop;
                    let flags = self.stream.node(node)?.flags_18 | 0x1_0000;
                    self.stream.node_mut(node)?.flags_18 = flags;
                    self.stream.pool_mut().set_node_flags_18(node, flags)?;
                }
                self.events.push(SoundServiceEvent::StreamStopped {
                    record,
                    channel,
                    node,
                });
            }
        }
        if previous_state != 0 {
            for (channel, node) in self
                .stream
                .pool()
                .record(record)?
                .channels()
                .to_vec()
                .into_iter()
                .enumerate()
            {
                let channel = u8::try_from(channel)
                    .map_err(|_| SoundServiceError::InvalidConfig("channel index exceeds u8"))?;
                if let Some(node) = node {
                    self.stream.release_channel(record, channel)?;
                    self.events.push(SoundServiceEvent::ChannelRecycled {
                        record,
                        channel,
                        node,
                    });
                }
            }
        }
        if previous_flags & 0x80 != 0 {
            self.stream.context_mut().flags_90 &= !4;
            if let Some(logical) = self.logical.as_mut() {
                logical.write_global_flags_90(self.stream.context().flags_90);
            }
        }
        Ok(())
    }

    fn driver_record(&self, record: &StreamRecord) -> Result<RecordState, SoundServiceError> {
        let first = self
            .stream
            .pool()
            .record(record.id)?
            .channels()
            .first()
            .copied()
            .flatten();
        let stream_linked = if let Some(node) = first {
            let word = self.stream.pool().node(node)?.hardware_word().ok_or(
                SoundServiceError::Frontier(SoundFrontier::MissingNodeWord { node }),
            )?;
            word != 0
        } else {
            false
        };
        let sample = if let Some(sample) = record.sample {
            let id = SampleId::new(sample.data.index());
            if self.samples.get(id.index()).is_none() {
                return Err(SoundClockError::InvalidSample(id).into());
            }
            Some(id)
        } else {
            None
        };
        Ok(RecordState {
            flags: record.flags,
            state: record.state,
            stream_linked,
            timing: RecordTiming {
                rate_divisor: record.rate_divisor,
                schedule_mode: record.schedule_mode,
            },
            sample,
        })
    }

    fn upsert_record(&mut self, record: StreamRecord) -> Result<(), SoundServiceError> {
        let mut records = self.current_records()?;
        if let Some(existing) = records.iter_mut().find(|current| current.id == record.id) {
            *existing = record;
        } else {
            records.push(record);
        }
        self.rebuild_stream(records)
    }

    fn rebuild_stream(&mut self, records: Vec<StreamRecord>) -> Result<(), SoundServiceError> {
        let nodes = self.current_nodes()?;
        self.stream = SoundStream::new(
            self.stream.pool().clone(),
            *self.stream.driver(),
            *self.stream.context(),
            records,
            nodes,
        )?;
        Ok(())
    }

    fn current_records(&self) -> Result<Vec<StreamRecord>, SoundServiceError> {
        let mut records = Vec::new();
        for index in 0..self.record_count {
            let id = VoiceRecordId::new(index);
            match self.stream.record(id) {
                Ok(record) => records.push(record.clone()),
                Err(SoundStreamError::UnknownRecord(_)) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(records)
    }

    fn current_nodes(&self) -> Result<Vec<StreamNode>, SoundServiceError> {
        let mut nodes = Vec::new();
        for index in 0..self.voice_count {
            nodes.push(self.stream.node(VoiceNodeId::new(index))?.clone());
        }
        Ok(nodes)
    }
}

struct ScaleFailure {
    error: SoundServiceError,
    pc: u32,
    object: Option<LogicalRecordId>,
}

fn scale_wrapper(
    input: SoundScaleInput,
    driver_table: &[u32],
) -> Result<(u32, u32), SoundServiceError> {
    let numerator = input.numerator.wrapping_shl(7);
    if input.divisor == 0 {
        return Err(SoundServiceError::ScaleDivideByZero);
    }
    let scale = (numerator / input.divisor).min(0x80);
    let table_offset = input.driver_index.wrapping_shl(2);
    let address = SCALE_DRIVER_TABLE.wrapping_add(table_offset);
    let relative = address.wrapping_sub(SCALE_DRIVER_TABLE);
    let word_index = relative >> 2;
    let index = usize::try_from(word_index).map_err(|_| SoundServiceError::ScaleTableAddress {
        index: input.driver_index,
        address,
    })?;
    let selected =
        driver_table
            .get(index)
            .copied()
            .ok_or(SoundServiceError::ScaleTableAddress {
                index: input.driver_index,
                address,
            })?;
    Ok((selected, scale))
}

fn queue_scale_records(
    producer: &mut SoundRequestProducer,
) -> Result<Vec<SoundScaleRecordOutcome>, ScaleFailure> {
    producer.begin_scale_commands();
    let mut outcomes = Vec::new();
    let mut current = producer.allocated_head();
    let mut steps = 0usize;
    while let Some(id) = current {
        if steps == producer.records_len() {
            return Err(ScaleFailure {
                error: SoundRequestError::InvalidList("cycle during scale setter").into(),
                pc: 0x0005_22A8,
                object: Some(id),
            });
        }
        let snapshot = match producer.record(id) {
            Ok(record) => *record,
            Err(error) => {
                return Err(ScaleFailure {
                    error: error.into(),
                    pc: 0x0005_226C,
                    object: Some(id),
                });
            }
        };
        steps = steps.checked_add(1).ok_or(ScaleFailure {
            error: SoundRequestError::InvalidList("scale traversal step overflow").into(),
            pc: 0x0005_22A0,
            object: Some(id),
        })?;
        current = snapshot.next;
        if snapshot.flags & 0x100 != 0 {
            outcomes.push(SoundScaleRecordOutcome {
                record: id,
                skipped: true,
                command_inserted: None,
            });
            continue;
        }
        producer.write_scale_record(id);
        let Some(volume) = snapshot.volume_select else {
            return Err(ScaleFailure {
                error: SoundRequestError::MissingRecordField {
                    record: id,
                    offset: 0x3B,
                    pc: 0x0005_228C,
                }
                .into(),
                pc: 0x0005_228C,
                object: Some(id),
            });
        };
        producer.write_scale_volume(volume);
        let inserted = producer
            .insert_scale_command()
            .map_err(|error| ScaleFailure {
                error: error.into(),
                pc: 0x0005_2298,
                object: Some(id),
            })?;
        outcomes.push(SoundScaleRecordOutcome {
            record: id,
            skipped: false,
            command_inserted: Some(inserted),
        });
    }
    Ok(outcomes)
}

fn mode0_record(
    id: VoiceRecordId,
    data: SampleDataId,
    selected: SelectedSample,
    state: u8,
) -> StreamRecord {
    StreamRecord {
        id,
        flags: 0,
        pitch: 0x1000,
        rate_divisor: selected.rate_divisor(),
        volume_left: 0x80,
        volume_right: 0x80,
        balance_left: 0x7F,
        balance_right: 0x7F,
        state,
        volume_select: 0x80,
        channel_count: 1,
        retry: 0,
        schedule_mode: selected.schedule_mode(),
        stream_flag: selected.raw.word_08 as u16 & 1,
        sample: Some(StreamSample::from_selected(data, selected)),
    }
}
