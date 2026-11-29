use hp2_potter_actors::sound_kernel_events::{Descriptor, Error, Event, Registry, State, Wait};

fn polling() -> Descriptor {
    Descriptor {
        class: 0xF0000009,
        spec: 0x20,
        mode: 0x2000,
        callback: 0,
    }
}
fn deliver(registry: &mut Registry, class: u32, spec: u32, events: &mut Vec<Event>) {
    registry
        .deliver(
            class,
            spec,
            &mut |_, _, _| -> Result<(), ()> { panic!("polling must never invoke a callback") },
            |event| events.push(event),
        )
        .unwrap();
}

#[test]
fn polling_requires_real_matching_delivery_and_consumes_each_pending_flag() {
    let mut registry = Registry::empty(1).unwrap();
    let mut events = Vec::new();
    let id = registry
        .open(polling(), |event| events.push(event))
        .unwrap()
        .unwrap();
    assert_eq!(id.word(), 0xF1000000);
    assert_eq!(registry.wait(&id, |_| {}).unwrap(), Wait::Inactive);
    deliver(&mut registry, 0xF0000009, 0x20, &mut events);
    assert_eq!(registry.state(&id).unwrap(), State::Disabled);
    registry.enable(&id, |event| events.push(event)).unwrap();
    assert_eq!(registry.wait(&id, |_| {}).unwrap(), Wait::AwaitDelivery);
    assert!(!registry.test(&id, |_| {}).unwrap());
    deliver(&mut registry, 0xF0000008, 0x20, &mut events);
    deliver(&mut registry, 0xF0000009, 0x21, &mut events);
    assert_eq!(registry.state(&id).unwrap(), State::Enabled);
    deliver(&mut registry, 0xF0000009, 0x20, &mut events);
    let pending_len = events.len();
    deliver(&mut registry, 0xF0000009, 0x20, &mut events);
    assert_eq!(events.len(), pending_len, "pending is not queued twice");
    assert_eq!(
        registry.wait(&id, |event| events.push(event)).unwrap(),
        Wait::Complete
    );
    assert_eq!(registry.wait(&id, |_| {}).unwrap(), Wait::AwaitDelivery);
    deliver(&mut registry, 0xF0000009, 0x20, &mut events);
    registry.enable(&id, |_| {}).unwrap();
    assert!(
        !registry.test(&id, |_| {}).unwrap(),
        "enable discards pending"
    );
    deliver(&mut registry, 0xF0000009, 0x20, &mut events);
    assert!(registry.test(&id, |_| {}).unwrap());
    assert!(!registry.test(&id, |_| {}).unwrap());
    registry.disable(&id, |_| {}).unwrap();
    assert_eq!(registry.wait(&id, |_| {}).unwrap(), Wait::Inactive);
}

#[test]
fn allocation_exhaustion_reuse_and_foreign_equal_words_preserve_owner() {
    assert_eq!(Registry::empty(0x10001).unwrap_err(), Error::Capacity);
    assert!(
        Registry::empty(0)
            .unwrap()
            .open(polling(), |_| {})
            .unwrap()
            .is_none()
    );
    let mut registry = Registry::empty(1).unwrap();
    let id = registry.open(polling(), |_| {}).unwrap().unwrap();
    let mut foreign = Registry::empty(1).unwrap();
    let other = foreign.open(polling(), |_| {}).unwrap().unwrap();
    assert_eq!(id.word(), other.word());
    let mut effects = Vec::new();
    assert_eq!(
        registry.enable(&other, |e| effects.push(e)),
        Err(Error::Foreign)
    );
    assert!(
        registry
            .open(polling(), |e| effects.push(e))
            .unwrap()
            .is_none()
    );
    assert!(effects.is_empty());
    assert_eq!(registry.state(&id).unwrap(), State::Disabled);
    registry.close(&id, |_| {}).unwrap();
    registry.disable(&id, |e| effects.push(e)).unwrap();
    assert!(
        effects.is_empty(),
        "DisableEvent on freed slot does not write"
    );
    let replacement = registry.open(polling(), |_| {}).unwrap().unwrap();
    assert_eq!(replacement.word(), id.word());
    assert_eq!(registry.close(&id, |e| effects.push(e)), Err(Error::Stale));
    assert_eq!(registry.state(&replacement).unwrap(), State::Disabled);
    assert!(effects.is_empty());
}

#[test]
fn callback_observes_one_registry_and_changes_later_slots_before_their_scan() {
    let mut registry = Registry::empty(3).unwrap();
    let first = registry.open(polling(), |_| {}).unwrap().unwrap();
    let callback = registry
        .open(
            Descriptor {
                mode: 0x1000,
                callback: 0x1234,
                ..polling()
            },
            |_| {},
        )
        .unwrap()
        .unwrap();
    let later = registry.open(polling(), |_| {}).unwrap().unwrap();
    for id in [&first, &callback, &later] {
        registry.enable(id, |_| {}).unwrap();
    }
    let mut events = Vec::new();
    let mut calls = 0;
    registry
        .deliver(
            0xF0000009,
            0x20,
            &mut |handler, same, observe| -> Result<(), ()> {
                calls += 1;
                assert_eq!(handler, 0x1234);
                assert_eq!(same.state(&first).unwrap(), State::Pending);
                same.disable(&later, observe).unwrap();
                Ok(())
            },
            |e| events.push(e),
        )
        .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(registry.state(&callback).unwrap(), State::Enabled);
    assert_eq!(registry.state(&later).unwrap(), State::Disabled);
    assert_eq!(events.len(), 3);
    assert!(matches!(
        events[0],
        Event::State {
            after: State::Pending,
            ..
        }
    ));
    assert!(matches!(
        events[1],
        Event::Callback {
            callback: 0x1234,
            ..
        }
    ));
    assert!(matches!(
        events[2],
        Event::State {
            after: State::Disabled,
            ..
        }
    ));
}

#[test]
fn callback_failure_retains_completed_prefix_and_does_not_visit_later_slot() {
    let mut registry = Registry::empty(5).unwrap();
    let first = registry.open(polling(), |_| {}).unwrap().unwrap();
    let unknown = registry
        .open(
            Descriptor {
                mode: 0x3333,
                ..polling()
            },
            |_| {},
        )
        .unwrap()
        .unwrap();
    let null = registry
        .open(
            Descriptor {
                mode: 0x1000,
                ..polling()
            },
            |_| {},
        )
        .unwrap()
        .unwrap();
    let callback = registry
        .open(
            Descriptor {
                mode: 0x1000,
                callback: 0x4567,
                ..polling()
            },
            |_| {},
        )
        .unwrap()
        .unwrap();
    let later = registry.open(polling(), |_| {}).unwrap().unwrap();
    for id in [&first, &unknown, &null, &callback, &later] {
        registry.enable(id, |_| {}).unwrap();
    }
    let mut events = Vec::new();
    assert_eq!(
        registry.deliver(
            0xF0000009,
            0x20,
            &mut |handler, same, observe| {
                assert_eq!(handler, 0x4567);
                same.disable(&callback, observe).unwrap();
                Err("nested callback failure")
            },
            |e| events.push(e)
        ),
        Err("nested callback failure")
    );
    assert_eq!(events.len(), 3);
    assert_eq!(registry.state(&first).unwrap(), State::Pending);
    assert_eq!(registry.state(&callback).unwrap(), State::Disabled);
    assert_eq!(registry.state(&later).unwrap(), State::Enabled);
    assert_eq!(registry.state(&unknown).unwrap(), State::Enabled);
    assert_eq!(registry.state(&null).unwrap(), State::Enabled);
}
