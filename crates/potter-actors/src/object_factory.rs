//! Native `fn_00039618` construction for the reached D9 variant (`temporary+0x14 == 1`).
//!
//! The object and script-frame stores use stable native handles, not guest pointers. Object fields
//! are sparse: a write defines only its original width and unwritten fields have no fabricated zero
//! value. The record is retained as a typed DPSX offset; its bytecode, models and animations are
//! later consumers and are not executed by this constructor.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use hp2_potter_static_world::{Executable, WorldError, draw};

/// Native object-table index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, hp2_checkpoint::Snapshot)]
pub struct ObjectId(usize);

impl ObjectId {
    /// Creates an index; the factory validates it before use.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the table index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Native script-frame allocation index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, hp2_checkpoint::Snapshot)]
pub struct FrameId(usize);

impl FrameId {
    /// Creates a handle; the factory validates it when storage is accessed.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the allocation index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// DPSX byte offset of a construction record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RecordId(u32);

impl RecordId {
    /// Creates a typed record offset.
    pub const fn new(offset: u32) -> Self {
        Self(offset)
    }

    /// Returns the DPSX byte offset.
    pub const fn offset(self) -> u32 {
        self.0
    }
}

/// Typed compatibility address of an engine global; it is not used as a host pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EngineAddress(u32);

impl EngineAddress {
    /// Creates an engine-global compatibility handle.
    pub const fn new(address: u32) -> Self {
        Self(address)
    }

    /// Returns the original global address for source mapping and adapters.
    pub const fn address(self) -> u32 {
        self.0
    }
}

/// Word address inside a native frame allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameAddress {
    /// Allocation containing the word.
    pub frame: FrameId,
    /// Zero-based word index.
    pub word: u32,
}

/// Address of a field inside a native object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectAddress {
    /// Object containing the field.
    pub object: ObjectId,
    /// Byte offset inside the object.
    pub offset: u32,
}

/// Defined object word, with guest pointers replaced by native handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectValue {
    /// Raw 32-bit bits, including a null link written as zero.
    Word(u32),
    /// DPSX construction record.
    Record(RecordId),
    /// Object link.
    Object(ObjectId),
    /// Engine-global compatibility address.
    Engine(EngineAddress),
    /// Pointer to an object field.
    ObjectAddress(ObjectAddress),
    /// Pointer to a script-frame word.
    Frame(FrameAddress),
}

/// Sparse object state. Wider writes invalidate overlapping narrower writes and vice versa.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectState {
    words: BTreeMap<u32, ObjectValue>,
    halfwords: BTreeMap<u32, u16>,
    bytes: BTreeMap<u32, u8>,
}

impl ObjectState {
    /// Returns the defined word at exactly `offset`, or `None` if no word write defines it.
    pub fn word(&self, offset: u32) -> Option<ObjectValue> {
        self.words.get(&offset).copied()
    }

    /// Returns the defined halfword at exactly `offset`.
    pub fn halfword(&self, offset: u32) -> Option<u16> {
        self.halfwords.get(&offset).copied()
    }

    /// Returns the defined byte at exactly `offset`.
    pub fn byte(&self, offset: u32) -> Option<u8> {
        self.bytes.get(&offset).copied()
    }

    /// Defines one aligned word, preserving the original write width.
    pub fn define_word(&mut self, offset: u32, value: ObjectValue) -> Result<(), FactoryError> {
        if !offset.is_multiple_of(4) {
            return Err(FactoryError::UnalignedField { offset, width: 4 });
        }
        let end = offset
            .checked_add(4)
            .ok_or(FactoryError::FieldOffsetOverflow)?;
        self.halfwords.remove(&offset);
        self.halfwords.remove(&(offset + 2));
        self.bytes.retain(|at, _| *at < offset || *at >= end);
        self.words.insert(offset, value);
        Ok(())
    }

    /// Defines one aligned halfword, preserving the original write width.
    pub fn define_halfword(&mut self, offset: u32, value: u16) -> Result<(), FactoryError> {
        if !offset.is_multiple_of(2) {
            return Err(FactoryError::UnalignedField { offset, width: 2 });
        }
        let end = offset
            .checked_add(2)
            .ok_or(FactoryError::FieldOffsetOverflow)?;
        self.words.remove(&(offset & !3));
        self.bytes.retain(|at, _| *at < offset || *at >= end);
        self.halfwords.insert(offset, value);
        Ok(())
    }

    /// Defines one byte, preserving the original write width.
    pub fn define_byte(&mut self, offset: u32, value: u8) {
        self.words.remove(&(offset & !3));
        self.halfwords.remove(&(offset & !1));
        self.bytes.insert(offset, value);
    }
}

/// Initial native storage entry. Free-list links belong to the entry, not to a copied RAM image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ObjectEntry {
    /// Unused object record and its original free-list successor.
    Free {
        /// Next free record, or `None` at the tail.
        next: Option<ObjectId>,
    },
    /// Live object with explicitly defined fields.
    Live(ObjectState),
}

/// Zero-filled native script-frame allocation produced by the `fn_00048584` boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    words: Vec<i32>,
}

impl Frame {
    /// Number of allocated words.
    pub fn len(&self) -> usize {
        self.words.len()
    }

    /// Whether the allocation has zero words.
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    /// Reads one word if `index` is inside the allocation.
    pub fn word(&self, index: u32) -> Option<i32> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.words.get(index).copied())
    }
}

/// Explicit values of the globals read at `0x0003986C..0x000398D8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConstructorGlobals {
    /// Whether `[0x000803EC]` is nonzero.
    pub word_803ec_nonzero: bool,
    /// Bytes `[0x000803E0..0x000803E3]`.
    pub bytes_803e0: [u8; 3],
}

/// Proven D9 inputs of `fn_00039618`; field names retain offsets where semantics are unknown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConstructionRequest {
    /// Calling native object.
    pub caller: ObjectId,
    /// Record popped by D9 and stored at object `+0`.
    pub record: RecordId,
    /// Temporary halfword `+0x14`; only the reached value one is supported.
    pub variant: u16,
    /// Temporary word `+0x18`; reached D9 supplies zero.
    pub word_18: u32,
    /// Temporary word `+4`: number of caller stack operands.
    pub operand_count: u32,
    /// Low byte of temporary word `+8`: number of event slots.
    pub event_count: u8,
    /// Temporary word `+0x10`: extra words after the ordinary frame.
    pub extra_frame_words: u32,
    /// Original `a3`: local words before the value stack.
    pub frame_base_words: u32,
    /// Temporary bytes `+0x16` and `+0x17`.
    pub bytes_16_17: [u8; 2],
    /// Original caller stack argument at `[sp+0x10]`.
    pub stack_argument: u32,
    /// Explicit globals read by the common initializer.
    pub globals: ConstructorGlobals,
}

/// Successful construction result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Created {
    /// Fully constructed and linked native object.
    pub object: ObjectId,
    /// Its zero-initialized script frame.
    pub frame: FrameId,
    /// Number of operands consumed at `0x00039A30..0x00039A50`.
    pub consumed_operands: u32,
}

/// Original return paths of the supported variant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Construction {
    /// Nonzero object return after list insertion.
    Created(Created),
    /// Zero return after `fn_000395D4` consumed the requested operands.
    Exhausted {
        /// Number of operands consumed by the exhaustion helper.
        consumed_operands: u32,
    },
}

/// Observable phase transitions, in original order. Field writes are inspected through object state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactoryEffect {
    /// A free record was selected.
    ObjectReused(ObjectId),
    /// `[0x0007F430]` was incremented before the free head changed.
    ActiveCountIncremented(u32),
    /// `[0x0007DCBC]` advanced to the next free record.
    FreeHeadAdvanced(Option<ObjectId>),
    /// Caller `+0xDC` received the new object at `0x00039788`.
    CallerDcLinked(ObjectId),
    /// Native allocation and zero-fill completed for `fn_00048584`.
    FrameAllocated {
        /// New frame handle.
        frame: FrameId,
        /// Allocation size in words.
        words: usize,
    },
    /// Native allocation could not satisfy the request; operands remain untouched.
    FrameAllocationFailed {
        /// Partially initialized object, not a completed return value.
        object: ObjectId,
        /// Required words.
        needed: usize,
        /// Remaining words.
        remaining: usize,
    },
    /// Constructor or exhaustion helper consumed stack words.
    OperandsConsumed(u32),
    /// `fn_00040970` copied position and angles to their home fields.
    HomeCopied,
    /// `fn_00039490` rebuilt the matrix and copied the draw position.
    MatrixUpdated,
    /// The variant-one insertion after the caller completed.
    ObjectLinked(ObjectId),
    /// The zero-return exhaustion path completed.
    Exhausted,
}

/// Typed host validation, unsupported branch, or explicit allocation frontier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactoryError {
    /// Object field offset does not have the required alignment.
    UnalignedField {
        /// Requested byte offset.
        offset: u32,
        /// Required width in bytes.
        width: u32,
    },
    /// Object field range overflowed.
    FieldOffsetOverflow,
    /// Initial native storage violates its free-list or count invariant.
    InvalidStorage(&'static str),
    /// Caller does not identify a live object.
    InvalidCaller(ObjectId),
    /// A required caller field was not defined by the adapter.
    MissingCallerField(u32),
    /// Caller link is not a null word or typed object handle.
    InvalidCallerLink(u32),
    /// Record offset cannot supply even its first word in the provided DPSX bytes.
    InvalidRecord {
        /// Requested record offset.
        offset: u32,
        /// Available DPSX length.
        len: usize,
    },
    /// Only D9 variant one with zero temporary `+0x18` is ported.
    UnsupportedVariant {
        /// Temporary variant halfword.
        variant: u16,
        /// Temporary word `+0x18`.
        word_18: u32,
    },
    /// Fewer raw words remain than the constructor will consume.
    MissingOperands {
        /// Required words.
        needed: u32,
        /// Available words.
        available: usize,
    },
    /// Operand destinations would precede the native frame allocation.
    OperandCountExceedsFrame {
        /// Requested operand count.
        operands: u32,
        /// Local words before the value stack.
        frame_base_words: u32,
    },
    /// Frame size or native index arithmetic overflowed.
    SizeOverflow,
    /// Explicit limit or host reservation failed after the original pre-allocation effects.
    FrameExhausted {
        /// Partially initialized object, not a completed return value.
        object: ObjectId,
        /// Required words.
        needed: usize,
        /// Remaining words.
        remaining: usize,
    },
    /// `fn_00013ED4` could not read its original sine table.
    Matrix(WorldError),
    /// Native storage changed inconsistently during construction.
    Internal(&'static str),
}

impl fmt::Display for FactoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnalignedField { offset, width } => {
                write!(f, "object field {offset:#x} is not aligned to {width}")
            }
            Self::FieldOffsetOverflow => write!(f, "object field offset overflow"),
            Self::InvalidStorage(what) => write!(f, "invalid factory storage: {what}"),
            Self::InvalidCaller(object) => write!(f, "caller {} is not live", object.index()),
            Self::MissingCallerField(offset) => write!(f, "caller field {offset:#x} is undefined"),
            Self::InvalidCallerLink(offset) => write!(f, "caller link {offset:#x} is not typed"),
            Self::InvalidRecord { offset, len } => {
                write!(f, "record {offset:#x} is outside DPSX length {len:#x}")
            }
            Self::UnsupportedVariant { variant, word_18 } => write!(
                f,
                "unsupported constructor variant {variant} with temporary+0x18={word_18:#x}"
            ),
            Self::MissingOperands { needed, available } => write!(
                f,
                "constructor needs {needed} operands, only {available} are available"
            ),
            Self::OperandCountExceedsFrame {
                operands,
                frame_base_words,
            } => write!(
                f,
                "{operands} operands exceed {frame_base_words} frame-base words"
            ),
            Self::SizeOverflow => write!(f, "constructor size overflow"),
            Self::FrameExhausted {
                object,
                needed,
                remaining,
            } => write!(
                f,
                "frame allocation for partial object {} needs {needed} words, {remaining} remain",
                object.index()
            ),
            Self::Matrix(error) => write!(f, "constructor matrix: {error}"),
            Self::Internal(what) => write!(f, "factory internal error: {what}"),
        }
    }
}

impl std::error::Error for FactoryError {}

impl From<WorldError> for FactoryError {
    fn from(error: WorldError) -> Self {
        Self::Matrix(error)
    }
}

/// Native object/frame storage and the original primary free-list inputs.
#[derive(Clone, Debug)]
pub struct ObjectFactory {
    objects: Vec<ObjectEntry>,
    frames: Vec<Frame>,
    free_head: Option<ObjectId>,
    active_count: u32,
    object_limit: u32,
    remaining_frame_words: usize,
    last_created: Option<ObjectId>,
    effects: Vec<FactoryEffect>,
}

impl ObjectFactory {
    /// Validates explicit native storage. No guest addresses or reference object bytes are accepted.
    pub fn new(
        objects: Vec<ObjectEntry>,
        free_head: Option<ObjectId>,
        active_count: u32,
        object_limit: u32,
        frame_word_capacity: usize,
    ) -> Result<Self, FactoryError> {
        let live_count = objects
            .iter()
            .filter(|entry| matches!(entry, ObjectEntry::Live(_)))
            .count();
        if live_count != active_count as usize {
            return Err(FactoryError::InvalidStorage(
                "active count differs from live entries",
            ));
        }
        if object_limit as usize > objects.len() || active_count > object_limit {
            return Err(FactoryError::InvalidStorage("invalid object limit"));
        }
        let mut reachable = BTreeSet::new();
        let mut current = free_head;
        while let Some(object) = current {
            if !reachable.insert(object) {
                return Err(FactoryError::InvalidStorage("free-list cycle"));
            }
            let entry = objects
                .get(object.index())
                .ok_or(FactoryError::InvalidStorage(
                    "free-list index outside storage",
                ))?;
            let ObjectEntry::Free { next } = entry else {
                return Err(FactoryError::InvalidStorage("free-list entry is live"));
            };
            current = *next;
        }
        let free_count = objects
            .iter()
            .filter(|entry| matches!(entry, ObjectEntry::Free { .. }))
            .count();
        if reachable.len() != free_count {
            return Err(FactoryError::InvalidStorage(
                "not every free entry is reachable",
            ));
        }
        Ok(Self {
            objects,
            frames: Vec::new(),
            free_head,
            active_count,
            object_limit,
            remaining_frame_words: frame_word_capacity,
            last_created: None,
            effects: Vec::new(),
        })
    }

    /// Current primary free-list head.
    pub const fn free_head(&self) -> Option<ObjectId> {
        self.free_head
    }

    /// Current original active-count word.
    pub const fn active_count(&self) -> u32 {
        self.active_count
    }

    /// Last object linked by the supported variant (`[0x0007E46C]`).
    pub const fn last_created(&self) -> Option<ObjectId> {
        self.last_created
    }

    /// Remaining explicit native frame-word capacity.
    pub const fn remaining_frame_words(&self) -> usize {
        self.remaining_frame_words
    }

    /// Ordered phase transitions since factory creation.
    pub fn effects(&self) -> &[FactoryEffect] {
        &self.effects
    }

    /// Defined state of a live or partially constructed object.
    pub fn object(&self, object: ObjectId) -> Option<&ObjectState> {
        match self.objects.get(object.index()) {
            Some(ObjectEntry::Live(state)) => Some(state),
            _ => None,
        }
    }

    /// Native frame by handle.
    pub fn frame(&self, frame: FrameId) -> Option<&Frame> {
        self.frames.get(frame.index())
    }

    fn object_mut(&mut self, object: ObjectId) -> Result<&mut ObjectState, FactoryError> {
        match self.objects.get_mut(object.index()) {
            Some(ObjectEntry::Live(state)) => Ok(state),
            _ => Err(FactoryError::Internal("object is not live")),
        }
    }

    fn caller(&self, object: ObjectId) -> Result<&ObjectState, FactoryError> {
        self.object(object)
            .ok_or(FactoryError::InvalidCaller(object))
    }

    fn required_caller_value(
        &self,
        caller: ObjectId,
        offset: u32,
    ) -> Result<ObjectValue, FactoryError> {
        self.caller(caller)?
            .word(offset)
            .ok_or(FactoryError::MissingCallerField(offset))
    }

    fn caller_link(&self, caller: ObjectId, offset: u32) -> Result<Option<ObjectId>, FactoryError> {
        match self.required_caller_value(caller, offset)? {
            ObjectValue::Word(0) => Ok(None),
            ObjectValue::Object(object) => Ok(Some(object)),
            _ => Err(FactoryError::InvalidCallerLink(offset)),
        }
    }

    fn raw_words(values: &[ObjectValue]) -> Result<[i32; 8], FactoryError> {
        let mut output = [0i32; 8];
        for (destination, value) in output.iter_mut().zip(values.iter()) {
            let ObjectValue::Word(word) = value else {
                return Err(FactoryError::Internal("transform is not raw words"));
            };
            *destination = *word as i32;
        }
        Ok(output)
    }

    fn copy_word(
        &mut self,
        object: ObjectId,
        offset: u32,
        value: ObjectValue,
    ) -> Result<(), FactoryError> {
        self.object_mut(object)?.define_word(offset, value)
    }

    fn copy_halfword(
        &mut self,
        object: ObjectId,
        offset: u32,
        value: u16,
    ) -> Result<(), FactoryError> {
        self.object_mut(object)?.define_halfword(offset, value)
    }

    fn copy_byte(&mut self, object: ObjectId, offset: u32, value: u8) -> Result<(), FactoryError> {
        self.object_mut(object)?.define_byte(offset, value);
        Ok(())
    }

    fn consume_operands(stack: &mut Vec<i32>, count: u32) -> Result<(), FactoryError> {
        for _ in 0..count {
            stack
                .pop()
                .ok_or(FactoryError::Internal("validated stack underflow"))?;
        }
        Ok(())
    }

    /// Executes the reached variant-one constructor, including its caller-stack phase.
    ///
    /// `stack` is deepest-first and has the D9 record already removed. Invalid inputs are rejected
    /// before original side effects. Exhaustion consumes operands and returns no object. Native frame
    /// exhaustion stops at `fn_00048584` with earlier effects intact and operands still on the stack.
    pub fn construct(
        &mut self,
        executable: &Executable,
        dpsx: &[u8],
        request: &ConstructionRequest,
        stack: &mut Vec<i32>,
    ) -> Result<Construction, FactoryError> {
        if request.variant != 1 || request.word_18 != 0 {
            return Err(FactoryError::UnsupportedVariant {
                variant: request.variant,
                word_18: request.word_18,
            });
        }
        let record_end =
            request
                .record
                .offset()
                .checked_add(4)
                .ok_or(FactoryError::InvalidRecord {
                    offset: request.record.offset(),
                    len: dpsx.len(),
                })?;
        if record_end as usize > dpsx.len() {
            return Err(FactoryError::InvalidRecord {
                offset: request.record.offset(),
                len: dpsx.len(),
            });
        }
        if request.operand_count > request.frame_base_words {
            return Err(FactoryError::OperandCountExceedsFrame {
                operands: request.operand_count,
                frame_base_words: request.frame_base_words,
            });
        }
        if stack.len() < request.operand_count as usize {
            return Err(FactoryError::MissingOperands {
                needed: request.operand_count,
                available: stack.len(),
            });
        }
        let base_words = request.frame_base_words as usize;
        let event_words = (request.event_count as usize)
            .checked_mul(4)
            .ok_or(FactoryError::SizeOverflow)?;
        let ordinary_words = base_words
            .checked_add(20)
            .and_then(|words| words.checked_add(event_words))
            .ok_or(FactoryError::SizeOverflow)?;
        let frame_words = ordinary_words
            .checked_add((request.extra_frame_words & 0x3FFF_FFFF) as usize)
            .ok_or(FactoryError::SizeOverflow)?;

        // 0x39720..0x39748 returns through fn_000395D4 before any caller field is read.
        // The handle must still identify a live caller, but its otherwise unused fields may be missing.
        self.caller(request.caller)?;
        if self.active_count >= self.object_limit || self.free_head.is_none() {
            Self::consume_operands(stack, request.operand_count)?;
            self.effects
                .push(FactoryEffect::OperandsConsumed(request.operand_count));
            self.effects.push(FactoryEffect::Exhausted);
            return Ok(Construction::Exhausted {
                consumed_operands: request.operand_count,
            });
        }

        let caller = self.caller(request.caller)?;
        let caller_a0 = caller
            .word(0xA0)
            .ok_or(FactoryError::MissingCallerField(0xA0))?;
        let ObjectValue::Word(caller_a0) = caller_a0 else {
            return Err(FactoryError::InvalidCallerLink(0xA0));
        };
        let caller_next = self.caller_link(request.caller, 0xC)?;
        if let Some(next) = caller_next {
            self.caller(next)?;
        }
        let mut caller_values = BTreeMap::new();
        for offset in [
            0x14, 0x18, 0x1C, 0x24, 0x28, 0x2C, 0x30, 0x34, 0x38, 0x3C, 0x40,
        ] {
            caller_values.insert(offset, self.required_caller_value(request.caller, offset)?);
        }

        let object = self
            .free_head
            .ok_or(FactoryError::Internal("free head disappeared"))?;
        let next_free = match self.objects.get(object.index()) {
            Some(ObjectEntry::Free { next }) => *next,
            _ => return Err(FactoryError::Internal("free head is not free")),
        };
        self.objects
            .get_mut(object.index())
            .ok_or(FactoryError::Internal("new object outside storage"))?
            .clone_from(&ObjectEntry::Live(ObjectState::default()));
        self.effects.push(FactoryEffect::ObjectReused(object));
        self.active_count = self
            .active_count
            .checked_add(1)
            .ok_or(FactoryError::SizeOverflow)?;
        self.effects
            .push(FactoryEffect::ActiveCountIncremented(self.active_count));
        self.free_head = next_free;
        self.effects
            .push(FactoryEffect::FreeHeadAdvanced(next_free));

        if caller_a0 & 0x0002_0000 == 0 {
            self.copy_word(request.caller, 0xDC, ObjectValue::Object(object))?;
            self.effects.push(FactoryEffect::CallerDcLinked(object));
        }
        self.copy_word(object, 0, ObjectValue::Record(request.record))?;
        self.copy_word(
            object,
            0x20,
            ObjectValue::Engine(EngineAddress::new(0x0007_DCC8)),
        )?;
        self.copy_word(
            object,
            0xE4,
            ObjectValue::ObjectAddress(ObjectAddress {
                object,
                offset: 0xE8,
            }),
        )?;
        self.copy_halfword(object, 0xEE, 0)?;
        self.copy_halfword(object, 0xF4, 0xFFFE)?;
        self.copy_word(object, 0xF8, ObjectValue::Word(0x1000))?;
        self.copy_halfword(object, 0x10E, 0)?;
        self.copy_word(object, 0x110, ObjectValue::Word(0x400))?;
        self.copy_byte(object, 0x106, 0)?;
        for offset in [0x120, 0x11E, 0x11C] {
            self.copy_halfword(object, offset, 0)?;
        }
        self.copy_halfword(object, 0x122, 0x400)?;
        self.copy_word(object, 0x15C, ObjectValue::Word(0))?;
        self.copy_word(object, 0x14C, ObjectValue::Word(0x1000))?;
        for offset in [0x9C, 0xA0, 0xE0, 0xDC, 0xA4, 0x160, 0x164, 0x168] {
            self.copy_word(object, offset, ObjectValue::Word(0))?;
        }
        for offset in [0x152, 0x116] {
            self.copy_halfword(object, offset, 0)?;
        }
        self.copy_word(
            object,
            0xD8,
            if request.stack_argument != 0 {
                ObjectValue::Object(request.caller)
            } else {
                ObjectValue::Word(0)
            },
        )?;
        self.copy_byte(object, 0x157, 0xFF)?;
        self.copy_byte(object, 0x156, 0xFF)?;
        self.copy_byte(object, 0x154, 0)?;
        self.copy_word(object, 0x134, ObjectValue::Word(0x1000))?;
        for offset in [0xD4, 0xD2, 0xD0] {
            self.copy_halfword(object, offset, 0x1000)?;
        }
        self.copy_word(object, 0xCC, ObjectValue::Word(0))?;
        self.copy_word(object, 0x138, ObjectValue::Word(0))?;
        self.copy_halfword(object, 0x140, 0x1000)?;
        self.copy_word(object, 0x144, ObjectValue::Word(0))?;
        self.copy_word(
            object,
            0x148,
            caller_values
                .get(&0x1C)
                .copied()
                .ok_or(FactoryError::Internal("caller+0x1C missing"))?,
        )?;
        if request.globals.word_803ec_nonzero {
            for (index, value) in request
                .globals
                .bytes_803e0
                .iter()
                .take(2)
                .copied()
                .enumerate()
            {
                let index = u32::try_from(index).map_err(|_| FactoryError::SizeOverflow)?;
                self.copy_byte(object, 0x158 + index, value)?;
            }
            self.copy_byte(object, 0x15B, 1)?;
            self.copy_byte(
                object,
                0x15A,
                request.globals.bytes_803e0.get(2).copied().unwrap_or(0),
            )?;
        } else {
            self.copy_byte(object, 0x15B, 0)?;
        }
        self.copy_halfword(object, 0x130, 0)?;
        self.copy_halfword(object, 0xC2, 0)?;
        self.copy_byte(object, 0xC0, request.bytes_16_17[0])?;
        self.copy_word(object, 0xB0, ObjectValue::Word(0x1000))?;
        self.copy_word(object, 0xB4, ObjectValue::Word(0x8000))?;
        self.copy_word(object, 0xB8, ObjectValue::Word(0))?;
        self.copy_word(object, 0xBC, ObjectValue::Word(0))?;
        self.copy_byte(object, 0xC1, request.bytes_16_17[1])?;
        self.copy_byte(object, 0xAE, request.event_count)?;

        if frame_words > self.remaining_frame_words {
            self.effects.push(FactoryEffect::FrameAllocationFailed {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
            return Err(FactoryError::FrameExhausted {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
        }
        if self.frames.try_reserve(1).is_err() {
            self.effects.push(FactoryEffect::FrameAllocationFailed {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
            return Err(FactoryError::FrameExhausted {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
        }
        let mut words = Vec::new();
        if words.try_reserve_exact(frame_words).is_err() {
            self.effects.push(FactoryEffect::FrameAllocationFailed {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
            return Err(FactoryError::FrameExhausted {
                object,
                needed: frame_words,
                remaining: self.remaining_frame_words,
            });
        }
        words.resize(frame_words, 0);
        let frame = FrameId(self.frames.len());
        self.frames.push(Frame { words });
        self.remaining_frame_words -= frame_words;
        self.effects.push(FactoryEffect::FrameAllocated {
            frame,
            words: frame_words,
        });
        let base = FrameAddress { frame, word: 0 };
        self.copy_word(object, 8, ObjectValue::Frame(base))?;
        if request.extra_frame_words != 0 {
            let word = u32::try_from(ordinary_words).map_err(|_| FactoryError::SizeOverflow)?;
            self.copy_word(
                object,
                0x118,
                ObjectValue::Frame(FrameAddress { frame, word }),
            )?;
        } else {
            self.copy_word(object, 0x118, ObjectValue::Word(0))?;
        }
        let stack_word = u32::try_from(base_words).map_err(|_| FactoryError::SizeOverflow)?;
        self.copy_word(
            object,
            4,
            ObjectValue::Frame(FrameAddress {
                frame,
                word: stack_word,
            }),
        )?;
        let events_word = u32::try_from(
            base_words
                .checked_add(20)
                .ok_or(FactoryError::SizeOverflow)?,
        )
        .map_err(|_| FactoryError::SizeOverflow)?;
        self.copy_word(
            object,
            0xA8,
            ObjectValue::Frame(FrameAddress {
                frame,
                word: events_word,
            }),
        )?;

        for index in 0..request.operand_count {
            let value = stack
                .pop()
                .ok_or(FactoryError::Internal("validated stack underflow"))?;
            let destination = request
                .operand_count
                .checked_sub(index + 1)
                .ok_or(FactoryError::Internal("operand destination underflow"))?;
            let native_index =
                usize::try_from(destination).map_err(|_| FactoryError::SizeOverflow)?;
            let slot = self
                .frames
                .get_mut(frame.index())
                .and_then(|frame| frame.words.get_mut(native_index))
                .ok_or(FactoryError::Internal("operand destination outside frame"))?;
            *slot = value;
        }
        self.effects
            .push(FactoryEffect::OperandsConsumed(request.operand_count));

        for offset in [0x14, 0x18, 0x1C] {
            self.copy_word(
                object,
                offset,
                caller_values
                    .get(&offset)
                    .copied()
                    .ok_or(FactoryError::Internal("caller scalar missing"))?,
            )?;
        }
        let transform_offsets = [0x24, 0x28, 0x2C, 0x30, 0x34, 0x38, 0x3C, 0x40];
        let mut transform_values = Vec::new();
        for offset in transform_offsets {
            let value = caller_values
                .get(&offset)
                .copied()
                .ok_or(FactoryError::Internal("caller transform missing"))?;
            transform_values.push(value);
            self.copy_word(object, offset, value)?;
            self.copy_word(object, offset + 0x20, value)?;
        }
        let transform = Self::raw_words(&transform_values)?;
        let [
            angle_x,
            angle_y,
            angle_z,
            _,
            position_x,
            position_y,
            position_z,
            _,
        ] = transform;
        for (from, to) in [
            (position_x, 0x90),
            (position_y, 0x94),
            (position_z, 0x98),
            (angle_x, 0x84),
            (angle_y, 0x88),
            (angle_z, 0x8C),
        ] {
            self.copy_word(object, to, ObjectValue::Word(from as u32))?;
        }
        self.effects.push(FactoryEffect::HomeCopied);
        self.copy_halfword(object, 0xAC, 0)?;

        let matrix = draw::rotation_matrix(executable, [angle_x, angle_y, angle_z])?;
        for (index, value) in matrix.iter().copied().enumerate() {
            let index = u32::try_from(index).map_err(|_| FactoryError::SizeOverflow)?;
            self.copy_halfword(object, 0x64 + 2 * index, value as u16)?;
        }
        for (offset, value) in [(0x78, position_x), (0x7C, position_y), (0x80, position_z)] {
            self.copy_word(object, offset, ObjectValue::Word(value as u32))?;
        }
        self.effects.push(FactoryEffect::MatrixUpdated);

        self.copy_word(object, 0x10, ObjectValue::Object(request.caller))?;
        self.copy_word(
            object,
            0xC,
            caller_next.map_or(ObjectValue::Word(0), ObjectValue::Object),
        )?;
        if let Some(next) = caller_next {
            self.copy_word(next, 0x10, ObjectValue::Object(object))?;
        }
        self.last_created = Some(object);
        self.copy_word(request.caller, 0xC, ObjectValue::Object(object))?;
        self.effects.push(FactoryEffect::ObjectLinked(object));
        Ok(Construction::Created(Created {
            object,
            frame,
            consumed_operands: request.operand_count,
        }))
    }
}
