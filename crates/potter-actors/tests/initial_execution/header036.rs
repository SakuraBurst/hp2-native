use super::*;
use hp2_potter_actors::startup_events::StartupRecorder;

fn header_component(words: &[u32]) -> (Setup, InitialVm, StartupRecorder) {
    let mut setup = setup(fixture());
    setup.world.dpsx = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    setup.world.dpsx_state.clear();
    setup.world.actors[0].sp = 0;
    setup.world.actors[0]
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0)))
        .unwrap();
    (setup, InitialVm::new(globals()), StartupRecorder::default())
}

#[test]
fn live_cf_source_order_matches_binary036() {
    let fixture = fixture();
    for (pc, expected) in [
        (0x4447C, 0x8C820000),
        (0x44480, 0x00000000),
        (0x44484, 0x24430004),
        (0x44488, 0xAC830000),
        (0x4448C, 0x8C430004),
        (0x44490, 0x24420008),
        (0x44494, 0xAC820000),
        (0x44498, 0x00431021),
        (0x4449C, 0x03E00008),
        (0x444A0, 0xAC820020),
    ] {
        assert_eq!(
            u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap()),
            expected,
            "{pc:x}"
        );
    }
}

#[test]
fn live_cf_runs_after_vm_fetch_and_keeps_wrapping_header036() {
    let (mut setup, mut bridge, mut recorder) =
        header_component(&[0xCF, 0x76543210, 0xFFFFFFF8, 0xB3]);
    bridge
        .run_with_level(&mut setup.world, &mut setup.level, 0, &mut recorder)
        .unwrap();
    assert_eq!(
        recorder
            .fetches()
            .iter()
            .map(|row| row.pc)
            .collect::<Vec<_>>(),
        [0, 12]
    );
    assert_eq!(setup.world.actors[0].sp, 0);
    assert_eq!(
        setup.world.actors[0].obj.value(0x20),
        Ok(Value::Ptr(Ptr::Dpsx(4)))
    );
    let stores = recorder
        .journal()
        .events()
        .iter()
        .filter_map(|event| match &event.kind {
            StartupEventKind::Write(write) => Some((write.store.pc, write.store.value)),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        stores,
        [
            (0x3C220, 0xC6FE4),
            (0x44488, 0xC6FE8),
            (0x44494, 0xC6FEC),
            (0x444A0, 0xC6FE4)
        ]
    );
    assert!(
        matches!(bridge.take_events().as_slice(), [InitialNative::ScriptHeader { pc: 0, header }] if header.object_20.0 == 4 && header.inline_words == [0x76543210, 0xFFFFFFF8])
    );
}

#[test]
fn live_cf_operand_failure_keeps_completed_cursor_and_is_terminal036() {
    let (mut setup, mut bridge, mut recorder) = header_component(&[0xCF, 0x76543210]);
    let error = bridge
        .run_with_level(&mut setup.world, &mut setup.level, 0, &mut recorder)
        .unwrap_err();
    assert_eq!(
        setup.world.actors[0].obj.value(0),
        Ok(Value::Ptr(Ptr::Dpsx(8)))
    );
    assert_eq!(recorder.fetches().len(), 1);
    let stores = recorder
        .journal()
        .events()
        .iter()
        .filter_map(|event| match &event.kind {
            StartupEventKind::Write(write) => Some(write.store.pc),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(stores, [0x3C220, 0x44488]);
    let events = recorder.journal().events().to_vec();
    let object = setup.world.actors[0].clone();
    assert_eq!(
        bridge.run_with_level(&mut setup.world, &mut setup.level, 0, &mut recorder),
        Err(error)
    );
    assert_eq!(setup.world.actors[0], object);
    assert_eq!(recorder.journal().events(), events);
}
