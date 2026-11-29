//! Native mode-1 logical-record construction at `511A0`, with owned stream slots.
//!
//! Stream-slot bytes and the logical record's reaching fields are explicit component inputs. The
//! buffer boundary delegates to the real `4CC7C`/`4CC68` helpers; no buffer pointer or serial is
//! fabricated here. The ordinary descriptor tail is also executed for non-stream drivers; no audible backend is supplied.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::sound_buffer::{BufferId, RequestOutcome};
use crate::sound_request::LogicalRecord;
use crate::sound_stream::SampleDataId;

#[path = "sound_mode1/construct_owner.rs"]
pub(crate) mod construct_owner;
#[path = "sound_mode1/record.rs"]
mod record;
use construct_owner::ComponentOwner;
use record::LegacyRecord;
pub(crate) use record::Record;

/// Size of one original stream-slot record.
pub const STREAM_SLOT_STRIDE: u32 = 0x68;
/// Byte offset of the stream-slot array from its context base.
pub const STREAM_SLOTS_OFFSET: u32 = 0x98;
/// Byte offset of the stream-slot count in its context.
pub const STREAM_COUNT_OFFSET: u32 = 0x94;

static NEXT_OWNER: AtomicU64 = AtomicU64::new(1);
static NEXT_EPOCH: AtomicU64 = AtomicU64::new(1);

pub(crate) struct CheckpointOwner;
pub(crate) struct CheckpointEpoch;
impl hp2_checkpoint::IdentityDomain for CheckpointOwner {
    fn mint() -> Result<u64, hp2_checkpoint::Error> {
        NEXT_OWNER
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| {
                hp2_checkpoint::Error::new("sound host owner exhausted during checkpoint restore")
            })
    }
}
impl hp2_checkpoint::IdentityDomain for CheckpointEpoch {
    fn mint() -> Result<u64, hp2_checkpoint::Error> {
        NEXT_EPOCH
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| v.checked_add(1))
            .map_err(|_| {
                hp2_checkpoint::Error::new("sound host epoch exhausted during checkpoint restore")
            })
    }
}

/// A source value whose guest pointer identity is retained as a checked native handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StoreValue {
    /// Ordinary source bits, including scalar byte/halfword stores and null pointer stores.
    Bits(u32),
    /// Sample-data pointer at logical record `+0x44`.
    Sample {
        /// Checked descriptor identity, absent for a cleared pointer.
        id: Option<SampleDataId>,
        /// Original descriptor pointer bits, independent of the native identity.
        bits: u32,
    },
    /// Stream-slot pointer at logical record `+0x18`.
    StreamSlot(StreamSlotId),
    /// Exact buffer return bits and, for an allocated buffer, its typed identity.
    Buffer {
        /// Original signed-compared return bits.
        bits: u32,
        /// Native buffer identity when `4CC7C` allocated a record.
        id: Option<BufferId>,
    },
}

/// One completed source store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Store instruction, including branch delay slots.
    pub pc: u32,
    /// Wrapping guest compatibility address.
    pub address: u32,
    /// Store width in bytes.
    pub width: u8,
    /// Scalar or typed source value.
    pub value: StoreValue,
}

/// Explicit byte-valid input for one 104-byte stream slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StreamSlotInput {
    bytes: [Option<u8>; STREAM_SLOT_STRIDE as usize],
}

impl StreamSlotInput {
    /// Creates a slot with no known reaching bytes.
    pub const fn unknown() -> Self {
        Self {
            bytes: [None; STREAM_SLOT_STRIDE as usize],
        }
    }

    /// Supplies one reaching byte without initializing its neighbors.
    pub fn set_byte(&mut self, offset: u32, value: u8) -> Result<(), StreamError> {
        let index =
            usize::try_from(offset).map_err(|_| StreamError::InvalidWordOffset { offset })?;
        let byte = self
            .bytes
            .get_mut(index)
            .ok_or(StreamError::InvalidWordOffset { offset })?;
        *byte = Some(value);
        Ok(())
    }

    /// Supplies one aligned little-endian reaching word.
    pub fn set_word(&mut self, offset: u32, value: u32) -> Result<(), StreamError> {
        let start = checked_word_range(offset, self.bytes.len())?;
        for (byte, value) in self
            .bytes
            .get_mut(start.clone())
            .ok_or(StreamError::InvalidWordOffset { offset })?
            .iter_mut()
            .zip(value.to_le_bytes())
        {
            *byte = Some(value);
        }
        Ok(())
    }

    /// Reads an aligned word only when all four reaching bytes are known.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, StreamError> {
        read_bytes_word(&self.bytes, offset)
    }
}

impl Default for StreamSlotInput {
    fn default() -> Self {
        Self::unknown()
    }
}

/// Explicit stream-context inputs, not a natural reaching-context reconstruction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamContextInput {
    /// Guest compatibility base of the context.
    pub guest_base: u32,
    /// Actual pointer read from context `+0x98`; the array is not inline in the context.
    pub array_base: u32,
    /// Original context word `+0x94`.
    pub count: u32,
    /// Byte-valid records at context `+0x98`, stride `0x68`.
    pub slots: Vec<StreamSlotInput>,
}

/// Checked native identity of one acquired stream slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub struct StreamSlotId {
    #[snapshot(identity(CheckpointOwner))]
    owner: u64,
    #[snapshot(identity(CheckpointEpoch))]
    epoch: u64,
    index: u32,
    guest_address: u32,
}

impl StreamSlotId {
    /// Host-only context owner identity.
    pub const fn owner(self) -> u64 {
        self.owner
    }

    /// Host-only acquisition epoch.
    pub const fn epoch(self) -> u64 {
        self.epoch
    }

    /// Zero-based slot index.
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Wrapping guest compatibility address.
    pub const fn guest_address(self) -> u32 {
        self.guest_address
    }
}

/// Read-only snapshot of one checked stream slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSlotSnapshot {
    /// Checked slot identity.
    pub id: StreamSlotId,
    /// All 104 bytes with independent reaching validity.
    pub bytes: [Option<u8>; STREAM_SLOT_STRIDE as usize],
    /// Typed buffer returned by the latest completed `4CC7C` call, if any.
    pub buffer: Option<BufferId>,
}

impl StreamSlotSnapshot {
    /// Reads an aligned word without replacing unknown bytes by zero.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, StreamError> {
        read_bytes_word(&self.bytes, offset)
    }
}

#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
struct StreamSlot {
    input: StreamSlotInput,
    #[snapshot(identity(CheckpointEpoch))]
    epoch: Option<u64>,
    buffer: Option<BufferId>,
}

impl StreamSlot {
    const fn from_input(input: StreamSlotInput) -> Self {
        Self {
            input,
            epoch: None,
            buffer: None,
        }
    }

    fn word(&self, offset: u32) -> Result<Option<u32>, StreamError> {
        self.input.word(offset)
    }

    fn write_word(&mut self, offset: u32, value: u32) -> Result<(), StreamError> {
        self.input.set_word(offset, value)
    }
}

/// Single mutable owner of the stream-slot array and its acquisition epochs.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct StreamContext {
    guest_base: u32,
    array_base: u32,
    count: u32,
    slots: Vec<StreamSlot>,
    #[snapshot(identity(CheckpointOwner))]
    owner: u64,
}

impl StreamContext {
    /// Takes ownership of explicit slot bytes without zero-initializing unknown words.
    pub fn new(input: StreamContextInput) -> Result<Self, StreamError> {
        if input.guest_base == 0 {
            return Err(StreamError::NullContext);
        }
        if input.guest_base & 3 != 0 {
            return Err(StreamError::MisalignedPointer {
                address: input.guest_base,
            });
        }
        if input.array_base & 3 != 0 {
            return Err(StreamError::MisalignedPointer {
                address: input.array_base,
            });
        }
        let count = usize::try_from(input.count).map_err(|_| StreamError::SlotCountMismatch {
            count: input.count,
            slots: input.slots.len(),
        })?;
        if count != input.slots.len() {
            return Err(StreamError::SlotCountMismatch {
                count: input.count,
                slots: input.slots.len(),
            });
        }
        let owner = NEXT_OWNER
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .map_err(|_| StreamError::OwnerExhausted)?;
        Ok(Self {
            guest_base: input.guest_base,
            array_base: input.array_base,
            count: input.count,
            slots: input
                .slots
                .into_iter()
                .map(StreamSlot::from_input)
                .collect(),
            owner,
        })
    }

    /// Guest compatibility base.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Actual array address transferred from the constructor.
    pub const fn array_base(&self) -> u32 {
        self.array_base
    }

    /// Reads the byte-valid payload even before a slot is acquired.
    pub fn slot_bytes(&self, index: usize) -> Option<&[Option<u8>; STREAM_SLOT_STRIDE as usize]> {
        self.slots.get(index).map(|slot| &slot.input.bytes)
    }

    /// Original slot count at context `+0x94`.
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// Host-only owner identity.
    pub const fn owner(&self) -> u64 {
        self.owner
    }

    /// Inspects one live slot by checked owner, epoch, index and guest address.
    pub fn slot(&self, id: StreamSlotId) -> Result<StreamSlotSnapshot, StreamError> {
        let index = self.resolve(id)?;
        let slot = self.slots.get(index).ok_or(StreamError::StaleSlot { id })?;
        Ok(StreamSlotSnapshot {
            id,
            bytes: slot.input.bytes,
            buffer: slot.buffer,
        })
    }

    /// Reads one aligned word from a live slot.
    pub fn word(&self, id: StreamSlotId, offset: u32) -> Result<Option<u32>, StreamError> {
        self.slot(id)?.word(offset)
    }

    /// Resolves an actual record pointer to this owner's current acquired stream lifetime.
    pub(crate) fn current_id(&self, address: u32) -> Result<StreamSlotId, StreamError> {
        let index = self.resolve_address(address)?;
        let slot = self
            .slots
            .get(index)
            .ok_or(StreamError::ForeignAddress { address })?;
        let epoch = slot.epoch.ok_or(StreamError::ForeignAddress { address })?;
        Ok(StreamSlotId {
            owner: self.owner,
            epoch,
            index: u32::try_from(index).map_err(|_| StreamError::ForeignAddress { address })?,
            guest_address: address,
        })
    }

    pub(crate) fn word_at_address(
        &self,
        address: u32,
        offset: u32,
    ) -> Result<Option<u32>, StreamError> {
        let index = self.resolve_address(address)?;
        self.slots
            .get(index)
            .ok_or(StreamError::ForeignAddress { address })?
            .word(offset)
    }

    pub(crate) fn store_at_address(
        &mut self,
        address: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), StreamError> {
        let index = self.resolve_address(address)?;
        self.slots
            .get_mut(index)
            .ok_or(StreamError::ForeignAddress { address })?
            .write_word(offset, value)
    }

    pub(crate) fn retire_cleared(&mut self, id: StreamSlotId) -> Result<(), StreamError> {
        let index = self.resolve(id)?;
        let slot = self
            .slots
            .get_mut(index)
            .ok_or(StreamError::StaleSlot { id })?;
        if slot.word(0)? != Some(0) || slot.word(8)? != Some(0) {
            return Err(StreamError::StaleSlot { id });
        }
        slot.buffer = None;
        slot.epoch = None;
        Ok(())
    }

    fn resolve_address(&self, address: u32) -> Result<usize, StreamError> {
        self.slots
            .iter()
            .enumerate()
            .find_map(|(index, _)| {
                let slot = u32::try_from(index).ok()?;
                (slot_address(self.array_base, slot) == address && address != 0).then_some(index)
            })
            .ok_or(StreamError::ForeignAddress { address })
    }

    /// Performs only the `51990`/`51994` cleanup stores and invalidates the acquisition handle.
    pub fn release_5198c(
        &mut self,
        id: StreamSlotId,
        mut observe: impl FnMut(Store),
    ) -> Result<(), StreamError> {
        let index = self.resolve(id)?;
        let slot = self
            .slots
            .get_mut(index)
            .ok_or(StreamError::StaleSlot { id })?;
        slot.write_word(8, 0)?;
        observe(Store {
            pc: 0x0005_1990,
            address: id.guest_address.wrapping_add(8),
            width: 4,
            value: StoreValue::Bits(0),
        });
        slot.write_word(0, 0)?;
        slot.buffer = None;
        observe(Store {
            pc: 0x0005_1994,
            address: id.guest_address,
            width: 4,
            value: StoreValue::Bits(0),
        });
        slot.epoch = None;
        Ok(())
    }

    fn resolve(&self, id: StreamSlotId) -> Result<usize, StreamError> {
        if id.owner != self.owner {
            return Err(StreamError::ForeignSlot { id });
        }
        let index = usize::try_from(id.index).map_err(|_| StreamError::StaleSlot { id })?;
        let slot = self.slots.get(index).ok_or(StreamError::StaleSlot { id })?;
        if slot.epoch != Some(id.epoch)
            || slot_address(self.array_base, id.index) != id.guest_address
        {
            return Err(StreamError::StaleSlot { id });
        }
        Ok(index)
    }
}

/// Checked stream-owner failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamError {
    /// A raw callback descriptor pointer is outside this actual slot array.
    ForeignAddress {
        /// Rejected raw pointer.
        address: u32,
    },
    /// Address zero is not a usable stream context.
    NullContext,
    /// Count is nonzero but the context's array pointer is null at `511E4`.
    NullArray,
    /// Explicit count and owned slot storage disagree.
    SlotCountMismatch {
        /// Original context count.
        count: u32,
        /// Number of supplied records.
        slots: usize,
    },
    /// Context or array address is not word aligned.
    MisalignedPointer {
        /// Rejected address.
        address: u32,
    },
    /// The unique host owner space is exhausted.
    OwnerExhausted,
    /// The unique host acquisition-epoch space is exhausted.
    EpochExhausted,
    /// Only aligned words wholly inside the 104-byte record are represented.
    InvalidWordOffset {
        /// Rejected byte offset.
        offset: u32,
    },
    /// The handle belongs to another owner, even at equal guest coordinates.
    ForeignSlot {
        /// Rejected identity.
        id: StreamSlotId,
    },
    /// The slot was released or replaced, or its compatibility identity differs.
    StaleSlot {
        /// Rejected identity.
        id: StreamSlotId,
    },
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignAddress { address } => write!(f, "foreign stream descriptor {address:#x}"),
            Self::MisalignedPointer { address } => {
                write!(f, "misaligned stream pointer {address:#x}")
            }
            Self::NullContext => write!(f, "mode-1 stream context is null"),
            Self::NullArray => write!(f, "mode-1 stream array is null at 511E4"),
            Self::SlotCountMismatch { count, slots } => write!(
                f,
                "mode-1 stream count {count} does not match {slots} supplied slots"
            ),
            Self::OwnerExhausted => write!(f, "mode-1 stream owner identity exhausted"),
            Self::EpochExhausted => write!(f, "mode-1 stream epoch identity exhausted"),
            Self::InvalidWordOffset { offset } => {
                write!(f, "invalid mode-1 stream word offset {offset:#x}")
            }
            Self::ForeignSlot { id } => write!(f, "foreign mode-1 stream slot {id:?}"),
            Self::StaleSlot { id } => write!(f, "stale mode-1 stream slot {id:?}"),
        }
    }
}

impl std::error::Error for StreamError {}

/// A fallible boundary implemented with the actual `4CC7C` and `4CC68` buffer helpers.
pub trait BufferService {
    /// Service-specific failure retaining any helper prefix in its own state and observer.
    type Error;

    /// Calls `4CC7C` with the caller-selected context part and stream words `+0x54`/`+0x4C`.
    fn request_4cc7c(
        &mut self,
        context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(crate::sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::Error>;

    /// Calls `4CC68` for the positive typed buffer result.
    fn serial_4cc68(&mut self, buffer: BufferId) -> Result<u32, Self::Error>;
}

/// Ordinary constructor results.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstructOutcome {
    /// Non-stream driver completed the ordinary descriptor fields and common tail.
    Ordinary,
    /// Count zero or an all-busy scan reached `51328`; sample was cleared.
    NoFreeSlot,
    /// A free slot was found but logical-record flag `+0x1C & 8` selected `5122C`.
    ActiveRecord,
    /// The buffer result was signed nonpositive; stream `+0` was stored, then busy/sample cleared.
    BufferNotPositive {
        /// Exact signed-compared return bits.
        bits: u32,
        /// Typed allocation identity when the allocated guest address was nonpositive.
        buffer: Option<BufferId>,
    },
    /// Buffer and serial succeeded and the common record tail completed.
    Constructed {
        /// Acquired stream slot.
        slot: StreamSlotId,
        /// Positive typed buffer.
        buffer: BufferId,
        /// Serial stored at stream `+0x5C`.
        serial: u32,
    },
}

/// A checked descriptor read that failed at its original source point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorError {
    /// Instruction requiring the read.
    pub pc: u32,
    /// Wrapping descriptor compatibility address plus field offset.
    pub address: u32,
    /// Descriptor field offset.
    pub offset: u32,
    /// Required width.
    pub width: u8,
    /// Available bytes within the declared 16-byte descriptor window.
    pub available: usize,
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "mode-1 descriptor read at {:08X} needs {} bytes at +{:X}, only {} available",
            self.pc, self.width, self.offset, self.available
        )
    }
}

impl std::error::Error for DescriptorError {}

/// Terminal constructor failure after preservation of every completed source store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstructError<E> {
    /// Native driver and live context do not share the same constructor lifetime.
    ContextMismatch,
    /// An actual raw record access failed at its source instruction.
    Record(crate::sound_command_storage::CommandStorageError),
    /// `511B8` selected a mode other than one; the first sample store remains completed.
    DriverMode {
        /// Explicit driver mode input.
        mode: u32,
    },
    /// Logical record `+0x48` was not supplied by the reaching history.
    MissingRecordOffset48 {
        /// Diagnostic logical-record address.
        record: u32,
        /// Source read instruction.
        pc: u32,
    },
    /// A scanned or consumed stream word is not fully byte-valid.
    MissingSlotWord {
        /// Zero-based slot index.
        slot: u32,
        /// Required field offset.
        offset: u32,
        /// Source read instruction.
        pc: u32,
    },
    /// A descriptor read failed without advancing beyond its source point.
    Descriptor(DescriptorError),
    /// Stream ownership or identity failed.
    Stream(StreamError),
    /// `4CC7C` or its service prefix failed; stream busy and earlier record stores remain.
    BufferRequest(E),
    /// `4CC68` failed after the stream `+0` delay-slot store; the common tail did not run.
    BufferSerial(E),
}

impl<E: fmt::Display> fmt::Display for ConstructError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ContextMismatch => f.write_str("native mode-1 context mismatch"),
            Self::Record(error) => error.fmt(f),
            Self::DriverMode { mode } => {
                write!(f, "logical record producer mode {mode} is not one")
            }
            Self::MissingRecordOffset48 { record, pc } => write!(
                f,
                "logical record {record:08X} field +48 is missing at {pc:08X}"
            ),
            Self::MissingSlotWord { slot, offset, pc } => write!(
                f,
                "mode-1 stream slot {slot} field +{offset:X} is missing at {pc:08X}"
            ),
            Self::Descriptor(error) => error.fmt(f),
            Self::Stream(error) => error.fmt(f),
            Self::BufferRequest(error) => write!(f, "mode-1 buffer request failed: {error}"),
            Self::BufferSerial(error) => write!(f, "mode-1 buffer serial failed: {error}"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for ConstructError<E> {}

impl<E> From<StreamError> for ConstructError<E> {
    fn from(error: StreamError) -> Self {
        Self::Stream(error)
    }
}

/// Explicit scalar and borrowed-descriptor inputs for `511A0`.
#[derive(Clone, Copy, Debug)]
pub struct ConstructInput<'a> {
    /// Diagnostic logical-record compatibility address.
    pub record_address: u32,
    /// Explicit driver word read at `511B8`.
    pub driver_mode: u32,
    /// Checked sample-data identity stored at logical record `+0x44`.
    pub sample: SampleDataId,
    /// Original descriptor pointer stored at `511B4`.
    pub descriptor_address: u32,
    /// Immutable descriptor window, checked at each original read point.
    pub descriptor: &'a [u8],
    /// Original fifth argument selecting context part `+0x148` or `+0x158`.
    pub argument_2c: u32,
}

/// Executes the reached stream and ordinary branches of `511A0` in original read/store/call order.
///
/// The descriptor is a borrowed immutable window of at most 16 bytes. Each word or halfword is
/// checked only at its original read point, so a short descriptor preserves the exact earlier
/// stores. `driver_mode` is the explicit `511B8` input, not a field read through the record.
pub fn construct_511a0<S: BufferService>(
    record: &mut LogicalRecord,
    input: ConstructInput<'_>,
    stream: &mut StreamContext,
    service: &mut S,
    mut observe: impl FnMut(Store),
) -> Result<ConstructOutcome, ConstructError<S::Error>> {
    let record = LegacyRecord { record, input };
    construct_record(
        record,
        input.descriptor_address,
        input.descriptor,
        input.argument_2c,
        stream,
        service,
        &mut observe,
    )
}

pub(crate) fn construct_record<S: BufferService>(
    record: impl Record,
    descriptor_address: u32,
    descriptor: &[u8],
    argument_2c: u32,
    stream: &mut StreamContext,
    service: &mut S,
    observe: impl FnMut(Store),
) -> Result<ConstructOutcome, ConstructError<S::Error>> {
    let mut owner = ComponentOwner {
        record,
        stream,
        service,
    };
    construct_owner::construct(
        &mut owner,
        descriptor_address,
        descriptor,
        argument_2c,
        observe,
    )
}

fn descriptor_word<E>(
    descriptor: &[u8],
    base: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, ConstructError<E>> {
    let bytes = descriptor_read(descriptor, base, offset, 4, pc)?;
    let bytes: [u8; 4] = bytes.try_into().map_err(|_| {
        ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width: 4,
            available: descriptor.len().min(16),
        })
    })?;
    Ok(u32::from_le_bytes(bytes))
}

fn descriptor_half<E>(
    descriptor: &[u8],
    base: u32,
    offset: u32,
    pc: u32,
) -> Result<u16, ConstructError<E>> {
    let bytes = descriptor_read(descriptor, base, offset, 2, pc)?;
    let bytes: [u8; 2] = bytes.try_into().map_err(|_| {
        ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width: 2,
            available: descriptor.len().min(16),
        })
    })?;
    Ok(u16::from_le_bytes(bytes))
}

fn descriptor_read<E>(
    descriptor: &[u8],
    base: u32,
    offset: u32,
    width: u8,
    pc: u32,
) -> Result<&[u8], ConstructError<E>> {
    let start = usize::try_from(offset).map_err(|_| {
        ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width,
            available: descriptor.len().min(16),
        })
    })?;
    let end = start.checked_add(usize::from(width)).ok_or_else(|| {
        ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width,
            available: descriptor.len().min(16),
        })
    })?;
    if end > 16 {
        return Err(ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width,
            available: descriptor.len().min(16),
        }));
    }
    descriptor.get(start..end).ok_or_else(|| {
        ConstructError::Descriptor(DescriptorError {
            pc,
            address: base.wrapping_add(offset),
            offset,
            width,
            available: descriptor.len().min(16),
        })
    })
}

fn slot_address(base: u32, index: u32) -> u32 {
    base.wrapping_add(index.wrapping_mul(STREAM_SLOT_STRIDE))
}

fn checked_word_range(offset: u32, len: usize) -> Result<std::ops::Range<usize>, StreamError> {
    if offset & 3 != 0 {
        return Err(StreamError::InvalidWordOffset { offset });
    }
    let start = usize::try_from(offset).map_err(|_| StreamError::InvalidWordOffset { offset })?;
    let end = start
        .checked_add(4)
        .ok_or(StreamError::InvalidWordOffset { offset })?;
    if end > len {
        return Err(StreamError::InvalidWordOffset { offset });
    }
    Ok(start..end)
}

fn read_bytes_word(
    bytes: &[Option<u8>; STREAM_SLOT_STRIDE as usize],
    offset: u32,
) -> Result<Option<u32>, StreamError> {
    let range = checked_word_range(offset, bytes.len())?;
    let source = bytes
        .get(range)
        .ok_or(StreamError::InvalidWordOffset { offset })?;
    let mut output = [0u8; 4];
    for (target, source) in output.iter_mut().zip(source) {
        let Some(value) = source else {
            return Ok(None);
        };
        *target = *value;
    }
    Ok(Some(u32::from_le_bytes(output)))
}

#[cfg(test)]
mod checkpoint_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use hp2_checkpoint::{Decoder, Encoder, IdentityDomain, Snapshot};
    #[test]
    fn checkpoint_remints_stream_capabilities_preserving_source_bytes() {
        let mut input = StreamSlotInput::unknown();
        input.set_word(0, 0xAABBCCDD).unwrap();
        let mut original = StreamContext::new(StreamContextInput {
            guest_base: 0x1000,
            array_base: 0x2000,
            count: 1,
            slots: vec![input],
        })
        .unwrap();
        original.slots[0].epoch = Some(CheckpointEpoch::mint().unwrap());
        let old = original.current_id(0x2000).unwrap();
        let mut encoder = Encoder::new();
        original.encode(&mut encoder).unwrap();
        old.encode(&mut encoder).unwrap();
        let bytes = encoder.finish();
        let mut decoder = Decoder::new(&bytes, &[]);
        let restored = StreamContext::decode(&mut decoder).unwrap();
        let fresh = StreamSlotId::decode(&mut decoder).unwrap();
        decoder.finish().unwrap();
        assert_ne!(old.owner, fresh.owner);
        assert_ne!(old.epoch, fresh.epoch);
        assert!(restored.slot(old).is_err());
        assert_eq!(restored.word(fresh, 0).unwrap(), Some(0xAABBCCDD));
        assert_eq!(restored.slot_bytes(0), original.slot_bytes(0));
        let mut second = Encoder::new();
        restored.encode(&mut second).unwrap();
        fresh.encode(&mut second).unwrap();
        assert_eq!(bytes, second.finish());
    }
}
