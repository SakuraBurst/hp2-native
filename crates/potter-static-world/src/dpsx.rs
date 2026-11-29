//! The `DPSX` branch of `fn_00017644` (from `0x00018260`): the relocation walk over the chunk, as
//! far as the vertex color sets of the world elements (`0x00018CB0`). The guest walk continues at
//! `0x00018CB4` with sections under `flags & 8`, `[gp+0x16D0] & 1`, `flags & 0x200` and later
//! flags; they are not walked here ([`DpsxWorld::walked_end`] is where this walk stops; in
//! `T1L2M001.WAD` the remaining 36 bytes of the chunk belong to them).
//!
//! The loader reads the chunk into one buffer (`[0x0007E0FC]`) and walks it with a cursor `s1`,
//! writing guest pointers into header fields. This port walks the same way and records the
//! offsets those pointers would hold; where the guest stores `-1` as "none" or relocates a stored
//! relative value, the port keeps `None` or the resolved offset. Every count, stride and branch is
//! the one the instructions use:
//!
//! | Section | Instructions | Stride / size |
//! |---|---|---|
//! | `flags` (`[gp+0x16AC]`), a word (`[0x0007E000]`), `0x800` skipped bytes | `0x000182A8..0x000182C4` | |
//! | model list 1: count, then per model a `0x68` header and arrays of `n1*8`, `n1*8`, `n2*20`, `(h5C+h5E+h60)*32` (decoded since task 015: [`Model`]) | `0x000182C4..0x00018340` | headers interleaved |
//! | list of `0x30` records with per-record arrays (the key blocks of `[+0x24]` decoded since task 015: [`AnimationRecord`]) | `0x00018344..0x00018508` | |
//! | `flags & 0x40000`: a count (low 16 bits) of `0xC00` blocks | `0x00018514..0x00018548` | |
//! | count of word lists, each `count + words` | `0x0001854C..0x00018580` | |
//! | model list 2 (the world meshes, `[0x0007F1D0]`): count, all `0x68` headers, then per mesh `n1*8` vertices, `n2*12` faces, `(h5C+h5E+h60)*32` | `0x00018584..0x00018614` | |
//! | `flags & 4`, `flags & 0x10`: one word each | `0x00018618..0x0001865C` | |
//! | world flag word; when non-zero: a word table, the world header (`0x98` bytes), cell table (`[hdr+0xC]` words), cell list nodes (`[hdr]*8`), optional `0x100`-byte block and table (`flags & 0x1000`), optional `0x00777666` grid (the light grid `[0x0007DFDC]`, [`LightGrid`]), element records (`[hdr]*24`), mesh index table (`[hdr]*4`), `h18*0x54`, `[hdr+0x20]*36`, `h4*64`, `[hdr]*64` unless `flags & 0x800000`, `flags & 0x10000`: `h1A*24` | `0x0001866C..0x00018940` | |
//! | `[0x0007F3DC]`-count of 32-byte records (the lights `[0x000802B8]`, [`Light`]) | `0x00018B1C..0x00018B3C` | |
//! | `flags & 0x8000`: color set table (`[hdr] + h1A` words with `flags & 0x10000000`), then per element with `k` sets `k * n1` words (`n1` of its mesh) | `0x00018B40..0x00018CB0` | |
//!
//! Model list 2 is what the static world pass draws: `fn_0001D920` takes the mesh of element `i`
//! from `[0x0007F1D0] + 0x68 * mesh_index[i]` (`0x0001D9B8..0x0001D9F4`).
//!
//! ## Pointer words
//!
//! Besides advancing its cursor, the walk writes pointers into the buffer. [`DpsxWorld::relocations`]
//! lists every such word of the walked part as a chunk offset and the chunk offset it points to
//! (`None` where the loader stores 0); a loader that adds the buffer base (`[0x0007E0FC]`, the walk's
//! `-0x1F04` load) to a stored chunk offset gives that stored offset as the target:
//!
//! | Words | Instructions | Value |
//! |---|---|---|
//! | model list 1 header `+0x4C`, `+0x50`, `+0x58`, `+0x64` | `0x000182D8..0x00018334` | the four arrays after the header |
//! | `0x30` record `+4` | `0x00018368..0x0001836C` | the `[+0]*4`-byte array after the record |
//! | `0x30` record `+0xC` | `0x00018378..0x00018398` | null when the stored word is 1, else the `[+8]*8`-byte array |
//! | `0x30` record `+0x14`, `+0x1C` | `0x0001839C..0x000183C4` | the `[+8]`-entry tables (`+0x14` only when `[+0x10] != 0`) |
//! | `0x30` record `+0x24`, `+0x28`, `+0x2C` | `0x000183CC..0x000183E8` | when `[+0x20] != 0`: the `[+0x20]`-entry table; `+0x28`, `+0x2C` null |
//! | entries of the `+0x14`, `+0x1C`, `+0x24` tables | `0x000183F4..0x000184F8` | per frame the next block (`+0x1C` entries null when `[+0x20] != 0`) |
//! | model list 2 header `+0x4C`, `+0x58`, `+0x64` | `0x000185BC..0x000185F8` | vertices, faces, polygon block |
//! | world header `+0x28`, `+0x40`, `+0x44`, `+0x48`, `+0x3C`, `+0x4C`, `+0x1C`, `+0x24`, `+0x30`, `+0x50`, `+0x54` | `0x00018694..0x00018944`, `0x00018B5C` | the word table and the sections after the header |
//! | cell table entries, cell node `+4` | `0x00018700..0x00018798` | null for `-1`, else the stored offset + `[hdr+0x44]` |
//! | `[hdr+0x18]` records (`0x54` bytes) `+0x24` | `0x00018878..0x000188D0` | when non-zero: the stored offset (+ buffer base) |
//! | `[hdr+0x1A]` records (24 bytes) `+0x14` | `0x0001895C..0x00018984` | the stored offset + `[hdr+0x4C]` |
//! | `[hdr+4]` records (64 bytes) `+0x18` | `0x000189B0..0x000189C8` | the stored offset (+ buffer base) |
//! | `[hdr+4]` records `+0x34`, `+0x20` | `0x000189CC..0x00018A30` | null for `-1`, else the stored offset + `[hdr+0x24]` / `+ [hdr+0x28]` |
//! | `[hdr+0x20]` records (`0x24` bytes) `+0`, `+4` | `0x00018A58..0x00018AA8` | a non-zero `+0` becomes the next record; the next record's `+4` the previous one |
//! | `[hdr+4]` records `+0x38` | `0x00018ABC..0x00018B18` | the last record of the `+0` chain from `+0x34` (when `+0x34` is non-null) |
//! | color table entries (`[hdr+0x54]`) | `0x00018B98..0x00018CB0` | for a non-zero set count: its color words |
//!
//! Not pointers and not in the list: the script words op `0xB1` rewrites at run time (the
//! instruction becomes `0x45`, the next word gets the buffer base added, `0x00043B88`), the
//! element word `+0x14` that `fn_000173EC` (called at `0x00018988`) sets from `[hdr+0x1A]` record
//! `+0xC` (element `hi16`, value `lo16`, `0x00017404..0x00017434`), and face marks of the draw pass.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::{Bytes, WorldError, add, mul, to_usize};

/// One vertex of a world mesh: the 8 bytes `fn_0005D748` loads into `VXY0` and `VZ0`
/// (`0x0005D790..0x0005D79C`). The fourth halfword goes into the unused high half of `VZ0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Vertex {
    /// X.
    pub x: i16,
    /// Y.
    pub y: i16,
    /// Z.
    pub z: i16,
    /// The fourth halfword, loaded but not used by `RTPS`.
    pub pad: i16,
}

/// One 12-byte face as `fn_0005D87C` reads it (`0x0005D8D4..0x0005D8E0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Face {
    /// The three words as stored.
    pub words: [u32; 3],
}

impl Face {
    /// Vertex indices: word 0 low/high, word 1 low/high (the fourth is used for quads only).
    pub fn indices(&self) -> [u16; 4] {
        [
            (self.words[0] & 0xFFFF) as u16,
            (self.words[0] >> 16) as u16,
            (self.words[1] & 0xFFFF) as u16,
            (self.words[1] >> 16) as u16,
        ]
    }
    /// Texture record index: low 16 bits of word 2 (`0x0005DA50`).
    pub fn texture(&self) -> u16 {
        (self.words[2] & 0xFFFF) as u16
    }
    /// The byte the face pass tests (`word2 >> 24`, `0x0005D8DC`): `8` quad, `4` no back-face
    /// test, `0x20` semi-transparent command, `0x12` ordering-table adjustments.
    pub fn mode(&self) -> u8 {
        (self.words[2] >> 24) as u8
    }
    /// Bits 16..17 of word 2: ordering-table placement (`0x0005DAA8..0x0005DAC0`).
    pub fn ot_bits(&self) -> u8 {
        ((self.words[2] >> 16) & 3) as u8
    }
}

/// A mesh of model list 2.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Mesh {
    /// Index in the list.
    pub index: usize,
    /// The `0x68`-byte header as stored (pointer fields hold their file values).
    pub header: Vec<u8>,
    /// Byte range of the header in the chunk.
    pub header_range: Range<usize>,
    /// `h62`: the mesh used beyond the LOD distance (`0x0001DA14`), 0 = none.
    pub lod_mesh: u16,
    /// Vertices (`n1 = [hdr+0x48]`).
    pub vertices: Vec<Vertex>,
    /// Their byte range.
    pub vertices_range: Range<usize>,
    /// Faces (`n2 = [hdr+0x54]`).
    pub faces: Vec<Face>,
    /// Their byte range.
    pub faces_range: Range<usize>,
    /// The `(h5C + h5E + h60) * 32` bytes after the faces (not used by the static pass).
    pub polygon_block_range: Range<usize>,
}

/// One element record (24 bytes at `[hdr+0x3C] + 24 * i`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Element {
    /// Index.
    pub index: usize,
    /// The record as stored.
    pub record: [u8; 24],
    /// Its byte range.
    pub record_range: Range<usize>,
    /// The mesh index (`[[hdr+0x4C] + 4 * i]`).
    pub mesh: u32,
    /// The color sets (`[[hdr+0x54] + 4 * i]` sets of `n1` words), if any.
    pub colors: Option<ColorSets>,
}

impl Element {
    /// `(h2 >> 10) & 3`: which of the four rotation matrices `M[k]` the transform uses
    /// (`lhu 0x2(a1); srl 5; andi 0x60` at `0x0001BC04..0x0001BC14`).
    pub fn rotation(&self) -> u8 {
        let h2 = u16::from_le_bytes([self.record[2], self.record[3]]);
        ((h2 >> 10) & 3) as u8
    }
    /// The position words at `+8`, `+0xC`, `+0x10` (`0x0001BB1C..0x0001BB2C`).
    pub fn position(&self) -> [i32; 3] {
        let r = &self.record;
        [
            i32::from_le_bytes([r[8], r[9], r[10], r[11]]),
            i32::from_le_bytes([r[12], r[13], r[14], r[15]]),
            i32::from_le_bytes([r[16], r[17], r[18], r[19]]),
        ]
    }
    /// The word at `+0x14`: color table index used with the LOD mesh (`0x0001DA90`).
    pub fn lod_colors(&self) -> i32 {
        let r = &self.record;
        i32::from_le_bytes([r[20], r[21], r[22], r[23]])
    }
}

/// The color sets of one entry of the color table.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ColorSets {
    /// Number of sets.
    pub sets: u32,
    /// `sets * n1` words.
    pub words: Vec<u32>,
    /// Their byte range.
    pub range: Range<usize>,
}

/// The world grid: `[hdr+0x10]` x `[hdr+0x14]` cells, each with a list of element indices
/// (`[hdr+0x40]` cell table of node offsets, `[hdr+0x44]` nodes of `(element, next)`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Grid {
    /// Cells per row.
    pub width: u32,
    /// Rows.
    pub height: u32,
    /// Element indices per cell, row-major.
    pub cells: Vec<Vec<u32>>,
}

/// The decoded `DPSX` chunk (the parts the static world pass uses).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct DpsxWorld {
    /// The flags word.
    pub flags: u32,
    /// Record-pool count written at `18658`: the optional flag-0x10 word, otherwise 200.
    pub graphics_record_count: u32,
    /// Model list 2.
    pub meshes: Vec<Mesh>,
    /// Offset of the world header in the chunk.
    pub world_header: usize,
    /// The world header as stored (`0x98` bytes).
    pub world_header_bytes: Vec<u8>,
    /// The elements.
    pub elements: Vec<Element>,
    /// The color table entries past the elements (`h1A` of them with `flags & 0x10000000`).
    pub extra_colors: Vec<Option<ColorSets>>,
    /// The grid.
    pub grid: Grid,
    /// Where this walk stops: the end of the vertex color sets (`0x00018CB0`).
    pub walked_end: usize,
    /// The pointer words the walk writes (see the module table): chunk offset of the word -> chunk
    /// offset of its target, `None` where the loader stores 0.
    pub relocations: BTreeMap<u32, Option<u32>>,
    /// The words of each script word list (after its count word), as chunk byte ranges.
    pub word_lists: Vec<Range<usize>>,
    /// Model list 1 (the models an object's `[obj+0xCC]` points to; task 015).
    pub models: Vec<Model>,
    /// The `0x30` records (the animation records `[obj+0x138]` points to), in chunk order.
    pub animations: Vec<AnimationRecord>,
    /// The 32-byte records `[0x000802B8]` (`[0x0007F3DC]` of them): the lights of the map.
    pub lights: Vec<Light>,
    /// The cells after the `0x00777666` marker (`[0x0007DFDC]`), if the chunk has them.
    pub light_grid: Option<LightGrid>,
}

/// One 20-byte face of a model-list-1 model as the actor pass of `fn_00020270` reads it
/// (`0x00022398..0x000223A8`, `0x000226AC`): vertex indices in the halves of `+8` and `+0xC`
/// (`+0xE` only for quads), the texture record index in the low half and the face flags in the
/// high half of `+0x10`. The words `+0` and `+4` are not read by that pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ModelFace {
    /// The five words as stored.
    pub words: [u32; 5],
}

impl ModelFace {
    /// Vertex indices: `+8` low/high, `+0xC` low/high.
    pub fn indices(&self) -> [u16; 4] {
        [
            (self.words[2] & 0xFFFF) as u16,
            (self.words[2] >> 16) as u16,
            (self.words[3] & 0xFFFF) as u16,
            (self.words[3] >> 16) as u16,
        ]
    }
    /// The texture record index (low half of `+0x10`).
    pub fn texture(&self) -> u16 {
        (self.words[4] & 0xFFFF) as u16
    }
    /// The face flags (high half of `+0x10`): the actor pass tests `0x800` quad, `0x400` no
    /// back-face test, `0x2000` semi-transparent command, `0x4000` the fixed color `0x808080`.
    pub fn flags(&self) -> u16 {
        (self.words[4] >> 16) as u16
    }
}

/// A model of model list 1 (`0x000182C4..0x00018340`): the `0x68`-byte header, `n1 = [+0x48]`
/// vertices (`[+0x4C]`), `n1` normals (`[+0x50]`), `n2 = [+0x54]` faces of 20 bytes (`[+0x58]`)
/// and `(h5C + h5E + h60) * 32` bytes (`[+0x64]`). The actor pass projects the nine vectors at
/// `+0..+0x48` of the header as a bounding test (`0x000207B4..0x00020838`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Model {
    /// Index in the list.
    pub index: usize,
    /// The header as stored.
    pub header: Vec<u8>,
    /// Byte range of the header in the chunk.
    pub header_range: Range<usize>,
    /// The nine vectors of the header (`+0..+0x48`, 8 bytes each).
    pub bounds: [Vertex; 9],
    /// Vertices.
    pub vertices: Vec<Vertex>,
    /// Their byte range.
    pub vertices_range: Range<usize>,
    /// Normals (same layout and count as the vertices).
    pub normals: Vec<Vertex>,
    /// Their byte range.
    pub normals_range: Range<usize>,
    /// Faces.
    pub faces: Vec<ModelFace>,
    /// Their byte range.
    pub faces_range: Range<usize>,
    /// The `(h5C + h5E + h60) * 32` bytes after the faces (not read by the actor pass).
    pub polygon_block_range: Range<usize>,
}

fn vertex_at(b: &Bytes<'_>, o: usize) -> Result<Vertex, WorldError> {
    Ok(Vertex {
        x: b.i16(o)?,
        y: b.i16(add(o, 2)?)?,
        z: b.i16(add(o, 4)?)?,
        pad: b.i16(add(o, 6)?)?,
    })
}

impl Model {
    /// Decodes a model whose ranges the walk has already checked against the chunk.
    #[allow(clippy::too_many_arguments)]
    fn decode(
        b: &Bytes<'_>,
        index: usize,
        h: usize,
        vstart: usize,
        nstart: usize,
        fstart: usize,
        pstart: usize,
        end: usize,
        n1: usize,
        n2: usize,
    ) -> Result<Self, WorldError> {
        let mut bounds = [Vertex {
            x: 0,
            y: 0,
            z: 0,
            pad: 0,
        }; 9];
        for (k, v) in bounds.iter_mut().enumerate() {
            *v = vertex_at(b, add(h, 8 * k)?)?;
        }
        let mut vertices = Vec::with_capacity(n1);
        let mut normals = Vec::with_capacity(n1);
        for k in 0..n1 {
            vertices.push(vertex_at(b, add(vstart, 8 * k)?)?);
            normals.push(vertex_at(b, add(nstart, 8 * k)?)?);
        }
        let mut faces = Vec::with_capacity(n2);
        for k in 0..n2 {
            let o = add(fstart, mul(k, 20)?)?;
            let mut words = [0u32; 5];
            for (j, w) in words.iter_mut().enumerate() {
                *w = b.u32(add(o, 4 * j)?)?;
            }
            faces.push(ModelFace { words });
        }
        Ok(Self {
            index,
            header: b.slice(h, 0x68)?.to_vec(),
            header_range: h..add(h, 0x68)?,
            bounds,
            vertices,
            vertices_range: vstart..nstart,
            normals,
            normals_range: nstart..fstart,
            faces,
            faces_range: fstart..pstart,
            polygon_block_range: pstart..end,
        })
    }
}

/// One segment entry of a key block (16 bytes): four halfwords `fn_0005B908` turns into a
/// rotation matrix (`+0` the scalar part, `+2..+6` the vector part, by the products it forms),
/// three translation halfwords (`+8..+0xC`, `fn_00059B18`) and `+0xE` (the key's frame in the
/// first entry, `fn_00059C50` `0x00059C94`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SegmentKey {
    /// `+0..+6`.
    pub rotation: [i16; 4],
    /// `+8..+0xC`.
    pub translation: [i16; 3],
    /// `+0xE`.
    pub tail: u16,
}

/// One key block of a record with `[+0x20]` keys: `[+0x18]` segment entries.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct KeyBlock {
    /// The key frame (`+0xE` of the first entry).
    pub frame: u16,
    /// The entries.
    pub segments: Vec<SegmentKey>,
    /// Byte range in the chunk.
    pub range: Range<usize>,
}

/// One `0x30` record of the list at `0x00018344` (the animation records; the event, frame-count and
/// callback words are the ones `fn_0003A2B0` reads, see `hp2_potter_actors::anim`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct AnimationRecord {
    /// Index in the list.
    pub index: usize,
    /// The 12 words of the record as stored.
    pub words: [u32; 12],
    /// Byte range of the record and its arrays.
    pub range: Range<usize>,
    /// `[+8]`: frames.
    pub frames: u32,
    /// `[+0x18]`: segment entries per block.
    pub segments: u32,
    /// The `[+0x20]` key blocks of the `[+0x24]` table, in table order (empty for a record without
    /// keys).
    pub keys: Vec<KeyBlock>,
}

impl AnimationRecord {
    fn decode(
        b: &Bytes<'_>,
        index: usize,
        a0: usize,
        end: usize,
        frames: usize,
        segments: usize,
        key_blocks: &[usize],
    ) -> Result<Self, WorldError> {
        let mut words = [0u32; 12];
        for (j, w) in words.iter_mut().enumerate() {
            *w = b.u32(add(a0, 4 * j)?)?;
        }
        let mut keys = Vec::with_capacity(key_blocks.len());
        for &k in key_blocks {
            let len = mul(segments, 16)?;
            b.slice(k, len)?;
            let mut entries = Vec::with_capacity(segments);
            for s in 0..segments {
                let o = add(k, 16 * s)?;
                entries.push(SegmentKey {
                    rotation: [
                        b.i16(o)?,
                        b.i16(add(o, 2)?)?,
                        b.i16(add(o, 4)?)?,
                        b.i16(add(o, 6)?)?,
                    ],
                    translation: [
                        b.i16(add(o, 8)?)?,
                        b.i16(add(o, 0xA)?)?,
                        b.i16(add(o, 0xC)?)?,
                    ],
                    tail: b.u16(add(o, 0xE)?)?,
                });
            }
            keys.push(KeyBlock {
                frame: entries.first().map_or(0, |e| e.tail),
                segments: entries,
                range: k..add(k, len)?,
            });
        }
        Ok(Self {
            index,
            words,
            range: a0..end,
            frames: u32::try_from(frames).map_err(|_| WorldError::Range("frame count"))?,
            segments: u32::try_from(segments).map_err(|_| WorldError::Range("segment count"))?,
            keys,
        })
    }
}

/// One 32-byte record of `[0x000802B8]`, as stored. The readers: `fn_0003C29C` (the light choice)
/// takes `+0..+8` as a position for `fn_0004AE7C`; the actor pass (`0x00020A4C..0x00020D5C`)
/// reads the position, the bytes `+0x10..+0x13` (color and kind), `+0x14`, `+0x18` (a range in
/// the form of `[0x0007E4CC]`: `((w & 1) + 2) << ((w >> 1) + 8)`) and `+0x1C`. The word `+0xC`
/// is not read by them.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Light {
    /// Index in the table.
    pub index: usize,
    /// The eight words.
    pub words: [u32; 8],
    /// Byte range in the chunk.
    pub range: Range<usize>,
}

impl Light {
    /// `+0`, `+4`, `+8`.
    pub fn position(&self) -> [i32; 3] {
        [
            self.words[0] as i32,
            self.words[1] as i32,
            self.words[2] as i32,
        ]
    }
    /// The bytes `+0x10..+0x12`.
    pub fn color(&self) -> [u8; 3] {
        let w = self.words[4];
        [w as u8, (w >> 8) as u8, (w >> 16) as u8]
    }
    /// The byte `+0x13` (the actor pass: `1` or `2` change the intensity).
    pub fn kind(&self) -> u8 {
        (self.words[4] >> 24) as u8
    }
}

/// The cells after the `0x00777666` marker word (`0x000187DC..0x00018818`): `(w * h / 2)` words,
/// i.e. two bytes per grid cell (`fn_0003C29C` reads the two light indices of a cell with `lb`
/// at `[0x0007DFDC] + 2 * (z * w + x)`, `0x0003C400..0x0003C424`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct LightGrid {
    /// The two bytes of each cell, row-major.
    pub cells: Vec<[u8; 2]>,
    /// Byte range in the chunk.
    pub range: Range<usize>,
}

impl LightGrid {
    fn decode(b: &Bytes<'_>, start: usize, end: usize, cells: usize) -> Result<Self, WorldError> {
        if !cells.is_multiple_of(2) {
            return Err(WorldError::Unsupported(
                "an odd cell count: the light grid would hold one byte pair less than the cells",
            ));
        }
        let bytes = b.slice(start, end - start)?;
        let out: Vec<[u8; 2]> = bytes
            .chunks_exact(2)
            .map(|c| match c {
                [x, y] => [*x, *y],
                _ => [0, 0],
            })
            .collect();
        if out.len() != cells {
            return Err(WorldError::Internal("light grid size"));
        }
        Ok(Self {
            cells: out,
            range: start..end,
        })
    }
}

const NODE_NONE: i32 = -1;

/// Records `word -> target` (chunk offsets); a target must lie inside the chunk.
fn put(
    rel: &mut BTreeMap<u32, Option<u32>>,
    len: usize,
    word: usize,
    target: Option<usize>,
) -> Result<(), WorldError> {
    let w = u32::try_from(word).map_err(|_| WorldError::Range("pointer word offset"))?;
    let t = match target {
        None => None,
        Some(t) if t <= len => {
            Some(u32::try_from(t).map_err(|_| WorldError::Range("pointer target offset"))?)
        }
        Some(_) => return Err(WorldError::Range("pointer target outside the chunk")),
    };
    rel.insert(w, t);
    Ok(())
}

/// A stored chunk-relative byte offset plus a section base (`addu` of the loader).
fn based(stored: u32, base: usize) -> Result<usize, WorldError> {
    add(base, to_usize(stored)?)
}

impl DpsxWorld {
    /// Walks the chunk.
    pub fn parse(chunk: &[u8]) -> Result<Self, WorldError> {
        let b = Bytes::new(chunk, "DPSX chunk");
        let len = chunk.len();
        let mut rel = BTreeMap::new();
        let flags = b.u32(0)?;
        let mut s1 = add(8, 0x800)?;
        // Model list 1 (0x000182C4).
        let n = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        b.slice(s1, mul(n, 0x68)?)?;
        let mut models = Vec::with_capacity(n);
        for i in 0..n {
            let h = s1;
            let n1 = to_usize(b.u32(add(h, 0x48)?)?)?;
            let n2 = to_usize(b.u32(add(h, 0x54)?)?)?;
            let polys = usize::from(b.u16(add(h, 0x5C)?)?)
                + usize::from(b.u16(add(h, 0x5E)?)?)
                + usize::from(b.u16(add(h, 0x60)?)?);
            s1 = add(s1, 0x68)?;
            let vstart = s1;
            put(&mut rel, len, add(h, 0x4C)?, Some(s1))?;
            s1 = add(s1, mul(n1, 8)?)?;
            let nstart = s1;
            put(&mut rel, len, add(h, 0x50)?, Some(s1))?;
            s1 = add(s1, mul(n1, 8)?)?;
            let fstart = s1;
            put(&mut rel, len, add(h, 0x58)?, Some(s1))?;
            s1 = add(s1, mul(n2, 20)?)?;
            let pstart = s1;
            put(&mut rel, len, add(h, 0x64)?, Some(s1))?;
            s1 = add(s1, mul(polys, 32)?)?;
            b.slice(h, s1 - h)?;
            // Every range is inside the chunk (checked just above) before anything is decoded.
            models.push(Model::decode(
                &b, i, h, vstart, nstart, fstart, pstart, s1, n1, n2,
            )?);
        }
        // The 0x30 records (0x00018344).
        let n = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        b.slice(s1, mul(n, 0x30)?)?;
        let mut animations = Vec::with_capacity(n);
        for i in 0..n {
            let a0 = s1;
            let cnt = to_usize(b.u32(a0)?)?;
            let k = to_usize(b.u32(add(a0, 8)?)?)?;
            let w0c = b.u32(add(a0, 0xC)?)?;
            let c10 = to_usize(b.u32(add(a0, 0x10)?)?)?;
            let c18 = to_usize(b.u32(add(a0, 0x18)?)?)?;
            let c20 = to_usize(b.u32(add(a0, 0x20)?)?)?;
            s1 = add(s1, 0x30)?;
            put(&mut rel, len, add(a0, 4)?, Some(s1))?;
            s1 = add(s1, mul(cnt, 4)?)?;
            if w0c != 1 {
                put(&mut rel, len, add(a0, 0xC)?, Some(s1))?;
                s1 = add(s1, mul(k, 8)?)?;
            } else {
                put(&mut rel, len, add(a0, 0xC)?, None)?;
            }
            let t14 = s1;
            if c10 != 0 {
                put(&mut rel, len, add(a0, 0x14)?, Some(s1))?;
                s1 = add(s1, mul(k, 4)?)?;
            }
            let t1c = s1;
            put(&mut rel, len, add(a0, 0x1C)?, Some(s1))?;
            s1 = add(s1, mul(k, 4)?)?;
            let t24 = s1;
            if c20 != 0 {
                put(&mut rel, len, add(a0, 0x24)?, Some(s1))?;
                s1 = add(s1, mul(c20, 4)?)?;
                put(&mut rel, len, add(a0, 0x2C)?, None)?;
                put(&mut rel, len, add(a0, 0x28)?, None)?;
            }
            b.slice(a0, s1 - a0)?;
            for i in 0..k {
                if c10 != 0 {
                    put(&mut rel, len, add(t14, mul(i, 4)?)?, Some(s1))?;
                    let size = if i == 0 {
                        mul(c10, 8)?
                    } else if c10 & 1 != 0 {
                        mul(add(c10, 1)?, 2)?
                    } else {
                        mul(c10, 2)?
                    };
                    s1 = add(s1, size)?;
                }
                if c20 == 0 {
                    put(&mut rel, len, add(t1c, mul(i, 4)?)?, Some(s1))?;
                    s1 = add(s1, mul(c18, 24)?)?;
                } else {
                    put(&mut rel, len, add(t1c, mul(i, 4)?)?, None)?;
                }
            }
            let mut key_blocks = Vec::with_capacity(c20.min(len / 16 + 1));
            for j in 0..c20 {
                put(&mut rel, len, add(t24, mul(j, 4)?)?, Some(s1))?;
                key_blocks.push(s1);
                s1 = add(s1, mul(c18, 16)?)?;
            }
            b.slice(a0, s1 - a0)?;
            animations.push(AnimationRecord::decode(&b, i, a0, s1, k, c18, &key_blocks)?);
        }
        // 0x0001850C.
        if flags & 0x0004_0000 != 0 {
            let c = usize::from((b.u32(s1)? & 0xFFFF) as u16);
            s1 = add(s1, 4)?;
            s1 = add(s1, mul(c, 0xC00)?)?;
        }
        let n = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        b.slice(s1, mul(n, 4)?)?;
        let mut word_lists = Vec::with_capacity(n);
        for _ in 0..n {
            let m = to_usize(b.u32(s1)?)?;
            let words = add(s1, 4)?;
            b.slice(words, mul(m, 4)?)?;
            s1 = add(words, mul(m, 4)?)?;
            word_lists.push(words..s1);
        }
        // Model list 2 (0x00018584).
        let nm = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        let headers = s1;
        s1 = add(s1, mul(nm, 0x68)?)?;
        b.slice(headers, s1 - headers)?;
        let mut meshes = Vec::with_capacity(nm);
        for i in 0..nm {
            let h = add(headers, mul(i, 0x68)?)?;
            let header = b.slice(h, 0x68)?.to_vec();
            let n1 = to_usize(b.u32(add(h, 0x48)?)?)?;
            let n2 = to_usize(b.u32(add(h, 0x54)?)?)?;
            let polys = usize::from(b.u16(add(h, 0x5C)?)?)
                + usize::from(b.u16(add(h, 0x5E)?)?)
                + usize::from(b.u16(add(h, 0x60)?)?);
            let lod_mesh = b.u16(add(h, 0x62)?)?;
            let vstart = s1;
            b.slice(vstart, mul(n1, 8)?)?;
            let mut vertices = Vec::with_capacity(n1);
            for v in 0..n1 {
                let o = add(vstart, mul(v, 8)?)?;
                vertices.push(Vertex {
                    x: b.i16(o)?,
                    y: b.i16(add(o, 2)?)?,
                    z: b.i16(add(o, 4)?)?,
                    pad: b.i16(add(o, 6)?)?,
                });
            }
            s1 = add(s1, mul(n1, 8)?)?;
            let fstart = s1;
            b.slice(fstart, mul(n2, 12)?)?;
            let mut faces = Vec::with_capacity(n2);
            for f in 0..n2 {
                let o = add(fstart, mul(f, 12)?)?;
                faces.push(Face {
                    words: [b.u32(o)?, b.u32(add(o, 4)?)?, b.u32(add(o, 8)?)?],
                });
            }
            s1 = add(s1, mul(n2, 12)?)?;
            let pstart = s1;
            s1 = add(s1, mul(polys, 32)?)?;
            b.slice(pstart, s1 - pstart)?;
            put(&mut rel, len, add(h, 0x4C)?, Some(vstart))?;
            put(&mut rel, len, add(h, 0x58)?, Some(fstart))?;
            put(&mut rel, len, add(h, 0x64)?, Some(pstart))?;
            meshes.push(Mesh {
                index: i,
                header,
                header_range: h..add(h, 0x68)?,
                lod_mesh,
                vertices,
                vertices_range: vstart..fstart,
                faces,
                faces_range: fstart..pstart,
                polygon_block_range: pstart..s1,
            });
        }
        // 0x00018618.
        if flags & 4 != 0 {
            s1 = add(s1, 4)?;
        }
        let graphics_record_count = if flags & 0x10 != 0 {
            let count = b.u32(s1)?;
            s1 = add(s1, 4)?;
            count
        } else {
            200
        };
        let has_world = b.u32(s1)?;
        s1 = add(s1, 4)?;
        if has_world == 0 {
            return Err(WorldError::Unsupported(
                "DPSX without a world (world flag word 0)",
            ));
        }
        let s2 = to_usize(b.u32(s1)?)?;
        let s0 = add(s1, 4)?;
        let s6 = add(s0, mul(s2, 4)?)?;
        let world_header_bytes = b.slice(s6, 0x98)?.to_vec();
        let count = to_usize(b.u32(s6)?)?;
        let ncells = to_usize(b.u32(add(s6, 0xC)?)?)?;
        let width = b.u32(add(s6, 0x10)?)?;
        let height = b.u32(add(s6, 0x14)?)?;
        // 0x00018694, 0x00018698, 0x000186F0: the word table, the cell table, the cell nodes.
        put(&mut rel, len, add(s6, 0x28)?, Some(s0))?;
        s1 = add(s6, 0x98)?;
        let t40 = s1;
        put(&mut rel, len, add(s6, 0x40)?, Some(t40))?;
        s1 = add(s1, mul(ncells, 4)?)?;
        let t44 = s1;
        put(&mut rel, len, add(s6, 0x44)?, Some(t44))?;
        s1 = add(s1, mul(count, 8)?)?;
        b.slice(t40, mul(ncells, 4)?)?;
        let node_bytes = mul(count, 8)?;
        b.slice(t44, node_bytes)?;
        // 0x00018700..0x00018798: cell entries and node links, -1 -> null, else + t44.
        for c in 0..ncells {
            let at = add(t40, mul(c, 4)?)?;
            let v = b.i32(at)?;
            let t = if v == NODE_NONE {
                None
            } else {
                Some(based(v as u32, t44)?)
            };
            put(&mut rel, len, at, t)?;
        }
        for k in 0..count {
            let at = add(add(t44, mul(k, 8)?)?, 4)?;
            let v = b.i32(at)?;
            let t = if v == NODE_NONE {
                None
            } else {
                Some(based(v as u32, t44)?)
            };
            put(&mut rel, len, at, t)?;
        }
        if flags & 0x1000 != 0 {
            s1 = add(s1, 0x100)?;
            let c = to_usize(b.u32(s1)?)?;
            s1 = add(s1, 4)?;
            put(&mut rel, len, add(s6, 0x48)?, Some(s1))?;
            s1 = add(s1, mul(c, 4)?)?;
        } else {
            put(&mut rel, len, add(s6, 0x48)?, Some(s1))?;
            s1 = add(s1, mul(count, 8)?)?;
        }
        let mut light_grid = None;
        if b.u32(s1)? == 0x0077_7666 {
            s1 = add(s1, 4)?;
            let cells = mul(to_usize(width)?, to_usize(height)?)?;
            // 0x00018804: [gp+0x16C4] (`0x0007DFDC`) = the cells after the marker word.
            let start = s1;
            s1 = add(s1, mul(cells >> 1, 4)?)?;
            light_grid = Some(LightGrid::decode(&b, start, s1, cells)?);
        }
        let t3c = s1;
        put(&mut rel, len, add(s6, 0x3C)?, Some(t3c))?;
        s1 = add(s1, mul(count, 24)?)?;
        let t4c = s1;
        put(&mut rel, len, add(s6, 0x4C)?, Some(t4c))?;
        s1 = add(s1, mul(count, 4)?)?;
        b.slice(t3c, mul(count, 24)?)?;
        b.slice(t4c, mul(count, 4)?)?;
        let h18 = usize::from(b.u16(add(s6, 0x18)?)?);
        // 0x00018860..0x000188D0: the 0x54-byte records; a non-zero +0x24 gets the buffer base.
        let t1c = s1;
        put(&mut rel, len, add(s6, 0x1C)?, Some(t1c))?;
        s1 = add(s1, mul(h18, 0x54)?)?;
        b.slice(t1c, mul(h18, 0x54)?)?;
        for k in 0..h18 {
            let at = add(add(t1c, mul(k, 0x54)?)?, 0x24)?;
            let v = b.u32(at)?;
            if v != 0 {
                put(&mut rel, len, at, Some(to_usize(v)?))?;
            }
        }
        let c20 = to_usize(b.u32(add(s6, 0x20)?)?)?;
        // 0x000188E0, 0x000188F8: the 0x24-byte and the 64-byte records.
        let t24 = s1;
        put(&mut rel, len, add(s6, 0x24)?, Some(t24))?;
        s1 = add(s1, mul(c20, 36)?)?;
        b.slice(t24, mul(c20, 36)?)?;
        let h4 = usize::from(b.u16(add(s6, 4)?)?);
        let t30 = s1;
        put(&mut rel, len, add(s6, 0x30)?, Some(t30))?;
        s1 = add(s1, mul(h4, 64)?)?;
        b.slice(t30, mul(h4, 64)?)?;
        if flags & 0x0080_0000 == 0 {
            s1 = add(s1, mul(count, 64)?)?;
        }
        let h1a = usize::from(b.u16(add(s6, 0x1A)?)?);
        let mut t50 = None;
        if flags & 0x0001_0000 != 0 {
            t50 = Some(s1);
            put(&mut rel, len, add(s6, 0x50)?, Some(s1))?;
            b.slice(s1, mul(h1a, 24)?)?;
            // 0x0001895C..0x00018984: +0x14 of each 24-byte record += [hdr+0x4C].
            for k in 0..h1a {
                let at = add(add(s1, mul(k, 24)?)?, 0x14)?;
                let v = b.u32(at)?;
                put(&mut rel, len, at, Some(based(v, t4c)?))?;
            }
            s1 = add(s1, mul(h1a, 24)?)?;
        }
        // 0x000189B0..0x00018A30: the 64-byte records.
        for k in 0..h4 {
            let r = add(t30, mul(k, 64)?)?;
            let v18 = b.u32(add(r, 0x18)?)?;
            put(&mut rel, len, add(r, 0x18)?, Some(to_usize(v18)?))?;
            for (field, base) in [(0x34, t24), (0x20, s0)] {
                let v = b.i32(add(r, field)?)?;
                let t = if v == -1 {
                    None
                } else {
                    Some(based(v as u32, base)?)
                };
                put(&mut rel, len, add(r, field)?, t)?;
            }
        }
        // 0x00018A58..0x00018AA8: chain the 0x24-byte records.
        let mut prev: Option<usize> = None;
        for k in 0..c20 {
            let r = add(t24, mul(k, 36)?)?;
            if let Some(p) = prev {
                put(&mut rel, len, add(r, 4)?, Some(p))?;
            }
            if b.u32(r)? != 0 {
                put(&mut rel, len, r, Some(add(r, 36)?))?;
                prev = Some(r);
            } else {
                prev = None;
            }
        }
        // 0x00018ABC..0x00018B18: +0x38 = the last record of the chain from +0x34.
        for k in 0..h4 {
            let r = add(t30, mul(k, 64)?)?;
            let Some(Some(first)) = rel
                .get(&u32::try_from(add(r, 0x34)?).map_err(|_| WorldError::Range("offset"))?)
                .copied()
            else {
                continue;
            };
            let mut cur = to_usize(first)?;
            let mut steps = 0usize;
            loop {
                if cur < t24 || cur >= add(t24, mul(c20, 36)?)? || (cur - t24) % 36 != 0 {
                    return Err(WorldError::Unsupported(
                        "a 64-byte record chain leaving the 0x24-byte records",
                    ));
                }
                let key = u32::try_from(cur).map_err(|_| WorldError::Range("offset"))?;
                match rel.get(&key).copied() {
                    Some(Some(next)) => cur = to_usize(next)?,
                    _ => break,
                }
                steps += 1;
                if steps > c20 {
                    return Err(WorldError::Range("cycle in a 0x24-byte record chain"));
                }
            }
            put(&mut rel, len, add(r, 0x38)?, Some(cur))?;
        }
        // Grid cells: [t40 + 4c] = node offset relative to t44 or -1; node = (element, next).
        if ncells != mul(to_usize(width)?, to_usize(height)?)? {
            return Err(WorldError::Unsupported(
                "cell count differs from width * height",
            ));
        }
        let mut cells = Vec::with_capacity(ncells);
        for c in 0..ncells {
            let mut list = Vec::new();
            let mut node = b.i32(add(t40, mul(c, 4)?)?)?;
            while node != NODE_NONE {
                if list.len() > count {
                    return Err(WorldError::Range("cycle in a cell list"));
                }
                let offset = usize::try_from(node).map_err(|_| WorldError::Range("node"))?;
                if offset % 8 != 0 || add(offset, 8)? > node_bytes {
                    return Err(WorldError::Range("cell node outside the node table"));
                }
                let o = add(t44, offset)?;
                let e = b.u32(o)?;
                if to_usize(e)? >= count {
                    return Err(WorldError::Range("cell lists an element beyond the count"));
                }
                list.push(e);
                node = b.i32(add(o, 4)?)?;
            }
            cells.push(list);
        }
        // 0x00018B1C: [0x0007F3DC] = the count, [0x000802B8] = the 32-byte records after it.
        let c3dc = to_usize(b.u32(s1)?)?;
        s1 = add(s1, 4)?;
        let lights_start = s1;
        s1 = add(s1, mul(c3dc, 32)?)?;
        b.slice(lights_start, s1 - lights_start)?;
        let mut lights = Vec::with_capacity(c3dc);
        for k in 0..c3dc {
            let o = add(lights_start, mul(k, 32)?)?;
            let mut words = [0u32; 8];
            for (j, w) in words.iter_mut().enumerate() {
                *w = b.u32(add(o, 4 * j)?)?;
            }
            lights.push(Light {
                index: k,
                words,
                range: o..add(o, 32)?,
            });
        }
        if flags & 0x8000 == 0 {
            return Err(WorldError::Unsupported(
                "DPSX without vertex color sets (flags & 0x8000)",
            ));
        }
        let n54 = if flags & 0x1000_0000 != 0 {
            add(count, h1a)?
        } else {
            count
        };
        let t54 = s1;
        put(&mut rel, len, add(s6, 0x54)?, Some(t54))?;
        s1 = add(s1, mul(n54, 4)?)?;
        b.slice(t54, mul(n54, 4)?)?;
        let mesh_n1 = |mi: u32| -> Result<usize, WorldError> {
            let m = meshes
                .get(to_usize(mi)?)
                .ok_or(WorldError::Range("mesh index beyond model list 2"))?;
            Ok(m.vertices.len())
        };
        let mut take_colors = |entry: usize, mesh: u32| -> Result<Option<ColorSets>, WorldError> {
            let sets = b.u32(add(t54, mul(entry, 4)?)?)?;
            if sets == 0 {
                return Ok(None);
            }
            let n = mul(mesh_n1(mesh)?, to_usize(sets)?)?;
            let start = s1;
            b.slice(start, mul(n, 4)?)?;
            put(&mut rel, len, add(t54, mul(entry, 4)?)?, Some(start))?;
            let mut words = Vec::with_capacity(n);
            for k in 0..n {
                words.push(b.u32(add(start, mul(k, 4)?)?)?);
            }
            s1 = add(s1, mul(n, 4)?)?;
            Ok(Some(ColorSets {
                sets,
                words,
                range: start..s1,
            }))
        };
        let mut elements = Vec::with_capacity(count);
        for i in 0..count {
            let r = add(t3c, mul(i, 24)?)?;
            let mut record = [0u8; 24];
            record.copy_from_slice(b.slice(r, 24)?);
            let mesh = b.u32(add(t4c, mul(i, 4)?)?)?;
            let colors = take_colors(i, mesh)?;
            elements.push(Element {
                index: i,
                record,
                record_range: r..add(r, 24)?,
                mesh,
                colors,
            });
        }
        let mut extra_colors = Vec::new();
        if flags & 0x1000_0000 != 0 && h1a != 0 {
            let t50 = t50.ok_or(WorldError::Unsupported(
                "extra color entries without the h1A records (flags & 0x10000)",
            ))?;
            for k in 0..h1a {
                let mesh = b.u32(add(add(t50, mul(k, 24)?)?, 0x10)?)?;
                extra_colors.push(take_colors(add(count, k)?, mesh)?);
            }
        }
        Ok(Self {
            flags,
            graphics_record_count,
            meshes,
            world_header: s6,
            world_header_bytes,
            elements,
            extra_colors,
            grid: Grid {
                width,
                height,
                cells,
            },
            walked_end: s1,
            relocations: rel,
            word_lists,
            models,
            animations,
            lights,
            light_grid,
        })
    }
}
