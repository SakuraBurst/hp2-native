//! Native actor, VM, lifecycle and device services for Harry Potter and the Chamber of Secrets.
//!
//! In `US.GAM` the player does not move by native code alone: every logic tick the object loop
//! (`fn_0003AC34`) runs each actor's bytecode script in the game's script VM (`fn_0003C1BC`), and the
//! script reads the input mapper's outputs, chooses animations and adds the step to the position.
//! Floor/contact queries (`fn_00048804` and its callees) run afterwards in the physics loop
//! (`fn_0003AF0C`), and the camera eye (`fn_00024C64`) is taken once per frame from a camera actor that
//! is itself scripted. The ported services below share the native World and source-owned devices:
//!
//! | Part | `US.GAM` | Module |
//! |---|---|---|
//! | input mapper (digital pad path) and action edges | `fn_00013208`, `fn_00013B20` | [`input`] |
//! | VM loop, opcodes, value stack, locals, VM globals | `fn_0003C1BC`, tables `0x000707B4`/`0x0007007C` | [`vm`] |
//! | object properties (push, address, store) | `fn_00041C34`, `fn_00041898` | [`props`] |
//! | conditional native actor-init prefix with explicit or resource-owned progress/ID inputs | `DPSX+0x6964C..0x69A60`, `fn_00016C50`, `fn_00016C68` | [`actor_init`] |
//! | resource-derived level table, shared current-global aliases, progress bits and owned-ID state (tasks 026a/029) | `fn_00016B9C`, `fn_00016C50`, `fn_00016C68`, `fn_00016DB8` | [`level_state`] |
//! | resource-derived initial object/frame construction and native script header | `fn_0003BE18`, `fn_00039618`, `fn_0004447C` | [`actor_bootstrap`] |
//! | resource-ordered primary/secondary objects and source frame blocks (tasks 028a/029a) | `fn_0003BE18`, `fn_00039618`, `fn_000483DC`, `fn_000482E0` | [`initial_objects`] |
//! | linked constructor/level execution and continuation in the shared VM (tasks 026–029) | `fn_00039618`, `fn_0004447C`, `fn_0003C1BC` | [`bootstrap_execution`] |
//! | first post-loader object callback through the ordinary VM and bounded missing handlers (tasks 028b/029b) | `fn_0003AD88`, `fn_00047ADC`, `fn_0003C1BC` | [`initial_execution`] |
//! | actual constructor/fetch/native/write/failure chronology in one producer-order journal (task 031) | original constructor and VM hook sites | [`startup_events`] |
//! | bounded first-script allocation/payload-store components (task 031d) | `fn_00045610`, `fn_000456C4`, `fn_00048584` | [`initial_script_calls`] |
//! | bounded first-script inline resource lookup and tag-0x23 parser (task 032d) | `fn_0003E464`, `fn_00058478` | [`initial_resource_call`] |
//! | bounded first-script global stores and callback-exit wrapper (task 033d) | `fn_000304B0`, `fn_00040B44` | [`initial_callback_exit`] |
//! | shared World/global adapter for reached callback-exit stores | ordinary VM owner, `0x0007E000`, `0x0007D2A4..0x0007D2B0` | [`initial_callback_bridge`] |
//! | native floor/property/progress context for linked actor init (task 027b) | `fn_0003ECE0`, `fn_00048804`, getters `0x00042058`/`0x00042528` | [`init_context`] |
//! | byte-valued interaction reads/writes with explicit missing-state inputs | `fn_00016DA0`, `fn_00016C80`, `fn_00016C50` | [`interaction_state`] |
//! | causal reset/allocation/writer/read history for the initial interaction bytes and progress flags (tasks 028d/029d) | `fn_00038900`, `fn_00016C50`, `fn_00016C68`, `fn_00016DB8` | [`progress_history`] |
//! | reached op `0xD9` request, native construction and post-construction suffix (tasks 024–025) | `fn_0004368C`, `fn_000435A8`, `fn_00039618` | [`interaction_flow`], [`object_factory`] |
//! | native services behind opcodes (search, headings, distances, bones, flags, random, sound requests of ops `0xA7`/`0x121`) | `fn_000453F8`, `fn_0004AFAC`, `fn_0004ADFC`, `fn_00059CE4`, `fn_00016DB8`, `fn_00040674`, … | [`natives`] |
//! | animation advance and event slots | `fn_0003A2B0`, `fn_0003A820` | [`anim`] |
//! | object phase and the frame (tick loop, accumulator) | `fn_0003AC34`, `fn_00028B80`, `fn_0005A66C` | [`scene`] |
//! | object removal with explicit voice input and guest allocator/free-list boundaries | `fn_0003A0C0`, `fn_00039D44`, `fn_000482E0` | [`lifecycle`] |
//! | reached sound owner/status/command-4 transitions with explicit driver state | `fn_0003B7B0`, `fn_000513D8`, `fn_0004DF84` | [`sound_state`] |
//! | sound callback queue, clock and command-4 creation/dispatch with explicit initial state (task 022) | `fn_0004FE68`, `fn_0004D394`, `fn_0004D418`, `fn_0004E06C`, `fn_0004F22C` | [`sound_clock`] |
//! | fresh sound constructors, record-less zero command and original SPSX selection (task 023) | `fn_00050104`, `fn_00050840`, `fn_00051784`, `fn_000511A0` | [`sound_init`] |
//! | native voice-node ownership, allocation, recycling and explicit streaming/SPU boundaries (task 024) | `fn_0004D5C0`, `fn_0004DA5C`, `fn_0004DB1C`, `fn_0004D8AC` | [`sound_voice`] |
//! | reached command-2 record/node effects and stream start through the first hardware boundary (task 025) | `fn_0004E06C`, `fn_0004E3F8`, `fn_0004E354`, `fn_0004DBC0` | [`sound_stream`] |
//! | original logical sound requests, record slots and full-payload production (task 027c) | `fn_00050D90`, `fn_00052B80`, `fn_00050CBC` | [`sound_request`] |
//! | one logical/stream sound owner through queue, backend actions and completion (tasks 026–027) | `fn_000511A0`, `fn_0004E06C`, `fn_0004D8AC`, `fn_0004DF84` | [`sound_service`] |
//! | dynamic world-light request table, reached apply, undo and clear (task 022) | `fn_0001ECA4`, `fn_0001EF2C`, `fn_0001EEC0`, `fn_0001EC78` | [`world_light`] |
//! | floor and wall queries | `fn_0003AF0C`, `fn_00048804`, `fn_00049B98` and callees | [`physics`] |
//! | post phase (matrix, draw position, previous state) | `fn_0003B44C` | [`post`] |
//! | camera eye and view matrix | `fn_00024C64`, `fn_00013D40`, `fn_00063778` | [`camera`] |
//! | actor visibility of the draw pass (`[obj+0xA0] & 0x8800`): frustum, portal traversal, cell marks, actor bits | `fn_00028D7C`, `fn_0001A9D0`, `fn_0001B034`, `fn_0005AD34`, `fn_00020270` | [`visibility`] |
//! | the map's lights and the actors' light choice of the post phase (task 015) | `fn_0003C29C`, `0x00018B1C`, `0x000187DC` | [`lights`] |
//! | the keyframed pose (task 015) | `fn_000236FC`, `fn_00059C50`, `fn_0005BA88`, `fn_0005B908` | [`pose`] |
//! | the actor draw of the draw pass: model, segments, lighting, packets (task 015) | `fn_00020270` `0x00020474..0x000228B8` | [`render`] |
//! | the temporary face texture swaps of the shared models: pool, op `0x1FC`, undo at the object phase (task 016) | `fn_00047D0C`, `fn_00047C8C`, `fn_00039DC8` | [`material`] |
//! | the graphics records of op `0x1A4`: pool, constructor, per-tick update and recycling, owner unlink (task 017) | `fn_000553D0`, `fn_00054070`, `fn_00053B4C`, `fn_0005588C`, `fn_00053A64`, `fn_00053948` | [`effects`] |
//! | the draw of those records: cell test, billboard quad, packets (task 018) | `fn_00055D10`, `fn_00055CBC` | [`effect_draw`] |
//! | the descriptor nodes, the template and the descriptor ops of object `0x0019FC24` (task 019, part A) | `fn_000545C4`, `fn_0005460C`, `fn_000546D4`, … | [`effect_nodes`] |
//! | the owner-relative record request of ops `0x1A3`/`0x1A7` (task 019, part B) | `fn_000543B8`, `fn_000538E8` | [`effect_relative`] |
//! | the object-pair list rebuild of the physics phase (task 019) | `fn_00039E14` | [`pairs`] |
//! | original pair-contact pass and ordered kind-4 requests (task 026d) | `fn_0004B694`, `fn_0004B32C` | [`pair_contact`] |
//!
//! Only the opcodes, properties and native calls proven necessary for the scenario are implemented;
//! anything else stops the step with [`ActorError::Unsupported`] naming the script position. Guest
//! pointers become [`value::Ptr`] handles at the boundary; the guest layout of scalar object fields
//! is kept inside [`world::Actor`] as the compatibility boundary of this bounded runtime.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

#[cfg(test)]
extern crate self as hp2_potter_actors;

pub mod actor;
pub mod actor_bootstrap;
pub mod actor_init;
pub mod anim;
pub mod bootstrap_execution;
pub mod camera;
pub mod dynamic_constructor;
pub mod effect_draw;
pub mod effect_nodes;
pub mod effect_relative;
pub mod effects;
pub mod engine_globals;
pub mod frame_tail;
pub mod init_context;
pub mod initial_callback_bridge;
pub mod initial_callback_exit;
pub mod initial_execution;
pub mod initial_loader_globals;
pub mod initial_objects;
pub mod initial_resource_call;
pub mod initial_resource_owner;
pub mod initial_scheduler;
pub mod initial_script_calls;
pub mod initial_secondary;
pub mod input;
pub mod interaction_flow;
pub mod interaction_state;
pub mod level_state;
pub mod lifecycle;
pub mod lights;
pub mod material;
pub mod math;
pub mod natives;
pub mod object_factory;
pub mod overlay_animation;
pub mod pair_contact;
pub mod pairs;
pub mod physics;
pub mod pose;
pub mod post;
pub mod progress_history;
pub mod props;
pub mod render;
pub mod rng_actors;
pub mod scene;
pub mod sky;
pub mod sound_buffer;
pub mod sound_cd_complete;
pub mod sound_cd_dispatch;
pub mod sound_cd_service;
pub mod sound_cd_storage;
pub mod sound_chunk_service;
pub mod sound_clock;
pub mod sound_command_storage;
pub mod sound_context_init;
pub mod sound_context_owner;
pub mod sound_context_services;
/// Native mode-1 driver setup with shared context and voice owners.
pub mod sound_driver_mode1;
pub mod sound_init;
pub mod sound_kernel_callbacks;
pub mod sound_kernel_dma;
pub mod sound_kernel_events;
pub mod sound_kernel_interrupt;
pub mod sound_language_resources;
pub mod sound_loader_read;
pub mod sound_loader_storage;
pub mod sound_mode1;
pub mod sound_native_cd;
pub mod sound_native_clock;
pub mod sound_native_command_balance;
pub mod sound_native_command_mix;
pub mod sound_native_dma4;
pub mod sound_native_driver;
pub mod sound_native_driver_volume;
pub mod sound_native_group;
mod sound_native_list;
pub mod sound_native_machine;
pub mod sound_native_mode1;
pub mod sound_native_record;
pub mod sound_native_sample_start;
pub mod sound_native_service;
pub mod sound_native_services;
pub mod sound_native_spu_irq;
pub mod sound_native_startup;
pub mod sound_native_status;
pub mod sound_native_stream_play;
pub mod sound_native_stream_read;
pub mod sound_native_stream_start;
/// Stateless stream heartbeat and release source helpers.
pub mod sound_native_stream_tick;
pub mod sound_native_stream_transfer;
pub mod sound_native_table;
pub mod sound_native_tick;
pub mod sound_native_voice_start;
pub mod sound_native_voice_stop;
pub mod sound_ordinary_resources;
pub mod sound_pending;
pub mod sound_read_request;
pub mod sound_request;
pub mod sound_sdk_cd;
pub mod sound_sdk_control;
pub mod sound_sdk_dma;
pub mod sound_sdk_key;
pub mod sound_sdk_mix;
pub mod sound_sdk_pio;
pub mod sound_sdk_platform;
pub mod sound_sdk_quit;
pub mod sound_sdk_reset;
pub mod sound_sdk_reverb;
pub mod sound_sdk_reverb_apply;
pub mod sound_sdk_reverb_clear;
pub mod sound_sdk_transfer;
pub mod sound_sdk_voice;
pub mod sound_sdk_voice_apply;
pub mod sound_sdk_vsync;
pub mod sound_service;
pub mod sound_spsx_load;
pub mod sound_spsx_mode0;
pub mod sound_spu_allocator;
pub mod sound_spu_cursor;
pub mod sound_spu_device;
/// Logical per-sample SPU envelope.
pub mod sound_spu_envelope;
pub mod sound_spu_fill;
pub mod sound_spu_voice;
pub mod sound_state;
pub mod sound_stream;
pub mod sound_stream_init;
pub mod sound_stream_resources;
pub mod sound_transfer;
pub mod sound_video_config;
pub mod sound_voice;
pub mod sound_voice_init;
pub mod startup_actor_color;
pub mod startup_archive_callbacks;
pub mod startup_archive_open;
pub mod startup_archive_read;
pub mod startup_archive_state;
pub mod startup_bios_gpu;
pub mod startup_bounds;
pub mod startup_card_analysis;
/// Source chapter synopsis and its normal load continuation.
pub mod startup_chapter;
pub mod startup_input_sequences;

pub mod startup_constructor_setup;
pub mod startup_death_fade;
pub mod startup_dialogue;
pub mod startup_dpsx_construction;
pub mod startup_dpsx_phase;
pub mod startup_draw_mode;
pub mod startup_driver;
pub mod startup_duel_flash;
pub mod startup_event_signal;
pub mod startup_events;
pub mod startup_fade_draw;
pub mod startup_fade_state;
pub mod startup_finish_construction;
pub mod startup_font_cache_init;
pub mod startup_font_construction;
pub mod startup_font_install;
pub mod startup_font_payload;
pub mod startup_frame_begin;
pub mod startup_frame_end;
pub mod startup_frame_packets;
pub mod startup_frontend_packets;
pub mod startup_game_over;
pub mod startup_glyph_packet;
pub mod startup_gpu_control;
pub mod startup_gpu_dma2;
pub mod startup_gpu_draw_environment;
pub mod startup_gpu_environment;
pub mod startup_gpu_fill;
pub mod startup_gpu_queue;
pub mod startup_gpu_reset;
pub mod startup_gpu_service;
pub mod startup_gpu_transfer;
pub mod startup_gpu_upload;
pub mod startup_graphics_device;
pub mod startup_graphics_setup;
pub mod startup_hud_frame;
pub mod startup_hud_hidden;
pub mod startup_hud_init;
pub mod startup_hud_leaves;
pub mod startup_hud_number;
pub mod startup_hud_sprite;
pub mod startup_iris_fade;
mod startup_language_flags;
pub mod startup_language_menu;
pub mod startup_language_text;
pub mod startup_lifecycle;
pub mod startup_literal;
pub mod startup_loaded_scene;
pub mod startup_loader_finish;
pub mod startup_loader_prelude;
pub mod startup_loader_tail;
pub mod startup_loading_draw;
pub mod startup_loading_service;
pub mod startup_lpsx_construction;
/// Original post-loader main-loop initialization on shared owners.
pub mod startup_main_init;
pub mod startup_main_menu;
pub mod startup_memory_menu;
pub mod startup_native_archive;
pub mod startup_native_sound;
pub mod startup_native_text;
pub mod startup_object_sound;
pub mod startup_options;
pub mod startup_otc_dma;
pub mod startup_outer_leaves;
pub mod startup_outer_reload;
pub mod startup_pad_timers;
pub mod startup_path_step;
pub mod startup_plain_text;
pub mod startup_platform;
pub mod startup_pool_construction;
pub mod startup_pool_prefix;
pub mod startup_post_state;
pub mod startup_preconstructor;
pub mod startup_project_text;
pub mod startup_rectangle;
pub mod startup_references;
pub mod startup_reflection_image;
pub mod startup_relink;
pub mod startup_removal;
pub mod startup_resources;
pub mod startup_restore;
pub mod startup_runtime;
pub mod startup_scene_select;
pub mod startup_screen_offset;
pub mod startup_sdk_mode;
pub mod startup_sdk_pad;
pub mod startup_sound_adjust;
pub mod startup_sound_request;
pub mod startup_sound_resources;
pub mod startup_sound_select;
pub mod startup_sound_spatial;
pub mod startup_sound_start;
pub mod startup_sound_status;
pub mod startup_spsx_construction;
pub mod startup_spsx_phase;
pub mod startup_striped_fade;
pub mod startup_sweep;
pub mod startup_text;
pub mod startup_text_layout;
pub mod startup_tick_loop;
pub mod startup_tick_tail;
pub mod startup_tpsx_animation;
pub mod startup_tpsx_construction;
pub mod startup_tpsx_frame_table;
pub mod startup_tpsx_phase;
pub mod startup_tpsx_rle;
pub mod startup_ui_counters;
pub mod startup_ui_gates;
pub mod startup_ui_owner;
pub mod startup_ui_primitives;
pub mod startup_ui_resources;
pub mod startup_wad_chunks;
pub mod startup_world;
pub mod startup_world_setup;
pub mod trackpiece;
pub mod user_paths;
pub mod value;
pub mod visibility;
pub mod vm;
pub mod world;
pub mod world_light;

use std::fmt;

pub use hp2_potter_static_world::WorldError;

/// Where in a script an error happened.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Site {
    /// The actor (index in the ported set).
    pub actor: usize,
    /// The script position: byte offset of the instruction word in the `DPSX` chunk.
    pub pc: u32,
    /// The instruction word.
    pub word: u32,
}

/// Errors of the bounded runtime.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ActorError {
    /// A branch, opcode, property or native call outside the ported set.
    Unsupported {
        /// What was not covered.
        what: String,
        /// The script position, if the VM was running.
        site: Option<Site>,
    },
    /// A count, index or handle outside what the data allows.
    Range(String),
    /// A value of the wrong kind (an integer used as a pointer or the reverse).
    Kind(String),
    /// The VM ran more instructions in one call than [`vm::MAX_STEPS`].
    StepLimit(Site),
    /// The resource data is shorter or shaped differently than the code reads it.
    Data(WorldError),
}

impl fmt::Display for ActorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ActorError::Unsupported {
                what,
                site: Some(s),
            } => write!(
                f,
                "not covered by the port: {what} (actor {}, script word {:#x} = {:#010x})",
                s.actor, s.pc, s.word
            ),
            ActorError::Unsupported { what, site: None } => {
                write!(f, "not covered by the port: {what}")
            }
            ActorError::Range(what) => write!(f, "out of range: {what}"),
            ActorError::Kind(what) => write!(f, "value kind: {what}"),
            ActorError::StepLimit(s) => write!(
                f,
                "VM step limit reached (actor {}, script word {:#x})",
                s.actor, s.pc
            ),
            ActorError::Data(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ActorError {}

impl From<WorldError> for ActorError {
    fn from(e: WorldError) -> Self {
        ActorError::Data(e)
    }
}

/// Shorthand for an [`ActorError::Unsupported`] without a site.
pub(crate) fn unsupported<T>(what: impl Into<String>) -> Result<T, ActorError> {
    Err(ActorError::Unsupported {
        what: what.into(),
        site: None,
    })
}

/// Sparse source-initialized UI context records.
pub mod ui_contexts;

/// Source outgoing-frame quantization for the storybook transition.
pub mod startup_transition_image;

/// Source alternate loading-progress packet emission.
pub mod startup_loading_progress;

/// Native absent-memory-card device and reached libmcrd task machine.
pub mod memcard;
pub mod memcard_device;

/// Shared display-origin source leaf for game and SLUS owners.
pub mod startup_view_offset;
