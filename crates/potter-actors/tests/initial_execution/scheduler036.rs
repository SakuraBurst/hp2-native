use super::*;
use hp2_potter_actors::initial_scheduler::Decision;

fn installed() -> (Fixture, InitialState, World) {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    initial
        .install_initial_world(&mut world, next_object_layout(), Default::default())
        .unwrap();
    (fixture, initial, world)
}

fn skip_rest(initial: &mut InitialState, world: &mut World) -> Vec<PoolObject> {
    let mut visited = Vec::new();
    while let Some(selected) = initial.begin_next_live_object(world).unwrap() {
        let index = initial.world_object_index(selected.object).unwrap();
        let actor = world.actor_of(index).unwrap();
        // Explicit gate fixture; these writes are not natural acceptance inputs.
        world
            .actor_mut(actor)
            .unwrap()
            .obj
            .set_u32(0xA0, 0x18000)
            .unwrap();
        let gate = initial.gate_pending_live_object(world, None).unwrap();
        assert!(matches!(gate.decision, Decision::Skip { .. }));
        assert_eq!(gate.entry_next, selected.saved_next);
        if selected.object.pool == PoolKind::Primary && selected.saved_next.is_none() {
            let store = initial
                .startup_journal()
                .events()
                .iter()
                .rev()
                .find_map(|event| {
                    if let StartupEventKind::CallerWrite(write) = &event.kind {
                        Some(write.store)
                    } else {
                        None
                    }
                })
                .unwrap();
            assert_eq!(
                (store.pc, store.address, store.value),
                (0x3ACD0, 0x7E46C, 0)
            );
        }
        initial.complete_live_skip(world).unwrap();
        visited.push(selected.object);
    }
    visited
}

#[test]
fn two_sweeps_keep_primary_null_separate_from_secondary_head() {
    let (_, mut initial, mut world) = installed();
    initial.begin_live_sweep(&world).unwrap();
    let first = skip_rest(&mut initial, &mut world);
    assert_eq!(first.len(), 61);
    assert_eq!(
        first
            .iter()
            .filter(|object| object.pool == PoolKind::Primary)
            .count(),
        55
    );
    assert_eq!(
        first
            .iter()
            .filter(|object| object.pool == PoolKind::Secondary)
            .count(),
        6
    );
    initial.begin_live_sweep(&world).unwrap();
    let second = skip_rest(&mut initial, &mut world);
    assert_eq!(first, second);
    assert_eq!(initial.execution_attachment_count(), 0);
}

#[test]
fn a_completed_run_cannot_complete_the_next_selection_of_the_same_object() {
    let (fixture, mut initial, mut world) = installed();
    initial.begin_live_sweep(&world).unwrap();
    let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
    let mut execution = initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            &selected,
            &mut world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let actor = execution.actor();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, 0x10)
        .unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xA0, 0)
        .unwrap();
    let gate = initial
        .gate_pending_live_object(&mut world, Some(0))
        .unwrap();
    assert!(matches!(gate.decision, Decision::Callbacks { .. }));
    let mut level = level(&fixture, None);
    let inputs = hp2_potter_actors::initial_execution::StartupInputs {
        constructor_globals: hp2_potter_actors::object_factory::ConstructorGlobals {
            word_803ec_nonzero: false,
            bytes_803e0: [0; 3],
        },
        object_layout: next_object_layout(),
    };
    let journal = initial.take_startup_journal();
    let mut run =
        execution.run_with_lifecycle(&mut world, &mut level, &mut initial, inputs, journal);
    assert!(run.outcome.is_ok(), "{:?}", run.outcome);
    initial
        .resume_startup_journal(run.take_startup_journal())
        .unwrap();
    initial.complete_callback(&execution, &run, &world).unwrap();
    assert_eq!(skip_rest(&mut initial, &mut world).len(), 60);
    initial.begin_live_sweep(&world).unwrap();
    let again = initial.begin_next_live_object(&world).unwrap().unwrap();
    assert_eq!(again.object, selected.object);
    assert!(matches!(
        initial.complete_callback(&execution, &run, &world),
        Err(SchedulerError::CallbackOwnerMismatch(_))
    ));
    initial
        .gate_pending_live_object(&mut world, Some(0))
        .unwrap();
    let journal = initial.take_startup_journal();
    let mut second =
        execution.run_with_lifecycle(&mut world, &mut level, &mut initial, inputs, journal);
    assert!(second.outcome.is_ok(), "{:?}", second.outcome);
    initial
        .resume_startup_journal(second.take_startup_journal())
        .unwrap();
    initial
        .complete_callback(&execution, &second, &world)
        .unwrap();
    assert_eq!(execution.calls(), 2);
}
