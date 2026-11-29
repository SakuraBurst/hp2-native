//! Parser for the confirmed part of the `POTTER.DIR` index of Harry Potter and the Chamber of
//! Secrets (PlayStation, SLUS-01503).
//!
//! `POTTER.DIR` indexes the `POTTER.DAT` archive. This crate parses the index bytes and repeats
//! the game's name lookup. It does not read `POTTER.DAT` and does not interpret the data stored
//! there. Names are raw bytes, not text: nothing here decodes them as UTF-8 or changes their case.
//!
//! # Confirmed layout and rules
//!
//! The boot executable's index lookup and the disc bytes establish the following layout:
//!
//! | Where | Bytes | Meaning |
//! |---|---|---|
//! | file `0x00` | 4 | record count, `u32` little-endian |
//! | file `0x04` | 20 per record | record table; record `i` starts at `4 + 20 * i` |
//! | record `0x00` | 12 | raw name; the name key is the bytes before the first NUL, or all 12 |
//! | record `0x0C` | 4 | `field_0C`, see below |
//! | record `0x10` | 4 | `u32` little-endian byte offset from the first byte of `POTTER.DAT` |
//!
//! [`ArchiveIndex::lookup`] repeats the game's search:
//!
//! - the query is the part of the C string after its last `\` (`0x5C`) byte, or the whole
//!   string when it has none;
//! - records are scanned from record 0 and the first match wins, so a duplicated name always
//!   resolves to its first record;
//! - a record matches when `strncmp(query, name, 12) == 0`. Bytes are compared exactly, with no
//!   case folding, up to a NUL both strings share or for 12 bytes. A name that fills all 12 bytes
//!   therefore also matches a longer query that starts with those 12 bytes.
//!
//! # `field_0C`: supported, not confirmed
//!
//! No instruction of the boot executable or of `US.GAM` reads record bytes `0x0C..0x10`, so their
//! meaning and byte order are not established (confidence `supported`). The crate keeps them as
//! four raw bytes ([`Record::raw_field_0c`]) and offers one neutral reading,
//! [`Record::field_0c_u32_le`]. Only the structure of the corpus supports that little-endian
//! reading. The crate assigns the field no meaning, does not validate it and never uses it to
//! address `POTTER.DAT`.
//!
//! # Differences from the game
//!
//! - The accepted `POTTER.DIR` holds exactly `4 + 20 * count` bytes. [`ArchiveIndex::parse`]
//!   requires that of every input and rejects both a short table and trailing bytes. This is the
//!   crate's input contract; the game is not known to make the same check.
//! - When no record matches, including when the index has no records, the game prints an error
//!   and stops in an endless loop. [`ArchiveIndex::lookup`] returns `None` instead.
//! - The game's query is a NUL-terminated C string. The Rust query is a [`CStr`], which has the
//!   same shape, so the crate does not have to define what an interior NUL would mean.
//!
//! # Example
//!
//! ```
//! use hp2_potter_archive::ArchiveIndex;
//!
//! // A one-record index: name "LEGAL.IMG", field_0C bytes 00 00 04 00, data offset 0x0058D000.
//! let mut bytes = vec![1, 0, 0, 0];
//! bytes.extend_from_slice(b"LEGAL.IMG\0\0\0");
//! bytes.extend_from_slice(&[0x00, 0x00, 0x04, 0x00]);
//! bytes.extend_from_slice(&0x0058_D000_u32.to_le_bytes());
//!
//! let index = ArchiveIndex::parse(&bytes)?;
//! let record = index.lookup(c"cdrom:\\LEGAL.IMG").expect("the record is present");
//! assert_eq!(record.index(), 0);
//! assert_eq!(record.name_key(), b"LEGAL.IMG");
//! assert_eq!(record.raw_field_0c(), [0x00, 0x00, 0x04, 0x00]);
//! assert_eq!(record.data_offset(), 0x0058_D000);
//! assert!(index.lookup(c"legal.img").is_none());
//! # Ok::<(), hp2_potter_archive::ParseError>(())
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

use std::ffi::CStr;
use std::fmt;
use std::iter::{Enumerate, FusedIterator};
use std::slice;

/// Bytes before the record table: the `u32` little-endian record count.
pub const HEADER_LEN: usize = 4;

/// Distance in bytes from the start of one record to the start of the next.
pub const RECORD_STRIDE: usize = 20;

/// Bytes of the raw name at record offset `0x00`.
pub const NAME_LEN: usize = 12;

/// The byte after whose last occurrence the game's lookup takes the query: `\`.
const PATH_SEPARATOR: u8 = 0x5C;

/// A parsed `POTTER.DIR` index that borrows the input bytes.
///
/// Parsing copies nothing and allocates nothing. Records keep the order of the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchiveIndex<'a> {
    record_count: u32,
    records: &'a [[u8; RECORD_STRIDE]],
}

impl<'a> ArchiveIndex<'a> {
    /// Parses a complete `POTTER.DIR` image.
    ///
    /// Reads the record count as `u32` little-endian from the first four bytes and requires the
    /// input to hold exactly `4 + 20 * count` bytes: a shorter table and trailing bytes are both
    /// errors. `count = 0` with a 4-byte input is a valid empty index. The expected input length is
    /// computed with checked arithmetic. Any input gives `Ok` or `Err`; parsing does not panic.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ParseError> {
        let input_len = bytes.len();
        let Some((header, table)) = bytes.split_first_chunk::<HEADER_LEN>() else {
            return Err(ParseError::MissingHeader { input_len });
        };
        let record_count = u32::from_le_bytes(*header);
        let expected_len = expected_input_len(record_count)
            .ok_or(ParseError::RecordCountOverflow { record_count })?;
        if input_len < expected_len {
            return Err(ParseError::TruncatedTable {
                record_count,
                expected_len,
                input_len,
            });
        }
        if input_len > expected_len {
            return Err(ParseError::TrailingBytes {
                record_count,
                expected_len,
                input_len,
            });
        }
        // `table` now holds exactly `record_count` whole records and no remainder.
        let (records, _) = table.as_chunks::<RECORD_STRIDE>();
        Ok(Self {
            record_count,
            records,
        })
    }

    /// The record count stored in the header. It always equals the number of items
    /// [`records`](Self::records) yields.
    pub fn record_count(&self) -> u32 {
        self.record_count
    }

    /// The record with the given index, or `None` when the index is not below the record count.
    pub fn get(&self, index: usize) -> Option<Record<'a>> {
        self.records.get(index).map(|raw| Record { index, raw })
    }

    /// All records in input order, starting with record 0.
    pub fn records(&self) -> Records<'a> {
        Records {
            inner: self.records.iter().enumerate(),
        }
    }

    /// Finds a record the way the game does; see the [crate documentation](crate) for the rule.
    ///
    /// Returns the first matching record, or `None` when no record matches. Where the game would
    /// stop in an endless loop, this returns `None`.
    pub fn lookup(&self, query: &CStr) -> Option<Record<'a>> {
        let query = query_after_last_separator(query);
        self.records()
            .find(|record| strncmp_12_is_zero(query, record.raw_name()))
    }
}

/// One 20-byte record of the index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Record<'a> {
    index: usize,
    raw: &'a [u8; RECORD_STRIDE],
}

impl<'a> Record<'a> {
    /// The position of the record in the index, counting from 0.
    pub fn index(&self) -> usize {
        self.index
    }

    /// All 20 bytes of the record as stored.
    pub fn raw_bytes(&self) -> &'a [u8; RECORD_STRIDE] {
        self.raw
    }

    /// The 12 raw name bytes at record offset `0x00`, including any bytes after the first NUL.
    pub fn raw_name(&self) -> &'a [u8; NAME_LEN] {
        split_record(self.raw).0
    }

    /// The name key: the raw name bytes before the first NUL, or all 12 bytes when there is none.
    pub fn name_key(&self) -> &'a [u8] {
        let name = self.raw_name();
        // `split` always yields at least one item: the bytes before the first NUL.
        name.split(|&byte| byte == 0).next().unwrap_or(name)
    }

    /// The four raw bytes at record offset `0x0C`, in stored order.
    ///
    /// Their meaning and byte order are not established (confidence `supported`); see the
    /// [crate documentation](crate#field_0c-supported-not-confirmed).
    pub fn raw_field_0c(&self) -> [u8; 4] {
        split_record(self.raw).1
    }

    /// The bytes of [`raw_field_0c`](Self::raw_field_0c) read as `u32` little-endian.
    ///
    /// This is a neutral reading of raw bytes, not a decoded field: only the structure of the
    /// corpus supports the little-endian order, and the crate assigns the value no meaning.
    pub fn field_0c_u32_le(&self) -> u32 {
        u32::from_le_bytes(self.raw_field_0c())
    }

    /// The byte offset of the record's data from the first byte of `POTTER.DAT` (record offset
    /// `0x10`, `u32` little-endian; confidence `confirmed`).
    pub fn data_offset(&self) -> u32 {
        u32::from_le_bytes(split_record(self.raw).2)
    }
}

/// Iterator over the records of an [`ArchiveIndex`] in input order.
#[derive(Clone, Debug)]
pub struct Records<'a> {
    inner: Enumerate<slice::Iter<'a, [u8; RECORD_STRIDE]>>,
}

impl<'a> Iterator for Records<'a> {
    type Item = Record<'a>;

    fn next(&mut self) -> Option<Record<'a>> {
        self.inner.next().map(|(index, raw)| Record { index, raw })
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.inner.size_hint()
    }
}

impl DoubleEndedIterator for Records<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.inner
            .next_back()
            .map(|(index, raw)| Record { index, raw })
    }
}

impl ExactSizeIterator for Records<'_> {}

impl FusedIterator for Records<'_> {}

/// Why [`ArchiveIndex::parse`] rejected an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The input is shorter than the 4-byte record-count header.
    MissingHeader {
        /// Bytes in the input.
        input_len: usize,
    },
    /// `4 + 20 * record_count` does not fit in `usize` on this target.
    RecordCountOverflow {
        /// The record count read from the header.
        record_count: u32,
    },
    /// The input ends before the last record the header announces.
    TruncatedTable {
        /// The record count read from the header.
        record_count: u32,
        /// `4 + 20 * record_count`.
        expected_len: usize,
        /// Bytes in the input.
        input_len: usize,
    },
    /// The input continues after the last record the header announces.
    TrailingBytes {
        /// The record count read from the header.
        record_count: u32,
        /// `4 + 20 * record_count`.
        expected_len: usize,
        /// Bytes in the input.
        input_len: usize,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::MissingHeader { input_len } => write!(
                f,
                "POTTER.DIR index has {input_len} bytes, fewer than its {HEADER_LEN}-byte header"
            ),
            Self::RecordCountOverflow { record_count } => write!(
                f,
                "POTTER.DIR index header announces {record_count} records; \
                 {HEADER_LEN} + {RECORD_STRIDE} * {record_count} bytes does not fit in usize"
            ),
            Self::TruncatedTable {
                record_count,
                expected_len,
                input_len,
            } => write!(
                f,
                "POTTER.DIR index header announces {record_count} records ({expected_len} bytes), \
                 but the input ends after {input_len} bytes"
            ),
            Self::TrailingBytes {
                record_count,
                expected_len,
                input_len,
            } => write!(
                f,
                "POTTER.DIR index header announces {record_count} records ({expected_len} bytes), \
                 but the input has {input_len} bytes"
            ),
        }
    }
}

impl std::error::Error for ParseError {}

/// `4 + 20 * record_count`, or `None` when it does not fit in `usize`.
fn expected_input_len(record_count: u32) -> Option<usize> {
    usize::try_from(record_count)
        .ok()?
        .checked_mul(RECORD_STRIDE)?
        .checked_add(HEADER_LEN)
}

/// Splits a record into the name (`0x00..0x0C`), `field_0C` (`0x0C..0x10`) and `field_10`
/// (`0x10..0x14`) bytes.
fn split_record(raw: &[u8; RECORD_STRIDE]) -> (&[u8; NAME_LEN], [u8; 4], [u8; 4]) {
    let [name @ .., c0, c1, c2, c3, d0, d1, d2, d3] = raw;
    (name, [*c0, *c1, *c2, *c3], [*d0, *d1, *d2, *d3])
}

/// The query bytes the game compares, terminating NUL included: what follows the last `\` of the
/// C string (`strrchr(query, '\\') + 1`), or the whole string when it has no `\`.
fn query_after_last_separator(query: &CStr) -> &[u8] {
    let bytes = query.to_bytes_with_nul();
    // `rsplit` always yields at least one item. The NUL is never a separator, so it stays in it.
    bytes
        .rsplit(|&byte| byte == PATH_SEPARATOR)
        .next()
        .unwrap_or(bytes)
}

/// `strncmp(query, name, 12) == 0` as the game's `strncmp` decides it: equal bytes continue the
/// comparison, the first different byte makes the strings different, and a NUL in both strings or
/// 12 equal bytes make them equal. Bytes are compared exactly, without case folding.
fn strncmp_12_is_zero(query_with_nul: &[u8], name: &[u8; NAME_LEN]) -> bool {
    // The query ends with its NUL, so the loop returns at that NUL unless 12 bytes compare equal
    // first.
    for (&query_byte, &name_byte) in query_with_nul.iter().zip(name) {
        if query_byte != name_byte {
            return false;
        }
        if query_byte == 0 {
            return true;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::expected_input_len;

    #[test]
    fn expected_input_len_small_counts() {
        assert_eq!(expected_input_len(0), Some(4));
        assert_eq!(expected_input_len(1), Some(24));
        assert_eq!(expected_input_len(357), Some(7144));
    }

    // On a 64-bit target `4 + 20 * u32::MAX` = 85_899_345_904 fits in `usize`, so the overflow
    // branch is unreachable there; the checked operations still run.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn expected_input_len_fits_for_every_u32_on_64_bit() {
        assert_eq!(expected_input_len(u32::MAX), Some(85_899_345_904));
        assert_eq!(expected_input_len(214_748_365), Some(4_294_967_304));
    }

    // On a 32-bit target (for example wasm32) the largest count whose expected input length fits
    // in `usize` is 214_748_364.
    #[cfg(target_pointer_width = "32")]
    #[test]
    fn expected_input_len_overflows_on_32_bit() {
        assert_eq!(expected_input_len(214_748_364), Some(4_294_967_284));
        assert_eq!(expected_input_len(214_748_365), None);
        assert_eq!(expected_input_len(u32::MAX), None);
    }
}
