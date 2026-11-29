use hp2_psx_gpu_subset::{Device, DitherSetting, Provenance, RASTER_STATUS_MASK, Rect, Vram};

fn device() -> Device {
    Device::new(Vram::new(), DitherSetting::GameDependent)
}
fn reset() -> Device {
    let mut device = device();
    device.write_control(0).unwrap();
    device
}
#[test]
fn no_reset_state_is_fabricated_and_failed_upload_is_terminal() {
    let mut owner = device();
    assert!(owner.stream().is_none());
    assert!(owner.read_data().is_err());
    assert!(owner.status_bits(0x04000000).is_err());
    assert!(
        owner
            .load_image(
                Rect {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1
                },
                &[Some(1)]
            )
            .is_err()
    );
    assert!(owner.write_control(0).is_err());
    assert!(owner.stream().is_none());
}
#[test]
fn source_reset_retains_vram_but_resets_command_prefix_and_queries() {
    let mut owner = reset();
    owner
        .load_image(
            Rect {
                x: 7,
                y: 8,
                w: 2,
                h: 1,
            },
            &[Some(0x4567), None],
        )
        .unwrap();
    owner.write_data(0xE1000200).unwrap();
    owner.write_data(0xE3001234).unwrap();
    owner.write_control(0x10000003).unwrap();
    assert_eq!(owner.read_data().unwrap(), 0x1234);
    owner.write_data(0x280000FF).unwrap();
    owner.write_control(0).unwrap();
    assert_eq!(owner.status_bits(!RASTER_STATUS_MASK).unwrap(), 0x14802000);
    assert_eq!(owner.read_data().unwrap(), 0x400);
    assert_eq!(owner.control(8), Some(0x08000000));
    let stream = owner.stream().unwrap();
    assert!(stream.pending_words().is_empty());
    assert_eq!(stream.completed_commands(), 0);
    assert_eq!(stream.gpu().vram().word(7, 8), Some(0x4567));
    assert_eq!(
        stream.gpu().vram().provenance(8, 8),
        Some(Provenance::Unwritten)
    );
    owner.write_control(0x10000003).unwrap();
    assert_eq!(owner.read_data().unwrap(), 0);
}
#[test]
fn raw_environment_queries_and_unimplemented_query_retain_actual_data_word() {
    let mut owner = reset();
    // The pinned core's query seven leaves the existing result; it does not return GPU version 2.
    owner.write_control(0x10000007).unwrap();
    assert_eq!(owner.read_data().unwrap(), 0x400);
    for (word, query, expected) in [
        (0xE2000000, 2, 0),
        (0xE3ABCDEF, 3, 0xBCDEF),
        (0xE4123456, 4, 0x23456),
        (0xE5ABCDEF, 5, 0x2BCDEF),
    ] {
        owner.write_data(word).unwrap();
        owner.write_control(0x10000000 | query).unwrap();
        assert_eq!(owner.read_data().unwrap(), expected);
        owner.write_control(0x10000007).unwrap();
        assert_eq!(owner.read_data().unwrap(), expected);
    }
}
#[test]
fn gp1_clear_fifo_is_empty_in_pinned_soft_core_and_dma_gate_reads_do_not_progress() {
    let mut owner = reset();
    owner.write_control(0x04000002).unwrap();
    assert_eq!(owner.status_bits(0x14000000).unwrap(), 0x14000000);
    owner.write_data(0x280000FF).unwrap();
    owner.write_control(0x01000000).unwrap();
    for _ in 0..3 {
        assert_eq!(owner.status_bits(0x14000000).unwrap(), 0x04000000);
        assert_eq!(owner.stream().unwrap().pending_words(), &[0x280000FF]);
    }
    for word in [0x00020002, 0x00020004, 0x00040002, 0x00040004] {
        owner.write_data(word).unwrap();
    }
    assert_eq!(owner.status_bits(0x14000000).unwrap(), 0x14000000);
    owner.write_control(0x04000001).unwrap();
    assert_eq!(owner.status_bits(0x62000000).unwrap(), 0x22000000);
}
#[test]
fn source_mode_decode_and_masked_raster_boundary() {
    let mut owner = reset();
    owner.write_control(0x03000000).unwrap();
    assert_eq!(owner.status_bits(0x00800000).unwrap(), 0);
    owner.write_data(0xE1000200).unwrap();
    for mode in 0u32..128 {
        owner.write_control(0x08000000 | mode).unwrap();
        // Independent bit mapping: GP1 0,1,6 -> status17,18,16; 2,3,4 -> status19,20,21.
        let expected = ((mode & 3) << 17) | ((mode & 0x40) << 10) | ((mode & 0x1C) << 17);
        assert_eq!(owner.status_bits(0x003F0000).unwrap(), expected);
        assert_eq!(owner.status_bits(0x7FF).unwrap(), 0x200);
        assert!(owner.status_bits(0x80400000).is_err());
    }
    owner.write_control(0x08000024).unwrap();
    assert!(owner.status_bits(0x2000).is_err());
    assert_eq!(owner.status_bits(0x04000000).unwrap(), 0x04000000);
}
#[test]
fn unsupported_command_keeps_completed_prefix_and_prevents_fake_reset_recovery() {
    let mut owner = reset();
    owner.write_data(0xE1000200).unwrap();
    assert!(owner.write_data(0xFF000000).is_err());
    assert_eq!(owner.stream().unwrap().pending_words(), &[0xFF000000]);
    assert_eq!(owner.status_bits(0x7FF).unwrap(), 0x200);
    assert!(owner.write_control(0).is_err());
    assert_eq!(owner.stream().unwrap().completed_commands(), 1);
}

#[test]
fn partial_command_before_reset_is_terminal_and_preserves_missing_device_state() {
    let mut d = Device::new(Vram::new(), DitherSetting::GameDependent);
    assert!(
        d.write_partial_data([Some(0), Some(0), None, Some(0x2C)])
            .is_err()
    );
    assert!(d.stream().is_none());
    assert!(d.write_control(0).is_err());
}
