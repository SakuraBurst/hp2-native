use super::*;

fn run_op(s: &mut Setup, op: u32) -> InitialRun {
    install_script(&mut s.world, &[(0x3000, op), (0x3004, 0xB3)]);
    s.execution.run(&mut s.world, &mut s.level)
}

#[test]
fn lesson047_turn_unsigned_step_sign_wrap_and_store_order() {
    for (yaw, step) in [
        (0, 0x1000),
        (0xFFFFFF, 0x1000),
        (0x800000, 0x80000001u32),
        (0x800000, 0x1000),
        (0x300000, 0),
    ] {
        let mut s = setup(fixture());
        let target = add_actor(&mut s.world, SECOND_OBJECT);
        for (a, pos) in [(0, [0, 0, 0]), (target, [10000, 0, 10000])] {
            for (offset, v) in [0x34, 0x38, 0x3C].into_iter().zip(pos) {
                s.world.actors[a].obj.set_u32(offset, v).unwrap();
            }
        }
        s.world.actors[0].obj.set_u32(0x28, yaw).unwrap();
        s.world
            .push(0, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
            .unwrap();
        s.world.push(0, Value::Int(step as i32)).unwrap();
        let run = run_op(&mut s, 0x153);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        let got = s.world.actors[0].obj.u32(0x28).unwrap();
        let target = 0x200000u32;
        let expected = match (yaw, step) {
            (0, 0x1000) => 0x1000,
            (0xFFFFFF, _) => 0xFFF,
            (0x800000, 0x1000) => 0x7FF000,
            (0x800000, _) => target,
            _ => yaw,
        };
        assert_eq!(got, expected);
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [0x45090, 0x4509C, 0x45124]
        );
    }
    let mut s = setup(fixture());
    s.world
        .push(0, Value::Ptr(Ptr::Object(SECOND_OBJECT)))
        .unwrap();
    s.world.push(0, Value::Int(1)).unwrap();
    let run = run_op(&mut s, 0x153);
    assert!(
        matches!(run.outcome, Err(ActorError::Range(ref message)) if message == "object 148 was removed")
    );
    assert_eq!(script_stores(&run).len(), 2);
}

#[test]
fn lesson047_path_inclusive_bounds_wrap_next_and_delay_slot() {
    for next in [0, 0x4000] {
        for (x, z, expected) in [
            (-20, -40, 1),
            (10, 30, 1),
            (-21, 0, 0),
            (11, 0, 0),
            (0, -41, 0),
            (0, 31, 0),
        ] {
            let mut s = setup(fixture());
            s.world.actors[0]
                .obj
                .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x4100)))
                .unwrap();
            s.world.actors[0]
                .obj
                .set_value(0x14, Value::Ptr(Ptr::Dpsx(0x4000)))
                .unwrap();
            for (off, v) in [
                (
                    0x4100,
                    if next == 0 {
                        0
                    } else {
                        s.world.guest.dpsx_base + next
                    },
                ),
                (0x4110, 10),
                (0x4118, 30),
                (0x4010, (-20i32) as u32),
                (0x4018, (-40i32) as u32),
            ] {
                s.world.dpsx_state.insert(off, v);
            }
            s.world.push(0, Value::Int(x)).unwrap();
            s.world.push(0, Value::Int(z)).unwrap();
            let run = run_op(&mut s, 0x161);
            assert!(run.outcome.is_ok(), "{:?}", run.outcome);
            assert_eq!(s.world.peek(0, 0).unwrap(), Value::Int(expected));
            assert_eq!(
                script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
                [0x3FB84, 0x3FB90, 0x3FBA4, 0x3FBC4]
            );
        }
    }
}

#[test]
fn lesson047_bitwise_handles_identity_bits_and_store_order() {
    let ptr = Value::Ptr(Ptr::Object(FIRST_OBJECT));
    for (op, left, right, expected) in [
        (0xB6, Value::ZERO, ptr, ptr),
        (0xB6, ptr, Value::ZERO, ptr),
        (
            0xB6,
            ptr,
            Value::Int(1),
            Value::Int((FIRST_OBJECT_GUEST | 1) as i32),
        ),
        (
            0xB7,
            ptr,
            Value::Int(0xFFFF),
            Value::Int((FIRST_OBJECT_GUEST & 0xFFFF) as i32),
        ),
    ] {
        let mut s = setup(fixture());
        s.world.push(0, left).unwrap();
        s.world.push(0, right).unwrap();
        let run = run_op(&mut s, op);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.peek(0, 0).unwrap(), expected);
        let pc = if op == 0xB6 { 0x5B6B4 } else { 0x5B70C };
        assert_eq!(
            script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
            [pc, pc + 12]
        );
    }
}

#[test]
fn lesson047_skip_instruction_widths_counter_and_truncated_prefix() {
    for count in [0, 3] {
        let mut s = setup(fixture());
        s.world.engine.words.insert(0x7F42C, u32::MAX - 5);
        install_script(
            &mut s.world,
            &[
                (0x3000, 3),
                (0x3004, count),
                (0x3008, 0x45),
                (0x300C, 0xDEADBEEF),
                (0x3010, 0xE2),
                (0x3014, 0xDEADBEEF),
                (0x3018, 0xFFFF),
                (0x301C, 0xB3),
            ],
        );
        if count == 0 {
            s.world.dpsx_state.insert(0x3008, 0xB3);
        }
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert!(run.outcome.is_ok(), "{:?}", run.outcome);
        assert_eq!(s.world.engine.word(0x7F42C).unwrap(), 6);
        let pcs = script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>();
        assert_eq!(
            pcs,
            if count == 0 {
                vec![0x43DC8, 0x43E50]
            } else {
                vec![
                    0x43DC8, 0x43DF8, 0x43E28, 0x43DF8, 0x43E28, 0x43DF8, 0x43E50,
                ]
            }
        );
    }
    let mut s = setup(fixture());
    s.world.dpsx.truncate(0x3008);
    install_script(&mut s.world, &[(0x3000, 3), (0x3004, 1)]);
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert!(run.outcome.is_err());
    assert_eq!(
        script_stores(&run).iter().map(|s| s.1).collect::<Vec<_>>(),
        [0x43DC8]
    );
}

#[test]
fn lesson047_property75_source_distance_includes_height() {
    let mut s = setup(fixture());
    let target = add_actor(&mut s.world, SECOND_OBJECT);
    for (a, pos) in [(0, [0, 0, 0]), (target, [192, 256, 0])] {
        for (offset, v) in [0x34, 0x38, 0x3C].into_iter().zip(pos) {
            s.world.actors[a].obj.set_u32(offset, v).unwrap();
        }
    }
    let result = hp2_potter_actors::props::push_property(
        &mut s.world,
        0,
        hp2_potter_actors::props::Subject::Object(SECOND_OBJECT),
        75,
    );
    result.unwrap();
    assert_eq!(s.world.peek(0, 0).unwrap(), Value::Int(320));
}

#[test]
fn lesson047_unknown_inputs_preserve_only_completed_source_prefix() {
    let mut s = setup(fixture());
    s.world.push(0, Value::Int(123)).unwrap();
    s.world.push(0, Value::Int(1)).unwrap();
    let run = run_op(&mut s, 0x153);
    assert!(matches!(run.outcome, Err(ActorError::Kind(_))));
    assert_eq!(script_stores(&run).len(), 2);
    let mut s = setup(fixture());
    s.world.actors[0]
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(u32::MAX - 3)))
        .unwrap();
    s.world.push(0, Value::Int(0)).unwrap();
    s.world.push(0, Value::Int(0)).unwrap();
    let sp = s.world.actors[0].sp;
    let run = run_op(&mut s, 0x161);
    assert!(run.outcome.is_err());
    assert_eq!(s.world.actors[0].sp, sp);
    assert!(script_stores(&run).is_empty());
    let mut s = setup(fixture());
    s.world
        .push(0, Value::Ptr(Ptr::Object(usize::MAX)))
        .unwrap();
    s.world.push(0, Value::Int(1)).unwrap();
    let sp = s.world.actors[0].sp;
    let run = run_op(&mut s, 0xB6);
    assert!(run.outcome.is_err());
    assert_eq!(s.world.actors[0].sp, sp);
    assert!(script_stores(&run).is_empty());
}

#[test]
fn lesson047_path_fallback_offset_overflow_fails_before_operand_stores() {
    let mut s = setup(fixture());
    s.world.actors[0]
        .obj
        .set_value(0x1C, Value::Ptr(Ptr::Dpsx(0x4100)))
        .unwrap();
    s.world.actors[0]
        .obj
        .set_value(0x14, Value::Ptr(Ptr::Dpsx(u32::MAX - 3)))
        .unwrap();
    for (offset, value) in [(0x4100, 0), (0x4110, 0), (0x4118, 0)] {
        s.world.dpsx_state.insert(offset, value);
    }
    s.world.push(0, Value::ZERO).unwrap();
    s.world.push(0, Value::ZERO).unwrap();
    let sp = s.world.actors[0].sp;
    let run = run_op(&mut s, 0x161);
    assert!(
        matches!(run.outcome, Err(ActorError::Range(ref what)) if what.contains("path point field offset"))
    );
    assert_eq!(s.world.actors[0].sp, sp);
    assert!(script_stores(&run).is_empty());
}
