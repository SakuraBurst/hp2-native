use super::*;

fn installed() -> (Fixture, InitialState, World) {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    initial
        .install_initial_world(&mut world, next_object_layout(), Default::default())
        .unwrap();
    (fixture, initial, world)
}

fn identity(pool: PoolKind, index: usize) -> PoolObject {
    PoolObject {
        pool,
        object: hp2_potter_actors::actor_bootstrap::ObjectId(index),
    }
}

fn actor_index(initial: &InitialState, world: &World, object: PoolObject) -> (usize, usize) {
    let index = initial.world_object_index(object).unwrap();
    (index, world.actor_of(index).unwrap())
}

fn select_remove(initial: &mut InitialState, world: &mut World, target: PoolObject) {
    let selected = loop {
        let selected = initial.begin_next_live_object(world).unwrap().unwrap();
        if selected.object == target {
            break selected;
        }
        initial.complete_object(selected.object).unwrap();
    };
    let (_, actor) = actor_index(initial, world, target);
    let flags = world.actor(actor).unwrap().obj.u32(0x9C).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, flags | 4)
        .unwrap();
    let gate = initial.gate_pending_world_object(world).unwrap();
    assert_eq!(
        gate.decision,
        hp2_potter_actors::initial_scheduler::Decision::Remove
    );
    assert_eq!(selected.saved_next, gate.entry_next);
}

fn remove_without_release(
    initial: &mut InitialState,
    world: &mut World,
) -> hp2_potter_actors::startup_removal::Outcome {
    initial
        .remove_pending_live_object(world, &mut |_, _, _| {
            panic!("zero BC must not invoke release")
        })
        .unwrap()
}

#[test]
fn native_sound_removal_releases_the_actual_group_inside_chronological_journal() {
    let (_, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    let mut vm = InitialVm::new(globals());
    let (sound, bank) = super::sound036::sound_with_group(true, Some((0, 1)));
    let bank = bank.unwrap();
    assert_ne!(
        bank, 0,
        "actual52CB0 must construct the component input group"
    );
    vm.install_sound_owner(&world, sound).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xBC, bank)
        .unwrap();
    world.actor_mut(actor).unwrap().obj.set_u8(0xAF, 0).unwrap();
    select_remove(&mut initial, &mut world, target);
    let start = initial.startup_journal().events().len();
    let outcome = initial
        .remove_pending_live_object_native(&mut world, &mut vm)
        .unwrap();
    assert_eq!(
        outcome,
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    assert!(!world.object_order.contains(&index));
    let events = &initial.startup_journal().events()[start..];
    let sound: Vec<_> = events
        .iter()
        .enumerate()
        .filter_map(|(i, e)| match &e.kind {
            StartupEventKind::CallerSound {
                call_pc: 0x3A194,
                event: hp2_potter_actors::startup_native_sound::Event::Group(store),
            } => Some((i, store)),
            _ => None,
        })
        .collect();
    assert!(!sound.is_empty());
    assert_eq!(sound[0].1.pc, 0x50CFC);
    assert!(
        sound
            .iter()
            .any(|(_, s)| s.pc == 0x50D40 && s.address == bank + 0x0C)
    );
    let clear = events
        .iter()
        .position(|e| matches!(&e.kind, StartupEventKind::CallerWrite(w) if w.store.pc == 0x3A1A4))
        .unwrap();
    assert!(sound.last().unwrap().0 < clear);
    assert!(
        events[..sound[0].0]
            .iter()
            .any(|e| matches!(e.kind, StartupEventKind::CallerWrite(_)))
    );
    let ObjectEntry::Static(block) = &world.objects[index] else {
        panic!("removed object retained an actor")
    };
    assert_eq!(block.u32(0xBC).unwrap(), 0);
}

#[test]
fn native_sound_removal_rejects_foreign_owner_and_keeps_release_failure_prefix() {
    let (_, mut initial, mut world) = installed();
    let (_, _, foreign) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (_, actor) = actor_index(&initial, &world, target);
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xBC, 0xDEAD0000)
        .unwrap();
    world.actor_mut(actor).unwrap().obj.set_u8(0xAF, 0).unwrap();
    select_remove(&mut initial, &mut world, target);
    let mut foreign_vm = InitialVm::new(globals());
    foreign_vm
        .install_sound_owner(&foreign, super::sound036::sound())
        .unwrap();
    let before = initial.startup_journal().events().len();
    let frame_events = world.heap.frame_blocks().unwrap().events().len();
    assert!(
        initial
            .remove_pending_live_object_native(&mut world, &mut foreign_vm)
            .unwrap_err()
            .to_string()
            .contains("foreign")
    );
    assert_eq!(initial.startup_journal().events().len(), before);
    assert_eq!(
        world.heap.frame_blocks().unwrap().events().len(),
        frame_events
    );
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&world, super::sound036::sound())
        .unwrap();
    let error = initial
        .remove_pending_live_object_native(&mut world, &mut vm)
        .unwrap_err();
    let events = &initial.startup_journal().events()[before..];
    assert!(events.iter().any(|e| matches!(&e.kind, StartupEventKind::CallerSound { call_pc: 0x3A194, event: hp2_potter_actors::startup_native_sound::Event::Group(s) } if s.pc == 0x50CFC)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(&e.kind, StartupEventKind::CallerWrite(w) if w.store.pc == 0x3A1A4))
    );
    assert_eq!(
        world.actor(actor).unwrap().obj.u32(0xBC).unwrap(),
        0xDEAD0000
    );
    let count = initial.startup_journal().events().len();
    assert_eq!(
        initial
            .remove_pending_live_object_native(&mut world, &mut vm)
            .unwrap_err(),
        error
    );
    assert_eq!(initial.startup_journal().events().len(), count);
}

#[test]
fn primary_head_bc_zero_frees_frame_and_recycles_physical_record() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    let frame = initial.object(target).unwrap().frame().id;
    let old_frame_pointer = world.actor(actor).unwrap().obj.value(8).unwrap();
    let guest = world.guest.objects[index];
    let actors = world.actors.len();
    let count = initial.primary().active_count();
    let free_count = initial.primary().free_count();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x150, 0x55)
        .unwrap();
    select_remove(&mut initial, &mut world, target);

    assert_eq!(
        remove_without_release(&mut initial, &mut world),
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    assert_eq!(world.object_order.first(), Some(&SECOND_OBJECT));
    assert!(!world.object_order.contains(&index));
    assert_eq!(world.actors.len(), actors);
    assert_eq!(world.guest.objects[index], guest);
    assert_eq!(initial.primary().active_count(), count.wrapping_sub(1));
    assert_eq!(initial.primary().free_count(), free_count + 1);
    let ObjectEntry::Static(block) = &world.objects[index] else {
        panic!("removed object did not retain its physical record")
    };
    assert_eq!(block.value(8), Ok(old_frame_pointer));
    assert_eq!(block.u32(0x150), Ok(0x55));
    assert_eq!(block.value(0x0C), Ok(Value::Ptr(Ptr::Object(94))));
    assert!(matches!(
        world.heap.frame_blocks().unwrap().events().last(),
        Some(hp2_potter_actors::initial_objects::FrameEvent::Freed { id, .. }) if *id == frame
    ));
    assert!(initial.startup_journal().events().iter().any(|event| {
        matches!(
            &event.kind,
            StartupEventKind::CallerWrite(write)
                if write.object.0 == index && write.store.pc == 0x3A298
                    && write.store.address == 0x7F430
        )
    }));
}

#[test]
fn secondary_bc_zero_uses_live_world_indices_and_coalesces_free_tail() {
    let (_fixture, mut initial, mut world) = installed();
    let target = initial.secondary().active()[0];
    let next = initial.secondary().active()[1];
    let (index, actor) = actor_index(&initial, &world, target);
    let frame = initial.object(target).unwrap().frame().id;
    let count = initial.secondary().active_count();
    let free_count = initial.secondary().free_count();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xC8, 0x66)
        .unwrap();
    select_remove(&mut initial, &mut world, target);

    assert_eq!(
        remove_without_release(&mut initial, &mut world),
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    assert_eq!(initial.secondary().active().first(), Some(&next));
    assert!(!initial.secondary().active().contains(&target));
    assert_eq!(initial.secondary().active_count(), count.wrapping_sub(1));
    assert_eq!(initial.secondary().free_count(), free_count + 1);
    let ObjectEntry::Static(block) = &world.objects[index] else {
        panic!("removed secondary did not retain its physical record")
    };
    assert_eq!(block.u32(0xC8), Ok(0x66));
    assert!(matches!(
        world.heap.frame_blocks().unwrap().events().last(),
        Some(hp2_potter_actors::initial_objects::FrameEvent::Freed {
            id,
            coalesced_next: true,
            ..
        }) if *id == frame
    ));
}

#[test]
fn primary_middle_relinks_actual_neighbours_and_preserves_their_records() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, SECOND_OBJECT);
    let previous = identity(PoolKind::Primary, FIRST_OBJECT);
    let next = identity(PoolKind::Primary, THIRD_OBJECT);
    let (index, _) = actor_index(&initial, &world, target);
    let (_, previous_actor) = actor_index(&initial, &world, previous);
    let (_, next_actor) = actor_index(&initial, &world, next);
    world
        .actor_mut(previous_actor)
        .unwrap()
        .obj
        .set_u32(0x150, 0x71)
        .unwrap();
    world
        .actor_mut(next_actor)
        .unwrap()
        .obj
        .set_u32(0x150, 0x72)
        .unwrap();
    select_remove(&mut initial, &mut world, target);

    assert_eq!(
        remove_without_release(&mut initial, &mut world),
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    assert!(!world.object_order.contains(&index));
    assert_eq!(world.object_order.first(), Some(&FIRST_OBJECT));
    assert_eq!(
        world.actor(previous_actor).unwrap().obj.value(0x0C),
        Ok(Value::Ptr(Ptr::Object(THIRD_OBJECT)))
    );
    assert_eq!(
        world.actor(next_actor).unwrap().obj.value(0x10),
        Ok(Value::Ptr(Ptr::Object(FIRST_OBJECT)))
    );
    assert_eq!(
        world.actor(previous_actor).unwrap().obj.u32(0x150),
        Ok(0x71)
    );
    assert_eq!(world.actor(next_actor).unwrap().obj.u32(0x150), Ok(0x72));
    assert_eq!(
        initial
            .begin_next_live_object(&world)
            .unwrap()
            .unwrap()
            .object,
        next
    );
}

#[test]
fn waiting_keeps_actor_live_and_still_advances_from_saved_next() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    let count = initial.primary().active_count();
    let order = world.object_order.clone();
    select_remove(&mut initial, &mut world, target);
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xB8, 1)
        .unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xBC, 7)
        .unwrap();
    let mut releases = 0;

    let outcome = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| {
            releases += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        outcome,
        hp2_potter_actors::startup_removal::Outcome::Waiting
    );
    assert_eq!(releases, 0);
    assert_eq!(world.actor_of(index), Some(actor));
    assert_eq!(world.object_order, order);
    assert_eq!(initial.primary().active_count(), count);
    assert!(matches!(world.objects[index], ObjectEntry::Ported(_)));
    assert_eq!(
        initial
            .begin_next_live_object(&world)
            .unwrap()
            .unwrap()
            .object,
        identity(PoolKind::Primary, SECOND_OBJECT)
    );
}

#[test]
fn missing_graphics_keeps_reference_clear_prefix_and_terminal_retry() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0xDC, Value::Ptr(Ptr::Object(index)))
        .unwrap();
    select_remove(&mut initial, &mut world, target);
    world.effects = None;

    let error = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap_err();
    assert!(error.to_string().contains("owner unlink"), "{error}");
    assert_eq!(world.actor(actor).unwrap().obj.value(0xDC), Ok(Value::ZERO));
    assert_eq!(world.actor_of(index), Some(actor));
    assert!(world.record_requests.is_empty());
    assert!(initial.startup_journal().events().iter().any(|event| {
        matches!(
            &event.kind,
            StartupEventKind::CallerWrite(write)
                if write.object.0 == index && write.store.pc == 0x39D68
        )
    }));
    let world_before = format!("{world:?}");
    let journal_before = initial.startup_journal().events().to_vec();
    let retry = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap_err();
    assert_eq!(retry, error);
    assert_eq!(format!("{world:?}"), world_before);
    assert_eq!(initial.startup_journal().events(), journal_before);
}

#[test]
fn bad_second_frame_free_keeps_first_free_and_is_terminal() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    let pointer = world.actor(actor).unwrap().obj.value(8).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0x144, pointer)
        .unwrap();
    select_remove(&mut initial, &mut world, target);
    let free_count = initial.primary().free_count();
    let frame_events = world.heap.frame_blocks().unwrap().events().len();

    let error = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap_err();
    assert!(error.to_string().contains("released frame"), "{error}");
    assert_eq!(
        world.heap.frame_blocks().unwrap().events().len(),
        frame_events + 1
    );
    assert_eq!(initial.primary().free_count(), free_count);
    assert_eq!(world.actor_of(index), Some(actor));
    assert_eq!(world.actor(actor).unwrap().obj.value(8), Ok(pointer));
    assert_eq!(world.actor(actor).unwrap().obj.value(0x144), Ok(pointer));
    let world_before = format!("{world:?}");
    let journal_before = initial.startup_journal().events().to_vec();
    let retry = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap_err();
    assert_eq!(retry, error);
    assert_eq!(format!("{world:?}"), world_before);
    assert_eq!(initial.startup_journal().events(), journal_before);
}

#[test]
fn release_error_is_not_recorded_as_success_or_retried() {
    let (_fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, actor) = actor_index(&initial, &world, target);
    select_remove(&mut initial, &mut world, target);
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xBC, 7)
        .unwrap();
    world.actor_mut(actor).unwrap().obj.set_u8(0xAF, 9).unwrap();
    let expected = ActorError::Range("injected release failure".into());
    let calls = std::cell::Cell::new(0);
    let mut release = |_: &mut World, slot, handle| {
        calls.set(calls.get() + 1);
        assert_eq!((slot, handle), (9, 7));
        Err(expected.clone())
    };

    let error = initial
        .remove_pending_live_object(&mut world, &mut release)
        .unwrap_err();
    assert_eq!(error, expected);
    assert_eq!(calls.get(), 1);
    assert_eq!(world.actor(actor).unwrap().obj.u32(0xBC), Ok(7));
    assert_eq!(world.actor_of(index), Some(actor));
    let world_before = format!("{world:?}");
    let retry = initial
        .remove_pending_live_object(&mut world, &mut release)
        .unwrap_err();
    assert_eq!(retry, expected);
    assert_eq!(calls.get(), 1);
    assert_eq!(format!("{world:?}"), world_before);
}

#[test]
fn foreign_world_is_rejected_before_any_mutation() {
    let (_fixture, mut initial, mut world) = installed();
    let (_foreign_fixture, _foreign_initial, mut foreign_world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    select_remove(&mut initial, &mut world, target);
    let before = format!("{foreign_world:?}");
    let journal = initial.startup_journal().events().to_vec();
    let mut releases = 0;

    assert!(
        initial
            .remove_pending_live_object(&mut foreign_world, &mut |_, _, _| {
                releases += 1;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(releases, 0);
    assert_eq!(format!("{foreign_world:?}"), before);
    assert_eq!(initial.startup_journal().events(), journal);
}

#[test]
fn stale_attached_execution_cannot_run_after_record_recycling() {
    let (fixture, mut initial, mut world) = installed();
    let target = identity(PoolKind::Primary, FIRST_OBJECT);
    let (index, _) = actor_index(&initial, &world, target);
    let selected = loop {
        let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
        if selected.object == target {
            break selected;
        }
        initial.complete_object(selected.object).unwrap();
    };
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
        .set_u32(0x9C, 4)
        .unwrap();
    let gate = initial.gate_pending_world_object(&mut world).unwrap();
    assert_eq!(
        gate.decision,
        hp2_potter_actors::initial_scheduler::Decision::Remove
    );
    assert_eq!(initial.execution_attachment_count(), 1);

    assert_eq!(
        remove_without_release(&mut initial, &mut world),
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    assert_eq!(initial.execution_attachment_count(), 0);
    assert!(matches!(world.objects[index], ObjectEntry::Static(_)));
    let before = format!("{world:?}");
    let mut level = level(&fixture, None);
    let run = execution.run(&mut world, &mut level);
    assert!(run.outcome.is_err());
    assert!(run.fetches.is_empty());
    assert_eq!(format!("{world:?}"), before);
}
