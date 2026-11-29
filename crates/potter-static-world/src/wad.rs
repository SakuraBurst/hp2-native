//! The chunk walk of `fn_00017644` over a map WAD.
//!
//! After the POTTER.DIR selection (`fn_00010B10`, call `0x000179A0`) the loader reads a 4-byte
//! header word (`0x000179AC`, into `sp+0x58`; the walk does not use it), then repeatedly a 4-byte
//! tag (`0x000179C4`) and a 4-byte length (`0x000179D0`) and dispatches on the tag
//! (`0x000179D8..0x00017A74`). Every known tag reads exactly `length` bytes of data and an unknown
//! tag skips `length` bytes (`fn_00010F30`, `0x00018EB0`), so the stream advances by `8 + length`
//! per chunk. `END ` ends the walk (`0x00017A78..0x00017AB0`: when its length is non-zero the
//! position goes to the sound stream code `fn_000526A4`; the data behind it is not read here).
//! Lengths come from the resource itself; `field_0C` of POTTER.DIR is not used.

use crate::{Archive, WorldError};

/// `TPSX` as the loader compares it (a little-endian load of the bytes `XSPT`).
pub const TAG_TPSX: u32 = 0x5450_5358;
/// `SPSX`.
pub const TAG_SPSX: u32 = 0x5350_5358;
/// `UNIF`.
pub const TAG_UNIF: u32 = 0x554E_4946;
/// `LPSX`.
pub const TAG_LPSX: u32 = 0x4C50_5358;
/// `DPSX`.
pub const TAG_DPSX: u32 = 0x4450_5358;
/// `PORT`.
pub const TAG_PORT: u32 = 0x504F_5254;
/// `END `.
pub const TAG_END: u32 = 0x454E_4420;

/// The walk is bounded; the WADs of the disc have seven chunks.
pub const MAX_CHUNKS: usize = 64;

/// One read of the walk, with the source of its length.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRecord {
    /// Offset in the WAD.
    pub offset: u64,
    /// Bytes read.
    pub len: usize,
    /// Where the loader takes the length from.
    pub length_source: &'static str,
}

/// One chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    /// The tag word.
    pub tag: u32,
    /// Offset of the chunk's data in the WAD (after tag and length).
    pub data_offset: u64,
    /// The length word.
    pub len: u32,
}

/// The chunk list of a WAD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WadChunks {
    /// The WAD name.
    pub name: String,
    /// Its POTTER.DAT data offset (`field_10` of the selected record).
    pub base: u64,
    /// The header word (read, not used by the walk).
    pub header: u32,
    /// Chunks in file order, up to and including `END `.
    pub chunks: Vec<Chunk>,
    /// The reads of the walk (header, tags, lengths) and of chunk data read later.
    pub reads: Vec<ReadRecord>,
}

fn word(bytes: &[u8]) -> Result<u32, WorldError> {
    let s: [u8; 4] = bytes
        .try_into()
        .map_err(|_| WorldError::Range("short read"))?;
    Ok(u32::from_le_bytes(s))
}

fn read<A: Archive>(
    archive: &mut A,
    base: u64,
    offset: u64,
    len: usize,
) -> Result<Vec<u8>, WorldError> {
    let at = base
        .checked_add(offset)
        .ok_or(WorldError::Range("WAD offset"))?;
    let bytes = archive
        .read(at, len)
        .map_err(|e| WorldError::Archive(e.to_string()))?;
    if bytes.len() != len {
        return Err(WorldError::Archive(format!(
            "read of {len} bytes returned {}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

/// Walks the chunks of the WAD at `base` (the data offset of its POTTER.DIR record).
pub fn walk<A: Archive>(archive: &mut A, name: &str, base: u64) -> Result<WadChunks, WorldError> {
    let mut reads = Vec::new();
    let header = word(&read(archive, base, 0, 4)?)?;
    reads.push(ReadRecord {
        offset: 0,
        len: 4,
        length_source: "constant 4 (call 0x000179AC)",
    });
    let mut pos: u64 = 4;
    let mut chunks = Vec::new();
    for _ in 0..MAX_CHUNKS {
        let tag = word(&read(archive, base, pos, 4)?)?;
        reads.push(ReadRecord {
            offset: pos,
            len: 4,
            length_source: "constant 4 (call 0x000179C4)",
        });
        let len = word(&read(archive, base, pos + 4, 4)?)?;
        reads.push(ReadRecord {
            offset: pos + 4,
            len: 4,
            length_source: "constant 4 (call 0x000179D0)",
        });
        pos += 8;
        chunks.push(Chunk {
            tag,
            data_offset: pos,
            len,
        });
        if tag == TAG_END {
            return Ok(WadChunks {
                name: name.to_owned(),
                base,
                header,
                chunks,
                reads,
            });
        }
        pos = pos
            .checked_add(u64::from(len))
            .ok_or(WorldError::Range("WAD chunk length"))?;
    }
    Err(WorldError::Unsupported(
        "no END chunk within MAX_CHUNKS chunks",
    ))
}

impl WadChunks {
    /// The first chunk with `tag`.
    pub fn find(&self, tag: u32) -> Option<&Chunk> {
        self.chunks.iter().find(|c| c.tag == tag)
    }

    /// Reads the data of the first chunk with `tag` (`TPSX`: call `0x0001806C`, `DPSX`: call
    /// `0x00018280`; both take the length from the chunk's length word).
    pub fn read_chunk<A: Archive>(&self, archive: &mut A, tag: u32) -> Result<Vec<u8>, WorldError> {
        let chunk = *self.find(tag).ok_or(WorldError::Unsupported(
            "the WAD has no chunk with this tag",
        ))?;
        let len = crate::to_usize(chunk.len)?;
        read(archive, self.base, chunk.data_offset, len)
    }

    /// The read record of [`WadChunks::read_chunk`] for `tag`, for manifests.
    pub fn chunk_read_record(&self, tag: u32) -> Option<ReadRecord> {
        let chunk = self.find(tag)?;
        let length_source = match tag {
            TAG_TPSX => "u32 length word of the chunk (TPSX branch, call 0x0001806C)",
            TAG_DPSX => "u32 length word of the chunk (DPSX branch, call 0x00018280)",
            _ => "u32 length word of the chunk",
        };
        Some(ReadRecord {
            offset: chunk.data_offset,
            len: usize::try_from(chunk.len).ok()?,
            length_source,
        })
    }
}
