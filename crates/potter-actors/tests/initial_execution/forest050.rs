//! Forest handlers: source-ordered stores and typed resource boundaries.
use super::*;

#[test]
fn forest050_property109_uses_running_path_and_subject_position() {
    for valid in [true, false] {
        let mut s = setup(fixture());
        let subject = add_actor(&mut s.world, SECOND_OBJECT);
        let path = if valid {
            Ptr::Dpsx(0x3100)
        } else {
            Ptr::Object(SECOND_OBJECT)
        };
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_value(0x1C, Value::Ptr(path))
            .unwrap();
        for (o, v) in [(0x34, 700), (0x38, 900), (0x3C, -1200)] {
            s.world
                .actor_mut(subject)
                .unwrap()
                .obj
                .set_u32(o, v as u32)
                .unwrap();
        }
        install_script(
            &mut s.world,
            &[
                (0x3000, (109 << 16) | 0x1C),
                (0x3004, 0xB3),
                (0x3110, 100),
                (0x3114, 200),
                (0x3118, 300),
            ],
        );
        s.world.player = SECOND_OBJECT;
        s.world.actor_mut(0).unwrap().sp = 0;
        let expected =
            hp2_potter_actors::natives::pitch_4affc(&s.world, [700, 900, -1200], [100, 200, 300])
                .unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome.is_ok(), valid, "{:?}", run.outcome);
        if valid {
            assert_eq!(s.world.local(0, 0), Ok(Value::Int(expected)));
            assert_eq!(
                script_stores(&run).iter().map(|x| x.1).collect::<Vec<_>>(),
                [0x4277C, 0x42FC0]
            );
        } else {
            assert_eq!(s.world.actor(0).unwrap().sp, 0);
            assert!(script_stores(&run).is_empty());
        }
    }
}

#[test]
fn forest050_op6c_pops_step_z_y_x_and_stores_pitch() {
    let mut s = setup(fixture());
    for (o, v) in [(0x34, 100), (0x38, 200), (0x3C, 300), (0x24, 0xFFFF00)] {
        s.world.actor_mut(0).unwrap().obj.set_u32(o, v).unwrap();
    }
    let target = 0x1000000i32.wrapping_sub(
        hp2_potter_actors::natives::pitch_4affc(&s.world, [900, -700, 1400], [100, 200, 300])
            .unwrap(),
    );
    let expected = hp2_potter_actors::natives::turn_toward(0xFFFF00, target, 0x12345);
    for (i, v) in [900, -700, 1400, 0x12345].into_iter().enumerate() {
        s.world.set_local(0, i as i32, Value::Int(v)).unwrap();
    }
    s.world.actor_mut(0).unwrap().sp = 4;
    install_script(&mut s.world, &[(0x3000, 0x6C), (0x3004, 0xB3)]);
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert!(run.outcome.is_ok(), "{:?}", run.outcome);
    assert_eq!(s.world.actor(0).unwrap().sp, 0);
    assert_eq!(s.world.actor(0).unwrap().obj.i32(0x24), Ok(expected));
    assert_eq!(
        script_stores(&run).iter().map(|x| x.1).collect::<Vec<_>>(),
        [0x3EEE0, 0x3EEEC, 0x3EF08, 0x3EF24, 0x3EFB0]
    );
}

#[test]
fn forest050_opcc_caps_unsigned_current_word() {
    for (before, after) in [(0x7000, 0x8000), (0x8000, 0x8000), (u32::MAX, u32::MAX)] {
        let mut s = setup(fixture());
        s.level
            .initial_memory_mut()
            .unwrap()
            .write_current_u32(0x84A7C, before)
            .unwrap();
        install_script(&mut s.world, &[(0x3000, 0xCC), (0x3004, 0xB3)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(
            s.level.initial_memory().unwrap().read_current_u32(0x84A7C),
            Ok(after)
        );
    }
}

#[test]
fn forest050_op39_targets_7dcb4_and_keeps_pop_before_null_error() {
    for valid in [false, true] {
        let mut s = setup(fixture());
        let target = add_actor(&mut s.world, SECOND_OBJECT);
        s.world.guest.objects[SECOND_OBJECT] = 0x19FC24;
        s.world.engine.object_7dcb4 = valid.then_some(SECOND_OBJECT);
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(0x123456)).unwrap();
        install_script(&mut s.world, &[(0x3000, (5 << 16) | 0x39), (0x3004, 0xB3)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome.is_ok(), valid, "{:?}", run.outcome);
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        let stores = script_stores(&run);
        assert_eq!(stores[0].1, 0x43298);
        if valid {
            assert_eq!(stores[1].1, 0x432A8);
            assert_eq!(s.world.actor(target).unwrap().obj.u32(0x28), Ok(0x123456));
        } else {
            assert_eq!(stores.len(), 1);
        }
    }
}

#[test]
fn forest050_property135_has_one_engine_owner() {
    use hp2_potter_actors::value::EngineWord;
    let mut s = setup(fixture());
    let pointer = Ptr::Engine(EngineWord::W7E548);
    assert_eq!(s.world.resolve(0x8007E548), Ok(pointer));
    for v in [0, 0x1000, 0x8000] {
        s.world.store(pointer, Value::Int(v)).unwrap();
        assert_eq!(s.world.load(pointer), Ok(Value::Int(v)));
        s.world.actor_mut(0).unwrap().sp = 0;
        hp2_potter_actors::props::push_property(
            &mut s.world,
            0,
            hp2_potter_actors::props::Subject::Actor(0),
            135,
        )
        .unwrap();
        assert_eq!(s.world.local(0, 0), Ok(Value::Int(v)));
    }
}

#[test]
fn forest050_opbe_consumes_or_requests_restart_only_in_mode_two() {
    for (mode, before, after, restart) in [(2, 0x1000, 0, 0), (2, 0, 0, 1), (6, 0x1000, 0x1000, 0)]
    {
        let mut s = setup(fixture());
        s.world.engine.words.insert(0x7DBB8, mode);
        s.world.engine.words.insert(0x7E160, 0);
        s.level
            .initial_memory_mut()
            .unwrap()
            .write_current_u32(0x84A7C, before)
            .unwrap();
        install_script(&mut s.world, &[(0x3000, 0xBE), (0x3004, 0xB3)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(
            s.level.initial_memory().unwrap().read_current_u32(0x84A7C),
            Ok(after)
        );
        assert_eq!(s.world.engine.word(0x7E160), Ok(restart));
    }
}

#[test]
fn forest050_property177_reads_unsigned_current_byte_without_scaling() {
    let mut s = setup(fixture());
    s.level
        .initial_memory_mut()
        .unwrap()
        .write_current_u8(0x84A90, 0xFE)
        .unwrap();
    s.world.actor_mut(0).unwrap().sp = 0;
    install_script(&mut s.world, &[(0x3000, (177 << 16) | 7), (0x3004, 0xB3)]);
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert!(run.outcome.is_ok(), "{:?}", run.outcome);
    assert_eq!(s.world.local(0, 0), Ok(Value::Int(254)));
    assert_eq!(
        script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
        [0x42F5C, 0x42F7C]
    );
}

#[test]
fn forest050_property67_uses_y_and_source_deadzone_saturation_stores() {
    for (v, value, pc) in [
        (0, 0, 0x422C4),
        (-2816, 0, 0x422C4),
        (-2817, -482, 0x422F0),
        (-8100, -3783, 0x422F0),
        (-8101, -4096, 0x42F70),
        (2816, 0, 0x42304),
        (2817, 480, 0x42330),
        (8100, 3782, 0x42330),
        (8101, 4096, 0x42F70),
    ] {
        let mut s = setup(fixture());
        s.world.engine.mapper.stick_y = v as u32;
        s.world.engine.mapper.stick_x = 0x7FFFFFFF;
        s.world.actor_mut(0).unwrap().sp = 0;
        install_script(&mut s.world, &[(0x3000, (67 << 16) | 7), (0x3004, 0xB3)]);
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.local(0, 0), Ok(Value::Int(value)), "input{v}");
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [pc, 0x42F7C]
        );
    }
}
