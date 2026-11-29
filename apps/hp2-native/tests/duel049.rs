//! Source handlers and exact resource ownership, independent of the recorded duel route.
#![allow(clippy::unwrap_used, clippy::panic)]
use hp2_native::player_preview::{PlayerPreview, SceneWorld};

#[test]
fn duel_adjacent_mark_reads_only_the_exact_resource_owner() {
    use hp2_potter_actors::{effect_draw::Marks, value::Ptr};
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let mut scene = PlayerPreview::load_start(
        cue,
        hp2_native::player_preview::checkpoint::Start::Courtyard,
    )
    .unwrap();
    let w = &mut *scene.world;
    let bits = w.guest_word(w.load(Ptr::Dpsx(0)).unwrap()).unwrap();
    w.engine.words.insert(0x80354, w.guest.dpsx_base + 4);
    w.engine.current_mark = (bits >> 16) as u16;
    fn marks(w: &hp2_potter_actors::world::World) -> Marks<'_> {
        Marks {
            native_tail: None,
            grid: &w.visibility,
            marked: &[],
            native_world: Some(w),
        }
    }
    assert_eq!(marks(w).test([-4096, 0, 0]).unwrap(), (u32::MAX, true));
    w.engine.current_mark ^= 1;
    assert_eq!(marks(w).test([-4096, 0, 0]).unwrap(), (u32::MAX, false));
    assert!(
        Marks {
            native_tail: None,
            grid: &w.visibility,
            marked: &[],
            native_world: None
        }
        .test([-4096, 0, 0])
        .is_err()
    );
    w.engine.words.insert(0x80354, 0x200000);
    assert!(
        Marks {
            native_tail: None,
            grid: &w.visibility,
            marked: &[],
            native_world: Some(w)
        }
        .test([-4096, 0, 0])
        .unwrap_err()
        .to_string()
        .contains("no established adjacent owner")
    );
}

#[test]
fn duel_next_map_handlers_preserve_partial_tables_paths_and_default_motion() {
    use hp2_potter_actors::{
        value::{Ptr, Value},
        vm,
        world::World,
    };
    struct Silent;
    impl vm::Observer for Silent {
        fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
    }
    fn script(w: &mut World, a: usize, op: u32) {
        w.dpsx_state.insert(0, op);
        w.dpsx_state.insert(4, 0xB3);
        let actor = w.actor_mut(a).unwrap();
        actor.obj.set_value(0, Value::Ptr(Ptr::Dpsx(0))).unwrap();
        actor.obj.set_u32(0x9C, 0).unwrap();
        actor.obj.set_u16(0xAC, 0).unwrap();
    }
    let Some(cue_path) = hp2_test_data::disc() else {
        return;
    };
    let cue = cue_path.as_path();
    let mut scene = PlayerPreview::load_start(
        cue,
        hp2_native::player_preview::checkpoint::Start::Courtyard,
    )
    .unwrap();
    let SceneWorld::Native(native) = &mut scene.world;
    let (w, level) = (&mut native.parts.world, &mut native.parts.level);
    let a = w.actor_of(w.player).unwrap();
    w.heap = hp2_potter_actors::actor::Block::from_frame_blocks(
        hp2_potter_actors::initial_objects::FrameBlocks::reset_with_guest_base(
            128,
            w.guest.heap_base,
        )
        .unwrap(),
        "049 handler fixture",
    );
    let stack = w.heap.frame_blocks_mut().unwrap().allocate(16).unwrap();
    let table = w.heap.frame_blocks_mut().unwrap().allocate(8).unwrap();
    w.actor_mut(a).unwrap().frame = stack.payload_word * 4;
    w.actor_mut(a).unwrap().set_stack_pointer(0).unwrap();
    let base = table.payload_word * 4;
    w.actor_mut(a)
        .unwrap()
        .obj
        .set_value(0x118, Value::Ptr(Ptr::Heap(base)))
        .unwrap();
    w.actor_mut(a).unwrap().obj.set_u16(0x116, 0).unwrap();
    for value in [0xCAFE, 0xBEEF] {
        script(w, a, 0xC4);
        w.push(a, Value::Int(0x1000)).unwrap();
        w.push(a, Value::Int(value)).unwrap();
        vm::run_with_level(w, level, a, &mut Silent).unwrap();
        assert_eq!(w.actor(a).unwrap().obj.u16(0x116).unwrap(), 1);
        assert_eq!(w.heap.u8(base).unwrap(), 1);
        assert!(w.heap.u8(base + 1).is_err());
        assert_eq!(w.heap.u16(base + 2).unwrap(), value as u16);
    }
    script(w, a, 0xC4);
    w.actor_mut(a)
        .unwrap()
        .obj
        .set_value(0x118, Value::Ptr(Ptr::Object(usize::MAX)))
        .unwrap();
    w.push(a, Value::Int(0x1000)).unwrap();
    w.push(a, Value::Int(1)).unwrap();
    let before = w.heap.clone();
    assert!(vm::run_with_level(w, level, a, &mut Silent).is_err());
    assert_eq!(w.heap, before);
    for mode in [-1, 0, 1, 2, 3, 4, 5] {
        script(w, a, 0x81);
        w.actor_mut(a).unwrap().obj.set_u32(0xA0, u32::MAX).unwrap();
        w.engine.pair_request = 0;
        w.push(a, Value::Int(mode)).unwrap();
        vm::run_with_level(w, level, a, &mut Silent).unwrap();
        let bit = match mode {
            1 => 8,
            2 => 0x400,
            3 => 0x20,
            4 => 0,
            _ => 4,
        };
        assert_eq!(
            w.actor(a).unwrap().obj.u32(0xA0).unwrap(),
            (!0x42Cu32) | bit
        );
        assert_eq!(
            w.engine.pair_request,
            u32::from(![1, 2, 3, 4].contains(&mode))
        );
    }
    for (offset, value) in [(0x34, 0), (0x38, 0), (0x3C, 0)] {
        w.actor_mut(a).unwrap().obj.set_u32(offset, value).unwrap();
    }
    w.store(Ptr::Dpsx(0x100), Value::Ptr(Ptr::Dpsx(0x140)))
        .unwrap();
    w.store(Ptr::Dpsx(0x140), Value::ZERO).unwrap();
    for (base, x) in [(0x100, 6400), (0x140, 640)] {
        for (lane, v) in [(0, x), (4, 0), (8, 0)] {
            w.store(Ptr::Dpsx(base + 0x10 + lane), Value::Int(v))
                .unwrap();
        }
    }
    w.actor_mut(a)
        .unwrap()
        .obj
        .set_value(0x14, Value::Ptr(Ptr::Dpsx(0x100)))
        .unwrap();
    script(w, a, 0x78);
    vm::run_with_level(w, level, a, &mut Silent).unwrap();
    assert_eq!(
        w.guest_word(w.actor(a).unwrap().obj.value(0x1C).unwrap())
            .unwrap(),
        w.guest_address(Ptr::Dpsx(0x140)).unwrap()
    );
    script(w, a, 0x7A);
    w.actor_mut(a).unwrap().obj.set_u32(0x24, 0).unwrap();
    w.push(a, Value::Int(0x1000)).unwrap();
    vm::run_with_level(w, level, a, &mut Silent).unwrap();
    assert_eq!(w.actor(a).unwrap().sp, 0);
    assert_eq!(w.actor(a).unwrap().obj.u32(0x24).unwrap(), 0);
    w.store(Ptr::Dpsx(0x140), Value::Ptr(Ptr::Dpsx(0x100)))
        .unwrap();
    script(w, a, 0x78);
    assert!(
        vm::run_with_level(w, level, a, &mut Silent)
            .unwrap_err()
            .to_string()
            .contains("cyclic first path")
    );
}
