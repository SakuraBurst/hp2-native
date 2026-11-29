#![allow(clippy::unwrap_used)]

use hp2_potter_actors::actor::Block;
use hp2_potter_actors::value::{Ptr, Value};

#[test]
fn constructor_halfwords_do_not_establish_adjacent_residual_bytes() {
    let mut object = Block::unknown(0x16C, "constructor object");
    object.set_u16(0xEE, 0).unwrap();
    object.set_u16(0xF4, 0xFFFE).unwrap();
    object.set_u8(0x106, 0).unwrap();
    assert_eq!(object.u16(0xEE).unwrap(), 0);
    assert_eq!(object.i16(0xF4).unwrap(), -2);
    assert_eq!(object.u8(0x106).unwrap(), 0);
    assert!(object.u16(0xEC).is_err());
    assert!(object.u32(0xEC).is_err());
    assert!(object.u16(0xF6).is_err());
    assert!(object.value(0xF4).is_err());
    assert!(object.u8(0x107).is_err());
    assert!(object.u16(0x106).is_err());
    assert!(object.u8(0x16C).is_err());
}

#[test]
fn overlapping_scalar_stores_preserve_each_known_lane() {
    let mut block = Block::unknown(8, "partial scalar");
    block.set_u8(0, 0x12).unwrap();
    block.set_u16(2, 0x7856).unwrap();
    assert!(block.u32(0).is_err());
    assert_eq!(block.known_bytes().unwrap(), &[0b1101, 0]);
    block.set_u8(1, 0x34).unwrap();
    assert_eq!(block.u32(0).unwrap(), 0x7856_3412);
    block.set_u16(0, 0xABCD).unwrap();
    assert_eq!(block.u32(0).unwrap(), 0x7856_ABCD);
    assert!(block.u32(4).is_err());
    assert!(block.set_u16(1, 0).is_err());
    assert!(block.set_u32(2, 0).is_err());
    assert_eq!(block.u32(0).unwrap(), 0x7856_ABCD);
}

#[test]
fn typed_pointer_stores_define_one_word_and_reject_partial_scalar_overwrite() {
    let mut block = Block::unknown(8, "typed fields");
    let pointer = Value::Ptr(Ptr::Dpsx(0x77C4C));
    block.set_value(0, pointer).unwrap();
    assert_eq!(block.value(0).unwrap(), pointer);
    assert_eq!(block.known_bytes().unwrap(), &[15, 0]);
    let before = block.clone();
    assert!(block.set_u8(1, 0).is_err());
    assert!(block.set_u16(2, 0).is_err());
    assert_eq!(block, before);
    assert!(block.u32(0).is_err());
    block.set_u32(0, 0).unwrap();
    assert_eq!(block.ptr(0).unwrap(), None);
    assert!(block.ptr(4).is_err());
}

#[test]
fn unknown_zero_bits_are_not_equal_to_known_zero_input() {
    let unknown = Block::unknown(4, "object");
    let known = Block::zeroed(4, "object");
    assert_eq!(unknown.words(), known.words());
    assert_ne!(unknown, known);
    assert!(unknown.value(0).is_err());
    assert_eq!(known.value(0).unwrap(), Value::ZERO);
}
