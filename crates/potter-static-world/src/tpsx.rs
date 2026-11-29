//! The `TPSX` branch of `fn_00017644` (`0x00018054..0x00018258`) and its RLE `fn_00017454`.
//!
//! Layout as the loader walks it (offsets relative to the chunk data, `s1` in the code):
//!
//! | Step | Instructions |
//! |---|---|
//! | `flags = word[0]` (kept in `[gp+0x16CC]`), `s1 = 4` | `0x00018074..0x00018088` |
//! | only if `flags & 0x14`: skip `0x20` bytes when `flags & 4`, else `0x40`; then a word (kept in `[0x0007E000]`) and `0x800` skipped bytes | `0x0001808C..0x000180B0` |
//! | record count `n`, page count `p`; `n` texture records of 12 bytes (`[0x00080358]` points at them) | `0x000180B4..0x000180E0` |
//! | a word count `c`, a word (kept in `[0x0007CE2C]`), then `c` words (`[0x0007CE30]`) | `0x00018190..0x000181C0` |
//! | only if `flags & 8`: five skipped blocks of `0xC00` bytes | `0x000181C4..0x000181D4` |
//! | `flags & 2`: the pages are RLE (`fn_00017454(s1, p)`), else raw | `0x000181E8..0x0001820C` |
//! | `p` uploads of `0x20000` bytes (256 x 256 halfwords) to the rectangles at `0x0007CCD8` | `0x00018210..0x0001824C` |
//!
//! `fn_00017454`: a signed halfword count `c`; `c < 0` repeats the next halfword `-c` times,
//! `c >= 0` copies the next `c` halfwords. It stops at the first count at or after output
//! halfword `(p << 16) - 1`, so the last halfword of the last page is written only when a count
//! crosses it; a run may also write past the `p << 16` halfwords the uploads read. A halfword
//! nothing wrote is uninitialised heap memory in the guest; it is kept as `None`.
//!
//! The texture record words are not interpreted here; [`TextureRecord`] names the halves the face
//! pass of `fn_0005D87C` copies into GP0 packets.

use std::ops::Range;

use crate::{Bytes, Executable, WorldError, add, mul, to_usize};

/// The upload rectangles at `0x0007CCD8` (four `RECT`s), read from the executable.
pub const PAGE_RECT_TABLE: u32 = 0x0007_CCD8;
/// Halfwords per page (`0x20000` bytes).
pub const PAGE_HALFWORDS: usize = 256 * 256;

/// One 12-byte texture record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct TextureRecord {
    /// The three words as stored.
    pub words: [u32; 3],
}

impl TextureRecord {
    /// Low half of word 0: the first UV the face pass stores (packet word 3, low half).
    pub fn uv0(&self) -> u16 {
        (self.words[0] & 0xFFFF) as u16
    }
    /// High half of word 0: stored as the CLUT field of the packet.
    pub fn clut(&self) -> u16 {
        (self.words[0] >> 16) as u16
    }
    /// Low half of word 1: second UV.
    pub fn uv1(&self) -> u16 {
        (self.words[1] & 0xFFFF) as u16
    }
    /// High half of word 1: stored as the texture page field of the packet.
    pub fn tpage(&self) -> u16 {
        (self.words[1] >> 16) as u16
    }
    /// Low half of word 2: third UV.
    pub fn uv2(&self) -> u16 {
        (self.words[2] & 0xFFFF) as u16
    }
    /// High half of word 2: fourth UV (quads only).
    pub fn uv3(&self) -> u16 {
        (self.words[2] >> 16) as u16
    }
}

/// A VRAM rectangle of one page upload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageRect {
    /// X in VRAM halfwords.
    pub x: u16,
    /// Y.
    pub y: u16,
    /// Width (256).
    pub w: u16,
    /// Height (256).
    pub h: u16,
}

/// One page upload: its rectangle and `256 * 256` halfwords in row order (`None`: nothing in the
/// chunk wrote it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// Destination.
    pub rect: PageRect,
    /// The halfwords.
    pub words: Vec<Option<u16>>,
}

/// The decoded `TPSX` chunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TexturePages {
    /// The flags word.
    pub flags: u32,
    /// The word kept in `[0x0007E000]` (when present).
    pub word_7e000: Option<u32>,
    /// The texture records.
    pub records: Vec<TextureRecord>,
    /// Their byte range in the chunk.
    pub records_range: Range<usize>,
    /// Byte range of the page data (compressed or raw) the uploads come from.
    pub pixels_range: Range<usize>,
    /// Whether the pages were RLE-compressed (`flags & 2`).
    pub rle: bool,
    /// Halfwords the RLE wrote past the uploaded pages (0 for raw pages).
    pub rle_overshoot: usize,
    /// The page uploads in call order.
    pub pages: Vec<Page>,
}

/// The output of `fn_00017454` for `pages` pages: the halfwords (`None` = not written) and the
/// number of source bytes consumed. Only `1..=4` pages are supported, as in the loader's
/// rectangle table; the bound is checked before allocating the output.
pub fn rle_decode(src: &[u8], pages: usize) -> Result<(Vec<Option<u16>>, usize), WorldError> {
    check_page_count(pages)?;
    let b = Bytes::new(src, "TPSX RLE stream");
    let total = mul(pages, PAGE_HALFWORDS)?;
    let limit = total
        .checked_sub(1)
        .ok_or(WorldError::Unsupported("TPSX with zero pages"))?;
    let mut out: Vec<Option<u16>> = vec![None; total];
    let put = |index: usize, value: u16, out: &mut Vec<Option<u16>>| {
        if let Some(slot) = out.get_mut(index) {
            *slot = Some(value);
        }
    };
    let mut s0 = 0usize;
    let mut p = 0usize;
    while s0 < limit {
        let c = b.i16(p)?;
        if c < 0 {
            let value = b.u16(add(p, 2)?)?;
            let n = usize::from(c.unsigned_abs());
            for k in 0..n {
                put(add(s0, k)?, value, &mut out);
            }
            s0 = add(s0, n)?;
            p = add(p, 4)?;
        } else {
            let n = usize::try_from(c).map_err(|_| WorldError::Range("RLE count"))?;
            for k in 0..n {
                let q = add(add(p, 2)?, mul(k, 2)?)?;
                put(add(s0, k)?, b.u16(q)?, &mut out);
            }
            s0 = add(s0, n)?;
            p = add(add(p, 2)?, mul(n, 2)?)?;
        }
    }
    Ok((out, p))
}

/// Halfwords an RLE stream writes beyond `pages` pages (the guest heap past the buffer).
pub fn rle_overshoot(src: &[u8], pages: usize) -> Result<usize, WorldError> {
    check_page_count(pages)?;
    let b = Bytes::new(src, "TPSX RLE stream");
    let total = mul(pages, PAGE_HALFWORDS)?;
    let limit = total
        .checked_sub(1)
        .ok_or(WorldError::Unsupported("TPSX with zero pages"))?;
    let (mut s0, mut p) = (0usize, 0usize);
    while s0 < limit {
        let c = b.i16(p)?;
        let n = usize::from(c.unsigned_abs());
        s0 = add(s0, n)?;
        p = if c < 0 {
            add(p, 4)?
        } else {
            add(add(p, 2)?, mul(n, 2)?)?
        };
    }
    Ok(s0.saturating_sub(total))
}

fn check_page_count(pages: usize) -> Result<(), WorldError> {
    if !(1..=4).contains(&pages) {
        return Err(WorldError::Unsupported(
            "TPSX page count outside 1..4 (the rectangle table has four entries)",
        ));
    }
    Ok(())
}

impl TexturePages {
    /// Decodes the chunk as the `TPSX` branch does. `exe` gives the rectangle table.
    pub fn parse(chunk: &[u8], exe: &Executable) -> Result<Self, WorldError> {
        let b = Bytes::new(chunk, "TPSX chunk");
        let flags = b.u32(0)?;
        let mut s1 = 4usize;
        let mut word_7e000 = None;
        if flags & 0x14 != 0 {
            s1 = add(s1, if flags & 4 != 0 { 0x20 } else { 0x40 })?;
            word_7e000 = Some(b.u32(s1)?);
            s1 = add(s1, 0x804)?;
        }
        let nrec = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        let pages = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        let rec_bytes = mul(nrec, 12)?;
        let table = b.slice(s1, rec_bytes)?;
        let records_range = s1..add(s1, rec_bytes)?;
        let mut records = Vec::with_capacity(nrec);
        let tb = Bytes::new(table, "TPSX texture records");
        for k in 0..nrec {
            let o = mul(k, 12)?;
            records.push(TextureRecord {
                words: [tb.u32(o)?, tb.u32(add(o, 4)?)?, tb.u32(add(o, 8)?)?],
            });
        }
        s1 = records_range.end;
        let nwords = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 8)?;
        s1 = add(s1, mul(nwords, 4)?)?;
        if flags & 8 != 0 {
            s1 = add(s1, 5 * 0xC00)?;
        }
        check_page_count(pages)?;
        let rect_bytes = exe.bytes_at(PAGE_RECT_TABLE, 4 * 8)?;
        let rb = Bytes::new(rect_bytes, "US.GAM page rectangles");
        let rle = flags & 2 != 0;
        let src = chunk
            .get(s1..)
            .ok_or(WorldError::Range("TPSX page data offset"))?;
        let (words, used, overshoot) = if rle {
            let (w, used) = rle_decode(src, pages)?;
            (w, used, rle_overshoot(src, pages)?)
        } else {
            let n = mul(pages, PAGE_HALFWORDS)?;
            let raw = Bytes::new(src, "TPSX raw pages").slice(0, mul(n, 2)?)?;
            let rb = Bytes::new(raw, "TPSX raw pages");
            let mut w = Vec::with_capacity(n);
            for k in 0..n {
                w.push(Some(rb.u16(mul(k, 2)?)?));
            }
            (w, mul(n, 2)?, 0)
        };
        let pixels_range = s1..add(s1, used)?;
        let mut out = Vec::with_capacity(pages);
        for k in 0..pages {
            let o = mul(k, 8)?;
            let rect = PageRect {
                x: rb.u16(o)?,
                y: rb.u16(add(o, 2)?)?,
                w: rb.u16(add(o, 4)?)?,
                h: rb.u16(add(o, 6)?)?,
            };
            if usize::from(rect.w) * usize::from(rect.h) != PAGE_HALFWORDS {
                return Err(WorldError::Executable("page rectangle is not 256 x 256"));
            }
            let start = mul(k, PAGE_HALFWORDS)?;
            let page = words
                .get(start..add(start, PAGE_HALFWORDS)?)
                .ok_or(WorldError::Range("page halfwords"))?
                .to_vec();
            out.push(Page { rect, words: page });
        }
        Ok(Self {
            flags,
            word_7e000,
            records,
            records_range,
            pixels_range,
            rle,
            rle_overshoot: overshoot,
            pages: out,
        })
    }
}
