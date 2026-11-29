//! The framebuffer the core owns, and the host presentation policy for turning its words into
//! 8-bit RGBA.
//!
//! The framebuffer holds raw 16-bit words exactly as the resource stores them (all 16 bits). Its
//! channel layout is the confirmed one of `hp2-potter-boot-image`: red, green, blue in bits
//! 0-4, 5-9, 10-14.
//!
//! RGBA8 is a choice of this prototype for showing the words on a host, not a fact about the
//! console: each 5-bit channel `v` becomes `(v << 3) | (v >> 2)`, and alpha is always 255.
//! Bit 15 has no assigned meaning and does not affect the RGBA8 output; it stays in the raw
//! words.

use hp2_potter_boot_image::PixelWord;

/// Framebuffer width in pixels.
pub const WIDTH: usize = 512;

/// Framebuffer height in pixels.
pub const HEIGHT: usize = 240;

/// Pixels in the framebuffer.
pub const PIXELS: usize = WIDTH * HEIGHT;

/// Bytes of the raw little-endian words of one frame.
pub const RGB5_BYTES: usize = PIXELS * 2;

/// Bytes of one RGBA8 frame.
pub const RGBA8_BYTES: usize = PIXELS * 4;

/// The alpha value of every RGBA8 pixel (presentation policy, not derived from bit 15).
pub const ALPHA: u8 = 255;

/// A 5-bit channel value (`0..=31`) expanded to 8 bits: `(v << 3) | (v >> 2)`. Bits above the
/// low five are ignored.
pub fn expand5(value: u8) -> u8 {
    let v = value & 0x1F;
    (v << 3) | (v >> 2)
}

/// One raw word as RGBA8 under the presentation policy.
pub fn rgba8(word: u16) -> [u8; 4] {
    let pixel = PixelWord::from_raw(word);
    [
        expand5(pixel.red()),
        expand5(pixel.green()),
        expand5(pixel.blue()),
        ALPHA,
    ]
}

/// The 512 x 240 framebuffer of raw words, row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Framebuffer {
    words: Vec<u16>,
}

impl Framebuffer {
    /// A framebuffer holding `words`, which must be exactly 512 x 240 words.
    pub fn from_words(words: &[u16]) -> Option<Self> {
        (words.len() == PIXELS).then(|| Self {
            words: words.to_vec(),
        })
    }

    /// The raw words, row-major.
    pub fn words(&self) -> &[u16] {
        &self.words
    }

    /// The raw words as little-endian bytes: the same layout as the resource read.
    pub fn rgb5_le_bytes(&self) -> Vec<u8> {
        self.words
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect()
    }

    /// The frame as RGBA8 bytes, row-major, under the presentation policy.
    pub fn rgba8_bytes(&self) -> Vec<u8> {
        self.words.iter().flat_map(|&word| rgba8(word)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{expand5, rgba8};

    #[test]
    fn expansion_is_the_chosen_formula_for_every_value() {
        let expected: Vec<u8> = (0..32_u8).map(|v| (v << 3) | (v >> 2)).collect();
        let got: Vec<u8> = (0..32_u8).map(expand5).collect();
        assert_eq!(got, expected);
        assert_eq!(
            (expand5(0), expand5(1), expand5(16), expand5(31)),
            (0, 8, 132, 255)
        );
    }

    #[test]
    fn channels_follow_the_confirmed_bit_layout_and_bit15_is_ignored() {
        assert_eq!(rgba8(0x001F), [255, 0, 0, 255]);
        assert_eq!(rgba8(0x03E0), [0, 255, 0, 255]);
        assert_eq!(rgba8(0x7C00), [0, 0, 255, 255]);
        assert_eq!(rgba8(0x0000), [0, 0, 0, 255]);
        assert_eq!(rgba8(0x8000), rgba8(0x0000));
        assert_eq!(rgba8(0x8000 | 0x1234), rgba8(0x1234));
        assert_eq!(rgba8(0x0421), [8, 8, 8, 255]);
    }
}
