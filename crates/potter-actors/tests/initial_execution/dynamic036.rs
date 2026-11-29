use super::*;

#[test]
fn natural147_uses_the_existing_pool_and_heap_for_dynamic_constructors036() {
    use hp2_potter_actors::initial_execution::StartupInputs;
    use hp2_potter_actors::object_factory::ConstructorGlobals;

    let (mut setup, selected) = next035::select_147();
    let fixture = fixture();
    let mut execution = setup
        .initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            &selected,
            &mut setup.world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let journal = setup.initial.take_startup_journal();
    let run = execution.run_with_lifecycle(
        &mut setup.world,
        &mut setup.level,
        &mut setup.initial,
        StartupInputs {
            constructor_globals: ConstructorGlobals {
                word_803ec_nonzero: false,
                bytes_803e0: [0xA1, 0xB2, 0xC3],
            },
            object_layout: next_object_layout(),
        },
        journal,
    );
    println!(
        "DYNAMIC036 fetches={} natives={} events={} outcome={:?}",
        run.fetches.len(),
        run.natives.len(),
        run.events.len(),
        run.outcome
    );
    if std::env::var_os("HP2_REVIEW036_EVENTS").is_some() {
        for event in &run.events {
            emit_startup_event_with_prefix(event, "REVIEWER036_EVENT ");
        }
        for object in [147, 94, 93, 146] {
            if let Some(actor) = setup.world.actor_of(object) {
                let record = setup.world.actor(actor).unwrap();
                println!("DYNAMIC036_OBJECT {object} {record:?}");
            }
        }
    }
    assert!(run.fetches.len() > 96, "{:?}", run.outcome);
    let created = setup.world.actor_of(94).expect("first actual free head94");
    let object = setup.world.actor(created).unwrap();
    assert_eq!(object.obj.value(0).unwrap(), Value::Ptr(Ptr::Dpsx(0x77C4C)));
    assert_eq!(
        object.obj.value(0x20).unwrap(),
        Value::Ptr(Ptr::Engine(
            hp2_potter_actors::value::EngineWord::ConstructorSentinel
        ))
    );
    assert_eq!(setup.world.guest.heap_base + object.frame, 0x18BD58);
    assert_eq!(object.sp, 13);
    assert_eq!(object.obj.u8(0xC0).unwrap(), 0x7F);
    assert!(
        object.obj.u16(0x150).is_err(),
        "constructor does not define residual half150"
    );
}
