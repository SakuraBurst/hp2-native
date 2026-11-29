//! Why the reader rejected an image or a request.

use std::fmt;
use std::io;
use std::path::PathBuf;

use crate::sector::{RAW_SECTOR_SIZE, raw_offset, sector_start};

/// Every error of this crate. Each variant names where in the image the problem is.
#[derive(Debug)]
#[non_exhaustive]
pub enum DiscError {
    /// Reading the CUE sheet or opening the BIN failed at the operating-system level.
    Io {
        /// What the reader was doing.
        what: &'static str,
        /// The file involved.
        path: PathBuf,
        /// The operating-system error.
        source: io::Error,
    },
    /// The path the CUE sheet names for the BIN exists but is not a regular file.
    BinNotAFile {
        /// The resolved BIN path.
        path: PathBuf,
    },
    /// The CUE sheet is not the supported single-track `MODE2/2352` form.
    Cue(CueError),
    /// The BIN is not a whole number of raw sectors, or has more sectors than a `u32` LBA counts.
    BinSize {
        /// BIN size in bytes.
        size: u64,
    },
    /// A raw sector failed a check.
    Sector {
        /// Logical block address: raw sector `lba` of the BIN.
        lba: u32,
        /// The failed check.
        problem: SectorProblem,
    },
    /// An ISO 9660 / CD-XA structure contradicts the supported layout.
    Iso {
        /// Where the structure is.
        location: IsoLocation,
        /// The contradiction.
        problem: IsoProblem,
    },
    /// No record of the root directory has this identifier.
    FileNotFound {
        /// The identifier looked for, for example `POTTER.DIR;1`.
        identifier: Vec<u8>,
    },
    /// The record with this identifier describes a directory.
    NotAFile {
        /// The record identifier.
        identifier: Vec<u8>,
    },
    /// The record's CD-XA attributes do not describe plain Mode 2 Form 1 data.
    UnsupportedFileAttributes {
        /// The record identifier.
        identifier: Vec<u8>,
        /// The CD-XA attribute word.
        attributes: u16,
    },
    /// `offset + len` of a range read does not fit in `u64`.
    RangeOverflow {
        /// Requested start, in bytes from the start of the file.
        offset: u64,
        /// Requested length in bytes.
        len: usize,
    },
    /// A range read ends after the data length of the file's directory record.
    RangeOutsideFile {
        /// The record identifier.
        identifier: Vec<u8>,
        /// Requested start, in bytes from the start of the file.
        offset: u64,
        /// Requested length in bytes.
        len: usize,
        /// The data length of the directory record.
        data_length: u32,
    },
}

/// The CUE sheet problems; see [`DiscError::Cue`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CueError {
    /// A byte is not ASCII.
    NotAscii {
        /// Byte offset in the CUE sheet.
        offset: usize,
    },
    /// The line is neither empty nor a supported `FILE`, `TRACK` or `INDEX` directive.
    UnsupportedLine {
        /// Line number, counting from 1.
        line: usize,
    },
    /// A `TRACK` directive comes before any `FILE`.
    TrackBeforeFile {
        /// Line number, counting from 1.
        line: usize,
    },
    /// An `INDEX` directive comes before any `TRACK`.
    IndexBeforeTrack {
        /// Line number, counting from 1.
        line: usize,
    },
    /// An `INDEX` time has seconds above 59 or frames above 74.
    InvalidMsf {
        /// Line number, counting from 1.
        line: usize,
    },
    /// The sheet does not have exactly one `FILE` directive.
    FileCount {
        /// `FILE` directives found.
        found: usize,
    },
    /// The `FILE` name contains `/`, `\` or NUL, or is `.` or `..`.
    FileName {
        /// Line number, counting from 1.
        line: usize,
    },
    /// The sheet does not have exactly one `TRACK` directive.
    TrackCount {
        /// `TRACK` directives found.
        found: usize,
    },
    /// The track is not `TRACK 01 MODE2/2352`.
    UnsupportedTrack {
        /// Line number, counting from 1.
        line: usize,
    },
    /// Track 01 does not have exactly one `INDEX` directive.
    IndexCount {
        /// `INDEX` directives found.
        found: usize,
    },
    /// The index is not `INDEX 01 00:00:00`.
    UnsupportedIndex {
        /// Line number, counting from 1.
        line: usize,
    },
}

/// A failed raw-sector check; see [`DiscError::Sector`].
#[derive(Debug)]
#[non_exhaustive]
pub enum SectorProblem {
    /// The LBA is not below the number of raw sectors of the BIN.
    OutsideBin {
        /// Raw sectors in the BIN.
        sector_count: u32,
    },
    /// The BIN ended before the 2352 bytes of the sector were read.
    ShortRead,
    /// Reading the sector failed at the operating-system level.
    Read(io::Error),
    /// Bytes `0x000..0x00C` are not the sync pattern `00 FF*10 00`.
    Sync,
    /// Bytes `0x00C..0x00F` are not the BCD minute/second/frame of absolute sector `LBA + 150`.
    HeaderMsf {
        /// The stored bytes.
        found: [u8; 3],
        /// The expected bytes; `None` when `LBA + 150` is beyond minute 99.
        expected: Option<[u8; 3]>,
    },
    /// Byte `0x00F` is not mode 2.
    Mode {
        /// The stored mode byte.
        found: u8,
    },
    /// The CD-XA subheader at `0x010` differs from its copy at `0x014`.
    SubheaderCopy {
        /// Bytes `0x010..0x014`.
        subheader: [u8; 4],
        /// Bytes `0x014..0x018`.
        copy: [u8; 4],
    },
    /// The submode has the Form 2 bit (`0x20`) set, but Form 1 data is required.
    NotForm1 {
        /// The submode byte.
        submode: u8,
    },
    /// The EDC does not match: Form 1 uses `0x818`, Form 2 uses `0x92C`.
    Edc {
        /// The stored EDC, little-endian.
        stored: u32,
        /// The computed EDC.
        computed: u32,
    },
    /// The subheader file number differs from the CD-XA file number of the file's record.
    FileNumber {
        /// The subheader file number.
        found: u8,
        /// The record's CD-XA file number.
        expected: u8,
    },
}

/// Where an ISO 9660 structure starts: byte `offset` of the 2048-byte logical block `lba`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoLocation {
    /// Logical block address.
    pub lba: u32,
    /// Byte offset inside the logical block.
    pub offset: usize,
}

/// An ISO 9660 / CD-XA contradiction; see [`DiscError::Iso`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IsoProblem {
    /// Volume descriptor bytes `1..6` are not `CD001`.
    StandardIdentifier {
        /// The stored bytes.
        found: [u8; 5],
    },
    /// The volume descriptor version is not 1.
    DescriptorVersion {
        /// The stored version.
        found: u8,
    },
    /// The descriptor at LBA 16 is not a Primary Volume Descriptor (type 1).
    NotPrimary {
        /// The stored type.
        found: u8,
    },
    /// The descriptor after the PVD (LBA 17) is not the set terminator (type 255).
    UnsupportedDescriptorType {
        /// The stored type.
        found: u8,
    },
    /// The little-endian and big-endian copies of a both-byte-order number differ.
    BothEndian {
        /// The field.
        field: &'static str,
        /// The little-endian copy.
        little: u32,
        /// The big-endian copy.
        big: u32,
    },
    /// The logical block size is not 2048.
    LogicalBlockSize {
        /// The stored size.
        found: u32,
    },
    /// The volume set size or the volume sequence number is not 1.
    MultiVolume {
        /// Volume set size.
        set_size: u32,
        /// Volume sequence number.
        sequence: u32,
    },
    /// The file structure version is not 1.
    FileStructureVersion {
        /// The stored version.
        found: u8,
    },
    /// PVD bytes `0x400..0x408` are not `CD-XA001`.
    CdXaSignature,
    /// The PVD root record is not a 34-byte directory record with identifier `0x00`.
    RootRecord,
    /// A directory record is shorter than 34 bytes.
    RecordLength {
        /// The stored length.
        length: u8,
    },
    /// A directory record crosses the end of its 2048-byte block.
    RecordCrossesBlock {
        /// The stored length.
        length: u8,
    },
    /// The record has an extended attribute record.
    ExtendedAttributeRecord {
        /// Its stored length.
        length: u8,
    },
    /// The record is part of a multi-extent file.
    MultiExtent {
        /// The file flags.
        flags: u8,
    },
    /// The record sets associated-file, record, protection or reserved flags.
    UnsupportedFlags {
        /// The file flags.
        flags: u8,
    },
    /// The record describes an interleaved file section.
    Interleaved {
        /// File unit size.
        unit_size: u8,
        /// Interleave gap size.
        gap: u8,
    },
    /// The record's volume sequence number is not 1.
    VolumeSequence {
        /// The stored number.
        found: u32,
    },
    /// The file identifier length is 0 or the identifier does not fit the record.
    IdentifierLength {
        /// The stored identifier length.
        identifier_len: u8,
        /// The stored record length.
        record_len: u8,
    },
    /// The padding byte after an even-length identifier does not fit or is not zero.
    Padding,
    /// The system use field is not a 14-byte CD-XA record with signature `XA`.
    NotXaSystemUse,
    /// The PVD root record has system use bytes.
    UnexpectedSystemUse,
    /// The CD-XA directory attribute contradicts the ISO directory flag.
    XaDirectoryMismatch {
        /// The file flags.
        flags: u8,
        /// The CD-XA attribute word.
        attributes: u16,
    },
    /// Non-zero bytes follow a zero record length in a directory block.
    BytesAfterLastRecord,
    /// The directory data length is not a positive multiple of 2048.
    DirectoryLength {
        /// The data length.
        length: u32,
    },
    /// The directory has fewer than two records.
    TooFewRecords,
    /// The first record is not the directory's own record (identifier `0x00`, same extent and
    /// length).
    SelfRecord,
    /// The second record is not the parent record (identifier `0x01`, the parent's extent and
    /// length).
    ParentRecord,
    /// Identifier `0x00` or `0x01` after the first two records.
    ReservedIdentifier,
    /// Two records of the directory have the same identifier.
    DuplicateIdentifier,
    /// The identifier is not ASCII d-characters in the supported file or directory form.
    UnsupportedIdentifier,
    /// A directory and another record have the same name after `;version` is removed.
    AmbiguousPath,
    /// The extent ends after the last raw sector of the BIN.
    ExtentOutsideBin {
        /// First LBA of the extent.
        extent: u32,
        /// Sectors the data length occupies.
        sectors: u32,
        /// Raw sectors in the BIN.
        sector_count: u32,
    },
    /// The extent ends after the volume space of the PVD.
    ExtentOutsideVolume {
        /// First LBA of the extent.
        extent: u32,
        /// Sectors the data length occupies.
        sectors: u32,
        /// The PVD volume space size in blocks.
        volume_space_size: u32,
    },
    /// The last LBA of the extent does not fit in `u32`.
    ExtentOverflow,
}

impl fmt::Display for DiscError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { what, path, source } => {
                write!(f, "cannot {what} {}: {source}", path.display())
            }
            Self::BinNotAFile { path } => write!(
                f,
                "the BIN {} named by the CUE sheet is not a regular file",
                path.display()
            ),
            Self::Cue(error) => write!(f, "CUE sheet: {error}"),
            Self::BinSize { size } => write!(
                f,
                "BIN size {size} is not a whole number of {RAW_SECTOR_SIZE}-byte raw sectors \
                 addressable by a 32-bit LBA"
            ),
            Self::Sector { lba, problem } => write!(
                f,
                "raw sector LBA {lba} (starts at BIN offset {}): {problem}",
                hex_or_overflow(sector_start(*lba))
            ),
            Self::Iso { location, problem } => write!(f, "ISO 9660 at {location}: {problem}"),
            Self::FileNotFound { identifier } => write!(
                f,
                "the root directory has no record {}",
                Escaped(identifier)
            ),
            Self::NotAFile { identifier } => {
                write!(f, "root record {} is a directory", Escaped(identifier))
            }
            Self::UnsupportedFileAttributes {
                identifier,
                attributes,
            } => write!(
                f,
                "root record {} has CD-XA attributes 0x{attributes:04X}; only plain Mode 2 \
                 Form 1 data (mode2 set; form2, interleaved, cdda, directory clear) is supported",
                Escaped(identifier)
            ),
            Self::RangeOverflow { offset, len } => write!(
                f,
                "range read at offset {offset} with length {len}: the end does not fit in u64"
            ),
            Self::RangeOutsideFile {
                identifier,
                offset,
                len,
                data_length,
            } => write!(
                f,
                "range read [{offset}, {offset} + {len}) of {} ends after the file's \
                 directory-record data length {data_length}",
                Escaped(identifier)
            ),
        }
    }
}

impl std::error::Error for DiscError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Sector {
                problem: SectorProblem::Read(source),
                ..
            } => Some(source),
            _ => None,
        }
    }
}

impl From<CueError> for DiscError {
    fn from(error: CueError) -> Self {
        Self::Cue(error)
    }
}

impl fmt::Display for CueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::NotAscii { offset } => write!(f, "byte at offset {offset} is not ASCII"),
            Self::UnsupportedLine { line } => {
                write!(f, "line {line}: unsupported directive or syntax")
            }
            Self::TrackBeforeFile { line } => write!(f, "line {line}: TRACK before FILE"),
            Self::IndexBeforeTrack { line } => write!(f, "line {line}: INDEX before TRACK"),
            Self::InvalidMsf { line } => write!(
                f,
                "line {line}: invalid INDEX time (seconds must be below 60, frames below 75)"
            ),
            Self::FileCount { found } => {
                write!(f, "expected exactly one FILE directive, found {found}")
            }
            Self::FileName { line } => write!(
                f,
                "line {line}: the FILE name must be a plain file name next to the CUE sheet"
            ),
            Self::TrackCount { found } => write!(f, "expected exactly one TRACK, found {found}"),
            Self::UnsupportedTrack { line } => write!(
                f,
                "line {line}: unsupported track (only TRACK 01 MODE2/2352 is supported)"
            ),
            Self::IndexCount { found } => {
                write!(f, "expected exactly one INDEX in TRACK 01, found {found}")
            }
            Self::UnsupportedIndex { line } => write!(
                f,
                "line {line}: unsupported index (only INDEX 01 00:00:00 is supported)"
            ),
        }
    }
}

impl std::error::Error for CueError {}

impl fmt::Display for SectorProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideBin { sector_count } => write!(
                f,
                "outside the BIN (valid LBA 0..{sector_count}, exclusive)"
            ),
            Self::ShortRead => write!(f, "the BIN ends inside this sector"),
            Self::Read(source) => write!(f, "read failed: {source}"),
            Self::Sync => write!(f, "bytes 0x000..0x00C are not the sync pattern 00 FF*10 00"),
            Self::HeaderMsf { found, expected } => {
                write!(f, "header MSF {}", Hex(found))?;
                match expected {
                    Some(expected) => write!(
                        f,
                        " != expected BCD {} of absolute sector LBA+150",
                        Hex(expected)
                    ),
                    None => write!(f, ": LBA+150 is beyond minute 99"),
                }
            }
            Self::Mode { found } => {
                write!(f, "mode byte 0x{found:02X} (only Mode 2 is supported)")
            }
            Self::SubheaderCopy { subheader, copy } => write!(
                f,
                "CD-XA subheader {} != its copy {}",
                Hex(subheader),
                Hex(copy)
            ),
            Self::NotForm1 { submode } => write!(
                f,
                "submode 0x{submode:02X} has the Form 2 bit (0x20) set, but Form 1 data is required"
            ),
            Self::Edc { stored, computed } => write!(
                f,
                "Form 1 EDC mismatch: stored 0x{stored:08X}, computed 0x{computed:08X}"
            ),
            Self::FileNumber { found, expected } => write!(
                f,
                "subheader file number {found} != CD-XA file number {expected} of the file record"
            ),
        }
    }
}

impl fmt::Display for IsoLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "LBA {}, block offset 0x{:03X} (BIN offset {})",
            self.lba,
            self.offset,
            hex_or_overflow(raw_offset(self.lba, self.offset))
        )
    }
}

impl fmt::Display for IsoProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StandardIdentifier { found } => {
                write!(f, "standard identifier {} is not 'CD001'", Escaped(found))
            }
            Self::DescriptorVersion { found } => {
                write!(f, "volume descriptor version {found} is not 1")
            }
            Self::NotPrimary { found } => write!(
                f,
                "descriptor type {found} at LBA 16 is not a Primary Volume Descriptor"
            ),
            Self::UnsupportedDescriptorType { found } => write!(
                f,
                "volume descriptor type {found} after the PVD is not the set terminator \
                 (other descriptor types are not supported)"
            ),
            Self::BothEndian { field, little, big } => write!(
                f,
                "both-byte-order {field}: little-endian {little} != big-endian {big}"
            ),
            Self::LogicalBlockSize { found } => {
                write!(f, "logical block size {found} is not 2048")
            }
            Self::MultiVolume { set_size, sequence } => write!(
                f,
                "volume set size {set_size} / sequence number {sequence}: only single volumes \
                 are supported"
            ),
            Self::FileStructureVersion { found } => {
                write!(f, "file structure version {found} is not 1")
            }
            Self::CdXaSignature => write!(f, "PVD bytes 0x400..0x408 are not 'CD-XA001'"),
            Self::RootRecord => write!(
                f,
                "the PVD root record is not a 34-byte directory record with identifier 0x00"
            ),
            Self::RecordLength { length } => write!(
                f,
                "directory record length {length} is below the 34-byte minimum"
            ),
            Self::RecordCrossesBlock { length } => write!(
                f,
                "directory record length {length} crosses the end of the 2048-byte block"
            ),
            Self::ExtendedAttributeRecord { length } => write!(
                f,
                "extended attribute record length {length} is not supported"
            ),
            Self::MultiExtent { flags } => write!(
                f,
                "multi-extent record (file flags 0x{flags:02X}) is not supported"
            ),
            Self::UnsupportedFlags { flags } => {
                write!(f, "unsupported file flags 0x{flags:02X}")
            }
            Self::Interleaved { unit_size, gap } => write!(
                f,
                "interleaved file section (unit size {unit_size}, gap {gap}) is not supported"
            ),
            Self::VolumeSequence { found } => {
                write!(f, "record volume sequence number {found} is not 1")
            }
            Self::IdentifierLength {
                identifier_len,
                record_len,
            } => write!(
                f,
                "file identifier length {identifier_len} does not fit record length {record_len}"
            ),
            Self::Padding => write!(
                f,
                "the padding byte after an even-length identifier does not fit or is not 0x00"
            ),
            Self::NotXaSystemUse => write!(
                f,
                "the system use field is not a 14-byte CD-XA record with signature 'XA'"
            ),
            Self::UnexpectedSystemUse => {
                write!(f, "unexpected system use bytes in the PVD root record")
            }
            Self::XaDirectoryMismatch { flags, attributes } => write!(
                f,
                "CD-XA attributes 0x{attributes:04X} contradict ISO file flags 0x{flags:02X} \
                 about being a directory"
            ),
            Self::BytesAfterLastRecord => {
                write!(f, "non-zero bytes after a zero record length")
            }
            Self::DirectoryLength { length } => write!(
                f,
                "directory data length {length} is not a positive multiple of 2048"
            ),
            Self::TooFewRecords => {
                write!(f, "directory has fewer than two records (self and parent)")
            }
            Self::SelfRecord => write!(f, "first record is not the directory's own record"),
            Self::ParentRecord => write!(f, "second record is not the parent record"),
            Self::ReservedIdentifier => {
                write!(f, "identifier 0x00/0x01 after the first two records")
            }
            Self::DuplicateIdentifier => write!(f, "duplicate identifier"),
            Self::UnsupportedIdentifier => write!(f, "unsupported identifier"),
            Self::AmbiguousPath => write!(
                f,
                "a directory shares its name with another record of the directory"
            ),
            Self::ExtentOutsideBin {
                extent,
                sectors,
                sector_count,
            } => write!(
                f,
                "extent LBA {extent} + {sectors} sectors ends outside the BIN \
                 ({sector_count} raw sectors)"
            ),
            Self::ExtentOutsideVolume {
                extent,
                sectors,
                volume_space_size,
            } => write!(
                f,
                "extent LBA {extent} + {sectors} sectors ends outside the ISO volume space \
                 ({volume_space_size} blocks)"
            ),
            Self::ExtentOverflow => write!(f, "the last LBA of the extent does not fit in u32"),
        }
    }
}

/// Bytes as lower-case hex digits without separators.
struct Hex<'a>(&'a [u8]);

impl fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

/// Bytes in quotes: printable ASCII except `'` and `\` as is, every other byte as `\xHH`.
struct Escaped<'a>(&'a [u8]);

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "'")?;
        for &byte in self.0 {
            if (0x20..0x7F).contains(&byte) && byte != b'\'' && byte != b'\\' {
                write!(f, "{}", char::from(byte))?;
            } else {
                write!(f, "\\x{byte:02X}")?;
            }
        }
        write!(f, "'")
    }
}

/// `0x...` for a computed raw offset, or a note when it does not fit in `u64`.
fn hex_or_overflow(offset: Option<u64>) -> String {
    offset.map_or_else(|| "beyond u64".to_owned(), |offset| format!("0x{offset:X}"))
}
