//! First post-loader object execution over the ordinary script VM.
//!
//! [`InitialExecution`] consumes a real [`Constructed`] object once, applies its op-`0xCF`
//! header through [`Constructed::enter_script`], and runs animation/event callbacks and
//! [`vm::run_with_level`] in the caller's current object-list order. It is not a bytecode
//! interpreter. [`InitialVm`] is a bounded compatibility bridge for raw-backed handlers that the
//! shared VM does not dispatch yet: wrapping unary `0x46`, op `0x86`, global properties 88/89, the
//! property-156 address, own-flag op `0x1B9`, the inline-`0xE2` subset of op `0x02`, the
//! property-157 store, descriptor template reset `0x18B`, descriptor setters
//! `0x190`/`0x19C`/`0x19D`/`0x19E`/`0x19F`, and node create-or-share op `0x18E`. Property 137 uses
//! the existing engine-word owner. Reached `0x1AD`/`0x1B0`/`0x1E2` use the bounded next-call
//! component and its single mutable payload owner, supplied either by the caller or by a
//! frame-backed `World.heap`. In the integrated first-callback path the ordinary operand stack and
//! locals use that same owner; no independent mutable mirror is retained. Reached `0x173`/`0x174`
//! wrappers read the same initial-memory owner and retain their ordered stack stores; `0x173` stays
//! behind an explicit-input policy gate until its reaching writer history is established. Reached
//! `0xE3` writes the existing engine-word owner. Opcode `0x206` remains a typed resource-owner
//! frontier rather than an unknown opcode. Every fetch and all other operations still execute in
//! the ordinary VM, and unsupported operations remain terminal. This does not claim a general
//! alias for other scenes, arbitrary guest pointers or opcode `0x1AF`.
//!
//! The progress copy and properties 88/89/156 use the caller's single
//! [`crate::level_state::InitialMemory`] owner; current/saved arrays are not mirrored in this bridge.
//! Neither checkpoint memory nor implicit zero history is manufactured here. The object record,
//! list links, VM globals, residual frame storage, property-157 word, initial memory and descriptor
//! record state remain caller inputs. This module does not run physics or post phases and does not
//! claim a complete object phase or native level initialization. The reached 147 prefix additionally
//! covers `0x82`/`0xD3`/`0x14C`/`0x5A`/`0x59`/`0x2A` and the zero-operand D9 inline prefix; D9 still
//! stops before dynamic construction and relink at `0x39618`.

mod begin036;
pub use begin036::FrameBeginEvent;
mod zone036;
pub use zone036::SoundZoneInputs;
mod fade036;
mod graphics036;
mod light056;
mod next_callbacks;
mod outer038;
mod own_byte045;
mod post_state036;
mod scene038;
mod story052;
pub use fade036::FadeEvent;
pub use outer038::{OuterLeaveEvent, ReloadOwners};
mod dialogue036;
mod presentation036;
mod text036;
mod ui036;
pub use graphics036::GraphicsReport;
pub use post_state036::PostStateEvent;
pub use presentation036::{FrameEndEvent, FrameOperation};
pub use ui036::UiEvent;

pub use next_callbacks::NextCallbackReport;

use std::fmt;
use std::rc::Rc;

use crate::actor_bootstrap::{
    BootstrapError, Constructed, HeaderFetch, ObjectId, Resource, ScriptReady,
};
use crate::bootstrap_execution::{HandoffError, VmStop, VmWithLevel, apply_native_construction};
use crate::effect_nodes::{NodeAcquisition, Store, TEMPLATE_ADDRESS, node_address};
use crate::effects::{DESCRIPTOR_BYTES, Descriptor, Owner};
use crate::initial_callback_bridge::WorldCallbackExitOwner;
use crate::initial_callback_exit::{InitialCallbackExit, Op1faReport, Op8aReport};
use crate::initial_objects::FrameBlocks;
use crate::initial_objects::{GuestObjectLayout, InitialState};
use crate::initial_resource_call::{
    CharacterClasses, InitialResourceCall, OP206_CLASS_TABLE, ResourceCallError,
    ResourceCallOutcome, ResourceStore, ResourceStoreTarget, ResourceVmState,
};
use crate::initial_resource_owner::InitialResourceOwner;
use crate::initial_script_calls::{
    InitialScriptCalls, OP1B0_STORE_PC, OP1E2_STORE_PC, Op1adReport, Op1b0Report, Op1e2Report,
};
use crate::level_state::{LevelState, ProgressFlagId};
use crate::startup_events::{StartupFailure, StartupRecorder};
use crate::startup_lifecycle::OwnerKey;
use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, Site, anim, vm};

/// First post-header instruction of the first constructed object (`DPSX+0x612FC`).
pub const FIRST_OBJECT_SCRIPT_ENTRY: u32 = 0x0006_12FC;
/// Object-phase call site, after the resource loader has returned.
pub const OBJECT_VM_CALL_PC: u32 = 0x0003_AD88;
/// Dispatch-table entry of op `0x46`.
pub const OP46_TABLE_ENTRY: u32 = 0x0007_0080;
/// Native handler of op `0x46`.
pub const OP46_HANDLER_PC: u32 = 0x0004_176C;
/// Dispatch-table entry of op `0x173`.
pub const OP173_TABLE_ENTRY: u32 = 0x0007_0534;
/// Native wrapper of op `0x173`.
pub const OP173_HANDLER_PC: u32 = 0x0003_D160;
/// Signed-byte reader called by op `0x173`.
pub const OP173_READER_PC: u32 = 0x0001_6DA0;
/// Dispatch-table entry of op `0x174`.
pub const OP174_TABLE_ENTRY: u32 = 0x0007_0538;
/// Native wrapper of op `0x174`.
pub const OP174_HANDLER_PC: u32 = 0x0003_D1B0;
/// Progress-flag reader called by op `0x174`.
pub const OP174_READER_PC: u32 = 0x0001_6DB8;
/// Dispatch-table entry of op `0xE3`.
pub const OPE3_TABLE_ENTRY: u32 = 0x0007_02F4;
/// Native wrapper of op `0xE3`.
pub const OPE3_HANDLER_PC: u32 = 0x0004_0160;
/// Mutable engine word written by op `0xE3`.
pub const OPE3_GLOBAL_ADDRESS: u32 = 0x0007_F794;
/// Dispatch-table entry of op `0x86`.
pub const OP86_TABLE_ENTRY: u32 = 0x0007_0180;
/// Native handler of op `0x86`.
pub const OP86_HANDLER_PC: u32 = 0x0004_7ADC;
/// Number of 32-bit words copied by op `0x86`.
pub const OP86_WORDS: usize = 416;
/// Number of 16-byte loop iterations in `0x47AF0..0x47B18`.
pub const OP86_CHUNKS: usize = 104;
/// Destination word overwritten with `0x4000` in the `JR` delay slot at `0x47B28`.
pub const OP86_OVERRIDE_INDEX: usize = 367;
/// Global property-address result for property 156 (`0x41B14..0x41B1C`).
pub const PROPERTY_156_ADDRESS: u32 = 0x0008_485C;
/// Global property-address result for property 157 (`0x41B20..0x41B34`).
pub const PROPERTY_157_ADDRESS: u32 = 0x0007_DB28;
/// Dispatch-table entry of op `0x18B`.
pub const OP18B_TABLE_ENTRY: u32 = 0x0007_0594;
/// Native wrapper of op `0x18B`.
pub const OP18B_HANDLER_PC: u32 = 0x0005_4AF8;
/// Template-reset callee of the op-`0x18B` wrapper.
pub const OP18B_RESET_PC: u32 = 0x0005_4564;
/// Byte-wise memory-fill callee used by the template reset.
pub const OP18B_MEMSET_PC: u32 = 0x0006_57BC;
/// Dispatch-table entry of op `0x190`.
pub const OP190_TABLE_ENTRY: u32 = 0x0007_05A8;
/// Native wrapper of op `0x190`.
pub const OP190_HANDLER_PC: u32 = 0x0005_4CB4;
/// Halfword-writing callee of the op-`0x190` wrapper.
pub const OP190_WRITE_PC: u32 = 0x0005_4694;
/// Native wrapper of op `0x19C`.
pub const OP19C_HANDLER_PC: u32 = 0x0005_51A8;
/// Native wrapper of op `0x19D`.
pub const OP19D_HANDLER_PC: u32 = 0x0005_51E4;
/// Native wrapper of op `0x19E`.
pub const OP19E_HANDLER_PC: u32 = 0x0005_5220;
/// Dispatch-table entry of op `0x19F`.
pub const OP19F_TABLE_ENTRY: u32 = 0x0007_05E4;
/// Native wrapper of op `0x19F`.
pub const OP19F_HANDLER_PC: u32 = 0x0005_525C;
/// Signed range-update callee of op `0x19F`.
pub const OP19F_RANGE_PC: u32 = 0x0005_4A48;
/// Dispatch-table entry of op `0x18E`.
pub const OP18E_TABLE_ENTRY: u32 = 0x0007_05A0;
/// Native wrapper of op `0x18E`.
pub const OP18E_HANDLER_PC: u32 = 0x0005_4B6C;
/// Template-flag normalization callee of op `0x18E`.
pub const OP18E_NORMALIZE_PC: u32 = 0x0005_38E8;
/// Free-node allocation callee of op `0x18E`.
pub const OP18E_ALLOCATE_PC: u32 = 0x0005_3AB0;
/// Byte-comparison callee used to find equal in-use descriptors.
pub const OP18E_COMPARE_PC: u32 = 0x0006_752C;

// Original first-B inventory: 80 prior + 7 through 206 + 64*(206+1B0) + 4*1FA + 8A.
// Includes deferred inline handlers that do not emit an InitialNative completion.
// CauldronContinue's 63678..6376C emits 64 particles without yielding, each with
// five effect bridge calls. Keep a finite bound above that original batch.
const MAX_BRIDGE_HANDLERS: usize = 1024;

/// Explicit initial-execution input outside the shared [`crate::level_state::InitialMemory`] owner.
///
/// Current/saved words and property 156 are not duplicated here. `word_7db28` remains separate
/// because it lies outside both 416-word arrays. This is a bounded component input: once the
/// initial World is installed, property 157 writes the live `World.pairs` owner instead.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialGlobals {
    word_7db28: Value,
}

/// Reaching inputs of the dynamic-constructor component; these are not recovered boot history.
#[derive(Clone, Copy, Debug)]
pub struct StartupInputs {
    /// Standalone request metadata retained for compatibility with the common factory request.
    /// The shared dynamic constructor reads these globals from World at the source PCs instead.
    pub constructor_globals: crate::object_factory::ConstructorGlobals,
    /// Compatibility addresses of the same native object pools.
    pub object_layout: GuestObjectLayout,
}

struct StartupContext<'a> {
    initial: &'a mut InitialState,
    inputs: StartupInputs,
}

impl InitialGlobals {
    /// Takes the reaching property-157 input.
    pub const fn new(word_7db28: Value) -> Self {
        Self { word_7db28 }
    }

    /// Current native word addressed by property 157.
    pub const fn word_7db28(&self) -> Value {
        self.word_7db28
    }
}

fn missing_memory(operation: &str, site: Site) -> ActorError {
    ActorError::Unsupported {
        what: format!("{operation} requires the shared initial-memory owner"),
        site: Some(site),
    }
}

fn global_property(level: &LevelState, property: i32, site: Site) -> Result<i32, ActorError> {
    let memory = level
        .initial_memory()
        .ok_or_else(|| missing_memory("initial global property read", site))?;
    let value = match property {
        // 42504/42510: LBU844C1, then SLL12 (the current team argument).
        87 => memory.read_current_u8(0x0008_44C1).map(u32::from),
        // 0x42514/0x42518: LBU 0x844C2, then SLL 12.
        88 => memory.read_current_u8(0x0008_44C2).map(u32::from),
        // 0x42528/0x4252C: LHU 0x844C4, then SLL 12.
        89 => memory.read_current_u16(0x0008_44C4).map(u32::from),
        _ => {
            return Err(ActorError::Range(format!(
                "initial global property {property} has no source address"
            )));
        }
    }
    .map_err(|error| ActorError::Unsupported {
        what: error.to_string(),
        site: Some(site),
    })?;
    Ok((value << 12) as i32)
}

fn execute_op86(level: &mut LevelState, site: Site) -> Result<Op86Report, ActorError> {
    let memory = level
        .initial_memory_mut()
        .ok_or_else(|| missing_memory("op0x86", site))?;
    // The original copy transports unknown byte lanes unchanged; it performs no arithmetic
    // on their values. A copy must never turn opaque incoming bytes into known zeroes.
    memory.copy_current_to_saved();
    memory
        .write_saved_u32(
            crate::level_state::INITIAL_SAVED_ADDRESS
                .wrapping_add((OP86_OVERRIDE_INDEX as u32).wrapping_mul(4)),
            0x4000,
        )
        .map_err(|error| ActorError::Range(error.to_string()))?;
    Ok(Op86Report {
        copied_words: OP86_WORDS,
        copied_chunks: OP86_CHUNKS,
        override_index: OP86_OVERRIDE_INDEX,
        override_word: 0x4000,
    })
}

/// Observable effects of the complete op-`0x86` native handler.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op86Report {
    /// Number of source words copied before the delay-slot override.
    pub copied_words: usize,
    /// Number of original four-load/four-store loop iterations.
    pub copied_chunks: usize,
    /// Destination index written after the final loop iteration.
    pub override_index: usize,
    /// Value written by the `JR` delay slot.
    pub override_word: u32,
}

/// A handler executed by the bounded bridge after the ordinary VM returned its exact missing arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum InitialNative {
    /// Completed source sound-start wrapper with its actual service result.
    SoundStart {
        /// Invoking script instruction.
        pc: u32,
        /// Actual argument, gate and result.
        report: crate::startup_sound_start::Report,
    },
    /// Completed void sound wrapper D0 with its actual nested service outcome.
    SoundStartVoid {
        /// Invoking script instruction.
        pc: u32,
        /// Actual popped argument, gate and optional service result.
        report: crate::startup_sound_start::VoidReport,
    },
    /// Completed A7/DD start using the same native sound owner.
    SoundStartParameters {
        /// Invoking script instruction.
        pc: u32,
        /// Actual arguments, stack changes, gate and nested service result.
        report: crate::startup_sound_start::ParameterReport,
    },
    /// Completed DE start and signed result on the retained sound owner.
    SoundStartParameterResult {
        /// Script fetch PC.
        pc: u32,
        /// Actual wrapper outcome and unsigned volume.
        report: crate::startup_sound_start::ParameterResultReport,
    },
    /// Completed rectangle-path clamp from the original creation records.
    Rectangle {
        /// Invoking script instruction.
        pc: u32,
        /// Actual path, chosen record and stack result.
        report: crate::startup_rectangle::Report,
    },
    /// Completed logical sound status wrapper with its actual branch.
    SoundStatus {
        /// Invoking script instruction.
        pc: u32,
        /// Actual argument and status branch.
        report: crate::startup_sound_status::Report,
    },
    /// Completed restoration from the current creation descriptor.
    Restore {
        /// Invoking script instruction.
        pc: u32,
        /// Actual position and four descriptor words.
        report: crate::startup_restore::Report,
    },
    /// Completed event signal through the target's live event slots.
    EventSignal {
        /// Invoking script instruction.
        pc: u32,
        /// Actual target, stack and matched records.
        report: crate::startup_event_signal::Report,
    },
    /// Completed event broadcast across the primary and secondary lists.
    EventBroadcast {
        /// Invoking script instruction.
        pc: u32,
        /// Actual traversal and completed counter stores.
        report: crate::startup_event_signal::BroadcastReport,
    },
    /// Completed startup B1 self-modification and relocated literal push.
    Literal {
        /// Invoking script instruction.
        pc: u32,
        /// Actual relocated operand and resulting cursor/stack.
        report: crate::startup_literal::Report,
    },
    /// Completed source-backed graphics descriptor handler.
    Graphics {
        /// Invoking script instruction.
        pc: u32,
        /// Completed descriptor writes and diagnostics.
        report: GraphicsReport,
    },
    /// Wrapping unary negation with the original stack-pointer restore in the return delay slot.
    Unary46 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete popped word.
        input: u32,
        /// Wrapping `0 - input` written back to the same stack slot.
        result: u32,
    },
    /// Op `0x173`: one signed current-byte read and its 20.12 stack result.
    CurrentByteRead {
        /// Script instruction that invoked the reader.
        pc: u32,
        /// Byte index after the original arithmetic shift.
        index: i32,
        /// Signed byte converted to 20.12.
        value: i32,
    },
    /// Op `0x174`: one current progress-bit read and its 20.12 stack result.
    ProgressFlagRead {
        /// Script instruction that invoked the reader.
        pc: u32,
        /// Flag ID after the original arithmetic shift.
        id: ProgressFlagId,
        /// Boolean result before conversion to 20.12.
        value: bool,
    },
    /// Op `0xE3`: pop one complete word into the existing engine-word owner.
    OpE3 {
        /// Script instruction that invoked the writer.
        pc: u32,
        /// Original global address.
        address: u32,
        /// Complete stored word.
        value: u32,
    },
    /// Full op-`0x86` copy and delay-slot store.
    ProgressCopy {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Actual copy effects.
        report: Op86Report,
    },
    /// Complete op-`0x18B` template reset, including its byte-wise memset callee.
    TemplateReset {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Final 0x44 template bytes after all five post-memset stores.
        template: Descriptor,
    },
    /// Op `0x190`: one halfword selected by the low three template-flag bits.
    Op190 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Low 16 bits of the popped word.
        value: u16,
        /// Halfword slot selected by `flags & 7`.
        slot: u8,
        /// Complete flags word before the callee.
        flags: u32,
        /// Whether the branch-not-taken path stored `flags + 1`.
        flags_stored: bool,
    },
    /// Op `0x194`: three template channel bytes, cleared ranges and random-channel flag.
    Op194 {
        /// Invoking script instruction.
        pc: u32,
        /// Deepest-first values after logical shift by twelve and byte truncation.
        channels: [u8; 3],
        /// Flags read before the seven template stores.
        flags_before: u32,
    },
    /// Op `0x195`: unsigned channel bounds and their nonnegative byte ranges.
    Op195 {
        /// Invoking script instruction.
        pc: u32,
        /// Deepest-first input channel bytes.
        channels: [u8; 3],
    },
    /// Op `0x19C`: unsigned 12-bit base at `+0x36` and zero range at `+0x38`.
    Op19C {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Value of `(popped >> 12) & 0xFFF`.
        value: u16,
    },
    /// Op `0x19D`: unsigned base/range update at `+0x36`/`+0x38`.
    Op19D {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Value of `(popped >> 12) & 0xFFFF`.
        value: u16,
        /// Base halfword before the update.
        previous: u16,
        /// Stored absolute wrapping 16-bit difference.
        range: u16,
        /// Whether the input was below the old base and therefore replaced it.
        base_written: bool,
    },
    /// Op `0x19E`: signed 16-bit base at `+0x3A` and zero range at `+0x3C`.
    Op19E {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Low 16 bits of arithmetic `popped >> 12` (`SLL4` followed by delay-slot `SRA16`).
        value: i16,
    },
    /// Op `0x19F`: signed base comparison and wrapping 16-bit range at `+0x3A`/`+0x3C`.
    Op19F {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Sign-extended result of the wrapper's `SLL4`/delay-slot `SRA16` pair.
        value: i16,
        /// Signed base halfword before the update.
        previous: i16,
        /// Stored wrapping 16-bit difference.
        range: u16,
        /// Whether the signed input was below the old base and therefore replaced it.
        base_written: bool,
    },
    /// Op `0x18E`: normalized template, shared reference or allocation, and returned node word.
    Op18E {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Original search/allocation result before the wrapper's stack push.
        acquisition: NodeAcquisition,
        /// Template flags after the conditional stores of `fn_000538E8`.
        flags: u32,
    },
    /// Op `0x1F3`: normalized template and forced allocation, without descriptor sharing.
    Op1F3 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Original allocation or exhausted-list return value.
        acquisition: NodeAcquisition,
        /// Template flags after normalization.
        flags: u32,
    },
    /// Op `0x1AD`: allocation, zero-fill and compressed-pointer result through the shared frame owner.
    Op1AD {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete allocation report.
        report: Op1adReport,
    },
    /// Op `0x1B0`: one complete payload-word store.
    Op1B0 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete store report.
        report: Op1b0Report,
    },
    /// Op `0x1E2`: a complete forward byte copy or source-free no-op.
    Op1E2 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete copy report.
        report: Op1e2Report,
    },
    /// Property87,88 or89 read from the current global source, not the saved destination.
    GlobalProperty {
        /// Script instruction that invoked the getter.
        pc: u32,
        /// Property number.
        property: i32,
        /// Zero-extended and left-shifted result pushed on the operand stack.
        value: i32,
    },
    /// Property-156 address formation; the following op `0x47` executes in the ordinary VM.
    Global156Address {
        /// Script instruction that invoked the address getter.
        pc: u32,
        /// Original current-global address carried by `Ptr::Initial`.
        address: u32,
    },
    /// Op `0x1B9`, including any owned-ID allocation made before the read.
    OwnFlagRead {
        /// Script instruction that invoked the reader.
        pc: u32,
        /// ID in `obj+0xC2` used for the read.
        id: u16,
        /// Boolean result before conversion to 20.12.
        value: bool,
    },
    /// Property-157 address formation and subsequent op-`0x40` store.
    Global157Write {
        /// Script instruction that invoked the store.
        pc: u32,
        /// Complete stored word.
        value: Value,
    },
    /// Op-`0x02` inline-record skip; the variant retains its historical diagnostic name.
    InlineE2 {
        /// Op-`0x02` site.
        pc: u32,
        /// Number of records skipped.
        count: u32,
        /// Next bytecode fetch after all inline operands.
        next_pc: u32,
    },
    /// Completed reached resource lookup and optional parser result.
    Op209 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Signed 20.12 operand converted to the wrapping zero-based index.
        index: u32,
        /// Selected guest table entry.
        entry_address: u32,
        /// Guest record pointer loaded from that entry.
        record_pointer: u32,
        /// Selected tag/parser branch.
        outcome: ResourceCallOutcome,
        /// Word replacing the popped operand.
        result: u32,
    },
    /// Completed `45948` speaker-number lookup with its unsigned shifted index.
    Op1B2 {
        /// Calling bytecode instruction.
        pc: u32,
        /// Zero-based resource index after SRL12 and wrapping subtraction.
        index: u32,
        /// Selected pointer-table entry.
        entry_address: u32,
        /// Original resource record address.
        record_pointer: u32,
        /// Fixed-point speaker number, including the no-dollar zero result.
        result: u32,
    },
    /// Op `1E0`: signed operand gate and completed second-context construction.
    Dialogue {
        /// Calling script instruction.
        pc: u32,
        /// Original signed operand bits before SRA12.
        operand: u32,
        /// Selected resource index, or no call for a nonpositive operand.
        index: Option<u32>,
    },
    /// Text-draw wrappers: actual text selection and reset when the accumulator skips drawing.
    TextSkip {
        /// Calling script instruction.
        pc: u32,
        /// Wrapping zero-based resource index.
        index: u32,
        /// Selected table-entry address.
        entry_address: u32,
        /// Actual resource pointer returned by `45A84`.
        selected_pointer: u32,
        /// Actual tick accumulator tested at `45BE0`.
        accumulator: u32,
    },
    /// Text-draw wrappers: selected text measured and drawn through the retained native font owner.
    TextDraw {
        /// Calling script instruction.
        pc: u32,
        /// Wrapping resource index.
        index: u32,
        /// Actual resource pointer returned by `45A84`.
        selected_pointer: u32,
        /// Width returned by the first `1972C` call; zero for uncentered `1EE`/`1F0`.
        width: u32,
        /// Final layout coordinates and completed character calls.
        layout: crate::startup_text_layout::Report,
    },
    /// Completed reached resource lookup and optional parser result.
    Op206 {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete inline resource index.
        inline: u32,
        /// Selected guest table entry.
        entry_address: u32,
        /// Guest record pointer loaded from that entry.
        record_pointer: u32,
        /// Selected tag/parser branch.
        outcome: ResourceCallOutcome,
        /// Complete word appended to the operand stack.
        result: u32,
    },
    /// Parser-counter store in the original wrapper's CPU stack, not guest World memory.
    ResourceParserCount {
        /// Script instruction that invoked the resource handler.
        pc: u32,
        /// Original parser-counter store instruction.
        source_pc: u32,
        /// Updated parser count.
        value: u32,
    },
    /// Completed reached `0x1FA` global-store arm.
    Op1FA {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete source-derived call report.
        report: Op1faReport,
    },
    /// Completed `0x8A` through its return delay slot.
    Op8A {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Complete source-derived call report.
        report: Op8aReport,
    },
    /// Completed reached handler or D9 inline prefix from the bounded 147 continuation.
    NextCallback {
        /// Script instruction that invoked the handler.
        pc: u32,
        /// Source-derived handler report; D9 does not include a constructor result.
        report: next_callbacks::NextCallbackReport,
    },
    /// Op-CF executed at the live VM dispatch after scheduler animation/events.
    ScriptHeader {
        /// Script instruction that invoked the header handler.
        pc: u32,
        /// Actual completed header result.
        header: HeaderFetch,
    },
    /// D9 returned from its constructor using the same pool, World and frame owner.
    DynamicConstructor {
        /// Invoking script instruction.
        pc: u32,
        /// Actual nonzero object return or normal object-pool exhaustion.
        result: crate::dynamic_constructor::Construction,
    },
    /// Op211: sum of1970C glyph widths, before conversion to the fixed-point stack result.
    TextWidth {
        /// Calling script instruction.
        pc: u32,
        /// Original inline resource index.
        index: u32,
        /// Measured width in pixels.
        width: u32,
    },
    /// Op20A: actual formatted integer and its optional accumulator-gated layout.
    NumberDraw {
        /// Calling script instruction.
        pc: u32,
        /// Signed value after SRA12.
        value: i32,
        /// Completed measurement and layout, or the source accumulator skip.
        drawn: Option<(u32, crate::startup_text_layout::Report)>,
    },
    /// Op `0x1B8`: one own progress-byte write after the nullable ID allocation.
    CurrentByteWrite {
        /// Script instruction that invoked the writer.
        pc: u32,
        /// Allocated or retained byte index.
        index: i32,
        /// Low byte of the arithmetically shifted argument.
        value: u8,
    },
    /// Source447BC selected a typed light record, or the original diagnostic null result.
    LightSelection {
        /// Script instruction offset.
        pc: u32,
        /// Typed light offset, or null when neither candidate has kind2.
        result: Value,
    },
    /// Source4491C stored brightness and updated surrounding world color sets.
    LightFactor {
        /// Script instruction offset.
        pc: u32,
        /// Light record DPSX offset.
        offset: u32,
        /// Original signed brightness word.
        value: i32,
    },
    /// Op208 (`45FB4`): test the first selected text unit for zero or newline.
    Op208 {
        /// Calling bytecode instruction.
        pc: u32,
        /// Wrapping zero-based text index, absent for a nonpositive operand.
        index: Option<u32>,
        /// Fixed-point boolean returned to the operand stack.
        result: u32,
    },
}

/// Ordinary VM plus the exact initial-execution missing handlers.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct InitialVm {
    owner: crate::startup_lifecycle::OwnerIdentity,
    globals: InitialGlobals,
    events: Vec<InitialNative>,
    next_calls: InitialScriptCalls,
    resource_owner: Option<InitialResourceOwner>,
    sound_owner: Option<crate::startup_native_sound::NativeSound>,
    text_owner: Option<crate::startup_native_text::NativeText>,
    language_owner: Option<(OwnerKey, crate::startup_language_text::LanguageText)>,
    graphics_owner: Option<(OwnerKey, crate::startup_graphics_device::runtime::Retained)>,
    first_header: Option<HeaderFetch>,
    resource_call: InitialResourceCall,
    callback_exit: InitialCallbackExit,
    explicit_current_inputs: bool,
    outer_left: bool,
    effected: bool,
    control: ui036::Control,
}

struct NativeContext<'a> {
    actor: usize,
    site: Site,
    observer: &'a mut dyn vm::Observer,
}

impl InitialVm {
    /// Drops optional native-service observations without executing or resetting services.
    pub fn discard_native_diagnostics(&mut self) -> Result<(), ActorError> {
        if let Some(sound) = self.sound_owner.as_mut() {
            sound.discard_diagnostics();
        }
        if let Some((_, graphics)) = self.graphics_owner.as_mut() {
            graphics.borrow_mut()?.discard_diagnostics();
        }
        Ok(())
    }

    /// Retained graphics observation count; inspection never executes a GPU command.
    pub fn graphics_diagnostic_event_count(&self) -> Result<usize, ActorError> {
        match self.graphics_owner.as_ref() {
            Some((_, graphics)) => graphics
                .inspect()
                .map(|g| g.events().len())
                .ok_or_else(|| ActorError::Range("graphics diagnostics already borrowed".into())),
            None => Ok(0),
        }
    }

    pub(crate) fn owner_key(&self) -> OwnerKey {
        self.owner.key()
    }

    /// Creates the bridge with the explicit input held outside `LevelState::InitialMemory`.
    pub fn new(globals: InitialGlobals) -> Self {
        Self {
            owner: crate::startup_lifecycle::OwnerIdentity::default(),
            globals,
            events: Vec::new(),
            next_calls: InitialScriptCalls::new(),
            resource_owner: None,
            sound_owner: None,
            text_owner: None,
            language_owner: None,
            graphics_owner: None,
            first_header: None,
            resource_call: InitialResourceCall::new(),
            callback_exit: InitialCallbackExit::new(),
            explicit_current_inputs: false,
            outer_left: false,
            effected: false,
            control: ui036::Control::default(),
        }
    }

    pub(crate) fn check_runtime_owners(&self, world: &World) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        self.text_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?
            .check_binding(world, &self.owner.key())?;
        let (language_key, _) = self
            .language_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native language owner missing".into()))?;
        if !language_key.matches(&world.lifecycle.key()) {
            return Err(ActorError::Range(
                "native language owner belongs to another World".into(),
            ));
        }
        self.resource_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native resource owner missing".into()))?
            .table()
            .map_err(|e| ActorError::Range(e.to_string()))?;
        Ok(())
    }

    /// Installs actual initialized native sound owners once, before execution, for this World/VM pair.
    pub fn install_sound_owner(
        &mut self,
        world: &World,
        mut sound: crate::startup_native_sound::NativeSound,
    ) -> Result<(), ActorError> {
        if self.effected || self.sound_owner.is_some() {
            return Err(ActorError::Unsupported {
                what: "sound owner must be installed once before initial execution".into(),
                site: None,
            });
        }
        sound.bind(world, self.owner.key())?;
        self.sound_owner = Some(sound);
        Ok(())
    }
    /// Drains audible native output only; guest registers, clocks and execution are untouched.
    pub fn take_audio(&mut self) -> Option<crate::sound_native_machine::AudioBatch> {
        self.sound_owner.as_mut()?.take_audio()
    }

    /// Actual retained native sound owner, if installed for this initial VM.
    pub const fn sound_owner(&self) -> Option<&crate::startup_native_sound::NativeSound> {
        self.sound_owner.as_ref()
    }

    /// Inserts an external card after native start preparation.
    pub fn attach_memory_card(&mut self, path: &std::path::Path) -> Result<(), ActorError> {
        self.sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("memory card needs native sound owner".into()))?
            .attach_memory_card(path)
    }

    /// Installs a resource font/cache owner once before execution, retaining its prior native history.
    pub fn install_text_owner(
        &mut self,
        world: &World,
        mut text: crate::startup_native_text::NativeText,
    ) -> Result<(), ActorError> {
        if self.effected || self.text_owner.is_some() {
            return Err(ActorError::Range(
                "text owner must be installed once before initial execution".into(),
            ));
        }
        text.bind(world, self.owner.key())?;
        self.text_owner = Some(text);
        Ok(())
    }

    /// The actual font/cache owner; observing it performs no rendering or simulation work.
    pub const fn text_owner(&self) -> Option<&crate::startup_native_text::NativeText> {
        self.text_owner.as_ref()
    }

    /// Executes HUD `2C918` through the resource decimal format, UNIF map and retained glyph cache.
    /// The three arguments are original `a0` (x), `a1` (y), and `a2` (signed number bits).
    pub fn draw_hud_number(
        &mut self,
        world: &World,
        format: &crate::startup_hud_number::DecimalFormat,
        args: [u32; 3],
    ) -> Result<u32, ActorError> {
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        let owner = self
            .text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?;
        owner.check_binding(world, &self.owner.key())?;
        let result =
            owner.draw_hud_number(world, &self.owner.key(), format, args[0], args[1], args[2]);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Executes the retained font's `5B354` upload/used-clear/icon phase once at its source caller.
    pub fn finish_text_frame(
        &mut self,
        world: &World,
    ) -> Result<crate::startup_native_text::Frame, ActorError> {
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        let owner = self
            .text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?;
        owner.check_binding(world, &self.owner.key())?;
        let result = owner.finish_frame(world, &self.owner.key());
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Clears the retained text ordering table at the source frame-begin boundary.
    pub fn clear_text_frame(&mut self, world: &World) -> Result<(), ActorError> {
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        self.text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?
            .clear_frame(world, &self.owner.key())
    }

    /// Runs original `52684/4FE68` on this VM's retained sound owners and bound World.
    /// This is a caller-phase operation; it does not fabricate a bytecode site or advance time.
    pub fn tick_sound(
        &mut self,
        world: &mut World,
        limits: crate::sound_native_tick::Limits,
        observe: impl FnMut(crate::sound_native_table::TickEvent),
    ) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .tick(world, limits, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Advances the retained physical sound/raster owners under the explicit native timing policy.
    /// Logical sound queues run only when their original caller separately invokes `tick_sound`.
    pub fn advance_sound_to_vblank(&mut self, world: &World) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .advance_to_vblank(world);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Runs the retained SDK VSync, yielding actual physical samples at counter waits.
    pub fn sound_vsync(&mut self, world: &World, argument: u32) -> Result<u32, ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .vsync(world, argument);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Runs the reached outer-frame table service using the live resource and sound context.
    pub fn service_frame_sound(
        &mut self,
        world: &mut World,
        observe: impl FnMut(crate::startup_native_sound::Event),
    ) -> Result<crate::sound_native_table::FrameServiceReport, ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .frame_service(world, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Runs `3B954` over the actual primary and secondary links with the bound native sound owner.
    pub fn service_object_sounds(
        &mut self,
        world: &mut World,
        initial: &crate::initial_objects::InitialState,
        observe: &mut dyn FnMut(crate::startup_object_sound::Event),
    ) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        initial.check_installed_world(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .object_services(world, initial, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Executes object removal's `52CF0` on the same sound table used by its scripts.
    pub fn release_object_sound(
        &mut self,
        world: &World,
        driver: u8,
        bank: u32,
        observe: &mut dyn FnMut(crate::startup_native_sound::Event),
    ) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .release_group(world, driver, bank, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    pub(crate) fn check_sound_operation(&self, world: &World) -> Result<(), ActorError> {
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        let sound = self
            .sound_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?;
        sound.check_binding(world, &self.owner.key())?;
        Ok(())
    }

    /// Installs the unique source-derived resource owner before any execution effect.
    pub fn install_resource_owner(
        &mut self,
        owner: InitialResourceOwner,
    ) -> Result<(), ActorError> {
        if self.effected || self.resource_owner.is_some() {
            return Err(ActorError::Unsupported {
                what: "resource owner must be installed once before initial execution".into(),
                site: None,
            });
        }
        owner.table().map_err(|error| ActorError::Unsupported {
            what: format!("resource owner is not fully loaded: {error}"),
            site: None,
        })?;
        self.resource_owner = Some(owner);
        Ok(())
    }

    /// Current source-derived owner, if installed.
    pub const fn resource_owner(&self) -> Option<&InitialResourceOwner> {
        self.resource_owner.as_ref()
    }

    /// Permits op `0x173` to consume the explicit current-byte component inputs.
    ///
    /// This does not establish their reaching writers or make the run native initialization.
    /// The default retains the terminal policy gate at the first such read.
    pub fn enable_explicit_current_inputs(&mut self) {
        self.explicit_current_inputs = true;
    }

    /// Whether the explicit-input op-`0x173` component is enabled.
    pub const fn explicit_current_inputs(&self) -> bool {
        self.explicit_current_inputs
    }

    /// Separate property-157 input retained after a later frontier.
    pub const fn globals(&self) -> &InitialGlobals {
        &self.globals
    }

    /// Mutable separate input for a new run or a controlled mutation.
    pub fn globals_mut(&mut self) -> &mut InitialGlobals {
        &mut self.globals
    }

    /// Takes diagnostics without resetting global memory or any VM state.
    pub fn take_events(&mut self) -> Vec<InitialNative> {
        std::mem::take(&mut self.events)
    }

    fn emit(
        &mut self,
        world: &World,
        actor: usize,
        observer: &mut dyn vm::Observer,
        event: InitialNative,
    ) {
        self.events.push(event);
        observer.native(world, actor, &event);
    }

    fn handle(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        frames: Option<&mut FrameBlocks>,
        startup: Option<&mut StartupContext<'_>>,
        context: NativeContext<'_>,
        what: &str,
    ) -> Result<bool, ActorError> {
        let NativeContext {
            actor,
            site,
            observer,
        } = context;
        let pc = site.pc;
        let op = site.word & 0xFFFF;
        let arg = (site.word as i32) >> 16;
        match (op, arg, what) {
            (0xF9, _, "opcode 0xf9") | (0xFA, _, "opcode 0xfa") => {
                self.execute_round_restart(world, level, actor, site, observer)?;
            }
            (0x1F8 | 0x203, _, "opcode 0x1f8" | "opcode 0x203") => {
                self.execute_story_page(world, level, actor, site, observer)?;
            }
            (0x1EC, _, "opcode 0x1ec") => {
                self.execute_memory_chest(world, level, actor, site, observer)?;
            }
            (0x201, _, "opcode 0x201") => {
                self.execute_scene_select(world, level, actor, site, observer)?;
            }
            (0x172, _, "opcode 0x172") => {
                self.execute_explicit_scene_select(world, level, actor, site, observer)?;
            }
            (0x13D, 0, "opcode 0x13d") => {
                let result = light056::nearest(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::LightSelection {
                        pc: site.pc,
                        result,
                    },
                );
            }
            (0x13E, 0, "opcode 0x13e") => {
                let (offset, value) = light056::factor(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::LightFactor {
                        pc: site.pc,
                        offset,
                        value,
                    },
                );
            }
            (0x173, 0, "opcode 0x173") => {
                if !self.explicit_current_inputs
                    && !world
                        .progress_history
                        .as_ref()
                        .is_some_and(|history| history.actual_reset_complete())
                {
                    return Err(ActorError::Unsupported {
                        what:
                            "op0x173 current-byte reaching history is not established (policy gate)"
                                .into(),
                        site: Some(site),
                    });
                }
                let event = execute_op173(world, level, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x174, 0, "opcode 0x174") => {
                let event = execute_op174(world, level, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0xE3, 0, "opcode 0xe3") => {
                let event = execute_ope3(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x206, 0, "opcode 0x206") => {
                let event = execute_op206(
                    self.resource_owner.as_ref(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    actor,
                    site,
                    observer,
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x208, _, "opcode 0x208") => {
                let event = execute_op208(
                    self.resource_owner.as_ref(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    actor,
                    site,
                    observer,
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x209, _, "opcode 0x209") => {
                let event = execute_op209(
                    self.resource_owner.as_ref(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    actor,
                    site,
                    observer,
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x1B2, _, "opcode 0x1b2") => {
                let event = execute_op1b2(
                    self.resource_owner.as_ref(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    actor,
                    site,
                    observer,
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x10D, _, "opcode 0x10d") => {
                dialogue036::close_second(
                    self.sound_owner.as_mut(),
                    &self.owner.key(),
                    &mut self.events,
                    world,
                    level,
                    NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )?;
            }
            (0xF2, _, "opcode 0xf2")
            | (0x107, _, "opcode 0x107")
            | (0x167, _, "opcode 0x167")
            | (0x1DF, _, "opcode 0x1df")
            | (0x1E0, _, "opcode 0x1e0") => {
                let event = dialogue036::execute(
                    self.resource_owner.as_ref(),
                    self.text_owner.as_mut(),
                    self.sound_owner.as_mut(),
                    &self.owner.key(),
                    &mut self.events,
                    world,
                    level,
                    NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x20A, _, "opcode 0x20a") => {
                let event = text036::number(
                    self.text_owner.as_mut(),
                    &self.owner.key(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x211, _, "opcode 0x211")
            | (0x1B3, _, "opcode 0x1b3")
            | (0x1E1, _, "opcode 0x1e1")
            | (0x1EE, _, "opcode 0x1ee")
            | (0x1EF, _, "opcode 0x1ef")
            | (0x1F0, _, "opcode 0x1f0")
            | (0x1F1, _, "opcode 0x1f1") => {
                let event = execute_text_draw(
                    self.resource_owner.as_ref(),
                    self.text_owner.as_mut(),
                    &self.owner.key(),
                    &mut self.resource_call,
                    &mut self.events,
                    world,
                    NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )?;
                self.emit(world, actor, observer, event);
            }
            (0x1FA, 0, "opcode 0x1fa") => {
                let expected = ObjectId(world.actor(actor)?.object);
                let mut adapter = WorldCallbackExitOwner::new_engine_observed(
                    world, actor, expected, observer, site,
                )?;
                let result = self.callback_exit.op_1fa(&mut adapter);
                let (adapter_error, _) = adapter.into_result();
                if let Some(error) = adapter_error {
                    return Err(ActorError::Unsupported {
                        what: format!("op0x1fa adapter: {error}"),
                        site: Some(site),
                    });
                }
                let report = result.map_err(|error| ActorError::Unsupported {
                    what: format!("op0x1fa native component: {error}"),
                    site: Some(site),
                })?;
                self.emit(world, actor, observer, InitialNative::Op1FA { pc, report });
            }
            (0x8A, 0, "opcode 0x8a") => {
                let expected = ObjectId(world.actor(actor)?.object);
                let mut adapter = WorldCallbackExitOwner::new_engine_observed(
                    world, actor, expected, observer, site,
                )?;
                let result = self.callback_exit.op_8a(&mut adapter);
                let (adapter_error, _) = adapter.into_result();
                if let Some(error) = adapter_error {
                    return Err(ActorError::Unsupported {
                        what: format!("op0x8a adapter: {error}"),
                        site: Some(site),
                    });
                }
                let report = result.map_err(|error| ActorError::Unsupported {
                    what: format!("op0x8a native component: {error}"),
                    site: Some(site),
                })?;
                self.emit(world, actor, observer, InitialNative::Op8A { pc, report });
            }
            (0x46, 0, "opcode 0x46") => {
                let event = execute_op46(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x86, 0, "opcode 0x86") => {
                let report = execute_op86(level, site)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::ProgressCopy { pc, report },
                );
            }
            (0x18B, 0, "opcode 0x18b") => {
                let template = reset_effect_template(
                    world,
                    &mut NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )
                .map_err(|error| match error {
                    ActorError::Unsupported { what, site: None } => ActorError::Unsupported {
                        what,
                        site: Some(site),
                    },
                    other => other,
                })?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::TemplateReset { pc, template },
                );
            }
            (0x190, 0, "opcode 0x190") => {
                let event = execute_op190(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x194, 0, "opcode 0x194") => {
                let event = execute_template_channels(world, actor, site, observer, false)?;
                self.emit(world, actor, observer, event);
            }
            (0x195, 0, "opcode 0x195") => {
                let event = execute_template_channels(world, actor, site, observer, true)?;
                self.emit(world, actor, observer, event);
            }
            (0x19C, 0, "opcode 0x19c") => {
                let event = execute_op19c(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x19D, 0, "opcode 0x19d") => {
                let event = execute_op19d(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x19E, 0, "opcode 0x19e") => {
                let event = execute_op19e(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x19F, 0, "opcode 0x19f") => {
                let event = execute_op19f(world, actor, site, observer)?;
                self.emit(world, actor, observer, event);
            }
            (0x18E, 0, "opcode 0x18e") => {
                let event = execute_descriptor_create(world, actor, site, observer, false)?;
                self.emit(world, actor, observer, event);
            }
            (0x1F3, 0, "opcode 0x1f3") => {
                let event = execute_descriptor_create(world, actor, site, observer, true)?;
                self.emit(world, actor, observer, event);
            }
            (0x1AD, 0, "opcode 0x1ad") => {
                if frames.is_none() && world.heap.frame_blocks().is_none() {
                    return Ok(false);
                }
                let input = world.pop(actor)?.int("op0x1ad word")? as u32;
                let Some(frames) = frames.or_else(|| world.heap.frame_blocks_mut()) else {
                    return Ok(false);
                };
                let mut stack = vec![input];
                let report = self
                    .next_calls
                    .op_1ad(frames, &mut stack)
                    .map_err(|error| ActorError::Unsupported {
                        what: format!("op0x1ad native component: {error}"),
                        site: Some(site),
                    })?;
                world.push(actor, Value::Int(report.compressed as i32))?;
                self.emit(world, actor, observer, InitialNative::Op1AD { pc, report });
            }
            (0x1AE, 0, "opcode 0x1ae") => {
                if frames.is_none() && world.heap.frame_blocks().is_none() {
                    return Ok(false);
                }
                let sp = world.actor(actor)?.sp.wrapping_sub(1);
                resource_stack_pointer(world, site, sp, 0x45674, observer)?;
                let pointer = world.local(actor, sp as i32)?.int("op0x1ae pointer")? as u32;
                let Some(frames) = frames.or_else(|| world.heap.frame_blocks_mut()) else {
                    return Ok(false);
                };
                self.next_calls
                    .op_1ae(frames, &mut vec![pointer], |store| {
                        observer.store(actor, site, store);
                    })
                    .map_err(|error| ActorError::Unsupported {
                        what: format!("op0x1ae native component: {error}"),
                        site: Some(site),
                    })?;
            }
            (0x1B0, 0, "opcode 0x1b0") => {
                if frames.is_none() && world.heap.frame_blocks().is_none() {
                    return Ok(false);
                }
                let value = world.pop(actor)?;
                let pointer = world.pop(actor)?.int("op0x1b0 pointer")? as u32;
                let value_bits = world.guest_word(value)?;
                let value = match value {
                    Value::Int(value) => {
                        crate::initial_objects::FramePayloadValue::Word(value as u32)
                    }
                    Value::Ptr(Ptr::Dpsx(offset)) => {
                        crate::initial_objects::FramePayloadValue::Dpsx(
                            crate::actor_init::DpsxOffset(offset),
                        )
                    }
                    Value::Ptr(pointer) => {
                        crate::initial_objects::FramePayloadValue::Handle(pointer)
                    }
                };
                let Some(frames) = frames.or_else(|| world.heap.frame_blocks_mut()) else {
                    return Ok(false);
                };
                let report = self
                    .next_calls
                    .op_1b0_value(frames, pointer, value, value_bits)
                    .map_err(|error| ActorError::Unsupported {
                        what: format!("op0x1b0 native component: {error}"),
                        site: Some(site),
                    })?;
                observer.store(
                    actor,
                    site,
                    Store {
                        pc: OP1B0_STORE_PC,
                        address: report.address,
                        width: 4,
                        value: report.value,
                    },
                );
                self.emit(world, actor, observer, InitialNative::Op1B0 { pc, report });
            }
            (0x1E2, 0, "opcode 0x1e2") => {
                if frames.is_none() && world.heap.frame_blocks().is_none() {
                    return Ok(false);
                }
                let count = world.pop(actor)?.int("op0x1e2 count")? as u32;
                let destination = world.pop(actor)?.int("op0x1e2 destination")? as u32;
                let source = world.pop(actor)?.int("op0x1e2 source")? as u32;
                let Some(frames) = frames.or_else(|| world.heap.frame_blocks_mut()) else {
                    return Ok(false);
                };
                let mut stack = vec![source, destination, count];
                let report = self
                    .next_calls
                    .op_1e2_observed(frames, &mut stack, |write| {
                        observer.store(
                            actor,
                            site,
                            Store {
                                pc: OP1E2_STORE_PC,
                                address: write.address,
                                width: 1,
                                value: u32::from(write.value),
                            },
                        );
                    })
                    .map_err(|error| ActorError::Unsupported {
                        what: format!("op0x1e2 native component: {error}"),
                        site: Some(site),
                    })?;
                self.emit(world, actor, observer, InitialNative::Op1E2 { pc, report });
            }
            (0x07 | 0x1C | 0x24, 136, what) if what.starts_with("property136 context ") => {
                let value = dialogue036::property136(
                    self.sound_owner.as_mut(),
                    &self.owner.key(),
                    &mut self.events,
                    world,
                    level,
                    NativeContext {
                        actor,
                        site,
                        observer,
                    },
                )?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::GlobalProperty {
                        pc,
                        property: 136,
                        value,
                    },
                );
            }
            (0x07, 87, "property 87 (getter fn_00041C34)")
            | (0x07, 88 | 89, "property 88 (getter fn_00041C34)")
            | (0x07, 88 | 89, "property 89 (getter fn_00041C34)") => {
                let value = global_property(level, arg, site)?;
                world.push(actor, Value::Int(value))?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::GlobalProperty {
                        pc,
                        property: arg,
                        value,
                    },
                );
            }
            (0x0B, 156, "property address 156 (fn_00041898)") => {
                world.push(actor, Value::Ptr(Ptr::Initial(PROPERTY_156_ADDRESS)))?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Global156Address {
                        pc,
                        address: PROPERTY_156_ADDRESS,
                    },
                );
            }
            (0x1B7, 0, "opcode 0x1b7") => {
                let (id, value) = own_byte045::execute(world, level, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::CurrentByteRead {
                        pc,
                        index: i32::from(id),
                        value,
                    },
                );
            }
            (0x1B8, 0, "opcode 0x1b8") => {
                let (id, value) = own_byte045::write(world, level, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::CurrentByteWrite {
                        pc,
                        index: i32::from(id),
                        value,
                    },
                );
            }
            (0x1B9, 0, "opcode 0x1b9") => {
                let object = world.actor(actor)?.object;
                let binding = match world.progress_history.as_ref() {
                    Some(history) if history.actual_reset_complete() => {
                        Some(world.actual_history_binding(actor)?.ok_or_else(|| {
                            ActorError::Unsupported {
                                what: format!(
                                    "actual actor {object} is absent from constructor bindings"
                                ),
                                site: Some(site),
                            }
                        })?)
                    }
                    _ => None,
                };
                let mut id = world.actor(actor)?.obj.u16(0xC2)?;
                let value = if let Some(binding) = binding {
                    if id == 0 {
                        id = {
                            let history = world.progress_history.as_mut().ok_or_else(|| {
                                ActorError::Range("actual history owner missing".into())
                            })?;
                            history
                                .allocate_actual_flag(
                                    binding,
                                    crate::progress_history::ActualSite {
                                        script_pc: pc,
                                        script_word: site.word,
                                        native_pc: 0x16C68,
                                    },
                                    level,
                                )
                                .map_err(|error| ActorError::Unsupported {
                                    what: error.to_string(),
                                    site: Some(site),
                                })?
                        };
                        world.actor_mut(actor)?.obj.set_u16(0xC2, id)?;
                    }
                    let history = world
                        .progress_history
                        .as_mut()
                        .ok_or_else(|| ActorError::Range("actual history owner missing".into()))?;
                    history
                        .read_actual_flag(
                            crate::progress_history::FlagRead {
                                binding,
                                script_pc: pc,
                                script_word: site.word,
                                id: ProgressFlagId(i32::from(id)),
                            },
                            level,
                        )
                        .map_err(|error| ActorError::Unsupported {
                            what: error.to_string(),
                            site: Some(site),
                        })?
                } else {
                    if id == 0 {
                        id = level.allocate_owned_flag_id().0;
                        world.actor_mut(actor)?.obj.set_u16(0xC2, id)?;
                    }
                    level
                        .progress_flag(ProgressFlagId(i32::from(id)))
                        .map_err(|error| ActorError::Unsupported {
                            what: error.to_string(),
                            site: Some(site),
                        })?
                };
                world.push(actor, Value::Int(i32::from(value) << 12))?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::OwnFlagRead { pc, id, value },
                );
            }
            (0x40, 157, "property address 157 (fn_00041898)") => {
                // 0x41B20 sets the pair request before op0x40 pops and stores the value.
                world.engine.pair_request = 1;
                let value = world.pop(actor)?;
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world())
                {
                    world.pairs.mask = world.guest_word(value)?;
                } else {
                    self.globals.word_7db28 = value;
                }
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Global157Write { pc, value },
                );
            }
            (0x02, _, "opcode 0x2") => {
                let (count, next_pc) = skip_inline_records(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::InlineE2 { pc, count, next_pc },
                );
            }
            (0xB1, _, "opcode 0xb1")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let report = crate::startup_literal::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Literal { pc, report },
                );
            }
            (0x1E5, _, "opcode 0x1e5") => {
                let report = crate::startup_event_signal::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::EventSignal { pc, report },
                );
            }
            (0x1E6, _, "opcode 0x1e6")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let context = startup
                    .as_ref()
                    .ok_or_else(|| ActorError::Range("broadcast startup owner".into()))?;
                let report = crate::startup_event_signal::execute_broadcast(
                    world,
                    actor,
                    site,
                    observer,
                    || context.initial.secondary_list_head_index(),
                )?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::EventBroadcast { pc, report },
                );
            }
            (0x1F4, _, "opcode 0x1f4")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let report = crate::startup_event_signal::execute_active_broadcast(
                    world, actor, site, observer,
                )?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::EventBroadcast { pc, report },
                );
            }
            (0xA7, _, "opcode 0xa7") | (0xDD, _, "opcode 0xdd")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let execute = if op == 0xA7 {
                    crate::startup_sound_start::execute_a7
                } else {
                    crate::startup_sound_start::execute_dd
                };
                let report = if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    execute(world, actor, site, observer, sound)?
                } else {
                    execute(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_start::MissingService,
                    )?
                };
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::SoundStartParameters { pc, report },
                );
            }
            (0xDE, _, "opcode 0xde")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let report = if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    crate::startup_sound_start::execute_de(world, actor, site, observer, sound)?
                } else {
                    crate::startup_sound_start::execute_de(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_start::MissingService,
                    )?
                };
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::SoundStartParameterResult { pc, report },
                );
            }
            (0xD0, _, "opcode 0xd0") | (0x9A, _, "opcode 0x9a")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let execute = if op == 0x9A {
                    crate::startup_sound_start::execute_9a
                } else {
                    crate::startup_sound_start::execute_d0
                };
                let report = if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    execute(world, actor, site, observer, sound)?
                } else {
                    execute(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_start::MissingService,
                    )?
                };
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::SoundStartVoid { pc, report },
                );
            }
            (0x9D, _, "opcode 0x9d") | (0x99, _, "opcode 0x99") | (0xD1, _, "opcode 0xd1")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let execute = match op {
                    0x99 => crate::startup_sound_start::execute_99,
                    0xD1 => crate::startup_sound_start::execute_d1,
                    _ => crate::startup_sound_start::execute,
                };
                let report = if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    execute(world, actor, site, observer, sound)?
                } else {
                    execute(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_start::MissingService,
                    )?
                };
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::SoundStart { pc, report },
                );
            }
            (0x98, _, "opcode 0x98")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    crate::startup_sound_adjust::execute_stop(world, actor, site, observer, sound)?;
                } else {
                    crate::startup_sound_adjust::execute_stop(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_adjust::MissingService,
                    )?;
                }
            }
            (0xE1, _, "opcode 0xe1")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    crate::startup_sound_adjust::execute(world, actor, site, observer, sound)?;
                } else {
                    crate::startup_sound_adjust::execute(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_adjust::MissingService,
                    )?;
                }
            }
            (0xE5, _, "opcode 0xe5")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    crate::startup_sound_adjust::execute_pitch(
                        world, actor, site, observer, sound,
                    )?;
                } else {
                    crate::startup_sound_adjust::execute_pitch(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_adjust::MissingService,
                    )?;
                }
            }
            (0x121, _, "opcode 0x121")
                if startup
                    .as_ref()
                    .is_some_and(|s| s.initial.has_installed_world()) =>
            {
                let report = if let Some(sound) = self.sound_owner.as_mut() {
                    sound.check_binding(world, &self.owner.key())?;
                    crate::startup_sound_status::execute(world, actor, site, observer, sound)?
                } else {
                    crate::startup_sound_status::execute(
                        world,
                        actor,
                        site,
                        observer,
                        &mut crate::startup_sound_status::MissingService,
                    )?
                };
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::SoundStatus { pc, report },
                );
            }
            (0x205, _, "opcode 0x205") => {
                let report = crate::startup_rectangle::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Rectangle { pc, report },
                );
            }
            (0xF6, _, "opcode 0xf6") => {
                let report = crate::startup_restore::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Restore { pc, report },
                );
            }
            (0xEC, _, "opcode 0xec")
            | (0x6E, _, "opcode 0x6e")
            | (0x67, _, "opcode 0x67")
            | (0x6A, _, "opcode 0x6a")
            | (0x159, _, "opcode 0x159")
            | (0xED, _, "opcode 0xed")
            | (0x170, _, "opcode 0x170")
            | (0x171, _, "opcode 0x171")
            | (0x181, _, "opcode 0x181")
            | (0x1E7, _, "opcode 0x1e7")
            | (0x82, 0, "opcode 0x82")
            | (0xD3, 0, "opcode 0xd3")
            | (0x14C, 0, "opcode 0x14c")
            | (0x5A, 0, "opcode 0x5a")
            | (0x59, 0, "opcode 0x59")
            | (0x2A, _, "opcode 0x2a")
            | (0x2E, _, "opcode 0x2e")
            | (0xC6, _, "opcode 0xc6")
            | (0x18C, 0, "opcode 0x18c")
            | (0x55, 0, "opcode 0x55")
            | (0x52, _, "opcode 0x52")
            | (0xDC, _, "opcode 0xdc")
            | (0x115, _, "opcode 0x115")
            | (0x116, _, "opcode 0x116")
            | (0x11E, _, "opcode 0x11e")
            | (0x164, _, "opcode 0x164")
            | (0x135, _, "opcode 0x135")
            | (0xC2, _, "opcode 0xc2")
            | (0xC3, _, "opcode 0xc3")
            | (0x137, _, "opcode 0x137")
            | (0x1AB, _, "opcode 0x1ab")
            | (0x17A, _, "opcode 0x17a")
            | (0x17B, _, "opcode 0x17b")
            | (0x17C, _, "opcode 0x17c")
            | (0x56, _, "opcode 0x56")
            | (0x57, _, "opcode 0x57")
            | (0x58, _, "opcode 0x58")
            | (0x1BB, _, "opcode 0x1bb")
            | (0xC7, _, "opcode 0xc7")
            | (0xB4, _, "opcode 0xb4")
            | (0x7F, _, "opcode 0x7f")
            | (0x188, _, "opcode 0x188")
            | (0x1D4, _, "opcode 0x1d4")
            | (0x31, _, "opcode 0x31") => {
                let report = next_callbacks::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::NextCallback { pc, report },
                );
            }
            (0x197, _, "opcode 0x197")
            | (0x198, _, "opcode 0x198")
            | (0x19A, _, "opcode 0x19a")
            | (0x1A5, _, "opcode 0x1a5")
            | (0x1A6, _, "opcode 0x1a6")
            | (0x1A9, _, "opcode 0x1a9")
            | (0x1AA, _, "opcode 0x1aa")
            | (0x193, _, "opcode 0x193")
            | (0x1A1, _, "opcode 0x1a1")
            | (0x1A2, _, "opcode 0x1a2")
            | (0x1BD, _, "opcode 0x1bd")
            | (0x1BE, _, "opcode 0x1be") => {
                let report = graphics036::execute(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::Graphics { pc, report },
                );
            }
            (0xCF, _, "opcode 0xcf") => {
                let header = run_live_header(world, actor, site, observer)?;
                self.first_header = Some(header);
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::ScriptHeader { pc, header },
                );
            }
            (0x93, 0, "opcode 0x93") | (0xD9, 0, "opcode 0xd9") | (0x1E8, 0, "opcode 0x1e8") => {
                let report = next_callbacks::execute_d9_prefix(world, actor, site, observer)?;
                self.emit(
                    world,
                    actor,
                    observer,
                    InitialNative::NextCallback { pc, report },
                );
                let next_callbacks::NextCallbackReport::D9Prefix {
                    operand_count,
                    record,
                    inline,
                    ..
                } = report
                else {
                    return Err(ActorError::Range("D9 report type mismatch".into()));
                };
                if let Some(startup) = startup {
                    let [_, frame_base_words, event_count, _, extra_frame_words] = inline;
                    let request = crate::object_factory::ConstructionRequest {
                        caller: crate::object_factory::ObjectId::new(world.actor(actor)?.object),
                        record: crate::object_factory::RecordId::new(record),
                        variant: match op {
                            0x93 => 0,
                            0x1E8 => 2,
                            _ => 1,
                        },
                        word_18: 0,
                        operand_count,
                        event_count: event_count as u8,
                        extra_frame_words,
                        frame_base_words,
                        bytes_16_17: [0x7F, 0],
                        stack_argument: 1,
                        globals: startup.inputs.constructor_globals,
                    };
                    let result = startup.initial.construct_dynamic(
                        world,
                        &request,
                        startup.inputs.object_layout,
                        site,
                        observer,
                    )?;
                    self.emit(
                        world,
                        actor,
                        observer,
                        InitialNative::DynamicConstructor { pc, result },
                    );
                    return Ok(true);
                }
                let what = if operand_count == 0 {
                    "op0xd9 reached fn_00039618 dynamic construction/relink without a shared InitialState/World owner".into()
                } else {
                    format!(
                        "op0xd9 operand count {operand_count} is outside the proven zero-operand prefix before fn_00039618"
                    )
                };
                return Err(ActorError::Unsupported {
                    what,
                    site: Some(site),
                });
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

#[derive(Clone, Copy)]
enum StackRead {
    CurrentByte,
    ProgressFlag,
}

fn execute_stack_read(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    kind: StackRead,
) -> Result<InitialNative, ActorError> {
    let (operation, pop_pc, result_pc, restore_pc) = match kind {
        StackRead::CurrentByte => ("op0x173", 0x0003_D17C, 0x0003_D194, 0x0003_D19C),
        StackRead::ProgressFlag => ("op0x174", 0x0003_D1CC, 0x0003_D1E4, 0x0003_D1EC),
    };
    let object = world.actor(actor)?.object;
    let owner_word = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{operation} has no nonzero guest owner word for object {object}"),
            site: Some(site),
        })?;
    let (frame, old_sp) = {
        let actor = world.actor(actor)?;
        (actor.frame, actor.sp)
    };
    let new_sp = old_sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
    let heap_base = world.guest.heap_base;
    let stack_address = |sp: u32| heap_base.wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: pop_pc,
            address: owner_word.wrapping_add(4),
            width: 4,
            value: stack_address(new_sp),
        },
    );
    let input = world
        .local(actor, new_sp as i32)?
        .int("native read index")?;
    world.check_history_owner(Some(level))?;
    let value = if let Some(binding) = world.actual_history_binding(actor)? {
        let history = world
            .progress_history
            .as_mut()
            .ok_or_else(|| ActorError::Range("actual history owner missing".into()))?;
        match kind {
            StackRead::CurrentByte => history.read_actual_byte(
                crate::progress_history::ByteRead {
                    binding,
                    script_pc: site.pc,
                    script_word: site.word,
                    index: input >> 12,
                },
                level,
            ),
            StackRead::ProgressFlag => history
                .read_actual_flag(
                    crate::progress_history::FlagRead {
                        binding,
                        script_pc: site.pc,
                        script_word: site.word,
                        id: ProgressFlagId(input >> 12),
                    },
                    level,
                )
                .map(|value| i32::from(value) << 12),
        }
        .map_err(|error| ActorError::Unsupported {
            what: format!("{operation} native history read: {error}"),
            site: Some(site),
        })?
    } else {
        match kind {
            StackRead::CurrentByte => level.read_interaction_fixed(input),
            StackRead::ProgressFlag => level
                .progress_flag(ProgressFlagId(input >> 12))
                .map(|value| i32::from(value) << 12),
        }
        .map_err(|error| ActorError::Unsupported {
            what: format!("{operation} native read: {error}"),
            site: Some(site),
        })?
    };
    world.set_local(actor, new_sp as i32, Value::Int(value))?;
    observer.store(
        actor,
        site,
        Store {
            pc: result_pc,
            address: stack_address(new_sp),
            width: 4,
            value: value as u32,
        },
    );
    world.actor_mut(actor)?.set_stack_pointer(old_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: restore_pc,
            address: owner_word.wrapping_add(4),
            width: 4,
            value: stack_address(old_sp),
        },
    );
    Ok(match kind {
        StackRead::CurrentByte => InitialNative::CurrentByteRead {
            pc: site.pc,
            index: input >> 12,
            value,
        },
        StackRead::ProgressFlag => InitialNative::ProgressFlagRead {
            pc: site.pc,
            id: ProgressFlagId(input >> 12),
            value: value != 0,
        },
    })
}

fn execute_op173(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    execute_stack_read(world, level, actor, site, observer, StackRead::CurrentByte)
}

fn execute_op174(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    execute_stack_read(world, level, actor, site, observer, StackRead::ProgressFlag)
}

fn execute_ope3(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let object = world.actor(actor)?.object;
    let owner_word = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("op0xe3 has no nonzero guest owner word for object {object}"),
            site: Some(site),
        })?;
    let (frame, old_sp) = {
        let actor = world.actor(actor)?;
        (actor.frame, actor.sp)
    };
    let new_sp = old_sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0004_016C,
            address: owner_word.wrapping_add(4),
            width: 4,
            value: world
                .guest
                .heap_base
                .wrapping_add(frame.wrapping_add(new_sp.wrapping_mul(4))),
        },
    );
    let value = world.guest_word(world.local(actor, new_sp as i32)?)?;
    world.engine.words.insert(OPE3_GLOBAL_ADDRESS, value);
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0004_0178,
            address: OPE3_GLOBAL_ADDRESS,
            width: 4,
            value,
        },
    );
    Ok(InitialNative::OpE3 {
        pc: site.pc,
        address: OPE3_GLOBAL_ADDRESS,
        value,
    })
}

fn execute_op46(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let object = world.actor(actor)?.object;
    let owner_word = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("op0x46 has no nonzero guest owner word for object {object}"),
            site: Some(site),
        })?;
    let (frame, old_sp) = {
        let actor = world.actor(actor)?;
        (actor.frame, actor.sp)
    };
    let new_sp = old_sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
    let heap_base = world.guest.heap_base;
    let stack_address = |sp: u32| heap_base.wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0004_1778,
            address: owner_word.wrapping_add(4),
            width: 4,
            value: stack_address(new_sp),
        },
    );
    let input = world.local(actor, new_sp as i32)?.int("op0x46 word")? as u32;
    let result = input.wrapping_neg();
    world.set_local(actor, new_sp as i32, Value::Int(result as i32))?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0004_1788,
            address: stack_address(new_sp),
            width: 4,
            value: result,
        },
    );
    world.actor_mut(actor)?.set_stack_pointer(old_sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0004_1790,
            address: owner_word.wrapping_add(4),
            width: 4,
            value: stack_address(old_sp),
        },
    );
    Ok(InitialNative::Unary46 {
        pc: site.pc,
        input,
        result,
    })
}

fn write_template(
    template: &mut Descriptor,
    journal: &mut Option<Vec<Store>>,
    context: &mut NativeContext<'_>,
    pc: u32,
    offset: usize,
    width: u8,
    value: u32,
) -> Result<(), ActorError> {
    let len = usize::from(width);
    let end = offset
        .checked_add(len)
        .ok_or_else(|| ActorError::Range("op0x18b template store range".into()))?;
    let destination = template
        .0
        .get_mut(offset..end)
        .ok_or_else(|| ActorError::Range("op0x18b template store range".into()))?;
    let bytes = value.to_le_bytes();
    let source = bytes
        .get(..len)
        .ok_or_else(|| ActorError::Range("op0x18b template store width".into()))?;
    destination.copy_from_slice(source);
    let store = Store {
        pc,
        address: TEMPLATE_ADDRESS.wrapping_add(offset as u32),
        width,
        value,
    };
    if let Some(stores) = journal {
        stores.push(store);
    }
    context.observer.store(context.actor, context.site, store);
    Ok(())
}

fn reset_effect_template(
    world: &mut World,
    context: &mut NativeContext<'_>,
) -> Result<Descriptor, ActorError> {
    let effects = world
        .effects
        .as_mut()
        .ok_or_else(|| ActorError::Unsupported {
            what: "op 0x18b without the record lists (the world holds no record state)".into(),
            site: None,
        })?;
    let crate::effect_nodes::Nodes {
        template, journal, ..
    } = &mut effects.nodes;
    let template = template.get_or_insert(Descriptor([0; DESCRIPTOR_BYTES]));
    // 54578 calls 657BC with a1=0 and a2=0x44 in its delay slot; 657D4 stores each byte.
    for offset in 0..DESCRIPTOR_BYTES {
        write_template(template, journal, context, 0x0006_57D4, offset, 1, 0)?;
    }
    // 54588..545A0: three channel bytes, one little-endian halfword, then life.
    for (pc, offset, width, value) in [
        (0x0005_4588, 0x23, 1, 0x80),
        (0x0005_458C, 0x24, 1, 0x80),
        (0x0005_4590, 0x25, 1, 0x80),
        (0x0005_4598, 0x2E, 2, 0x1000),
        (0x0005_45A0, 0x2C, 1, 0x0F),
    ] {
        write_template(template, journal, context, pc, offset, width, value)?;
    }
    Ok(*template)
}

fn effect_template<'a>(
    world: &'a mut World,
    site: Site,
    operation: &str,
) -> Result<(&'a mut Descriptor, &'a mut Option<Vec<Store>>), ActorError> {
    let effects = world
        .effects
        .as_mut()
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{operation} without the record lists"),
            site: Some(site),
        })?;
    let crate::effect_nodes::Nodes {
        template, journal, ..
    } = &mut effects.nodes;
    let template = template.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: format!("{operation} without the descriptor template"),
        site: Some(site),
    })?;
    Ok((template, journal))
}

fn execute_template_channels(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    range: bool,
) -> Result<InitialNative, ActorError> {
    let object = world.actor(actor)?.object;
    let address = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Range("op0x194 object guest identity".into()))?;
    let mut popped = [0u32; 3];
    let pop_pcs = if range {
        [0x0005_4FEC, 0x0005_4FF8, 0x0005_5004]
    } else {
        [0x0005_4F8C, 0x0005_4F98, 0x0005_4FA4]
    };
    for (pc, result) in pop_pcs.into_iter().zip(&mut popped) {
        let actor_state = world.actor_mut(actor)?;
        let next_sp = actor_state
            .sp
            .checked_sub(1)
            .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
        actor_state.set_stack_pointer(next_sp)?;
        let offset = actor_state
            .frame
            .wrapping_add(actor_state.sp.wrapping_mul(4));
        observer.store(
            actor,
            site,
            Store {
                pc,
                address: address.wrapping_add(4),
                width: 4,
                value: world.guest.heap_base.wrapping_add(offset),
            },
        );
        *result = world.heap.u32(offset)?;
    }
    let [blue, green, red] = popped.map(|word| (word >> 12) as u8);
    let channels = [red, green, blue];
    let (template, journal) = effect_template(world, site, "op0x194")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    if range {
        for (offset, value, low_pc, high_pc, base_pc) in [
            (0x23, red, 0x54890, 0x548A4, 0x54894),
            (0x24, green, 0x548BC, 0x548D0, 0x548C0),
            (0x25, blue, 0x548E8, 0x548FC, 0x548EC),
        ] {
            let previous = template.u8(offset);
            let difference = previous.abs_diff(value);
            let below = value < previous;
            write_template(
                template,
                journal,
                &mut context,
                if below { low_pc } else { high_pc },
                offset + 3,
                1,
                u32::from(difference),
            )?;
            if below {
                write_template(
                    template,
                    journal,
                    &mut context,
                    base_pc,
                    offset,
                    1,
                    u32::from(value),
                )?;
            }
        }
        let any = template.u32(0x24) & 0xFFFF_0000 != 0 || template.u8(0x28) != 0;
        let flags = template.u32(0x40);
        write_template(
            template,
            journal,
            &mut context,
            if any { 0x54930 } else { 0x54948 },
            0x40,
            4,
            if any {
                flags | 0x2000_0000
            } else {
                flags & 0xDFFF_FFFF
            },
        )?;
        return Ok(InitialNative::Op195 {
            pc: site.pc,
            channels,
        });
    }
    let flags_before = template.u32(0x40);
    for (pc, offset, value) in [
        (0x0005_4854, 0x23, red),
        (0x0005_4858, 0x24, green),
        (0x0005_485C, 0x25, blue),
        (0x0005_4860, 0x26, 0),
        (0x0005_4864, 0x27, 0),
        (0x0005_4868, 0x28, 0),
    ] {
        write_template(
            template,
            journal,
            &mut context,
            pc,
            offset,
            1,
            u32::from(value),
        )?;
    }
    write_template(
        template,
        journal,
        &mut context,
        0x0005_4870,
        0x40,
        4,
        flags_before & 0xDFFF_FFFF,
    )?;
    Ok(InitialNative::Op194 {
        pc: site.pc,
        channels,
        flags_before,
    })
}

fn execute_op190(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    // 54CBC..54CD0 pops before entering 54694; the callee stores only the low halfword.
    let value = world.pop(actor)?.int("op0x190 word")? as u16;
    let (template, journal) = effect_template(world, site, "op0x190")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    let flags = template.u32(0x40);
    let slot = (flags & 7) as u8;
    write_template(
        template,
        journal,
        &mut context,
        0x0005_46AC,
        usize::from(slot) * 2,
        2,
        u32::from(value),
    )?;
    // 546C0 skips 546C8 for slot 7. Its delay slot computes v0 = flags + 1 for 546C8.
    let flags_stored = slot < 7;
    if flags_stored {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_46C8,
            0x40,
            4,
            flags.wrapping_add(1),
        )?;
    }
    Ok(InitialNative::Op190 {
        pc: site.pc,
        value,
        slot,
        flags,
        flags_stored,
    })
}

fn execute_op19c(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let word = world.pop(actor)?.int("op0x19c word")? as u32;
    let value = ((word >> 12) & 0x0FFF) as u16;
    let (template, journal) = effect_template(world, site, "op0x19c")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(
        template,
        journal,
        &mut context,
        0x0005_49F4,
        0x36,
        2,
        u32::from(value),
    )?;
    write_template(template, journal, &mut context, 0x0005_49F8, 0x38, 2, 0)?;
    Ok(InitialNative::Op19C { pc: site.pc, value })
}

fn execute_op19d(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let word = world.pop(actor)?.int("op0x19d word")? as u32;
    let value = ((word >> 12) & 0xFFFF) as u16;
    let (template, journal) = effect_template(world, site, "op0x19d")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    let previous = template.u16(0x36);
    let base_written = value < previous;
    let range = if base_written {
        previous.wrapping_sub(value)
    } else {
        value.wrapping_sub(previous)
    };
    if base_written {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A1C,
            0x38,
            2,
            u32::from(range),
        )?;
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A20,
            0x36,
            2,
            u32::from(value),
        )?;
    } else {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A2C,
            0x38,
            2,
            u32::from(range),
        )?;
    }
    Ok(InitialNative::Op19D {
        pc: site.pc,
        value,
        previous,
        range,
        base_written,
    })
}

fn execute_op19e(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let word = world.pop(actor)?.int("op0x19e word")?;
    // 55240 SLL4 and the 55248 SRA16 delay slot preserve the original sign through >>12.
    let value = (word >> 12) as i16;
    let (template, journal) = effect_template(world, site, "op0x19e")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    write_template(
        template,
        journal,
        &mut context,
        0x0005_4A38,
        0x3A,
        2,
        u32::from(value as u16),
    )?;
    write_template(template, journal, &mut context, 0x0005_4A3C, 0x3C, 2, 0)?;
    Ok(InitialNative::Op19E { pc: site.pc, value })
}

fn execute_op19f(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let word = world.pop(actor)?.int("op0x19f word")?;
    let value = (word >> 12) as i16;
    let (template, journal) = effect_template(world, site, "op0x19f")?;
    let mut context = NativeContext {
        actor,
        site,
        observer,
    };
    let previous = template.u16(0x3A) as i16;
    let base_written = value < previous;
    let range = if base_written {
        (previous as u16).wrapping_sub(value as u16)
    } else {
        (value as u16).wrapping_sub(previous as u16)
    };
    if base_written {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A68,
            0x3C,
            2,
            u32::from(range),
        )?;
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A6C,
            0x3A,
            2,
            u32::from(value as u16),
        )?;
    } else {
        write_template(
            template,
            journal,
            &mut context,
            0x0005_4A78,
            0x3C,
            2,
            u32::from(range),
        )?;
    }
    Ok(InitialNative::Op19F {
        pc: site.pc,
        value,
        previous,
        range,
        base_written,
    })
}

fn execute_descriptor_create(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    unique: bool,
) -> Result<InitialNative, ActorError> {
    let operation = if unique { "op0x1f3" } else { "op0x18e" };
    let object = world.actor(actor)?.object;
    let owner_word = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{operation} has no nonzero guest owner word for object {object}"),
            site: Some(site),
        })?;
    let effects = world
        .effects
        .as_mut()
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{operation} without the descriptor node pool"),
            site: Some(site),
        })?;
    let mut observe = |store| observer.store(actor, site, store);
    let acquisition = if unique {
        effects
            .nodes
            .create_unique_observed(Owner::Object(object), owner_word, &mut observe)
    } else {
        effects
            .nodes
            .create_or_share_observed(Owner::Object(object), owner_word, &mut observe)
    }
    .map_err(|error| match error {
        ActorError::Unsupported { what, site: None } => ActorError::Unsupported {
            what,
            site: Some(site),
        },
        other => other,
    })?;
    let flags = effects
        .nodes
        .template()
        .map_err(|error| match error {
            ActorError::Unsupported { what, site: None } => ActorError::Unsupported {
                what,
                site: Some(site),
            },
            other => other,
        })?
        .flags();
    let address = acquisition.node().map_or(0, node_address);
    let shared = matches!(acquisition, NodeAcquisition::Shared(_));
    let (frame, sp) = {
        let actor = world.actor(actor)?;
        (actor.frame, actor.sp)
    };
    let value_store = Store {
        pc: if unique {
            0x0005_4C4C
        } else if shared {
            0x0005_4BCC
        } else {
            0x0005_4BFC
        },
        address: world
            .guest
            .heap_base
            .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4))),
        width: 4,
        value: address,
    };
    world.set_local(actor, sp as i32, Value::Int(address as i32))?;
    observer.store(actor, site, value_store);
    let new_sp = sp.wrapping_add(1);
    let sp_store = Store {
        pc: if unique {
            0x0005_4C54
        } else if shared {
            0x0005_4BD8
        } else {
            0x0005_4C04
        },
        address: owner_word.wrapping_add(4),
        width: 4,
        value: world
            .guest
            .heap_base
            .wrapping_add(frame.wrapping_add(new_sp.wrapping_mul(4))),
    };
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observer.store(actor, site, sp_store);
    Ok(if unique {
        InitialNative::Op1F3 {
            pc: site.pc,
            acquisition,
            flags,
        }
    } else {
        InitialNative::Op18E {
            pc: site.pc,
            acquisition,
            flags,
        }
    })
}

fn resource_call_error(site: Site, error: ResourceCallError) -> ActorError {
    ActorError::Unsupported {
        what: format!("op{:#x} native component: {error}", site.word & 0xFFFF),
        site: Some(site),
    }
}

fn resource_stack_pointer(
    world: &mut World,
    site: Site,
    sp: u32,
    pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let actor = world.actor(site.actor)?;
    let address = world
        .guest_address(Ptr::Object(actor.object))?
        .wrapping_add(4);
    let value = world
        .guest
        .heap_base
        .wrapping_add(actor.frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(site.actor)?.set_stack_pointer(sp)?;
    observer.store(
        site.actor,
        site,
        Store {
            pc,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}

fn execute_text_draw(
    resource_owner: Option<&InitialResourceOwner>,
    mut text_owner: Option<&mut crate::startup_native_text::NativeText>,
    vm_owner: &OwnerKey,
    resource_call: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    context: NativeContext<'_>,
) -> Result<InitialNative, ActorError> {
    let NativeContext {
        actor,
        site,
        observer,
    } = context;
    if let Some(text) = &text_owner {
        text.check_binding(world, vm_owner)?;
    }
    let opcode = site.word & 0xFFFF;
    let uncentered = matches!(opcode, 0x1EE | 0x1F0);
    let index = if matches!(opcode, 0x1B3 | 0x1EE | 0x1EF | 0x211) {
        //45B10/45C64 read the inline word before45B18/45C6C advance the script pointer.
        // The index is already zero based; it is neither SRA12 nor decremented by this wrapper.
        let cursor = world.actor(actor)?.obj.value(0)?;
        let Ptr::Dpsx(offset) = world.as_ptr(cursor, "inline text script cursor")? else {
            return Err(ActorError::Kind(
                "inline text script cursor must address DPSX".into(),
            ));
        };
        let inline = world.dpsx_u32(offset)?;
        let next = offset.wrapping_add(4);
        world
            .actor_mut(actor)?
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(next)))?;
        observer.store(
            actor,
            site,
            Store {
                pc: match opcode {
                    0x1EE => 0x45C6C,
                    0x1EF => 0x45E48,
                    0x211 => 0x46798,
                    _ => 0x45B18,
                },
                address: world.guest_address(Ptr::Object(world.actor(actor)?.object))?,
                width: 4,
                value: world.guest_address(Ptr::Dpsx(next))?,
            },
        );
        inline
    } else {
        let sp = world.actor(actor)?.sp.wrapping_sub(1);
        let pop_pc = match opcode {
            0x1F0 => 0x45DB0,
            0x1F1 => 0x45EE0,
            _ => 0x45BBC,
        };
        resource_stack_pointer(world, site, sp, pop_pc, observer)?;
        let frame = world.actor(actor)?.frame;
        let operand = world.load(Ptr::Heap(frame.wrapping_add(sp.wrapping_mul(4))))?;
        ((world.guest_word(operand)? as i32) >> 12).wrapping_sub(1) as u32
    };
    let table = resource_owner
        .map(InitialResourceOwner::table)
        .transpose()
        .map_err(|error| ActorError::Unsupported {
            what: format!("text resource owner: {error}"),
            site: Some(site),
        })?;
    let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
        .map_err(|error| resource_call_error(site, error))?;
    let selection = resource_call
        .select_text_observed(table, index, &classes, |store| {
            if let Some(event) = apply_resource_store(world, actor, site, observer, store)? {
                events.push(event);
                observer.native(world, actor, &event);
            }
            Ok(())
        })
        .map_err(|error| resource_call_error(site, error))?;
    if site.word & 0xFFFF == 0x211 {
        let text = text_owner.as_ref().ok_or_else(|| ActorError::Unsupported {
            what: "211/2C6C4 requires native glyph widths".into(),
            site: Some(site),
        })?;
        let units = table
            .ok_or_else(|| resource_call_error(site, ResourceCallError::MissingResourceTable))?
            .selected_units(&selection)
            .map_err(|e| resource_call_error(site, e))?;
        let mut width = 0u32;
        let mut terminated = false;
        for code in units {
            if code == 0 {
                terminated = true;
                break;
            }
            width = width.wrapping_add(u32::from(
                text.cache()
                    .glyph_width(code)
                    .map_err(|e| ActorError::Range(format!("211 glyph width: {e}")))?,
            ));
        }
        if !terminated {
            return Err(ActorError::Range(
                "211/2C6F4 reached an unterminated resource string".into(),
            ));
        }
        let sp = world.actor(actor)?.sp;
        vm::set_local_observed(
            world,
            actor,
            site,
            0x467AC,
            sp,
            Value::Int(width.wrapping_shl(12) as i32),
            observer,
        )?;
        vm::set_sp_observed(world, actor, site, 0x467B4, sp.wrapping_add(1), observer)?;
        return Ok(InitialNative::TextWidth {
            pc: site.pc,
            index,
            width,
        });
    }
    let accumulator = world.engine.accumulator;
    let drawn = if accumulator < 0x200 {
        let text = text_owner.as_mut().ok_or_else(|| ActorError::Unsupported {
            what: format!(
                "text measure/draw 1972C/1A574 for resource {:#x}",
                selection.selected_pointer
            ),
            site: Some(site),
        })?;
        let units = table
            .ok_or_else(|| resource_call_error(site, ResourceCallError::MissingResourceTable))?
            .selected_units(&selection)
            .map_err(|error| resource_call_error(site, error))?;
        if text.uses_physical_packets() {
            Some(text036::draw(
                text,
                resource_call,
                events,
                world,
                NativeContext {
                    actor,
                    site,
                    observer,
                },
                &units,
                &classes,
                index,
                vm_owner,
            )?)
        } else {
            let mut parser_observer = |store: ResourceStore| {
                if store.target != ResourceStoreTarget::ParserCount {
                    return Err(owner_write(store, "text parser attempted a guest store"));
                }
                let event = InitialNative::ResourceParserCount {
                    pc: site.pc,
                    source_pc: store.pc,
                    value: store.value,
                };
                events.push(event);
                observer.native(world, actor, &event);
                Ok(())
            };
            let mut parser = crate::startup_native_text::Parser {
                owner: resource_call,
                index,
                classes: &classes,
                observe: &mut parser_observer,
            };
            let width = if uncentered {
                0
            } else {
                text.measure(&units, &mut parser)?
            };
            let parameters = &world.engine.text_parameters;
            let base = crate::startup_text::PARAMETERS_BASE;
            // Original reads G, B, R, then X and Y; the signed half-width truncates toward zero.
            let green = parameters.read_byte(base.wrapping_add(9))?;
            let blue = parameters.read_byte(base.wrapping_add(10))?;
            let red = parameters.read_byte(base.wrapping_add(8))?;
            let center = parameters.read_word(base)?;
            let offset = text036::alignment_offset(opcode, width);
            let y = parameters.read_word(base.wrapping_add(4))? as i32;
            let input = crate::startup_text_layout::Input {
                x: center.wrapping_sub(offset) as i32,
                y,
                rgb: [red, green, blue],
                skip_tag: 1,
            };
            let layout = text.draw(&units, parameters, input, &mut parser)?;
            Some((width, layout))
        }
    } else {
        None
    };
    world
        .engine
        .text_parameters
        .reset_observed(|store| observer.store(actor, site, store))?;
    if let Some((width, layout)) = drawn {
        return Ok(InitialNative::TextDraw {
            pc: site.pc,
            index,
            selected_pointer: selection.selected_pointer,
            width,
            layout,
        });
    }
    Ok(InitialNative::TextSkip {
        pc: site.pc,
        index,
        entry_address: selection.entry_address,
        selected_pointer: selection.selected_pointer,
        accumulator,
    })
}

fn execute_op208(
    resource_owner: Option<&InitialResourceOwner>,
    resource_call: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let sp = world.actor(actor)?.sp.wrapping_sub(1);
    resource_stack_pointer(world, site, sp, 0x45FD0, observer)?;
    let frame = world.actor(actor)?.frame;
    let operand = world.load(Ptr::Heap(frame.wrapping_add(sp.wrapping_mul(4))))?;
    let x = world.guest_word(operand)? as i32;
    let index = (x > 0).then(|| (x >> 12).wrapping_sub(1) as u32);
    let empty = if let Some(index) = index {
        let table = resource_owner
            .map(InitialResourceOwner::table)
            .transpose()
            .map_err(|error| ActorError::Unsupported {
                what: format!("op0x208 resource owner: {error}"),
                site: Some(site),
            })?;
        let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
            .map_err(|error| resource_call_error(site, error))?;
        let selection = resource_call
            .select_text_observed(table, index, &classes, |store| {
                if let Some(event) = apply_resource_store(world, actor, site, observer, store)? {
                    events.push(event);
                    observer.native(world, actor, &event);
                }
                Ok(())
            })
            .map_err(|error| resource_call_error(site, error))?;
        let units = table
            .ok_or_else(|| resource_call_error(site, ResourceCallError::MissingResourceTable))?
            .selected_units(&selection)
            .map_err(|error| resource_call_error(site, error))?;
        let first = units
            .first()
            .ok_or_else(|| ActorError::Range("208 missing text unit".into()))?;
        matches!(first, 0 | 10)
    } else {
        true
    };
    let result = if empty { 0x1000 } else { 0 };
    let result_sp = world.actor(actor)?.sp;
    vm::set_local_observed(
        world,
        actor,
        site,
        if empty { 0x46018 } else { 0x4600C },
        result_sp,
        Value::Int(result as i32),
        observer,
    )?;
    resource_stack_pointer(world, site, result_sp.wrapping_add(1), 0x46020, observer)?;
    Ok(InitialNative::Op208 {
        pc: site.pc,
        index,
        result,
    })
}

fn execute_op209(
    resource_owner: Option<&InitialResourceOwner>,
    resource_call: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let popped_sp = old_sp.wrapping_sub(1);
    resource_stack_pointer(world, site, popped_sp, 0x0004_6050, observer)?;
    let frame = world.actor(actor)?.frame;
    let operand = world.load(Ptr::Heap(frame.wrapping_add(popped_sp.wrapping_mul(4))))?;
    let index = ((world.guest_word(operand)? as i32) >> 12).wrapping_sub(1) as u32;
    let table = resource_owner
        .map(InitialResourceOwner::table)
        .transpose()
        .map_err(|error| ActorError::Unsupported {
            what: format!("op0x209 resource owner: {error}"),
            site: Some(site),
        })?;
    let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
        .map_err(|error| resource_call_error(site, error))?;
    let report = resource_call
        .decode_record_observed(table, index, &classes, |store| {
            if let Some(event) = apply_resource_store(world, actor, site, observer, store)? {
                events.push(event);
                observer.native(world, actor, &event);
            }
            Ok(())
        })
        .map_err(|error| resource_call_error(site, error))?;
    let parsed = matches!(report.outcome, ResourceCallOutcome::Parsed { .. });
    let result_sp = if parsed {
        world.actor(actor)?.sp
    } else {
        popped_sp
    };
    let destination = Ptr::Heap(frame.wrapping_add(result_sp.wrapping_mul(4)));
    let address = world.guest_address(destination)?;
    world.store(destination, Value::Int(report.result as i32))?;
    observer.store(
        actor,
        site,
        Store {
            pc: if parsed { 0x0004_6098 } else { 0x0004_60A8 },
            address,
            width: 4,
            value: report.result,
        },
    );
    resource_stack_pointer(
        world,
        site,
        if parsed {
            result_sp.wrapping_add(1)
        } else {
            old_sp
        },
        if parsed { 0x0004_60A4 } else { 0x0004_60AC },
        observer,
    )?;
    Ok(InitialNative::Op209 {
        pc: site.pc,
        index,
        entry_address: report.entry_address,
        record_pointer: report.record_pointer,
        outcome: report.outcome,
        result: report.result,
    })
}

fn execute_op1b2(
    resource_owner: Option<&InitialResourceOwner>,
    resource_call: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let popped_sp = world.actor(actor)?.sp.wrapping_sub(1);
    resource_stack_pointer(world, site, popped_sp, 0x45968, observer)?;
    let frame = world.actor(actor)?.frame;
    let operand = world.load(Ptr::Heap(frame.wrapping_add(popped_sp.wrapping_mul(4))))?;
    let index = (world.guest_word(operand)? >> 12).wrapping_sub(1);
    let table = resource_owner
        .map(InitialResourceOwner::table)
        .transpose()
        .map_err(|error| ActorError::Unsupported {
            what: format!("op0x1b2 resource owner: {error}"),
            site: Some(site),
        })?;
    let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
        .map_err(|error| resource_call_error(site, error))?;
    let report = resource_call
        .speaker_number_observed(table, index, &classes, |store| {
            if let Some(event) = apply_resource_store(world, actor, site, observer, store)? {
                events.push(event);
                observer.native(world, actor, &event);
            }
            Ok(())
        })
        .map_err(|error| resource_call_error(site, error))?;
    // 45A18 reloads SP after the optional parser, even on the no-dollar branch.
    let result_sp = world.actor(actor)?.sp;
    let destination = Ptr::Heap(frame.wrapping_add(result_sp.wrapping_mul(4)));
    let address = world.guest_address(destination)?;
    world.store(destination, Value::Int(report.result as i32))?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x45A20,
            address,
            width: 4,
            value: report.result,
        },
    );
    resource_stack_pointer(world, site, result_sp.wrapping_add(1), 0x45A28, observer)?;
    Ok(InitialNative::Op1B2 {
        pc: site.pc,
        index,
        entry_address: report.selection.entry_address,
        record_pointer: report.selection.record_pointer,
        result: report.result,
    })
}

fn operand_stack(world: &World, actor: usize) -> Result<(u32, Vec<u32>), ActorError> {
    let ac = world.actor(actor)?;
    let mut operands = Vec::new();
    for index in 0..ac.sp {
        operands.push(world.guest_word(world.local(actor, index as i32)?)?);
    }
    let guest_sp = world
        .guest
        .heap_base
        .wrapping_add(ac.frame.wrapping_add(ac.sp.wrapping_mul(4)));
    Ok((guest_sp, operands))
}

fn owner_write(store: ResourceStore, error: impl std::fmt::Display) -> ResourceCallError {
    ResourceCallError::OwnerWrite {
        pc: store.pc,
        target: store.target,
        reason: error.to_string(),
    }
}

fn apply_resource_store(
    world: &mut World,
    actor: usize,
    script: Site,
    observer: &mut dyn vm::Observer,
    store: ResourceStore,
) -> Result<Option<InitialNative>, ResourceCallError> {
    let ResourceStoreTarget::Guest(address) = store.target else {
        return Ok(Some(InitialNative::ResourceParserCount {
            pc: script.pc,
            source_pc: store.pc,
            value: store.value,
        }));
    };
    let object = world
        .actor(actor)
        .map_err(|error| owner_write(store, error))?
        .object;
    let object_address = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| owner_write(store, "resource object has no compatibility address"))?;
    match store.pc {
        0x0003_E488 if address == object_address => {
            let pointer = world
                .resolve(store.value)
                .map_err(|error| owner_write(store, error))?;
            let Ptr::Dpsx(offset) = pointer else {
                return Err(owner_write(store, "resource cursor is not a DPSX pointer"));
            };
            world
                .actor_mut(actor)
                .and_then(|actor| actor.obj.set_value(0, Value::Ptr(Ptr::Dpsx(offset))))
                .map_err(|error| owner_write(store, error))?;
        }
        0x0003_E4C0 | 0x0003_E4D8 => {
            let (expected_sp, _) =
                operand_stack(world, actor).map_err(|error| owner_write(store, error))?;
            if address != expected_sp {
                return Err(owner_write(
                    store,
                    format!(
                        "resource result address {address:#010x} differs from current SP {expected_sp:#010x}"
                    ),
                ));
            }
            let sp = world
                .actor(actor)
                .map_err(|error| owner_write(store, error))?
                .sp;
            world
                .set_local(actor, sp as i32, Value::Int(store.value as i32))
                .map_err(|error| owner_write(store, error))?;
        }
        0x0003_E4CC | 0x0003_E4E0 if address == object_address.wrapping_add(4) => {
            let (old_sp, _) =
                operand_stack(world, actor).map_err(|error| owner_write(store, error))?;
            let expected = old_sp.wrapping_add(4);
            if store.value != expected {
                return Err(owner_write(
                    store,
                    format!(
                        "resource SP store {:#010x} differs from {expected:#010x}",
                        store.value
                    ),
                ));
            }
            let ac = world
                .actor_mut(actor)
                .map_err(|error| owner_write(store, error))?;
            let next_sp = ac
                .sp
                .checked_add(1)
                .ok_or_else(|| owner_write(store, "resource operand SP overflow"))?;
            ac.set_stack_pointer(next_sp)
                .map_err(|error| owner_write(store, error))?;
        }
        _ => {
            return Err(owner_write(store, "unsupported resource guest store"));
        }
    }
    observer.store(
        actor,
        script,
        Store {
            pc: store.pc,
            address,
            width: store.width,
            value: store.value,
        },
    );
    Ok(None)
}

fn execute_op206(
    resource_owner: Option<&InitialResourceOwner>,
    resource_call: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<InitialNative, ActorError> {
    let Some(owner) = resource_owner else {
        return Err(ActorError::Unsupported {
            what: "op0x206 requires the reaching resource-table owner at 0x7dfec".into(),
            site: Some(site),
        });
    };
    let table = owner.table().map_err(|error| ActorError::Unsupported {
        what: format!("op0x206 resource owner: {error}"),
        site: Some(site),
    })?;
    let object = world.actor(actor)?.object;
    let object_address = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: "op0x206 has no nonzero object compatibility address".into(),
            site: Some(site),
        })?;
    let cursor = world.actor(actor)?.obj.value(0)?;
    let script_pc = world.guest_address(world.as_ptr(cursor, "op0x206 script cursor")?)?;
    let inline = match world.as_ptr(cursor, "op0x206 script cursor")? {
        Ptr::Dpsx(offset) => world.dpsx_u32(offset).ok(),
        _ => None,
    };
    let (operand_sp, operands) = operand_stack(world, actor)?;
    let mut state = ResourceVmState::new(object_address, script_pc, operand_sp, operands)
        .map_err(|error| resource_call_error(site, error))?;
    let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
        .map_err(|error| resource_call_error(site, error))?;
    let report = resource_call
        .execute_observed(&mut state, Some(table), inline, &classes, |store| {
            if let Some(event) = apply_resource_store(world, actor, site, observer, store)? {
                events.push(event);
                observer.native(world, actor, &event);
            }
            Ok(())
        })
        .map_err(|error| resource_call_error(site, error))?;
    let actual_cursor = world.actor(actor)?.obj.value(0)?;
    let actual_script_pc =
        world.guest_address(world.as_ptr(actual_cursor, "op0x206 final cursor")?)?;
    let (actual_sp, actual_operands) = operand_stack(world, actor)?;
    if actual_script_pc != state.script_pc
        || actual_sp != state.operand_sp
        || actual_operands != state.operands
    {
        return Err(ActorError::Unsupported {
            what: "op0x206 World and component final cursor/stack differ".into(),
            site: Some(site),
        });
    }
    Ok(InitialNative::Op206 {
        pc: site.pc,
        inline: report.inline,
        entry_address: report.entry_address,
        record_pointer: report.record_pointer,
        outcome: report.outcome,
        result: report.result,
    })
}

impl InitialVm {
    fn run_inner(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        frames: Option<&mut FrameBlocks>,
        startup: Option<&mut StartupContext<'_>>,
        actor: usize,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        let result = self.run_inner_unfallible(world, level, frames, startup, actor, observer);
        if let Err(error) = &result {
            self.control.failure.get_or_insert_with(|| error.clone());
        }
        result
    }

    fn run_inner_unfallible(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        mut frames: Option<&mut FrameBlocks>,
        mut startup: Option<&mut StartupContext<'_>>,
        actor: usize,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        let mut handled = 0usize;
        self.effected = true;
        let has_frames = frames.is_some() || world.heap.frame_blocks().is_some();
        let has_resource_owner = self.resource_owner.is_some();
        let deferred: &[u32] = match (has_frames, has_resource_owner) {
            (true, true) => &[0xEC, 0x1E2, 0x173, 0x174, 0xE3, 0x206, 0x1FA, 0x8A, 0xD9],
            (true, false) => &[0xEC, 0x1E2, 0x173, 0x174, 0xE3, 0x206, 0xD9],
            (false, true) => &[0xEC, 0x173, 0x174, 0xE3, 0x206, 0x1FA, 0x8A, 0xD9],
            (false, false) => &[0xEC, 0x173, 0x174, 0xE3, 0x206, 0xD9],
        };
        let mut deferred = deferred.to_vec();
        if startup
            .as_ref()
            .is_some_and(|s| s.initial.has_installed_world())
        {
            deferred.extend([0xA7, 0xDD, 0xB1, 0x121]);
        }
        loop {
            let result = vm::run_with_level_and_defer(world, level, actor, observer, &deferred);
            match result {
                Ok(()) => return Ok(()),
                Err(error) => {
                    let ActorError::Unsupported {
                        site: Some(site),
                        what,
                    } = &error
                    else {
                        return Err(error);
                    };
                    if handled >= MAX_BRIDGE_HANDLERS {
                        return Err(ActorError::Unsupported {
                            what: "initial-execution bridge handler limit".into(),
                            site: Some(*site),
                        });
                    }
                    if !self.handle(
                        world,
                        level,
                        frames.as_deref_mut(),
                        startup.as_deref_mut(),
                        NativeContext {
                            actor,
                            site: *site,
                            observer,
                        },
                        what,
                    )? {
                        return Err(error);
                    }
                    handled += 1;
                    if world.actor(actor)?.obj.u32(0x9C)? & 0x12 != 0 {
                        return Ok(());
                    }
                }
            }
        }
    }
}

impl VmWithLevel for InitialVm {
    fn run_with_level(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        self.run_inner(world, level, None, None, actor, observer)
    }
}

fn run_live_header(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<HeaderFetch, ActorError> {
    let current = match world.actor(actor)?.obj.value(0)? {
        Value::Ptr(Ptr::Dpsx(current)) => current,
        value => return Err(ActorError::Kind(format!("CF current cursor {value:?}"))),
    };
    let object = world.actor(actor)?.object;
    let address = world.guest_address(Ptr::Object(object))?;
    // The ordinary VM already completed this fetch's script-PC store.
    observer.store(
        actor,
        site,
        Store {
            pc: 0x0003_C220,
            address,
            width: 4,
            value: world.guest_word(Value::Ptr(Ptr::Dpsx(current)))?,
        },
    );
    let mut store =
        |world: &mut World, pc: u32, offset: u32, target: u32| -> Result<(), ActorError> {
            let value = Value::Ptr(Ptr::Dpsx(target));
            let guest = world.guest_word(value)?;
            world.actor_mut(actor)?.obj.set_value(offset, value)?;
            observer.store(
                actor,
                site,
                Store {
                    pc,
                    address: address.wrapping_add(offset),
                    width: 4,
                    value: guest,
                },
            );
            Ok(())
        };
    let operand = current.wrapping_add(4);
    store(world, 0x0004_4488, 0, operand)?;
    let displacement = world.dpsx_u32(operand)?;
    let entry = operand.wrapping_add(4);
    store(world, 0x0004_4494, 0, entry)?;
    let object_20 = entry.wrapping_add(displacement);
    store(world, 0x0004_44A0, 0x20, object_20)?;
    Ok(HeaderFetch {
        opcode: site.word,
        inline_words: [world.dpsx_u32(current)?, displacement],
        entry: crate::actor_init::DpsxOffset(entry),
        object_20: crate::actor_init::DpsxOffset(object_20),
    })
}

fn skip_inline_records(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(u32, u32), ActorError> {
    fn store_pc(
        world: &mut World,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
        source: u32,
        pc: u32,
    ) -> Result<(), ActorError> {
        let address = world.guest_word(Value::Ptr(Ptr::Object(world.actor(actor)?.object)))?;
        let value = world.guest.dpsx_base.wrapping_add(pc);
        world
            .actor_mut(actor)?
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(pc)))?;
        observer.store(
            actor,
            site,
            Store {
                pc: source,
                address,
                width: 4,
                value,
            },
        );
        Ok(())
    }
    let mut pc = site.pc.wrapping_add(4);
    let count = world.dpsx_u32(pc)?;
    pc = pc.wrapping_add(4);
    // Count-zero branch delay; original stores even when no inline word is read.
    store_pc(world, actor, site, observer, 0x43E70, pc)?;
    for _ in 0..count {
        let op = world.dpsx_u32(pc)? & 0xFFFF;
        pc = pc.wrapping_add(4);
        store_pc(world, actor, site, observer, 0x43EA0, pc)?;
        // The source compares op+0x101. Only0x45 and0xE2 consume another word;
        // every other opcode is skipped without dispatch or loading operands.
        if matches!(op, 0x45 | 0xE2) {
            pc = pc.wrapping_add(4);
            store_pc(world, actor, site, observer, 0x43ED0, pc)?;
        }
    }
    Ok((count, pc))
}

/// Runs the reached callback sequence for one already eligible object.
///
/// The original next link is saved before animation, event and VM callbacks. It is returned after
/// success even if a callback relinks the current list. On error, all completed writes remain and
/// the post-VM clears are not performed. The caller owns object-phase prologue, eligibility,
/// physics and post phases; none is silently skipped by this function.
pub fn run_object_callback<V: VmWithLevel + ?Sized>(
    world: &mut World,
    level: &mut LevelState,
    actor: usize,
    script: &mut V,
    observer: &mut dyn vm::Observer,
) -> Result<Option<usize>, ActorError> {
    let object = world.actor(actor)?.object;
    let next = world.next_object(object);
    world.rng_actor = Some(actor);
    anim::advance_observed(world, actor, |store| {
        observer.caller_store(ObjectId(object), store)
    })?;
    anim::events_observed(world, actor, |store| {
        observer.caller_store(ObjectId(object), store)
    })?;
    script.run_with_level(world, level, actor, observer)?;
    world.rng_actor = None;
    let object = world.actor_mut(actor)?;
    object.obj.set_value(0xE0, Value::ZERO)?;
    object.obj.set_u16(0x130, 0)?;
    Ok(next)
}

/// `pass` is the list walk that selected the actor: the primary walk `0x0003ACC0` runs
/// animation advance `0x0003A2B0` and the `0x0003AD90/0x0003AD94` clears, the secondary walk
/// `0x0003ADCC` does not, whatever the pool of the object's own storage.
fn run_initial_callback(
    world: &mut World,
    level: &mut LevelState,
    frames: Option<&mut FrameBlocks>,
    startup: Option<&mut StartupContext<'_>>,
    identity: (usize, crate::initial_objects::PoolKind),
    script: &mut InitialVm,
    observer: &mut dyn vm::Observer,
) -> Result<Option<usize>, ActorError> {
    let (actor, pass) = identity;
    let object = world.actor(actor)?.object;
    let next = world.next_object(object);
    world.rng_actor = Some(actor);
    if pass == crate::initial_objects::PoolKind::Primary {
        anim::advance_observed(world, actor, |store| {
            observer.caller_store(ObjectId(object), store)
        })?;
    }
    anim::events_observed(world, actor, |store| {
        observer.caller_store(ObjectId(object), store)
    })?;
    script.run_inner(world, level, frames, startup, actor, observer)?;
    world.rng_actor = None;
    if pass == crate::initial_objects::PoolKind::Secondary {
        return Ok(next);
    }
    let object_address = world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Range("initial callback object address".into()))?;
    let object_record = world.actor_mut(actor)?;
    object_record.obj.set_value(0xE0, Value::ZERO)?;
    observer.caller_store(
        ObjectId(object),
        Store {
            pc: 0x0003_AD90,
            address: object_address.wrapping_add(0xE0),
            width: 4,
            value: 0,
        },
    );
    object_record.obj.set_u16(0x130, 0)?;
    observer.caller_store(
        ObjectId(object),
        Store {
            pc: 0x0003_AD94,
            address: object_address.wrapping_add(0x130),
            width: 2,
            value: 0,
        },
    );
    Ok(next)
}

/// One fetched word and its live operand-stack view before dispatch.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InitialFetch {
    /// DPSX byte offset.
    pub pc: u32,
    /// Raw script word.
    pub word: u32,
    /// Stack pointer in words above the frame base.
    pub sp: u32,
    /// Four topmost slots, top first, including `Value::ZERO` padding used by the ordinary VM.
    pub top: [Value; 4],
    /// Every live frame word from base through SP. A diagnostic access failure is retained
    /// explicitly instead of replacing missing words with zero.
    pub frame: Result<Vec<Value>, ActorError>,
}

/// Result of one callback/VM invocation, including the failing fetch and all prior side effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitialRun {
    owner_token: Rc<()>,
    selection_token: Option<Rc<()>>,
    owner: (ObjectId, u32, usize),
    /// One-based invocation number of this owner.
    pub call: usize,
    /// Original next object saved before callbacks, in its own memory pool.
    pub saved_next: Option<crate::initial_objects::PoolObject>,
    /// Every actual ordinary-VM fetch, with no inline operand presented as an opcode.
    pub fetches: Vec<InitialFetch>,
    /// Bridge handlers completed before the stop or error.
    pub natives: Vec<InitialNative>,
    /// Constructor/scheduler/script events recorded at their actual hooks in one shared journal.
    pub events: crate::startup_events::JournalEvents,
    /// Natural wait/yield/stop or the exact next error.
    pub outcome: Result<VmStop, ActorError>,
}

impl InitialRun {
    pub(crate) fn matches_selection(&self, expected: Option<&Rc<()>>) -> bool {
        match (&self.selection_token, expected) {
            (Some(actual), Some(expected)) => Rc::ptr_eq(actual, expected),
            _ => false,
        }
    }

    pub(crate) fn belongs_to(&self, execution: &InitialExecution) -> bool {
        Rc::ptr_eq(&self.owner_token, &execution.owner_token)
            && self.owner == (execution.object, execution.record, execution.actor)
    }

    /// Moves the actual sink back to the caller for subsequent scheduler stages.
    /// Events keep their sequence and order; no observations are recreated from summaries.
    pub fn take_startup_journal(&mut self) -> crate::startup_events::StartupJournal {
        crate::startup_events::StartupJournal::from_recorded_events(std::mem::take(
            &mut self.events,
        ))
    }
}

/// Constructor/header failure before an [`InitialExecution`] owner can be returned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitialError {
    /// Op `0xCF` or its resource reads failed.
    Bootstrap(BootstrapError),
    /// Identity validation or native constructor-field handoff failed.
    Handoff(HandoffError),
}

impl fmt::Display for InitialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bootstrap(error) => write!(f, "initial script header: {error}"),
            Self::Handoff(error) => write!(f, "initial native handoff: {error}"),
        }
    }
}

impl std::error::Error for InitialError {}

impl From<BootstrapError> for InitialError {
    fn from(error: BootstrapError) -> Self {
        Self::Bootstrap(error)
    }
}

impl From<HandoffError> for InitialError {
    fn from(error: HandoffError) -> Self {
        Self::Handoff(error)
    }
}

/// One-shot constructor/header owner and repeatable ordinary-VM continuation of one real object.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct InitialExecution {
    // Host lifecycle identity; equal guest object/record/actor coordinates do not identify an
    // invocation owner in another World or a separately constructed execution adapter.
    owner_token: Rc<()>,
    lifecycle: ExecutionBinding,
    last_selection: Option<Rc<()>>,
    shared_vm: Option<OwnerKey>,
    using_shared_vm: bool,
    ready: Option<ScriptReady>,
    object: ObjectId,
    pool_object: crate::initial_objects::PoolObject,
    record: u32,
    first_fetch: Option<HeaderFetch>,
    actor: usize,
    script: InitialVm,
    calls: usize,
    failure: Option<ActorError>,
    callback_completed: bool,
}

/// Distinct host owners captured before the first constructor/header write.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub(crate) struct ExecutionBinding {
    pub(crate) guarded: bool,
    pub(crate) world: OwnerKey,
    pub(crate) frames: Option<OwnerKey>,
    pub(crate) state: Option<OwnerKey>,
}

impl ExecutionBinding {
    fn capture(world: &World) -> Self {
        let frames = world.heap.frame_blocks();
        Self {
            guarded: false,
            world: world.lifecycle.key(),
            frames: frames.map(FrameBlocks::owner_key),
            state: frames.and_then(FrameBlocks::initial_owner_key),
        }
    }

    pub(crate) fn matches_world(&self, world: &World) -> bool {
        if !self.world.matches(&world.lifecycle.key()) {
            return false;
        }
        match (&self.frames, world.heap.frame_blocks()) {
            (Some(expected), Some(actual)) => {
                expected.matches(&actual.owner_key())
                    && match (&self.state, actual.initial_owner_key()) {
                        (Some(expected), Some(actual)) => expected.matches(&actual),
                        (None, None) => true,
                        _ => false,
                    }
            }
            (None, None) => true,
            _ => false,
        }
    }
}

impl InitialExecution {
    pub(crate) fn new_dynamic_attached(
        world: &World,
        actor: usize,
        pool_object: crate::initial_objects::PoolObject,
        record: u32,
        anchor: crate::actor_init::DpsxOffset,
        globals: InitialGlobals,
    ) -> Result<Self, ActorError> {
        let object = ObjectId(world.actor(actor)?.object);
        validate_actor_identity(world, actor, object)
            .map_err(|error| ActorError::Range(error.to_string()))?;
        if world.actor(actor)?.obj.value(0)? != Value::Ptr(Ptr::Dpsx(anchor.0)) {
            return Err(ActorError::Unsupported {
                what: "dynamic attachment differs from live constructor anchor".into(),
                site: None,
            });
        }
        let mut lifecycle = ExecutionBinding::capture(world);
        lifecycle.guarded = true;
        // CF remains the first ordinary VM instruction, after the scheduler's callback prologue.
        Ok(Self {
            owner_token: Rc::new(()),
            lifecycle,
            last_selection: None,
            shared_vm: None,
            using_shared_vm: false,
            ready: None,
            object,
            pool_object,
            record,
            first_fetch: None,
            actor,
            script: InitialVm::new(globals),
            calls: 0,
            failure: None,
            callback_completed: false,
        })
    }

    pub(crate) fn new_attached(
        resource: Resource<'_>,
        constructed: &Constructed,
        world: &mut World,
        actor: usize,
        globals: InitialGlobals,
    ) -> Result<Self, InitialError> {
        let mut execution = Self::new(resource, constructed, world, actor, globals)?;
        execution.lifecycle.guarded = true;
        Ok(execution)
    }

    /// Validates the constructor-identified actor and current list membership before op `0xCF`.
    ///
    /// Constructor allocation is not repeated. Op `0xCF` and native construction writes happen once
    /// here; later [`Self::run`] calls continue only after successful waits/yields. A failure is
    /// terminal for this execution owner: the advanced diagnostic PC must not skip the failed op.
    pub fn new(
        resource: Resource<'_>,
        constructed: &Constructed,
        world: &mut World,
        actor: usize,
        globals: InitialGlobals,
    ) -> Result<Self, InitialError> {
        let object = constructed.object;
        let lifecycle = ExecutionBinding::capture(world);
        validate_actor(world, actor, object)?;
        let ready = constructed.enter_script(resource)?;
        apply_native_construction(world, actor, &ready)?;
        Ok(Self {
            owner_token: Rc::new(()),
            lifecycle,
            last_selection: None,
            shared_vm: None,
            using_shared_vm: false,
            object,
            pool_object: crate::initial_objects::PoolObject {
                pool: crate::initial_objects::PoolKind::Primary,
                object,
            },
            record: constructed.record.offset,
            first_fetch: Some(ready.first_fetch),
            ready: Some(ready),
            actor,
            script: InitialVm::new(globals),
            calls: 0,
            failure: None,
            callback_completed: false,
        })
    }

    /// Initial-loader construction snapshot, absent for a live dynamic constructor.
    /// Dynamic execution never fabricates a resource creation record or replays object fields.
    pub const fn ready(&self) -> Option<&ScriptReady> {
        self.ready.as_ref()
    }

    /// Actual op-`0xCF` result, absent until a live dynamic object's first VM dispatch completes.
    pub fn first_fetch(&self) -> Option<HeaderFetch> {
        self.first_fetch.or(self.script.first_header)
    }

    /// Pool object of this callback lifetime.
    pub const fn object(&self) -> ObjectId {
        self.object
    }

    /// Original pool and slot of this callback lifetime.
    pub const fn pool_object(&self) -> crate::initial_objects::PoolObject {
        self.pool_object
    }

    /// Creation identity: loader record offset, or dynamic constructor script anchor.
    pub const fn record(&self) -> u32 {
        self.record
    }

    /// Constructor-identified destination actor.
    pub const fn actor(&self) -> usize {
        self.actor
    }

    /// VM bridge and its separate property-157 input.
    pub const fn script(&self) -> &InitialVm {
        &self.script
    }

    /// Mutable bridge for controlled input changes between calls.
    pub fn script_mut(&mut self) -> &mut InitialVm {
        &mut self.script
    }

    /// Number of calls already attempted, including calls ending in an error.
    pub const fn calls(&self) -> usize {
        self.calls
    }

    /// Whether the latest call returned successfully after both caller-cleanup stores.
    /// This is execution state, not a conclusion inferred from the last fetched opcode.
    pub const fn callback_completed(&self) -> bool {
        self.callback_completed
    }

    pub(crate) const fn lifecycle_binding(&self) -> &ExecutionBinding {
        &self.lifecycle
    }

    /// Continues the same object after a successful call. Following an error, returns that error
    /// without executing callbacks or bytecode; partial state remains available for diagnostics.
    pub fn run(&mut self, world: &mut World, level: &mut LevelState) -> InitialRun {
        self.run_inner(
            world,
            level,
            None,
            None,
            crate::startup_events::StartupJournal::new(),
        )
    }

    /// Continues with the constructor journal and the frame owner already attached to `World.heap`.
    /// No earlier missing handler is skipped and no second allocator is supplied.
    pub fn run_with_journal(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        journal: crate::startup_events::StartupJournal,
    ) -> InitialRun {
        self.run_inner(world, level, None, None, journal)
    }

    /// Continues a guarded callback with its actual pool/scheduler owner available to D9.
    /// A terminal execution cannot be retried with this method; earlier failures remain terminal.
    pub fn run_with_lifecycle(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        initial: &mut InitialState,
        inputs: StartupInputs,
        journal: crate::startup_events::StartupJournal,
    ) -> InitialRun {
        if !initial.level_owner_matches(level) {
            return self.reject_owner(journal);
        }
        let mut startup = StartupContext { initial, inputs };
        self.run_inner(world, level, None, Some(&mut startup), journal)
    }

    /// Runs with the unique startup VM services shared by all selected object lifetimes.
    /// Resource ownership and property globals move into the active invocation and back; no
    /// actor-specific copy is used. Subsequent calls cannot substitute another service owner or
    /// fall back to this execution's inactive component bridge.
    pub fn run_with_shared_vm(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        initial: &mut InitialState,
        inputs: StartupInputs,
        shared: &mut InitialVm,
        journal: crate::startup_events::StartupJournal,
    ) -> InitialRun {
        let key = shared.owner.key();
        if (self.failure.is_none()
            && self.last_selection.as_ref().is_some_and(|previous| {
                initial
                    .callback_selection_token()
                    .as_ref()
                    .is_some_and(|current| Rc::ptr_eq(previous, current))
            }))
            || !initial.level_owner_matches(level)
            || !initial.pending_callback_matches(self.pool_object, self.actor, world)
            || self
                .shared_vm
                .as_ref()
                .is_some_and(|actual| !actual.matches(&key))
            || !initial.bind_shared_vm(&key, &self.lifecycle, world)
        {
            return self.reject_owner(journal);
        }
        self.shared_vm = Some(key);
        self.using_shared_vm = true;
        std::mem::swap(&mut self.script, shared);
        self.script.first_header = None;
        let run = self.run_with_lifecycle(world, level, initial, inputs, journal);
        if self.first_fetch.is_none() {
            self.first_fetch = self.script.first_header;
        }
        std::mem::swap(&mut self.script, shared);
        self.using_shared_vm = false;
        run
    }

    fn reject_owner(&self, mut journal: crate::startup_events::StartupJournal) -> InitialRun {
        InitialRun {
            owner_token: Rc::clone(&self.owner_token),
            selection_token: None,
            owner: (self.object, self.record, self.actor),
            call: self.calls,
            saved_next: None,
            fetches: Vec::new(),
            natives: Vec::new(),
            events: journal.take(),
            outcome: Err(ActorError::Unsupported {
                what: "initial execution lifecycle owner mismatch".into(),
                site: None,
            }),
        }
    }

    /// Continues through reached allocation calls with the existing constructor frame owner and journal.
    /// No earlier missing handler is skipped: the same terminal failure applies to this path.
    pub fn run_with_frames(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        frames: &mut FrameBlocks,
        journal: crate::startup_events::StartupJournal,
    ) -> InitialRun {
        self.run_inner(world, level, Some(frames), None, journal)
    }

    fn run_inner(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        frames: Option<&mut FrameBlocks>,
        startup: Option<&mut StartupContext<'_>>,
        mut journal: crate::startup_events::StartupJournal,
    ) -> InitialRun {
        // Host-owner rejection is not a guest callback attempt. Preserve the current invocation,
        // terminal state and incoming journal, and do not inspect or mutate foreign actor payload.
        if !self.lifecycle.matches_world(world)
            || (self.shared_vm.is_some() && !self.using_shared_vm)
            || (self.lifecycle.frames.is_some() && frames.is_some())
            || startup.as_ref().is_some_and(|startup| {
                !self.lifecycle.guarded
                    || !startup.initial.pending_callback_matches(
                        self.pool_object,
                        self.actor,
                        world,
                    )
                    || !startup
                        .initial
                        .matches_execution_binding(&self.lifecycle, world)
                    || (self.failure.is_none()
                        && self.last_selection.as_ref().is_some_and(|previous| {
                            startup
                                .initial
                                .callback_selection_token()
                                .as_ref()
                                .is_some_and(|current| Rc::ptr_eq(previous, current))
                        }))
            })
        {
            return self.reject_owner(journal);
        }
        self.calls = self.calls.saturating_add(1);
        self.callback_completed = false;
        let selection_token = startup
            .as_ref()
            .and_then(|context| context.initial.callback_selection_token());
        self.last_selection = selection_token.clone();
        let actor = self.actor;
        let saved_next = if let Some(context) = startup.as_ref() {
            context.initial.pending_successor()
        } else {
            match world.actor(actor) {
                Ok(actor) => world.next_object(actor.object).map(|object| {
                    crate::initial_objects::PoolObject {
                        pool: self.pool_object.pool,
                        object: ObjectId(object),
                    }
                }),
                Err(_) => None,
            }
        };
        let pass = startup.as_ref().map_or(self.pool_object.pool, |context| {
            context.initial.pending_pass()
        });
        let linked_in_pass = startup
            .as_ref()
            .map(|context| context.initial.linked_in_pass(self.pool_object, world));
        if let Some(error) = &self.failure {
            return InitialRun {
                owner_token: Rc::clone(&self.owner_token),
                selection_token,
                owner: (self.object, self.record, actor),
                call: self.calls,
                saved_next,
                fetches: Vec::new(),
                natives: Vec::new(),
                events: journal.take(),
                outcome: Err(error.clone()),
            };
        }
        let mut recorder = StartupRecorder::from_journal(journal);
        // The object's pool identifies its record; the walk that selected it must contain it.
        let validation = match linked_in_pass {
            Some(true) => validate_actor_identity(world, actor, self.object),
            Some(false) => Err(HandoffError::ObjectNotLinked {
                object: self.object,
            }),
            None if self.pool_object.pool == crate::initial_objects::PoolKind::Secondary => {
                validate_actor_identity(world, actor, self.object)
            }
            None => validate_actor(world, actor, self.object),
        };
        let result = validation
            .map_err(|error| ActorError::Range(format!("initial execution identity: {error}")))
            .and_then(|()| {
                run_initial_callback(
                    world,
                    level,
                    frames,
                    startup,
                    (actor, pass),
                    &mut self.script,
                    &mut recorder,
                )
            });
        let natives = self.script.take_events();
        let outcome = result.and_then(|_| {
            let ac = world.actor(actor)?;
            let pc = match ac.obj.value(0)? {
                Value::Ptr(Ptr::Dpsx(pc)) => pc,
                _ => 0,
            };
            let flags = ac.obj.u32(0x9C)?;
            if recorder.fetches().is_empty() && flags & 0x10 == 0 {
                Ok(VmStop::Waiting { pc })
            } else if flags & 0x10 != 0 {
                Ok(VmStop::Stopped { pc })
            } else {
                Ok(VmStop::Yielded { pc })
            }
        });
        if let Err(error) = &outcome {
            recorder.journal_mut().record_failure(StartupFailure {
                object: self.object,
                error: error.clone(),
            });
            self.failure = Some(error.clone());
        }
        let (mut journal, fetches, _) = recorder.into_parts();
        self.callback_completed = outcome.is_ok();
        InitialRun {
            owner_token: Rc::clone(&self.owner_token),
            selection_token,
            owner: (self.object, self.record, actor),
            call: self.calls,
            saved_next,
            fetches,
            natives,
            events: journal.take(),
            outcome,
        }
    }
}

fn validate_actor_identity(
    world: &World,
    actor: usize,
    object: ObjectId,
) -> Result<(), HandoffError> {
    let actual = world.actor(actor).map_err(HandoffError::from)?.object;
    if actual != object.0 || world.actor_of(object.0) != Some(actor) {
        return Err(HandoffError::IdentityMismatch {
            constructed: object,
            actor,
            actual,
        });
    }
    Ok(())
}

fn validate_actor(world: &World, actor: usize, object: ObjectId) -> Result<(), HandoffError> {
    validate_actor_identity(world, actor, object)?;
    if !world.object_order.contains(&object.0) {
        return Err(HandoffError::ObjectNotLinked { object });
    }
    Ok(())
}
