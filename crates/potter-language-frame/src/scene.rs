//! The live language-selection scene (task 011): state 8 of `US.GAM` continued frame by frame from
//! an explicit start, with persistent VRAM, glyph cache, random generator, pad and effect state,
//! up to the first exit from state 8.
//!
//! # Start
//!
//! The continuation starts at the state-8 draw call 819 of the reference runs
//! ([`REFERENCE_START`]): the [`crate::REFERENCE_PHASE`] inputs of task 010 plus the further words
//! the update, the effect and the transition read, each with its address, observed at the entry
//! of that draw call (equal in the three task-011 reference runs). They are not derived from the
//! boot. The VRAM holds the transfers of the state-8 init (task 010's history plus `FE5_TTL3.IMG`,
//! the lightning image) and the font texture of the first state-8 frame; both draw buffers start
//! unwritten.
//!
//! # One step = one game frame of the main loop (`0x000100DC..0x00010158`)
//!
//! 1. `fn_00010720`: `ClearOTagR`; `fn_00013208` samples the pad ([`crate::input`]); `fn_0002B4D4` calls
//!    the transition callback ([`crate::transition`]), which adds the fade overlay to entry 0.
//! 2. `fn_00028E44` (table `0x0006FF90`): `fn_00012654` ([`background::background_frame`] with
//!    the effect), `fn_000283BC` (no message for a digital pad), the three flags, the hint line,
//!    then `fn_000292C0`: the pad edges and the one `rand()` of its services ([`world`]).
//! 3. `fn_00025DF4` (table `0x0006FF30`, [`update`]). A result of 1 leaves the frame loop at
//!    `0x00010160`: the frame is not submitted and the step reports [`SceneEvent::Exit`].
//! 4. `fn_0005A66C`: the vsync wait (the step's [`StepInput::vsyncs`]), `fn_00011474` (the next
//!    draw environment, its `ClearImage` packet and DR_OFFSET/DR_AREA), `fn_0001429C`
//!    (`fn_0005B354`: the font texture upload when a glyph was expanded, then `DrawOTag`). The GPU
//!    model executes the clear packet, the upload (libgpu `LoadImage`: GP0(01h), then the
//!    transfer), the table and the terminator packets in that order.
//!
//! The core reads no clock: the vsync counter `[0x0007FBF4]` the flags animate with advances by
//! the step's [`StepInput::vsyncs`].

use std::fmt;

use hp2_potter_fe_image::LoaderCall;
use hp2_psx_gpu_subset::{DitherSetting, Gp0, Gpu, Rect};

use crate::background::{self, BackgroundResult, BackgroundState, Effect};
use crate::input::{MESSAGE_STATE_DIGITAL_PAD, Pad};
use crate::ot::{Element, OrderingTable};
use crate::rng::{Rand, RandCall};
use crate::text::GlyphCache;
use crate::transition::{FadeFrame, Transition};
use crate::update::{self, AudioCall, ConfirmCause, UpdateOutcome, UpdateState};
use crate::usgam::Tables;
use crate::{
    Archive, FrameError, HEIGHT, ImageLoad, ReadRecord, Resources, TransferRecord, TransferSource,
    WIDTH, flag_gte, flags, frame_commands, hint_offset, history, world,
};

/// The `fn_000119D0` call of the state-8 init for `FE5_TTL3.IMG`: call site `0x000277E0`, state-8
/// branch `0x00027790..0x000277AC` (texture Y 0x7A; other states pass 0x17A).
pub fn ttl3_loader_call() -> LoaderCall {
    LoaderCall {
        a1: 0x100,
        a2: 0xda,
        a3: 0x80,
        image_x: 0x240,
        image_y: 0x7a,
        clut_x: 0x200,
        clut_y: 0xff,
        mode: 0,
    }
}

/// The resources of the scene: those of the task-010 frame, then `FE5_TTL3.IMG`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneResources {
    /// The task-010 resources.
    pub base: Resources,
    /// `FE5_TTL3.IMG` through `fn_000119D0`.
    pub ttl3: ImageLoad,
    /// The reads of `FE5_TTL3.IMG` (after the base reads).
    pub reads: Vec<ReadRecord>,
    /// Its POTTER.DIR data offset.
    pub data_offset: (String, u64),
}

impl SceneResources {
    /// Reads the base resources, then `FE5_TTL3.IMG` with the lengths of the loader.
    pub fn load<A: Archive>(archive: &mut A, us_gam: &[u8]) -> Result<Self, FrameError> {
        let base = Resources::load(archive, us_gam)?;
        let name = base.tables.ttl3_name.clone();
        let call = ttl3_loader_call();
        let offset = archive
            .data_offset(&name)
            .map_err(|e| FrameError::Archive(e.to_string()))?;
        let clut_len = call
            .clut_read_len()
            .ok_or(FrameError::Unsupported("image without CLUT"))?;
        let clut = archive
            .read(offset, clut_len)
            .map_err(|e| FrameError::Archive(e.to_string()))?;
        let image_len = call.image_read_len()?;
        let image = archive
            .read(offset + clut_len as u64, image_len)
            .map_err(|e| FrameError::Archive(e.to_string()))?;
        let reads = vec![
            ReadRecord {
                resource: name.clone(),
                offset: 0,
                len: clut_len,
                length_source: "a1 << 1 (fn_000119D0 0x00011A78, call site 0x00011A74)",
            },
            ReadRecord {
                resource: name.clone(),
                offset: clut_len as u64,
                len: image_len,
                length_source: "sext16(a2) * sext16(a3) (fn_000119D0 0x00011B10..0x00011B38, call site 0x00011BA8)",
            },
        ];
        let loaded = call.load(Some(&clut), &image)?;
        Ok(Self {
            base,
            ttl3: ImageLoad {
                name: name.clone(),
                call,
                loaded,
            },
            reads,
            data_offset: (name, offset),
        })
    }
}

/// The start of the continuation: every word the step reads that is not a resource, with its
/// address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneStart {
    /// The `fn_00028E44` call number of the first step (scroll `[0x0007E520] = 2 * (n - 1)`).
    pub draw_call: u32,
    /// `[0x0007FBF4]` at the first step's draw.
    pub vsync_counter: u32,
    /// `[0x0008B904]`, the seed of `rand()`.
    pub rand_seed: u32,
    /// `[0x000802D0]`.
    pub selected: i32,
    /// `[0x000802CC]`.
    pub frames_in_state: i32,
    /// `[0x0007F424]`.
    pub flash_state: u8,
    /// `[0x0007E464]`.
    pub flash_countdown: i32,
    /// `[0x0007E468]`.
    pub g_7e468: i32,
    /// `[0x0007F6DC]`, `[0x0007F6E0]`.
    pub lightning: (i32, i32),
    /// `[0x0007DC0C]`.
    pub world_counter: u32,
    /// `[0x0007DB58]`, `[0x0007D148]`, `[0x0007D14C]`, `[0x0007D150]`.
    pub transition: Transition,
    /// `[0x0007DFB0]`, the previous held word.
    pub pad_previous: u32,
    /// `[0x0007DFBC]`, the pressed word of the frame before the first step (read by
    /// `fn_00012654` before this frame's edges; only used outside state 8).
    pub pad_pressed: u32,
    /// `[0x0007CB94]` after the toggle at `0x00011484` of the first step: its draw environment.
    pub draw_env: u32,
    /// GPUSTAT bits 0..10 when the first step's `ClearImage` packet is built (the model keeps them
    /// from then on).
    pub clear_status_tpage: u32,
}

/// The start of the task-011 reference runs: draw call 819 (vsync 4420 of runs A, B and C; RAM at
/// that `fn_00028E44` entry is byte-identical in the three runs, `ram-start.bin`).
pub const REFERENCE_START: SceneStart = SceneStart {
    draw_call: 819,
    vsync_counter: 2008,
    rand_seed: 1_324_823_626,
    selected: 0,
    frames_in_state: 807,
    flash_state: 0,
    flash_countdown: 127,
    g_7e468: 0,
    lightning: (227, 129),
    world_counter: 3,
    transition: Transition {
        callback: 0,
        done: 1,
        level: -81,
        step: 0x20,
    },
    pad_previous: 0,
    pad_pressed: 0,
    draw_env: 0,
    clear_status_tpage: 0x298,
};

/// The input of one step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepInput {
    /// The buttons held at this frame's pad sample (bit set = pressed; bit numbers of the pad
    /// reply, see [`crate::input::buttons`]).
    pub buttons: u16,
    /// Vsyncs from this frame's draw to the next one (the game waits for at least 2; 2 in every
    /// traced frame).
    pub vsyncs: u32,
}

/// The state of the scene between steps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SceneState {
    /// The `fn_00028E44` call number of the next step.
    pub draw_call: u32,
    /// `[0x0007FBF4]` at the next step's draw.
    pub vsync_counter: u32,
    /// The draw environment of the next step.
    pub draw_env: u32,
    /// The pad words.
    pub pad: Pad,
    /// `[0x0007DF68]`.
    pub message_state: u32,
    /// The update's words.
    pub update: UpdateState,
    /// `[0x0007F424]`.
    pub flash_state: u8,
    /// `[0x0007E464]`.
    pub flash_countdown: i32,
    /// `[0x0007E468]`.
    pub g_7e468: i32,
    /// `[0x0007E520]`.
    pub scroll: u16,
    /// `[0x0007F6DC]`, `[0x0007F6E0]`.
    pub lightning: (i32, i32),
    /// `[0x0007DC0C]`.
    pub world_counter: u32,
    /// The transition globals.
    pub transition: Transition,
    /// `[0x0008B904]`.
    pub rand_seed: u32,
}

/// The exit from state 8.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExitEvent {
    /// `[0x000802D0]`: the selected language.
    pub selected: u32,
    /// Why the transition started.
    pub cause: ConfirmCause,
    /// The draw call whose update started the transition.
    pub confirm_draw_call: u32,
    /// The draw call whose update returned 1 (its frame is not submitted).
    pub exit_draw_call: u32,
    /// `[0x0007DBB8]` written by the update (`0x00025FC4`).
    pub state_index: u32,
    /// `[0x0007DBBC]` written by the update (`0x00025FD0`).
    pub g_7dbbc: u32,
    /// Byte `[0x0007E510]` written by the update (`0x00025FD8`); `fn_000190F0` loads a string
    /// table when it is 2.
    pub g_7e510: u8,
    /// The string-table record `fn_000190F0` selects with `[0x000802D0]` outside state 8
    /// (`0x0007CD80 + 20 * selected`), the first reader of the selection after the exit; not
    /// loaded by the port.
    pub string_table: String,
}

/// What a step reports besides its frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneEvent {
    /// State 8 was left; no further step is possible.
    Exit(ExitEvent),
}

impl fmt::Display for ExitEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "state 8 left at draw call {} ({:?} at draw call {}): selected {} -> state {}, string \
             table {} next",
            self.exit_draw_call,
            self.cause,
            self.confirm_draw_call,
            self.selected,
            self.state_index,
            self.string_table
        )
    }
}

/// The result of one step.
#[derive(Clone, Debug)]
pub struct StepOutput {
    /// The draw call of this step.
    pub draw_call: u32,
    /// The input.
    pub input: StepInput,
    /// The state at the start of the step (before `fn_00010720`).
    pub before: SceneState,
    /// The state at the `fn_00028E44` entry: after this frame's pad sample and transition
    /// callback (the boundary the traces record as `lang_draw`).
    pub at_draw: SceneState,
    /// The draw environment of the frame.
    pub draw_env: u32,
    /// The GP0 commands of the frame in the order the GPU receives them (clear packet, GP0(01h)
    /// of an upload, table, terminator; the upload's GP0(A0h) transfer is [`StepOutput::upload`]);
    /// empty for the exit frame, which is not submitted.
    pub commands: Vec<Gp0>,
    /// The element of each command.
    pub command_elements: Vec<Element>,
    /// The font texture upload of the frame, executed after the clear packet.
    pub upload: Option<TransferRecord>,
    /// The drawn 512 x 240 words of the frame's draw environment, if submitted.
    pub framebuffer: Option<Vec<u16>>,
    /// The `rand()` calls of the frame in order.
    pub rand_calls: Vec<RandCall>,
    /// The audio calls of the frame in order (recorded, not played).
    pub audio: Vec<AudioCall>,
    /// The background's color byte and whether it drew the lightning.
    pub background: BackgroundResult,
    /// What the transition callback did, if one ran.
    pub fade: Option<FadeFrame>,
    /// Glyphs expanded into the cache in this frame (character, slot).
    pub glyph_expansions: Vec<(u16, usize)>,
    /// The update's result.
    pub outcome: UpdateOutcome,
    /// The exit, on the last step.
    pub event: Option<SceneEvent>,
    /// GPUSTAT bits 0..10 of the model after the frame.
    pub status_after: u32,
}

/// The scene.
#[derive(Debug)]
pub struct Scene {
    tables: Tables,
    strings: crate::text::Strings,
    gpu: Gpu,
    cache: GlyphCache,
    rand: Rand,
    state: SceneState,
    history: Vec<TransferRecord>,
    wad_name: String,
    confirm: Option<(u32, ConfirmCause)>,
    finished: bool,
}

impl Scene {
    /// The scene at `start`: the VRAM history of the state-8 init (with `FE5_TTL3.IMG`) and the
    /// glyph cache after the first state-8 frame.
    pub fn new(resources: &SceneResources, start: &SceneStart) -> Result<Self, FrameError> {
        let base = &resources.base;
        if start.draw_call < 2 {
            return Err(FrameError::Unsupported(
                "the first frame of state 8 (icons not yet active)",
            ));
        }
        if start.draw_env > 1 {
            return Err(FrameError::Unsupported("draw environment index"));
        }
        // The first state-8 frame draws the hint of selection 0 (`[0x000802D0] = 0` at
        // `0x00026010` before state 8; selection 0 at draw call 1 of the traces).
        let first_text = base.strings.text_at(hint_offset(0)?)?;
        let (history, cache) = history(base, Some(&resources.ttl3), &first_text)?;
        let mut vram = hp2_psx_gpu_subset::Vram::new();
        for r in &history {
            vram.write_rect_with_unknown(r.rect(), &r.partial_words())?;
        }
        let mut gpu = Gpu::new(vram, DitherSetting::GameDependent);
        gpu.execute(&Gp0::TexPage(start.clear_status_tpage & 0x7ff))?;
        let state = SceneState {
            draw_call: start.draw_call,
            vsync_counter: start.vsync_counter,
            draw_env: start.draw_env,
            pad: Pad {
                held: 0,
                previous: start.pad_previous,
                pressed: start.pad_pressed,
                released: 0,
            },
            message_state: MESSAGE_STATE_DIGITAL_PAD,
            update: UpdateState {
                selected: start.selected,
                frames_in_state: start.frames_in_state,
            },
            flash_state: start.flash_state,
            flash_countdown: start.flash_countdown,
            g_7e468: start.g_7e468,
            scroll: u16::try_from(start.draw_call.wrapping_sub(1).wrapping_mul(2) & 0xffff)
                .map_err(|_| FrameError::Internal("scroll"))?,
            lightning: start.lightning,
            world_counter: start.world_counter,
            transition: start.transition,
            rand_seed: start.rand_seed,
        };
        Ok(Self {
            tables: base.tables.clone(),
            strings: base.strings.clone(),
            gpu,
            cache,
            rand: Rand::new(start.rand_seed),
            state,
            history,
            wad_name: base.unif.0.clone(),
            confirm: None,
            finished: false,
        })
    }

    /// The state before the next step.
    pub fn state(&self) -> &SceneState {
        &self.state
    }

    /// The VRAM transfers before the first step, in order.
    pub fn history(&self) -> &[TransferRecord] {
        &self.history
    }

    /// The model's VRAM.
    pub fn vram(&self) -> &hp2_psx_gpu_subset::Vram {
        self.gpu.vram()
    }

    /// The glyph cache.
    pub fn glyph_cache(&self) -> &GlyphCache {
        &self.cache
    }

    /// Whether the scene has ended (state 8 left).
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// One game frame.
    pub fn step(&mut self, input: &StepInput) -> Result<StepOutput, FrameError> {
        if self.finished {
            return Err(FrameError::Unsupported(
                "a step after the exit from state 8",
            ));
        }
        let before = self.state.clone();
        let draw_call = self.state.draw_call;
        let draw_env = self.state.draw_env;
        let mut ot = OrderingTable::new(0x400);
        let mut audio = Vec::new();

        // fn_00010720: pad sample, transition callback.
        self.state.pad.sample(input.buttons);
        self.state.message_state = MESSAGE_STATE_DIGITAL_PAD;
        let fade = self.state.transition.frame(&mut ot)?;
        let at_draw = self.state.clone();

        // fn_00028E44: background, message check, flags, hint line, fn_000292C0.
        let mut bg = BackgroundState {
            state_index: 8,
            g_7db58: self.state.transition.callback,
            g_7e468: self.state.g_7e468,
            flash_state: self.state.flash_state,
            flash_countdown: self.state.flash_countdown,
            pad_bits: self.state.pad.pressed,
            scroll: self.state.scroll,
        };
        let mut sound_writes = Vec::new();
        let background = background::background_frame(
            &mut ot,
            &mut bg,
            Some(Effect {
                rand: &mut self.rand,
                tables: &self.tables,
                lightning: &mut self.state.lightning,
                sound_writes: &mut sound_writes,
            }),
        )?;
        self.state.g_7e468 = bg.g_7e468;
        self.state.flash_state = bg.flash_state;
        self.state.flash_countdown = bg.flash_countdown;
        self.state.scroll = bg.scroll;
        audio.extend(
            sound_writes
                .into_iter()
                .map(|value| AudioCall::SoundRequest { value }),
        );
        if self.state.message_state <= 1 {
            return Err(FrameError::Unsupported("fn_000283BC message branches"));
        }
        let mut gte = flag_gte();
        for call in flags::calls(self.state.update.selected) {
            flags::draw_flag(
                &mut ot,
                &self.tables,
                &mut gte,
                &call,
                self.state.vsync_counter,
                self.state.flash_state,
            )?;
        }
        let selected = u32::try_from(self.state.update.selected)
            .map_err(|_| FrameError::Unsupported("selected language outside 0..=2"))?;
        let text = self.strings.text_at(hint_offset(selected)?)?;
        let expanded_before = self.cache.expansions.len();
        self.cache.draw_line(&mut ot, &self.tables, &text, 0xe0)?;
        let glyph_expansions = self
            .cache
            .expansions
            .get(expanded_before..)
            .unwrap_or(&[])
            .to_vec();
        self.state.pad.edges();
        world::tick(
            &mut self.rand,
            world::G_7DBD0_STATE8,
            &mut self.state.world_counter,
        );

        // fn_00025DF4.
        let outcome = update::update(
            &mut self.state.update,
            &self.state.pad,
            &mut self.state.transition,
            &mut audio,
        );
        let rand_calls = self.rand.take_calls();
        self.state.rand_seed = self.rand.seed();
        if let UpdateOutcome::Confirmed(cause) = outcome {
            self.confirm = Some((draw_call, cause));
        }
        let mut out = StepOutput {
            draw_call,
            input: *input,
            before,
            at_draw,
            draw_env,
            commands: Vec::new(),
            command_elements: Vec::new(),
            upload: None,
            framebuffer: None,
            rand_calls,
            audio,
            background,
            fade,
            glyph_expansions,
            outcome,
            event: None,
            status_after: self.gpu.status_tpage_bits(),
        };
        if outcome == UpdateOutcome::Exit {
            self.finished = true;
            let (confirm_draw_call, cause) = self
                .confirm
                .ok_or(FrameError::Internal("exit without a confirm"))?;
            let index = usize::try_from(selected).map_err(|_| FrameError::Internal("index"))?;
            out.event = Some(SceneEvent::Exit(ExitEvent {
                selected,
                cause,
                confirm_draw_call,
                exit_draw_call: draw_call,
                state_index: 11,
                g_7dbbc: 0,
                g_7e510: 2,
                string_table: self
                    .tables
                    .string_table_names
                    .get(index)
                    .cloned()
                    .ok_or(FrameError::UsGam("string table record"))?,
            }));
            return Ok(out);
        }

        // fn_0005A66C: fn_00011474, fn_0001429C (fn_0005B354 upload, DrawOTag). The upload is the
        // libgpu LoadImage: GP0(01h), then the transfer (GP0(A0h), here a VRAM write).
        let (mut tagged, clear_len) = frame_commands(
            &mut ot,
            &self.tables,
            draw_env,
            self.gpu.status_tpage_bits(),
        )?;
        let upload = self.cache.end_frame(&self.tables)?;
        if upload.is_some() {
            tagged.insert(clear_len, (Element::FontUpload, Gp0::ClearCache));
        }
        for (n, (element, cmd)) in tagged.iter().enumerate() {
            self.gpu.execute_tagged(cmd, element.tag())?;
            if n == clear_len
                && let Some((t, known)) = &upload
            {
                let rect = Rect {
                    x: t.x,
                    y: t.y,
                    w: t.w,
                    h: t.h,
                };
                let words: Vec<Option<u16>> = t
                    .words
                    .iter()
                    .zip(known)
                    .map(|(&w, &k)| if k { Some(w) } else { None })
                    .collect();
                self.gpu.load_image(rect, &words)?;
            }
        }
        let rect = Rect {
            x: 0,
            y: u16::try_from(draw_env * 0x100).map_err(|_| FrameError::Internal("env"))?,
            w: WIDTH as u16,
            h: HEIGHT as u16,
        };
        out.framebuffer = Some(self.gpu.vram().read_rect(rect)?);
        out.upload = upload.map(|(transfer, known)| TransferRecord {
            label: "fn_0005B354 font texture".into(),
            transfer,
            source: TransferSource::GlyphCache {
                name: self.wad_name.clone(),
                characters: glyph_chars(&out.glyph_expansions),
            },
            known: Some(known),
        });
        let (command_elements, commands): (Vec<Element>, Vec<Gp0>) = tagged.into_iter().unzip();
        out.commands = commands;
        out.command_elements = command_elements;
        out.status_after = self.gpu.status_tpage_bits();
        self.state.draw_env ^= 1;
        self.state.vsync_counter = self.state.vsync_counter.wrapping_add(input.vsyncs);
        self.state.draw_call = self.state.draw_call.wrapping_add(1);
        Ok(out)
    }
}

fn glyph_chars(expansions: &[(u16, usize)]) -> Vec<u16> {
    expansions.iter().map(|(c, _)| *c).collect()
}
