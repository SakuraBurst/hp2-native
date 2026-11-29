//! GP0 commands of the subset, decoded the way PCSX-Redux 176ab981 decodes them
//! (`src/core/gpu.cc`: `Poly::processWrite`, `Rect::processWrite`, `FastFill::processWrite`,
//! `BlitVramVram::processWrite`, `Command::processWrite` for the 0xE1..0xE6 environment words).
//!
//! Decoding keeps only the bits the GPU uses, so two command streams that differ only in ignored
//! bits (for example the upper half of the third and fourth texture-coordinate words of a quad)
//! decode to equal values.

use crate::GpuError;

/// One vertex of a polygon command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PolyVertex {
    /// 24-bit color word (only meaningful for the first vertex of a flat polygon and for every
    /// vertex of a gouraud polygon; flat polygons repeat the first color here).
    pub color: u32,
    /// X, the low 11 bits of the coordinate field, sign-extended.
    pub x: i16,
    /// Y, sign-extended like X.
    pub y: i16,
    /// Texture U (textured polygons only, else 0).
    pub u: u8,
    /// Texture V (textured polygons only, else 0).
    pub v: u8,
}

/// A polygon command, GP0(20h..3Fh).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Polygon {
    /// The command byte.
    pub opcode: u8,
    /// Three or four vertices, in command order.
    pub vertices: Vec<PolyVertex>,
    /// CLUT field (textured only): X / 16 in bits 0-5, Y in bits 6-15.
    pub clut: u16,
    /// Texture page field of the second texture word, masked to the bits the GPU takes from a
    /// polygon (`0x09FF`: page X, page Y, blending, depth, bit 11).
    pub tpage: u16,
}

impl Polygon {
    /// Gouraud shading (opcode bit 4).
    pub fn gouraud(&self) -> bool {
        self.opcode & 0x10 != 0
    }
    /// Four vertices (opcode bit 3).
    pub fn quad(&self) -> bool {
        self.opcode & 0x08 != 0
    }
    /// Textured (opcode bit 2).
    pub fn textured(&self) -> bool {
        self.opcode & 0x04 != 0
    }
    /// Semi-transparent (opcode bit 1).
    pub fn semi(&self) -> bool {
        self.opcode & 0x02 != 0
    }
    /// Raw texture, no modulation (opcode bit 0).
    pub fn raw_texture(&self) -> bool {
        self.opcode & 0x01 != 0
    }
}

/// A rectangle command, GP0(60h..7Fh).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Rectangle {
    /// The command byte.
    pub opcode: u8,
    /// 24-bit color word.
    pub color: u32,
    /// X, sign-extended 11-bit.
    pub x: i16,
    /// Y, sign-extended 11-bit.
    pub y: i16,
    /// Texture U (textured only).
    pub u: u8,
    /// Texture V (textured only).
    pub v: u8,
    /// CLUT field (textured only).
    pub clut: u16,
    /// Width field (variable size only; the fixed sizes carry 1, 8 or 16).
    pub w: u16,
    /// Height field.
    pub h: u16,
}

/// Simple flat, untextured GP0(40h/42h) line. Gouraud and polylines remain unsupported.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Line {
    /// Opcode40 (opaque) or42 (semi-transparent).
    pub opcode: u8,
    /// BGR888 command color.
    pub color: u32,
    /// Two signed 11-bit `[x, y]` endpoints.
    pub vertices: [[i16; 2]; 2],
}

impl Rectangle {
    /// Textured (opcode bit 2).
    pub fn textured(&self) -> bool {
        self.opcode & 0x04 != 0
    }
    /// Semi-transparent (opcode bit 1).
    pub fn semi(&self) -> bool {
        self.opcode & 0x02 != 0
    }
    /// Raw texture (opcode bit 0).
    pub fn raw_texture(&self) -> bool {
        self.opcode & 0x01 != 0
    }
    /// Size selector, opcode bits 3-4: 0 variable, 1 = 1x1, 2 = 8x8, 3 = 16x16.
    pub fn size_selector(&self) -> u8 {
        (self.opcode >> 3) & 3
    }
}

/// A decoded GP0 command of the subset.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Gp0 {
    /// GP0(00h) and the other words of command type 0 the GPU ignores (raw word kept).
    Nop(u32),
    /// GP0(01h) clear texture cache.
    ClearCache,
    /// GP0(02h) fill rectangle: 24-bit color, raw position and size fields.
    Fill {
        /// 24-bit color.
        color: u32,
        /// X field (low 16 bits of the second word).
        x: u16,
        /// Y field.
        y: u16,
        /// Width field.
        w: u16,
        /// Height field.
        h: u16,
    },
    /// GP0(20h..3Fh).
    Polygon(Polygon),
    /// GP0(40h/42h) flat simple line.
    Line(Line),
    /// GP0(60h..7Fh).
    Rectangle(Rectangle),
    /// GP0(80h..9Fh) VRAM-to-VRAM copy, coordinates sign-extended 11-bit, raw size fields.
    CopyVram {
        /// Source X.
        src_x: i16,
        /// Source Y.
        src_y: i16,
        /// Destination X.
        dst_x: i16,
        /// Destination Y.
        dst_y: i16,
        /// Width field.
        w: u16,
        /// Height field.
        h: u16,
    },
    /// GP0(E1h), low 24 bits.
    TexPage(u32),
    /// GP0(E2h), low 24 bits.
    TexWindow(u32),
    /// GP0(E3h), low 24 bits.
    DrawAreaStart(u32),
    /// GP0(E4h), low 24 bits.
    DrawAreaEnd(u32),
    /// GP0(E5h), low 24 bits.
    DrawOffset(u32),
    /// GP0(E6h), low 24 bits.
    MaskBit(u32),
}

fn sign11(v: u32) -> i16 {
    let low = v & 0x7ff;
    let signed = if low & 0x400 != 0 {
        i32::try_from(low).unwrap_or(0) - 0x800
    } else {
        i32::try_from(low).unwrap_or(0)
    };
    i16::try_from(signed).unwrap_or(0)
}

fn lo16(v: u32) -> u16 {
    u16::try_from(v & 0xffff).unwrap_or(0)
}

fn hi16(v: u32) -> u16 {
    u16::try_from(v >> 16).unwrap_or(0)
}

fn byte(v: u32, shift: u32) -> u8 {
    u8::try_from((v >> shift) & 0xff).unwrap_or(0)
}

/// Number of words of the command that starts with `first`, for the commands of the subset.
pub fn command_len(first: u32) -> Result<usize, GpuError> {
    let op = first >> 24;
    Ok(match op {
        0x00 | 0x01 | 0x03..=0x1e => 1,
        0x02 => 3,
        0x40 | 0x42 => 3,
        0x20..=0x3f => {
            let gouraud = op & 0x10 != 0;
            let n = if op & 0x08 != 0 { 4 } else { 3 };
            let per = 1 + usize::from(op & 0x04 != 0) + usize::from(gouraud);
            1 + n * per - usize::from(gouraud)
        }
        0x60..=0x7f => 2 + usize::from(op & 0x04 != 0) + usize::from((op >> 3) & 3 == 0),
        0x80..=0x9f => 4,
        0xe1..=0xe6 => 1,
        _ => {
            return Err(GpuError::Unsupported {
                what: "GP0 command",
                value: first,
            });
        }
    })
}

/// Decodes the command at the start of `words`; returns it and the number of words it used.
pub fn decode(words: &[u32]) -> Result<(Gp0, usize), GpuError> {
    let first = *words
        .first()
        .ok_or(GpuError::Truncated { needed: 1, got: 0 })?;
    let len = command_len(first)?;
    let w = words.get(..len).ok_or(GpuError::Truncated {
        needed: len,
        got: words.len(),
    })?;
    let word = |i: usize| w.get(i).copied().ok_or(GpuError::Internal("command word"));
    let op = first >> 24;
    let cmd = match op {
        0x40 | 0x42 => {
            let a = word(1)?;
            let b = word(2)?;
            Gp0::Line(Line {
                opcode: byte(first, 24),
                color: first & 0xff_ffff,
                vertices: [[sign11(a), sign11(a >> 16)], [sign11(b), sign11(b >> 16)]],
            })
        }
        0x01 => Gp0::ClearCache,
        0x02 => {
            let (xy, wh) = (word(1)?, word(2)?);
            Gp0::Fill {
                color: first & 0xff_ffff,
                x: lo16(xy),
                y: hi16(xy),
                w: lo16(wh),
                h: hi16(wh),
            }
        }
        0x20..=0x3f => {
            let opcode = byte(first, 24);
            let gouraud = op & 0x10 != 0;
            let textured = op & 0x04 != 0;
            let raw = op & 0x01 != 0;
            let n = if op & 0x08 != 0 { 4 } else { 3 };
            let mut vertices = Vec::with_capacity(n);
            let (mut clut, mut tpage) = (0, 0);
            let mut i = 0;
            let mut color0 = first & 0xff_ffff;
            for k in 0..n {
                let color = if gouraud && k > 0 {
                    let c = word(i)? & 0xff_ffff;
                    i += 1;
                    c
                } else {
                    if k == 0 {
                        i += 1;
                    }
                    color0
                };
                let color = if textured && raw { 0x80_8080 } else { color };
                if k == 0 {
                    color0 = color;
                }
                let xy = word(i)?;
                i += 1;
                let (mut u, mut v) = (0, 0);
                if textured {
                    let uv = word(i)?;
                    i += 1;
                    u = byte(uv, 0);
                    v = byte(uv, 8);
                    if k == 0 {
                        clut = hi16(uv);
                    } else if k == 1 {
                        tpage = hi16(uv) & 0x09ff;
                    }
                }
                vertices.push(PolyVertex {
                    color,
                    x: sign11(xy),
                    y: sign11(xy >> 16),
                    u,
                    v,
                });
            }
            if !gouraud {
                for vtx in &mut vertices {
                    vtx.color = color0;
                }
            }
            Gp0::Polygon(Polygon {
                opcode,
                vertices,
                clut,
                tpage,
            })
        }
        0x60..=0x7f => {
            let opcode = byte(first, 24);
            let textured = op & 0x04 != 0;
            let xy = word(1)?;
            let mut i = 2;
            let (mut u, mut v, mut clut) = (0, 0, 0);
            if textured {
                let uv = word(i)?;
                i += 1;
                u = byte(uv, 0);
                v = byte(uv, 8);
                clut = hi16(uv);
            }
            let (w16, h16) = match (op >> 3) & 3 {
                0 => {
                    let wh = word(i)?;
                    (lo16(wh), hi16(wh))
                }
                1 => (1, 1),
                2 => (8, 8),
                _ => (16, 16),
            };
            Gp0::Rectangle(Rectangle {
                opcode,
                color: first & 0xff_ffff,
                x: sign11(xy),
                y: sign11(xy >> 16),
                u,
                v,
                clut,
                w: w16,
                h: h16,
            })
        }
        0x80..=0x9f => {
            let (s, d, wh) = (word(1)?, word(2)?, word(3)?);
            Gp0::CopyVram {
                src_x: sign11(s),
                src_y: sign11(s >> 16),
                dst_x: sign11(d),
                dst_y: sign11(d >> 16),
                w: lo16(wh),
                h: hi16(wh),
            }
        }
        0xe1 => Gp0::TexPage(first & 0xff_ffff),
        0xe2 => Gp0::TexWindow(first & 0xff_ffff),
        0xe3 => Gp0::DrawAreaStart(first & 0xff_ffff),
        0xe4 => Gp0::DrawAreaEnd(first & 0xff_ffff),
        0xe5 => Gp0::DrawOffset(first & 0xff_ffff),
        0xe6 => Gp0::MaskBit(first & 0xff_ffff),
        _ => Gp0::Nop(first),
    };
    Ok((cmd, len))
}

/// Decodes a whole word stream into commands.
pub fn decode_all(mut words: &[u32]) -> Result<Vec<Gp0>, GpuError> {
    let mut out = Vec::new();
    while !words.is_empty() {
        let (cmd, len) = decode(words)?;
        out.push(cmd);
        words = words
            .get(len..)
            .ok_or(GpuError::Internal("decode advance"))?;
    }
    Ok(out)
}

fn xy_word(x: i16, y: i16) -> u32 {
    (u32::from(y.cast_unsigned()) << 16) | u32::from(x.cast_unsigned())
}

impl Gp0 {
    /// Encodes the command as GP0 words, with every bit the GPU ignores set to zero.
    pub fn encode(&self) -> Vec<u32> {
        match self {
            Gp0::Line(line) => {
                let [[x0, y0], [x1, y1]] = line.vertices;
                vec![
                    (u32::from(line.opcode) << 24) | line.color,
                    xy_word(x0, y0),
                    xy_word(x1, y1),
                ]
            }
            Gp0::Nop(w) => vec![*w],
            Gp0::ClearCache => vec![0x0100_0000],
            Gp0::Fill { color, x, y, w, h } => {
                vec![
                    0x0200_0000 | color,
                    (u32::from(*y) << 16) | u32::from(*x),
                    (u32::from(*h) << 16) | u32::from(*w),
                ]
            }
            Gp0::Polygon(p) => {
                let mut out = Vec::new();
                for (k, v) in p.vertices.iter().enumerate() {
                    if k == 0 {
                        let color = if p.textured() && p.raw_texture() {
                            0
                        } else {
                            v.color
                        };
                        out.push((u32::from(p.opcode) << 24) | color);
                    } else if p.gouraud() {
                        out.push(v.color);
                    }
                    out.push(xy_word(v.x, v.y));
                    if p.textured() {
                        let upper = match k {
                            0 => u32::from(p.clut),
                            1 => u32::from(p.tpage),
                            _ => 0,
                        };
                        out.push((upper << 16) | (u32::from(v.v) << 8) | u32::from(v.u));
                    }
                }
                out
            }
            Gp0::Rectangle(r) => {
                let mut out = vec![(u32::from(r.opcode) << 24) | r.color, xy_word(r.x, r.y)];
                if r.textured() {
                    out.push((u32::from(r.clut) << 16) | (u32::from(r.v) << 8) | u32::from(r.u));
                }
                if r.size_selector() == 0 {
                    out.push((u32::from(r.h) << 16) | u32::from(r.w));
                }
                out
            }
            Gp0::CopyVram {
                src_x,
                src_y,
                dst_x,
                dst_y,
                w,
                h,
            } => vec![
                0x8000_0000,
                xy_word(*src_x, *src_y),
                xy_word(*dst_x, *dst_y),
                (u32::from(*h) << 16) | u32::from(*w),
            ],
            Gp0::TexPage(v) => vec![0xe100_0000 | v],
            Gp0::TexWindow(v) => vec![0xe200_0000 | v],
            Gp0::DrawAreaStart(v) => vec![0xe300_0000 | v],
            Gp0::DrawAreaEnd(v) => vec![0xe400_0000 | v],
            Gp0::DrawOffset(v) => vec![0xe500_0000 | v],
            Gp0::MaskBit(v) => vec![0xe600_0000 | v],
        }
    }
}
