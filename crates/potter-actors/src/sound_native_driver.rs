//! Native `50840..50A50` driver construction with actual raw queue, records and shared pending.
//!
//! The driver directly owns disjoint prefix, queue header, current payload, suffix and record
//! regions. It never calls the legacy constructor or maintains a second semantic queue mirror.

use std::convert::Infallible;
use std::fmt;

use crate::sound_command_storage::{
    CommandQueue, CommandStorageError, QueueConstructionInput, RawPayload, Store,
};
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator, SoundRollbackOutcome};
use crate::sound_pending::Pending;
use crate::sound_voice_init::SoundContextIdentity;

/// Immutable constructor arguments at descriptor offsets zero and four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriverInput {
    /// Original mode at `a0+0`.
    pub mode: u32,
    /// Original record count at `a0+4`; allocation arithmetic wraps as in source.
    pub record_count: u32,
}

/// Required nested mode-1 service at `509CC`.
pub trait Mode1Service {
    /// Service-specific terminal failure.
    type Error;

    /// Executes against the same partial Driver, actual context and shared CPU allocator.
    fn mode1(
        &mut self,
        driver: &mut Driver,
        context: &mut ContextInitState,
        allocator: &mut SoundInitAllocator,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
}

/// Source-ordered constructor effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Shared CPU checkpoint/allocation/rollback action.
    Allocator(SoundAllocatorEvent),
    /// Completed raw queue store, including initial zero insert/pop.
    Queue(Store),
    /// Completed driver prefix, suffix or raw record store.
    Driver(Store),
    /// Completed actual context store, including callback head insertion.
    Context(ContextInitEvent),
    /// Completed shared pending store at `7E078`.
    Pending(Store),
    /// Completed nested native mode-1 effect on the actual owners.
    Mode1Effect(crate::sound_driver_mode1::Event),
    /// Required mode-1 call offered before its effects or failure.
    Mode1 {
        /// Original call instruction.
        pc: u32,
    },
}

/// Original null-return reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum NullReason {
    /// Null global context at `50874`.
    ContextAbsent,
    /// Null driver allocation at `5087C`.
    DriverAllocation,
    /// Null command allocation at `508A4`.
    CommandAllocation,
    /// Null record allocation at `508D8`.
    RecordAllocation,
    /// Zero nested mode-1 result at `509D4`.
    Mode1Zero,
}

/// Original null return with its partial Driver and actual rollback result when source requires it.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct NullOutcome {
    /// Null-return branch.
    pub reason: NullReason,
    /// Partial Driver after the completed source prefix.
    pub driver: Driver,
    /// `10844` result for command/record/mode-1-zero paths; absent otherwise.
    pub rollback: Option<SoundRollbackOutcome>,
}

/// Typed failure which always retains the full partial Driver and is never converted to fake null.
#[derive(Debug)]
pub struct ConstructionFailure<E> {
    /// First typed failure.
    pub error: Error<E>,
    /// Full partial Driver after the failure.
    pub driver: Driver,
}

/// Constructor error with independent mode-1 service error.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Actual context access failed.
    Context(ContextInitAccessError),
    /// Required context clock word has no reaching writer.
    MissingContext {
        /// Original read instruction.
        pc: u32,
        /// Context byte offset.
        offset: u32,
    },
    /// Raw queue or bounded driver/record storage failed.
    Storage(CommandStorageError),
    /// Shared pending payload access failed.
    Pending(CommandStorageError),
    /// Required nested mode-1 service failed after its own prefix.
    Mode1(E),
    /// Host record storage could not be reserved after the source allocations.
    HostAllocation {
        /// Source loop/allocation point.
        pc: u32,
    },
    /// Record link does not identify an actual allocated record.
    ForeignRecordLink {
        /// Source link store.
        pc: u32,
        /// Rejected raw address.
        address: u32,
    },
    /// Two actual allocation spans overlap.
    OverlappingAllocation {
        /// First allocation base.
        first: u32,
        /// Second allocation base.
        second: u32,
    },
    /// Subsequent method received a different context lifetime.
    ContextMismatch,
}
impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound driver construction: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for Error<E> {}

/// Successful constructor or original null return, each retaining its actual owner.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub enum Construction {
    /// Working raw Driver after callback linking and zero pending insert/pop.
    Complete(Driver),
    /// Original null return with partial owner and rollback evidence.
    Null(NullOutcome),
}

/// One raw `0x4C`-byte record in allocation order.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct RawRecord {
    address: u32,
    bytes: [Option<u8>; 0x4C],
}
impl RawRecord {
    fn new(address: u32, allocator: &mut SoundInitAllocator) -> Self {
        // The incoming backing moves before the first50924 store. Reused memory
        // inherits its actual retired bytes, without a new clear or a fixture.
        let bytes = std::array::from_fn(|offset| {
            allocator.take_allocation_byte(address.wrapping_add(offset as u32))
        });
        Self { address, bytes }
    }
    /// Actual record allocation address used by list links.
    pub const fn address(&self) -> u32 {
        self.address
    }
    /// Independently valid record bytes.
    pub const fn bytes(&self) -> &[Option<u8>; 0x4C] {
        &self.bytes
    }
    /// Reads a complete aligned record word when all four bytes are known.
    pub fn word(&self, offset: u32) -> Option<u32> {
        read_bytes(&self.bytes, 0, self.address, offset, 4).ok()
    }
}

/// Single move-only owner of a raw driver and its bounded allocations.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Driver {
    address: u32,
    command_address: u32,
    record_address: u32,
    prefix: [Option<u8>; 0x20],
    queue: Option<CommandQueue>,
    current: RawPayload,
    suffix: [Option<u8>; 0x18],
    records: Vec<RawRecord>,
    context_identity: Option<SoundContextIdentity>,
}
impl Driver {
    pub(crate) fn retire_record_backing(&mut self, allocator: &mut SoundInitAllocator) {
        for record in std::mem::take(&mut self.records) {
            allocator.retain_retired_payload(record.address, record.bytes);
        }
    }
    fn empty() -> Self {
        Self {
            address: 0,
            command_address: 0,
            record_address: 0,
            prefix: [None; 0x20],
            queue: None,
            current: RawPayload::unknown(),
            suffix: [None; 0x18],
            records: Vec::new(),
            context_identity: None,
        }
    }

    /// Actual `0x64` driver allocation result, zero before allocation.
    pub const fn address(&self) -> u32 {
        self.address
    }
    /// Actual command-node allocation result.
    pub const fn command_address(&self) -> u32 {
        self.command_address
    }
    /// Actual record allocation result.
    pub const fn record_address(&self) -> u32 {
        self.record_address
    }
    /// Disjoint driver bytes `+0x00..+0x1F`.
    pub const fn prefix(&self) -> &[Option<u8>; 0x20] {
        &self.prefix
    }
    /// Actual raw queue header at driver `+0x20` and its command nodes.
    pub const fn queue(&self) -> Option<&CommandQueue> {
        self.queue.as_ref()
    }
    /// Read-only current payload at driver `+0x3C`.
    pub const fn current(&self) -> &RawPayload {
        &self.current
    }
    /// Disjoint driver bytes `+0x4C..+0x63`.
    pub const fn suffix(&self) -> &[Option<u8>; 0x18] {
        &self.suffix
    }
    /// Raw records in allocation order, not semantic request order.
    pub fn records(&self) -> &[RawRecord] {
        &self.records
    }
    /// Reads one complete prefix word with independent validity.
    pub fn prefix_word(&self, offset: u32) -> Option<u32> {
        read_bytes(&self.prefix, 0, self.address, offset, 4).ok()
    }
    /// Reads one complete suffix word with independent validity.
    pub fn suffix_word(&self, offset: u32) -> Option<u32> {
        read_bytes(&self.suffix, 0, self.address.wrapping_add(0x4C), offset, 4).ok()
    }
    /// Checks the captured context lifetime for subsequent integrated operations.
    pub fn check_context(&self, context: &ContextInitState) -> Result<(), Error<Infallible>> {
        if self.context_identity.as_ref() == Some(context.identity()) {
            Ok(())
        } else {
            Err(Error::ContextMismatch)
        }
    }

    /// Borrows actual driver/record bytes after checking the context lifetime.
    /// Queue and current-command storage remain accessible only through their own operations.
    pub fn payload_access(
        &mut self,
        context: &ContextInitState,
    ) -> Result<PayloadAccess<'_>, Error<Infallible>> {
        self.check_context(context)?;
        Ok(PayloadAccess { driver: self })
    }

    pub(crate) fn read_payload_bits(
        &self,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, CommandStorageError> {
        let driver = self;
        for (base, bytes) in [
            (driver.address, driver.prefix.as_slice()),
            (driver.address.wrapping_add(0x4C), driver.suffix.as_slice()),
        ] {
            let offset = address.wrapping_sub(base);
            if (offset as usize) < bytes.len() {
                return read_bytes(bytes, pc, base, offset, width);
            }
        }
        for record in &driver.records {
            let offset = address.wrapping_sub(record.address);
            if offset < 0x4C {
                return read_bytes(&record.bytes, pc, record.address, offset, width);
            }
        }
        Err(CommandStorageError::ForeignAddress { pc, address })
    }

    /// Copies the actual shared pending payload into this driver's existing queue at `4D418`.
    /// Unknown residual bytes remain unknown; a zero old insertion link is a successful insertion.
    pub fn insert_pending(
        &mut self,
        context: &ContextInitState,
        pending: &Pending,
        delay: u32,
        entry_v0: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::sound_command_storage::InsertOutcome, Error<Infallible>> {
        self.check_context(context)?;
        self.queue
            .as_mut()
            .ok_or(Error::Storage(CommandStorageError::ForeignAddress {
                pc: 0x4D438,
                address: self.address.wrapping_add(0x20),
            }))?
            .insert(
                pending.payload(),
                crate::sound_pending::ADDRESS,
                delay,
                entry_v0,
                observe,
            )
            .map_err(Error::Storage)
    }

    /// Requeues the actual current payload at 4D418 with the caller's delay and inherited v0.
    pub fn requeue_current(
        &mut self,
        context: &ContextInitState,
        delay: u32,
        entry_v0: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::sound_command_storage::InsertOutcome, Error<Infallible>> {
        self.check_context(context)?;
        self.queue
            .as_mut()
            .ok_or(Error::Storage(CommandStorageError::ForeignAddress {
                pc: 0x4D438,
                address: self.address.wrapping_add(0x20),
            }))?
            .insert(
                &self.current,
                self.address.wrapping_add(0x3C),
                delay,
                entry_v0,
                observe,
            )
            .map_err(Error::Storage)
    }
    /// Executes `4D394` into this driver's actual current payload, preserving partial copies.
    /// `None` is the original empty-pop zero; `Some(0)` is a real immediate command.
    pub fn pop_current(
        &mut self,
        context: &ContextInitState,
        observe: &mut dyn FnMut(Store),
    ) -> Result<Option<u32>, Error<Infallible>> {
        self.check_context(context)?;
        self.queue
            .as_mut()
            .ok_or(Error::Storage(CommandStorageError::ForeignAddress {
                pc: 0x4D3AC,
                address: self.address.wrapping_add(0x20),
            }))?
            .pop(&mut self.current, self.address.wrapping_add(0x3C), observe)
            .map_err(Error::Storage)
    }

    pub(crate) fn store_current_bits(
        &mut self,
        context: &ContextInitState,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Error<Infallible>> {
        self.check_context(context)?;
        let store = self
            .current
            .store_bits(pc, offset, width, value)
            .map_err(Error::Storage)?;
        Ok(Store {
            pc,
            address: self.address.wrapping_add(0x3C).wrapping_add(offset),
            width,
            before: store.before,
            after: store.after,
        })
    }
    pub(crate) fn remove_commands(
        &mut self,
        context: &ContextInitState,
        record: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Error<Infallible>> {
        self.check_context(context)?;
        self.queue
            .as_mut()
            .ok_or(Error::Storage(CommandStorageError::ForeignAddress {
                pc: 0x4D524,
                address: self.address.wrapping_add(0x20),
            }))?
            .remove(record, observe)
            .map(|_| ())
            .map_err(Error::Storage)
    }

    /// Executes command-zero handler `4DE54` against this actual current payload and queue.
    /// Its entry `v0` for insertion is the driver pointer produced by `4DE58`.
    pub fn heartbeat_4de54(
        &mut self,
        context: &ContextInitState,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::sound_command_storage::InsertOutcome, Error<Infallible>> {
        self.check_context(context)?;
        let delay = read_bytes(
            &self.suffix,
            0x4DE60,
            self.address.wrapping_add(0x4C),
            12,
            4,
        )
        .map_err(Error::Storage)?;
        self.queue
            .as_mut()
            .ok_or(Error::Storage(CommandStorageError::ForeignAddress {
                pc: 0x4D438,
                address: self.address.wrapping_add(0x20),
            }))?
            .insert(
                &self.current,
                self.address.wrapping_add(0x3C),
                delay,
                self.address,
                observe,
            )
            .map_err(Error::Storage)
    }

    fn prefix_store<E>(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<E>> {
        let store = write_bytes(&mut self.prefix, pc, self.address, offset, width, value)
            .map_err(Error::Storage)?;
        observe(Event::Driver(store));
        Ok(())
    }
    fn suffix_store<E>(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<E>> {
        let store = write_bytes(
            &mut self.suffix,
            pc,
            self.address.wrapping_add(0x4C),
            offset,
            width,
            value,
        )
        .map_err(Error::Storage)?;
        observe(Event::Driver(store));
        Ok(())
    }
    fn record_store<E>(
        &mut self,
        index: usize,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<E>> {
        let address = self
            .record_address
            .wrapping_add((index as u32).wrapping_mul(0x4C));
        let record = self
            .records
            .get_mut(index)
            .ok_or(Error::ForeignRecordLink { pc, address })?;
        let store = write_bytes(&mut record.bytes, pc, record.address, offset, width, value)
            .map_err(Error::Storage)?;
        observe(Event::Driver(store));
        Ok(())
    }
}

/// Bounded mutable capability for a driver's disjoint prefix, suffix and record allocations.
/// Only [`Driver::payload_access`] creates it; equal guest addresses do not replace context identity.
pub struct PayloadAccess<'a> {
    driver: &'a mut Driver,
}
impl PayloadAccess<'_> {
    /// Number of physical records in this owner, for checked traversal of its actual list links.
    pub fn records_len(&self) -> usize {
        self.driver.records.len()
    }
    /// Actual driver address for source-relative field accesses.
    pub const fn address(&self) -> u32 {
        self.driver.address
    }
    /// Strict byte/halfword/word read from this driver's actual payloads.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, CommandStorageError> {
        self.driver.read_payload_bits(pc, address, width)
    }

    /// Copies one record byte with its validity, without promoting unknown contents to zero.
    pub fn copy_record_byte(
        &mut self,
        pc: u32,
        address: u32,
        byte: Option<u8>,
    ) -> Result<Store, CommandStorageError> {
        for record in &mut self.driver.records {
            let offset = address.wrapping_sub(record.address);
            if offset < 0x4C {
                let target = record
                    .bytes
                    .get_mut(offset as usize)
                    .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
                let before = [*target, None, None, None];
                *target = byte;
                return Ok(Store {
                    pc,
                    address,
                    width: 1,
                    before,
                    after: [byte, None, None, None],
                });
            }
        }
        Err(CommandStorageError::ForeignAddress { pc, address })
    }

    /// Writes only the original access width, preserving unknown neighboring bytes.
    pub fn store(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, CommandStorageError> {
        let driver = &mut self.driver;
        for (base, bytes) in [
            (driver.address, driver.prefix.as_mut_slice()),
            (
                driver.address.wrapping_add(0x4C),
                driver.suffix.as_mut_slice(),
            ),
        ] {
            let offset = address.wrapping_sub(base);
            if (offset as usize) < bytes.len() {
                return write_bytes(bytes, pc, base, offset, width, value);
            }
        }
        for record in &mut driver.records {
            let offset = address.wrapping_sub(record.address);
            if offset < 0x4C {
                return write_bytes(&mut record.bytes, pc, record.address, offset, width, value);
            }
        }
        Err(CommandStorageError::ForeignAddress { pc, address })
    }
}

impl crate::sound_driver_mode1::DriverAccess for Driver {
    type Error = CommandStorageError;
    fn address(&self) -> u32 {
        self.address
    }
    fn context_address(&self) -> Option<u32> {
        self.prefix_word(8)
    }
    fn store_private(&mut self, value: u32) -> Result<Option<u32>, Self::Error> {
        let previous = self.prefix_word(4);
        write_bytes(&mut self.prefix, 0x4FDCC, self.address, 4, 4, value)?;
        Ok(previous)
    }
}

/// Executes `50840..50A50` directly on shared owners. Mode zero never calls `service`.
pub fn construct<S: Mode1Service>(
    input: DriverInput,
    context: &mut ContextInitState,
    pending: &mut Pending,
    allocator: &mut SoundInitAllocator,
    service: &mut S,
    observe: &mut dyn FnMut(Event),
) -> Result<Construction, Box<ConstructionFailure<S::Error>>> {
    let checkpoint =
        allocator.checkpoint_observed(0x50864, &mut |event| observe(Event::Allocator(event)));
    let mut driver = Driver::empty();
    // The borrow encloses every fallible operation. There is a single extraction point, so all
    // records, queue stores and private-service effects survive any failure without cloning.
    let result: Result<Option<NullReason>, Error<S::Error>> = (|| {
        if context.global_context() == 0 {
            return Ok(Some(NullReason::ContextAbsent));
        }
        driver.context_identity = Some(context.identity().clone());
        driver.address = allocator.allocate_aligned_observed(0x64, 0x5087C, &mut |event| {
            observe(Event::Allocator(event))
        });
        if driver.address == 0 {
            return Ok(Some(NullReason::DriverAllocation));
        }
        let command_count = input.record_count.wrapping_mul(4);
        let command_bytes = input.record_count.wrapping_mul(112);
        driver.command_address =
            allocator.allocate_aligned_observed(command_bytes, 0x508A4, &mut |event| {
                observe(Event::Allocator(event))
            });
        if driver.command_address == 0 {
            return Ok(Some(NullReason::CommandAllocation));
        }
        disjoint(driver.address, 0x64, driver.command_address, command_bytes)?;
        let node_capacity = usize::try_from(command_bytes / 0x1C)
            .map_err(|_| Error::HostAllocation { pc: 0x508B8 })?;
        match CommandQueue::new(
            QueueConstructionInput {
                header_address: driver.address.wrapping_add(0x20),
                nodes_address: driver.command_address,
                node_capacity,
                count: command_count,
            },
            &mut |store| observe(Event::Queue(store)),
        ) {
            Ok(queue) => driver.queue = Some(queue),
            Err(failure) => {
                driver.queue = failure.queue;
                return Err(Error::Storage(failure.error));
            }
        }
        let record_bytes = input.record_count.wrapping_mul(76);
        driver.record_address =
            allocator.allocate_aligned_observed(record_bytes, 0x508D8, &mut |event| {
                observe(Event::Allocator(event))
            });
        if driver.record_address == 0 {
            return Ok(Some(NullReason::RecordAllocation));
        }
        disjoint(driver.address, 0x64, driver.record_address, record_bytes)?;
        disjoint(
            driver.command_address,
            command_bytes,
            driver.record_address,
            record_bytes,
        )?;
        for (pc, offset) in [
            (0x508EC, 0x14),
            (0x508F0, 0x10),
            (0x508F4, 0x1C),
            (0x508F8, 0x18),
        ] {
            driver.prefix_store(pc, offset, 4, 0, observe)?;
        }
        let capacity = usize::try_from(record_bytes / 76)
            .map_err(|_| Error::HostAllocation { pc: 0x50918 })?;
        driver
            .records
            .try_reserve_exact(capacity)
            .map_err(|_| Error::HostAllocation { pc: 0x50918 })?;
        // Store each new record into the actual owner before its first source write.
        for index in 0..input.record_count {
            let address = driver.record_address.wrapping_add(index.wrapping_mul(0x4C));
            let host = usize::try_from(index).map_err(|_| Error::HostAllocation { pc: 0x50918 })?;
            if host >= capacity {
                return Err(Error::ForeignRecordLink {
                    pc: 0x50924,
                    address,
                });
            }
            driver.records.push(RawRecord::new(address, allocator));
            driver.record_store(host, 0x50924, 0x3A, 1, 0, observe)?;
            driver.record_store(host, 0x50928, 0x3E, 1, 1, observe)?;
            for (pc, offset) in [
                (0x5092C, 0x1C),
                (0x50930, 0x18),
                (0x50934, 0x10),
                (0x50938, 0x14),
            ] {
                driver.record_store(host, pc, offset, 4, 0, observe)?;
            }
            driver.record_store(host, 0x5093C, 0x28, 4, 0x80, observe)?;
            driver.record_store(host, 0x50940, 0x2C, 4, 0x80, observe)?;
            driver.record_store(host, 0x50948, 0x20, 4, 0x1000, observe)?;
            let old_head = read_bytes(&driver.prefix, 0x4D280, driver.address, 0x10, 4)
                .map_err(Error::Storage)?;
            driver.record_store(
                host,
                0x4D284,
                4,
                4,
                driver.address.wrapping_add(0x10),
                observe,
            )?;
            driver.record_store(host, 0x4D288, 0, 4, old_head, observe)?;
            let old_head = read_bytes(&driver.prefix, 0x4D28C, driver.address, 0x10, 4)
                .map_err(Error::Storage)?;
            if old_head != 0 {
                let previous = driver
                    .records
                    .iter()
                    .position(|record| record.address == old_head)
                    .ok_or(Error::ForeignRecordLink {
                        pc: 0x4D29C,
                        address: old_head,
                    })?;
                driver.record_store(previous, 0x4D29C, 4, 4, address, observe)?;
            }
            driver.prefix_store(0x4D2A4, 0x10, 4, address, observe)?;
        }
        driver.prefix_store(0x50968, 8, 4, context.global_context(), observe)?;
        let minimum_delay = context_word(context, 0xAC, 0x5096C)?;
        driver.suffix_store(0x50974, 0xC, 4, minimum_delay, observe)?;
        driver.suffix_store(0x50980, 0, 4, input.mode, observe)?;
        driver.prefix_store(0x5098C, 0, 4, 0, observe)?;
        driver.suffix_store(0x50990, 0x10, 4, 0x80, observe)?;
        driver.suffix_store(0x50994, 4, 4, input.record_count, observe)?;
        let deadline = context_word(context, 0xA8, 0x50998)?;
        driver.prefix_store(0x509A0, 4, 4, 0, observe)?;
        driver.suffix_store(0x509A8, 8, 4, deadline, observe)?;
        if input.mode == 0 {
            driver.prefix_store(0x509F0, 0xC, 4, 0x4F22C, observe)?;
        } else if input.mode == 1 {
            observe(Event::Mode1 { pc: 0x509CC });
            if service
                .mode1(&mut driver, context, allocator, observe)
                .map_err(Error::Mode1)?
                == 0
            {
                return Ok(Some(NullReason::Mode1Zero));
            }
            driver.prefix_store(0x509F0, 0xC, 4, 0x4FDE8, observe)?;
        }
        // Other modes jump directly to 509F4, leaving +0C unknown. The source still links the
        // driver and initializes its command. A later callback read must require known bytes.
        driver
            .check_context(context)
            .map_err(|_| Error::ContextMismatch)?;
        let old_head = context_word(context, 0, 0x4D5AC)?;
        driver.prefix_store(0x4D5B4, 0, 4, old_head, observe)?;
        context
            .store_context_word(0x4D5BC, 0, driver.address, &mut |event| {
                observe(Event::Context(event))
            })
            .map_err(Error::Context)?;
        observe(Event::Pending(
            pending.store(0x50A04, 0, 2, 0).map_err(Error::Pending)?,
        ));
        observe(Event::Pending(
            pending.store(0x50A08, 0xC, 4, 0).map_err(Error::Pending)?,
        ));
        let minimum_delay = read_bytes(
            &driver.suffix,
            0x50A0C,
            driver.address.wrapping_add(0x4C),
            0xC,
            4,
        )
        .map_err(Error::Storage)?;
        let queue =
            driver
                .queue
                .as_mut()
                .ok_or(Error::Storage(CommandStorageError::NullAddress {
                    pc: 0x50A18,
                    address: 0,
                }))?;
        queue
            .insert(
                pending.payload(),
                crate::sound_pending::ADDRESS,
                minimum_delay,
                old_head,
                &mut |store| observe(Event::Queue(store)),
            )
            .map_err(Error::Storage)?;
        // Original 50A24 is unconditional, including an empty/free-exhausted queue.
        queue
            .pop(
                &mut driver.current,
                driver.address.wrapping_add(0x3C),
                &mut |store| observe(Event::Queue(store)),
            )
            .map_err(Error::Storage)?;
        Ok(None)
    })();
    match result {
        Err(error) => Err(Box::new(ConstructionFailure { error, driver })),
        Ok(None) => Ok(Construction::Complete(driver)),
        Ok(Some(reason)) => {
            let rollback = if matches!(
                reason,
                NullReason::CommandAllocation
                    | NullReason::RecordAllocation
                    | NullReason::Mode1Zero
            ) {
                Some(
                    allocator.rollback_observed(checkpoint, 0x509DC, &mut |event| {
                        observe(Event::Allocator(event))
                    }),
                )
            } else {
                None
            };
            Ok(Construction::Null(NullOutcome {
                reason,
                driver,
                rollback,
            }))
        }
    }
}

fn context_word<E>(context: &ContextInitState, offset: u32, pc: u32) -> Result<u32, Error<E>> {
    context
        .context_word(offset)
        .map_err(Error::Context)?
        .ok_or(Error::MissingContext { pc, offset })
}
fn disjoint<E>(
    first: u32,
    first_bytes: u32,
    second: u32,
    second_bytes: u32,
) -> Result<(), Error<E>> {
    let end_first = u64::from(first) + u64::from(first_bytes);
    let end_second = u64::from(second) + u64::from(second_bytes);
    if end_first > 0x1_0000_0000
        || end_second > 0x1_0000_0000
        || (first_bytes != 0
            && second_bytes != 0
            && u64::from(first) < end_second
            && u64::from(second) < end_first)
    {
        return Err(Error::OverlappingAllocation { first, second });
    }
    Ok(())
}
fn write_bytes(
    bytes: &mut [Option<u8>],
    pc: u32,
    base: u32,
    offset: u32,
    width: u8,
    value: u32,
) -> Result<Store, CommandStorageError> {
    let range = byte_range(pc, base, offset, width, bytes.len())?;
    let target = bytes
        .get_mut(range)
        .ok_or(CommandStorageError::ForeignAddress {
            pc,
            address: base.wrapping_add(offset),
        })?;
    let mut before = [None; 4];
    let mut after = [None; 4];
    for (((old, new), byte), value) in before
        .iter_mut()
        .zip(&mut after)
        .zip(target)
        .zip(value.to_le_bytes())
    {
        *old = *byte;
        *byte = Some(value);
        *new = *byte;
    }
    Ok(Store {
        pc,
        address: base.wrapping_add(offset),
        width,
        before,
        after,
    })
}
fn read_bytes(
    bytes: &[Option<u8>],
    pc: u32,
    base: u32,
    offset: u32,
    width: u8,
) -> Result<u32, CommandStorageError> {
    let range = byte_range(pc, base, offset, width, bytes.len())?;
    let bytes = bytes
        .get(range)
        .ok_or(CommandStorageError::ForeignAddress {
            pc,
            address: base.wrapping_add(offset),
        })?;
    let mut raw = [None; 4];
    for (out, input) in raw.iter_mut().zip(bytes) {
        *out = *input;
    }
    let mut value = 0u32;
    for (shift, byte) in (0..32).step_by(8).zip(bytes) {
        value |= u32::from(byte.ok_or(CommandStorageError::MissingBytes {
            pc,
            address: base.wrapping_add(offset),
            width,
            bytes: raw,
        })?) << shift;
    }
    Ok(value)
}
fn byte_range(
    pc: u32,
    base: u32,
    offset: u32,
    width: u8,
    length: usize,
) -> Result<std::ops::Range<usize>, CommandStorageError> {
    let address = base.wrapping_add(offset);
    if base == 0 {
        return Err(CommandStorageError::NullAddress { pc, address });
    }
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(CommandStorageError::UnalignedAddress { pc, address, width });
    }
    let start =
        usize::try_from(offset).map_err(|_| CommandStorageError::ForeignAddress { pc, address })?;
    let end = start
        .checked_add(usize::from(width))
        .filter(|end| *end <= length)
        .ok_or(CommandStorageError::ForeignAddress { pc, address })?;
    Ok(start..end)
}
