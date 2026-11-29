use super::*;

#[test]
fn property34_address_stores_actual_record_word_and_retains_failure_stack_order() {
    for value in [0u32, 0xDEADBEEF, u32::MAX] {
        let mut s = setup(fixture());
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
            .unwrap();
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(value as i32)).unwrap();
        s.world.dpsx_state.insert(0x101C, 0x12345678);
        s.world.dpsx_state.insert(0x1024, 0x87654321);
        install_script(&mut s.world, &[(0x3000, (34 << 16) | 0x40), (0x3004, 0xB3)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(s.world.dpsx_u32(0x1020), Ok(value));
        assert_eq!(s.world.dpsx_u32(0x101C), Ok(0x12345678));
        assert_eq!(s.world.dpsx_u32(0x1024), Ok(0x87654321));
        assert_eq!(
            script_stores(&run),
            [
                (0x3000, 0x43FD8, FIRST_OBJECT_GUEST + 4, 4, 0x188630),
                (0x3000, 0x43FE4, s.world.guest.dpsx_base + 0x1020, 4, value),
            ]
        );
        hp2_potter_actors::props::push_property(
            &mut s.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            34,
        )
        .unwrap();
        assert_eq!(s.world.local(0, 0), Ok(Value::Int(value as i32)));
    }
    for valid_pointer in [false, true] {
        let mut s = setup(fixture());
        let record = if valid_pointer {
            Value::Ptr(Ptr::Dpsx(DPSX_LEN as u32))
        } else {
            Value::ZERO
        };
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, record)
            .unwrap();
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(99)).unwrap();
        install_script(&mut s.world, &[(0x3000, (34 << 16) | 0x40)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_err());
        assert_eq!(s.world.actor(0).unwrap().sp, u32::from(!valid_pointer));
        assert_eq!(script_stores(&run).len(), usize::from(valid_pointer));
        if valid_pointer {
            assert_eq!(script_stores(&run)[0].1, 0x43FD8);
        }
        assert_terminal_retry_preserves_owners(&mut s, &run);
    }
    let exe = fixture().exe;
    for (pc, word) in [
        (0x7B65C, 0x41960),
        (0x41960, 0x8E02001C),
        (0x41964, 0x08010709),
        (0x41968, 0x24420020),
    ] {
        assert_eq!(
            u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn op3b_writes_selected_global_subject_with_full_word_and_pair_prefix() {
    for (property, offset, pair_pc) in [(5, 0x28, None), (26, 0xA4, Some(0x41944))] {
        for value in [0, 0xFFFFFFFF, 0xABCDEF01] {
            let mut s = setup(fixture());
            let target = add_actor(&mut s.world, SECOND_OBJECT);
            s.world.guest.objects[SECOND_OBJECT] = 0x19FC24;
            s.world.actor_mut(target).unwrap().obj = Block::unknown(0x16C, "selected store target");
            s.world.engine.object_7dcb0 = Some(SECOND_OBJECT);
            s.world.engine.pair_request = 0;
            s.world.actor_mut(0).unwrap().sp = 1;
            s.world.set_local(0, 0, Value::Int(value as i32)).unwrap();
            let caller = s.world.actor(0).unwrap().obj.u32(offset).unwrap();
            install_script(
                &mut s.world,
                &[(0x3000, (property << 16) | 0x3B), (0x3004, 0xB3)],
            );
            let run = s.execution.run(&mut s.world, &mut s.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            assert_eq!(s.world.actor(target).unwrap().obj.u32(offset), Ok(value));
            assert_eq!(s.world.actor(0).unwrap().obj.u32(offset), Ok(caller));
            assert_eq!(s.world.actor(0).unwrap().sp, 0);
            assert_eq!(s.world.engine.pair_request, u32::from(pair_pc.is_some()));
            let mut expected = vec![(0x3000, 0x4334C, FIRST_OBJECT_GUEST + 4, 4, 0x188630)];
            if let Some(pc) = pair_pc {
                expected.push((0x3000, pc, 0x7E530, 4, 1));
            }
            expected.push((0x3000, 0x4335C, 0x19FC24 + offset, 4, value));
            assert_eq!(script_stores(&run), expected);
        }
    }
    let exe = fixture().exe;
    for (pc, word) in [
        (0x708A0, 0x4332C),
        (0x43330, 0x00A03021),
        (0x43344, 0x8CA5DCB0),
        (0x4334C, 0xAC820004),
        (0x43350, 0x8C70FFFC),
        (0x43354, 0x0C010626),
        (0x43358, 0),
        (0x4335C, 0xAC500000),
        (0x7B5E8, 0x418F4),
        (0x418F8, 0x26020028),
    ] {
        assert_eq!(
            u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn op3b_retains_pop_before_null_unported_or_unsupported_property_and_forbids_retry() {
    for (subject, property) in [
        (None, 5),
        (Some(SECOND_OBJECT), 5),
        (Some(FIRST_OBJECT), -1),
    ] {
        let mut s = setup(fixture());
        s.world.engine.object_7dcb0 = subject;
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(-1234567)).unwrap();
        install_script(&mut s.world, &[(0x3000, ((property as u32) << 16) | 0x3B)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_err());
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(s.world.local(0, 0), Ok(Value::Int(-1234567)));
        assert_eq!(
            script_stores(&run),
            [(0x3000, 0x4334C, FIRST_OBJECT_GUEST + 4, 4, 0x188630)]
        );
        assert_terminal_retry_preserves_owners(&mut s, &run);
    }
}

#[test]
fn op89_clears_only_two_source_bits_in_return_delay_store() {
    for flags in [0, 0x04000040, u32::MAX, 0xABCDEF01] {
        let mut setup = setup(fixture());
        install_script(&mut setup.world, &[(0x3000, 0x89), (0x3004, 0xB3)]);
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x9C, flags)
            .unwrap();
        let input = flags & !0x12;
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x9C, input)
            .unwrap();
        struct Watch(Vec<hp2_potter_actors::effect_nodes::Store>);
        impl vm::Observer for Watch {
            fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
            fn store(&mut self, _: usize, _: Site, store: hp2_potter_actors::effect_nodes::Store) {
                self.0.push(store);
            }
        }
        let mut watch = Watch(Vec::new());
        vm::run(&mut setup.world, 0, &mut watch).unwrap();
        assert_eq!(
            watch.0,
            [hp2_potter_actors::effect_nodes::Store {
                pc: 0x3E868,
                address: FIRST_OBJECT_GUEST + 0x9C,
                width: 4,
                value: input & 0xFBFFFFBF,
            }]
        );
        assert_eq!(
            setup.world.actor(0).unwrap().obj.u32(0x9C),
            Ok((input & 0xFBFFFFBF) | 6)
        );
    }
    let f = fixture();
    for (pc, word) in [
        (0x7018C, 0x3E84C),
        (0x3E84C, 0x3C05FBFF),
        (0x3E850, 0x34A5FFFF),
        (0x3E858, 0x2403FFBF),
        (0x3E85C, 0x00431024),
        (0x3E860, 0x00451024),
        (0x3E868, 0xAC82009C),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn property47_address_writes_actual_parameter_word_not_subject_e8() {
    let mut setup = setup(fixture());
    let target = add_actor(&mut setup.world, SECOND_OBJECT);
    setup.world.player = SECOND_OBJECT;
    setup.world.guest.objects[SECOND_OBJECT] = 0x19FC24;
    let parameter = setup.world.local_ptr(0, 4).unwrap();
    setup
        .world
        .actor_mut(target)
        .unwrap()
        .obj
        .set_value(0xE4, Value::Ptr(parameter))
        .unwrap();
    setup
        .world
        .actor_mut(target)
        .unwrap()
        .obj
        .set_u32(0xE8, 0xAABBCCDD)
        .unwrap();
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup.world.set_local(0, 0, Value::Int(-7654321)).unwrap();
    install_script(
        &mut setup.world,
        &[(0x3000, (47 << 16) | 0x37), (0x3004, 0xB3)],
    );
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(setup.world.load(parameter), Ok(Value::Int(-7654321)));
    assert_eq!(
        setup.world.actor(target).unwrap().obj.u32(0xE8),
        Ok(0xAABBCCDD)
    );
    assert_eq!(
        script_stores(&run),
        [
            (0x3000, 0x43400, FIRST_OBJECT_GUEST + 4, 4, 0x188630),
            (
                0x3000,
                0x43410,
                setup.world.guest_address(parameter).unwrap(),
                4,
                (-7654321i32) as u32
            )
        ]
    );
    for (pc, word) in [
        (0x7B690, 0x4199C),
        (0x4199C, 0x8E0200E4),
        (0x419A0, 0x08010709),
        (0x419A4, 0),
    ] {
        assert_eq!(
            u32::from_le_bytes(setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn op28_gets_actual_global_subject_and_keeps_stack_on_null_or_missing_value() {
    for ported in [false, true] {
        let mut setup = setup(fixture());
        let mut block = Block::unknown(0x16C, "global getter subject");
        block.set_u32(0x34, 0xFFF01234).unwrap();
        if ported {
            let subject = add_actor(&mut setup.world, SECOND_OBJECT);
            setup.world.actor_mut(subject).unwrap().obj = block;
        } else {
            setup.world.objects[SECOND_OBJECT] = ObjectEntry::Static(block);
        }
        setup.world.actor_mut(0).unwrap().sp = 0;
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x34, 123)
            .unwrap();
        setup.world.engine.object_7dcb0 = Some(SECOND_OBJECT);
        install_script(
            &mut setup.world,
            &[(0x3000, (1 << 16) | 0x28), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.actor(0).unwrap().sp, 1);
        assert_eq!(
            setup.world.local(0, 0),
            Ok(Value::Int(0xFFF01234u32 as i32))
        );
        assert_eq!(setup.world.engine.object_7dcb0, Some(SECOND_OBJECT));
        for (pc, word) in [
            (0x70854, 0x43370),
            (0x43370, 0x00A03021),
            (0x43378, 0x8CA5DCB0),
            (0x43384, 0x0C01070D),
            (0x43388, 0),
            (0x41C84, 0x8E030034),
        ] {
            assert_eq!(
                u32::from_le_bytes(setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
                word,
                "{pc:X}"
            );
        }
    }
    for subject in [None, Some(SECOND_OBJECT)] {
        let mut setup = setup(fixture());
        setup.world.engine.object_7dcb0 = subject;
        setup.world.objects[SECOND_OBJECT] =
            ObjectEntry::Static(Block::unknown(0x16C, "missing global position"));
        setup.world.actor_mut(0).unwrap().sp = 0;
        setup.world.set_local(0, 0, Value::Int(123456)).unwrap();
        install_script(&mut setup.world, &[(0x3000, (1 << 16) | 0x28)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert!(run.outcome.is_err());
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        assert_eq!(setup.world.local(0, 0), Ok(Value::Int(123456)));
        assert!(script_stores(&run).is_empty());
        assert_terminal_retry_preserves_owners(&mut setup, &run);
    }
}

#[test]
fn property27_reads_same_subject_field_as_address_arm() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    setup
        .world
        .actor_mut(subject)
        .unwrap()
        .obj
        .set_value(0x160, Value::Ptr(Ptr::Object(FIRST_OBJECT)))
        .unwrap();
    hp2_potter_actors::props::push_property(
        &mut setup.world,
        0,
        hp2_potter_actors::props::Subject::Object(SECOND_OBJECT),
        27,
    )
    .unwrap();
    assert_eq!(
        setup.world.local(0, 0),
        Ok(Value::Ptr(Ptr::Object(FIRST_OBJECT)))
    );
    let fixture = fixture();
    for (pc, word) in [
        (0x7B90C, 0x41E64u32),
        (0x41E68, 0x8E030160),
        (0x41E70, 0xAC430000),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn op29_addresses_selected_global_subject_and_pair_side_effects() {
    for (property, offset, request) in [(5, 0x28, None), (26, 0xA4, Some(0x41944))] {
        let mut setup = setup(fixture());
        let target = add_actor(&mut setup.world, SECOND_OBJECT);
        setup.world.actor_mut(0).unwrap().sp = 0;
        setup.world.engine.object_7dcb0 = Some(SECOND_OBJECT);
        setup.world.engine.pair_request = 0;
        install_script(
            &mut setup.world,
            &[(0x3000, (property << 16) | 0x29), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        let pointer = Ptr::Field {
            actor: target,
            offset,
        };
        assert_eq!(setup.world.local(0, 0), Ok(Value::Ptr(pointer)));
        let mut expected = Vec::new();
        if let Some(pc) = request {
            expected.push((0x3000, pc, 0x7E530, 4, 1));
        }
        expected.extend([
            (
                0x3000,
                0x433C4,
                0x188630,
                4,
                setup.world.guest_address(pointer).unwrap(),
            ),
            (0x3000, 0x433CC, FIRST_OBJECT_GUEST + 4, 4, 0x188634),
        ]);
        assert_eq!(script_stores(&run), expected);
        assert_eq!(
            setup.world.engine.pair_request,
            u32::from(request.is_some())
        );
        for (pc, word) in [
            (0x70858, 0x4339C),
            (0x433AC, 0x8CA5DCB0),
            (0x433B4, 0x0C010626),
            (0x433B8, 0x00808021),
            (0x433C4, 0xAC620000),
            (0x433CC, 0xAE030004),
        ] {
            assert_eq!(
                u32::from_le_bytes(setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
                word,
                "{pc:X}"
            );
        }
    }
    let mut setup = setup(fixture());
    setup.world.engine.object_7dcb0 = None;
    setup.world.actor_mut(0).unwrap().sp = 0;
    install_script(&mut setup.world, &[(0x3000, (5 << 16) | 0x29)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert!(script_stores(&run).is_empty());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    assert_terminal_retry_preserves_owners(&mut setup, &run);
}

fn animation_seek_setup(frame: u32, count: u32, operand: u32, callback: u32) -> Setup {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup
        .world
        .set_local(0, 0, Value::Int(operand as i32))
        .unwrap();
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_u32(0x13C, frame)
        .unwrap();
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x138, Value::Ptr(Ptr::Dpsx(0x1000)))
        .unwrap();
    setup.world.dpsx_state.insert(0x1008, count);
    setup.world.dpsx_state.insert(0x1010, callback);
    install_script(&mut setup.world, &[(0x3000, 0x52), (0x3004, 0xB3)]);
    setup
}

#[test]
fn animation52_visits_intermediate_frames_wraps_and_uses_signed_clamp() {
    for (frame, count, operand, expected) in [
        (
            2,
            4,
            0x1000,
            vec![(0x40AE0, 3), (0x40AE0, 4), (0x40AF4, 0), (0x40AE0, 1)],
        ),
        (1, 4, 0x9000, vec![(0x40AE0, 2), (0x40AE0, 3)]),
        (2, 4, u32::MAX, vec![(0x40AE0, 3)]),
        (u32::MAX - 1, 0, 0, vec![(0x40AE0, u32::MAX)]),
    ] {
        let mut setup = animation_seek_setup(frame, count, operand, 0);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        let stores = script_stores(&run);
        assert_eq!(
            stores[0],
            (0x3000, 0x40AA4, FIRST_OBJECT_GUEST + 4, 4, 0x188630)
        );
        assert_eq!(
            stores[1..]
                .iter()
                .map(|store| (store.1, store.4))
                .collect::<Vec<_>>(),
            expected
        );
        assert!(
            stores[1..]
                .iter()
                .all(|store| store.2 == FIRST_OBJECT_GUEST + 0x13C && store.3 == 4)
        );
    }
    let fixture = fixture();
    for (pc, word) in [
        (0x700B0, 0x40A84u32),
        (0x40AA4, 0xAE030004),
        (0x40AB8, 0x00028B02),
        (0x40AC8, 0x0071102A),
        (0x40AE0, 0xAE02013C),
        (0x40AF4, 0xAE00013C),
        (0x40B18, 0x0C008D7E),
        (0x40B2C, 0x24420001),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn animation52_null_skips_frame_reads_but_callback_failure_keeps_frame_store() {
    let mut null = animation_seek_setup(0, 4, 0x1000, 1);
    null.world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x138, Value::ZERO)
        .unwrap();
    let run = null.execution.run(&mut null.world, &mut null.level);
    assert!(run.outcome.is_ok());
    assert_eq!(script_stores(&run).len(), 1);
    let mut callback = animation_seek_setup(0, 4, 0x2000, 1);
    let run = callback
        .execution
        .run(&mut callback.world, &mut callback.level);
    assert!(
        matches!(&run.outcome, Err(ActorError::Unsupported { what, .. }) if what.contains("callback235F8"))
    );
    assert_eq!(callback.world.actor(0).unwrap().sp, 0);
    assert_eq!(callback.world.actor(0).unwrap().obj.u32(0x13C), Ok(1));
    assert_eq!(
        script_stores(&run)
            .iter()
            .map(|store| store.1)
            .collect::<Vec<_>>(),
        [0x40AA4, 0x40AE0]
    );
    assert_terminal_retry_preserves_owners(&mut callback, &run);
}

fn rectangle_setup(fallback: bool, player: [i32; 2]) -> Setup {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
        .unwrap();
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(
            0x14,
            if fallback {
                Value::Ptr(Ptr::Dpsx(0x1100))
            } else {
                Value::Ptr(Ptr::Object(usize::MAX))
            },
        )
        .unwrap();
    setup
        .world
        .relocations
        .insert(0x1000, if fallback { None } else { Some(0x1100) });
    for (offset, value) in [(0x1010, 10i32), (0x1018, -20), (0x1110, -10), (0x1118, 20)] {
        setup.world.dpsx_state.insert(offset, value as u32);
    }
    setup.world.player = FIRST_OBJECT;
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_u32(0x34, player[0] as u32)
        .unwrap();
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_u32(0x3C, player[1] as u32)
        .unwrap();
    install_script(&mut setup.world, &[(0x3000, 0x1BB), (0x3004, 0xB3)]);
    setup
}

#[test]
fn rectangle1bb_uses_signed_inclusive_bounds_and_conditional_fallback() {
    for fallback in [false, true] {
        for (position, expected) in [
            ([-10, -20], 1),
            ([10, 20], 1),
            ([0, 0], 1),
            ([-11, 0], 0),
            ([11, 0], 0),
            ([0, -21], 0),
            ([0, 21], 0),
            ([i32::MIN, i32::MAX], 0),
        ] {
            let mut setup = rectangle_setup(fallback, position);
            let run = setup.execution.run(&mut setup.world, &mut setup.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            assert_eq!(setup.world.actor(0).unwrap().sp, 1);
            assert_eq!(setup.world.local(0, 0), Ok(Value::Int(expected)));
            assert_eq!(
                script_stores(&run),
                [
                    (0x3000, 0x3FC74, FIRST_OBJECT_GUEST + 4, 4, 0x188634),
                    (0x3000, 0x3FCA0, 0x188630, 4, expected as u32),
                ]
            );
        }
    }
    let fixture = fixture();
    for (pc, word) in [
        (0x70654, 0x3FC08u32),
        (0x3FC18, 0x14600002),
        (0x3FC20, 0x8C830014),
        (0x3FC34, 0x00C5102A),
        (0x3FC48, 0x0107102A),
        (0x3FC74, 0xAC820004),
        (0x3FC98, 0x384B0001),
        (0x3FCA0, 0xAD4B0000),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn rectangle1bb_preserves_incremented_sp_on_result_store_failure() {
    let mut setup = rectangle_setup(false, [0, 0]);
    let end = setup.world.heap.len_bytes() as u32;
    setup.world.actor_mut(0).unwrap().frame = end;
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 1);
    assert_eq!(
        script_stores(&run),
        [(
            0x3000,
            0x3FC74,
            FIRST_OBJECT_GUEST + 4,
            4,
            setup
                .world
                .guest
                .heap_base
                .wrapping_add(end)
                .wrapping_add(4)
        )]
    );
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.fetches.is_empty());
}

#[test]
fn property37_reads_subject_creation_y_without_scaling() {
    use hp2_potter_actors::props::{Subject, push_property};
    let fixture = fixture();
    for (pc, word) in [
        (0x7B934, 0x41F5Cu32),
        (0x41F5C, 0x8E02001C),
        (0x41F64, 0x8C420014),
        (0x41F6C, 0xAC620000),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
    let mut setup = setup(fixture);
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    setup
        .world
        .actor_mut(subject)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
        .unwrap();
    setup.world.dpsx_state.insert(0x1014, 0xDEADBEEF);
    setup.world.actor_mut(0).unwrap().sp = 0;
    push_property(&mut setup.world, 0, Subject::Object(SECOND_OBJECT), 37).unwrap();
    assert_eq!(setup.world.actor(0).unwrap().sp, 1);
    assert_eq!(
        setup.world.local(0, 0),
        Ok(Value::Int(0xDEADBEEFu32 as i32))
    );
    setup
        .world
        .actor_mut(subject)
        .unwrap()
        .obj
        .set_value(0x1C, Value::ZERO)
        .unwrap();
    assert!(push_property(&mut setup.world, 0, Subject::Actor(subject), 37).is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 1);
}

#[test]
fn c7_source_words_match_original_binary() {
    let fixture = fixture();
    let word = |pc| u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
    assert_eq!(word(0x0007_0284), 0x0004_123C, "C7 dispatch target");
    for (pc, expected) in [
        (0x0004_123C, 0x3C01_0008),
        (0x0004_1240, 0xAC24_DCB4),
        (0x0004_1244, 0x03E0_0008),
        (0x0004_1248, 0x0000_0000),
    ] {
        assert_eq!(word(pc), expected, "raw instruction at {pc:#x}");
    }
}

#[test]
fn b4_source_words_match_original_binary() {
    let fixture = fixture();
    let word = |pc| u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
    assert_eq!(word(0x0007_0238), 0x0004_129C, "B4 dispatch target");
    for (pc, expected) in [
        (0x0004_129C, 0x8C82_009C),
        (0x0004_12A0, 0x3C01_0008),
        (0x0004_12A4, 0xAC24_DCA0),
        (0x0004_12A8, 0x3442_0800),
        (0x0004_12AC, 0x03E0_0008),
        (0x0004_12B0, 0xAC82_009C),
    ] {
        assert_eq!(word(pc), expected, "raw instruction at {pc:#x}");
    }
}

#[test]
fn op31_source_words_match_original_binary() {
    let fixture = fixture();
    let word = |pc| u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
    assert_eq!(word(0x0007_0878), 0x0003_D964, "31 dispatch target");
    for (pc, expected) in [
        (0x0003_D964, 0x10A0_0006),
        (0x0003_D968, 0x2403_FFFD),
        (0x0003_D96C, 0x8C82_00A0),
        (0x0003_D974, 0x3442_0002),
        (0x0003_D978, 0x03E0_0008),
        (0x0003_D97C, 0xAC82_00A0),
        (0x0003_D980, 0x8C82_00A0),
        (0x0003_D988, 0x0043_1024),
        (0x0003_D98C, 0x03E0_0008),
        (0x0003_D990, 0xAC82_00A0),
    ] {
        assert_eq!(word(pc), expected, "raw instruction at {pc:#x}");
    }
}

#[test]
fn op1d4_source_words_match_original_binary() {
    let fixture = fixture();
    let word = |pc| u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
    assert_eq!(word(0x0007_06B8), 0x0004_6EE0, "1D4 dispatch target");
    for (pc, expected) in [
        (0x0004_6EF4, 0x8E23_0004),
        (0x0004_6EFC, 0x2462_FFFC),
        (0x0004_6F00, 0xAE22_0004),
        (0x0004_6F04, 0x8C70_FFFC),
        (0x0004_6F08, 0x0C00_E504),
        (0x0004_6F0C, 0x0010_8302),
        (0x0004_6F10, 0x8E22_0144),
        (0x0004_6F18, 0xAC40_000C),
        (0x0004_6F1C, 0x2E02_0020),
        (0x0004_6F20, 0x1040_000B),
        (0x0004_6F28, 0x2405_0001),
        (0x0004_6F2C, 0x8E24_0144),
        (0x0004_6F30, 0x0205_1804),
        (0x0004_6F34, 0x8C82_000C),
        (0x0004_6F38, 0x2610_0001),
        (0x0004_6F3C, 0x0043_1025),
        (0x0004_6F40, 0xAC82_000C),
        (0x0004_6F44, 0x2E02_0020),
        (0x0004_6F48, 0x1440_FFF8),
        (0x0004_6F50, 0x8FBF_0018),
        (0x0004_6F5C, 0x03E0_0008),
        (0x0004_6F60, 0x27BD_0020),
    ] {
        assert_eq!(word(pc), expected, "raw instruction at {pc:#x}");
    }
}

#[test]
fn scale55_reads_a_full_word_and_broadcasts_only_the_low_half_in_source_order() {
    let mut setup = setup(fixture());
    install_script(&mut setup.world, &[(0x3000, 0x55), (0x3004, 0xB3)]);
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup
        .world
        .set_local(0, 0, Value::Int(0xABCD9876u32 as i32))
        .unwrap();
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    let stores = script_stores(&run);
    assert_eq!(
        stores.iter().map(|s| (s.1, s.3, s.4)).collect::<Vec<_>>(),
        [
            (
                0x41138,
                4,
                setup.world.guest.heap_base + setup.world.actor(0).unwrap().frame
            ),
            (0x41144, 2, 0x9876),
            (0x41148, 2, 0x9876),
            (0x41150, 2, 0x9876)
        ]
    );
    for offset in [0xD0, 0xD2, 0xD4] {
        assert_eq!(
            setup.world.actor(0).unwrap().obj.u16(offset).unwrap(),
            0x9876
        );
    }
    let f = fixture();
    for (pc, word) in [
        (0x41138, 0xAC820004u32),
        (0x4113C, 0x8C62FFFC),
        (0x41144, 0xA48200D4),
        (0x41148, 0xA48200D2),
        (0x41150, 0xA48200D0),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn scale55_invalid_word_preserves_the_pop_and_has_no_scale_writes_or_retry() {
    let mut setup = setup(fixture());
    install_script(&mut setup.world, &[(0x3000, 0x55), (0x3004, 0xB3)]);
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup
        .world
        .set_local(0, 0, Value::Ptr(Ptr::Object(usize::MAX)))
        .unwrap();
    let before = setup.world.actor(0).unwrap().obj.clone();
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    assert_eq!(
        script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
        [0x41138]
    );
    for offset in [0xD0, 0xD2, 0xD4] {
        assert_eq!(
            setup.world.actor(0).unwrap().obj.u16(offset),
            before.u16(offset)
        );
    }
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.events.is_empty());
}

#[test]
fn inline_skip_classifies_boundaries_and_never_executes_skipped_opcodes() {
    let mut setup = setup(fixture());
    let ops = [
        0, 0x1C, 0x1D, 0x43, 0x44, 0x45, 0x46, 0xE1, 0xE2, 0xE3, 0xFFFF,
    ];
    let mut words = vec![(0x3000, 0xABCD0002), (0x3004, ops.len() as u32)];
    let mut pc = 0x3008;
    let mut expected = vec![(0x43E70, pc)];
    for op in ops {
        words.push((pc, 0xABCD0000 | op));
        pc += 4;
        expected.push((0x43EA0, pc));
        if matches!(op, 0x45 | 0xE2) {
            words.push((pc, 0xFFFF_FFFF));
            pc += 4;
            expected.push((0x43ED0, pc));
        }
    }
    words.push((pc, 0xB3));
    install_script(&mut setup.world, &words);
    let sp = setup.world.actor(0).unwrap().sp;
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: pc + 4 }));
    assert_eq!(
        run.fetches.iter().map(|f| f.pc).collect::<Vec<_>>(),
        [0x3000, pc]
    );
    assert_eq!(setup.world.actor(0).unwrap().sp, sp);
    assert_eq!(
        script_stores(&run)
            .iter()
            .map(|s| (s.1, s.4.wrapping_sub(setup.world.guest.dpsx_base)))
            .collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn single_axis_scale_uses_full_guest_word_and_only_selected_halfword() {
    for (opcode, pop_pc, store_pc, offset) in [
        (0x56, 0x41160, 0x4116C, 0xD0),
        (0x57, 0x4117C, 0x41188, 0xD2),
        (0x58, 0x41198, 0x411A4, 0xD4),
    ] {
        for operand in [
            Value::Int(0xABCD9876u32 as i32),
            Value::Ptr(Ptr::Object(FIRST_OBJECT)),
        ] {
            let mut setup = setup(fixture());
            let expected = setup.world.guest_word(operand).unwrap() & 0xFFFF;
            setup.world.actor_mut(0).unwrap().sp = 1;
            setup.world.set_local(0, 0, operand).unwrap();
            install_script(&mut setup.world, &[(0x3000, opcode), (0x3004, 0xB3)]);
            let before = setup.world.actor(0).unwrap().obj.clone();
            let run = setup.execution.run(&mut setup.world, &mut setup.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            assert_eq!(
                script_stores(&run),
                [
                    (0x3000, pop_pc, FIRST_OBJECT_GUEST + 4, 4, 0x188630),
                    (0x3000, store_pc, FIRST_OBJECT_GUEST + offset, 2, expected),
                ]
            );
            for axis in [0xD0, 0xD2, 0xD4] {
                assert_eq!(
                    setup.world.actor(0).unwrap().obj.u16(axis),
                    if axis == offset {
                        Ok(expected as u16)
                    } else {
                        before.u16(axis)
                    }
                );
            }
            assert_eq!(setup.world.actor(0).unwrap().sp, 0);
            let fixture = fixture();
            assert_eq!(
                u32::from_le_bytes(fixture.exe.bytes_at(pop_pc, 4).unwrap().try_into().unwrap()),
                0xAC820004
            );
            assert_eq!(
                u32::from_le_bytes(
                    fixture
                        .exe
                        .bytes_at(store_pc, 4)
                        .unwrap()
                        .try_into()
                        .unwrap()
                ),
                0xA4820000 | offset
            );
        }
    }
}

#[test]
fn scale_word_read_underflow_keeps_wrapping_sp_store() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    setup.world.actor_mut(0).unwrap().frame = 0;
    install_script(&mut setup.world, &[(0x3000, 0x56), (0x3004, 0xB3)]);
    let before = setup.world.actor(0).unwrap().obj.u16(0xD0);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, u32::MAX);
    assert_eq!(setup.world.actor(0).unwrap().obj.u16(0xD0), before);
    assert_eq!(
        script_stores(&run),
        [(
            0x3000,
            0x41160,
            FIRST_OBJECT_GUEST + 4,
            4,
            setup.world.guest.heap_base.wrapping_sub(4)
        )]
    );
    let retry = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(retry.outcome, run.outcome);
    assert!(retry.fetches.is_empty());
    assert!(retry.events.is_empty());
}

#[test]
fn inline_skip_count_zero_and_truncated_prefix_keep_only_actual_source_stores() {
    for count in [0u32, 2] {
        let mut setup = setup(fixture());
        setup.world.dpsx.truncate(0x300C);
        setup.world.dpsx[0x3000..0x3004].copy_from_slice(&2u32.to_le_bytes());
        setup.world.dpsx[0x3004..0x3008].copy_from_slice(&count.to_le_bytes());
        setup.world.dpsx[0x3008..0x300C]
            .copy_from_slice(&(if count == 0 { 0xB3u32 } else { 0xE2 }).to_le_bytes());
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
            .unwrap();
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        if count == 0 {
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x300C }));
        } else {
            assert!(run.outcome.is_err());
            assert_eq!(
                setup.world.actor(0).unwrap().obj.value(0).unwrap(),
                Value::Ptr(Ptr::Dpsx(0x3010))
            );
        }
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            if count == 0 {
                vec![0x43E70]
            } else {
                vec![0x43E70, 0x43EA0, 0x43ED0]
            }
        );
    }
    let f = fixture();
    for (pc, expected) in [
        (0x43E70, 0xAC820000u32),
        (0x43E94, 0x3042FFFF),
        (0x43E98, 0x24430101),
        (0x43EA0, 0xAC850000),
        (0x43EC0, 0x10690003),
        (0x43EC8, 0x14680002),
        (0x43ED0, 0xAC820000),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected
        );
    }
}

#[test]
fn descriptor_angles_mask_shift_preserve_neighbors_and_expose_same_property() {
    for (op, offset, pop_pc, store_pc, property) in [
        (0x17Au32, 8u32, 0x3EE54, 0x3EE6C, 39),
        (0x17B, 10, 0x3EE7C, 0x3EE94, 40),
        (0x17C, 12, 0x3EEA4, 0x3EEBC, 41),
    ] {
        for operand in [0u32, 0x1234_5678, u32::MAX, 0x8000_0000] {
            let mut setup = setup(fixture());
            setup.world.actor_mut(0).unwrap().sp = 1;
            setup
                .world
                .actor_mut(0)
                .unwrap()
                .obj
                .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
                .unwrap();
            setup
                .world
                .set_local(0, 0, Value::Int(operand as i32))
                .unwrap();
            setup
                .world
                .store(
                    Ptr::Dpsx((0x1000 + offset) & !3),
                    Value::Int(0xA55A_5AA5u32 as i32),
                )
                .unwrap();
            install_script(&mut setup.world, &[(0x3000, op), (0x3004, 0xB3)]);
            let run = setup.execution.run(&mut setup.world, &mut setup.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            let expected = (operand >> 12) & 0xFFF;
            let shift = (offset & 2) * 8;
            assert_eq!(
                setup.world.dpsx_u32((0x1000 + offset) & !3).unwrap(),
                (0xA55A_5AA5 & !(0xFFFF << shift)) | (expected << shift)
            );
            let stores = script_stores(&run);
            assert_eq!(
                stores.iter().map(|row| row.1).collect::<Vec<_>>(),
                [pop_pc, store_pc]
            );
            assert_eq!(
                (stores[1].2, stores[1].3, stores[1].4),
                (setup.world.guest.dpsx_base + 0x1000 + offset, 2, expected)
            );
            hp2_potter_actors::props::push_property(
                &mut setup.world,
                0,
                hp2_potter_actors::props::Subject::Object(FIRST_OBJECT),
                property,
            )
            .unwrap();
            assert_eq!(
                setup.world.local(0, 0),
                Ok(Value::Int((expected << 12) as i32))
            );
        }
    }
    let fixture = fixture();
    for (pc, word) in [
        (0x70550, 0x3EE48u32),
        (0x70554, 0x3EE70),
        (0x70558, 0x3EE98),
        (0x3EE54, 0xAC820004),
        (0x3EE7C, 0xAC820004),
        (0x3EEA4, 0xAC820004),
        (0x3EE60, 0x00021303),
        (0x3EE88, 0x00021303),
        (0x3EEB0, 0x00021303),
        (0x3EE64, 0x30420FFF),
        (0x3EE6C, 0xA4620008),
        (0x3EE94, 0xA462000A),
        (0x3EEBC, 0xA462000C),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn descriptor_angle_invalid_target_preserves_only_completed_pop() {
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 1;
    setup.world.set_local(0, 0, Value::Int(0x12345678)).unwrap();
    let end = setup.world.dpsx.len() as u32;
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(end)))
        .unwrap();
    let before = setup.world.dpsx_state.clone();
    install_script(&mut setup.world, &[(0x3000, 0x17B)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    assert_eq!(
        script_stores(&run)
            .iter()
            .map(|row| row.1)
            .collect::<Vec<_>>(),
        [0x3EE7C]
    );
    for (offset, word) in before {
        assert_eq!(setup.world.dpsx_state.get(&offset), Some(&word));
    }
    assert_terminal_retry_preserves_owners(&mut setup, &run);
}

#[test]
fn horizontal_moves_use_full_signed_products_and_wrapping_coordinates() {
    for (op, pcs) in [
        (0xDCu32, [0x41444, 0x41490, 0x414D8]),
        (0x115, [0x4161C, 0x4166C, 0x416B4]),
        (0x116, [0x416CC, 0x41720, 0x41768]),
    ] {
        for (angle, distance) in [
            (0i32, 4096i32),
            (0x400000, -8192),
            (0x246000, i32::MAX),
            (-0x137000, i32::MIN),
        ] {
            let mut setup = setup(fixture());
            setup.world.actor_mut(0).unwrap().sp = 1;
            setup.world.set_local(0, 0, Value::Int(distance)).unwrap();
            for (offset, value) in [(0x28, angle), (0x34, i32::MAX - 3), (0x3C, i32::MIN + 5)] {
                setup
                    .world
                    .actor_mut(0)
                    .unwrap()
                    .obj
                    .set_u32(offset, value as u32)
                    .unwrap();
            }
            let heading = angle >> 12;
            let (sx, sz) = if op == 0xDC {
                (
                    setup.world.tables.sin(heading),
                    setup.world.tables.cos(heading),
                )
            } else {
                (
                    setup.world.tables.sin(heading + 0x400),
                    setup.world.tables.sin(heading + 0x800),
                )
            };
            let d = if op == 0x115 {
                distance
            } else {
                distance.wrapping_neg()
            };
            let dx = ((i64::from(d) * i64::from(sx)) >> 12) as i32;
            let dz = ((i64::from(d) * i64::from(sz)) >> 12) as i32;
            install_script(&mut setup.world, &[(0x3000, op), (0x3004, 0xB3)]);
            let run = setup.execution.run(&mut setup.world, &mut setup.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            assert_eq!(
                setup.world.actor(0).unwrap().obj.i32(0x34),
                Ok((i32::MAX - 3).wrapping_add(dx))
            );
            assert_eq!(
                setup.world.actor(0).unwrap().obj.i32(0x3C),
                Ok((i32::MIN + 5).wrapping_add(dz))
            );
            assert_eq!(
                script_stores(&run)
                    .iter()
                    .map(|row| row.1)
                    .collect::<Vec<_>>(),
                pcs
            );
        }
    }
}

#[test]
fn creation_angle_properties_sign_extend_and_read_selected_subject() {
    let mut setup = setup(fixture());
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    setup
        .world
        .actor_mut(subject)
        .unwrap()
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x1000)))
        .unwrap();
    setup.world.actor_mut(0).unwrap().sp = 0;
    for (property, offset, value) in [(39, 8, i16::MIN), (40, 10, -1), (41, 12, i16::MAX)] {
        setup
            .world
            .store_dpsx_half(0x1000 + offset, value as u16)
            .unwrap();
        hp2_potter_actors::props::push_property(
            &mut setup.world,
            0,
            hp2_potter_actors::props::Subject::Object(SECOND_OBJECT),
            property,
        )
        .unwrap();
    }
    assert_eq!(
        setup.world.local(0, 0),
        Ok(Value::Int(i32::from(i16::MIN) << 12))
    );
    assert_eq!(setup.world.local(0, 1), Ok(Value::Int(-4096)));
    assert_eq!(
        setup.world.local(0, 2),
        Ok(Value::Int(i32::from(i16::MAX) << 12))
    );
}

#[test]
fn inline137_consumes_separate_word_and_only_toggles_its_flag() {
    for argument in [0u32, 1, 0x80000000] {
        let mut setup = setup(fixture());
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0xA0, 0xA5A5A5A5)
            .unwrap();
        let sp = setup.world.actor(0).unwrap().sp;
        install_script(
            &mut setup.world,
            &[(0x3000, 0x137), (0x3004, argument), (0x3008, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x300C }));
        assert_eq!(setup.world.actor(0).unwrap().sp, sp);
        assert_eq!(
            run.fetches.iter().map(|f| f.pc).collect::<Vec<_>>(),
            [0x3000, 0x3008]
        );
        let expected = if argument == 0 {
            0xA5A5A5A5 & !0x400000
        } else {
            0xA5A5A5A5 | 0x400000
        };
        assert_eq!(setup.world.actor(0).unwrap().obj.u32(0xA0), Ok(expected));
        assert_eq!(
            script_stores(&run)
                .iter()
                .map(|row| row.1)
                .collect::<Vec<_>>(),
            [0x4037C, if argument == 0 { 0x403A8 } else { 0x40390 }]
        );
    }
}

#[test]
fn camera_copy_preloads_each_group_and_keeps_completed_first_group_on_failure() {
    for missing in [None, Some(0x30), Some(0x40)] {
        let mut setup = setup(fixture());
        let source = add_actor(&mut setup.world, SECOND_OBJECT);
        setup.world.camera = SECOND_OBJECT;
        setup.world.actor_mut(source).unwrap().obj =
            Block::unknown(OBJECT_SIZE, "camera copy source");
        for offset in (0x24..=0x40).step_by(4) {
            if Some(offset) != missing {
                let value = if offset == 0x30 {
                    Value::Ptr(Ptr::Dpsx(0x1000))
                } else {
                    Value::Int(offset as i32)
                };
                setup
                    .world
                    .actor_mut(source)
                    .unwrap()
                    .obj
                    .set_value(offset, value)
                    .unwrap();
            }
        }
        let before = setup.world.actor(0).unwrap().obj.clone();
        install_script(&mut setup.world, &[(0x3000, 0x1AB), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        let count = match missing {
            None => 8,
            Some(0x30) => 0,
            _ => 4,
        };
        assert_eq!(script_stores(&run).len(), count);
        assert_eq!(run.outcome.is_ok(), missing.is_none());
        for (index, offset) in (0x24..=0x40).step_by(4).enumerate() {
            let expected = if index < count {
                setup.world.actor(source).unwrap().obj.value(offset)
            } else {
                before.value(offset)
            };
            assert_eq!(setup.world.actor(0).unwrap().obj.value(offset), expected);
        }
        assert_eq!(
            script_stores(&run)
                .iter()
                .map(|row| row.1)
                .collect::<Vec<_>>(),
            [
                0x455D8, 0x455DC, 0x455E0, 0x455E4, 0x455F8, 0x455FC, 0x45600, 0x45604
            ][..count]
        );
    }
}

#[test]
fn context136_uses_native_reset_owner_and_skips_inactive_or_negative_slot_services() {
    use hp2_potter_actors::props::{Subject, push_property};
    use hp2_potter_actors::ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT, UiContexts};
    let mut setup = setup(fixture());
    setup.world.actor_mut(0).unwrap().sp = 0;
    let mut contexts = UiContexts::unknown();
    contexts.reset_observed(|_| {}).unwrap();
    setup.world.engine.ui_contexts = Some(contexts);
    setup.world.engine.words.insert(SECOND_CONTEXT, 1); // A historical word cannot override native bytes.
    push_property(&mut setup.world, 0, Subject::Object(FIRST_OBJECT), 136).unwrap();
    assert_eq!(setup.world.pop(0), Ok(Value::ZERO));
    setup.world.engine.ui_contexts = None;
    for (second, first, slot_base) in [(0x80u32, 0, SECOND_CONTEXT), (0, 1, FIRST_CONTEXT)] {
        setup.world.engine.words.insert(SECOND_CONTEXT, second);
        setup.world.engine.words.insert(FIRST_CONTEXT, first);
        setup.world.engine.words.insert(slot_base + 0x5B4, u32::MAX);
        push_property(&mut setup.world, 0, Subject::Object(FIRST_OBJECT), 136).unwrap();
        assert_eq!(setup.world.pop(0), Ok(Value::Int(0x1000)));
        setup.world.engine.words.insert(slot_base + 0x5B4, 0);
        assert!(
            matches!(push_property(&mut setup.world,0,Subject::Object(FIRST_OBJECT),136),
            Err(ActorError::Unsupported{what,..}) if what.contains("58734"))
        );
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
    }
    setup.world.camera = SECOND_OBJECT;
    push_property(&mut setup.world, 0, Subject::Object(FIRST_OBJECT), 155).unwrap();
    assert_eq!(
        setup.world.pop(0),
        Ok(Value::Ptr(Ptr::Object(SECOND_OBJECT)))
    );
    let fixture = fixture();
    for (pc, word) in [
        (0x70444, 0x40368u32),
        (0x4037C, 0xAC820000),
        (0x40390, 0xAC8200A0),
        (0x403A8, 0xAC8200A0),
        (0x70614, 0x455BC),
        (0x455C0, 0x8C42DCAC),
        (0x7BB0C, 0x42CE0),
        (0x42CE8, 0x8C63DCAC),
        (0x7BAC0, 0x42998),
        (0x4299C, 0x8042EBCC),
        (0x429B8, 0x04400008),
        (0x429EC, 0x8042E558),
        (0x42A08, 0x04400008),
        (0x42A40, 0xAC400000),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn light_grid_global_comes_from_checked_resource_and_preserves_absent_branch() {
    use hp2_potter_actors::initial_loader_globals::write_dpsx_light_grid;
    let fixture = fixture();
    let mut engine = native_engine(&fixture);
    engine.words.insert(0x7DFDC, 0xDEAD_BEEF);
    let mut stores = Vec::new();
    let event = write_dpsx_light_grid(&mut engine, &fixture.parsed, 0xC6FE0, |s| stores.push(s))
        .unwrap()
        .unwrap();
    assert_eq!(
        (event.pc, event.address, event.width, event.value),
        (0x18804, 0x7DFDC, 4, 0x17C480)
    );
    assert_eq!(engine.word(0x7DFDC), Ok(0x17C480));
    assert_eq!(stores.len(), 1);
    let before = engine.clone();
    assert!(
        write_dpsx_light_grid(&mut engine, &fixture.parsed, u32::MAX, |s| stores.push(s)).is_err()
    );
    assert_eq!(engine, before);
    assert_eq!(stores.len(), 1);
    let mut absent = fixture.parsed.clone();
    absent.light_grid = None;
    assert_eq!(
        write_dpsx_light_grid(&mut engine, &absent, 0xC6FE0, |s| stores.push(s)),
        Ok(None)
    );
    assert_eq!(engine, before);
    assert_eq!(stores.len(), 1);
}

#[test]
fn counter135_and_c3_use_wrapping_accumulator_and_unsigned_maximum() {
    let fixture = fixture();
    for (before, operand, after, writes) in [
        (0, u32::MAX, 0xFFFFF, 2),
        (0x80000000, u32::MAX, 0x80000000, 1),
        (23, 23 << 12, 23, 1),
        (23, 24 << 12, 24, 2),
    ] {
        let mut setup = setup(super::fixture());
        setup.world.actor_mut(0).unwrap().sp = 1;
        setup
            .world
            .set_local(0, 0, Value::Int(operand as i32))
            .unwrap();
        setup.world.engine.words.insert(0x7DF90, before);
        install_script(&mut setup.world, &[(0x3000, 0xC3), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert!(run.outcome.is_ok());
        assert_eq!(setup.world.engine.word(0x7DF90), Ok(after));
        assert_eq!(script_stores(&run).len(), writes);
    }
    let mut setup = setup(super::fixture());
    setup.world.engine.accumulator = 0xFFFFFF80;
    install_script(&mut setup.world, &[(0x3000, 0x135), (0x3004, 0xB3)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_ok());
    assert_eq!(setup.world.engine.accumulator, 0x80);
    assert_eq!(script_stores(&run), [(0x3000, 0x4800C, 0x7F1C8, 4, 0x80)]);
    for (pc, word) in [
        (0x7043C, 0x47FF8u32),
        (0x48004, 0x24420100),
        (0x4800C, 0xAC22F1C8),
        (0x70270, 0x3EB48),
        (0x70274, 0x3EB0C),
        (0x3EB28, 0x00031B02),
        (0x3EB2C, 0x0043102B),
        (0x3EB68, 0x00052B03),
        (0x3EB6C, 0x00021303),
        (0x3EB74, 0xAC25DF80),
        (0x3EB7C, 0xAC22DF7C),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word
        );
    }
}

#[test]
fn counter_c2_keeps_two_pop_prefix_and_signed_operands() {
    for missing in [false, true] {
        let mut setup = setup(fixture());
        setup.world.actor_mut(0).unwrap().sp = 2;
        setup.world.set_local(0, 1, Value::Int(-0x1800)).unwrap();
        if missing {
            setup.world.heap =
                Block::unknown(setup.world.heap.len_bytes(), "missing lower operand");
            setup.world.set_local(0, 1, Value::Int(-0x1800)).unwrap();
        } else {
            setup.world.set_local(0, 0, Value::Int(i32::MIN)).unwrap();
        }
        install_script(&mut setup.world, &[(0x3000, 0xC2), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome.is_ok(), !missing);
        let stores = script_stores(&run);
        assert_eq!(
            stores.iter().map(|row| row.1).collect::<Vec<_>>(),
            [0x3EB54, 0x3EB60, 0x3EB74, 0x3EB7C][..if missing { 2 } else { 4 }]
        );
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        if !missing {
            assert_eq!(setup.world.engine.word(0x7DF80), Ok((-2i32) as u32));
            assert_eq!(setup.world.engine.word(0x7DF7C), Ok((-524288i32) as u32));
        } else {
            assert!(!setup.world.engine.words.contains_key(&0x7DF80));
        }
    }
}

#[test]
fn op11e_clears_only_color_override_byte_without_reading_or_popping() {
    for opcode in [0x11Eu32, 0xFFFF_011E] {
        let mut setup = setup(fixture());
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x158, 0xAABB_CCDD)
            .unwrap();
        setup.world.actor_mut(0).unwrap().sp = 0;
        install_script(&mut setup.world, &[(0x3000, opcode), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            setup.world.actor(0).unwrap().obj.u32(0x158).unwrap(),
            0x00BB_CCDD
        );
        assert_eq!(
            script_stores(&run),
            [(0x3000, 0x40FD8, FIRST_OBJECT_GUEST + 0x15B, 1, 0)]
        );
        for (address, word) in [
            (0x703E0, 0x40FD4u32),
            (0x40FD4, 0x03E00008),
            (0x40FD8, 0xA080015B),
        ] {
            assert_eq!(
                u32::from_le_bytes(
                    setup
                        .world
                        .exe
                        .bytes_at(address, 4)
                        .unwrap()
                        .try_into()
                        .unwrap()
                ),
                word
            );
        }
    }
}

#[test]
fn op164_recycles_same_world_records_and_preserves_stack_and_nonlinks() {
    use hp2_potter_actors::{
        effect_nodes::Nodes,
        effects::{Effects, Owner, Pool},
    };
    for opcode in [0x164, 0xFFFF0164] {
        let mut setup = setup(fixture());
        let mut effects = Effects::new(Pool::new(2), Nodes::fresh());
        effects.guest_base = 0x120000;
        effects.pool.active = Some(0);
        effects.pool.free = Some(1);
        effects.pool.records[0].next = None;
        effects.pool.records[0].prev = None;
        effects.pool.records[0].owner = Owner::Object(setup.world.actor(0).unwrap().object);
        effects.pool.records[0].life = 0x7F;
        effects.pool.records[1].next = None;
        effects.pool.records[1].prev = None;
        setup.world.effects = Some(effects);
        setup.world.actor_mut(0).unwrap().sp = 0;
        install_script(&mut setup.world, &[(0x3000, opcode), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        let fx = setup.world.effects.as_ref().unwrap();
        assert_eq!(fx.pool.active, None);
        assert_eq!(fx.pool.free, Some(0));
        assert_eq!(fx.pool.records[0].next, Some(1));
        assert_eq!(fx.pool.records[1].prev, Some(0));
        assert_eq!(fx.pool.records[0].life, 0x7F);
        assert_eq!(
            fx.pool.records[0].owner,
            Owner::Object(setup.world.actor(0).unwrap().object)
        );
        assert_eq!(
            script_stores(&run),
            [
                (0x3000, 0x55828, 0x7DA3C, 4, 0),
                (0x3000, 0x55858, 0x120004, 4, 0),
                (0x3000, 0x55860, 0x120000, 4, 0x120044),
                (0x3000, 0x55864, 0x120048, 4, 0x120000),
                (0x3000, 0x55868, 0x7DA40, 4, 0x120000),
            ]
        );
        let source = fixture();
        assert_eq!(
            u32::from_le_bytes(source.exe.bytes_at(0x704F8, 4).unwrap().try_into().unwrap()),
            0x557F8
        );
    }
}

#[test]
fn property131_store_shares_nullable_object_owner_and_keeps_failure_prefix() {
    use hp2_potter_actors::value::EngineWord;
    let fixture = fixture();
    for (pc, word) in [
        (0x7B7E0, 0x41AA8u32),
        (0x41AA8, 0x3C020008),
        (0x41AAC, 0x2442DCB0),
        (0x41AB0, 0x08010709),
        (0x41AB4, 0),
        (0x43FD8, 0xAE030004),
        (0x43FE4, 0xAC430000),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
    for value in [
        Value::ZERO,
        Value::Ptr(Ptr::Object(FIRST_OBJECT)),
        Value::Ptr(Ptr::Dpsx(0)),
    ] {
        let mut setup = setup(self::fixture());
        setup.world.engine.object_7dcb0 = Some(SECOND_OBJECT);
        setup.world.actor_mut(0).unwrap().sp = 1;
        setup.world.set_local(0, 0, value).unwrap();
        install_script(
            &mut setup.world,
            &[(0x3000, (131 << 16) | 0x40), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        let good = !matches!(value, Value::Ptr(Ptr::Dpsx(_)));
        assert_eq!(run.outcome.is_ok(), good, "{:?}", run.outcome);
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        let stores = script_stores(&run);
        assert_eq!(
            stores.iter().map(|row| row.1).collect::<Vec<_>>(),
            if good {
                vec![0x43FD8, 0x43FE4]
            } else {
                vec![0x43FD8]
            }
        );
        let expected = if good {
            value
        } else {
            Value::Ptr(Ptr::Object(SECOND_OBJECT))
        };
        assert_eq!(
            setup
                .world
                .load(Ptr::Engine(EngineWord::Object7DCB0))
                .unwrap(),
            expected
        );
        assert_eq!(
            setup.world.resolve(0x8007_DCB0).unwrap(),
            Ptr::Engine(EngineWord::Object7DCB0)
        );
        assert!(
            !setup.world.engine.words.contains_key(&0x7DCB0),
            "no scalar mirror"
        );
    }
}

#[test]
fn property108_reads_only_signed_subject_half_and_preserves_stack_on_missing() {
    use hp2_potter_actors::props::{Subject, push_property};
    let fixture = fixture();
    for (pc, word) in [
        (0x7BA50, 0x42754u32),
        (0x42754, 0x86020132),
        (0x42758, 0x8E230004),
        (0x4275C, 0x08010BEE),
        (0x42760, 0x00021300),
        (0x42FB8, 0xAC620000),
        (0x42FC0, 0xAE230004),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
    let mut setup = setup(fixture);
    let actor = add_actor(&mut setup.world, SECOND_OBJECT);
    for value in [i16::MIN, -1, 0, i16::MAX] {
        setup
            .world
            .actor_mut(actor)
            .unwrap()
            .obj
            .set_u16(0x132, value as u16)
            .unwrap();
        setup.world.actor_mut(0).unwrap().sp = 0;
        push_property(&mut setup.world, 0, Subject::Actor(actor), 108).unwrap();
        assert_eq!(
            setup.world.local(0, 0),
            Ok(Value::Int(i32::from(value) << 12))
        );
        assert_eq!(setup.world.actor(0).unwrap().sp, 1);
    }
    let mut record = Block::unknown(0x164, "partial property108 static subject");
    record.set_u16(0x132, 0x8000).unwrap();
    setup.world.objects[SECOND_OBJECT] = ObjectEntry::Static(record);
    setup.world.actor_mut(0).unwrap().sp = 0;
    push_property(&mut setup.world, 0, Subject::Object(SECOND_OBJECT), 108).unwrap();
    assert_eq!(setup.world.local(0, 0), Ok(Value::Int(-134217728)));
    setup.world.objects[SECOND_OBJECT] =
        ObjectEntry::Static(Block::unknown(0x164, "missing property108 half"));
    let previous = setup.world.local(0, 0);
    assert!(push_property(&mut setup.world, 0, Subject::Object(SECOND_OBJECT), 108).is_err());
    assert_eq!(setup.world.actor(0).unwrap().sp, 1);
    assert_eq!(setup.world.local(0, 0), previous);
}

#[test]
fn op25_uses_dc_subject_but_caller_stack_and_retains_address_side_effects() {
    for (property, offset, pair_pc) in [
        (28, 0x15C, None),
        (26, 0xA4, Some(0x41944)),
        (133, 0x164, Some(0x41AC0)),
    ] {
        let mut setup = setup(fixture());
        let subject = add_actor(&mut setup.world, SECOND_OBJECT);
        let target_sp = setup.world.actor(subject).unwrap().sp;
        setup.world.actor_mut(0).unwrap().sp = 0;
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0xDC, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
            .unwrap();
        install_script(
            &mut setup.world,
            &[(0x3000, (property << 16) | 0x25), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(setup.world.actor(0).unwrap().sp, 1);
        assert_eq!(setup.world.actor(subject).unwrap().sp, target_sp);
        let pointer = Ptr::Field {
            actor: subject,
            offset,
        };
        assert_eq!(setup.world.local(0, 0), Ok(Value::Ptr(pointer)));
        let mut expected = Vec::new();
        if let Some(pc) = pair_pc {
            expected.push((0x3000, pc, 0x7E530, 4, 1));
        }
        expected.extend([
            (
                0x3000,
                0x4325C,
                0x188630,
                4,
                setup.world.guest_address(pointer).unwrap(),
            ),
            (0x3000, 0x43264, FIRST_OBJECT_GUEST + 4, 4, 0x188634),
        ]);
        assert_eq!(script_stores(&run), expected);
        for (pc, word) in [
            (0x70848, 0x43234),
            (0x43248, 0x8E0500DC),
            (0x4324C, 0x0C010626),
            (0x4325C, 0xAC620000),
            (0x43264, 0xAE030004),
        ] {
            assert_eq!(
                u32::from_le_bytes(setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
                word
            );
        }
    }
    let mut setup = setup(fixture());
    let subject = add_actor(&mut setup.world, SECOND_OBJECT);
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0xDC, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
        .unwrap();
    setup.world.actor_mut(0).unwrap().sp = 0x100000;
    setup.world.engine.pair_request = 0;
    install_script(&mut setup.world, &[(0x3000, (26 << 16) | 0x25)]);
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(run.outcome.is_err());
    assert_eq!(setup.world.engine.pair_request, 1);
    assert_eq!(setup.world.actor(0).unwrap().sp, 0x100000);
    assert_eq!(script_stores(&run), [(0x3000, 0x41944, 0x7E530, 4, 1)]);
    assert_ne!(subject, 0);
    let again = setup.execution.run(&mut setup.world, &mut setup.level);
    assert!(again.outcome.is_err());
    assert!(again.fetches.is_empty());
    assert!(script_stores(&again).is_empty());
    assert_eq!(setup.world.actor(0).unwrap().sp, 0x100000);
    assert_eq!(setup.world.engine.pair_request, 1);
}

#[test]
fn op1c1_clears_only_requested_object_flags_and_retains_pop_on_invalid_target() {
    for ported in [false, true] {
        for flags in [0, 0x10080, u32::MAX, 0xABCDEF01] {
            let mut setup = setup(fixture());
            let target = if ported {
                add_actor(&mut setup.world, SECOND_OBJECT)
            } else {
                0
            };
            if ported {
                setup
                    .world
                    .actor_mut(target)
                    .unwrap()
                    .obj
                    .set_u32(0xA0, flags)
                    .unwrap();
            } else {
                let mut b = Block::unknown(0x16C, "selected static object");
                b.set_u32(0xA0, flags).unwrap();
                setup.world.objects[SECOND_OBJECT] = ObjectEntry::Static(b);
            }
            setup.world.actor_mut(0).unwrap().sp = 1;
            setup
                .world
                .set_local(0, 0, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
                .unwrap();
            install_script(&mut setup.world, &[(0x3000, 0x1C1), (0x3004, 0xB3)]);
            let run = setup.execution.run(&mut setup.world, &mut setup.level);
            assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
            assert_eq!(setup.world.actor(0).unwrap().sp, 0);
            assert_eq!(
                hp2_potter_actors::props::object_word(&setup.world, SECOND_OBJECT, 0xA0),
                Ok(Value::Int((flags & 0xFFFEFF7F) as i32))
            );
            assert_eq!(
                script_stores(&run),
                [
                    (0x3000, 0x4682C, FIRST_OBJECT_GUEST + 4, 4, 0x188630),
                    (
                        0x3000,
                        0x46848,
                        setup.world.guest.objects[SECOND_OBJECT] + 0xA0,
                        4,
                        flags & 0xFFFEFF7F
                    ),
                ]
            );
            for (pc, word) in [
                (0x7066C, 0x46820),
                (0x4682C, 0xAC820004),
                (0x46834, 0x3C03FFFE),
                (0x46838, 0x8C8200A0),
                (0x4683C, 0x3463FF7F),
                (0x46848, 0xAC8200A0),
            ] {
                assert_eq!(
                    u32::from_le_bytes(
                        setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()
                    ),
                    word
                );
            }
        }
    }
    for operand in [
        Value::ZERO,
        Value::Ptr(Ptr::Object(SECOND_OBJECT)),
        Value::Ptr(Ptr::Dpsx(0)),
    ] {
        let mut setup = setup(fixture());
        setup.world.objects[SECOND_OBJECT] =
            ObjectEntry::Static(Block::unknown(0x16C, "missing flags"));
        setup.world.actor_mut(0).unwrap().sp = 1;
        setup.world.set_local(0, 0, operand).unwrap();
        install_script(&mut setup.world, &[(0x3000, 0x1C1), (0x3004, 0xB3)]);
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert!(run.outcome.is_err());
        assert_eq!(setup.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            script_stores(&run),
            [(0x3000, 0x4682C, FIRST_OBJECT_GUEST + 4, 4, 0x188630)]
        );
        assert_terminal_retry_preserves_owners(&mut setup, &run);
    }
}

#[test]
fn property28_getter_reads_subject_pointer_and_writes_caller_stack() {
    for op in [0x07, 0x24] {
        let mut setup = setup(fixture());
        let subject = if op == 0x07 {
            0
        } else {
            add_actor(&mut setup.world, SECOND_OBJECT)
        };
        setup
            .world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0xDC, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
            .unwrap();
        setup
            .world
            .actor_mut(subject)
            .unwrap()
            .obj
            .set_value(0x15C, Value::Ptr(Ptr::Object(FIRST_OBJECT)))
            .unwrap();
        setup
            .world
            .actor_mut(subject)
            .unwrap()
            .obj
            .set_u32(0x160, 0xDEADBEEF)
            .unwrap();
        setup.world.actor_mut(0).unwrap().sp = 0;
        install_script(
            &mut setup.world,
            &[(0x3000, (28 << 16) | op), (0x3004, 0xB3)],
        );
        let run = setup.execution.run(&mut setup.world, &mut setup.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(
            setup.world.local(0, 0),
            Ok(Value::Ptr(Ptr::Object(FIRST_OBJECT)))
        );
        assert_eq!(
            script_stores(&run),
            [
                (0x3000, 0x41E80, 0x188630, 4, FIRST_OBJECT_GUEST),
                (0x3000, 0x42F7C, FIRST_OBJECT_GUEST + 4, 4, 0x188634)
            ]
        );
        for (pc, word) in [
            (0x7B910, 0x41E74),
            (0x41E78, 0x8E03015C),
            (0x41E7C, 0x08010BDD),
            (0x41E80, 0xAC430000),
        ] {
            assert_eq!(
                u32::from_le_bytes(setup.world.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
                word
            );
        }
    }
}

fn turn_setup(point: [i32; 3], step: u32) -> Setup {
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x6E), (0x3004, 0xB3)]);
    let actor = s.world.actor_mut(0).unwrap();
    actor.sp = 4;
    for off in [0x24, 0x28, 0x34, 0x38, 0x3C] {
        actor.obj.set_u32(off, 0).unwrap();
    }
    for (i, v) in [point[0], point[1], point[2], step as i32]
        .into_iter()
        .enumerate()
    {
        s.world.set_local(0, i as i32, Value::Int(v)).unwrap();
    }
    s
}
#[test]
fn turn6e_uses_unsigned_step_and_wrapped_heading_then_inverted_pitch() {
    for (point, step, initial, expected) in [
        ([4096, 0, 0], 0x10000, [0, 0], [0x10000, 0]),
        ([-4096, 0, 0], 0x10000, [0, 0], [0xFF0000, 0]),
        ([4096, 0, 0], u32::MAX, [0, 0], [0x400000, 0]),
        ([0, 4096, 0], u32::MAX, [0, 0], [0, 0xC00000]),
        ([0, -4096, 0], u32::MAX, [0, 0], [0, 0x400000]),
        ([0, 0, 4096], 0x2000, [0xFFF000, 0xFFF000], [0, 0]),
        ([4096, 0, 0], 0, [0x123456, 0x987654], [0x123456, 0x987654]),
    ] {
        let mut s = turn_setup(point, step);
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x28, initial[0])
            .unwrap();
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x24, initial[1])
            .unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            [
                s.world.actor(0).unwrap().obj.u32(0x28).unwrap(),
                s.world.actor(0).unwrap().obj.u32(0x24).unwrap()
            ],
            expected,
            "{point:?} {step:X}"
        );
        let stores: Vec<_> = run
            .events
            .iter()
            .filter_map(|e| match &e.kind {
                StartupEventKind::Write(w) if (0x3F0CC..=0x3F254).contains(&w.store.pc) => {
                    Some(w.store.pc)
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            stores,
            [0x3F0EC, 0x3F0F8, 0x3F114, 0x3F130, 0x3F1BC, 0x3F240]
        );
    }
}
#[test]
fn turn6e_pitch_read_failure_retains_heading_and_all_pops_then_is_terminal() {
    let mut s = turn_setup([4096, 0, 0], 0x10000);
    s.world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0x24, Value::Ptr(Ptr::Object(0)))
        .unwrap();
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert!(run.outcome.is_err());
    assert_eq!(s.world.actor(0).unwrap().sp, 0);
    assert_eq!(s.world.actor(0).unwrap().obj.u32(0x28).unwrap(), 0x10000);
    let stores: Vec<_> = run
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            StartupEventKind::Write(w) if (0x3F0CC..=0x3F254).contains(&w.store.pc) => {
                Some(w.store.pc)
            }
            _ => None,
        })
        .collect();
    assert_eq!(stores, [0x3F0EC, 0x3F0F8, 0x3F114, 0x3F130, 0x3F1BC]);
    let again = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(again.outcome, run.outcome);
    assert!(again.events.is_empty());
    let f = fixture();
    for (pc, expected) in [
        (0x70120, 0x3F0CC),
        (0x3F0EC, 0xAE020004),
        (0x3F114, 0xAE020004),
        (0x3F13C, 0x0C012C1E),
        (0x3F18C, 0x0225102B),
        (0x3F1BC, 0xAE020028),
        (0x3F1D4, 0x00A21023),
        (0x3F210, 0x0225102B),
        (0x3F240, 0xAE020024),
        (0x4B0CC, 0x0C019597),
        (0x4B0DC, 0x0C018CFA),
        (0x4B0EC, 0x0C018C32),
        (0x4B104, 0x0C018C32),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected,
            "{pc:X}"
        );
    }
}

#[test]
fn add_pitch67_wraps_full_words_and_stores_in_return_delay_slot() {
    for (before, operand, after) in [
        (0u32, u32::MAX, 0xFFFFFF),
        (0xFFFFFF, 1, 0),
        (0xFF000001, 0x12345678, 0x345679),
    ] {
        let mut s = setup(fixture());
        install_script(&mut s.world, &[(0x3000, 0x67), (0x3004, 0xB3)]);
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x24, before)
            .unwrap();
        s.world.set_local(0, 0, Value::Int(operand as i32)).unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok());
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(s.world.actor(0).unwrap().obj.u32(0x24).unwrap(), after);
        let stores: Vec<_> = run
            .events
            .iter()
            .filter_map(|e| match &e.kind {
                StartupEventKind::Write(w) if (0x4424C..=0x44274).contains(&w.store.pc) => {
                    Some(w.store.pc)
                }
                _ => None,
            })
            .collect();
        assert_eq!(stores, [0x44258, 0x44274]);
    }
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x67), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().sp = 1;
    s.world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_u32(0x24, 0xABC)
        .unwrap();
    s.world.set_local(0, 0, Value::Ptr(Ptr::Dpsx(3))).unwrap();
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert!(run.outcome.is_err());
    assert_eq!(s.world.actor(0).unwrap().sp, 0);
    assert_eq!(s.world.actor(0).unwrap().obj.u32(0x24).unwrap(), 0xABC);
    let stores: Vec<_> = run
        .events
        .iter()
        .filter_map(|e| match &e.kind {
            StartupEventKind::Write(w) if (0x4424C..=0x44274).contains(&w.store.pc) => {
                Some(w.store.pc)
            }
            _ => None,
        })
        .collect();
    assert_eq!(stores, [0x44258]);
    let again = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(again.outcome, run.outcome);
    assert!(again.events.is_empty());
    let f = fixture();
    for (pc, word) in [
        (0x70104, 0x4424C),
        (0x44258, 0xAC820004),
        (0x4425C, 0x8C820024),
        (0x44260, 0x8C63FFFC),
        (0x44268, 0x00431021),
        (0x4426C, 0x00451024),
        (0x44270, 0x03E00008),
        (0x44274, 0xAC820024),
    ] {
        assert_eq!(
            u32::from_le_bytes(f.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

fn distance159_setup(position: [i32; 3], point: [i32; 3]) -> Setup {
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x159), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().sp = 3;
    for (axis, (position, point)) in position.into_iter().zip(point).enumerate() {
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(0x34 + axis as u32 * 4, position as u32)
            .unwrap();
        s.world
            .set_local(0, axis as i32, Value::Int(point))
            .unwrap();
    }
    s
}

#[test]
fn distance159_preserves_shift_sign_ir_truncation_and_wrapping_square_sum() {
    for (position, point, expected) in [
        ([0; 3], [0; 3], 0u32),
        ([64, 128, 192], [0; 3], 14),
        ([0; 3], [1, 63, 64], 3), // arithmetic shift before signed low16 GTE inputs
        ([64 << 16, 0, 0], [0; 3], 0), // IR truncates; no wide host square
        ([64 << 15; 3], [0; 3], 0xC0000000), // MAC sum wraps to a negative word
        ([i32::MIN; 3], [i32::MAX; 3], 0), // SUBU wraps to +1 before SRA
        ([i32::MAX; 3], [i32::MIN; 3], 3), // SUBU wraps to -1 before SRA
    ] {
        let mut s = distance159_setup(position, point);
        let frame = s.world.actor(0).unwrap().frame;
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.actor(0).unwrap().sp, 1);
        assert_eq!(s.world.heap.u32(frame).unwrap(), expected);
        let stores: Vec<_> = script_stores(&run)
            .into_iter()
            .filter(|r| (0x40578..0x40604).contains(&r.1))
            .collect();
        assert_eq!(
            stores.iter().map(|r| r.1).collect::<Vec<_>>(),
            [0x40594, 0x405B0, 0x405CC, 0x405E8, 0x405F0]
        );
        assert_eq!(stores[3].2, s.world.guest.heap_base + frame);
        assert_eq!(stores[3].4, expected);
    }
    let exe = fixture().exe;
    for (pc, word) in [
        (0x704CC, 0x40578),
        (0x40594, 0xAE020004),
        (0x40598, 0x8C62FFFC),
        (0x405B0, 0xAE020004),
        (0x405CC, 0xAE020004),
        (0x405D8, 0x0C012B9F),
        (0x405DC, 0xAFA20010),
        (0x405E8, 0xAC620000),
        (0x405F0, 0xAE030004),
        (0x4AE90, 0x00431023),
        (0x4AE94, 0x00021183),
        (0x4AEAC, 0x00021183),
        (0x4AEC8, 0x00021183),
        (0x4AECC, 0x0C019667),
        (0x4AED0, 0xAFA20018),
        (0x4AEE4, 0x00431021),
        (0x4AEE8, 0x00441021),
        (0x659AC, 0x4AA00428),
    ] {
        assert_eq!(
            u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

#[test]
fn distance159_failed_operand_or_position_keeps_completed_pops_without_result() {
    for failing in 0..6 {
        let mut s = distance159_setup([0; 3], [1, 2, 3]);
        if failing < 3 {
            // An unrepresentable typed pointer fails the raw operand read after its SP store.
            s.world
                .set_local(0, failing, Value::Ptr(Ptr::Object(usize::MAX)))
                .unwrap();
        } else {
            s.world
                .actor_mut(0)
                .unwrap()
                .obj
                .set_value(0x34 + (failing as u32 - 3) * 4, Value::Ptr(Ptr::Object(0)))
                .unwrap();
        }
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_err());
        assert_eq!(
            s.world.actor(0).unwrap().sp,
            if failing < 3 { failing as u32 } else { 0 }
        );
        let stores: Vec<_> = script_stores(&run)
            .into_iter()
            .filter(|r| (0x40578..0x40604).contains(&r.1))
            .map(|r| r.1)
            .collect();
        assert_eq!(
            stores,
            [0x40594, 0x405B0, 0x405CC][..if failing < 3 { 3 - failing as usize } else { 3 }]
        );
        let retry = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(retry.outcome, run.outcome);
        assert!(retry.events.is_empty());
    }
}

fn turn_player_setup(point: [i32; 2], heading: u32, step: u32) -> Setup {
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x6A), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().sp = 1;
    s.world.set_local(0, 0, Value::Int(step as i32)).unwrap();
    for (offset, word) in [(0x34, 0), (0x38, 0xDEADBEEF), (0x3C, 0), (0x28, heading)] {
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(offset, word)
            .unwrap();
    }
    let mut target = Block::unknown(OBJECT_SIZE, "turn6A player");
    target.set_u32(0x34, point[0] as u32).unwrap();
    target.set_u32(0x3C, point[1] as u32).unwrap();
    s.world.objects[93] = ObjectEntry::Static(target);
    s.world.player = 93;
    s
}

#[test]
fn turn6a_reads_live_player_xz_and_uses_unsigned_step_with_original_wrap() {
    for (point, before, step, expected) in [
        ([4096, 0], 0, 0x10000, 0x10000),
        ([-4096, 0], 0, 0x10000, 0xFF0000),
        ([4096, 0], 0, u32::MAX, 0x400000),
        ([-4096, 0], 0, u32::MAX, 0xC00000),
        ([0, 4096], 0xFFFFFF, 1, 0),
        ([0, 4096], 0xFFFFFF, 0, 0xFFFFFF),
    ] {
        let mut s = turn_player_setup(point, before, step);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(s.world.actor(0).unwrap().obj.u32(0x28).unwrap(), expected);
        let stores: Vec<_> = script_stores(&run)
            .into_iter()
            .map(|r| r.1)
            .filter(|pc| (0x3F758..0x3F81C).contains(pc))
            .collect();
        assert_eq!(stores, [0x3F780, 0x3F804]);
    }
    for bad_player in [false, true] {
        let mut s = turn_player_setup([4096, 0], 0x12345, 0x1000);
        if bad_player {
            s.world.player = usize::MAX;
        } else {
            s.world
                .set_local(0, 0, Value::Ptr(Ptr::Object(usize::MAX)))
                .unwrap();
        }
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_err());
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(s.world.actor(0).unwrap().obj.u32(0x28).unwrap(), 0x12345);
        let stores: Vec<_> = script_stores(&run)
            .into_iter()
            .map(|r| r.1)
            .filter(|pc| (0x3F758..0x3F81C).contains(pc))
            .collect();
        assert_eq!(stores, [0x3F780]);
        let retry = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(retry.outcome, run.outcome);
        assert!(retry.events.is_empty());
    }
    let exe = fixture().exe;
    for (pc, word) in [
        (0x70110, 0x3F758),
        (0x3F778, 0x8C84DCA0),
        (0x3F780, 0xAE020004),
        (0x3F784, 0x8C71FFFC),
        (0x3F788, 0x0C012BEB),
        (0x3F78C, 0x24840034),
        (0x3F7D4, 0x0225102B),
        (0x3F7F4, 0x00C51021),
        (0x3F804, 0xAE020028),
        (0x4AFBC, 0x8C640000),
        (0x4AFC0, 0x8CC20000),
        (0x4AFD0, 0x8C650008),
        (0x4AFD4, 0x8CC20008),
        (0x4AFE0, 0x0C018C32),
    ] {
        assert_eq!(
            u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}
