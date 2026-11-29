use super::*;

#[test]
fn ordinary_local_push_and_pop_share_the_source_object_stack_pointer() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut setup = setup(fixture());
    let actor = setup.execution.actor();
    let old_sp = setup.world.actor(actor).unwrap().sp;
    let frame = setup.world.actor(actor).unwrap().frame;
    setup.world.set_local(actor, 0, Value::Int(-12345)).unwrap();
    setup
        .world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
        .unwrap();
    setup.world.dpsx_state.insert(0x3000, 0x04); // original 43C6C local[0] push
    setup.world.dpsx_state.insert(0x3004, 0xB3);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(setup.world.actor(actor).unwrap().sp, old_sp + 1);
    assert_eq!(
        setup.world.load(Ptr::Field { actor, offset: 4 }),
        Ok(Value::Ptr(Ptr::Heap(frame + (old_sp + 1) * 4)))
    );
    assert_eq!(setup.world.pop(actor), Ok(Value::Int(-12345)));
    assert_eq!(
        setup.world.load(Ptr::Field { actor, offset: 4 }),
        Ok(Value::Ptr(Ptr::Heap(frame + old_sp * 4)))
    );
    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [(0x43C74, 0x8C830004u32), (0x43C90, 0xAC830004)] {
        assert_eq!(
            u32::from_le_bytes(bytes[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn op1b0_preserves_relocated_values_in_shared_frame_payload() {
    for value in [
        Value::Ptr(Ptr::Dpsx(0x2DCCC)),
        Value::Ptr(Ptr::Object(149)),
        Value::Int(-1),
    ] {
        let (mut setup, _, _, _) = run_continuous_resource_callback();
        let actor = setup.execution.actor();
        let frame = setup.world.actor(actor).unwrap().frame;
        let guest = setup.world.guest.heap_base + frame + 40;
        setup
            .world
            .set_local(actor, 0, Value::Int((guest << 10) as i32))
            .unwrap();
        setup.world.set_local(actor, 1, value).unwrap();
        setup.world.actor_mut(actor).unwrap().sp = 2;
        setup
            .world
            .actor_mut(actor)
            .unwrap()
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
            .unwrap();
        setup.world.dpsx_state.insert(0x3000, 0x1B0);
        setup.world.dpsx_state.insert(0x3004, 0xB3);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.heap.value(frame + 40), Ok(value));
        let report = run
            .natives
            .iter()
            .find_map(|event| match event {
                InitialNative::Op1B0 { report, .. } => Some(*report),
                _ => None,
            })
            .unwrap();
        assert_eq!(report.address, guest);
        assert_eq!(report.value, setup.world.guest_word(value).unwrap());
        assert_eq!(setup.world.actor(actor).unwrap().sp, 0);
    }
}

#[test]
fn op1b0_invalid_destination_preserves_both_pops_and_is_terminal() {
    let (mut setup, _, _, _) = run_continuous_resource_callback();
    let actor = setup.execution.actor();
    setup.world.set_local(actor, 0, Value::Int(0)).unwrap();
    setup
        .world
        .set_local(actor, 1, Value::Ptr(Ptr::Dpsx(0x2DCCC)))
        .unwrap();
    setup.world.actor_mut(actor).unwrap().sp = 2;
    setup
        .world
        .actor_mut(actor)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
        .unwrap();
    setup.world.dpsx_state.insert(0x3000, 0x1B0);
    let heap = setup.world.heap.clone();
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(actor).unwrap().sp, 0);
    assert_eq!(setup.world.heap, heap);
    assert!(run.natives.is_empty());
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.fetches.is_empty());
}

#[test]
fn compound_multiply_preserves_full_signed_product_and_completed_store_order() {
    for (old, multiplier, expected) in [
        (0x7FFFFFFF, 0x7FFFFFFF, 0xFFF00000u32 as i32),
        (i32::MIN, 0x1001, 0x7FF80000),
        (-0x1800, 0x800, -0xC00),
        (0x12345678, 0, 0),
    ] {
        let mut setup = setup(fixture());
        setup.world.actor_mut(0).unwrap().sp = 2;
        let frame = setup.world.actor(0).unwrap().frame;
        setup
            .world
            .set_local(0, 0, Value::Ptr(Ptr::Heap(frame + 40)))
            .unwrap();
        setup.world.set_local(0, 1, Value::Int(multiplier)).unwrap();
        setup.world.heap.set_u32(frame + 40, old as u32).unwrap();
        install_script(&mut setup.world, &[(0x3000, 0x1C5), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.heap.i32(frame + 40).unwrap(), expected);
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            vec![0x46908, 0x46914, 0x46944]
        );
    }
    let f = fixture();
    for (pc, word) in [
        (0x46908, 0xAC820004),
        (0x46914, 0xAC820004),
        (0x46928, 0x00C50018),
        (0x46934, 0x00063302),
        (0x46938, 0x00073D00),
        (0x46944, 0xAC460000),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn compound_multiply_bad_pointer_preserves_both_pops_and_terminal_pc() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 2;
    setup.world.set_local(0, 0, Value::Int(1)).unwrap();
    setup.world.set_local(0, 1, Value::Int(0x1000)).unwrap();
    install_script(&mut setup.world, &[(0x3000, 0x1C5), (0x3004, 0xB3)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    assert_eq!(
        script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
        vec![0x46908, 0x46914]
    );
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.fetches.is_empty());
}

#[test]
fn property27_targets_full_word160_without_pair_rebuild() {
    let mut setup = setup(fixture());
    setup.world.engine.pair_request = 0;
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_u32(0x164, 0x87654321)
        .unwrap();
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup
        .world
        .set_local(0, 0, Value::Int(0xFEDCBA98u32 as i32))
        .unwrap();
    install_script(
        &mut setup.world,
        &[(0x3000, (27 << 16) | 0x40), (0x3004, 0xB3)],
    );
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(
        setup.world.actor(0).unwrap().obj.u32(0x160).unwrap(),
        0xFEDCBA98
    );
    assert_eq!(
        setup.world.actor(0).unwrap().obj.u32(0x164).unwrap(),
        0x87654321
    );
    assert_eq!(setup.world.engine.pair_request, 0);
    let f = fixture();
    for (pc, expected) in [
        (0x7B640, 0x41950u32),
        (0x41950, 0x08010709),
        (0x41954, 0x26020160),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn properties84_and154_use_designated_player_not_subject() {
    for property in [84, 154] {
        let mut setup = setup(fixture());
        let actor = setup.execution.actor();
        let object = setup.world.actor(actor).unwrap().object;
        setup.world.player = object.wrapping_sub(1);
        setup.world.actor_mut(actor).unwrap().sp = 0;
        install_script(
            &mut setup.world,
            &[(0x3000, (property << 16) | 7), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(
            setup.world.local(actor, 0).unwrap(),
            Value::Ptr(Ptr::Object(setup.world.player))
        );
    }
    let f = fixture();
    for (pc, word) in [
        (0x7B9F0, 0x424BC),
        (0x7BB08, 0x42CCC),
        (0x424C4, 0x8C63DCA0),
        (0x424CC, 0xAC430000),
        (0x42CD4, 0x8C63DCA0),
        (0x42CDC, 0xAC430000),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn op13a_consumes_inline_word_and_preserves_every_other_flag() {
    for (inline, initial, expected, store_pc) in [
        (0, 0xFFFF_FFFF, 0xBFFF_FFFF, 0x403EC),
        (1, 0x1234_5678, 0x5234_5678, 0x403D4),
        (0x8000_0000, 0, 0x4000_0000, 0x403D4),
    ] {
        let mut setup = setup(fixture());
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0xA0, initial)
            .unwrap();
        install_script(
            &mut setup.world,
            &[(0x3000, 0x13A), (0x3004, inline), (0x3008, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x300C }));
        assert_eq!(
            setup.world.actor(0).unwrap().obj.u32(0xA0).unwrap(),
            expected
        );
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [0x403C0, store_pc]
        );
    }
}

#[test]
fn op1c8_uses_signed_srav_after_logical_fixed_count_shift() {
    for (old, count, expected) in [
        (i32::MIN, 0x1000, 0xC000_0000u32 as i32),
        (-1, 0x1F000, -1),
        (0x1234_5678, 0x20000, 0x1234_5678),
        (i32::MIN, 0xFFFF_FFFFu32 as i32, -1),
        (0x7654_3210, 0x1001, 0x3B2A_1908),
    ] {
        let mut setup = setup(fixture());
        let frame = setup.world.actor(0).unwrap().frame;
        setup.world.actor_mut(0).unwrap().sp = 2;
        setup
            .world
            .set_local(0, 0, Value::Ptr(Ptr::Heap(frame + 40)))
            .unwrap();
        setup.world.set_local(0, 1, Value::Int(count)).unwrap();
        setup.world.heap.set_u32(frame + 40, old as u32).unwrap();
        install_script(&mut setup.world, &[(0x3000, 0x1C8), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.heap.i32(frame + 40).unwrap(), expected);
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [0x469F8, 0x46A04, 0x46A20]
        );
    }
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 2;
    setup.world.set_local(0, 0, Value::Int(1)).unwrap();
    setup.world.set_local(0, 1, Value::Int(0x1000)).unwrap();
    install_script(&mut setup.world, &[(0x3000, 0x1C8), (0x3004, 0xB3)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    assert_eq!(
        script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
        [0x469F8, 0x46A04]
    );
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.fetches.is_empty());
}

#[test]
fn property121_reads_the_same_live_counter_as_property120() {
    let mut setup = setup(fixture());
    for count in [0, 1, 2, 0x8000_0001, 0xFFFF_FFFF] {
        setup.world.engine.tick_counter = count;
        // A stale diagnostic map entry must not become a second mutable counter owner.
        setup.world.engine.words.insert(0x7FBF8, 0xDEAD_BEEF);
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            120,
        )
        .unwrap();
        assert_eq!(setup.world.pop(0).unwrap(), Value::Int(count as i32));
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            121,
        )
        .unwrap();
        assert_eq!(
            setup.world.pop(0).unwrap(),
            Value::Int(count.wrapping_shl(12) as i32)
        );
    }
}

#[test]
fn record_cursor_save_restore_preserves_typed_pointer_and_raw_scalar_bits() {
    for value in [Value::Ptr(Ptr::Dpsx(0x1000)), Value::Int(-1), Value::ZERO] {
        let mut setup = setup(fixture());
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, value)
            .unwrap();
        let sp = setup.world.actor(0).unwrap().sp;
        install_script(
            &mut setup.world,
            &[(0x3000, 0xDF), (0x3004, 0xE0), (0x3008, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x300C }));
        assert_eq!(setup.world.actor(0).unwrap().obj.value(0x148), Ok(value));
        assert_eq!(setup.world.actor(0).unwrap().obj.value(0x1C), Ok(value));
        assert_eq!(setup.world.actor(0).unwrap().sp, sp);
        let rows = script_stores(&run);
        assert_eq!(
            rows.iter().map(|s| s.1).collect::<Vec<_>>(),
            [0x3EE2C, 0x3EE38]
        );
        assert_eq!(rows[0].4, setup.world.guest_word(value).unwrap());
        assert_eq!(rows[0].2, setup.world.guest.objects[FIRST_OBJECT] + 0x148);
        assert_eq!(rows[1].2, setup.world.guest.objects[FIRST_OBJECT] + 0x1C);
    }
    let f = fixture();
    for (pc, expected) in [
        (0x702E4, 0x3EE24),
        (0x702E8, 0x3EE30),
        (0x3EE24, 0x8C82001C),
        (0x3EE28, 0x03E00008),
        (0x3EE2C, 0xAC820148),
        (0x3EE30, 0x8C820148),
        (0x3EE34, 0x03E00008),
        (0x3EE38, 0xAC82001C),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn property119_returns_the_subjects_typed_record_without_dereferencing_it() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    for (index, value) in [Value::Ptr(Ptr::Dpsx(0x2000)), Value::Int(0), Value::Int(-1)]
        .into_iter()
        .enumerate()
    {
        setup
            .world
            .actor_mut(subject)
            .unwrap()
            .obj
            .set_value(0x1C, value)
            .unwrap();
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Object(SECOND_OBJECT),
            119,
        )
        .unwrap();
        assert_eq!(setup.world.local(0, index as i32), Ok(value));
    }
    let address =
        hp2_potter_actors::props::property_address(&mut setup.world, subject, 119).unwrap();
    assert_eq!(
        address,
        Ptr::Field {
            actor: subject,
            offset: 0x1C
        }
    );
    setup
        .world
        .store(address, Value::Ptr(Ptr::Dpsx(0)))
        .unwrap();
    assert_eq!(
        setup.world.actor(subject).unwrap().obj.value(0x1C).unwrap(),
        Value::Ptr(Ptr::Dpsx(0))
    );
    let f = fixture();
    for (pc, expected) in [
        (0x7BA7C, 0x42864),
        (0x42868, 0x8E03001C),
        (0x42870, 0xAC430000),
        (0x7B7B0, 0x41A50),
        (0x41A54, 0x2602001C),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn property35_reads_selected_subjects_current_mutable_record_word_without_scaling() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    setup
        .world
        .actor_mut(subject)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x2000)))
        .unwrap();
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
        .unwrap();
    setup.world.dpsx_state.insert(0x101C, 0xAABBCCDD);
    for (index, value) in [0x80000001, 0x12345678, 0].into_iter().enumerate() {
        setup.world.dpsx_state.insert(0x201C, value);
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Object(SECOND_OBJECT),
            35,
        )
        .unwrap();
        assert_eq!(
            setup.world.local(0, index as i32),
            Ok(Value::Int(value as i32))
        );
    }
    let f = fixture();
    for (pc, expected) in [
        (0x7B92C, 0x41F34),
        (0x41F34, 0x8E02001C),
        (0x41F3C, 0x8C42001C),
        (0x41F44, 0xAC620000),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn record_link_zero_properties_compare_loaded_bits_without_dereferencing() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x2000)))
        .unwrap();
    for (index, (property, offset, value, expected)) in [
        (32, 4, 0, 1),
        (33, 0, 0, 1),
        (32, 4, 0xFFFFFFFF, 0),
        (33, 0, 0x80000001, 0),
    ]
    .into_iter()
    .enumerate()
    {
        setup.world.dpsx_state.insert(0x2000 + offset, value);
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            property,
        )
        .unwrap();
        assert_eq!(setup.world.local(0, index as i32), Ok(Value::Int(expected)));
    }
    setup.world.dpsx_state.remove(&0x2000);
    setup.world.relocations.insert(0x2000, Some(0));
    hp2_potter_actors::props::push_property(
        &mut setup.world,
        0,
        hp2_potter_actors::props::Subject::Actor(0),
        33,
    )
    .unwrap();
    assert_eq!(
        setup.world.local(0, 4),
        Ok(Value::Int(0)),
        "relocated DPSX offset zero is non-null"
    );
    let f = fixture();
    for (pc, expected) in [
        (0x7B924, 0x41EF8),
        (0x41F0C, 0x8C620000),
        (0x41F14, 0x2C420001),
        (0x41F1C, 0xAC820000),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn record_link_null_pointer_failure_keeps_early_sp_store_and_terminal_pc() {
    for property in [32, 33] {
        let mut setup = setup(fixture());
        setup.world.actor_mut(0).unwrap().sp = 2;
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, Value::ZERO)
            .unwrap();
        setup.world.set_local(0, 2, Value::Int(123)).unwrap();
        install_script(
            &mut setup.world,
            &[(0x3000, (property << 16) | 7), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert!(run.outcome.is_err());
        assert_eq!(setup.world.actor(0).unwrap().sp, 3);
        assert_eq!(setup.world.local(0, 2), Ok(Value::Int(123)));
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [if property == 32 { 0x41EE8 } else { 0x41F08 }]
        );
        let retry = setup.execution.run(&mut setup.world, &mut setup.level);
        assert!(retry.outcome.is_err());
        assert!(retry.fetches.is_empty());
        assert_eq!(setup.world.actor(0).unwrap().sp, 3);
    }
}

#[test]
fn player_path_box_advances_pair_cursor_and_pushes_after_the_actual_store() {
    for (point, expected_cursor, expected, store_pc) in [
        (50, 0x2080, 0x1000, 0x3FAD8),
        (101, 0x2000, 0, 0x3FB10),
        (10, 0x2080, 0x1000, 0x3FAD8),
    ] {
        let mut setup = setup(fixture());
        setup.world.actor_mut(0).unwrap().sp = 0;
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x2000)))
            .unwrap();
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x14, Value::Ptr(Ptr::Dpsx(0x2000)))
            .unwrap();
        for (at, next, coordinate) in [
            (0x2000, Some(0x2040), -100),
            (0x2040, Some(0x2080), -10),
            (0x2080, Some(0x20C0), 100),
            (0x20C0, None, 10),
        ] {
            setup.world.relocations.insert(at, next);
            setup.world.dpsx_state.insert(at + 0x10, coordinate as u32);
            setup.world.dpsx_state.insert(at + 0x18, coordinate as u32);
        }
        let player = add_actor(&mut setup.world, SECOND_OBJECT);
        setup.world.player = SECOND_OBJECT;
        setup
            .world
            .actor_mut(player)
            .unwrap()
            .obj
            .set_u32(0x34, point)
            .unwrap();
        setup
            .world
            .actor_mut(player)
            .unwrap()
            .obj
            .set_u32(0x3C, point)
            .unwrap();
        install_script(&mut setup.world, &[(0x3000, 0x1E3), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(
            setup.world.actor(0).unwrap().obj.value(0x1C),
            Ok(Value::Ptr(Ptr::Dpsx(expected_cursor)))
        );
        assert_eq!(setup.world.local(0, 0), Ok(Value::Int(expected)));
        assert_eq!(setup.world.actor(0).unwrap().sp, 1);
        let pcs = script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>();
        assert_eq!(&pcs[pcs.len() - 2..], &[store_pc, 0x3FB1C]);
        assert_eq!(
            pcs.iter().filter(|&&pc| pc == 0x3FAF4).count(),
            if expected == 0 { 2 } else { 1 }
        );
    }
}

#[test]
fn second_sweep_leaf_source_instructions_match() {
    let f = fixture();
    for (pc, word) in [
        (0x70450, 0x403AC),
        (0x70688, 0x469EC),
        (0x403B4, 0x8C430000),
        (0x403C0, 0xAC820000),
        (0x403D4, 0xAC8200A0),
        (0x403EC, 0xAC8200A0),
        (0x469F8, 0xAC820004),
        (0x469FC, 0x8C65FFFC),
        (0x46A04, 0xAC820004),
        (0x46A08, 0x8C63FFF8),
        (0x46A14, 0x00052B02),
        (0x46A18, 0x00A21007),
        (0x46A20, 0xAC620000),
        (0x4288C, 0x8C42FBF8),
        (0x42898, 0x00021300),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "PC{pc:X}"
        );
    }
}
