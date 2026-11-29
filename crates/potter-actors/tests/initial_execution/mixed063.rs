//! Task063: a primary object linked into the secondary active list (`T1L3M001` `AmbientSounds`).
//!
//! Variant 1 of `fn_00039618` (`0x00039BB0..0x00039BF4`) inserts the new primary object after a
//! secondary caller; the secondary walk `0x0003ADCC` then serves it, and `0x0003A0C0` unlinks
//! across pools. The fixture's secondary list is `[4, 5, 6, 7, 8, 9]` (head first).

use super::*;
use hp2_potter_actors::actor_bootstrap::ObjectId as Slot;
use hp2_potter_actors::dynamic_constructor::Construction;
use hp2_potter_actors::effect_nodes::Store;
use hp2_potter_actors::initial_objects::{
    SECONDARY_OBJECT_NEXT_PC, SECONDARY_OBJECT_SAVE_NEXT_PC, SECONDARY_OBJECT_STRIDE,
    SECONDARY_OBJECT_VM_CALL_PC,
};
use hp2_potter_actors::initial_scheduler::Decision;
use hp2_potter_actors::object_factory::{ConstructionRequest, ObjectId as WorldId, RecordId};

fn startup_inputs() -> hp2_potter_actors::initial_execution::StartupInputs {
    hp2_potter_actors::initial_execution::StartupInputs {
        constructor_globals: hp2_potter_actors::object_factory::ConstructorGlobals {
            word_803ec_nonzero: false,
            bytes_803e0: [0xA1, 0xB2, 0xC3],
        },
        object_layout: next_object_layout(),
    }
}

fn installed() -> (Fixture, InitialState, World) {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    initial
        .install_initial_world(
            &mut world,
            next_object_layout(),
            hp2_potter_actors::initial_objects::InitialWorldInputs {
                transform_word_0c: Some(0xA7000),
            },
        )
        .unwrap();
    (fixture, initial, world)
}

fn secondary(slot: usize) -> PoolObject {
    PoolObject {
        pool: PoolKind::Secondary,
        object: Slot(slot),
    }
}

fn index(initial: &InitialState, object: PoolObject) -> usize {
    initial.world_object_index(object).unwrap()
}

fn guest(world: &World, index: usize) -> u32 {
    world.guest.objects[index]
}

fn link(world: &World, index: usize, offset: u32) -> Value {
    let actor = world.actor_of(index).unwrap();
    world.actor(actor).unwrap().obj.value(offset).unwrap()
}

fn object_link(index: usize) -> Value {
    Value::Ptr(Ptr::Object(index))
}

/// Manual component completions through the live sweeps until `target` is pending.
fn select(initial: &mut InitialState, world: &World, target: PoolObject) -> ScheduledObject {
    for _ in 0..1000 {
        match initial.begin_next_live_object(world).unwrap() {
            Some(selected) if selected.object == target => return selected,
            Some(selected) => {
                initial.complete_object(selected.object).unwrap();
            }
            None => initial.begin_live_sweep(world).unwrap(),
        }
    }
    panic!("{target:?} was never selected");
}

#[derive(Default)]
struct Stores(Vec<Store>);

impl vm::Observer for Stores {
    fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}

    fn store(&mut self, _actor: usize, _script: Site, store: Store) {
        self.0.push(store);
    }
}

/// Attaches the pending secondary caller and runs one dynamic constructor request from it.
fn spawn_from(
    fixture: &Fixture,
    initial: &mut InitialState,
    world: &mut World,
    selected: &ScheduledObject,
    variant: u16,
) -> (Result<Construction, ActorError>, Vec<Store>) {
    let caller = initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            selected,
            world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let request = ConstructionRequest {
        caller: WorldId::new(index(initial, selected.object)),
        record: RecordId::new(0x77C4C),
        variant,
        word_18: 0,
        operand_count: 0,
        event_count: 0,
        extra_frame_words: 0,
        frame_base_words: 13,
        bytes_16_17: [0x7F, 0],
        stack_argument: 1,
        globals: startup_inputs().constructor_globals,
    };
    let mut stores = Stores::default();
    let result = initial.construct_dynamic(
        world,
        &request,
        next_object_layout(),
        Site {
            actor: caller.actor(),
            pc: 0x66890,
            word: 0xD9,
        },
        &mut stores,
    );
    (result, stores.0)
}

/// (a): `0xD9` from the secondary head links the new primary object after it.
fn spawned_after_secondary_head() -> (Fixture, InitialState, World, usize) {
    let (fixture, mut initial, mut world) = installed();
    assert_eq!(
        initial.secondary().active(),
        &(4..10).map(secondary).collect::<Vec<_>>()[..]
    );
    let caller = secondary(4);
    let selected = select(&mut initial, &world, caller);
    assert_eq!(selected.select_pc, SECONDARY_OBJECT_SAVE_NEXT_PC);
    assert_eq!(selected.saved_next, Some(secondary(5)));
    let (result, stores) = spawn_from(&fixture, &mut initial, &mut world, &selected, 1);
    let Construction::Created(created) = result.unwrap() else {
        panic!("primary pool exhausted")
    };
    let new = created.object.index();
    let caller_index = index(&initial, caller);
    let next_index = index(&initial, secondary(5));
    assert!(new < initial.primary().object_limit() as usize);
    assert_eq!(
        initial.pool_object_of(new).unwrap(),
        PoolObject {
            pool: PoolKind::Primary,
            object: Slot(new)
        }
    );

    // 39BB0..39BF4 in source order, at the guest addresses of each object's own pool.
    let layout = next_object_layout();
    let caller_guest = layout.secondary_base + 4 * SECONDARY_OBJECT_STRIDE;
    let next_guest = layout.secondary_base + 5 * SECONDARY_OBJECT_STRIDE;
    let new_guest = layout.primary_base + new as u32 * PRIMARY_OBJECT_STRIDE;
    assert_eq!(guest(&world, caller_index), caller_guest);
    assert_eq!(guest(&world, new), new_guest);
    let linked: Vec<(u32, u32, u32)> = stores
        .iter()
        .filter(|store| (0x39BB0..=0x39BF4).contains(&store.pc))
        .map(|store| (store.pc, store.address, store.value))
        .collect();
    assert_eq!(
        linked,
        [
            (0x39BB0, new_guest + 0x10, caller_guest),
            (0x39BC4, new_guest + 0x0C, next_guest),
            (0x39BE0, next_guest + 0x10, new_guest),
            (0x39BEC, 0x7E46C, new_guest),
            (0x39BF4, caller_guest + 0x0C, new_guest),
        ]
    );
    // 39764..39788: a secondary caller (A0 & 0x20000) never receives the [caller+DC] store.
    // (caller+0xDC is next+0x10 in guest memory; only the 39BE0 store may write it.)
    assert!(!stores.iter().any(|store| store.pc == 0x39788));
    assert_eq!(
        stores
            .iter()
            .filter(|store| store.address == caller_guest + 0xDC)
            .map(|store| store.pc)
            .collect::<Vec<_>>(),
        [0x39BE0]
    );

    assert_eq!(link(&world, new, 0x10), object_link(caller_index));
    assert_eq!(link(&world, new, 0x0C), object_link(next_index));
    assert_eq!(link(&world, next_index, 0x10), object_link(new));
    assert_eq!(link(&world, caller_index, 0x0C), object_link(new));
    let mut expected = vec![caller, initial.pool_object_of(new).unwrap()];
    expected.extend((5..10).map(secondary));
    assert_eq!(initial.secondary().active(), &expected[..]);
    assert!(!world.object_order.contains(&new));
    // Without a VM run, close the caller as a manual component completion (its entry next).
    assert_eq!(initial.complete_object(caller).unwrap(), Some(secondary(5)));
    (fixture, initial, world, new)
}

#[test]
fn d9_from_secondary_caller_links_primary_after_it_and_saves_next() {
    // Links, list mirror, source PCs/addresses and the saved-next store 39BEC are asserted in
    // the shared setup; the other tests continue from it.
    spawned_after_secondary_head();
}

#[test]
fn secondary_walk_serves_primary_member_without_primary_procedure() {
    let (fixture, mut initial, mut world, new) = spawned_after_secondary_head();
    let member = initial.pool_object_of(new).unwrap();
    // Next sweep: the head's live +0x0C now names the primary member.
    let head = select(&mut initial, &world, secondary(4));
    assert_eq!(head.saved_next, Some(member));
    initial.complete_object(secondary(4)).unwrap();
    let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
    assert_eq!(selected.object, member);
    assert_eq!(selected.select_pc, SECONDARY_OBJECT_SAVE_NEXT_PC);
    assert_eq!(selected.advance_pc, SECONDARY_OBJECT_NEXT_PC);
    assert_eq!(selected.call_pc, SECONDARY_OBJECT_VM_CALL_PC);
    assert_eq!(selected.saved_next, Some(secondary(5)));
    let gate = initial.gate_pending_world_object(&mut world).unwrap();
    assert_eq!(gate.entry_next, Some(secondary(5)));
    assert_eq!(gate.decision, Decision::Callbacks { animation: false });

    // 3AD90/3AD94 belong to the primary walk only: the secondary walk leaves +E0/+130.
    let actor = world.actor_of(new).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0xE0, 0x1234)
        .unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u16(0x130, 0x55)
        .unwrap();
    let mut execution = initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            &selected,
            &mut world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let mut level = level(&fixture, Some(false));
    let journal = initial.take_startup_journal();
    let mut run = execution.run_with_lifecycle(
        &mut world,
        &mut level,
        &mut initial,
        startup_inputs(),
        journal,
    );
    assert!(
        !run.fetches.is_empty(),
        "primary member was owner-rejected: {:?}",
        run.outcome
    );
    assert_eq!(run.saved_next, Some(secondary(5)));
    let events = run.take_startup_journal();
    assert!(!events.events().iter().any(|event| matches!(
        &event.kind,
        StartupEventKind::CallerWrite(write) if matches!(write.store.pc, 0x3AD90 | 0x3AD94)
    )));
    let block = &world.actor(actor).unwrap().obj;
    assert_eq!(block.u32(0xE0), Ok(0x1234));
    assert_eq!(block.u16(0x130), Ok(0x55));
}

#[test]
fn removing_secondary_head_makes_primary_member_the_head() {
    let (_, mut initial, mut world, new) = spawned_after_secondary_head();
    let member = initial.pool_object_of(new).unwrap();
    let head = secondary(4);
    let head_index = index(&initial, head);
    select(&mut initial, &world, head);
    let actor = world.actor_of(head_index).unwrap();
    let flags = world.actor(actor).unwrap().obj.u32(0x9C).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, flags | 4)
        .unwrap();
    let gate = initial.gate_pending_world_object(&mut world).unwrap();
    assert_eq!(gate.decision, Decision::Remove);
    assert_eq!(gate.entry_next, Some(member));
    let primary_count = initial.primary().active_count();
    let secondary_count = initial.secondary().active_count();
    let start = initial.startup_journal().events().len();
    let outcome = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(
        outcome,
        hp2_potter_actors::startup_removal::Outcome::Unlinked
    );
    let mut expected = vec![member];
    expected.extend((5..10).map(secondary));
    assert_eq!(initial.secondary().active(), &expected[..]);
    assert_eq!(link(&world, new, 0x10), Value::ZERO);
    assert_eq!(initial.secondary().free_head(), Some(Slot(4)));
    assert_eq!(initial.secondary().active_count(), secondary_count - 1);
    assert_eq!(initial.primary().active_count(), primary_count);
    let head_store = initial.startup_journal().events()[start..]
        .iter()
        .find_map(|event| match &event.kind {
            StartupEventKind::CallerWrite(write) if write.store.pc == 0x3A1F4 => Some(write.store),
            _ => None,
        })
        .unwrap();
    assert_eq!(head_store.address, 0x7DCC0);
    assert_eq!(head_store.value, guest(&world, new));

    // The walk continues with the primary member in the secondary procedure.
    let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
    assert_eq!(selected.object, member);
    assert_eq!(selected.select_pc, SECONDARY_OBJECT_SAVE_NEXT_PC);
}

#[test]
fn removing_primary_object_heading_secondary_list_is_typed_error() {
    let (_, mut initial, mut world, new) = spawned_after_secondary_head();
    let member = initial.pool_object_of(new).unwrap();
    let head = secondary(4);
    select(&mut initial, &world, head);
    let actor = world.actor_of(index(&initial, head)).unwrap();
    let flags = world.actor(actor).unwrap().obj.u32(0x9C).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, flags | 4)
        .unwrap();
    initial.gate_pending_world_object(&mut world).unwrap();
    initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap();
    assert_eq!(initial.secondary().active().first(), Some(&member));

    let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
    assert_eq!(selected.object, member);
    let actor = world.actor_of(new).unwrap();
    let flags = world.actor(actor).unwrap().obj.u32(0x9C).unwrap();
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_u32(0x9C, flags | 4)
        .unwrap();
    let gate = initial.gate_pending_world_object(&mut world).unwrap();
    assert_eq!(gate.decision, Decision::Remove);
    let error = initial
        .remove_pending_live_object(&mut world, &mut |_, _, _| Ok(()))
        .unwrap_err();
    assert!(
        error.to_string().contains("heads the secondary list"),
        "{error}"
    );
    assert!(error.to_string().contains("0x0003a26c"), "{error}");
}

#[test]
fn variant2_from_secondary_caller_with_secondary_saved_next_is_typed_error() {
    let (fixture, mut initial, mut world) = installed();
    let selected = select(&mut initial, &world, secondary(4));
    assert_eq!(selected.saved_next, Some(secondary(5)));
    let order = world.object_order.clone();
    let (result, _) = spawn_from(&fixture, &mut initial, &mut world, &selected, 2);
    let error = result.unwrap_err();
    assert!(
        error.to_string().contains("secondary saved-next"),
        "{error}"
    );
    assert_eq!(world.object_order, order);
    assert_eq!(
        initial.secondary().active(),
        &(4..10).map(secondary).collect::<Vec<_>>()[..]
    );
}

#[test]
fn world_index_maps_back_to_its_memory_pool() {
    let (_, initial, _) = installed();
    let primary = initial.primary().object_limit() as usize;
    let secondary_limit = initial.secondary().object_limit() as usize;
    for (index, expected) in [
        (
            0,
            PoolObject {
                pool: PoolKind::Primary,
                object: Slot(0),
            },
        ),
        (
            primary - 1,
            PoolObject {
                pool: PoolKind::Primary,
                object: Slot(primary - 1),
            },
        ),
        (primary, secondary(0)),
        (
            primary + secondary_limit - 1,
            secondary(secondary_limit - 1),
        ),
    ] {
        let object = initial.pool_object_of(index).unwrap();
        assert_eq!(object, expected);
        assert_eq!(initial.world_object_index(object).unwrap(), index);
    }
    let error = initial
        .pool_object_of(primary + secondary_limit)
        .unwrap_err();
    assert!(error.to_string().contains("outside both pools"), "{error}");
}

#[test]
fn variant2_tail_outside_primary_list_is_typed_error_after_39c30_store() {
    let (fixture, mut initial, mut world) = installed();
    let head = initial.pool_object_of(world.object_order[0]).unwrap();
    let selected = select(&mut initial, &world, head);
    let tail = *world.object_order.last().unwrap();
    let foreign = index(&initial, secondary(9));
    let tail_actor = world.actor_of(tail).unwrap();
    world
        .actor_mut(tail_actor)
        .unwrap()
        .obj
        .set_value(0x0C, object_link(foreign))
        .unwrap();
    let foreign_actor = world.actor_of(foreign).unwrap();
    world
        .actor_mut(foreign_actor)
        .unwrap()
        .obj
        .set_value(0x0C, Value::ZERO)
        .unwrap();
    let order = world.object_order.clone();
    let (result, stores) = spawn_from(&fixture, &mut initial, &mut world, &selected, 2);
    let error = result.unwrap_err();
    assert!(error.to_string().contains("variant-2 tail"), "{error}");
    assert!(
        error.to_string().contains("is not in the primary list"),
        "{error}"
    );
    assert_eq!(world.object_order, order);
    assert!(stores.iter().any(|store| store.pc == 0x39C30));
    assert!(!stores.iter().any(|store| store.pc == 0x39C34));
    assert_ne!(
        link(&world, foreign, 0x0C),
        Value::ZERO,
        "source store precedes the typed failure"
    );
}

#[test]
fn d9_secondary_caller_serves_new_primary_in_same_live_frame() {
    let (fixture, mut initial, mut world) = installed();
    let caller = secondary(4);
    let selected = select(&mut initial, &world, caller);
    assert_eq!(selected.saved_next, Some(secondary(5)));
    initial.gate_pending_world_object(&mut world).unwrap();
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
    // A minimal actual D9 invocation, with the same constructor record as spawn_from.
    // Keep unrelated map scripts outside this scheduler unit.
    for (i, word) in [0xD9, 0, 13, 0, 0, 0, 0xB3].into_iter().enumerate() {
        world.dpsx_state.insert(0x3000 + 4 * i as u32, word);
    }
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
        .unwrap();
    world.push(actor, Value::Ptr(Ptr::Dpsx(0x77C4C))).unwrap();
    let mut level = level(&fixture, Some(false));
    let journal = initial.take_startup_journal();
    let mut run = execution.run_with_lifecycle(
        &mut world,
        &mut level,
        &mut initial,
        startup_inputs(),
        journal,
    );
    assert!(run.outcome.is_ok(), "{:?}", run.outcome);
    assert!(
        run.fetches
            .iter()
            .any(|fetch| fetch.pc == 0x3000 && fetch.word == 0xD9)
    );
    let member_index = match link(&world, index(&initial, caller), 0x0C) {
        Value::Ptr(Ptr::Object(object)) => object,
        other => panic!("new D9 member: {other:?}"),
    };
    let member = initial.pool_object_of(member_index).unwrap();
    assert_eq!(member.pool, PoolKind::Primary);
    assert!(!world.object_order.contains(&member_index));
    assert_eq!(
        run.saved_next,
        Some(secondary(5)),
        "entry next stays immutable"
    );
    initial
        .resume_startup_journal(run.take_startup_journal())
        .unwrap();
    assert_eq!(
        initial.complete_callback(&execution, &run, &world).unwrap(),
        Some(member),
        "39BEC live_saved_next wins in this frame"
    );
    // No begin_live_sweep: the next callback must be the newly inserted member now.
    let selected = initial.begin_next_live_object(&world).unwrap().unwrap();
    assert_eq!(selected.object, member);
    assert_eq!(selected.call_pc, SECONDARY_OBJECT_VM_CALL_PC);
    assert_eq!(selected.saved_next, Some(secondary(5)));
    initial.gate_pending_world_object(&mut world).unwrap();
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
    world.dpsx_state.insert(0x3100, 0xB3);
    world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3100)))
        .unwrap();
    let journal = initial.take_startup_journal();
    let mut run = execution.run_with_lifecycle(
        &mut world,
        &mut level,
        &mut initial,
        startup_inputs(),
        journal,
    );
    assert!(run.outcome.is_ok(), "{:?}", run.outcome);
    assert_eq!(run.fetches[0].pc, 0x3100);
    initial
        .resume_startup_journal(run.take_startup_journal())
        .unwrap();
    assert_eq!(
        initial.complete_callback(&execution, &run, &world).unwrap(),
        Some(secondary(5))
    );
    assert_eq!(
        initial
            .begin_next_live_object(&world)
            .unwrap()
            .unwrap()
            .object,
        secondary(5)
    );
}
