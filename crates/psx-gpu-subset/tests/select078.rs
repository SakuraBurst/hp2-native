//! Select status page reaches wrapped image writes and half-blended texture sprites.
use hp2_psx_gpu_subset::{DitherSetting, Gp0Stream, Gpu, Provenance, Rect, Vram, decode_all};
#[test]
fn transfer_wraps_both_axes_without_carry_and_preserves_unknown_validity() {
    let mut v = Vram::new();
    v.write_transfer(
        Rect {
            x: 1023,
            y: 511,
            w: 2,
            h: 2,
        },
        &[Some(1), Some(2), None, Some(4)],
    )
    .unwrap();
    assert_eq!(v.word(1023, 511), Some(1));
    assert_eq!(v.word(0, 511), Some(2));
    assert_eq!(v.word(0, 0), Some(4));
    assert_eq!(v.provenance(1023, 0), Some(Provenance::Unwritten));
    assert_eq!(v.provenance(1, 0), Some(Provenance::Unwritten));
    let before = v.words().to_vec();
    assert!(
        v.write_transfer(
            Rect {
                x: 1024,
                y: 0,
                w: 1,
                h: 1
            },
            &[Some(99)]
        )
        .is_err()
    );
    assert!(
        v.write_transfer(
            Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 1
            },
            &[Some(99)]
        )
        .is_err()
    );
    assert_eq!(v.words(), before);
}
#[test]
fn gp0_wrapped_upload_keeps_packet_order_and_odd_padding() {
    let mut stream = Gp0Stream::new(Gpu::new(Vram::new(), DitherSetting::Off));
    for word in [0xA0000000, 511 << 16 | 1023, 2 << 16 | 1, 0x12340042] {
        stream.write_word(word).unwrap();
    }
    assert_eq!(stream.gpu().vram().word(1023, 511), Some(0x42));
    assert_eq!(stream.gpu().vram().word(1023, 0), Some(0x1234));
    assert!(stream.pending_words().is_empty());
}
#[test]
fn status_sprite_averages_only_texels_with_the_mask_bit() {
    let mut v = Vram::new();
    v.write_rect(
        Rect {
            x: 0,
            y: 0,
            w: 2,
            h: 1,
        },
        &[0x001F, 0x001F],
    )
    .unwrap();
    v.write_rect(
        Rect {
            x: 16,
            y: 1,
            w: 1,
            h: 1,
        },
        &[0x0001],
    )
    .unwrap();
    v.write_rect(
        Rect {
            x: 16,
            y: 2,
            w: 2,
            h: 1,
        },
        &[0, 0x83E0],
    )
    .unwrap();
    let mut gpu = Gpu::new(v, DitherSetting::Off);
    for command in decode_all(&[
        0xE1000000,
        0xE3000000,
        0xE4000401,
        0x66808080,
        0,
        ((2 << 6 | 1) << 16) | 0x000140,
        0x00010001,
    ])
    .unwrap()
    {
        gpu.execute(&command).unwrap();
    }
    assert_eq!(gpu.vram().word(0, 0), Some(0x8000 | 15 | (15 << 5)));
    assert_eq!(gpu.vram().word(1, 0), Some(0x001F));
}

#[test]
fn rgb24_scanout_keeps_byte_order_and_wraps_without_rgb5_quantization() {
    use hp2_psx_gpu_subset::{Rect, Vram};
    let mut v = Vram::new();
    assert!(v.display_rgb24(1023, 511, 2, 2).is_err());
    v.write_transfer(
        Rect {
            x: 1023,
            y: 511,
            w: 3,
            h: 2,
        },
        &[
            Some(0x0201),
            Some(0x0403),
            Some(0x0605),
            Some(0x0807),
            Some(0x0a09),
            Some(0x0c0b),
        ],
    )
    .unwrap();
    assert_eq!(
        v.display_rgb24(1023, 511, 2, 2).unwrap(),
        (1..=12).collect::<Vec<u8>>()
    );
    assert!(v.display_rgb24(0, 0, 683, 1).is_err());
}
