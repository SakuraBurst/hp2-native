use hp2_potter_actors::{
    progress_history::{CURRENT_BEGIN, CURRENT_END, RESET_RANGES},
    startup_events::StartupEventKind,
    startup_preconstructor::History,
};
#[test]
fn preconstructor_reset_preserves_outside_bytes_and_failure_prefixes() {
    let exe = hp2_potter_static_world::Executable::parse(&super::source()).unwrap();
    let initial = vec![0xD3; (CURRENT_END - CURRENT_BEGIN) as usize];
    for budget in [
        0, 1, 2, 3, 4, 5, 6, 8, 100, 1387, 1388, 1389, 1399, 1400, 1401, 1402, 1403, 1404, 1405,
        1406, 1479, 1480, 1481, 1482, 1497, 1498,
    ] {
        let mut level = super::finish_construction::make_level(&exe, &initial);
        let (table, _services, mut session) = super::tpsx_construction::selected();
        session
            .update(|p| p.globals.write(0, 0x7DBB8, 4, 2))
            .unwrap();
        session
            .update(|p| {
                p.globals.write(0, 0x7FBF8, 4, 0xABCDEF01)?;
                p.globals.write(0, 0x7DBD0, 4, 0x23456789)
            })
            .unwrap();
        let allocator = table.cpu().state();
        let mut history = History::new(&session, &level, 101);
        let mut foreign = super::finish_construction::make_level(&exe, &initial);
        assert!(
            history
                .prepare(&mut session, &mut foreign, [1, 2, 1, 0], budget)
                .unwrap_err()
                .to_string()
                .contains("foreign")
        );
        assert!(history.journal().events().is_empty());
        assert!(!history.is_terminal());
        let result = history.prepare(&mut session, &mut level, [1, 2, 1, 0], budget);
        assert_eq!(result.is_ok(), budget == 1498, "budget{budget}: {result:?}");
        assert_eq!(history.is_prepared(), result.is_ok());
        assert_eq!(history.is_terminal(), result.is_err());
        let mut expected = initial.clone();
        let mut resets = Vec::new();
        for (index, event) in history.journal().events().iter().enumerate() {
            assert_eq!(event.sequence, index);
            let store = match event.kind {
                StartupEventKind::LoaderGlobal(s) => s,
                StartupEventKind::CurrentReset(r) => {
                    assert_eq!(r.before, Some(0xD3));
                    assert_eq!(r.epoch, 101);
                    resets.push((r.call_pc, r.store.address));
                    r.store
                }
                ref e => panic!("unexpected early event{e:?}"),
            };
            if (CURRENT_BEGIN..CURRENT_END).contains(&store.address) {
                let at = (store.address - CURRENT_BEGIN) as usize;
                expected[at..at + store.width as usize]
                    .copy_from_slice(&store.value.to_le_bytes()[..store.width as usize]);
            }
        }
        let source_reset = RESET_RANGES
            .into_iter()
            .flat_map(|r| (r.begin..r.end).map(move |a| (r.call_pc, a)))
            .collect::<Vec<_>>();
        assert_eq!(resets, source_reset[..resets.len()]);
        for (pc, address, old) in [
            (0x10424, 0x7FBF8, 0xABCDEF01),
            (0x10478, 0x7DBD0, 0x23456789),
        ] {
            let completed = history.journal().events().iter().any(|e| matches!(e.kind,
                StartupEventKind::LoaderGlobal(s) if s.pc == pc && s.address == address && s.width == 4 && s.value == 0));
            assert_eq!(
                session
                    .inspect(|p| p.globals.read(pc, address, 4))
                    .unwrap()
                    .unwrap(),
                if completed { 0 } else { old }
            );
            let ins = u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
            assert_eq!(ins >> 16, 0xAC20); // sw zero, signed offset(at), with at=80000.
            assert_eq!(0x80000_u32.wrapping_add_signed(ins as i16 as i32), address);
        }
        for (pc, address, value) in [
            (0x275AC, 0x7F728, 0xFF),
            (0x275B4, 0x7F724, 0),
            (0x275BC, 0x7E374, 0),
            (0x275C4, 0x7E480, 0),
        ] {
            let completed = history.journal().events().iter().any(|e| matches!(e.kind,
                StartupEventKind::LoaderGlobal(s) if s.pc == pc && s.address == address && s.width == 1 && s.value == value));
            let bytes = session.inspect(|p| p.globals.bytes(address)).unwrap();
            assert_eq!(bytes, [completed.then_some(value as u8), None, None, None]);
            let ins = u32::from_le_bytes(exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
            assert_eq!(ins >> 26, 0x28); // sb, not sw; at=80000.
            assert_eq!((ins >> 21) & 31, 1);
            assert_eq!((ins >> 16) & 31, if value == 0 { 0 } else { 2 });
            assert_eq!(0x80000_u32.wrapping_add_signed(ins as i16 as i32), address);
        }
        let memory = level.initial_memory().unwrap();
        assert_eq!(
            session.inspect(|p| p.globals.bytes(0x803F0)).unwrap(),
            [
                if budget >= 2 { Some(255) } else { None },
                if budget >= 2 { Some(255) } else { None },
                None,
                None
            ]
        );
        for (pc, instruction) in [
            (0x3891C, 0xAC404A88_u32),
            (0x38934, 0xA42303F0),
            (0x38938, 0xA4434AFC),
        ] {
            assert_eq!(exe.bytes_at(pc, 4).unwrap(), instruction.to_le_bytes());
        }
        for (i, e) in expected.iter().enumerate() {
            assert_eq!(
                memory.read_current_u8(CURRENT_BEGIN + i as u32).unwrap(),
                *e,
                "budget{budget} byte{i:X}"
            );
        }
        if result.is_ok() {
            assert_eq!(resets.len(), 1380);
            let grid = history
                .journal()
                .events()
                .iter()
                .filter_map(|e| match e.kind {
                    StartupEventKind::LoaderGlobal(s) if s.pc == 0x389EC => {
                        Some((s.address, s.width, s.value))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let expected = (0..9)
                .flat_map(|r| (0..9).map(move |c| (0x84A98 + 10 * r + c, 1, 0)))
                .collect::<Vec<_>>();
            assert_eq!(grid, expected);
            assert_eq!(
                exe.bytes_at(0x389EC, 4).unwrap(),
                0xA0401B58_u32.to_le_bytes()
            );
            assert_eq!(
                exe.bytes_at(0x389F4, 4).unwrap(),
                0x28620009_u32.to_le_bytes()
            );
            assert_eq!(
                exe.bytes_at(0x38A04, 4).unwrap(),
                0x28E20009_u32.to_le_bytes()
            );
            assert_eq!(
                exe.bytes_at(0x38A0C, 4).unwrap(),
                0x24C6000A_u32.to_le_bytes()
            );
            assert_eq!(history.journal().events().len(), 1497);
            assert_eq!(memory.read_current_u8(0x84AAD).unwrap(), 1);
            assert_eq!(history.pending().actual_events().len(), 1482);
            let stores = history
                .journal()
                .events()
                .iter()
                .filter_map(|e| match e.kind {
                    StartupEventKind::LoaderGlobal(s) if (0x389B0..=0x389D8).contains(&s.pc) => {
                        Some(s)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(stores.len(), 11);
            for s in stores {
                let ins = u32::from_le_bytes(exe.bytes_at(s.pc, 4).unwrap().try_into().unwrap());
                assert_eq!((ins >> 21) & 31, 4); // Actual base registera0=82F40.
                assert_eq!(s.address, 0x82F40 + (ins & 0xFFFF));
                assert_eq!(
                    s.width,
                    match ins >> 26 {
                        0x28 => 1,
                        0x29 => 2,
                        0x2B => 4,
                        _ => panic!("not a store"),
                    }
                );
                assert_eq!(
                    s.value,
                    match (ins >> 16) & 31 {
                        0 => 0,
                        2 => 1,
                        _ => panic!("unexpected store register"),
                    }
                );
            }
        }
        let count = history.journal().events().len();
        assert!(
            history
                .prepare(&mut session, &mut level, [1, 2, 1, 0], 10000)
                .is_err()
        );
        assert_eq!(history.journal().events().len(), count);
        assert_eq!(table.cpu().state(), allocator);
    }
}

#[test]
fn declared_preburrow_inputs_are_external_and_cannot_supply_interaction100_or101() {
    use hp2_potter_actors::{
        progress_history::ActualEvent, startup_preconstructor::PreBurrowInputs,
    };
    let exe = hp2_potter_static_world::Executable::parse(&super::source()).unwrap();
    let mut level = super::finish_construction::make_level(&exe, &vec![0xAD; 1664]);
    let (_, _, mut session) = super::tpsx_construction::selected();
    session
        .update(|p| p.globals.write(0, 0x7DBB8, 4, 2))
        .unwrap();
    let mut history = History::new(&session, &level, 4);
    let mut inputs = PreBurrowInputs {
        selected_scene: [0, 1, 2, 0],
        selected_progress: 1,
        previous_loader_pair: 0xFFFF,
        prior_visit: 1,
        byte_zero: 1,
        global_byte_8: 8,
        global_byte_49: 16,
        word_8485c: 0x1000,
        previous_scene_ticks: 0xED9,
        sound_volume: 127,
        sound_output_mode: 1,
    };
    inputs.byte_zero = 2;
    assert!(
        history
            .prepare_with_inputs(&mut session, &mut level, [1, 2, 1, 0], 1500, inputs)
            .is_err()
    );
    assert!(history.journal().events().is_empty());
    assert!(!history.is_terminal());
    inputs.byte_zero = 1;
    history
        .prepare_with_inputs(&mut session, &mut level, [1, 2, 1, 0], 1500, inputs)
        .unwrap();
    let external = history
        .pending()
        .actual_events()
        .iter()
        .filter_map(|e| match e {
            ActualEvent::BoundaryInput(i) => Some(i),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        external
            .iter()
            .map(|i| (i.address, i.value))
            .collect::<Vec<_>>(),
        [
            (0x844C0, 0),
            (0x844C1, 1),
            (0x844C2, 2),
            (0x844C3, 0),
            (0x844C4, 1),
            (0x844C5, 0),
            (0x844CE, 255),
            (0x844CF, 255),
            (0x844D6, 127),
            (0x844D8, 1),
            (0x84AA9, 1),
            (0x844DD, 1),
            (0x84718, 8),
            (0x84741, 16),
            (0x8485C, 0),
            (0x8485D, 16),
            (0x8485E, 0),
            (0x8485F, 0),
            (0x84A88, 0xD9),
            (0x84A89, 0x0E),
            (0x84A8A, 0),
            (0x84A8B, 0),
        ]
    );
    assert_eq!(history.journal().events().len(), 1497);
    let memory = level.initial_memory().unwrap();
    assert_eq!(memory.read_current_u8(0x844DD + 100).unwrap(), 0);
    assert_eq!(memory.read_current_u8(0x844DD + 101).unwrap(), 0);
    // A coherent equal-coordinate foreign history, even with a fully completed reset, is not
    // authority for the retained WAD/current owners.
    let foreign = super::finish_construction::make_level(&exe, &vec![0xAD; 1664]);
    let mut resource = hp2_potter_actors::initial_resource_owner::InitialResourceOwner::new();
    resource.reset_observed(|_| {}).unwrap();
    let mut wad =
        hp2_potter_actors::startup_wad_chunks::Construction::new(resource, &session, &foreign);
    let rejected = wad.attach_history(history).unwrap_err();
    assert_eq!(rejected.journal().events().len(), 1497);
    assert!(wad.history().is_none());
    assert!(wad.headers().is_empty());
}

#[test]
fn source_progress_reset038_uses_live_flag_and_retains_budget_failure_prefix() {
    use hp2_potter_actors::startup_preconstructor::PreBurrowInputs;
    let exe = hp2_potter_static_world::Executable::parse(&super::source()).unwrap();
    let inputs = PreBurrowInputs {
        selected_scene: [0, 1, 2, 0],
        selected_progress: 1,
        previous_loader_pair: 0xFFFF,
        prior_visit: 1,
        byte_zero: 1,
        global_byte_8: 8,
        global_byte_49: 16,
        word_8485c: 0x1000,
        previous_scene_ticks: 0xED9,
        sound_volume: 127,
        sound_output_mode: 1,
    };
    let mut complete_stores = Vec::new();
    // First obtain the real completed stream; each limited execution must preserve its prefix.
    for budget in [
        2000, 0, 1, 2, 3, 1390, 1470, 1475, 1480, 1490, 1500, 1510, 1520, 1540,
    ] {
        let mut level = super::finish_construction::make_level(&exe, &vec![0xD3; 1664]);
        let (_, _, mut session) = super::tpsx_construction::selected();
        session
            .update(|p| {
                p.globals.write(0, 0x7DBB8, 4, 2)?;
                p.globals.write(0, 0x7E110, 1, 0xA5)
            })
            .unwrap();
        let mut history = History::new(&session, &level, 38);
        let result = history.prepare_with_progress_reset(
            &mut session,
            &mut level,
            [1, 2, 1, 0],
            budget,
            inputs,
        );
        let stores = history
            .journal()
            .events()
            .iter()
            .filter_map(|e| match e.kind {
                StartupEventKind::LoaderGlobal(s) => Some(s),
                StartupEventKind::CurrentReset(r) => Some(r.store),
                _ => None,
            })
            .collect::<Vec<_>>();
        if budget == 2000 {
            result.unwrap();
            assert!(history.has_preburrow_inputs());
            for i in 0..6 {
                assert_eq!(
                    level
                        .initial_memory()
                        .unwrap()
                        .read_current_u8(0x84A91 + i)
                        .unwrap(),
                    0
                );
                assert_eq!(
                    session
                        .inspect(|p| p.globals.read(0, 0x7E0A4 + i, 1))
                        .unwrap()
                        .unwrap(),
                    0
                );
            }
            assert_eq!(
                session.inspect(|p| p.globals.bytes(0x7E110)).unwrap(),
                [Some(0xA4), None, None, None]
            );
            assert_eq!(
                session.inspect(|p| p.globals.bytes(0x80210)).unwrap(),
                [Some(0), None, None, None]
            );
            assert_eq!(
                session.inspect(|p| p.globals.bytes(0x8020C)).unwrap(),
                [Some(0), None, None, None]
            );
            assert_eq!(
                stores
                    .iter()
                    .filter(|s| (0x38334..0x38400).contains(&s.pc) || s.pc == 0x16D9C)
                    .count(),
                41
            );
            complete_stores = stores;
        } else {
            assert_eq!(stores, complete_stores[..stores.len()], "budget{budget}");
            assert_eq!(history.is_terminal(), result.is_err());
            if result.is_err() {
                let n = history.journal().events().len();
                assert!(
                    history
                        .prepare_with_progress_reset(
                            &mut session,
                            &mut level,
                            [1, 2, 1, 0],
                            2000,
                            inputs
                        )
                        .is_err()
                );
                assert_eq!(history.journal().events().len(), n);
            }
        }
    }
    // Missing earlier scalar is an error after its genuine prefix, never an implicit BSS zero.
    let mut level = super::finish_construction::make_level(&exe, &vec![0xD3; 1664]);
    let (_, _, mut session) = super::tpsx_construction::selected();
    session
        .update(|p| p.globals.write(0, 0x7DBB8, 4, 2))
        .unwrap();
    let mut history = History::new(&session, &level, 38);
    let failure = history
        .prepare_with_progress_reset(&mut session, &mut level, [1, 2, 1, 0], 2000, inputs)
        .unwrap_err();
    assert!(
        failure.to_string().contains("7E110") || failure.to_string().contains("7e110"),
        "{failure}"
    );
    assert!(history.is_terminal());
    assert!(!history.has_preburrow_inputs());
    assert!(!history.journal().events().is_empty());
}
