use super::*;
use hp2_potter_actors::startup_driver::{StartupDriver, StartupDriverContext, StartupDriverError};
use hp2_potter_actors::startup_runtime::{Parts, RunningStartup};

#[test]
fn runtime_handoff_rejects_equal_but_foreign_reset_memory_without_consuming_prefix() {
    let local = super::factory036::prepared_constructor_setup();
    let foreign = super::factory036::prepared_constructor_setup();
    assert_eq!(local.level.initial_memory(), foreign.level.initial_memory());
    let journal = local.initial.startup_journal().events().to_vec();
    let actors = local.world.actors.clone();
    let payload = local.world.heap.frame_blocks().unwrap().payload_snapshots();
    let original_level = local.level;
    let parts = Parts {
        initial: local.initial,
        world: local.world,
        level: foreign.level,
        vm: InitialVm::new(globals()),
        driver: StartupDriver::new(),
    };
    let rejected = match RunningStartup::try_new(parts) {
        Err(error) => error,
        Ok(_) => panic!("equal foreign current memory accepted"),
    };
    assert!(rejected.error.to_string().contains("actual reset owner"));
    let mut parts = rejected.parts;
    assert_eq!(parts.initial.startup_journal().events(), journal);
    assert_eq!(parts.world.actors, actors);
    assert_eq!(
        parts.world.heap.frame_blocks().unwrap().payload_snapshots(),
        payload
    );
    parts.level = original_level;
    // Returning the correct level passes identity validation, then correctly rejects missing
    // graphics/sound owners. Handoff cannot fabricate those services or claim startup completion.
    let rejected = match RunningStartup::try_new(parts) {
        Err(error) => error,
        Ok(_) => panic!("missing runtime services accepted"),
    };
    assert!(
        rejected
            .error
            .to_string()
            .contains("graphics owner missing")
    );
    assert_eq!(rejected.parts.initial.startup_journal().events(), journal);
    assert_eq!(rejected.parts.world.actors, actors);
}

#[test]
fn continuous_driver_rejects_foreign_reset_owner_before_any_tick_or_claim() {
    let mut local = super::factory036::prepared_constructor_setup();
    let mut foreign = super::factory036::prepared_constructor_setup();
    let journal = local.initial.startup_journal().events().to_vec();
    let actors = local.world.actors.clone();
    let current = foreign.level.initial_memory().unwrap().clone();
    let mut vm = InitialVm::new(globals());
    vm.enable_explicit_current_inputs();
    vm.install_resource_owner(local.owner).unwrap();
    let mut driver = StartupDriver::new();
    let mut release = |_: &mut World, _: u8, _: u32| -> Result<(), ActorError> {
        panic!("release before foreign-level guard")
    };
    let mut context = StartupDriverContext {
        initial: &mut local.initial,
        world: &mut local.world,
        level: &mut foreign.level,
        shared_vm: &mut vm,
        resource: Resource::new(&local.fixture.dpsx, &local.fixture.parsed),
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
    };
    assert_eq!(
        driver.run_update_observed(&mut context, 16, |_, _, _| panic!("callback before guard")),
        Err(StartupDriverError::LifecycleOwnerMismatch)
    );
    assert!(!driver.is_terminal());
    assert_eq!(local.initial.startup_journal().events(), journal);
    assert_eq!(local.initial.execution_attachment_count(), 0);
    assert_eq!(local.world.actors, actors);
    assert_eq!(foreign.level.initial_memory(), Some(&current));
}

#[test]
fn native_history_is_live_reset_prefix_and_foreign_or_cloned_ledger_is_rejected() {
    use hp2_potter_actors::progress_history::{ActualEvent, MemoryEventKind};
    let mut local = super::factory036::prepared_constructor_setup();
    let mut foreign = super::factory036::prepared_constructor_setup();
    let history = local.world.progress_history.as_ref().unwrap();
    assert!(history.actual_reset_complete());
    assert_eq!(history.actual_bindings().len(), 61);
    let reset: Vec<_> = history
        .actual_events()
        .iter()
        .filter_map(|event| match event {
            ActualEvent::Memory(memory) if memory.kind == MemoryEventKind::Reset => Some(memory),
            _ => None,
        })
        .collect();
    assert_eq!(reset.len(), 1380);
    assert_eq!(
        (reset[0].address, reset[0].before[0]),
        (0x844DD, Some(0x3E))
    );
    assert_eq!(reset.last().unwrap().address, 0x84A60);
    assert_eq!(history.actual_events().len(), 1388);
    assert!(
        matches!(history.actual_events().first(), Some(ActualEvent::Memory(event)) if event.native_pc == 0x38948 && event.binding.is_none())
    );
    assert!(
        matches!(history.actual_events().last(), Some(ActualEvent::Memory(event)) if event.native_pc == 0x17750 && event.address == 0x84AAD && event.binding.is_none())
    );
    let cloned = history.clone();
    let actual = local.world.progress_history.take().unwrap();
    let journal = local.initial.startup_journal().events().to_vec();
    let actors = local.world.actors.clone();
    let mut parts = Parts {
        initial: local.initial,
        world: local.world,
        level: local.level,
        vm: InitialVm::new(globals()),
        driver: StartupDriver::new(),
    };
    for replacement in [None, Some(cloned), foreign.world.progress_history.take()] {
        parts.world.progress_history = replacement;
        let rejected = match RunningStartup::try_new(parts) {
            Err(error) => error,
            Ok(_) => panic!("foreign or missing ledger accepted"),
        };
        assert!(
            rejected.error.to_string().contains("history"),
            "{}",
            rejected.error
        );
        parts = rejected.parts;
        assert_eq!(parts.initial.startup_journal().events(), journal);
        assert_eq!(parts.world.actors, actors);
    }
    parts.world.progress_history = Some(actual);
    let rejected = match RunningStartup::try_new(parts) {
        Err(error) => error,
        Ok(_) => panic!("missing graphics fabricated"),
    };
    assert!(
        rejected
            .error
            .to_string()
            .contains("graphics owner missing")
    );
}

#[test]
fn external_byte_zero_input_is_distinct_from_native_writers_and_cannot_be_repeated() {
    use hp2_potter_actors::progress_history::{ActualEvent, ByteRead};
    let mut local = super::factory036::prepared_constructor_setup();
    let foreign = super::factory036::prepared_constructor_setup();
    let history = local.world.progress_history.as_mut().unwrap();
    let before = history.actual_events().to_vec();
    assert!(
        history
            .record_preburrow_byte_zero_input(&foreign.level)
            .is_err()
    );
    assert_eq!(history.actual_events(), before);
    // Declaring an input does not supply its value. The caller explicitly provides this one byte.
    assert!(
        history
            .record_preburrow_byte_zero_input(&local.level)
            .is_err()
    );
    local.level.write_interaction_fixed(0, 0x1000).unwrap();
    history
        .record_preburrow_byte_zero_input(&local.level)
        .unwrap();
    assert!(
        matches!(history.actual_events().last(), Some(ActualEvent::BoundaryInput(input)) if input.address == 0x844DD && input.value == 1)
    );
    let input_index = history.actual_events().len() - 1;
    let binding = history.actual_bindings()[0];
    let read = ByteRead {
        binding,
        script_pc: 0x3000,
        script_word: 0x173,
        index: 0,
    };
    assert_eq!(history.read_actual_byte(read, &local.level), Ok(0x1000));
    assert!(
        matches!(history.actual_events().last(), Some(ActualEvent::Memory(event)) if event.origins.len() == 8 && event.origins.iter().all(|(_, origin)| *origin == input_index))
    );
    let count = history.actual_events().len();
    assert!(
        history
            .record_preburrow_byte_zero_input(&local.level)
            .is_err()
    );
    assert_eq!(history.actual_events().len(), count);
    assert_eq!(local.level.read_interaction_fixed(100 << 12), Ok(0));
    assert_eq!(local.level.read_interaction_fixed(101 << 12), Ok(0));
}

#[test]
fn retained_driver_rejects_invalid_native_history_before_every_entry_effect() {
    let mut local = super::factory036::prepared_constructor_setup();
    let mut foreign = super::factory036::prepared_constructor_setup();
    local.world.engine.words.insert(0x7DBD0, 0);
    local.world.engine.words.insert(0x7DBB8, 2);
    local.world.engine.accumulator = 0;

    let actual = local.world.progress_history.take().unwrap();
    let cloned = actual.clone();
    let foreign_history = foreign.world.progress_history.take().unwrap();
    let engine = local.world.engine.clone();
    let journal = local.initial.startup_journal().events().to_vec();
    let actors = local.world.actors.clone();
    let objects = local.world.objects.clone();
    let object_order = local.world.object_order.clone();
    let heap = local.world.heap.frame_blocks().unwrap().payload_snapshots();
    let current = local.level.initial_memory().unwrap().clone();
    let level = local.level.snapshot();
    let rand = local.world.rand;
    let rng_log = local.world.rng_log.clone();
    let rng_actor = local.world.rng_actor;
    let effects = local.world.effects.clone();
    let mut vm = InitialVm::new(globals());
    vm.enable_explicit_current_inputs();
    vm.install_resource_owner(local.owner).unwrap();
    let vm_before = format!("{:?}", vm);
    let mut driver = StartupDriver::new();
    let driver_before = format!("{:?}", driver);
    let mut release = |_: &mut World, _: u8, _: u32| -> Result<(), ActorError> {
        panic!("release before native-history guard")
    };
    macro_rules! context {
        () => {
            StartupDriverContext {
                initial: &mut local.initial,
                world: &mut local.world,
                level: &mut local.level,
                shared_vm: &mut vm,
                resource: Resource::new(&local.fixture.dpsx, &local.fixture.parsed),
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
            }
        };
    }
    macro_rules! assert_rejected_without_effects {
        ($result:expr, $case:expr) => {{
            assert_eq!(
                $result,
                Err(StartupDriverError::LifecycleOwnerMismatch),
                "{}",
                $case
            );
            assert!(!driver.is_terminal(), "{}", $case);
            assert_eq!(format!("{:?}", driver), driver_before, "{}", $case);
            assert_eq!(format!("{:?}", vm), vm_before, "{}", $case);
            assert_eq!(
                local.initial.startup_journal().events(),
                journal,
                "{}",
                $case
            );
            assert_eq!(local.initial.execution_attachment_count(), 0, "{}", $case);
            assert_eq!(local.world.engine, engine, "{}", $case);
            assert_eq!(local.world.actors, actors, "{}", $case);
            assert_eq!(local.world.objects, objects, "{}", $case);
            assert_eq!(local.world.object_order, object_order, "{}", $case);
            assert_eq!(
                local.world.heap.frame_blocks().unwrap().payload_snapshots(),
                heap,
                "{}",
                $case
            );
            assert_eq!(local.level.initial_memory(), Some(&current), "{}", $case);
            assert_eq!(local.level.snapshot(), level, "{}", $case);
            assert_eq!(local.world.rand, rand, "{}", $case);
            assert_eq!(local.world.rng_log, rng_log, "{}", $case);
            assert_eq!(local.world.rng_actor, rng_actor, "{}", $case);
            assert_eq!(local.world.effects, effects, "{}", $case);
        }};
    }

    for (name, replacement) in [
        ("missing", None),
        ("cloned", Some(cloned)),
        ("coherent foreign", Some(foreign_history)),
    ] {
        local.world.progress_history = replacement;
        assert_rejected_without_effects!(
            driver.run_tick_loop_observed(&mut context!(), 0, |_, _, _| {
                panic!("zero-tick callback before native-history guard")
            }),
            format!("{name}: zero-tick loop")
        );
        assert_rejected_without_effects!(
            driver.run_update_observed(&mut context!(), 0, |_, _, _| {
                panic!("update callback before native-history guard")
            }),
            format!("{name}: update")
        );
        assert_rejected_without_effects!(
            driver.run_sweep(&mut context!()),
            format!("{name}: sweep")
        );
    }

    local.world.progress_history = Some(actual);
    let report = driver
        .run_tick_loop_observed(&mut context!(), 0, |_, _, _| {
            panic!("recovered zero-tick loop ran a callback")
        })
        .unwrap();
    assert!(report.completed);
    assert!(report.ticks.is_empty());
    assert!(!driver.is_terminal());
    assert_eq!(local.world.engine.word(0x7E534), Ok(0));
    assert_eq!(
        local.initial.startup_journal().events().len(),
        journal.len() + 1
    );
}

#[test]
fn standalone_driver_without_bound_native_history_keeps_zero_tick_mode() {
    let mut local = prepare_continuous_callback_mode(true);
    assert!(local.world.progress_history.is_none());
    local.world.engine.words.insert(0x7DBD0, 0);
    local.world.engine.words.insert(0x7DBB8, 2);
    local.world.engine.accumulator = 0;
    let journal = local.initial.startup_journal().events().len();
    let mut vm = InitialVm::new(globals());
    vm.enable_explicit_current_inputs();
    vm.install_resource_owner(local.owner).unwrap();
    let mut driver = StartupDriver::new();
    let mut release = |_: &mut World, _: u8, _: u32| -> Result<(), ActorError> {
        panic!("standalone zero-tick release")
    };
    let mut context = StartupDriverContext {
        initial: &mut local.initial,
        world: &mut local.world,
        level: &mut local.level,
        shared_vm: &mut vm,
        resource: Resource::new(&local.fixture.dpsx, &local.fixture.parsed),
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
    };
    let report = driver
        .run_tick_loop_observed(&mut context, 0, |_, _, _| {
            panic!("standalone zero-tick callback")
        })
        .unwrap();
    assert!(report.completed);
    assert!(report.ticks.is_empty());
    assert!(!driver.is_terminal());
    assert_eq!(local.initial.startup_journal().events().len(), journal + 1);
}
