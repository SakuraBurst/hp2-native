use super::*;
use hp2_potter_actors::initial_execution::PostStateEvent;
fn limits() -> hp2_potter_actors::sound_native_tick::Limits {
    hp2_potter_actors::sound_native_tick::Limits {
        nodes: 64,
        callbacks_per_node: 64,
        dispatch: 1024,
    }
}
#[test]
fn bound_post_state_rejects_foreign_world_and_uses_live_scene_state() {
    let mut p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    for (a, v) in [(0x7DB58, 1), (0x7D148, 1), (0x7E160, 2), (0x7DBC0, 0xABCD)] {
        p.world.engine.words.insert(a, v);
    }
    p.world.engine.words.write(0, 0x7DB54, 1, 0).unwrap();
    let before = p.world.engine.words.clone();
    let mut foreign = p.world.clone();
    let mut events = Vec::new();
    assert!(
        vm.execute_post_state(&mut foreign, &mut p.level, limits(), &mut |e| events
            .push(e))
            .is_err()
    );
    assert!(events.is_empty());
    assert_eq!(p.world.engine.words, before);
    assert_eq!(
        vm.execute_post_state(&mut p.world, &mut p.level, limits(), &mut |e| events
            .push(e))
            .unwrap(),
        1
    );
    let stores: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let PostStateEvent::Store(s) = e {
                Some((s.pc, s.address, s.value))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(stores, [(0x2B7B4, 0x7DB5C, 0), (0x26764, 0x7DBB8, 0xABCD)]);
}
#[test]
fn bound_post_transition_preserves_stores_before_missing_17598_input() {
    let mut p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    for (a, v) in [
        (0x7DB58, 1),
        (0x7D148, 1),
        (0x844C0, 0xFFFFFFFF),
        (0x844C4, 0xFFFFFFFF),
    ] {
        p.world.engine.words.insert(a, v);
    }
    p.world.engine.words.write(0, 0x7DB54, 1, 1).unwrap();
    let current = p.level.initial_memory_mut().unwrap();
    current.write_current_u8(0x844C2, 0x12).unwrap();
    current.write_current_u16(0x844C4, 0x9876).unwrap();
    let mut events = Vec::new();
    let error = vm
        .execute_post_state(&mut p.world, &mut p.level, limits(), &mut |e| {
            events.push(e)
        })
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("engine global missing byte 0x7e4c4, 4-byte read at 0x1759c"),
        "{error}"
    );
    let stores: Vec<_> = events
        .iter()
        .filter_map(|e| {
            if let PostStateEvent::Store(s) = e {
                Some((s.pc, s.address, s.width, s.value))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        stores,
        [
            (0x266BC, 0x7DB54, 1, 2),
            (0x266C4, 0x7DBA0, 4, 0),
            (0x266CC, 0x7DBD0, 4, 2)
        ]
    );
    let before = p.world.engine.words.clone();
    assert_eq!(
        vm.execute_post_state(&mut p.world, &mut p.level, limits(), &mut |_| panic!(
            "retry effects"
        )),
        Err(error)
    );
    assert_eq!(p.world.engine.words, before);
}

#[test]
fn actual_fade_sound_target_uses_retained_context_and_source_signed_step() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::sound_context_init::{ContextInitEvent, ContextInitState};
    let p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    let base = vm.sound_owner().unwrap().table().context().global_context();
    let mut events = Vec::new();
    assert!(
        vm.set_sound_volume_ramp(&p.world.clone(), [0x7000, 0x200], |e| events.push(e))
            .is_err()
    );
    assert!(events.is_empty());
    for args in [
        [0x7000, 0x200],
        [0x6000, 0xFFFF_FE00],
        [0xFFFF_FFFF, 0x1234_8001],
    ] {
        events.clear();
        vm.set_sound_volume_ramp(&p.world, args, |e| events.push(e))
            .unwrap();
        let context = vm.sound_owner().unwrap().table().context();
        assert_eq!(context.context_word(0xB8).unwrap(), Some(args[0] & 0x1FFF));
        assert_eq!(
            context.context_word(0xBC).unwrap(),
            Some(i32::from(args[1] as i16) as u32)
        );
        let stores: Vec<_> = events
            .iter()
            .map(|e| match e {
                ContextInitEvent::Store(s) => (s.pc, s.address, s.width, s.value),
                _ => panic!("unexpected effect"),
            })
            .collect();
        assert_eq!(
            stores,
            [
                (0x520B8, base + 0xB8, 4, args[0] & 0x1FFF),
                (0x520C8, base + 0xBC, 4, i32::from(args[1] as i16) as u32)
            ]
        );
    }
    let mut empty = ContextInitState::new();
    hp2_potter_actors::sound_native_table::set_volume_ramp_520a4(
        &mut empty,
        [0x7000, 0x200],
        &mut |_| panic!("null context store"),
    )
    .unwrap();
    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x52524, 0x00042400u32),
        (0x5252C, 0x00042403),
        (0x52538, 0x00052C03),
        (0x520AC, 0x10C00007),
        (0x520B8, 0xACC300B8),
        (0x520C8, 0xACC300BC),
    ] {
        let at = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()),
            word
        );
    }
}

#[test]
fn loader_fade_two_real_vsyncs_write_the_bound_sound_and_post_gate_owners() {
    use hp2_potter_actors::initial_execution::FadeEvent;
    let mut p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    let before = vm
        .sound_owner()
        .unwrap()
        .services()
        .platform()
        .backend()
        .clock()
        .edges();
    let mut events = Vec::new();
    assert!(
        vm.execute_loader_fade(&mut p.world.clone(), &mut p.level, 2, &mut |e| events
            .push(e))
            .is_err()
    );
    assert!(events.is_empty());
    vm.execute_loader_fade(&mut p.world, &mut p.level, 2, &mut |e| events.push(e))
        .unwrap();
    assert_eq!(
        vm.sound_owner()
            .unwrap()
            .services()
            .platform()
            .backend()
            .clock()
            .edges(),
        before + 2
    );
    assert_eq!(p.world.engine.words.read(0, 0x7DB58, 4).unwrap(), 0x2B440);
    assert_eq!(p.world.engine.words.read(0, 0x7D14C, 4).unwrap(), 303);
    assert_eq!(p.world.engine.words.read(0, 0x7D150, 4).unwrap(), 32);
    assert_eq!(p.world.engine.words.read(0, 0x7D148, 4).unwrap(), 0);
    let pcs: Vec<_> = events
        .iter()
        .map(|e| match e {
            FadeEvent::Store(s) => s.pc,
            FadeEvent::Sound(hp2_potter_actors::sound_context_init::ContextInitEvent::Store(s)) => {
                s.pc
            }
            _ => panic!("unexpected fade event"),
        })
        .collect();
    assert_eq!(pcs, [0x2B5BC, 0x2B768, 0x2B770, 0x520B8, 0x520C8, 0x2B780]);
    let post = vm
        .execute_post_state(&mut p.world, &mut p.level, limits(), &mut |_| {
            panic!("active fade should not mutate post-state")
        })
        .unwrap();
    assert_eq!(post, 0);
}

#[test]
fn bound_fade_draw_builds_real_packets_and_completes_before_the_live_post_gate() {
    use hp2_potter_actors::initial_execution::FadeEvent;
    let mut p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    // Explicit component entry: empty packet arena/OT and pause/secondary/state inputs.
    // No bytes are supplied for the unwritten packet tags or the builder's payload.
    for (address, value) in [
        (0x7DBD0, 0),
        (0x7DB5C, 0),
        (0x7DB50, 0),
        (0x7F77C, 0x90000),
        (0x7FC00, 0x88000),
        (0x88000, 0x00FFFFFF),
        (0x7E160, 0),
    ] {
        p.world.engine.words.insert(address, value);
    }
    vm.execute_loader_fade(&mut p.world, &mut p.level, 2, &mut |_| {})
        .unwrap();
    let before = p.world.engine.words.clone();
    let mut events = Vec::new();
    assert!(
        vm.execute_fade_draw(&mut p.world.clone(), &mut p.level, &mut |e| events.push(e))
            .is_err()
    );
    assert!(events.is_empty());
    assert_eq!(p.world.engine.words, before);
    for frame in 1..=12u32 {
        vm.execute_fade_draw(&mut p.world, &mut p.level, &mut |e| events.push(e))
            .unwrap();
        assert_eq!(
            p.world.engine.words.read(0, 0x7D14C, 4).unwrap(),
            303u32.wrapping_sub(32 * frame)
        );
        assert_eq!(
            p.world.engine.words.read(0, 0x7D148, 4).unwrap(),
            u32::from(frame == 12)
        );
        assert_eq!(
            vm.execute_post_state(&mut p.world, &mut p.level, limits(), &mut |_| panic!(
                "post store"
            ))
            .unwrap(),
            0
        );
    }
    let words = &p.world.engine.words;
    assert_eq!(words.read(0, 0x7DB58, 4).unwrap(), 0);
    assert_eq!(words.read(0, 0x7F77C, 4).unwrap(), 0x90100);
    assert_eq!(words.read(0, 0x88000, 4).unwrap(), 0x900F4);
    assert_eq!(words.read(0, 0x90000, 4).unwrap(), 0x03FFFFFF);
    assert_eq!(words.read(0, 0x90004, 4).unwrap(), 0x60000000);
    assert_eq!(words.read(0, 0x90020, 4).unwrap(), 0x03090010);
    assert_eq!(words.read(0, 0x90024, 4).unwrap(), 0x62EFEFEF);
    assert_eq!(words.read(0, 0x90030, 4).unwrap(), 0x02090020);
    assert_eq!(words.read(0, 0x90034, 4).unwrap(), 0xE1000348);
    assert_eq!(words.read(0, 0x90038, 4).unwrap(), 0);
    let pcs: Vec<_> = events
        .iter()
        .map(|e| match e {
            FadeEvent::Store(s) => s.pc,
            _ => panic!("draw should not call sound"),
        })
        .collect();
    assert_eq!(pcs.iter().filter(|&&pc| pc == 0x62B24).count(), 8);
    assert_eq!(&pcs[pcs.len() - 3..], &[0x2B46C, 0x299B8, 0x299C0]);
    // Completed callback is not drawn or advanced again.
    let before = p.world.engine.words.clone();
    vm.execute_fade_draw(&mut p.world, &mut p.level, &mut |_| {
        panic!("completed draw")
    })
    .unwrap();
    assert_eq!(p.world.engine.words, before);
}

#[test]
fn bound_fade_missing_ot_retains_packet_prefix_without_advancing_and_cannot_retry() {
    use hp2_potter_actors::initial_execution::FadeEvent;
    let mut p = prepare_continuous_callback_inputs(true, true);
    let mut vm = InitialVm::new(globals());
    vm.install_sound_owner(&p.world, super::sound036::sound())
        .unwrap();
    for (address, value) in [
        (0x7DBD0, 0),
        (0x7DB5C, 0),
        (0x7DB50, 0),
        (0x7F77C, 0x90000),
        (0x7FC00, 0x88000),
    ] {
        p.world.engine.words.insert(address, value);
    }
    vm.execute_loader_fade(&mut p.world, &mut p.level, 2, &mut |_| {})
        .unwrap();
    let mut events = Vec::new();
    let error = vm
        .execute_fade_draw(&mut p.world, &mut p.level, &mut |e| events.push(e))
        .unwrap_err();
    assert!(error.to_string().contains("88000"), "{error}");
    assert_eq!(events.len(), 10);
    assert!(matches!(events.last(),Some(FadeEvent::Store(s)) if s.pc == 0x29804));
    assert_eq!(p.world.engine.words.read(0, 0x7D14C, 4).unwrap(), 303);
    assert_eq!(p.world.engine.words.read(0, 0x90003, 1).unwrap(), 3);
    assert!(p.world.engine.words.read(0, 0x90000, 4).is_err());
    let before = p.world.engine.words.clone();
    assert_eq!(
        vm.execute_fade_draw(&mut p.world, &mut p.level, &mut |_| panic!("terminal")),
        Err(error)
    );
    assert_eq!(p.world.engine.words, before);
}

#[test]
fn bound_zone_wrapper_reads_live_shift_and_mutates_the_retained_slot_three() {
    use hp2_potter_actors::{initial_execution::SoundZoneInputs, sound_native_table::ZoneEvent};
    let inputs = SoundZoneInputs {
        parameter_address: 0x807FFB00,
        budget: 64,
    };
    for (zone, mask) in [(0, 1), (31, 0x80000000), (32, 1), (u32::MAX, 0x80000000)] {
        let mut p = prepare_continuous_callback_inputs(true, true);
        let mut vm = InitialVm::new(globals());
        vm.install_sound_owner(&p.world, super::sound036::sound())
            .unwrap();
        p.world.engine.words.insert(0x7F280, zone);
        let mut events = Vec::new();
        assert!(
            vm.update_sound_zone(&p.world.clone(), &inputs, |e| events.push(e))
                .is_err()
        );
        assert!(events.is_empty());
        let state = |vm: &InitialVm| {
            let z = vm.sound_owner().unwrap().table().zone_resources().unwrap();
            z.table_word(0, z.table_address()).unwrap()
        };
        assert_eq!(state(&vm), 2);
        vm.update_sound_zone(&p.world, &inputs, |e| events.push(e))
            .unwrap();
        assert_eq!(state(&vm), 0);
        let stores: Vec<_> = events
            .iter()
            .map(|e| match e {
                ZoneEvent::Store(s) => s.pc,
                _ => panic!("unexpected event"),
            })
            .collect();
        assert_eq!(stores, [0x52A30, 0x52A34, 0x52A40]);
        events.clear();
        vm.update_sound_zone(&p.world, &inputs, |e| events.push(e))
            .unwrap();
        if mask == 1 {
            assert_eq!(state(&vm), 0);
            assert!(events.is_empty());
        } else {
            assert_eq!(state(&vm), mask);
            let stores: Vec<_> = events
                .iter()
                .map(|e| match e {
                    ZoneEvent::Store(s) => (s.pc, s.value),
                    _ => panic!("unexpected event"),
                })
                .collect();
            assert_eq!(stores, [(0x529C0, mask), (0x529DC, mask)]);
        }
    }
}

#[test]
fn bound_zone_null_gate_still_requires_actual_input_and_missing_input_is_terminal() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::initial_execution::SoundZoneInputs;
    let inputs = SoundZoneInputs {
        parameter_address: 0x807FFB00,
        budget: 64,
    };
    for missing in [false, true] {
        let mut p = prepare_continuous_callback_inputs(true, true);
        let mut vm = InitialVm::new(globals());
        vm.install_sound_owner(&p.world, super::sound036::sound_with_zone(false))
            .unwrap();
        p.world.engine.words.remove(&0x7F280);
        if !missing {
            p.world.engine.words.insert(0x7F280, 31);
        }
        let result = vm.update_sound_zone(&p.world, &inputs, |_| panic!("null zone effects"));
        if missing {
            let error = result.unwrap_err();
            assert!(error.to_string().contains("7f280"), "{error}");
            p.world.engine.words.insert(0x7F280, 0);
            assert_eq!(
                vm.update_sound_zone(&p.world, &inputs, |_| panic!("terminal effects")),
                Err(error)
            );
        } else {
            result.unwrap();
        }
    }
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x52660, 0x8C42F280u32),
        (0x52664, 0x24040001),
        (0x5266C, 0x0C014A2D),
        (0x52670, 0x00442004),
    ] {
        let at = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(source[at..at + 4].try_into().unwrap()),
            word
        );
    }
}

#[test]
fn frame_mapper_reads_player_only_after_relative_gate_and_preserves_known_null_branch() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::input::{self, PadKind, Thresholds};
    let p = prepare_continuous_callback_inputs(true, true);
    let limits = Thresholds {
        direction: 1,
        relative: 1,
    };
    let no_buttons = input::map_digital_with_heading(
        &p.world.tables,
        0xFFFF,
        PadKind::Digital,
        limits,
        0,
        || panic!("idle pad read player"),
        2,
    )
    .unwrap();
    assert_eq!(no_buttons.magnitude, 0);
    let null = input::map_digital_with_heading(
        &p.world.tables,
        0xFFDF,
        PadKind::Digital,
        limits,
        0,
        || Ok(None),
        2,
    )
    .unwrap();
    assert_eq!(null.pad, 0x20);
    assert_eq!(null.actions, 0x20);
    assert_eq!(null.magnitude, 0xB5);
    let error = ActorError::Range("selected player has missing heading".into());
    assert_eq!(
        input::map_digital_with_heading(
            &p.world.tables,
            0xFFDF,
            PadKind::Digital,
            limits,
            0,
            || Err(error.clone()),
            2
        ),
        Err(error)
    );
    let at_threshold = input::map_digital_with_heading(
        &p.world.tables,
        0xFFDF,
        PadKind::Digital,
        Thresholds {
            direction: 1,
            relative: 0xB5,
        },
        0,
        || panic!("equal threshold read player"),
        2,
    )
    .unwrap();
    assert_eq!(at_threshold.actions, 0x20);
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, instruction) in [
        (0x13850, 0x0043102Bu32),
        (0x13854, 0x1040002C),
        (0x13860, 0x8C84DCA0),
        (0x13868, 0x10800028),
        (0x13880, 0x8C830028),
    ] {
        let at = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(source[at..at + 4].try_into().unwrap()),
            instruction
        );
    }
}
