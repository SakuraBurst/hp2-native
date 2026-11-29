use super::*;

#[test]
fn followup_foreign_pair_must_not_advance_local_state() {
    let mut local = run_natural_next();
    let foreign = run_natural_next();
    let stages = local.selection.setup.initial.stages().to_vec();
    let journal = local
        .selection
        .setup
        .initial
        .startup_journal()
        .events()
        .to_vec();
    let claims = local.selection.setup.initial.execution_attachment_count();
    let result = local.selection.setup.initial.complete_callback(
        &foreign.next_execution,
        &foreign.next_run,
        &local.selection.setup.world,
    );
    assert!(result.is_err(), "foreign pair accepted: {result:?}");
    assert_eq!(local.selection.setup.initial.stages(), stages);
    assert_eq!(
        local.selection.setup.initial.startup_journal().events(),
        journal
    );
    assert_eq!(
        local.selection.setup.initial.execution_attachment_count(),
        claims
    );
}

#[test]
fn followup_foreign_world_must_not_accept_local_attachment() {
    let mut local = select_next_after_natural_first();
    let mut foreign = select_next_after_natural_first();
    let fixture = fixture();
    let actors = foreign.setup.world.actors.clone();
    let heap = foreign.setup.world.heap.clone();
    let claims = local.setup.initial.execution_attachment_count();
    let result = local.setup.initial.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        &local.selected,
        &mut foreign.setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(result.is_err(), "foreign World accepted local attachment");
    assert_eq!(foreign.setup.world.actors, actors);
    assert_eq!(foreign.setup.world.heap, heap);
    assert_eq!(local.setup.initial.execution_attachment_count(), claims);
}

#[test]
fn cloned_initial_state_cannot_complete_the_original_execution() {
    let local = run_natural_next();
    let mut cloned = local.selection.setup.initial.clone();
    let before = cloned.stages().to_vec();
    assert!(matches!(
        cloned.complete_callback(
            &local.next_execution,
            &local.next_run,
            &local.selection.setup.world
        ),
        Err(SchedulerError::LifecycleOwnerMismatch(_))
    ));
    assert_eq!(cloned.stages(), before);
}

#[test]
fn moved_lifecycle_retains_the_same_authority() {
    let local = run_natural_next();
    let mut moved = Box::new(local);
    moved
        .selection
        .setup
        .initial
        .resume_startup_journal(moved.next_run.take_startup_journal())
        .unwrap();
    let next = moved
        .selection
        .setup
        .initial
        .complete_callback(
            &moved.next_execution,
            &moved.next_run,
            &moved.selection.setup.world,
        )
        .unwrap();
    assert_eq!(next.unwrap().object.0, THIRD_OBJECT);
}

#[test]
fn cloned_world_cannot_run_the_original_execution() {
    let mut local = run_natural_next();
    let mut cloned = local.selection.setup.world.clone();
    let actors = cloned.actors.clone();
    let heap = cloned.heap.clone();
    let before_calls = local.next_execution.calls();
    let result = local
        .next_execution
        .run(&mut cloned, &mut local.selection.setup.level);
    assert!(result.outcome.is_err());
    assert!(result.fetches.is_empty());
    assert!(result.events.is_empty());
    assert_eq!(local.next_execution.calls(), before_calls);
    assert!(local.next_execution.callback_completed());
    assert_eq!(cloned.actors, actors);
    assert_eq!(cloned.heap, heap);
}

#[test]
fn equal_payload_heap_replacement_is_rejected_before_execution() {
    let mut local = run_natural_next();
    let world = &mut local.selection.setup.world;
    world.heap = world.heap.clone();
    let actors = world.actors.clone();
    let heap = world.heap.clone();
    let calls = local.next_execution.calls();
    let result = local
        .next_execution
        .run(world, &mut local.selection.setup.level);
    assert!(result.outcome.is_err());
    assert!(result.fetches.is_empty());
    assert_eq!(local.next_execution.calls(), calls);
    assert_eq!(world.actors, actors);
    assert_eq!(world.heap, heap);
}

#[test]
fn equal_payload_heap_replacement_is_rejected_before_attachment() {
    let mut local = select_next_after_natural_first();
    let fixture = fixture();
    local.setup.world.heap = local.setup.world.heap.clone();
    let actors = local.setup.world.actors.clone();
    let heap = local.setup.world.heap.clone();
    let claims = local.setup.initial.execution_attachment_count();
    let result = local.setup.initial.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        &local.selected,
        &mut local.setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(result.is_err());
    assert_eq!(local.setup.world.actors, actors);
    assert_eq!(local.setup.world.heap, heap);
    assert_eq!(local.setup.initial.execution_attachment_count(), claims);
}

#[test]
fn standalone_execution_does_not_authorize_guarded_completion() {
    let fixture = fixture();
    let mut selection = select_next_after_natural_first();
    let setup = &mut selection.setup;
    let constructed = setup
        .initial
        .constructed()
        .iter()
        .find(|created| created.object.0 == SECOND_OBJECT)
        .unwrap();
    let actor = setup.world.actor_of(SECOND_OBJECT).unwrap();
    let mut standalone = InitialExecution::new(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        constructed,
        &mut setup.world,
        actor,
        globals(),
    )
    .unwrap();
    let run = standalone.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_ok());
    assert!(standalone.callback_completed());
    let stages = setup.initial.stages().to_vec();
    let claims = setup.initial.execution_attachment_count();
    assert!(matches!(
        setup
            .initial
            .complete_callback(&standalone, &run, &setup.world),
        Err(SchedulerError::LifecycleOwnerMismatch(_))
    ));
    assert_eq!(setup.initial.stages(), stages);
    assert_eq!(setup.initial.execution_attachment_count(), claims);
}

#[test]
fn completed_run_cannot_advance_after_its_world_heap_was_swapped() {
    let mut local = run_natural_next();
    let mut foreign = run_natural_next();
    std::mem::swap(
        &mut local.selection.setup.world.heap,
        &mut foreign.selection.setup.world.heap,
    );
    let before = local.selection.setup.initial.stages().to_vec();
    assert!(matches!(
        local.selection.setup.initial.complete_callback(
            &local.next_execution,
            &local.next_run,
            &local.selection.setup.world,
        ),
        Err(SchedulerError::LifecycleOwnerMismatch(_))
    ));
    assert_eq!(local.selection.setup.initial.stages(), before);
    // Keeping the original heap alive in another World does not authorize completion either.
    assert!(matches!(
        local.selection.setup.initial.complete_callback(
            &local.next_execution,
            &local.next_run,
            &foreign.selection.setup.world,
        ),
        Err(SchedulerError::LifecycleOwnerMismatch(_))
    ));
    assert_eq!(local.selection.setup.initial.stages(), before);
}

#[test]
fn rejected_foreign_run_returns_the_incoming_journal_unchanged() {
    let mut local = run_natural_next();
    let mut foreign = run_natural_next();
    let journal = local.next_run.take_startup_journal();
    let events = journal.events().to_vec();
    let actors = foreign.selection.setup.world.actors.clone();
    let heap = foreign.selection.setup.world.heap.clone();
    let calls = local.next_execution.calls();
    let result = local.next_execution.run_with_journal(
        &mut foreign.selection.setup.world,
        &mut foreign.selection.setup.level,
        journal,
    );
    assert!(result.outcome.is_err());
    assert_eq!(result.events, events);
    assert!(result.fetches.is_empty());
    assert!(result.natives.is_empty());
    assert_eq!(local.next_execution.calls(), calls);
    assert_eq!(foreign.selection.setup.world.actors, actors);
    assert_eq!(foreign.selection.setup.world.heap, heap);
}

#[test]
fn local_frames_in_foreign_world_are_rejected_before_attachment() {
    let mut local = select_next_after_natural_first();
    let mut foreign = select_next_after_natural_first();
    std::mem::swap(&mut local.setup.world.heap, &mut foreign.setup.world.heap);
    let local_actors = local.setup.world.actors.clone();
    let local_heap = local.setup.world.heap.clone();
    let foreign_actors = foreign.setup.world.actors.clone();
    let foreign_heap = foreign.setup.world.heap.clone();
    let stages = local.setup.initial.stages().to_vec();
    let journal = local.setup.initial.startup_journal().events().to_vec();
    let claims = local.setup.initial.execution_attachment_count();
    let fixture = fixture();
    let result = local.setup.initial.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        &local.selected,
        &mut foreign.setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(matches!(
        result,
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::LifecycleOwnerMismatch(object)
        )) if object == local.selected.object
    ));
    assert_eq!(local.setup.world.actors, local_actors);
    assert_eq!(local.setup.world.heap, local_heap);
    assert_eq!(foreign.setup.world.actors, foreign_actors);
    assert_eq!(foreign.setup.world.heap, foreign_heap);
    assert_eq!(local.setup.initial.stages(), stages);
    assert_eq!(local.setup.initial.startup_journal().events(), journal);
    assert_eq!(local.setup.initial.execution_attachment_count(), claims);
}

#[test]
fn world_heap_cross_product_is_rejected_before_run_without_effects() {
    let mut local = run_natural_next();
    let mut foreign = run_natural_next();
    std::mem::swap(
        &mut local.selection.setup.world.heap,
        &mut foreign.selection.setup.world.heap,
    );
    let local_actors = local.selection.setup.world.actors.clone();
    let local_heap = local.selection.setup.world.heap.clone();
    let foreign_actors = foreign.selection.setup.world.actors.clone();
    let foreign_heap = foreign.selection.setup.world.heap.clone();
    let stages = local.selection.setup.initial.stages().to_vec();
    let state_journal = local
        .selection
        .setup
        .initial
        .startup_journal()
        .events()
        .to_vec();
    let claims = local.selection.setup.initial.execution_attachment_count();
    let calls = local.next_execution.calls();
    let journal = local.next_run.take_startup_journal();
    let events = journal.events().to_vec();

    // The foreign World now contains the actual local frames; its distinct World identity still
    // rejects the run before actor, heap, invocation or terminal-state changes.
    let mut rejected = local.next_execution.run_with_journal(
        &mut foreign.selection.setup.world,
        &mut local.selection.setup.level,
        journal,
    );
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.call, calls);
    assert!(rejected.fetches.is_empty());
    assert!(rejected.natives.is_empty());
    assert_eq!(rejected.events, events);
    assert_eq!(local.next_execution.calls(), calls);
    assert!(local.next_execution.callback_completed());

    // The complementary pairing has the original World but foreign frames.
    let journal = rejected.take_startup_journal();
    let rejected = local.next_execution.run_with_journal(
        &mut local.selection.setup.world,
        &mut local.selection.setup.level,
        journal,
    );
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.call, calls);
    assert!(rejected.fetches.is_empty());
    assert!(rejected.natives.is_empty());
    assert_eq!(rejected.events, events);
    assert_eq!(local.next_execution.calls(), calls);
    assert!(local.next_execution.callback_completed());
    assert_eq!(local.selection.setup.world.actors, local_actors);
    assert_eq!(local.selection.setup.world.heap, local_heap);
    assert_eq!(foreign.selection.setup.world.actors, foreign_actors);
    assert_eq!(foreign.selection.setup.world.heap, foreign_heap);
    assert_eq!(local.selection.setup.initial.stages(), stages);
    assert_eq!(
        local.selection.setup.initial.startup_journal().events(),
        state_journal
    );
    assert_eq!(
        local.selection.setup.initial.execution_attachment_count(),
        claims
    );
}

#[test]
fn fresh_world_lifecycle_is_rejected_before_attachment_and_run() {
    let mut selection = select_next_after_natural_first();
    let setup = &mut selection.setup;
    setup.world.lifecycle = Default::default();
    let actors = setup.world.actors.clone();
    let heap = setup.world.heap.clone();
    let stages = setup.initial.stages().to_vec();
    let journal = setup.initial.startup_journal().events().to_vec();
    let claims = setup.initial.execution_attachment_count();
    let calls = setup.execution.calls();
    let fixture = fixture();
    let attached = setup.initial.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        &selection.selected,
        &mut setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(matches!(
        attached,
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::LifecycleOwnerMismatch(object)
        )) if object == selection.selected.object
    ));
    let rejected = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.call, calls);
    assert!(rejected.fetches.is_empty());
    assert!(rejected.natives.is_empty());
    assert!(rejected.events.is_empty());
    assert_eq!(setup.execution.calls(), calls);
    assert!(setup.execution.callback_completed());
    assert_eq!(setup.world.actors, actors);
    assert_eq!(setup.world.heap, heap);
    assert_eq!(setup.initial.stages(), stages);
    assert_eq!(setup.initial.startup_journal().events(), journal);
    assert_eq!(setup.initial.execution_attachment_count(), claims);
}

#[test]
fn restoring_the_actual_heap_allows_natural_completion_after_rejected_run() {
    let mut local = run_natural_next();
    let world = &mut local.selection.setup.world;
    let replacement = world.heap.clone();
    let original_heap = std::mem::replace(&mut world.heap, replacement);
    let actors = world.actors.clone();
    let rejected_heap = world.heap.clone();
    let stages = local.selection.setup.initial.stages().to_vec();
    let journal = local
        .selection
        .setup
        .initial
        .startup_journal()
        .events()
        .to_vec();
    let claims = local.selection.setup.initial.execution_attachment_count();
    let calls = local.next_execution.calls();
    let rejected = local
        .next_execution
        .run(world, &mut local.selection.setup.level);
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.call, calls);
    assert!(rejected.fetches.is_empty());
    assert!(rejected.natives.is_empty());
    assert!(rejected.events.is_empty());
    assert_eq!(local.next_execution.calls(), calls);
    assert!(local.next_execution.callback_completed());
    assert_eq!(world.actors, actors);
    assert_eq!(world.heap, rejected_heap);
    assert_eq!(local.selection.setup.initial.stages(), stages);
    assert_eq!(
        local.selection.setup.initial.startup_journal().events(),
        journal
    );

    world.heap = original_heap;
    local
        .selection
        .setup
        .initial
        .resume_startup_journal(local.next_run.take_startup_journal())
        .unwrap();
    let next = local
        .selection
        .setup
        .initial
        .complete_callback(&local.next_execution, &local.next_run, &*world)
        .unwrap();
    assert_eq!(next.unwrap().object.0, THIRD_OBJECT);
    assert_eq!(local.next_execution.calls(), calls);
    assert_eq!(world.actors, actors);
    assert_eq!(world.heap, rejected_heap);
    assert_eq!(
        local.selection.setup.initial.stages().len(),
        stages.len() + 1
    );
    assert_eq!(
        local.selection.setup.initial.execution_attachment_count(),
        claims
    );
}

#[test]
fn guarded_run_rejects_a_second_explicit_frame_owner_before_effects() {
    let mut local = run_natural_next();
    let mut foreign = run_natural_next();
    let local_actors = local.selection.setup.world.actors.clone();
    let local_heap = local.selection.setup.world.heap.clone();
    let foreign_heap = foreign.selection.setup.world.heap.clone();
    let foreign_payloads = foreign
        .selection
        .setup
        .world
        .heap
        .frame_blocks()
        .unwrap()
        .payload_snapshots();
    let foreign_events = foreign
        .selection
        .setup
        .world
        .heap
        .frame_blocks()
        .unwrap()
        .events()
        .to_vec();
    let stages = local.selection.setup.initial.stages().to_vec();
    let state_journal = local
        .selection
        .setup
        .initial
        .startup_journal()
        .events()
        .to_vec();
    let claims = local.selection.setup.initial.execution_attachment_count();
    let calls = local.next_execution.calls();
    let journal = local.next_run.take_startup_journal();
    let events = journal.events().to_vec();
    let foreign_frames = foreign
        .selection
        .setup
        .world
        .heap
        .frame_blocks_mut()
        .unwrap();
    let rejected = local.next_execution.run_with_frames(
        &mut local.selection.setup.world,
        &mut local.selection.setup.level,
        foreign_frames,
        journal,
    );
    assert!(rejected.outcome.is_err());
    assert_eq!(rejected.call, calls);
    assert!(rejected.fetches.is_empty());
    assert!(rejected.natives.is_empty());
    assert_eq!(rejected.events, events);
    assert_eq!(local.next_execution.calls(), calls);
    assert!(local.next_execution.callback_completed());
    assert_eq!(local.selection.setup.world.actors, local_actors);
    assert_eq!(local.selection.setup.world.heap, local_heap);
    assert_eq!(foreign.selection.setup.world.heap, foreign_heap);
    let foreign_frames = foreign.selection.setup.world.heap.frame_blocks().unwrap();
    assert_eq!(foreign_frames.payload_snapshots(), foreign_payloads);
    assert_eq!(foreign_frames.events(), foreign_events);
    assert_eq!(local.selection.setup.initial.stages(), stages);
    assert_eq!(
        local.selection.setup.initial.startup_journal().events(),
        state_journal
    );
    assert_eq!(
        local.selection.setup.initial.execution_attachment_count(),
        claims
    );
}

#[test]
fn state_clone_cannot_steal_first_attachment_and_double_detach_is_inert() {
    use hp2_potter_actors::initial_objects::FrameError;

    let fixture = fixture();
    let mut original = constructed_all(&fixture);
    let mut cloned = original.clone();
    let selected = original.begin_next_completed_object().unwrap().unwrap();
    let mut world = native_world_with_shared_frames(&fixture, &mut original);
    let actors = world.actors.clone();
    let heap = world.heap.clone();
    let placeholder = original.frames().clone();
    let original_stages = original.stages().to_vec();
    let cloned_stages = cloned.stages().to_vec();
    let original_journal = original.startup_journal().events().to_vec();
    let cloned_journal = cloned.startup_journal().events().to_vec();
    let original_claims = original.execution_attachment_count();
    let cloned_claims = cloned.execution_attachment_count();
    let result = cloned.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        &selected,
        &mut world,
        globals(),
        next_object_layout(),
    );
    assert!(matches!(
        result,
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::LifecycleOwnerMismatch(object)
        )) if object == selected.object
    ));
    assert_eq!(original.detach_frames(), Err(FrameError::OwnerDetached));
    assert_eq!(world.actors, actors);
    assert_eq!(world.heap, heap);
    assert_eq!(original.frames(), &placeholder);
    assert_eq!(original.stages(), original_stages);
    assert_eq!(cloned.stages(), cloned_stages);
    assert_eq!(original.startup_journal().events(), original_journal);
    assert_eq!(cloned.startup_journal().events(), cloned_journal);
    assert_eq!(original.execution_attachment_count(), original_claims);
    assert_eq!(cloned.execution_attachment_count(), cloned_claims);
}

#[test]
fn partial_attachment_claim_cannot_move_to_another_world() {
    let mut local = select_next_after_natural_first();
    let fixture = fixture();
    let resource = Resource::new(&fixture.dpsx, &fixture.parsed);
    local
        .setup
        .world
        .actor_mut(1)
        .unwrap()
        .obj
        .set_value(0x130, Value::Ptr(Ptr::Dpsx(0)))
        .unwrap();
    assert!(matches!(
        local.setup.initial.attach_selected_execution(
            resource,
            &local.selected,
            &mut local.setup.world,
            globals(),
            next_object_layout(),
        ),
        Err(InitialAttachmentError::Execution(_))
    ));
    let claims = local.setup.initial.execution_attachment_count();
    let stages = local.setup.initial.stages().to_vec();
    let journal = local.setup.initial.startup_journal().events().to_vec();
    let partial_actors = local.setup.world.actors.clone();
    let partial_heap = local.setup.world.heap.clone();

    let mut foreign = select_next_after_natural_first();
    let foreign_actors = foreign.setup.world.actors.clone();
    let foreign_heap = foreign.setup.world.heap.clone();
    std::mem::swap(&mut local.setup.world.heap, &mut foreign.setup.world.heap);
    let foreign_with_local_frames = foreign.setup.world.heap.clone();
    let rejected = local.setup.initial.attach_selected_execution(
        resource,
        &local.selected,
        &mut foreign.setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(matches!(
        rejected,
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::LifecycleOwnerMismatch(object)
        )) if object == local.selected.object
    ));
    assert_eq!(foreign.setup.world.actors, foreign_actors);
    assert_eq!(foreign.setup.world.heap, foreign_with_local_frames);
    assert_eq!(local.setup.world.actors, partial_actors);
    assert_eq!(local.setup.world.heap, foreign_heap);
    assert_eq!(local.setup.initial.execution_attachment_count(), claims);
    assert_eq!(local.setup.initial.stages(), stages);
    assert_eq!(local.setup.initial.startup_journal().events(), journal);

    std::mem::swap(&mut local.setup.world.heap, &mut foreign.setup.world.heap);
    let retry = local.setup.initial.attach_selected_execution(
        resource,
        &local.selected,
        &mut local.setup.world,
        globals(),
        next_object_layout(),
    );
    assert!(matches!(
        retry,
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::ExecutionAlreadyClaimed(object)
        )) if object == local.selected.object
    ));
    assert_eq!(local.setup.world.actors, partial_actors);
    assert_eq!(local.setup.world.heap, partial_heap);
    assert_eq!(foreign.setup.world.actors, foreign_actors);
    assert_eq!(foreign.setup.world.heap, foreign_heap);
    assert_eq!(local.setup.initial.execution_attachment_count(), claims);
    assert_eq!(local.setup.initial.stages(), stages);
    assert_eq!(local.setup.initial.startup_journal().events(), journal);
}
