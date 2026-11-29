//! The font of `T1I0M001.WAD` and the text path of the frame.
//!
//! * The `UNIF` chunk is used in place, as `fn_00017644` does (`0x00018B20..`): header, glyph table
//!   (8 bytes per glyph), 1-bit glyph bitmaps, then an extra area whose `+0x100` word is the icon
//!   count and `+0x108` the icon table (16 bytes per icon), followed by each icon's 16-entry CLUT
//!   and 4-bit image.
//! * The glyph cache: 96 slots of 24 x `height` pixels in a 48 x 159 word 4-bit texture at
//!   (`[0x0007DCD8]`, `[0x0007DCDC]`); a glyph is expanded into a free slot the first time it is
//!   drawn (`fn_0005B1B0`, `fn_0005AF0C`) and the texture is uploaded at the end of that frame
//!   (`fn_0005B354`), which also points the icon characters' glyph entries at the icon images.
//! * One line of text: `fn_0001A340` -> `fn_0001A194` -> `fn_00019B94` (centering) ->
//!   `fn_000197BC` (one SPRT and one DR_MODE per visible character, both into entry 0).

use hp2_psx_gpu_subset::{Gp0, Rectangle};

use crate::background::{draw_mode, get_clut, get_tpage};
use crate::ot::{Element, OrderingTable, Packet};
use crate::usgam::Tables;
use crate::{FrameError, Transfer};

/// Font texture X set by the TPSX branch of `fn_00017644` for state 8 (`0x00018134`).
pub const FONT_X: i32 = 0x2d0;
/// Font texture Y (`0x00018158`).
pub const FONT_Y: i32 = 0;
/// Font texture width in words (`fn_0005B354`).
pub const FONT_W: u16 = 0x30;
/// Font texture height (`fn_0005B354`).
pub const FONT_H: u16 = 0x9f;
const SLOTS: usize = 0x60;

/// The current font texture coordinates `[0x0007DCD8]` and `[0x0007DCDC]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FontVram {
    /// Texture X in VRAM words.
    pub x: i32,
    /// Texture Y in VRAM rows.
    pub y: i32,
}

/// The executable tables used by the font and glyph cache.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FontTables {
    /// 4-pixel pattern -> 4 nibbles.
    pub glyph_nibbles: [u16; 16],
    /// Icon character codes.
    pub icon_codes: [u8; 15],
    /// Icon image row offsets.
    pub icon_rows: [u8; 8],
}

impl From<&Tables> for FontTables {
    fn from(tables: &Tables) -> Self {
        Self {
            glyph_nibbles: tables.glyph_nibbles,
            icon_codes: tables.icon_codes,
            icon_rows: tables.icon_rows,
        }
    }
}

/// One icon of the icon table, after `fn_00017644` filled in its VRAM fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Icon {
    /// `+0`: X as stored (the font X - 0x10 for even icons, font X + 0x10 for odd ones).
    pub x: u16,
    /// `+2`: Y of the image.
    pub y: u16,
    /// `+6`: CLUT Y.
    pub clut_y: u16,
    /// `+8`: width in pixels.
    pub w: i16,
    /// `+10`: height.
    pub h: i16,
}

/// The parsed `UNIF` chunk.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Font {
    /// The chunk bytes.
    block: Vec<u8>,
    /// Glyph table (8 bytes per glyph), as modified at load: byte 7 = 'A', byte 6 = height.
    glyphs: Vec<[u8; 8]>,
    /// Offset of the bitmaps in the chunk.
    bitmaps: usize,
    /// Current font texture coordinates.
    vram: FontVram,
    /// Icons in table order.
    pub icons: Vec<Icon>,
    /// The icon uploads in call order (CLUT, image per icon).
    pub icon_transfers: Vec<Transfer>,
    /// For each icon upload, the byte range of the chunk its words come from.
    pub icon_sources: Vec<std::ops::Range<usize>>,
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, FrameError> {
    let s = b
        .get(at..at + 2)
        .ok_or(FrameError::Resource("UNIF chunk too short"))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, FrameError> {
    let s = b
        .get(at..at + 4)
        .ok_or(FrameError::Resource("UNIF chunk too short"))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn halfwords(b: &[u8]) -> Vec<u16> {
    b.chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect()
}

impl Font {
    /// Parses the chunk at the state-8 VRAM location.
    pub fn parse(block: &[u8], tables: &Tables) -> Result<Self, FrameError> {
        Self::parse_at(
            block,
            &FontTables::from(tables),
            FontVram {
                x: FONT_X,
                y: FONT_Y,
            },
        )
    }

    /// Parses the chunk and computes the icon uploads of the `UNIF` branch of `fn_00017644` at
    /// the current VRAM location.
    pub fn parse_at(block: &[u8], tables: &FontTables, vram: FontVram) -> Result<Self, FrameError> {
        let height = *block
            .first()
            .ok_or(FrameError::Resource("UNIF chunk empty"))?;
        let count = usize::from(u16_at(block, 4)?);
        let bitmaps = 0x10 + count * 8;
        let extra = bitmaps
            .checked_add(
                usize::try_from(u32_at(block, 0xc)?)
                    .map_err(|_| FrameError::Resource("UNIF offset"))?,
            )
            .ok_or(FrameError::Resource("UNIF offset"))?;
        let icon_count = usize::try_from(u32_at(block, extra + 0x100)?)
            .map_err(|_| FrameError::Resource("icons"))?;
        let mut glyphs = Vec::with_capacity(count);
        for k in 0..count {
            let s = block
                .get(0x10 + k * 8..0x10 + k * 8 + 8)
                .ok_or(FrameError::Resource("glyph table"))?;
            let mut g = [0u8; 8];
            g.copy_from_slice(s);
            g[7] = b'A';
            g[6] = height;
            glyphs.push(g);
        }
        let table = extra + 0x108;
        let mut data = table + icon_count * 16;
        let mut icons = Vec::with_capacity(icon_count);
        let mut icon_transfers = Vec::new();
        let mut icon_sources = Vec::new();
        for k in 0..icon_count {
            let e = table + k * 16;
            let w = u16_at(block, e + 8)?.cast_signed();
            let h = u16_at(block, e + 10)?.cast_signed();
            let clut_y = vram.y.wrapping_add(0xf8).wrapping_sub(k as i32) as u16;
            let clut_x = vram.x.wrapping_sub(0x10) as u16;
            let clut = halfwords(
                block
                    .get(data..data + 0x20)
                    .ok_or(FrameError::Resource("icon CLUT"))?,
            );
            icon_transfers.push(Transfer {
                x: clut_x,
                y: clut_y,
                w: 16,
                h: 1,
                words: clut,
            });
            icon_sources.push(data..data + 0x20);
            let (x_entry, image_x) = if k & 1 == 0 {
                (
                    vram.x.wrapping_sub(0x10) as u16,
                    vram.x.wrapping_sub(0x10) as u16,
                )
            } else {
                (
                    vram.x.wrapping_add(0x10) as u16,
                    vram.x.wrapping_sub(8) as u16,
                )
            };
            let row = *tables
                .icon_rows
                .get(k >> 1)
                .ok_or(FrameError::Resource("icon row table"))?;
            let y = vram.y.wrapping_add(0x42).wrapping_add(i32::from(row)) as u16;
            let rect_w = (if w < 0 {
                i32::from(w) + 3
            } else {
                i32::from(w)
            }) >> 2;
            let image_len = usize::try_from((i32::from(w) * i32::from(h)) / 2)
                .map_err(|_| FrameError::Resource("icon size"))?;
            let image = block
                .get(data + 0x20..data + 0x20 + image_len)
                .ok_or(FrameError::Resource("icon image"))?;
            icon_transfers.push(Transfer {
                x: image_x,
                y,
                w: u16::try_from(rect_w).map_err(|_| FrameError::Resource("icon width"))?,
                h: u16::try_from(h).map_err(|_| FrameError::Resource("icon height"))?,
                words: halfwords(image),
            });
            icon_sources.push(data + 0x20..data + 0x20 + image_len);
            icons.push(Icon {
                x: x_entry,
                y,
                clut_y,
                w,
                h,
            });
            data += 0x20 + image_len;
        }
        Ok(Self {
            block: block.to_vec(),
            glyphs,
            bitmaps,
            vram,
            icons,
            icon_transfers,
            icon_sources,
        })
    }

    /// Converts the actual completed loader allocation into the font representation.
    /// Unlike [`Self::parse_at`], this requires the glyph suffix and icon coordinate stores to
    /// already be present. It does not supply missing writers or execute initialization again.
    pub fn from_initialized(
        block: Vec<u8>,
        tables: &FontTables,
        vram: FontVram,
    ) -> Result<Self, FrameError> {
        let mut font = Self::parse_at(&block, tables, vram)?;
        for (index, glyph) in font.glyphs.iter().enumerate() {
            let start = 0x10 + index * 8;
            if block.get(start..start + 8) != Some(glyph.as_slice()) {
                return Err(FrameError::Resource("UNIF glyph loader stores missing"));
            }
        }
        let extra = font.bitmaps + u32_at(&block, 0xC)? as usize;
        for (index, icon) in font.icons.iter().enumerate() {
            let record = extra + 0x108 + index * 16;
            if u16_at(&block, record)? != icon.x
                || u16_at(&block, record + 2)? != icon.y
                || u16_at(&block, record + 4)? != vram.x.wrapping_sub(16) as u16
                || u16_at(&block, record + 6)? != icon.clut_y
            {
                return Err(FrameError::Resource("UNIF icon loader stores missing"));
            }
        }
        font.block = block;
        Ok(font)
    }

    /// Font height (header byte 0).
    pub fn height(&self) -> u8 {
        self.block.first().copied().unwrap_or(0)
    }

    /// Original UNIF header glyph count; the parsed mutable table has exactly this many entries.
    pub fn glyph_count(&self) -> usize {
        self.glyphs.len()
    }

    /// Header byte 1, subtracted from the text Y.
    pub fn baseline(&self) -> u8 {
        self.block.get(1).copied().unwrap_or(0)
    }

    /// Current font texture coordinates.
    pub fn vram(&self) -> FontVram {
        self.vram
    }

    /// `39394` for the ASCII mapping published by the UNIF loader at `17B50`.
    /// Only the 128 halfwords before the icon header belong to this mapping.
    pub fn map_ascii(&self, byte: u8) -> Result<u16, FrameError> {
        if byte >= 128 {
            return Err(FrameError::Unsupported("non-ASCII UNIF mapping input"));
        }
        let extra = self.ascii_mapping_offset()?;
        let offset = extra
            .checked_add(usize::from(byte) * 2)
            .ok_or(FrameError::Resource("UNIF mapping offset"))?;
        u16_at(&self.block, offset)
    }

    /// Resource-relative ASCII table offset published by the original UNIF loader.
    pub fn ascii_mapping_offset(&self) -> Result<usize, FrameError> {
        self.bitmaps
            .checked_add(
                usize::try_from(u32_at(&self.block, 0xC)?)
                    .map_err(|_| FrameError::Resource("UNIF mapping offset"))?,
            )
            .ok_or(FrameError::Resource("UNIF mapping offset"))
    }

    fn glyph(&self, c: u16) -> Result<[u8; 8], FrameError> {
        self.glyphs
            .get(usize::from(c))
            .copied()
            .ok_or(FrameError::Unsupported("character outside the glyph table"))
    }
}

/// One cache slot (`[0x0007DB7C]`, 8 bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, hp2_checkpoint::Snapshot)]
pub struct Slot {
    /// Cached character (0 = none).
    pub ch: u16,
    /// Used during the current frame.
    pub used: bool,
    /// X in pixels.
    pub x: u16,
    /// Y in rows.
    pub y: u16,
}

/// The glyph cache, the font texture buffer and the glyph table entries it rewrites.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct GlyphCache {
    font: Font,
    /// The 96 slots.
    pub slots: Vec<Slot>,
    /// The texture buffer `[0x0007DB78]`, 48 x 159 words; `None` where the model wrote nothing
    /// (the game's buffer is a reused heap block whose other contents are not modelled).
    pub texture: Vec<Option<u16>>,
    /// `[0x0007DCE0]`.
    pub dirty: bool,
    /// Characters expanded so far, in order, with their slot.
    pub expansions: Vec<(u16, usize)>,
    // Slot byte 3 has no cache-init writer. Preserve its independent validity at typed handoff.
    slot_padding: Vec<Option<u8>>,
}

/// The state-8 text CLUT upload.
pub fn text_clut() -> Transfer {
    text_clut_at(FontVram {
        x: FONT_X,
        y: FONT_Y,
    })
}

/// The CLUT `fn_0005B054` uploads to (`vram.x - 16`, `vram.y + 0x41`): 15 zero entries, then
/// `0xFFFF` (`memset(…, 0, 0x20)` and the halfword `-1` at the end of the stack buffer).
pub fn text_clut_at(vram: FontVram) -> Transfer {
    let mut words = vec![0u16; 16];
    if let Some(last) = words.last_mut() {
        *last = 0xffff;
    }
    Transfer {
        x: vram.x.wrapping_sub(0x10) as u16,
        y: vram.y.wrapping_add(0x41) as u16,
        w: 16,
        h: 1,
        words,
    }
}

impl GlyphCache {
    /// `fn_0005B054`: slots 8 per row, 24 pixels apart, rows `height` apart; no glyph cached.
    pub fn new(font: Font) -> Self {
        let mut slots = vec![Slot::default(); SLOTS];
        for (i, s) in slots.iter_mut().enumerate() {
            s.x = ((i % 8) * 0x18) as u16;
            s.y = ((i / 8) as u16).wrapping_mul(u16::from(font.height()));
        }
        let mut font = font;
        for g in &mut font.glyphs {
            g[2] = 0xff;
        }
        Self {
            font,
            slots,
            texture: vec![None; usize::from(FONT_W) * usize::from(FONT_H)],
            dirty: false,
            expansions: Vec::new(),
            slot_padding: vec![None; SLOTS],
        }
    }

    /// Retains source-initialized slot fields, padding validity, texture and dirty input.
    /// The fields written by `5B054` must already match its completed result. Dirty and texture
    /// are retained verbatim because that function writes neither of them. This conversion does
    /// not establish the provenance of those caller-owned inputs or run any GPU operation.
    pub fn from_initialized(
        font: Font,
        slot_bytes: &[Option<u8>],
        texture: Vec<Option<u16>>,
        dirty: bool,
    ) -> Result<Self, FrameError> {
        if slot_bytes.len() != SLOTS * 8
            || texture.len() != usize::from(FONT_W) * usize::from(FONT_H)
            || font.glyphs.iter().any(|glyph| glyph[2] != 0xFF)
        {
            return Err(FrameError::Resource("font cache initialization incomplete"));
        }
        let byte = |index| {
            slot_bytes
                .get(index)
                .copied()
                .flatten()
                .ok_or(FrameError::Resource("font cache slot byte missing"))
        };
        let half =
            |index| Ok::<_, FrameError>(u16::from_le_bytes([byte(index)?, byte(index + 1)?]));
        let mut slots = Vec::with_capacity(SLOTS);
        let mut slot_padding = Vec::with_capacity(SLOTS);
        for index in 0..SLOTS {
            let offset = index * 8;
            let slot = Slot {
                ch: half(offset)?,
                used: byte(offset + 2)? != 0,
                x: half(offset + 4)?,
                y: half(offset + 6)?,
            };
            if slot.ch != 0
                || slot.used
                || slot.x != ((index % 8) * 24) as u16
                || slot.y != ((index / 8) as u16).wrapping_mul(u16::from(font.height()))
            {
                return Err(FrameError::Resource(
                    "font cache slot initializer stores missing",
                ));
            }
            slots.push(slot);
            slot_padding.push(slot_bytes.get(offset + 3).copied().flatten());
        }
        Ok(Self {
            font,
            slots,
            texture,
            dirty,
            expansions: Vec::new(),
            slot_padding,
        })
    }

    /// Preserved byte `+3` of each slot, including unknown validity; reads never initialize it.
    pub fn slot_padding(&self) -> &[Option<u8>] {
        &self.slot_padding
    }

    /// The font.
    pub fn font(&self) -> &Font {
        &self.font
    }

    /// `fn_0001970C(c)`: the width in the current mutable glyph table.
    pub fn glyph_width(&self, c: u16) -> Result<u8, FrameError> {
        Ok(self.font.glyph(c)?[0])
    }

    /// `fn_0005B1B0(c)`.
    pub fn touch(&mut self, tables: &FontTables, c: u16) -> Result<(), FrameError> {
        let g = self.font.glyph(c)?;
        if g[2] != 0xff {
            let slot = self
                .slots
                .get_mut(usize::from(g[1]))
                .ok_or(FrameError::Internal("slot index"))?;
            slot.used = true;
            return Ok(());
        }
        let Some(i) = self.slots.iter().position(|s| !s.used) else {
            return Ok(());
        };
        let slot = *self.slots.get(i).ok_or(FrameError::Internal("slot"))?;
        if slot.ch != 0
            && let Some(old) = self.font.glyphs.get_mut(usize::from(slot.ch))
        {
            old[2] = 0xff;
        }
        let (gx, gy) = ((slot.x & 0xff) as u8, (slot.y & 0xff) as u8);
        {
            let g = self
                .font
                .glyphs
                .get_mut(usize::from(c))
                .ok_or(FrameError::Internal("glyph"))?;
            g[2] = gx;
            g[3] = gy;
            g[1] = i as u8;
        }
        if let Some(s) = self.slots.get_mut(i) {
            s.used = true;
            s.ch = c;
        }
        // fn_0005AF0C(c, buffer + (g[3] * 0x18 + (g[2] >> 3)) * 4 bytes): 2 words per 8 pixels.
        let start_word = (usize::from(gy) * 0x18 + usize::from(gx >> 3)) * 2;
        self.expand(tables, c, start_word)?;
        self.expansions.push((c, i));
        self.dirty = true;
        Ok(())
    }

    /// `fn_0005AF0C`.
    fn expand(&mut self, tables: &FontTables, c: u16, start_word: usize) -> Result<(), FrameError> {
        let g = self.font.glyph(c)?;
        let width = usize::from(g[0]);
        let offset = usize::from(u16::from_le_bytes([g[4], g[5]]));
        let mut src = self.font.bitmaps + offset;
        for row in 0..usize::from(self.font.height()) {
            let mut dst = start_word + row * 0x30;
            let mut x = 0;
            while x < width {
                let byte = *self
                    .font
                    .block
                    .get(src)
                    .ok_or(FrameError::Resource("glyph bitmap"))?;
                src += 1;
                let hi = tables.glyph_nibbles[usize::from(byte >> 4)];
                let lo = tables.glyph_nibbles[usize::from(byte & 0xf)];
                *self
                    .texture
                    .get_mut(dst)
                    .ok_or(FrameError::Internal("font texture"))? = Some(hi);
                *self
                    .texture
                    .get_mut(dst + 1)
                    .ok_or(FrameError::Internal("font texture"))? = Some(lo);
                dst += 2;
                x += 8;
            }
        }
        Ok(())
    }

    /// The state-8 frame-end operation.
    pub fn end_frame(
        &mut self,
        tables: &Tables,
    ) -> Result<Option<(Transfer, Vec<bool>)>, FrameError> {
        self.end_frame_with_tables(&FontTables::from(tables))
    }

    /// `fn_0005B354` (end of every frame, before `DrawOTag`): the texture upload when dirty, the
    /// per-frame clear of the used flags, the icon glyph entries.
    pub fn end_frame_with_tables(
        &mut self,
        tables: &FontTables,
    ) -> Result<Option<(Transfer, Vec<bool>)>, FrameError> {
        let mut upload = None;
        self.end_frame_with_upload(tables, |transfer, known| {
            upload = Some((transfer, known));
            Ok::<(), FrameError>(())
        })
        .map_err(|error| match error {
            GlyphEndError::Frame(error) | GlyphEndError::Upload(error) => error,
        })?;
        Ok(upload)
    }

    /// Executes `5B354` with its required upload boundary before clearing dirty/used flags.
    /// The callback performs the original sync/upload/sync sequence. Failure leaves the cache
    /// prefix intact; transfer effects already completed by the callback are not rolled back.
    pub fn end_frame_with_upload<E>(
        &mut self,
        tables: &FontTables,
        mut upload: impl FnMut(Transfer, Vec<bool>) -> Result<(), E>,
    ) -> Result<(), GlyphEndError<E>> {
        if self.dirty {
            let known: Vec<bool> = self.texture.iter().map(Option::is_some).collect();
            let words = self.texture.iter().map(|w| w.unwrap_or(0)).collect();
            upload(
                Transfer {
                    x: self.font.vram.x as u16,
                    y: self.font.vram.y as u16,
                    w: FONT_W,
                    h: FONT_H,
                    words,
                },
                known,
            )
            .map_err(GlyphEndError::Upload)?;
            self.dirty = false;
        }
        for s in &mut self.slots {
            s.used = false;
        }
        for (k, icon) in self.font.icons.clone().iter().enumerate() {
            let code = *tables
                .icon_codes
                .get(k)
                .ok_or(FrameError::Resource("more icons than icon codes"))?;
            let g = self
                .font
                .glyphs
                .get_mut(usize::from(code))
                .ok_or(FrameError::Resource("icon code"))?;
            g[2] = (icon.x & 0xff) as u8;
            g[3] = (icon.y & 0xff) as u8;
            g[0] = (icon.w & 0xff) as u8;
            g[6] = (icon.h & 0xff) as u8;
            g[7] = (icon.clut_y & 0xff) as u8;
            g[1] = (0xfe_u8).wrapping_sub(k as u8);
        }
        Ok(())
    }

    /// `fn_000197BC(c, x, y, color)`: returns the advance.
    pub fn draw_char(
        &mut self,
        ot: &mut OrderingTable,
        tables: &FontTables,
        c: u16,
        x: i32,
        y: i32,
        color: u32,
    ) -> Result<i32, FrameError> {
        self.draw_char_with_sink(tables, c, x, y, color, |index, element, packet| {
            ot.add_prim(index, element, packet)
        })
        .map_err(|error| match error {
            GlyphDrawError::Frame(error) | GlyphDrawError::Sink(error) => error,
        })
    }

    /// `fn_000197BC(c, x, y, color)`, emitting the SPRT and then DR_MODE packet to one caller-owned
    /// packet destination. A sink error stops emission immediately, retaining cache mutations and
    /// any previously completed packets.
    pub fn draw_char_with_sink<E>(
        &mut self,
        tables: &FontTables,
        c: u16,
        x: i32,
        y: i32,
        color: u32,
        mut emit: impl FnMut(usize, Element, Packet) -> Result<(), E>,
    ) -> Result<i32, GlyphDrawError<E>> {
        if usize::from(c) >= self.font.glyphs.len() {
            return Ok(0);
        }
        if c != 0x20 {
            let mut y = y;
            let g = self.font.glyph(c)?;
            let element = if g[7] == b'A' {
                Element::HintGlyph
            } else {
                Element::HintIcon
            };
            if g[7] == b'A' {
                self.touch(tables, c)?;
            } else if c == 0x40 {
                y = y.wrapping_sub(5);
            } else {
                y = y.wrapping_add(1);
            }
            let g = self.font.glyph(c)?;
            let vram = self.font.vram;
            let texture_u = ((vram.x - ((vram.x >> 6) << 6)) << 2) as u8;
            let sprite = Rectangle {
                opcode: 0x64,
                color,
                x: crate::background::coord(x),
                y: crate::background::coord(y.wrapping_sub(i32::from(self.font.baseline()))),
                u: g[2].wrapping_add(texture_u),
                v: (vram.y as u8).wrapping_add(g[3]),
                clut: get_clut(
                    vram.x.wrapping_sub(0x10),
                    vram.y.wrapping_add(i32::from(g[7])),
                ),
                w: u16::from(g[0]),
                h: u16::from(g[6]),
            };
            emit(0, element, vec![Gp0::Rectangle(sprite)]).map_err(GlyphDrawError::Sink)?;
            let tpage = get_tpage(0, 0, (vram.x >> 6) << 6, (vram.y >> 8) << 8);
            emit(0, element, draw_mode(tpage)).map_err(GlyphDrawError::Sink)?;
        }
        Ok(i32::from(self.glyph_width(c)?))
    }

    /// `fn_0001A340(text, y)`: one centred line, color 0x808080, width 0x200. Text that
    /// `fn_00019B94` would split into two lines is not covered.
    pub fn draw_line(
        &mut self,
        ot: &mut OrderingTable,
        tables: &Tables,
        text: &[u16],
        y: i32,
    ) -> Result<(), FrameError> {
        let font_tables = FontTables::from(tables);
        let mut total: u32 = 0;
        for &c in text {
            if c == 0x5c {
                return Err(FrameError::Unsupported("text with a line break"));
            }
            total += u32::from(self.glyph_width(c)?);
        }
        if total > 0x1c2 {
            return Err(FrameError::Unsupported("text wider than 0x1C2 (two lines)"));
        }
        let color = 0x80 | (0x80 << 8) | (0x80 << 16);
        let mut x = (0x200 >> 1) - (total >> 1) as i32;
        for &c in text {
            x += self.draw_char(ot, &font_tables, c, x, y, color)?;
        }
        Ok(())
    }

    /// The glyph table entry of `c` (for diagnostics).
    pub fn glyph_entry(&self, c: u16) -> Option<[u8; 8]> {
        self.font.glyphs.get(usize::from(c)).copied()
    }
}

/// An error from [`GlyphCache::draw_char_with_sink`].
#[derive(Debug)]
pub enum GlyphDrawError<E> {
    /// Font parsing, cache, or packet construction failed.
    Frame(FrameError),
    /// The caller-owned packet sink rejected a packet.
    Sink(E),
}

impl<E> From<FrameError> for GlyphDrawError<E> {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}

/// The string table of `AMERICAN.BIN` as `fn_000190F0` builds it: 0x14F entries, each a 16-bit
/// length, two bytes, then that many bytes of 16-bit characters; the pointer is to the characters.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Strings {
    data: Vec<u8>,
    starts: Vec<usize>,
}

impl Strings {
    /// Builds the table from the bytes of the second read.
    pub fn parse(data: &[u8]) -> Result<Self, FrameError> {
        let mut starts = Vec::with_capacity(0x14f);
        let mut p = 0usize;
        for _ in 0..0x14f {
            let len = usize::from(
                u16_at(data, p).map_err(|_| FrameError::Resource("AMERICAN.BIN table"))?,
            );
            starts.push(p + 4);
            p += 4 + len;
        }
        Ok(Self {
            data: data.to_vec(),
            starts,
        })
    }

    /// Byte offset in the loaded payload published by source store 1921C.
    /// The table operand is a byte offset and must name one complete aligned pointer cell.
    pub fn entry_offset(&self, table_offset: usize) -> Result<usize, FrameError> {
        if !table_offset.is_multiple_of(4) {
            return Err(FrameError::Resource("unaligned string table offset"));
        }
        self.starts
            .get(table_offset / 4)
            .copied()
            .ok_or(FrameError::Resource("string index"))
    }

    /// Reads a terminated string from a checked byte offset in the same immutable payload.
    /// This supports native pointer consumers without rebuilding a second string table.
    pub fn text_at_payload_offset(&self, start: usize) -> Result<Vec<u16>, FrameError> {
        if !start.is_multiple_of(2) {
            return Err(FrameError::Resource("unaligned string payload offset"));
        }
        let mut out = Vec::new();
        let mut p = start;
        loop {
            let c =
                u16_at(&self.data, p).map_err(|_| FrameError::Resource("string not terminated"))?;
            if c == 0 {
                return Ok(out);
            }
            out.push(c);
            p = p
                .checked_add(2)
                .ok_or(FrameError::Resource("string offset overflow"))?;
        }
    }

    /// The text at table byte offset `offset` (a multiple of 4), up to its zero character.
    pub fn text_at(&self, offset: usize) -> Result<Vec<u16>, FrameError> {
        let start = *self
            .starts
            .get(offset / 4)
            .ok_or(FrameError::Resource("string index"))?;
        let mut out = Vec::new();
        let mut p = start;
        loop {
            let c =
                u16_at(&self.data, p).map_err(|_| FrameError::Resource("string not terminated"))?;
            if c == 0 {
                return Ok(out);
            }
            out.push(c);
            p += 2;
        }
    }
}

/// Failure in the frame-end cache operation or the required physical upload sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GlyphEndError<E> {
    /// Font/cache state could not complete its next source operation.
    Frame(FrameError),
    /// Sync/upload/sync failed before dirty clearing and the per-frame cache suffix.
    Upload(E),
}
impl<E> From<FrameError> for GlyphEndError<E> {
    fn from(error: FrameError) -> Self {
        Self::Frame(error)
    }
}
