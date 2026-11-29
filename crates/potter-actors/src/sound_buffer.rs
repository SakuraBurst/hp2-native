//! Typed owners for native buffer helpers `4CC68`, `4CC7C` and `4CD80`.
//!
//! The three records and all initially unwritten words are explicit component inputs. This module
//! does not construct the reaching context, interpret guest RAM, or provide an audio backend.

use std::sync::atomic::{AtomicU64, Ordering};

/// Number of native buffer slots owned by one context.
pub const RECORD_COUNT: usize = 3;
/// Original record stride.
pub const RECORD_STRIDE: u32 = 0x24;
/// Record array offset from the context base.
pub const RECORDS_OFFSET: u32 = 0xDC;
/// Context mode offset.
pub const MODE_OFFSET: u32 = 0x9C;
/// Context serial-counter offset.
pub const SERIAL_OFFSET: u32 = 0xC4;
/// Expected immediate result from `659DC` at the `4CD4C` comparison.
pub const EXPECTED_659DC: u32 = 0xA0;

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

/// One completed original word store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Store instruction, including the serial increment's jump delay slot.
    pub pc: u32,
    /// Guest compatibility address derived from the explicit context base.
    pub address: u32,
    /// Store width in bytes; every store in these helpers is a word.
    pub width: u8,
    /// Stored 32-bit value.
    pub value: u32,
}

/// Explicit initial words of one record. `None` preserves unknown reaching bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct BufferRecordInput {
    bytes: [Option<u8>; 36],
}

impl Default for BufferRecordInput {
    fn default() -> Self {
        Self::unknown()
    }
}

impl BufferRecordInput {
    /// Creates a record whose words are all unknown.
    pub const fn unknown() -> Self {
        Self { bytes: [None; 36] }
    }

    /// Supplies one reaching word without initializing its neighbors.
    pub fn set_word(&mut self, offset: u32, value: u32) -> Result<(), BufferError> {
        word_index(offset).ok_or(BufferError::InvalidWordOffset { offset })?;
        let start =
            usize::try_from(offset).map_err(|_| BufferError::InvalidWordOffset { offset })?;
        let range = start..start.saturating_add(4);
        let bytes = self
            .bytes
            .get_mut(range)
            .ok_or(BufferError::InvalidWordOffset { offset })?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(value);
        }
        Ok(())
    }

    /// Returns one supplied word, or `None` when its reaching bytes are unknown.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, BufferError> {
        word_index(offset).ok_or(BufferError::InvalidWordOffset { offset })?;
        let start =
            usize::try_from(offset).map_err(|_| BufferError::InvalidWordOffset { offset })?;
        let bytes = self
            .bytes
            .get(start..start.saturating_add(4))
            .ok_or(BufferError::InvalidWordOffset { offset })?;
        let mut result = 0;
        for (byte, shift) in bytes.iter().zip([0, 8, 16, 24]) {
            let Some(byte) = byte else { return Ok(None) };
            result |= u32::from(*byte) << shift;
        }
        Ok(Some(result))
    }
    /// Takes independently valid bytes from a consumed constructor payload.
    pub const fn from_bytes(bytes: [Option<u8>; 36]) -> Self {
        Self { bytes }
    }

    /// Preserves partial words when inspecting a transferred record.
    pub const fn bytes(&self) -> &[Option<u8>; 36] {
        &self.bytes
    }
}

/// Explicit construction inputs; this is not a natural reaching-context bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BufferContextInput {
    /// Guest context base used only for compatibility addresses and return bits.
    pub guest_base: u32,
    /// Initial context word `+0x9C`.
    pub mode: u32,
    /// Initial context word `+0xC4`.
    pub serial: u32,
    /// Initial words of the three records at `+0xDC`, stride `0x24`.
    pub records: [BufferRecordInput; RECORD_COUNT],
}

impl BufferContextInput {
    /// Creates an input with unknown record words and the supplied scalar context words.
    pub const fn new(guest_base: u32, mode: u32, serial: u32) -> Self {
        Self {
            guest_base,
            mode,
            serial,
            records: [BufferRecordInput::unknown(); RECORD_COUNT],
        }
    }
}

/// Native owner and allocation identity of one buffer record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub struct BufferId {
    #[snapshot(identity(CheckpointOwner))]
    owner: u64,
    #[snapshot(identity(CheckpointEpoch))]
    epoch: u64,
    slot: u32,
    guest_address: u32,
    serial: u32,
}

impl BufferId {
    /// Host-only context owner identity.
    pub const fn owner(self) -> u64 {
        self.owner
    }

    /// Host-only allocation epoch, distinct from the original serial field.
    pub const fn epoch(self) -> u64 {
        self.epoch
    }

    /// Zero-based native slot.
    pub const fn slot(self) -> u32 {
        self.slot
    }

    /// Actual guest pointer bits returned by `4CC7C`.
    pub const fn guest_address(self) -> u32 {
        self.guest_address
    }

    /// Original serial written at record `+0x20` by this allocation.
    pub const fn serial(self) -> u32 {
        self.serial
    }
}

/// Successful and early-return values of `4CC7C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    /// Mode was not one: signed `-1`, with no stores or service calls.
    ModeDisabled,
    /// All three record words `+4` were nonzero: null, with no stores or service calls.
    Exhausted,
    /// A record was initialized and the source return path produced its pointer.
    Allocated(BufferId),
}

impl RequestOutcome {
    /// Original 32-bit return register bits.
    pub const fn guest_bits(self) -> u32 {
        match self {
            Self::ModeDisabled => u32::MAX,
            Self::Exhausted => 0,
            Self::Allocated(id) => id.guest_address(),
        }
    }
}

/// Result of the release helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseOutcome {
    /// Mode was not one or the incoming record pointer was null; no record was inspected.
    Ignored,
    /// Exactly record words `+4` and `+0x20` were cleared.
    Released,
}

/// Checked construction and handle failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BufferError {
    /// A zero guest base is null, not a usable context at address zero.
    NullContext,
    /// Context word accesses require an aligned base.
    MisalignedContext {
        /// Rejected base.
        address: u32,
    },
    /// A host-only identity counter is exhausted; no guest mutation was performed.
    IdentityExhausted,
    /// Only the nine declared record words have typed storage.
    InvalidWordOffset {
        /// Rejected byte offset.
        offset: u32,
    },
    /// A snapshot requested a slot outside the internal three-record array.
    InvalidSlot {
        /// Rejected slot.
        slot: usize,
    },
    /// The handle belongs to another native owner, even when guest addresses are equal.
    ForeignBuffer {
        /// Rejected identity.
        id: BufferId,
    },
    /// A raw source pointer is not one of this owner's three record beginnings.
    ForeignAddress {
        /// Rejected original pointer.
        address: u32,
    },
    /// The allocation was released or replaced, or its compatibility identity does not match.
    StaleBuffer {
        /// Rejected identity.
        id: BufferId,
    },
}

/// Terminal request failure after preservation of every already completed store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestError<E> {
    /// The `gp`-selected context was absent; incoming `a0` cannot replace it.
    MissingContext,
    /// A host-only allocation identity is exhausted before any guest store.
    IdentityExhausted,
    /// Scanning requires a record `+4` word whose reaching bytes were not supplied.
    MissingRecordWord {
        /// Zero-based slot being examined.
        slot: u32,
        /// Required byte offset, always `+4` for this helper.
        offset: u32,
    },
    /// The `659DC` read failed after the record allocation/stores.
    ReadService {
        /// Actual allocated record retained by the completed prefix.
        buffer: BufferId,
        /// Required read failure.
        error: E,
    },
    /// The explicit `6292C` service failed; no success return was fabricated.
    CriticalService {
        /// Allocated record retained by the completed prefix.
        buffer: BufferId,
        /// Number of service calls completed before this failure.
        attempts: usize,
        /// Current mutable CPU stack temporary after the failing call.
        temporary_word: u32,
        /// Service-provided failure.
        error: E,
    },
    /// Every permitted `6292C` call returned zero; the original unbounded loop is not reproduced.
    LoopBudgetExhausted {
        /// Allocated record retained by the completed prefix.
        buffer: BufferId,
        /// Number of completed service calls.
        attempts: usize,
        /// Current mutable CPU stack temporary.
        temporary_word: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct BufferRecord {
    input: BufferRecordInput,
    #[snapshot(identity(CheckpointEpoch))]
    epoch: Option<u64>,
}

impl BufferRecord {
    const fn from_input(input: BufferRecordInput) -> Self {
        Self { input, epoch: None }
    }

    fn word(&self, offset: u32) -> Option<u32> {
        self.input.word(offset).ok().flatten()
    }

    fn write(&mut self, offset: u32, value: u32) {
        let _ = self.input.set_word(offset, value);
    }
}

/// Single mutable owner of context mode, serial counter and three native records.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct BufferContext {
    guest_base: u32,
    mode: u32,
    serial: u32,
    records: [BufferRecord; RECORD_COUNT],
    #[snapshot(identity(CheckpointOwner))]
    owner: u64,
}

impl BufferContext {
    /// Takes ownership of explicit inputs without zero-initializing unknown record bytes.
    pub fn new(input: BufferContextInput) -> Result<Self, BufferError> {
        if input.guest_base == 0 {
            return Err(BufferError::NullContext);
        }
        if input.guest_base & 3 != 0 {
            return Err(BufferError::MisalignedContext {
                address: input.guest_base,
            });
        }
        Ok(Self {
            guest_base: input.guest_base,
            mode: input.mode,
            serial: input.serial,
            records: input.records.map(BufferRecord::from_input),
            owner: next_identity(&NEXT_OWNER).ok_or(BufferError::IdentityExhausted)?,
        })
    }

    /// Explicit guest compatibility base.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Current context word `+0x9C`.
    pub const fn mode(&self) -> u32 {
        self.mode
    }

    /// Current context word `+0xC4`.
    pub const fn serial_counter(&self) -> u32 {
        self.serial
    }

    /// Native owner identity used to reject foreign handles.
    pub const fn owner(&self) -> u64 {
        self.owner
    }

    /// Returns all declared words without replacing unknown bytes by zero.
    pub fn record_words(&self, slot: usize) -> Result<[Option<u32>; 9], BufferError> {
        self.records
            .get(slot)
            .map(|record| {
                std::array::from_fn(|index| {
                    u32::try_from(index)
                        .ok()
                        .and_then(|index| record.word(index.wrapping_mul(4)))
                })
            })
            .ok_or(BufferError::InvalidSlot { slot })
    }

    /// Exact record bytes, including partial-word validity.
    pub fn record_bytes(&self, slot: usize) -> Result<&[Option<u8>; 36], BufferError> {
        self.records
            .get(slot)
            .map(|record| record.input.bytes())
            .ok_or(BufferError::InvalidSlot { slot })
    }

    /// Reads current bytes through a source pointer without prematurely validating a queued serial.
    /// Stale-serial rejection belongs to the source caller after this actual current-state read.
    pub fn word_at_address(&self, address: u32, offset: u32) -> Result<Option<u32>, BufferError> {
        let slot = [0u32, 1, 2]
            .into_iter()
            .find(|slot| record_address(self.guest_base, *slot, 0) == address)
            .ok_or(BufferError::ForeignAddress { address })?;
        let record = self
            .records
            .get(slot as usize)
            .ok_or(BufferError::ForeignAddress { address })?;
        record.input.word(offset)
    }

    /// Implements `4CC68`: null returns zero; a live owned record returns its known `+0x20`.
    pub fn serial_4cc68(&self, buffer: Option<BufferId>) -> Result<u32, BufferError> {
        let Some(id) = buffer else {
            return Ok(0);
        };
        let record = self.resolve(id)?;
        record.word(0x20).ok_or(BufferError::StaleBuffer { id })
    }

    /// Implements `4CD80`, preserving every field except record `+4` and `+0x20`.
    pub fn release_4cd80(
        &mut self,
        buffer: Option<BufferId>,
        mut observe: impl FnMut(Store),
    ) -> Result<ReleaseOutcome, BufferError> {
        if self.mode != 1 {
            return Ok(ReleaseOutcome::Ignored);
        }
        let Some(id) = buffer else {
            return Ok(ReleaseOutcome::Ignored);
        };
        let slot = self.resolve_slot(id)?;
        let record = self
            .records
            .get_mut(slot)
            .ok_or(BufferError::StaleBuffer { id })?;
        record.write(4, 0);
        observe(Store {
            pc: 0x0004_CDA0,
            address: id.guest_address.wrapping_add(4),
            width: 4,
            value: 0,
        });
        record.write(0x20, 0);
        observe(Store {
            pc: 0x0004_CDA4,
            address: id.guest_address.wrapping_add(0x20),
            width: 4,
            value: 0,
        });
        record.epoch = None;
        Ok(ReleaseOutcome::Released)
    }

    fn resolve_slot(&self, id: BufferId) -> Result<usize, BufferError> {
        if id.owner != self.owner {
            return Err(BufferError::ForeignBuffer { id });
        }
        let slot = usize::try_from(id.slot).map_err(|_| BufferError::StaleBuffer { id })?;
        let record = self
            .records
            .get(slot)
            .ok_or(BufferError::StaleBuffer { id })?;
        if record.epoch != Some(id.epoch)
            || record_address(self.guest_base, id.slot, 0) != id.guest_address
            || record.word(0x20) != Some(id.serial)
        {
            return Err(BufferError::StaleBuffer { id });
        }
        Ok(slot)
    }

    fn resolve(&self, id: BufferId) -> Result<&BufferRecord, BufferError> {
        let slot = self.resolve_slot(id)?;
        self.records
            .get(slot)
            .ok_or(BufferError::StaleBuffer { id })
    }
}

/// Executes the bounded typed boundary of `4CC7C` in original store/call order.
///
/// There is deliberately no incoming `a0` parameter: the instruction at `4CC7C` replaces it with
/// the `gp`-selected context. `read_659dc` supplies the byte read by that helper. `critical_6292c`
/// receives exact `a0`/`a2` values and the mutable stack word passed as `a1`; its return is looped
/// on until nonzero, an error, or exhaustion of `loop_budget`.
pub fn request_4cc7c<E>(
    context: Option<&mut BufferContext>,
    a1: u32,
    a2: u32,
    loop_budget: usize,
    read_659dc: &mut impl FnMut() -> u32,
    critical_6292c: &mut impl FnMut(u32, &mut u32, u32) -> Result<u32, E>,
    observe: impl FnMut(Store),
) -> Result<RequestOutcome, RequestError<E>> {
    request_4cc7c_fallible(
        context,
        a1,
        a2,
        loop_budget,
        &mut || Ok(read_659dc()),
        critical_6292c,
        observe,
    )
}

/// Same source helper with a fallible `659DC` input. A missing read cannot become fake readiness.
pub fn request_4cc7c_fallible<E>(
    context: Option<&mut BufferContext>,
    a1: u32,
    a2: u32,
    loop_budget: usize,
    read_659dc: &mut impl FnMut() -> Result<u32, E>,
    critical_6292c: &mut impl FnMut(u32, &mut u32, u32) -> Result<u32, E>,
    mut observe: impl FnMut(Store),
) -> Result<RequestOutcome, RequestError<E>> {
    let outcome = request_prefix_4cc7c(context, a1, a2, &mut observe)?;
    let RequestOutcome::Allocated(id) = outcome else {
        return Ok(outcome);
    };
    let mut temporary_word = EXPECTED_659DC;
    if read_659dc().map_err(|error| RequestError::ReadService { buffer: id, error })?
        == temporary_word
    {
        return Ok(RequestOutcome::Allocated(id));
    }
    for attempt in 0..loop_budget {
        match critical_6292c(0x0E, &mut temporary_word, 0) {
            Ok(value) if value != 0 => return Ok(RequestOutcome::Allocated(id)),
            Ok(_) => {}
            Err(error) => {
                return Err(RequestError::CriticalService {
                    buffer: id,
                    attempts: attempt.saturating_add(1),
                    temporary_word,
                    error,
                });
            }
        }
    }
    Err(RequestError::LoopBudgetExhausted {
        buffer: id,
        attempts: loop_budget,
        temporary_word,
    })
}

/// Executes only the allocation and nine stores preceding the device-mode call at 4CD3C.
/// Allocated here means this prefix has retained its record; the caller MUST still perform the
/// original 659DC/6292C suffix before returning a successful complete request. Ending this borrow
/// permits actual CD interrupt callbacks to access the same buffer owner during that suffix.
pub(crate) fn request_prefix_4cc7c<E>(
    context: Option<&mut BufferContext>,
    a1: u32,
    a2: u32,
    mut observe: impl FnMut(Store),
) -> Result<RequestOutcome, RequestError<E>> {
    let context = context.ok_or(RequestError::MissingContext)?;
    if context.mode != 1 {
        return Ok(RequestOutcome::ModeDisabled);
    }

    let mut selected = None;
    for (record, slot) in context.records.iter_mut().zip([0u32, 1, 2]) {
        let flags = record
            .word(4)
            .ok_or(RequestError::MissingRecordWord { slot, offset: 4 })?;
        if flags == 0 {
            selected = Some((record, slot, flags));
            break;
        }
    }
    let Some((record, slot, old_flags)) = selected else {
        return Ok(RequestOutcome::Exhausted);
    };

    let epoch = next_identity(&NEXT_EPOCH).ok_or(RequestError::IdentityExhausted)?;
    let guest_address = record_address(context.guest_base, slot, 0);
    let serial = context.serial;
    for (pc, offset, value) in [
        (0x0004_CCFC, 0x1C, a1),
        (0x0004_CD00, 0x18, a2),
        (0x0004_CD04, 0x14, 0),
        (0x0004_CD08, 0x08, 0),
        (0x0004_CD0C, 0x0C, 0),
        (0x0004_CD10, 0x10, 0),
        (0x0004_CD18, 0x04, old_flags | 1),
        (0x0004_CD24, 0x20, serial),
    ] {
        record.write(offset, value);
        observe(Store {
            pc,
            address: guest_address.wrapping_add(offset),
            width: 4,
            value,
        });
    }
    context.serial = context.serial.wrapping_add(1);
    observe(Store {
        pc: 0x0004_CD38,
        address: context.guest_base.wrapping_add(SERIAL_OFFSET),
        width: 4,
        value: context.serial,
    });

    let id = BufferId {
        owner: context.owner,
        epoch,
        slot,
        guest_address,
        serial,
    };
    record.epoch = Some(id.epoch);

    Ok(RequestOutcome::Allocated(id))
}

const fn word_index(offset: u32) -> Option<usize> {
    match offset {
        0 => Some(0),
        4 => Some(1),
        8 => Some(2),
        0x0C => Some(3),
        0x10 => Some(4),
        0x14 => Some(5),
        0x18 => Some(6),
        0x1C => Some(7),
        0x20 => Some(8),
        _ => None,
    }
}

const fn record_address(base: u32, slot: u32, offset: u32) -> u32 {
    base.wrapping_add(RECORDS_OFFSET)
        .wrapping_add(slot.wrapping_mul(RECORD_STRIDE))
        .wrapping_add(offset)
}

fn next_identity(counter: &AtomicU64) -> Option<u64> {
    counter
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        })
        .ok()
}

#[cfg(test)]
mod checkpoint_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use hp2_checkpoint::{Decoder, Encoder, IdentityDomain, Snapshot};
    #[test]
    fn checkpoint_remints_buffer_capabilities_preserving_guest_serial_and_byte_validity() {
        let mut input = BufferContextInput::new(0x1000, 0, 19);
        input.records[0].set_word(0x20, 7).unwrap();
        let mut original = BufferContext::new(input).unwrap();
        let epoch = CheckpointEpoch::mint().unwrap();
        original.records[0].epoch = Some(epoch);
        let old = BufferId {
            owner: original.owner,
            epoch,
            slot: 0,
            guest_address: record_address(original.guest_base, 0, 0),
            serial: 7,
        };
        assert_eq!(original.serial_4cc68(Some(old)).unwrap(), 7);
        let mut encoder = Encoder::new();
        original.encode(&mut encoder).unwrap();
        old.encode(&mut encoder).unwrap();
        let bytes = encoder.finish();
        let mut decoder = Decoder::new(&bytes, &[]);
        let restored = BufferContext::decode(&mut decoder).unwrap();
        let fresh = BufferId::decode(&mut decoder).unwrap();
        decoder.finish().unwrap();
        assert_ne!(old.owner, fresh.owner);
        assert_ne!(old.epoch, fresh.epoch);
        assert!(restored.serial_4cc68(Some(old)).is_err());
        assert_eq!(restored.serial_4cc68(Some(fresh)).unwrap(), 7);
        assert_eq!(
            restored.record_bytes(0).unwrap(),
            original.record_bytes(0).unwrap()
        );
        assert_eq!(restored.serial_counter(), 19);
        let mut second = Encoder::new();
        restored.encode(&mut second).unwrap();
        fresh.encode(&mut second).unwrap();
        assert_eq!(bytes, second.finish());
    }
}
