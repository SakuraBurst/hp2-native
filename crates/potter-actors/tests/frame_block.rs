#![allow(clippy::unwrap_used)]

use hp2_potter_actors::actor::Block;
use hp2_potter_actors::actor_init::DpsxOffset;
use hp2_potter_actors::initial_objects::{FrameBlocks, FramePayloadValue, SecondaryFrameAddress};
use hp2_potter_actors::value::{Ptr, Value};

#[test]
fn frame_backed_block_has_one_mutable_owner_for_word_and_byte_aliases() {
    let mut frames = FrameBlocks::reset_with_guest_base(64, 0x1000).unwrap();
    let first = frames.allocate(8).unwrap();
    let first_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: first.id,
            word: 0,
        })
        .unwrap();
    let second = frames.allocate(4).unwrap();
    let second_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: second.id,
            word: 0,
        })
        .unwrap();
    assert_eq!(first_address, 0x100C);
    assert_eq!(second_address, 0x1038);

    let mut block = Block::from_frame_blocks(frames, "test frame block");
    assert_eq!(block.len_bytes(), 256);
    assert!(block.words().is_empty());
    block.set_u32(0x0C, 0x1122_3344).unwrap();
    block.set_u8(0x0D, 0xAA).unwrap();
    block.set_u32(0x38, 0xDEAD_BEEF).unwrap();

    let owner = block.frame_blocks().unwrap();
    assert_eq!(
        owner.read_word(first_address),
        Ok(FramePayloadValue::Word(0x1122_AA44))
    );
    assert_eq!(
        owner.read_word(second_address),
        Ok(FramePayloadValue::Word(0xDEAD_BEEF))
    );
    assert_eq!(block.u32(0x0C), Ok(0x1122_AA44));
    assert_eq!(block.u8(0x0D), Ok(0xAA));
}

#[test]
fn frame_backed_block_preserves_typed_values_and_residual_errors() {
    let mut frames = FrameBlocks::reset_with_guest_base(32, 0x2000).unwrap();
    let allocation = frames.allocate(4).unwrap();
    let address = frames
        .guest_address(SecondaryFrameAddress {
            frame: allocation.id,
            word: 0,
        })
        .unwrap();
    assert!(frames.read_word(address).is_err());
    let mut block = Block::from_frame_blocks(frames, "test typed frame block");
    assert!(block.value(0x0C).is_err());

    block
        .set_value(0x0C, Value::Ptr(Ptr::Dpsx(0x612FC)))
        .unwrap();
    assert_eq!(block.value(0x0C), Ok(Value::Ptr(Ptr::Dpsx(0x612FC))));
    assert!(block.u32(0x0C).is_err());
    assert!(block.u8(0x0C).is_err());
    assert_eq!(
        block.frame_blocks().unwrap().read_word(address),
        Ok(FramePayloadValue::Dpsx(DpsxOffset(0x612FC)))
    );
    block
        .set_value(0x0C, Value::Ptr(Ptr::Initial(0x8485C)))
        .unwrap();
    assert_eq!(block.value(0x0C), Ok(Value::Ptr(Ptr::Initial(0x8485C))));
    assert_eq!(
        block.frame_blocks().unwrap().read_word(address),
        Ok(FramePayloadValue::Handle(Ptr::Initial(0x8485C)))
    );
}

#[test]
fn ordinary_inline_blocks_keep_their_previous_representation() {
    let mut block = Block::from_words(vec![Value::Int(0x1234_5678)], "ordinary");
    assert!(block.frame_blocks().is_none());
    assert_eq!(block.words(), &[Value::Int(0x1234_5678)]);
    block.set_u8(1, 0xAB).unwrap();
    assert_eq!(block.u32(0), Ok(0x1234_AB78));
}

fn residual_frame_block() -> Block {
    let mut frames = FrameBlocks::reset_with_guest_base(32, 0x2000).unwrap();
    frames.allocate(4).unwrap();
    Block::from_frame_blocks(frames, "reviewed residual frame")
}

#[test]
fn frame_backed_lw_rejects_each_unaligned_byte_offset() {
    let mut block = residual_frame_block();
    block.set_u32(0x0C, 0x1122_3344).unwrap();
    for offset in [0x0D, 0x0E, 0x0F] {
        assert!(block.u32(offset).is_err(), "unaligned lw at {offset:#x}");
        assert!(
            block.i32(offset).is_err(),
            "unaligned signed lw at {offset:#x}"
        );
    }
}

#[test]
fn frame_backed_equality_includes_partial_known_byte_values() {
    let mut changed = residual_frame_block();
    let unknown = changed.clone();
    changed.set_u8(0x0C, 0xAA).unwrap();
    assert_eq!(changed.u8(0x0C), Ok(0xAA));
    assert!(unknown.u8(0x0C).is_err());
    assert_ne!(changed, unknown, "known byte is observable state");
    let first = changed.clone();
    changed.set_u8(0x0C, 0xBB).unwrap();
    assert_ne!(
        changed, first,
        "partial known byte value is observable state"
    );
    assert_eq!(first.u8(0x0C), Ok(0xAA), "clone is an independent owner");
}

#[test]
fn frame_backed_halfword_reads_only_its_two_known_bytes() {
    let mut block = residual_frame_block();
    block.set_u8(0x0C, 0x12).unwrap();
    block.set_u8(0x0D, 0x80).unwrap();
    assert_eq!(block.u16(0x0C), Ok(0x8012));
    assert_eq!(block.i16(0x0C), Ok(-32750));
    assert!(block.u16(0x0E).is_err());
    assert!(block.u32(0x0C).is_err());
}

#[test]
fn frame_backed_halfword_store_defines_only_its_two_bytes() {
    let mut block = residual_frame_block();
    block.set_u16(0x0E, 0xABCD).unwrap();
    assert_eq!(block.u8(0x0E), Ok(0xCD));
    assert_eq!(block.u8(0x0F), Ok(0xAB));
    assert_eq!(block.u16(0x0E), Ok(0xABCD));
    assert!(block.u8(0x0C).is_err());
    assert!(block.u8(0x0D).is_err());
    assert!(block.u32(0x0C).is_err());
}

#[test]
fn frame_backed_subword_store_rejects_typed_pointer_without_mutation() {
    let mut block = residual_frame_block();
    block
        .set_value(0x0C, Value::Ptr(Ptr::Dpsx(0x612FC)))
        .unwrap();
    let before = block.clone();
    assert!(block.set_u8(0x0D, 0xAA).is_err());
    assert_eq!(block, before);
    assert!(block.set_u16(0x0E, 0xBBBB).is_err());
    assert_eq!(block, before);
    assert_eq!(block.value(0x0C), Ok(Value::Ptr(Ptr::Dpsx(0x612FC))));
}

#[test]
fn frame_backed_partial_copy_keeps_three_byte_prefix_and_distinct_clone() {
    let mut frames = FrameBlocks::reset_with_guest_base(32, 0x2000).unwrap();
    let source = frames.allocate(2).unwrap();
    let destination = frames.allocate(2).unwrap();
    let source_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: source.id,
            word: 0,
        })
        .unwrap();
    let destination_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: destination.id,
            word: 0,
        })
        .unwrap();
    for (byte, value) in [0x12, 0x34, 0x56].into_iter().enumerate() {
        frames
            .write_byte(source_address + byte as u32, value)
            .unwrap();
    }
    let mut block = Block::from_frame_blocks(frames, "partial copy frame");
    let before = block.clone();
    let mut writes = Vec::new();
    let result = block.frame_blocks_mut().unwrap().copy_bytes_observed(
        source_address,
        destination_address,
        4,
        |write| writes.push(write),
    );
    assert!(matches!(
        result,
        Err(hp2_potter_actors::initial_objects::FrameError::Copy {
            copied_bytes: 3,
            ..
        })
    ));
    assert_eq!(writes.len(), 3);
    for (byte, value) in [0x12, 0x34, 0x56].into_iter().enumerate() {
        let offset = destination_address - 0x2000 + byte as u32;
        assert_eq!(block.u8(offset), Ok(value));
        assert!(before.u8(offset).is_err());
    }
    assert!(block.u8(destination_address - 0x2000 + 3).is_err());
    assert_ne!(block, before);
}

#[test]
fn frame_backed_copy_rejects_pointer_destination_before_first_store() {
    let mut frames = FrameBlocks::reset_with_guest_base(32, 0x2000).unwrap();
    let source = frames.allocate(1).unwrap();
    let destination = frames.allocate(1).unwrap();
    let source_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: source.id,
            word: 0,
        })
        .unwrap();
    let destination_address = frames
        .guest_address(SecondaryFrameAddress {
            frame: destination.id,
            word: 0,
        })
        .unwrap();
    frames.write_word(source_address, 0x1234_5678).unwrap();
    frames
        .write_word_value(
            destination_address,
            FramePayloadValue::Handle(Ptr::Initial(0x8485C)),
        )
        .unwrap();
    let before = frames.clone();
    let mut writes = Vec::new();
    let result = frames.copy_bytes_observed(source_address, destination_address, 4, |write| {
        writes.push(write)
    });
    assert!(
        matches!(result, Err(hp2_potter_actors::initial_objects::FrameError::Copy {
        copied_bytes: 0, source
    }) if matches!(*source, hp2_potter_actors::initial_objects::FrameError::NonScalarPayload { .. }))
    );
    assert!(writes.is_empty());
    assert_eq!(frames, before);
}
