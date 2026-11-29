//! The state the bounded runtime works on: the `DPSX` bytes the scripts and records live in, the
//! object table, the ported actors, the script heap, the VM globals and the engine words the ported
//! code reads.

use crate::actor::{Block, OBJECT_SIZE};
use crate::level_state::LevelState;
use crate::math::{Logged, Rand, RngCall, Tables};
use crate::value::{EngineWord, Ptr, Value};
use crate::{ActorError, input};

/// Number of VM globals (`0x0007F7EC`, 256 words; op `0x0A`/`0x06`/`0x43` index them).
pub const VM_GLOBALS: usize = 256;
/// Guest address of the VM globals (`0x00043BFC`: `lui 0x8; addiu -0x814`).
pub const VM_GLOBALS_ADDRESS: u32 = 0x0007_F7EC;

/// Guest addresses at the continuation boundary: where the checkpoint's integers that are really
/// addresses point. Used when such an integer is used as an address, and to show native handles as
/// guest addresses in comparisons with the reference.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct GuestMap {
    /// Guest address of the `DPSX` chunk buffer (`[0x0007E0FC]`).
    pub dpsx_base: u32,
    /// Length of the chunk.
    pub dpsx_len: u32,
    /// Guest address of the script heap block.
    pub heap_base: u32,
    /// Guest address of every object of the object table, in table order.
    pub objects: Vec<u32>,
}

impl GuestMap {
    /// The handle for a guest address taken from the continuation (heap length from `heap_len`).
    pub fn resolve(&self, address: u32, heap_len: u32) -> Result<Ptr, ActorError> {
        self.classify(address, heap_len)?
            .ok_or_else(|| ActorError::Unsupported {
                what: format!(
                    "continuation address {:#x} outside the mapped guest regions",
                    address & 0x1FFF_FFFF
                ),
                site: None,
            })
    }

    /// Classifies a raw word without requiring it to denote a mapped address.
    /// Invalid addresses inside a mapped owner retain their original typed errors.
    pub fn classify(&self, address: u32, heap_len: u32) -> Result<Option<Ptr>, ActorError> {
        let a = address & 0x1FFF_FFFF;
        if a >= self.dpsx_base && a < self.dpsx_base.wrapping_add(self.dpsx_len) {
            return Ok(Some(Ptr::Dpsx(a - self.dpsx_base)));
        }
        if a >= self.heap_base && a < self.heap_base.wrapping_add(heap_len) {
            return Ok(Some(Ptr::Heap(a - self.heap_base)));
        }
        if (crate::level_state::INITIAL_CURRENT_ADDRESS..crate::level_state::INITIAL_SAVED_ADDRESS)
            .contains(&a)
        {
            return Ok(Some(Ptr::Initial(a)));
        }
        if (VM_GLOBALS_ADDRESS..VM_GLOBALS_ADDRESS + 4 * VM_GLOBALS as u32).contains(&a) {
            if !a.is_multiple_of(4) {
                return Err(ActorError::Range(format!(
                    "unaligned VM global address {a:#x}"
                )));
            }
            return Ok(Some(Ptr::Global((a - VM_GLOBALS_ADDRESS) / 4)));
        }
        if a == EngineWord::W7E45C.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7E45C)));
        }
        if a == EngineWord::W7F274.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7F274)));
        }
        if a == EngineWord::W7E548.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7E548)));
        }
        if a == EngineWord::W803F8.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W803F8)));
        }
        if a == EngineWord::W7F710.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7F710)));
        }
        for word in [EngineWord::W7E100, EngineWord::W7E104, EngineWord::W7E108] {
            if a == word.address() {
                return Ok(Some(Ptr::Engine(word)));
            }
        }
        if a == EngineWord::W7E378.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7E378)));
        }
        if a == EngineWord::W7E460.address() {
            return Ok(Some(Ptr::Engine(EngineWord::W7E460)));
        }
        if a == EngineWord::Object7DCB0.address() {
            return Ok(Some(Ptr::Engine(EngineWord::Object7DCB0)));
        }
        if a == EngineWord::DialogueControl.address() {
            return Ok(Some(Ptr::Engine(EngineWord::DialogueControl)));
        }
        for (i, &o) in self.objects.iter().enumerate() {
            if a == o {
                return Ok(Some(Ptr::Object(i)));
            }
            if a > o && a < o + OBJECT_SIZE as u32 {
                return Err(ActorError::Unsupported {
                    what: format!("continuation address {a:#x} inside object {i} (field pointer)"),
                    site: None,
                });
            }
        }
        Ok(None)
    }
}

/// One entry of the object table (the guest list `[0x0007DCB8]`, `next` at `+0xC`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ObjectEntry {
    /// An actor whose update is ported (index into [`World::actors`]).
    Ported(usize),
    /// A retained object block without a live actor update, including objects whose update
    /// is not ported and records of retired actors. Linked stores such as opcode `0x3A`
    /// still write these records after retirement.
    Static(Block),
    /// A ported actor unlinked from the list by `fn_0003A0C0` (kept so that indices stay stable).
    Removed,
}

/// A ported actor.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Actor {
    /// Index in the object table.
    pub object: usize,
    /// The object record (pointer words as handles).
    pub obj: Block,
    /// Heap byte offset of the locals base `[obj+8]`: local `i` is heap word `frame + 4*i`.
    pub frame: u32,
    /// Value stack pointer in words above the locals base: `([obj+4] - [obj+8]) / 4`.
    pub sp: u32,
}

impl Actor {
    /// Commits the original object `+4` stack-pointer store and its word-index view together.
    /// The typed pointer uses the same wrapping guest arithmetic as the source instruction.
    /// A subsequent failed operand read retains this completed pointer store.
    pub fn set_stack_pointer(&mut self, sp: u32) -> Result<(), ActorError> {
        let pointer = self.frame.wrapping_add(sp.wrapping_mul(4));
        self.obj.set_value(4, Value::Ptr(Ptr::Heap(pointer)))?;
        self.sp = sp;
        Ok(())
    }
}

/// Engine words outside the objects that the ported code reads or writes.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Engine {
    /// The mapper outputs of the current frame.
    pub mapper: input::MapperOutput,
    /// The action edges of the current tick.
    pub edges: input::Edges,
    /// `[0x0007DB0C]`/`[0x0007DB0E]`: camera pitch and yaw (12-bit).
    pub camera_angles: [u16; 2],
    /// `[0x0007DB14..0x0007DB1C]`: camera eye.
    pub camera_eye: [i32; 3],
    /// Last completed `13D40` view matrix; absent before its source producer executes.
    pub camera_view: Option<hp2_potter_static_world::draw::Matrix>,
    /// `[0x0007FBF8]`, tick counter read by property 120 (`-0x408`).
    pub tick_counter: u32,
    /// `[0x0007E45C]` (`-0x1BA4`): read by property 85 and written through its address.
    pub word_7e45c: Value,
    /// `[0x0007DC64]` (`-0x239C`): counter of ops `0x118`/`0x119`, read by property 174.
    pub word_7dc64: u32,
    /// Native records reset by fn59028; absent for the legacy continuation boundary.
    pub ui_contexts: Option<crate::ui_contexts::UiContexts>,
    /// Byte-valid text center/color/template globals used by the startup script draw wrappers.
    pub text_parameters: crate::startup_text::TextParameters,
    /// Byte-valid request storage at `0x7F7B8`, shared by native startup sound wrappers.
    pub sound_request: crate::startup_sound_request::Scratch,
    /// `[0x0007DCB0]` (`-0x2350`): object stored by op `0x109` (`fn_00041268`).
    pub object_7dcb0: Option<usize>,
    /// `[0x0007DCB4]` (`-0x234C`): the object op `0x20` reads properties of (object-table index).
    pub object_7dcb4: Option<usize>,
    /// The game progress flag bits at `0x00082F40 + 0x17D0` (`fn_00016DB8`/`fn_00016C94`), as
    /// bytes from `0x00084710`: indices `0xC8..0xFF` map to the level bits at `+0x1930`
    /// (`FLAGS_LEVEL`) plus `[gp+0x3A0] - 0xC8`.
    pub flags: Vec<u8>,
    /// `[gp+0x3A0]` (halfword, `0x0007CCB8`): base index of the level flags.
    pub flags_level_base: u16,
    /// `[gp+0x39E]` (halfword, `0x0007CCB6`): the next flag id `fn_00016C68` hands out.
    pub flags_next_id: u16,
    /// Engine words with explicit reaching values (guest address -> value). Continuation words are
    /// constant during the scenario; initial property 137 may update `[0x0007F274]` through its handle.
    pub words: crate::engine_globals::Globals,
    /// The thresholds of the input mapper (`fn_00012E24` over the calibration words of `US.GAM`).
    pub thresholds: input::Thresholds,
    /// `[0x0007F1C8]`: the tick accumulator (`0x100` per logic tick).
    pub accumulator: u32,
    /// Byte `[0x0007E554]`: the accumulator adds elapsed vsyncs (set by the frame end when the last
    /// frame took more than two vsyncs' worth).
    pub accumulate: bool,
    /// Byte `[gp+0x13BC]` (`0x0007DCD4`): the stamp of the portal traversal `fn_0005AD34` (the sectors
    /// it queues get it, it is incremented once per traversal); see [`crate::visibility`].
    pub traversal_stamp: u8,
    /// Native cell-mark epoch for `[0x0007DC54]`; its absolute guest value is not in the continuation.
    pub current_mark: u16,
    /// GTE projection inputs of the static-item builder.
    pub static_screen: hp2_potter_static_world::draw::Screen,
    /// Far depth `[0x0007F428]` of the static-item builder.
    pub static_far: i32,
    /// Optional portal TR limit selected by `[0x0007F3C4]`.
    pub static_portal_distance_limit: Option<i32>,
    /// `[0x0007E530]`: the request of the pair-list rebuild ([`crate::pairs`]); cleared at the start of
    /// every object phase (`0x0003ACA4`), set by the addresses of properties 26 and 133 and by the
    /// removal of a pair member, read by the physics phase (`0x0003AF40`). Its continuation value is
    /// the word of [`READ_ONLY_WORDS`] (zero at the continuation point).
    pub pair_request: u32,
}

/// The read-only engine words: `[0x0007F274]` (property 137, `0x00042A44`), `[0x00084A7C]`
/// (property 111, `0x000427C4`), the word holding byte `[0x0007EBCC]` (property 174,
/// `0x00042ED0`), `[0x0007DFDC]` (the light switch the post phase tests, `0x0003B62C`), and the two
/// words the physics phase tests first: `[0x0007E530]` (`0x0003AF40`, the request of the pair-list
/// rebuild `fn_00039E14`; since task 019 only the start value of [`Engine::pair_request`], which the
/// ported code writes) and `[0x000803E4]` (`0x0003AFB4`, a group filter), and the word holding the eye-offset byte
/// `[0x0007F1DC]` of `fn_00024C64` (`0x00024D58`); for the frame: the pause word `[0x0007DBD0]`
/// (`0x00028B84`, `0x0005A6AC`) and the update mode `[0x0007DBB8]` (`0x00028B98`).
pub const READ_ONLY_WORDS: [u32; 9] = [
    0x0007_F274,
    0x0008_4A7C,
    0x0007_EBCC,
    0x0007_DFDC,
    0x0007_E530,
    0x0008_03E4,
    0x0007_F1DC,
    0x0007_DBD0,
    0x0007_DBB8,
];

impl Engine {
    /// Reads the status byte from its native owner when present, otherwise from the explicit
    /// continuation word. A native partial word does not fall back to historical bytes.
    pub fn ui_status_byte(&self) -> Result<u8, ActorError> {
        match &self.ui_contexts {
            Some(contexts) => contexts.read_byte(crate::ui_contexts::SECOND_CONTEXT),
            None => self
                .word(crate::ui_contexts::SECOND_CONTEXT)
                .map(|word| word as u8),
        }
    }

    /// A read-only engine word.
    pub fn word(&self, address: u32) -> Result<u32, ActorError> {
        self.words
            .get(&address)
            .ok_or_else(|| ActorError::Unsupported {
                what: format!("engine word {address:#x} not in the continuation"),
                site: None,
            })
    }
}

/// Guest address of the first progress flag byte the engine keeps (`0x00082F40 + 0x17D0`).
pub const FLAGS_ADDRESS: u32 = 0x0008_4710;
/// Byte offset of the level flags (`+0x1930`) in [`Engine::flags`].
pub const FLAGS_LEVEL: usize = 0x1930 - 0x17D0;
/// Bytes of progress flags kept (both regions).
pub const FLAGS_BYTES: usize = 0x360;

/// Raw `7DB24` subject word retained across scene loading until the object-phase reset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum CachedSubject {
    /// The source reset word zero.
    #[default]
    Empty,
    /// Exact address of an object constructed in the current scene, represented by its index.
    Object(usize),
    /// Nonzero word that does not equal any currently constructed object's address.
    Foreign(u32),
}

/// Stateful cache shared by property getters 97–99 and their helper `fn_0004B6F8`.
///
/// The object-phase reset clears only the subject at `0x0007DB24`. Result words retain their
/// previous values until a reaching helper writes them. Optional result words use `None` for
/// unknown values; the subject separately preserves an actual zero, object address or foreign word.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Property98State {
    /// Last subject written by the helper at `0x0004B724`, or the object-phase reset value.
    pub cached_subject: CachedSubject,
    /// Word `0x0007F3C8`.
    pub word_7f3c8: Option<u32>,
    /// Word `0x0007E118`.
    pub word_7e118: Option<u32>,
    /// Word `0x0007E53C`.
    pub word_7e53c: Option<u32>,
    /// Word `0x0007F788`, read by property 98 at `0x00042620`.
    pub result_7f788: Option<u32>,
    /// Word `0x0007E514`.
    pub word_7e514: Option<u32>,
    /// Word `0x0007E518`.
    pub word_7e518: Option<u32>,
}

impl Property98State {
    /// `0x0003AC9C`: invalidate the cached subject without clearing any result word.
    pub fn reset_cached_subject(&mut self) {
        self.cached_subject = CachedSubject::Empty;
    }

    /// `0x0004B9B4..0x0004B9E0`: the six stores of the helper's early exit.
    pub fn write_early_exit(&mut self) {
        self.word_7f3c8 = Some(0);
        self.word_7e118 = Some(0);
        self.word_7e53c = Some(0);
        self.result_7f788 = Some(0);
        self.word_7e514 = Some(0);
        self.word_7e518 = Some(0);
    }
}

/// Everything the bounded runtime needs.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct World {
    /// Host lifecycle owner. Cloning a World creates a new identity for guarded startup execution.
    pub lifecycle: crate::startup_lifecycle::WorldOwner,
    /// The `DPSX` chunk bytes as read from the WAD (scripts, records, world data).
    pub dpsx: Vec<u8>,
    /// Words of the chunk the loader's relocation walk turns into pointers: chunk offset of the
    /// word -> chunk offset it points to (`None` for a word the walk sets to null), from
    /// `DpsxWorld::relocations`.
    pub relocations: std::collections::BTreeMap<u32, Option<u32>>,
    /// Words of the loaded chunk that hold a value other than the file's at the continuation and are
    /// not relocations (chunk offset -> word), e.g. `+0x1C/+0x20` of path records 1 and 2 (zero in
    /// memory, writer not established).
    pub dpsx_state: std::collections::BTreeMap<u32, u32>,
    /// Actual GPU packet allocation spans retained from `13BF4` (base, aligned byte count).
    pub packet_spans: Vec<(u32, u32)>,
    /// Library tables from `US.GAM`.
    pub tables: Tables,
    /// The executable (tables the accepted ports read, e.g. `fn_00013ED4`).
    pub exe: hp2_potter_static_world::Executable,
    /// Stable object-table entries; their indices are native object identities, not list positions.
    pub objects: Vec<ObjectEntry>,
    /// Object identities in the current linked-list order. Entries are never shifted by a relink.
    pub object_order: Vec<usize>,
    /// The ported actors.
    pub actors: Vec<Actor>,
    /// The script heap: the region the game's script runtime allocates frames, animation blocks
    /// and arrays from, as words (pointer words as handles or continuation integers).
    pub heap: Block,
    /// The VM globals (256 words at `0x0007F7EC`).
    pub vmg: Block,
    /// The library LCG state `[0x0008B904]`.
    pub rand: Rand,
    /// Engine words.
    pub engine: Engine,
    /// Byte-valued interaction state. Bytes without a reaching writer stay explicitly missing.
    pub interaction: crate::interaction_state::InteractionState,
    /// Optional causal reset/allocation/writer/read ledger for the initial native history. The
    /// continuation-based preview leaves this absent; it is never a checkpoint-state override.
    pub progress_history: Option<crate::progress_history::ProgressHistory>,
    /// Subject cache and result words shared by properties 97–99.
    pub property_98: Property98State,
    /// Guest addresses at the continuation boundary.
    pub guest: GuestMap,
    /// Object-table index of the player (`[0x0007DCA0]`).
    pub player: usize,
    /// Object-table index of the camera actor (`[0x0007DCAC]`).
    pub camera: usize,
    /// Sound requests of the current step (see [`crate::natives::SoundRequest`]).
    pub sound: Vec<crate::natives::SoundRequest>,
    /// Dynamic light requests of op `0x152` of the current step (see [`crate::natives::LightRequest`]).
    pub light_requests: Vec<crate::natives::LightRequest>,
    /// Whether op0x152 has occurred in this World. Historical immutable undo fallbacks
    /// retire at this point; native frames retain the actual 1EF2C stores in their physical owner.
    pub world_light_requested: bool,
    /// Requests to the record lists of op `0x1A4` that the current step recorded because the world
    /// has no record pool (see [`crate::effects::RecordRequest`]).
    pub record_requests: Vec<crate::effects::RecordRequest>,
    /// The record lists of op `0x1A4` (task 017, [`crate::effects`]) when the world holds their
    /// state; `None` (the continuation does not carry the pool) records the requests instead.
    pub effects: Option<crate::effects::Effects>,
    /// `DPSX` offset of the world header (`[0x0007E51C]`, `DpsxWorld::world_header`).
    pub world_header: Option<u32>,
    /// Verification input: the library LCG state at the entry of each random op (`0xBD`, `0x16C`) of a
    /// ported actor, and before the `rand()` of each reload of an event slot of kind `0x10`
    /// (`0x0003AA3C`), as the reference recorded it, and at the entry of op `0x1A4` when the world has a
    /// record pool. The generator is shared with unported code (the record path of op `0x1A4` without a
    /// pool, other objects, the draw pass), so the reference's sequence
    /// cannot be reproduced by the ported consumers alone; without this input the LCG continues from
    /// its own state.
    pub rng_input: Option<std::collections::VecDeque<u32>>,
    /// Verification record of every call of the shared LCG with its original call site and the actor
    /// in progress (`None`: not recorded; production leaves it off). See [`World::rand_at`].
    pub rng_log: Option<Vec<RngCall>>,
    /// The ported actor whose object-phase call (`fn_0003A2B0`, `fn_0003A820`, `fn_0003C1BC`) is in
    /// progress (set by [`crate::scene::objects_phase`]); only for [`World::rng_log`].
    pub rng_actor: Option<usize>,
    /// The collision data of the chunk, built once by the first physics phase.
    pub geometry: Option<std::rc::Rc<crate::physics::Geometry>>,
    /// The data of the draw pass's actor visibility (the `PORT` chunk, the cell, element and mesh
    /// data of `DPSX`, the range), built when the world is made.
    pub visibility: std::rc::Rc<crate::visibility::Visibility>,
    /// Decoded static world shared with the original ordered item builder.
    pub static_world: std::rc::Rc<hp2_potter_static_world::dpsx::DpsxWorld>,
    /// Persistent halfword cell-mark grid `[0x00080354]`, updated only by the frame builder.
    pub static_cell_marks: Vec<u16>,
    /// The map's lights and light grid (the post phase's light choice reads them), built when the
    /// world is made.
    pub lights: std::rc::Rc<crate::lights::Lights>,
    /// The texture table `[0x00080358]` with its swap pool, and the face texture swaps in effect
    /// (op `0x1FC`, undone at the start of the object phase; the actor draw reads them).
    pub materials: crate::material::Materials,
    /// The object-pair list of the physics phase and its rebuild inputs (task 019, [`crate::pairs`]).
    pub pairs: crate::pairs::Pairs,
    /// The color-set word `[0x0007DC0C]` the frame draw's tail advances (task 020,
    /// [`crate::frame_tail`]); its continuation value is the render word of the continuation.
    pub frame_tail: crate::frame_tail::TailState,
}

// A scene copy is a new lifecycle. PORT traversal stamps are mutable even though the
// large decoded visibility geometry is accessed through Rc during a single pass.
impl Clone for World {
    fn clone(&self) -> Self {
        Self {
            lifecycle: self.lifecycle.clone(),
            dpsx: self.dpsx.clone(),
            relocations: self.relocations.clone(),
            dpsx_state: self.dpsx_state.clone(),
            packet_spans: self.packet_spans.clone(),
            tables: self.tables.clone(),
            exe: self.exe.clone(),
            objects: self.objects.clone(),
            object_order: self.object_order.clone(),
            actors: self.actors.clone(),
            heap: self.heap.clone(),
            vmg: self.vmg.clone(),
            rand: self.rand,
            engine: self.engine.clone(),
            interaction: self.interaction.clone(),
            progress_history: self.progress_history.clone(),
            property_98: self.property_98.clone(),
            guest: self.guest.clone(),
            player: self.player,
            camera: self.camera,
            sound: self.sound.clone(),
            light_requests: self.light_requests.clone(),
            world_light_requested: self.world_light_requested,
            record_requests: self.record_requests.clone(),
            effects: self.effects.clone(),
            world_header: self.world_header,
            rng_input: self.rng_input.clone(),
            rng_log: self.rng_log.clone(),
            rng_actor: self.rng_actor,
            geometry: self.geometry.clone(),
            visibility: std::rc::Rc::new((*self.visibility).clone()),
            static_world: self.static_world.clone(),
            static_cell_marks: self.static_cell_marks.clone(),
            lights: self.lights.clone(),
            materials: self.materials.clone(),
            pairs: self.pairs.clone(),
            frame_tail: self.frame_tail,
        }
    }
}

impl World {
    pub(crate) fn check_history_owner(&self, level: Option<&LevelState>) -> Result<(), ActorError> {
        if let Some(history) = &self.progress_history {
            history.check_runtime_world(self, level)?;
        }
        Ok(())
    }

    pub(crate) fn actual_history_binding(
        &self,
        actor: usize,
    ) -> Result<Option<crate::progress_history::HistoryBinding>, ActorError> {
        self.check_history_owner(None)?;
        let Some(history) = &self.progress_history else {
            return Ok(None);
        };
        if !history.actual_reset_complete() {
            return Ok(None);
        }
        let object = self.actor(actor)?.object;
        let binding = history
            .actual_binding(crate::actor_bootstrap::ObjectId(object))
            .ok_or_else(|| {
                ActorError::Range(format!(
                    "actual actor {object} is absent from constructor bindings"
                ))
            })?;
        if binding.generation != 0 && binding.generation != (actor as u64).wrapping_add(1) {
            return Err(ActorError::Range(
                "actual history actor generation mismatch".into(),
            ));
        }
        Ok(Some(binding))
    }

    /// One `rand()` of the shared LCG `[0x0008B904]` from the original call site `ra` (the return
    /// address of its `jal 0x00062B7C`), recorded in [`World::rng_log`] when a verification run
    /// keeps one.
    pub fn rand_at(&mut self, ra: u32) -> u32 {
        use crate::math::Lcg;
        self.lcg().rand_at(ra)
    }

    /// The shared LCG as a consumer outside the world's own methods sees it (the record pool's
    /// constructor and requests): calls through it go to [`World::rng_log`] like [`World::rand_at`].
    pub fn lcg(&mut self) -> Logged<'_> {
        Logged {
            rand: &mut self.rand,
            log: self.rng_log.as_mut(),
            actor: self.rng_actor,
        }
    }

    /// The next linked entry after `object` in list order (`[obj+0xC]`), skipping removed ones.
    pub fn next_object(&self, object: usize) -> Option<usize> {
        let position = self
            .object_order
            .iter()
            .position(|&candidate| candidate == object)?;
        self.object_order
            .iter()
            .skip(position + 1)
            .copied()
            .find(|&candidate| !matches!(self.objects.get(candidate), Some(ObjectEntry::Removed)))
    }

    /// The first linked entry (`[0x0007DCB8]`).
    pub fn first_object(&self) -> Option<usize> {
        self.object_order
            .iter()
            .copied()
            .find(|&object| !matches!(self.objects.get(object), Some(ObjectEntry::Removed)))
    }

    fn set_object_link(
        &mut self,
        object: usize,
        offset: u32,
        target: Option<usize>,
    ) -> Result<(), ActorError> {
        let value = target.map_or(Value::ZERO, |object| Value::Ptr(Ptr::Object(object)));
        match self.objects.get_mut(object) {
            Some(ObjectEntry::Ported(a)) => {
                let a = *a;
                self.actor_mut(a)?.obj.set_value(offset, value)
            }
            Some(ObjectEntry::Static(block)) => block.set_value(offset, value),
            _ => Err(ActorError::Range(format!("object-list link of {object}"))),
        }
    }

    /// Moves `object` immediately after `target`, preserving stable object identities (`fn_000437D0`).
    pub fn move_object_after(&mut self, object: usize, target: usize) -> Result<(), ActorError> {
        if object == target {
            return Err(ActorError::Unsupported {
                what: "object-list relink after self".into(),
                site: None,
            });
        }
        let old_position = self
            .object_order
            .iter()
            .position(|&candidate| candidate == object)
            .ok_or_else(|| ActorError::Range(format!("object-list object {object}")))?;
        if !self.object_order.contains(&target)
            || matches!(self.objects.get(target), Some(ObjectEntry::Removed) | None)
        {
            return Err(ActorError::Range(format!("object-list target {target}")));
        }
        let previous = old_position
            .checked_sub(1)
            .and_then(|index| self.object_order.get(index).copied());
        let next = self.object_order.get(old_position + 1).copied();
        let old_target_position = self
            .object_order
            .iter()
            .position(|&candidate| candidate == target)
            .ok_or_else(|| ActorError::Range(format!("object-list target {target}")))?;
        let target_next = match self.object_order.get(old_target_position + 1).copied() {
            Some(candidate) if candidate == object => next,
            candidate => candidate,
        };
        let Some(target_next) = target_next else {
            return Err(ActorError::Unsupported {
                what: "object-list relink after the last object (0x00043818)".into(),
                site: None,
            });
        };
        self.object_order.remove(old_position);
        let target_position = self
            .object_order
            .iter()
            .position(|&candidate| candidate == target)
            .ok_or_else(|| ActorError::Range(format!("object-list target {target}")))?;
        if let Some(previous) = previous {
            self.set_object_link(previous, 0x0C, next)?;
        }
        if let Some(next) = next {
            self.set_object_link(next, 0x10, previous)?;
        }
        self.set_object_link(object, 0x0C, Some(target_next))?;
        self.set_object_link(target_next, 0x10, Some(object))?;
        self.set_object_link(object, 0x10, Some(target))?;
        self.set_object_link(target, 0x0C, Some(object))?;
        self.object_order.insert(target_position + 1, object);
        Ok(())
    }

    /// The actor index of an object-table entry, if ported.
    pub fn actor_of(&self, object: usize) -> Option<usize> {
        match self.objects.get(object) {
            Some(ObjectEntry::Ported(a)) => Some(*a),
            _ => None,
        }
    }

    /// Latest actor identity of a retained record, including an unlinked source pool slot.
    /// This grants field access only; it never makes a retired actor eligible for callbacks.
    pub fn retained_actor_of(&self, object: usize) -> Option<usize> {
        self.actor_of(object).or_else(|| {
            if matches!(self.objects.get(object), Some(ObjectEntry::Static(_))) {
                self.actors.iter().rposition(|actor| actor.object == object)
            } else {
                None
            }
        })
    }

    pub(crate) fn field_block(&self, actor: usize) -> Result<&Block, ActorError> {
        let object = self.actor(actor)?.object;
        match self.objects.get(object) {
            Some(ObjectEntry::Static(block)) if self.retained_actor_of(object) == Some(actor) => {
                Ok(block)
            }
            Some(ObjectEntry::Static(_)) => {
                Err(ActorError::Range("stale retained field generation".into()))
            }
            Some(ObjectEntry::Ported(current)) if *current != actor => {
                Err(ActorError::Range("stale actor field generation".into()))
            }
            _ => Ok(&self.actor(actor)?.obj),
        }
    }

    /// A `u32` of the `DPSX` chunk as the loaded buffer holds it (continuation state first).
    pub fn dpsx_u32(&self, offset: u32) -> Result<u32, ActorError> {
        let o = offset as usize;
        let end = o
            .checked_add(4)
            .ok_or_else(|| ActorError::Range("dpsx offset".into()))?;
        let b = self.dpsx.get(o..end).ok_or_else(|| {
            ActorError::Range(format!("DPSX word at {offset:#x} beyond the chunk"))
        })?;
        if let Some(v) = self.dpsx_state.get(&offset) {
            return Ok(*v);
        }
        let mut w = [0u8; 4];
        w.copy_from_slice(b);
        Ok(u32::from_le_bytes(w))
    }

    /// An `i16` of the `DPSX` chunk.
    pub fn dpsx_i16(&self, offset: u32) -> Result<i16, ActorError> {
        let next = offset
            .checked_add(1)
            .ok_or_else(|| ActorError::Range("DPSX halfword overflow".into()))?;
        Ok(i16::from_le_bytes([
            self.dpsx_u8(offset)?,
            self.dpsx_u8(next)?,
        ]))
    }

    /// A byte of the `DPSX` chunk.
    pub fn dpsx_u8(&self, offset: u32) -> Result<u8, ActorError> {
        let original = self.dpsx.get(offset as usize).copied().ok_or_else(|| {
            ActorError::Range(format!("DPSX byte at {offset:#x} beyond the chunk"))
        })?;
        Ok(self
            .dpsx_state
            .get(&(offset & !3))
            .map_or(original, |word| (word >> ((offset & 3) * 8)) as u8))
    }

    fn check_dpsx_word(&self, offset: u32) -> Result<(), ActorError> {
        let start = offset as usize;
        let end = start
            .checked_add(4)
            .ok_or_else(|| ActorError::Range("DPSX word range".into()))?;
        if offset & 3 != 0 || self.dpsx.get(start..end).is_none() {
            return Err(ActorError::Range(format!(
                "DPSX access outside aligned word at {offset:#x}"
            )));
        }
        Ok(())
    }

    /// A pointer word of the chunk as the loaded buffer holds it: relocated words become handles
    /// (`None` for null); a word the walk does not relocate must be zero in the file.
    pub fn dpsx_ptr(&self, offset: u32) -> Result<Option<Ptr>, ActorError> {
        self.check_dpsx_word(offset)?;
        if let Some(word) = self.dpsx_state.get(&offset) {
            return if *word == 0 {
                Ok(None)
            } else {
                self.resolve(*word).map(Some)
            };
        }
        if let Some(t) = self.relocations.get(&offset) {
            return Ok(t.map(Ptr::Dpsx));
        }
        match self.dpsx_u32(offset)? {
            0 => Ok(None),
            v => Err(ActorError::Unsupported {
                what: format!(
                    "DPSX word {offset:#x} = {v:#x} read as a pointer but not relocated by the ported walk"
                ),
                site: None,
            }),
        }
    }

    /// Resolves a continuation integer that is used as an address.
    pub fn resolve(&self, address: u32) -> Result<Ptr, ActorError> {
        self.guest.resolve(address, self.heap.len_bytes() as u32)
    }

    /// Classifies a raw comparison word; an unmapped integer has no pointer handle.
    pub fn classify(&self, address: u32) -> Result<Option<Ptr>, ActorError> {
        self.guest.classify(address, self.heap.len_bytes() as u32)
    }

    /// Turns a value into a handle: handles pass, continuation integers are resolved once.
    pub fn as_ptr(&self, v: Value, what: &str) -> Result<Ptr, ActorError> {
        match v {
            Value::Ptr(p) => Ok(p),
            Value::Int(0) => Err(ActorError::Kind(format!("{what}: null pointer"))),
            Value::Int(a) => self.resolve(a as u32),
        }
    }

    /// The guest address of a handle (for comparisons with the reference only).
    pub fn guest_address(&self, p: Ptr) -> Result<u32, ActorError> {
        match p {
            Ptr::Dpsx(o) | Ptr::Light(o) => Ok(self.guest.dpsx_base.wrapping_add(o)),
            Ptr::Heap(o) => Ok(self.guest.heap_base.wrapping_add(o)),
            Ptr::Global(i) => Ok(VM_GLOBALS_ADDRESS + 4 * i),
            Ptr::Initial(address) => Ok(address),
            Ptr::Object(i) => self
                .guest
                .objects
                .get(i)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("object {i}"))),
            Ptr::Field { actor, offset } => {
                let obj = self.actor(actor)?.object;
                let base = self
                    .guest
                    .objects
                    .get(obj)
                    .copied()
                    .ok_or_else(|| ActorError::Range(format!("object {obj}")))?;
                Ok(base + u32::from(offset))
            }
            Ptr::Engine(e) => Ok(e.address()),
        }
    }

    /// Halfword store to the shared frame heap, preserving untouched bits of prior pointers.
    /// Missing guest ownership fails before either byte is written.
    pub fn store_heap_half(&mut self, offset: u32, value: u16) -> Result<(), ActorError> {
        let guest = &self.guest;
        let actors = &self.actors;
        self.heap
            .set_u16_resolved(offset, value, |pointer| match pointer {
                Ptr::Dpsx(offset) if guest.dpsx_base != 0 => {
                    Some(guest.dpsx_base.wrapping_add(offset))
                }
                Ptr::Heap(offset) if guest.heap_base != 0 => {
                    Some(guest.heap_base.wrapping_add(offset))
                }
                Ptr::Object(object) => guest.objects.get(object).copied().filter(|a| *a != 0),
                Ptr::Field { actor, offset } => actors
                    .get(actor)
                    .and_then(|a| guest.objects.get(a.object))
                    .copied()
                    .filter(|a| *a != 0)
                    .map(|a| a.wrapping_add(u32::from(offset))),
                Ptr::Global(index) => Some(VM_GLOBALS_ADDRESS.wrapping_add(index.wrapping_mul(4))),
                Ptr::Initial(address) => Some(address),
                Ptr::Engine(word) => Some(word.address()),
                _ => None,
            })
    }

    /// The guest word a value stands for (for comparisons with the reference only).
    pub fn guest_word(&self, v: Value) -> Result<u32, ActorError> {
        match v {
            Value::Int(i) => Ok(i as u32),
            Value::Ptr(p) => self.guest_address(p),
        }
    }

    /// Mutable actor.
    pub fn actor_mut(&mut self, a: usize) -> Result<&mut Actor, ActorError> {
        self.actors
            .get_mut(a)
            .ok_or_else(|| ActorError::Range(format!("actor {a}")))
    }

    /// Actor.
    pub fn actor(&self, a: usize) -> Result<&Actor, ActorError> {
        self.actors
            .get(a)
            .ok_or_else(|| ActorError::Range(format!("actor {a}")))
    }

    /// Heap offset of local `i` of actor `a`.
    pub fn local_ptr(&self, a: usize, i: i32) -> Result<Ptr, ActorError> {
        let f = self.actor(a)?.frame;
        let off = i64::from(f) + 4 * i64::from(i);
        let off = u32::try_from(off).map_err(|_| ActorError::Range(format!("local {i}")))?;
        Ok(Ptr::Heap(off))
    }

    /// Local `i` of actor `a`.
    pub fn local(&self, a: usize, i: i32) -> Result<Value, ActorError> {
        let p = self.local_ptr(a, i)?;
        self.load(p)
    }

    /// Store local `i` of actor `a`.
    pub fn set_local(&mut self, a: usize, i: i32, v: Value) -> Result<(), ActorError> {
        let p = self.local_ptr(a, i)?;
        self.store(p, v)
    }

    /// Push on actor `a`'s value stack.
    pub fn push(&mut self, a: usize, v: Value) -> Result<(), ActorError> {
        let sp = self.actor(a)?.sp;
        self.set_local(a, sp as i32, v)?;
        self.actor_mut(a)?.set_stack_pointer(sp + 1)?;
        Ok(())
    }

    /// Pop from actor `a`'s value stack.
    pub fn pop(&mut self, a: usize) -> Result<Value, ActorError> {
        let sp = self.actor(a)?.sp;
        let sp = sp
            .checked_sub(1)
            .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
        self.actor_mut(a)?.set_stack_pointer(sp)?;
        self.local(a, sp as i32)
    }

    /// The value `depth` words below the top (0 = top) of actor `a`'s stack.
    pub fn peek(&self, a: usize, depth: u32) -> Result<Value, ActorError> {
        let sp = self.actor(a)?.sp;
        let i = sp
            .checked_sub(depth + 1)
            .ok_or_else(|| ActorError::Range("value stack peek".into()))?;
        self.local(a, i as i32)
    }

    /// VM global `i`.
    pub fn global(&self, i: u32) -> Result<Value, ActorError> {
        self.vmg.value(
            i.checked_mul(4)
                .ok_or_else(|| ActorError::Range(format!("VM global {i}")))?,
        )
    }

    /// Store VM global `i`.
    pub fn set_global(&mut self, i: u32, v: Value) -> Result<(), ActorError> {
        let o = i
            .checked_mul(4)
            .ok_or_else(|| ActorError::Range(format!("VM global {i}")))?;
        self.vmg.set_value(o, v)
    }

    /// Reads the word a handle points to.
    pub fn load(&self, p: Ptr) -> Result<Value, ActorError> {
        match p {
            Ptr::Heap(o) => self.heap.value(o),
            Ptr::Global(i) => self.global(i),
            Ptr::Initial(address) => Err(ActorError::Unsupported {
                what: format!("initial-global load at {address:#010x} requires the level owner"),
                site: None,
            }),
            Ptr::Field { actor, offset } => self.field_block(actor)?.value(u32::from(offset)),
            // A word the loader's walk relocated reads as the pointer the loaded buffer holds.
            Ptr::Dpsx(o) => {
                self.check_dpsx_word(o)?;
                if self.dpsx_state.contains_key(&o) {
                    return Ok(Value::Int(self.dpsx_u32(o)? as i32));
                }
                match self.relocations.get(&o) {
                    Some(Some(t)) => Ok(Value::Ptr(Ptr::Dpsx(*t))),
                    Some(None) => Ok(Value::ZERO),
                    None => Ok(Value::Int(self.dpsx_u32(o)? as i32)),
                }
            }
            Ptr::Light(_) => Err(ActorError::Kind(
                "light handles require the native light operation".into(),
            )),
            Ptr::Object(_) => Err(ActorError::Unsupported {
                what: "load through an object pointer".into(),
                site: None,
            }),
            Ptr::Engine(EngineWord::W7E45C) => Ok(self.engine.word_7e45c),
            Ptr::Engine(EngineWord::Object7DCB0) => Ok(self
                .engine
                .object_7dcb0
                .map_or(Value::ZERO, |object| Value::Ptr(Ptr::Object(object)))),
            Ptr::Engine(EngineWord::W7F274) => {
                Ok(Value::Int(self.engine.word(0x0007_F274)? as i32))
            }
            Ptr::Engine(EngineWord::W7E548) => Ok(Value::Int(self.engine.word(0x7E548)? as i32)),
            Ptr::Engine(EngineWord::W803F8) => Ok(Value::Int(self.engine.word(0x803F8)? as i32)),
            Ptr::Engine(EngineWord::W7F710) => Ok(Value::Int(self.engine.word(0x7F710)? as i32)),
            Ptr::Engine(word @ (EngineWord::W7E100 | EngineWord::W7E104 | EngineWord::W7E108)) => {
                Ok(Value::Int(self.engine.word(word.address())? as i32))
            }
            Ptr::Engine(EngineWord::W7E378) => {
                Ok(Value::Int(self.engine.word(0x0007_E378)? as i32))
            }
            Ptr::Engine(EngineWord::W7E460) => {
                Ok(Value::Int(self.engine.word(0x0007_E460)? as i32))
            }
            Ptr::Engine(EngineWord::DialogueControl) => self
                .engine
                .ui_contexts
                .as_ref()
                .ok_or_else(|| ActorError::Range("dialogue context owner missing".into()))?
                .read_word(0x7F190)
                .map(|v| Value::Int(v as i32)),
            Ptr::Engine(EngineWord::ConstructorSentinel) => Err(ActorError::Unsupported {
                what: "load through the pre-CF constructor sentinel".into(),
                site: None,
            }),
        }
    }

    /// Reads through an ordinary handle or the integrated initial-global owner.
    pub fn load_with_level(
        &self,
        p: Ptr,
        level: Option<&crate::level_state::LevelState>,
    ) -> Result<Value, ActorError> {
        let Ptr::Initial(address) = p else {
            return self.load(p);
        };
        let memory = level
            .and_then(crate::level_state::LevelState::initial_memory)
            .ok_or_else(|| ActorError::Unsupported {
                what: format!("initial-global load at {address:#010x} has no shared owner"),
                site: None,
            })?;
        let value = memory
            .read_current_u32(address)
            .map_err(|error| ActorError::Unsupported {
                what: error.to_string(),
                site: None,
            })?;
        Ok(Value::Int(value as i32))
    }

    /// Writes the word a handle points to.
    pub fn store(&mut self, p: Ptr, v: Value) -> Result<(), ActorError> {
        match p {
            Ptr::Heap(o) => self.heap.set_value(o, v),
            Ptr::Global(i) => self.set_global(i, v),
            Ptr::Initial(address) => Err(ActorError::Unsupported {
                what: format!("initial-global store at {address:#010x} requires the level owner"),
                site: None,
            }),
            Ptr::Field { actor, offset } => {
                // Validate generation before borrowing the sole active or retained record.
                self.field_block(actor)?;
                let object = self.actor(actor)?.object;
                if let Some(ObjectEntry::Static(block)) = self.objects.get_mut(object) {
                    block.set_value(u32::from(offset), v)
                } else {
                    self.actor_mut(actor)?.obj.set_value(u32::from(offset), v)
                }
            }
            Ptr::Dpsx(o) => {
                self.check_dpsx_word(o)?;
                let word = self.guest_word(v)?;
                self.dpsx_state.insert(o, word);
                Ok(())
            }
            Ptr::Light(_) => Err(ActorError::Kind(
                "light handles require the native light operation".into(),
            )),
            Ptr::Object(_) => Err(ActorError::Unsupported {
                what: "store through an object pointer".into(),
                site: None,
            }),
            Ptr::Engine(EngineWord::W7E45C) => {
                self.engine.word_7e45c = v;
                Ok(())
            }
            Ptr::Engine(EngineWord::W7F274) => {
                let value = v.int("property-137 store")? as u32;
                self.engine.words.insert(0x0007_F274, value);
                Ok(())
            }
            Ptr::Engine(EngineWord::W7E548) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(0x7E548, value);
                Ok(())
            }
            Ptr::Engine(EngineWord::W7F710) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(0x7F710, value);
                Ok(())
            }
            Ptr::Engine(word @ (EngineWord::W7E100 | EngineWord::W7E104 | EngineWord::W7E108)) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(word.address(), value);
                Ok(())
            }
            Ptr::Engine(EngineWord::W803F8) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(0x803F8, value);
                Ok(())
            }
            Ptr::Engine(EngineWord::W7E378) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(0x0007_E378, value);
                Ok(())
            }
            Ptr::Engine(EngineWord::W7E460) => {
                let value = self.guest_word(v)?;
                self.engine.words.insert(0x0007_E460, value);
                Ok(())
            }
            Ptr::Engine(EngineWord::DialogueControl) => {
                let bits = self.guest_word(v)?;
                self.engine
                    .ui_contexts
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("dialogue context owner missing".into()))?
                    .write_observed(0, 0x7F190, 4, bits, |_| {})
            }
            Ptr::Engine(EngineWord::Object7DCB0) => {
                let value = if v.is_zero() {
                    None
                } else {
                    match self.as_ptr(v, "property-131 object")? {
                        Ptr::Object(object) if self.objects.get(object).is_some() => Some(object),
                        other => {
                            return Err(ActorError::Kind(format!("property-131 object {other:?}")));
                        }
                    }
                };
                self.engine.object_7dcb0 = value;
                Ok(())
            }
            Ptr::Engine(EngineWord::ConstructorSentinel) => Err(ActorError::Unsupported {
                what: "store through the pre-CF constructor sentinel".into(),
                site: None,
            }),
        }
    }

    /// Writes one aligned DPSX halfword, preserving the other loaded bytes of its word.
    /// The immutable resource is unchanged; all consumers share the mutable loaded-word owner.
    pub fn store_dpsx_half(&mut self, offset: u32, value: u16) -> Result<(), ActorError> {
        let end = offset
            .checked_add(2)
            .ok_or_else(|| ActorError::Range("DPSX halfword store overflow".into()))?;
        if offset & 1 != 0 || self.dpsx.get(offset as usize..end as usize).is_none() {
            return Err(ActorError::Range(format!(
                "DPSX halfword store at {offset:#x}"
            )));
        }
        let base = offset & !3;
        let old = if self.dpsx.get(base as usize..base as usize + 4).is_some() {
            self.guest_word(self.load(Ptr::Dpsx(base))?)?
        } else {
            // A valid final halfword does not require two additional resource bytes.
            let mut bytes = [0u8; 4];
            for (index, byte) in bytes.iter_mut().enumerate() {
                if let Some(original) = self.dpsx.get(base as usize + index) {
                    *byte = self
                        .dpsx_state
                        .get(&base)
                        .map_or(*original, |word| (word >> (index * 8)) as u8);
                }
            }
            u32::from_le_bytes(bytes)
        };
        let shift = (offset & 2) * 8;
        let word = (old & !(0xFFFFu32 << shift)) | (u32::from(value) << shift);
        self.dpsx_state.insert(base, word);
        Ok(())
    }

    /// Writes through an ordinary handle or the integrated initial-global owner.
    pub fn store_with_level(
        &mut self,
        p: Ptr,
        v: Value,
        level: Option<&mut crate::level_state::LevelState>,
    ) -> Result<(), ActorError> {
        let Ptr::Initial(address) = p else {
            return self.store(p, v);
        };
        let value = v.int("initial-global store")? as u32;
        let memory = level
            .and_then(crate::level_state::LevelState::initial_memory_mut)
            .ok_or_else(|| ActorError::Unsupported {
                what: format!("initial-global store at {address:#010x} has no shared owner"),
                site: None,
            })?;
        memory
            .write_current_u32(address, value)
            .map_err(|error| ActorError::Unsupported {
                what: error.to_string(),
                site: None,
            })
    }

    /// The heap offset of actor `a`'s secondary animation block `[obj+0x144]`, if any.
    pub fn secondary(&self, a: usize) -> Result<Option<u32>, ActorError> {
        match self.actor(a)?.obj.value(0x144)? {
            Value::Int(0) => Ok(None),
            v => match self.as_ptr(v, "secondary block")? {
                Ptr::Heap(o) => Ok(Some(o)),
                p => Err(ActorError::Kind(format!("secondary block {p:?}"))),
            },
        }
    }
}
