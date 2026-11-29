//! Task 038 attic opcode/property ports, checked against their raw US.GAM instructions.
use super::*;

fn word(exe: &Executable, pc: u32) -> u32 {
    u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap())
}

#[test]
fn source_words_of_the_ported_attic_handlers_are_pinned() {
    let exe = fixture().exe;
    for (pc, expected) in [
        // 0x09 (43D50): sll a1,2; lw v0,0(a0); lw v1,4(a0); addu; sw v0,0(v1).
        (0x43D50, 0x0005_2880),
        (0x43D54, 0x8C82_0000),
        // 0x42 (4401C): the store target is [a0+0] + 4*arg.
        (0x4402C, 0x8C82_0000),
        (0x44038, 0x03E0_0008),
        (0x4403C, 0xACA3_0000),
        // 0x154 (45058): SW a0 to the operand stack.
        (0x45060, 0xAC44_0000),
        // 0x65/0x66 (3EDCC/3EDF8) on +0x2C, 0x68 (44278) on +0x24.
        (0x3EDE8, 0x0043_1023),
        (0x3EE14, 0x0043_1021),
        (0x44294, 0x0043_1023),
        // 0x1B5 option 14 target 2FFEC and its 30008 OR-store.
        (0x7AE3C + 14 * 4, 0x0002_FFEC),
        (0x30000, 0x3442_0001),
        // Property 66 (42204) reads 7DF78; property 130 (42930) reads +0xD8.
        (0x42208, 0x8C63_DF78),
        (0x42934, 0x8E03_00D8),
        // Property-address 160 (41B3C) is 0x7E378.
        (0x41B40, 0x2442_E378),
    ] {
        assert_eq!(word(&exe, pc), expected, "{pc:X}");
    }
}

#[test]
fn op42_stores_the_popped_word_into_its_script_word() {
    for value in [0u32, 0x1234_5678, u32::MAX] {
        let mut s = setup(fixture());
        install_script(&mut s.world, &[(0x3000, (4 << 16) | 0x42), (0x3004, 0xB3)]);
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(value as i32)).unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        // [obj+0] = 0x3004 when the handler runs: 0x3004 + 4 * 4.
        assert_eq!(s.world.dpsx_u32(0x3014), Ok(value));
    }
}

#[test]
fn op09_pushes_the_address_of_a_script_word() {
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, (2 << 16) | 0x09), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().sp = 0;
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(s.world.actor(0).unwrap().sp, 1);
    assert_eq!(s.world.local(0, 0), Ok(Value::Ptr(Ptr::Dpsx(0x300C))));
}

#[test]
fn op154_pushes_the_running_object() {
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x154), (0x3004, 0xB3)]);
    s.world.actor_mut(0).unwrap().sp = 0;
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    let object = s.world.actor(0).unwrap().object;
    assert_eq!(s.world.local(0, 0), Ok(Value::Ptr(Ptr::Object(object))));
}

#[test]
fn angle_steps_wrap_to_24_bits_on_their_own_fields() {
    for (op, offset, before, operand, after) in [
        (0x65u32, 0x2Cu32, 0u32, 1u32, 0xFF_FFFFu32),
        (0x66, 0x2C, 0xFF_FFFF, 1, 0),
        (0x66, 0x2C, 0xFF00_0001, 0x1234_5678, 0x34_5679),
        (0x68, 0x24, 0, 1, 0xFF_FFFF),
        (0x68, 0x24, 0x10, 0x10, 0),
    ] {
        let mut s = setup(fixture());
        install_script(&mut s.world, &[(0x3000, op), (0x3004, 0xB3)]);
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world
            .actor_mut(0)
            .unwrap()
            .obj
            .set_u32(offset, before)
            .unwrap();
        s.world.set_local(0, 0, Value::Int(operand as i32)).unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }), "{op:X}");
        assert_eq!(s.world.actor(0).unwrap().sp, 0);
        assert_eq!(
            s.world.actor(0).unwrap().obj.u32(offset).unwrap(),
            after,
            "{op:X}"
        );
    }
}

#[test]
fn local_movement_family_moves_along_its_own_axis_and_sign() {
    for (op, axis, sign) in [
        (0x5Du32, 1usize, 1i32),
        (0x5E, 1, -1),
        (0x5F, 2, 1),
        (0x60, 2, -1),
        (0x61, 0, 1),
        (0x62, 0, -1),
    ] {
        let mut s = setup(fixture());
        install_script(&mut s.world, &[(0x3000, op), (0x3004, 0xB3)]);
        for offset in [0x24u32, 0x28, 0x2C] {
            s.world
                .actor_mut(0)
                .unwrap()
                .obj
                .set_u32(offset, 0)
                .unwrap();
        }
        let before = [0x34u32, 0x38, 0x3C].map(|o| s.world.actor(0).unwrap().obj.i32(o).unwrap());
        s.world.actor_mut(0).unwrap().sp = 1;
        s.world.set_local(0, 0, Value::Int(0x400)).unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }), "{op:X}");
        let after = [0x34u32, 0x38, 0x3C].map(|o| s.world.actor(0).unwrap().obj.i32(o).unwrap());
        for k in 0..3 {
            let expected = if k == axis {
                before[k].wrapping_add(sign * 0x400)
            } else {
                before[k]
            };
            assert_eq!(after[k], expected, "{op:X} lane {k}");
        }
    }
}

#[test]
fn op1b5_option14_sets_and_clears_bit_zero_and_source_default_only_pops() {
    for (value, before, after) in [
        (0x1000u32, 0xF0u32, 0xF1u32),
        (0, 0xF1, 0xF0),
        (0x3000, 0, 1),
    ] {
        let mut s = setup(fixture());
        install_script(&mut s.world, &[(0x3000, 0x1B5), (0x3004, 0xB3)]);
        s.world.engine.words.insert(0x7DC6C, before);
        s.world.actor_mut(0).unwrap().sp = 2;
        s.world.set_local(0, 0, Value::Int(0xF000)).unwrap();
        s.world.set_local(0, 1, Value::Int(value as i32)).unwrap();
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
        assert_eq!(s.world.engine.words.get(&0x7DC6C), Some(after));
    }
    let mut s = setup(fixture());
    install_script(&mut s.world, &[(0x3000, 0x1B5), (0x3004, 0xB3)]);
    s.world.engine.words.insert(0x7DC6C, 0);
    s.world.actor_mut(0).unwrap().sp = 2;
    s.world.set_local(0, 0, Value::Int(0x5000)).unwrap();
    s.world.set_local(0, 1, Value::Int(0x1000)).unwrap();
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    assert_eq!(s.world.actor(0).unwrap().sp, 0);
    assert_eq!(s.world.engine.words.get(&0x7DC6C), Some(0));
}

#[test]
fn property66_maps_the_stored_stick_word_through_the_source_dead_zone() {
    for (stick, expected) in [
        (u32::MAX, 0i32),
        (0, 0),
        (0xB00, 0),
        (0xB01, ((0xB01 - 0x800) >> 1) + ((0xB01 - 0x800) >> 3)),
        (0x1FA4, ((0x1FA4 - 0x800) >> 1) + ((0x1FA4 - 0x800) >> 3)),
        (0x1FA5, 0x1000),
        (0x1FFF, 0x1000),
        ((-0xB00i32) as u32, 0),
        (
            (-0xB01i32) as u32,
            ((-0xB01 + 0x800) >> 1) + ((-0xB01 + 0x800) >> 3),
        ),
        (
            (-0x1FA4i32) as u32,
            ((-0x1FA4 + 0x800) >> 1) + ((-0x1FA4 + 0x800) >> 3),
        ),
        ((-0x1FA5i32) as u32, -0x1000),
        (0xFFFF_E03F, -0x1000),
    ] {
        let mut s = setup(fixture());
        s.world.engine.mapper.stick_x = stick;
        install_script(&mut s.world, &[(0x3000, (66 << 16) | 0x07), (0x3004, 0xB3)]);
        s.world.actor_mut(0).unwrap().sp = 0;
        let run = s.execution.run(&mut s.world, &mut s.level);
        assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }), "{stick:X}");
        assert_eq!(s.world.local(0, 0), Ok(Value::Int(expected)), "{stick:X}");
    }
}

#[test]
fn property130_and_op1a_use_the_d8_word_and_link() {
    let mut s = setup(fixture());
    let object = s.world.actor(0).unwrap().object;
    s.world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0xD8, Value::Ptr(Ptr::Object(object)))
        .unwrap();
    install_script(
        &mut s.world,
        &[
            (0x3000, (130 << 16) | 0x07),
            (0x3004, (1 << 16) | 0x1A),
            (0x3008, 0xB3),
        ],
    );
    let x = s.world.actor(0).unwrap().obj.i32(0x34).unwrap();
    s.world.actor_mut(0).unwrap().sp = 0;
    let run = s.execution.run(&mut s.world, &mut s.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x300C }));
    assert_eq!(s.world.local(0, 0), Ok(Value::Ptr(Ptr::Object(object))));
    assert_eq!(s.world.local(0, 1), Ok(Value::Int(x)));
}
