//! Compressed frame release45660 uses the constructor allocator and rejects stale/interior handles.
#![allow(clippy::unwrap_used)]
use hp2_potter_actors::initial_objects::FrameBlocks;
use hp2_potter_actors::initial_script_calls::{InitialScriptCalls, NextCallError};
#[test]
fn release_compressed_payload_coalesces_and_reports_source_stores() {
    let mut frames = FrameBlocks::reset_with_guest_base(256, 0x100000).unwrap();
    let mut calls = InitialScriptCalls::new();
    let first = calls.op_1ad(&mut frames, &mut vec![4 << 12]).unwrap();
    let second = calls.op_1ad(&mut frames, &mut vec![7 << 12]).unwrap();
    let mut stores = Vec::new();
    for pointer in [first.compressed, second.compressed] {
        let mut stack = vec![0xAA, pointer];
        calls
            .op_1ae(&mut frames, &mut stack, |s| stores.push(s))
            .unwrap();
        assert_eq!(stack, [0xAA]);
    }
    assert_eq!(frames.remaining_words(), 253);
    assert!(
        stores
            .iter()
            .any(|s| s.pc == 0x48318 && s.width == 2 && s.value == 0)
    );
    assert!(stores.iter().any(|s| s.pc == 0x4839C));
}
#[test]
fn unknown_interior_and_stale_pointer_consume_only_operand_before_typed_error() {
    for variant in 0..3 {
        let mut frames = FrameBlocks::reset_with_guest_base(64, 0x100000).unwrap();
        let mut calls = InitialScriptCalls::new();
        let allocated = calls.op_1ad(&mut frames, &mut vec![4 << 12]).unwrap();
        let pointer = match variant {
            0 => 0,
            1 => allocated.compressed.wrapping_add(4 << 10),
            _ => {
                calls
                    .op_1ae(&mut frames, &mut vec![allocated.compressed], |_| {})
                    .unwrap();
                allocated.compressed
            }
        };
        let before = frames.remaining_words();
        let mut stack = vec![123, pointer];
        let mut stores = Vec::new();
        let error = calls
            .op_1ae(&mut frames, &mut stack, |s| stores.push(s))
            .unwrap_err();
        assert!(matches!(
            error,
            NextCallError::UnknownPointerOwner { .. }
                | NextCallError::PointerOutsideAllocation { .. }
                | NextCallError::PointerNotLive { .. }
        ));
        assert_eq!(stack, [123]);
        assert!(stores.is_empty());
        assert_eq!(frames.remaining_words(), before);
    }
}
