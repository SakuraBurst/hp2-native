use hp2_psx_gpu_subset::{DitherSetting, Gp0Stream, Gpu, GpuError, Rect, Vram};
fn receiver() -> Gp0Stream {
    let mut vram = Vram::new();
    vram.write_rect(
        Rect {
            x: 960,
            y: 448,
            w: 32,
            h: 32,
        },
        &vec![0x7FFF; 1024],
    )
    .unwrap();
    vram.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 32,
            h: 32,
        },
        &vec![0; 1024],
    )
    .unwrap();
    let mut gpu = Gpu::new(vram, DitherSetting::Off);
    for word in [0xE3000000, 0xE407FFFF] {
        gpu.execute(&hp2_psx_gpu_subset::decode(&[word]).unwrap().0)
            .unwrap();
    }
    Gp0Stream::new(gpu)
}
fn quad() -> [u32; 9] {
    [
        0x2C808080, 0x0014000A, 0x1234CC00, 0x00140014, 0x011FCC10, 0x001E000A, 0x5678DA00,
        0x001E0014, 0x9ABCDA10,
    ]
}
fn partial(word: u32) -> [Option<u8>; 4] {
    let [a, b, _, _] = word.to_le_bytes();
    [Some(a), Some(b), None, None]
}
#[test]
fn actual_direct_page_discards_only_clut_and_unused_uv_halves() {
    let words = quad();
    let mut partial_owner = receiver();
    let mut complete_owner = receiver();
    for (i, word) in words.into_iter().enumerate() {
        complete_owner.write_word(word).unwrap();
        if matches!(i, 2 | 6 | 8) {
            partial_owner.write_partial_word(partial(word)).unwrap();
        } else {
            partial_owner.write_word(word).unwrap();
        }
        if i == 6 {
            assert_eq!(partial_owner.pending_word_validity()[2], 0xFFFF);
            assert_eq!(partial_owner.pending_word_validity()[6], 0xFFFF);
            assert_eq!(partial_owner.completed_commands(), 0);
        }
    }
    assert_eq!(partial_owner.completed_commands(), 1);
    assert!(partial_owner.pending_word_validity().is_empty());
    assert_eq!(
        partial_owner.gpu().vram().words(),
        complete_owner.gpu().vram().words()
    );
    assert_eq!(partial_owner.gpu().vram().word(12, 22), Some(0x7FFF));
    for poison in [0, 0xFFFF, 0x803F] {
        let mut owner = receiver();
        for (i, mut word) in quad().into_iter().enumerate() {
            if matches!(i, 2 | 6 | 8) {
                word = (word & 0xFFFF) | (poison << 16);
            }
            owner.write_word(word).unwrap();
        }
        assert_eq!(
            partial_owner.gpu().vram().words(),
            owner.gpu().vram().words()
        );
    }
}
#[test]
fn indexed_clut_missing_uv_and_unknown_page_fail_before_any_raster_effect() {
    for variant in 0..3 {
        let mut owner = receiver();
        let before = owner.gpu().vram().words().to_vec();
        for (i, mut word) in quad().into_iter().enumerate() {
            if variant == 0 && i == 4 {
                word &= !0x01800000;
            }
            let mut bytes = word.to_le_bytes().map(Some);
            if matches!(i, 2 | 6 | 8) {
                bytes = partial(word);
            }
            if variant == 1 && i == 6 {
                bytes[0] = None;
            }
            if variant == 2 && i == 4 {
                bytes[3] = None;
            }
            let result = owner.write_partial_word(bytes);
            if i == 8 {
                assert!(matches!(result, Err(GpuError::UnknownCommandBits { .. })));
            } else {
                result.unwrap();
            }
        }
        assert!(owner.is_terminal());
        assert_eq!(owner.completed_commands(), 0);
        assert_eq!(owner.pending_words().len(), 9);
        assert_eq!(owner.gpu().vram().words(), before);
        assert!(owner.write_word(0).is_err());
        assert_eq!(owner.pending_words().len(), 9);
    }
}
#[test]
fn missing_opcode_or_environment_bits_are_never_padding() {
    let mut owner = receiver();
    assert!(
        owner
            .write_partial_word([Some(0), Some(0), Some(0), None])
            .is_err()
    );
    assert_eq!(owner.pending_word_validity(), &[0xFFFFFF]);
    let mut owner = receiver();
    assert!(
        owner
            .write_partial_word([Some(0), None, Some(0), Some(0xE1)])
            .is_err()
    );
    assert_eq!(owner.completed_commands(), 0);
}

fn gradient_quad() -> [u32; 8] {
    [
        0x3A000000, 0x0014000A, 0x00000000, 0x00140014, 0x00FFFFFF, 0x001E000A, 0x00FFFFFF,
        0x001E0014,
    ]
}

#[test]
fn striped_fade_discards_only_high_color_padding_and_preserves_validity() {
    let mut partial_owner = receiver();
    for (i, word) in gradient_quad().into_iter().enumerate() {
        let mut bytes = word.to_le_bytes().map(Some);
        if matches!(i, 2 | 4 | 6) {
            bytes[3] = None;
        }
        partial_owner.write_partial_word(bytes).unwrap();
        if i == 6 {
            assert_eq!(partial_owner.pending_word_validity()[2], 0xFFFFFF);
            assert_eq!(partial_owner.pending_word_validity()[6], 0xFFFFFF);
        }
    }
    assert_eq!(partial_owner.completed_commands(), 1);
    for padding in [0, 0xFF, 0x3A] {
        let mut complete_owner = receiver();
        for (i, mut word) in gradient_quad().into_iter().enumerate() {
            if matches!(i, 2 | 4 | 6) {
                word |= padding << 24;
            }
            complete_owner.write_word(word).unwrap();
        }
        assert_eq!(
            partial_owner.gpu().vram().words(),
            complete_owner.gpu().vram().words()
        );
    }
}

#[test]
fn striped_fade_unknown_rgb_and_xy_fail_before_rasterization() {
    for (missing_word, lane) in [(2, 0), (4, 1), (6, 2), (1, 3), (7, 0)] {
        let mut owner = receiver();
        let before = owner.gpu().vram().words().to_vec();
        for (i, word) in gradient_quad().into_iter().enumerate() {
            let mut bytes = word.to_le_bytes().map(Some);
            if matches!(i, 2 | 4 | 6) {
                bytes[3] = None;
            }
            if i == missing_word {
                bytes[lane] = None;
            }
            let result = owner.write_partial_word(bytes);
            if i == 7 {
                assert!(matches!(result, Err(GpuError::UnknownCommandBits { .. })));
            } else {
                result.unwrap();
            }
        }
        assert_eq!(owner.completed_commands(), 0);
        assert_eq!(owner.gpu().vram().words(), before);
    }
}

#[test]
fn death_overlay_semitransparent_quad_ignores_the_same_unused_uv_fields() {
    let mut words = quad();
    words[0] = 0x2E808080;
    let mut partial_owner = receiver();
    let mut complete_owner = receiver();
    for (i, word) in words.into_iter().enumerate() {
        complete_owner.write_word(word).unwrap();
        let bytes = if matches!(i, 2 | 6 | 8) {
            partial(word)
        } else {
            word.to_le_bytes().map(Some)
        };
        partial_owner.write_partial_word(bytes).unwrap();
    }
    assert_eq!(partial_owner.completed_commands(), 1);
    assert_eq!(
        partial_owner.gpu().vram().words(),
        complete_owner.gpu().vram().words()
    );
}
