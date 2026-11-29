//! Native simulation, drawing and deterministic input replays.

pub mod checkpoint;
pub mod memory_card;
mod native;
mod native_diagnostics;
pub mod presentation;
pub(crate) mod world_light_pass;
pub use native::SceneWorld;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::camera::Camera;
use hp2_potter_actors::effect_draw::{self, Draw, Inputs, Marks, Outcome, Shapes};
use hp2_potter_actors::effects::EffectEvent;
use hp2_potter_actors::frame_tail::TailEvent;
use hp2_potter_actors::material::MaterialEvent;
use hp2_potter_actors::natives::{LightRequest, SoundRequest};
use hp2_potter_actors::render::{self, ActorDraw, Assets, Skip};
use hp2_potter_actors::scene::FrameReport;
use hp2_potter_actors::value::Value;
use hp2_potter_actors::visibility::{Branch, PassReport};
use hp2_potter_actors::world::World;
use hp2_potter_actors::world_light::{WorldLightError, WorldLightTables};
use hp2_potter_static_world::draw::{Matrix, PassGlobals, element_translation};
use hp2_potter_static_world::gte::Gte;
use hp2_potter_static_world::selection::SelectionOutput;
use hp2_psx_gpu_subset::ClutRule;

use crate::frame::Framebuffer;
use crate::json::Json;
#[cfg(all(test, hp2_research_tests))]
use crate::level_preview::SCREEN;
use crate::level_preview::{Elements, LevelPreview, PreviewError, View, int};

/// The scene name of the command line.
pub const SCENE: &str = "player-preview";

/// Pad bits of the directions in the pad halfword `[0x0007DEA8 + 6]` (active low).
pub const PAD_UP: u16 = 0x10;
/// RIGHT.
pub const PAD_RIGHT: u16 = 0x20;
/// DOWN.
pub const PAD_DOWN: u16 = 0x40;
/// LEFT.
pub const PAD_LEFT: u16 = 0x80;
/// CROSS, used by the native player script for casting.
pub const PAD_CROSS: u16 = 0x4000;
/// CIRCLE, used by duel scripts for special jinxes.
pub const PAD_CIRCLE: u16 = 0x2000;
/// TRIANGLE, used to drop a levitating object.
pub const PAD_TRIANGLE: u16 = 0x1000;
/// SQUARE; the original dialogue handler observes its release.
pub const PAD_SQUARE: u16 = 0x8000;
/// R1 pad bit (active low in the pad halfword).
pub const PAD_R1: u16 = 0x0800;
/// Start, active low.
pub const PAD_START: u16 = 0x0008;
/// Select, active low.
pub const PAD_SELECT: u16 = 0x0001;

/// Vsyncs per frame of the host pacing unless a schedule says otherwise: two vsyncs (30 frames
/// per second of 60 Hz vsyncs), the shortest frame the accumulator turns into exactly one tick.
pub const DEFAULT_VSYNCS_PER_FRAME: u32 = 2;

/// One original actor-draw outcome, tagged by object identity rather than an NPC name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectDraw {
    /// Guest object address.
    pub object: u32,
    /// Completed original model/pose/light/packets or the original skip reason.
    pub draw: Result<ActorDraw, Skip>,
}

/// How the player is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlayerRender {
    /// The original model through the ported actor draw (the default).
    #[default]
    Model,
}

impl PlayerRender {
    /// The actor renderer name stored in capture manifests.
    pub fn name(self) -> &'static str {
        match self {
            Self::Model => "model",
        }
    }
}

/// Whether the model mode draws the graphics records of op `0x1A4` (task 018).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EffectLayer {
    /// The ported record draw `fn_00055D10` after the covered actor packets (the default).
    #[default]
    On,
    /// Without the records: the picture of tasks 015..017, for comparing the layers.
    Off,
}

impl EffectLayer {
    /// The actor renderer name stored in capture manifests.
    pub fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }

    /// Parses `on` or `off`.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "on" => Ok(Self::On),
            "off" => Ok(Self::Off),
            other => Err(format!("effects {other}: expected on or off")),
        }
    }
}

/// The held digital controls.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// Optional DualShock axes in LX, LY, RX, RY order (0..255; centered at128).
    pub axes: Option<[u8; 4]>,
    /// START held.
    pub start: bool,
    /// SELECT held.
    pub select: bool,
    /// R1 held.
    pub r1: bool,
    /// UP held.
    pub up: bool,
    /// DOWN held.
    pub down: bool,
    /// LEFT held.
    pub left: bool,
    /// RIGHT held.
    pub right: bool,
    /// CROSS held.
    pub cross: bool,
    /// CIRCLE held.
    pub circle: bool,
    /// TRIANGLE held.
    pub triangle: bool,
    /// SQUARE held.
    pub square: bool,
}

impl Pad {
    /// Sets one named DualShock axis and connects the analog controller.
    pub fn set_axis(&mut self, name: &str, value: u8) -> Result<(), String> {
        let index = match name {
            "LX" => 0,
            "LY" => 1,
            "RX" => 2,
            "RY" => 3,
            _ => return Err(format!("unknown axis {name}")),
        };
        let axes = self.axes.get_or_insert([128; 4]);
        *axes.get_mut(index).ok_or("axis index")? = value;
        Ok(())
    }
    /// The pad halfword the mapper reads (active low).
    pub fn buttons(self) -> u16 {
        let held = (if self.start { PAD_START } else { 0 })
            | (if self.select { PAD_SELECT } else { 0 })
            | (if self.r1 { PAD_R1 } else { 0 })
            | (if self.up { PAD_UP } else { 0 })
            | (if self.down { PAD_DOWN } else { 0 })
            | (if self.left { PAD_LEFT } else { 0 })
            | (if self.right { PAD_RIGHT } else { 0 })
            | (if self.cross { PAD_CROSS } else { 0 })
            | (if self.circle { PAD_CIRCLE } else { 0 })
            | (if self.triangle { PAD_TRIANGLE } else { 0 })
            | (if self.square { PAD_SQUARE } else { 0 });
        !held
    }

    /// Sets a digital control by name (`START`, `SELECT`, `UP`, `DOWN`, `LEFT`, `RIGHT`, `CROSS`, `SQUARE`, `TRIANGLE`, `CIRCLE`, `R1`).
    pub fn set(&mut self, name: &str, held: bool) -> Result<(), String> {
        let slot = match name {
            "START" => &mut self.start,
            "SELECT" => &mut self.select,
            "R1" => &mut self.r1,
            "UP" => &mut self.up,
            "DOWN" => &mut self.down,
            "LEFT" => &mut self.left,
            "RIGHT" => &mut self.right,
            "CROSS" => &mut self.cross,
            "SQUARE" => &mut self.square,
            "TRIANGLE" => &mut self.triangle,
            "CIRCLE" => &mut self.circle,
            other => {
                return Err(format!(
                    "button {other}: only UP, DOWN, LEFT, RIGHT, CROSS, SQUARE, TRIANGLE, CIRCLE, R1, START, SELECT are covered"
                ));
            }
        };
        *slot = held;
        Ok(())
    }
}

/// Why the scene failed.
#[derive(Debug)]
pub enum PlayerError {
    /// Loading or drawing the level.
    Preview(PreviewError),
    /// The movement slice (an unported operation, a range or kind error).
    Slice(ActorError),
    /// The reached dynamic world-light pass.
    WorldLight(WorldLightError),
    /// Retained native state or resources fail a checked engine invariant.
    Continuation(String),
    /// The pad-recorded quick starts belong to the official US archive index.
    QuickStartImage {
        /// SHA256 of the supplied image's actual `POTTER.DIR` bytes.
        potter_dir_sha256: String,
    },
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Preview(e) => write!(f, "{e}"),
            Self::Slice(e) => write!(f, "player preview: movement slice: {e}"),
            Self::WorldLight(e) => write!(f, "player preview: world light: {e}"),
            Self::Continuation(m) => write!(f, "player preview: continuation point: {m}"),
            Self::QuickStartImage { potter_dir_sha256 } => write!(
                f,
                "quick starts are recorded on the official SLUS-01503 disc (Redump); this image's POTTER.DIR is {potter_dir_sha256}. Start from the loader instead."
            ),
        }
    }
}

impl std::error::Error for PlayerError {}

impl From<ActorError> for PlayerError {
    fn from(e: ActorError) -> Self {
        Self::Slice(e)
    }
}

impl From<WorldLightError> for PlayerError {
    fn from(e: WorldLightError) -> Self {
        Self::WorldLight(e)
    }
}

/// The player's state as the slice holds it (the ported object `[0x0007DCA0]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayerState {
    /// `+0x34..0x3C`.
    pub position: [i32; 3],
    /// `+0x24`, `+0x28` (20.12, 12-bit angle units).
    pub pitch: i32,
    /// Yaw.
    pub yaw: i32,
    /// `+0x9C`.
    pub state_flags: u32,
    /// `+0xE8`: floor height of the last floor query.
    pub floor_height: i32,
    /// `+0xF4`/`+0xF6`: floor element and face of the last floor query.
    pub floor_element: u16,
    /// Floor face.
    pub floor_face: u16,
    /// `+0xEE`: contact flags (bit 0 floor found, bit 2 wall contact).
    pub contact_flags: u16,
    /// `+0x10C`: wall angle of the last wall pass (`-1` without contact).
    pub wall_angle: i16,
    /// `+0x138` animation record (DPSX offset) and `+0x13C` frame.
    pub animation: Option<u32>,
    /// Frame index.
    pub animation_frame: u32,
}

fn word_i32(w: &World, actor: usize, off: u32) -> Result<i32, ActorError> {
    w.actor(actor)?.obj.i32(off)
}

/// Reads the player state of a world.
pub fn player_state(w: &World) -> Result<PlayerState, ActorError> {
    let a = w
        .actor_of(w.player)
        .ok_or_else(|| ActorError::Range("the player object is not a ported actor".into()))?;
    let o = &w.actor(a)?.obj;
    Ok(PlayerState {
        position: [
            word_i32(w, a, 0x34)?,
            word_i32(w, a, 0x38)?,
            word_i32(w, a, 0x3C)?,
        ],
        pitch: word_i32(w, a, 0x24)?,
        yaw: word_i32(w, a, 0x28)?,
        state_flags: o.u32(0x9C)?,
        floor_height: word_i32(w, a, 0xE8)?,
        floor_element: o.u16(0xF4)?,
        floor_face: o.u16(0xF6)?,
        contact_flags: o.u16(0xEE)?,
        wall_angle: o.i16(0x10C)?,
        animation: match o.value(0x138)? {
            Value::Ptr(hp2_potter_actors::value::Ptr::Dpsx(r)) => Some(r),
            _ => None,
        },
        animation_frame: o.u32(0x13C)?,
    })
}

/// The loaded scene.
pub struct PlayerPreview {
    /// The level (world geometry, textures, static pass).
    pub level: LevelPreview,
    /// The slice's state.
    pub world: SceneWorld,
    native_cue: Option<std::path::PathBuf>,
    memory_card: Option<std::path::PathBuf>,
    native_trace: bool,
    audio: hp2_potter_actors::sound_native_machine::AudioBatch,
    native_start: checkpoint::Start,
    native_reset: Option<Vec<u8>>,
    draw_targets: [u32; 3],
    draw_all_models: bool,
    last_dialogue: Vec<(u32, u32, Option<u32>)>,
    sky: Option<hp2_potter_actors::sky::Frame>,
    /// The camera of the last frame (at load: the camera the continuation's state gives).
    pub camera: Camera,
    /// The pass globals of the static pass: the continuation's, the color set `[0x0007DC0C]` the
    /// last frame's draw read (task 020: `FrameReport::tail`'s `color_before`).
    globals: PassGlobals,
    /// The models, animation records and environment values the actor draw reads.
    pub assets: Assets,
    /// How the player is drawn.
    pub mode: PlayerRender,
    /// Whether the model mode draws the records of op `0x1A4`.
    pub effects: EffectLayer,
    /// The cells the visibility builder of the last draw pass marked (at load: the pass over the
    /// continuation's state): the record draw's cell test reads them.
    pub marks: Vec<u32>,
    /// Ordered static items produced by the same simulation frame as `marks`.
    selection: SelectionOutput,
    /// The template and corners of the record draw (`US.GAM` data).
    pub shapes: Shapes,
    /// Original math tables of the reached world-light pass.
    light_tables: WorldLightTables,
    /// Dynamic light requests of the last stepped frame, consumed only by drawing.
    light_requests: Vec<LightRequest>,
    /// Frames stepped since the load or the last reset.
    pub frames: u64,
    /// Logic ticks since the load or the last reset.
    pub ticks: u64,
    /// Presentation only: the last pictures of the two newest rendered simulation frames
    /// ([`PlayerPreview::frames`], drawing rectangle, words). Effects texture from the buffer the
    /// previous frame was drawn in; never part of a checkpoint.
    pictures: std::cell::RefCell<Vec<(u64, hp2_psx_gpu_subset::Rect, Vec<u16>)>>,
}

impl PlayerPreview {
    /// Drains 44.1 kHz stereo output of the last step. An unconsumed batch expires at the next step.
    pub fn take_audio(&mut self) -> Vec<[i16; 2]> {
        std::mem::take(&mut self.audio.pcm)
    }
    /// Drains key-on diagnostics for the last step on the native sample timeline.
    pub fn take_audio_key_ons(&mut self) -> Vec<hp2_psx_spu::KeyOn> {
        std::mem::take(&mut self.audio.key_ons)
    }
    /// Cumulative SPU feature observations, independent of host output mode.
    pub fn audio_features(&self) -> &hp2_psx_spu::Features {
        &self.audio.features
    }
    /// First native sample after the most recent output batch.
    pub fn audio_clock(&self) -> u64 {
        self.audio.clock
    }

    /// Actual immutable environment templates captured by the last native draw, bound to its World.
    pub fn sky_frame(&self) -> Option<&hp2_potter_actors::sky::Frame> {
        self.sky.as_ref()
    }

    /// Recreate the selected native start from its checked resources.
    pub fn reset(&mut self) -> Result<(), PlayerError> {
        self.try_reset()
    }

    /// Advance the retained native scheduler by one simulation frame.
    pub fn step_plain(&mut self, pad: Pad, vsync_delta: u32) -> Result<FrameReport, PlayerError> {
        self.step_native(pad, vsync_delta)
    }

    /// The designated player's position, including actors without physical floor state.
    pub fn player_position(&self) -> Result<[i32; 3], PlayerError> {
        let actor = self
            .world
            .actor_of(self.world.player)
            .ok_or_else(|| ActorError::Range("the player object is not a ported actor".into()))?;
        Ok([
            word_i32(&self.world, actor, 0x34)?,
            word_i32(&self.world, actor, 0x38)?,
            word_i32(&self.world, actor, 0x3C)?,
        ])
    }

    /// The player's state.
    pub fn player(&self) -> Result<PlayerState, PlayerError> {
        Ok(player_state(&self.world)?)
    }

    // UI-only screens have no player; story/car actors have unwritten unused floor fields.
    pub(crate) fn diagnostic_player(&self) -> Result<Option<PlayerState>, PlayerError> {
        // Language (8), synopsis (10) and card analysis (11) have no gameplay player.
        if matches!(&self.world, SceneWorld::Native(n) if n.memory_menu_active()
            || matches!(n.parts.world.engine.word(0x7DBB8), Ok(8 | 10 | 11))
            || matches!(n.scene_arguments(), [1,1,7,0] | [1,1,4,0]))
        {
            Ok(None)
        } else {
            self.player().map(Some)
        }
    }

    /// The view of the static pass for the current camera (screen registers of task 012, pass
    /// globals of the continuation point).
    pub fn view(&self) -> View {
        View {
            camera: Matrix {
                m: self.camera.rotation,
                t: self.camera.translation,
            },
            position: self.camera.eye,
            screen: self.world.engine.static_screen,
            globals: self.globals,
        }
    }

    /// What the actor draw projects with: the frame's view matrix, the screen registers, the range
    /// of the actor visibility, the RGBC word [`render::OBSERVED_RGBC`].
    pub fn actor_view(&self) -> render::View {
        render::View {
            camera: Matrix {
                m: self.camera.rotation,
                t: self.camera.translation,
            },
            screen: self.world.engine.static_screen,
            range: self.world.visibility.range,
            rgbc: render::OBSERVED_RGBC,
            color_set_global: self.globals.color_set_global,
        }
    }

    /// Original ordered selection after the simulation's builder. Presentation may
    /// borrow it but never rebuilds or writes the visibility/mark owner.
    pub fn static_selection(&self) -> &SelectionOutput {
        &self.selection
    }

    /// Whether the last stepped frame contains an original dynamic-light request.
    pub fn world_light_active(&self) -> bool {
        !self.light_requests.is_empty()
    }

    /// Applies the reached original world-light pass to a temporary `DPSX` color buffer and
    /// returns only the changed words, keyed by their checked byte offsets in the chunk.
    pub fn world_light_overrides(&self) -> Result<BTreeMap<u32, u32>, PlayerError> {
        Ok(world_light_pass::evaluate(
            &self.world,
            &self.selection,
            &self.light_requests,
            &self.light_tables,
            self.view().globals.color_set_global as i32,
        )?
        .overrides)
    }

    /// The player's draw of the current state (the actor draw of `fn_00020270` for the player), or
    /// why it draws nothing.
    pub fn player_draw(&self) -> Result<Result<ActorDraw, Skip>, PlayerError> {
        Ok(render::draw_object(
            &self.world,
            &self.assets,
            self.world.player,
            &self.actor_view(),
        )?)
    }

    /// Active native objects in source list order, or the historical continuation's covered
    /// targets. Source model/visibility tests still apply to every selected object.
    pub fn reached_actor_draws(&self) -> Result<Vec<ObjectDraw>, PlayerError> {
        let mut out = Vec::new();
        for &index in &self.world.object_order {
            let address =
                *self.world.guest.objects.get(index).ok_or_else(|| {
                    PlayerError::Continuation("active draw object address".into())
                })?;
            if index == self.world.player {
                continue;
            }
            if !self.draw_all_models
                && !self.draw_targets.contains(&address)
                && !(self.is_native() && native::dialogue_model(&self.world, index)?)
            {
                continue;
            }
            let draw = render::draw_object(&self.world, &self.assets, index, &self.actor_view())?;
            out.push(ObjectDraw {
                object: address,
                draw,
            });
        }
        Ok(out)
    }

    /// What the record draw projects with: the frame's view matrix and the screen registers.
    pub fn effect_view(&self) -> effect_draw::View {
        effect_draw::View {
            camera: Matrix {
                m: self.camera.rotation,
                t: self.camera.translation,
            },
            screen: self.world.engine.static_screen,
        }
    }

    /// The draw of the records of op `0x1A4` of the current state (`fn_00055D10` over the active
    /// list, the cell marks of the last draw pass); nothing without a record pool. It reads the
    /// state and changes nothing, so drawing a state again gives the same packets.
    pub fn effect_draw(&self) -> Result<Draw, PlayerError> {
        let Some(fx) = self.world.effects.as_ref() else {
            return Ok(Draw::default());
        };
        let view = self.effect_view();
        let mark_tail = match &self.world {
            SceneWorld::Native(native) => native.effect_mark_tail()?,
        };
        let marks = Marks {
            native_tail: mark_tail.as_ref(),
            native_world: self.is_native().then_some(&*self.world),
            grid: &self.world.visibility,
            marked: &self.marks,
        };
        Ok(effect_draw::draw(
            &fx.pool,
            &Inputs {
                shapes: &self.shapes,
                tables: &self.world.tables,
                textures: &self.world.materials,
                view: &view,
                marks: &marks,
            },
        )?)
    }

    /// Draws the world and actors in original object-list order, then the records of op `0x1A4`.
    /// See [`PlayerPreview::effects`] for the retained visual-effect pass.
    pub fn render(&self, clut_rule: ClutRule) -> Result<Framebuffer, PlayerError> {
        match self.mode {
            PlayerRender::Model => {
                self.render_inputs(&presentation::DrawInputs::current(self), clut_rule)
            }
        }
    }

    /// Compose bound continuous inputs through the ordinary source passes. UI,
    /// materials, visibility and effects' discrete fields always belong to current state.
    /// No alpha is accepted here: this pass rasterizes geometry. Native UI words that texture from
    /// the other buffer read the previous simulation frame's picture there, as on the original.
    pub fn render_inputs(
        &self,
        inputs: &presentation::DrawInputs,
        clut_rule: ClutRule,
    ) -> Result<Framebuffer, PlayerError> {
        self.render_inputs_policy(inputs, clut_rule, true)
    }

    // Transition snapshots are rasterized from simulation state without presentation history.
    fn render_inputs_policy(
        &self,
        inputs: &presentation::DrawInputs,
        clut_rule: ClutRule,
        remember: bool,
    ) -> Result<Framebuffer, PlayerError> {
        if let SceneWorld::Native(native) = &self.world
            && let Some(words) = native.loading_pixels()
        {
            return Framebuffer::from_words(words)
                .ok_or_else(|| PlayerError::Continuation("loading framebuffer dimensions".into()));
        }
        if let SceneWorld::Native(native) = &self.world
            && let Some(words) = native.game_over_pixels()?
        {
            return Framebuffer::from_words(&words)
                .ok_or_else(|| PlayerError::Continuation("menu framebuffer dimensions".into()));
        }
        inputs.validate(self)?;
        if self.mode != PlayerRender::Model {
            return Err(PlayerError::Continuation(
                "presentation inputs require model render".into(),
            ));
        }
        let camera = Matrix {
            m: inputs.camera.rotation,
            t: inputs.camera.translation,
        };
        let view = render::View {
            camera,
            ..self.actor_view()
        };
        let ui_only = matches!(&self.world,SceneWorld::Native(n) if n.memory_menu_active() || n.card_analysis_ui_active() || n.chapter_ui_active());
        let mut packets = Vec::new();
        for object in std::iter::once(self.world.player)
            .chain(
                self.world
                    .object_order
                    .iter()
                    .copied()
                    .filter(|i| *i != self.world.player),
            )
            .filter(|_| !ui_only)
        {
            let address = *self
                .world
                .guest
                .objects
                .get(object)
                .ok_or_else(|| PlayerError::Continuation("draw object address".into()))?;
            if object != self.world.player
                && !self.draw_all_models
                && !self.draw_targets.contains(&address)
                && !(self.is_native() && native::dialogue_model(&self.world, object)?)
            {
                continue;
            }
            let sample = inputs.actors.get(&object).map(|s| render::Presentation {
                object: s.matrix,
                frames: s.frames.as_ref(),
                opacity: s.opacity,
            });
            if let Ok(draw) = render::draw_object_sampled(
                &self.world,
                &self.assets,
                object,
                &view,
                sample.as_ref(),
            )? {
                packets.extend(draw.packets);
            }
        }
        if !ui_only
            && self.effects == EffectLayer::On
            && let Some(fx) = &self.world.effects
        {
            let view = effect_draw::View {
                camera,
                screen: self.world.engine.static_screen,
            };
            let mark_tail = match &self.world {
                SceneWorld::Native(native) => native.effect_mark_tail()?,
            };
            let marks = Marks {
                native_tail: mark_tail.as_ref(),
                native_world: self.is_native().then_some(&*self.world),
                grid: &self.world.visibility,
                marked: &self.marks,
            };
            packets.extend(
                effect_draw::draw_sampled(
                    &fx.pool,
                    &Inputs {
                        shapes: &self.shapes,
                        tables: &self.world.tables,
                        textures: &self.world.materials,
                        view: &view,
                        marks: &marks,
                    },
                    |id, current| {
                        let mut record = *current;
                        if let Some(sample) = inputs.effects.get(&id) {
                            record.position = sample.position;
                            record.h38 = sample.size;
                            record.h3c = sample.angle;
                            record.channels = sample.channels;
                        }
                        record
                    },
                )?
                .packets(),
            );
        }
        if !ui_only && let Some(sky) = &self.sky {
            packets.extend(sky.draw(
                &self.world,
                &self.assets,
                &camera,
                inputs.camera.eye,
                &self.world.engine.static_screen,
            )?);
        }
        let view = View {
            camera,
            position: inputs.camera.eye,
            ..self.view()
        };
        let overrides = self.world_light_overrides()?;
        let mut ui = self.ui_frame()?;
        if remember && let Some(ui) = &mut ui {
            ui.previous = self.frames.checked_sub(1).and_then(|previous| {
                self.pictures
                    .borrow()
                    .iter()
                    .find(|(frame, ..)| *frame == previous)
                    .map(|(_, rect, words)| (*rect, words.clone()))
            });
        }
        let target = ui
            .as_ref()
            .map(|u| u.draw.rect())
            .transpose()
            .map_err(PlayerError::Preview)?;
        let framebuffer = self
            .level
            .render_composed(
                &view,
                &Elements::List(if ui_only {
                    Vec::new()
                } else {
                    inputs.elements.clone()
                }),
                clut_rule,
                &packets,
                &overrides,
                ui.as_ref(),
            )
            .map_err(PlayerError::Preview)?
            .framebuffer;
        drop(ui);
        if remember && let Some(rect) = target {
            // The latest picture of each frame wins (interpolated presentations repeat a frame).
            let mut pictures = self.pictures.borrow_mut();
            pictures.retain(|(frame, ..)| frame.saturating_add(1) == self.frames);
            pictures.push((self.frames, rect, framebuffer.words().to_vec()));
        }
        Ok(framebuffer)
    }
}

/// The screen point of `position + offset` as the static pass projects a vertex (`RTPS` with the
/// camera rotation and `TR = R * position + TR_cam`, screen y scaled by 5/8 as the vertex pass
/// stores it); `None` when it is not in front of the near plane.
pub fn project(view: &View, position: [i32; 3], offset: [i16; 3]) -> Option<(i32, i32)> {
    let mut g = Gte {
        rt: view.camera.m,
        tr: element_translation(&view.camera, position),
        ofx: view.screen.ofx,
        ofy: view.screen.ofy,
        h: view.screen.h,
        dqa: view.screen.dqa,
        dqb: view.screen.dqb,
        ..Gte::default()
    };
    g.rtps(offset);
    if i32::from(g.sz[3]) < view.globals.near {
        return None;
    }
    let sxy = g.sxy[2];
    let sx = i32::from(sxy as u16 as i16);
    let sy = i32::from((sxy >> 16) as u16 as i16);
    Some((sx, (sy >> 1) + (sy >> 3)))
}

fn ints(v: &[i32]) -> Json {
    Json::Arr(v.iter().map(|x| int(i64::from(*x))).collect())
}

/// The JSON of a player state.
pub fn player_json(p: &PlayerState) -> Json {
    Json::obj([
        ("position", ints(&p.position)),
        ("pitch", int(i64::from(p.pitch))),
        ("yaw", int(i64::from(p.yaw))),
        ("state_flags", format!("{:08x}", p.state_flags).into()),
        ("floor_height", int(i64::from(p.floor_height))),
        ("floor_element", p.floor_element.into()),
        ("floor_face", p.floor_face.into()),
        ("contact_flags", format!("{:04x}", p.contact_flags).into()),
        ("wall_angle", int(i64::from(p.wall_angle))),
        (
            "animation_record",
            p.animation.map(|r| format!("{r:06x}")).as_deref().into(),
        ),
        ("animation_frame", p.animation_frame.into()),
    ])
}

/// The JSON of a camera.
pub fn camera_json(c: &Camera) -> Json {
    Json::obj([
        ("pitch", int(i64::from(c.pitch))),
        ("yaw", int(i64::from(c.yaw))),
        ("eye", ints(&c.eye)),
        (
            "rotation",
            Json::Arr(c.rotation.iter().map(|x| int(i64::from(*x))).collect()),
        ),
        ("translation", ints(&c.translation)),
    ])
}

/// The JSON of the sound requests of a frame (ops `0xA7`/`0x121`; recorded, not played).
pub fn sound_json(sound: &[SoundRequest]) -> Json {
    Json::Arr(sound.iter().map(|s| Json::str(format!("{s:?}"))).collect())
}

/// The graphics records of op `0x1A4` after a frame (task 017; until task 016 the op was a
/// `Position` entry of `sound_requests`): the records the frame's ticks created and recycled, the
/// active records, and the SHA-256 of a completely known pool in guest layout. A partially written
/// native pool instead exposes its actual byte validity; unknown bytes never acquire a digest.
pub fn records_json(world: &World, events: &[EffectEvent]) -> Result<Json, ActorError> {
    let fx = world
        .effects
        .as_ref()
        .ok_or_else(|| ActorError::Range("the world has no record lists".into()))?;
    let created = events
        .iter()
        .filter(|e| matches!(e, EffectEvent::Created { .. }))
        .count();
    let recycled = events
        .iter()
        .filter(|e| matches!(e, EffectEvent::Recycled { .. }))
        .count();
    let objects = &world.guest.objects;
    let pool = fx.pool.guest_snapshot(fx.guest_base, |i| {
        objects
            .get(i)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("object {i}")))
    })?;
    let complete: Option<Vec<u8>> = pool.iter().copied().collect();
    let mut fields = vec![
        ("created", created.into()),
        ("recycled", recycled.into()),
        ("active", fx.pool.list(fx.pool.active)?.len().into()),
        (
            "pool_sha256",
            complete
                .as_ref()
                .map(|bytes| crate::hash::sha256_hex(bytes))
                .into(),
        ),
    ];
    if complete.is_none() {
        fields.push((
            "pool_bytes",
            Json::Arr(pool.into_iter().map(Json::from).collect()),
        ));
    }
    Ok(Json::Obj(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    ))
}

/// The draw pass's actor visibility of a frame: the traversal stamp, the regions' sectors, the
/// number of marked cells, the camera's zone, and per object-table index (the order of the
/// manifest's `visibility.objects`; `-` for an object no longer in the list) its bits
/// `[obj+0xA0] & 0x8800` (`0` none, `1` `0x800`, `3` `0x8800`) and the deciding test (`z` zone, `m`
/// mark, `r` range, `v` visible).
pub fn visibility_json(v: &PassReport) -> Json {
    let n = v.objects.last().map_or(0, |o| o.object + 1);
    let mut bits = vec!['-'; n];
    let mut branches = vec!['-'; n];
    for o in &v.objects {
        if let Some(c) = bits.get_mut(o.object) {
            *c = match o.a0 & 0x8800 {
                0 => '0',
                0x800 => '1',
                0x8000 => '2',
                _ => '3',
            };
        }
        if let Some(c) = branches.get_mut(o.object) {
            *c = match o.branch {
                Branch::Zone => 'z',
                Branch::Mark => 'm',
                Branch::Range => 'r',
                Branch::Visible => 'v',
            };
        }
    }
    Json::obj([
        ("stamp", v.stamp.into()),
        (
            "regions",
            Json::Arr(v.regions.iter().map(|r| r.sector.into()).collect()),
        ),
        ("marked_cells", v.marked.len().into()),
        ("camera_zone", v.camera_zone.into()),
        ("bits", bits.into_iter().collect::<String>().into()),
        ("branches", branches.into_iter().collect::<String>().into()),
    ])
}

fn object_draw_json(
    world: &World,
    object: usize,
    draw: &Result<ActorDraw, Skip>,
) -> Result<Json, ActorError> {
    let a = world
        .actor_of(object)
        .ok_or_else(|| ActorError::Range(format!("object {object} is not a ported actor")))?;
    let o = &world.actor(a)?.obj;
    let lights = Json::Arr(vec![o.u8(0x156)?.into(), o.u8(0x157)?.into()]);
    Ok(match draw {
        Err(skip) => Json::obj([("lights", lights), ("skip", format!("{skip:?}").into())]),
        Ok(d) => {
            let pose: Vec<u8> = d.pose.iter().flat_map(|m| m.to_bytes()).collect();
            let mut packets = Vec::new();
            for p in &d.packets {
                packets.extend_from_slice(&p.bucket.to_le_bytes());
                for w in render::canonical_words(&p.words) {
                    packets.extend_from_slice(&w.to_le_bytes());
                }
            }
            let lo = d.packets.iter().map(|p| p.bucket).min().unwrap_or(0);
            let hi = d.packets.iter().map(|p| p.bucket).max().unwrap_or(0);
            Json::obj([
                ("lights", lights),
                ("skip", Json::Null),
                ("segments", d.pose.len().into()),
                ("packets", d.packets.len().into()),
                ("buckets", Json::Arr(vec![lo.into(), hi.into()])),
                ("pose_sha256", crate::hash::sha256_hex(&pose).into()),
                ("packets_sha256", crate::hash::sha256_hex(&packets).into()),
            ])
        }
    })
}

/// The player's draw of a frame in the headless output (model mode): light slots, skip or packet
/// count/buckets and hashes of the pose and canonical packets.
pub fn draw_json(world: &World, draw: &Result<ActorDraw, Skip>) -> Result<Json, ActorError> {
    object_draw_json(world, world.player, draw)
}

/// The three reached non-player draw outcomes in object-list order, each tagged by object identity.
pub fn reached_draws_json(world: &World, draws: &[ObjectDraw]) -> Result<Json, ActorError> {
    draws
        .iter()
        .map(|actor| {
            let object = world
                .guest
                .objects
                .iter()
                .position(|&address| address == actor.object)
                .ok_or_else(|| {
                    ActorError::Range(format!("object {:#x} not in the list", actor.object))
                })?;
            let mut json = object_draw_json(world, object, &actor.draw)?;
            if let Json::Obj(pairs) = &mut json {
                pairs.insert(
                    0,
                    (
                        "object".to_owned(),
                        format!("{:#010x}", actor.object).into(),
                    ),
                );
            }
            Ok(json)
        })
        .collect::<Result<Vec<_>, ActorError>>()
        .map(Json::Arr)
}

/// The record draw of a frame in the headless output (model mode with the effect layer): the
/// records the walk visited, how many ended at each test (`unmarked` cell, `no_frames`, `near`,
/// `outside`) or were `drawn`, the bucket range and the SHA-256 of the packets (per packet its bucket
/// as a little-endian word and its canonical words, `effect_draw::canonical_words`).
pub fn effect_draw_json(draw: &Draw) -> Json {
    let mut counts = [0usize; 5];
    let mut packets = Vec::new();
    let (mut lo, mut hi) = (u32::MAX, 0);
    let mut line_packets = 0usize;
    for r in &draw.records {
        if let Some(packet) = r.line.as_ref().and_then(|line| line.packet.as_ref()) {
            line_packets += 1;
            packets.extend_from_slice(&packet.bucket.to_le_bytes());
            for w in effect_draw::canonical_words(&packet.words) {
                packets.extend_from_slice(&w.to_le_bytes());
            }
            lo = lo.min(packet.bucket);
            hi = hi.max(packet.bucket);
        }
        let k = match &r.outcome {
            Outcome::Unmarked => 0,
            Outcome::NoFrames => 1,
            Outcome::Near => 2,
            Outcome::Outside => 3,
            Outcome::Drawn(p) => {
                packets.extend_from_slice(&p.bucket.to_le_bytes());
                for w in effect_draw::canonical_words(&p.words) {
                    packets.extend_from_slice(&w.to_le_bytes());
                }
                lo = lo.min(p.bucket);
                hi = hi.max(p.bucket);
                4
            }
        };
        if let Some(c) = counts.get_mut(k) {
            *c += 1;
        }
        // Point rectangles link their source draw-mode packet after the rectangle. Keep
        // exactly the same construction order as Draw::packets(), including both packets.
        if let Some(p) = r.point.as_ref().and_then(|point| point.draw_mode.as_ref()) {
            packets.extend_from_slice(&p.bucket.to_le_bytes());
            for w in effect_draw::canonical_words(&p.words) {
                packets.extend_from_slice(&w.to_le_bytes());
            }
            lo = lo.min(p.bucket);
            hi = hi.max(p.bucket);
        }
    }
    let [unmarked, no_frames, near, outside, drawn] = counts;
    let mut fields = vec![
        ("records", draw.records.len().into()),
        ("unmarked", unmarked.into()),
        ("no_frames", no_frames.into()),
        ("near", near.into()),
        ("outside", outside.into()),
        ("drawn", drawn.into()),
        ("line_packets", line_packets.into()),
        (
            "buckets",
            if drawn + line_packets == 0 {
                Json::Null
            } else {
                Json::Arr(vec![lo.into(), hi.into()])
            },
        ),
        ("packets_sha256", crate::hash::sha256_hex(&packets).into()),
    ];
    let unknown: Vec<_> = draw
        .records
        .iter()
        .filter_map(|r| {
            r.unknown_mark.map(|e| {
                Json::obj([
                    ("record", u32::from(r.record).into()),
                    ("pc", e.pc.into()),
                    ("cell", e.cell.into()),
                    ("address", e.address.into()),
                ])
            })
        })
        .collect();
    if !unknown.is_empty() {
        fields.push(("unknown_marks", Json::Arr(unknown)));
    }
    Json::Obj(
        fields
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
}

/// One frame record of the headless output.
pub fn frame_json(
    frame: u64,
    pad: Pad,
    vsync_delta: u32,
    report: &FrameReport,
    player: &PlayerState,
) -> Json {
    frame_json_with_player(frame, pad, vsync_delta, report, Some(player))
}
fn frame_json_with_player(
    frame: u64,
    pad: Pad,
    vsync_delta: u32,
    report: &FrameReport,
    player: Option<&PlayerState>,
) -> Json {
    let m = &report.mapper;
    Json::obj([
        ("frame", frame.into()),
        ("pad", format!("{:04x}", pad.buttons()).into()),
        ("vsync_delta", vsync_delta.into()),
        ("ticks", report.ticks.into()),
        (
            "mapper",
            Json::obj([
                ("actions", format!("{:08x}", m.actions).into()),
                ("angle", m.angle.into()),
                ("magnitude", m.magnitude.into()),
                ("camera_yaw", m.camera_yaw.into()),
            ]),
        ),
        ("tick_records", Json::Arr(Vec::new())),
        ("player", player.map_or(Json::Null, player_json)),
        ("camera", camera_json(&report.camera)),
        (
            "visibility",
            report
                .visibility
                .as_ref()
                .map_or(Json::Null, visibility_json),
        ),
        ("sound_requests", sound_json(&report.sound)),
        (
            "light_requests",
            Json::Arr(
                report
                    .lights
                    .iter()
                    .map(|l| Json::str(format!("{l:?}")))
                    .collect(),
            ),
        ),
    ])
}

/// The face texture swaps and undos of a frame's ticks (task 016 mechanism; since task 020 run by
/// the producers `0x0019F674` and `0x001A1450`), in order, as lines: `swap object <address> model
/// <DPSX address> face <20.12> record <index> count <[0x0007E474]>` followed by one `write <face
/// address> <old> -> <new> <record words>` per changed face, and `undo <entries>`.
pub fn face_swaps_json(world: &World, events: &[MaterialEvent]) -> Json {
    let mut lines = Vec::new();
    for e in events {
        match e {
            MaterialEvent::Swap {
                actor,
                model,
                face,
                record,
                count,
                writes,
            } => {
                let object = world
                    .actor(*actor)
                    .ok()
                    .and_then(|a| world.guest.objects.get(a.object).copied())
                    .unwrap_or(0);
                lines.push(format!(
                    "swap object {object:08x} model {:08x} face {face:#x} record {record} count {count}",
                    world.guest.dpsx_base.wrapping_add(*model)
                ));
                for w in writes {
                    lines.push(format!(
                        "write {:#x} {} -> {} {:08x?}",
                        world
                            .guest
                            .dpsx_base
                            .wrapping_add(w.face)
                            .wrapping_sub(0x10),
                        w.old,
                        w.new,
                        w.record.words
                    ));
                }
            }
            MaterialEvent::Undo { restored } => lines.push(format!("undo {}", restored.len())),
        }
    }
    Json::Arr(lines.into_iter().map(Json::str).collect())
}

/// The frame draw's tail (task 020, `hp2_potter_actors::frame_tail`): the LCG state before and after
/// its `rand()`, the result, the pause word and the color set before (what the frame's draw read)
/// and after.
pub fn frame_tail_json(tail: &TailEvent) -> Json {
    Json::obj([
        ("seed_before", format!("{:08x}", tail.seed_before).into()),
        ("result", tail.result.into()),
        ("seed_after", format!("{:08x}", tail.seed_after).into()),
        ("pause", tail.pause.into()),
        ("color_before", tail.color_before.into()),
        ("color_after", tail.color_after.into()),
        ("advanced", tail.advanced().into()),
    ])
}

fn scene_effects_at_json(world: &World, address: u32) -> Json {
    let object = world.guest.objects.iter().position(|&o| o == address);
    let actor = object.and_then(|o| world.actor_of(o));
    let (state, position) = match actor.and_then(|a| world.actor(a).ok()) {
        Some(ac) => {
            let f = ac.obj.u32(0x9C).unwrap_or(0);
            let pos = [
                ac.obj.i32(0x34).unwrap_or(0),
                ac.obj.i32(0x38).unwrap_or(0),
                ac.obj.i32(0x3C).unwrap_or(0),
            ];
            let state = if f & 0x2000_0000 != 0 {
                "removing"
            } else {
                "running"
            };
            (state, ints(&pos))
        }
        None => ("removed", Json::Null),
    };
    let nodes = world
        .effects
        .as_ref()
        .map_or(0, |fx| fx.nodes.list(fx.nodes.used).map_or(0, |l| l.len()));
    Json::obj([
        ("object", format!("{address:#010x}").into()),
        ("state", state.into()),
        ("position", position),
        ("descriptor_nodes_in_use", nodes.into()),
        ("pair_rebuilds", world.pairs.rebuilds.into()),
    ])
}

/// The objects of the list the scene does not run (their continuation state stays; task 019 lists
/// them in the manifest).
pub fn frozen_objects_json(world: &World) -> Json {
    Json::Arr(
        world
            .objects
            .iter()
            .zip(&world.guest.objects)
            .filter(|(e, _)| matches!(e, hp2_potter_actors::world::ObjectEntry::Static(_)))
            .map(|(_, a)| Json::str(format!("{a:#010x}")))
            .collect(),
    )
}

/// The schema of the headless input schedule (a diagnostic format of this program).
pub const SCHEDULE_SCHEMA: &str = "hp2.runtime.player-input-schedule/1";
/// Maximum frames in one schedule, including continuous postgame collection routes.
pub const MAX_FRAMES: u64 = 1_000_000;

/// What happens before a frame is stepped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleAction {
    /// Changes a DualShock axis, from0 through255.
    Axis(String, u8),
    /// A direction is pressed.
    Press(String),
    /// A direction is released.
    Release(String),
    /// Back to the continuation point.
    Reset,
}

/// The headless input: frames, host pacing, events and captures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    /// Frames to step.
    pub frames: u64,
    /// Vsyncs per frame (host pacing), per frame.
    pub vsync_deltas: Vec<u32>,
    /// `(frame, action)` in order; an event at frame `f` applies before frame `f` is stepped.
    pub events: Vec<(u64, ScheduleAction)>,
    /// Frames after which the picture is drawn (`0` = the start).
    pub captures: Vec<u64>,
}

impl Schedule {
    /// Initial controller identity; any axis event connects a centered DualShock at frame zero.
    pub fn initial_pad(&self) -> Pad {
        Pad {
            axes: self
                .events
                .iter()
                .any(|(_, e)| matches!(e, ScheduleAction::Axis(..)))
                .then_some([128; 4]),
            ..Pad::default()
        }
    }
}

fn json_u64(v: &Json, what: &str) -> Result<u64, String> {
    match v {
        Json::U64(n) => Ok(*n),
        _ => Err(format!("{what}: expected a non-negative integer")),
    }
}

/// Parses a schedule (strict: unknown keys, buttons or out-of-range frames are errors).
pub fn parse_schedule(text: &str) -> Result<Schedule, String> {
    let v = crate::json::parse(text)?;
    let Json::Obj(pairs) = &v else {
        return Err("the schedule is not an object".into());
    };
    for (k, _) in pairs {
        if ![
            "schema",
            "frames",
            "vsyncs_per_frame",
            "vsync_deltas",
            "events",
            "captures",
            "notes",
        ]
        .contains(&k.as_str())
        {
            return Err(format!("unknown key {k}"));
        }
    }
    if v.get("schema") != Some(&Json::str(SCHEDULE_SCHEMA)) {
        return Err(format!("schema must be {SCHEDULE_SCHEMA}"));
    }
    let frames = json_u64(v.get("frames").ok_or("frames is required")?, "frames")?;
    if !(1..=MAX_FRAMES).contains(&frames) {
        return Err(format!("frames {frames} outside 1..={MAX_FRAMES}"));
    }
    let per_frame = match v.get("vsyncs_per_frame") {
        Some(j) => json_u64(j, "vsyncs_per_frame")?,
        None => u64::from(DEFAULT_VSYNCS_PER_FRAME),
    };
    if !(1..=60).contains(&per_frame) {
        return Err(format!("vsyncs_per_frame {per_frame} outside 1..=60"));
    }
    let vsync_deltas = match v.get("vsync_deltas") {
        Some(Json::Arr(items)) => {
            if items.len() as u64 != frames {
                return Err(format!(
                    "vsync_deltas has {} entries for {frames} frames",
                    items.len()
                ));
            }
            items
                .iter()
                .map(|j| {
                    let d = json_u64(j, "vsync_deltas")?;
                    if (1..=60).contains(&d) {
                        Ok(d as u32)
                    } else {
                        Err(format!("vsync delta {d} outside 1..=60"))
                    }
                })
                .collect::<Result<_, _>>()?
        }
        Some(_) => return Err("vsync_deltas must be an array".into()),
        None => vec![per_frame as u32; frames as usize],
    };
    let mut events = Vec::new();
    if let Some(e) = v.get("events") {
        let Json::Arr(items) = e else {
            return Err("events must be an array".into());
        };
        let mut last = 0;
        for item in items {
            let frame = json_u64(
                item.get("frame").ok_or("event without frame")?,
                "event frame",
            )?;
            if frame >= frames || frame < last {
                return Err(format!(
                    "event frame {frame} out of order or beyond the {frames} frames"
                ));
            }
            last = frame;
            let action = match item.get("action") {
                Some(Json::Str(a)) if a == "axis" => {
                    let Some(Json::Str(axis)) = item.get("axis") else {
                        return Err("axis event needs axis".into());
                    };
                    let value = u8::try_from(json_u64(
                        item.get("value").ok_or("axis event needs value")?,
                        "axis value",
                    )?)
                    .map_err(|_| "axis value outside0..255")?;
                    Pad::default().set_axis(axis, value)?;
                    ScheduleAction::Axis(axis.clone(), value)
                }
                Some(Json::Str(a)) if a == "reset" => ScheduleAction::Reset,
                Some(Json::Str(a)) if a == "press" || a == "release" => {
                    let Some(Json::Str(b)) = item.get("button") else {
                        return Err("press/release needs a button".into());
                    };
                    Pad::default().set(b, true)?;
                    if a == "press" {
                        ScheduleAction::Press(b.clone())
                    } else {
                        ScheduleAction::Release(b.clone())
                    }
                }
                _ => return Err("event action must be press, release, reset or axis".into()),
            };
            events.push((frame, action));
        }
    }
    let mut captures = Vec::new();
    if let Some(c) = v.get("captures") {
        let Json::Arr(items) = c else {
            return Err("captures must be an array".into());
        };
        for item in items {
            let f = json_u64(item, "capture")?;
            if f > frames || captures.last().is_some_and(|l| *l >= f) {
                return Err(format!(
                    "capture {f} out of order or beyond the {frames} frames"
                ));
            }
            captures.push(f);
        }
    }
    Ok(Schedule {
        frames,
        vsync_deltas,
        events,
        captures,
    })
}

/// The manifest section of the player's picture: the mode and, for the model, where its data comes
/// from.
pub fn player_render_json(scene: &PlayerPreview) -> Json {
    let model = scene
        .world
        .actor_of(scene.world.player)
        .and_then(|a| scene.world.actor(a).ok())
        .and_then(|ac| ac.obj.value(0xCC).ok())
        .and_then(|v| scene.world.as_ptr(v, "model").ok());
    let mesh = match model {
        Some(hp2_potter_actors::value::Ptr::Dpsx(o)) => scene.assets.meshes.get(&o),
        _ => None,
    };
    let parsed = &scene.level.world.world;
    let index = mesh.and_then(|m| {
        parsed
            .models
            .iter()
            .find(|d| d.header_range.start as u32 == m.header)
    });
    let model_json = match index {
        Some(d) => {
            let bytes = scene
                .level
                .world
                .dpsx_bytes
                .get(d.header_range.start..d.polygon_block_range.end)
                .unwrap_or(&[]);
            Json::obj([
                ("list", "DPSX model list 1".into()),
                ("index", d.index.into()),
                ("dpsx_offset", d.header_range.start.into()),
                ("bytes", bytes.len().into()),
                ("sha256", crate::hash::sha256_hex(bytes).into()),
                ("vertices", d.vertices.len().into()),
                ("faces", d.faces.len().into()),
            ])
        }
        None => Json::Null,
    };
    Json::obj([
        ("mode", scene.mode.name().into()),
        (
            "model",
            if scene.mode == PlayerRender::Model {
                model_json
            } else {
                Json::Null
            },
        ),
        (
            "description",
            match scene.mode {
                PlayerRender::Model => {
                    "the player and three reached targets of DPSX model list 1 drawn by the ported \
                     actor draw of fn_00020270 in object-list order (current animation poses, the two \
                     lights of each post phase, TPSX texture records), their packets linked after the \
                     static pass's; the records of op 0x1A4 follow them (see effect_layer); other \
                     scene objects are not drawn"
                }

            }
            .into(),
        ),
    ])
}

/// The manifest section of the record draw (task 018): whether it is drawn and where its data comes
/// from.
pub fn effect_layer_json(scene: &PlayerPreview) -> Json {
    let on = scene.mode == PlayerRender::Model && scene.effects == EffectLayer::On;
    let sh = &scene.shapes;
    Json::obj([
        ("effects", scene.effects.name().into()),
        ("drawn", on.into()),
        (
            "description",
            if on {
                "the active records of op 0x1A4 drawn by the ported fn_00055D10 after the covered \
                 actor packets (the cell marks of the frame's draw pass, one textured quad per record facing the \
                 camera: scale +0x38 >> 4, rotation +0x3C, texture record +0x0C + 2 * [+0x41] of \
                 the TPSX table, color +0x31..+0x33, the page's blend bits from the flags; the \
                 game's ordering-table buckets); covered is the variant the reference window \
                 reaches, other variants stop the frame with a diagnostic"
            } else {
                "the effect layer is off (diagnostic switch: the picture of tasks 015..017)"
            }
            .into(),
        ),
        (
            "shapes",
            Json::obj([
                (
                    "source",
                    "US.GAM data 0x0007DA88 (matrix template), 0x0007DAA8 (corners)".into(),
                ),
                (
                    "rotation",
                    Json::Arr(sh.rotation.iter().map(|v| int(i64::from(*v))).collect()),
                ),
                (
                    "corners",
                    Json::Arr(
                        sh.corners
                            .iter()
                            .map(|c| Json::Arr(c.iter().map(|v| int(i64::from(*v))).collect()))
                            .collect(),
                    ),
                ),
            ]),
        ),
    ])
}

/// Result of a headless run.
#[derive(Debug)]
pub struct HeadlessReport {
    /// Files written.
    pub files: Vec<String>,
    /// Frames stepped.
    pub frames: u64,
    /// Ticks run.
    pub ticks: u64,
}

/// Explicit finite full-trace capture: steps the schedule without window or GPU and writes
/// `frames.jsonl`, the captured pictures and
/// `manifest.json`. A failing frame (an operation the slice does not cover) ends the run after the
/// records so far are written; the error is returned.
pub fn run_headless(
    cue: &Path,
    input: &Path,
    output: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
) -> Result<HeadlessReport, String> {
    run_headless_audio(
        cue,
        input,
        output,
        clut_rule,
        player_render,
        effects,
        crate::audio::Mode::Off,
        &memory_card::Policy::None,
    )
}

/// Captures full fresh-root diagnostics with explicit audio and memory-card policies.
#[allow(clippy::too_many_arguments)]
pub fn run_headless_audio(
    cue: &Path,
    input: &Path,
    output: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
    audio_mode: crate::audio::Mode,
    card: &memory_card::Policy,
) -> Result<HeadlessReport, String> {
    use crate::capture::{OutputDir, ensure_absent, frame_format_json};
    ensure_absent(output).map_err(|e| e.to_string())?;
    let text = std::fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let schedule = parse_schedule(&text).map_err(|e| format!("input schedule: {e}"))?;
    let mut scene = PlayerPreview::load_start_traced(cue, checkpoint::Start::Boot)
        .map_err(|e| e.to_string())?;
    scene
        .configure_memory_card(card, false)
        .map_err(|e| e.to_string())?;
    scene.mode = player_render;
    scene.effects = effects;
    let mut out = OutputDir::create(output).map_err(|e| e.to_string())?;
    let mut audio = crate::audio::Capture::new(audio_mode, &mut out)?;
    let mut pad = schedule.initial_pad();
    let mut records = String::new();
    let mut captures = Vec::new();
    let capture = |scene: &PlayerPreview, at: u64, out: &mut OutputDir| -> Result<Json, String> {
        let fb = scene.render(clut_rule).map_err(|e| e.to_string())?;
        let stem = format!("capture-{at:05}");
        out.write(&format!("{stem}.rgb5-le.bin"), &fb.rgb5_le_bytes())
            .map_err(|e| e.to_string())?;
        out.write(&format!("{stem}.rgba8.bin"), &fb.rgba8_bytes())
            .map_err(|e| e.to_string())?;
        let p = scene.diagnostic_player().map_err(|e| e.to_string())?;
        let mut pairs = vec![
            ("after_frames".to_owned(), at.into()),
            (
                "rgb5_le_file".to_owned(),
                format!("{stem}.rgb5-le.bin").into(),
            ),
            (
                "rgb5_le_sha256".to_owned(),
                crate::hash::sha256_hex(&fb.rgb5_le_bytes()).into(),
            ),
            ("rgba8_file".to_owned(), format!("{stem}.rgba8.bin").into()),
            (
                "player".to_owned(),
                p.as_ref().map_or(Json::Null, player_json),
            ),
            ("camera".to_owned(), camera_json(&scene.camera)),
            (
                "view".to_owned(),
                crate::level_preview::view_json(&scene.view()),
            ),
        ];
        if scene.mode == PlayerRender::Model
            && scene.effects == EffectLayer::On
            && p.is_some()
            && !matches!(&scene.world, SceneWorld::Native(native) if native.game_over_active())
        {
            let draw = scene.effect_draw().map_err(|e| e.to_string())?;
            pairs.push(("effect_draw".to_owned(), effect_draw_json(&draw)));
        }
        Ok(Json::Obj(pairs))
    };
    let mut next_event = 0;
    let mut stopped = None;
    let mut ticks = 0u64;
    if schedule.captures.first() == Some(&0) {
        captures.push(capture(&scene, 0, &mut out)?);
    }
    let mut stepped = 0u64;
    for f in 0..schedule.frames {
        while let Some((at, action)) = schedule.events.get(next_event) {
            if *at != f {
                break;
            }
            match action {
                ScheduleAction::Axis(a, v) => pad.set_axis(a, *v)?,
                ScheduleAction::Press(b) => pad.set(b, true)?,
                ScheduleAction::Release(b) => pad.set(b, false)?,
                ScheduleAction::Reset => {
                    scene.reset().map_err(|e| e.to_string())?;
                    pad = Pad::default();
                    records.push_str(
                        &Json::obj([("frame", f.into()), ("reset", true.into())]).to_compact(),
                    );
                    records.push('\n');
                }
            }
            next_event += 1;
        }
        let delta = schedule
            .vsync_deltas
            .get(f as usize)
            .copied()
            .unwrap_or(DEFAULT_VSYNCS_PER_FRAME);
        let native_start = scene.native_cursor();
        let result = scene.step_plain(pad, delta);
        match result {
            Ok(report) => {
                audio.step(&mut scene, f)?;
                ticks += u64::from(report.ticks);
                let p = scene.diagnostic_player().map_err(|e| e.to_string())?;
                let mut record = frame_json_with_player(f, pad, delta, &report, p.as_ref());
                let fx = records_json(&scene.world, &report.effects).map_err(|e| e.to_string())?;
                if let Json::Obj(pairs) = &mut record {
                    pairs.push(("records".to_owned(), fx));
                    pairs.push(("scene_effects".to_owned(), scene.effects_state_metadata()));
                    pairs.push((
                        "room".to_owned(),
                        scene.room_state_json().map_err(|e| e.to_string())?,
                    ));
                    if let Some(start) = native_start {
                        pairs.retain(|(key, _)| key != "tick_records");
                        pairs.push((
                            "native_frame".to_owned(),
                            scene.native_frame_metadata(start),
                        ));
                    }
                    pairs.push((
                        "face_swaps".to_owned(),
                        face_swaps_json(&scene.world, &report.materials),
                    ));
                    pairs.push((
                        "frame_tail".to_owned(),
                        report.tail.as_ref().map_or(Json::Null, frame_tail_json),
                    ));
                }
                // A mode-six frame has no actor/visibility pass. Its actual GPU readback is
                // captured below; retired gameplay objects are not menu draw diagnostics.
                if scene.mode == PlayerRender::Model && report.visibility.is_some() && p.is_some() {
                    match scene.player_draw() {
                        Ok(draw) => {
                            let j = draw_json(&scene.world, &draw).map_err(|e| e.to_string())?;
                            if let Json::Obj(pairs) = &mut record {
                                pairs.push(("player_draw".to_owned(), j));
                            }
                        }
                        Err(e) => {
                            records.push_str(&record.to_compact());
                            records.push('\n');
                            stopped = Some(format!("frame {f}: player draw: {e}"));
                            break;
                        }
                    }
                    match scene.reached_actor_draws() {
                        Ok(actors) => {
                            let json = reached_draws_json(&scene.world, &actors)
                                .map_err(|e| e.to_string())?;
                            if let Json::Obj(pairs) = &mut record {
                                pairs.push(("actor_draws".to_owned(), json));
                            }
                        }
                        Err(e) => {
                            records.push_str(&record.to_compact());
                            records.push('\n');
                            stopped = Some(format!("frame {f}: reached actor draw: {e}"));
                            break;
                        }
                    }
                    if scene.effects == EffectLayer::On {
                        match scene.effect_draw() {
                            Ok(draw) => {
                                if let Json::Obj(pairs) = &mut record {
                                    pairs.push(("effect_draw".to_owned(), effect_draw_json(&draw)));
                                }
                            }
                            Err(e) => {
                                records.push_str(&record.to_compact());
                                records.push('\n');
                                stopped = Some(format!("frame {f}: record draw: {e}"));
                                break;
                            }
                        }
                    }
                }
                records.push_str(&record.to_compact());
                records.push('\n');
                stepped += 1;
            }
            Err(e) => {
                if let Some(start) = native_start {
                    records.push_str(
                        &Json::obj([
                            ("frame", f.into()),
                            ("failure", e.to_string().into()),
                            ("native_partial_frame", scene.native_frame_metadata(start)),
                        ])
                        .to_compact(),
                    );
                    records.push('\n');
                }
                stopped = Some(format!("frame {f}: {e}"));
                break;
            }
        }
        if schedule.captures.contains(&(f + 1)) {
            captures.push(capture(&scene, f + 1, &mut out)?);
        }
    }
    out.write("frames.jsonl", records.as_bytes())
        .map_err(|e| e.to_string())?;
    let level = &scene.level;
    let mut pairs: Vec<(String, Json)> = vec![
        (
            "schema".to_owned(),
            "hp2.native.player-preview-capture/1".into(),
        ),
        ("tool".to_owned(), scene.tool_metadata("headless")),
    ];
    pairs.push(("audio".into(), audio.finish(scene.audio_features())?));
    pairs.extend(level.manifest_sections(cue));
    pairs.push(("startup".to_owned(), scene.startup_metadata()));
    pairs.push((
        "objects".to_owned(),
        Json::obj([
            ("inventory_phase", "final native runtime state".into()),
            (
                "guest_addresses",
                Json::Arr(
                    scene
                        .world
                        .guest
                        .objects
                        .iter()
                        .map(|a| (*a).into())
                        .collect(),
                ),
            ),
            ("actor_count", scene.world.actors.len().into()),
        ]),
    ));
    pairs.push((
        "dpsx_chunk".to_owned(),
        Json::obj([
            ("bytes", level.world.dpsx_bytes.len().into()),
            ("sha256", crate::hash::sha256_hex(&level.world.dpsx_bytes).into()),
            ("source", "the DPSX chunk of T1L2M001.WAD read from the image (bytecode and records of the slice)".into()),
        ]),
    ));
    pairs.push((
        "visibility".to_owned(),
        Json::obj([
            (
                "port_chunk",
                Json::obj([
                    ("bytes", level.port_bytes.len().into()),
                    ("sha256", crate::hash::sha256_hex(&level.port_bytes).into()),
                    (
                        "source",
                        "the PORT chunk of T1L2M001.WAD read from the image".into(),
                    ),
                ]),
            ),
            ("range", int(i64::from(scene.world.visibility.range))),
            ("screen", int(i64::from(scene.world.visibility.screen))),
            (
                "objects",
                Json::Arr(
                    scene
                        .world
                        .guest
                        .objects
                        .iter()
                        .map(|a| format!("{a:08x}").into())
                        .collect(),
                ),
            ),
        ]),
    ));
    pairs.push((
        "input_schedule".to_owned(),
        Json::obj([
            ("schema", SCHEDULE_SCHEMA.into()),
            ("sha256", crate::hash::sha256_hex(text.as_bytes()).into()),
            ("frames", schedule.frames.into()),
            ("events", schedule.events.len().into()),
        ]),
    ));
    pairs.push(("player_render".to_owned(), player_render_json(&scene)));
    pairs.push(("effect_layer".to_owned(), effect_layer_json(&scene)));
    pairs.push(("frames_file".to_owned(), "frames.jsonl".into()));
    pairs.push(("frames_stepped".to_owned(), stepped.into()));
    pairs.push(("ticks_run".to_owned(), ticks.into()));
    pairs.push(("captures".to_owned(), Json::Arr(captures)));
    pairs.push((
        "elements".to_owned(),
        "original ordered portal/fallback selection from the simulation frame; the same list \
         supplies static drawing and world-light receivers"
            .into(),
    ));
    pairs.push((
        "clut_rule".to_owned(),
        crate::level_preview::clut_rule_name(clut_rule).into(),
    ));
    pairs.push(("frame_format".to_owned(), frame_format_json()));
    pairs.push(("stopped".to_owned(), stopped.as_deref().into()));
    pairs.push(("window_or_gpu_used".to_owned(), false.into()));
    out.write("manifest.json", Json::Obj(pairs).to_pretty().as_bytes())
        .map_err(|e| e.to_string())?;
    if let Some(message) = stopped {
        return Err(message);
    }
    Ok(HeadlessReport {
        files: out.files().to_vec(),
        frames: stepped,
        ticks,
    })
}
