use super::*;
use hp2_potter_actors::{
    initial_execution::{InitialGlobals, InitialVm, SoundZoneInputs},
    startup_driver::{
        FrameEvent, FrameInput, StartupDriver, StartupDriverError, StartupDriverPhase,
    },
    startup_loaded_scene::WorldOwners,
    startup_native_sound::{Inputs, NativeSound},
    startup_runtime::{Parts, RunningStartup},
    value::Value,
};
pub(in super::super) fn verify(
    owners: WorldOwners,
    level: LevelState,
    table: LiveTable,
    services: Services<fn(sound_sdk_platform::Event)>,
    fail_render: bool,
) {
    owners.check_owners(&level).unwrap();
    let WorldOwners {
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
        ..
    } = owners;
    let input = Inputs {
        parameter_address: 0x807FFB00,
        io_budget: 128,
    };
    let mut vm = InitialVm::new(InitialGlobals::new(Value::Int(world.pairs.mask as i32)));
    // The actual reset/history capability admits173; no explicit-input policy override.
    assert!(!vm.explicit_current_inputs());
    // Coherent foreign table+machine, independently constructed at the same entry coordinates,
    // must not become this World's sound merely because both are internally compatible.
    let (mut foreign_table, mut foreign_services) = super::super::zone::fresh();
    foreign_services
        .begin_timing(
            &mut foreign_table,
            hp2_potter_actors::sound_spu_cursor::InitialOwedSamples::Three,
        )
        .unwrap();
    let foreign = NativeSound::new(foreign_table, foreign_services, input).unwrap();
    let error = vm.install_sound_owner(&world, foreign).unwrap_err();
    assert!(error.to_string().contains("actual World loader"), "{error}");
    assert!(vm.sound_owner().is_none());
    let cpu = table.cpu().state();
    let sound = NativeSound::new(table, services, input).unwrap();
    vm.install_sound_owner(&world, sound).unwrap();
    vm.install_resource_owner(resources).unwrap();
    vm.install_text_owner(&world, text).unwrap();
    vm.install_language_owner(&world, language).unwrap();
    vm.install_graphics_owner(&world, graphics).unwrap();
    // Equal guest coordinates are not authority to attach a foreign World to the same machine.
    let mut foreign_world = world.clone();
    let prefix = vm.graphics_owner().unwrap().events().len();
    assert!(vm.attach_graphics_callbacks(&mut foreign_world).is_err());
    let queue = [(0x74A38, 0x18C), (0x87D04, 64 * 96)]
        .into_iter()
        .flat_map(|(base, size)| (base..base + size).step_by(4))
        .map(|a| (a, world.engine.words.bytes(a)))
        .collect::<Vec<_>>();
    vm.attach_graphics_callbacks(&mut world).unwrap();
    assert_eq!(vm.graphics_owner().unwrap().events().len(), prefix);
    for (a, bytes) in queue {
        assert_eq!(
            vm.graphics_owner().unwrap().queue_word_bytes(a),
            Some(bytes)
        );
        assert_eq!(world.engine.words.bytes(a), bytes);
    }
    assert!(vm.attach_graphics_callbacks(&mut world).is_err());
    let running = match RunningStartup::try_new(Parts {
        initial,
        world,
        level,
        vm,
        driver: StartupDriver::new(),
    }) {
        Ok(v) => v,
        Err(e) => panic!("actual VM transfer: {}", e.error),
    };
    let mut parts = running.into_parts();
    assert_eq!(parts.vm.sound_owner().unwrap().table().cpu().state(), cpu);
    let copied_scalars = parts.world.engine.words.clone();
    let actual_scalars = std::mem::replace(&mut parts.world.engine.words, copied_scalars);
    let prefix = parts.vm.graphics_owner().unwrap().events().len();
    assert!(
        parts
            .vm
            .execute_graphics(
                &mut parts.world,
                hp2_potter_actors::startup_graphics_device::Operation::QueueService
            )
            .unwrap_err()
            .to_string()
            .contains("scalar/packet owner")
    );
    assert!(
        parts
            .vm
            .sound_vsync(&parts.world, u32::MAX)
            .unwrap_err()
            .to_string()
            .contains("scalar/packet owner")
    );
    assert_eq!(parts.vm.graphics_owner().unwrap().events().len(), prefix);
    parts.world.engine.words = actual_scalars;
    let dma_callbacks = |vm: &InitialVm| {
        vm.sound_owner()
            .unwrap()
            .services()
            .platform()
            .backend()
            .event_snapshot()
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    hp2_potter_actors::sound_native_machine::Event::DmaInterrupt(
                        hp2_potter_actors::sound_kernel_dma::IsrEvent::Callback {
                            address: 0x60404,
                            ..
                        }
                    )
                )
            })
            .count()
    };
    let entry_dma_callbacks = dma_callbacks(&parts.vm);
    assert_eq!(parts.initial.execution_attachment_count(), 0);
    assert_eq!(parts.world.dpsx.len(), script_image.bytes().len());
    assert!(!remaining_physical.bytes().is_empty());
    eprintln!("retained loader callback stores{}", loading_stores.len());
    let source = super::super::source();
    let format =
        hp2_potter_actors::startup_hud_number::DecimalFormat::from_us_gam(&source).unwrap();
    let frames = std::env::var("HP2_LOADED_FRAMES")
        .ok()
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(4);
    assert!((1..=4096).contains(&frames));
    let mut history_cursor = parts
        .world
        .progress_history
        .as_ref()
        .unwrap()
        .actual_events()
        .len();
    let mut writers101 = Vec::new();
    for frame in 0..frames {
        eprintln!("actual loaded outer frame {frame}/{frames}");
        let mut events = Vec::new();
        let input = FrameInput {
            buttons: 0xFFFF,
            host_vsyncs: None,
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
        };
        let mut release = |_: &mut hp2_potter_actors::world::World, _: u8, _: u32| {
            panic!("actual native sound owner must handle releases")
        };
        let mask = parts.world.pairs.mask;
        let globals = hp2_potter_actors::object_factory::ConstructorGlobals {
            word_803ec_nonzero: parts.world.engine.words.read(0, 0x803EC, 4).unwrap() != 0,
            // Unused standalone metadata: the shared dynamic constructor reads actual Globals at
            //39870/398A4..398C4 and never consumes these request fields. No eager unknown-byte read.
            bytes_803e0: [0xA1, 0xB2, 0xC3],
        };
        let mut context = hp2_potter_actors::startup_driver::StartupDriverContext {
            initial: &mut parts.initial,
            world: &mut parts.world,
            level: &mut parts.level,
            shared_vm: &mut parts.vm,
            resource: hp2_potter_actors::actor_bootstrap::Resource::new(
                script_image.bytes(),
                script_image.parsed(),
            ),
            port: None,
            mark_tail: None,
            globals: InitialGlobals::new(Value::Int(mask as i32)),
            startup_inputs: hp2_potter_actors::initial_execution::StartupInputs {
                constructor_globals: globals,
                object_layout,
            },
            object_layout,
            release: &mut release,
        };
        let mut draw_count = 0;
        let mut draw_seed = None;
        let result = parts.driver.run_frame_observed(
            &mut context,
            &format,
            input,
            |world, _, _| {
                draw_count += 1;
                draw_seed = Some(world.rand.seed);
                // Explicit existing renderer packet boundary. This test proves the retained
                // native simulation/services, not a full scene's packet equality.
                if fail_render {
                    Err(hp2_potter_actors::ActorError::Range(
                        "deliberate renderer boundary".into(),
                    ))
                } else {
                    Ok(())
                }
            },
            |event| events.push(event),
            |_, _, _| {},
        );
        eprintln!(
            "actual loaded common frame: {:?},events{} last{:?}",
            result.as_ref().map(|r| (
                r.ui_result,
                r.ticks,
                r.visibility.selection.items.len(),
                r.post_result,
                &r.end
            )),
            events.len(),
            events.last()
        );
        assert_eq!(draw_count, 1);
        if fail_render {
            assert!(matches!(
                result,
                Err(StartupDriverError::Failed {
                    phase: StartupDriverPhase::FrameDraw,
                    ..
                })
            ));
            assert_eq!(
                events
                    .iter()
                    .filter_map(|e| match e {
                        FrameEvent::Entered(p) => Some(*p),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
                [
                    StartupDriverPhase::FrameBegin,
                    StartupDriverPhase::FrameUi,
                    StartupDriverPhase::FrameUpdate,
                    StartupDriverPhase::FrameCamera,
                    StartupDriverPhase::FrameVisibility,
                    StartupDriverPhase::FrameDraw
                ]
            );
            assert!(events.iter().any(|e| matches!(e, FrameEvent::Begin(_))));
            assert!(events.iter().any(|e| matches!(e, FrameEvent::Ui(_))));
            assert!(parts.driver.report().completed_callbacks > 0);
            assert!(!events.iter().any(|e| matches!(
                e,
                FrameEvent::Tail(_)
                    | FrameEvent::Post(_)
                    | FrameEvent::Texture(_)
                    | FrameEvent::End(_)
            )));
            assert_eq!(Some(context.world.rand.seed), draw_seed);
            let words = context.world.engine.words.clone();
            let journal = context.initial.startup_journal().events().len();
            let callback_count = context.initial.execution_attachment_count();
            let counter = context
                .shared_vm
                .sound_owner()
                .unwrap()
                .services()
                .platform()
                .backend()
                .game_counter();
            for replacement in [false, true] {
                let mut fresh = StartupDriver::new();
                let driver = if replacement {
                    &mut fresh
                } else {
                    &mut parts.driver
                };
                let rejected = driver.run_frame_observed(
                    &mut context,
                    &format,
                    input,
                    |_, _, _| panic!("terminal renderer repeated"),
                    |_| panic!("terminal frame entered"),
                    |_, _, _| panic!("terminal callback repeated"),
                );
                assert!(if replacement {
                    matches!(rejected, Err(StartupDriverError::LifecycleOwnerMismatch))
                } else {
                    matches!(rejected, Err(StartupDriverError::Terminal(_)))
                });
                assert_eq!(context.world.engine.words, words);
                assert_eq!(context.initial.startup_journal().events().len(), journal);
                assert_eq!(context.initial.execution_attachment_count(), callback_count);
                assert_eq!(Some(context.world.rand.seed), draw_seed);
                assert_eq!(
                    context
                        .shared_vm
                        .sound_owner()
                        .unwrap()
                        .services()
                        .platform()
                        .backend()
                        .game_counter(),
                    counter
                );
            }
            return;
        }
        eprintln!(
            "actual loaded update: ticks{},last selected{}/callbacks{}",
            parts.driver.tick_loop_report().ticks.len(),
            parts.driver.report().selected,
            parts.driver.report().completed_callbacks
        );
        if let Some(history) = &parts.world.progress_history {
            use hp2_potter_actors::progress_history::{ActualEvent, MemoryEventKind};
            for (index, event) in history
                .actual_events()
                .iter()
                .enumerate()
                .skip(history_cursor)
            {
                if let ActualEvent::Memory(memory) = event {
                    let end = memory.address.checked_add(u32::from(memory.width)).unwrap();
                    if memory.address <= 0x84542
                        && end > 0x84541
                        && memory.kind != MemoryEventKind::Read
                    {
                        eprintln!(
                            "LOADED036_PROGRESS_WRITE frame={frame} event={index} {memory:?}"
                        );
                        if memory.address <= 0x84542 && end > 0x84542 {
                            writers101.push(memory.script_pc.unwrap());
                        }
                    }
                }
            }
            history_cursor = history.actual_events().len();
        }
        let report = result.unwrap();
        assert_eq!(report.post_result, 0);
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, FrameEvent::Tail(_)))
                .count(),
            1
        );
        assert_eq!(
            events
                .iter()
                .filter_map(|e| match e {
                    FrameEvent::Entered(p) => Some(*p),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [
                StartupDriverPhase::FrameBegin,
                StartupDriverPhase::FrameUi,
                StartupDriverPhase::FrameUpdate,
                StartupDriverPhase::FrameCamera,
                StartupDriverPhase::FrameVisibility,
                StartupDriverPhase::FrameDraw,
                StartupDriverPhase::FrameTail,
                StartupDriverPhase::FramePost,
                StartupDriverPhase::FrameTexture,
                StartupDriverPhase::FrameEnd
            ]
        );
        if frame == 2 {
            // The draw fixture submits no renderer packets. Explicitly advance the device wait
            // before checking its IRQ, rather than relying on nested dispatch inside sound Write.
            parts.vm.sound_vsync(&parts.world, 0).unwrap();
            let callbacks = dma_callbacks(&parts.vm) - entry_dma_callbacks;
            assert!(
                callbacks > 0,
                "actual machine must invoke retained runtime DMA2 callback"
            );
            eprintln!("retained runtime DMA2 callbacks after third frame device wait:{callbacks}");
        }
    }
    eprintln!("LOADED036_HISTORY completed_frames={frames} byte101_writer_pcs={writers101:X?}");
    if std::env::var("HP2_LOADED_EXPECT_HISTORY").as_deref() == Ok("1") {
        assert_eq!(writers101, [0x69A5C, 0x68260, 0x68E28, 0x68260, 0x68E90]);
    }
}
