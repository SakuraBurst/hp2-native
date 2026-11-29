use hp2_psx_gpu_subset::{DitherSetting, Gp0Stream, Gpu, Rect, Vram, decode_all};

fn stream() -> Gp0Stream {
    Gp0Stream::new(Gpu::new(Vram::new(), DitherSetting::GameDependent))
}
#[test]
fn split_commands_keep_one_receiver_and_execute_only_when_complete() {
    // Three supported commands; fill parameters deliberately span separate caller submissions.
    let words = [0xE1000200, 0x020000FF, 0x00020020, 0x00010010, 0];
    let mut direct = Gpu::new(Vram::new(), DitherSetting::GameDependent);
    for command in decode_all(&words).unwrap() {
        direct.execute(&command).unwrap();
    }
    let mut owner = stream();
    owner.write_word(words[0]).unwrap();
    owner.write_word(words[1]).unwrap();
    assert_eq!(owner.completed_commands(), 1);
    assert_eq!(owner.pending_words(), &words[1..2]);
    assert_eq!(
        owner.gpu().vram().provenance(32, 2),
        Some(hp2_psx_gpu_subset::Provenance::Unwritten)
    );
    for word in &words[2..] {
        owner.write_word(*word).unwrap();
    }
    assert_eq!(owner.completed_commands(), 3);
    assert!(owner.pending_words().is_empty());
    assert_eq!(owner.gpu().vram().words(), direct.vram().words());
    assert_eq!(owner.gpu().vram().word(32, 2), Some(31));
}
#[test]
fn malformed_next_command_keeps_prior_effects_and_forbids_retry() {
    let mut owner = stream();
    owner.write_word(0xE1000200).unwrap();
    assert!(owner.write_word(0xFF000000).is_err());
    assert_eq!(owner.pending_words(), &[0xFF000000]);
    assert_eq!(owner.completed_commands(), 1);
    assert_eq!(owner.gpu().status_tpage_bits(), 0x200);
    assert!(owner.write_word(0).is_err());
    assert_eq!(owner.pending_words(), &[0xFF000000]);
}
#[test]
fn polygon_prefix_exposes_real_request_gate_and_cannot_be_bypassed_by_image_upload() {
    let mut owner = stream();
    owner.write_word(0x280000FF).unwrap();
    assert!(owner.partial_polygon());
    assert!(
        owner
            .load_image(
                Rect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1
                },
                &[Some(0)]
            )
            .is_err()
    );
    assert_eq!(owner.pending_words(), &[0x280000FF]);
    assert_eq!(owner.completed_commands(), 0);
    // No triangle draws because the reset drawing area excludes this quad.
    for word in [0x00020002, 0x00020004, 0x00040002, 0x00040004] {
        owner.write_word(word).unwrap();
    }
    assert!(!owner.partial_polygon());
    assert_eq!(owner.completed_commands(), 1);
}
#[test]
fn explicit_image_boundary_preserves_unknown_pixels_and_actual_vram_owner() {
    let mut owner = stream();
    let rectangle = Rect {
        x: 20,
        y: 30,
        w: 2,
        h: 1,
    };
    owner.load_image(rectangle, &[Some(0x1234), None]).unwrap();
    assert_eq!(owner.gpu().vram().word(20, 30), Some(0x1234));
    assert_eq!(
        owner.gpu().vram().provenance(21, 30),
        Some(hp2_psx_gpu_subset::Provenance::Unwritten)
    );
    assert_eq!(owner.into_gpu().vram().word(20, 30), Some(0x1234));
}

#[test]
fn upload_header_and_payload_cross_submissions_without_early_vram_commit() {
    let mut s = stream();
    s.load_image(
        Rect {
            x: 20,
            y: 30,
            w: 3,
            h: 1,
        },
        &[Some(1), Some(2), Some(3)],
    )
    .unwrap();
    for w in [0xA0000000, 0x001E0014, 0x00010003] {
        s.write_word(w).unwrap();
    }
    assert_eq!(s.pending_image_pixels(), Some([].as_slice()));
    s.write_image_word([Some(0x1234), None]).unwrap();
    assert_eq!(s.gpu().vram().word(20, 30), Some(1));
    assert_eq!(s.completed_commands(), 0);
    s.write_image_word([Some(0x5678), Some(0xDEAD)]).unwrap(); // odd padding is consumed, not a command
    assert_eq!(s.gpu().vram().word(20, 30), Some(0x1234));
    assert_eq!(
        s.gpu().vram().provenance(21, 30),
        Some(hp2_psx_gpu_subset::Provenance::Unwritten)
    );
    assert_eq!(s.gpu().vram().word(22, 30), Some(0x5678));
    assert_eq!(s.completed_commands(), 1);
    assert!(s.pending_words().is_empty());
    s.write_word(0xE1000200).unwrap();
    assert_eq!(s.completed_commands(), 2);
}
#[test]
fn upload_size_uses_copy_masks_and_unknown_pixels_cannot_be_command_headers() {
    let mut s = stream();
    for w in [0xA0000000, 0, 0x02010401] {
        s.write_word(w).unwrap();
    }
    s.write_word(0x88881234).unwrap();
    assert_eq!(s.gpu().vram().word(0, 0), Some(0x1234));
    assert_eq!(s.completed_commands(), 1);
    assert!(s.write_image_word([None, None]).is_err());
    assert!(s.is_terminal());
    assert!(s.write_word(0).is_err());
    let mut s = stream();
    for w in [0xA0000000, 0] {
        s.write_word(w).unwrap();
    }
    s.write_word(0).unwrap(); // zero dimensions encode 1024×512, not an empty transfer
    s.write_word(0x22221111).unwrap();
    assert_eq!(s.pending_image_pixels().unwrap().len(), 2);
    assert_eq!(s.completed_commands(), 0);
}
#[test]
fn wrapped_upload_completes_and_full_reset_discards_partial_payload() {
    let mut s = stream();
    for w in [0xA0000000, 0x01FF03FF] {
        s.write_word(w).unwrap();
    }
    s.write_word(0x00010002).unwrap();
    assert_eq!(s.pending_words(), &[0xA0000000, 0x01FF03FF, 0x00010002]);
    s.write_word(0x22221111).unwrap();
    assert_eq!(s.gpu().vram().word(1023, 511), Some(0x1111));
    assert_eq!(s.gpu().vram().word(0, 511), Some(0x2222));
    assert!(!s.is_terminal());
    let mut d = hp2_psx_gpu_subset::Device::new(Vram::new(), DitherSetting::GameDependent);
    d.write_control(0).unwrap();
    for w in [0xA0000000, 0, 0x00010004, 0x22221111] {
        d.write_data(w).unwrap();
    }
    d.write_control(0).unwrap();
    assert!(d.stream().unwrap().pending_image_pixels().is_none());
    assert_eq!(
        d.stream().unwrap().gpu().vram().provenance(0, 0),
        Some(hp2_psx_gpu_subset::Provenance::Unwritten)
    );
}
