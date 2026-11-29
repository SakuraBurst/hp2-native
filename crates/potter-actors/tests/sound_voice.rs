//! Focused synthetic tests for task-024c native voice allocation.
//!
//! No reference RAM is a component input. Explicit SPU results are hardware-boundary test inputs,
//! not evidence of autonomous sound completion.

use hp2_potter_actors::sound_voice::{
    BURROW_VOICE_COUNT, STREAM_PENDING, SpuStatusRequest, VOICE_NODE_BYTES, VoiceBoundary,
    VoiceError, VoiceNodeId, VoicePool, VoiceRecordId, VoiceRecordInit,
};

fn record_init(channel_count: u8) -> VoiceRecordInit {
    VoiceRecordInit {
        channel_count,
        state: 9,
        command_byte: 0x55,
    }
}

fn add_record(pool: &mut VoicePool, channel_count: u8) -> VoiceRecordId {
    pool.add_record(record_init(channel_count)).unwrap()
}

#[test]
fn burrow_constructor_owns_24_nodes_in_original_head_insert_order() {
    let pool = VoicePool::burrow().unwrap();
    assert_eq!(BURROW_VOICE_COUNT, 24);
    assert_eq!(VOICE_NODE_BYTES, 0x54);
    assert_eq!(pool.available().len(), 24);
    assert!(pool.recyclable().is_empty());
    assert!(pool.active().is_empty());
    assert_eq!(pool.mask_20(), 0);
    assert_eq!(pool.mask_24(), 0);
    assert_eq!(pool.mask_28(), 0);
    for (position, id) in pool.available().iter().copied().enumerate() {
        let expected_index = 23 - position;
        assert_eq!(id, VoiceNodeId::new(expected_index));
        let node = pool.node(id).unwrap();
        assert_eq!(node.index() as usize, expected_index);
        assert_eq!(node.voice_bit(), 1u32 << expected_index);
        assert_eq!(node.owner(), None);
        assert_eq!(node.hardware_word(), None);
        assert_eq!(node.flags_18(), 0);
    }
    assert!(matches!(
        VoicePool::new(33),
        Err(VoiceError::InvalidVoiceCount(33))
    ));
}

#[test]
fn allocation_selects_available_head_and_head_inserts_active_nodes() {
    let mut pool = VoicePool::new(3).unwrap();
    let record = add_record(&mut pool, 2);

    let first = pool.allocate(record, 0, 2).unwrap();
    let first_node = VoiceNodeId::new(2);
    assert!(first.allocated());
    assert_eq!(first.node, Some(first_node));
    assert_eq!(first.previous_state, 9);
    assert_eq!(first.previous_mask_20, 0);
    assert_eq!(first.mask_20, 0x4);
    assert_eq!(
        pool.available(),
        &[VoiceNodeId::new(1), VoiceNodeId::new(0)]
    );
    assert_eq!(pool.active(), &[first_node]);
    assert_eq!(pool.node(first_node).unwrap().owner(), Some(record));
    assert_eq!(
        pool.node(first_node).unwrap().hardware_word(),
        Some(STREAM_PENDING)
    );
    assert_eq!(pool.record(record).unwrap().channels()[0], Some(first_node));
    assert_eq!(pool.record(record).unwrap().channels()[1], None);
    assert_eq!(pool.record(record).unwrap().state(), 0);
    assert_eq!(pool.record(record).unwrap().command_byte(), 2);

    let second = pool.allocate(record, 1, 7).unwrap();
    let second_node = VoiceNodeId::new(1);
    assert_eq!(second.node, Some(second_node));
    assert_eq!(pool.active(), &[second_node, first_node]);
    assert_eq!(pool.available(), &[VoiceNodeId::new(0)]);
    assert_eq!(pool.mask_20(), 0x6);
    assert_eq!(pool.record(record).unwrap().command_byte(), 7);
    assert_eq!(pool.record(record).unwrap().channels()[0], Some(first_node));
    assert_eq!(
        pool.record(record).unwrap().channels()[1],
        Some(second_node)
    );
}

#[test]
fn changing_channel_or_command_changes_only_the_original_record_effects() {
    let mut base = VoicePool::new(2).unwrap();
    let record = add_record(&mut base, 2);
    let mut other_channel = base.clone();
    let mut other_command = base.clone();

    base.allocate(record, 0, 2).unwrap();
    other_channel.allocate(record, 1, 2).unwrap();
    other_command.allocate(record, 0, 0x7C).unwrap();

    assert_eq!(
        base.record(record).unwrap().channels()[0],
        Some(VoiceNodeId::new(1))
    );
    assert_eq!(base.record(record).unwrap().channels()[1], None);
    assert_eq!(other_channel.record(record).unwrap().channels()[0], None);
    assert_eq!(
        other_channel.record(record).unwrap().channels()[1],
        Some(VoiceNodeId::new(1))
    );
    assert_eq!(base.record(record).unwrap().command_byte(), 2);
    assert_eq!(other_command.record(record).unwrap().command_byte(), 0x7C);
    assert_eq!(base.active(), other_channel.active());
    assert_eq!(base.active(), other_command.active());
}

#[test]
fn exhaustion_preserves_list_state_but_not_record_state_or_channel() {
    let mut pool = VoicePool::new(1).unwrap();
    let first = add_record(&mut pool, 1);
    let second = add_record(&mut pool, 1);
    pool.allocate(first, 0, 2).unwrap();
    let before = pool.clone();

    let failure = pool.allocate(second, 0, 0x6A).unwrap();
    assert!(!failure.allocated());
    assert_eq!(failure.node, None);
    assert_eq!(failure.previous_state, 9);
    assert_eq!(failure.previous_mask_20, 0x1);
    assert_eq!(failure.mask_20, 0x1);
    assert_eq!(pool.available(), before.available());
    assert_eq!(pool.recyclable(), before.recyclable());
    assert_eq!(pool.active(), before.active());
    assert_eq!(pool.mask_20(), before.mask_20());
    assert_eq!(pool.record(second).unwrap().state(), 0);
    assert_eq!(pool.record(second).unwrap().command_byte(), 0x6A);
    assert_eq!(pool.record(second).unwrap().channels(), &[None]);
}

#[test]
fn invalid_handles_and_channels_do_not_mutate_component_state() {
    let mut pool = VoicePool::new(1).unwrap();
    let record = add_record(&mut pool, 1);
    let before = pool.clone();
    assert_eq!(
        pool.allocate(VoiceRecordId::new(8), 0, 2),
        Err(VoiceError::InvalidRecord(VoiceRecordId::new(8)))
    );
    assert_eq!(
        pool.allocate(record, 1, 2),
        Err(VoiceError::InvalidChannel {
            record,
            channel: 1,
            channel_count: 1,
        })
    );
    assert_eq!(
        pool.node(VoiceNodeId::new(1)),
        Err(VoiceError::InvalidNode(VoiceNodeId::new(1)))
    );
    assert_eq!(pool, before);
}

#[test]
fn recycle_uses_fallback_only_after_available_is_empty_and_preserves_owner() {
    let mut pool = VoicePool::new(1).unwrap();
    let record = add_record(&mut pool, 1);
    let allocated = pool.allocate(record, 0, 2).unwrap();
    let node = allocated.node.unwrap();

    let recycled = pool.release_channel(record, 0).unwrap();
    assert_eq!(recycled.node, node);
    assert_eq!(recycled.previous_mask_20, 1);
    assert_eq!(recycled.mask_20, 0);
    assert!(pool.available().is_empty());
    assert_eq!(pool.recyclable(), &[node]);
    assert!(pool.active().is_empty());
    assert_eq!(pool.record(record).unwrap().channels(), &[None]);
    assert_eq!(pool.node(node).unwrap().owner(), Some(record));
    assert_eq!(
        pool.node(node).unwrap().hardware_word(),
        Some(STREAM_PENDING)
    );

    assert!(pool.allocate(record, 0, 4).unwrap().allocated());
    assert!(pool.recyclable().is_empty());
    assert_eq!(pool.active(), &[node]);
    assert_eq!(pool.mask_20(), 1);
}

#[test]
fn wrong_ownership_and_stale_spu_results_are_rejected() {
    let mut pool = VoicePool::new(1).unwrap();
    let owner = add_record(&mut pool, 1);
    let other = add_record(&mut pool, 1);
    let node = pool.allocate(owner, 0, 2).unwrap().node.unwrap();
    pool.start_stream(owner, 0).unwrap();
    pool.complete_mask24(1).unwrap();
    let request = match pool.next_boundary(owner, 0).unwrap() {
        VoiceBoundary::SpuStatus(request) => request,
        other => panic!("unexpected boundary: {other:?}"),
    };
    let wrong = SpuStatusRequest {
        record: other,
        ..request
    };
    let before = pool.clone();
    assert_eq!(
        pool.complete_spu_status(wrong, 0),
        Err(VoiceError::WrongOwnership {
            node,
            expected: other,
            actual: Some(owner),
        })
    );
    assert_eq!(pool, before);

    pool.release_channel(owner, 0).unwrap();
    assert_eq!(
        pool.complete_spu_status(request, 0),
        Err(VoiceError::NodeNotActive(node))
    );
}

#[test]
fn first_start_reaches_stream_and_spu_boundaries_without_record_completion() {
    let mut pool = VoicePool::new(1).unwrap();
    let record = add_record(&mut pool, 1);
    let node = pool.allocate(record, 0, 2).unwrap().node.unwrap();
    assert_eq!(
        pool.next_boundary(record, 0),
        Ok(VoiceBoundary::StreamEffects { node })
    );
    let premature = SpuStatusRequest {
        record,
        node,
        voice: 0,
        request_epoch: 0,
    };
    assert_eq!(
        pool.complete_spu_status(premature, 0),
        Err(VoiceError::UnexpectedRequest(node))
    );

    // The preceding stream effects are declared external to this focused component test.
    let started = pool.start_stream(record, 0).unwrap();
    assert_eq!(started.node, node);
    assert_eq!(started.previous_mask_24, 0);
    assert_eq!(started.mask_24, 1);
    assert_eq!(pool.node(node).unwrap().hardware_word(), Some(1));
    assert_eq!(
        pool.next_boundary(record, 0),
        Ok(VoiceBoundary::SpuMask24 { node, mask_24: 1 })
    );
    assert_eq!(
        pool.complete_mask24(2),
        Err(VoiceError::UnexpectedMask24(2))
    );
    pool.complete_mask24(1).unwrap();

    let request = match pool.next_boundary(record, 0).unwrap() {
        VoiceBoundary::SpuStatus(request) => request,
        other => panic!("unexpected boundary: {other:?}"),
    };
    assert_eq!(request.record, record);
    assert_eq!(request.node, node);
    assert_eq!(request.voice, 0);
    pool.complete_spu_status(request, 0).unwrap();
    assert_eq!(pool.node(node).unwrap().hardware_word(), Some(0));
    assert_eq!(pool.record(record).unwrap().state(), 0);
    assert_eq!(pool.record(record).unwrap().command_byte(), 2);
    assert_eq!(pool.active(), &[node]);
}

#[test]
fn status_request_is_invalidated_by_same_owner_reuse_and_completion() {
    let mut pool = VoicePool::new(1).unwrap();
    let owner = add_record(&mut pool, 1);
    let node = pool.allocate(owner, 0, 2).unwrap().node.unwrap();
    pool.start_stream(owner, 0).unwrap();
    pool.complete_mask24(1).unwrap();
    let old = match pool.next_boundary(owner, 0).unwrap() {
        VoiceBoundary::SpuStatus(request) => request,
        _ => panic!("expected status request"),
    };
    pool.release_channel(owner, 0).unwrap();
    pool.allocate(owner, 0, 2).unwrap();
    pool.start_stream(owner, 0).unwrap();
    pool.complete_mask24(1).unwrap();
    let before = pool.clone();
    assert_eq!(
        pool.complete_spu_status(old, 123),
        Err(VoiceError::UnexpectedRequest(node))
    );
    assert_eq!(pool, before);
    let current = match pool.next_boundary(owner, 0).unwrap() {
        VoiceBoundary::SpuStatus(request) => request,
        _ => panic!("expected current status request"),
    };
    assert_ne!(old.request_epoch, current.request_epoch);
    pool.complete_spu_status(current, -32767).unwrap();
    assert_eq!(pool.node(node).unwrap().hardware_word(), Some(-32767));
    let before = pool.clone();
    assert_eq!(
        pool.complete_spu_status(current, 0),
        Err(VoiceError::UnexpectedRequest(node))
    );
    assert_eq!(pool, before);
}
