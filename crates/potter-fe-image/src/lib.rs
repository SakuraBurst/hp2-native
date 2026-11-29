//! The paletted image loader of `US.GAM` (Harry Potter and the Chamber of Secrets, PlayStation,
//! SLUS-01503): read lengths, the `0x8000 -> 0` CLUT rewrite and the VRAM rectangles of
//! `fn_000119d0`, for the call shapes confirmed in task 010.
//!
//! The crate takes the loader's arguments exactly as the caller passes them and the bytes the two
//! reads return; it does not read files and knows no resource names. It does not claim a general
//! `.IMG` format: the "format" is entirely in the caller's arguments.
//!
//! # What `fn_000119d0(a0, a1, a2, a3, s+0x10 .. s+0x20)` does (US.GAM raw instructions)
//!
//! | Step | Instructions | Model |
//! |---|---|---|
//! | `s0 = 1` if `a1` is `0x100` or `0x10`, else `2` | `0x00011A18..0x00011A2C` | [`Depth`] |
//! | lookup of `a0` in POTTER.DIR | `jal 0x00010B10` at `0x00011A30` | caller |
//! | CLUT read of `a1 << 1` bytes when `s0 == 1` | `0x00011A70..0x00011A78` | [`LoaderCall::clut_read_len`] |
//! | unless `mode == 3`: every CLUT halfword equal to `0x8000` becomes `0` | `0x00011A7C..0x00011AC4` (store `0x00011AB0`) | [`ClutTransfer::zeroed`] |
//! | CLUT `LoadImage` at (`s+0x18`, `s+0x1C`), width `a1`, height 1 | `0x00011AC8..0x00011B00` | [`ClutTransfer::transfer`] |
//! | image read: `a1 == 0x100`: `w*h` bytes, rect width `w/2`; `a1 == 0x10`: `w*h/2`, width `w/4`; else `2*w*h`, width `w` (`w`, `h` = `a2`, `a3` sign-extended from 16 bits, `/` truncating) | `0x00011B04..0x00011BAC` | [`LoaderCall::image_read_len`] |
//! | `mode == 4`: no image upload; `mode == 3`: six 64-row blocks, each uploaded four times at offsets (+1,+1), (0,+1), (+1,0), (0,0), blocks 0x44 rows apart in a column, columns 0x80 apart; `mode == 5`: double-buffer table (not covered); else one `LoadImage` at (`s+0x10`, `s+0x14`), height `h` | `0x00011BB0..0x00011D38` | [`LoaderCall::load`] |
//!
//! Rectangle fields are stored with `sh`, so they are the low 16 bits of the registers.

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

use std::fmt;

/// The pixel format the loader derives from `a1`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// `a1 == 0x100`: 256-entry CLUT, one byte per pixel.
    Clut8,
    /// `a1 == 0x10`: 16-entry CLUT, half a byte per pixel.
    Clut4,
    /// Any other `a1`: no CLUT, two bytes per pixel.
    Direct16,
}

/// The arguments of one `fn_000119d0` call, as the caller passes them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoaderCall {
    /// `a1`: `0x100`, `0x10` or a direct-color marker.
    pub a1: u32,
    /// `a2`: width in pixels (the loader uses the low 16 bits, sign-extended).
    pub a2: u32,
    /// `a3`: height in rows (low 16 bits, sign-extended).
    pub a3: u32,
    /// Stack argument at `sp+0x10`: image X in VRAM words.
    pub image_x: u32,
    /// `sp+0x14`: image Y.
    pub image_y: u32,
    /// `sp+0x18`: CLUT X.
    pub clut_x: u32,
    /// `sp+0x1C`: CLUT Y.
    pub clut_y: u32,
    /// `sp+0x20`: upload mode (the loader tests 3, 4 and 5).
    pub mode: u32,
}

/// One rectangle transfer to VRAM (a `LoadImage` call), with its data in row-major words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transfer {
    /// X in VRAM words.
    pub x: u16,
    /// Y.
    pub y: u16,
    /// Width in words.
    pub w: u16,
    /// Height in rows.
    pub h: u16,
    /// `w * h` words.
    pub words: Vec<u16>,
    /// Where the words come from: a byte range of the read they were taken from (the CLUT read
    /// for the CLUT transfer, the image read for image transfers).
    pub source: std::ops::Range<usize>,
}

/// The CLUT part of a load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClutTransfer {
    /// The CLUT words as read.
    pub read: Vec<u16>,
    /// Indices of the entries the loader rewrote from `0x8000` to `0` (empty for mode 3).
    pub zeroed: Vec<usize>,
    /// The uploaded CLUT row (after the rewrite).
    pub transfer: Transfer,
}

/// The result of one load: the CLUT transfer, if any, then the image transfers in call order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loaded {
    /// CLUT transfer (CLUT formats only); it precedes the image transfers.
    pub clut: Option<ClutTransfer>,
    /// Image transfers in call order (none for mode 4).
    pub image: Vec<Transfer>,
}

/// Why a call or its data cannot be modelled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// A call shape the model does not cover.
    Unsupported(&'static str),
    /// A read returned a different number of bytes than the loader requests.
    ReadLength {
        /// Which read.
        read: &'static str,
        /// Bytes the loader requests.
        expected: usize,
        /// Bytes given.
        got: usize,
    },
    /// Arithmetic on the arguments overflowed.
    Overflow,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LoadError::Unsupported(what) => write!(f, "loader call not covered: {what}"),
            LoadError::ReadLength {
                read,
                expected,
                got,
            } => {
                write!(
                    f,
                    "{read} read: the loader requests {expected} bytes, got {got}"
                )
            }
            LoadError::Overflow => write!(f, "arithmetic overflow in the loader arguments"),
        }
    }
}

impl std::error::Error for LoadError {}

fn sext16(v: u32) -> i32 {
    let low = u16::try_from(v & 0xffff).unwrap_or(0);
    i32::from(low.cast_signed())
}

fn low16(v: u32) -> u16 {
    u16::try_from(v & 0xffff).unwrap_or(0)
}

fn usize_of(v: i32) -> Result<usize, LoadError> {
    usize::try_from(v).map_err(|_| LoadError::Unsupported("negative size"))
}

fn words_le(bytes: &[u8]) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|c| {
            u16::from_le_bytes([
                c.first().copied().unwrap_or(0),
                c.get(1).copied().unwrap_or(0),
            ])
        })
        .collect()
}

/// Rect width and read length in bytes for the image part.
fn image_geometry(call: &LoaderCall) -> Result<(u16, usize), LoadError> {
    let w = sext16(call.a2);
    let h = sext16(call.a3);
    let product = w.checked_mul(h).ok_or(LoadError::Overflow)?;
    match call.depth() {
        Depth::Clut8 => {
            // sra(w + sign, 1) == w / 2 truncating toward zero.
            let rect_w = w.checked_div(2).ok_or(LoadError::Overflow)?;
            Ok((
                low16(u32::try_from(rect_w).map_err(|_| LoadError::Unsupported("negative width"))?),
                usize_of(product)?,
            ))
        }
        Depth::Clut4 => {
            let rect_w = w.checked_div(4).ok_or(LoadError::Overflow)?;
            let count = product.checked_div(2).ok_or(LoadError::Overflow)?;
            Ok((
                low16(u32::try_from(rect_w).map_err(|_| LoadError::Unsupported("negative width"))?),
                usize_of(count)?,
            ))
        }
        Depth::Direct16 => {
            let count = product.checked_mul(2).ok_or(LoadError::Overflow)?;
            Ok((low16(call.a2), usize_of(count)?))
        }
    }
}

impl LoaderCall {
    /// Pointer passed to 10844 at 11D44, after the source upload loops.
    /// Mode three advances register 21 for each of three blocks in each of two columns.
    /// Other modes leave the allocation pointer unchanged.
    pub fn free_pointer(&self, base: u32) -> Result<u32, LoadError> {
        if self.mode != 3 {
            return Ok(base);
        }
        let (width, _) = image_geometry(self)?;
        let stride = i32::from(width.cast_signed())
            .cast_unsigned()
            .wrapping_shl(7);
        Ok(base.wrapping_add(stride.wrapping_mul(6)))
    }

    /// The format `fn_000119d0` selects from `a1`.
    pub fn depth(&self) -> Depth {
        match self.a1 {
            0x100 => Depth::Clut8,
            0x10 => Depth::Clut4,
            _ => Depth::Direct16,
        }
    }

    /// Bytes of the first read (`a1 << 1`), for the CLUT formats only.
    pub fn clut_read_len(&self) -> Option<usize> {
        match self.depth() {
            Depth::Clut8 | Depth::Clut4 => {
                usize::try_from(self.a1).ok().and_then(|n| n.checked_mul(2))
            }
            Depth::Direct16 => None,
        }
    }

    /// Bytes of the image read.
    pub fn image_read_len(&self) -> Result<usize, LoadError> {
        image_geometry(self).map(|(_, len)| len)
    }

    /// Decode the first CLUT read before the subsequent image read executes.
    /// This permits the source's upload/read interleaving on the live CD and graphics clock.
    pub fn clut_transfer(&self, clut: Option<&[u8]>) -> Result<Option<ClutTransfer>, LoadError> {
        let clut = match (self.clut_read_len(), clut) {
            (Some(expected), Some(bytes)) => {
                if bytes.len() != expected {
                    return Err(LoadError::ReadLength {
                        read: "CLUT",
                        expected,
                        got: bytes.len(),
                    });
                }
                let read = words_le(bytes);
                let mut words = read.clone();
                let mut zeroed = Vec::new();
                if self.mode != 3 && sext_u32(self.a1) > 0 {
                    for (i, w) in words.iter_mut().enumerate() {
                        if *w == 0x8000 {
                            *w = 0;
                            zeroed.push(i);
                        }
                    }
                }
                let transfer = Transfer {
                    x: low16(self.clut_x),
                    y: low16(self.clut_y),
                    w: low16(self.a1),
                    h: 1,
                    words,
                    source: 0..bytes.len(),
                };
                Some(ClutTransfer {
                    read,
                    zeroed,
                    transfer,
                })
            }
            (None, None) => None,
            (Some(expected), None) => {
                return Err(LoadError::ReadLength {
                    read: "CLUT",
                    expected,
                    got: 0,
                });
            }
            (None, Some(bytes)) => {
                return Err(LoadError::ReadLength {
                    read: "CLUT",
                    expected: 0,
                    got: bytes.len(),
                });
            }
        };
        Ok(clut)
    }

    /// Decode the image read independently of the earlier completed CLUT transfer.
    pub fn image_transfers(&self, image: &[u8]) -> Result<Vec<Transfer>, LoadError> {
        let (rect_w, expected) = image_geometry(self)?;
        if image.len() != expected {
            return Err(LoadError::ReadLength {
                read: "image",
                expected,
                got: image.len(),
            });
        }
        let words = words_le(image);
        let image = match self.mode {
            4 => Vec::new(),
            5 => return Err(LoadError::Unsupported("mode 5 (double-buffer table)")),
            3 => mode3_blocks(self, rect_w, &words)?,
            _ => vec![Transfer {
                x: low16(self.image_x),
                y: low16(self.image_y),
                w: rect_w,
                h: low16(self.a3),
                words,
                source: 0..image.len(),
            }],
        };
        Ok(image)
    }

    /// Applies the loader to both reads, retaining CLUT-before-image transfer order.
    pub fn load(&self, clut: Option<&[u8]>, image: &[u8]) -> Result<Loaded, LoadError> {
        Ok(Loaded {
            clut: self.clut_transfer(clut)?,
            image: self.image_transfers(image)?,
        })
    }
}

fn sext_u32(v: u32) -> i64 {
    i64::from(v.cast_signed())
}

/// Mode 3 (`0x00011BD4..0x00011C7C`): rect height 0x40; for column c in 0..2 (X base + 0x80 c), for
/// block row r in 0..3 (Y base + 0x44 r), the same 64-row block is uploaded at (+1, +1), (0, +1),
/// (+1, 0), (0, 0); the source advances by `rect_w << 7` bytes per block.
fn mode3_blocks(call: &LoaderCall, rect_w: u16, words: &[u16]) -> Result<Vec<Transfer>, LoadError> {
    let block_words = usize::from(rect_w)
        .checked_mul(64)
        .ok_or(LoadError::Overflow)?;
    if Some(words.len()) != block_words.checked_mul(6) {
        return Err(LoadError::Unsupported(
            "mode 3 image that is not six 64-row blocks",
        ));
    }
    let mut out = Vec::new();
    let mut block = 0usize;
    for column in 0..2u32 {
        let x = call
            .image_x
            .checked_add(column.checked_mul(0x80).ok_or(LoadError::Overflow)?)
            .ok_or(LoadError::Overflow)?;
        let mut y = call.image_y;
        for _row in 0..3 {
            let start = block.checked_mul(block_words).ok_or(LoadError::Overflow)?;
            let end = start.checked_add(block_words).ok_or(LoadError::Overflow)?;
            let data = words.get(start..end).ok_or(LoadError::Overflow)?;
            let source = start.checked_mul(2).ok_or(LoadError::Overflow)?
                ..end.checked_mul(2).ok_or(LoadError::Overflow)?;
            for dy in [1u32, 0] {
                for dx in [1u32, 0] {
                    out.push(Transfer {
                        x: low16(x.checked_add(dx).ok_or(LoadError::Overflow)?),
                        y: low16(y.checked_add(dy).ok_or(LoadError::Overflow)?),
                        w: rect_w,
                        h: 0x40,
                        words: data.to_vec(),
                        source: source.clone(),
                    });
                }
            }
            y = y.checked_add(0x44).ok_or(LoadError::Overflow)?;
            block = block.checked_add(1).ok_or(LoadError::Overflow)?;
        }
    }
    Ok(out)
}
