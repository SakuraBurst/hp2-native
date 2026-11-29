#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
#[test]
fn decode_uses_loaded_header_and_light_payload_not_the_original_image() {
    if hp2_test_data::disc().is_none() {
        return;
    }
    let source =
        hp2_test_data::wad_chunk("T1L2M001.WAD", hp2_potter_static_world::wad::TAG_DPSX).unwrap();
    let parsed = hp2_potter_static_world::dpsx::DpsxWorld::parse(&source).unwrap();
    let mut actual = source.clone();
    for (&offset, &target) in &parsed.relocations {
        actual[offset as usize..offset as usize + 4]
            .copy_from_slice(&target.map_or(0, |v| 0x100000 + v).to_le_bytes());
    }
    // Separate synthetic mutation, never inserted into the continuous natural test.
    actual[parsed.world_header + 0x58..parsed.world_header + 0x5A]
        .copy_from_slice(&(-1234i16).to_le_bytes());
    let light = parsed.lights[0].range.start;
    actual[light + 20..light + 24].copy_from_slice(&0x1234ABCDu32.to_le_bytes());
    let decoded = decode_loaded(&actual, &source, &parsed).unwrap();
    assert_eq!(decoded.lights[0].words[5], 0x1234ABCD);
    assert_eq!(
        crate::lights::Lights::new(&decoded).unwrap().direction_base[0],
        -1234
    );
    assert_eq!(
        decoded.world_header_bytes,
        actual[parsed.world_header..parsed.world_header + 0x98]
    );
    assert_eq!(decoded.relocations, parsed.relocations);
    assert_ne!(decoded.lights[0], parsed.lights[0]);
}
