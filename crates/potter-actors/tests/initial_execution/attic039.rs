//! Round transition dependencies; synthetic poison cases are separate from production runs.
use super::*;

#[derive(Default)]
struct Stores(Vec<hp2_potter_actors::effect_nodes::Store>);
impl vm::Observer for Stores {
    fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
    fn store(&mut self, _: usize, _: Site, s: hp2_potter_actors::effect_nodes::Store) {
        self.0.push(s);
    }
}
#[test]
fn property101_keeps_sp_before_a_missing_fade_word_and_reads_all_bits() {
    for active in [None, Some(0), Some(1), Some(0x80000000), Some(u32::MAX)] {
        let mut s = setup(fixture());
        s.world.actor_mut(0).unwrap().set_stack_pointer(0).unwrap();
        s.world.engine.words.remove(&0x7D148);
        if let Some(active) = active {
            s.world.engine.words.insert(0x7D148, active);
        }
        let mut stores = Stores::default();
        let result = hp2_potter_actors::props::push_property_observed(
            &mut s.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            101,
            Some(&mut s.level),
            Site {
                actor: 0,
                pc: 0x3000,
                word: 0x650007,
            },
            &mut stores,
        );
        assert_eq!(s.world.actor(0).unwrap().sp, 1);
        assert_eq!(stores.0[0].pc, 0x426AC);
        if let Some(active) = active {
            result.unwrap();
            assert_eq!(
                s.world.local(0, 0).unwrap(),
                Value::Int(if active == 0 { 0x1000 } else { 0 })
            );
            assert_eq!(stores.0[1].pc, 0x426BC);
        } else {
            assert!(result.is_err());
            assert_eq!(stores.0.len(), 1);
        }
    }
}
#[test]
fn yielded_nonzero_branch_commits_pop_and_yields_on_both_outcomes() {
    for operand in [0, 1, -1, i32::MIN] {
        let mut s = setup(fixture());
        install_script(
            &mut s.world,
            &[(0x3000, (2 << 16) | 0x13), (0x3004, 0xB3), (0x300C, 0xB3)],
        );
        s.world.actor_mut(0).unwrap().set_stack_pointer(1).unwrap();
        s.world.set_local(0, 0, Value::Int(operand)).unwrap();
        vm::run(&mut s.world, 0, &mut Silent).unwrap();
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            s.world.actor(0).unwrap().obj.value(0).unwrap(),
            Value::Ptr(Ptr::Dpsx(if operand == 0 { 0x3004 } else { 0x300C }))
        );
        assert_ne!(s.world.actor(0).unwrap().obj.u32(0x9C).unwrap() & 2, 0);
    }
}
#[test]
fn retired_selected_field_uses_the_single_record_and_rejects_later_generation() {
    let mut s = setup(fixture());
    let object = s.world.actor(0).unwrap().object;
    let block = std::mem::replace(
        &mut s.world.actor_mut(0).unwrap().obj,
        Block::unknown(OBJECT_SIZE, "retired"),
    );
    s.world.objects[object] = ObjectEntry::Static(block);
    assert_eq!(s.world.retained_actor_of(object), Some(0));
    let p = hp2_potter_actors::props::property_address(&mut s.world, 0, 5).unwrap();
    s.world.store(p, Value::Int(0x123456)).unwrap();
    assert_eq!(
        hp2_potter_actors::props::object_word(&s.world, object, 0x28).unwrap(),
        Value::Int(0x123456)
    );
    assert!(s.world.actor(0).unwrap().obj.value(0x28).is_err());
    let mut next = s.world.actor(0).unwrap().clone();
    next.obj = Block::zeroed(OBJECT_SIZE, "new actor");
    s.world.actors.push(next);
    s.world.objects[object] = ObjectEntry::Ported(s.world.actors.len() - 1);
    assert!(s.world.store(p, Value::Int(99)).is_err());
    assert_eq!(s.world.actors.last().unwrap().obj.u32(0x28).unwrap(), 0);
}

#[test]
fn property76_needs_xz_only_and_commits_result_before_sp() {
    let mut s = setup(fixture());
    let mut caller = Block::unknown(OBJECT_SIZE, "caller with unknown Y");
    caller.set_u32(0x34, 0).unwrap();
    caller.set_u32(0x3C, 0).unwrap();
    s.world.actor_mut(0).unwrap().obj = caller;
    s.world.actor_mut(0).unwrap().set_stack_pointer(0).unwrap();
    let mut target = Block::unknown(OBJECT_SIZE, "target with unknown Y");
    target.set_u32(0x34, 3 * 64).unwrap();
    target.set_u32(0x3C, 4 * 64).unwrap();
    let object = s.world.objects.len();
    s.world.objects.push(ObjectEntry::Static(target));
    let mut stores = Stores::default();
    hp2_potter_actors::props::push_property_observed(
        &mut s.world,
        0,
        hp2_potter_actors::props::Subject::Object(object),
        76,
        Some(&mut s.level),
        Site {
            actor: 0,
            pc: 0x3000,
            word: 0x4C0007,
        },
        &mut stores,
    )
    .unwrap();
    assert_eq!(s.world.local(0, 0).unwrap(), Value::Int(320));
    assert_eq!(
        stores.0.iter().map(|s| s.pc).collect::<Vec<_>>(),
        [0x42428, 0x42FC0]
    );
}

#[test]
fn contact_notification_pops_then_sets_caller_link_and_contact_bit() {
    let mut s = setup(fixture());
    let object = s.world.actor(0).unwrap().object;
    install_script(&mut s.world, &[(0x3000, 0x1F7), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().set_stack_pointer(1).unwrap();
    s.world
        .set_local(0, 0, Value::Ptr(Ptr::Object(object)))
        .unwrap();
    let before = s.world.actor(0).unwrap().obj.u32(0x9C).unwrap();
    let mut stores = Stores::default();
    hp2_potter_actors::startup_event_signal::contact(
        &mut s.world,
        0,
        Site {
            actor: 0,
            pc: 0x3000,
            word: 0x1F7,
        },
        &mut stores,
    )
    .unwrap();
    assert_eq!(
        s.world.actor(0).unwrap().obj.value(0xE0).unwrap(),
        Value::Ptr(Ptr::Object(object))
    );
    assert_eq!(
        s.world.actor(0).unwrap().obj.u32(0x9C).unwrap(),
        before | 0x04000000
    );
    assert_eq!(
        stores.0.iter().map(|s| s.pc).collect::<Vec<_>>(),
        [0x47C00, 0x47C14, 0x47C20]
    );
}

#[test]
fn new_source_pops_preserve_wrapped_sp_store_before_failed_operand_read() {
    for (op, pc) in [(0x13, 0x44444), (0x3C, 0x434B0)] {
        let mut s = setup(fixture());
        let object = s.world.actor(0).unwrap().object;
        install_script(&mut s.world, &[(0x3000, op), (0x3004, 0xB3)]);
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0xE0, Value::Ptr(Ptr::Object(object)))
            .unwrap();
        s.world.actor_mut(0).unwrap().frame = 0;
        s.world.actor_mut(0).unwrap().set_stack_pointer(0).unwrap();
        let mut stores = Stores::default();
        assert!(vm::run(&mut s.world, 0, &mut stores).is_err());
        assert_eq!(s.world.actor(0).unwrap().sp, u32::MAX);
        assert_eq!(
            s.world.actor(0).unwrap().obj.value(4).unwrap(),
            Value::Ptr(Ptr::Heap(0xFFFFFFFC))
        );
        assert_eq!(stores.0.len(), 1);
        assert_eq!(stores.0[0].pc, pc);
    }
}
