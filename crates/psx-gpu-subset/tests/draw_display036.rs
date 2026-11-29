use hp2_psx_gpu_subset::{Device, DitherSetting, GpuError, Provenance, Vram};

fn device(mode: u8, dfe: bool) -> Device {
    let mut gpu = Device::new(Vram::new(), DitherSetting::GameDependent);
    gpu.write_control(0).unwrap();
    gpu.write_control(0x08000000 | u32::from(mode)).unwrap();
    for word in [
        0xE3000000,
        0xE407FFFF,
        0xE1000000 | if dfe { 0x400 } else { 0 },
    ] {
        gpu.write_data(word).unwrap();
    }
    gpu
}
fn submit(gpu: &mut Device, words: &[u32]) -> Result<(), GpuError> {
    for &word in words {
        gpu.write_data(word)?;
    }
    Ok(())
}
#[test]
fn reached_progressive_draw_to_display_writes_both_rows_for_fill_and_rect() {
    for dfe in [false, true] {
        let mut gpu = device(2, dfe);
        submit(&mut gpu, &[0x020000FF, 0, 0x00020010]).unwrap();
        submit(&mut gpu, &[0x6000FF00, 0x00040011, 0x00020003]).unwrap();
        let vram = gpu.stream().unwrap().gpu().vram();
        assert_eq!(vram.word(0, 0), Some(31));
        assert_eq!(vram.word(0, 1), Some(31));
        assert_eq!(vram.word(17, 4), Some(31 << 5));
        assert_eq!(vram.word(17, 5), Some(31 << 5));
    }
}
#[test]
fn unsupported_parity_is_checked_at_drawing_with_no_pixel_writes_and_terminal_prefix() {
    for packet in [
        vec![0x020000FF, 0, 0x00020010],
        vec![0x600000FF, 0, 0x00020003],
        vec![0x64808080, 0, 0, 0x00020003],
        vec![
            0x2C808080, 0, 0, 4, 0x01000000, 0x00040000, 0, 0x00040004, 0,
        ],
    ] {
        let mut gpu = device(2, false);
        gpu.write_control(0x08000024).unwrap(); // E1 was legal when received; the new mode affects draw.
        let error = submit(&mut gpu, &packet).unwrap_err();
        assert!(matches!(
            error,
            GpuError::Unsupported {
                what: "NTSC 480i row skipping with draw-to-display disabled",
                value: 0x24
            }
        ));
        let stream = gpu.stream().unwrap();
        assert_eq!(stream.pending_words(), packet);
        assert_eq!(
            stream.gpu().vram().provenance(0, 0),
            Some(Provenance::Unwritten)
        );
        assert!(gpu.write_data(0).is_err());
    }
}
#[test]
fn polygon_status_does_not_replace_dfe_and_reset_clears_the_independent_flag() {
    let mut gpu = device(0x24, true);
    // Degenerate Direct15 polygon updates GPUSTAT tpage but has no texel reads or pixels.
    submit(&mut gpu, &[0x2C808080, 0, 0, 0, 0x01000000, 0, 0, 0, 0]).unwrap();
    assert_eq!(gpu.status_bits(0x400).unwrap(), 0);
    submit(&mut gpu, &[0x020000FF, 0, 0x00020010]).unwrap();
    assert_eq!(gpu.stream().unwrap().gpu().vram().word(0, 1), Some(31));
    gpu.write_control(0).unwrap();
    gpu.write_control(0x08000024).unwrap();
    assert!(submit(&mut gpu, &[0x020000FF, 0, 0x00020010]).is_err());
}
#[test]
fn precise_parity_condition_does_not_gate_image_upload_or_nonmatching_modes() {
    for mode in [0, 2, 4, 8, 0x20, 0x28] {
        let mut gpu = device(mode, false);
        submit(&mut gpu, &[0x020000FF, 0, 0x00020010]).unwrap();
    }
    let mut gpu = device(0x24, false);
    submit(&mut gpu, &[0xA0000000, 0, 0x00010002, 0x43211234]).unwrap();
    assert_eq!(gpu.stream().unwrap().gpu().vram().word(0, 0), Some(0x1234));
    assert_eq!(gpu.stream().unwrap().gpu().vram().word(1, 0), Some(0x4321));
}
