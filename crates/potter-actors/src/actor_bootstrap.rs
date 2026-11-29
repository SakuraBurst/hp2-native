//! Initial Burrow object construction before the first script fetch.
//!
//! The initial creator is the resource-loader call `0x0003BF50 -> fn_00039618`, not the earlier
//! halfword write at `0x00017514`. The reached record at `DPSX+0xB96A0` supplies 23 operands, 56
//! frame-base words and nine event slots. Pointer fields are resolved through the original DPSX
//! relocation map. This ordinary constructor variant writes the record's relocated script anchor
//! to `obj+0`; the D9 variant's separate service position is not used for the initial NPC.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use hp2_potter_static_world::dpsx::DpsxWorld;
use hp2_potter_static_world::{Executable, WorldError, draw};

use crate::actor_init::{
    self, DpsxOffset, EventSlot, FloorOutcome, InitInputs, InitPrefix, LevelInitInputs,
    NativeInitInputs, ObjectState, ScriptResource, Value,
};
use crate::initial_objects::FrameError;

/// DPSX offset of the record used to create the first Burrow NPC.
pub const BURROW_CREATION_RECORD: u32 = 0x000B_96A0;
/// DPSX offset of the 23 initial operand words, after the original `+0x20` relocation.
pub const BURROW_INITIAL_OPERANDS: u32 = 0x000B_1AAC;

/// Read-only original DPSX bytes and their loader-established relocation targets.
#[derive(Clone, Copy, Debug)]
pub struct Resource<'a> {
    bytes: &'a [u8],
    relocations: &'a BTreeMap<u32, Option<u32>>,
    world_header_bytes: &'a [u8],
}

impl<'a> Resource<'a> {
    /// Uses original resource bytes, its world header and relocations produced by
    /// [`DpsxWorld::parse`].
    pub fn new(bytes: &'a [u8], parsed: &'a DpsxWorld) -> Self {
        Self {
            bytes,
            relocations: &parsed.relocations,
            world_header_bytes: &parsed.world_header_bytes,
        }
    }

    /// Primary object capacity read by `fn_0003BFA0` and `fn_00039618` from header `+8`.
    pub fn primary_object_capacity(self) -> Result<u16, BootstrapError> {
        let bytes = self
            .world_header_bytes
            .get(8..10)
            .ok_or(BootstrapError::WorldHeader { offset: 8 })?;
        let mut half = [0u8; 2];
        for (destination, source) in half.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(u16::from_le_bytes(half))
    }

    fn word(self, offset: u32) -> Result<u32, BootstrapError> {
        let at = usize::try_from(offset).map_err(|_| BootstrapError::Resource { offset })?;
        let end = at
            .checked_add(4)
            .ok_or(BootstrapError::Resource { offset })?;
        let bytes = self
            .bytes
            .get(at..end)
            .ok_or(BootstrapError::Resource { offset })?;
        let mut word = [0u8; 4];
        for (destination, source) in word.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(u32::from_le_bytes(word))
    }

    fn half(self, offset: u32) -> Result<i16, BootstrapError> {
        let at = usize::try_from(offset).map_err(|_| BootstrapError::Resource { offset })?;
        let end = at
            .checked_add(2)
            .ok_or(BootstrapError::Resource { offset })?;
        let bytes = self
            .bytes
            .get(at..end)
            .ok_or(BootstrapError::Resource { offset })?;
        let mut half = [0u8; 2];
        for (destination, source) in half.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(i16::from_le_bytes(half))
    }

    fn byte(self, offset: u32) -> Result<u8, BootstrapError> {
        let at = usize::try_from(offset).map_err(|_| BootstrapError::Resource { offset })?;
        self.bytes
            .get(at)
            .copied()
            .ok_or(BootstrapError::Resource { offset })
    }

    fn relocation(self, offset: u32) -> Result<Option<DpsxOffset>, BootstrapError> {
        self.relocations
            .get(&offset)
            .copied()
            .map(|target| target.map(DpsxOffset))
            .ok_or(BootstrapError::MissingRelocation { offset })
    }

    /// Decodes the exact 64-byte record shape consumed by `fn_0003BE18` and `fn_00039618`.
    pub fn creation_record(self, offset: u32) -> Result<CreationRecord, BootstrapError> {
        let end = offset
            .checked_add(0x40)
            .ok_or(BootstrapError::Resource { offset })?;
        if end as usize > self.bytes.len() {
            return Err(BootstrapError::Resource { offset });
        }
        let field = |index: u32| self.word(offset + index * 4);
        let operand_count = field(7)?;
        // 3BF44 loads the low halfword. The adjacent halfword selects the pool at 3966C.
        let frame_base_words = u32::from(self.half(offset + 0x24)? as u16);
        let event_count = self.byte(offset + 0x28)?;
        let extra_frame_words = field(12)? & 0x3FFF_FFFF;
        if self.half(offset + 0x26)? != 0 {
            return Err(BootstrapError::UnsupportedObjectPool { offset });
        }
        if operand_count > frame_base_words {
            return Err(BootstrapError::OperandCountExceedsFrame {
                operands: operand_count,
                frame_base_words,
            });
        }
        let operand_source = if operand_count == 0 {
            None
        } else {
            self.relocation(offset + 0x20)?
                .ok_or(BootstrapError::MissingOperandSource {
                    offset: offset + 0x20,
                })?
                .into()
        };
        let mut operands = Vec::with_capacity(operand_count as usize);
        if let Some(DpsxOffset(source)) = operand_source {
            for index in 0..operand_count {
                let at = source
                    .checked_add(index.checked_mul(4).ok_or(BootstrapError::SizeOverflow)?)
                    .ok_or(BootstrapError::SizeOverflow)?;
                operands.push(Value::Int(self.word(at)? as i32));
            }
        }
        let ordinary_words = (frame_base_words as usize)
            .checked_add(20)
            .and_then(|words| words.checked_add((event_count as usize) * 4))
            .ok_or(BootstrapError::SizeOverflow)?;
        let allocated_words = ordinary_words
            .checked_add(extra_frame_words as usize)
            .ok_or(BootstrapError::SizeOverflow)?;
        Ok(CreationRecord {
            offset,
            angles: [
                i32::from(self.half(offset)?) << 12,
                i32::from(self.half(offset + 2)?) << 12,
                i32::from(self.half(offset + 4)?) << 12,
            ],
            position: [field(2)? as i32, field(3)? as i32, field(4)? as i32],
            word_40: field(5)? as i32,
            script_anchor: self.relocation(offset + 0x18)?.ok_or(
                BootstrapError::MissingScriptAnchor {
                    offset: offset + 0x18,
                },
            )?,
            operand_count,
            operands,
            frame_base_words,
            event_count,
            extra_frame_words,
            allocated_words,
            first_path: self.relocation(offset + 0x34)?,
            second_path: self.relocation(offset + 0x38)?,
            flags_3c: self.half(offset + 0x3C)? as u16,
            bytes_16_17: [self.byte(offset + 0x3E)?, self.byte(offset + 0x3F)?],
        })
    }
}

/// Resource-derived constructor inputs; unknown words are not assigned semantics.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CreationRecord {
    /// DPSX offset of the 64-byte record.
    pub offset: u32,
    /// Three original 20.12 angles from the signed halfwords at `+0`, `+2`, `+4`.
    pub angles: [i32; 3],
    /// Position copied from words `+8..+0x14`.
    pub position: [i32; 3],
    /// Fourth position-area word at `+0x14`.
    pub word_40: i32,
    /// Relocated script anchor at `+0x18`; it is not yet the constructor's `obj+0` value.
    pub script_anchor: DpsxOffset,
    /// Number of caller operands at `+0x1C`.
    pub operand_count: u32,
    /// Operand words in final local order, after the original copy loop.
    pub operands: Vec<Value>,
    /// Original `a3`: local words before the value stack.
    pub frame_base_words: u32,
    /// Low byte of `+0x28`: event-slot count.
    pub event_count: u8,
    /// Extra allocation words from `+0x30`, with the original 30-bit mask.
    pub extra_frame_words: u32,
    /// Total `fn_00048584` allocation size in words.
    pub allocated_words: usize,
    /// First/current path record after `+0x34` relocation.
    pub first_path: Option<DpsxOffset>,
    /// Last path record after the original `+0x38` chain walk.
    pub second_path: Option<DpsxOffset>,
    /// Original halfword at `+0x3C`; mask `0x0004` sets object `+0xA0` mask `0x0080_0000`.
    pub flags_3c: u16,
    /// Bytes stored to object `+0xC0/+0xC1`.
    pub bytes_16_17: [u8; 2],
}

/// Native object-table index, never a guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, hp2_checkpoint::Snapshot)]
pub struct ObjectId(
    /// Zero-based index in native object storage.
    pub usize,
);

/// Native frame-allocation index, never a guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, hp2_checkpoint::Snapshot)]
pub struct FrameId(
    /// Zero-based index in native frame storage.
    pub usize,
);

/// Primary object free-list state at the creator call.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct ObjectPool {
    free: VecDeque<ObjectId>,
    active: Vec<ObjectId>,
    active_count: u32,
    object_limit: u32,
}

impl ObjectPool {
    /// Creates a free list from explicit reaching history with no active objects.
    pub fn new(free: Vec<ObjectId>, object_limit: u32) -> Self {
        Self {
            free: free.into(),
            active: Vec::new(),
            active_count: 0,
            object_limit,
        }
    }

    /// Rebuilds the initial primary pool from `fn_0003BFA0`: every entry is pushed at the head in
    /// increasing table order, so allocation proceeds from the last entry to the first.
    pub fn reset(resource: Resource<'_>) -> Result<Self, BootstrapError> {
        let capacity = resource.primary_object_capacity()?;
        let free = (0..capacity)
            .rev()
            .map(|index| ObjectId(usize::from(index)))
            .collect();
        Ok(Self::new(free, u32::from(capacity)))
    }

    /// Original primary capacity from world-header halfword `+8`.
    pub const fn object_limit(&self) -> u32 {
        self.object_limit
    }

    /// Current number of live allocations, including a partially constructed object.
    pub const fn active_count(&self) -> u32 {
        self.active_count
    }

    /// Number of remaining free records.
    pub fn free_count(&self) -> usize {
        self.free.len()
    }

    /// Objects linked after successful construction, in original list order.
    pub fn active(&self) -> &[ObjectId] {
        &self.active
    }

    pub(crate) fn free_slots(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.free.iter().copied()
    }

    pub(crate) fn free_head(&self) -> Option<ObjectId> {
        self.free.front().copied()
    }

    pub(crate) fn recycle_head(&mut self, object: ObjectId) {
        self.free.push_front(object);
    }

    pub(crate) fn set_live_count(&mut self, count: u32) {
        self.active_count = count;
    }

    pub(crate) fn retire_linked(&mut self, object: ObjectId) {
        self.active.retain(|entry| *entry != object);
    }

    pub(crate) fn allocate_dynamic(
        &mut self,
        mut store: impl FnMut(u32, Option<ObjectId>, u32),
    ) -> Option<ObjectId> {
        // 3971C is signed SLT; the limit was loaded with LHU at 39714.
        if (self.active_count as i32) >= (self.object_limit as u16 as i32) {
            return None;
        }
        let object = self.free.front().copied()?;
        let next = self.free.get(1).copied();
        self.active_count = self.active_count.wrapping_add(1);
        store(0x0003_9758, None, self.active_count);
        self.free.pop_front();
        store(0x0003_9760, next, 0);
        Some(object)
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
        self.active.push(object);
    }
}

/// Bounded native frame allocator. Its initial position and capacity are explicit history inputs.
#[derive(Clone, Debug)]
pub struct FrameAllocator {
    next_word: u32,
    next_id: u32,
    remaining_words: usize,
}

impl FrameAllocator {
    /// Creates an allocator from reaching heap history, not from a checkpoint address.
    pub fn new(next_word: u32, remaining_words: usize) -> Self {
        Self {
            next_word,
            next_id: 0,
            remaining_words,
        }
    }

    /// Remaining allocation capacity in words.
    pub const fn remaining_words(&self) -> usize {
        self.remaining_words
    }

    /// Next free word offset in the native address space.
    pub const fn next_word(&self) -> u32 {
        self.next_word
    }

    fn allocate(&mut self, words: usize) -> Option<(FrameId, u32)> {
        if words > self.remaining_words {
            return None;
        }
        let id = FrameId(self.next_id as usize);
        let base = self.next_word;
        self.next_id = self.next_id.checked_add(1)?;
        self.next_word = u32::try_from(words).ok()?.checked_add(base)?;
        self.remaining_words -= words;
        Some((id, base))
    }
}

/// Script position of a newly constructed object or of the later script-entry boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ScriptPosition {
    /// Resource script anchor written by the constructor or a later first-fetch position.
    Dpsx(DpsxOffset),
}

/// Reached native object fields; unrepresented fields are not claimed to be zero.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct NativeObject {
    /// Fields shared with the conditional script-prefix component.
    pub state: ObjectState,
    /// Relocated resource script anchor or current VM position at `obj+0`.
    pub script: ScriptPosition,
    /// DPSX handle written to `obj+0x20` by native op `0xCF`; unknown before that operation.
    pub script_header: Option<DpsxOffset>,
    /// Last path record after the original chain walk.
    pub second_path: Option<DpsxOffset>,
    /// Rotation matrix rebuilt by `fn_00039490`.
    pub matrix: [i16; 9],
    /// Draw position copied by `fn_00039490`.
    pub draw_position: [i32; 3],
    /// Byte at object `+0xC0`.
    pub byte_c0: u8,
    /// Byte at object `+0xC1`.
    pub byte_c1: u8,
    /// Bytes at object `+0x158..+0x15A` when the global predicate defines them.
    pub bytes_158_15a: Option<[u8; 3]>,
    /// Boolean byte at object `+0x15B`.
    pub byte_15b: bool,
}

/// Zero-initialized native frame with copied initial locals and event slots.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct NativeFrame {
    /// Allocation handle.
    pub id: FrameId,
    /// Base word offset in the allocator's native address space.
    pub base_word: u32,
    /// `obj+4`: frame base plus `frame_base_words`.
    pub stack_word: u32,
    /// `obj+0xA8`: stack word plus 20 words.
    pub event_word: u32,
    /// Total allocation size, including any extra words.
    pub allocated_words: usize,
    /// Initial locals in original order.
    pub locals: Vec<Value>,
    /// Zeroed 16-byte event slots.
    pub event_slots: Vec<EventSlot>,
}

/// Successful creator output with its resource script anchor, before first-fetch proof.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Constructed {
    /// New native object.
    pub object: ObjectId,
    /// New native frame.
    pub frame: NativeFrame,
    /// Resource identity used for this construction.
    pub record: CreationRecord,
    /// Object fields established by the constructor.
    pub native: NativeObject,
    /// Number of operands consumed in `0x00039A30..0x00039A50`.
    pub consumed_operands: u32,
}

/// Original object-return outcomes of the supported initial variant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Construction {
    /// Nonzero object return after list insertion.
    Created(Box<Constructed>),
    /// Zero return; the exhaustion helper consumed all operands without allocating.
    Exhausted {
        /// Number of operands consumed by `fn_000395D4`.
        consumed_operands: u32,
    },
}

/// Explicit globals read by common constructor writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConstructorGlobals {
    /// Whether `[0x000803EC]` is nonzero.
    pub word_803ec_nonzero: bool,
    /// Bytes `[0x000803E0..0x000803E3]` used only when the previous predicate is true.
    pub bytes_803e0: [u8; 3],
}

/// Inputs not produced by the resource record itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConstructionInputs {
    /// Global values read by the common initializer.
    pub globals: ConstructorGlobals,
    /// Residual `obj+0x150`; the constructor does not write this halfword.
    pub residual_half_150: Option<u16>,
}

impl ConstructionInputs {
    /// Inputs after `fn_0003BFA0` clears `[0x000803EC]` at `0x0003BFCC` and before `fn_0003BE18`.
    /// The three bytes remain explicit residual state even though the cleared predicate skips them.
    pub fn after_level_reset(residual_half_150: u16, bytes_803e0: [u8; 3]) -> Self {
        Self {
            globals: ConstructorGlobals {
                word_803ec_nonzero: false,
                bytes_803e0,
            },
            residual_half_150: Some(residual_half_150),
        }
    }
}

/// Native effects of op `0xCF` at the constructor's script anchor (`fn_0004447C..0x000444A0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct HeaderFetch {
    /// Fetched op word at the script anchor.
    pub opcode: u32,
    /// The two consumed inline words. The first is not an independently executed opcode.
    pub inline_words: [u32; 2],
    /// Next VM fetch after both inline words.
    pub entry: DpsxOffset,
    /// `entry + inline_words[1]`, with the original wrapping 32-bit addition, stored at `obj+0x20`.
    pub object_20: DpsxOffset,
}

/// Constructor output after its native first-fetch operation.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ScriptReady {
    /// Construction including op `0xCF`'s object writes.
    pub constructed: Constructed,
    /// Actual first fetch and both consumed operands.
    pub first_fetch: HeaderFetch,
}

impl Constructed {
    /// Executes op `0xCF` from the constructor's resource anchor instead of accepting a prepared
    /// script entry. Any other anchor opcode remains an explicit unsupported-script error.
    pub fn enter_script(&self, resource: Resource<'_>) -> Result<ScriptReady, BootstrapError> {
        let anchor = self.record.script_anchor.0;
        let opcode = resource.word(anchor)?;
        if opcode & 0xFFFF != 0xCF {
            return Err(BootstrapError::UnsupportedScriptHeader {
                pc: anchor,
                word: opcode,
            });
        }
        let inline_words = [
            resource.word(anchor.wrapping_add(4))?,
            resource.word(anchor.wrapping_add(8))?,
        ];
        let entry = DpsxOffset(anchor.wrapping_add(12));
        let object_20 = DpsxOffset(entry.0.wrapping_add(inline_words[1]));
        let mut result = self.clone();
        result.native.script = ScriptPosition::Dpsx(entry);
        result.native.script_header = Some(object_20);
        Ok(ScriptReady {
            constructed: result,
            first_fetch: HeaderFetch {
                opcode,
                inline_words,
                entry,
                object_20,
            },
        })
    }
}

impl ScriptReady {
    /// Executes the existing conditional script prefix with explicit progress/allocator/floor inputs.
    pub fn run_script_prefix(
        &self,
        resource: Resource<'_>,
        inputs: ScriptInputs,
    ) -> Result<InitPrefix, BootstrapError> {
        self.verify_prefix_entry()?;
        let object = self.constructed.native.state.clone();
        actor_init::run(
            ScriptResource::new(resource.bytes),
            InitInputs {
                object,
                locals: self.constructed.frame.locals.clone(),
                next_owned_byte_id: inputs.next_owned_byte_id,
                next_owned_flag_id: inputs.next_owned_flag_id,
                property_89: inputs.property_89,
                property_47: inputs.property_47,
                progress_flag_210: inputs.progress_flag_210,
                owned_progress_flags: inputs.owned_progress_flags,
                floor: inputs.floor,
            },
        )
        .map_err(BootstrapError::Init)
    }

    /// Executes the prefix with direct progress reads and owned-ID effects on one level owner.
    pub fn run_script_prefix_with_level(
        &self,
        resource: Resource<'_>,
        inputs: LevelInitInputs<'_>,
    ) -> Result<InitPrefix, BootstrapError> {
        self.verify_prefix_entry()?;
        actor_init::run_with_level(ScriptResource::new(resource.bytes), inputs)
            .map_err(BootstrapError::Init)
    }
    /// Executes the prefix on a shared constructor-bound world with native floor/property contexts.
    pub fn run_script_prefix_with_native(
        &self,
        resource: Resource<'_>,
        inputs: NativeInitInputs<'_>,
    ) -> Result<InitPrefix, BootstrapError> {
        self.verify_prefix_entry()?;
        actor_init::run_with_native(ScriptResource::new(resource.bytes), inputs)
            .map_err(BootstrapError::NativeInit)
    }

    /// Executes the native prefix with actual causal history and no attach-time allocation replay.
    pub fn run_script_prefix_with_native_history(
        &self,
        resource: Resource<'_>,
        inputs: NativeInitInputs<'_>,
        history: &mut crate::progress_history::ProgressHistory,
        binding: crate::progress_history::HistoryBinding,
    ) -> Result<InitPrefix, BootstrapError> {
        self.verify_prefix_entry()?;
        actor_init::run_with_native_history(
            ScriptResource::new(resource.bytes),
            inputs,
            history,
            binding,
        )
        .map_err(BootstrapError::NativeInit)
    }

    fn verify_prefix_entry(&self) -> Result<(), BootstrapError> {
        if self.first_fetch.entry.0 != actor_init::BURROW_SCRIPT_ENTRY {
            return Err(BootstrapError::UnsupportedPrefixEntry {
                pc: self.first_fetch.entry.0,
            });
        }
        Ok(())
    }
}

/// External state still needed by the conditional script prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptInputs {
    /// Next low-half owned id before property 126.
    pub next_owned_byte_id: u16,
    /// Next high-half owned flag id before property 127.
    pub next_owned_flag_id: u16,
    /// Nonzero predicate of global property 89.
    pub property_89: bool,
    /// External property 47 written to object Y by the script.
    pub property_47: i32,
    /// Original progress flag 210.
    pub progress_flag_210: bool,
    /// Values of allocated progress flags; absence is not implicit false.
    pub owned_progress_flags: BTreeMap<i32, bool>,
    /// Result of the real floor query, or `None` for its exact typed boundary.
    pub floor: Option<FloorOutcome>,
}

/// Validation, allocation, missing-history, or existing script-prefix failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootstrapError {
    /// A checked resource access escaped the supplied DPSX bytes.
    Resource {
        /// Requested offset.
        offset: u32,
    },
    /// The parsed world header is shorter than the original primary-capacity read.
    WorldHeader {
        /// Requested header offset.
        offset: u32,
    },
    /// A pointer field has no loader-established relocation entry.
    MissingRelocation {
        /// Pointer-field offset.
        offset: u32,
    },
    /// The operand-source relocation is null or absent.
    MissingOperandSource {
        /// Pointer-field offset.
        offset: u32,
    },
    /// The script-anchor relocation is null or absent.
    MissingScriptAnchor {
        /// Pointer-field offset.
        offset: u32,
    },
    /// More initial operands are declared than local frame-base words.
    OperandCountExceedsFrame {
        /// Declared operands.
        operands: u32,
        /// Available local words.
        frame_base_words: u32,
    },
    /// The reached module supports the ordinary object pool, not the alternate pool branch.
    UnsupportedObjectPool {
        /// Record offset.
        offset: u32,
    },
    /// Checked host size arithmetic overflowed.
    SizeOverflow,
    /// Frame allocation failed after the earlier object effects.
    FrameExhausted {
        /// Partially constructed object.
        object: ObjectId,
        /// Required words.
        needed: usize,
        /// Remaining words.
        remaining: usize,
    },
    /// The shared source-frame observer rejected an actual allocation or payload stage.
    Frame(FrameError),
    /// The original rotation-matrix helper rejected its table input.
    Matrix(WorldError),
    /// The actual first-fetch result is outside the single supported actor-init prefix.
    UnsupportedPrefixEntry {
        /// Native op `0xCF` output, not a substituted fixed script address.
        pc: u32,
    },
    /// The constructor anchor is not the supported native op `0xCF` header.
    UnsupportedScriptHeader {
        /// Script-anchor PC.
        pc: u32,
        /// Actual fetched word.
        word: u32,
    },
    /// Existing conditional actor-init failure.
    Init(actor_init::InitError),
    /// Native actor-init failure with all tracked partial object/frame effects.
    NativeInit(Box<actor_init::InitFailure>),
}

impl fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resource { offset } => write!(f, "invalid DPSX read at {offset:#x}"),
            Self::WorldHeader { offset } => {
                write!(f, "invalid world-header read at {offset:#x}")
            }
            Self::MissingRelocation { offset } => {
                write!(f, "missing DPSX relocation at {offset:#x}")
            }
            Self::MissingOperandSource { offset } => {
                write!(f, "missing initial operand source at {offset:#x}")
            }
            Self::MissingScriptAnchor { offset } => {
                write!(f, "missing script anchor at {offset:#x}")
            }
            Self::OperandCountExceedsFrame {
                operands,
                frame_base_words,
            } => write!(f, "{operands} operands exceed {frame_base_words} locals"),
            Self::UnsupportedObjectPool { offset } => {
                write!(
                    f,
                    "alternate object pool for record {offset:#x} is unsupported"
                )
            }
            Self::SizeOverflow => write!(f, "bootstrap size overflow"),
            Self::FrameExhausted {
                object,
                needed,
                remaining,
            } => write!(
                f,
                "frame for partial object {} needs {needed} words, {remaining} remain",
                object.0
            ),
            Self::Frame(error) => write!(f, "constructor frame observer: {error}"),
            Self::Matrix(error) => write!(f, "constructor matrix: {error}"),
            Self::UnsupportedPrefixEntry { pc } => {
                write!(f, "unsupported actor-init prefix entry {pc:#x}")
            }
            Self::UnsupportedScriptHeader { pc, word } => write!(
                f,
                "unsupported script header {word:#010x} at DPSX+{pc:#x}; expected op 0xcf"
            ),
            Self::Init(error) => write!(f, "actor init: {error}"),
            Self::NativeInit(failure) => write!(f, "native actor init: {}", failure.error),
        }
    }
}

impl std::error::Error for BootstrapError {}

impl From<WorldError> for BootstrapError {
    fn from(error: WorldError) -> Self {
        Self::Matrix(error)
    }
}

impl From<FrameError> for BootstrapError {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}

/// Actual constructor operations visible to the shared source-frame owner.
///
/// Every callback runs at the corresponding native operation. The default implementation preserves
/// the legacy scratch allocator; it never reconstructs object identities or pool states afterwards.
pub(crate) trait ConstructionObserver {
    /// Runs after the primary free-list allocation and before frame allocation.
    fn object_allocated(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
    ) -> Result<(), FrameError> {
        Ok(())
    }

    /// Runs immediately before the scratch frame allocation.
    fn before_frame_allocation(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
    ) -> Result<(), FrameError> {
        Ok(())
    }

    /// Commits a successful source allocation and returns its stable frame identity.
    fn frame_allocated(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
        scratch: FrameId,
        _base_word: u32,
    ) -> Result<FrameId, FrameError> {
        Ok(scratch)
    }

    /// Records the completed zero-fill and the created locals/event slots in source order.
    fn frame_created(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _frame: &NativeFrame,
    ) -> Result<(), FrameError> {
        Ok(())
    }

    /// Commits a null allocation, including any original tail-block mark.
    fn frame_allocation_failed(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _record: &CreationRecord,
    ) -> Result<(), FrameError> {
        Ok(())
    }

    /// Runs after the completed object is linked into the active list.
    fn object_linked(
        &mut self,
        _pool: &ObjectPool,
        _object: ObjectId,
        _frame: &NativeFrame,
    ) -> Result<(), FrameError> {
        Ok(())
    }
}

impl ConstructionObserver for () {}

/// Executes the reached initial-loader constructor variant with native allocation order.
///
/// Object exhaustion consumes the operands and returns no object. Frame exhaustion occurs after
/// object reuse and common field writes, before operand consumption or active-list insertion.
pub fn construct(
    resource: Resource<'_>,
    executable: &Executable,
    record_offset: u32,
    inputs: ConstructionInputs,
    pool: &mut ObjectPool,
    frames: &mut FrameAllocator,
) -> Result<Construction, BootstrapError> {
    construct_observed(
        resource,
        executable,
        record_offset,
        inputs,
        pool,
        frames,
        &mut (),
    )
}

/// Executes the ordinary constructor with actual source-frame callbacks.
pub(crate) fn construct_observed(
    resource: Resource<'_>,
    executable: &Executable,
    record_offset: u32,
    inputs: ConstructionInputs,
    pool: &mut ObjectPool,
    frames: &mut FrameAllocator,
    observer: &mut dyn ConstructionObserver,
) -> Result<Construction, BootstrapError> {
    let record = resource.creation_record(record_offset)?;
    let Some(object) = pool.allocate() else {
        return Ok(Construction::Exhausted {
            consumed_operands: record.operand_count,
        });
    };
    observer.object_allocated(pool, object, &record)?;
    observer.before_frame_allocation(pool, object, &record)?;
    let Some((scratch, base_word)) = frames.allocate(record.allocated_words) else {
        let remaining = frames.remaining_words();
        observer.frame_allocation_failed(pool, object, &record)?;
        return Err(BootstrapError::FrameExhausted {
            object,
            needed: record.allocated_words,
            remaining,
        });
    };
    let frame_id = observer.frame_allocated(pool, object, &record, scratch, base_word)?;
    let stack_word = base_word
        .checked_add(record.frame_base_words)
        .ok_or(BootstrapError::SizeOverflow)?;
    let event_word = stack_word
        .checked_add(20)
        .ok_or(BootstrapError::SizeOverflow)?;
    let mut locals = record.operands.clone();
    locals.resize(record.frame_base_words as usize, Value::Int(0));
    let event_slots = vec![EventSlot { words: [0; 4] }; record.event_count as usize];
    let frame = NativeFrame {
        id: frame_id,
        base_word,
        stack_word,
        event_word,
        allocated_words: record.allocated_words,
        locals,
        event_slots: event_slots.clone(),
    };
    observer.frame_created(pool, object, &frame)?;
    let matrix = draw::rotation_matrix(executable, record.angles)?;
    let state = ObjectState {
        flags_9c: 0,
        // fn_00039618, 0x398F0..0x39910: the ordinary record sets this one bit.
        flags_a0: if record.flags_3c & 4 != 0 {
            0x0080_0000
        } else {
            0
        },
        first_path: record.first_path,
        current_path: record.first_path,
        position: record.position,
        word_40: record.word_40,
        home: record.position,
        angles: record.angles,
        home_angles: record.angles,
        model: None,
        owned_byte_id: 0,
        owned_flag_id: 0,
        property_52: 0x1000,
        half_11c: 0,
        half_11e: 0,
        half_120: 0,
        half_122: 0x400,
        word_14c: 0x1000,
        half_150: inputs.residual_half_150,
        event_slots,
    };
    let native = NativeObject {
        state,
        script: ScriptPosition::Dpsx(record.script_anchor),
        script_header: None,
        second_path: record.second_path,
        matrix,
        draw_position: record.position,
        byte_c0: record.bytes_16_17[0],
        byte_c1: record.bytes_16_17[1],
        bytes_158_15a: inputs
            .globals
            .word_803ec_nonzero
            .then_some(inputs.globals.bytes_803e0),
        byte_15b: inputs.globals.word_803ec_nonzero,
    };
    pool.link(object);
    observer.object_linked(pool, object, &frame)?;
    Ok(Construction::Created(Box::new(Constructed {
        object,
        frame,
        record: record.clone(),
        native,
        consumed_operands: record.operand_count,
    })))
}
