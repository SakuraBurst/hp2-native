//! The chunk walk of `fn_00017644` over `T1I0M001.WAD`, as far as the `UNIF` chunk.
//!
//! The loader reads a 4-byte header, then repeatedly a 4-byte tag and a 4-byte length; every tag
//! it knows reads exactly `length` bytes and an unknown tag skips `length` bytes
//! (`fn_00010F30`), so the stream always advances by `8 + length` per chunk. Lengths come from the
//! resource itself; `field_0C` of POTTER.DIR is not used.

use crate::{Archive, FrameError, ReadRecord};

/// `UNIF` as the loader compares it (`0x554E4946`, a little-endian load of the bytes `FINU`).
pub const TAG_UNIF: u32 = 0x554E_4946;
/// `END `.
pub const TAG_END: u32 = 0x454E_4420;

fn word(bytes: &[u8]) -> Result<u32, FrameError> {
    let s: [u8; 4] = bytes
        .try_into()
        .map_err(|_| FrameError::Resource("short read"))?;
    Ok(u32::from_le_bytes(s))
}

/// Reads the WAD stream from `base` until the `UNIF` chunk and returns its bytes.
pub fn read_unif<A: Archive>(
    archive: &mut A,
    resource: &str,
    base: u64,
    log: &mut Vec<ReadRecord>,
) -> Result<Vec<u8>, FrameError> {
    let mut read =
        |offset: u64, len: usize, length_source: &'static str| -> Result<Vec<u8>, FrameError> {
            let bytes = archive
                .read(base + offset, len)
                .map_err(|e| FrameError::Archive(e.to_string()))?;
            log.push(ReadRecord {
                resource: resource.to_owned(),
                offset,
                len,
                length_source,
            });
            Ok(bytes)
        };
    read(0, 4, "constant 4 (call site 0x000179AC)")?;
    let mut pos: u64 = 4;
    for _ in 0..64 {
        let tag = word(&read(pos, 4, "constant 4 (call site 0x000179C4)")?)?;
        let len = word(&read(pos + 4, 4, "constant 4 (call site 0x000179D0)")?)?;
        pos += 8;
        if tag == TAG_UNIF {
            let n = usize::try_from(len).map_err(|_| FrameError::Resource("UNIF length"))?;
            return read(
                pos,
                n,
                "u32 length word of the chunk (UNIF branch, call site 0x00017AC8)",
            );
        }
        if tag == TAG_END {
            return Err(FrameError::Resource("WAD ended before a UNIF chunk"));
        }
        pos = pos
            .checked_add(u64::from(len))
            .ok_or(FrameError::Resource("WAD chunk length"))?;
    }
    Err(FrameError::Resource("no UNIF chunk in the first 64 chunks"))
}
