//! Native initialization prefix of the Burrow object whose resource template is at `DPSX+0xB9680`.
//!
//! The component starts at the original script entry `DPSX+0x6964C`, not at a continuation PC. It
//! executes the proven path through event-slot construction, model/path initialization and the first
//! indexed interaction write at `DPSX+0x69A5C`. Constructor locals, object properties and the result
//! of the original floor query are explicit inputs. In particular, no reference checkpoint, observed
//! byte value or writer timetable is an initial-state source. The optional actual-history path performs
//! one causal allocation/read/write per reached site on the shared current-memory owner; handoff never
//! replays those effects.

use std::collections::BTreeMap;
use std::fmt;

use crate::init_context::{NativeContext, ProgressContext};
use crate::level_state::{LevelState, ProgressFlagId};

/// Byte offset of the 0x40-byte resource template shared by this object family.
pub const BURROW_TEMPLATE_OFFSET: u32 = 0x000B_9680;
/// Script anchor in template word 14. The valid initialization stream starts twelve bytes later.
pub const BURROW_SCRIPT_ANCHOR: u32 = 0x0006_9640;
/// First instruction of the initialization stream.
pub const BURROW_SCRIPT_ENTRY: u32 = 0x0006_964C;
/// The first `op0x175` of this initialization path.
pub const FIRST_INDEXED_WRITE_PC: u32 = 0x0006_9A5C;
/// First instruction after the indexed-write branch; the component stops here.
pub const INDEXED_WRITE_EXIT_PC: u32 = 0x0006_9A60;
/// Original floor-query site on the path that saves home and reads the current path record.
pub const HOME_FLOOR_QUERY_PC: u32 = 0x0006_9938;
/// Alternate original floor-query site.
pub const DIRECT_FLOOR_QUERY_PC: u32 = 0x0006_9944;

/// A checked byte range of a DPSX resource.
#[derive(Clone, Copy, Debug)]
pub struct ScriptResource<'a> {
    bytes: &'a [u8],
}

impl<'a> ScriptResource<'a> {
    /// Uses an original DPSX chunk as read-only bytes.
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    /// Decodes one 0x40-byte object template without assigning semantics to unknown words.
    pub fn template(self, offset: u32) -> Result<ObjectTemplate, InitError> {
        let mut words = Vec::with_capacity(16);
        for i in 0..16u32 {
            let at = offset
                .checked_add(i.checked_mul(4).ok_or(InitError::Resource { offset })?)
                .ok_or(InitError::Resource { offset })?;
            words.push(self.word(at)?);
        }
        Ok(ObjectTemplate { offset, words })
    }

    fn word(self, offset: u32) -> Result<u32, InitError> {
        let at = usize::try_from(offset).map_err(|_| InitError::Resource { offset })?;
        let end = at.checked_add(4).ok_or(InitError::Resource { offset })?;
        let b = self
            .bytes
            .get(at..end)
            .ok_or(InitError::Resource { offset })?;
        let mut w = [0u8; 4];
        for (d, s) in w.iter_mut().zip(b.iter()) {
            *d = *s;
        }
        Ok(u32::from_le_bytes(w))
    }

    fn half(self, offset: u32) -> Result<i16, InitError> {
        let at = usize::try_from(offset).map_err(|_| InitError::Resource { offset })?;
        let end = at.checked_add(2).ok_or(InitError::Resource { offset })?;
        let b = self
            .bytes
            .get(at..end)
            .ok_or(InitError::Resource { offset })?;
        let mut h = [0u8; 2];
        for (d, s) in h.iter_mut().zip(b.iter()) {
            *d = *s;
        }
        Ok(i16::from_le_bytes(h))
    }
}

/// Raw words of an object resource template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectTemplate {
    /// DPSX byte offset of the template.
    pub offset: u32,
    words: Vec<u32>,
}

impl ObjectTemplate {
    /// Returns one of the sixteen raw words.
    pub fn word(&self, index: usize) -> Result<u32, InitError> {
        self.words
            .get(index)
            .copied()
            .ok_or(InitError::TemplateWord {
                offset: self.offset,
                index,
            })
    }
}

/// A native DPSX byte-offset handle, never a host or guest pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct DpsxOffset(pub u32);

/// An integer or relocated DPSX handle of the bounded script prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Value {
    /// Original 32-bit word.
    Int(i32),
    /// Relocated DPSX byte offset.
    Dpsx(DpsxOffset),
}

impl Value {
    fn nonzero(self) -> bool {
        match self {
            Self::Int(v) => v != 0,
            Self::Dpsx(DpsxOffset(v)) => v != 0,
        }
    }
}

/// One original 16-byte event slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct EventSlot {
    /// Four words at event-slot offsets 0, 4, 8 and 0xC.
    pub words: [i32; 4],
}

/// Object fields read or written by this bounded prefix.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ObjectState {
    /// Word `obj+0x9C`.
    pub flags_9c: u32,
    /// Word `obj+0xA0`.
    pub flags_a0: u32,
    /// First path record at `obj+0x14`, used by property 100.
    pub first_path: Option<DpsxOffset>,
    /// Current path record at `obj+0x1C`, read by `op0xF6`.
    pub current_path: Option<DpsxOffset>,
    /// Position at `obj+0x34..0x3C`.
    pub position: [i32; 3],
    /// Word `obj+0x40`.
    pub word_40: i32,
    /// Home position at `obj+0x90..0x98`.
    pub home: [i32; 3],
    /// Angles at `obj+0x24..0x2C`.
    pub angles: [i32; 3],
    /// Home angles at `obj+0x84..0x8C`.
    pub home_angles: [i32; 3],
    /// Model handle at `obj+0xCC`.
    pub model: Option<DpsxOffset>,
    /// Owned byte id at `obj+0x152`.
    pub owned_byte_id: u16,
    /// Owned progress-flag id at `obj+0xC2`.
    pub owned_flag_id: u16,
    /// Property 52 word.
    pub property_52: i32,
    /// Halfword `obj+0x11C`.
    pub half_11c: u16,
    /// Halfword `obj+0x11E`.
    pub half_11e: u16,
    /// Halfword `obj+0x120`.
    pub half_120: u16,
    /// Halfword `obj+0x122`.
    pub half_122: u16,
    /// Word `obj+0x14C`.
    pub word_14c: i32,
    /// Halfword `obj+0x150`, absent when its unwritten physical lanes are unknown.
    pub half_150: Option<u16>,
    /// Event slots at `obj+0xA8`, indexed by the original opcode operand.
    pub event_slots: Vec<EventSlot>,
}

/// Explicit external result of `fn_00048804` for the reached object fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FloorOutcome {
    /// Position result at `obj+0x34..0x3C`.
    pub position: [i32; 3],
    /// Result at `obj+0x40`.
    pub word_40: i32,
    /// Result at `obj+0x9C`.
    pub flags_9c: u32,
    /// Result at `obj+0xA0`.
    pub flags_a0: u32,
}

/// Constructor and external-subsystem inputs; none is populated from a continuation by this module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitInputs {
    /// Initial object state supplied by the native object constructor.
    pub object: ObjectState,
    /// Initial script locals. This is deliberately required, not a zero-filled default.
    pub locals: Vec<Value>,
    /// Low-half allocator `fn_00016C50` before property 126.
    pub next_owned_byte_id: u16,
    /// High-half allocator `fn_00016C68` before property 127.
    pub next_owned_flag_id: u16,
    /// Nonzero predicate of global halfword property 89 (`[0x844C4] << 12`). This prefix uses it
    /// only in logical conditions, so no separate copy of an object field is supplied.
    pub property_89: bool,
    /// External object property 47, also stored into property 2 by the script.
    pub property_47: i32,
    /// Original progress flag 210 read at `DPSX+0x69760`.
    pub progress_flag_210: bool,
    /// Original progress flags at ids allocated by property 127; absence is a typed error.
    pub owned_progress_flags: BTreeMap<i32, bool>,
    /// Post-floor object state, or `None` to stop with [`InitError::MissingFloorQuery`].
    pub floor: Option<FloorOutcome>,
}

/// Initialization inputs whose progress and owned IDs are executed against one native level owner.
pub struct LevelInitInputs<'a> {
    /// Initial object state supplied by the native object constructor.
    pub object: ObjectState,
    /// Initial script locals from the constructor frame.
    pub locals: Vec<Value>,
    /// Nonzero predicate of global halfword property 89.
    pub property_89: bool,
    /// External object property 47, also stored into property 2 by the script.
    pub property_47: i32,
    /// Post-floor object state, or `None` for its exact typed boundary.
    pub floor: Option<FloorOutcome>,
    /// Single owner of progress bits and both owned-ID allocators.
    pub level: &'a mut LevelState,
}

/// Initialization inputs for the shared-world native context, without prepared floor/property values.
pub struct NativeInitInputs<'a> {
    /// Initial object state supplied by the native object constructor.
    pub object: ObjectState,
    /// Initial script locals from the constructor frame.
    pub locals: Vec<Value>,
    /// Single owner of the progress halfword, progress bits and both owned-ID allocators.
    pub level: &'a mut ProgressContext,
    /// Shared-world floor and property-47 adapter on the constructor-bound actor.
    pub native: &'a mut dyn NativeContext,
}

/// Actual indexed write executed at [`FIRST_INDEXED_WRITE_PC`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexedWrite {
    /// Byte index after the original arithmetic 20.12 shift.
    pub index: i32,
    /// Stored low byte after the original arithmetic 20.12 shift.
    pub value: u8,
}

/// Why execution of the bounded prefix stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefixStatus {
    /// Reached [`INDEXED_WRITE_EXIT_PC`]. The write may have been skipped by an original branch.
    IndexedWriteSite,
    /// An original `op0x2B` yielded before the writer.
    Yielded,
    /// An original `op0x8D` started removal before the writer.
    Removed,
}

/// Native outputs through the first writer site.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitPrefix {
    /// Stop reason.
    pub status: PrefixStatus,
    /// Next script position.
    pub pc: u32,
    /// Object state after executed writes.
    pub object: ObjectState,
    /// Locals after executed writes.
    pub locals: Vec<Value>,
    /// Live operand stack above the constructor's local area, in bottom-to-top order.
    pub stack: Vec<Value>,
    /// Only bytes actually written by `op0x175`; there is no implicit zero fill.
    pub interaction_bytes: BTreeMap<i32, u8>,
    /// Next low-half owned id.
    pub next_owned_byte_id: u16,
    /// Next high-half owned id.
    pub next_owned_flag_id: u16,
    /// Original global `0x0007E530` transition requested by `op0x82`.
    pub pair_request: bool,
    /// The write if the original branch reached `op0x175`.
    pub indexed_write: Option<IndexedWrite>,
    /// Number of dispatched script instructions.
    pub executed: usize,
}

/// Native prefix error together with every tracked effect completed before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitFailure {
    /// Exact instruction/resource/native-context failure.
    pub error: InitError,
    /// Internal next PC diagnostic; the error itself identifies the failing instruction.
    pub pc: u32,
    /// Object state after executed writes, without importing unknown World fields.
    pub object: ObjectState,
    /// Constructor frame locals after executed writes.
    pub locals: Vec<Value>,
    /// Live operands retained after the failing handler's completed pushes/pops.
    pub stack: Vec<Value>,
    /// Only interaction writes actually executed before the error.
    pub interaction_bytes: BTreeMap<i32, u8>,
    /// Current low-half ID retained by the level owner.
    pub next_owned_byte_id: u16,
    /// Current high-half ID retained by the level owner.
    pub next_owned_flag_id: u16,
    /// Pair request completed before the error.
    pub pair_request: bool,
    /// Last completed indexed write, if any.
    pub indexed_write: Option<IndexedWrite>,
    /// Number of dispatched instructions, including the failing one.
    pub executed: usize,
}

/// Exact resource, input or unsupported-op boundary of the prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitError {
    /// A checked DPSX read escaped the supplied chunk.
    Resource {
        /// Requested byte offset.
        offset: u32,
    },
    /// A template word index other than 0..15 was requested.
    TemplateWord {
        /// Template offset.
        offset: u32,
        /// Requested word index.
        index: usize,
    },
    /// A stack operand was absent.
    StackUnderflow {
        /// Current script PC.
        pc: u32,
    },
    /// An integer was required where a DPSX handle was found, or vice versa.
    Type {
        /// Current script PC.
        pc: u32,
        /// Expected value kind.
        expected: &'static str,
    },
    /// A local index escaped the supplied constructor frame.
    Local {
        /// Current script PC.
        pc: u32,
        /// Original local index.
        index: i32,
    },
    /// An event-slot index escaped the constructor-provided slot array.
    EventSlot {
        /// Current script PC.
        pc: u32,
        /// Original slot index.
        index: u32,
    },
    /// A required path/model handle was null.
    MissingHandle {
        /// Current script PC.
        pc: u32,
        /// Handle name.
        what: &'static str,
    },
    /// The original floor query has not been supplied.
    MissingFloorQuery {
        /// Either [`HOME_FLOOR_QUERY_PC`] or [`DIRECT_FLOOR_QUERY_PC`].
        pc: u32,
    },
    /// No value was supplied for a progress flag allocated by property 127.
    MissingProgressFlag {
        /// Current script PC.
        pc: u32,
        /// Flag id after the original 20.12 shift.
        id: i32,
    },
    /// Native floor or property adapter stopped at its exact source boundary.
    Context(crate::init_context::InitContextError),
    /// An opcode or property outside this proved prefix.
    Unsupported {
        /// Current script PC.
        pc: u32,
        /// Raw instruction word.
        word: u32,
    },
    /// Execution did not reach a boundary within the bounded instruction count.
    StepLimit {
        /// Current script PC.
        pc: u32,
    },
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Resource { offset } => {
                write!(f, "DPSX read at {offset:#x} is outside the resource")
            }
            Self::TemplateWord { offset, index } => {
                write!(f, "template {offset:#x} has no word {index}")
            }
            Self::StackUnderflow { pc } => write!(f, "script stack underflow at {pc:#x}"),
            Self::Type { pc, expected } => write!(f, "expected {expected} at {pc:#x}"),
            Self::Local { pc, index } => write!(f, "local {index} is unavailable at {pc:#x}"),
            Self::EventSlot { pc, index } => {
                write!(f, "event slot {index} is unavailable at {pc:#x}")
            }
            Self::MissingHandle { pc, what } => write!(f, "missing {what} at {pc:#x}"),
            Self::MissingFloorQuery { pc } => write!(f, "missing floor-query result at {pc:#x}"),
            Self::MissingProgressFlag { pc, id } => {
                write!(f, "missing progress flag {id} at {pc:#x}")
            }
            Self::Context(error) => error.fmt(f),
            Self::Unsupported { pc, word } => {
                write!(f, "unsupported init word {word:#010x} at {pc:#x}")
            }
            Self::StepLimit { pc } => write!(f, "actor init step limit at {pc:#x}"),
        }
    }
}

impl std::error::Error for InitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Context(error) => Some(error),
            _ => None,
        }
    }
}

enum LevelOwner<'a> {
    State(&'a mut LevelState),
    Progress(&'a mut ProgressContext),
    ActualProgress(
        &'a mut ProgressContext,
        &'a mut crate::progress_history::ProgressHistory,
        crate::progress_history::HistoryBinding,
    ),
}

impl LevelOwner<'_> {
    fn progress_flag(
        &mut self,
        pc: u32,
        id: ProgressFlagId,
    ) -> Result<bool, crate::progress_history::HistoryError> {
        match self {
            Self::State(level) => Ok(level.progress_flag(id)?),
            Self::Progress(context) => Ok(context.level().progress_flag(id)?),
            Self::ActualProgress(context, history, binding) => history.read_actual_flag(
                crate::progress_history::FlagRead {
                    binding: *binding,
                    script_pc: pc,
                    script_word: 0x174,
                    id,
                },
                context.level_mut(),
            ),
        }
    }

    fn allocate_owned_byte_id(
        &mut self,
        pc: u32,
    ) -> Result<u16, crate::progress_history::HistoryError> {
        match self {
            Self::State(level) => Ok(level.allocate_owned_byte_id().0),
            Self::Progress(context) => Ok(context.level_mut().allocate_owned_byte_id().0),
            Self::ActualProgress(context, history, binding) => history.allocate_actual_byte(
                *binding,
                crate::progress_history::ActualSite {
                    script_pc: pc,
                    script_word: 0x007E_0007,
                    native_pc: 0x16C50,
                },
                context.level_mut(),
            ),
        }
    }

    fn allocate_owned_flag_id(
        &mut self,
        pc: u32,
    ) -> Result<u16, crate::progress_history::HistoryError> {
        match self {
            Self::State(level) => Ok(level.allocate_owned_flag_id().0),
            Self::Progress(context) => Ok(context.level_mut().allocate_owned_flag_id().0),
            Self::ActualProgress(context, history, binding) => history.allocate_actual_flag(
                *binding,
                crate::progress_history::ActualSite {
                    script_pc: pc,
                    script_word: 0x007F_0007,
                    native_pc: 0x16C68,
                },
                context.level_mut(),
            ),
        }
    }

    fn write_indexed_byte(
        &mut self,
        pc: u32,
        index: i32,
        value: u8,
    ) -> Result<(), crate::progress_history::HistoryError> {
        match self {
            Self::State(_) | Self::Progress(_) => Ok(()),
            Self::ActualProgress(context, history, binding) => history.write_actual_byte(
                crate::progress_history::ByteWrite {
                    binding: *binding,
                    script_pc: pc,
                    script_word: 0x175,
                    index,
                    value,
                    writer_condition: true,
                },
                context.level_mut(),
            ),
        }
    }

    fn next_owned_byte_id(&self) -> u16 {
        match self {
            Self::State(level) => level.next_owned_byte_id(),
            Self::Progress(context) => context.level().next_owned_byte_id(),
            Self::ActualProgress(context, _, _) => context.level().next_owned_byte_id(),
        }
    }

    fn next_owned_flag_id(&self) -> u16 {
        match self {
            Self::State(level) => level.next_owned_flag_id(),
            Self::Progress(context) => context.level().next_owned_flag_id(),
            Self::ActualProgress(context, _, _) => context.level().next_owned_flag_id(),
        }
    }
}

struct Executor<'a, 'b> {
    resource: ScriptResource<'a>,
    pc: u32,
    object: ObjectState,
    locals: Vec<Value>,
    stack: Vec<Value>,
    bytes: BTreeMap<i32, u8>,
    next_byte: u16,
    next_flag: u16,
    property_89: bool,
    property_47: i32,
    flag_210: bool,
    owned_progress_flags: BTreeMap<i32, bool>,
    level: Option<LevelOwner<'b>>,
    native: Option<&'b mut dyn NativeContext>,
    floor: Option<FloorOutcome>,
    pair_request: bool,
    write: Option<IndexedWrite>,
    executed: usize,
}

/// Executes the native script prefix. A missing floor result stops at its exact original PC. With an
/// explicit floor result, execution reaches the writer site unless an original yield/removal branch
/// fires first. The returned byte map contains only executed writes.
pub fn run(resource: ScriptResource<'_>, inputs: InitInputs) -> Result<InitPrefix, InitError> {
    let mut e = Executor {
        resource,
        pc: BURROW_SCRIPT_ENTRY,
        object: inputs.object,
        locals: inputs.locals,
        stack: Vec::new(),
        bytes: BTreeMap::new(),
        next_byte: inputs.next_owned_byte_id,
        next_flag: inputs.next_owned_flag_id,
        property_89: inputs.property_89,
        property_47: inputs.property_47,
        flag_210: inputs.progress_flag_210,
        owned_progress_flags: inputs.owned_progress_flags,
        level: None,
        native: None,
        floor: inputs.floor,
        pair_request: false,
        write: None,
        executed: 0,
    };
    e.run()
}

/// Executes the same prefix with direct progress reads and owned-ID allocations. Effects already
/// performed on `inputs.level` remain there when a later instruction returns an error.
pub fn run_with_level(
    resource: ScriptResource<'_>,
    inputs: LevelInitInputs<'_>,
) -> Result<InitPrefix, InitError> {
    let mut e = Executor {
        resource,
        pc: BURROW_SCRIPT_ENTRY,
        object: inputs.object,
        locals: inputs.locals,
        stack: Vec::new(),
        bytes: BTreeMap::new(),
        next_byte: 0,
        next_flag: 0,
        property_89: inputs.property_89,
        property_47: inputs.property_47,
        flag_210: false,
        owned_progress_flags: BTreeMap::new(),
        level: Some(LevelOwner::State(inputs.level)),
        native: None,
        floor: inputs.floor,
        pair_request: false,
        write: None,
        executed: 0,
    };
    e.run()
}

/// Executes the prefix on a shared constructor-bound world, deriving floor and property 47/89
/// through native contexts. Earlier effects remain in that world and the single level owner.
pub fn run_with_native(
    resource: ScriptResource<'_>,
    inputs: NativeInitInputs<'_>,
) -> Result<InitPrefix, Box<InitFailure>> {
    run_with_native_impl(resource, inputs, None)
}

/// Executes the native prefix with causal reset/allocation/read/write history on the same owner.
/// Each actual ID is allocated once at its original property site, not replayed during handoff.
pub fn run_with_native_history(
    resource: ScriptResource<'_>,
    inputs: NativeInitInputs<'_>,
    history: &mut crate::progress_history::ProgressHistory,
    binding: crate::progress_history::HistoryBinding,
) -> Result<InitPrefix, Box<InitFailure>> {
    run_with_native_impl(resource, inputs, Some((history, binding)))
}

fn run_with_native_impl(
    resource: ScriptResource<'_>,
    inputs: NativeInitInputs<'_>,
    actual: Option<(
        &mut crate::progress_history::ProgressHistory,
        crate::progress_history::HistoryBinding,
    )>,
) -> Result<InitPrefix, Box<InitFailure>> {
    let level = match actual {
        Some((history, binding)) => LevelOwner::ActualProgress(inputs.level, history, binding),
        None => LevelOwner::Progress(inputs.level),
    };
    let mut e = Executor {
        resource,
        pc: BURROW_SCRIPT_ENTRY,
        object: inputs.object,
        locals: inputs.locals,
        stack: Vec::new(),
        bytes: BTreeMap::new(),
        next_byte: 0,
        next_flag: 0,
        property_89: false,
        property_47: 0,
        flag_210: false,
        owned_progress_flags: BTreeMap::new(),
        level: Some(level),
        native: Some(inputs.native),
        floor: None,
        pair_request: false,
        write: None,
        executed: 0,
    };
    e.run().map_err(|error| {
        let (next_owned_byte_id, next_owned_flag_id) = match e.level.as_ref() {
            Some(level) => (level.next_owned_byte_id(), level.next_owned_flag_id()),
            None => (e.next_byte, e.next_flag),
        };
        Box::new(InitFailure {
            error,
            pc: e.pc,
            object: e.object.clone(),
            locals: e.locals.clone(),
            stack: e.stack.clone(),
            interaction_bytes: e.bytes.clone(),
            next_owned_byte_id,
            next_owned_flag_id,
            pair_request: e.pair_request,
            indexed_write: e.write,
            executed: e.executed,
        })
    })
}

impl Executor<'_, '_> {
    fn run(&mut self) -> Result<InitPrefix, InitError> {
        while self.executed < 1024 {
            if self.pc == INDEXED_WRITE_EXIT_PC {
                return Ok(self.output(PrefixStatus::IndexedWriteSite));
            }
            let pc = self.pc;
            let word = self.resource.word(pc)?;
            self.pc = pc.wrapping_add(4);
            self.executed = self
                .executed
                .checked_add(1)
                .ok_or(InitError::StepLimit { pc })?;
            let op = word & 0xFFFF;
            let arg = (word as i32) >> 16;
            match op {
                0x02 => self.skip_inline(pc)?,
                0x04 => {
                    let v = self.local(pc, arg)?;
                    self.stack.push(v);
                }
                0x07 => {
                    let v = self.property(pc, arg)?;
                    self.stack.push(v);
                }
                0x0C => self.event_init(pc)?,
                0x0D => {
                    let slot = self.slot_mut(pc, arg as u32)?;
                    let kind = slot.words.get_mut(0).ok_or(InitError::EventSlot {
                        pc,
                        index: arg as u32,
                    })?;
                    *kind = 0;
                }
                0x14 | 0x15 => {
                    let v = self.pop(pc)?;
                    if (op == 0x14 && !v.nonzero()) || (op == 0x15 && v.nonzero()) {
                        self.jump(pc, arg);
                    }
                }
                0x16 => self.jump(pc, arg),
                0x2B => {
                    self.jump(pc, arg);
                    self.object.flags_9c |= 2;
                    return Ok(self.output(PrefixStatus::Yielded));
                }
                0x2A => {
                    if arg != 0 {
                        self.object.flags_9c |= 0x20;
                    } else {
                        self.object.flags_9c &= !0x20;
                    }
                }
                0x2F => {
                    if arg != 0 {
                        self.object.flags_a0 |= 0x1_0000;
                    } else {
                        self.object.flags_a0 &= !0x1_0000;
                    }
                }
                0x40 => {
                    let v = self.pop_int(pc)?;
                    match arg {
                        2 => {
                            let [x, _, z] = self.object.position;
                            self.object.position = [x, v, z];
                        }
                        52 => self.object.property_52 = v,
                        _ => return Err(InitError::Unsupported { pc, word }),
                    }
                }
                0x41 => {
                    let v = self.pop(pc)?;
                    self.set_local(pc, arg, v)?;
                }
                0x44 => self.stack.push(Value::Int(arg)),
                0x45 => {
                    let v = self.resource.word(self.pc)?;
                    self.pc = self.pc.wrapping_add(4);
                    self.stack.push(Value::Int(v as i32));
                }
                0x4E | 0xBA => {
                    let top = self.pop(pc)?;
                    let second = self.pop(pc)?;
                    let equal = top == second;
                    self.stack.push(Value::Int(i32::from(if op == 0x4E {
                        equal
                    } else {
                        !equal
                    })));
                }
                0x54 => self.set_model(pc)?,
                0x59 => self.object.word_14c = self.pop_int(pc)?,
                0x5A => self.object.half_150 = Some(self.pop_int(pc)? as u16),
                0x70 => {
                    self.object.position = self.object.home;
                    self.object.angles = self.object.home_angles;
                }
                0x71 => {
                    self.object.home = self.object.position;
                    self.object.home_angles = self.object.angles;
                }
                0x82 => self.op_82(pc)?,
                0x8D => {
                    self.object.flags_9c |= 6;
                    return Ok(self.output(PrefixStatus::Removed));
                }
                0xAE => {
                    let v = self.pop(pc)?;
                    self.stack.push(Value::Int(i32::from(!v.nonzero())));
                }
                0xB1 => {
                    let v = self.resource.word(self.pc)?;
                    self.pc = self.pc.wrapping_add(4);
                    self.stack.push(Value::Dpsx(DpsxOffset(v)));
                }
                0xB5 => {
                    let top = self.pop(pc)?;
                    let second = self.pop(pc)?;
                    self.stack
                        .push(Value::Int(i32::from(top.nonzero() && second.nonzero())));
                }
                0xB6 | 0xB7 => {
                    let top = self.pop_int(pc)?;
                    let second = self.pop_int(pc)?;
                    self.stack.push(Value::Int(if op == 0xB6 {
                        second | top
                    } else {
                        second & top
                    }));
                }
                0xC0 => {
                    if let Some(native) = self.native.as_mut() {
                        let kept = self.object.flags_9c & 0x4_0000;
                        native
                            .prepare_object(pc, &self.object)
                            .map_err(InitError::Context)?;
                        let floor = native.floor_query(pc).map_err(InitError::Context)?;
                        self.object.position = floor.position;
                        self.object.word_40 = floor.word_40;
                        self.object.flags_9c = floor.flags_9c | kept;
                        self.object.flags_a0 = floor.flags_a0;
                    } else {
                        let kept = self.object.flags_9c & 0x4_0000;
                        let floor = self
                            .floor
                            .take()
                            .ok_or(InitError::MissingFloorQuery { pc })?;
                        self.object.position = floor.position;
                        self.object.word_40 = floor.word_40;
                        self.object.flags_9c = floor.flags_9c | kept;
                        self.object.flags_a0 = floor.flags_a0;
                    }
                }
                0xD3 => {
                    self.object.half_120 = self.pop_int(pc)? as u16;
                    self.object.half_11e = self.pop_int(pc)? as u16;
                    self.object.half_11c = self.pop_int(pc)? as u16;
                }
                0xE2 => {}
                0xF6 => self.path_transform(pc)?,
                0x174 => {
                    let id = self.pop_int(pc)? >> 12;
                    let set = if let Some(level) = self.level.as_mut() {
                        level
                            .progress_flag(pc, ProgressFlagId(id))
                            .map_err(|_| InitError::MissingProgressFlag { pc, id })?
                    } else if id == 210 {
                        self.flag_210
                    } else {
                        *self
                            .owned_progress_flags
                            .get(&id)
                            .ok_or(InitError::MissingProgressFlag { pc, id })?
                    };
                    self.stack.push(Value::Int(if set { 0x1000 } else { 0 }));
                }
                0x175 => {
                    let value = self.pop_int(pc)?;
                    let index = self.pop_int(pc)?;
                    let index = index >> 12;
                    let value = (value >> 12) as u8;
                    if let Some(level) = self.level.as_mut() {
                        level
                            .write_indexed_byte(pc, index, value)
                            .map_err(|_| InitError::Unsupported { pc, word })?;
                    }
                    self.bytes.insert(index, value);
                    self.write = Some(IndexedWrite { index, value });
                }
                0x1DC => {
                    let mask = self.pop_int(pc)?;
                    let target = self.pop_int(pc)?;
                    if target < 0 {
                        return Err(InitError::Local { pc, index: target });
                    }
                    let old = self.local(pc, target)?.as_int(pc)?;
                    self.set_local(pc, target, Value::Int(old & mask))?;
                }
                _ => return Err(InitError::Unsupported { pc, word }),
            }
        }
        Err(InitError::StepLimit { pc: self.pc })
    }

    fn output(&self, status: PrefixStatus) -> InitPrefix {
        let (next_owned_byte_id, next_owned_flag_id) = match self.level.as_ref() {
            Some(level) => (level.next_owned_byte_id(), level.next_owned_flag_id()),
            None => (self.next_byte, self.next_flag),
        };
        InitPrefix {
            status,
            pc: self.pc,
            object: self.object.clone(),
            locals: self.locals.clone(),
            stack: self.stack.clone(),
            interaction_bytes: self.bytes.clone(),
            next_owned_byte_id,
            next_owned_flag_id,
            pair_request: self.pair_request,
            indexed_write: self.write,
            executed: self.executed,
        }
    }

    fn pop(&mut self, pc: u32) -> Result<Value, InitError> {
        self.stack.pop().ok_or(InitError::StackUnderflow { pc })
    }

    fn pop_int(&mut self, pc: u32) -> Result<i32, InitError> {
        self.pop(pc)?.as_int(pc)
    }

    fn local(&self, pc: u32, index: i32) -> Result<Value, InitError> {
        let i = usize::try_from(index).map_err(|_| InitError::Local { pc, index })?;
        self.locals
            .get(i)
            .copied()
            .ok_or(InitError::Local { pc, index })
    }

    fn set_local(&mut self, pc: u32, index: i32, value: Value) -> Result<(), InitError> {
        let i = usize::try_from(index).map_err(|_| InitError::Local { pc, index })?;
        let slot = self
            .locals
            .get_mut(i)
            .ok_or(InitError::Local { pc, index })?;
        *slot = value;
        Ok(())
    }

    fn property(&mut self, pc: u32, id: i32) -> Result<Value, InitError> {
        match id {
            1..=3 => {
                let [x, y, z] = self.object.position;
                Ok(Value::Int(match id {
                    1 => x,
                    2 => y,
                    _ => z,
                }))
            }
            5 => {
                let [_, yaw, _] = self.object.angles;
                Ok(Value::Int(yaw & 0x00FF_FFFF))
            }
            47 => {
                if let Some(native) = self.native.as_mut() {
                    Ok(Value::Int(
                        native.property_47().map_err(InitError::Context)?,
                    ))
                } else {
                    Ok(Value::Int(self.property_47))
                }
            }
            89 => match self.level.as_ref() {
                Some(LevelOwner::Progress(context))
                | Some(LevelOwner::ActualProgress(context, _, _)) => {
                    Ok(Value::Int(context.property_89()))
                }
                _ => Ok(Value::Int(i32::from(self.property_89))),
            },
            100 => Ok(Value::Int(
                i32::from(self.object.first_path.is_some()) << 12,
            )),
            126 => {
                let id = if let Some(level) = self.level.as_mut() {
                    level
                        .allocate_owned_byte_id(pc)
                        .map_err(|_| InitError::Unsupported {
                            pc,
                            word: (id as u32) << 16 | 7,
                        })?
                } else {
                    let id = self.next_byte;
                    self.next_byte = self.next_byte.wrapping_add(1);
                    id
                };
                Ok(Value::Int(i32::from(id) << 12))
            }
            127 => {
                let id = if let Some(level) = self.level.as_mut() {
                    level
                        .allocate_owned_flag_id(pc)
                        .map_err(|_| InitError::Unsupported {
                            pc,
                            word: (id as u32) << 16 | 7,
                        })?
                } else {
                    let id = self.next_flag;
                    self.next_flag = self.next_flag.wrapping_add(1);
                    id
                };
                Ok(Value::Int(i32::from(id) << 12))
            }
            _ => Err(InitError::Unsupported {
                pc,
                word: (id as u32) << 16 | 7,
            }),
        }
    }

    fn jump(&mut self, pc: u32, arg: i32) {
        self.pc = pc
            .wrapping_add(4)
            .wrapping_add((arg as u32).wrapping_mul(4));
    }

    fn skip_inline(&mut self, pc: u32) -> Result<(), InitError> {
        let count = self.resource.word(self.pc)?;
        self.pc = self.pc.wrapping_add(4);
        for _ in 0..count {
            let op = self.resource.word(self.pc)? & 0xFFFF;
            self.pc = self.pc.wrapping_add(4);
            if op == 0x45 || op == 0xE2 {
                self.resource.word(self.pc)?;
                self.pc = self.pc.wrapping_add(4);
            }
        }
        let _ = pc;
        Ok(())
    }

    fn slot_mut(&mut self, pc: u32, index: u32) -> Result<&mut EventSlot, InitError> {
        let i = usize::try_from(index).map_err(|_| InitError::EventSlot { pc, index })?;
        self.object
            .event_slots
            .get_mut(i)
            .ok_or(InitError::EventSlot { pc, index })
    }

    fn event_init(&mut self, pc: u32) -> Result<(), InitError> {
        let count = self.resource.word(self.pc)?;
        self.pc = self.pc.wrapping_add(4);
        let slot = self.resource.word(self.pc)?;
        self.pc = self.pc.wrapping_add(4);
        let record = self.pc.wrapping_sub(4).wrapping_add(count.wrapping_mul(4));
        let kind = self.resource.word(record)? as i32;
        let value = self.resource.word(record.wrapping_add(4))? as i32;
        let handler = self.resource.word(record.wrapping_add(8))?;
        let handler_pc = self
            .pc
            .wrapping_add(handler.wrapping_mul(4))
            .wrapping_sub(4);
        if kind == 0x10 {
            return Err(InitError::Unsupported { pc, word: 0x0C });
        }
        let target = self.slot_mut(pc, slot)?;
        target.words = [kind, value, handler_pc as i32, value];
        if kind == 0x40 {
            let counter = target
                .words
                .get_mut(1)
                .ok_or(InitError::EventSlot { pc, index: slot })?;
            *counter = (value.wrapping_sub(1) as u32 >> 12) as i32;
            // 40C94 already copied the original value into tail before this conversion.
        }
        if kind == 8 {
            let tail = target
                .words
                .get_mut(3)
                .ok_or(InitError::EventSlot { pc, index: slot })?;
            *tail = 0;
            self.object.flags_9c |= 0x100;
        }
        Ok(())
    }

    fn set_model(&mut self, pc: u32) -> Result<(), InitError> {
        let model = match self.pop(pc)? {
            Value::Dpsx(v) => v,
            Value::Int(0) => {
                self.object.model = None;
                self.object.flags_a0 &= !0x20;
                self.object.flags_9c &= !0x80;
                return Ok(());
            }
            _ => {
                return Err(InitError::Type {
                    pc,
                    expected: "DPSX model",
                });
            }
        };
        self.object.model = Some(model);
        if self.resource.word(model.0.wrapping_add(0x5C))? != 0 {
            self.object.flags_a0 |= 0x20;
        } else {
            self.object.flags_a0 &= !0x20;
        }
        let special = self.resource.word(model.0.wrapping_add(0x54))? == 1 && {
            let faces = self.resource.word(model.0.wrapping_add(0x58))?;
            self.resource.half(faces.wrapping_add(0x12))? & 0x100 != 0
        };
        if special {
            self.object.flags_9c |= 0x80;
        } else {
            self.object.flags_9c &= !0x80;
        }
        Ok(())
    }

    fn op_82(&mut self, pc: u32) -> Result<(), InitError> {
        let value = self.pop_int(pc)? as u16;
        self.object.flags_a0 &= !0x20;
        self.object.half_122 = value;
        if self.object.flags_a0 & 4 == 0 {
            self.object.flags_a0 |= 4;
            self.pair_request = true;
        }
        Ok(())
    }

    fn path_transform(&mut self, pc: u32) -> Result<(), InitError> {
        let path = self.object.current_path.ok_or(InitError::MissingHandle {
            pc,
            what: "path record",
        })?;
        self.object.angles = [
            i32::from(self.resource.half(path.0.wrapping_add(8))?) << 12,
            i32::from(self.resource.half(path.0.wrapping_add(0xA))?) << 12,
            i32::from(self.resource.half(path.0.wrapping_add(0xC))?) << 12,
        ];
        self.object.position = [
            self.resource.word(path.0.wrapping_add(0x10))? as i32,
            self.resource.word(path.0.wrapping_add(0x14))? as i32,
            self.resource.word(path.0.wrapping_add(0x18))? as i32,
        ];
        self.object.word_40 = self.resource.word(path.0.wrapping_add(0x1C))? as i32;
        Ok(())
    }
}

impl Value {
    fn as_int(self, pc: u32) -> Result<i32, InitError> {
        match self {
            Self::Int(v) => Ok(v),
            Self::Dpsx(_) => Err(InitError::Type {
                pc,
                expected: "integer",
            }),
        }
    }
}
