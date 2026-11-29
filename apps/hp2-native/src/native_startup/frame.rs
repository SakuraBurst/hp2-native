use super::*;
use hp2_potter_actors::{
    actor_bootstrap::Resource,
    camera::Camera,
    initial_execution::{InitialExecution, InitialGlobals, InitialRun, InitialVm, StartupInputs},
    object_factory::ConstructorGlobals,
    startup_driver::{
        FrameEvent, FrameInput, FrameReport, StartupDriver, StartupDriverContext,
        StartupDriverError,
    },
    startup_native_sound::{Inputs, NativeSound},
    startup_runtime::RunningStartup,
    value::Value,
    visibility::PassReport,
    world::World,
};
impl NativeScene {
    pub(super) fn bind(
        owners: loaded::WorldOwners,
        level: LevelState,
        table: LiveTable,
        services: SoundServices,
        source: &[u8],
    ) -> Result<Self, ActorError> {
        let bound = bind_owners(owners, &level, table, services)?;
        let Bound {
            initial,
            world,
            vm,
            script_image,
            object_layout,
            remaining_physical,
            loading_stores,
            presentation,
        } = bound;
        let running = RunningStartup::try_new(Parts {
            initial,
            world,
            level,
            vm,
            driver: StartupDriver::new(),
        })
        .map_err(|rejected| rejected.error)?;
        Ok(Self {
            parts: running.into_parts(),
            script_image,
            object_layout,
            format: DecimalFormat::from_us_gam(source)?,
            _remaining_physical: remaining_physical,
            _loading_stores: loading_stores,
            presentation,
            scene_arguments: [0; 4],
            reload_count: 0,
            wad_data_offset: 0,
            reload_assets: None,
            reload_attempt: Default::default(),
        })
    }
    /// Whether the current source dispatcher selects the memory-card dialogs.
    pub fn memory_menu_active(&self) -> bool {
        matches!(self.parts.world.engine.word(0x7DBB8), Ok(5))
    }
    /// Whether source28D7C/293FC selects the synopsis picture without gameplay geometry.
    pub fn chapter_ui_active(&self) -> bool {
        self.parts.world.engine.word(0x7DBB8).ok() == Some(10)
    }
    /// Whether the current picture was produced by29538's UI-only analysis branch.
    /// The frame-end counter may already belong to the next branch; it is not used to guess this.
    pub fn card_analysis_ui_active(&self) -> bool {
        self.parts.world.engine.word(0x7DBB8).ok() == Some(11)
            && self.reload_attempt.analysis_ui_presented
    }
    /// Execute one real mode-five frame, retaining the exact native audio batch.
    pub fn memory_menu_frame(
        &mut self,
        buttons: u16,
        vsyncs: u32,
    ) -> Result<
        (
            hp2_potter_actors::input::MapperOutput,
            bool,
            hp2_potter_actors::sound_native_machine::AudioBatch,
        ),
        ActorError,
    > {
        let p = &mut self.parts;
        let input = FrameInput {
            buttons,
            host_vsyncs: Some(vsyncs),
            tick_limit: 16,
            zone: hp2_potter_actors::initial_execution::SoundZoneInputs {
                parameter_address: 0x807FFB00,
                budget: 128,
            },
            sound: hp2_potter_actors::sound_native_tick::Limits {
                nodes: 64,
                callbacks_per_node: 64,
                dispatch: 1024,
            },
        };
        let (mapper, left) = p.vm.execute_memory_menu_frame(
            &mut p.initial,
            &mut p.world,
            &mut p.level,
            &self.format,
            input,
        )?;
        let audio =
            p.vm.take_audio()
                .ok_or_else(|| error("memory menu audio missing"))?;
        Ok((mapper, left, audio))
    }
    /// One source-ordered frame on the retained native scene. The renderer boundary is mandatory;
    /// later captures must remain pure. Callbacks expose actual executions, never copied packets.
    pub fn frame_observed(
        &mut self,
        input: FrameInput,
        draw: impl FnMut(&mut World, &Camera, &PassReport) -> Result<(), ActorError>,
        observe: impl FnMut(FrameEvent),
        callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<FrameReport, StartupDriverError> {
        match self.frame_until_leave(input, draw, observe, callback)? {
            hp2_potter_actors::startup_driver::FrameOutcome::Presented(report) => Ok(report),
            hp2_potter_actors::startup_driver::FrameOutcome::UiOnly
            | hp2_potter_actors::startup_driver::FrameOutcome::WaitingUi
            | hp2_potter_actors::startup_driver::FrameOutcome::Frontend { .. } => {
                Err(StartupDriverError::Failed {
                    phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameUi,
                    object: None,
                    source: error("UI-only frame requires frame_until_leave"),
                })
            }
            hp2_potter_actors::startup_driver::FrameOutcome::Left(report) => {
                Err(StartupDriverError::Failed {
                    phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameTransition,
                    object: None,
                    source: ActorError::Unsupported {
                        what: format!(
                            "native scene reload at 0x10328 after completed 0x10160 leave, post return {}",
                            report.post_result
                        ),
                        site: None,
                    },
                })
            }
        }
    }
    /// Runs one native frame with the current lighting-undo bytes at the renderer boundary.
    pub fn frame_observed_with_tail(
        &mut self,
        input: FrameInput,
        draw: impl FnMut(
            &mut World,
            &Camera,
            &PassReport,
            Option<&hp2_potter_actors::effect_draw::NativeMarkTail>,
        ) -> Result<(), ActorError>,
        observe: impl FnMut(FrameEvent),
        callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<FrameReport, StartupDriverError> {
        match self.frame_until_leave_with_tail(input, draw, observe, callback)? {
            hp2_potter_actors::startup_driver::FrameOutcome::Presented(report) => Ok(report),
            hp2_potter_actors::startup_driver::FrameOutcome::UiOnly
            | hp2_potter_actors::startup_driver::FrameOutcome::WaitingUi
            | hp2_potter_actors::startup_driver::FrameOutcome::Frontend { .. } => {
                Err(StartupDriverError::Failed {
                    phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameUi,
                    object: None,
                    source: error("UI-only frame requires frame_until_leave"),
                })
            }
            hp2_potter_actors::startup_driver::FrameOutcome::Left(report) => {
                Err(StartupDriverError::Failed {
                    phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameTransition,
                    object: None,
                    source: ActorError::Unsupported {
                        what: format!(
                            "native scene reload at 0x10328 after completed 0x10160 leave, post return {}",
                            report.post_result
                        ),
                        site: None,
                    },
                })
            }
        }
    }
    /// Run to presentation or the actual completed10160 boundary, without inventing a frame end.
    pub fn frame_until_leave(
        &mut self,
        input: FrameInput,
        mut draw: impl FnMut(&mut World, &Camera, &PassReport) -> Result<(), ActorError>,
        observe: impl FnMut(FrameEvent),
        callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<hp2_potter_actors::startup_driver::FrameOutcome, StartupDriverError> {
        self.frame_until_leave_with_tail(input, |w, c, v, _| draw(w, c, v), observe, callback)
    }
    /// Runs through the source draw and commits lighting undo before actor/effect consumers.
    pub fn frame_until_leave_with_tail(
        &mut self,
        input: FrameInput,
        mut draw: impl FnMut(
            &mut World,
            &Camera,
            &PassReport,
            Option<&hp2_potter_actors::effect_draw::NativeMarkTail>,
        ) -> Result<(), ActorError>,
        observe: impl FnMut(FrameEvent),
        callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<hp2_potter_actors::startup_driver::FrameOutcome, StartupDriverError> {
        let mark_tail = self
            .effect_mark_tail()
            .map_err(|source| StartupDriverError::Failed {
                phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameVisibility,
                object: None,
                source,
            })?;
        let undo_span = self
            .script_image
            .marks_allocation()
            .and_then(|(base, len)| base.checked_add(len))
            .and_then(|base| {
                let world = &self.parts.world;
                let length = world.engine.word(0x7E024).ok()?.checked_mul(8)?;
                (world.engine.word(0x7E11C).ok() == Some(base)
                    && base.checked_add(length) == Some(self.presentation.port.report().base))
                .then_some((base, length))
            });
        let physical = &mut self._remaining_physical;
        let p = &mut self.parts;
        let globals = InitialGlobals::new(Value::Int(p.world.pairs.mask as i32));
        let active = p.world.engine.words.read(0, 0x803EC, 4).map_err(|source| {
            StartupDriverError::Failed {
                phase: hp2_potter_actors::startup_driver::StartupDriverPhase::FrameBegin,
                object: None,
                source,
            }
        })?;
        let startup_inputs = StartupInputs {
            constructor_globals: ConstructorGlobals {
                word_803ec_nonzero: active != 0,
                // Shared constructor reads its actual scalar owner; standalone fallback is unused.
                bytes_803e0: [0; 3],
            },
            object_layout: self.object_layout,
        };
        let mut release =
            |_: &mut World, _: u8, _: u32| Err(error("native sound release owner bypassed"));
        // NativeSound handles every reached release. The legacy closure is not selected when
        // check_runtime_owners succeeds; any unexpected fallback remains a typed error.
        let outcome = p.driver.run_frame_until_leave(
            &mut StartupDriverContext {
                initial: &mut p.initial,
                world: &mut p.world,
                level: &mut p.level,
                shared_vm: &mut p.vm,
                resource: Resource::new(self.script_image.bytes(), self.script_image.parsed()),
                port: Some(hp2_potter_actors::visibility::PortAlias {
                    base: self.presentation.port.report().base,
                    bytes: self.presentation.port.bytes(),
                }),
                mark_tail: mark_tail.as_ref(),
                globals,
                startup_inputs,
                object_layout: self.object_layout,
                release: &mut release,
            },
            &self.format,
            input,
            |world, camera, visibility| {
                // 1EF94 resets the saved count; payload bytes beyond this frame's prefix persist.
                world.engine.words.write(0x1EF94, 0x7E50C, 4, 0)?;
                if !world.light_requests.is_empty() {
                    let tables = hp2_potter_actors::world_light::WorldLightTables::new(&world.exe)
                        .map_err(|e| error(e.to_string()))?;
                    let pass = crate::player_preview::world_light_pass::evaluate(
                        world,
                        &visibility.selection,
                        &world.light_requests,
                        &tables,
                        world.frame_tail.color_set as i32,
                    )
                    .map_err(|e| error(e.to_string()))?;
                    let (base, length) =
                        undo_span.ok_or_else(|| error("1EF2C native undo allocation missing"))?;
                    physical.write_lighting_undo(
                        base,
                        length,
                        world.guest.dpsx_base,
                        &pass.undo,
                    )?;
                    let count =
                        u32::try_from(pass.undo.len()).map_err(|_| error("1EF2C undo count"))?;
                    world.engine.words.write(0x1EF2C, 0x7E50C, 4, count)?;
                }
                let tail = undo_span
                    .map(|(base, length)| {
                        hp2_potter_actors::effect_draw::NativeMarkTail::new(
                            base,
                            physical.view(base, length)?,
                        )
                    })
                    .transpose()?;
                draw(world, camera, visibility, tail.as_ref())
            },
            observe,
            callback,
        );
        match &outcome {
            Ok(hp2_potter_actors::startup_driver::FrameOutcome::Presented(_)) => {
                self.reload_attempt.analysis_ui_presented = false
            }
            Ok(hp2_potter_actors::startup_driver::FrameOutcome::Frontend { left: false }) => {
                self.reload_attempt.analysis_ui_presented = true
            }
            _ => {} // A leave or failure does not present another picture.
        }
        outcome
    }
}

pub(super) struct Bound {
    pub presentation: loaded::PresentationResources,
    pub initial: hp2_potter_actors::initial_objects::InitialState,
    pub world: World,
    pub vm: InitialVm,
    pub script_image: ResourceImage,
    pub object_layout: GuestObjectLayout,
    pub remaining_physical: hp2_potter_actors::startup_tpsx_construction::Payload,
    pub loading_stores: Vec<hp2_potter_actors::effect_nodes::Store>,
}
pub(super) fn bind_owners(
    owners: loaded::WorldOwners,
    level: &LevelState,
    table: LiveTable,
    services: SoundServices,
) -> Result<Bound, ActorError> {
    owners.check_owners(level)?;
    let loaded::WorldOwners {
        presentation,
        initial,
        mut world,
        resources,
        text,
        language,
        graphics,
        script_image,
        object_layout,
        remaining_physical,
        loading_stores,
    } = owners;
    let mut vm = InitialVm::new(InitialGlobals::new(Value::Int(world.pairs.mask as i32)));
    vm.install_sound_owner(
        &world,
        NativeSound::new(
            table,
            services,
            Inputs {
                parameter_address: 0x807FFB00,
                io_budget: 128,
            },
        )?,
    )?;
    vm.install_resource_owner(resources)?;
    vm.install_text_owner(&world, text)?;
    vm.install_language_owner(&world, language)?;
    vm.install_graphics_owner(&world, graphics)?;
    vm.attach_graphics_callbacks(&mut world)?;
    Ok(Bound {
        initial,
        world,
        vm,
        script_image,
        object_layout,
        remaining_physical,
        loading_stores,
        presentation,
    })
}
