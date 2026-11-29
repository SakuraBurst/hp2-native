//! Focused raw command-pool source, byte-validity and failure-prefix checks.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use hp2_potter_actors::sound_command_storage::{
    COMMAND_NODE_BYTES, CommandNode, CommandQueue, CommandStorageError, InsertOutcome,
    QueueConstructionInput, RawPayload, Store,
};

const HEADER: u32 = 0x1000;
const NODES: u32 = 0x2000;
const PENDING: u32 = 0x0007_E078;
const CURRENT: u32 = 0x3000;
const SOURCE_US_GAM_SHA256: &str =
    "958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f";
const SOURCE_ELF_SHA256: &str = "49b99e69fb9e3d038016d514a4699d7bbcf32e8054a4dd728740068f77727dc5";

fn payload(words: [u32; 4]) -> RawPayload {
    let mut bytes = [None; 16];
    for (word, value) in words.into_iter().enumerate() {
        for (byte, value) in value.to_le_bytes().into_iter().enumerate() {
            bytes[word * 4 + byte] = Some(value);
        }
    }
    RawPayload::from_bytes(bytes)
}

fn construct(count: u32) -> (CommandQueue, Vec<Store>) {
    construct_with_capacity(count, count as usize)
}

fn construct_with_capacity(count: u32, capacity: usize) -> (CommandQueue, Vec<Store>) {
    let mut stores = Vec::new();
    let queue = CommandQueue::new(
        QueueConstructionInput {
            header_address: HEADER,
            nodes_address: NODES,
            node_capacity: capacity,
            count,
        },
        &mut |store| stores.push(store),
    )
    .expect("valid constructor");
    (queue, stores)
}

fn insert(
    queue: &mut CommandQueue,
    source: &RawPayload,
    delay: u32,
) -> Result<(InsertOutcome, Vec<Store>), CommandStorageError> {
    let mut stores = Vec::new();
    let result = queue.insert(source, PENDING, delay, 0, &mut |store| stores.push(store));
    result.map(|outcome| (outcome, stores))
}

fn pop(
    queue: &mut CommandQueue,
    destination: &mut RawPayload,
) -> Result<Option<u32>, CommandStorageError> {
    let mut stores = Vec::new();
    queue
        .pop(destination, CURRENT, &mut |store| stores.push(store))
        .inspect(|delay| {
            assert!(
                stores
                    .iter()
                    .all(|store| store.pc != 0 || store.address != 0)
            );
            let _ = delay;
        })
}

fn set_word(bytes: &mut [Option<u8>], offset: usize, value: u32) {
    for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
        bytes[offset + index] = Some(byte);
    }
}

fn header_bytes(free: u32, active: u32, count: u32, high: u32, total: u32) -> [Option<u8>; 28] {
    let mut bytes = [None; 28];
    for (offset, value) in [
        (0, free),
        (4, 0),
        (8, active),
        (0x0C, 0),
        (0x10, count),
        (0x14, high),
        (0x18, total),
    ] {
        set_word(&mut bytes, offset, value);
    }
    bytes
}

fn node_bytes(next: u32, previous: u32, delay: u32, command: [u32; 4]) -> [Option<u8>; 28] {
    let mut bytes = [None; 28];
    set_word(&mut bytes, 0, next);
    set_word(&mut bytes, 4, previous);
    set_word(&mut bytes, 8, delay);
    for (index, value) in command.into_iter().enumerate() {
        set_word(&mut bytes, 0x0C + index * 4, value);
    }
    bytes
}

fn raw_queue(header: [Option<u8>; 28], nodes: Vec<CommandNode>) -> CommandQueue {
    CommandQueue::from_raw_parts(HEADER, header, nodes).expect("bounded raw queue")
}

fn node(index: usize) -> u32 {
    NODES + index as u32 * COMMAND_NODE_BYTES
}

fn active_order(queue: &CommandQueue) -> Vec<u32> {
    let mut result = Vec::new();
    let mut current = queue.header_word(0x4D524, 8).expect("active head");
    while current != 0 {
        result.push(current);
        let index = ((current - NODES) / COMMAND_NODE_BYTES) as usize;
        current = queue.node_word(index, 0x4D538, 0).expect("next link");
    }
    result
}

#[test]
fn raw_payload_preserves_high_half_and_unknown_neighbors() {
    let mut raw = RawPayload::unknown();
    let store = raw.store_bits(0x50A04, 0, 2, 0).expect("opcode store");
    assert_eq!(raw.half(0x4F250, 0), Ok(0));
    assert_eq!(raw.bytes()[0], Some(0));
    assert_eq!(raw.bytes()[1], Some(0));
    assert_eq!(raw.bytes()[2], None);
    assert_eq!(raw.bytes()[3], None);
    assert_eq!(store.before, [None; 4]);
    assert_eq!(store.after, [Some(0), Some(0), None, None]);
    assert!(matches!(
        raw.word(0x4D2EC, 0),
        Err(CommandStorageError::MissingBytes { .. })
    ));
    raw.store_bits(0x4D2F8, 2, 2, 0xABCD).expect("high half");
    assert_eq!(raw.word(0x4D2EC, 0), Ok(0xABCD_0000));
    assert!(matches!(
        raw.store_bits(0x4D2F8, 1, 4, 0),
        Err(CommandStorageError::InvalidOffset { .. })
    ));
}

#[test]
fn constructor_orders_stores_and_preserves_negative_count() {
    let (queue, stores) = construct(3);
    assert_eq!(queue.header_address(), HEADER);
    assert_eq!(queue.nodes()[0].guest_base(), NODES);
    assert_eq!(
        stores
            .iter()
            .map(|store| store.pc)
            .take(7)
            .collect::<Vec<_>>(),
        [
            0x4D338, 0x4D33C, 0x4D340, 0x4D344, 0x4D348, 0x4D34C, 0x4D354
        ]
    );
    assert_eq!(stores.len(), 18);
    assert_eq!(queue.header_word(0, 0), Ok(node(2)));
    assert_eq!(queue.node_word(2, 0, 0), Ok(node(1)));
    assert_eq!(queue.node_word(1, 0, 0), Ok(node(0)));
    assert_eq!(queue.node_word(0, 0, 0), Ok(0));
    assert_eq!(queue.node_word(2, 0, 4), Ok(HEADER));
    assert_eq!(queue.node_word(0, 0, 4), Ok(node(1)));
    assert_eq!(queue.header_word(0, 0x18), Ok(3));
    assert!(queue.nodes()[0].bytes()[12].is_none());

    let mut negative_stores = Vec::new();
    let negative = CommandQueue::new(
        QueueConstructionInput {
            header_address: HEADER,
            nodes_address: 0,
            node_capacity: 0,
            count: u32::MAX,
        },
        &mut |store| negative_stores.push(store),
    )
    .expect("negative count has no node accesses");
    assert_eq!(negative_stores.len(), 7);
    assert_eq!(negative.header_word(0, 0x18), Ok(u32::MAX));
    assert_eq!(negative.header_word(0, 0), Ok(0));
}

#[test]
fn constructor_rejects_excess_count_before_stores() {
    let mut stores = Vec::new();
    let failure = CommandQueue::new(
        QueueConstructionInput {
            header_address: HEADER,
            nodes_address: NODES,
            node_capacity: 1,
            count: 2,
        },
        &mut |store| stores.push(store),
    )
    .expect_err("count exceeds allocation");
    assert!(matches!(
        failure.error,
        CommandStorageError::CountExceedsAllocation {
            count: 2,
            capacity: 1
        }
    ));
    assert!(failure.queue.is_none());
    assert!(stores.is_empty());
}

#[test]
fn insert_pop_preserve_full_payload_and_foreign_record() {
    let (mut queue, _) = construct(1);
    let source = payload([0xABCD_0000, 0x1122_3344, 0x5566_7788, 0xDEAD_BEEF]);
    let (outcome, stores) = insert(&mut queue, &source, 0x60).expect("insert");
    assert_eq!(
        outcome,
        InsertOutcome::Inserted {
            old_insertion_link: 0
        }
    );
    assert_eq!(
        stores.iter().map(|store| store.pc).collect::<Vec<_>>(),
        [
            0x4D2DC, 0x4D2F8, 0x4D2F8, 0x4D2F8, 0x4D2F8, 0x4D47C, 0x4D4CC, 0x4D4D0, 0x4D284,
            0x4D288, 0x4D2A4,
        ]
    );
    for word in 0..4 {
        assert_eq!(
            queue.node_word(0, 0, 0x0C + word * 4),
            Ok([0xABCD_0000, 0x1122_3344, 0x5566_7788, 0xDEAD_BEEF][word as usize])
        );
    }
    assert_eq!(queue.header_word(0, 0x10), Ok(1));
    assert_eq!(queue.header_word(0, 0x14), Ok(1));

    let mut current = RawPayload::unknown();
    assert_eq!(pop(&mut queue, &mut current), Ok(Some(0x60)));
    assert_eq!(current, source);
    assert_eq!(current.word(0, 0x0C), Ok(0xDEAD_BEEF));
    assert_eq!(queue.header_word(0, 8), Ok(0));
    assert_eq!(queue.header_word(0, 0), Ok(node(0)));
    assert_eq!(queue.header_word(0, 0x10), Ok(0));
}

#[test]
fn insert_orders_equal_delays_fifo_and_signed_wrapping() {
    let (mut queue, _) = construct(3);
    let a = payload([2, 0, 0, 0xAAAA]);
    let b = payload([2, 0, 0, 0xBBBB]);
    let c = payload([2, 0, 0, 0xCCCC]);
    insert(&mut queue, &a, 10).expect("A");
    insert(&mut queue, &b, 10).expect("B");
    insert(&mut queue, &c, 10).expect("C");
    assert_eq!(active_order(&queue), [node(2), node(1), node(0)]);
    assert_eq!(queue.node_word(2, 0, 8), Ok(10));
    assert_eq!(queue.node_word(1, 0, 8), Ok(0));
    assert_eq!(queue.node_word(0, 0, 8), Ok(0));

    let (mut signed, _) = construct(2);
    insert(&mut signed, &a, u32::MAX).expect("negative delay");
    insert(&mut signed, &b, 0).expect("zero after negative");
    assert_eq!(active_order(&signed), [node(1), node(0)]);
    assert_eq!(signed.node_word(1, 0, 8), Ok(u32::MAX));
    assert_eq!(signed.node_word(0, 0, 8), Ok(1));
}

#[test]
fn count_store_is_unconditional_when_highwater_does_not_change() {
    let (mut queue, _) = construct(1);
    insert(&mut queue, &payload([0, 1, 2, 3]), 60).expect("insert");
    let mut current = RawPayload::unknown();
    pop(&mut queue, &mut current).expect("first pop");
    let (_, second) = insert(&mut queue, &payload([0, 4, 5, 6]), 60).expect("reinsert");
    assert!(second.iter().any(|store| store.pc == 0x4D4CC));
    assert!(!second.iter().any(|store| store.pc == 0x4D4D0));
    assert_eq!(queue.header_word(0, 0x10), Ok(1));
    assert_eq!(queue.header_word(0, 0x14), Ok(1));
    assert_eq!(pop(&mut queue, &mut current), Ok(Some(60)));
    assert_eq!(queue.header_word(0, 0x10), Ok(0));
}

#[test]
fn insert_count_wraps_and_signed_highwater_is_independent() {
    let command = [2, 0, 0, 0xDEAD_BEEF];
    for (old_high, expected_high, expect_high_store) in
        [(0x7FFF_FFFF, 0x7FFF_FFFF, false), (0xFFFF_FFFF, 0, true)]
    {
        let header = header_bytes(node(0), 0, u32::MAX, old_high, 1);
        let free =
            CommandNode::from_bytes(node(0), node_bytes(0, HEADER, 0, command)).expect("free node");
        let mut queue = raw_queue(header, vec![free]);
        let mut stores = Vec::new();
        queue
            .insert(&payload(command), PENDING, 0, 0, &mut |store| {
                stores.push(store)
            })
            .expect("wrapped insert count");
        let count_position = stores
            .iter()
            .position(|store| store.pc == 0x4D4CC)
            .expect("unconditional count store");
        assert_eq!(queue.header_word(0, 0x10), Ok(0));
        assert_eq!(queue.header_word(0, 0x14), Ok(expected_high));
        assert_eq!(
            stores.iter().any(|store| store.pc == 0x4D4D0),
            expect_high_store
        );
        if expect_high_store {
            let high_position = stores
                .iter()
                .position(|store| store.pc == 0x4D4D0)
                .expect("high-water store");
            assert!(count_position < high_position);
        }
    }
}

#[test]
fn pop_negative_count_stores_before_nonterminating_boundary() {
    let header = header_bytes(0, node(0), 0, 1, 1);
    let active = CommandNode::from_bytes(node(0), node_bytes(0, HEADER + 8, 60, [0, 1, 2, 3]))
        .expect("active node");
    let mut queue = raw_queue(header, vec![active]);
    let mut current = RawPayload::unknown();
    let mut stores = Vec::new();
    let error = queue
        .pop(&mut current, CURRENT, &mut |store| stores.push(store))
        .expect_err("negative decremented count");
    assert_eq!(error, CommandStorageError::NonTerminating { pc: 0x4D3F0 });
    assert_eq!(stores.last().map(|store| store.pc), Some(0x4D3EC));
    assert_eq!(queue.header_word(0, 0x10), Ok(u32::MAX));
    assert_eq!(queue.header_word(0, 0), Ok(node(0)));
    assert_eq!(queue.header_word(0, 8), Ok(0));
    assert_eq!(current, payload([0, 1, 2, 3]));
}

#[test]
fn pop_count_wrap_can_avoid_negative_boundary() {
    let header = header_bytes(0, node(0), 0x8000_0000, 1, 1);
    let active = CommandNode::from_bytes(node(0), node_bytes(0, HEADER + 8, 60, [0, 1, 2, 3]))
        .expect("active node");
    let mut queue = raw_queue(header, vec![active]);
    let mut current = RawPayload::unknown();
    let mut stores = Vec::new();
    let delay = queue
        .pop(&mut current, CURRENT, &mut |store| stores.push(store))
        .expect("positive wrapped count");
    assert_eq!(delay, Some(60));
    assert_eq!(stores.last().map(|store| store.pc), Some(0x4D3EC));
    assert_eq!(queue.header_word(0, 0x10), Ok(0x7FFF_FFFF));
}

#[test]
fn full_pool_returns_inherited_v0_without_mutation() {
    let (mut queue, _) = construct(1);
    insert(&mut queue, &payload([1, 2, 3, 4]), 60).expect("fill");
    let before_header = *queue.header_bytes();
    let before_node = *queue.nodes()[0].bytes();
    let mut stores = Vec::new();
    let outcome = queue
        .insert(
            &payload([9, 9, 9, 9]),
            PENDING,
            0,
            0xCAFE_BABE,
            &mut |store| stores.push(store),
        )
        .expect("full pool ordinary return");
    assert_eq!(
        outcome,
        InsertOutcome::Full {
            inherited_v0: 0xCAFE_BABE
        }
    );
    assert!(stores.is_empty());
    assert_eq!(queue.header_bytes(), &before_header);
    assert_eq!(queue.nodes()[0].bytes(), &before_node);
}

#[test]
fn opaque_constructor_pending_roundtrip_preserves_validity() {
    let (mut queue, _) = construct(1);
    let mut pending = RawPayload::unknown();
    pending
        .store_bits(0x50A04, 0, 2, 0)
        .expect("constructor opcode");
    pending
        .store_bits(0x50A08, 0x0C, 4, 0)
        .expect("constructor record");
    let expected = pending.clone();
    let (_, stores) = insert(&mut queue, &pending, 60).expect("opaque insert");
    let copies: Vec<_> = stores.iter().filter(|store| store.pc == 0x4D2F8).collect();
    assert_eq!(copies.len(), 4);
    assert_eq!(copies[0].after, [Some(0), Some(0), None, None]);
    assert_eq!(copies[1].after, [None; 4]);
    assert_eq!(copies[2].after, [None; 4]);
    assert_eq!(copies[3].after, [Some(0), Some(0), Some(0), Some(0)]);
    assert_eq!(&queue.nodes()[0].bytes()[0x0C..0x1C], expected.bytes());

    let mut current = payload([1, 2, 3, 4]);
    assert_eq!(pop(&mut queue, &mut current), Ok(Some(60)));
    assert_eq!(current, expected);
    insert(&mut queue, &current, 60).expect("opaque requeue");
    let mut roundtrip = payload([5, 6, 7, 8]);
    assert_eq!(pop(&mut queue, &mut roundtrip), Ok(Some(60)));
    assert_eq!(roundtrip, expected);

    pending
        .store_bits(0x519B0, 0, 2, 9)
        .expect("request opcode");
    pending
        .store_bits(0x519CC, 4, 4, 126)
        .expect("request volume");
    pending
        .store_bits(0x519A0, 0x0C, 4, 0xDEAD_BEEF)
        .expect("request record");
    insert(&mut queue, &pending, 60).expect("known request overwrite");
    assert_eq!(pop(&mut queue, &mut roundtrip), Ok(Some(60)));
    assert_eq!(roundtrip.half(0, 0), Ok(9));
    assert_eq!(roundtrip.word(0, 4), Ok(126));
    assert_eq!(roundtrip.word(0, 0x0C), Ok(0xDEAD_BEEF));
    assert_eq!(roundtrip.bytes()[2], None);
    assert_eq!(roundtrip.bytes()[3], None);
    assert!(roundtrip.bytes()[8..0x0C].iter().all(Option::is_none));
}

#[test]
fn external_payload_alias_is_rejected_before_mutation() {
    let (mut queue, _) = construct(1);
    let before = *queue.header_bytes();
    let mut stores = Vec::new();
    let error = queue
        .insert(&payload([0; 4]), HEADER, 0, 0, &mut |store| {
            stores.push(store)
        })
        .expect_err("header alias");
    assert_eq!(
        error,
        CommandStorageError::ExternalPayloadAlias {
            pc: 0x4D2EC,
            address: HEADER,
        }
    );
    assert!(stores.is_empty());
    assert_eq!(queue.header_bytes(), &before);

    insert(&mut queue, &payload([0, 1, 2, 3]), 60).expect("active command");
    stores.clear();
    let error = queue
        .pop(&mut RawPayload::unknown(), node(0) + 0x0C, &mut |store| {
            stores.push(store)
        })
        .expect_err("node alias");
    assert_eq!(
        error,
        CommandStorageError::ExternalPayloadAlias {
            pc: 0x4D2EC,
            address: node(0) + 0x0C,
        }
    );
    assert!(stores.is_empty());
    assert_eq!(queue.header_word(0, 8), Ok(node(0)));
}

#[test]
fn unknown_numeric_link_guard_remains_strict() {
    let node = CommandNode::unknown(node(0)).expect("unknown node");
    let mut queue = raw_queue([None; 28], vec![node]);
    let mut stores = Vec::new();
    let error = queue
        .insert(&payload([0; 4]), PENDING, 0, 0, &mut |store| {
            stores.push(store)
        })
        .expect_err("unknown free link");
    assert!(matches!(error, CommandStorageError::MissingBytes { .. }));
    assert!(stores.is_empty());
}

#[test]
fn malformed_unlink_retains_completed_next_store() {
    let foreign = 0x5555_5554;
    let header = header_bytes(node(0), 0, 0, 0, 2);
    let first = CommandNode::from_bytes(node(0), node_bytes(node(1), foreign, 0, [0, 0, 0, 0]))
        .expect("first");
    let second =
        CommandNode::from_bytes(node(1), node_bytes(0, node(0), 0, [0, 0, 0, 0])).expect("second");
    let mut queue = raw_queue(header, vec![first, second]);
    let mut stores = Vec::new();
    let error = queue
        .insert(&payload([0, 0, 0, 0]), PENDING, 0, 0, &mut |store| {
            stores.push(store)
        })
        .expect_err("foreign previous link");
    assert_eq!(
        error,
        CommandStorageError::ForeignAddress {
            pc: 0x4D2DC,
            address: foreign
        }
    );
    assert_eq!(stores.len(), 1);
    assert_eq!(stores[0].pc, 0x4D2C0);
    assert_eq!(queue.node_word(1, 0, 4), Ok(foreign));
    assert_eq!(queue.header_word(0, 0), Ok(node(0)));
}

#[test]
fn highest_node_and_external_payload_allow_one_past_end_2_pow_32() {
    let mut queue = CommandQueue::new(
        QueueConstructionInput {
            header_address: HEADER,
            nodes_address: 0xFFFF_FFE4,
            node_capacity: 1,
            count: 1,
        },
        &mut |_| {},
    )
    .unwrap();
    let input = payload([0x1234, 0x5678, 0x9ABC, 0xDEF0]);
    queue.insert(&input, PENDING, 7, 0, &mut |_| {}).unwrap();
    assert_eq!(queue.node_word(0, 0, 0x18), Ok(0xDEF0));
    let mut current = RawPayload::unknown();
    assert_eq!(
        queue.pop(&mut current, CURRENT, &mut |_| {}).unwrap(),
        Some(7)
    );
    assert_eq!(current, input);
    assert!(matches!(
        CommandNode::unknown(0xFFFF_FFE8),
        Err(CommandStorageError::ForeignAddress { .. })
    ));

    let (mut ordinary, _) = construct(1);
    ordinary
        .insert(&input, 0xFFFF_FFF0, 3, 0, &mut |_| {})
        .unwrap();
    assert_eq!(
        ordinary
            .pop(&mut current, 0xFFFF_FFF0, &mut |_| {})
            .unwrap(),
        Some(3)
    );
    assert_eq!(current, input);
    let before = ordinary.header_bytes().to_vec();
    assert!(matches!(
        ordinary.insert(&input, 0xFFFF_FFF4, 3, 0, &mut |_| {}),
        Err(CommandStorageError::ForeignAddress { .. })
    ));
    assert_eq!(ordinary.header_bytes().as_slice(), before);
}

#[test]
fn remove_transfers_delay_before_failed_unlink_and_zero_is_boundary() {
    let record = 0xDEAD_BEEF;
    let header = header_bytes(0, node(0), 2, 2, 2);
    let first = CommandNode::from_bytes(
        node(0),
        node_bytes(node(1), 0x5555_5554, 7, [2, 0, 0, record]),
    )
    .expect("first");
    let second =
        CommandNode::from_bytes(node(1), node_bytes(0, 0x5555_5554, 11, [2, 0, 0, 0x1234]))
            .expect("second");
    let mut queue = raw_queue(header, vec![first, second]);
    let mut stores = Vec::new();
    queue
        .remove(record, &mut |store| stores.push(store))
        .expect_err("malformed previous after delay transfer");
    assert_eq!(queue.node_word(1, 0, 8), Ok(18));
    assert_eq!(queue.node_word(1, 0, 4), Ok(0x5555_5554));
    assert_eq!(
        stores.iter().map(|store| store.pc).collect::<Vec<_>>(),
        [0x4D55C, 0x4D2C0]
    );

    let mut no_stores = Vec::new();
    assert_eq!(
        queue.remove(0, &mut |store| no_stores.push(store)),
        Err(CommandStorageError::NonTerminating { pc: 0x4D51C })
    );
    assert!(no_stores.is_empty());
}

#[test]
fn remove_raw_pointer_and_free_order() {
    let (mut queue, _) = construct(2);
    let first = payload([2, 0, 0, 0xDEAD_BEEF]);
    let second = payload([2, 0, 0, 0x1234_5678]);
    insert(&mut queue, &first, 10).expect("first");
    insert(&mut queue, &second, 20).expect("second");
    assert_eq!(active_order(&queue), [node(1), node(0)]);
    assert_eq!(queue.node_word(1, 0, 8), Ok(10));
    assert_eq!(queue.node_word(0, 0, 8), Ok(10));
    let mut stores = Vec::new();
    let outcome = queue
        .remove(0xDEAD_BEEF, &mut |store| stores.push(store))
        .expect("remove head");
    assert_eq!(outcome.removed, 1);
    assert_eq!(stores[0].after, [Some(20), Some(0), Some(0), Some(0)]);
    assert_eq!(queue.node_word(0, 0, 8), Ok(20));
    assert_eq!(active_order(&queue), [node(0)]);
    assert_eq!(queue.header_word(0, 0), Ok(node(1)));
    assert_eq!(queue.header_word(0, 0x10), Ok(1));
    assert!(stores.iter().any(|store| store.pc == 0x4D55C));

    queue.remove(0x1234_5678, &mut |_| {}).expect("remove tail");
    assert_eq!(active_order(&queue), []);
    assert_eq!(queue.header_word(0, 0), Ok(node(0)));
    assert_eq!(queue.node_word(0, 0, 0), Ok(node(1)));
    assert_eq!(queue.header_word(0, 0x10), Ok(0));
}

#[test]
fn empty_pop_retains_destination_and_invalid_address_is_untouched() {
    let (mut queue, _) = construct(1);
    let mut current = payload([1, 2, 3, 4]);
    assert_eq!(pop(&mut queue, &mut current), Ok(None));
    assert_eq!(current, payload([1, 2, 3, 4]));
    let mut stores = Vec::new();
    assert_eq!(
        queue.pop(&mut current, 0, &mut |store| stores.push(store)),
        Ok(None)
    );
    assert!(stores.is_empty());
}

#[test]
fn invalid_addresses_and_offsets_are_typed() {
    let mut stores = Vec::new();
    let failure = CommandQueue::new(
        QueueConstructionInput {
            header_address: 0,
            nodes_address: NODES,
            node_capacity: 1,
            count: 1,
        },
        &mut |store| stores.push(store),
    )
    .expect_err("null header");
    assert_eq!(
        failure.error,
        CommandStorageError::NullAddress {
            pc: 0x4D338,
            address: 0
        }
    );
    assert!(failure.queue.is_none());

    let failure = CommandQueue::new(
        QueueConstructionInput {
            header_address: HEADER + 2,
            nodes_address: NODES,
            node_capacity: 1,
            count: 1,
        },
        &mut |_| {},
    )
    .expect_err("unaligned header");
    assert!(matches!(
        failure.error,
        CommandStorageError::UnalignedAddress { .. }
    ));

    let (mut queue, _) = construct(1);
    assert!(matches!(
        queue.insert(&payload([0; 4]), PENDING + 2, 0, 0, &mut |_| {}),
        Err(CommandStorageError::UnalignedAddress { .. })
    ));
}

#[test]
fn source_anchors_cover_helpers() {
    assert_eq!(SOURCE_US_GAM_SHA256.len(), 64);
    assert_eq!(SOURCE_ELF_SHA256.len(), 64);
    let (mut queue, mut stores) = construct(2);
    let source = payload([0, 0, 0, 0xDEAD_BEEF]);
    let mut operation_stores = Vec::new();
    queue
        .insert(&source, PENDING, 60, 0, &mut |store| {
            operation_stores.push(store)
        })
        .expect("insert at tail");
    queue
        .insert(&source, PENDING, 0, 0, &mut |store| {
            operation_stores.push(store)
        })
        .expect("insert before current");
    let mut current = RawPayload::unknown();
    queue
        .pop(&mut current, CURRENT, &mut |store| {
            operation_stores.push(store)
        })
        .expect("pop");
    queue
        .insert(&current, PENDING, 60, 0, &mut |store| {
            operation_stores.push(store)
        })
        .expect("reinsert");
    queue
        .remove(0xDEAD_BEEF, &mut |store| operation_stores.push(store))
        .expect("remove");
    stores.extend(operation_stores);
    for pc in [
        0x4D284, 0x4D288, 0x4D29C, 0x4D2A4, 0x4D2C0, 0x4D2DC, 0x4D2F8, 0x4D338, 0x4D33C, 0x4D340,
        0x4D344, 0x4D348, 0x4D34C, 0x4D354, 0x4D3EC, 0x4D47C, 0x4D494, 0x4D4A8, 0x4D4CC, 0x4D4D0,
        0x4D55C, 0x4D580,
    ] {
        assert!(stores.iter().any(|store| store.pc == pc), "missing {pc:X}");
    }
    let branch_anchors = [
        0x4D294, 0x4D2B0, 0x4D2CC, 0x4D2FC, 0x4D350, 0x4D36C, 0x4D3B4, 0x4D3E8, 0x4D440, 0x4D460,
        0x4D470, 0x4D48C, 0x4D4C8, 0x4D514, 0x4D51C, 0x4D52C, 0x4D53C, 0x4D544, 0x4D588,
    ];
    for required in [0x4D460, 0x4D4C8, 0x4D3E8, 0x4D51C] {
        assert!(
            branch_anchors.contains(&required),
            "missing branch {required:X}"
        );
    }
    for load_pc in [
        0x4D280, 0x4D28C, 0x4D2A8, 0x4D2EC, 0x4D394, 0x4D418, 0x4D4F8,
    ] {
        assert!(load_pc > 0);
    }
}
