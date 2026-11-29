//! VRAM: 1024 x 512 halfwords, with a per-word record of what last wrote each word.

use crate::GpuError;

/// VRAM width in 16-bit words.
pub const VRAM_WIDTH: u32 = 1024;
/// VRAM height in rows (the retail 1 MiB bank; the upper bank of the emulator's 2 MiB buffer is not
/// modelled).
pub const VRAM_HEIGHT: u32 = 512;
const WORDS: usize = 1024 * 512;

/// A rectangle in VRAM word coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Rect {
    /// Left column.
    pub x: u16,
    /// Top row.
    pub y: u16,
    /// Width in words.
    pub w: u16,
    /// Height in rows.
    pub h: u16,
}

impl Rect {
    /// Number of words in the rectangle.
    pub fn len(self) -> usize {
        usize::from(self.w) * usize::from(self.h)
    }

    /// Whether the rectangle is empty.
    pub fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub(crate) fn inside_vram(self) -> bool {
        u32::from(self.x) + u32::from(self.w) <= VRAM_WIDTH
            && u32::from(self.y) + u32::from(self.h) <= VRAM_HEIGHT
    }
}

/// What last wrote a VRAM word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Provenance {
    /// Nothing since [`Vram::new`].
    Unwritten,
    /// A rectangle transfer ([`Vram::write_rect`]), i.e. a modelled `LoadImage`.
    Transfer,
    /// A drawing command executed by [`crate::Gpu`].
    Drawn,
}

/// The VRAM of the model. A new VRAM is all zero and every word is [`Provenance::Unwritten`];
/// reading an unwritten word as a texel, CLUT entry or blending destination is an error, so a frame
/// that depends on VRAM contents the model did not produce cannot render silently.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Vram {
    words: Vec<u16>,
    provenance: Vec<Provenance>,
}

impl Default for Vram {
    fn default() -> Self {
        Self::new()
    }
}

impl Vram {
    /// An all-zero, entirely unwritten VRAM.
    pub fn new() -> Self {
        Self {
            words: vec![0; WORDS],
            provenance: vec![Provenance::Unwritten; WORDS],
        }
    }

    /// All words, row-major, 1024 per row.
    pub fn words(&self) -> &[u16] {
        &self.words
    }

    /// The word at `(x, y)`, if inside VRAM.
    pub fn word(&self, x: u32, y: u32) -> Option<u16> {
        self.words.get(index(x, y)?).copied()
    }

    /// What last wrote the word at `(x, y)`, if inside VRAM.
    pub fn provenance(&self, x: u32, y: u32) -> Option<Provenance> {
        self.provenance.get(index(x, y)?).copied()
    }

    /// Writes `data` (row-major, `rect.w` words per row) into `rect`, as one rectangle transfer.
    ///
    /// The rectangle must lie inside VRAM and `data` must hold exactly `rect.w * rect.h` words; the
    /// model has no wrap-around transfers.
    pub fn write_rect(&mut self, rect: Rect, data: &[u16]) -> Result<(), GpuError> {
        if rect.is_empty() || !rect.inside_vram() {
            return Err(GpuError::RectOutsideVram { rect });
        }
        if data.len() != rect.len() {
            return Err(GpuError::TransferLength {
                rect,
                words: data.len(),
            });
        }
        for row in 0..rect.h {
            let start = row_start(rect, row)?;
            let src_start = usize::from(row) * usize::from(rect.w);
            let src = data
                .get(src_start..src_start + usize::from(rect.w))
                .ok_or(GpuError::Internal("transfer row"))?;
            let dst = self
                .words
                .get_mut(start..start + usize::from(rect.w))
                .ok_or(GpuError::Internal("transfer target"))?;
            dst.copy_from_slice(src);
            self.provenance
                .get_mut(start..start + usize::from(rect.w))
                .ok_or(GpuError::Internal("transfer provenance"))?
                .fill(Provenance::Transfer);
        }
        Ok(())
    }

    /// Like [`Vram::write_rect`], for a transfer whose source the caller knows only in part: `None`
    /// words leave VRAM (and its provenance) unchanged, so reading them later as texels is still an
    /// error if nothing else wrote them.
    pub fn write_rect_partial(&mut self, rect: Rect, data: &[Option<u16>]) -> Result<(), GpuError> {
        if rect.is_empty() || !rect.inside_vram() {
            return Err(GpuError::RectOutsideVram { rect });
        }
        if data.len() != rect.len() {
            return Err(GpuError::TransferLength {
                rect,
                words: data.len(),
            });
        }
        for row in 0..rect.h {
            let start = row_start(rect, row)?;
            for col in 0..usize::from(rect.w) {
                let src = data
                    .get(usize::from(row) * usize::from(rect.w) + col)
                    .ok_or(GpuError::Internal("partial row"))?;
                if let Some(word) = src {
                    let i = start + col;
                    *self
                        .words
                        .get_mut(i)
                        .ok_or(GpuError::Internal("partial target"))? = *word;
                    *self
                        .provenance
                        .get_mut(i)
                        .ok_or(GpuError::Internal("partial provenance"))? = Provenance::Transfer;
                }
            }
        }
        Ok(())
    }

    /// A rectangle transfer whose source the caller knows only in part, where the transfer does
    /// write every word: `None` words get an unknown value, so they become
    /// [`Provenance::Unwritten`] (value 0) whatever was there before, and reading them later is an
    /// error. Known words are written as by [`Vram::write_rect`].
    pub fn write_rect_with_unknown(
        &mut self,
        rect: Rect,
        data: &[Option<u16>],
    ) -> Result<(), GpuError> {
        if rect.is_empty() || !rect.inside_vram() {
            return Err(GpuError::RectOutsideVram { rect });
        }
        if data.len() != rect.len() {
            return Err(GpuError::TransferLength {
                rect,
                words: data.len(),
            });
        }
        for row in 0..rect.h {
            let start = row_start(rect, row)?;
            for col in 0..usize::from(rect.w) {
                let src = data
                    .get(usize::from(row) * usize::from(rect.w) + col)
                    .ok_or(GpuError::Internal("unknown-part row"))?;
                let i = start + col;
                let (word, prov) = match src {
                    Some(w) => (*w, Provenance::Transfer),
                    None => (0, Provenance::Unwritten),
                };
                *self
                    .words
                    .get_mut(i)
                    .ok_or(GpuError::Internal("unknown-part target"))? = word;
                *self
                    .provenance
                    .get_mut(i)
                    .ok_or(GpuError::Internal("unknown-part provenance"))? = prov;
            }
        }
        Ok(())
    }

    /// CPU-to-VRAM transfer with hardware X/Y wrapping at1024/512.
    /// Unlike strict host rectangle helpers, this models the GP0(A0h) transfer address counters.
    pub fn write_transfer(&mut self, rect: Rect, data: &[Option<u16>]) -> Result<(), GpuError> {
        if rect.is_empty()
            || u32::from(rect.x) >= VRAM_WIDTH
            || u32::from(rect.y) >= VRAM_HEIGHT
            || u32::from(rect.w) > VRAM_WIDTH
            || u32::from(rect.h) > VRAM_HEIGHT
        {
            return Err(GpuError::RectOutsideVram { rect });
        }
        if data.len() != rect.len() {
            return Err(GpuError::TransferLength {
                rect,
                words: data.len(),
            });
        }
        for row in 0..usize::from(rect.h) {
            for col in 0..usize::from(rect.w) {
                let src = data
                    .get(row * usize::from(rect.w) + col)
                    .ok_or(GpuError::Internal("transfer source"))?;
                let x = (usize::from(rect.x) + col) & 1023;
                let y = (usize::from(rect.y) + row) & 511;
                let i = y * 1024 + x;
                let (word, prov) = match src {
                    Some(w) => (*w, Provenance::Transfer),
                    None => (0, Provenance::Unwritten),
                };
                *self
                    .words
                    .get_mut(i)
                    .ok_or(GpuError::Internal("transfer target"))? = word;
                *self
                    .provenance
                    .get_mut(i)
                    .ok_or(GpuError::Internal("transfer provenance"))? = prov;
            }
        }
        Ok(())
    }

    /// Copies `rect` out of VRAM, row-major.
    pub fn read_rect(&self, rect: Rect) -> Result<Vec<u16>, GpuError> {
        if rect.is_empty() || !rect.inside_vram() {
            return Err(GpuError::RectOutsideVram { rect });
        }
        let mut out = Vec::with_capacity(rect.len());
        for row in 0..rect.h {
            let start = row_start(rect, row)?;
            out.extend_from_slice(
                self.words
                    .get(start..start + usize::from(rect.w))
                    .ok_or(GpuError::Internal("read row"))?,
            );
        }
        Ok(out)
    }

    /// Reads a visible rectangle, rejecting pixels whose value was never established.
    /// Unlike [`Self::read_rect`], this is a presentation read rather than a raw diagnostic dump.
    pub fn read_rect_checked(&self, rect: Rect) -> Result<Vec<u16>, GpuError> {
        if rect.is_empty() || !rect.inside_vram() {
            return Err(GpuError::RectOutsideVram { rect });
        }
        let mut out = Vec::with_capacity(rect.len());
        for row in 0..rect.h {
            let start = row_start(rect, row)?;
            for col in 0..usize::from(rect.w) {
                out.push(self.read_linear((start + col) as i64, ReadPurpose::Draw)?);
            }
        }
        Ok(out)
    }

    /// Read an RGB24 display window. X is a VRAM word coordinate; width is in pixels.
    /// Consecutive R/G/B bytes cross halfword boundaries without RGB5 conversion.
    /// Each row wraps at 2048 bytes, independently of the vertical 512-row wrap.
    pub fn display_rgb24(
        &self,
        x: u16,
        y: u16,
        width: u16,
        height: u16,
    ) -> Result<Vec<u8>, GpuError> {
        if width == 0 || width > 682 || height == 0 || height > 512 || x >= 1024 || y >= 512 {
            return Err(GpuError::Unsupported {
                what: "RGB24 display geometry",
                value: (u32::from(width) << 16) | u32::from(height),
            });
        }
        let mut out = Vec::with_capacity(usize::from(width) * usize::from(height) * 3);
        for row in 0..u32::from(height) {
            let base = ((u32::from(y) + row) & 511) * 2048;
            for byte in 0..u32::from(width) * 3 {
                let address = base + ((u32::from(x) * 2 + byte) & 2047);
                out.push(self.read_byte(i64::from(address), ReadPurpose::Display)?);
            }
        }
        Ok(out)
    }

    /// Reads the word at a linear index for the given purpose; unwritten words are an error.
    pub(crate) fn read_linear(&self, index: i64, purpose: ReadPurpose) -> Result<u16, GpuError> {
        let i = usize::try_from(index).map_err(|_| GpuError::OutsideVram { index, purpose })?;
        match (self.words.get(i), self.provenance.get(i)) {
            (Some(&w), Some(&p)) if p != Provenance::Unwritten => Ok(w),
            (Some(_), Some(_)) => Err(GpuError::UnwrittenRead {
                x: i % 1024,
                y: i / 1024,
                purpose,
            }),
            _ => Err(GpuError::OutsideVram { index, purpose }),
        }
    }

    /// Reads one byte of the little-endian word array at a linear byte index (8-bit and 4-bit texels).
    pub(crate) fn read_byte(&self, byte_index: i64, purpose: ReadPurpose) -> Result<u8, GpuError> {
        let word = self.read_linear(byte_index.div_euclid(2), purpose)?;
        let [lo, hi] = word.to_le_bytes();
        Ok(if byte_index.rem_euclid(2) == 0 {
            lo
        } else {
            hi
        })
    }

    /// Writes a drawn pixel at a linear index.
    pub(crate) fn write_linear(&mut self, index: i64, value: u16) -> Result<(), GpuError> {
        let i = usize::try_from(index).map_err(|_| GpuError::OutsideVram {
            index,
            purpose: ReadPurpose::Draw,
        })?;
        match (self.words.get_mut(i), self.provenance.get_mut(i)) {
            (Some(w), Some(p)) => {
                *w = value;
                *p = Provenance::Drawn;
                Ok(())
            }
            _ => Err(GpuError::OutsideVram {
                index,
                purpose: ReadPurpose::Draw,
            }),
        }
    }
}

/// Why the model read VRAM; part of [`GpuError::UnwrittenRead`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadPurpose {
    /// A byte of the 24-bit display scanout.
    Display,
    /// A texel of a texture page.
    Texel,
    /// A CLUT entry.
    Clut,
    /// The destination pixel of a semi-transparent write.
    Blend,
    /// A pixel write (only used for out-of-range errors).
    Draw,
    /// The source word of a GP0(80h) VRAM-to-VRAM copy.
    Copy,
}

fn index(x: u32, y: u32) -> Option<usize> {
    if x < VRAM_WIDTH && y < VRAM_HEIGHT {
        usize::try_from(y * VRAM_WIDTH + x).ok()
    } else {
        None
    }
}

fn row_start(rect: Rect, row: u16) -> Result<usize, GpuError> {
    index(u32::from(rect.x), u32::from(rect.y) + u32::from(row))
        .ok_or(GpuError::RectOutsideVram { rect })
}
