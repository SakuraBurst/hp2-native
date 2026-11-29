use super::*;

#[test]
fn native_reset_observes_unknown_before_without_requiring_or_filling_neighbors() {
    use hp2_potter_actors::progress_history::{ActualEvent, PendingHistory, RESET_RANGES};
    let fixture = fixture();
    let resource = InitialResource::new(&fixture.dpsx, &fixture.parsed);
    let mut initial = InitialState::reset_with_frame_guest_base(resource, 12288, 0x188624).unwrap();
    let mut level = level(&fixture, None);
    *level.initial_memory_mut().unwrap() = InitialMemory::unknown();
    let mut history = PendingHistory::new(9);
    initial
        .reset_current_before_constructors_observed(&mut level, 9, &mut history)
        .unwrap();
    assert_eq!(initial.startup_journal().events().len(), 1380);
    assert_eq!(history.actual_events().len(), 1383);
    for address in 0x844C0..0x84B40 {
        let written = RESET_RANGES
            .iter()
            .any(|range| (range.begin..range.end).contains(&address));
        assert_eq!(
            level
                .initial_memory()
                .unwrap()
                .current_byte(address)
                .unwrap(),
            written.then_some(0),
            "{address:X}"
        );
    }
    assert!(initial.startup_journal().events().iter().all(
        |event| matches!(event.kind,StartupEventKind::CurrentReset(reset) if reset.before.is_none())
    ));
    assert!(
        history
            .actual_events()
            .iter()
            .filter_map(|event| match event {
                ActualEvent::Memory(write) => Some(write),
                _ => None,
            })
            .all(|write| write.before.iter().all(Option::is_none))
    );
    let memory = level.initial_memory().unwrap().clone();
    assert!(
        initial
            .reset_current_before_constructors_observed(&mut level, 9, &mut history)
            .is_err()
    );
    assert_eq!(level.initial_memory(), Some(&memory));
    assert_eq!(history.actual_events().len(), 1383);
}

#[test]
fn actual_op86_copies_partial_validity_and_only_makes_override_word_known() {
    let mut setup = setup(fixture());
    let memory = setup.level.initial_memory_mut().unwrap();
    *memory = InitialMemory::unknown();
    memory.write_current_u8(0x844C1, 0xA5).unwrap();
    memory.write_current_u16(0x844C6, 0xBEEF).unwrap();
    memory.write_current_u32(0x844CC, 0x01020304).unwrap();
    setup.world.dpsx_state.insert(0x3000, 0x86);
    setup.world.dpsx_state.insert(0x3004, 0xB3);
    setup
        .world
        .actor_mut(0)
        .unwrap()
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x3000)))
        .unwrap();
    let run = setup.execution.run(&mut setup.world, &mut setup.level);
    assert_eq!(run.outcome, Ok(VmStop::Yielded { pc: 0x3008 }));
    let memory = setup.level.initial_memory().unwrap();
    assert_eq!(&memory.current_known_masks()[..4], &[2, 12, 0, 15]);
    for index in 0..OP86_WORDS {
        if index == OP86_OVERRIDE_INDEX {
            assert_eq!(memory.saved_known_masks()[index], 15);
            assert_eq!(memory.saved()[index], 0x4000);
            assert_eq!(memory.current_known_masks()[index], 0);
        } else {
            assert_eq!(memory.saved()[index], memory.current()[index]);
            assert_eq!(
                memory.saved_known_masks()[index],
                memory.current_known_masks()[index]
            );
        }
    }
    assert!(memory.read_current_u32(0x844C0).is_err());
}
