use super::*;

fn attach_147(
    setup: &mut Setup,
    selected: &ScheduledObject,
    fixture: &Fixture,
) -> Result<InitialExecution, InitialAttachmentError> {
    setup.initial.attach_selected_execution(
        Resource::new(&fixture.dpsx, &fixture.parsed),
        selected,
        &mut setup.world,
        globals(),
        next_object_layout(),
    )
}

#[test]
fn selected_147_layout_is_attached_once_to_the_shared_heap() {
    let (mut setup, selected) = select_147();
    assert_eq!(selected.object.object.0, 147);
    assert_eq!(selected.record, 0xB9620);
    assert_eq!(selected.frame, FrameId(3));
    assert_eq!(selected.script_anchor.0, 0x6538C);
    assert_eq!(selected.saved_next.map(|next| next.object.0), Some(146));
    let fixture = fixture();
    let execution = attach_147(&mut setup, &selected, &fixture).unwrap();
    let constructed = &execution.ready().unwrap().constructed;
    assert_eq!(constructed.object.0, 147);
    assert_eq!(constructed.record.offset, 0xB9620);
    assert_eq!(constructed.record.operand_count, 11);
    assert_eq!(constructed.record.frame_base_words, 113);
    assert_eq!(constructed.record.event_count, 38);
    assert_eq!(constructed.record.allocated_words, 285);
    assert_eq!(constructed.frame.id, FrameId(3));
    assert_eq!(constructed.frame.locals.len(), 113);
    assert_eq!(constructed.frame.event_slots.len(), 38);
    assert_eq!(execution.first_fetch().unwrap().entry.0, 0x65398);
    assert_eq!(execution.first_fetch().unwrap().object_20.0, 0x620CA);
    let actor = setup.world.actor(execution.actor()).unwrap();
    assert_eq!(actor.object, 147);
    assert_eq!(actor.frame, constructed.frame.base_word * 4);
    let frames = setup.world.heap.frame_blocks().unwrap();
    let allocation = frames.allocation(selected.frame).unwrap();
    let guest_base = frames.guest_base_address().unwrap() + 4 * allocation.payload_word;
    assert_eq!(guest_base, 0x18879C);
    assert_eq!(actor.sp, 113);
    assert_eq!(actor.obj.value(0), Ok(Value::Ptr(Ptr::Dpsx(0x65398))));
    assert_eq!(actor.obj.value(0x20), Ok(Value::Ptr(Ptr::Dpsx(0x620CA))));
    assert_eq!(setup.initial.execution_attachment_count(), 3);
    assert_eq!(setup.initial.attachment_coverage().len(), 61);
    assert!(!setup.initial.is_execution_attached(PoolObject {
        pool: PoolKind::Primary,
        object: hp2_potter_actors::actor_bootstrap::ObjectId(146),
    }));
    assert!(!setup.initial.is_execution_attached(PoolObject {
        pool: PoolKind::Primary,
        object: hp2_potter_actors::actor_bootstrap::ObjectId(145),
    }));

    let actor_before = setup.world.actor(execution.actor()).unwrap().clone();
    let heap_before = setup.world.heap.clone();
    let stages_before = setup.initial.stages().to_vec();
    let journal_before = setup.initial.startup_journal().events().to_vec();
    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::ExecutionAlreadyClaimed(object)
        )) if object == selected.object
    ));
    assert_eq!(setup.world.actor(execution.actor()).unwrap(), &actor_before);
    assert_eq!(setup.world.heap, heap_before);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);
    assert_eq!(setup.initial.execution_attachment_count(), 3);
}

#[test]
fn selected_147_mismatches_have_no_attachment_effects() {
    let (mut setup, selected) = select_147();
    let fixture = fixture();
    let actor_index = setup.world.actor_of(147).unwrap();
    let actor_before = setup.world.actor(actor_index).unwrap().clone();
    let heap_before = setup.world.heap.clone();
    let stages_before = setup.initial.stages().to_vec();
    let journal_before = setup.initial.startup_journal().events().to_vec();
    let original = selected.clone();
    let mut candidate = selected.clone();

    candidate.record += 4;
    assert!(matches!(
        attach_147(&mut setup, &candidate, &fixture),
        Err(InitialAttachmentError::RecordMismatch { .. })
            | Err(InitialAttachmentError::SelectionMismatch { .. })
    ));
    candidate = original.clone();
    candidate.frame = FrameId(999);
    assert!(matches!(
        attach_147(&mut setup, &candidate, &fixture),
        Err(InitialAttachmentError::FrameMismatch { .. })
            | Err(InitialAttachmentError::SelectionMismatch { .. })
    ));
    candidate = original.clone();
    candidate.script_anchor.0 += 4;
    assert!(matches!(
        attach_147(&mut setup, &candidate, &fixture),
        Err(InitialAttachmentError::ScriptAnchorMismatch { .. })
            | Err(InitialAttachmentError::SelectionMismatch { .. })
    ));
    candidate = original.clone();
    candidate.object.object.0 = 146;
    assert!(matches!(
        attach_147(&mut setup, &candidate, &fixture),
        Err(InitialAttachmentError::SelectionMismatch { expected, actual })
            if expected == selected.object && actual == candidate.object
    ));
    candidate = original.clone();
    candidate.saved_next = None;
    assert!(matches!(
        attach_147(&mut setup, &candidate, &fixture),
        Err(InitialAttachmentError::SelectionMismatch { .. })
    ));

    setup.world.guest.objects[147] = 0;
    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::GuestAddressMismatch {
            actual: Some(0),
            ..
        })
    ));
    setup.world.guest.objects[147] = 0x1A1728;
    let entry = setup.world.objects[147].clone();
    setup.world.objects[147] = ObjectEntry::Removed;
    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::MissingWorldActor(object)) if object == selected.object
    ));
    setup.world.objects[147] = entry;

    assert_eq!(setup.world.actor(actor_index).unwrap(), &actor_before);
    assert_eq!(setup.world.heap, heap_before);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);
    assert_eq!(setup.initial.execution_attachment_count(), 2);
    assert!(!setup.initial.is_execution_attached(selected.object));
}

#[test]
fn invalid_147_cf_keeps_claim_journal_and_retry_boundary() {
    let (mut setup, selected) = select_147();
    let mut fixture = fixture();
    let anchor = usize::try_from(selected.script_anchor.0).unwrap();
    fixture.dpsx[anchor..anchor + 4].copy_from_slice(&0xB3u32.to_le_bytes());
    let actor_index = setup.world.actor_of(147).unwrap();
    let actor_before = setup.world.actor(actor_index).unwrap().clone();
    let heap_before = setup.world.heap.clone();
    let stages_before = setup.initial.stages().to_vec();
    let journal_before = setup.initial.startup_journal().events().to_vec();
    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::Execution(InitialError::Bootstrap(
            _
        )))
    ));
    assert_eq!(setup.initial.execution_attachment_count(), 3);
    assert!(setup.initial.is_execution_attached(selected.object));
    assert_eq!(setup.world.actor(actor_index).unwrap(), &actor_before);
    assert_eq!(setup.world.heap, heap_before);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);

    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::ExecutionAlreadyClaimed(object)
        )) if object == selected.object
    ));
    assert_eq!(setup.world.actor(actor_index).unwrap(), &actor_before);
    assert_eq!(setup.world.heap, heap_before);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);
}

#[test]
fn malformed_147_constructor_field_preserves_partial_failure_and_claim() {
    let (mut setup, selected) = select_147();
    let fixture = fixture();
    let actor_index = setup.world.actor_of(147).unwrap();
    setup
        .world
        .actor_mut(actor_index)
        .unwrap()
        .obj
        .set_value(0x130, Value::Ptr(Ptr::Dpsx(0)))
        .unwrap();
    let poisoned_actor = setup.world.actor(actor_index).unwrap().clone();
    let stages_before = setup.initial.stages().to_vec();
    let journal_before = setup.initial.startup_journal().events().to_vec();
    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::Execution(InitialError::Handoff(_)))
    ));
    assert_eq!(setup.initial.execution_attachment_count(), 3);
    let partial_actor = setup.world.actor(actor_index).unwrap().clone();
    let partial_heap = setup.world.heap.clone();
    assert_ne!(partial_actor, poisoned_actor);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);

    assert!(matches!(
        attach_147(&mut setup, &selected, &fixture),
        Err(InitialAttachmentError::Scheduler(
            SchedulerError::ExecutionAlreadyClaimed(object)
        )) if object == selected.object
    ));
    assert_eq!(setup.world.actor(actor_index).unwrap(), &partial_actor);
    assert_eq!(setup.world.heap, partial_heap);
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(setup.initial.startup_journal().events(), journal_before);
}

#[test]
fn selected_147_attachment_does_not_overwrite_poisoned_older_frames() {
    let (mut setup, selected) = select_147();
    let fixture = fixture();
    let (probe_frame, probe_address, probe_value, metadata_before, events_before, snapshots_before) = {
        let frames = setup.world.heap.frame_blocks_mut().unwrap();
        let snapshots = frames.payload_snapshots();
        let (frame, address, value) = snapshots
            .iter()
            .find_map(|snapshot| {
                if snapshot.frame == selected.frame {
                    return None;
                }
                snapshot.ranges.iter().find_map(|range| {
                    let FramePayloadValue::Word(value) = range.value else {
                        return None;
                    };
                    let allocation = frames.allocation(snapshot.frame)?;
                    let address =
                        frames.guest_base_address()? + 4 * (allocation.payload_word + range.word);
                    Some((snapshot.frame, address, value))
                })
            })
            .unwrap();
        let marked = (value as u8) ^ 0xA5;
        frames.write_byte(address, marked).unwrap();
        (
            frame,
            address,
            marked,
            frames.metadata().collect::<Vec<_>>(),
            frames.events().to_vec(),
            frames.payload_snapshots(),
        )
    };
    assert_eq!(events_before.len(), 69);
    let _execution = attach_147(&mut setup, &selected, &fixture).unwrap();
    let frames = setup.world.heap.frame_blocks().unwrap();
    assert_eq!(frames.metadata().collect::<Vec<_>>(), metadata_before);
    assert_eq!(frames.events(), events_before);
    let snapshots_after = frames.payload_snapshots();
    assert_eq!(snapshots_after.len(), snapshots_before.len());
    for (before, after) in snapshots_before.iter().zip(snapshots_after.iter()) {
        if before.frame != selected.frame {
            assert_eq!(before, after, "older allocation {} changed", before.frame.0);
        }
    }
    assert_eq!(frames.read_byte(probe_address), Ok(probe_value));
    assert!(
        snapshots_after
            .iter()
            .any(|payload| payload.frame == probe_frame)
    );
}

#[test]
fn selected_147_frame_owner_rejects_malformed_writes_without_payload_changes() {
    use hp2_potter_actors::initial_objects::FrameError;

    let (mut setup, selected) = select_147();
    let fixture = fixture();
    let _execution = attach_147(&mut setup, &selected, &fixture).unwrap();
    let frames = setup.world.heap.frame_blocks_mut().unwrap();
    let allocation = frames.allocation(selected.frame).unwrap();
    let base = frames.guest_base_address().unwrap() + 4 * allocation.payload_word;
    assert_eq!(base, 0x18879C);

    let before = frames.payload_snapshots();
    assert_eq!(
        frames.write_word(base + 1, 0xDEADBEEF),
        Err(FrameError::UnalignedGuestAddress {
            address: base + 1,
            width: 4,
        })
    );
    assert_eq!(frames.payload_snapshots(), before);

    assert_eq!(
        frames.write_word(base, 0x11223344).unwrap().frame,
        selected.frame
    );
    frames.write_byte(base + 1, 0xAA).unwrap();
    assert_eq!(
        frames.read_word(base),
        Ok(FramePayloadValue::Word(0x1122AA44))
    );

    frames
        .write_word_value(base + 4, FramePayloadValue::Dpsx(selected.script_anchor))
        .unwrap();
    let typed_before = frames.payload_snapshots();
    assert_eq!(
        frames.write_byte(base + 4, 0xFF),
        Err(FrameError::NonScalarPayload {
            frame: selected.frame,
            offset: 4,
            width: 1,
        })
    );
    assert_eq!(frames.payload_snapshots(), typed_before);
    assert_eq!(
        frames.read_word(base + 4),
        Ok(FramePayloadValue::Dpsx(selected.script_anchor))
    );

    let unknown_before = frames.payload_snapshots();
    assert_eq!(
        frames.write_word_value(base + 8, FramePayloadValue::Unknown),
        Err(FrameError::UnknownPayloadWrite {
            frame: selected.frame,
            offset: 8,
        })
    );
    assert_eq!(frames.payload_snapshots(), unknown_before);
}

#[test]
fn failed_147_run_cannot_forge_advance_or_lose_terminal_history() {
    let Prefix035 {
        mut setup,
        selected,
        mut execution,
        mut run,
    } = run_prefix147();
    assert!(
        run.outcome.is_err(),
        "exploratory 147 prefix unexpectedly completed"
    );
    assert!(!execution.callback_completed());
    assert_eq!(setup.initial.execution_attachment_count(), 3);
    let stages_before = setup.initial.stages().to_vec();
    let scheduler_journal_before = setup.initial.startup_journal().events().to_vec();
    let terminal_outcome = run.outcome.clone();
    let terminal_fetches = run.fetches.clone();
    let terminal_events = run.events.clone();
    let terminal_saved_next = run.saved_next;
    let terminal_call = run.call;

    run.outcome = Ok(VmStop::Yielded { pc: 0x65398 });
    assert_eq!(
        setup
            .initial
            .complete_callback(&execution, &run, &setup.world),
        Err(SchedulerError::CallbackIncomplete(selected.object))
    );
    assert_eq!(setup.initial.stages(), stages_before);

    let foreign = run_natural_next();
    assert_eq!(
        setup
            .initial
            .complete_callback(&execution, &foreign.next_run, &setup.world),
        Err(SchedulerError::CallbackOwnerMismatch(selected.object))
    );
    assert_eq!(setup.initial.stages(), stages_before);

    let actor_index = execution.actor();
    let actor_before = setup.world.actor(actor_index).unwrap().clone();
    let heap_before = setup.world.heap.clone();
    let journal = run.take_startup_journal();
    assert_eq!(journal.events(), terminal_events);
    let retry = execution.run_with_journal(&mut setup.world, &mut setup.level, journal);
    assert_eq!(retry.call, terminal_call + 1);
    assert_eq!(retry.outcome, terminal_outcome);
    assert_eq!(retry.saved_next, terminal_saved_next);
    assert!(retry.fetches.is_empty());
    assert!(retry.natives.is_empty());
    assert_eq!(retry.events, terminal_events);
    assert_eq!(run.fetches, terminal_fetches);
    assert_eq!(setup.world.actor(actor_index).unwrap(), &actor_before);
    assert_eq!(setup.world.heap, heap_before);

    assert_eq!(
        setup
            .initial
            .complete_callback(&execution, &run, &setup.world),
        Err(SchedulerError::CallbackRunMismatch {
            object: selected.object,
            execution_call: terminal_call + 1,
            run_call: terminal_call,
        })
    );
    assert_eq!(
        setup
            .initial
            .complete_callback(&execution, &retry, &setup.world),
        Err(SchedulerError::CallbackIncomplete(selected.object))
    );
    assert_eq!(
        setup.initial.begin_next_completed_object(),
        Err(SchedulerError::Pending(selected.object))
    );
    assert_eq!(setup.initial.stages(), stages_before);
    assert_eq!(
        setup.initial.startup_journal().events(),
        scheduler_journal_before
    );
    assert_eq!(setup.initial.execution_attachment_count(), 3);
}
