//! Linked resource construction, native script-header fetch and initialization history.
//!
//! The execution path consumes the constructor's op `0xCF` header, delegates the proved prefix to
//! [`crate::actor_init`], obtains progress and owned IDs through one [`LevelState`] owner, and
//! can continue in the existing [`crate::vm`] over the coordinator's shared [`World`]. It is not a
//! second script interpreter and does not import checkpoint state.

use std::fmt;

use crate::actor_bootstrap::{BootstrapError, Constructed, ObjectId, Resource, ScriptReady};
use crate::actor_init::{FloorOutcome, InitPrefix, LevelInitInputs};
use crate::interaction_state::InteractionError;
use crate::level_state::LevelState;
use crate::progress_history::{AllocationSlot, ByteWrite, ProgressHistory};
use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, vm};

/// Remaining non-level inputs of the reached initialization prefix.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionInputs {
    /// Nonzero predicate of global property 89.
    pub property_89: bool,
    /// External object property 47 copied to object Y by the script.
    pub property_47: i32,
    /// Result of the original floor query, or `None` for its exact typed boundary.
    pub floor: Option<FloorOutcome>,
}

/// Actual owned-ID effects committed to the shared level state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LevelTransition {
    /// Low-half counter before the prefix.
    pub initial_byte: u16,
    /// High-half counter before the prefix.
    pub initial_flag: u16,
    /// Low-half IDs returned in original allocation order.
    pub byte_ids: Vec<u16>,
    /// High-half IDs returned in original allocation order.
    pub flag_ids: Vec<u16>,
    /// Low-half counter after the prefix.
    pub final_byte: u16,
    /// High-half counter after the prefix.
    pub final_flag: u16,
}

/// Successful linked execution through `DPSX+0x69A60`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Execution {
    /// Constructor and native op `0xCF` output.
    pub ready: ScriptReady,
    /// Existing actor-init output, including only executed interaction writes.
    pub prefix: InitPrefix,
    /// IDs actually committed to the level owner.
    pub level: LevelTransition,
}

impl Execution {
    /// Whole fetch count through the prefix boundary: one header plus actor-init dispatches.
    pub fn prefix_fetch_count(&self) -> usize {
        1 + self.prefix.executed
    }
}

/// Executes native first fetch and the existing actor-init prefix against one level owner.
///
/// `actor_init::run_with_level` performs each progress read and owned-ID allocation directly on
/// `level`. Effects preceding an error remain in that owner, matching the original execution order.
pub fn execute(
    resource: Resource<'_>,
    constructed: &Constructed,
    level: &mut LevelState,
    inputs: ExecutionInputs,
) -> Result<Execution, BootstrapError> {
    let ready = constructed.enter_script(resource)?;
    let initial_byte = level.next_owned_byte_id();
    let initial_flag = level.next_owned_flag_id();
    let prefix = ready.run_script_prefix_with_level(
        resource,
        LevelInitInputs {
            object: ready.constructed.native.state.clone(),
            locals: ready.constructed.frame.locals.clone(),
            property_89: inputs.property_89,
            property_47: inputs.property_47,
            floor: inputs.floor,
            level,
        },
    )?;
    let byte_count = prefix.next_owned_byte_id.wrapping_sub(initial_byte);
    let flag_count = prefix.next_owned_flag_id.wrapping_sub(initial_flag);
    let level = LevelTransition {
        initial_byte,
        initial_flag,
        byte_ids: (0..byte_count)
            .map(|index| initial_byte.wrapping_add(index))
            .collect(),
        flag_ids: (0..flag_count)
            .map(|index| initial_flag.wrapping_add(index))
            .collect(),
        final_byte: prefix.next_owned_byte_id,
        final_flag: prefix.next_owned_flag_id,
    };
    Ok(Execution {
        ready,
        prefix,
        level,
    })
}

/// A native-state handoff failure. Writes completed before the error are deliberately retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffError {
    /// The constructor's stable object identity does not match the destination actor.
    IdentityMismatch {
        /// Identity returned by the ordinary constructor.
        constructed: ObjectId,
        /// Destination actor index.
        actor: usize,
        /// Object identity actually stored in that actor.
        actual: usize,
    },
    /// The destination object is not in the current native object-list order.
    ObjectNotLinked {
        /// Constructor identity absent from `World::object_order`.
        object: ObjectId,
    },
    /// Op `0xCF` did not establish the script header required at `obj+0x20`.
    MissingScriptHeader {
        /// Object whose header is absent.
        object: ObjectId,
    },
    /// The successful prefix did not retain its current property-47 value.
    MissingProperty47,
    /// Object, frame or heap access failed.
    Actor(ActorError),
    /// A reached interaction-byte write failed.
    Interaction(InteractionError),
    /// The causal progress-history ledger rejected an allocation, writer or read.
    History(crate::progress_history::HistoryError),
    /// A native floor/property adapter failed at its exact source boundary.
    Context(crate::init_context::InitContextError),
}

impl fmt::Display for HandoffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IdentityMismatch {
                constructed,
                actor,
                actual,
            } => write!(
                f,
                "constructed object {} does not match actor {actor} at object {actual}",
                constructed.0
            ),
            Self::ObjectNotLinked { object } => {
                write!(f, "constructed object {} is not linked", object.0)
            }
            Self::MissingScriptHeader { object } => {
                write!(f, "object {} has no op-0xCF script header", object.0)
            }
            Self::MissingProperty47 => write!(f, "property 47 is unavailable after actor init"),
            Self::Actor(error) => write!(f, "native handoff: {error}"),
            Self::Interaction(error) => write!(f, "native interaction handoff: {error}"),
            Self::History(error) => write!(f, "native progress history: {error}"),
            Self::Context(error) => write!(f, "native init context: {error}"),
        }
    }
}

impl std::error::Error for HandoffError {}

impl From<ActorError> for HandoffError {
    fn from(error: ActorError) -> Self {
        Self::Actor(error)
    }
}

impl From<InteractionError> for HandoffError {
    fn from(error: InteractionError) -> Self {
        Self::Interaction(error)
    }
}

impl From<crate::progress_history::HistoryError> for HandoffError {
    fn from(error: crate::progress_history::HistoryError) -> Self {
        Self::History(error)
    }
}

impl From<crate::init_context::InitContextError> for HandoffError {
    fn from(error: crate::init_context::InitContextError) -> Self {
        Self::Context(error)
    }
}

fn heap_offset(base: u32, index: usize, stride: u32, what: &str) -> Result<u32, ActorError> {
    let index = u32::try_from(index)
        .map_err(|_| ActorError::Range(format!("{what} index overflows native heap")))?;
    let displacement = index
        .checked_mul(stride)
        .ok_or_else(|| ActorError::Range(format!("{what} displacement overflows native heap")))?;
    base.checked_add(displacement)
        .ok_or_else(|| ActorError::Range(format!("{what} address overflows native heap")))
}

fn init_value(value: crate::actor_init::Value) -> Value {
    match value {
        crate::actor_init::Value::Int(value) => Value::Int(value),
        crate::actor_init::Value::Dpsx(crate::actor_init::DpsxOffset(offset)) => {
            Value::Ptr(Ptr::Dpsx(offset))
        }
    }
}

fn optional_ptr(offset: Option<crate::actor_init::DpsxOffset>) -> Value {
    offset.map_or(Value::ZERO, |crate::actor_init::DpsxOffset(offset)| {
        Value::Ptr(Ptr::Dpsx(offset))
    })
}

struct NativeFieldEffects<'a> {
    object: &'a crate::actor_init::ObjectState,
    locals: &'a [crate::actor_init::Value],
    stack: &'a [crate::actor_init::Value],
    pc: u32,
    pair_request: bool,
    interaction_bytes: &'a std::collections::BTreeMap<i32, u8>,
    skip_interaction_index: Option<i32>,
    property_47: Option<i32>,
}

fn apply_native_fields(
    world: &mut World,
    actor: usize,
    ready: &ScriptReady,
    effects: NativeFieldEffects<'_>,
) -> Result<(), HandoffError> {
    let NativeFieldEffects {
        object,
        locals,
        stack: live_stack,
        pc,
        pair_request,
        interaction_bytes,
        skip_interaction_index,
        property_47,
    } = effects;
    let native = &ready.constructed.native;
    let script_header = native
        .script_header
        .ok_or(HandoffError::MissingScriptHeader {
            object: ready.constructed.object,
        })?;
    let frame = heap_offset(0, ready.constructed.frame.base_word as usize, 4, "frame")?;
    let base_sp = ready.constructed.record.frame_base_words;
    let live_count = u32::try_from(live_stack.len())
        .map_err(|_| ActorError::Range("native operand stack length".into()))?;
    if live_count > 20 {
        return Err(
            ActorError::Range("native operand stack exceeds constructor area".into()).into(),
        );
    }
    let sp = base_sp
        .checked_add(live_count)
        .ok_or_else(|| ActorError::Range("native operand stack offset".into()))?;
    let stack = heap_offset(frame, sp as usize, 4, "value stack")?;
    let event_base = heap_offset(0, ready.constructed.frame.event_word as usize, 4, "event")?;
    {
        let ac = world.actor_mut(actor)?;
        ac.frame = frame;
        ac.sp = sp;
        ac.obj.set_value(0, Value::Ptr(Ptr::Dpsx(pc)))?;
        ac.obj.set_value(4, Value::Ptr(Ptr::Heap(stack)))?;
        ac.obj.set_value(8, Value::Ptr(Ptr::Heap(frame)))?;
        ac.obj.set_value(0xA8, Value::Ptr(Ptr::Heap(event_base)))?;
        ac.obj
            .set_value(0x20, Value::Ptr(Ptr::Dpsx(script_header.0)))?;
        // 397B4/397B8: the parameter block is embedded at obj+E8.
        ac.obj.set_value(
            0xE4,
            Value::Ptr(Ptr::Field {
                actor,
                offset: 0xE8,
            }),
        )?;
        // 39824 and the 39490 call delay slot at 39B30 clear these constructor fields.
        ac.obj.set_u32(0xA4, 0)?;
        ac.obj.set_u16(0xAC, 0)?;
        ac.obj.set_value(0x18, optional_ptr(native.second_path))?;
        for (offset, value) in [
            (0x44, native.draw_position[0]),
            (0x48, native.draw_position[1]),
            (0x4C, native.draw_position[2]),
        ] {
            ac.obj.set_u32(offset, value as u32)?;
        }
        if let Some(property_47) = property_47 {
            ac.obj.set_u32(0xE8, property_47 as u32)?;
        }
        // 3992C initializes B0 independently; property 52 addresses E4+10 = F8.
        ac.obj.set_u32(0xB0, 0x1000)?;
        ac.obj.set_u32(0xB4, 0x8000)?;
        ac.obj.set_u32(0xB8, 0)?;
        ac.obj.set_u32(0xBC, 0)?;
        ac.obj.set_u8(0xAE, ready.constructed.record.event_count)?;
        ac.obj.set_u8(0xC0, native.byte_c0)?;
        ac.obj.set_u8(0xC1, native.byte_c1)?;
        for (index, value) in native.matrix.iter().copied().enumerate() {
            let offset = heap_offset(0x64, index, 2, "rotation matrix")?;
            ac.obj.set_u16(offset, value as u16)?;
        }
    }
    crate::init_context::write_prefix_object(world, actor, object)?;
    for (index, local) in locals.iter().copied().enumerate() {
        let offset = heap_offset(frame, index, 4, "local")?;
        world.heap.set_value(offset, init_value(local))?;
    }
    let stack_base = heap_offset(frame, base_sp as usize, 4, "operand stack")?;
    for (index, value) in live_stack.iter().copied().enumerate() {
        let offset = heap_offset(stack_base, index, 4, "operand")?;
        world.heap.set_value(offset, init_value(value))?;
    }
    for (slot, values) in object.event_slots.iter().enumerate() {
        for (word, value) in values.words.iter().copied().enumerate() {
            let slot_base = heap_offset(event_base, slot, 16, "event slot")?;
            let offset = heap_offset(slot_base, word, 4, "event word")?;
            // The complete original slot is copied, including kind-40's unconverted tail.
            world.heap.set_u32(offset, value as u32)?;
        }
    }
    if pair_request {
        world.engine.pair_request = 1;
    }
    for (index, value) in interaction_bytes {
        if skip_interaction_index == Some(*index) {
            continue;
        }
        let fixed_index = index
            .checked_shl(12)
            .ok_or(InteractionError::AddressOutOfRange {
                index: *index,
                address: i64::from(*index) << 12,
            })?;
        world.interaction.write_fixed(
            fixed_index,
            i32::from(*value)
                .checked_shl(12)
                .ok_or_else(|| ActorError::Range("interaction value shift".into()))?,
        )?;
    }
    Ok(())
}

/// Writes constructor and op-0xCF fields before actor init, preserving residual parameter history.
pub fn apply_native_construction(
    world: &mut World,
    actor: usize,
    ready: &ScriptReady,
) -> Result<(), HandoffError> {
    // These are constructor writes, not residual World inputs. Apply them only before the prefix:
    // applying them again at handoff would erase floor/contact effects produced during init.
    let native = &ready.constructed.native;
    let ac = world.actor_mut(actor)?;
    // 397C4..397F8: exact widths of the embedded parameter-block initialization.
    ac.obj.set_u16(0xEE, 0)?;
    ac.obj.set_u16(0xF4, 0xFFFE)?;
    ac.obj.set_u16(0x10E, 0)?;
    ac.obj.set_u32(0x110, 0x400)?;
    ac.obj.set_u8(0x106, 0)?;
    // 3980C..398DC: ordinary-record initialization; untouched adjacent bytes stay residual.
    for offset in [0x15C, 0xE0, 0xDC, 0x160, 0x164, 0x168, 0xD8, 0x138, 0x144] {
        ac.obj.set_u32(offset, 0)?;
    }
    for offset in [0x116, 0x130] {
        ac.obj.set_u16(offset, 0)?;
    }
    for offset in [0xD0, 0xD2, 0xD4, 0x140] {
        ac.obj.set_u16(offset, 0x1000)?;
    }
    ac.obj.set_u32(0x134, 0x1000)?;
    ac.obj.set_u8(0x154, 0)?;
    ac.obj.set_u8(0x156, 0xFF)?;
    ac.obj.set_u8(0x157, 0xFF)?;
    ac.obj
        .set_value(0x148, optional_ptr(native.state.current_path))?;
    if let Some(bytes) = native.bytes_158_15a {
        for (offset, byte) in [0x158, 0x159, 0x15A].into_iter().zip(bytes) {
            ac.obj.set_u8(offset, byte)?;
        }
    }
    ac.obj.set_u8(0x15B, u8::from(native.byte_15b))?;
    // 399A4..399C0: extra frame storage is absent only when the resource requests none.
    let extra_frame = if ready.constructed.record.extra_frame_words == 0 {
        Value::ZERO
    } else {
        let event_bytes = heap_offset(
            0,
            ready.constructed.frame.event_word as usize,
            4,
            "constructor event base",
        )?;
        Value::Ptr(Ptr::Heap(heap_offset(
            event_bytes,
            usize::from(ready.constructed.record.event_count),
            16,
            "constructor extra frame",
        )?))
    };
    ac.obj.set_value(0x118, extra_frame)?;
    // 39B10..39B1C copy the original position into the previous-position block.
    for (offset, value) in [
        (0x54, native.state.position[0]),
        (0x58, native.state.position[1]),
        (0x5C, native.state.position[2]),
        (0x60, native.state.word_40),
    ] {
        ac.obj.set_u32(offset, value as u32)?;
    }
    apply_native_fields(
        world,
        actor,
        ready,
        NativeFieldEffects {
            object: &ready.constructed.native.state,
            locals: &ready.constructed.frame.locals,
            stack: &[],
            pc: ready.first_fetch.entry.0,
            pair_request: false,
            interaction_bytes: &std::collections::BTreeMap::new(),
            skip_interaction_index: None,
            property_47: None,
        },
    )
}

fn apply_native_failure(
    world: &mut World,
    actor: usize,
    ready: &ScriptReady,
    failure: &mut crate::actor_init::InitFailure,
) -> Result<(), HandoffError> {
    let object = &mut failure.object;
    if matches!(
        failure.error,
        crate::actor_init::InitError::Context(
            crate::init_context::InitContextError::FloorQuery { .. }
        )
    ) {
        let current = &world.actor(actor)?.obj;
        object.position = [current.i32(0x34)?, current.i32(0x38)?, current.i32(0x3C)?];
        object.word_40 = current.i32(0x40)?;
        object.flags_9c = current.u32(0x9C)?;
        object.flags_a0 = current.u32(0xA0)?;
    }
    apply_native_fields(
        world,
        actor,
        ready,
        NativeFieldEffects {
            object,
            locals: &failure.locals,
            stack: &failure.stack,
            pc: failure.pc,
            pair_request: failure.pair_request,
            interaction_bytes: &failure.interaction_bytes,
            skip_interaction_index: None,
            property_47: None,
        },
    )
}

/// Writes the proved constructor/init fields of one execution into an already bound native actor.
///
/// This is the production field mapping shared by the owning bridge and regression fixtures. It does
/// not replace `World::interaction`, set `engine.flags_next_id`, or copy any other level counter.
/// Unknown fields are left to the native world owner instead of being filled from a checkpoint.
/// `property_47` is the current object value at `obj+0xE8`, not a global progress input.
pub fn apply_native_execution(
    world: &mut World,
    actor: usize,
    execution: &Execution,
    property_47: i32,
) -> Result<(), HandoffError> {
    apply_native_fields(
        world,
        actor,
        &execution.ready,
        NativeFieldEffects {
            object: &execution.prefix.object,
            locals: &execution.prefix.locals,
            stack: &execution.prefix.stack,
            pc: execution.prefix.pc,
            pair_request: execution.prefix.pair_request,
            interaction_bytes: &execution.prefix.interaction_bytes,
            skip_interaction_index: None,
            property_47: Some(property_47),
        },
    )
}

fn apply_attached_execution(
    world: &mut World,
    actor: usize,
    execution: &Execution,
    property_47: i32,
    history_owner: &mut Option<ProgressHistory>,
) -> Result<(), HandoffError> {
    let Some(history) = history_owner else {
        return apply_native_execution(world, actor, execution, property_47);
    };
    if world.progress_history.is_some() {
        return Err(ActorError::Range("two progress-history owners".into()).into());
    }
    let result = (|| {
        if !history.actual_reset_complete() {
            let binding = history.binding();
            for (slot, id) in [
                (
                    AllocationSlot::ByteLocal24,
                    execution.level.byte_ids.first(),
                ),
                (
                    AllocationSlot::FlagLocal25,
                    execution.level.flag_ids.first(),
                ),
                (AllocationSlot::ByteLocal27, execution.level.byte_ids.get(1)),
                (AllocationSlot::FlagLocal16, execution.level.flag_ids.get(1)),
            ] {
                let id = id.copied().ok_or_else(|| {
                    ActorError::Range(format!("missing execution ID for {slot:?}"))
                })?;
                history.record_allocation(binding, slot, id)?;
            }
            if let Some(write) = execution.prefix.indexed_write {
                history.write_byte(
                    ByteWrite {
                        binding,
                        script_pc: 0x69A5C,
                        script_word: 0x175,
                        index: write.index,
                        value: write.value,
                        writer_condition: true,
                    },
                    &mut world.interaction,
                )?;
            }
        }
        apply_native_fields(
            world,
            actor,
            &execution.ready,
            NativeFieldEffects {
                object: &execution.prefix.object,
                locals: &execution.prefix.locals,
                stack: &execution.prefix.stack,
                pc: execution.prefix.pc,
                pair_request: execution.prefix.pair_request,
                interaction_bytes: &execution.prefix.interaction_bytes,
                skip_interaction_index: execution.prefix.indexed_write.map(|write| write.index),
                property_47: Some(property_47),
            },
        )
    })();
    world.progress_history = history_owner.take();
    result
}

/// One actual instruction fetched by the shared VM after the actor-init boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VmFetch {
    /// DPSX byte offset.
    pub pc: u32,
    /// Raw instruction word.
    pub word: u32,
}

/// Why one shared-VM call returned successfully.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum VmStop {
    /// Script yield bit stopped the call.
    Yielded {
        /// Next script position.
        pc: u32,
    },
    /// Object stop/removal bit stopped the call.
    Stopped {
        /// Next script position.
        pc: u32,
    },
    /// The entry wait path ended the call without a fetch; its counter may have reached zero.
    Waiting {
        /// Current script position.
        pc: u32,
    },
}

/// Actual fetch window and result of one post-prefix call to the existing VM.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubsequentExecution {
    /// Every fetched word, including an unsupported word whose handler failed.
    pub fetches: Vec<VmFetch>,
    /// Successful stop or the exact shared-VM frontier.
    pub outcome: Result<VmStop, ActorError>,
}

struct Recorder {
    fetches: Vec<VmFetch>,
}

impl vm::Observer for Recorder {
    fn fetch(&mut self, _: &World, _: usize, pc: u32, word: u32, _: [crate::value::Value; 4]) {
        self.fetches.push(VmFetch { pc, word });
    }
}

fn run_with_recorder(
    world: &mut World,
    actor: usize,
    run: impl FnOnce(&mut World, &mut dyn vm::Observer) -> Result<(), ActorError>,
) -> SubsequentExecution {
    let mut recorder = Recorder {
        fetches: Vec::new(),
    };
    let result = run(world, &mut recorder);
    let outcome = result.and_then(|()| {
        let ac = world.actor(actor)?;
        let pc = match ac.obj.value(0)? {
            Value::Ptr(Ptr::Dpsx(pc)) => pc,
            _ => 0,
        };
        let flags = ac.obj.u32(0x9C)?;
        if recorder.fetches.is_empty() && flags & 0x10 == 0 {
            Ok(VmStop::Waiting { pc })
        } else if flags & 0x10 != 0 {
            Ok(VmStop::Stopped { pc })
        } else {
            Ok(VmStop::Yielded { pc })
        }
    });
    SubsequentExecution {
        fetches: recorder.fetches,
        outcome,
    }
}

/// Continues the same object in the coordinator's shared world through the existing game VM.
///
/// No opcode is emulated here. An unsupported post-prefix instruction is returned with the complete
/// fetch list rather than being skipped or replaced by a fabricated yield. This legacy entry point
/// retains the old World-owned counters; [`BootstrapOwner`] uses [`VmWithLevel`] instead.
pub fn run_subsequent(world: &mut World, actor: usize) -> SubsequentExecution {
    run_with_recorder(world, actor, |world, observer| {
        vm::run(world, actor, observer)
    })
}

/// Shared-VM integration seam that receives the same mutable level owner used by actor init.
///
/// Implementations must route properties 126/127 and operations 0x174/0x176/0x1BA (and any other
/// progress/owned-ID consumers) through `level`. Copying these counters into `World::interaction`
/// or `World::engine` before a call is not an implementation of this contract.
pub trait VmWithLevel {
    /// Runs one ordinary `fn_0003C1BC` call without introducing a second level-state owner.
    fn run_with_level(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError>;
}

/// Production ordinary VM that threads the bootstrap's one level owner through every consumer.
#[derive(Clone, Copy, Debug, Default)]
pub struct SharedVm;

impl VmWithLevel for SharedVm {
    fn run_with_level(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        vm::run_with_level(world, level, actor, observer)
    }
}

/// Observable lifecycle of one consuming bootstrap owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerStage {
    /// Constructor output exists, but op `0xCF` has not succeeded.
    Constructed,
    /// Op `0xCF` succeeded, but actor init failed; its allocations and header writes are retained.
    PrefixFailed,
    /// Actor init succeeded and the execution can be attached once.
    Executed,
    /// The execution is attached to a native World actor and can continue through [`VmWithLevel`].
    Attached,
    /// Handoff started and failed; partial World writes remain and another handoff is forbidden.
    HandoffFailed,
    /// Defensive state used only while a consuming method has exclusive access to the owner.
    Consumed,
}

/// An invalid lifecycle transition, native execution failure or handoff failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnerError {
    /// Native execution requires the progress context supplied by `new_with_progress`.
    NativeProgressRequired,
    /// An operation requiring an earlier stage was requested after its input was consumed.
    Consumed {
        /// Stage at which the rejected operation was attempted.
        stage: OwnerStage,
    },
    /// Native first-fetch or actor-init failure.
    Bootstrap(BootstrapError),
    /// Native field handoff failure.
    Handoff(HandoffError),
}

impl fmt::Display for OwnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NativeProgressRequired => {
                write!(f, "native bootstrap requires a progress context")
            }
            Self::Consumed { stage } => write!(f, "bootstrap input is consumed at {stage:?}"),
            Self::Bootstrap(error) => write!(f, "owned bootstrap: {error}"),
            Self::Handoff(error) => write!(f, "owned bootstrap handoff: {error}"),
        }
    }
}

impl std::error::Error for OwnerError {}

impl From<BootstrapError> for OwnerError {
    fn from(error: BootstrapError) -> Self {
        Self::Bootstrap(error)
    }
}

impl From<HandoffError> for OwnerError {
    fn from(error: HandoffError) -> Self {
        Self::Handoff(error)
    }
}

enum OwnerState {
    Constructed(Constructed),
    ConstructionFailed {
        ready: ScriptReady,
        error: HandoffError,
    },
    PrefixFailed {
        ready: ScriptReady,
        error: BootstrapError,
        handoff: Option<HandoffError>,
    },
    Executed(Execution),
    Attached {
        execution: Execution,
        actor: usize,
    },
    HandoffFailed {
        execution: Execution,
        error: HandoffError,
    },
}

enum OwnedLevel {
    State(LevelState),
    Native(crate::init_context::ProgressContext),
}

impl OwnedLevel {
    fn get(&self) -> &LevelState {
        match self {
            Self::State(level) => level,
            Self::Native(context) => context.level(),
        }
    }

    fn get_mut(&mut self) -> &mut LevelState {
        match self {
            Self::State(level) => level,
            Self::Native(context) => context.level_mut(),
        }
    }

    fn native(&mut self) -> Option<&mut crate::init_context::ProgressContext> {
        match self {
            Self::State(_) => None,
            Self::Native(context) => Some(context),
        }
    }
}

/// One consuming owner of constructor output, prefix effects and the resource-derived level state.
///
/// Successful op `0xCF` consumes the constructed-only stage. A later prefix error retains its
/// `ScriptReady`, typed error and every allocation already made, but cannot be retried to allocate
/// the same IDs again. The native path also applies its tracked partial ObjectState/locals/events
/// to the bound World; the legacy component adapter retains only its explicit level effects.
/// Successful handoff is one-shot. The owner never copies level counters into a World.
/// An optional [`ProgressHistory`] is moved into that same World for subsequent VM reads. Integrated
/// history allocates and writes at original execution sites, never replayed at attach; the legacy
/// component adapter retains its attach-time ledger behavior.
pub struct BootstrapOwner {
    state: Option<OwnerState>,
    level: OwnedLevel,
    property_47: Option<i32>,
    history: Option<ProgressHistory>,
}

impl BootstrapOwner {
    /// Takes ownership of one ordinary constructor output and its one level state.
    pub fn new(constructed: Constructed, level: LevelState) -> Self {
        Self {
            state: Some(OwnerState::Constructed(constructed)),
            level: OwnedLevel::State(level),
            property_47: None,
            history: None,
        }
    }

    /// Takes constructor output and a single progress/native level owner for shared-world init.
    pub fn new_with_progress(
        constructed: Constructed,
        level: crate::init_context::ProgressContext,
    ) -> Self {
        Self {
            state: Some(OwnerState::Constructed(constructed)),
            level: OwnedLevel::Native(level),
            property_47: None,
            history: None,
        }
    }

    /// Binds one source-proven causal ledger without introducing a second level owner.
    pub fn with_history(mut self, history: ProgressHistory) -> Self {
        self.history = Some(history);
        self
    }

    /// Causal ledger before its transfer into the attached World.
    pub const fn history(&self) -> Option<&ProgressHistory> {
        self.history.as_ref()
    }

    /// Current lifecycle stage.
    pub fn stage(&self) -> OwnerStage {
        match self.state.as_ref() {
            Some(OwnerState::Constructed(_)) => OwnerStage::Constructed,
            Some(OwnerState::ConstructionFailed { .. }) | Some(OwnerState::PrefixFailed { .. }) => {
                OwnerStage::PrefixFailed
            }
            Some(OwnerState::Executed(_)) => OwnerStage::Executed,
            Some(OwnerState::Attached { .. }) => OwnerStage::Attached,
            Some(OwnerState::HandoffFailed { .. }) => OwnerStage::HandoffFailed,
            None => OwnerStage::Consumed,
        }
    }

    /// The single level owner, including allocations retained after an error.
    pub fn level(&self) -> &LevelState {
        self.level.get()
    }

    /// Successful execution, retained for diagnostics after handoff success or failure.
    pub fn execution(&self) -> Option<&Execution> {
        match self.state.as_ref() {
            Some(OwnerState::Executed(execution))
            | Some(OwnerState::Attached { execution, .. })
            | Some(OwnerState::HandoffFailed { execution, .. }) => Some(execution),
            _ => None,
        }
    }

    /// Op `0xCF` output, including the retained ready state after a prefix failure.
    pub fn ready(&self) -> Option<&ScriptReady> {
        match self.state.as_ref() {
            Some(OwnerState::ConstructionFailed { ready, .. })
            | Some(OwnerState::PrefixFailed { ready, .. }) => Some(ready),
            _ => self.execution().map(|execution| &execution.ready),
        }
    }

    /// Exact prefix failure retained after op `0xCF` and all prior level effects.
    pub fn prefix_error(&self) -> Option<&BootstrapError> {
        match self.state.as_ref() {
            Some(OwnerState::PrefixFailed { error, .. }) => Some(error),
            _ => None,
        }
    }

    /// Tracked partial object/frame effects of the native prefix; the legacy component adapter
    /// retains level effects but does not expose this payload.
    pub fn native_prefix_failure(&self) -> Option<&crate::actor_init::InitFailure> {
        match self.prefix_error() {
            Some(BootstrapError::NativeInit(failure)) => Some(failure.as_ref()),
            _ => None,
        }
    }

    /// Handoff failure after which partial World writes remain and retries are forbidden.
    pub fn handoff_error(&self) -> Option<&HandoffError> {
        match self.state.as_ref() {
            Some(OwnerState::ConstructionFailed { error, .. })
            | Some(OwnerState::HandoffFailed { error, .. })
            | Some(OwnerState::PrefixFailed {
                handoff: Some(error),
                ..
            }) => Some(error),
            _ => None,
        }
    }

    /// Destination actor after a successful handoff.
    pub fn actor(&self) -> Option<usize> {
        match self.state.as_ref() {
            Some(OwnerState::Attached { actor, .. }) => Some(*actor),
            _ => None,
        }
    }

    fn consumed(&self) -> OwnerError {
        OwnerError::Consumed {
            stage: self.stage(),
        }
    }

    fn validate_history_for(&self, constructed: &Constructed) -> Result<(), HandoffError> {
        if let Some(history) = &self.history {
            let binding = history.actual_binding(constructed.object).ok_or(
                crate::progress_history::HistoryError::UnknownActor {
                    actor: constructed.object,
                },
            )?;
            if binding.record_offset != constructed.record.offset {
                return Err(crate::progress_history::HistoryError::Record {
                    expected: constructed.record.offset,
                    actual: binding.record_offset,
                }
                .into());
            }
        }
        Ok(())
    }

    /// Executes op `0xCF` and the native prefix once against the owned level state.
    pub fn execute(
        &mut self,
        resource: Resource<'_>,
        inputs: ExecutionInputs,
    ) -> Result<(), OwnerError> {
        let constructed = match self.state.as_ref() {
            Some(OwnerState::Constructed(constructed)) => constructed,
            _ => return Err(self.consumed()),
        };
        self.validate_history_for(constructed)?;
        let ready = constructed.enter_script(resource)?;
        let initial_byte = self.level.get().next_owned_byte_id();
        let initial_flag = self.level.get().next_owned_flag_id();
        self.property_47 = Some(inputs.property_47);
        let prefix = ready.run_script_prefix_with_level(
            resource,
            LevelInitInputs {
                object: ready.constructed.native.state.clone(),
                locals: ready.constructed.frame.locals.clone(),
                property_89: inputs.property_89,
                property_47: inputs.property_47,
                floor: inputs.floor,
                level: self.level.get_mut(),
            },
        );
        match prefix {
            Ok(prefix) => {
                let byte_count = prefix.next_owned_byte_id.wrapping_sub(initial_byte);
                let flag_count = prefix.next_owned_flag_id.wrapping_sub(initial_flag);
                let transition = LevelTransition {
                    initial_byte,
                    initial_flag,
                    byte_ids: (0..byte_count)
                        .map(|index| initial_byte.wrapping_add(index))
                        .collect(),
                    flag_ids: (0..flag_count)
                        .map(|index| initial_flag.wrapping_add(index))
                        .collect(),
                    final_byte: prefix.next_owned_byte_id,
                    final_flag: prefix.next_owned_flag_id,
                };
                self.state = Some(OwnerState::Executed(Execution {
                    ready,
                    prefix,
                    level: transition,
                }));
                Ok(())
            }
            Err(error) => {
                self.state = Some(OwnerState::PrefixFailed {
                    ready,
                    error: error.clone(),
                    handoff: None,
                });
                Err(OwnerError::Bootstrap(error))
            }
        }
    }

    /// Executes CF and actor init on the constructor-bound world with native floor/property calls.
    ///
    /// Construction is attached before the prefix so the floor adapter reads current object state
    /// and collision geometry rather than a prepared result. Failure retains completed CF/level effects.
    pub fn execute_native(
        &mut self,
        resource: Resource<'_>,
        world: &mut World,
        actor: usize,
    ) -> Result<(), OwnerError> {
        if !matches!(self.level, OwnedLevel::Native(_)) {
            return Err(OwnerError::NativeProgressRequired);
        }
        let constructed = match self.state.as_ref() {
            Some(OwnerState::Constructed(constructed)) => constructed,
            _ => return Err(self.consumed()),
        };
        self.validate_history_for(constructed)?;
        if self.history.is_some() && world.progress_history.is_some() {
            return Err(HandoffError::Actor(ActorError::Range(
                "two progress-history owners".into(),
            ))
            .into());
        }
        let object = constructed.object;
        let actual = world.actor(actor).map_err(HandoffError::from)?.object;
        if actual != object.0 || world.actor_of(object.0) != Some(actor) {
            return Err(HandoffError::IdentityMismatch {
                constructed: object,
                actor,
                actual,
            }
            .into());
        }
        if !world.object_order.contains(&object.0) {
            return Err(HandoffError::ObjectNotLinked { object }.into());
        }
        let ready = constructed.enter_script(resource)?;
        if let Err(error) = apply_native_construction(world, actor, &ready) {
            self.state = Some(OwnerState::ConstructionFailed {
                ready,
                error: error.clone(),
            });
            return Err(OwnerError::Handoff(error));
        }
        let initial_byte = self.level.get().next_owned_byte_id();
        let initial_flag = self.level.get().next_owned_flag_id();
        let level = match self.level.native() {
            Some(level) => level,
            None => return Err(self.consumed()),
        };
        let mut native = crate::init_context::InitContext::new(world, actor);
        let inputs = crate::actor_init::NativeInitInputs {
            object: ready.constructed.native.state.clone(),
            locals: ready.constructed.frame.locals.clone(),
            level,
            native: &mut native,
        };
        let prefix = if let Some(history) = self.history.as_mut() {
            let binding = history
                .actual_binding(object)
                .ok_or(crate::progress_history::HistoryError::UnknownActor { actor: object })
                .map_err(HandoffError::from)?;
            ready.run_script_prefix_with_native_history(resource, inputs, history, binding)
        } else {
            ready.run_script_prefix_with_native(resource, inputs)
        };
        match prefix {
            Ok(prefix) => {
                let byte_count = prefix.next_owned_byte_id.wrapping_sub(initial_byte);
                let flag_count = prefix.next_owned_flag_id.wrapping_sub(initial_flag);
                let transition = LevelTransition {
                    initial_byte,
                    initial_flag,
                    byte_ids: (0..byte_count)
                        .map(|index| initial_byte.wrapping_add(index))
                        .collect(),
                    flag_ids: (0..flag_count)
                        .map(|index| initial_flag.wrapping_add(index))
                        .collect(),
                    final_byte: prefix.next_owned_byte_id,
                    final_flag: prefix.next_owned_flag_id,
                };
                self.state = Some(OwnerState::Executed(Execution {
                    ready,
                    prefix,
                    level: transition,
                }));
                Ok(())
            }
            Err(mut error) => {
                let handoff = match &mut error {
                    BootstrapError::NativeInit(failure) => {
                        apply_native_failure(world, actor, &ready, failure).err()
                    }
                    _ => None,
                };
                self.state = Some(OwnerState::PrefixFailed {
                    ready,
                    error: error.clone(),
                    handoff: handoff.clone(),
                });
                match handoff {
                    Some(error) => Err(OwnerError::Handoff(error)),
                    None => Err(OwnerError::Bootstrap(error)),
                }
            }
        }
    }

    /// Transfers the proved native fields to the constructor-identified actor exactly once.
    ///
    /// Identity validation happens before any write and leaves the execution reusable. Once field
    /// writes begin, any error consumes the handoff and retains the partial World effects.
    pub fn attach(&mut self, world: &mut World, actor: usize) -> Result<(), OwnerError> {
        let object = match self.state.as_ref() {
            Some(OwnerState::Executed(execution)) => {
                self.validate_history_for(&execution.ready.constructed)?;
                execution.ready.constructed.object
            }
            _ => return Err(self.consumed()),
        };
        if self.history.is_some() && world.progress_history.is_some() {
            return Err(HandoffError::Actor(ActorError::Range(
                "two progress-history owners".into(),
            ))
            .into());
        }
        let actual = world.actor(actor).map_err(HandoffError::from)?.object;
        if actual != object.0 || world.actor_of(object.0) != Some(actor) {
            return Err(HandoffError::IdentityMismatch {
                constructed: object,
                actor,
                actual,
            }
            .into());
        }
        if !world.object_order.contains(&object.0) {
            return Err(HandoffError::ObjectNotLinked { object }.into());
        }
        let property_47 = if matches!(self.level, OwnedLevel::Native(_)) {
            crate::init_context::InitContext::new(world, actor)
                .property_47()
                .map_err(HandoffError::from)?
        } else {
            self.property_47.ok_or(HandoffError::MissingProperty47)?
        };
        let state = self.state.take();
        let execution = match state {
            Some(OwnerState::Executed(execution)) => execution,
            other => {
                self.state = other;
                return Err(self.consumed());
            }
        };
        match apply_attached_execution(world, actor, &execution, property_47, &mut self.history) {
            Ok(()) => {
                self.state = Some(OwnerState::Attached { execution, actor });
                Ok(())
            }
            Err(error) => {
                self.state = Some(OwnerState::HandoffFailed {
                    execution,
                    error: error.clone(),
                });
                Err(OwnerError::Handoff(error))
            }
        }
    }

    /// Continues the attached object through the ordinary VM with the same owned level state.
    pub fn run_subsequent<V: VmWithLevel + ?Sized>(
        &mut self,
        world: &mut World,
        vm: &mut V,
    ) -> Result<SubsequentExecution, OwnerError> {
        let actor = self.actor().ok_or_else(|| self.consumed())?;
        let level = self.level.get_mut();
        Ok(run_with_recorder(world, actor, |world, observer| {
            vm.run_with_level(world, level, actor, observer)
        }))
    }
}
