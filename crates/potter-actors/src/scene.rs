//! The frame of the controllable state (`fn_00010720` input, the tick loop `fn_00028B80` of the
//! state-2 update `fn_000292C0`, the camera, the frame end `fn_0005A66C`) over the ported actors, and
//! the per-tick object phase (`fn_0003AC34`).

use crate::camera::{self, Camera};
use crate::effects::{EffectEvent, RecordRequest};
use crate::input::{self, MapperOutput, PadKind};
use crate::natives::SoundRequest;
use crate::value::Value;
use crate::visibility::{self, PassReport};
use crate::vm::{self, Observer};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, anim, physics, post, props, unsupported};

/// What the host supplies for one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInput {
    /// The pad halfword the mapper reads (`[0x0007DEA8 + 6]`, active low: `0xFFFF` = nothing held).
    pub buttons: u16,
    /// Vsyncs from the previous frame end to this one (`[0x0007FBF4] - [0x0007F278]` at
    /// `0x0005A6D0`): the host's pacing, which the original accumulator turns into logic ticks.
    pub vsync_delta: u32,
}

/// What one frame produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameReport {
    /// Logic ticks the accumulator allowed this frame.
    pub ticks: u32,
    /// The mapper outputs.
    pub mapper: MapperOutput,
    /// The camera of the frame.
    pub camera: Camera,
    /// The sound requests of the frame's ticks, in order.
    pub sound: Vec<SoundRequest>,
    /// The dynamic light requests (op `0x152`) of the frame's ticks, in order.
    pub lights: Vec<crate::natives::LightRequest>,
    /// The record-list requests the frame's ticks recorded without a record pool, in order.
    pub record_requests: Vec<RecordRequest>,
    /// What the record lists did in the frame's ticks (with a record pool), in order.
    pub effects: Vec<EffectEvent>,
    /// The draw pass's actor visibility of the frame (the bits the next frame's ticks read).
    pub visibility: Option<PassReport>,
    /// The face texture swaps and undos of the frame's ticks, in order (`crate::material`).
    pub materials: Vec<crate::material::MaterialEvent>,
    /// The frame draw's tail (`crate::frame_tail`): its `rand()` and the color set it may advance.
    /// The draw passes of this frame read `color_before`; the next frame's read `color_after`.
    /// Absent for frontend frames, which never call20270.
    pub tail: Option<crate::frame_tail::TailEvent>,
}

/// Callbacks at the phase boundaries of a frame (verification inputs and instrumentation); every
/// method defaults to nothing.
pub trait Hooks: Observer {
    /// Before the edges of a tick (`0x00028BD0`).
    fn before_tick(&mut self, _world: &mut World) -> Result<(), ActorError> {
        Ok(())
    }
    /// After phase 1 (objects), 2 (physics) or 3 (post) of a tick.
    fn after_phase(&mut self, _world: &mut World, _phase: u32) -> Result<(), ActorError> {
        Ok(())
    }
}

/// No callbacks.
pub struct NoHooks;

impl Observer for NoHooks {
    fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
}

impl Hooks for NoHooks {}

/// The player's heading `[obj+0x28]` the mapper reads through `[0x0007DCA0]` (`0x00013850`).
fn player_heading(world: &World) -> Result<Option<i32>, ActorError> {
    match props::object_word(world, world.player, 0x28)? {
        Value::Int(v) => Ok(Some(v)),
        Value::Ptr(_) => Err(ActorError::Kind("player heading is a pointer".into())),
    }
}

/// One frame: the mapper on the pad halfword (`fn_00013208`, from `fn_00010720`); the tick loop
/// (`fn_00028B80`: with `[0x0007DBB8] != 2` exactly one tick, else while the accumulator holds `0x100`:
/// edges `fn_00013B20`, objects `fn_0003AC34`, physics `fn_0003AF0C`, post `fn_0003B44C`, then the
/// record update `fn_0005588C` ([`crate::effects::tick`]), accumulator `-= 0x100`); the camera eye
/// (`fn_00024C64`) and view matrix (`fn_00013D40`); the actor visibility of the draw pass
/// (`fn_00028D7C`: `fn_0001A9D0`, `fn_0001B034`, `fn_00020270`, [`visibility::draw_pass`]); the
/// frame end's accumulator update
/// (`0x0005A6BC..0x0005A744`: `+= vsyncs << 7` when the flag is set, else `= 0x100`; the flag is
/// `vsyncs << 7 > 0x100`; at most `0x200`). The draw pass ends its actor pass `fn_00020270` (reached
/// through `fn_0003BD1C` and `fn_00022AB0` whenever `fn_00028D7C` runs) with the tail of
/// [`crate::frame_tail`]: one `rand()` of the shared LCG and the color set `[0x0007DC0C]` (task 020);
/// it runs here once per simulated frame, never in a host's render or capture. The once-per-frame
/// calls `fn_0003B954` and `fn_00053088` after the tick loop (`0x00028C2C`, `0x00028C34`) are not
/// ported, nor is the frame draw's record consumer `fn_00055D10` (the host draws the records).
pub fn frame(
    world: &mut World,
    input: FrameInput,
    hooks: &mut dyn Hooks,
) -> Result<FrameReport, ActorError> {
    if world.engine.word(0x0007_DBD0)? != 0 {
        return unsupported("paused update ([0x0007DBD0] != 0, 0x00028B8C)");
    }
    let heading = player_heading(world)?;
    let e = &world.engine;
    let mapper = input::map_digital(
        &world.tables,
        input.buttons,
        PadKind::Digital,
        e.thresholds,
        e.camera_angles[1],
        heading,
        e.mapper.mode,
    )?;
    world.engine.mapper = mapper;
    world.sound.clear();
    world.light_requests.clear();
    world.record_requests.clear();
    if let Some(fx) = world.effects.as_mut() {
        fx.events.clear();
    }
    world.materials.take_events();
    if world.engine.word(0x0007_DBB8)? != 2 {
        world.engine.accumulator = 0x100;
    }
    let mut ticks = 0;
    while world.engine.accumulator >= 0x100 {
        hooks.before_tick(world)?;
        let actions = world.engine.mapper.actions;
        world.engine.edges.tick(actions);
        objects_phase(world, hooks)?;
        hooks.after_phase(world, 1)?;
        physics::physics_phase(world)?;
        hooks.after_phase(world, 2)?;
        post::post_phase(world)?;
        hooks.after_phase(world, 3)?;
        crate::effects::tick(world)?;
        world.engine.accumulator -= 0x100;
        ticks += 1;
    }
    let camera = camera::frame_camera(world)?;
    let visibility = visibility::draw_pass(world, &camera)?;
    // fn_00028D7C ran (draw_pass stops on its skips): its actor pass ends with the tail (0x000229F0)
    let pause = world.engine.word(crate::frame_tail::PAUSE)?;
    if !crate::frame_tail::reached(world.engine.word(0x0007_DBB8)?, pause) {
        return unsupported(
            "frame draw skipped before the tail (fn_00028D7C, 0x00028D80..0x00028DA4)",
        );
    }
    let mut tail_state = world.frame_tail;
    let tail = crate::frame_tail::run(&mut world.lcg(), &mut tail_state, pause);
    world.frame_tail = tail_state;
    let elapsed = input.vsync_delta.wrapping_shl(7);
    let e = &mut world.engine;
    e.accumulator = if e.accumulate {
        e.accumulator.wrapping_add(elapsed)
    } else {
        0x100
    };
    e.accumulate = (elapsed as i32) > 0x100;
    if e.accumulator > 0x200 {
        e.accumulator = 0x200;
    }
    Ok(FrameReport {
        ticks,
        mapper,
        camera,
        sound: std::mem::take(&mut world.sound),
        lights: std::mem::take(&mut world.light_requests),
        record_requests: std::mem::take(&mut world.record_requests),
        effects: world
            .effects
            .as_mut()
            .map(|fx| std::mem::take(&mut fx.events))
            .unwrap_or_default(),
        visibility: Some(visibility),
        materials: world.materials.take_events(),
        tail: Some(tail),
    })
}

/// One pass of `fn_0003AC34` over the ported actors, in object-list order: the tick counter
/// `[0x0007FBF8]` is incremented at the start (`0x0003AC50..0x0003AC74`) and the face texture swaps
/// of the last tick are undone (`fn_00039DC8` at `0x0003AC88`, [`crate::material::undo`]), the pair-list
/// rebuild request `[0x0007E530]` is cleared (`0x0003ACA4`, [`crate::pairs`]), and the property-98
/// subject cache is invalidated (`0x0003AC9C`) without clearing its result words; an actor with
/// `[obj+0x9C] & 4` is removed through [`crate::lifecycle::remove`] with its current voice mask, while
/// `([obj+0xA0] & 0x18000) == 0x18000` or `([obj+0xA0] & 0x880) == 0x880` skips the update
/// (`0x0003ACC0..0x0003AD44`); otherwise its animation advances (`fn_0003A2B0`), its event slots run
/// (`fn_0003A820`), its script runs (`fn_0003C1BC`), and `[obj+0xE0]`, `[obj+0x130]` (halfword) are
/// cleared (`0x0003AD90`, `0x0003AD94`).
pub fn objects_phase(world: &mut World, obs: &mut dyn Observer) -> Result<(), ActorError> {
    world.engine.tick_counter = world.engine.tick_counter.wrapping_add(1);
    crate::material::undo(world)?;
    // 0x0003ACA4: the pair-list rebuild request is cleared (crate::pairs).
    world.engine.pair_request = 0;
    // 0x0003AC9C: only the shared property-98 subject is invalidated here.
    world.property_98.reset_cached_subject();
    let mut object = world.first_object();
    while let Some(current) = object {
        // 3ACC4/3ACD0 saves this object's next link before callbacks; 3AD9C resumes it.
        // A callback may relink other entries reached later, so do not snapshot the whole list.
        object = world.next_object(current);
        let Some(a) = world.actor_of(current) else {
            continue;
        };
        if !matches!(
            world.objects.get(world.actor(a)?.object),
            Some(ObjectEntry::Ported(_))
        ) {
            continue;
        }
        let ac = world.actor(a)?;
        let f9c = ac.obj.u32(0x9C)?;
        if f9c & 0x4 != 0 {
            let voice_mask = ac.obj.u32(0xB8)?;
            crate::lifecycle::remove(world, a, voice_mask)?;
            continue;
        }
        let a0 = ac.obj.u32(0xA0)?;
        if a0 & 0x4000_0000 != 0 {
            return unsupported("visibility inherited from [obj+0xD8] ([obj+0xA0] & 0x40000000)");
        }
        if a0 & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880 {
            continue;
        }
        world.rng_actor = Some(a);
        anim::advance(world, a)?;
        anim::events(world, a)?;
        vm::run(world, a, obs)?;
        world.rng_actor = None;
        let ac = world.actor_mut(a)?;
        ac.obj.set_value(0xE0, Value::ZERO)?;
        ac.obj.set_u16(0x130, 0)?;
    }
    Ok(())
}
