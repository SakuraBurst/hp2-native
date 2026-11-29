//! Decoder behaviour on hand-built inputs.

use hp2_potter_boot_image::{
    BYTE_LEN, BootImage, HEIGHT, PIXEL_COUNT, ParseError, PixelWord, WIDTH, WORD_LEN,
};

/// An image whose pixel at index `i` holds the word `f(i)`.
fn image_bytes(f: impl Fn(usize) -> u16) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(BYTE_LEN);
    for i in 0..PIXEL_COUNT {
        bytes.extend_from_slice(&f(i).to_le_bytes());
    }
    bytes
}

fn index_word(i: usize) -> u16 {
    u16::try_from(i % 0x1_0000).unwrap()
}

#[test]
fn short_and_long_inputs_are_errors() {
    let full = vec![0_u8; BYTE_LEN + 2];
    for len in [
        0,
        1,
        2,
        BYTE_LEN - 2,
        BYTE_LEN - 1,
        BYTE_LEN + 1,
        BYTE_LEN + 2,
    ] {
        assert_eq!(
            BootImage::parse(&full[..len]),
            Err(ParseError::Length {
                expected: BYTE_LEN,
                actual: len
            }),
            "length {len}"
        );
    }
    assert!(BootImage::parse(&full[..BYTE_LEN]).is_ok());
}

#[test]
fn error_message_names_both_lengths() {
    let message = BootImage::parse(&[0; 3]).unwrap_err().to_string();
    assert!(message.contains("has 3 bytes"), "{message}");
    assert!(message.contains("expected exactly 245760"), "{message}");
}

#[test]
fn constants_match_the_confirmed_geometry() {
    assert_eq!((WIDTH, HEIGHT, WORD_LEN), (512, 240, 2));
    assert_eq!(BYTE_LEN, 0x3C000);
    assert_eq!(
        PIXEL_COUNT,
        usize::from(WIDTH).checked_mul(usize::from(HEIGHT)).unwrap()
    );
}

#[test]
fn words_are_little_endian() {
    let mut bytes = vec![0_u8; BYTE_LEN];
    bytes[0] = 0x34;
    bytes[1] = 0x12;
    bytes[BYTE_LEN - 2] = 0xCD;
    bytes[BYTE_LEN - 1] = 0xAB;
    let image = BootImage::parse(&bytes).unwrap();
    assert_eq!(image.pixel(0, 0).unwrap().raw(), 0x1234);
    assert_eq!(image.pixel(WIDTH - 1, HEIGHT - 1).unwrap().raw(), 0xABCD);
    assert_eq!(
        PixelWord::from_le_bytes([0x34, 0x12]),
        PixelWord::from_raw(0x1234)
    );
    assert_eq!(image.as_bytes(), &bytes[..]);
}

#[test]
fn pixels_are_row_major() {
    let bytes = image_bytes(index_word);
    let image = BootImage::parse(&bytes).unwrap();
    for (y, x) in [
        (0, 0),
        (0, 511),
        (1, 0),
        (1, 1),
        (127, 300),
        (239, 0),
        (239, 511),
    ] {
        let i = usize::from(y) * usize::from(WIDTH) + usize::from(x);
        assert_eq!(
            image.pixel(x, y).unwrap().raw(),
            index_word(i),
            "({x}, {y})"
        );
    }
    let all: Vec<u16> = image.pixels().map(PixelWord::raw).collect();
    assert_eq!(all.len(), PIXEL_COUNT);
    assert!(all.iter().enumerate().all(|(i, &w)| w == index_word(i)));
}

#[test]
fn coordinates_outside_the_image_are_none() {
    let bytes = vec![0_u8; BYTE_LEN];
    let image = BootImage::parse(&bytes).unwrap();
    assert!(image.pixel(WIDTH - 1, HEIGHT - 1).is_some());
    for (x, y) in [
        (WIDTH, 0),
        (0, HEIGHT),
        (WIDTH, HEIGHT),
        (u16::MAX, u16::MAX),
    ] {
        assert!(image.pixel(x, y).is_none(), "({x}, {y})");
    }
    assert!(image.row(HEIGHT).is_none());
    assert!(image.row(u16::MAX).is_none());
}

#[test]
fn rows_and_iterators() {
    let bytes = image_bytes(index_word);
    let image = BootImage::parse(&bytes).unwrap();
    let row = image.row(3).unwrap();
    assert_eq!(row.len(), usize::from(WIDTH));
    let words: Vec<u16> = row.map(PixelWord::raw).collect();
    assert_eq!(words.first(), Some(&index_word(3 * 512)));
    assert_eq!(words.last(), Some(&index_word(3 * 512 + 511)));
    let mut it = image.pixels();
    assert_eq!(it.len(), PIXEL_COUNT);
    assert_eq!(it.next_back().unwrap().raw(), index_word(PIXEL_COUNT - 1));
    assert_eq!(it.len(), PIXEL_COUNT - 1);
    let mut empty = image.row(0).unwrap();
    empty.by_ref().for_each(drop);
    assert!(empty.next().is_none());
    assert!(empty.next().is_none());
    assert_eq!((image.width(), image.height()), (WIDTH, HEIGHT));
}

#[test]
fn channel_extremes() {
    let cases: [(u16, (u8, u8, u8), bool); 9] = [
        (0x0000, (0, 0, 0), false),
        (0x001F, (31, 0, 0), false),
        (0x03E0, (0, 31, 0), false),
        (0x7C00, (0, 0, 31), false),
        (0x7FFF, (31, 31, 31), false),
        (0x8000, (0, 0, 0), true),
        (0xFFFF, (31, 31, 31), true),
        (0x0421, (1, 1, 1), false),
        (0x5294, (20, 20, 20), false),
    ];
    for (raw, (r, g, b), bit15) in cases {
        let w = PixelWord::from_raw(raw);
        assert_eq!(
            (w.red(), w.green(), w.blue(), w.bit15()),
            (r, g, b, bit15),
            "{raw:#06x}"
        );
        assert_eq!(w.raw(), raw);
    }
}

#[test]
fn channels_reassemble_the_low_15_bits_for_every_word() {
    for raw in 0..=u16::MAX {
        let w = PixelWord::from_raw(raw);
        assert!(w.red() <= 31 && w.green() <= 31 && w.blue() <= 31);
        let low15 = u16::from(w.red()) | u16::from(w.green()) << 5 | u16::from(w.blue()) << 10;
        assert_eq!(low15, raw & 0x7FFF);
        assert_eq!(w.bit15(), raw & 0x8000 != 0);
    }
}

#[test]
fn bit15_is_independent_of_the_color_bits() {
    for low in [0x0000_u16, 0x0001, 0x001F, 0x03E0, 0x7C00, 0x2A55, 0x7FFF] {
        let clear = PixelWord::from_raw(low);
        let set = PixelWord::from_raw(low | 0x8000);
        assert!(!clear.bit15() && set.bit15());
        assert_eq!(
            (clear.red(), clear.green(), clear.blue()),
            (set.red(), set.green(), set.blue())
        );
    }
}
