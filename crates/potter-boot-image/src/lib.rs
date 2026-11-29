//! Decoder for the two bootstrap image reads of Harry Potter and the Chamber of Secrets
//! (PlayStation, SLUS-01503): `LEGAL.IMG` and `HOGWARTS.IMG`.
//!
//! The boot executable reads exactly [`BYTE_LEN`] (`0x3C000`) bytes of each of these two
//! `POTTER.DAT` entries and uploads them to VRAM as one 512 x 240 rectangle of 16-bit words.
//! `BootImage` decodes that read: it is not a decoder for `.IMG` files in
//! general, it does not read `POTTER.DIR`/`POTTER.DAT`, and it accepts no other size.
//! The separate `mdec` and `str_vlc` modules are the unfinished SLUS RGB24 movie slice;
//! they do not provide a loader entry, CD stream, XA audio or a presentation clock.
//!
//! # Confirmed layout
//!
//! Established for these two resources by the boot code, two emulator runs and a byte comparison
//! of RAM and VRAM (confidence `confirmed`):
//!
//! | Property | Value |
//! |---|---|
//! | input length | exactly 245 760 bytes; no header |
//! | geometry | [`WIDTH`] 512 x [`HEIGHT`] 240 pixels, row-major |
//! | pixel `(x, y)` | `u16` little-endian at byte `2 * (y * 512 + x)` |
//! | red / green / blue | 5-bit values in word bits 0-4 / 5-9 / 10-14 |
//!
//! The size and geometry come from the arguments of the game's loader call, not from the file.
//!
//! # Bit 15: unknown
//!
//! The meaning of word bit 15 for these images is not established (confidence `unknown`); in the
//! two game files it is 0 in every word. [`PixelWord::bit15`] returns the raw bit and the crate
//! derives nothing from it: there is no alpha, mask or transparency API. There is also no
//! conversion to 8-bit channels, because no scaling rule was established.
//!
//! # Example
//!
//! ```
//! use hp2_potter_boot_image::{BYTE_LEN, BootImage, HEIGHT, WIDTH};
//!
//! // An image whose pixel (1, 0) is the word 0x7C1F: red 31, green 0, blue 31.
//! let mut bytes = vec![0; BYTE_LEN];
//! bytes[2..4].copy_from_slice(&0x7C1F_u16.to_le_bytes());
//!
//! let image = BootImage::parse(&bytes)?;
//! assert_eq!((image.width(), image.height()), (WIDTH, HEIGHT));
//! let pixel = image.pixel(1, 0).expect("inside the image");
//! assert_eq!(pixel.raw(), 0x7C1F);
//! assert_eq!((pixel.red(), pixel.green(), pixel.blue()), (31, 0, 31));
//! assert!(!pixel.bit15());
//! assert!(image.pixel(WIDTH, 0).is_none());
//! assert!(BootImage::parse(&bytes[1..]).is_err());
//! # Ok::<(), hp2_potter_boot_image::ParseError>(())
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

/// Native RGB24 MDEC device slice used by SLUS movie research.
pub mod mdec;
/// Isolated SLUS image/BSS/heap owner and completed entry prefixes.
pub mod slus_memory;
/// Reached SLUS libcd video ring operations.
pub mod str_stream;
/// Source SLUS version-two movie bitstream expansion.
pub mod str_vlc;

use std::fmt;
use std::iter::FusedIterator;
use std::slice;

/// Image width in pixels.
pub const WIDTH: u16 = 512;

/// Image height in pixels.
pub const HEIGHT: u16 = 240;

/// Bytes per pixel word.
pub const WORD_LEN: usize = 2;

/// The exact input length: `WIDTH * HEIGHT * WORD_LEN` = 245 760 (`0x3C000`) bytes.
pub const BYTE_LEN: usize = 245_760;

/// Pixels in the image: `WIDTH * HEIGHT` = 122 880.
pub const PIXEL_COUNT: usize = 122_880;

// The two literals above are the checked products of the confirmed geometry; a mismatch stops the
// build. `u16` to `usize` is lossless on every target Rust supports (pointer width >= 16 bits).
#[allow(clippy::as_conversions)]
const _: () = {
    let pixels = (WIDTH as usize).checked_mul(HEIGHT as usize);
    assert!(matches!(pixels, Some(PIXEL_COUNT)));
    assert!(matches!(PIXEL_COUNT.checked_mul(WORD_LEN), Some(BYTE_LEN)));
};

const RED_MASK: u16 = 0x001F;
const GREEN_MASK: u16 = 0x03E0;
const BLUE_MASK: u16 = 0x7C00;
const BIT15_MASK: u16 = 0x8000;

/// A parsed bootstrap image that borrows the input bytes.
///
/// Parsing copies nothing and allocates nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootImage<'a> {
    words: &'a [[u8; WORD_LEN]],
}

impl<'a> BootImage<'a> {
    /// Parses one complete `0x3C000`-byte read of `LEGAL.IMG` or `HOGWARTS.IMG`.
    ///
    /// The input must hold exactly [`BYTE_LEN`] bytes; any other length is an error. Any input
    /// gives `Ok` or `Err`; parsing does not panic.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ParseError> {
        if bytes.len() != BYTE_LEN {
            return Err(ParseError::Length {
                expected: BYTE_LEN,
                actual: bytes.len(),
            });
        }
        // The length is even, so there is no remainder.
        let (words, _) = bytes.as_chunks::<WORD_LEN>();
        Ok(Self { words })
    }

    /// The image width, [`WIDTH`].
    pub const fn width(&self) -> u16 {
        WIDTH
    }

    /// The image height, [`HEIGHT`].
    pub const fn height(&self) -> u16 {
        HEIGHT
    }

    /// All input bytes as given to [`parse`](Self::parse).
    pub fn as_bytes(&self) -> &'a [u8] {
        self.words.as_flattened()
    }

    /// The pixel word at column `x` and row `y`, or `None` when `x >= WIDTH` or `y >= HEIGHT`.
    pub fn pixel(&self, x: u16, y: u16) -> Option<PixelWord> {
        if x >= WIDTH || y >= HEIGHT {
            return None;
        }
        let index = usize::from(y)
            .checked_mul(usize::from(WIDTH))?
            .checked_add(usize::from(x))?;
        self.words.get(index).copied().map(PixelWord::from_le_bytes)
    }

    /// The pixels of row `y` from left to right, or `None` when `y >= HEIGHT`.
    pub fn row(&self, y: u16) -> Option<Pixels<'a>> {
        if y >= HEIGHT {
            return None;
        }
        let start = usize::from(y).checked_mul(usize::from(WIDTH))?;
        let end = start.checked_add(usize::from(WIDTH))?;
        self.words.get(start..end).map(|words| Pixels {
            inner: words.iter(),
        })
    }

    /// All pixels in row-major order: row 0 from left to right, then row 1, and so on.
    pub fn pixels(&self) -> Pixels<'a> {
        Pixels {
            inner: self.words.iter(),
        }
    }
}

/// One raw 16-bit pixel word.
///
/// The accessors read the confirmed 5-bit channel fields. Bit 15 is kept as a raw bit with no
/// assigned meaning; see the [crate documentation](crate#bit-15-unknown).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelWord(u16);

impl PixelWord {
    /// The word with the given raw value.
    pub const fn from_raw(raw: u16) -> Self {
        Self(raw)
    }

    /// The word stored as two bytes, little-endian.
    pub const fn from_le_bytes(bytes: [u8; WORD_LEN]) -> Self {
        Self(u16::from_le_bytes(bytes))
    }

    /// The raw 16-bit value, all bits included.
    pub const fn raw(self) -> u16 {
        self.0
    }

    /// Red, word bits 0-4, as `0..=31`.
    pub const fn red(self) -> u8 {
        low_byte(self.0 & RED_MASK)
    }

    /// Green, word bits 5-9, as `0..=31`.
    pub const fn green(self) -> u8 {
        low_byte((self.0 & GREEN_MASK).wrapping_shr(5))
    }

    /// Blue, word bits 10-14, as `0..=31`.
    pub const fn blue(self) -> u8 {
        low_byte((self.0 & BLUE_MASK).wrapping_shr(10))
    }

    /// Word bit 15 as stored. Its meaning for these images is unknown; it is not alpha.
    pub const fn bit15(self) -> bool {
        self.0 & BIT15_MASK != 0
    }
}

/// Iterator over pixel words in row-major order, or over one row.
#[derive(Clone, Debug)]
pub struct Pixels<'a> {
    inner: slice::Iter<'a, [u8; WORD_LEN]>,
}

impl Iterator for Pixels<'_> {
    type Item = PixelWord;

    fn next(&mut self) -> Option<PixelWord> {
        self.inner.next().copied().map(PixelWord::from_le_bytes)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl DoubleEndedIterator for Pixels<'_> {
    fn next_back(&mut self) -> Option<PixelWord> {
        self.inner
            .next_back()
            .copied()
            .map(PixelWord::from_le_bytes)
    }
}

impl ExactSizeIterator for Pixels<'_> {}

impl FusedIterator for Pixels<'_> {}

/// Why [`BootImage::parse`] rejected an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The input does not hold exactly [`BYTE_LEN`] bytes.
    Length {
        /// [`BYTE_LEN`].
        expected: usize,
        /// Bytes in the input.
        actual: usize,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Length { expected, actual } => write!(
                f,
                "bootstrap image read has {actual} bytes, expected exactly {expected} \
                 ({WIDTH} x {HEIGHT} words of {WORD_LEN} bytes)"
            ),
        }
    }
}

impl std::error::Error for ParseError {}

/// The low byte of a value that fits in 8 bits.
const fn low_byte(value: u16) -> u8 {
    let [low, _] = value.to_le_bytes();
    low
}

#[cfg(test)]
mod tests {
    use super::{BYTE_LEN, HEIGHT, PIXEL_COUNT, WIDTH, WORD_LEN};

    #[test]
    fn length_constants_are_the_checked_products() {
        let pixels = usize::from(WIDTH).checked_mul(usize::from(HEIGHT));
        assert_eq!(pixels, Some(PIXEL_COUNT));
        assert_eq!(PIXEL_COUNT.checked_mul(WORD_LEN), Some(BYTE_LEN));
        assert_eq!(BYTE_LEN, 0x3C000);
    }
}
