//! Secondary-object storage and the original split/coalescing frame-block layout.
//!
//! Guest links are represented by stable object, frame and block identities. Sparse secondary
//! fields distinguish reset/constructor writes from residual bytes; no checkpoint object bytes are
//! accepted as initialization.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use hp2_potter_static_world::gte::Gte;
use hp2_potter_static_world::{Executable, WorldError, draw};

use crate::actor_bootstrap::{CreationRecord, FrameId, NativeFrame, ObjectId};
use crate::actor_init::{DpsxOffset, EventSlot, Value};

use super::{
    FRAME_ALLOCATION_RETURN_PC, FRAME_FIRST_FIT_PC, FRAME_REQUEST_PC, FRAME_WRAPPER_RESUME_PC,
    FRAME_ZEROED_PC, InitialFrameSnapshot, InitialPoolsSnapshot, InitialStage, InitialStageEvent,
    InitialStagePayload, InitialStageSnapshot, InitialStageTransition, PoolKind, PoolObject,
};

/// A typed frame-relative word address stored in a secondary object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SecondaryFrameAddress {
    /// Allocation containing the word.
    pub frame: FrameId,
    /// Zero-based word offset in that allocation.
    pub word: u32,
}

/// Defined secondary-object word values with typed guest-pointer replacements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum SecondaryValue {
    /// Raw scalar bits.
    Word(u32),
    /// Non-null DPSX script position.
    Dpsx(DpsxOffset),
    /// Nullable DPSX path link.
    Path(Option<DpsxOffset>),
    /// Pointer into this object's frame.
    Frame(SecondaryFrameAddress),
    /// Nullable secondary-list object link.
    Object(Option<ObjectId>),
    /// Original `0x0007DCC8` sentinel written to secondary `obj+0x20`.
    SecondaryListSentinel,
}

/// Sparse secondary-object state. Wider writes invalidate overlapping narrower writes.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SecondaryObject {
    words: BTreeMap<u32, SecondaryValue>,
    halfwords: BTreeMap<u32, u16>,
    bytes: BTreeMap<u32, u8>,
    residue: BTreeMap<u32, u8>,
}

impl SecondaryObject {
    fn empty() -> Self {
        Self::default()
    }

    fn apply_reset(&mut self) {
        let object = self;
        object.define_word(0, SecondaryValue::Word(0));
        object.define_word(4, SecondaryValue::Word(0));
        object.define_word(0x9C, SecondaryValue::Word(0));
        object.define_word(0xA0, SecondaryValue::Word(0));
        object.define_word(0x0C, SecondaryValue::Object(None));
        object.define_word(0x10, SecondaryValue::Object(None));
        object.define_word(0x14, SecondaryValue::Path(None));
        object.define_word(0x18, SecondaryValue::Path(None));
        object.define_word(0x1C, SecondaryValue::Path(None));
        object.define_word(0xB0, SecondaryValue::Word(0x1000));
        object.define_word(0xB4, SecondaryValue::Word(0x8000));
        object.define_word(0xB8, SecondaryValue::Word(0));
        object.define_word(0xBC, SecondaryValue::Word(0));
    }

    /// Returns the defined word at exactly `offset`.
    pub fn word(&self, offset: u32) -> Option<SecondaryValue> {
        self.words.get(&offset).copied().or_else(|| {
            if !offset.is_multiple_of(4)
                || !(0..4).any(|part| self.residue.contains_key(&offset.wrapping_add(part)))
            {
                return None;
            }
            Some(SecondaryValue::Word(u32::from_le_bytes([
                self.scalar_byte(offset)?,
                self.scalar_byte(offset.checked_add(1)?)?,
                self.scalar_byte(offset.checked_add(2)?)?,
                self.scalar_byte(offset.checked_add(3)?)?,
            ])))
        })
    }

    /// Returns the defined halfword at exactly `offset`.
    pub fn halfword(&self, offset: u32) -> Option<u16> {
        self.halfwords.get(&offset).copied().or_else(|| {
            if !offset.is_multiple_of(2)
                || !(0..2).any(|part| self.residue.contains_key(&offset.wrapping_add(part)))
            {
                return None;
            }
            Some(u16::from_le_bytes([
                self.scalar_byte(offset)?,
                self.scalar_byte(offset.checked_add(1)?)?,
            ]))
        })
    }

    /// Returns the defined byte at exactly `offset`.
    pub fn byte(&self, offset: u32) -> Option<u8> {
        self.bytes
            .get(&offset)
            .or_else(|| self.residue.get(&offset))
            .copied()
    }

    fn scalar_byte(&self, offset: u32) -> Option<u8> {
        if let Some(value) = self.bytes.get(&offset) {
            return Some(*value);
        }
        if let Some(value) = self.halfwords.get(&(offset & !1)) {
            return Some((value >> ((offset & 1) * 8)) as u8);
        }
        if let Some(value) = self.words.get(&(offset & !3)) {
            return match value {
                SecondaryValue::Word(value) => Some((value >> ((offset & 3) * 8)) as u8),
                _ => None,
            };
        }
        self.residue.get(&offset).copied()
    }

    /// Whether any exact-width write defines a field starting at `offset`.
    pub fn is_defined(&self, offset: u32) -> bool {
        self.words.contains_key(&offset)
            || self.halfwords.contains_key(&offset)
            || self.bytes.contains_key(&offset)
            || self.residue.contains_key(&offset)
    }

    /// Sorted starting offsets of every currently defined field.
    pub fn defined_offsets(&self) -> Vec<u32> {
        let mut offsets = self
            .words
            .keys()
            .chain(self.halfwords.keys())
            .chain(self.bytes.keys())
            .chain(self.residue.keys())
            .copied()
            .collect::<Vec<_>>();
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }

    fn define_word(&mut self, offset: u32, value: SecondaryValue) {
        let end = offset.wrapping_add(4);
        self.halfwords.remove(&offset);
        self.halfwords.remove(&offset.wrapping_add(2));
        self.bytes.retain(|at, _| *at < offset || *at >= end);
        self.residue.retain(|at, _| *at < offset || *at >= end);
        self.words.insert(offset, value);
    }

    fn define_halfword(&mut self, offset: u32, value: u16) {
        let end = offset.wrapping_add(2);
        self.words.remove(&(offset & !3));
        self.bytes.retain(|at, _| *at < offset || *at >= end);
        self.residue.retain(|at, _| *at < offset || *at >= end);
        self.halfwords.insert(offset, value);
    }

    fn define_byte(&mut self, offset: u32, value: u8) {
        self.words.remove(&(offset & !3));
        self.halfwords.remove(&(offset & !1));
        self.residue.remove(&offset);
        self.bytes.insert(offset, value);
    }
}

/// Host reservation or free-list validation failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PoolError {
    /// Resource-derived capacity cannot be represented or reserved on the host.
    CapacityReservation {
        /// Requested number of secondary records.
        capacity: u32,
    },
    /// A free-list index is outside the declared table.
    FreeIndexOutsideCapacity {
        /// Invalid object identity.
        object: ObjectId,
        /// Declared table capacity.
        capacity: u32,
    },
    /// One record occurs more than once in the explicit free list.
    DuplicateFreeObject(ObjectId),
    /// Resource scratch or pool coordinates are not a checked, aligned 32-bit span.
    ResidueRange,
    /// Raw TPSX uploads have no decompression scratch allocation.
    ResidueRequiresRle,
}

impl fmt::Display for PoolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CapacityReservation { capacity } => {
                write!(f, "cannot reserve {capacity} secondary object records")
            }
            Self::FreeIndexOutsideCapacity { object, capacity } => write!(
                f,
                "secondary free object {} exceeds capacity {capacity}",
                object.0
            ),
            Self::ResidueRange => write!(f, "secondary TPSX residue span is invalid"),
            Self::ResidueRequiresRle => write!(f, "secondary residue requires TPSX RLE scratch"),
            Self::DuplicateFreeObject(object) => {
                write!(f, "duplicate secondary free object {}", object.0)
            }
        }
    }
}

impl std::error::Error for PoolError {}

/// Secondary free list and head-inserted active list, with sparse per-record state.
///
/// The active list is the `[0x0007DCC0]` list, not the set of secondary allocations: variant 1 of
/// `fn_00039618` (`0x00039BB0..0x00039BF4`) links a new primary object after a secondary caller, so
/// list members carry their own memory pool. The World links `+0x0C/+0x10` define the order; this
/// vector mirrors them after every list store.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct SecondaryPool {
    objects: Vec<SecondaryObject>,
    free: VecDeque<ObjectId>,
    active: Vec<PoolObject>,
    active_count: u32,
    object_limit: u32,
}

impl SecondaryPool {
    /// Adopt actual completed reset bytes. Converting verified scalar links into typed identities
    /// is host bookkeeping, not another source reset or a new write to the guest journal.
    pub(super) fn adopt_reset_payload(
        capacity: u32,
        base: u32,
        bytes: &[Option<u8>],
    ) -> Result<Self, PoolError> {
        if bytes.len() != capacity as usize * super::SECONDARY_OBJECT_STRIDE as usize {
            return Err(PoolError::ResidueRange);
        }
        let mut pool = Self::new(
            (0..capacity).rev().map(|i| ObjectId(i as usize)).collect(),
            capacity,
        )?;
        for (index, (object, raw)) in pool
            .objects
            .iter_mut()
            .zip(bytes.chunks_exact(204))
            .enumerate()
        {
            *object = SecondaryObject::empty();
            for (offset, byte) in raw.iter().enumerate() {
                if let Some(byte) = byte {
                    object.residue.insert(offset as u32, *byte);
                }
            }
            let previous = index.checked_sub(1).map(ObjectId);
            for (offset, bits, typed) in [
                (0, 0, SecondaryValue::Word(0)),
                (4, 0, SecondaryValue::Word(0)),
                (0x9C, 0, SecondaryValue::Word(0)),
                (0xA0, 0, SecondaryValue::Word(0)),
                (
                    0x0C,
                    previous.map_or(0, |id| base + id.0 as u32 * 204),
                    SecondaryValue::Object(previous),
                ),
                (0x10, 0, SecondaryValue::Object(None)),
                (0x14, 0, SecondaryValue::Path(None)),
                (0x18, 0, SecondaryValue::Path(None)),
                (0x1C, 0, SecondaryValue::Path(None)),
                (0xB0, 0x1000, SecondaryValue::Word(0x1000)),
                (0xB4, 0x8000, SecondaryValue::Word(0x8000)),
                (0xB8, 0, SecondaryValue::Word(0)),
                (0xBC, 0, SecondaryValue::Word(0)),
            ] {
                if object.word(offset) != Some(SecondaryValue::Word(bits)) {
                    return Err(PoolError::ResidueRange);
                }
                object.define_word(offset, typed);
            }
        }
        Ok(pool)
    }
    /// Creates an explicit reaching free list. Unwritten object fields remain undefined.
    pub fn new(free: Vec<ObjectId>, object_limit: u32) -> Result<Self, PoolError> {
        let capacity =
            usize::try_from(object_limit).map_err(|_| PoolError::CapacityReservation {
                capacity: object_limit,
            })?;
        let mut objects = Vec::new();
        objects
            .try_reserve_exact(capacity)
            .map_err(|_| PoolError::CapacityReservation {
                capacity: object_limit,
            })?;
        objects.resize(capacity, SecondaryObject::empty());
        let mut active = Vec::new();
        active
            .try_reserve_exact(capacity)
            .map_err(|_| PoolError::CapacityReservation {
                capacity: object_limit,
            })?;
        let mut seen = BTreeSet::new();
        for object in &free {
            if object.0 >= capacity {
                return Err(PoolError::FreeIndexOutsideCapacity {
                    object: *object,
                    capacity: object_limit,
                });
            }
            if !seen.insert(*object) {
                return Err(PoolError::DuplicateFreeObject(*object));
            }
        }
        // The explicit free-list history also defines each record's +0x0C link. Allocation
        // reads that field at 0x396E4 and leaves it intact until active-list insertion.
        for (index, object) in free.iter().copied().enumerate() {
            if let Some(native) = objects.get_mut(object.0) {
                native.define_word(0x0C, SecondaryValue::Object(free.get(index + 1).copied()));
            }
        }
        Ok(Self {
            objects,
            free: free.into(),
            active,
            active_count: 0,
            object_limit,
        })
    }

    /// Rebuilds the original reverse free list and the `fn_0003BD4C` reset fields.
    pub fn reset(capacity: u32) -> Result<Self, PoolError> {
        let free = (0..capacity)
            .rev()
            .map(|index| ObjectId(index as usize))
            .collect::<Vec<_>>();
        let mut pool = Self::new(free, capacity)?;
        for (index, object) in pool.objects.iter_mut().enumerate() {
            object.apply_reset();
            // fn_0003BFA0 writes the previous free head after fn_0003BD4C returns.
            // The loop at 0x3C134/0x3C148 constructs the reverse list with stride 0xCC.
            object.define_word(
                0x0C,
                SecondaryValue::Object(index.checked_sub(1).map(ObjectId)),
            );
        }
        Ok(pool)
    }

    /// Reuses the written part of the earlier TPSX RLE scratch allocation, then executes reset.
    ///
    /// Both guest bases are explicit allocator inputs. Values come only from decoded resource
    /// halfwords, never a RAM snapshot. The caller must establish that no intervening allocation
    /// wrote this pool span; unknown decoder halfwords and nonoverlapping bytes remain unknown.
    /// This preserves resource residue without claiming the earlier allocator history is native.
    pub fn reset_with_tpsx_residue(
        capacity: u32,
        pool_base: u32,
        scratch_base: u32,
        pages: &hp2_potter_static_world::tpsx::TexturePages,
    ) -> Result<Self, PoolError> {
        if !pages.rle {
            return Err(PoolError::ResidueRequiresRle);
        }
        let pool_bytes = capacity
            .checked_mul(super::SECONDARY_OBJECT_STRIDE)
            .ok_or(PoolError::ResidueRange)?;
        let pool_end = pool_base
            .checked_add(pool_bytes)
            .ok_or(PoolError::ResidueRange)?;
        let scratch_bytes = pages
            .pages
            .iter()
            .try_fold(0u32, |count, page| {
                let bytes = u32::try_from(page.words.len()).ok()?.checked_mul(2)?;
                count.checked_add(bytes)
            })
            .ok_or(PoolError::ResidueRange)?;
        scratch_base
            .checked_add(scratch_bytes)
            .ok_or(PoolError::ResidueRange)?;
        if !pool_base.is_multiple_of(4) || !scratch_base.is_multiple_of(2) {
            return Err(PoolError::ResidueRange);
        }
        let mut pool = Self::reset(capacity)?;
        // Establish the scratch bytes before applying the actual pool reset writes.
        for object in &mut pool.objects {
            *object = SecondaryObject::empty();
        }
        let mut address = scratch_base;
        for page in &pages.pages {
            for word in &page.words {
                if let Some(word) = word {
                    for (part, byte) in word.to_le_bytes().into_iter().enumerate() {
                        let at = address.wrapping_add(part as u32);
                        if at >= pool_base && at < pool_end {
                            let offset = at.wrapping_sub(pool_base);
                            let index = (offset / super::SECONDARY_OBJECT_STRIDE) as usize;
                            let object =
                                pool.objects.get_mut(index).ok_or(PoolError::ResidueRange)?;
                            object
                                .residue
                                .insert(offset % super::SECONDARY_OBJECT_STRIDE, byte);
                        }
                    }
                }
                address = address.wrapping_add(2);
            }
        }
        for (index, object) in pool.objects.iter_mut().enumerate() {
            object.apply_reset();
            object.define_word(
                0x0C,
                SecondaryValue::Object(index.checked_sub(1).map(ObjectId)),
            );
        }
        Ok(pool)
    }

    /// Original secondary capacity from `word(header+0x34)`.
    pub const fn object_limit(&self) -> u32 {
        self.object_limit
    }

    /// Current allocation count, including a partially constructed object.
    pub const fn active_count(&self) -> u32 {
        self.active_count
    }

    /// Number of remaining free records.
    pub fn free_count(&self) -> usize {
        self.free.len()
    }

    /// Current free-list head.
    pub fn free_head(&self) -> Option<ObjectId> {
        self.free.front().copied()
    }

    /// Head-first `[0x0007DCC0]` list order. Members keep their memory pool: a primary object
    /// linked after a secondary caller is a member of this list, not of the primary list.
    pub fn active(&self) -> &[PoolObject] {
        &self.active
    }

    /// Head of the list while it can only contain secondary records: the initial loader and its
    /// secondary constructor run before any script, so a primary head here is a typed error.
    pub(crate) fn construction_head(&self) -> Result<Option<ObjectId>, SecondaryError> {
        match self.active.first() {
            None => Ok(None),
            Some(head) if head.pool == PoolKind::Secondary => Ok(Some(head.object)),
            Some(_) => Err(SecondaryError::Internal(
                "primary object heads the secondary list during construction",
            )),
        }
    }

    pub(crate) fn recycle_head(&mut self, object: ObjectId) {
        self.free.push_front(object);
    }

    pub(crate) fn set_live_count(&mut self, count: u32) {
        self.active_count = count;
    }

    pub(crate) fn set_live_head(&mut self, head: Option<PoolObject>) {
        if let Some(head) = head {
            self.active.retain(|entry| *entry != head);
            self.active.insert(0, head);
        } else {
            self.active.clear();
        }
    }

    pub(crate) fn retire_linked(&mut self, object: PoolObject) {
        self.active.retain(|entry| *entry != object);
    }

    /// Mirrors `0x00039BF4` (`[caller+0x0C] = new`) for a caller linked in this list.
    /// Returns `false` without a change when the caller is not a member.
    pub(crate) fn insert_after(&mut self, caller: PoolObject, inserted: PoolObject) -> bool {
        let Some(position) = self.active.iter().position(|entry| *entry == caller) else {
            return false;
        };
        self.active.insert(position + 1, inserted);
        true
    }

    /// Sparse state of a free, partial or completed record.
    pub fn object(&self, object: ObjectId) -> Option<&SecondaryObject> {
        self.objects.get(object.0)
    }

    fn object_mut(&mut self, object: ObjectId) -> Option<&mut SecondaryObject> {
        self.objects.get_mut(object.0)
    }

    fn allocate(&mut self) -> Option<ObjectId> {
        if self.active_count >= self.object_limit {
            return None;
        }
        let object = self.free.pop_front()?;
        self.active_count = self.active_count.checked_add(1)?;
        Some(object)
    }

    fn link(&mut self, object: ObjectId) {
        self.active.insert(
            0,
            PoolObject {
                pool: PoolKind::Secondary,
                object,
            },
        );
    }
}

/// One frame-block header and its payload size. Links are derived from owner order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FrameBlock {
    /// Header offset in words relative to the reset allocation base.
    pub header_word: u32,
    /// Payload size stored by original `SH block+8`.
    pub payload_words: u16,
    /// Whether original `block+0xA` is nonzero.
    pub allocated: bool,
}

impl FrameBlock {
    /// Creates a free block in explicit reaching history.
    pub const fn free(header_word: u32, payload_words: u16) -> Self {
        Self {
            header_word,
            payload_words,
            allocated: false,
        }
    }

    /// Creates an allocated block in explicit reaching history.
    pub const fn allocated(header_word: u32, payload_words: u16) -> Self {
        Self {
            header_word,
            payload_words,
            allocated: true,
        }
    }
}

/// Snapshot of original three-word block metadata with typed link offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FrameBlockMetadata {
    /// This block's header offset.
    pub header_word: u32,
    /// Original `block+0`: next header, or null.
    pub next: Option<u32>,
    /// Original `block+4`: previous header, or null.
    pub previous: Option<u32>,
    /// Original unsigned halfword `block+8`.
    pub payload_words: u16,
    /// Original halfword `block+0xA` normalized to its zero/nonzero predicate.
    pub allocated: bool,
}

/// Successful source block allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FrameAllocation {
    /// Stable allocation handle, never a guest address.
    pub id: FrameId,
    /// Header offset of the allocated block.
    pub header_word: u32,
    /// Returned payload offset (`header+3`).
    pub payload_word: u32,
    /// Payload words requested by `fn_00048584` and zero-filled.
    pub requested_words: usize,
    /// Actual block payload size, larger than requested for a non-tail no-split.
    pub block_payload_words: u16,
    /// Whether a new free header was split from the tail.
    pub split: bool,
    /// Whether that new free header immediately coalesced with the next free block.
    pub coalesced: bool,
}

/// Checked guest-address resolution to one live allocation and byte displacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedFrameAddress {
    /// Stable allocation selected by the address.
    pub frame: FrameId,
    /// Original guest address accepted by the owner.
    pub address: u32,
    /// Byte displacement from the allocation payload base.
    pub offset: u32,
}

/// One completed byte-write during forward copy, before the next source byte is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameByteWrite {
    /// Stable allocation changed by the write.
    pub frame: FrameId,
    /// Guest destination of this byte.
    pub address: u32,
    /// Byte displacement in the destination allocation.
    pub offset: u32,
    /// Actual stored byte.
    pub value: u8,
}

/// One known word value or an explicitly unobserved residual word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum FramePayloadValue {
    /// No reaching writer or observation establishes this word.
    Unknown,
    /// Original scalar bits, including a known zero word.
    Word(u32),
    /// Relocated DPSX value retained as a typed handle rather than fabricated guest bits.
    Dpsx(DpsxOffset),
    /// Another typed VM address handle retained without converting it to scalar guest bits.
    Handle(crate::value::Ptr),
}

/// A maximal run of equal payload values relative to one allocation's payload base.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FramePayloadRange {
    /// Zero-based word offset within the allocation payload.
    pub word: u32,
    /// Number of consecutive words with `value`.
    pub words: usize,
    /// Known value or explicit residual state.
    pub value: FramePayloadValue,
}

/// Sparse payload state of one allocation at a native stage.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FramePayloadSnapshot {
    /// Stable allocation identity.
    pub frame: FrameId,
    /// Complete block payload size, including any unrequested no-split tail.
    pub block_payload_words: u16,
    /// Ordered, non-overlapping ranges covering the complete block payload.
    pub ranges: Vec<FramePayloadRange>,
}

impl FramePayloadSnapshot {
    /// Number of words with a reaching writer or other known value.
    pub fn known_words(&self) -> usize {
        self.ranges
            .iter()
            .filter(|range| range.value != FramePayloadValue::Unknown)
            .map(|range| range.words)
            .sum()
    }

    /// Checks a bounded range for actual known zero words, not merely a zeroing counter.
    pub fn range_is_zero(&self, start_word: u32, words: usize) -> bool {
        let Ok(start) = usize::try_from(start_word) else {
            return false;
        };
        let Some(end) = start.checked_add(words) else {
            return false;
        };
        if end > usize::from(self.block_payload_words) {
            return false;
        }
        self.ranges
            .iter()
            .filter(|range| range.value == FramePayloadValue::Word(0))
            .map(|range| {
                let Ok(range_start) = usize::try_from(range.word) else {
                    return 0;
                };
                let range_end = range_start.saturating_add(range.words);
                let overlap_start = range_start.max(start);
                let overlap_end = range_end.min(end);
                overlap_end.saturating_sub(overlap_start)
            })
            .sum::<usize>()
            == words
    }
}

#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct FramePayload {
    words: Vec<FramePayloadValue>,
    byte_writes: BTreeMap<usize, u8>,
}

impl FramePayload {
    fn base_word(&self, index: usize) -> FramePayloadValue {
        self.words
            .get(index)
            .copied()
            .unwrap_or(FramePayloadValue::Unknown)
    }

    fn scalar_word(&self, frame: FrameId, index: usize) -> Result<FramePayloadValue, FrameError> {
        let base = self.base_word(index);
        let start = index.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let end = start.checked_add(4).ok_or(FrameError::SizeOverflow)?;
        let offset = u32::try_from(start).map_err(|_| FrameError::SizeOverflow)?;
        if !(start..end).any(|byte| self.byte_writes.contains_key(&byte)) {
            return match base {
                FramePayloadValue::Unknown => Err(FrameError::UninitializedPayload {
                    frame,
                    offset,
                    width: 4,
                }),
                known => Ok(known),
            };
        }
        let base_bytes = match base {
            FramePayloadValue::Word(value) => Some(value.to_le_bytes()),
            FramePayloadValue::Dpsx(_)
            | FramePayloadValue::Handle(_)
            | FramePayloadValue::Unknown => None,
        };
        let mut bytes = [0u8; 4];
        for (lane, destination) in bytes.iter_mut().enumerate() {
            let byte = start.checked_add(lane).ok_or(FrameError::SizeOverflow)?;
            if let Some(value) = self.byte_writes.get(&byte) {
                *destination = *value;
            } else if let Some(value) = base_bytes
                .as_ref()
                .and_then(|bytes| bytes.get(lane))
                .copied()
            {
                *destination = value;
            } else {
                return Err(match base {
                    FramePayloadValue::Dpsx(_) | FramePayloadValue::Handle(_) => {
                        FrameError::NonScalarPayload {
                            frame,
                            offset,
                            width: 4,
                        }
                    }
                    FramePayloadValue::Word(_) | FramePayloadValue::Unknown => {
                        FrameError::UninitializedPayload {
                            frame,
                            offset,
                            width: 4,
                        }
                    }
                });
            }
        }
        Ok(FramePayloadValue::Word(u32::from_le_bytes(bytes)))
    }

    fn snapshot_word(&self, frame: FrameId, index: usize) -> FramePayloadValue {
        self.scalar_word(frame, index)
            .unwrap_or(FramePayloadValue::Unknown)
    }

    fn snapshot(&self, frame: FrameId) -> FramePayloadSnapshot {
        let mut ranges: Vec<FramePayloadRange> = Vec::new();
        let mut start = 0usize;
        let mut current = self.snapshot_word(frame, 0);
        for index in 1..self.words.len() {
            let value = self.snapshot_word(frame, index);
            if value != current {
                ranges.push(FramePayloadRange {
                    word: start as u32,
                    words: index - start,
                    value: current,
                });
                start = index;
                current = value;
            }
        }
        if !self.words.is_empty() {
            ranges.push(FramePayloadRange {
                word: start as u32,
                words: self.words.len() - start,
                value: current,
            });
        }
        FramePayloadSnapshot {
            frame,
            block_payload_words: self.words.len() as u16,
            ranges,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct PhysicalPayload {
    words: BTreeMap<u32, FramePayloadValue>,
    byte_writes: BTreeMap<u32, u8>,
}

impl PhysicalPayload {
    fn word_span(
        &self,
        frame: FrameId,
        index: u32,
        offset: u32,
        words: u32,
    ) -> Result<Vec<FramePayloadValue>, FrameError> {
        let end = index.checked_add(words).ok_or(FrameError::SizeOverflow)?;
        let byte_start = index.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let byte_end = end.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let mut bases = self.words.range(index..end).peekable();
        let mut writes = self.byte_writes.range(byte_start..byte_end).peekable();
        let mut values = Vec::with_capacity(words as usize);
        for word in index..end {
            let base = if bases.peek().is_some_and(|(at, _)| **at == word) {
                bases
                    .next()
                    .map_or(FramePayloadValue::Unknown, |(_, value)| *value)
            } else {
                FramePayloadValue::Unknown
            };
            let byte = word * 4;
            let error_offset = offset + (word - index) * 4;
            let mut known = if matches!(base, FramePayloadValue::Word(_)) {
                15
            } else {
                0
            };
            let mut bytes = match base {
                FramePayloadValue::Word(value) => value.to_le_bytes(),
                _ => [0; 4],
            };
            let mut overlaid = false;
            while writes.peek().is_some_and(|(at, _)| **at < byte + 4) {
                if let Some((at, value)) = writes.next() {
                    let lane = (at - byte) as usize;
                    if let Some(destination) = bytes.get_mut(lane) {
                        *destination = *value;
                        known |= 1 << lane;
                        overlaid = true;
                    }
                }
            }
            let value = if overlaid && known == 15 {
                FramePayloadValue::Word(u32::from_le_bytes(bytes))
            } else if base == FramePayloadValue::Unknown {
                return Err(FrameError::UninitializedPayload {
                    frame,
                    offset: error_offset,
                    width: 4,
                });
            } else if overlaid && known != 15 {
                return Err(FrameError::NonScalarPayload {
                    frame,
                    offset: error_offset,
                    width: 4,
                });
            } else {
                base
            };
            values.push(value);
        }
        Ok(values)
    }

    fn base_word(&self, index: u32) -> FramePayloadValue {
        self.words
            .get(&index)
            .copied()
            .unwrap_or(FramePayloadValue::Unknown)
    }

    fn scalar_word(
        &self,
        frame: FrameId,
        index: u32,
        error_offset: u32,
    ) -> Result<FramePayloadValue, FrameError> {
        let base = self.base_word(index);
        let start = index.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let end = start.checked_add(4).ok_or(FrameError::SizeOverflow)?;
        let offset = error_offset;
        if !(start..end).any(|byte| self.byte_writes.contains_key(&byte)) {
            return match base {
                FramePayloadValue::Unknown => Err(FrameError::UninitializedPayload {
                    frame,
                    offset,
                    width: 4,
                }),
                known => Ok(known),
            };
        }
        let base_bytes = match base {
            FramePayloadValue::Word(value) => Some(value.to_le_bytes()),
            FramePayloadValue::Dpsx(_)
            | FramePayloadValue::Handle(_)
            | FramePayloadValue::Unknown => None,
        };
        let mut bytes = [0u8; 4];
        for (lane, destination) in bytes.iter_mut().enumerate() {
            let byte = start
                .checked_add(u32::try_from(lane).map_err(|_| FrameError::SizeOverflow)?)
                .ok_or(FrameError::SizeOverflow)?;
            if let Some(value) = self.byte_writes.get(&byte) {
                *destination = *value;
            } else if let Some(value) = base_bytes
                .as_ref()
                .and_then(|bytes| bytes.get(lane))
                .copied()
            {
                *destination = value;
            } else {
                return Err(match base {
                    FramePayloadValue::Dpsx(_) | FramePayloadValue::Handle(_) => {
                        FrameError::NonScalarPayload {
                            frame,
                            offset,
                            width: 4,
                        }
                    }
                    FramePayloadValue::Word(_) | FramePayloadValue::Unknown => {
                        FrameError::UninitializedPayload {
                            frame,
                            offset,
                            width: 4,
                        }
                    }
                });
            }
        }
        Ok(FramePayloadValue::Word(u32::from_le_bytes(bytes)))
    }

    fn snapshot_word(&self, frame: FrameId, index: u32, error_offset: u32) -> FramePayloadValue {
        self.scalar_word(frame, index, error_offset)
            .unwrap_or(FramePayloadValue::Unknown)
    }

    fn write(&mut self, start: u32, values: &[FramePayloadValue]) -> Result<(), FrameError> {
        let end = start
            .checked_add(u32::try_from(values.len()).map_err(|_| FrameError::SizeOverflow)?)
            .ok_or(FrameError::SizeOverflow)?;
        let byte_start = start.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let byte_end = end.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        for (index, value) in (start..end).zip(values.iter().copied()) {
            self.words.insert(index, value);
        }
        let overwritten: Vec<_> = self
            .byte_writes
            .range(byte_start..byte_end)
            .map(|(&byte, _)| byte)
            .collect();
        for byte in overwritten {
            self.byte_writes.remove(&byte);
        }
        Ok(())
    }

    fn write_byte(&mut self, byte: u32, value: u8) {
        self.byte_writes.insert(byte, value);
    }
}

fn physical_link(header: Option<u32>) -> FramePayloadValue {
    header.map_or(FramePayloadValue::Word(0), |header| {
        FramePayloadValue::Handle(crate::value::Ptr::Heap(header.wrapping_mul(4)))
    })
}

/// Observable allocator operations performed by this native owner.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum FrameEvent {
    /// A block was returned by first-fit allocation. Initial wrapper users zero it separately.
    Allocated(FrameAllocation),
    /// First-fit allocation returned null.
    AllocationFailed {
        /// Requested payload words.
        requested_words: usize,
        /// Free payload before the call.
        remaining_words: usize,
        /// Original tail branch marked this block allocated despite returning null.
        tail_block_marked: bool,
    },
    /// `fn_000482E0` released a payload and coalesced applicable neighbours.
    Freed {
        /// Released stable handle.
        id: FrameId,
        /// Header originally associated with the handle.
        header_word: u32,
        /// Whether the next free block was folded into this one.
        coalesced_next: bool,
        /// Whether this block was folded into the previous free block.
        coalesced_previous: bool,
    },
}

/// Validation, allocation or handle failure of the source block owner.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum FrameError {
    /// Reset size is outside the bounded original halfword-size representation.
    InvalidCapacity {
        /// Original `fn_00048524` word argument.
        capacity_words: u32,
    },
    /// Explicit linked blocks overlap, escape capacity or overflow host offsets.
    InvalidBlocks(&'static str),
    /// Checked native size arithmetic failed before an operation could be represented.
    SizeOverflow,
    /// Host metadata reservation failed before allocator effects.
    CapacityReservation,
    /// First-fit allocation returned null; any original tail mark is retained in the owner.
    Exhausted {
        /// Requested payload words.
        needed: usize,
        /// Free payload before the call.
        remaining: usize,
    },
    /// Guest base is not four-byte aligned or its declared capacity escapes the address space.
    InvalidGuestBase {
        /// Explicit compatibility base supplied by the caller.
        base_address: u32,
    },
    /// A typed frame pointer needs guest bits, but no compatibility base was supplied.
    MissingGuestBase {
        /// Stable allocation handle being converted.
        frame: FrameId,
        /// Word offset within that allocation.
        word: u32,
    },
    /// A typed frame pointer escapes its historical allocation.
    FrameAddressOutsideAllocation {
        /// Stable allocation handle being converted.
        frame: FrameId,
        /// Invalid word offset within that allocation.
        word: u32,
    },
    /// Only byte and complete-word accesses are supported by this boundary.
    InvalidAccessWidth {
        /// Requested guest address.
        address: u32,
        /// Unsupported width in bytes.
        width: u32,
    },
    /// Guest resolution was requested without an explicit compatibility base.
    MissingGuestBaseForAccess {
        /// Requested guest address.
        address: u32,
        /// Requested width in bytes.
        width: u32,
    },
    /// No live or released allocation contains the first requested byte.
    UnknownGuestAddress {
        /// Requested guest address.
        address: u32,
        /// Requested width in bytes.
        width: u32,
    },
    /// The only allocation containing this address has been released.
    ReleasedGuestAddress {
        /// Requested guest address.
        address: u32,
        /// Requested width in bytes.
        width: u32,
        /// Released allocation identity.
        frame: FrameId,
    },
    /// A complete-word access is not four-byte aligned.
    UnalignedGuestAddress {
        /// Requested guest address.
        address: u32,
        /// Requested width in bytes.
        width: u32,
    },
    /// The first byte has an owner, but the complete access escapes its payload.
    GuestAddressOutsideAllocation {
        /// Requested guest address.
        address: u32,
        /// Requested width in bytes.
        width: u32,
        /// Allocation containing the first byte.
        frame: FrameId,
        /// Byte displacement of the first byte.
        offset: u32,
    },
    /// A read needs residual bytes for which no writer or observation exists.
    UninitializedPayload {
        /// Allocation containing the unknown bytes.
        frame: FrameId,
        /// Byte displacement of the unknown access.
        offset: u32,
        /// Access width in bytes.
        width: u32,
    },
    /// A typed DPSX handle cannot be silently decomposed into raw bytes.
    NonScalarPayload {
        /// Allocation containing the typed handle.
        frame: FrameId,
        /// Byte displacement of the access.
        offset: u32,
        /// Access width in bytes.
        width: u32,
    },
    /// Unknown residual state is not a value that a native store can write.
    UnknownPayloadWrite {
        /// Allocation that would have been changed.
        frame: FrameId,
        /// Byte displacement of the rejected word write.
        offset: u32,
    },
    /// Forward copy failed after zero or more completed byte-writes.
    Copy {
        /// Number of destination bytes already written and observed.
        copied_bytes: usize,
        /// Exact read, write or address-arithmetic failure.
        source: Box<FrameError>,
    },
    /// The owner was already moved out of its initial-state attachment.
    OwnerDetached,
    /// Frame handle was never issued by this owner.
    UnknownFrame(FrameId),
    /// Frame handle was already released; the original fatal path is a typed host error.
    DoubleFree(FrameId),
    /// Owner metadata changed inconsistently.
    Internal(&'static str),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCapacity { capacity_words } => {
                write!(f, "unsupported frame capacity {capacity_words}")
            }
            Self::InvalidBlocks(what) => write!(f, "invalid frame blocks: {what}"),
            Self::SizeOverflow => write!(f, "frame-block size overflow"),
            Self::CapacityReservation => write!(f, "cannot reserve frame-block metadata"),
            Self::Exhausted { needed, remaining } => write!(
                f,
                "frame allocation needs {needed} words, {remaining} free payload words remain"
            ),
            Self::InvalidGuestBase { base_address } => {
                write!(f, "invalid guest frame base {base_address:#010x}")
            }
            Self::MissingGuestBase { frame, word } => write!(
                f,
                "guest frame base is missing for frame {} word {word}",
                frame.0
            ),
            Self::FrameAddressOutsideAllocation { frame, word } => {
                write!(f, "frame {} word {word} escapes its allocation", frame.0)
            }
            Self::InvalidAccessWidth { address, width } => {
                write!(
                    f,
                    "unsupported {width}-byte frame access at {address:#010x}"
                )
            }
            Self::MissingGuestBaseForAccess { address, width } => write!(
                f,
                "guest frame base is missing for {width}-byte access at {address:#010x}"
            ),
            Self::UnknownGuestAddress { address, width } => {
                write!(f, "unknown {width}-byte frame address {address:#010x}")
            }
            Self::ReleasedGuestAddress {
                address,
                width,
                frame,
            } => write!(
                f,
                "{width}-byte frame address {address:#010x} names released frame {}",
                frame.0
            ),
            Self::UnalignedGuestAddress { address, width } => {
                write!(f, "unaligned {width}-byte frame access at {address:#010x}")
            }
            Self::GuestAddressOutsideAllocation {
                address,
                width,
                frame,
                offset,
            } => write!(
                f,
                "{width}-byte frame access at {address:#010x} escapes frame {} at byte {offset:#x}",
                frame.0
            ),
            Self::UninitializedPayload {
                frame,
                offset,
                width,
            } => write!(
                f,
                "frame {} has unknown payload for {width}-byte read at {offset:#x}",
                frame.0
            ),
            Self::NonScalarPayload {
                frame,
                offset,
                width,
            } => write!(
                f,
                "frame {} typed pointer cannot supply {width}-byte scalar access at {offset:#x}",
                frame.0
            ),
            Self::UnknownPayloadWrite { frame, offset } => write!(
                f,
                "unknown payload is not a word store for frame {} at {offset:#x}",
                frame.0
            ),
            Self::Copy {
                copied_bytes,
                source,
            } => write!(
                f,
                "forward frame copy stopped after {copied_bytes} bytes: {source}"
            ),
            Self::OwnerDetached => write!(f, "frame owner was already detached"),
            Self::UnknownFrame(frame) => write!(f, "unknown frame handle {}", frame.0),
            Self::DoubleFree(frame) => write!(f, "frame handle {} was already freed", frame.0),
            Self::Internal(what) => write!(f, "frame-block internal error: {what}"),
        }
    }
}

impl std::error::Error for FrameError {}

#[derive(Clone, Copy, Debug)]
pub(crate) enum FramePlanAction {
    Split { coalesce: bool },
    NoSplit,
    Fail { mark_allocated: bool },
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FramePlan {
    block: Option<usize>,
    requested_words: usize,
    payload_word: u32,
    block_payload_words: u16,
    action: FramePlanAction,
}

struct FrameFreeMetadata {
    current: FrameBlock,
    previous: Option<FrameBlock>,
    coalesced_next: bool,
    coalesced_previous: bool,
    next_next: Option<u32>,
    current_size: u16,
    previous_size: u16,
}

impl FramePlan {
    pub(crate) fn scratch(self) -> (u32, usize) {
        match self.action {
            FramePlanAction::Fail { .. } => (0, 0),
            FramePlanAction::Split { .. } | FramePlanAction::NoSplit => {
                (self.payload_word, usize::from(self.block_payload_words))
            }
        }
    }

    pub(crate) const fn is_split(self) -> bool {
        matches!(self.action, FramePlanAction::Split { .. })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct PendingInitialStage {
    record: u32,
    object: Option<PoolObject>,
    pools: InitialPoolsSnapshot,
    before: Option<InitialFrameSnapshot>,
    requested_words: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct PendingZeroedStage {
    record: u32,
    object: Option<PoolObject>,
    pools: InitialPoolsSnapshot,
    requested_words: usize,
    returned: Option<InitialStageSnapshot>,
}

/// Original `fn_00048524`, `fn_000483DC` and `fn_000482E0` block history.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct FrameBlocks {
    owner: crate::startup_lifecycle::OwnerIdentity,
    initial_owner: Option<crate::startup_lifecycle::OwnerKey>,
    capacity_words: u32,
    guest_base_address: Option<u32>,
    blocks: Vec<FrameBlock>,
    next_id: u32,
    allocations: BTreeMap<FrameId, FrameAllocation>,
    live_by_word: BTreeMap<u32, FrameId>,
    physical: PhysicalPayload,
    freed_payloads: BTreeMap<FrameId, FramePayload>,
    freed: BTreeSet<FrameId>,
    events: Vec<FrameEvent>,
    initial_stages: Vec<InitialStageEvent>,
    retain_initial_stages: bool,
    pending_initial_stage: Option<PendingInitialStage>,
    pending_zeroed_stage: Option<PendingZeroedStage>,
}

// Equality here is a payload/history comparison for snapshots. Authorization always uses the
// separate unforgeable host keys; cloning equal bytes must not clone their execution authority.
impl PartialEq for FrameBlocks {
    fn eq(&self, other: &Self) -> bool {
        self.capacity_words == other.capacity_words
            && self.guest_base_address == other.guest_base_address
            && self.blocks == other.blocks
            && self.next_id == other.next_id
            && self.allocations == other.allocations
            && self.physical == other.physical
            && self.freed_payloads == other.freed_payloads
            && self.freed == other.freed
            && self.events == other.events
            && self.initial_stages == other.initial_stages
            && self.pending_initial_stage == other.pending_initial_stage
            && self.pending_zeroed_stage == other.pending_zeroed_stage
    }
}

impl Eq for FrameBlocks {}

struct AllocationMetadata {
    old_header: u32,
    new_header: u32,
    requested: u16,
    coalesced_size: u16,
    next: Option<FrameBlock>,
    next_next: Option<u32>,
}

impl FrameBlocks {
    /// Drops optional allocator events and freed-payload snapshots, preserving all live storage,
    /// allocation identities, released-ID rejection, block links and owner capabilities.
    /// Future allocator stage snapshots are disabled too; traced owners never call this method.
    pub fn discard_diagnostics(&mut self) {
        self.retain_initial_stages = false;
        self.events.clear();
        self.initial_stages.clear();
        self.freed_payloads.clear();
    }

    /// Import only the actual producer's completed frame span. The source header is validated,
    /// and every other lane keeps its physical validity. No allocator/reset event is generated.
    pub(super) fn adopt_reset_payload(
        capacity_words: u32,
        base: u32,
        bytes: &[Option<u8>],
    ) -> Result<Self, FrameError> {
        let mut frames = Self::reset_with_guest_base(capacity_words, base)?;
        if bytes.len() != capacity_words as usize * 4 {
            return Err(FrameError::InvalidBlocks("physical frame length"));
        }
        for (index, value) in [0u32, 0, capacity_words - 3].into_iter().enumerate() {
            for (part, byte) in value.to_le_bytes().into_iter().enumerate() {
                if bytes.get(index * 4 + part) != Some(&Some(byte)) {
                    return Err(FrameError::InvalidBlocks("physical frame reset header"));
                }
            }
        }
        frames.physical = PhysicalPayload::default();
        for (offset, byte) in bytes.iter().enumerate() {
            if let Some(byte) = byte {
                frames.physical.write_byte(offset as u32, *byte);
            }
        }
        Ok(frames)
    }
    pub(crate) fn owner_key(&self) -> crate::startup_lifecycle::OwnerKey {
        self.owner.key()
    }

    pub(crate) fn initial_owner_key(&self) -> Option<crate::startup_lifecycle::OwnerKey> {
        self.initial_owner.clone()
    }

    pub(crate) fn bind_initial_owner(&mut self, key: crate::startup_lifecycle::OwnerKey) {
        self.initial_owner = Some(key);
    }

    /// Resets to one free block. `capacity_words` is the explicit value read by the real caller at
    /// `0x0003BFB0`; it is not inferred from a guest base or a saved frame address.
    pub fn reset(capacity_words: u32) -> Result<Self, FrameError> {
        if capacity_words < 3 || capacity_words > u32::from(u16::MAX) + 3 {
            return Err(FrameError::InvalidCapacity { capacity_words });
        }
        let payload_words = u16::try_from(capacity_words - 3)
            .map_err(|_| FrameError::InvalidCapacity { capacity_words })?;
        Self::from_blocks(capacity_words, vec![FrameBlock::free(0, payload_words)])
    }

    /// Resets blocks and supplies the separate guest base returned by the original allocation.
    /// Neither value is inferred from a constructor trace; both remain explicit component inputs.
    pub fn reset_with_guest_base(
        capacity_words: u32,
        guest_base_address: u32,
    ) -> Result<Self, FrameError> {
        Self::reset(capacity_words)?.with_guest_base(guest_base_address)
    }

    /// Validates explicit reaching block history without importing payload bytes or guest links.
    pub fn from_blocks(capacity_words: u32, blocks: Vec<FrameBlock>) -> Result<Self, FrameError> {
        let mut previous_end = 0u32;
        for (index, block) in blocks.iter().enumerate() {
            let payload = block
                .header_word
                .checked_add(3)
                .ok_or(FrameError::InvalidBlocks("header overflow"))?;
            let end = payload
                .checked_add(u32::from(block.payload_words))
                .ok_or(FrameError::InvalidBlocks("block range overflow"))?;
            if end > capacity_words {
                return Err(FrameError::InvalidBlocks("block escapes reset capacity"));
            }
            if index != 0 && block.header_word < previous_end {
                return Err(FrameError::InvalidBlocks("overlap or inverted link order"));
            }
            previous_end = end;
        }
        let mut result = Self {
            owner: Default::default(),
            initial_owner: None,
            capacity_words,
            guest_base_address: None,
            blocks,
            next_id: 0,
            allocations: BTreeMap::new(),
            live_by_word: BTreeMap::new(),
            physical: PhysicalPayload::default(),
            freed_payloads: BTreeMap::new(),
            freed: BTreeSet::new(),
            events: Vec::new(),
            initial_stages: Vec::new(),
            retain_initial_stages: true,
            pending_initial_stage: None,
            pending_zeroed_stage: None,
        };
        let link = |header: Option<u32>| {
            header.map_or(FramePayloadValue::Word(0), |header| {
                FramePayloadValue::Handle(crate::value::Ptr::Heap(header.wrapping_mul(4)))
            })
        };
        for index in 0..result.blocks.len() {
            let block = result
                .blocks
                .get(index)
                .copied()
                .ok_or(FrameError::Internal("physical metadata block missing"))?;
            let next = result.blocks.get(index + 1).map(|next| next.header_word);
            let previous = index
                .checked_sub(1)
                .and_then(|previous| result.blocks.get(previous))
                .map(|previous| previous.header_word);
            let metadata = u32::from(block.payload_words) | (u32::from(block.allocated) << 16);
            result.physical.write(
                block.header_word,
                &[
                    link(next),
                    link(previous),
                    FramePayloadValue::Word(metadata),
                ],
            )?;
        }
        Ok(result)
    }

    /// Supplies only the narrow guest compatibility representation of this host-owned storage.
    pub fn with_guest_base(mut self, guest_base_address: u32) -> Result<Self, FrameError> {
        let bytes = self
            .capacity_words
            .checked_mul(4)
            .ok_or(FrameError::InvalidGuestBase {
                base_address: guest_base_address,
            })?;
        if guest_base_address & 3 != 0 || guest_base_address.checked_add(bytes).is_none() {
            return Err(FrameError::InvalidGuestBase {
                base_address: guest_base_address,
            });
        }
        self.guest_base_address = Some(guest_base_address);
        Ok(self)
    }

    /// Original full reset argument, not the sum of currently free payload.
    pub const fn capacity_words(&self) -> u32 {
        self.capacity_words
    }

    /// Explicit guest allocation base, if compatibility conversion was requested.
    pub const fn guest_base_address(&self) -> Option<u32> {
        self.guest_base_address
    }

    /// Converts a stable typed frame pointer to its original scalar bits without exposing a host
    /// pointer. The event link may be exactly one-past the payload. Historical allocations remain
    /// resolvable after free because object fields retain bits.
    pub fn guest_address(&self, address: SecondaryFrameAddress) -> Result<u32, FrameError> {
        let allocation = self
            .allocations
            .get(&address.frame)
            .copied()
            .ok_or(FrameError::UnknownFrame(address.frame))?;
        if address.word > u32::from(allocation.block_payload_words) {
            return Err(FrameError::FrameAddressOutsideAllocation {
                frame: address.frame,
                word: address.word,
            });
        }
        let base = self
            .guest_base_address
            .ok_or(FrameError::MissingGuestBase {
                frame: address.frame,
                word: address.word,
            })?;
        let word = allocation
            .payload_word
            .checked_add(address.word)
            .ok_or(FrameError::SizeOverflow)?;
        let displacement = word.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        base.checked_add(displacement)
            .ok_or(FrameError::SizeOverflow)
    }

    /// Resolves one byte or complete-word guest access to a live allocation.
    pub fn resolve_guest_address(
        &self,
        address: u32,
        width: u32,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        // Index only live payload starts. Invalid addresses and overflowing guest bases retain
        // the original reverse-history search, including released-allocation diagnostics.
        if matches!(width, 1 | 4)
            && let Some(base) = self.guest_base_address
            && base.checked_add(self.capacity_words * 4).is_some()
            && let Some(displacement) = address.checked_sub(base)
            && let Some((_, id)) = self.live_by_word.range(..=displacement / 4).next_back()
            && let Some(allocation) = self.allocations.get(id)
            && let Some(offset) = displacement.checked_sub(allocation.payload_word * 4)
            && offset < u32::from(allocation.block_payload_words) * 4
        {
            if offset + width > u32::from(allocation.block_payload_words) * 4 {
                return Err(FrameError::GuestAddressOutsideAllocation {
                    address,
                    width,
                    frame: *id,
                    offset,
                });
            }
            if width == 4 && address & 3 != 0 {
                return Err(FrameError::UnalignedGuestAddress { address, width });
            }
            return Ok(ResolvedFrameAddress {
                frame: *id,
                address,
                offset,
            });
        }
        self.resolve_guest_address_scalar(address, width)
    }

    fn resolve_guest_address_scalar(
        &self,
        address: u32,
        width: u32,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        if width != 1 && width != 4 {
            return Err(FrameError::InvalidAccessWidth { address, width });
        }
        let base = self
            .guest_base_address
            .ok_or(FrameError::MissingGuestBaseForAccess { address, width })?;
        let mut released = None;
        for (frame, allocation) in self.allocations.iter().rev() {
            let displacement = allocation
                .payload_word
                .checked_mul(4)
                .ok_or(FrameError::SizeOverflow)?;
            let start = base
                .checked_add(displacement)
                .ok_or(FrameError::SizeOverflow)?;
            let bytes = u32::from(allocation.block_payload_words)
                .checked_mul(4)
                .ok_or(FrameError::SizeOverflow)?;
            let Some(offset) = address.checked_sub(start) else {
                continue;
            };
            if offset >= bytes {
                continue;
            }
            if self.freed.contains(frame) {
                released = Some(*frame);
                continue;
            }
            let end = offset.checked_add(width).ok_or(FrameError::SizeOverflow)?;
            if end > bytes {
                return Err(FrameError::GuestAddressOutsideAllocation {
                    address,
                    width,
                    frame: *frame,
                    offset,
                });
            }
            if width == 4 && address & 3 != 0 {
                return Err(FrameError::UnalignedGuestAddress { address, width });
            }
            return Ok(ResolvedFrameAddress {
                frame: *frame,
                address,
                offset,
            });
        }
        if let Some(frame) = released {
            return Err(FrameError::ReleasedGuestAddress {
                address,
                width,
                frame,
            });
        }
        Err(FrameError::UnknownGuestAddress { address, width })
    }

    fn physical_word(&self, resolved: &ResolvedFrameAddress) -> Result<u32, FrameError> {
        let allocation = self
            .allocations
            .get(&resolved.frame)
            .ok_or(FrameError::UnknownFrame(resolved.frame))?;
        allocation
            .payload_word
            .checked_add(resolved.offset / 4)
            .ok_or(FrameError::SizeOverflow)
    }

    fn physical_byte(&self, resolved: &ResolvedFrameAddress) -> Result<u32, FrameError> {
        let allocation = self
            .allocations
            .get(&resolved.frame)
            .ok_or(FrameError::UnknownFrame(resolved.frame))?;
        allocation
            .payload_word
            .checked_mul(4)
            .and_then(|base| base.checked_add(resolved.offset))
            .ok_or(FrameError::SizeOverflow)
    }

    /// Reads a complete aligned word without turning residual bytes into zeroes.
    pub fn read_word(&self, address: u32) -> Result<FramePayloadValue, FrameError> {
        let resolved = self.resolve_guest_address(address, 4)?;
        let index = self.physical_word(&resolved)?;
        self.physical
            .scalar_word(resolved.frame, index, resolved.offset)
    }

    /// Queries complete word validity without accepting missing owners or partial pointer words.
    pub fn known_word(&self, address: u32) -> Result<Option<FramePayloadValue>, FrameError> {
        let resolved = self.resolve_guest_address(address, 4)?;
        let index = self.physical_word(&resolved)?;
        let start = index.checked_mul(4).ok_or(FrameError::SizeOverflow)?;
        let end = start.checked_add(4).ok_or(FrameError::SizeOverflow)?;
        if self.physical.base_word(index) == FramePayloadValue::Unknown
            && !(start..end).all(|byte| self.physical.byte_writes.contains_key(&byte))
        {
            return Ok(None);
        }
        self.physical
            .scalar_word(resolved.frame, index, resolved.offset)
            .map(Some)
    }

    /// Reads a diagnostic span within one live allocation, resolving its owner once.
    /// Other spans use the caller's ordinary per-word path, including its first-error behavior.
    pub(crate) fn read_word_span(
        &self,
        address: u32,
        words: u32,
    ) -> Option<Result<Vec<FramePayloadValue>, FrameError>> {
        let last = address.checked_add(words.checked_sub(1)?.checked_mul(4)?)?;
        let first = self.resolve_guest_address(address, 4).ok()?;
        let end = self.resolve_guest_address(last, 4).ok()?;
        if first.frame != end.frame {
            return None;
        }
        let index = self.physical_word(&first).ok()?;
        Some(
            self.physical
                .word_span(first.frame, index, first.offset, words),
        )
    }

    /// Reads one known byte; typed DPSX handles are not silently decomposed.
    pub fn read_byte(&self, address: u32) -> Result<u8, FrameError> {
        let resolved = self.resolve_guest_address(address, 1)?;
        let byte = self.physical_byte(&resolved)?;
        if let Some(value) = self.physical.byte_writes.get(&byte) {
            return Ok(*value);
        }
        let word = byte / 4;
        let lane = usize::try_from(byte % 4).map_err(|_| FrameError::SizeOverflow)?;
        match self.physical.base_word(word) {
            FramePayloadValue::Word(value) => value
                .to_le_bytes()
                .get(lane)
                .copied()
                .ok_or(FrameError::Internal("word byte lane missing")),
            FramePayloadValue::Dpsx(_) | FramePayloadValue::Handle(_) => {
                Err(FrameError::NonScalarPayload {
                    frame: resolved.frame,
                    offset: resolved.offset,
                    width: 1,
                })
            }
            FramePayloadValue::Unknown => Err(FrameError::UninitializedPayload {
                frame: resolved.frame,
                offset: resolved.offset,
                width: 1,
            }),
        }
    }

    /// Writes one complete raw little-endian word to the shared payload owner.
    pub fn write_word(
        &mut self,
        address: u32,
        value: u32,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        self.write_word_value(address, FramePayloadValue::Word(value))
    }

    /// Writes one complete typed word; unknown residual state is not a native store value.
    pub fn write_word_value(
        &mut self,
        address: u32,
        value: FramePayloadValue,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        let resolved = self.resolve_guest_address(address, 4)?;
        if value == FramePayloadValue::Unknown {
            return Err(FrameError::UnknownPayloadWrite {
                frame: resolved.frame,
                offset: resolved.offset,
            });
        }
        let index = self.physical_word(&resolved)?;
        self.physical.write(index, &[value])?;
        Ok(resolved)
    }

    /// Writes exactly one byte, retaining strict errors for pointers without guest-bit ownership.
    pub fn write_byte(
        &mut self,
        address: u32,
        value: u8,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        self.write_byte_resolved(address, value, |_| None)
    }

    /// Writes one byte after resolving a prior typed word to its exact guest bits.
    /// Resolution failure leaves the word and its byte validity unchanged. Existing partial
    /// writes are overlaid on the resolved base before the new byte replaces its own lane.
    pub fn write_byte_resolved(
        &mut self,
        address: u32,
        value: u8,
        resolve: impl FnOnce(FramePayloadValue) -> Option<u32>,
    ) -> Result<ResolvedFrameAddress, FrameError> {
        let resolved = self.resolve_guest_address(address, 1)?;
        let byte = self.physical_byte(&resolved)?;
        let index = byte / 4;
        let prior = self.physical.base_word(index);
        if matches!(
            prior,
            FramePayloadValue::Dpsx(_) | FramePayloadValue::Handle(_)
        ) {
            let bits = resolve(prior).ok_or(FrameError::NonScalarPayload {
                frame: resolved.frame,
                offset: resolved.offset,
                width: 1,
            })?;
            // Materialize only this overwritten word. Do not infer any neighbouring bytes.
            let mut bytes = bits.to_le_bytes();
            for (lane, item) in bytes.iter_mut().enumerate() {
                if let Some(value) = self.physical.byte_writes.get(&(index * 4 + lane as u32)) {
                    *item = *value;
                }
            }
            self.physical
                .write(index, &[FramePayloadValue::Word(u32::from_le_bytes(bytes))])?;
        }
        self.physical.write_byte(byte, value);
        Ok(resolved)
    }

    /// Copies bytes forward with the original callee's overlap and partial-failure behavior.
    pub fn copy_bytes(
        &mut self,
        source: u32,
        destination: u32,
        bytes: usize,
    ) -> Result<usize, FrameError> {
        self.copy_bytes_observed(source, destination, bytes, |_| {})
    }

    /// Copies bytes forward and reports each successful write before reading the next source byte.
    pub fn copy_bytes_observed(
        &mut self,
        source: u32,
        destination: u32,
        bytes: usize,
        mut written: impl FnMut(FrameByteWrite),
    ) -> Result<usize, FrameError> {
        if bytes == 0 {
            return Ok(0);
        }
        for index in 0..bytes {
            let failure = |source| FrameError::Copy {
                copied_bytes: index,
                source: Box::new(source),
            };
            let displacement = u32::try_from(index)
                .map_err(|_| FrameError::SizeOverflow)
                .map_err(failure)?;
            let source_address = source
                .checked_add(displacement)
                .ok_or(FrameError::SizeOverflow)
                .map_err(failure)?;
            let value = self.read_byte(source_address).map_err(failure)?;
            let destination_address = destination
                .checked_add(displacement)
                .ok_or(FrameError::SizeOverflow)
                .map_err(failure)?;
            let resolved = self
                .write_byte(destination_address, value)
                .map_err(failure)?;
            written(FrameByteWrite {
                frame: resolved.frame,
                address: destination_address,
                offset: resolved.offset,
                value,
            });
        }
        Ok(bytes)
    }

    /// Sum of payload sizes in currently free blocks.
    pub fn remaining_words(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| !block.allocated)
            .map(|block| usize::from(block.payload_words))
            .sum()
    }

    /// First free header in original link order.
    pub fn next_free_header_word(&self) -> Option<u32> {
        self.blocks
            .iter()
            .find(|block| !block.allocated)
            .map(|block| block.header_word)
    }

    /// First free payload offset in original link order.
    pub fn next_free_payload_word(&self) -> Option<u32> {
        self.next_free_header_word()
            .and_then(|header| header.checked_add(3))
    }

    /// Current linked metadata, including null next/previous links.
    pub fn metadata(&self) -> impl Iterator<Item = FrameBlockMetadata> + '_ {
        self.blocks
            .iter()
            .enumerate()
            .map(|(index, block)| FrameBlockMetadata {
                header_word: block.header_word,
                next: self.blocks.get(index + 1).map(|next| next.header_word),
                previous: index
                    .checked_sub(1)
                    .and_then(|previous| self.blocks.get(previous))
                    .map(|previous| previous.header_word),
                payload_words: block.payload_words,
                allocated: block.allocated,
            })
    }

    /// Reads one exact current header word for the source456B0 array-boundary alias.
    /// Links and sizes are the allocator's live metadata; payload and retired headers
    /// are deliberately absent. Allocation/free write only1/0 to the state halfword.
    pub(crate) fn metadata_word(&self, address: u32) -> Result<Option<u32>, FrameError> {
        let Some(base) = self.guest_base_address else {
            return Ok(None);
        };
        for block in self.metadata() {
            let header = block
                .header_word
                .checked_mul(4)
                .and_then(|offset| base.checked_add(offset))
                .ok_or(FrameError::SizeOverflow)?;
            let Some(offset) = address
                .checked_sub(header)
                .filter(|offset| matches!(offset, 0 | 4 | 8))
            else {
                continue;
            };
            let link = |word: Option<u32>| -> Result<u32, FrameError> {
                word.map_or(Ok(0), |word| {
                    word.checked_mul(4)
                        .and_then(|offset| base.checked_add(offset))
                        .ok_or(FrameError::SizeOverflow)
                })
            };
            return match offset {
                0 => link(block.next).map(Some),
                4 => link(block.previous).map(Some),
                _ => Ok(Some(
                    u32::from(block.payload_words) | (u32::from(block.allocated) << 16),
                )),
            };
        }
        Ok(None)
    }

    /// Actual operations issued through this owner, not an inferred oracle free-event count.
    pub fn events(&self) -> &[FrameEvent] {
        &self.events
    }

    /// Allocation record by stable handle, including non-tail no-split block size.
    pub fn allocation(&self, id: FrameId) -> Option<FrameAllocation> {
        self.allocations.get(&id).copied()
    }

    fn live_allocation(&self, id: FrameId) -> Result<FrameAllocation, FrameError> {
        let allocation = self.allocation(id).ok_or(FrameError::UnknownFrame(id))?;
        if self.freed.contains(&id) {
            let address = self
                .guest_base_address
                .map_or(allocation.payload_word.wrapping_mul(4), |base| {
                    base.wrapping_add(allocation.payload_word.wrapping_mul(4))
                });
            return Err(FrameError::ReleasedGuestAddress {
                address,
                width: 4,
                frame: id,
            });
        }
        Ok(allocation)
    }

    fn physical_snapshot(&self, allocation: FrameAllocation) -> FramePayload {
        let words = (0..allocation.block_payload_words)
            .map(|index| {
                self.physical.snapshot_word(
                    allocation.id,
                    allocation.payload_word + u32::from(index),
                    u32::from(index) * 4,
                )
            })
            .collect::<Vec<_>>();
        let base = allocation.payload_word.wrapping_mul(4);
        let end = base.wrapping_add(u32::from(allocation.block_payload_words).wrapping_mul(4));
        let byte_writes = self
            .physical
            .byte_writes
            .range(base..end)
            .map(|(byte, value)| ((*byte - base) as usize, *value))
            .collect();
        FramePayload { words, byte_writes }
    }

    /// Current sparse payload of one allocation, including unknown residual words.
    pub fn payload(&self, id: FrameId) -> Option<FramePayloadSnapshot> {
        if let Some(payload) = self.freed_payloads.get(&id) {
            return Some(payload.snapshot(id));
        }
        if self.freed.contains(&id) {
            return None;
        }
        self.allocations
            .get(&id)
            .copied()
            .map(|allocation| self.physical_snapshot(allocation).snapshot(id))
    }

    /// Sparse payload snapshots of all allocations in stable typed-ID order.
    pub fn payload_snapshots(&self) -> Vec<FramePayloadSnapshot> {
        self.allocations
            .keys()
            .filter_map(|id| self.payload(*id))
            .collect()
    }

    fn initial_frame_snapshot(
        &self,
        allocation: Option<FrameAllocation>,
        zeroed_words: Option<usize>,
    ) -> InitialFrameSnapshot {
        InitialFrameSnapshot {
            blocks: self.metadata().collect(),
            remaining_words: self.remaining_words(),
            next_free_header_word: self.next_free_header_word(),
            next_free_payload_word: self.next_free_payload_word(),
            allocation,
            zeroed_words,
            payloads: self.payload_snapshots(),
        }
    }

    fn push_initial_stage(
        &mut self,
        stage: InitialStage,
        record: u32,
        object: Option<PoolObject>,
        requested_words: usize,
        before: Option<InitialStageSnapshot>,
        after: Option<InitialStageSnapshot>,
    ) {
        let pc = match stage {
            InitialStage::FrameRequest => FRAME_REQUEST_PC,
            InitialStage::FrameFirstFit => FRAME_FIRST_FIT_PC,
            InitialStage::FrameAllocationReturn => FRAME_ALLOCATION_RETURN_PC,
            InitialStage::FrameWrapperResume => FRAME_WRAPPER_RESUME_PC,
            InitialStage::FrameZeroed => FRAME_ZEROED_PC,
            _ => return,
        };
        self.initial_stages.push(InitialStageEvent {
            sequence: 0,
            stage,
            timing: super::InitialStageTiming::Actual,
            object,
            record: Some(record),
            pc,
            payload: InitialStagePayload {
                requested_words: Some(requested_words),
                ..InitialStagePayload::default()
            },
            state: before
                .zip(after)
                .map(|(before, after)| InitialStageTransition { before, after }),
        });
    }

    pub(crate) fn begin_initial(
        &mut self,
        record: u32,
        object: Option<PoolObject>,
        pools: InitialPoolsSnapshot,
        requested_words: usize,
    ) {
        let frames = self
            .retain_initial_stages
            .then(|| self.initial_frame_snapshot(None, None));
        let before = frames.as_ref().map(|frames| InitialStageSnapshot {
            pools: pools.clone(),
            frames: frames.clone(),
        });
        self.pending_initial_stage = Some(PendingInitialStage {
            record,
            object,
            pools,
            before: frames,
            requested_words,
        });
        for stage in [InitialStage::FrameRequest, InitialStage::FrameFirstFit] {
            self.push_initial_stage(
                stage,
                record,
                object,
                requested_words,
                before.clone(),
                before.clone(),
            );
        }
    }

    fn finish_initial_success(
        &mut self,
        allocation: FrameAllocation,
        defer_zero: bool,
    ) -> Result<(), FrameError> {
        let Some(pending) = self.pending_initial_stage.take() else {
            return Ok(());
        };
        let before = pending.before.map(|frames| InitialStageSnapshot {
            pools: pending.pools.clone(),
            frames,
        });
        let returned = self.retain_initial_stages.then(|| InitialStageSnapshot {
            pools: pending.pools.clone(),
            frames: self.initial_frame_snapshot(Some(allocation), None),
        });
        self.push_initial_stage(
            InitialStage::FrameAllocationReturn,
            pending.record,
            pending.object,
            pending.requested_words,
            before,
            returned.clone(),
        );
        self.push_initial_stage(
            InitialStage::FrameWrapperResume,
            pending.record,
            pending.object,
            pending.requested_words,
            returned.clone(),
            returned.clone(),
        );
        let pending = PendingZeroedStage {
            record: pending.record,
            object: pending.object,
            pools: pending.pools,
            requested_words: pending.requested_words,
            returned,
        };
        if defer_zero {
            self.pending_zeroed_stage = Some(pending);
            return Ok(());
        }
        self.zero_initial_allocation(allocation, pending)
    }

    fn zero_initial_allocation(
        &mut self,
        allocation: FrameAllocation,
        pending: PendingZeroedStage,
    ) -> Result<(), FrameError> {
        if pending.requested_words != allocation.requested_words {
            return Err(FrameError::Internal(
                "zero-fill request differs from allocation request",
            ));
        }
        let zeroes = vec![FramePayloadValue::Word(0); allocation.requested_words];
        self.physical.write(allocation.payload_word, &zeroes)?;
        let zeroed_payload = self
            .payload(allocation.id)
            .ok_or(FrameError::Internal("zeroed allocation payload missing"))?;
        if !zeroed_payload.range_is_zero(0, allocation.requested_words) {
            return Err(FrameError::Internal(
                "zero-fill did not define the complete requested range",
            ));
        }
        let zeroed = self.retain_initial_stages.then(|| InitialStageSnapshot {
            pools: pending.pools,
            frames: self.initial_frame_snapshot(Some(allocation), Some(allocation.requested_words)),
        });
        self.push_initial_stage(
            InitialStage::FrameZeroed,
            pending.record,
            pending.object,
            pending.requested_words,
            pending.returned,
            zeroed,
        );
        Ok(())
    }

    pub(crate) fn zero_initial_frame(&mut self, frame: &NativeFrame) -> Result<(), FrameError> {
        let allocation = self.live_allocation(frame.id)?;
        if allocation.payload_word != frame.base_word
            || allocation.requested_words != frame.allocated_words
        {
            return Err(FrameError::Internal(
                "native frame and deferred zero allocation differ",
            ));
        }
        let pending = self
            .pending_zeroed_stage
            .take()
            .ok_or(FrameError::Internal("deferred zero stage missing"))?;
        self.zero_initial_allocation(allocation, pending)
    }

    pub(crate) fn take_initial_stages(&mut self) -> Vec<InitialStageEvent> {
        std::mem::take(&mut self.initial_stages)
    }

    pub(crate) fn plan(&self, requested_words: usize) -> Result<FramePlan, FrameError> {
        let request = u32::try_from(requested_words).map_err(|_| FrameError::SizeOverflow)?;
        let split_threshold = request.checked_add(3).ok_or(FrameError::SizeOverflow)?;
        for (index, block) in self.blocks.iter().enumerate() {
            if block.allocated || u32::from(block.payload_words) < request {
                continue;
            }
            let payload_word = block
                .header_word
                .checked_add(3)
                .ok_or(FrameError::SizeOverflow)?;
            let has_next = self.blocks.get(index + 1).is_some();
            let action = if u32::from(block.payload_words) < split_threshold {
                if has_next {
                    FramePlanAction::NoSplit
                } else {
                    FramePlanAction::Fail {
                        mark_allocated: true,
                    }
                }
            } else {
                FramePlanAction::Split {
                    coalesce: self
                        .blocks
                        .get(index + 1)
                        .is_some_and(|next| !next.allocated),
                }
            };
            return Ok(FramePlan {
                block: Some(index),
                requested_words,
                payload_word,
                block_payload_words: block.payload_words,
                action,
            });
        }
        Ok(FramePlan {
            block: None,
            requested_words,
            payload_word: 0,
            block_payload_words: 0,
            action: FramePlanAction::Fail {
                mark_allocated: false,
            },
        })
    }

    pub(crate) fn prepare(&mut self, plan: FramePlan) -> Result<(), FrameError> {
        if plan.is_split() {
            self.blocks
                .try_reserve(1)
                .map_err(|_| FrameError::CapacityReservation)?;
        }
        self.events
            .try_reserve(1)
            .map_err(|_| FrameError::CapacityReservation)
    }

    fn physical_half(&mut self, byte: u32, value: u16) {
        let [low, high] = value.to_le_bytes();
        self.physical.write_byte(byte, low);
        self.physical.write_byte(byte.wrapping_add(1), high);
    }

    fn write_allocation_metadata(
        &mut self,
        plan: FramePlan,
        context: AllocationMetadata,
    ) -> Result<(), FrameError> {
        let AllocationMetadata {
            old_header,
            new_header,
            requested,
            coalesced_size,
            next,
            next_next,
        } = context;
        self.physical_half(old_header.wrapping_mul(4).wrapping_add(0x0A), 1);
        let FramePlanAction::Split { coalesce } = plan.action else {
            return Ok(());
        };
        let remainder = plan
            .block_payload_words
            .checked_sub(requested)
            .and_then(|value| value.checked_sub(3))
            .ok_or(FrameError::Internal("split remainder underflow"))?;
        if let Some(next) = next {
            self.physical.write(
                new_header.wrapping_add(1),
                &[physical_link(Some(old_header))],
            )?;
            self.physical
                .write(new_header, &[physical_link(Some(next.header_word))])?;
            self.physical.write(
                next.header_word.wrapping_add(1),
                &[physical_link(Some(new_header))],
            )?;
            self.physical
                .write(old_header, &[physical_link(Some(new_header))])?;
            self.physical_half(new_header.wrapping_mul(4).wrapping_add(8), remainder);
            self.physical_half(old_header.wrapping_mul(4).wrapping_add(8), requested);
            self.physical_half(new_header.wrapping_mul(4).wrapping_add(0x0A), 0);
            if coalesce {
                self.physical_half(new_header.wrapping_mul(4).wrapping_add(8), coalesced_size);
                self.physical
                    .write(new_header, &[physical_link(next_next)])?;
                if let Some(next_next) = next_next {
                    self.physical.write(
                        next_next.wrapping_add(1),
                        &[physical_link(Some(new_header))],
                    )?;
                }
            }
        } else {
            self.physical.write(
                new_header.wrapping_add(1),
                &[physical_link(Some(old_header))],
            )?;
            self.physical.write(new_header, &[physical_link(None)])?;
            self.physical
                .write(old_header, &[physical_link(Some(new_header))])?;
            self.physical_half(new_header.wrapping_mul(4).wrapping_add(8), remainder);
            self.physical_half(old_header.wrapping_mul(4).wrapping_add(8), requested);
            self.physical_half(new_header.wrapping_mul(4).wrapping_add(0x0A), 0);
        }
        Ok(())
    }

    fn write_free_metadata(&mut self, update: FrameFreeMetadata) -> Result<(), FrameError> {
        let FrameFreeMetadata {
            current,
            previous,
            coalesced_next,
            coalesced_previous,
            next_next,
            current_size,
            previous_size,
        } = update;
        self.physical_half(current.header_word.wrapping_mul(4).wrapping_add(0x0A), 0);
        if coalesced_next {
            self.physical_half(
                current.header_word.wrapping_mul(4).wrapping_add(8),
                current_size,
            );
            if let Some(next_next) = next_next {
                self.physical.write(
                    next_next.wrapping_add(1),
                    &[physical_link(Some(current.header_word))],
                )?;
            }
            self.physical
                .write(current.header_word, &[physical_link(next_next)])?;
        }
        if coalesced_previous {
            let previous = previous
                .ok_or(FrameError::Internal("previous metadata block missing"))?
                .header_word;
            self.physical_half(previous.wrapping_mul(4).wrapping_add(8), previous_size);
            self.physical.write(previous, &[physical_link(next_next)])?;
            if let Some(next_next) = next_next {
                self.physical
                    .write(next_next.wrapping_add(1), &[physical_link(Some(previous))])?;
            }
        }
        Ok(())
    }

    pub(crate) fn commit_success(
        &mut self,
        plan: FramePlan,
    ) -> Result<FrameAllocation, FrameError> {
        self.commit_success_with_deferred_zero(plan, false)
    }

    pub(crate) fn commit_success_deferred_zero(
        &mut self,
        plan: FramePlan,
    ) -> Result<FrameAllocation, FrameError> {
        self.commit_success_with_deferred_zero(plan, true)
    }

    fn commit_success_with_deferred_zero(
        &mut self,
        plan: FramePlan,
        defer_zero: bool,
    ) -> Result<FrameAllocation, FrameError> {
        let index = plan
            .block
            .ok_or(FrameError::Internal("success has no block"))?;
        let id = FrameId(usize::try_from(self.next_id).map_err(|_| FrameError::SizeOverflow)?);
        let next_id = self
            .next_id
            .checked_add(1)
            .ok_or(FrameError::SizeOverflow)?;
        let split = plan.is_split();
        let coalesced = matches!(plan.action, FramePlanAction::Split { coalesce: true });
        let requested = u16::try_from(plan.requested_words).map_err(|_| {
            FrameError::Internal("successful request exceeds original block halfword")
        })?;
        let old_header = self
            .blocks
            .get(index)
            .map(|block| block.header_word)
            .ok_or(FrameError::Internal("planned block disappeared"))?;
        let new_header = old_header
            .checked_add(3)
            .and_then(|base| base.checked_add(u32::from(requested)))
            .ok_or(FrameError::SizeOverflow)?;
        let coalesced_size = if coalesced {
            let remainder = plan
                .block_payload_words
                .checked_sub(requested)
                .and_then(|value| value.checked_sub(3))
                .ok_or(FrameError::Internal("split remainder underflow"))?;
            let next = self
                .blocks
                .get(index + 1)
                .ok_or(FrameError::Internal("coalesce neighbour missing"))?;
            remainder
                .checked_add(next.payload_words)
                .and_then(|value| value.checked_add(3))
                .ok_or(FrameError::SizeOverflow)?
        } else {
            0
        };

        let next = self.blocks.get(index + 1).copied();
        let next_next = self
            .blocks
            .get(index + 2)
            .map(|following| following.header_word);
        let block = self
            .blocks
            .get_mut(index)
            .ok_or(FrameError::Internal("planned block disappeared"))?;
        block.allocated = true;
        let actual_payload = if split {
            block.payload_words = requested;
            let remainder = plan
                .block_payload_words
                .checked_sub(requested)
                .and_then(|value| value.checked_sub(3))
                .ok_or(FrameError::Internal("split remainder underflow"))?;
            self.blocks
                .insert(index + 1, FrameBlock::free(new_header, remainder));
            requested
        } else {
            plan.block_payload_words
        };
        if coalesced {
            let new_block = self
                .blocks
                .get_mut(index + 1)
                .ok_or(FrameError::Internal("new split block missing"))?;
            new_block.payload_words = coalesced_size;
            self.blocks.remove(index + 2);
        }
        let allocation = FrameAllocation {
            id,
            header_word: old_header,
            payload_word: plan.payload_word,
            requested_words: plan.requested_words,
            block_payload_words: actual_payload,
            split,
            coalesced,
        };
        self.write_allocation_metadata(
            plan,
            AllocationMetadata {
                old_header,
                new_header,
                requested,
                coalesced_size,
                next,
                next_next,
            },
        )?;
        self.allocations.insert(id, allocation);
        self.live_by_word.insert(allocation.payload_word, id);
        self.next_id = next_id;
        self.events.push(FrameEvent::Allocated(allocation));
        self.finish_initial_success(allocation, defer_zero)?;
        Ok(allocation)
    }

    pub(crate) fn commit_failure(&mut self, plan: FramePlan) -> Result<(), FrameError> {
        let FramePlanAction::Fail { mark_allocated } = plan.action else {
            return Err(FrameError::Internal("failure has a successful plan"));
        };
        let pending = self.pending_initial_stage.take();
        let before = pending.as_ref().and_then(|pending| {
            pending.before.as_ref().map(|frames| InitialStageSnapshot {
                pools: pending.pools.clone(),
                frames: frames.clone(),
            })
        });
        let remaining_words = self.remaining_words();
        if mark_allocated {
            let index = plan
                .block
                .ok_or(FrameError::Internal("tail failure has no block"))?;
            let header = self
                .blocks
                .get(index)
                .map(|block| block.header_word)
                .ok_or(FrameError::Internal("tail block disappeared"))?;
            let block = self
                .blocks
                .get_mut(index)
                .ok_or(FrameError::Internal("tail block disappeared"))?;
            block.allocated = true;
            self.physical_half(header.wrapping_mul(4).wrapping_add(0x0A), 1);
        }
        self.events.push(FrameEvent::AllocationFailed {
            requested_words: plan.requested_words,
            remaining_words,
            tail_block_marked: mark_allocated,
        });
        if let Some(pending) = pending {
            let after = self.retain_initial_stages.then(|| InitialStageSnapshot {
                pools: pending.pools,
                frames: self.initial_frame_snapshot(None, None),
            });
            self.push_initial_stage(
                InitialStage::FrameAllocationReturn,
                pending.record,
                pending.object,
                pending.requested_words,
                before,
                after.clone(),
            );
            self.push_initial_stage(
                InitialStage::FrameWrapperResume,
                pending.record,
                pending.object,
                pending.requested_words,
                after.clone(),
                after,
            );
        }
        Ok(())
    }

    pub(crate) fn allocate_uninitialized_observed(
        &mut self,
        requested_words: usize,
        mut observed: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<FrameAllocation, FrameError> {
        let base = self
            .guest_base_address
            .ok_or(FrameError::Internal("raw allocation guest base missing"))?;
        let remaining = self.remaining_words();
        let plan = self.plan(requested_words)?;
        if matches!(
            plan.action,
            FramePlanAction::Fail {
                mark_allocated: false
            }
        ) {
            self.prepare(plan)?;
            self.commit_failure(plan)?;
            return Err(FrameError::Exhausted {
                needed: requested_words,
                remaining,
            });
        }
        let index = plan.block.ok_or(FrameError::Internal(
            "raw allocation has no candidate block",
        ))?;
        let current = self
            .blocks
            .get(index)
            .copied()
            .ok_or(FrameError::Internal("raw allocation candidate missing"))?;
        let next = self.blocks.get(index + 1).copied();
        let next_next = self
            .blocks
            .get(index + 2)
            .map(|following| following.header_word);
        let address = |header: u32| {
            header
                .checked_mul(4)
                .and_then(|displacement| base.checked_add(displacement))
                .ok_or(FrameError::SizeOverflow)
        };
        let mut stores = Vec::new();
        stores
            .try_reserve(16)
            .map_err(|_| FrameError::CapacityReservation)?;
        let mut record = |pc, header: u32, offset: u32, width: u8, value: u32| {
            let address = address(header)?
                .checked_add(offset)
                .ok_or(FrameError::SizeOverflow)?;
            stores.push(crate::effect_nodes::Store {
                pc,
                address,
                width,
                value,
            });
            Ok(())
        };
        record(0x0004_8428, current.header_word, 0x0A, 2, 1)?;
        if matches!(plan.action, FramePlanAction::Fail { .. }) {
            self.prepare(plan)?;
            self.commit_failure(plan)?;
            for store in stores {
                observed(store);
            }
            return Err(FrameError::Exhausted {
                needed: requested_words,
                remaining,
            });
        }
        if let FramePlanAction::Split { coalesce } = plan.action {
            let requested =
                u32::try_from(plan.requested_words).map_err(|_| FrameError::SizeOverflow)?;
            let new_header = current
                .header_word
                .checked_add(3)
                .and_then(|header| header.checked_add(requested))
                .ok_or(FrameError::SizeOverflow)?;
            let remainder = plan
                .block_payload_words
                .checked_sub(
                    u16::try_from(plan.requested_words).map_err(|_| FrameError::SizeOverflow)?,
                )
                .and_then(|size| size.checked_sub(3))
                .ok_or(FrameError::SizeOverflow)?;
            let current_address = address(current.header_word)?;
            let new_address = address(new_header)?;
            if let Some(next) = next {
                let next_address = address(next.header_word)?;
                record(0x0004_8444, new_header, 4, 4, current_address)?;
                record(0x0004_8450, new_header, 0, 4, next_address)?;
                record(0x0004_845C, next.header_word, 4, 4, new_address)?;
                record(0x0004_8464, current.header_word, 0, 4, new_address)?;
                record(0x0004_8470, new_header, 8, 2, u32::from(remainder))?;
                record(0x0004_8474, current.header_word, 8, 2, requested)?;
                record(0x0004_8484, new_header, 0x0A, 2, 0)?;
                if coalesce {
                    let combined = remainder
                        .checked_add(next.payload_words)
                        .and_then(|size| size.checked_add(3))
                        .ok_or(FrameError::SizeOverflow)?;
                    record(0x0004_84AC, new_header, 8, 2, u32::from(combined))?;
                    let next_next_address = next_next.map_or(Ok(0), address)?;
                    record(0x0004_84BC, new_header, 0, 4, next_next_address)?;
                    if let Some(next_next) = next_next {
                        record(0x0004_84C4, next_next, 4, 4, new_address)?;
                    }
                }
            } else {
                record(0x0004_84E0, new_header, 4, 4, current_address)?;
                record(0x0004_84E4, new_header, 0, 4, 0)?;
                record(0x0004_84EC, current.header_word, 0, 4, new_address)?;
                record(0x0004_84F8, new_header, 8, 2, u32::from(remainder))?;
                record(0x0004_84FC, current.header_word, 8, 2, requested)?;
                record(0x0004_8500, new_header, 0x0A, 2, 0)?;
            }
        }
        self.prepare(plan)?;
        let allocation = self.commit_success(plan)?;
        for store in stores {
            observed(store);
        }
        Ok(allocation)
    }

    /// Executes first-fit allocation, including original split/no-split and tail-failure effects.
    pub fn allocate(&mut self, requested_words: usize) -> Result<FrameAllocation, FrameError> {
        let remaining = self.remaining_words();
        let plan = self.plan(requested_words)?;
        self.prepare(plan)?;
        if matches!(plan.action, FramePlanAction::Fail { .. }) {
            self.commit_failure(plan)?;
            return Err(FrameError::Exhausted {
                needed: requested_words,
                remaining,
            });
        }
        self.commit_success(plan)
    }

    pub(crate) fn allocate_initial(
        &mut self,
        requested_words: usize,
        record: u32,
        object: PoolObject,
        pools: InitialPoolsSnapshot,
    ) -> Result<FrameAllocation, FrameError> {
        let remaining = self.remaining_words();
        let plan = self.plan(requested_words)?;
        self.prepare(plan)?;
        self.begin_initial(record, Some(object), pools, requested_words);
        if matches!(plan.action, FramePlanAction::Fail { .. }) {
            self.commit_failure(plan)?;
            return Err(FrameError::Exhausted {
                needed: requested_words,
                remaining,
            });
        }
        self.commit_success_deferred_zero(plan)
    }

    pub(crate) fn allocate_dynamic(
        &mut self,
        requested_words: usize,
        record: u32,
        object: PoolObject,
        pools: InitialPoolsSnapshot,
    ) -> Result<FrameAllocation, FrameError> {
        let remaining = self.remaining_words();
        let plan = self.plan(requested_words)?;
        self.prepare(plan)?;
        self.begin_initial(record, Some(object), pools, requested_words);
        if matches!(plan.action, FramePlanAction::Fail { .. }) {
            self.commit_failure(plan)?;
            return Err(FrameError::Exhausted {
                needed: requested_words,
                remaining,
            });
        }
        self.commit_success(plan)
    }

    pub(crate) fn record_native_frame(&mut self, frame: &NativeFrame) -> Result<(), FrameError> {
        let allocation = self.live_allocation(frame.id)?;
        if allocation.payload_word != frame.base_word
            || allocation.requested_words != frame.allocated_words
        {
            return Err(FrameError::Internal(
                "native frame and source allocation identity differ",
            ));
        }
        let locals = frame
            .locals
            .iter()
            .map(|value| match value {
                Value::Int(value) => FramePayloadValue::Word(*value as u32),
                Value::Dpsx(offset) => FramePayloadValue::Dpsx(*offset),
            })
            .collect::<Vec<_>>();
        let event_offset = frame
            .event_word
            .checked_sub(frame.base_word)
            .and_then(|offset| usize::try_from(offset).ok())
            .ok_or(FrameError::SizeOverflow)?;
        let events = frame
            .event_slots
            .iter()
            .flat_map(|slot| slot.words)
            .map(|value| FramePayloadValue::Word(value as u32))
            .collect::<Vec<_>>();
        let capacity = usize::from(allocation.block_payload_words);
        if locals.len() > capacity {
            return Err(FrameError::Internal("local writes exceed frame payload"));
        }
        self.physical.write(allocation.payload_word, &locals)?;
        if event_offset
            .checked_add(events.len())
            .is_none_or(|end| end > capacity)
        {
            return Err(FrameError::Internal("event writes exceed frame payload"));
        }
        let event_offset = u32::try_from(event_offset).map_err(|_| FrameError::SizeOverflow)?;
        self.physical.write(
            allocation
                .payload_word
                .checked_add(event_offset)
                .ok_or(FrameError::SizeOverflow)?,
            &events,
        )?;
        Ok(())
    }

    /// Executes `fn_000482E0` on a live allocation and coalesces free neighbours in source order.
    pub fn free(&mut self, id: FrameId) -> Result<(), FrameError> {
        self.free_inner(id, None)
    }

    /// Executes `fn_000482E0` and reports each completed metadata store in original order.
    ///
    /// Observed operation requires a guest base for real store addresses. The old unobserved policy
    /// remains available through [`Self::free`], including when no guest base was supplied.
    pub fn free_observed(
        &mut self,
        id: FrameId,
        mut observer: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<(), FrameError> {
        self.free_inner(id, Some(&mut observer))
    }

    fn free_inner(
        &mut self,
        id: FrameId,
        observer: Option<&mut dyn FnMut(crate::effect_nodes::Store)>,
    ) -> Result<(), FrameError> {
        if self.freed.contains(&id) {
            return Err(FrameError::DoubleFree(id));
        }
        let allocation = self
            .allocations
            .get(&id)
            .copied()
            .ok_or(FrameError::UnknownFrame(id))?;
        self.events
            .try_reserve(1)
            .map_err(|_| FrameError::CapacityReservation)?;
        let index = self
            .blocks
            .iter()
            .position(|block| block.header_word == allocation.header_word)
            .ok_or(FrameError::Internal("allocation header missing"))?;
        if !self
            .blocks
            .get(index)
            .map(|block| block.allocated)
            .ok_or(FrameError::Internal("allocation block missing"))?
        {
            return Err(FrameError::Internal("live handle has a free block"));
        }
        let current = self
            .blocks
            .get(index)
            .copied()
            .ok_or(FrameError::Internal("allocation block missing"))?;
        let next = self.blocks.get(index + 1).copied();
        let previous = index
            .checked_sub(1)
            .and_then(|index| self.blocks.get(index))
            .copied();
        let coalesced_next = next.is_some_and(|next| !next.allocated);
        let coalesced_previous = previous.is_some_and(|previous| !previous.allocated);
        let next_next = if coalesced_next {
            self.blocks.get(index + 2).map(|block| block.header_word)
        } else {
            next.map(|next| next.header_word)
        };
        let current_size = if coalesced_next {
            next.map_or(current.payload_words, |next| {
                current
                    .payload_words
                    .wrapping_add(next.payload_words)
                    .wrapping_add(3)
            })
        } else {
            current.payload_words
        };
        let mut stores = Vec::new();
        if observer.is_some() {
            stores
                .try_reserve(7)
                .map_err(|_| FrameError::CapacityReservation)?;
        }
        let base = if observer.is_some() {
            Some(
                self.guest_base_address
                    .ok_or(FrameError::MissingGuestBaseForAccess {
                        address: current.header_word.wrapping_mul(4),
                        width: 4,
                    })?,
            )
        } else {
            None
        };
        let address = |header: u32| {
            let base = base.ok_or(FrameError::Internal("observed free guest base missing"))?;
            header
                .checked_mul(4)
                .and_then(|displacement| base.checked_add(displacement))
                .ok_or(FrameError::SizeOverflow)
        };
        let mut record = |pc, header: u32, offset: u32, width: u8, value: u32| {
            if observer.is_none() {
                return Ok(());
            }
            let address = address(header)?
                .checked_add(offset)
                .ok_or(FrameError::SizeOverflow)?;
            stores.push(crate::effect_nodes::Store {
                pc,
                address,
                width,
                value,
            });
            Ok(())
        };
        if observer.is_some() {
            record(0x0004_8318, current.header_word, 0x0A, 2, 0)?;
            if coalesced_next {
                record(
                    0x0004_8340,
                    current.header_word,
                    8,
                    2,
                    u32::from(current_size),
                )?;
                if let Some(next_next) = next_next {
                    record(0x0004_8354, next_next, 4, 4, address(current.header_word)?)?;
                }
                record(
                    0x0004_8368,
                    current.header_word,
                    0,
                    4,
                    next_next.map_or(Ok(0), address)?,
                )?;
            }
            if coalesced_previous {
                let previous =
                    previous.ok_or(FrameError::Internal("previous free block missing"))?;
                let previous_size = previous
                    .payload_words
                    .wrapping_add(current_size)
                    .wrapping_add(3);
                record(
                    0x0004_839C,
                    previous.header_word,
                    8,
                    2,
                    u32::from(previous_size),
                )?;
                record(
                    0x0004_83AC,
                    previous.header_word,
                    0,
                    4,
                    next_next.map_or(Ok(0), address)?,
                )?;
                if let Some(next_next) = next_next {
                    record(0x0004_83C8, next_next, 4, 4, address(previous.header_word)?)?;
                }
            }
        }

        let previous_size = previous.map_or(0, |previous| {
            previous
                .payload_words
                .wrapping_add(current_size)
                .wrapping_add(3)
        });
        self.freed_payloads
            .insert(id, self.physical_snapshot(allocation));
        self.write_free_metadata(FrameFreeMetadata {
            current,
            previous,
            coalesced_next,
            coalesced_previous,
            next_next,
            current_size,
            previous_size,
        })?;
        self.blocks
            .get_mut(index)
            .ok_or(FrameError::Internal("allocation block missing"))?
            .allocated = false;
        if coalesced_next {
            self.blocks
                .get_mut(index)
                .ok_or(FrameError::Internal("current free block missing"))?
                .payload_words = current_size;
            self.blocks.remove(index + 1);
        }
        if coalesced_previous {
            let previous_size = self
                .blocks
                .get(index - 1)
                .map(|previous| previous.payload_words)
                .ok_or(FrameError::Internal("previous free block missing"))?
                .wrapping_add(current_size)
                .wrapping_add(3);
            self.blocks
                .get_mut(index - 1)
                .ok_or(FrameError::Internal("previous free block missing"))?
                .payload_words = previous_size;
            self.blocks.remove(index);
        }
        self.freed.insert(id);
        self.live_by_word.remove(&allocation.payload_word);
        self.events.push(FrameEvent::Freed {
            id,
            header_word: allocation.header_word,
            coalesced_next,
            coalesced_previous,
        });
        if let Some(observer) = observer {
            for store in stores {
                observer(store);
            }
        }
        Ok(())
    }
}

/// Knownness of the six residual bytes beyond the physical secondary pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondaryTailScales {
    /// All three physical halfwords have a reaching owner.
    Known([u16; 3]),
    /// At least one lane is unknown; the address identifies the first missing byte.
    Unknown {
        /// First missing physical byte.
        address: u32,
    },
}

/// Explicit residual inputs used by secondary construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SecondaryConstructionInputs {
    /// Transform word at loader `sp+0x1B4`, copied to object `+0x30/+0x50`; the loader prefix shown
    /// by `fn_0003BE18` does not initialize it.
    pub transform_word_0c: i32,
    /// Residual halfwords beyond the last physical secondary record, read as `obj+0xD0/+0xD4`.
    /// For every other record the constructor derives these values from the adjacent record's
    /// actual frame-pointer writes; this input is never applied to those owned aliases.
    pub matrix_scales: SecondaryTailScales,
}

/// Reaching source of the three halfwords read through secondary `obj+0xD0/+0xD2/+0xD4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum SecondaryMatrixScaleSource {
    /// The current object is the last physical record, so the explicit residual input is used.
    TailResidualInput,
    /// The stride aliases the adjacent record's complete typed frame-pointer writes.
    AdjacentFramePointers {
        /// Physical next record, not the next entry in the active list.
        neighbor: ObjectId,
        /// Neighbor `+4/+6`, containing the frame stack pointer.
        stack: SecondaryFrameAddress,
        /// Neighbor `+8`, containing the frame payload pointer.
        payload: SecondaryFrameAddress,
    },
    /// The physical tail contains an unowned residual byte, so its matrix stays unknown.
    TailUnknownResidual {
        /// First unknown physical byte beyond the pool.
        address: u32,
    },
}

/// Successful secondary construction with sparse object writes and an actual frame handle.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SecondaryConstructed {
    /// Secondary-pool object identity.
    pub object: ObjectId,
    /// New native frame and copied operands.
    pub frame: NativeFrame,
    /// Resource identity and exact record fields.
    pub record: CreationRecord,
    /// Constructor-return snapshot retained as history; current secondary state stays in the pool.
    /// Reset fields plus actual constructor writes are defined; residual fields stay undefined.
    pub native: SecondaryObject,
    /// Known halfwords consumed at `0x394E0/0x394E4`, including an owned alias if present.
    pub matrix_scales: Option<[u16; 3]>,
    /// Typed reaching source of those halfwords; residual tail input is not an owned alias.
    pub matrix_scale_source: SecondaryMatrixScaleSource,
    /// Operands consumed by the original copy loop.
    pub consumed_operands: u32,
}

/// Original return outcomes of the secondary-pool branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecondaryConstruction {
    /// Nonzero object return after head insertion.
    Created(Box<SecondaryConstructed>),
    /// Zero return after operand consumption, before object effects.
    Exhausted {
        /// Number of consumed operands.
        consumed_operands: u32,
    },
}

/// Secondary allocation, matrix or internal failure with earlier effects retained by the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SecondaryError {
    /// Source frame allocation failed after pre-frame object writes. A null return also writes
    /// `obj+8=0` at `0x399A0`; execution stops before the following null-relative pointer writes.
    Frame(FrameError),
    /// An adjacent record exists but does not contain both complete frame-pointer writes needed by
    /// the original alias loads. Earlier writes and the initial rotation matrix are retained.
    TruncatedMatrixScaleAlias {
        /// Partially constructed object.
        object: ObjectId,
        /// Adjacent secondary record read through `obj+0xD0/+0xD4`.
        neighbor: ObjectId,
        /// First missing or non-pointer neighbour field, `+4` or `+8`.
        offset: u32,
        /// First original alias read, `LW obj+0xD0`.
        pc: u32,
    },
    /// Typed neighbour pointers could not be represented as guest scalar bits.
    MatrixScaleAddress {
        /// Partially constructed object.
        object: ObjectId,
        /// Adjacent secondary record owning the pointers.
        neighbor: ObjectId,
        /// First original alias read, `LW obj+0xD0`.
        pc: u32,
        /// Exact conversion failure, including a missing explicit guest base.
        source: FrameError,
    },
    /// Original rotation-matrix helper rejected the resource table input.
    Matrix(WorldError),
    /// Checked host size arithmetic failed.
    SizeOverflow,
    /// Owner state changed inconsistently.
    Internal(&'static str),
}

impl fmt::Display for SecondaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame(error) => write!(f, "secondary frame: {error}"),
            Self::TruncatedMatrixScaleAlias {
                object,
                neighbor,
                offset,
                pc,
            } => write!(
                f,
                "secondary object {} scale read at {pc:#010x} lacks object {} pointer +{offset:#x}",
                object.0, neighbor.0
            ),
            Self::MatrixScaleAddress {
                object,
                neighbor,
                pc,
                source,
            } => write!(
                f,
                "secondary object {} scale read at {pc:#010x} cannot represent object {}: {source}",
                object.0, neighbor.0
            ),
            Self::Matrix(error) => write!(f, "secondary matrix: {error}"),
            Self::SizeOverflow => write!(f, "secondary constructor size overflow"),
            Self::Internal(what) => write!(f, "secondary constructor internal error: {what}"),
        }
    }
}

impl std::error::Error for SecondaryError {}

impl From<FrameError> for SecondaryError {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}

impl From<WorldError> for SecondaryError {
    fn from(error: WorldError) -> Self {
        Self::Matrix(error)
    }
}

struct SecondaryMatrixScaleObservation {
    values: Option<[u16; 3]>,
    source: SecondaryMatrixScaleSource,
}

fn secondary_matrix_scales(
    pool: &SecondaryPool,
    frames: &FrameBlocks,
    object: ObjectId,
    tail_scales: SecondaryTailScales,
) -> Result<SecondaryMatrixScaleObservation, SecondaryError> {
    let neighbor = ObjectId(
        object
            .0
            .checked_add(1)
            .ok_or(SecondaryError::SizeOverflow)?,
    );
    let Some(native) = pool.object(neighbor) else {
        return Ok(SecondaryMatrixScaleObservation {
            values: match tail_scales {
                SecondaryTailScales::Known(values) => Some(values),
                SecondaryTailScales::Unknown { .. } => None,
            },
            source: match tail_scales {
                SecondaryTailScales::Known(_) => SecondaryMatrixScaleSource::TailResidualInput,
                SecondaryTailScales::Unknown { address } => {
                    SecondaryMatrixScaleSource::TailUnknownResidual { address }
                }
            },
        });
    };
    // The 0xCC stride makes current+D0/D2/D4 exactly neighbor+4/+6/+8. Only complete
    // constructor pointer writes are converted; sparse residual or partial fields stop explicitly.
    let pointer = |offset| match native.word(offset) {
        Some(SecondaryValue::Frame(address)) => Ok(address),
        _ => Err(SecondaryError::TruncatedMatrixScaleAlias {
            object,
            neighbor,
            offset,
            pc: 0x0003_94E0,
        }),
    };
    let stack = pointer(4)?;
    let payload = pointer(8)?;
    let convert = |address| {
        frames
            .guest_address(address)
            .map_err(|source| SecondaryError::MatrixScaleAddress {
                object,
                neighbor,
                pc: 0x0003_94E0,
                source,
            })
    };
    let stack_guest = convert(stack)?;
    let payload_guest = convert(payload)?;
    Ok(SecondaryMatrixScaleObservation {
        values: Some([
            stack_guest as u16,
            (stack_guest >> 16) as u16,
            payload_guest as u16,
        ]),
        source: SecondaryMatrixScaleSource::AdjacentFramePointers {
            neighbor,
            stack,
            payload,
        },
    })
}

fn secondary_matrix(
    matrix: [i16; 9],
    scales: [u16; 3],
) -> Result<([i16; 9], Option<i16>), SecondaryError> {
    // 0x394F4/0x394F8 combine all three halves with OR, then 0x394FC compares the
    // aggregate with 0x1000. Mixed zero/0x1000 inputs take this path as well.
    if scales
        .into_iter()
        .fold(0, |aggregate, value| aggregate | value)
        == 0x1000
    {
        return Ok((matrix, None));
    }
    let mut scaled = matrix;
    for (column, scale) in scales.into_iter().enumerate() {
        let mut ir = [0i16; 3];
        let input = ir
            .get_mut(column)
            .ok_or(SecondaryError::Internal("scale column outside IR"))?;
        *input = scale as i16;
        let mut gte = Gte {
            rt: matrix,
            ir,
            ..Gte::default()
        };
        gte.mvmva_rt_ir(true);
        for (row, value) in gte.ir.into_iter().enumerate() {
            let index = row
                .checked_mul(3)
                .and_then(|base| base.checked_add(column))
                .ok_or(SecondaryError::SizeOverflow)?;
            let output = scaled
                .get_mut(index)
                .ok_or(SecondaryError::Internal("scale result outside matrix"))?;
            *output = value;
        }
    }
    let padding = scaled
        .get(8)
        .copied()
        .map(|value| value >> 15)
        .ok_or(SecondaryError::Internal("matrix tail missing"))?;
    Ok((scaled, Some(padding)))
}

/// Executes the initial-loader secondary branch of `fn_00039618` on one secondary pool and one
/// frame owner. Ordinary-only fields and `obj+0x118` are deliberately not synthesized.
pub fn construct_secondary(
    executable: &Executable,
    record: CreationRecord,
    inputs: SecondaryConstructionInputs,
    mut pools: InitialPoolsSnapshot,
    pool: &mut SecondaryPool,
    frames: &mut FrameBlocks,
    sink: &mut super::StageSink<'_>,
) -> Result<SecondaryConstruction, SecondaryError> {
    let Some(object) = pool.allocate() else {
        return Ok(SecondaryConstruction::Exhausted {
            consumed_operands: record.operand_count,
        });
    };
    pools.secondary = super::InitialPoolSnapshot {
        active_count: pool.active_count(),
        active_head: pool.active().first().copied(),
        free_count: pool.free_count(),
        free_head: Some(pool.free_head()),
    };
    let flags_a0 = 0x0002_0000
        | if record.flags_3c & 4 != 0 {
            0x0080_0000
        } else {
            0
        };
    let [byte_c0, byte_c1] = record.bytes_16_17;
    let [angle_x, angle_y, angle_z] = record.angles;
    let [x, y, z] = record.position;
    {
        let native = pool
            .object_mut(object)
            .ok_or(SecondaryError::Internal("allocated object missing"))?;
        native.define_word(0, SecondaryValue::Dpsx(record.script_anchor));
        native.define_word(0x20, SecondaryValue::SecondaryListSentinel);
        native.define_word(0x9C, SecondaryValue::Word(0));
        native.define_word(0xA0, SecondaryValue::Word(flags_a0));
        native.define_halfword(0xC2, 0);
        native.define_byte(0xC0, byte_c0);
        native.define_word(0xB0, SecondaryValue::Word(0x1000));
        native.define_word(0xB4, SecondaryValue::Word(0x8000));
        native.define_word(0xB8, SecondaryValue::Word(0));
        native.define_word(0xBC, SecondaryValue::Word(0));
        native.define_byte(0xC1, byte_c1);
        native.define_byte(0xAE, record.event_count);
    }

    let allocation = match frames.allocate_initial(
        record.allocated_words,
        record.offset,
        PoolObject {
            pool: PoolKind::Secondary,
            object,
        },
        pools,
    ) {
        Ok(allocation) => allocation,
        Err(error) => {
            sink.drain(frames);
            if matches!(error, FrameError::Exhausted { .. }) {
                // 0x3999C's delay slot always stores the allocator return, including null.
                pool.object_mut(object)
                    .ok_or(SecondaryError::Internal("partial object missing"))?
                    .define_word(8, SecondaryValue::Word(0));
            }
            return Err(error.into());
        }
    };
    sink.drain(frames);
    let stack_word = allocation
        .payload_word
        .checked_add(record.frame_base_words)
        .ok_or(SecondaryError::SizeOverflow)?;
    let event_word = stack_word
        .checked_add(20)
        .ok_or(SecondaryError::SizeOverflow)?;
    let mut locals = record.operands.clone();
    locals.resize(record.frame_base_words as usize, Value::Int(0));
    let event_slots = vec![EventSlot { words: [0; 4] }; record.event_count as usize];
    let frame = NativeFrame {
        id: allocation.id,
        base_word: allocation.payload_word,
        stack_word,
        event_word,
        allocated_words: record.allocated_words,
        locals,
        event_slots,
    };
    frames.zero_initial_frame(&frame)?;
    sink.drain(frames);
    frames.record_native_frame(&frame)?;
    let residual = inputs.transform_word_0c;
    let word_40 = record.word_40;
    {
        let native = pool
            .object_mut(object)
            .ok_or(SecondaryError::Internal("partial object missing"))?;
        native.define_word(
            8,
            SecondaryValue::Frame(SecondaryFrameAddress {
                frame: allocation.id,
                word: 0,
            }),
        );
        native.define_word(
            4,
            SecondaryValue::Frame(SecondaryFrameAddress {
                frame: allocation.id,
                word: record.frame_base_words,
            }),
        );
        native.define_word(
            0xA8,
            SecondaryValue::Frame(SecondaryFrameAddress {
                frame: allocation.id,
                word: record
                    .frame_base_words
                    .checked_add(20)
                    .ok_or(SecondaryError::SizeOverflow)?,
            }),
        );
        native.define_word(0x14, SecondaryValue::Path(record.first_path));
        native.define_word(0x18, SecondaryValue::Path(record.second_path));
        native.define_word(0x1C, SecondaryValue::Path(record.first_path));
        for (offset, value) in [
            (0x24, angle_x),
            (0x28, angle_y),
            (0x2C, angle_z),
            (0x30, residual),
            (0x34, x),
            (0x38, y),
            (0x3C, z),
            (0x40, word_40),
            (0x44, angle_x),
            (0x48, angle_y),
            (0x4C, angle_z),
            (0x50, residual),
            (0x54, x),
            (0x58, y),
            (0x5C, z),
            (0x60, word_40),
            (0x84, angle_x),
            (0x88, angle_y),
            (0x8C, angle_z),
            (0x90, x),
            (0x94, y),
            (0x98, z),
        ] {
            native.define_word(offset, SecondaryValue::Word(value as u32));
        }
        native.define_halfword(0xAC, 0);
    }

    let rotation = draw::rotation_matrix(executable, [angle_x, angle_y, angle_z])?;
    if !matches!(inputs.matrix_scales, SecondaryTailScales::Unknown { .. })
        || pool.object(ObjectId(object.0 + 1)).is_some()
    {
        let native = pool
            .object_mut(object)
            .ok_or(SecondaryError::Internal("matrix object missing"))?;
        // fn_00013ED4 writes rotation before fn_00039490 reads the scale halfwords.
        for (index, value) in rotation.iter().copied().enumerate() {
            let index = u32::try_from(index).map_err(|_| SecondaryError::SizeOverflow)?;
            let displacement = index.checked_mul(2).ok_or(SecondaryError::SizeOverflow)?;
            let offset = 0x64u32
                .checked_add(displacement)
                .ok_or(SecondaryError::SizeOverflow)?;
            native.define_halfword(offset, value as u16);
        }
    }
    let scale_observation = secondary_matrix_scales(pool, frames, object, inputs.matrix_scales)?;
    let matrix_scales = scale_observation.values;
    let matrix_result = matrix_scales
        .map(|scales| secondary_matrix(rotation, scales))
        .transpose()?;
    let next = pool.construction_head()?;
    {
        let native = pool
            .object_mut(object)
            .ok_or(SecondaryError::Internal("matrix object missing"))?;
        if let Some((matrix, matrix_padding)) = matrix_result {
            for (index, value) in matrix.iter().copied().enumerate() {
                let index = u32::try_from(index).map_err(|_| SecondaryError::SizeOverflow)?;
                let offset = 0x64u32
                    .checked_add(index.checked_mul(2).ok_or(SecondaryError::SizeOverflow)?)
                    .ok_or(SecondaryError::SizeOverflow)?;
                native.define_halfword(offset, value as u16);
            }
            if let Some(padding) = matrix_padding {
                native.define_halfword(0x76, padding as u16);
            }
        }
        for (offset, value) in [(0x78, x), (0x7C, y), (0x80, z)] {
            native.define_word(offset, SecondaryValue::Word(value as u32));
        }
        native.define_word(0x0C, SecondaryValue::Object(next));
    }
    if let Some(next) = next {
        pool.object_mut(next)
            .ok_or(SecondaryError::Internal("secondary list head missing"))?
            .define_word(0x10, SecondaryValue::Object(Some(object)));
    }
    pool.link(object);
    let native = pool
        .object(object)
        .cloned()
        .ok_or(SecondaryError::Internal("completed object missing"))?;
    Ok(SecondaryConstruction::Created(Box::new(
        SecondaryConstructed {
            object,
            frame,
            record: record.clone(),
            native,
            matrix_scales,
            matrix_scale_source: scale_observation.source,
            consumed_operands: record.operand_count,
        },
    )))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used)]
    #[test]
    fn array_boundary_reads_exact_live_allocator_header_and_not_retired_metadata() {
        let mut frames = super::FrameBlocks::reset_with_guest_base(64, 0x100000).unwrap();
        let first = frames.allocate(4).unwrap();
        let second = frames.allocate(4).unwrap();
        assert_eq!(frames.metadata_word(0x10001C).unwrap(), Some(0x100038));
        assert_eq!(frames.metadata_word(0x100020).unwrap(), Some(0x100000));
        assert_eq!(frames.metadata_word(0x100024).unwrap(), Some(0x10004));
        assert_eq!(frames.metadata_word(0x100028).unwrap(), None);
        assert_eq!(frames.metadata_word(0x10001D).unwrap(), None);
        frames.free(first.id).unwrap();
        frames.free(second.id).unwrap();
        assert_eq!(frames.metadata_word(0x10001C).unwrap(), None);
        assert_eq!(frames.metadata_word(0x100000).unwrap(), Some(0));
    }

    use super::*;
    use crate::effect_nodes::Store;
    use crate::initial_objects::InitialPoolSnapshot;

    const BASE: u32 = 0x0018_8624;

    fn store(pc: u32, address: u32, width: u8, value: u32) -> Store {
        Store {
            pc,
            address,
            width,
            value,
        }
    }

    fn physical(frames: &FrameBlocks, word: u32) -> Result<FramePayloadValue, FrameError> {
        frames
            .physical
            .scalar_word(FrameId(usize::MAX), word, word.wrapping_mul(4))
    }

    fn assert_store_instructions(stores: &[Store]) {
        let bytes = hp2_test_data::us_gam().unwrap();
        for store in stores {
            let offset = usize::try_from(store.pc - 0xF800).unwrap();
            let word = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
            let opcode = match store.width {
                1 => 0x28,
                2 => 0x29,
                4 => 0x2B,
                _ => 0,
            };
            assert_ne!(opcode, 0, "invalid width in {store:?}");
            assert_eq!(word >> 26, opcode, "store instruction at {store:?}");
        }
    }

    fn allocated(blocks: Vec<FrameBlock>, words: usize) -> (FrameBlocks, FrameAllocation) {
        let mut frames = FrameBlocks::from_blocks(4096, blocks)
            .unwrap()
            .with_guest_base(BASE)
            .unwrap();
        let allocation = frames
            .allocate_uninitialized_observed(words, |_| {})
            .unwrap();
        (frames, allocation)
    }

    fn release(frames: &mut FrameBlocks, id: FrameId) -> Vec<Store> {
        let mut stores = Vec::new();
        frames
            .free_observed(id, |store| stores.push(store))
            .unwrap();
        assert_store_instructions(&stores);
        stores
    }

    #[test]
    fn next_coalesce_with_null_next_next_writes_null_link_and_metadata() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, allocation) = allocated(vec![FrameBlock::free(0, 61)], 8);
        assert_eq!(
            release(&mut frames, allocation.id),
            [
                store(0x48318, BASE + 0x0A, 2, 0),
                store(0x48340, BASE + 8, 2, 61),
                store(0x48368, BASE, 4, 0),
            ]
        );
        let metadata = frames.metadata().collect::<Vec<_>>();
        assert_eq!(metadata.len(), 1);
        assert!(!metadata[0].allocated);
        assert_eq!(metadata[0].payload_words, 61);
        assert_eq!((metadata[0].next, metadata[0].previous), (None, None));
    }

    #[test]
    fn next_coalesce_with_nonnull_next_next_writes_backlink_before_next() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, allocation) = allocated(
            vec![FrameBlock::free(0, 20), FrameBlock::allocated(23, 10)],
            8,
        );
        assert_eq!(
            release(&mut frames, allocation.id),
            [
                store(0x48318, BASE + 0x0A, 2, 0),
                store(0x48340, BASE + 8, 2, 20),
                store(0x48354, BASE + 96, 4, BASE),
                store(0x48368, BASE, 4, BASE + 92),
            ]
        );
        let metadata = frames.metadata().collect::<Vec<_>>();
        assert_eq!(metadata.len(), 2);
        assert_eq!(metadata[0].payload_words, 20);
        assert_eq!((metadata[0].next, metadata[0].previous), (Some(23), None));
        assert_eq!((metadata[1].next, metadata[1].previous), (None, Some(0)));
    }

    #[test]
    fn both_coalesces_preserve_source_order_and_null_links() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, first) = allocated(vec![FrameBlock::free(0, 61)], 8);
        let second = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        assert_eq!(
            release(&mut frames, first.id),
            [store(0x48318, BASE + 0x0A, 2, 0)]
        );
        assert_eq!(
            release(&mut frames, second.id),
            [
                store(0x48318, BASE + 44 + 0x0A, 2, 0),
                store(0x48340, BASE + 44 + 8, 2, 50),
                store(0x48368, BASE + 44, 4, 0),
                store(0x4839C, BASE + 8, 2, 61),
                store(0x483AC, BASE, 4, 0),
            ]
        );
        let metadata = frames.metadata().collect::<Vec<_>>();
        assert_eq!(metadata.len(), 1);
        assert_eq!(metadata[0].payload_words, 61);
    }

    #[test]
    fn busy_previous_does_not_emit_previous_coalesce_stores() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, first) = allocated(
            vec![
                FrameBlock::free(0, 8),
                FrameBlock::allocated(11, 10),
                FrameBlock::free(24, 8),
                FrameBlock::allocated(35, 10),
            ],
            8,
        );
        let second = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        assert_eq!(
            release(&mut frames, first.id),
            [store(0x48318, BASE + 0x0A, 2, 0)]
        );
        assert_eq!(
            release(&mut frames, second.id),
            [store(0x48318, BASE + 96 + 0x0A, 2, 0)]
        );
        let metadata = frames.metadata().collect::<Vec<_>>();
        assert_eq!(metadata.len(), 4);
        assert!(!metadata[0].allocated);
        assert!(metadata[1].allocated);
        assert!(!metadata[2].allocated);
        assert!(metadata[3].allocated);
    }

    #[test]
    fn busy_neighbours_do_not_emit_coalesce_stores() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, allocation) = allocated(
            vec![FrameBlock::free(0, 8), FrameBlock::allocated(11, 10)],
            8,
        );
        assert_eq!(
            release(&mut frames, allocation.id),
            [store(0x48318, BASE + 0x0A, 2, 0)]
        );
        let metadata = frames.metadata().collect::<Vec<_>>();
        assert_eq!(metadata.len(), 2);
        assert!(!metadata[0].allocated);
        assert!(metadata[1].allocated);
    }

    #[test]
    fn missing_base_is_observed_only_and_does_not_mutate_before_old_free() {
        let mut frames = FrameBlocks::reset(64).unwrap();
        let allocation = frames.allocate(8).unwrap();
        let mut stores = Vec::new();
        assert!(matches!(
            frames.free_observed(allocation.id, |store| stores.push(store)),
            Err(FrameError::MissingGuestBaseForAccess { .. })
        ));
        assert!(stores.is_empty());
        assert!(!frames.freed.contains(&allocation.id));
        assert!(frames.blocks[0].allocated);
        frames.free(allocation.id).unwrap();
        assert!(!frames.blocks[0].allocated);
    }

    #[test]
    fn unknown_id_and_second_free_have_no_fabricated_stores() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, allocation) = allocated(vec![FrameBlock::free(0, 61)], 8);
        let mut stores = Vec::new();
        assert_eq!(
            frames.free_observed(FrameId(99), |store| stores.push(store)),
            Err(FrameError::UnknownFrame(FrameId(99)))
        );
        assert!(stores.is_empty());
        let _ = release(&mut frames, allocation.id);
        let before = stores.len();
        assert_eq!(
            frames.free_observed(allocation.id, |store| stores.push(store)),
            Err(FrameError::DoubleFree(allocation.id))
        );
        assert_eq!(stores.len(), before);
    }

    #[test]
    fn address_overflow_is_rejected_before_metadata_mutation() {
        let (mut frames, allocation) = allocated(vec![FrameBlock::free(0, 61)], 8);
        frames.guest_base_address = Some(0xFFFF_FFF8);
        let mut stores = Vec::new();
        assert_eq!(
            frames.free_observed(allocation.id, |store| stores.push(store)),
            Err(FrameError::SizeOverflow)
        );
        assert!(stores.is_empty());
        assert!(frames.blocks[0].allocated);
        assert!(!frames.freed.contains(&allocation.id));
    }

    #[test]
    fn coalesced_halfword_size_wraps_without_checked_host_failure() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut frames, allocation) = allocated(
            vec![
                FrameBlock::free(0, 0),
                FrameBlock::free(4, 100),
                FrameBlock::allocated(107, 5),
            ],
            100,
        );
        frames.blocks[0].payload_words = 65_500;
        assert_eq!(
            release(&mut frames, allocation.id),
            [
                store(0x48318, BASE + 16 + 0x0A, 2, 0),
                store(0x4839C, BASE + 8, 2, 67),
                store(0x483AC, BASE, 4, BASE + 428),
                store(0x483C8, BASE + 432, 4, BASE),
            ]
        );
        assert_eq!(frames.blocks[0].payload_words, 67);
    }

    fn pool_object() -> PoolObject {
        PoolObject {
            pool: PoolKind::Primary,
            object: ObjectId(0),
        }
    }

    fn pools() -> InitialPoolsSnapshot {
        let empty = InitialPoolSnapshot {
            active_count: 0,
            active_head: None,
            free_count: 0,
            free_head: None,
        };
        InitialPoolsSnapshot {
            primary: empty.clone(),
            secondary: empty,
        }
    }

    fn native(allocation: FrameAllocation) -> NativeFrame {
        NativeFrame {
            id: allocation.id,
            base_word: allocation.payload_word,
            stack_word: allocation.payload_word,
            event_word: allocation.payload_word + 2,
            allocated_words: allocation.requested_words,
            locals: Vec::new(),
            event_slots: Vec::new(),
        }
    }

    #[test]
    fn live_poison_frames_do_not_change_during_reuse_with_different_headers() {
        let mut frames = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let first = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        let second = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        frames.write_word(BASE + 12, 0xA1B2_C3D4).unwrap();
        frames.write_word(BASE + 56, 0x5566_7788).unwrap();
        let first_before = frames.payload(first.id).unwrap();
        let second_before = frames.payload(second.id).unwrap();
        let third = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        assert_eq!(frames.payload(first.id).unwrap(), first_before);
        assert_eq!(frames.payload(second.id).unwrap(), second_before);
        assert_eq!(
            frames.read_word(BASE + 12),
            Ok(FramePayloadValue::Word(0xA1B2_C3D4))
        );
        assert_eq!(
            frames.read_word(BASE + 56),
            Ok(FramePayloadValue::Word(0x5566_7788))
        );
        assert_eq!(
            physical(&frames, 0),
            Ok(FramePayloadValue::Handle(crate::value::Ptr::Heap(44)))
        );
        assert_eq!(
            physical(&frames, 11),
            Ok(FramePayloadValue::Handle(crate::value::Ptr::Heap(88)))
        );

        frames.free(first.id).unwrap();
        let retired = frames.payload(first.id).unwrap();
        let reused = frames.allocate_uninitialized_observed(4, |_| {}).unwrap();
        assert_eq!(reused.header_word, 0);
        assert_eq!(reused.payload_word, 3);
        // Splitting the first block changes the second block's backlink at word12,
        // not its forward link at word11.
        assert_eq!(
            physical(&frames, 11),
            Ok(FramePayloadValue::Handle(crate::value::Ptr::Heap(88)))
        );
        assert_eq!(
            physical(&frames, 12),
            Ok(FramePayloadValue::Handle(crate::value::Ptr::Heap(28)))
        );
        assert_eq!(frames.payload(first.id).unwrap(), retired);
        assert_eq!(frames.payload(second.id).unwrap(), second_before);
        assert_eq!(frames.payload(third.id).unwrap().frame, third.id);
        frames.write_word(BASE + 12, 0xDEAD_BEEF).unwrap();
        assert_eq!(frames.payload(first.id).unwrap(), retired);
        assert_eq!(frames.payload(second.id).unwrap(), second_before);
    }

    #[test]
    fn coalesced_old_header_is_residual_payload_not_a_cloned_history() {
        let mut frames = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let first = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        let second = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        frames.write_word(BASE + 12, 0x1122_3344).unwrap();
        frames.write_word(BASE + 56, 0x9988_7766).unwrap();
        frames.free(first.id).unwrap();
        let first_retired = frames.payload(first.id).unwrap();
        frames.free(second.id).unwrap();
        let second_retired = frames.payload(second.id).unwrap();
        assert_eq!(physical(&frames, 11), Ok(FramePayloadValue::Word(0)));
        assert_eq!(
            physical(&frames, 3),
            Ok(FramePayloadValue::Word(0x1122_3344))
        );
        assert_eq!(
            physical(&frames, 14),
            Ok(FramePayloadValue::Word(0x9988_7766))
        );
        let reused = frames.allocate_uninitialized_observed(24, |_| {}).unwrap();
        assert_eq!(reused.header_word, 0);
        assert_eq!(frames.read_word(BASE + 44), Ok(FramePayloadValue::Word(0)));
        assert_eq!(frames.payload(first.id).unwrap(), first_retired);
        assert_eq!(frames.payload(second.id).unwrap(), second_retired);
        frames.write_word(BASE + 12, 0xCAFE_BABE).unwrap();
        assert_eq!(frames.payload(first.id).unwrap(), first_retired);
        assert_eq!(frames.payload(second.id).unwrap(), second_retired);
    }

    #[test]
    fn typed_words_partial_lanes_and_error_offsets_survive_reuse() {
        let mut frames = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let first = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        frames
            .write_word_value(
                BASE + 12,
                FramePayloadValue::Dpsx(crate::actor_init::DpsxOffset(0x1234)),
            )
            .unwrap();
        frames
            .write_word_value(
                BASE + 16,
                FramePayloadValue::Handle(crate::value::Ptr::Object(7)),
            )
            .unwrap();
        frames.free(first.id).unwrap();
        let retired = frames.payload(first.id).unwrap();
        let reused = frames.allocate_uninitialized_observed(4, |_| {}).unwrap();
        assert_eq!(
            frames.read_word(BASE + 12),
            Ok(FramePayloadValue::Dpsx(crate::actor_init::DpsxOffset(
                0x1234
            )))
        );
        assert_eq!(
            frames.read_word(BASE + 16),
            Ok(FramePayloadValue::Handle(crate::value::Ptr::Object(7)))
        );
        assert!(matches!(
            frames.read_byte(BASE + 12),
            Err(FrameError::NonScalarPayload { frame: id, offset: 0, width: 1 }) if id == reused.id
        ));
        assert_eq!(
            frames.read_word(BASE + 20).unwrap_err(),
            FrameError::UninitializedPayload {
                frame: reused.id,
                offset: 8,
                width: 4,
            }
        );
        assert!(matches!(
            frames.write_byte(BASE + 16, 0),
            Err(FrameError::NonScalarPayload { frame: id, offset: 4, width: 1 }) if id == reused.id
        ));
        frames.write_byte(BASE + 20, 0xAA).unwrap();
        assert_eq!(
            frames.read_word(BASE + 20).unwrap_err(),
            FrameError::UninitializedPayload {
                frame: reused.id,
                offset: 8,
                width: 4,
            }
        );
        assert_eq!(frames.payload(first.id).unwrap(), retired);
    }

    #[test]
    fn live_dynamic_allocation_keeps_zeroing_without_stage_snapshots() {
        let mut traced = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let mut live = traced.clone();
        live.discard_diagnostics();
        let a = traced
            .allocate_dynamic(8, 0xB9560, pool_object(), pools())
            .unwrap();
        let b = live
            .allocate_dynamic(8, 0xB9560, pool_object(), pools())
            .unwrap();
        assert_eq!(a, b);
        assert_eq!(traced.payload(a.id), live.payload(b.id));
        assert!(live.payload(b.id).unwrap().range_is_zero(0, 8));
        let live_stages = live.take_initial_stages();
        assert_eq!(live_stages.len(), 5);
        assert!(live_stages.iter().all(|stage| stage.state.is_none()));
        assert_eq!(traced.take_initial_stages().len(), 5);
        assert!(live.pending_initial_stage.is_none());
        assert!(live.pending_zeroed_stage.is_none());
    }

    #[test]
    fn wrapper_zero_is_requested_only_and_record_uses_the_same_physical_owner() {
        let mut frames = FrameBlocks::from_blocks(
            30,
            vec![FrameBlock::free(0, 10), FrameBlock::allocated(13, 5)],
        )
        .unwrap()
        .with_guest_base(BASE)
        .unwrap();
        let allocation = frames
            .allocate_initial(8, 0xB9560, pool_object(), pools())
            .unwrap();
        frames.write_word(BASE + 44, 0xA5A5_5A5A).unwrap();
        let mut native = native(allocation);
        native.locals = vec![
            crate::actor_init::Value::Int(0x1122_3344),
            crate::actor_init::Value::Dpsx(crate::actor_init::DpsxOffset(0x5678)),
        ];
        frames.zero_initial_frame(&native).unwrap();
        frames.record_native_frame(&native).unwrap();
        assert_eq!(
            frames.read_word(BASE + 12),
            Ok(FramePayloadValue::Word(0x1122_3344))
        );
        assert_eq!(
            frames.read_word(BASE + 16),
            Ok(FramePayloadValue::Dpsx(crate::actor_init::DpsxOffset(
                0x5678
            )))
        );
        assert_eq!(
            physical(&frames, 11),
            Ok(FramePayloadValue::Word(0xA5A5_5A5A))
        );
        assert!(frames.payload(allocation.id).unwrap().range_is_zero(2, 6));
    }

    #[test]
    fn native_frame_ranges_cannot_overwrite_adjacent_physical_headers() {
        let mut frames = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let first = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        let second = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        let before = frames.physical.clone();
        let mut frame = native(first);
        frame.locals = vec![crate::actor_init::Value::Int(7); 9];
        assert!(frames.record_native_frame(&frame).is_err());
        assert_eq!(frames.physical, before);
        frame.locals = vec![crate::actor_init::Value::Int(9)];
        frame.event_word = first.payload_word + 7;
        frame.event_slots = vec![EventSlot {
            words: [1, 2, 3, 4],
        }];
        assert!(frames.record_native_frame(&frame).is_err());
        assert_eq!(frames.read_word(BASE + 12), Ok(FramePayloadValue::Word(9)));
        assert_eq!(
            frames.physical.base_word(second.header_word),
            before.base_word(second.header_word)
        );
        assert_eq!(
            frames.physical.base_word(second.header_word + 1),
            before.base_word(second.header_word + 1)
        );
        assert_eq!(
            frames.physical.base_word(second.header_word + 2),
            before.base_word(second.header_word + 2)
        );
    }

    #[test]
    fn observed_and_unobserved_free_match_and_exhaustion_is_inert() {
        let mut observed = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let allocation = observed.allocate_uninitialized_observed(8, |_| {}).unwrap();
        observed.write_word(BASE + 12, 0x1234_5678).unwrap();
        let mut unobserved = observed.clone();
        let mut stores = Vec::new();
        observed
            .free_observed(allocation.id, |store| stores.push(store))
            .unwrap();
        unobserved.free(allocation.id).unwrap();
        assert_eq!(observed, unobserved);
        assert!(!stores.is_empty());

        let mut busy = FrameBlocks::from_blocks(30, vec![FrameBlock::allocated(0, 8)])
            .unwrap()
            .with_guest_base(BASE)
            .unwrap();
        let before = busy.clone();
        assert!(matches!(
            busy.allocate_uninitialized_observed(8, |_| {}),
            Err(FrameError::Exhausted { .. })
        ));
        assert_eq!(busy.physical, before.physical);
        assert_eq!(
            busy.metadata().collect::<Vec<_>>(),
            before.metadata().collect::<Vec<_>>()
        );
        assert_eq!(busy.payload_snapshots(), before.payload_snapshots());
        assert_eq!(busy.freed, before.freed);
    }

    #[test]
    fn stale_native_frame_id_cannot_overwrite_reused_range() {
        let mut frames = FrameBlocks::reset_with_guest_base(64, BASE).unwrap();
        let first = frames.allocate_uninitialized_observed(8, |_| {}).unwrap();
        frames.free(first.id).unwrap();
        let reused = frames.allocate_uninitialized_observed(4, |_| {}).unwrap();
        frames.write_word(BASE + 12, 0xFEED_FACE).unwrap();
        let mut stale = native(first);
        stale.locals = vec![crate::actor_init::Value::Int(0xDEAD_BEEFu32 as i32)];
        let error = frames.record_native_frame(&stale).unwrap_err();
        assert!(matches!(
            error,
            FrameError::ReleasedGuestAddress { frame: id, .. } if id == first.id
        ));
        assert_eq!(
            frames.read_word(BASE + 12),
            Ok(FramePayloadValue::Word(0xFEED_FACE))
        );
        assert_eq!(frames.payload(reused.id).unwrap().frame, reused.id);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod address_index_tests {
    use super::*;

    #[test]
    fn dropping_diagnostics_preserves_live_bytes_and_released_ids_after_reuse() {
        let mut frames = FrameBlocks::reset_with_guest_base(96, 0x1000).unwrap();
        let old = frames.allocate(12).unwrap();
        let address = 0x1000 + old.payload_word * 4;
        frames.write_byte(address, 0xA5).unwrap();
        frames.free(old.id).unwrap();
        assert!(frames.payload(old.id).is_some());
        frames.discard_diagnostics();
        assert!(frames.payload(old.id).is_none());
        assert_eq!(frames.free(old.id), Err(FrameError::DoubleFree(old.id)));
        let new = frames.allocate(12).unwrap();
        assert_ne!(old.id, new.id);
        assert_eq!(old.payload_word, new.payload_word);
        frames.write_byte(address, 0x5A).unwrap();
        let live = frames.payload(new.id);
        let bytes = (0..48)
            .map(|offset| frames.read_byte(address + offset))
            .collect::<Vec<_>>();
        frames.discard_diagnostics();
        assert_eq!(frames.payload(new.id), live);
        assert_eq!(
            (0..48)
                .map(|offset| frames.read_byte(address + offset))
                .collect::<Vec<_>>(),
            bytes
        );
        assert!(
            frames.payload(old.id).is_none(),
            "reused physical bytes are not an old allocation snapshot"
        );
        assert_eq!(
            frames.resolve_guest_address(address, 1).unwrap().frame,
            new.id
        );
    }

    fn compare(frames: &FrameBlocks) {
        let base = frames.guest_base_address.unwrap();
        for delta in 0..frames.capacity_words * 4 + 8 {
            let address = base.wrapping_add(delta).wrapping_sub(4);
            for width in [0, 1, 2, 3, 4, 8, u32::MAX] {
                assert_eq!(
                    frames.resolve_guest_address(address, width),
                    frames.resolve_guest_address_scalar(address, width),
                    "address={address:x}, width={width}"
                );
            }
        }
        let expected: BTreeMap<_, _> = frames
            .allocations
            .iter()
            .filter(|(id, _)| !frames.freed.contains(id))
            .map(|(id, a)| (a.payload_word, *id))
            .collect();
        assert_eq!(frames.live_by_word, expected);
    }

    #[test]
    fn index_matches_reverse_history_through_free_reuse_and_guest_base_edges() {
        let mut frames = FrameBlocks::reset_with_guest_base(96, 0x1000).unwrap();
        compare(&frames);
        let first = frames.allocate(12).unwrap();
        let second = frames.allocate(9).unwrap();
        frames.allocate(16).unwrap();
        compare(&frames);
        frames.free(second.id).unwrap();
        compare(&frames);
        frames.allocate(5).unwrap();
        compare(&frames);
        frames.free(first.id).unwrap();
        frames.allocate(8).unwrap();
        compare(&frames);
        for base in [0, 1, 0x1001, u32::MAX - 200, u32::MAX] {
            frames.guest_base_address = Some(base);
            compare(&frames);
        }
        frames.guest_base_address = None;
        assert_eq!(
            frames.resolve_guest_address(0x100C, 4),
            frames.resolve_guest_address_scalar(0x100C, 4)
        );
    }

    #[test]
    fn bulk_snapshot_matches_scalar_bytes_for_every_partial_validity_mask() {
        let frame = FrameId(0);
        for base in [
            FramePayloadValue::Unknown,
            FramePayloadValue::Word(0x11223344),
            FramePayloadValue::Dpsx(DpsxOffset(0x1234)),
            FramePayloadValue::Handle(crate::value::Ptr::Object(12)),
        ] {
            for mask in 0..16 {
                let mut physical = PhysicalPayload::default();
                for index in 5..10 {
                    physical.words.insert(index, base);
                }
                for lane in 0..4 {
                    if mask & (1 << lane) != 0 {
                        physical.byte_writes.insert(6 * 4 + lane, (lane * 17) as u8);
                    }
                }
                let expected: Result<Vec<_>, _> = (5..10)
                    .map(|word| physical.scalar_word(frame, word, (word - 5) * 4))
                    .collect();
                assert_eq!(
                    physical.word_span(frame, 5, 0, 5),
                    expected,
                    "{base:?}, mask{mask}"
                );
                // Start at the overlaid word too, so an earlier unknown cannot mask its result.
                assert_eq!(
                    physical.word_span(frame, 6, 4, 1),
                    physical.scalar_word(frame, 6, 4).map(|v| vec![v])
                );
            }
        }
    }

    #[test]
    fn word_writes_clear_exactly_the_overlapping_byte_overrides() {
        let mut original = PhysicalPayload::default();
        for byte in 0..1024 {
            original.write_byte(byte, byte as u8);
        }
        for start in [0, 1, 7, 63, 255, 256] {
            for count in [0, 1, 3, 64] {
                let values = vec![FramePayloadValue::Handle(crate::value::Ptr::Object(5)); count];
                let mut actual = original.clone();
                let mut expected = original.clone();
                for (index, value) in values.iter().enumerate() {
                    expected.words.insert(start + index as u32, *value);
                }
                expected
                    .byte_writes
                    .retain(|byte, _| *byte < start * 4 || *byte >= (start + count as u32) * 4);
                actual.write(start, &values).unwrap();
                assert_eq!(actual, expected, "start{start}, count{count}");
            }
        }
        let before = original.clone();
        assert_eq!(
            original.write(u32::MAX, &[FramePayloadValue::Word(1)]),
            Err(FrameError::SizeOverflow)
        );
        assert_eq!(original, before);
    }
}

#[cfg(test)]
mod physical_adoption_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn physical_frame_adoption_preserves_partial_residue_and_rejects_header_damage() {
        let mut bytes = vec![None; 256];
        for (i, word) in [0u32, 0, 61].iter().enumerate() {
            for (lane, byte) in word.to_le_bytes().into_iter().enumerate() {
                bytes[i * 4 + lane] = Some(byte);
            }
        }
        bytes[13] = Some(0xFE);
        bytes[255] = Some(0xA7);
        let frames = FrameBlocks::adopt_reset_payload(64, 0x180000, &bytes).unwrap();
        assert!(frames.events.is_empty());
        assert!(frames.allocations.is_empty());
        assert!(frames.initial_stages.is_empty());
        for (i, expected) in bytes.iter().enumerate() {
            assert_eq!(
                frames.physical.byte_writes.get(&(i as u32)).copied(),
                *expected
            );
        }
        assert!(frames.physical.words.is_empty());
        for i in 0..12 {
            let mut bad = bytes.clone();
            bad[i] = None;
            assert!(FrameBlocks::adopt_reset_payload(64, 0x180000, &bad).is_err());
            bad[i] = Some(bytes[i].unwrap() ^ 0x80);
            assert!(FrameBlocks::adopt_reset_payload(64, 0x180000, &bad).is_err());
        }
        assert!(FrameBlocks::adopt_reset_payload(64, 0x180000, &bytes[..252]).is_err());
    }
    #[test]
    fn physical_secondary_adoption_translates_links_without_defining_unwritten_lanes() {
        let mut raw = vec![None; 408];
        for i in 0..2 {
            for (offset, word) in [
                (0, 0u32),
                (4, 0),
                (0x9C, 0),
                (0xA0, 0),
                (12, if i == 0 { 0 } else { 0x180000 }),
                (16, 0),
                (20, 0),
                (24, 0),
                (28, 0),
                (0xB0, 0x1000),
                (0xB4, 0x8000),
                (0xB8, 0),
                (0xBC, 0),
            ] {
                for (lane, byte) in word.to_le_bytes().into_iter().enumerate() {
                    raw[i * 204 + offset + lane] = Some(byte);
                }
            }
        }
        raw[0xA5] = Some(0xE1);
        let pool = SecondaryPool::adopt_reset_payload(2, 0x180000, &raw).unwrap();
        assert_eq!(
            pool.free.iter().copied().collect::<Vec<_>>(),
            [ObjectId(1), ObjectId(0)]
        );
        assert!(pool.active.is_empty());
        for (i, object) in pool.objects.iter().enumerate() {
            assert_eq!(
                object.word(12),
                Some(SecondaryValue::Object(i.checked_sub(1).map(ObjectId)))
            );
            for offset in 0..204 {
                if (12..32).contains(&offset) {
                    continue;
                } // These five verified words became typed nullable links.
                assert_eq!(
                    object.scalar_byte(offset as u32),
                    raw[i * 204 + offset],
                    "byte{i}/{offset:X}"
                );
            }
        }
        assert_eq!(pool.objects[0].word(0xA4), None);
        assert_eq!(pool.objects[0].byte(0xA5), Some(0xE1));
        raw[204 + 12] = Some(1);
        assert!(SecondaryPool::adopt_reset_payload(2, 0x180000, &raw).is_err());
    }
}
