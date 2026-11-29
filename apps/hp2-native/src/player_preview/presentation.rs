//! Two-frame, read-only presentation of the native simulation. No World, allocator,
//! VM, RNG or gameplay clock is cloned or advanced by this module.
use super::*;
use hp2_potter_actors::{
    effects::{EffectEvent, Record},
    pose::presentation::{self as animation, Frames},
    startup_lifecycle::WorldIdentity,
};

pub mod headless;

/// Exact rational blend weight, with both integer endpoints representable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Alpha {
    numerator: u32,
    denominator: u32,
}
impl Alpha {
    /// Current simulation endpoint.
    pub const CURRENT: Self = Self {
        numerator: 1,
        denominator: 1,
    };
    /// Previous continuous endpoint (discrete state remains current).
    pub const PREVIOUS: Self = Self {
        numerator: 0,
        denominator: 1,
    };
    /// A finite weight in0..=1. Invalid/overflowing schedules are rejected.
    pub fn new(numerator: u32, denominator: u32) -> Result<Self, PlayerError> {
        if denominator == 0 || numerator > denominator {
            return Err(error("presentation alpha outside0..1"));
        }
        Ok(Self {
            numerator,
            denominator,
        })
    }
    /// The exact numerator and denominator used by the sampler.
    pub fn ratio(self) -> (u32, u32) {
        (self.numerator, self.denominator)
    }
    /// Host-clock weight, clamped to the neighboring pair, without extrapolation.
    pub fn from_elapsed(elapsed: std::time::Duration, frame: std::time::Duration) -> Self {
        let den = frame.as_nanos().max(1);
        let n = (elapsed.as_nanos().min(den) * 65536 / den) as u32;
        Self {
            numerator: n,
            denominator: 65536,
        }
    }
    fn blend(self, a: i64, b: i64) -> i64 {
        let d = i128::from(b) - i128::from(a);
        (i128::from(a) + d * i128::from(self.numerator) / i128::from(self.denominator)) as i64
    }
    fn integer(self, a: i32, b: i32) -> i32 {
        self.blend(i64::from(a), i64::from(b)) as i32
    }
    fn unsigned(self, a: u32, b: u32) -> u32 {
        self.blend(i64::from(a), i64::from(b)) as u32
    }
    fn frame(self, a: u64, b: u64) -> u64 {
        self.blend(a as i64, b as i64) as u64
    }
}
fn error(message: &str) -> PlayerError {
    PlayerError::Continuation(message.into())
}
/// Shortest arc on the source20.12 angle circle. The half-turn tie is negative.
pub fn angle(a: i32, b: i32, alpha: Alpha) -> i32 {
    if alpha.numerator == 0 {
        return a;
    }
    if alpha.numerator == alpha.denominator {
        return b;
    }
    const CIRCLE: i64 = 4096 * 4096;
    let delta = (i64::from(b) - i64::from(a) + CIRCLE / 2).rem_euclid(CIRCLE) - CIRCLE / 2;
    alpha
        .blend(i64::from(a), i64::from(a) + delta)
        .rem_euclid(CIRCLE) as i32
}

/// Host-only presentation/capture policy. Ordinary040 defaults remain opt-in until review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// External card policy; automatic insertion applies only to ordinary windows.
    pub memory_card: super::memory_card::Policy,
    /// Native gameplay entry and reset boundary, independent of interpolation.
    pub start: checkpoint::Start,
    /// Blend continuous inputs between neighboring simulation frames.
    pub interpolation: bool,
    /// Optional ceiling on successful window presents per second.
    pub max_fps: Option<u32>,
    /// Headless pictures per simulation frame (1..=16).
    pub substeps: u32,
    /// Host audio transport; synthesis is independent of this policy.
    pub audio: crate::audio::Mode,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            memory_card: super::memory_card::Policy::Automatic,
            start: checkpoint::Start::Courtyard,
            interpolation: false,
            max_fps: None,
            substeps: 1,
            audio: crate::audio::Mode::On,
        }
    }
}
fn near(a: [i32; 3], b: [i32; 3]) -> bool {
    // Explicit host cut policy: a jump of more than one source grid cell per
    // simulation frame snaps. It never changes the source position or physics.
    a.into_iter()
        .zip(b)
        .all(|(x, y)| (i64::from(x) - i64::from(y)).abs() <= 4096)
}
fn position(a: [i32; 3], b: [i32; 3], t: Alpha) -> [i32; 3] {
    std::array::from_fn(|i| t.integer(a[i], b[i]))
}
fn matrix(
    scene: &PlayerPreview,
    angles: [i32; 3],
    scale: [u16; 3],
    translation: [i32; 3],
) -> Result<Matrix, PlayerError> {
    let mut m = hp2_potter_static_world::draw::rotation_matrix(&scene.world.exe, angles)
        .map_err(|e| error(&e.to_string()))?;
    if scale[0] | scale[1] | scale[2] != 0x1000 {
        for (i, v) in m.iter_mut().enumerate() {
            *v = ((i64::from(*v) * i64::from(scale[i % 3] as i16)) >> 12).clamp(-32768, 32767)
                as i16;
        }
    }
    Ok(Matrix { m, t: translation })
}
#[derive(Clone, Debug)]
struct Actor {
    generation: usize,
    model: Value,
    angles: [i32; 3],
    scale: [u16; 3],
    matrix: Matrix,
    opacity: u32,
    hidden: u32,
    flags: u32,
    animation: Option<animation::Input>,
}
#[derive(Clone, Debug)]
struct Effect {
    generation: u64,
    record: Record,
}
/// Immutable continuous inputs from one completed simulation frame. The World
/// identity is an opaque host capability; guest addresses do not establish identity.
#[derive(Clone, Debug)]
pub struct PresentationSnapshot {
    owner: WorldIdentity,
    epoch: u64,
    frame: u64,
    camera: Camera,
    camera_actor: usize,
    camera_generation: usize,
    camera_flag: u32,
    camera_mode: Value,
    roll: i32,
    actors: BTreeMap<usize, Actor>,
    records: BTreeMap<u16, Effect>,
    elements: Vec<u16>,
}
impl PresentationSnapshot {
    fn capture(scene: &PlayerPreview, generations: &[u64]) -> Result<Self, PlayerError> {
        let world = &scene.world;
        let camera_actor = world
            .actor_of(world.camera)
            .ok_or_else(|| error("presentation camera owner"))?;
        let camera = &world.actor(camera_actor)?.obj;
        let mut actors = BTreeMap::new();
        for &object in &world.object_order {
            let Some(a) = world.actor_of(object) else {
                return Err(error("presentation active actor owner"));
            };
            let o = &world.actor(a)?.obj;
            let model = o.value(0xCC)?;
            if model.is_zero() {
                continue;
            }
            let mut m = [0; 9];
            for (i, v) in m.iter_mut().enumerate() {
                *v = o.i16(0x64 + 2 * i as u32)?;
            }
            actors.insert(
                object,
                Actor {
                    generation: a,
                    model,
                    angles: [o.i32(0x24)?, o.i32(0x28)?, o.i32(0x2C)?],
                    scale: [o.u16(0xD0)?, o.u16(0xD2)?, o.u16(0xD4)?],
                    matrix: Matrix {
                        m,
                        t: [o.i32(0x78)?, o.i32(0x7C)?, o.i32(0x80)?],
                    },
                    opacity: o.u32(0x134)?,
                    hidden: o.u32(0xA0)? & 0x8800,
                    flags: o.u32(0x9C)? & 0x01000084,
                    animation: animation::capture(world, a)?,
                },
            );
        }
        let mut records = BTreeMap::new();
        if let Some(fx) = &world.effects {
            for id in fx.pool.list(fx.pool.active)? {
                let generation = *generations
                    .get(usize::from(id))
                    .ok_or_else(|| error("presentation record generation"))?;
                let record = *fx
                    .pool
                    .records
                    .get(usize::from(id))
                    .ok_or_else(|| error("presentation active record"))?;
                records.insert(id, Effect { generation, record });
            }
        }
        Ok(Self {
            owner: world.lifecycle.identity(),
            epoch: epoch(scene),
            frame: scene.frames,
            camera: scene.camera,
            camera_actor: world.camera,
            camera_generation: camera_actor,
            camera_flag: world.engine.words.read(0, 0x7F1DC, 1)?,
            camera_mode: world.global(12)?,
            roll: camera.i32(0x2C)?,
            actors,
            records,
            elements: scene.selection.items.iter().map(|i| i.element).collect(),
        })
    }
    fn matches(&self, scene: &PlayerPreview) -> bool {
        self.owner.same_world(&scene.world.lifecycle.identity())
            && self.epoch == epoch(scene)
            && self.frame == scene.frames
    }
    fn same_epoch(&self, other: &Self) -> bool {
        self.owner.same_world(&other.owner) && self.epoch == other.epoch
    }
    fn camera_cut(&self, other: &Self) -> bool {
        self.camera_actor != other.camera_actor
            || self.camera_generation != other.camera_generation
            || self.camera_flag != other.camera_flag
            || self.camera_mode != other.camera_mode
            || !near(self.camera.eye, other.camera.eye)
            || [
                self.camera.pitch as i32 - other.camera.pitch as i32,
                self.camera.yaw as i32 - other.camera.yaw as i32,
            ]
            .iter()
            .any(|v| {
                let d = (i64::from(*v) + 2048).rem_euclid(4096) - 2048;
                d.abs() > 1024
            })
    }
}
fn epoch(scene: &PlayerPreview) -> u64 {
    match &scene.world {
        SceneWorld::Native(s) => s.parts.vm.resource_owner().map_or(0, |r| r.epoch().get()),
    }
}
/// Sampled actor inputs for independent diagnostics and the shared draw path.
#[derive(Clone, Debug)]
pub struct ActorSample {
    /// Rebuilt13ED4/scale transform, never a lerp of matrix coefficients.
    pub matrix: Matrix,
    /// Source20.12 angular inputs used to rebuild it.
    pub angles: [i32; 3],
    /// Optional236FC fractional sampler inputs.
    pub frames: Option<Frames>,
    /// Source opacity.
    pub opacity: u32,
    /// Whether a lifetime/transform discontinuity selected current inputs.
    pub snapped: bool,
    /// Whether a record/channel/loop discontinuity selected the current pose.
    pub pose_snapped: bool,
}
/// Continuous actor inputs accepted by the shared renderer.
#[derive(Clone, Debug)]
pub struct ActorInputs {
    /// Source13ED4 matrix and translation, rebuilt by the sampler.
    pub matrix: Matrix,
    /// Fractional pose clocks without animation state writes.
    pub frames: Option<Frames>,
    /// Source opacity in4096ths.
    pub opacity: u32,
}
/// Continuous record inputs; source flags, texture cycle and owner cannot be overridden.
#[derive(Clone, Copy, Debug)]
pub struct EffectInputs {
    /// World position.
    pub position: [i32; 3],
    /// Size parameter38.
    pub size: u16,
    /// Twelve-bit rotation parameter3C.
    pub angle: u16,
    /// Continuous color channels.
    pub channels: [u8; 3],
}
/// Read-only draw inputs bound to one actual World/resource/frame. This lower-level
/// boundary also lets independent audits rerender mathematical sampler expectations.
pub struct DrawInputs {
    owner: WorldIdentity,
    epoch: u64,
    frame: u64,
    /// Camera to project with.
    pub camera: Camera,
    /// Continuous actor overrides; missing entries use exact current transforms.
    pub actors: BTreeMap<usize, ActorInputs>,
    /// Continuous active record overrides; missing/new entries remain current.
    pub effects: BTreeMap<u16, EffectInputs>,
    /// Presentation-only ordered static selection.
    pub elements: Vec<u16>,
}
impl DrawInputs {
    /// Bind current source selections and camera, without cloning a World.
    pub fn current(scene: &PlayerPreview) -> Self {
        Self {
            owner: scene.world.lifecycle.identity(),
            epoch: epoch(scene),
            frame: scene.frames,
            camera: scene.camera,
            actors: BTreeMap::new(),
            effects: BTreeMap::new(),
            elements: scene.selection.items.iter().map(|i| i.element).collect(),
        }
    }
    pub(super) fn validate(&self, scene: &PlayerPreview) -> Result<(), PlayerError> {
        if !self.owner.same_world(&scene.world.lifecycle.identity())
            || self.epoch != epoch(scene)
            || self.frame != scene.frames
        {
            return Err(error("foreign or stale draw inputs"));
        }
        Ok(())
    }
}

/// Exactly two neighboring snapshots plus a bounded pool-slot generation table.
/// Created/Recycled events are consumed from the actual completed FrameReport.
pub struct Presentation {
    previous: Option<PresentationSnapshot>,
    current: Option<PresentationSnapshot>,
    loading: Option<(WorldIdentity, u64, u64)>,
    generations: Vec<u64>,
    pending_initial_events: usize,
}
impl Presentation {
    /// Capture the first completed frame. There is no previous picture to blend.
    pub fn new(scene: &PlayerPreview) -> Result<Self, PlayerError> {
        let generations = scene
            .world
            .effects
            .as_ref()
            .map_or_else(Vec::new, |fx| vec![1; fx.pool.records.len()]);
        let pending_initial_events = scene.world.effects.as_ref().map_or(0, |fx| fx.events.len());
        Ok(Self {
            current: if unblended_picture(scene) {
                None
            } else {
                Some(PresentationSnapshot::capture(scene, &generations)?)
            },
            loading: unblended_picture(scene)
                .then(|| (scene.world.lifecycle.identity(), epoch(scene), scene.frames)),
            previous: None,
            generations,
            pending_initial_events,
        })
    }
    /// Drop the previous pair after Skip Intro, halt, a host clock discontinuity or R.
    pub fn snap(&mut self, scene: &PlayerPreview) -> Result<(), PlayerError> {
        *self = Self::new(scene)?;
        Ok(())
    }
    /// Accept one completed simulation step. Rendering never calls this method.
    pub fn advance(
        &mut self,
        scene: &PlayerPreview,
        report: &FrameReport,
    ) -> Result<(), PlayerError> {
        if unblended_picture(scene) {
            return self.snap(scene);
        }
        let Some(current) = self.current.as_ref() else {
            return self.snap(scene);
        };
        if !current.owner.same_world(&scene.world.lifecycle.identity())
            || current.epoch != epoch(scene)
        {
            return self.snap(scene);
        }
        if current.frame.checked_add(1) != Some(scene.frames) {
            return Err(error("presentation requires adjacent simulation frames"));
        }
        for event in report.effects.iter().skip(self.pending_initial_events) {
            if let EffectEvent::Created { record, .. } = event {
                let generation = self
                    .generations
                    .get_mut(usize::from(*record))
                    .ok_or_else(|| error("presentation spawn slot"))?;
                *generation = generation
                    .checked_add(1)
                    .ok_or_else(|| error("presentation generation exhausted"))?;
            }
        }
        self.pending_initial_events = 0;
        let next = PresentationSnapshot::capture(scene, &self.generations)?;
        let cut = current.camera_cut(&next);
        let previous = self
            .current
            .replace(next)
            .ok_or_else(|| error("presentation current frame disappeared"))?;
        self.previous = if cut { None } else { Some(previous) };
        Ok(())
    }
    /// Number of retained geometry snapshots: zero during a frozen load or UI-only frontend, otherwise one or two.
    pub fn snapshot_count(&self) -> usize {
        usize::from(self.current.is_some()) + usize::from(self.previous.is_some())
    }
    /// Retained drawable and record inputs, excluding any gameplay state or history.
    pub fn drawable_counts(&self) -> (usize, usize) {
        self.current.as_ref().map_or((0, 0), |current| {
            (current.actors.len(), current.records.len())
        })
    }
    fn validate(&self, scene: &PlayerPreview) -> Result<(), PlayerError> {
        if self
            .current
            .as_ref()
            .is_some_and(|current| current.matches(scene))
            || (unblended_picture(scene)
                && self.loading.as_ref().is_some_and(|(owner, e, f)| {
                    owner.same_world(&scene.world.lifecycle.identity())
                        && *e == epoch(scene)
                        && *f == scene.frames
                }))
        {
            return Ok(());
        }
        Err(error("foreign or stale presentation snapshot"))
    }
    /// Camera sampled on the angle circle and rebuilt through source RotMatrix/ApplyMatrixLV.
    pub fn camera(&self, scene: &PlayerPreview, t: Alpha) -> Result<Camera, PlayerError> {
        self.validate(scene)?;
        let Some(c) = &self.current else {
            return Ok(scene.camera);
        };
        let Some(p) = &self.previous else {
            return Ok(c.camera);
        };
        if t == Alpha::CURRENT || t.numerator == t.denominator {
            return Ok(c.camera);
        }
        if t.numerator == 0 {
            return Ok(p.camera);
        }
        let pitch = (angle(
            i32::from(p.camera.pitch) << 12,
            i32::from(c.camera.pitch) << 12,
            t,
        ) >> 12) as i16;
        let yaw = (angle(
            i32::from(p.camera.yaw) << 12,
            i32::from(c.camera.yaw) << 12,
            t,
        ) >> 12) as i16;
        let eye = position(p.camera.eye, c.camera.eye, t);
        let mut rotation =
            hp2_potter_actors::camera::rot_matrix(&scene.world.exe, [pitch, yaw, 0x800])?;
        let roll = angle(p.roll, c.roll, t);
        if roll != 0 {
            let z = hp2_potter_actors::camera::rot_matrix(
                &scene.world.exe,
                [0, 0, (roll >> 12) as i16],
            )?;
            // Same GTE column multiplication as13D40, exposed by model_view.
            rotation = render::model_view(
                &Matrix { m: z, t: [0; 3] },
                &Matrix {
                    m: rotation,
                    t: [0; 3],
                },
            )
            .m;
        }
        let translation =
            hp2_potter_actors::natives::apply_matrix_lv(&rotation, eye.map(i32::wrapping_neg));
        Ok(Camera {
            pitch,
            yaw,
            eye,
            rotation,
            translation,
        })
    }
    /// Continuous inputs for one current actor. New/replaced/teleported actors snap.
    pub fn actor(
        &self,
        scene: &PlayerPreview,
        object: usize,
        t: Alpha,
    ) -> Result<Option<ActorSample>, PlayerError> {
        self.validate(scene)?;
        let Some(c) = self
            .current
            .as_ref()
            .and_then(|current| current.actors.get(&object))
        else {
            return Ok(None);
        };
        let current = || ActorSample {
            matrix: c.matrix,
            angles: c.angles,
            frames: c.animation.as_ref().map(|p| p.frames),
            opacity: c.opacity,
            snapped: true,
            pose_snapped: c.animation.is_some(),
        };
        let Some(p) = self.previous.as_ref().and_then(|p| p.actors.get(&object)) else {
            return Ok(Some(current()));
        };
        if p.generation != c.generation
            || p.model != c.model
            || p.hidden != c.hidden
            || p.flags != c.flags
            || !near(p.matrix.t, c.matrix.t)
        {
            return Ok(Some(current()));
        }
        if matrix(scene, p.angles, p.scale, p.matrix.t)? != p.matrix
            || matrix(scene, c.angles, c.scale, c.matrix.t)? != c.matrix
        {
            return Ok(Some(current()));
        }
        let angles = std::array::from_fn(|i| angle(p.angles[i], c.angles[i], t));
        let scale = std::array::from_fn(|i| {
            t.unsigned(u32::from(p.scale[i]), u32::from(c.scale[i])) as u16
        });
        let transform = if t.numerator == 0 {
            p.matrix
        } else if t.numerator == t.denominator {
            c.matrix
        } else {
            matrix(scene, angles, scale, position(p.matrix.t, c.matrix.t, t))?
        };
        let pose_snapped = match (&p.animation, &c.animation) {
            (Some(a), Some(b)) => !compatible_animation(a, b),
            (None, None) => false,
            _ => true,
        };
        let frames = match (&p.animation, &c.animation) {
            (Some(a), Some(b)) if compatible_animation(a, b) => Some(Frames {
                main: t.frame(a.frames.main, b.frames.main),
                overlay: a
                    .frames
                    .overlay
                    .zip(b.frames.overlay)
                    .map(|(a, b)| t.frame(a, b)),
                secondary: a
                    .frames
                    .secondary
                    .zip(b.frames.secondary)
                    .map(|(a, b)| t.frame(a, b)),
                weight: a
                    .frames
                    .weight
                    .zip(b.frames.weight)
                    .map(|(a, b)| t.unsigned(a, b)),
            }),
            (_, b) => b.as_ref().map(|p| p.frames),
        };
        Ok(Some(ActorSample {
            matrix: transform,
            angles,
            frames,
            opacity: t.unsigned(p.opacity, c.opacity),
            snapped: false,
            pose_snapped,
        }))
    }
    fn record(&self, id: u16, current: &Record, t: Alpha) -> Record {
        let mut out = *current;
        let Some((p, c)) = self.previous.as_ref().and_then(|p| p.records.get(&id)).zip(
            self.current
                .as_ref()
                .and_then(|current| current.records.get(&id)),
        ) else {
            return out;
        };
        if p.generation != c.generation
            || p.record.source != c.record.source
            || p.record.flags != c.record.flags
            || !near(p.record.position, c.record.position)
        {
            return out;
        }
        out.position = position(p.record.position, c.record.position, t);
        out.h38 = t.unsigned(u32::from(p.record.h38), u32::from(c.record.h38)) as u16;
        out.h3c = (angle(
            i32::from(p.record.h3c) << 12,
            i32::from(c.record.h3c) << 12,
            t,
        ) >> 12) as u16;
        out.channels = std::array::from_fn(|i| {
            t.unsigned(
                u32::from(p.record.channels[i]),
                u32::from(c.record.channels[i]),
            ) as u8
        });
        out
    }

    /// Current presentation generation of an active record slot. A recycle/create
    /// inside one frame increments it even when every payload byte is equal.
    pub fn record_generation(&self, id: u16) -> Option<u64> {
        self.current
            .as_ref()
            .and_then(|current| current.records.get(&id))
            .map(|r| r.generation)
    }

    /// Sample one active record for independent diagnostics through the same sampler
    /// used by rendering. The source pool remains immutable.
    pub fn effect(
        &self,
        scene: &PlayerPreview,
        id: u16,
        t: Alpha,
    ) -> Result<Option<Record>, PlayerError> {
        self.validate(scene)?;
        let Some(effect) = self
            .current
            .as_ref()
            .and_then(|current| current.records.get(&id))
        else {
            return Ok(None);
        };
        Ok(Some(self.record(id, &effect.record, t)))
    }
    /// Compose a fractional picture through the ordinary static/actor/effect/UI passes.
    /// Alpha1 calls ordinary render exactly; every other path borrows the World immutably.
    pub fn render(
        &self,
        scene: &PlayerPreview,
        t: Alpha,
        clut_rule: ClutRule,
    ) -> Result<Framebuffer, PlayerError> {
        self.validate(scene)?;
        if scene.mode != PlayerRender::Model {
            return Err(error("interpolation requires model render mode"));
        }
        if self.previous.is_none() || t.numerator == t.denominator {
            return scene.render(clut_rule);
        }
        let mut inputs = DrawInputs::current(scene);
        inputs.camera = self.camera(scene, t)?;
        for &object in &scene.world.object_order {
            if let Some(sample) = self.actor(scene, object, t)? {
                inputs.actors.insert(
                    object,
                    ActorInputs {
                        matrix: sample.matrix,
                        frames: sample.frames,
                        opacity: sample.opacity,
                    },
                );
            }
        }
        if let Some(fx) = &scene.world.effects {
            for id in fx.pool.list(fx.pool.active)? {
                if let Some(r) = self.effect(scene, id, t)? {
                    inputs.effects.insert(
                        id,
                        EffectInputs {
                            position: r.position,
                            size: r.h38,
                            angle: r.h3c,
                            channels: r.channels,
                        },
                    );
                }
            }
        }
        // Conservative presentation-only union, preserving current ordering.
        if let (Some(p), Some(c)) = (&self.previous, &self.current)
            && p.same_epoch(c)
        {
            for &item in &p.elements {
                if !inputs.elements.contains(&item) {
                    inputs.elements.push(item);
                }
            }
        }
        scene.render_inputs(&inputs, clut_rule)
    }
}
fn unblended_picture(scene: &PlayerPreview) -> bool {
    matches!(&scene.world,SceneWorld::Native(native) if native.loading_pixels().is_some() || native.memory_menu_active() || native.card_analysis_ui_active() || native.chapter_ui_active())
}
fn compatible_animation(a: &animation::Input, b: &animation::Input) -> bool {
    // The reached source clocks advance forward. Decreases are explicit loop/
    // rewind/reverse discontinuities and snap instead of traversing unrelated keys.
    a.record == b.record
        && a.overlay == b.overlay
        && a.secondary == b.secondary
        && b.frames.main >= a.frames.main
        && a.frames
            .overlay
            .zip(b.frames.overlay)
            .is_none_or(|(a, b)| b >= a)
        && a.frames
            .secondary
            .zip(b.frames.secondary)
            .is_none_or(|(a, b)| b >= a)
}
