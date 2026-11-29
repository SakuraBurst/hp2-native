use super::*;

pub(super) fn select_147() -> (Setup, ScheduledObject) {
    let mut handoff = run_natural_next();
    let setup = &mut handoff.selection.setup;
    setup
        .initial
        .resume_startup_journal(handoff.next_run.take_startup_journal())
        .unwrap();
    setup
        .initial
        .complete_callback(&handoff.next_execution, &handoff.next_run, &setup.world)
        .unwrap();
    let selected = setup
        .initial
        .begin_next_completed_object()
        .unwrap()
        .unwrap();
    assert_eq!(selected.object.object.0, 147);
    assert_eq!(selected.record, 0xB9620);
    setup.world.guest.objects[147] = setup
        .initial
        .guest_object_address(selected.object, next_object_layout())
        .unwrap();
    (handoff.selection.setup, selected)
}

pub(super) struct Prefix035 {
    pub(super) setup: Setup,
    pub(super) selected: ScheduledObject,
    pub(super) execution: InitialExecution,
    pub(super) run: InitialRun,
}

pub(super) fn run_prefix147() -> Prefix035 {
    let (mut setup, selected) = select_147();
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
    let other_actors = setup.world.actors.clone();
    let resource_before = format!("{:?}", setup.execution.script().resource_owner());
    let stages_before = setup.initial.stages().to_vec();
    let journal = setup.initial.take_startup_journal();
    let run = execution.run_with_journal(&mut setup.world, &mut setup.level, journal);
    for (index, previous) in other_actors.iter().enumerate() {
        if index != execution.actor() {
            assert_eq!(
                setup.world.actor(index).unwrap(),
                previous,
                "unrelated actor {index} changed"
            );
        }
    }
    assert_eq!(
        format!("{:?}", setup.execution.script().resource_owner()),
        resource_before
    );
    assert_eq!(setup.initial.stages(), stages_before);
    Prefix035 {
        setup,
        selected,
        execution,
        run,
    }
}

#[test]
fn next_callback147_stops_before_dynamic_constructor035() {
    let prefix = run_prefix147();
    if std::env::var_os("HP2_REVIEW035_EVENTS").is_some() {
        println!(
            "NEXT_CALLBACK035 id=147 entry={:?} fetches={} natives={} events={} outcome={:?} last={:?}",
            prefix.execution.first_fetch(),
            prefix.run.fetches.len(),
            prefix.run.natives.len(),
            prefix.run.events.len(),
            prefix.run.outcome,
            prefix.run.fetches.last()
        );
        for event in &prefix.run.events {
            emit_startup_event_with_prefix(event, "REVIEWER035_EVENT ");
        }
        let actor = prefix.setup.world.actor(prefix.execution.actor()).unwrap();
        let memory = prefix.setup.level.initial_memory().unwrap();
        let frames = prefix.setup.world.heap.frame_blocks().unwrap();
        let words_json = |words: &[u32]| {
            words
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        let attachments = prefix
            .setup
            .initial
            .attachment_coverage()
            .collect::<Vec<_>>();
        let attached = attachments
            .iter()
            .filter(|x| prefix.setup.initial.is_execution_attached(x.object))
            .map(|x| x.object)
            .collect::<Vec<_>>();
        println!(
            "REVIEWER035_SUMMARY {{\"outcome\":{},\"selected\":{},\"fetches\":{},\"natives\":{},\"events\":{},\"pc\":{},\"sp\":{},\"object_words\":{},\"live_stack\":{},\"heap_metadata\":{},\"heap_events\":{},\"heap_payloads\":{},\"current\":[{}],\"saved\":[{}],\"attachments\":{},\"attached\":{},\"globals\":{},\"pair_request\":{},\"resource_owner\":{},\"callback_completed\":{}}}",
            startup_debug_json(&prefix.run.outcome),
            startup_debug_json(prefix.selected),
            prefix.run.fetches.len(),
            prefix.run.natives.len(),
            prefix.run.events.len(),
            startup_debug_json(actor.obj.value(0).unwrap()),
            actor.sp,
            startup_debug_json(actor.obj.words()),
            startup_debug_json(
                (0..actor.sp)
                    .map(|index| prefix
                        .setup
                        .world
                        .local(prefix.execution.actor(), index as i32))
                    .collect::<Vec<_>>()
            ),
            startup_debug_json(frames.metadata().collect::<Vec<_>>()),
            startup_debug_json(frames.events()),
            startup_debug_json(frames.payload_snapshots()),
            words_json(memory.current()),
            words_json(memory.saved()),
            startup_debug_json(attachments),
            startup_debug_json(attached),
            startup_debug_json(prefix.execution.script().globals()),
            prefix.setup.world.engine.pair_request,
            startup_debug_json(prefix.setup.execution.script().resource_owner()),
            prefix.execution.callback_completed()
        );
    }
    assert_eq!(prefix.run.fetches.len(), 96);
    assert_eq!(prefix.run.natives.len(), 7);
    assert_eq!(prefix.run.events.len(), 7958);
    assert_eq!(
        prefix
            .setup
            .world
            .actor(prefix.execution.actor())
            .unwrap()
            .sp,
        113
    );
    assert!(
        matches!(&prefix.run.outcome, Err(ActorError::Unsupported { what, site: Some(site) }) if what.contains("dynamic construction/relink") && site.pc == 0x655A0)
    );
}
