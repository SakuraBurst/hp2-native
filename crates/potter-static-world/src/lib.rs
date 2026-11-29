//! The static world of a map WAD of Harry Potter and the Chamber of Secrets (PlayStation,
//! SLUS-01503) as `US.GAM` loads and draws it, established in task 012 for the first playable
//! scene (`T1L2M001.WAD`, the garden of the Burrow).
//!
//! The crate reads nothing by itself: an [`Archive`] gives POTTER.DIR selections and POTTER.DAT
//! bytes, an [`Executable`] gives the `US.GAM` payload by address. Every offset, count and stride
//! below comes from the raw instructions named in the table; guest pointers are replaced by
//! offsets into the chunk at the reading boundary. Fields whose meaning the instructions do not
//! establish are kept as raw words and are not interpreted.
//!
//! | Step | US.GAM instructions | Module |
//! |---|---|---|
//! | WAD chunk walk: 4-byte header, then tag, length, data; `END ` stops the walk | `fn_00017644` `0x000179A0..0x00017A74` | [`wad`] |
//! | `TPSX`: flags, two skipped blocks, the 12-byte texture records, the page count, RLE (`fn_00017454`) or raw pages, `LoadImage` of each 256 x 256 page to the rectangles at `0x0007CCD8` | `0x00018054..0x00018258` | [`tpsx`] |
//! | `DPSX`: the relocation walk that turns the chunk into guest pointers, up to the vertex color sets of the world elements; the models of model list 1, the key blocks of the `0x30` records, the light grid and the light records it walks (task 015) | `0x00018260..0x00018CB0` | [`dpsx`] |
//! | Per frame: original ordered item selection, element transform (`M[k] = R_cam B[k]`, `TR = R_cam p + TR_cam`), vertex pass `fn_0005D748`, far face pass `fn_0005D87C` and reached near-plane triangle/quad pass | `fn_0001EB5C`, `fn_0001B034`, `fn_0001B788`, `fn_0001D920`, `0x0001DBE8..0x0001EAE4`, `0x0005D748..0x0005DD28` | [`selection`], [`draw`] |
//! | The GTE operations these passes use, and those of the actor pass and pose routines (task 015) | `RTPS`, `MVMVA`, `NCLIP`; `RTPT`, `NCT`, `NCDT`, `SQR`, `GPF`, `GPL` | [`gte`] |
//!
//! Not covered: the other chunks (`SPSX`, `UNIF`, `LPSX`, `END ` and the stream behind them),
//! animated or scripted objects (their draw and lighting are
//! ported in `hp2_potter_actors::render` from the data [`dpsx`] decodes), collision and the sound
//! system.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod dpsx;
pub mod draw;
pub mod gte;
pub mod selection;
pub mod tpsx;
pub mod wad;

use std::fmt;
use std::ops::Range;

/// The archive the loader reads through: POTTER.DIR selections and POTTER.DAT bytes.
pub trait Archive {
    /// Error type of the implementation.
    type Error: fmt::Display;
    /// The data offset (`field_10`) of the record `fn_00010B10` selects for `name`.
    fn data_offset(&mut self, name: &str) -> Result<u64, Self::Error>;
    /// Exactly `len` bytes of `POTTER.DAT` from `offset`.
    fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, Self::Error>;
}

/// Errors.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum WorldError {
    /// The executable is not the expected `US.GAM` or a table lies outside it.
    Executable(&'static str),
    /// A chunk is shorter than, or shaped differently from, what the loader reads.
    Truncated {
        /// What was being read.
        what: &'static str,
        /// The byte range needed.
        needed: Range<usize>,
        /// The chunk length.
        len: usize,
    },
    /// A count, index or offset outside what the data allows.
    Range(&'static str),
    /// A variant the port does not cover (the loader would take a branch not modelled).
    Unsupported(&'static str),
    /// The archive implementation failed.
    Archive(String),
    /// An internal inconsistency (a bug of the port).
    Internal(&'static str),
}

impl fmt::Display for WorldError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WorldError::Executable(what) => write!(f, "US.GAM: {what}"),
            WorldError::Truncated { what, needed, len } => write!(
                f,
                "{what}: needs bytes {:#x}..{:#x} of a {len:#x}-byte chunk",
                needed.start, needed.end
            ),
            WorldError::Range(what) => write!(f, "out of range: {what}"),
            WorldError::Unsupported(what) => write!(f, "not covered by the port: {what}"),
            WorldError::Archive(e) => write!(f, "archive: {e}"),
            WorldError::Internal(what) => write!(f, "internal error of the port: {what}"),
        }
    }
}

impl std::error::Error for WorldError {}

/// Bounded little-endian reads from a chunk, with the chunk-relative byte ranges they cover.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bytes<'a> {
    data: &'a [u8],
    what: &'static str,
}

impl<'a> Bytes<'a> {
    pub(crate) fn new(data: &'a [u8], what: &'static str) -> Self {
        Self { data, what }
    }

    pub(crate) fn slice(&self, offset: usize, len: usize) -> Result<&'a [u8], WorldError> {
        let end = offset
            .checked_add(len)
            .ok_or(WorldError::Range("offset + length overflows"))?;
        self.data.get(offset..end).ok_or(WorldError::Truncated {
            what: self.what,
            needed: offset..end,
            len: self.data.len(),
        })
    }

    pub(crate) fn u32(&self, offset: usize) -> Result<u32, WorldError> {
        let s = self.slice(offset, 4)?;
        let mut b = [0u8; 4];
        b.copy_from_slice(s);
        Ok(u32::from_le_bytes(b))
    }

    pub(crate) fn i32(&self, offset: usize) -> Result<i32, WorldError> {
        Ok(self.u32(offset)?.cast_signed())
    }

    pub(crate) fn u16(&self, offset: usize) -> Result<u16, WorldError> {
        let s = self.slice(offset, 2)?;
        Ok(u16::from_le_bytes([
            *s.first().ok_or(WorldError::Range("u16"))?,
            *s.get(1).ok_or(WorldError::Range("u16"))?,
        ]))
    }

    pub(crate) fn i16(&self, offset: usize) -> Result<i16, WorldError> {
        Ok(self.u16(offset)?.cast_signed())
    }
}

/// `a + b`, `a * b` on `usize` with an error instead of wrapping.
pub(crate) fn add(a: usize, b: usize) -> Result<usize, WorldError> {
    a.checked_add(b)
        .ok_or(WorldError::Range("offset arithmetic overflows"))
}

pub(crate) fn mul(a: usize, b: usize) -> Result<usize, WorldError> {
    a.checked_mul(b)
        .ok_or(WorldError::Range("size arithmetic overflows"))
}

pub(crate) fn to_usize(v: u32) -> Result<usize, WorldError> {
    usize::try_from(v).map_err(|_| WorldError::Range("u32 does not fit usize"))
}

/// The `US.GAM` PlayStation executable: its payload, addressed by runtime address.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Executable {
    payload: Vec<u8>,
}

impl Executable {
    /// Load address of the payload.
    pub const LOAD_ADDRESS: u32 = 0x0001_0000;
    /// Payload size in the header.
    pub const PAYLOAD_SIZE: usize = 0x6_E000;
    /// The header's initial pc.
    pub const PC0: u32 = 0x0006_0B64;

    /// Checks the PlayStation executable header (magic, pc0, load address, size) and keeps the payload.
    pub fn parse(exe: &[u8]) -> Result<Self, WorldError> {
        let b = Bytes::new(exe, "US.GAM header");
        if b.slice(0, 8)? != b"PS-X EXE" {
            return Err(WorldError::Executable("no PS-X EXE magic"));
        }
        if b.u32(0x10)? != Self::PC0 {
            return Err(WorldError::Executable("header pc0 differs"));
        }
        if b.u32(0x18)? != Self::LOAD_ADDRESS {
            return Err(WorldError::Executable("header load address differs"));
        }
        if to_usize(b.u32(0x1C)?)? != Self::PAYLOAD_SIZE {
            return Err(WorldError::Executable("header payload size differs"));
        }
        let payload = b.slice(0x800, Self::PAYLOAD_SIZE)?.to_vec();
        Ok(Self { payload })
    }

    /// `len` bytes at runtime address `address`.
    pub fn bytes_at(&self, address: u32, len: usize) -> Result<&[u8], WorldError> {
        let rel = address
            .checked_sub(Self::LOAD_ADDRESS)
            .ok_or(WorldError::Executable("address below the payload"))?;
        let rel = to_usize(rel)?;
        let end = add(rel, len)?;
        self.payload
            .get(rel..end)
            .ok_or(WorldError::Executable("address range outside the payload"))
    }

    /// A little-endian `i16` at `address`.
    pub fn i16_at(&self, address: u32) -> Result<i16, WorldError> {
        let s = self.bytes_at(address, 2)?;
        Bytes::new(s, "US.GAM").i16(0)
    }

    /// A NUL-terminated string at `address` (at most 64 bytes).
    pub fn c_string_at(&self, address: u32) -> Result<String, WorldError> {
        let mut out = String::new();
        for k in 0..64u32 {
            let a = address
                .checked_add(k)
                .ok_or(WorldError::Executable("string address"))?;
            let b = *self
                .bytes_at(a, 1)?
                .first()
                .ok_or(WorldError::Executable("string"))?;
            if b == 0 {
                return Ok(out);
            }
            out.push(char::from(b));
        }
        Err(WorldError::Executable("string longer than 64 bytes"))
    }
}

/// A map WAD's static world: the chunk list, the texture pages and the DPSX world.
#[derive(Clone, Debug)]
pub struct StaticWorld {
    /// The WAD name (`T%1dL%1dM%03d.WAD`).
    pub name: String,
    /// The chunk walk of the WAD.
    pub chunks: wad::WadChunks,
    /// The `TPSX` chunk.
    pub textures: tpsx::TexturePages,
    /// The `DPSX` chunk.
    pub world: dpsx::DpsxWorld,
    /// The `DPSX` chunk bytes as read (the script bytecode and records the actor slice reads).
    pub dpsx_bytes: Vec<u8>,
}

/// The WAD name `fn_00017644(t, l, m, 0)` builds: `"T%1dL%1dM%03d"` (`0x0007CCF8`) plus `".WAD"`
/// (`0x0007CD38`). Only the level kind (fourth argument 0) is covered.
pub fn level_wad_name(exe: &Executable, t: u32, l: u32, m: u32) -> Result<String, WorldError> {
    let format = exe.c_string_at(0x0007_CCF8)?;
    let suffix = exe.c_string_at(0x0007_CD38)?;
    if format != "T%1dL%1dM%03d" || suffix != ".WAD" {
        return Err(WorldError::Executable(
            "WAD name format strings differ from the analysed build",
        ));
    }
    if t > 9 || l > 9 || m > 999 {
        return Err(WorldError::Unsupported(
            "WAD numbers wider than the format's fields",
        ));
    }
    Ok(format!("T{t}L{l}M{m:03}{suffix}"))
}

/// Reads and decodes the static world of the level WAD `T{t}L{l}M{mmm}.WAD`.
pub fn load_level<A: Archive>(
    archive: &mut A,
    exe: &Executable,
    t: u32,
    l: u32,
    m: u32,
) -> Result<StaticWorld, WorldError> {
    let name = level_wad_name(exe, t, l, m)?;
    let base = archive
        .data_offset(&name)
        .map_err(|e| WorldError::Archive(e.to_string()))?;
    let chunks = wad::walk(archive, &name, base)?;
    let tpsx_bytes = chunks.read_chunk(archive, wad::TAG_TPSX)?;
    let textures = tpsx::TexturePages::parse(&tpsx_bytes, exe)?;
    let dpsx_bytes = chunks.read_chunk(archive, wad::TAG_DPSX)?;
    let world = dpsx::DpsxWorld::parse(&dpsx_bytes)?;
    Ok(StaticWorld {
        name,
        chunks,
        textures,
        world,
        dpsx_bytes,
    })
}
