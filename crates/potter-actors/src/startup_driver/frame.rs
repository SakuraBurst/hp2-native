//! Source-ordered state-two outer frame on the retained startup owners.
//!
//! 100DC→10720; mode-two292C0 UI→28B80→24C64→28D7C;26568; optional23FDC;5A66C.
//! Existing renderer packet/GTE boundaries remain explicit. This is neither a loading factory
//! nor evidence that an arbitrary caller's renderer implements the whole original draw pass.
use super::*;
use crate::{
    camera::Camera,
    frame_tail::TailEvent,
    initial_execution::{FrameBeginEvent, FrameEndEvent, PostStateEvent, SoundZoneInputs, UiEvent},
    startup_hud_number::DecimalFormat,
    visibility::PassReport,
};

/// Host pad and finite guards for one original outer frame. No reference outputs or elapsed
/// time estimates enter: the retained machine supplies the game counter and service completion.
#[derive(Clone, Copy, Debug)]
pub struct FrameInput {
    /// Active-low digital buttons at10720, using the established host-pad boundary.
    pub buttons: u16,
    /// Optional host work duration in VBlanks, measured from the source previous-frame counter.
    /// The native machine delivers every added VBlank before5A66C; source minimum waits still run.
    /// None introduces no host work delay. This is native pacing, not original CPU-cycle timing.
    pub host_vsyncs: Option<u32>,
    /// Maximum ticks before a typed budget error, never a successful cutoff.
    pub tick_limit: usize,
    /// Actual zone service's caller-local parameter address and finite I/O budget.
    pub zone: SoundZoneInputs,
    /// Bounds for logical sound dispatch, including the final52684 service.
    pub sound: crate::sound_native_tick::Limits,
}

/// Observation of the completed source prefix, plus explicitly marked phase-entry attempts.
#[derive(Debug)]
pub enum FrameEvent {
    /// Entry attempt, not a completed operation or store.
    Entered(StartupDriverPhase),
    /// Completed10720 nested effect.
    Begin(FrameBeginEvent),
    /// Completed native UI effect.
    Ui(UiEvent),
    /// Visibility's completed5AEFC scalar store.
    Visibility(Store),
    /// ADR 0044 decision at an unknown off-grid zone/mark load.
    OffgridCell(crate::visibility::OffgridCell),
    /// Actual single shared-LCG tail result, after the caller's draw operation.
    Tail(TailEvent),
    /// Completed26568 nested effect.
    Post(PostStateEvent),
    /// Completed23FDC read on the supported empty-table path.
    Texture(crate::startup_tpsx_frame_table::Read),
    /// One completed host-work VSync on the same native clock; returned native SDK counter.
    HostVblank(u32),
    /// Completed5A66C nested effect.
    End(FrameEndEvent),
    /// Completed10160 leave prefix;10328 loading remains a separate checked lifecycle.
    Leave(crate::initial_execution::OuterLeaveEvent),
}

/// Successful frame outputs. A transition or failed phase has no successful frame report;
/// its exact effects remain in the same owners and observer prefix.
#[derive(Debug)]
pub struct FrameReport {
    /// Actual2845C result retained by the UI prefix.
    pub ui_result: u32,
    /// Fully completed logic ticks, including physics/post/effects and accumulator writes.
    pub ticks: usize,
    /// Camera after24C64.
    pub camera: Camera,
    /// Actual static selection and object visibility for this frame.
    pub visibility: PassReport,
    /// Exactly one reached20270 tail on the shared World LCG.
    pub tail: TailEvent,
    /// Actual26568 return (zero on the supported continuing-scene path).
    pub post_result: u32,
    /// Actual game-counter/accumulator result, after source sound and presentation.
    pub end: crate::startup_frame_end::Report,
}

/// The frame either presented normally or completed10160 and returned to10328.
#[derive(Debug)]
pub enum FrameOutcome {
    ///28674 is polling a held button; no new outer frame or scene update completes.
    WaitingUi,
    ///28DA0 skips world drawing for Select's first completed outer frame.
    UiOnly,
    /// Source5A66C completed.
    Presented(FrameReport),
    /// Source10160 completed; texture/frame-end calls are not selected on this branch.
    Left(LeftFrame),
    /// Frontend continuation without a world draw or LCG tail: mode10 synopsis, or
    ///29538's counter>=8 analysis branch (which also skips292C0/world update).
    Frontend {
        ///27060 completed a transition and10160 retired the old scene.
        left: bool,
    },
}
/// Completed old-scene frame prefix at the original reload boundary.
#[derive(Debug)]
pub struct LeftFrame {
    /// Completed UI result.
    pub ui_result: u32,
    /// Completed logic ticks.
    pub ticks: usize,
    /// Old scene camera.
    pub camera: Camera,
    /// Old scene visibility.
    pub visibility: PassReport,
    /// Old scene's completed shared-LCG tail.
    pub tail: TailEvent,
    /// Nonzero post-state result that selected retirement.
    pub post_result: u32,
}

impl StartupDriver {
    /// Executes one continuous state-two frame with the same callback cache and terminal guard.
    ///
    /// The renderer must perform its chosen, explicitly documented draw boundary once, before
    /// the LCG tail. Calling an application's later pure capture/render method must not rerun
    /// this function. Other dispatch modes, nonempty texture work and post-driven scene changes
    /// remain typed boundaries at their original selection points, preserving prior effects.
    /// Foreign owners are rejected before claiming the driver or executing10720. A source or
    /// renderer failure is terminal; a fresh driver cannot replay the already-claimed lifecycle.
    pub fn run_frame_observed(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        format: &DecimalFormat,
        input: FrameInput,
        draw: impl FnMut(&mut World, &Camera, &PassReport) -> Result<(), ActorError>,
        observe: impl FnMut(FrameEvent),
        callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<FrameReport, StartupDriverError> {
        match self.run_frame_until_leave(context, format, input, draw, observe, callback)? {
            FrameOutcome::Presented(report) => Ok(report),
            FrameOutcome::WaitingUi | FrameOutcome::UiOnly | FrameOutcome::Frontend { .. } => self.fail(
                StartupDriverPhase::FrameUi, None,
                ActorError::Unsupported { what: "UI-only frame requires run_frame_until_leave".into(), site: None },
            ),
            FrameOutcome::Left(report) => self.fail(
                StartupDriverPhase::FrameTransition,
                None,
                ActorError::Unsupported {
                    what: format!("native scene reload at 0x10328 after completed 0x10160 leave, post return {}", report.post_result),
                    site: None,
                },
            ),
        }
    }

    /// Runs through the actual outer branch, transferring a successful leave to the caller.
    /// A leave retires this driver; no subsequent frame can reuse the old lifecycle.
    pub fn run_frame_until_leave(
        &mut self,
        context: &mut StartupDriverContext<'_, '_>,
        format: &DecimalFormat,
        input: FrameInput,
        mut draw: impl FnMut(&mut World, &Camera, &PassReport) -> Result<(), ActorError>,
        mut observe: impl FnMut(FrameEvent),
        mut callback: impl FnMut(&World, &InitialExecution, &InitialRun),
    ) -> Result<FrameOutcome, StartupDriverError> {
        self.check_owners(context.initial, context.world, context.shared_vm)?;
        let lists = context.shared_vm.borrow_ui_lists(context.initial);
        self.frame_result(StartupDriverPhase::FrameUi, lists)?;
        if input.host_vsyncs.is_some_and(|n| n > 32768) {
            return Err(StartupDriverError::Failed {
                phase: StartupDriverPhase::FrameHostTime,
                object: None,
                source: ActorError::Range("native host VBlank budget exceeds32768".into()),
            });
        }
        if !context.initial.has_bound_level(context.level) {
            return Err(StartupDriverError::LifecycleOwnerMismatch);
        }
        // Missing runtime services before entry have no effects and do not claim a lifecycle.
        context
            .shared_vm
            .check_runtime_owners(context.world)
            .map_err(|source| StartupDriverError::Failed {
                phase: StartupDriverPhase::FrameBegin,
                object: None,
                source,
            })?;
        self.prepare(context)?;
        let ui_result = if context.shared_vm.ui_select_waiting() {
            context
                .shared_vm
                .poll_native_input(context.world, context.level, input.buttons)
                .map_err(|source| StartupDriverError::Failed {
                    phase: StartupDriverPhase::FrameUi,
                    object: None,
                    source,
                })?;
            let result = context.shared_vm.poll_select_wait(
                context.world,
                context.level,
                format,
                &mut |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            );
            self.frame_result(StartupDriverPhase::FrameUi, result)?;
            if context.shared_vm.ui_select_waiting() {
                return Ok(FrameOutcome::WaitingUi);
            }
            1
        } else if context.shared_vm.ui_input_waiting() {
            let released = self.frame_result(
                StartupDriverPhase::FrameUi,
                context
                    .shared_vm
                    .poll_ui_release(context.world, context.level, input.buttons),
            )?;
            if !released {
                return Ok(FrameOutcome::WaitingUi);
            }
            let result = context.shared_vm.resume_ui_release(
                context.world,
                context.level,
                format,
                &mut |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            );
            self.frame_result(StartupDriverPhase::FrameUi, result)?
        } else {
            observe(FrameEvent::Entered(StartupDriverPhase::FrameBegin));
            let result = context.shared_vm.execute_frame_begin(
                context.world,
                context.level,
                input.buttons,
                &input.zone,
                &mut |event| {
                    if let FrameBeginEvent::Store(store)
                    | FrameBeginEvent::Fade(crate::initial_execution::FadeEvent::Store(
                        store,
                    )) = &event
                    {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Begin(event));
                },
            );
            self.frame_result(StartupDriverPhase::FrameBegin, result)?;

            observe(FrameEvent::Entered(StartupDriverPhase::FrameUi));
            // This source reload follows10720 at100E8. Do not pull it ahead of entry's side effects.
            let mode = context.world.engine.word(0x7DBB8);
            let mode = self.frame_result(StartupDriverPhase::FrameUi, mode)?;
            if !matches!(mode, 1 | 2 | 3 | 4 | 8 | 10 | 11) {
                return self.fail(
                    StartupDriverPhase::FrameUi,
                    None,
                    ActorError::Unsupported {
                        what: format!("native outer frame mode {mode} at 0x100E8"),
                        site: None,
                    },
                );
            }
            if mode == 11 {
                let counter = context
                    .shared_vm
                    .sound_owner()
                    .and_then(|s| s.services().platform().backend().game_counter())
                    .ok_or_else(|| ActorError::Range("29538 game counter missing".into()));
                if self.frame_result(StartupDriverPhase::FrameUi, counter)? >= 8 {
                    let result = context.shared_vm.execute_analysis_after_begin(
                        context.initial,
                        context.world,
                        context.level,
                        format,
                        input,
                    );
                    let (_, left) = self.frame_result(StartupDriverPhase::FrameUi, result)?;
                    self.left_scene |= left;
                    return Ok(FrameOutcome::Frontend { left });
                }
            }
            if mode == 1 || mode == 8 {
                let result = (if mode == 8 {
                    InitialVm::execute_language_operation
                } else {
                    InitialVm::execute_main_menu_operation
                })(
                    context.shared_vm,
                    context.world,
                    context.level,
                    format,
                    false,
                    |event| {
                        if let UiEvent::Store(store) = &event {
                            context.initial.record_outer_current_store(*store);
                        }
                        observe(FrameEvent::Ui(event));
                    },
                );
                self.frame_result(StartupDriverPhase::FrameUi, result)?;
            }
            let result = context.shared_vm.execute_native_ui_prefix_observed(
                context.world,
                context.level,
                format,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            );
            let result = self.frame_result(StartupDriverPhase::FrameUi, result)?;
            if context.shared_vm.ui_input_waiting() || context.shared_vm.ui_select_waiting() {
                return Ok(FrameOutcome::WaitingUi);
            }
            result
        };

        let mode =
            context
                .world
                .engine
                .word(0x7DBB8)
                .map_err(|source| StartupDriverError::Failed {
                    phase: StartupDriverPhase::FrameUi,
                    object: None,
                    source,
                })?;
        observe(FrameEvent::Entered(StartupDriverPhase::FrameUpdate));
        self.run_update_observed(context, input.tick_limit, &mut callback)?;
        let ticks = self.tick_loop_report().ticks.len();
        observe(FrameEvent::Entered(StartupDriverPhase::FrameCamera));
        let camera = self.frame_result(
            StartupDriverPhase::FrameCamera,
            crate::camera::frame_camera(context.world),
        )?;
        if context
            .world
            .engine
            .word(0x7DBD0)
            .map_err(|source| StartupDriverError::Failed {
                phase: StartupDriverPhase::FrameDraw,
                object: None,
                source,
            })?
            == 3
        {
            let result = context.shared_vm.finish_select_entry(
                context.initial,
                context.world,
                context.level,
                format,
                input,
            );
            self.frame_result(StartupDriverPhase::FrameEnd, result)?;
            return Ok(FrameOutcome::UiOnly);
        }
        //28D8C returns before every visibility/draw callee in synopsis mode.
        let visibility = if mode == 10 {
            None
        } else {
            observe(FrameEvent::Entered(StartupDriverPhase::FrameVisibility));
            let visibility = self.frame_result(
                StartupDriverPhase::FrameVisibility,
                crate::visibility::draw_pass_with_owners_observed(
                    context.world,
                    &camera,
                    context.port,
                    context.mark_tail,
                    |event| match event {
                        crate::visibility::Event::Store(store) => {
                            observe(FrameEvent::Visibility(store))
                        }
                        crate::visibility::Event::Offgrid(event) => {
                            observe(FrameEvent::OffgridCell(event))
                        }
                    },
                ),
            )?;
            observe(FrameEvent::Entered(StartupDriverPhase::FrameDraw));
            self.frame_result(
                StartupDriverPhase::FrameDraw,
                draw(context.world, &camera, &visibility),
            )?;
            let result = context.shared_vm.execute_story_draw(
                context.world,
                context.level,
                &camera,
                &mut |store| observe(FrameEvent::Visibility(store)),
            );
            self.frame_result(StartupDriverPhase::FrameDraw, result)?;
            Some(visibility)
        };
        let tail = if mode == 10 {
            None
        } else {
            observe(FrameEvent::Entered(StartupDriverPhase::FrameTail));
            let pause = self.frame_result(
                StartupDriverPhase::FrameTail,
                context.world.engine.word(crate::frame_tail::PAUSE),
            )?;
            let mut state = context.world.frame_tail;
            let tail = crate::frame_tail::run(&mut context.world.lcg(), &mut state, pause);
            context.world.frame_tail = state;
            observe(FrameEvent::Tail(tail));
            Some(tail)
        };

        if mode == 10 {
            let result = context.shared_vm.execute_chapter_operation(
                context.world,
                context.level,
                format,
                false,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            );
            self.frame_result(StartupDriverPhase::FrameUi, result)?;
        }
        if mode == 4 {
            let result = context.shared_vm.execute_options_operation(
                context.world,
                context.level,
                format,
                false,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            );
            self.frame_result(StartupDriverPhase::FrameUi, result)?;
        }
        observe(FrameEvent::Entered(StartupDriverPhase::FramePost));
        // Original reload1010C follows the entire state update/draw call; a script may have
        // changed the dispatch mode. Do not reuse the pre-update value.
        let mode = self.frame_result(
            StartupDriverPhase::FramePost,
            context.world.engine.word(0x7DBB8),
        )?;
        if !matches!(mode, 1 | 2 | 3 | 4 | 8 | 10 | 11) {
            return self.fail(
                StartupDriverPhase::FramePost,
                None,
                ActorError::Unsupported {
                    what: format!("native outer post dispatch mode {mode} at 0x1010C"),
                    site: None,
                },
            );
        }
        let result = if mode == 10 {
            context.shared_vm.execute_chapter_operation(
                context.world,
                context.level,
                format,
                true,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            )
        } else if mode == 4 {
            context.shared_vm.execute_options_operation(
                context.world,
                context.level,
                format,
                true,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            )
        } else if mode == 3 {
            context
                .shared_vm
                .execute_demo_post(context.world, context.level, format, |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                })
        } else if mode == 11 {
            context.shared_vm.execute_analysis_world_post(
                context.world,
                context.level,
                format,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            )
        } else if mode == 1 || mode == 8 {
            (if mode == 8 {
                InitialVm::execute_language_operation
            } else {
                InitialVm::execute_main_menu_operation
            })(
                context.shared_vm,
                context.world,
                context.level,
                format,
                true,
                |event| {
                    if let UiEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Ui(event));
                },
            )
        } else {
            context.shared_vm.execute_post_state(
                context.world,
                context.level,
                input.sound,
                &mut |event| {
                    if let PostStateEvent::Store(store) = &event {
                        context.initial.record_outer_current_store(*store);
                    }
                    observe(FrameEvent::Post(event));
                },
            )
        };
        let post_result = self.frame_result(StartupDriverPhase::FramePost, result)?;
        if post_result != 0 {
            observe(FrameEvent::Entered(StartupDriverPhase::FrameTransition));
            let result =
                context
                    .shared_vm
                    .execute_outer_leave(context.world, context.level, &mut |event| {
                        if let crate::initial_execution::OuterLeaveEvent::Store(store) = event {
                            context.initial.record_outer_current_store(store);
                        }
                        observe(FrameEvent::Leave(event));
                    });
            self.frame_result(StartupDriverPhase::FrameTransition, result)?;
            self.left_scene = true;
            let (Some(visibility), Some(tail)) = (visibility, tail) else {
                return Ok(FrameOutcome::Frontend { left: true });
            };
            return Ok(FrameOutcome::Left(LeftFrame {
                ui_result,
                ticks,
                camera,
                visibility,
                tail,
                post_result,
            }));
        }
        observe(FrameEvent::Entered(StartupDriverPhase::FrameTexture));
        let pause = self.frame_result(
            StartupDriverPhase::FrameTexture,
            context.world.engine.word(0x7DBD0),
        )?;
        if pause == 0 {
            let count = context
                .world
                .engine
                .words
                .get(&crate::startup_tpsx_animation::COUNT_ADDRESS);
            if count.is_some_and(|count| count != 0) {
                // Task 038: the reached type-8 table on the World's adopted table and records.
                self.frame_result(
                    StartupDriverPhase::FrameTexture,
                    crate::startup_tpsx_animation::frame_23fdc(&mut WorldAnimation {
                        world: context.world,
                    }),
                )?;
            } else {
                self.frame_result(
                    StartupDriverPhase::FrameTexture,
                    crate::startup_tpsx_frame_table::run_no_work(
                        &context.world.engine.words,
                        |store| observe(FrameEvent::Texture(store)),
                    ),
                )?;
            }
        }
        if let Some(vsyncs) = input.host_vsyncs {
            observe(FrameEvent::Entered(StartupDriverPhase::FrameHostTime));
            let previous = self.frame_result(
                StartupDriverPhase::FrameHostTime,
                context
                    .world
                    .engine
                    .word(crate::startup_frame_end::PREVIOUS_COUNTER_ADDRESS),
            )?;
            let mut complete = false;
            for _ in 0..=vsyncs {
                let counter = self.frame_result(
                    StartupDriverPhase::FrameHostTime,
                    context
                        .shared_vm
                        .sound_owner()
                        .and_then(|sound| sound.services().platform().backend().game_counter())
                        .ok_or_else(|| {
                            ActorError::Range("native host game counter unavailable".into())
                        }),
                )?;
                if counter.wrapping_sub(previous) >= vsyncs {
                    complete = true;
                    break;
                }
                let value = self.frame_result(
                    StartupDriverPhase::FrameHostTime,
                    context.shared_vm.sound_vsync(context.world, 0),
                )?;
                observe(FrameEvent::HostVblank(value));
            }
            if !complete {
                return self.fail(
                    StartupDriverPhase::FrameHostTime,
                    None,
                    ActorError::Range("native host VBlank counter failed to advance".into()),
                );
            }
        }
        observe(FrameEvent::Entered(StartupDriverPhase::FrameEnd));
        let result =
            context
                .shared_vm
                .execute_frame_end(context.world, input.sound, &mut |event| {
                    observe(FrameEvent::End(event))
                });
        let end = self.frame_result(StartupDriverPhase::FrameEnd, result)?;
        let (Some(visibility), Some(tail)) = (visibility, tail) else {
            return Ok(FrameOutcome::Frontend { left: false });
        };
        Ok(FrameOutcome::Presented(FrameReport {
            ui_result,
            ticks,
            camera,
            visibility,
            tail,
            post_result,
            end,
        }))
    }

    fn frame_result<T>(
        &mut self,
        phase: StartupDriverPhase,
        result: Result<T, ActorError>,
    ) -> Result<T, StartupDriverError> {
        match result {
            Ok(value) => Ok(value),
            Err(error) => self.fail(phase, None, error),
        }
    }
}

/// `23FDC` owner over the actual World: engine scalars, the adopted animation table and the
/// texture records it updates. Any other address is an error, never an implicit zero.
struct WorldAnimation<'a> {
    world: &'a mut World,
}

impl WorldAnimation<'_> {
    fn record_slot(&self, address: u32, width: u8) -> Result<(u32, u32), ActorError> {
        let base = self
            .world
            .engine
            .word(crate::startup_tpsx_animation::TEXTURES_ADDRESS)?;
        let relative = address.checked_sub(base).ok_or_else(|| {
            ActorError::Range(format!(
                "texture animation address {address:#x} outside its owners"
            ))
        })?;
        let (index, offset) = (relative / 12, relative % 12);
        if offset + u32::from(width) > 12 {
            return Err(ActorError::Range(format!(
                "texture animation access {address:#x}+{width} crosses a record"
            )));
        }
        Ok((index, offset))
    }
}

impl crate::startup_tpsx_animation::Owner for WorldAnimation<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        use crate::startup_tpsx_animation::{COUNT_ADDRESS, TABLE_ADDRESS, TEXTURES_ADDRESS};
        if matches!(address, COUNT_ADDRESS | TABLE_ADDRESS | TEXTURES_ADDRESS) {
            return self.world.engine.words.read(pc, address, width);
        }
        if let Some(value) = self.world.materials.animation_read(address, width) {
            return Ok(value);
        }
        let (index, offset) = self.record_slot(address, width)?;
        self.world.materials.record_bytes(index, offset, width)
    }
    fn write(&mut self, _pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.world.materials.animation_write(address, width, value) {
            return Ok(());
        }
        let (index, offset) = self.record_slot(address, width)?;
        self.world
            .materials
            .write_record_bytes(index, offset, width, value)
    }
}

pub(crate) fn frontend_texture(world: &mut World) -> Result<(), ActorError> {
    if world.engine.word(0x7DBD0)? == 0 {
        if world
            .engine
            .words
            .get(&crate::startup_tpsx_animation::COUNT_ADDRESS)
            .is_some_and(|v| v != 0)
        {
            crate::startup_tpsx_animation::frame_23fdc(&mut WorldAnimation { world })?;
        } else {
            crate::startup_tpsx_frame_table::run_no_work(&world.engine.words, |_| {})?;
        }
    }
    Ok(())
}
