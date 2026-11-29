//! Native game window, stepped once per simulation frame (two source VBlanks).
//! The presenter draws the original world, actors, UI and optional visual effects.
//!
//! The level and native startup owners are loaded and the start frame drawn before the window is
//! created. Keys are read by physical position (arrows and W/A/S/D hold the pad directions; R and
//! P act on press; Enter holds START), so the keyboard layout does not matter; key repeat is ignored and losing the
//! focus releases the directions. At most `MAX_CATCH_UP` frames run per wake-up: a slow host
//! drops host time (the game runs slower), it never changes the vsyncs a frame reports to the
//! game. An operation outside the slice halts the simulation: the diagnostic is printed, the last
//! frame stays, and closing the window then exits with an error.
//! A host-only overlay measures presented FPS. Its Skip Intro button executes
//! the first cutscene without wall-clock waits, stopping at the original camera/player gates.
//!
//! The smoke mode replaces the keyboard by a built-in pad script, reads the presented frame back
//! from the GPU at the end of each phase, compares it with the CPU RGBA8 frame, checks an active
//! world-light state at a spell impact and a clear state after reset, applies and checks one resize and
//! exits by itself after the last phase.

use crate::player_preview::presentation::{Alpha, Options, Presentation};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use hp2_psx_gpu_subset::ClutRule;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::WindowId;

use super::presenter::letterbox;
use super::{DesktopError, Gfx, create_gfx, gpu_json, is_escape};
use crate::capture::{self, OutputDir, frame_format_json};
use crate::frame::{Framebuffer, RGBA8_BYTES};
use crate::hash::sha256_hex;
use crate::json::Json;
use crate::level_preview::clut_rule_name;
use crate::player_preview::{
    DEFAULT_VSYNCS_PER_FRAME, EffectLayer, Pad, PlayerPreview, PlayerRender, PlayerState,
    SceneWorld, camera_json, effect_draw_json, effect_layer_json, player_json,
};

mod arthur046;
mod barrels041;
mod dada056;
mod dialogue_smoke;
mod duel049;
mod episode038;
mod floo052;
mod forest050;
mod garden048;
mod gate045;
mod ginny051;
mod held038;
mod hogwarts054;
mod hud;
mod input_recording;
mod joystick077;
mod loader079;
mod quidditch059;
use input_recording::InputRecording;
mod lesson047;
mod library055;
mod minigame039;
mod presentation040;
mod presentation_stats;
mod route_prefix038;
mod sky042_after;
mod willow053;

/// One game frame of host time: [`DEFAULT_VSYNCS_PER_FRAME`] vsyncs of 1/60 s.
const FRAME: Duration = Duration::from_nanos(1_000_000_000 / 60 * DEFAULT_VSYNCS_PER_FRAME as u64);
/// Catch-up frames per wake-up at most; later host time is dropped.
const MAX_CATCH_UP: u32 = 2;
// Yield to the event loop between batches so Escape, reset and repaint remain responsive.
const SKIP_BATCH: u32 = 64;
const SKIP_BUDGET: Duration = Duration::from_millis(12);
const SKIP_LIMIT: u64 = 4096;
const SKIP_REDRAW: Duration = Duration::from_millis(100);
const SMOKE_TIMEOUT: Duration = Duration::from_secs(1200);
const REDRAW_RETRY: Duration = Duration::from_millis(100);
const SMOKE_RESIZE_TO: PhysicalSize<u32> = PhysicalSize::new(800, 600);

/// One phase of the smoke script: an optional reset, then `frames` frames with `pad` held, then a
/// readback. `resize` requests the smoke resize after the readback.
struct Phase {
    label: &'static str,
    reset: bool,
    skip_intro: bool,
    pad: Pad,
    frames: u32,
    resize: bool,
}

const NONE: Pad = Pad {
    axes: None,
    start: false,
    select: false,
    r1: false,
    circle: false,
    triangle: false,
    cross: false,
    square: false,
    up: false,
    down: false,
    left: false,
    right: false,
};
const UP: Pad = Pad {
    axes: None,
    start: false,
    select: false,
    r1: false,
    circle: false,
    triangle: false,
    cross: false,
    square: false,
    up: true,
    down: false,
    left: false,
    right: false,
};
const RIGHT: Pad = Pad {
    axes: None,
    start: false,
    select: false,
    r1: false,
    circle: false,
    triangle: false,
    cross: false,
    square: false,
    up: false,
    down: false,
    left: false,
    right: true,
};

const CROSS: Pad = Pad {
    cross: true,
    ..NONE
};

// Explicit controls only: startup, a cast and its original child-light branch, movement, reset.
// The cast timing is also exercised by the continuous native SpellTarget test and headless route.
const MENU_SMOKE_SCRIPT: [Phase; 3] = [
    Phase {
        label: "start",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 0,
        resize: false,
    },
    Phase {
        label: "menu-animation",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 60,
        resize: true,
    },
    Phase {
        label: "reset",
        reset: true,
        skip_intro: false,
        pad: NONE,
        frames: 0,
        resize: false,
    },
];

const SMOKE_SCRIPT: [Phase; 11] = [
    Phase {
        label: "start",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 0,
        resize: false,
    },
    Phase {
        label: "startup",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 1046,
        resize: false,
    },
    Phase {
        label: "spell-ready",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 753,
        resize: false,
    },
    Phase {
        label: "spell-cast",
        reset: false,
        skip_intro: false,
        pad: CROSS,
        frames: 3,
        resize: false,
    },
    Phase {
        label: "spell-impact",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 38,
        resize: false,
    },
    Phase {
        label: "controls",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 1265,
        resize: false,
    },
    Phase {
        label: "right",
        reset: false,
        skip_intro: false,
        pad: RIGHT,
        frames: 56,
        resize: false,
    },
    Phase {
        label: "release",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 15,
        resize: false,
    },
    Phase {
        label: "still",
        reset: false,
        skip_intro: false,
        pad: NONE,
        frames: 10,
        resize: true,
    },
    Phase {
        label: "up",
        reset: false,
        skip_intro: false,
        pad: UP,
        frames: 20,
        resize: false,
    },
    Phase {
        label: "reset",
        reset: true,
        skip_intro: false,
        pad: NONE,
        frames: 0,
        resize: false,
    },
];

/// Held direction keys.
#[derive(Clone, Copy, Debug, Default)]
struct Held {
    start: bool,
    select: bool,
    r1: bool,
    circle: bool,
    cross: bool,
    square: bool,
    triangle: bool,
    up: [bool; 2],
    down: [bool; 2],
    left: [bool; 2],
    right: [bool; 2],
}

impl Held {
    fn pad(&self) -> Pad {
        let any = |k: [bool; 2]| k[0] || k[1];
        Pad {
            axes: None,
            start: self.start,
            select: self.select,
            r1: self.r1,
            circle: self.circle,
            triangle: self.triangle,
            cross: self.cross,
            square: self.square,
            up: any(self.up),
            down: any(self.down),
            left: any(self.left),
            right: any(self.right),
        }
    }

    /// Sets the key's slot; returns false for keys that are not directions.
    fn set(&mut self, code: KeyCode, pressed: bool) -> bool {
        let slot = match code {
            KeyCode::ArrowUp => &mut self.up[0],
            KeyCode::KeyW => &mut self.up[1],
            KeyCode::ArrowDown => &mut self.down[0],
            KeyCode::KeyS => &mut self.down[1],
            KeyCode::ArrowLeft => &mut self.left[0],
            KeyCode::KeyA => &mut self.left[1],
            KeyCode::ArrowRight => &mut self.right[0],
            KeyCode::KeyD => &mut self.right[1],
            KeyCode::Enter | KeyCode::NumpadEnter => &mut self.start,
            KeyCode::Tab => &mut self.select,
            KeyCode::Space => &mut self.cross,
            KeyCode::KeyF => &mut self.square,
            KeyCode::KeyE => &mut self.triangle,
            KeyCode::KeyQ => &mut self.circle,
            KeyCode::ShiftLeft => &mut self.r1,
            _ => return false,
        };
        *slot = pressed;
        true
    }
}

#[derive(Debug, Default)]
struct RedrawState {
    requests: u64,
    events: u64,
    retry_at: Option<Instant>,
}

impl RedrawState {
    fn request(&mut self, gfx: Option<&Gfx>, now: Instant) {
        self.requests = self.requests.saturating_add(1);
        self.retry_at.get_or_insert(now + REDRAW_RETRY);
        if let Some(gfx) = gfx {
            gfx.window.request_redraw();
        }
    }

    fn defer(&mut self, now: Instant) {
        self.retry_at.get_or_insert(now + REDRAW_RETRY);
    }

    fn retry_if_due(&mut self, gfx: Option<&Gfx>, now: Instant) {
        if self.retry_at.is_some_and(|at| now >= at) {
            self.retry_at = Some(now + REDRAW_RETRY);
            self.request(gfx, now);
        }
    }

    fn presented(&mut self) {
        self.retry_at = None;
    }
}

fn wake_deadline(
    next_frame_at: Option<Instant>,
    redraw_retry_at: Option<Instant>,
    smoke_deadline: Option<Instant>,
    capture_pending: bool,
) -> Option<Instant> {
    let next_frame_at = if capture_pending { None } else { next_frame_at };
    [next_frame_at, redraw_retry_at, smoke_deadline]
        .into_iter()
        .flatten()
        .min()
}

fn immediate_resize_applied(immediate: Option<PhysicalSize<u32>>) -> bool {
    immediate == Some(SMOKE_RESIZE_TO)
}

#[derive(Debug, Default)]
struct SurfaceStats {
    success: u64,
    suboptimal: u64,
    timeout: u64,
    occluded: u64,
    outdated: u64,
    lost: u64,
    validation: u64,
}

struct Readback {
    label: &'static str,
    frame: u64,
    player: Option<PlayerState>,
    camera: Json,
    dialogue: Json,
    rgb5_sha256: String,
    file: String,
    bytes: usize,
    first_mismatch: Option<usize>,
    world_light_active: bool,
    /// The record draw of the shown state (model mode with the effect layer), task 018.
    effects: Json,
    room: Json,
    counters: [u32; 4],
    chest: Option<[i32; 3]>,
    alpha: Json,
    snapshots: usize,
    presented_camera: Json,
    current_sha256: String,
}

struct Smoke {
    script: &'static [Phase],
    dialogue: bool,
    route_prefix: bool,
    held: bool,
    episode: bool,
    minigame: bool,
    presentation040: bool,
    barrels: bool,
    gate: bool,
    arthur: bool,
    lesson: bool,
    garden: bool,
    duel: bool,
    forest: bool,
    ginny: bool,
    floo: bool,
    willow: bool,
    hogwarts: bool,
    library: bool,
    dada: bool,
    quidditch: bool,
    display040: bool,
    output: OutputDir,
    phase: usize,
    phase_frames: u32,
    phase_started: bool,
    pending: Option<&'static str>,
    readbacks: Vec<Readback>,
    resize_requested: Option<(u64, Option<PhysicalSize<u32>>)>,
}

fn progress_counters(scene: &PlayerPreview) -> Result<[u32; 4], String> {
    let SceneWorld::Native(native) = &scene.world;
    let memory = native
        .parts
        .level
        .initial_memory()
        .ok_or("current storage missing")?;
    let mut counters = [0; 4];
    for (value, address) in counters
        .iter_mut()
        .zip([0x84860, 0x84864, 0x84868, 0x8486C])
    {
        *value = memory
            .read_current_u32(address)
            .map_err(|e| e.to_string())?;
    }
    Ok(counters)
}

struct App {
    scene: PlayerPreview,
    input_recording: Option<InputRecording>,
    presentation: Option<Presentation>,
    presentation_options: Options,
    audio: super::audio::Output,
    last_step_at: Instant,
    last_alpha: Alpha,
    last_sample_at: Instant,
    focus_losses: u64,
    occlusions: u64,
    minimizations: u64,
    step_times: presentation_stats::Histogram,
    presentation_snap_next: bool,
    next_present_at: Option<Instant>,
    previous_present_at: Option<Instant>,
    sim_fps: hud::FrameRate,
    presentation_timings: Option<BufWriter<std::fs::File>>,
    render_times: presentation_stats::Histogram,
    present_intervals: presentation_stats::Histogram,
    presentation_stalls: u64,
    occluded: bool,
    minimized: bool,
    clut_rule: ClutRule,
    cue: PathBuf,
    frame: Framebuffer,
    gfx: Option<Gfx>,
    started: Instant,
    held: Held,
    joystick: joystick077::Joystick,
    cursor: Option<(f64, f64)>,
    intro_finished: bool,
    skipping_intro: bool,
    skip_frames: u64,
    skip_redraw_at: Option<Instant>,
    fps: hud::FrameRate,
    next_frame_at: Option<Instant>,
    frames: u64,
    dropped_frames: u64,
    renders: u64,
    step_render_max: Duration,
    last_render: Duration,
    last_step: Duration,
    upload_pending: bool,
    presents: u64,
    redraw: RedrawState,
    surface: SurfaceStats,
    halted: Option<String>,
    failure: Option<String>,
    exit_reason: Option<&'static str>,
    gpu_errors: Arc<Mutex<Vec<String>>>,
    resizes: Vec<(u64, u32, u32)>,
    smoke: Option<Smoke>,
}

/// Opens the window (or runs the smoke check when `smoke_output` is given).
pub fn run(
    cue: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
    smoke_output: Option<PathBuf>,
) -> Result<(), DesktopError> {
    run_presented(
        cue,
        clut_rule,
        player_render,
        effects,
        smoke_output,
        Options::default(),
    )
}

/// Open the same simulation with an explicit host presentation policy.
pub fn run_presented(
    cue: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
    smoke_output: Option<PathBuf>,
    options: Options,
) -> Result<(), DesktopError> {
    run_presented_with_recording(
        cue,
        clut_rule,
        player_render,
        effects,
        smoke_output,
        options,
        None,
    )
}

/// Open the window with optional replayable input recording.
pub fn run_presented_with_recording(
    cue: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
    smoke_output: Option<PathBuf>,
    options: Options,
    record_input: Option<PathBuf>,
) -> Result<(), DesktopError> {
    if options.start == crate::player_preview::checkpoint::Start::Loader {
        return loader079::run(
            cue,
            clut_rule,
            player_render,
            effects,
            smoke_output,
            options,
            record_input,
        );
    }
    run_app(build_app(
        cue,
        clut_rule,
        player_render,
        effects,
        smoke_output,
        options,
        record_input,
        None,
    )?)
}

#[allow(clippy::too_many_arguments)]
fn build_app(
    cue: &Path,
    clut_rule: ClutRule,
    player_render: PlayerRender,
    effects: EffectLayer,
    smoke_output: Option<PathBuf>,
    options: Options,
    record_input: Option<PathBuf>,
    loaded: Option<(PlayerPreview, super::audio::Output)>,
) -> Result<App, DesktopError> {
    let input_recording = record_input
        .map(|path| InputRecording::new(path, options.start))
        .transpose()
        .map_err(|error| DesktopError::Window(format!("input recording: {error}")))?;
    if options.interpolation && player_render != PlayerRender::Model {
        return Err(DesktopError::Window(
            "interpolation requires model render mode".into(),
        ));
    }
    if options.substeps != 1 || (options.max_fps.is_some() && !options.interpolation) {
        return Err(DesktopError::Window(
            "window policy requires interpolation for a cap and substeps1".into(),
        ));
    }
    if options.max_fps.is_some_and(|n| n == 0 || n > 1000) {
        return Err(DesktopError::Window("invalid presentation cap".into()));
    }
    if let Some(output) = &smoke_output {
        capture::ensure_absent(output).map_err(DesktopError::Capture)?;
    }
    let already_loaded = loaded.is_some();
    let (mut scene, audio) = match loaded {
        Some((scene, audio)) => (scene, Some(audio)),
        None => (
            PlayerPreview::load_start(cue, options.start)
                .map_err(|e| DesktopError::Window(format!("loading the scene: {e}")))?,
            None,
        ),
    };
    if options.start != crate::player_preview::checkpoint::Start::Courtyard {
        crate::player_preview::checkpoint::cache::prune_previous_engines();
    }
    let card_path = if already_loaded {
        scene.memory_card_path().map(Path::to_owned)
    } else {
        scene
            .configure_memory_card(&options.memory_card, smoke_output.is_none())
            .map_err(|e| DesktopError::Window(e.to_string()))?
    };
    eprintln!(
        "memory card slot 1: {}",
        card_path
            .as_ref()
            .map_or_else(|| "none".into(), |p| p.display().to_string())
    );
    scene.mode = player_render;
    scene.effects = effects;
    let started = Instant::now();
    let first = scene
        .render(clut_rule)
        .map_err(|e| DesktopError::Window(format!("drawing the first frame: {e}")))?;
    let first_render = started.elapsed();
    let mut smoke = match smoke_output {
        Some(output) => Some(Smoke {
            script: match std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() {
                Ok("menu071" | "boot076") => &MENU_SMOKE_SCRIPT,
                Ok("dialogue037") => &dialogue_smoke::SCRIPT,
                Ok("route-prefix038") => &route_prefix038::SCRIPT,
                Ok("held038") => &held038::SCRIPT,
                Ok("episode038") => &episode038::SCRIPT,
                Ok("minigame039") => &minigame039::SCRIPT,
                Ok("presentation040" | "presentation040-display") => &presentation040::SCRIPT,
                Ok("barrels041") => &barrels041::SCRIPT,
                Ok("sky042-after") => &sky042_after::SCRIPT,
                Ok("gate045") => &gate045::SCRIPT,
                Ok("lesson047") => &lesson047::SCRIPT,
                Ok("garden048") => &garden048::SCRIPT,
                Ok("duel049") => &duel049::SCRIPT,
                Ok("forest050") => &forest050::SCRIPT,
                Ok("ginny051") => &ginny051::SCRIPT,
                Ok("floo052") => &floo052::SCRIPT,
                Ok("willow053") => &willow053::SCRIPT,
                Ok("hogwarts054") => &hogwarts054::SCRIPT,
                Ok("library055") => &library055::SCRIPT,
                Ok("dada056") => &dada056::SCRIPT,
                Ok("quidditch059") => &quidditch059::SCRIPT,
                Ok("arthur046") => &arthur046::SCRIPT,
                Err(std::env::VarError::NotPresent) => {
                    if matches!(
                        scene.start_point(),
                        crate::player_preview::checkpoint::Start::Menu
                            | crate::player_preview::checkpoint::Start::Boot
                    ) {
                        &MENU_SMOKE_SCRIPT
                    } else {
                        &SMOKE_SCRIPT
                    }
                }
                _ => {
                    return Err(DesktopError::Window(
                        "unknown HP2_PLAYER_SMOKE_SCENARIO".into(),
                    ));
                }
            },
            dialogue: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("dialogue037"),
            route_prefix: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref()
                == Ok("route-prefix038"),
            held: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("held038"),
            episode: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("episode038"),
            minigame: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("minigame039"),
            presentation040: matches!(
                std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref(),
                Ok("presentation040" | "presentation040-display" | "barrels041" | "sky042-after")
            ),
            barrels: matches!(
                std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref(),
                Ok("barrels041" | "sky042-after")
            ),
            gate: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("gate045"),
            lesson: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("lesson047"),
            forest: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("forest050"),
            ginny: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("ginny051"),
            floo: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("floo052"),
            willow: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("willow053"),
            hogwarts: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("hogwarts054"),
            library: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("library055"),
            dada: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("dada056"),
            quidditch: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("quidditch059"),
            duel: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("duel049"),
            garden: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("garden048"),
            arthur: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref() == Ok("arthur046"),
            display040: std::env::var("HP2_PLAYER_SMOKE_SCENARIO").as_deref()
                == Ok("presentation040-display"),
            output: OutputDir::create(&output).map_err(DesktopError::Capture)?,
            phase: 0,
            phase_frames: 0,
            phase_started: false,
            pending: None,
            readbacks: Vec::new(),
            resize_requested: None,
        }),
        None => None,
    };
    let presentation = if options.interpolation {
        Some(Presentation::new(&scene).map_err(|e| DesktopError::Window(e.to_string()))?)
    } else {
        None
    };
    let presentation_timings = if options.interpolation {
        smoke
            .as_mut()
            .map(|s| {
                s.output
                    .stream("presentation-timings.jsonl")
                    .map(BufWriter::new)
            })
            .transpose()
            .map_err(DesktopError::Capture)?
    } else {
        None
    };
    let intro_finished =
        opening_complete(&scene).map_err(|e| DesktopError::Window(e.to_string()))?;
    let app = App {
        scene,
        input_recording,
        presentation,
        presentation_options: options.clone(),
        audio: audio.unwrap_or_else(|| super::audio::Output::open(options.audio)),
        last_step_at: Instant::now(),
        last_alpha: Alpha::CURRENT,
        last_sample_at: Instant::now(),
        focus_losses: 0,
        occlusions: 0,
        minimizations: 0,
        step_times: presentation_stats::Histogram::default(),
        presentation_snap_next: false,
        next_present_at: None,
        previous_present_at: None,
        sim_fps: hud::FrameRate::default(),
        presentation_timings,
        render_times: presentation_stats::Histogram::default(),
        present_intervals: presentation_stats::Histogram::default(),
        presentation_stalls: 0,
        occluded: false,
        minimized: false,
        clut_rule,
        cue: cue.to_path_buf(),
        frame: first,
        gfx: None,
        started,
        held: Held::default(),
        joystick: joystick077::Joystick::open(),
        cursor: None,
        intro_finished,
        skipping_intro: false,
        skip_frames: 0,
        skip_redraw_at: None,
        fps: hud::FrameRate::default(),
        next_frame_at: None,
        frames: 0,
        dropped_frames: 0,
        renders: 1,
        step_render_max: first_render,
        last_render: first_render,
        last_step: Duration::ZERO,
        upload_pending: true,
        presents: 0,
        redraw: RedrawState::default(),
        surface: SurfaceStats::default(),
        halted: None,
        failure: None,
        exit_reason: None,
        gpu_errors: Arc::new(Mutex::new(Vec::new())),
        resizes: Vec::new(),
        smoke,
    };
    Ok(app)
}
fn run_app(mut app: App) -> Result<(), DesktopError> {
    let event_loop = EventLoop::new()
        .map_err(|error| DesktopError::Window(format!("cannot connect to a display: {error}")))?;
    let result = event_loop.run_app(&mut app);
    app.save_input_recording();
    result.map_err(|error| DesktopError::Window(format!("event loop: {error}")))?;
    if let Some(stream) = &mut app.presentation_timings {
        stream
            .flush()
            .map_err(|e| DesktopError::Window(e.to_string()))?;
        stream
            .get_ref()
            .sync_all()
            .map_err(|e| DesktopError::Window(e.to_string()))?;
    }
    app.finish()
}

fn player_text(p: &PlayerState) -> String {
    format!(
        "position {:?}, yaw {:#x}, floor {} (element {}, face {}), contacts {:#06x}, wall angle {}",
        p.position,
        p.yaw,
        p.floor_height,
        p.floor_element,
        p.floor_face,
        p.contact_flags,
        p.wall_angle
    )
}

/// The original camera returns to follow mode when VM global12 is zero (`7976C..79798`).
/// The player's ordinary input gate also requires local12=1000 and global39=0
/// (`65AC4..65ADC`). This is a live-state boundary, not an absolute frame target.
/// Every prepared start is already past this Burrow opening, including book scenes without
/// a player actor. Only the courtyard start needs the live opening gate.
fn opening_complete(scene: &PlayerPreview) -> Result<bool, hp2_potter_actors::ActorError> {
    if scene.start_point() != crate::player_preview::checkpoint::Start::Courtyard {
        return Ok(true);
    }
    let world = &scene.world;
    let actor = world.actor_of(world.player).ok_or_else(|| {
        hp2_potter_actors::ActorError::Range("opening player has no native actor".into())
    })?;
    Ok(world.global(12)?.is_zero()
        && world
            .local(actor, 12)?
            .int("opening player control state")?
            == 0x1000
        && world.global(39)?.is_zero())
}

impl App {
    fn title(&self) -> String {
        format!("hp2-native — {}", self.scene.start_point().name())
    }

    fn save_input_recording(&mut self) {
        if let Some(recording) = &mut self.input_recording
            && let Err(error) = recording.save()
        {
            eprintln!("hp2-native: saving input recording: {error}");
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, message: String) {
        self.save_input_recording();
        if self.failure.is_none() {
            self.failure = Some(message);
        }
        event_loop.exit();
    }

    fn take_gpu_errors(&self) -> Vec<String> {
        self.gpu_errors
            .lock()
            .map(|mut errors| std::mem::take(&mut *errors))
            .unwrap_or_else(|_| vec!["GPU error log poisoned".to_owned()])
    }

    fn paint(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let at = Instant::now();
        let alpha = if self.presentation.is_none() || self.skipping_intro || self.halted.is_some() {
            Alpha::CURRENT
        } else {
            Alpha::from_elapsed(at.saturating_duration_since(self.last_step_at), FRAME)
        };
        let result = match &self.presentation {
            Some(pair) if !self.skipping_intro && self.halted.is_none() => {
                pair.render(&self.scene, alpha, self.clut_rule)
            }
            _ => self.scene.render(self.clut_rule),
        };
        match result {
            Ok(frame) => {
                self.last_render = at.elapsed();
                self.render_times.record(self.last_render);
                self.renders += 1;
                self.frame = frame;
                self.last_alpha = alpha;
                self.last_sample_at = at;
                self.upload_pending = true;
                true
            }
            Err(e) => {
                if let Some(recording) = &mut self.input_recording {
                    recording.finish_on_draw_error();
                }
                self.fail(event_loop, format!("drawing the frame: {e}"));
                false
            }
        }
    }
    fn render(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if !self.paint(event_loop) {
            return false;
        }
        self.redraw.request(self.gfx.as_ref(), Instant::now());
        true
    }

    /// One game frame with `pad`; a slice error halts the simulation (smoke: fails).
    fn step(&mut self, event_loop: &ActiveEventLoop, pad: Pad) -> bool {
        let at = Instant::now();
        let was_skipping = self.skipping_intro;
        let result = self.scene.step_plain(pad, DEFAULT_VSYNCS_PER_FRAME);
        if let Some(recording) = &mut self.input_recording {
            recording.step(pad);
            if result.is_err() {
                recording.finish();
            }
        }
        let result = result.and_then(|report| {
            if !self.intro_finished && opening_complete(&self.scene)? {
                self.intro_finished = true;
                if self.skipping_intro {
                    self.fps = hud::FrameRate::default();
                    eprintln!(
                        "hp2-native: opening skipped at game frame {}",
                        self.scene.frames
                    );
                }
                self.skipping_intro = false;
            }
            Ok(report)
        });
        match result {
            Ok(report) => {
                let pcm = self.scene.take_audio();
                let _ = self.scene.take_audio_key_ons();
                if !was_skipping {
                    self.audio.push(&pcm);
                }
                if let Some(pair) = &mut self.presentation {
                    let result = if was_skipping || self.presentation_snap_next {
                        pair.snap(&self.scene)
                    } else {
                        pair.advance(&self.scene, &report)
                    };
                    if let Err(e) = result {
                        self.fail(event_loop, format!("presentation snapshot: {e}"));
                        return false;
                    }
                }
                self.presentation_snap_next = false;
                self.last_step_at = Instant::now();
                self.sim_fps.presented(self.last_step_at);
                self.frames += 1;
                self.last_step = at.elapsed();
                self.step_times.record(self.last_step);
                self.step_render_max = self.step_render_max.max(self.last_step);
                true
            }
            Err(error) => {
                self.skipping_intro = false;
                let message = format!("frame {}: {error}", self.scene.frames);
                eprintln!("hp2-native: the simulation stopped: {message}");
                self.save_input_recording();
                if self.smoke.is_some() {
                    self.fail(event_loop, message);
                } else {
                    self.halted = Some(message);
                    self.next_frame_at = None;
                }
                false
            }
        }
    }

    fn reset(&mut self) {
        self.audio.clear();
        self.skipping_intro = false;
        match self.scene.reset() {
            Ok(()) => {
                if let Some(recording) = &mut self.input_recording {
                    recording.reset();
                }
                self.save_input_recording();
                self.halted = None;
                if let Some(pair) = &mut self.presentation
                    && let Err(e) = pair.snap(&self.scene)
                {
                    self.halted = Some(e.to_string());
                }
                self.last_step_at = Instant::now();
                self.last_step = Duration::ZERO;
                self.presentation_snap_next = true;
                self.sim_fps = hud::FrameRate::default();
                self.held = Held::default();
                self.intro_finished = match opening_complete(&self.scene) {
                    Ok(complete) => complete,
                    Err(error) => {
                        self.halted = Some(error.to_string());
                        return;
                    }
                };
                self.skip_frames = 0;
                self.fps = hud::FrameRate::default();
                eprintln!("hp2-native: scene reset");
            }
            Err(error) => {
                eprintln!("hp2-native: reset failed: {error}");
                self.halted = Some(error.to_string());
            }
        }
    }

    fn skip_intro(&mut self) {
        if self.intro_finished || self.skipping_intro || self.halted.is_some() {
            return;
        }
        self.held = Held::default();
        self.audio.clear();
        self.skipping_intro = true;
        self.skip_frames = 0;
        self.skip_redraw_at = Some(Instant::now());
        self.next_frame_at = Some(Instant::now());
        eprintln!("hp2-native: fast-forwarding the opening on the current native world");
    }

    fn fast_forward_intro(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let started = Instant::now();
        for _ in 0..SKIP_BATCH {
            if !self.step(event_loop, NONE) {
                return true;
            }
            self.skip_frames += 1;
            if !self.skipping_intro {
                self.next_frame_at = Some(Instant::now() + FRAME);
                return true;
            }
            if self.skip_frames >= SKIP_LIMIT {
                self.skipping_intro = false;
                self.halted = Some(format!(
                    "opening did not return controls within {SKIP_LIMIT} accelerated frames"
                ));
                self.next_frame_at = None;
                self.save_input_recording();
                eprintln!(
                    "hp2-native: {}",
                    self.halted.as_deref().unwrap_or("opening halted")
                );
                return true;
            }
            if started.elapsed() >= SKIP_BUDGET {
                break;
            }
        }
        let now = Instant::now();
        self.next_frame_at = Some(now);
        // Show live accelerated camera/actor motion instead of freezing the old picture.
        let redraw = self.skip_redraw_at.is_none_or(|at| now >= at);
        if redraw {
            self.skip_redraw_at = Some(now + SKIP_REDRAW);
        }
        redraw
    }

    fn smoke_frame_pad(&mut self) -> Option<Pad> {
        let smoke = self.smoke.as_mut()?;
        let phase = smoke.script.get(smoke.phase)?;
        if smoke.phase_frames < phase.frames {
            smoke.phase_frames += 1;
            return Some(phase.pad);
        }
        None
    }

    /// Runs the frames that are due; returns whether the state changed.
    fn run_frames(&mut self, event_loop: &ActiveEventLoop, now: Instant) -> bool {
        if self.skipping_intro {
            return self.fast_forward_intro(event_loop);
        }
        let Some(mut next) = self.next_frame_at else {
            return false;
        };
        let mut changed = false;
        let mut ran = 0;
        while now >= next && ran < MAX_CATCH_UP && self.halted.is_none() {
            let pad = if self.smoke.is_some() {
                let Some(pad) = self.smoke_frame_pad() else {
                    break;
                };
                pad
            } else {
                self.joystick.merge(self.held.pad())
            };
            if !self.step(event_loop, pad) {
                return changed;
            }
            changed = true;
            next += FRAME;
            ran += 1;
        }
        if now >= next && self.smoke.as_ref().is_none_or(|s| s.presentation040) {
            let behind = now.saturating_duration_since(next).as_nanos() / FRAME.as_nanos().max(1);
            self.dropped_frames += u64::try_from(behind).unwrap_or(u64::MAX).saturating_add(1);
            next = now + FRAME;
            if let Some(pair) = &mut self.presentation
                && let Err(e) = pair.snap(&self.scene)
            {
                self.fail(event_loop, e.to_string());
            }
            self.last_step_at = Instant::now();
        }
        if self.halted.is_none() {
            self.next_frame_at = Some(next);
        }
        changed
    }

    fn advance_smoke(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(smoke) = self.smoke.as_mut() else {
            return false;
        };
        if smoke.pending.is_some() {
            return false;
        }
        let Some(phase) = smoke.script.get(smoke.phase) else {
            self.exit_reason = Some("smoke script done");
            event_loop.exit();
            return false;
        };
        let mut changed = false;
        if !smoke.phase_started {
            smoke.phase_started = true;
            let reset = phase.reset;
            let skip = phase.skip_intro;
            if reset {
                self.reset();
                changed = true;
            }
            if skip {
                self.skip_intro();
            }
        }
        let Some(smoke) = self.smoke.as_mut() else {
            return changed;
        };
        if self.skipping_intro {
            return changed;
        }
        if smoke.phase_frames >= phase.frames {
            smoke.pending = Some(phase.label);
            self.redraw.request(self.gfx.as_ref(), Instant::now());
        }
        changed
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let redraw_started = Instant::now();
        self.redraw.events = self.redraw.events.saturating_add(1);
        if self.presentation.is_some()
            && self.presentation_options.max_fps.is_some()
            && self.next_present_at.is_some_and(|at| redraw_started < at)
        {
            self.redraw.retry_at = None;
            return;
        }
        if self.presentation.is_some()
            && self.halted.is_none()
            && !self.skipping_intro
            && !self.paint(event_loop)
        {
            return;
        }
        let window_title = self.title();
        let Some(gfx) = self.gfx.as_mut() else {
            return;
        };
        if let Some(smoke) = &self.smoke {
            println!(
                "smoke: redraw {} (frame {}, phase {}, pending {:?}): acquiring surface",
                self.redraw.events, self.frames, smoke.phase, smoke.pending
            );
        }
        if self.upload_pending {
            if self.smoke.is_some() {
                gfx.presenter.upload(&self.frame);
            } else {
                let shown = hud::compose(
                    &self.frame,
                    self.fps.value,
                    self.sim_fps.value,
                    !self.intro_finished && self.halted.is_none(),
                    self.skipping_intro,
                );
                gfx.presenter.upload(&shown);
            }
            gfx.window.set_title(&window_title);
            self.upload_pending = false;
        }
        let (frame, suboptimal) = match gfx.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => {
                self.surface.success += 1;
                (frame, false)
            }
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.surface.suboptimal += 1;
                (frame, true)
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                self.surface.timeout += 1;
                if self.smoke.is_some() && self.surface.timeout == 1 {
                    eprintln!("smoke: surface acquisition timed out; a redraw retry is scheduled");
                }
                self.redraw.defer(Instant::now());
                return;
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                self.surface.occluded += 1;
                if self.smoke.is_some() && self.surface.occluded == 1 {
                    eprintln!("smoke: surface is occluded; a redraw retry is scheduled");
                }
                self.redraw.defer(Instant::now());
                return;
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface.outdated += 1;
                let size = gfx.window.inner_size();
                gfx.resize(size);
                self.redraw.request(Some(gfx), Instant::now());
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.lost += 1;
                let size = gfx.window.inner_size();
                gfx.resize(size);
                self.redraw.request(Some(gfx), Instant::now());
                return;
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                self.surface.validation += 1;
                let errors = self.take_gpu_errors();
                self.fail(event_loop, format!("surface validation error: {errors:?}"));
                return;
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(gfx.info.choice.render_format),
            ..Default::default()
        });
        let viewport = letterbox(gfx.config.width, gfx.config.height);
        let mut encoder =
            gfx.presenter
                .device()
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("hp2-native player preview present"),
                });
        if let Some(viewport) = viewport {
            gfx.presenter
                .draw(&mut encoder, &view, gfx.info.choice.render_format, viewport);
        }
        gfx.presenter.queue().submit([encoder.finish()]);
        gfx.window.pre_present_notify();
        gfx.presenter.queue().present(frame);
        if suboptimal {
            let size = gfx.window.inner_size();
            gfx.resize(size);
        }
        self.presents += 1;
        let presented = Instant::now();
        self.fps.presented(presented);
        if let Some(previous) = self.previous_present_at {
            let interval = presented.saturating_duration_since(previous);
            self.present_intervals.record(interval);
            if interval > Duration::from_millis(100) {
                self.presentation_stalls += 1;
            }
        }
        self.previous_present_at = Some(presented);
        self.next_present_at = Some(
            redraw_started
                + self
                    .presentation_options
                    .max_fps
                    .map_or(Duration::ZERO, |n| {
                        Duration::from_nanos(1_000_000_000 / u64::from(n))
                    }),
        );
        if let Some(timings) = &mut self.presentation_timings {
            let (n, d) = self.last_alpha.ratio();
            let row = Json::obj([
                ("present", self.presents.into()),
                ("simulation_frame", self.scene.frames.into()),
                ("frames_run", self.frames.into()),
                ("start", self.scene.start_point().name().into()),
                (
                    "host_ns",
                    (presented.saturating_duration_since(self.started).as_nanos() as u64).into(),
                ),
                (
                    "render_ns",
                    (self.last_render.as_nanos().min(u128::from(u64::MAX)) as u64).into(),
                ),
                (
                    "last_step_ns",
                    (self.last_step.as_nanos().min(u128::from(u64::MAX)) as u64).into(),
                ),
                (
                    "sampled_ns",
                    (self
                        .last_sample_at
                        .saturating_duration_since(self.started)
                        .as_nanos() as u64)
                        .into(),
                ),
                (
                    "simulation_completed_ns",
                    (self
                        .last_step_at
                        .saturating_duration_since(self.started)
                        .as_nanos() as u64)
                        .into(),
                ),
                ("skipping_intro", self.skipping_intro.into()),
                ("wad", self.scene.level.world.name.as_str().into()),
                ("alpha_numerator", n.into()),
                ("alpha_denominator", d.into()),
                (
                    "snapshots",
                    self.presentation
                        .as_ref()
                        .map_or(0, Presentation::snapshot_count)
                        .into(),
                ),
            ]);
            if let Err(e) = writeln!(timings, "{}", row.to_compact()) {
                self.fail(event_loop, e.to_string());
                return;
            }
        }
        self.redraw.presented();
        if self.presents == 1 {
            let adapter = &gfx.info.adapter;
            eprintln!(
                "hp2-native: window open ({:?}, {}); native Burrow startup: \
                 arrows or W/A/S/D hold the pad directions, Left Shift holds R1 (aim), Space holds CROSS, Q holds CIRCLE (special jinx), E holds TRIANGLE (drop), F holds SQUARE (talk/advance on release), Enter holds START (pause), the Skip Intro button skips the opening, R resets, P prints the player state, \
                 Escape or closing the window quits",
                adapter.backend, adapter.name
            );
        }
        if let Some(smoke) = self.smoke.as_mut()
            && let Some(label) = smoke.pending.take()
        {
            let scene = &self.scene;
            println!("smoke: reading back {label}");
            let result = gfx.presenter.read_back().and_then(|readback| {
                let expected = self.frame.rgba8_bytes();
                let first_mismatch = if readback.len() == expected.len() {
                    readback.iter().zip(&expected).position(|(a, b)| a != b)
                } else {
                    Some(readback.len().min(expected.len()))
                };
                let at = scene.frames;
                let file = format!("gpu-readback-{label}-frame-{at:04}.rgba8.bin");
                smoke
                    .output
                    .write(&file, &readback)
                    .map_err(|error| error.to_string())?;
                let rgb5 = self.frame.rgb5_le_bytes();
                smoke
                    .output
                    .write(
                        &format!("uploaded-{label}-frame-{at:04}.rgb5-le.bin"),
                        &rgb5,
                    )
                    .map_err(|error| error.to_string())?;
                let player = scene.diagnostic_player().map_err(|e| e.to_string())?;
                let effects = if player.is_some()
                    && scene.mode == PlayerRender::Model
                    && scene.effects == EffectLayer::On
                {
                    effect_draw_json(&scene.effect_draw().map_err(|e| e.to_string())?)
                } else {
                    Json::Null
                };
                println!(
                    "smoke: {label} (frame {at}, player {}): GPU readback equals CPU RGBA8: {}",
                    player
                        .as_ref()
                        .map_or_else(|| "frontend".to_owned(), player_text),
                    first_mismatch.is_none()
                );
                smoke.readbacks.push(Readback {
                    label,
                    frame: at,
                    player,
                    camera: camera_json(&scene.camera),
                    dialogue: scene.dialogue_state_json().map_err(|e| e.to_string())?,
                    rgb5_sha256: sha256_hex(&rgb5),
                    file,
                    bytes: readback.len(),
                    first_mismatch,
                    world_light_active: scene.world_light_active(),
                    effects,
                    room: scene.room_state_json().map_err(|e| e.to_string())?,
                    counters: progress_counters(scene)?,
                    chest: scene.attic_chest_position().map_err(|e| e.to_string())?,
                    snapshots: self
                        .presentation
                        .as_ref()
                        .map_or(0, Presentation::snapshot_count),
                    presented_camera: match &self.presentation {
                        Some(pair) => camera_json(
                            &pair
                                .camera(scene, self.last_alpha)
                                .map_err(|e| e.to_string())?,
                        ),
                        None => camera_json(&scene.camera),
                    },
                    current_sha256: sha256_hex(
                        &scene
                            .render(self.clut_rule)
                            .map_err(|e| e.to_string())?
                            .rgb5_le_bytes(),
                    ),
                    alpha: {
                        let (n, d) = self.last_alpha.ratio();
                        Json::obj([("numerator", n.into()), ("denominator", d.into())])
                    },
                });
                if !smoke.display040 && smoke.script.get(smoke.phase).is_some_and(|p| p.resize) {
                    let immediate = gfx.window.request_inner_size(SMOKE_RESIZE_TO);
                    if immediate_resize_applied(immediate) {
                        gfx.resize(SMOKE_RESIZE_TO);
                        println!("smoke: applied immediate surface resize to {SMOKE_RESIZE_TO:?}");
                    } else {
                        println!("smoke: resize is deferred (current size {immediate:?})");
                    }
                    smoke.resize_requested = Some((at, immediate));
                    println!("smoke: requested resize to {SMOKE_RESIZE_TO:?}");
                }
                smoke.phase += 1;
                smoke.phase_frames = 0;
                smoke.phase_started = false;
                Ok(())
            });
            if let Err(message) = result {
                self.fail(event_loop, message);
                return;
            }
        }
        let errors = self.take_gpu_errors();
        if !errors.is_empty() {
            self.fail(event_loop, format!("GPU errors: {errors:?}"));
        }
    }

    fn key(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent) {
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        let pressed = event.state == ElementState::Pressed;
        if self.skipping_intro && !matches!(code, KeyCode::KeyR | KeyCode::KeyP) {
            return;
        }
        if !event.repeat && self.held.set(code, pressed) {
            if self.next_frame_at.is_none() && self.halted.is_none() {
                self.next_frame_at = Some(Instant::now());
            }
            return;
        }
        if !pressed || event.repeat {
            return;
        }
        match code {
            KeyCode::KeyR => {
                self.reset();
                self.next_frame_at = Some(Instant::now());
                self.render(event_loop);
            }
            KeyCode::KeyP => match self.scene.player() {
                Ok(p) => println!("frame {}: {}", self.scene.frames, player_text(&p)),
                Err(e) => println!("player state: {e}"),
            },
            _ => {}
        }
    }

    fn finish(mut self) -> Result<(), DesktopError> {
        let failure = self.failure.take();
        let Some(mut smoke) = self.smoke.take() else {
            if let Some(message) = failure {
                return Err(DesktopError::Window(message));
            }
            if let Some(message) = self.halted.take() {
                return Err(DesktopError::Simulation(message));
            }
            eprintln!(
                "hp2-native: closed ({}); {} frames since the last reset",
                self.exit_reason.unwrap_or("event loop ended"),
                self.scene.frames
            );
            return Ok(());
        };
        let readbacks_equal = smoke.readbacks.len() == smoke.script.len()
            && smoke
                .readbacks
                .iter()
                .all(|r| r.first_mismatch.is_none() && r.bytes == RGBA8_BYTES);
        let get = |label: &str| smoke.readbacks.iter().find(|r| r.label == label);
        let pair = |a: &str, b: &str| get(a).zip(get(b));
        let positions_differ = |a: &Readback, b: &Readback| {
            a.player
                .as_ref()
                .zip(b.player.as_ref())
                .is_some_and(|(a, b)| a.position != b.position)
        };
        let positions_equal = |a: &Readback, b: &Readback| {
            a.player
                .as_ref()
                .zip(b.player.as_ref())
                .is_some_and(|(a, b)| a.position == b.position)
        };
        // RIGHT turns and moves the player; after the release it stops (no movement over the "still"
        // frames); UP turns and moves it again; the reset returns to the start.
        let turned_and_moved = |a: &str, b: &str| {
            pair(a, b).is_some_and(|(x, y)| {
                x.player
                    .as_ref()
                    .zip(y.player.as_ref())
                    .is_some_and(|(x, y)| x.yaw != y.yaw && x.position != y.position)
            })
        };
        let right_turns = turned_and_moved("controls", "right");
        let release_stops = pair("release", "still").is_some_and(|(x, y)| positions_equal(x, y));
        let up_moves = turned_and_moved("still", "up");
        let phases_change_frame = [("controls", "right"), ("still", "up"), ("up", "reset")]
            .iter()
            .all(|(a, b)| pair(a, b).is_some_and(|(x, y)| x.rgb5_sha256 != y.rgb5_sha256));
        let reset_equals_start = match (get("start"), get("reset")) {
            (Some(s), Some(r)) => s.rgb5_sha256 == r.rgb5_sha256 && s.player == r.player,
            _ => false,
        };
        let active_light = get("spell-impact").is_some_and(|r| r.world_light_active);
        let clear_after_reset = get("reset").is_some_and(|r| !r.world_light_active);
        let resize_applied = smoke.resize_requested.is_some()
            && self.gfx.as_ref().is_some_and(|gfx| {
                gfx.config.width == SMOKE_RESIZE_TO.width
                    && gfx.config.height == SMOKE_RESIZE_TO.height
            });
        let gpu = self.gfx.as_ref().map(|gfx| &gfx.info);
        let mut pairs: Vec<(String, Json)> = vec![
            (
                "schema".to_owned(),
                "hp2.native.player-preview-window-smoke/3".into(),
            ),
            ("tool".to_owned(), self.scene.tool_metadata("smoke")),
        ];
        pairs.extend(self.scene.level.manifest_sections(&self.cue));
        pairs.push(("startup".to_owned(), self.scene.startup_metadata()));
        pairs.push((
            "clut_rule".to_owned(),
            clut_rule_name(self.clut_rule).into(),
        ));
        pairs.push(("player_render".to_owned(), self.scene.mode.name().into()));
        pairs.push(("start".to_owned(), self.scene.start_point().name().into()));
        pairs.push(("effect_layer".to_owned(), effect_layer_json(&self.scene)));
        pairs.push(("frame_format".to_owned(), frame_format_json()));
        pairs.push(("gpu".to_owned(), gpu_json(gpu)));
        pairs.push((
            "script".to_owned(),
            Json::obj([
                (
                    "phases",
                    Json::Arr(
                        smoke.script
                            .iter()
                            .map(|p| {
                                Json::obj([
                                    ("label", p.label.into()),
                                    ("reset_first", p.reset.into()),
                                    ("skip_intro_first", p.skip_intro.into()),
                                    ("pad", format!("{:04x}", p.pad.buttons()).into()),
                                    ("frames", p.frames.into()),
                                    ("resize_after_readback", p.resize.into()),
                                ])
                            })
                            .collect(),
                    ),
                ),
                ("vsyncs_per_frame", DEFAULT_VSYNCS_PER_FRAME.into()),
                (
                    "note",
                    "pad halfwords injected by the program per game frame; the keyboard is not read \
                     in the smoke. The same pads through --headless give the same states."
                        .into(),
                ),
            ]),
        ));
        pairs.push((
            "readbacks".to_owned(),
            Json::Arr(
                smoke
                    .readbacks
                    .iter()
                    .map(|r| {
                        Json::obj([
                            ("label", r.label.into()),
                            ("frame", r.frame.into()),
                            ("player", r.player.as_ref().map_or(Json::Null, player_json)),
                            ("camera", r.camera.clone()),
                            ("dialogue", r.dialogue.clone()),
                            ("room", r.room.clone()),
                            (
                                "current_counters",
                                Json::Arr(r.counters.map(Json::from).to_vec()),
                            ),
                            ("frame_rgb5_le_sha256", r.rgb5_sha256.as_str().into()),
                            ("readback_file", r.file.as_str().into()),
                            ("bytes", r.bytes.into()),
                            ("equals_cpu_rgba8", r.first_mismatch.is_none().into()),
                            ("world_light_active", r.world_light_active.into()),
                            ("first_mismatch_byte", r.first_mismatch.into()),
                            ("effect_draw", r.effects.clone()),
                            ("presentation_alpha", r.alpha.clone()),
                            ("presentation_snapshots", r.snapshots.into()),
                            ("presented_camera", r.presented_camera.clone()),
                            (
                                "current_frame_rgb5_le_sha256",
                                r.current_sha256.as_str().into(),
                            ),
                        ])
                    })
                    .collect(),
            ),
        ));
        pairs.push((
            "window".to_owned(),
            Json::obj([
                ("title", self.title().into()),
                ("present_count", self.presents.into()),
                ("simulation_step_times", self.step_times.json()),
                ("focus_losses", self.focus_losses.into()),
                ("occlusions", self.occlusions.into()),
                ("minimizations", self.minimizations.into()),
                ("redraw_requests", self.redraw.requests.into()),
                ("redraw_events", self.redraw.events.into()),
                (
                    "redraw_retry_pending",
                    self.redraw.retry_at.is_some().into(),
                ),
                (
                    "surface_acquires",
                    Json::obj([
                        ("success", self.surface.success.into()),
                        ("suboptimal", self.surface.suboptimal.into()),
                        ("timeout", self.surface.timeout.into()),
                        ("occluded", self.surface.occluded.into()),
                        ("outdated", self.surface.outdated.into()),
                        ("lost", self.surface.lost.into()),
                        ("validation", self.surface.validation.into()),
                    ]),
                ),
                ("frames_run", self.frames.into()),
                ("host_frames_dropped", self.dropped_frames.into()),
                ("cpu_renders", self.renders.into()),
                (
                    "frame_interpolation",
                    self.presentation_options.interpolation.into(),
                ),
                ("max_fps", self.presentation_options.max_fps.into()),
                ("render_times", self.render_times.json()),
                ("present_intervals", self.present_intervals.json()),
                (
                    "presentation_stalls_over100ms",
                    self.presentation_stalls.into(),
                ),
                (
                    "retained_snapshots",
                    self.presentation
                        .as_ref()
                        .map_or(0, Presentation::snapshot_count)
                        .into(),
                ),
                (
                    "monitor_refresh_millihertz",
                    self.gfx
                        .as_ref()
                        .and_then(|g| g.window.current_monitor())
                        .and_then(|m| m.refresh_rate_millihertz())
                        .into(),
                ),
                (
                    "slowest_step_ms",
                    Json::F64(self.step_render_max.as_secs_f64() * 1000.0),
                ),
                (
                    "smoke_resize_request",
                    smoke
                        .resize_requested
                        .map_or(Json::Null, |(frame, immediate)| {
                            Json::obj([
                                ("after_frame", frame.into()),
                                ("width", SMOKE_RESIZE_TO.width.into()),
                                ("height", SMOKE_RESIZE_TO.height.into()),
                                (
                                    "applied_immediately",
                                    immediate_resize_applied(immediate).into(),
                                ),
                            ])
                        }),
                ),
                (
                    "final_surface_size",
                    self.gfx.as_ref().map_or(Json::Null, |gfx| {
                        Json::Arr(vec![gfx.config.width.into(), gfx.config.height.into()])
                    }),
                ),
                (
                    "resized_events",
                    Json::Arr(
                        self.resizes
                            .iter()
                            .map(|(frame, w, h)| {
                                Json::obj([
                                    ("frame", (*frame).into()),
                                    ("width", (*w).into()),
                                    ("height", (*h).into()),
                                ])
                            })
                            .collect(),
                    ),
                ),
                (
                    "elapsed_ms",
                    Json::F64(self.started.elapsed().as_secs_f64() * 1000.0),
                ),
                ("exit_reason", self.exit_reason.into()),
            ]),
        ));
        let script_done = smoke.phase >= smoke.script.len();
        let dialogue_complete = pair("before-move", "after-move")
            .is_some_and(|(a, b)| positions_differ(a, b))
            && pair("mother-first", "replay-mother-first")
                .is_some_and(|(a, b)| a.dialogue == b.dialogue && a.rgb5_sha256 == b.rgb5_sha256)
            && ["reset-after", "reset-mid"].iter().all(|label| {
                pair("start", label).is_some_and(|(a, b)| {
                    a.rgb5_sha256 == b.rgb5_sha256 && a.dialogue == b.dialogue
                })
            });
        let legacy_passed = failure.is_none()
            && readbacks_equal
            && phases_change_frame
            && right_turns
            && release_stops
            && up_moves
            && reset_equals_start
            && active_light
            && clear_after_reset
            && resize_applied
            && script_done;
        // This finite prefix ends before the unsupported room handoff. It verifies the visible
        // climb/jump/roof and GPU presentation, never completion of the038 episode.
        let route_prefix_complete = get("low-crate")
            .is_some_and(|r| r.player.as_ref().is_some_and(|p| p.position[1] == 3303))
            && get("high-crate")
                .is_some_and(|r| r.player.as_ref().is_some_and(|p| p.position[1] >= 4128))
            && get("airborne").is_some_and(|r| {
                r.player
                    .as_ref()
                    .is_some_and(|p| p.position[0] > 26000 && p.position[1] - p.floor_height > 1000)
            })
            && get("roof").is_some_and(|r| {
                r.player
                    .as_ref()
                    .is_some_and(|p| p.position[0] > 29000 && p.contact_flags & 1 != 0)
            })
            && pair("start", "window-prefix-end")
                .is_some_and(|(a, b)| b.frame.checked_sub(a.frame) == Some(6253))
            && reset_equals_start;
        let held_presented = pair("ready", "held-220")
            .is_some_and(|(a, b)| b.frame.checked_sub(a.frame) == Some(220))
            && pair("release", "recast-held-250")
                .is_some_and(|(a, b)| b.frame.checked_sub(a.frame) == Some(250))
            && pair("moving-cast-start", "moving-held")
                .is_some_and(|(a, b)| positions_differ(a, b))
            && pair("start", "reset-after-held")
                .is_some_and(|(a, b)| a.rgb5_sha256 == b.rgb5_sha256 && a.player == b.player)
            && pair("held-220", "replay-hold")
                .is_some_and(|(a, b)| a.rgb5_sha256 == b.rgb5_sha256 && a.player == b.player)
            && reset_equals_start;
        let episode_complete = route_prefix_complete
            && pair("chest-center", "chest-right")
                .is_some_and(|(a, b)| a.chest.zip(b.chest).is_some_and(|(x, y)| y[0] > x[0]))
            && pair("chest-center", "chest-left")
                .is_some_and(|(a, b)| a.chest.zip(b.chest).is_some_and(|(x, y)| y[0] < x[0]))
            && pair("attic-page44", "replay-attic-page44").is_some_and(|(a, b)| {
                a.room == b.room && a.dialogue == b.dialogue && a.rgb5_sha256 == b.rgb5_sha256
            })
            && pair("chest-right", "replay-chest-right")
                .is_some_and(|(a, b)| a.room == b.room && a.rgb5_sha256 == b.rgb5_sha256)
            && pair("chest-left", "replay-chest-left")
                .is_some_and(|(a, b)| a.room == b.room && a.rgb5_sha256 == b.rgb5_sha256);
        let minigame_presented = [
            "round-failed",
            "retry-intro",
            "retry-ready",
            "success-reaction",
            "replay-success-page45",
            "replay-success-page47",
        ]
        .into_iter()
        .all(|label| get(label).is_some_and(|r| r.chest.is_some()))
            && ["returned", "replay-returned"].into_iter().all(|label| {
                get(label).is_some_and(|r| {
                    r.chest.is_none() && r.room.get("wad") == Some(&Json::str("T1L2M001.WAD"))
                })
            })
            && [
                ("post-input-before", "post-input-after"),
                ("replay-post-input-before", "replay-post-input-after"),
            ]
            .into_iter()
            .all(|(a, b)| pair(a, b).is_some_and(|(a, b)| positions_differ(a, b)))
            && pair("start", "reset-after-replay")
                .is_some_and(|(a, b)| a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256);
        let presentation_complete = [
            "attic-entry",
            "round-failed",
            "retry-intro",
            "retry-ready",
            "success",
            "returned",
            "barrels",
        ]
        .iter()
        .all(|label| get(label).is_some())
            && pair("barrel-control-before", "barrel-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && a.room.get("wad") == Some(&Json::str("T1L2M001.WAD"))
                    && a.room == b.room
            })
            && ["reset-after-barrels", "reset-after-skip"]
                .iter()
                .all(|label| {
                    pair("start", label).is_some_and(|(a, b)| {
                        a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256
                    })
                });
        let barrels_complete = get("lesson-success-text").is_some()
            && pair("post-input-before", "post-input-after")
                .is_some_and(|(a, b)| positions_differ(a, b))
            && get("first-pickup").is_some_and(|r| r.counters.first() == Some(&4096))
            && get("lesson-finished").is_some_and(|r| r.counters.first() == Some(&16384))
            && ["reset-after-lesson", "reset-after-replay"]
                .iter()
                .all(|label| {
                    pair("start", label).is_some_and(|(a, b)| {
                        a.player == b.player
                            && a.rgb5_sha256 == b.rgb5_sha256
                            && b.counters == [0; 4]
                    })
                });
        let after_attic_complete = self.scene.start_point()
            != crate::player_preview::checkpoint::Start::AfterAttic
            || (get("replay-lesson-finished").is_some_and(|r| r.counters.first() == Some(&16384))
                && pair("start", "skip-after-attic")
                    .is_some_and(|(a, b)| a.rgb5_sha256 == b.rgb5_sha256 && a.player == b.player));
        let gate_complete = pair("start", "reset").is_some_and(|(a, b)| {
            a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
        }) && get("m007-entry").is_some_and(|r| {
            r.room.get("wad") == Some(&Json::str("T1L2M007.WAD"))
                && r.room.get("reloads") == Some(&Json::from(3u32))
        });
        let arthur_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterCard
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("start", "arthur-greeting").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && b.room.get("wad") == Some(&Json::str("T1L2M007.WAD"))
                    && b.room.get("reloads") == Some(&Json::from(3u32))
                    && a.dialogue != b.dialogue
            });
        let lesson_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterArthur
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("cast", "raised").is_some_and(|(a, b)| a.rgb5_sha256 != b.rgb5_sha256)
            && ["triangle", "success-text", "broken"]
                .iter()
                .all(|label| get(label).is_some());
        let garden_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterGloves
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && get("rating").is_some_and(|r| {
                r.room.get("wad") == Some(&Json::str("T1L2M004.WAD"))
                    && r.room.get("reloads") == Some(&Json::from(4u32))
            })
            && pair("throw", "rating").is_some_and(|(a, b)| a.rgb5_sha256 != b.rgb5_sha256);
        let duel_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterGarden
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && get("arena").is_some_and(|r| {
                r.room.get("wad") == Some(&Json::str("T1L9M008.WAD"))
                    && r.room.get("reloads") == Some(&Json::from(6u32))
            })
            && get("circle").is_some();
        let forest_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterDuel
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("start", "move").is_some_and(|(a, b)| positions_differ(a, b))
            && get("r1-cross").is_some();
        let ginny_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterForest
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && get("m009-entry").is_some_and(|r| {
                r.room.get("wad") == Some(&Json::str("T1L2M009.WAD"))
                    && r.room.get("reloads") == Some(&Json::from(8u32))
            })
            && pair("m009-entry", "move").is_some_and(|(a, b)| positions_differ(a, b))
            && get("r1-cross").is_some();
        let floo_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterFloo
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("car-control-before", "car-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && b.room.get("wad") == Some(&Json::str("T1L1M003.WAD"))
                    && b.room.get("reloads") == Some(&Json::from(11u32))
            });
        let willow_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterCar
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("willow-control-before", "willow-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && b.room.get("wad") == Some(&Json::str("T1L1M005.WAD"))
                    && b.room.get("reloads") == Some(&Json::from(13u32))
            })
            && get("r1-cross").is_some();
        let hogwarts_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterWillow
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("hogwarts-control-before", "hogwarts-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && b.room.get("wad") == Some(&Json::str("T1L4M001.WAD"))
                    && b.room.get("reloads") == Some(&Json::from(15u32))
            });
        let library_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterCastle
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("library-control-before", "library-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b)
                    && b.room.get("wad") == Some(&Json::str("T1L4M008.WAD"))
                    && b.room.get("reloads") == Some(&Json::from(17u32))
            });
        let dada_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterCommonRoom
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("dada-control-before", "dada-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b) && b.room.get("wad") == Some(&Json::str("T1L1M008.WAD"))
            });
        let quidditch_complete = self.scene.start_point()
            == crate::player_preview::checkpoint::Start::AfterQuidditch
            && pair("start", "reset").is_some_and(|(a, b)| {
                a.player == b.player && a.rgb5_sha256 == b.rgb5_sha256 && a.room == b.room
            })
            && pair("quidditch-control-before", "quidditch-control-after").is_some_and(|(a, b)| {
                positions_differ(a, b) && b.room.get("wad") == Some(&Json::str("T1L9M006.WAD"))
            })
            && pair("quidditch-release", "quidditch-still")
                .is_some_and(|(a, b)| positions_equal(a, b));
        let passed = if matches!(
            self.scene.start_point(),
            crate::player_preview::checkpoint::Start::Menu
                | crate::player_preview::checkpoint::Start::Boot
        ) {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && reset_equals_start
                && pair("start", "menu-animation")
                    .is_some_and(|(a, b)| a.rgb5_sha256 != b.rgb5_sha256)
        } else if smoke.quidditch {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && quidditch_complete
        } else if smoke.dada {
            failure.is_none() && readbacks_equal && script_done && resize_applied && dada_complete
        } else if smoke.library {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && library_complete
        } else if smoke.hogwarts {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && hogwarts_complete
        } else if smoke.willow {
            failure.is_none() && readbacks_equal && script_done && resize_applied && willow_complete
        } else if smoke.floo {
            failure.is_none() && readbacks_equal && script_done && resize_applied && floo_complete
        } else if smoke.ginny {
            failure.is_none() && readbacks_equal && script_done && resize_applied && ginny_complete
        } else if smoke.forest {
            failure.is_none() && readbacks_equal && script_done && resize_applied && forest_complete
        } else if smoke.duel {
            failure.is_none() && readbacks_equal && script_done && resize_applied && duel_complete
        } else if smoke.garden {
            failure.is_none() && readbacks_equal && script_done && resize_applied && garden_complete
        } else if smoke.lesson {
            failure.is_none() && readbacks_equal && script_done && resize_applied && lesson_complete
        } else if smoke.arthur {
            failure.is_none() && readbacks_equal && script_done && resize_applied && arthur_complete
        } else if smoke.gate {
            failure.is_none() && readbacks_equal && script_done && resize_applied && gate_complete
        } else if smoke.barrels {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && barrels_complete
                && after_attic_complete
        } else if smoke.presentation040 {
            failure.is_none()
                && readbacks_equal
                && script_done
                && (smoke.display040 || resize_applied)
                && presentation_complete
        } else if smoke.minigame {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && reset_equals_start
                && minigame_presented
        } else if smoke.episode {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && episode_complete
        } else if smoke.held {
            failure.is_none() && readbacks_equal && script_done && resize_applied && held_presented
        } else if smoke.route_prefix {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && route_prefix_complete
        } else if smoke.dialogue {
            failure.is_none()
                && readbacks_equal
                && script_done
                && resize_applied
                && dialogue_complete
        } else {
            legacy_passed
        };
        pairs.push((
            "scenario".to_owned(),
            if smoke.quidditch {
                "quidditch059"
            } else if smoke.dada {
                "dada056"
            } else if smoke.library {
                "library055"
            } else if smoke.hogwarts {
                "hogwarts054"
            } else if smoke.willow {
                "willow053"
            } else if smoke.floo {
                "floo052"
            } else if smoke.ginny {
                "ginny051"
            } else if smoke.forest {
                "forest050"
            } else if smoke.duel {
                "duel049"
            } else if smoke.garden {
                "garden048"
            } else if smoke.lesson {
                "lesson047"
            } else if smoke.arthur {
                "arthur046"
            } else if smoke.gate {
                "gate045"
            } else if smoke.barrels {
                if self.scene.start_point() == crate::player_preview::checkpoint::Start::AfterAttic
                {
                    "sky042-after"
                } else {
                    "barrels041"
                }
            } else if smoke.presentation040 {
                if smoke.display040 {
                    "presentation040-display"
                } else {
                    "presentation040"
                }
            } else if smoke.minigame {
                "minigame039"
            } else if smoke.episode {
                "episode038"
            } else if smoke.held {
                "held038"
            } else if smoke.route_prefix {
                "route-prefix038"
            } else if smoke.dialogue {
                "dialogue037"
            } else {
                "startup036"
            }
            .into(),
        ));
        pairs.push((
            "result".to_owned(),
            Json::obj([
                ("garden_complete", garden_complete.into()),
                ("duel_complete", duel_complete.into()),
                ("presentation_complete", presentation_complete.into()),
                ("held_presented", held_presented.into()),
                ("minigame_presented", minigame_presented.into()),
                ("episode_complete", episode_complete.into()),
                ("route_prefix_complete", route_prefix_complete.into()),
                ("dialogue_complete", dialogue_complete.into()),
                ("gpu_readbacks_equal_cpu_rgba8", readbacks_equal.into()),
                ("moving_phases_change_the_frame", phases_change_frame.into()),
                ("right_turns_and_moves_the_player", right_turns.into()),
                ("release_stops_the_player", release_stops.into()),
                ("up_turns_and_moves_the_player", up_moves.into()),
                ("reset_equals_start", reset_equals_start.into()),
                ("active_world_light", active_light.into()),
                ("world_light_clear_after_reset", clear_after_reset.into()),
                ("resize_applied", resize_applied.into()),
                ("script_done", script_done.into()),
                ("failure", failure.as_deref().into()),
                ("passed", passed.into()),
            ]),
        ));
        smoke
            .output
            .write(
                "smoke-manifest.json",
                Json::Obj(pairs).to_pretty().as_bytes(),
            )
            .map_err(DesktopError::Capture)?;
        if let Some(message) = failure {
            return Err(DesktopError::Smoke(message));
        }
        if !passed {
            return Err(DesktopError::Smoke(format!(
                "readbacks equal: {readbacks_equal}; moving phases change the frame: \
                 {phases_change_frame}; right turns and moves: {right_turns}; release stops: \
                 {release_stops}; up turns and moves: {up_moves}; reset equals start: \
                 {reset_equals_start}; active light: {active_light}; clear after reset: \
                 {clear_after_reset}; resize applied: {resize_applied}; script done: {script_done}"
            )));
        }
        println!(
            "smoke: passed; exit reason: {}",
            self.exit_reason.unwrap_or("event loop ended")
        );
        Ok(())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        match create_gfx(event_loop, &self.title(), &self.gpu_errors) {
            Ok(gfx) => {
                self.gfx = Some(gfx);
                self.redraw.request(self.gfx.as_ref(), Instant::now());
                if self.smoke.is_some() {
                    self.next_frame_at = Some(Instant::now());
                }
            }
            Err(message) => self.fail(event_loop, message),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.exit_reason = Some("close requested");
                event_loop.exit();
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } if is_escape(&event) => {
                self.exit_reason = Some("Escape");
                event_loop.exit();
            }
            // X11/Windows synthesize presses for physically held keys on focus regain.
            // Focus loss releases the pad; only a new physical press may engage it again.
            // Synthetic releases still clear state, and key() ignores keyboard autorepeat.
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } if self.smoke.is_none()
                && (!is_synthetic || event.state == ElementState::Released) =>
            {
                self.key(event_loop, &event);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y));
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,
            WindowEvent::MouseInput {
                button: MouseButton::Left,
                state: ElementState::Pressed,
                ..
            } if self.smoke.is_none() => {
                if let (Some(cursor), Some(gfx)) = (self.cursor, self.gfx.as_ref())
                    && hud::skip_hit(cursor, (gfx.config.width, gfx.config.height))
                {
                    self.skip_intro();
                }
            }
            WindowEvent::Focused(false) => {
                self.held = Held::default();
                self.focus_losses += 1;
            }
            WindowEvent::Occluded(value) => {
                self.occlusions += u64::from(value && !self.occluded);
                self.occluded = value;
                if !value {
                    self.redraw.request(self.gfx.as_ref(), Instant::now());
                }
            }
            WindowEvent::Resized(size) => {
                let minimized = size.width == 0 || size.height == 0;
                self.minimizations += u64::from(minimized && !self.minimized);
                self.minimized = minimized;
                self.resizes.push((self.frames, size.width, size.height));
                let resized = self.gfx.as_mut().is_some_and(|gfx| gfx.resize(size));
                if resized {
                    self.redraw.request(self.gfx.as_ref(), Instant::now());
                }
                if self.smoke.is_some() {
                    println!("smoke: resized to {}x{}", size.width, size.height);
                }
            }
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.failure.is_some() {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        if self.smoke.is_some() && now.saturating_duration_since(self.started) > SMOKE_TIMEOUT {
            let (phase, pending) = self
                .smoke
                .as_ref()
                .map_or((0, None), |smoke| (smoke.phase, smoke.pending));
            self.fail(
                event_loop,
                format!(
                    "the smoke did not finish within {SMOKE_TIMEOUT:?}: phase {phase}, pending \
                     {pending:?}, frames {}, presents {}, redraw requests {}, redraw events {}, \
                     surface {:?}",
                    self.frames,
                    self.presents,
                    self.redraw.requests,
                    self.redraw.events,
                    self.surface
                ),
            );
            return;
        }
        self.redraw.retry_if_due(self.gfx.as_ref(), now);
        let mut changed = false;
        if self.smoke.is_some() && self.presents > 0 {
            changed |= self.advance_smoke(event_loop);
        }
        changed |= self.run_frames(event_loop, now);
        if self.smoke.is_some() && self.presents > 0 {
            changed |= self.advance_smoke(event_loop);
        }
        if changed
            && (self.presentation.is_none() || self.skipping_intro || self.halted.is_some())
            && !self.render(event_loop)
        {
            return;
        }
        // The game keeps running without held keys (animations, the camera settling, the path
        // controller): frames continue at the frame rate until the window closes or the slice halts.
        if self.smoke.is_none()
            && self.next_frame_at.is_none()
            && self.halted.is_none()
            && self.presents > 0
        {
            self.next_frame_at = Some(now + FRAME);
        }
        let capture_pending = self
            .smoke
            .as_ref()
            .is_some_and(|smoke| smoke.pending.is_some());
        let smoke_deadline = self.smoke.as_ref().map(|_| self.started + SMOKE_TIMEOUT);
        let presentation_ready = self.presentation.is_some()
            && !self.skipping_intro
            && self.halted.is_none()
            && !self.occluded
            && !self.minimized;
        if presentation_ready
            && self.redraw.retry_at.is_none()
            && self.next_present_at.is_none_or(|at| now >= at)
        {
            self.redraw.request(self.gfx.as_ref(), now);
        }
        let present_deadline = if presentation_ready && self.redraw.retry_at.is_none() {
            self.next_present_at
        } else {
            None
        };
        let flow = wake_deadline(
            self.next_frame_at,
            self.redraw.retry_at,
            smoke_deadline,
            capture_pending,
        )
        .into_iter()
        .chain(present_deadline)
        .min()
        .map_or(ControlFlow::Wait, ControlFlow::WaitUntil);
        event_loop.set_control_flow(flow);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        REDRAW_RETRY, RedrawState, SMOKE_RESIZE_TO, immediate_resize_applied, wake_deadline,
    };

    #[test]
    fn redraw_retry_is_not_postponed_and_present_cancels_it() {
        let start = Instant::now();
        let mut redraw = RedrawState::default();
        redraw.request(None, start);
        redraw.request(None, start + REDRAW_RETRY / 2);
        assert_eq!(redraw.requests, 2);
        assert_eq!(redraw.retry_at, Some(start + REDRAW_RETRY));

        redraw.retry_if_due(None, start + REDRAW_RETRY - Duration::from_nanos(1));
        assert_eq!(redraw.requests, 2);
        redraw.presented();
        redraw.retry_if_due(None, start + REDRAW_RETRY * 2);
        assert_eq!(redraw.requests, 2);
        assert_eq!(redraw.retry_at, None);
    }

    #[test]
    fn failed_acquire_retries_at_most_once_per_interval() {
        let start = Instant::now();
        let mut redraw = RedrawState::default();
        redraw.defer(start);
        assert_eq!(redraw.requests, 0);

        redraw.retry_if_due(None, start + REDRAW_RETRY);
        assert_eq!(redraw.requests, 1);
        assert_eq!(redraw.retry_at, Some(start + REDRAW_RETRY * 2));
        redraw.retry_if_due(None, start + REDRAW_RETRY);
        assert_eq!(redraw.requests, 1);

        redraw.retry_if_due(None, start + REDRAW_RETRY * 2);
        assert_eq!(redraw.requests, 2);
        assert_eq!(redraw.retry_at, Some(start + REDRAW_RETRY * 3));
    }

    #[test]
    fn pending_capture_drops_only_the_stale_frame_deadline() {
        let start = Instant::now();
        let stale = start - Duration::from_secs(1);
        let retry = start + REDRAW_RETRY;
        let smoke = start + Duration::from_secs(120);
        assert_eq!(
            wake_deadline(Some(stale), None, Some(smoke), false),
            Some(stale)
        );
        assert_eq!(
            wake_deadline(Some(stale), Some(retry), Some(smoke), true),
            Some(retry)
        );
        assert_eq!(
            wake_deadline(Some(stale), None, Some(smoke), true),
            Some(smoke)
        );
        assert_eq!(wake_deadline(None, None, None, true), None);
    }

    #[test]
    fn only_the_requested_immediate_size_is_applied() {
        assert!(immediate_resize_applied(Some(SMOKE_RESIZE_TO)));
        assert!(!immediate_resize_applied(Some(
            winit::dpi::PhysicalSize::new(1260, 1367,)
        )));
        assert!(!immediate_resize_applied(None));
    }
}

#[cfg(test)]
mod dialogue_input037 {
    use super::*;
    #[test]
    fn square_and_cross_are_distinct_and_focus_release_clears_every_held_key() {
        let mut r1 = Held::default();
        assert!(r1.set(KeyCode::ShiftLeft, true));
        assert!(r1.set(KeyCode::Space, true));
        assert_eq!(
            !r1.pad().buttons(),
            crate::player_preview::PAD_R1 | crate::player_preview::PAD_CROSS
        );
        assert!(r1.set(KeyCode::ShiftLeft, false));
        assert_eq!(!r1.pad().buttons(), crate::player_preview::PAD_CROSS);
        let mut circle = Held::default();
        assert!(circle.set(KeyCode::KeyQ, true));
        assert_eq!(!circle.pad().buttons(), crate::player_preview::PAD_CIRCLE);
        assert!(circle.set(KeyCode::KeyQ, false));
        assert_eq!(!circle.pad().buttons(), 0);
        let mut triangle = Held::default();
        assert!(triangle.set(KeyCode::KeyE, true));
        assert_eq!(
            !triangle.pad().buttons(),
            crate::player_preview::PAD_TRIANGLE
        );
        assert!(triangle.set(KeyCode::KeyE, false));
        assert_eq!(!triangle.pad().buttons(), 0);
        let mut held = Held::default();
        assert!(held.set(KeyCode::KeyF, true));
        assert!(held.pad().square);
        assert!(!held.pad().cross);
        assert_eq!(held.pad().buttons(), 0x7FFF);
        held.set(KeyCode::Space, true);
        held.set(KeyCode::ArrowUp, true);
        held.set(KeyCode::KeyW, true);
        held.set(KeyCode::KeyF, false);
        assert!(!held.pad().square);
        assert!(held.pad().cross);
        // WindowEvent::Focused(false) and reset both replace this exact held owner.
        held = Held::default();
        assert_eq!(held.pad(), NONE);
    }
}
