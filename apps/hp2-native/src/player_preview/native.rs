//! Resource-derived native scene factory and simulation adapter.
use super::*;
use crate::native_startup::NativeScene;
use hp2_potter_actors::{
    initial_execution::SoundZoneInputs, startup_driver::FrameInput as NativeFrameInput,
};
/// Storage for exactly one simulation World. Native startup also retains its actual services.
pub enum SceneWorld {
    /// Resource/reset/constructor-derived scene, with one retained VM/scheduler/current owner.
    Native(Box<NativeScene>),
}
impl std::ops::Deref for SceneWorld {
    type Target = World;
    fn deref(&self) -> &World {
        match self {
            Self::Native(s) => &s.parts.world,
        }
    }
}
impl std::ops::DerefMut for SceneWorld {
    fn deref_mut(&mut self) -> &mut World {
        match self {
            Self::Native(s) => &mut s.parts.world,
        }
    }
}
fn frame_input(pad: Pad, vsyncs: u32) -> NativeFrameInput {
    NativeFrameInput {
        buttons: pad.buttons(),
        host_vsyncs: Some(vsyncs),
        tick_limit: 16,
        zone: SoundZoneInputs {
            parameter_address: 0x807FFB00,
            budget: 128,
        },
        sound: hp2_potter_actors::sound_native_tick::Limits {
            nodes: 64,
            callbacks_per_node: 64,
            dispatch: 1024,
        },
    }
}
fn failure(e: impl std::fmt::Display) -> PlayerError {
    PlayerError::Slice(ActorError::Range(format!("native preview: {e}")))
}
struct EffectInputs<'a> {
    shapes: &'a Shapes,
    mark_tail: Option<&'a effect_draw::NativeMarkTail>,
}
/// Validate the same native draw inventory used for presentation. Source visibility,
/// model flags and bounds decide which active objects produce packets.
fn draws(
    world: &mut World,
    assets: &Assets,
    camera: &Camera,
    targets: &[u32; 3],
    effects: EffectInputs<'_>,
    visibility: &hp2_potter_actors::visibility::PassReport,
    all_models: bool,
) -> Result<Option<hp2_potter_actors::sky::Frame>, ActorError> {
    let view = render::View {
        camera: Matrix {
            m: camera.rotation,
            t: camera.translation,
        },
        screen: world.engine.static_screen,
        range: world.visibility.range,
        rgbc: render::OBSERVED_RGBC,
        // This callback precedes the frame tail; presentation retains this same color_before.
        color_set_global: world.frame_tail.color_set,
    };
    let _draw_or_source_skip = render::draw_object_frame(world, assets, world.player, &view)?;
    for i in 0..world.object_order.len() {
        let index = *world
            .object_order
            .get(i)
            .ok_or_else(|| ActorError::Range("draw object order".into()))?;
        if index == world.player {
            continue;
        }
        if all_models
            || world
                .guest
                .objects
                .get(index)
                .is_some_and(|address| targets.contains(address))
            || dialogue_model(world, index)?
        {
            let _draw_or_source_skip = render::draw_object_frame(world, assets, index, &view)?;
        }
    }
    if let Some(fx) = &world.effects {
        effect_draw::draw(
            &fx.pool,
            &Inputs {
                shapes: effects.shapes,
                tables: &world.tables,
                textures: &world.materials,
                view: &effect_draw::View {
                    camera: view.camera,
                    screen: view.screen,
                },
                marks: &Marks {
                    native_world: Some(world),
                    native_tail: effects.mark_tail,
                    grid: &world.visibility,
                    marked: &visibility.marked,
                },
            },
        )?;
    }
    hp2_potter_actors::sky::advance(world, assets)
}
impl PlayerPreview {
    /// Constructs the fresh root and its first language frame for the boot boundary.
    pub(super) fn load_boot_root(cue: &Path, trace: bool) -> Result<Self, PlayerError> {
        let mut level = LevelPreview::load(cue).map_err(PlayerError::Preview)?;
        let native = crate::native_startup::Root::new(cue)?.into_scene()?;
        level.adopt_native(&native).map_err(PlayerError::Preview)?;
        Self::bind_native_entry(cue, trace, level, native)
    }
    /// Executes the same fresh root only after the SLUS BIOS Exec service has completed.
    pub(crate) fn load_after_loader(cue: &Path) -> Result<Self, PlayerError> {
        let mut scene = Self::load_boot_root(cue, false)?;
        scene.native_start = checkpoint::Start::Boot;
        Ok(scene)
    }
    fn bind_native_entry(
        cue: &Path,
        trace: bool,
        level: LevelPreview,
        mut native: crate::native_startup::NativeScene,
    ) -> Result<Self, PlayerError> {
        let assets = Assets::new(
            native.script_image().parsed(),
            native.script_image().bytes(),
            native.parts.world.visibility.environment,
        )?;
        let base = native.object_layout().primary_base;
        let targets = [base + 102 * 0x16C, base + 145 * 0x16C, base + 142 * 0x16C];
        let shapes = Shapes::new(level.executable())?;
        let mut last_dialogue = Vec::new();
        let mut sky = None;
        let report = native
            .frame_observed_with_tail(
                frame_input(Pad::default(), 2),
                |world, camera, visibility, mark_tail| {
                    sky = draws(
                        world,
                        &assets,
                        camera,
                        &targets,
                        EffectInputs {
                            shapes: &shapes,
                            mark_tail,
                        },
                        visibility,
                        true,
                    )?;
                    Ok(())
                },
                |_| {},
                |_, _, run| capture_dialogue(&mut last_dialogue, run),
            )
            .map_err(failure)?;
        let w = &native.parts.world;
        let globals = PassGlobals {
            near: w.engine.word(0x7F72C)? as i32,
            far: w.engine.static_far,
            lod_distance_sq: w.engine.word(0x7E4D8)?,
            color_set_global: report.tail.color_before,
        };
        let light_tables = WorldLightTables::new(level.executable())?;
        let light_requests = std::mem::take(&mut native.parts.world.light_requests);
        let audio = native
            .parts
            .vm
            .take_audio()
            .map(
                |batch| hp2_potter_actors::sound_native_machine::AudioBatch {
                    features: batch.features,
                    clock: batch.clock,
                    ..Default::default()
                },
            )
            .unwrap_or_default();
        if !trace {
            native.parts.initial.disable_diagnostic_retention();
            compact(&mut native)?;
        }
        Ok(Self {
            level,
            world: SceneWorld::Native(Box::new(native)),
            camera: report.camera,
            globals,
            assets,
            mode: PlayerRender::Model,
            effects: EffectLayer::On,
            marks: report.visibility.marked.clone(),
            selection: report.visibility.selection.clone(),
            shapes,
            light_tables,
            light_requests,
            pictures: std::cell::RefCell::default(),
            frames: 1,
            ticks: report.ticks as u64,
            native_cue: Some(cue.to_path_buf()),
            memory_card: None,
            native_trace: trace,
            audio,
            native_start: checkpoint::Start::Courtyard,
            native_reset: None,
            draw_targets: targets,
            draw_all_models: true,
            last_dialogue,
            sky,
        })
    }
    /// Whether this scene owns native startup services rather than the historical checkpoint.
    pub fn is_native(&self) -> bool {
        matches!(self.world, SceneWorld::Native(_))
    }
    /// Rebuild a native reset from checked resources. A failed reset preserves the previous scene.
    pub fn try_reset(&mut self) -> Result<(), PlayerError> {
        if let Some(cue) = &self.native_cue {
            let mut fresh = match self.native_start {
                checkpoint::Start::AfterAttic => Self::load_after_attic(cue)?,
                checkpoint::Start::Boot | checkpoint::Start::Loader => {
                    if self.native_trace {
                        Self::load_start_traced(cue, checkpoint::Start::Boot)?
                    } else {
                        Self::load_start(cue, checkpoint::Start::Boot)?
                    }
                }
                checkpoint::Start::Courtyard
                | checkpoint::Start::Menu
                | checkpoint::Start::AfterBarrels
                | checkpoint::Start::AfterCard
                | checkpoint::Start::AfterArthur
                | checkpoint::Start::AfterGloves
                | checkpoint::Start::AfterGarden
                | checkpoint::Start::AfterDuel
                | checkpoint::Start::AfterForest
                | checkpoint::Start::AfterGinny
                | checkpoint::Start::AfterFloo
                | checkpoint::Start::AfterCar
                | checkpoint::Start::AfterWillow
                | checkpoint::Start::AfterCastle
                | checkpoint::Start::AfterCommonRoom
                | checkpoint::Start::AfterFrontDoor
                | checkpoint::Start::AfterHerbology
                | checkpoint::Start::AfterQuidditch
                | checkpoint::Start::AfterSlug
                | checkpoint::Start::AfterLockhart
                | checkpoint::Start::AfterDeathday
                | checkpoint::Start::AfterPotions
                | checkpoint::Start::AfterBoomslang
                | checkpoint::Start::AfterMatchIntro
                | checkpoint::Start::AfterMatch
                | checkpoint::Start::AfterApothecary
                | checkpoint::Start::AfterMenagerie
                | checkpoint::Start::AfterBrewing
                | checkpoint::Start::AfterPolyjuice
                | checkpoint::Start::AfterSlytherin
                | checkpoint::Start::AfterMyrtle
                | checkpoint::Start::AfterLumos
                | checkpoint::Start::AfterDwarfChase
                | checkpoint::Start::AfterSneak
                | checkpoint::Start::AfterDarkForest
                | checkpoint::Start::AfterAragog
                | checkpoint::Start::AfterChamberEntry
                | checkpoint::Start::AfterChamberSlide
                | checkpoint::Start::AfterLockhartDuel
                | checkpoint::Start::AfterChamberTunnels
                | checkpoint::Start::AfterCredits => {
                    let bytes = self
                        .native_reset
                        .as_ref()
                        .ok_or_else(|| failure("native gameplay reset state missing"))?;
                    let mut restored = Self::from_native_checkpoint(cue, bytes)?;
                    restored.native_start = self.native_start;
                    restored.native_reset = Some(bytes.clone());
                    restored
                }
            };
            if let Some(path) = &self.memory_card {
                fresh.attach_memory_card(path)?;
            }
            fresh.mode = self.mode;
            fresh.effects = self.effects;
            *self = fresh;
            Ok(())
        } else {
            Err(failure("native CUE path missing"))
        }
    }
    pub(super) fn step_native(
        &mut self,
        pad: Pad,
        vsyncs: u32,
    ) -> Result<FrameReport, PlayerError> {
        {
            let SceneWorld::Native(native) = &mut self.world;
            native.parts.vm.set_pad_axes(pad.axes);
        }
        if let SceneWorld::Native(native) = &mut self.world
            && let Some(mapper) = native.next_loading_picture()?
        {
            self.last_dialogue.clear();
            self.sky = None;
            self.audio = native.parts.vm.take_audio().unwrap_or_default();
            self.frames += 1;
            return Ok(FrameReport {
                ticks: 0,
                mapper,
                camera: self.camera,
                sound: Vec::new(),
                lights: Vec::new(),
                record_requests: Vec::new(),
                effects: Vec::new(),
                visibility: None,
                materials: Vec::new(),
                tail: None,
            });
        }
        let transition_frame = if transition_frame_due(&self.world.engine.words)? {
            let frame = self.render_inputs_policy(
                &presentation::DrawInputs::current(self),
                ClutRule::Retail9Bit,
                false,
            )?;
            let rect = self
                .ui_frame()?
                .ok_or_else(|| failure("transition draw buffer missing"))?
                .draw
                .rect()
                .map_err(PlayerError::Preview)?;
            Some((rect, frame))
        } else {
            None
        };
        let SceneWorld::Native(native) = &mut self.world;
        if native.game_over_active() || native.memory_menu_active() {
            let (mapper, left, mut audio) = if native.game_over_active() {
                native.game_over_frame(pad.buttons(), vsyncs)?
            } else {
                native.memory_menu_frame(pad.buttons(), vsyncs)?
            };
            self.last_dialogue.clear();
            self.sky = None;
            if left {
                native.reload()?;
                self.level
                    .adopt_native(native)
                    .map_err(PlayerError::Preview)?;
                self.assets = Assets::new(
                    native.script_image().parsed(),
                    native.script_image().bytes(),
                    native.parts.world.visibility.environment,
                )?;
                self.draw_all_models = true;
                self.draw_targets = [0; 3];
                let report = self.step_native(pad, vsyncs)?;
                audio.pcm.append(&mut self.audio.pcm);
                audio.key_ons.append(&mut self.audio.key_ons);
                audio.features = self.audio.features.clone();
                audio.clock = self.audio.clock;
                self.audio = audio;
                return Ok(report);
            }
            self.audio = audio;
            if !self.native_trace {
                if native.game_over_active() {
                    native.compact_game_over_diagnostics()?;
                } else {
                    compact(native)?;
                }
            }
            self.frames += 1;
            return Ok(FrameReport {
                ticks: 0,
                mapper,
                camera: self.camera,
                sound: Vec::new(),
                lights: Vec::new(),
                record_requests: Vec::new(),
                effects: Vec::new(),
                visibility: None,
                materials: Vec::new(),
                tail: None,
            });
        }
        let assets = &self.assets;
        let targets = self.draw_targets;
        let all_models = self.draw_all_models;
        self.last_dialogue.clear();
        let last_dialogue = &mut self.last_dialogue;
        let mut sky = None;
        let outcome = native
            .frame_until_leave_with_tail(
                frame_input(pad, vsyncs),
                |world, camera, visibility, mark_tail| {
                    sky = draws(
                        world,
                        assets,
                        camera,
                        &targets,
                        EffectInputs {
                            shapes: &self.shapes,
                            mark_tail,
                        },
                        visibility,
                        all_models,
                    )?;
                    Ok(())
                },
                |_| {},
                |_, _, run| capture_dialogue(last_dialogue, run),
            )
            .map_err(failure)?;
        if matches!(
            outcome,
            hp2_potter_actors::startup_driver::FrameOutcome::WaitingUi
                | hp2_potter_actors::startup_driver::FrameOutcome::UiOnly
        ) {
            self.audio = native.parts.vm.take_audio().unwrap_or_default();
            if !self.native_trace {
                compact(native)?;
            }
            self.frames += 1;
            return Ok(FrameReport {
                ticks: 0,
                mapper: native.parts.world.engine.mapper,
                camera: self.camera,
                sound: Vec::new(),
                lights: Vec::new(),
                record_requests: Vec::new(),
                effects: Vec::new(),
                visibility: None,
                materials: Vec::new(),
                tail: None,
            });
        }
        if let hp2_potter_actors::startup_driver::FrameOutcome::Frontend { left } = outcome {
            if left {
                native.reload()?;
                self.level
                    .adopt_native(native)
                    .map_err(PlayerError::Preview)?;
                self.assets = Assets::new(
                    native.script_image().parsed(),
                    native.script_image().bytes(),
                    native.parts.world.visibility.environment,
                )?;
                return self.step_native(pad, vsyncs);
            }
            self.sky = None;
            self.audio = native.parts.vm.take_audio().unwrap_or_default();
            if !self.native_trace {
                compact(native)?;
            }
            self.frames += 1;
            return Ok(FrameReport {
                ticks: 0,
                mapper: native.parts.world.engine.mapper,
                camera: self.camera,
                sound: Vec::new(),
                lights: Vec::new(),
                record_requests: Vec::new(),
                effects: Vec::new(),
                visibility: None,
                materials: Vec::new(),
                tail: None,
            });
        }
        // 11474/11598 still executes this OT's native UI. Its GPU has no world pixels and
        // uses the historical emulator CLUT policy, whereas the completed CPU picture uses
        // retail VRAM addressing. Install the whole source-frame result after that draw,
        // before the following 11668 StoreImage. No presentation history supplies this frame.
        finish_transition_frame(
            transition_frame,
            matches!(
                &outcome,
                hp2_potter_actors::startup_driver::FrameOutcome::Presented(_)
            ),
            |rect, words| native.import_transition_frame(rect, words),
        )?;
        let (report, leave_ticks) = match outcome {
            hp2_potter_actors::startup_driver::FrameOutcome::UiOnly
            | hp2_potter_actors::startup_driver::FrameOutcome::WaitingUi
            | hp2_potter_actors::startup_driver::FrameOutcome::Frontend { .. } => {
                return Err(failure("frontend outcome already consumed"));
            }
            hp2_potter_actors::startup_driver::FrameOutcome::Presented(report) => (report, 0),
            hp2_potter_actors::startup_driver::FrameOutcome::Left(leave) => {
                let loading_mapper = native.parts.world.engine.mapper;
                native.reload()?;
                if native.game_over_active()
                    || native.memory_menu_active()
                    || native.parts.world.engine.word(0x7DBB8).ok() == Some(11)
                {
                    if native.memory_menu_active()
                        || native.parts.world.engine.word(0x7DBB8).ok() == Some(11)
                    {
                        self.level
                            .adopt_native(native)
                            .map_err(PlayerError::Preview)?;
                        self.assets = Assets::new(
                            native.script_image().parsed(),
                            native.script_image().bytes(),
                            native.parts.world.visibility.environment,
                        )?;
                    }
                    return self.step_native(pad, vsyncs);
                }
                self.draw_all_models = true;
                self.draw_targets = [0; 3];
                self.level
                    .adopt_native(native)
                    .map_err(PlayerError::Preview)?;
                self.assets = Assets::new(
                    native.script_image().parsed(),
                    native.script_image().bytes(),
                    native.parts.world.visibility.environment,
                )?;
                if native.has_loading_pictures() {
                    native.set_loading_mapper(loading_mapper);
                    let ticks = u32::try_from(leave.ticks).map_err(failure)?;
                    let mut report = self.step_native(pad, vsyncs)?;
                    report.ticks = report
                        .ticks
                        .checked_add(ticks)
                        .ok_or_else(|| failure("loading tick count overflow"))?;
                    self.ticks += u64::from(ticks);
                    return Ok(report);
                }
                let assets = &self.assets;
                let report = native
                    .frame_observed_with_tail(
                        frame_input(pad, vsyncs),
                        |world, camera, visibility, mark_tail| {
                            sky = draws(
                                world,
                                assets,
                                camera,
                                &targets,
                                EffectInputs {
                                    shapes: &self.shapes,
                                    mark_tail,
                                },
                                visibility,
                                true,
                            )?;
                            Ok(())
                        },
                        |_| {},
                        |_, _, run| capture_dialogue(last_dialogue, run),
                    )
                    .map_err(failure)?;
                (report, leave.ticks)
            }
        };
        self.sky = sky;
        let world = &mut native.parts.world;
        self.globals = PassGlobals {
            near: world.engine.word(0x7F72C)? as i32,
            far: world.engine.static_far,
            lod_distance_sq: world.engine.word(0x7E4D8)?,
            color_set_global: report.tail.color_before,
        };
        let report = FrameReport {
            // This application step may cross two source outer-frame invocations. Count the
            // completed old-scene prefix as well; it has no5A66C presentation of its own.
            ticks: u32::try_from(
                report
                    .ticks
                    .checked_add(leave_ticks)
                    .ok_or_else(|| failure("transition tick count overflow"))?,
            )
            .map_err(failure)?,
            mapper: world.engine.mapper,
            camera: report.camera,
            sound: std::mem::take(&mut world.sound),
            lights: std::mem::take(&mut world.light_requests),
            record_requests: std::mem::take(&mut world.record_requests),
            effects: world
                .effects
                .as_mut()
                .map(|fx| std::mem::take(&mut fx.events))
                .unwrap_or_default(),
            visibility: Some(report.visibility),
            materials: world.materials.take_events(),
            tail: Some(report.tail),
        };
        self.camera = report.camera;
        if let Some(visibility) = &report.visibility {
            self.marks.clone_from(&visibility.marked);
            self.selection = visibility.selection.clone();
        }
        self.light_requests.clone_from(&report.lights);
        if let Some(tail) = report.tail {
            self.globals.color_set_global = tail.color_before;
        }
        self.frames += 1;
        self.ticks += u64::from(report.ticks);
        self.audio = native.parts.vm.take_audio().unwrap_or_default();
        if !self.native_trace
            && let SceneWorld::Native(native) = &mut self.world
        {
            compact(native)?;
        }
        Ok(report)
    }
}

fn finish_transition_frame(
    frame: Option<(hp2_psx_gpu_subset::Rect, Framebuffer)>,
    presented: bool,
    import: impl FnOnce(hp2_psx_gpu_subset::Rect, &[u16]) -> Result<(), hp2_potter_actors::ActorError>,
) -> Result<(), PlayerError> {
    if let Some((rect, frame)) = frame {
        if !presented {
            return Err(failure("transition source frame did not present"));
        }
        import(rect, frame.words())?;
    }
    Ok(())
}

fn compact(native: &mut NativeScene) -> Result<(), PlayerError> {
    if let Some(history) = native.parts.world.progress_history.as_mut() {
        history.compact_diagnostics()?;
    }
    native.parts.initial.discard_live_diagnostics();
    if let Some(frames) = native.parts.world.heap.frame_blocks_mut() {
        frames.discard_diagnostics();
    }
    native.parts.vm.discard_native_diagnostics()?;
    Ok(())
}

impl PlayerPreview {
    /// Snapshot the current physical UI buckets and actual font uploads. This only borrows
    /// retained owners: no layout, glyph-cache touch, DMA, sound or script work runs here.
    pub(super) fn ui_frame(
        &self,
    ) -> Result<Option<crate::level_preview::UiFrame<'_>>, PlayerError> {
        let SceneWorld::Native(native) = &self.world;
        let initial = &native.parts.vm;
        let text = initial
            .text_owner()
            .ok_or_else(|| failure("text owner missing"))?;
        let graphics = initial.graphics_for_world(&native.parts.world)?;
        let vram = graphics
            .gpu()
            .stream()
            .ok_or_else(|| failure("GP0 receiver missing"))?
            .gpu()
            .vram();
        let font = text.cache().font();
        let position = font.vram();
        let clut = hp2_potter_language_frame::text::text_clut_at(position);
        let mut rects = vec![
            hp2_psx_gpu_subset::Rect {
                x: position.x as u16,
                y: position.y as u16,
                w: hp2_potter_language_frame::text::FONT_W,
                h: hp2_potter_language_frame::text::FONT_H,
            },
            hp2_psx_gpu_subset::Rect {
                x: clut.x,
                y: clut.y,
                w: clut.w,
                h: clut.h,
            },
        ];
        rects.extend(
            font.icon_transfers
                .iter()
                .map(|t| hp2_psx_gpu_subset::Rect {
                    x: t.x,
                    y: t.y,
                    w: t.w,
                    h: t.h,
                }),
        );
        let mut textures = Vec::new();
        for rect in rects {
            let mut words = Vec::with_capacity(rect.len());
            for y in u32::from(rect.y)..u32::from(rect.y) + u32::from(rect.h) {
                for x in u32::from(rect.x)..u32::from(rect.x) + u32::from(rect.w) {
                    let provenance = vram
                        .provenance(x, y)
                        .ok_or_else(|| failure("font texture bounds"))?;
                    words.push(if provenance == hp2_psx_gpu_subset::Provenance::Unwritten {
                        None
                    } else {
                        vram.word(x, y)
                    });
                }
            }
            textures.push((rect, words));
        }
        let globals = &native.parts.world.engine.words;
        let base = if initial.ui_select_waiting() || initial.ui_input_waiting() {
            0x851C4 + ((globals.read(0x141FC, 0x7DB50, 4)? ^ 1) << 12)
        } else {
            globals.read(0, 0x7FC00, 4)?
        };
        let (draw, other) = draw_buffers(globals, base)?;
        // 2FA08 links the death quads into bucket3; buckets1..0 hold the foreground UI.
        let frontend = matches!(globals.read(0x100E8, 0x7DBB8, 4)?, 1 | 4 | 5 | 8 | 10 | 11);
        let mut buckets =
            frontend.then(std::collections::BTreeMap::<u32, Vec<[Option<u8>; 4]>>::new);
        let mut bucket = 1023u32;
        let mut address =
            base.wrapping_add(if frontend || globals.read(0x28E1C, 0x7E148, 4)? != 255 {
                0xFFC
            } else {
                12
            });
        let mut visited = std::collections::BTreeSet::new();
        let mut words = Vec::new();
        while address != 0x74B40 {
            if address & 3 != 0 || !visited.insert(address) || visited.len() > 8192 {
                return Err(failure("invalid physical UI packet chain"));
            }
            if address >= base && address < base.wrapping_add(0x1000) {
                bucket = (address - base) / 4;
            }
            let tag = globals.read(0, address, 4)?;
            for i in 0..tag >> 24 {
                let word = globals.bytes(address.wrapping_add(4 + i * 4));
                words.push(word);
                if let Some(buckets) = &mut buckets {
                    // The source drawing environment is already applied to the composed frame.
                    if !AREA_PACKETS.contains(&address) && !OFFSET_PACKETS.contains(&address) {
                        buckets.entry(bucket).or_default().push(word);
                    }
                }
            }
            address = tag & 0xFFFFFF;
            if address == 0xFFFFFF {
                return Err(failure("UI chain missing source terminator"));
            }
        }
        let clear_rgb = if self.draw_all_models {
            let g = &native.parts.world.engine.words;
            Some(
                g.read(0, 0x7DE09, 1)?
                    | (g.read(0, 0x7DE0A, 1)? << 8)
                    | (g.read(0, 0x7DE0B, 1)? << 16),
            )
        } else {
            None
        };
        let scene_vram = if self.draw_all_models {
            Some(
                std::cell::Ref::filter_map(graphics, |g| g.gpu().stream().map(|s| s.gpu().vram()))
                    .map_err(|_| failure("GP0 receiver missing"))?,
            )
        } else {
            None
        };
        Ok(Some(crate::level_preview::UiFrame {
            world: &native.parts.world.static_world,
            textures,
            words,
            buckets,
            scene_vram,
            scene_records: Some(native.parts.world.materials.snapshot_records()),
            clear_rgb,
            draw,
            other,
            previous: None,
        }))
    }
}

/// `DR_AREA` packets `5F164` builds in graphics setup, for draw buffers 0 (y = 0) and 1 (y = 256).
const AREA_PACKETS: [u32; 2] = [0x7DDD8, 0x7DDE4];
/// `DR_OFFSET` packets `5F1E4` builds for the same two buffers.
const OFFSET_PACKETS: [u32; 2] = [0x7DD98, 0x7DDA4];

/// The drawing buffer of the presented ordering table and the other buffer. Present `11474`/`11598`
/// links `ot+0xFFC` → `DR_AREA[t]` → `DR_OFFSET[t]` → the old tail, so the GPU executes these
/// words before every bucket. A table no present has linked yet draws at y = 0 (the host default).
fn draw_buffers(
    globals: &hp2_potter_actors::engine_globals::Globals,
    ot: u32,
) -> Result<
    (
        crate::level_preview::DrawBuffer,
        Option<crate::level_preview::DrawBuffer>,
    ),
    PlayerError,
> {
    let packet = |area: u32, offset: u32| -> Result<_, PlayerError> {
        let words = |address: u32| -> Result<[u32; 2], PlayerError> {
            if globals.read(0, address, 4)? >> 24 != 2 {
                return Err(failure("drawing environment packet length"));
            }
            Ok([
                globals.read(0, address + 4, 4)?,
                globals.read(0, address + 8, 4)?,
            ])
        };
        let [start, end] = words(area)?;
        let [offset, nop] = words(offset)?;
        if start >> 24 != 0xE3 || end >> 24 != 0xE4 || offset >> 24 != 0xE5 || nop != 0 {
            return Err(failure("drawing environment packet commands"));
        }
        Ok(crate::level_preview::DrawBuffer {
            area_start: start,
            area_end: end,
            offset,
        })
    };
    let first = globals.read(0, ot.wrapping_add(0xFFC), 4)? & 0xFF_FFFF;
    let Some(index) = AREA_PACKETS.iter().position(|&a| a == first) else {
        return Ok((crate::level_preview::DrawBuffer::TOP, None));
    };
    if globals.read(0, first, 4)? & 0xFF_FFFF != OFFSET_PACKETS[index] {
        return Err(failure(
            "drawing area packet not followed by its offset packet",
        ));
    }
    let other = 1 - index;
    Ok((
        packet(AREA_PACKETS[index], OFFSET_PACKETS[index])?,
        Some(packet(AREA_PACKETS[other], OFFSET_PACKETS[other])?),
    ))
}

/// Models required by the selected original conversation: Ron's replacement constructor and
/// its two crate models. Selection follows active World owners, not reused guest addresses.
pub(super) fn dialogue_model(world: &World, index: usize) -> Result<bool, ActorError> {
    let Some(actor) = world.actor_of(index) else {
        return Ok(false);
    };
    Ok(matches!(
        world.actor(actor)?.obj.value(0xCC)?,
        hp2_potter_actors::value::Value::Ptr(hp2_potter_actors::value::Ptr::Dpsx(
            0x8248 | 0x13C54 | 0x14ADC
        ))
    ))
}

fn capture_dialogue(
    out: &mut Vec<(u32, u32, Option<u32>)>,
    run: &hp2_potter_actors::initial_execution::InitialRun,
) {
    for event in &run.natives {
        if let hp2_potter_actors::initial_execution::InitialNative::Dialogue {
            pc,
            operand,
            index,
        } = event
        {
            out.push((*pc, *operand, *index));
        }
    }
}
impl PlayerPreview {
    /// Completed dialogue calls from the last simulation frame: script PC, raw operand and
    /// zero-based resource index. Replaced every frame; presentation never appends observations.
    pub fn dialogue_calls(&self) -> &[(u32, u32, Option<u32>)] {
        &self.last_dialogue
    }
}

// 299A68 advances the non-drawing fade before 26568. The next frame still presents;
// the frame after that leaves before 5A66C. That last present displays this frame's draw buffer.
fn transition_frame_due(
    g: &hp2_potter_actors::engine_globals::Globals,
) -> Result<bool, PlayerError> {
    if g.read(0x27EA4, 0x7F3C0, 1)? == 0 {
        return Ok(false);
    }
    if g.read(0x26584, 0x7E160, 4)? != 5
        || g.read(0x2B4F0, 0x7DB58, 4)? != 0x29A68
        || g.read(0x26688, 0x7DB54, 1)? != 0
        || g.read(0x2B4DC, 0x7DBD0, 4)? == 2
    {
        return Ok(false);
    }
    let position = g.read(0x29A78, 0x7D14C, 4)?;
    let step = g.read(0x29A7C, 0x7D150, 4)?;
    let threshold = step.wrapping_shl(1).wrapping_add(0x100) as i32;
    Ok(g.read(0x29A68, 0x7D148, 4)? == 0
        && position.wrapping_add(step) as i32 <= threshold
        && position.wrapping_add(step.wrapping_mul(2)) as i32 > threshold)
}

#[cfg(test)]
mod transition_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    fn globals(position: u32) -> hp2_potter_actors::engine_globals::Globals {
        let mut g = hp2_potter_actors::engine_globals::Globals::default();
        for (a, w, v) in [
            (0x7F3C0, 1, 1),
            (0x7E160, 4, 5),
            (0x7DB58, 4, 0x29A68),
            (0x7DB54, 1, 0),
            (0x7DBD0, 4, 0),
            (0x7D148, 4, 0),
            (0x7D14C, 4, position),
            (0x7D150, 4, 32),
        ] {
            g.write(0, a, w, v).unwrap();
        }
        g
    }
    #[test]
    fn transition_provider_selected_once_before_last_present() {
        assert!(!transition_frame_due(&globals(256)).unwrap());
        assert!(transition_frame_due(&globals(288)).unwrap());
        assert!(!transition_frame_due(&globals(320)).unwrap());
        let mut g = hp2_potter_actors::engine_globals::Globals::default();
        g.write(0, 0x7F3C0, 1, 0).unwrap();
        assert!(!transition_frame_due(&g).unwrap()); // No unrelated scalar loads on vanilla path.
    }

    #[test]
    fn transition_uses_prepared_source_inputs_after_native_ui_and_buffer_swap() {
        use hp2_psx_gpu_subset::{Rect, Vram};
        let source = Rect {
            x: 0,
            y: 0,
            w: 512,
            h: 240,
        };
        let next = Rect { y: 256, ..source };
        let words: Vec<_> = (0..source.len()).map(|i| (i % 32768) as u16).collect();
        let prepared = Framebuffer::from_words(&words).unwrap();
        let mut vram = Vram::new();
        // The native OT executes after preparation and the following frame chooses another
        // DRAWENV. Neither its pixels nor its new rectangle supplies the 11668 picture.
        vram.write_rect(source, &vec![0xFFFF; source.len()])
            .unwrap();
        vram.write_rect(next, &vec![0x5678; next.len()]).unwrap();
        finish_transition_frame(Some((source, prepared)), true, |rect, pixels| {
            assert_eq!(rect, source);
            vram.write_rect(rect, pixels)
                .map_err(|e| hp2_potter_actors::ActorError::Range(e.to_string()))
        })
        .unwrap();
        assert_eq!(vram.read_rect_checked(source).unwrap(), words);
        assert_eq!(
            vram.read_rect_checked(next).unwrap(),
            vec![0x5678; next.len()]
        );
    }

    #[test]
    fn transition_requires_its_predicted_present_without_import_on_failure() {
        let rect = hp2_psx_gpu_subset::Rect {
            x: 0,
            y: 0,
            w: 512,
            h: 240,
        };
        let frame = Framebuffer::from_words(&vec![0; rect.len()]).unwrap();
        let mut called = false;
        assert!(
            finish_transition_frame(Some((rect, frame)), false, |_, _| {
                called = true;
                Ok(())
            })
            .is_err()
        );
        assert!(!called);
        finish_transition_frame(None, false, |_, _| {
            called = true;
            Ok(())
        })
        .unwrap();
        assert!(!called);
    }
}
