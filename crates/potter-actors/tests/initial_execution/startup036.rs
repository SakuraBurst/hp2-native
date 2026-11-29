pub(super) fn export_callback(world: &World, execution: &InitialExecution, run: &InitialRun) {
    if std::env::var_os("HP2_STARTUP036_FETCHES").is_none() {
        return;
    }
    let actor = world.actor(execution.actor()).unwrap();
    let fetches = run
        .fetches
        .iter()
        .map(|f| first_script_fetch_json(world, f))
        .collect::<Vec<_>>()
        .join(",");
    println!(
        "STARTUP036_CALLBACK {{\"object\":{},\"guest\":{},\"actor\":{},\"call\":{},\"completed\":{},\"outcome\":{},\"fetches\":[{}]}}",
        actor.object,
        world.guest.objects[actor.object],
        execution.actor(),
        run.call,
        run.outcome.is_ok(),
        startup_debug_json(&run.outcome),
        fetches
    );
}

use super::*;

#[test]
fn native_initial_world_continuation036() {
    let (mut setup, mut run, _, _) = run_continuous_resource_callback_mode(true);
    println!(
        "STARTUP036 object149 fetches={} events={} outcome={:?}",
        run.fetches.len(),
        run.events.len(),
        run.outcome
    );
    export_callback(&setup.world, &setup.execution, &run);
    assert_eq!(run.fetches.first().unwrap().pc, 0x612F0);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x61BF8 }));
    setup
        .initial
        .resume_startup_journal(run.take_startup_journal())
        .unwrap();
    setup
        .initial
        .complete_callback(&setup.execution, &run, &setup.world)
        .unwrap();
    let fixture = fixture();
    let mut executions = vec![setup.execution];
    let mut completed = true;
    while let Some(selected) = setup.initial.begin_next_live_object(&setup.world).unwrap() {
        let expected = selected.object.object.0;
        println!("STARTUP036 selected={:?}", selected.object);
        let gate = setup
            .initial
            .gate_pending_world_object(&mut setup.world)
            .unwrap();
        match gate.decision {
            hp2_potter_actors::initial_scheduler::Decision::Skip { .. } => {
                println!("STARTUP036 skip={:?}", gate);
                setup.initial.complete_live_skip(&setup.world).unwrap();
                continue;
            }
            hp2_potter_actors::initial_scheduler::Decision::Remove => {
                let removed = setup.initial.remove_pending_live_object(
                    &mut setup.world,
                    &mut |_, driver, bank| {
                        Err(ActorError::Unsupported {
                            what: format!(
                                "startup logical release52CF0 driver{driver} bank{bank:#x}"
                            ),
                            site: None,
                        })
                    },
                );
                println!(
                    "STARTUP036 removal={:?} outcome={removed:?}",
                    selected.object
                );
                if removed.is_err() {
                    completed = false;
                    break;
                }
                continue;
            }
            hp2_potter_actors::initial_scheduler::Decision::Callbacks { .. } => {}
        }
        let mut execution = setup
            .initial
            .attach_selected_execution(
                Resource::new(&fixture.dpsx, &fixture.parsed),
                &selected,
                &mut setup.world,
                globals(),
                next_object_layout(),
            )
            .unwrap();
        let journal = setup.initial.take_startup_journal();
        let mut run = execution.run_with_shared_vm(
            &mut setup.world,
            &mut setup.level,
            &mut setup.initial,
            hp2_potter_actors::initial_execution::StartupInputs {
                constructor_globals: hp2_potter_actors::object_factory::ConstructorGlobals {
                    word_803ec_nonzero: false,
                    bytes_803e0: [0xA1, 0xB2, 0xC3],
                },
                object_layout: next_object_layout(),
            },
            setup.startup_vm.as_mut().unwrap(),
            journal,
        );
        println!(
            "STARTUP036 object{expected} fetches={} events={} outcome={:?}",
            run.fetches.len(),
            run.events.len(),
            run.outcome
        );
        export_callback(&setup.world, &execution, &run);
        if expected == 148 {
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x60C50 }));
        }
        if run.outcome.is_err() {
            setup
                .initial
                .resume_startup_journal(run.take_startup_journal())
                .unwrap();
            completed = false;
            break;
        }
        setup
            .initial
            .resume_startup_journal(run.take_startup_journal())
            .unwrap();
        setup
            .initial
            .complete_callback(&execution, &run, &setup.world)
            .unwrap();
        executions.push(execution);
    }
    println!(
        "STARTUP036_SWEEP completed={completed} callbacks={} journal={} attachments={}",
        executions.len(),
        setup.initial.startup_journal().events().len(),
        setup.initial.execution_attachment_count()
    );
    // Diagnostic continuation through the established call order, stopping at the first dependency.
    // This does not claim the remaining frame services, draw tail, or a second complete sweep.
    if completed && std::env::var_os("HP2_STARTUP036_PHASES").is_some() {
        let mut journal = setup.initial.take_startup_journal();
        let tail = hp2_potter_actors::startup_tick_tail::execute(&mut setup.world, |store| {
            journal.record(StartupEventKind::SweepWrite(store));
        });
        setup.initial.resume_startup_journal(journal).unwrap();
        println!("STARTUP036_PHASE scheduler_tail outcome={tail:?}");
        if tail.is_ok() {
            type Phase = fn(&mut World) -> Result<(), ActorError>;
            let phases: [(&str, Phase); 3] = [
                ("physics", hp2_potter_actors::physics::physics_phase),
                ("post", hp2_potter_actors::post::post_phase),
                ("effects", hp2_potter_actors::effects::tick),
            ];
            for (name, phase) in phases {
                let result = phase(&mut setup.world);
                println!("STARTUP036_PHASE {name} outcome={result:?}");
                if result.is_err() {
                    break;
                }
            }
        }
    }
    if std::env::var_os("HP2_STARTUP036_EVENTS").is_some() {
        for event in setup.initial.startup_journal().events() {
            emit_startup_event_with_prefix(event, "STARTUP036_EVENT ");
        }
    }
}

#[test]
fn callbacks_share_vm_and_reject_substituted_or_inactive_services() {
    let (mut setup, mut run, _, _) = run_continuous_resource_callback_mode(true);
    let inputs = hp2_potter_actors::initial_execution::StartupInputs {
        constructor_globals: hp2_potter_actors::object_factory::ConstructorGlobals {
            word_803ec_nonzero: false,
            bytes_803e0: [0xA1, 0xB2, 0xC3],
        },
        object_layout: next_object_layout(),
    };
    let calls = setup.execution.calls();
    let before_heap = setup.world.heap.clone();
    let before_actor = setup.world.actor(setup.execution.actor()).unwrap().clone();
    let mut duplicate = setup.execution.run_with_shared_vm(
        &mut setup.world,
        &mut setup.level,
        &mut setup.initial,
        inputs,
        setup.startup_vm.as_mut().unwrap(),
        run.take_startup_journal(),
    );
    assert!(duplicate.outcome.is_err());
    assert!(duplicate.fetches.is_empty());
    assert_eq!(setup.execution.calls(), calls);
    assert_eq!(setup.world.heap, before_heap);
    assert_eq!(
        *setup.world.actor(setup.execution.actor()).unwrap(),
        before_actor
    );
    setup
        .initial
        .resume_startup_journal(duplicate.take_startup_journal())
        .unwrap();
    setup
        .initial
        .complete_callback(&setup.execution, &run, &setup.world)
        .unwrap();
    let selected = setup
        .initial
        .begin_next_live_object(&setup.world)
        .unwrap()
        .unwrap();
    setup
        .initial
        .gate_pending_world_object(&mut setup.world)
        .unwrap();
    let fixture = fixture();
    let mut next = setup
        .initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            &selected,
            &mut setup.world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let mut foreign = InitialVm::new(globals());
    let globals_before = foreign.globals().clone();
    let journal = setup.initial.take_startup_journal();
    let event_count = journal.events().len();
    let before_heap = setup.world.heap.clone();
    let mut rejected = next.run_with_shared_vm(
        &mut setup.world,
        &mut setup.level,
        &mut setup.initial,
        inputs,
        &mut foreign,
        journal,
    );
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.events.len(), event_count);
    assert_eq!(next.calls(), 0);
    assert_eq!(foreign.globals(), &globals_before);
    assert_eq!(setup.world.heap, before_heap);
    let mut accepted = next.run_with_shared_vm(
        &mut setup.world,
        &mut setup.level,
        &mut setup.initial,
        inputs,
        setup.startup_vm.as_mut().unwrap(),
        rejected.take_startup_journal(),
    );
    assert_eq!(accepted.outcome, Ok(VmStop::Yielded { pc: 0x60C50 }));
    assert!(
        setup
            .startup_vm
            .as_ref()
            .unwrap()
            .resource_owner()
            .is_some()
    );
    assert!(next.script().resource_owner().is_none());
    let journal = accepted.take_startup_journal();
    let inactive = next.run_with_lifecycle(
        &mut setup.world,
        &mut setup.level,
        &mut setup.initial,
        inputs,
        journal,
    );
    assert!(inactive.outcome.is_err());
    assert_eq!(next.calls(), 1);
    assert!(inactive.fetches.is_empty());
}

#[test]
fn ui_context_reset_matches_source_stores_and_keeps_unknown_adjacent_bytes() {
    use hp2_potter_actors::ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT, UiContexts};
    let fixture = fixture();
    let mut contexts = UiContexts::unknown();
    assert!(contexts.read_byte(SECOND_CONTEXT).is_err());
    let mut stores = Vec::new();
    contexts.reset_observed(|store| stores.push(store)).unwrap();
    assert_eq!(stores.len(), 20);
    for (ordinal, store) in stores.iter().enumerate() {
        let instruction = u32::from_le_bytes(
            fixture
                .exe
                .bytes_at(store.pc, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        );
        let expected_op = match store.width {
            1 => 0x28,
            2 => 0x29,
            4 => 0x2B,
            _ => unreachable!(),
        };
        assert_eq!(instruction >> 26, expected_op, "store pc{:x}", store.pc);
        assert_eq!((instruction >> 21) & 31, 4); // a0 points to this record.
        let base = if ordinal < 10 {
            FIRST_CONTEXT
        } else {
            SECOND_CONTEXT
        };
        assert_eq!(store.address, base + (instruction & 0xFFFF));
    }
    for base in [FIRST_CONTEXT, SECOND_CONTEXT] {
        for offset in [0, 1, 2] {
            assert_eq!(contexts.read_byte(base + offset), Ok(0));
        }
        assert!(contexts.read_byte(base + 3).is_err());
        assert!(contexts.read_word(base).is_err());
        assert_eq!(contexts.read_word(base + 0x5B4), Ok(u32::MAX));
        assert!(contexts.read_byte(base + 0x5AA).is_err());
    }
    let before = contexts.clone();
    contexts.reset_observed(|_| {}).unwrap();
    assert_eq!(contexts, before);
}

#[test]
fn property174_uses_native_status_byte_and_preserves_source_short_circuit() {
    use hp2_potter_actors::props::{Subject, push_property};
    let mut setup = setup(fixture());
    setup.world.actors[0].sp = 0;
    setup.world.engine.word_7dc64 = 1;
    setup.world.engine.words.remove(&0x7EBCC);
    push_property(&mut setup.world, 0, Subject::Actor(0), 174).unwrap();
    assert_eq!(setup.world.pop(0).unwrap(), Value::Int(1));
    setup.world.engine.word_7dc64 = 0;
    assert!(push_property(&mut setup.world, 0, Subject::Actor(0), 174).is_err());
    let mut contexts = hp2_potter_actors::ui_contexts::UiContexts::unknown();
    contexts.reset_observed(|_| {}).unwrap();
    setup.world.engine.ui_contexts = Some(contexts);
    // A legacy continuation value must not override the recovered native owner.
    setup.world.engine.words.insert(0x7EBCC, 0xFFFFFFFF);
    push_property(&mut setup.world, 0, Subject::Actor(0), 174).unwrap();
    assert_eq!(setup.world.pop(0).unwrap(), Value::Int(0));
}

#[test]
fn op_c6_designates_object_index_and_preserves_source_store_order() {
    let mut setup = setup(fixture());
    let actor = setup.execution.actor();
    assert_ne!(actor, setup.world.actor(actor).unwrap().object);
    setup.world.dpsx_state.insert(0x3000, 0xC6);
    setup.world.dpsx_state.insert(0x3004, 0xB3);
    setup
        .world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
        .unwrap();
    setup
        .world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, 0x20)
        .unwrap();
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(setup.world.camera, setup.world.actor(actor).unwrap().object);
    assert_eq!(
        setup.world.actor(actor).unwrap().obj.u32(0x9C),
        Ok(0x08000026)
    );
    let stores = run
        .events
        .iter()
        .filter_map(|event| match &event.kind {
            StartupEventKind::Write(write) if [0x41258, 0x41264].contains(&write.store.pc) => {
                Some(write.store)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(stores.len(), 2);
    assert_eq!((stores[0].pc, stores[0].address), (0x41258, 0x7DCAC));
    assert_eq!(stores[1].pc, 0x41264);
    let fixture = fixture();
    for store in stores {
        let instruction = u32::from_le_bytes(
            fixture
                .exe
                .bytes_at(store.pc, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        );
        assert_eq!(instruction >> 26, 0x2B);
    }
}

#[test]
fn fixed_reset_and_property111_share_current_memory_without_snapshot_alias() {
    use hp2_potter_actors::props::{Subject, push_property_with_level};
    let mut setup = setup(fixture());
    let before = setup.level.initial_memory().unwrap().current().to_vec();
    let mut stores = Vec::new();
    hp2_potter_actors::initial_loader_globals::write_level_reset_fixed_fields(
        &mut setup.level,
        &mut setup.world.engine,
        |store| stores.push(store),
    )
    .unwrap();
    assert_eq!(
        stores.iter().map(|store| store.pc).collect::<Vec<_>>(),
        [0x38948, 0x3894C, 0x38950, 0x38954, 0x3895C]
    );
    let fixture = fixture();
    for store in &stores {
        let instruction = u32::from_le_bytes(
            fixture
                .exe
                .bytes_at(store.pc, 4)
                .unwrap()
                .try_into()
                .unwrap(),
        );
        let op = match store.width {
            1 => 0x28,
            2 => 0x29,
            _ => 0x2B,
        };
        assert_eq!(instruction >> 26, op);
        let base = if ((instruction >> 21) & 31) == 16 {
            0x82F40u32
        } else {
            0x80000u32
        };
        assert_eq!(
            base.wrapping_add((instruction as i16 as i32) as u32),
            store.address
        );
    }
    let memory = setup.level.initial_memory().unwrap();
    assert_eq!(memory.read_current_u32(0x84A7C).unwrap(), 0x8000);
    assert_eq!(memory.read_current_u32(0x84A80).unwrap(), 0x8000);
    // +15 is outside SH844D4; current byte25 retains its explicit patterned input.
    assert_eq!(
        memory.read_current_u8(0x844D6).unwrap(),
        before[5].to_le_bytes()[2]
    );
    assert_eq!(
        memory.read_current_u8(0x844D9).unwrap(),
        before[6].to_le_bytes()[1]
    );
    setup.world.engine.words.insert(0x84A7C, 0xDEADBEEF);
    setup.world.actors[0].sp = 0;
    for value in [0x8000, 0x87654321] {
        setup
            .level
            .initial_memory_mut()
            .unwrap()
            .write_current_u32(0x84A7C, value)
            .unwrap();
        push_property_with_level(
            &mut setup.world,
            0,
            Subject::Actor(0),
            111,
            Some(&mut setup.level),
        )
        .unwrap();
        assert_eq!(setup.world.pop(0).unwrap(), Value::Int(value as i32));
    }
}

#[test]
fn free_primary_slots_keep_reset_subword_validity_before_dynamic_construction() {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    initial
        .install_initial_world(&mut world, next_object_layout(), Default::default())
        .unwrap();
    for object in 0..95 {
        let ObjectEntry::Static(block) = &world.objects[object] else {
            panic!("free object {object}")
        };
        assert_eq!(block.u32(0x13C), Ok(0));
        assert_eq!(block.u16(0x140), Ok(0x1000));
        assert!(block.u16(0x142).is_err());
        assert!(block.u8(0x155).is_err());
        assert!(block.u32(0x24).is_err());
        assert_eq!(block.u8(0x156), Ok(0xFF));
        assert_eq!(
            block.value(0x0C),
            Ok(if object == 0 {
                Value::ZERO
            } else {
                Value::Ptr(Ptr::Object(object - 1))
            })
        );
    }
}

#[test]
fn sweep_prologue_uses_live_mask_wrapping_counter_and_source_store_order() {
    let mut setup = setup(fixture());
    setup.world.engine.words.insert(0x7DB38, 1);
    setup.world.engine.words.insert(0x803E8, 0x12345678);
    setup.world.engine.tick_counter = u32::MAX;
    setup.world.engine.pair_request = 7;
    setup.world.property_98.cached_subject = hp2_potter_actors::world::CachedSubject::Object(149);
    setup.world.property_98.result_7f788 = Some(0x7654);
    let mut stores = Vec::new();
    let head =
        hp2_potter_actors::startup_sweep::begin(&mut setup.world, |s| stores.push(s)).unwrap();
    assert_eq!(head, setup.world.first_object());
    assert_eq!(setup.world.engine.tick_counter, 0);
    assert_eq!(setup.world.engine.pair_request, 0);
    assert_eq!(
        setup.world.property_98.cached_subject,
        hp2_potter_actors::world::CachedSubject::Empty
    );
    assert_eq!(setup.world.property_98.result_7f788, Some(0x7654));
    assert_eq!(setup.world.engine.word(0x803E4).unwrap(), 0x12345678);
    assert_eq!(
        stores
            .iter()
            .map(|s| (s.pc, s.address, s.width, s.value))
            .collect::<Vec<_>>(),
        vec![
            (0x3AC4C, 0x7F42C, 4, 0x30),
            (0x3AC74, 0x7FBF8, 4, 0),
            (0x3AC84, 0x7F42C, 4, 0x58),
            (0x39E08, 0x7E474, 4, 0),
            (0x3AC9C, 0x7DB24, 4, 0),
            (0x3ACA4, 0x7E530, 4, 0),
            (0x3ACAC, 0x803E4, 4, 0x12345678),
        ]
    );
    let f = fixture();
    for store in &stores {
        let instruction =
            u32::from_le_bytes(f.exe.bytes_at(store.pc, 4).unwrap().try_into().unwrap());
        assert_eq!(instruction >> 26, 0x2B);
        assert_eq!((instruction >> 21) & 31, 1);
        assert_eq!(
            0x80000u32.wrapping_add((instruction as i16 as i32) as u32),
            store.address
        );
    }
    setup.world.engine.words.insert(0x7DB38, 0);
    setup.world.engine.words.insert(0x803E8, 5);
    stores.clear();
    hp2_potter_actors::startup_sweep::begin(&mut setup.world, |s| stores.push(s)).unwrap();
    assert_eq!(setup.world.engine.tick_counter, 1);
    assert_eq!(setup.world.engine.word(0x803E4).unwrap(), 5);
    assert_eq!(stores.len(), 6);
}

#[test]
fn sweep_prologue_missing_reads_preserve_completed_prefix() {
    let mut setup = setup(fixture());
    setup.world.engine.words.remove(&0x7DB38);
    let mut stores = Vec::new();
    assert!(hp2_potter_actors::startup_sweep::begin(&mut setup.world, |s| stores.push(s)).is_err());
    assert_eq!(
        stores.iter().map(|s| s.pc).collect::<Vec<_>>(),
        vec![0x3AC4C]
    );
    assert_eq!(setup.world.engine.tick_counter, 0);
    setup.world.engine.words.insert(0x7DB38, 0);
    setup.world.engine.words.remove(&0x803E8);
    setup.world.engine.pair_request = 9;
    setup.world.property_98.cached_subject = hp2_potter_actors::world::CachedSubject::Object(5);
    stores.clear();
    assert!(hp2_potter_actors::startup_sweep::begin(&mut setup.world, |s| stores.push(s)).is_err());
    assert_eq!(
        stores.iter().map(|s| s.pc).collect::<Vec<_>>(),
        vec![0x3AC4C, 0x3AC74, 0x39E08]
    );
    assert_eq!(setup.world.engine.tick_counter, 1);
    assert_eq!(setup.world.engine.pair_request, 9);
    assert_eq!(
        setup.world.property_98.cached_subject,
        hp2_potter_actors::world::CachedSubject::Object(5)
    );
}

#[test]
fn initial_scene_masks_are_source_writes_before_sweep_consumer() {
    let mut setup = setup(fixture());
    setup.world.engine.words.insert(0x803E8, 0xDEADBEEF);
    setup.world.engine.words.insert(0x803EC, 0x12345678);
    setup.world.engine.words.insert(0x803E4, 0xABCDEF01);
    let mut writes = Vec::new();
    hp2_potter_actors::initial_loader_globals::clear_initial_scene_masks(
        &mut setup.world.engine,
        |s| writes.push(s),
    );
    assert_eq!(setup.world.engine.word(0x803E8).unwrap(), 0);
    assert_eq!(setup.world.engine.word(0x803EC).unwrap(), 0);
    assert_eq!(setup.world.engine.word(0x803E4).unwrap(), 0xABCDEF01);
    assert_eq!(
        writes
            .iter()
            .map(|s| (s.pc, s.address, s.width, s.value))
            .collect::<Vec<_>>(),
        vec![(0x3BFCC, 0x803EC, 4, 0), (0x3BFD4, 0x803E8, 4, 0)]
    );
    let f = fixture();
    for s in writes {
        let instruction = u32::from_le_bytes(f.exe.bytes_at(s.pc, 4).unwrap().try_into().unwrap());
        assert_eq!(instruction, 0xAC200000 | (s.address & 0xFFFF));
    }
}

#[test]
fn production_driver_reaches_same_first_sweep_frontier036() {
    use hp2_potter_actors::startup_driver::{StartupDriver, StartupDriverContext};
    let PreparedContinuous {
        fixture,
        mut initial,
        mut world,
        mut level,
        owner,
        ..
    } = prepare_continuous_callback_mode(true);
    let mut shared_vm = InitialVm::new(globals());
    shared_vm.enable_explicit_current_inputs();
    shared_vm.install_resource_owner(owner).unwrap();
    let mut driver = StartupDriver::new();
    let mut release = |_: &mut World, driver: u8, bank: u32| {
        Err(ActorError::Unsupported {
            what: format!("startup logical release52CF0 driver{driver} bank{bank:#x}"),
            site: None,
        })
    };
    let outcome = driver.run_sweep_observed(
        &mut StartupDriverContext {
            initial: &mut initial,
            world: &mut world,
            level: &mut level,
            shared_vm: &mut shared_vm,
            resource: Resource::new(&fixture.dpsx, &fixture.parsed),
            port: None,
            mark_tail: None,
            globals: globals(),
            startup_inputs: hp2_potter_actors::initial_execution::StartupInputs {
                constructor_globals: hp2_potter_actors::object_factory::ConstructorGlobals {
                    word_803ec_nonzero: false,
                    bytes_803e0: [0xA1, 0xB2, 0xC3],
                },
                object_layout: next_object_layout(),
            },
            object_layout: next_object_layout(),
            release: &mut release,
        },
        export_callback,
    );
    println!(
        "STARTUP036_PRODUCTION_DRIVER selected={} completed={} attempts={} skipped={} removed={} journal={} outcome={outcome:?}",
        driver.report().selected,
        driver.report().completed_callbacks,
        driver.report().callbacks.len(),
        driver.report().skipped,
        driver.report().removed,
        initial.startup_journal().events().len()
    );
    assert!(outcome.is_err());
    assert_eq!(driver.report().completed_callbacks, 62);
    assert_eq!(driver.report().callbacks.len(), 63);
    assert!(format!("{outcome:?}").contains("fn_00052CB0"));
    assert!(driver.is_terminal());
    if std::env::var_os("HP2_STARTUP036_EVENTS").is_some() {
        for event in initial.startup_journal().events() {
            emit_startup_event_with_prefix(event, "STARTUP036_EVENT ");
        }
    }
}
