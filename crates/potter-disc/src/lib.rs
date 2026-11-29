//! Read-only access to `POTTER.DIR` and `POTTER.DAT` in the raw CUE/BIN image of Harry Potter and
//! the Chamber of Secrets (PlayStation, SLUS-01503).
//!
//! The crate supports exactly the image variant of this project and rejects everything else with
//! a [`DiscError`] that names the place (CUE line, LBA and BIN offset, directory record):
//!
//! 1. a CUE sheet with one `FILE "<name>" BINARY` next to the sheet, one `TRACK 01 MODE2/2352`
//!    and one `INDEX 01 00:00:00`;
//! 2. a BIN of whole 2352-byte raw CD-XA Mode 2 sectors, where LBA `n` is raw sector `n` and its
//!    header carries the BCD time of absolute sector `n + 150`;
//! 3. an ISO 9660 volume with 2048-byte logical blocks: the Primary Volume Descriptor at LBA 16,
//!    the set terminator at LBA 17, and a root directory whose records carry 14-byte CD-XA system
//!    use fields;
//! 4. files stored as plain Mode 2 Form 1 data in one extent.
//!
//! Every sector the crate reads is checked like the accepted task-001 Python reader
//! (`tools/inspect_psx_disc.py`) checks it: inside the BIN, sync, header MSF, mode 2, equal
//! subheader copies, Form 1, EDC; sectors of a file (and of the root directory) must also carry
//! the CD-XA file number of its directory record. The extent and the data length of a file come
//! from its directory record in the image itself, never from a manifest.
//!
//! # Use
//!
//! [`PotterArchiveFiles::open`] opens the image from its CUE sheet and locates `POTTER.DIR;1` and
//! `POTTER.DAT;1` in the root directory. [`PotterArchiveFiles::read_index`] returns all bytes of
//! `POTTER.DIR`; [`PotterArchiveFiles::read_data`] returns exactly `len` bytes of `POTTER.DAT`
//! from a byte offset, and fails when the range ends after the file's data length. The crate
//! does not interpret the bytes; `hp2-potter-archive` parses the index.
//!
//! ```no_run
//! use hp2_potter_disc::PotterArchiveFiles;
//!
//! let mut files = PotterArchiveFiles::open("SLUS-01503.CUE")?;
//! let index = files.read_index()?;
//! assert_eq!(index.len(), 7144);
//! let bytes = files.read_data(5_820_416, 0x3C000)?;
//! assert_eq!(bytes.len(), 0x3C000);
//! # Ok::<(), hp2_potter_disc::DiscError>(())
//! ```
//!
//! [`Disc`] gives the same checked reads for any plain Form 1 file of the root directory.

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

mod cue;
mod error;
mod iso;
mod sector;

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

pub use error::{CueError, DiscError, IsoLocation, IsoProblem, SectorProblem};
pub use sector::{BIN_FIRST_ABSOLUTE_SECTOR, FORM1_DATA_SIZE, RAW_SECTOR_SIZE, raw_offset};

use iso::{Block, DirRecord};

/// Identifier of the archive index in the root directory.
pub const INDEX_IDENTIFIER: &[u8] = b"POTTER.DIR;1";

/// Identifier of the archive data in the root directory.
pub const DATA_IDENTIFIER: &[u8] = b"POTTER.DAT;1";

const RAW_SECTOR_SIZE_U64: u64 = 2352;
const BLOCK_SIZE_U64: u64 = 2048;

/// A record of the root directory (not the self and parent records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRecord {
    identifier: Vec<u8>,
    is_directory: bool,
    extent_lba: u32,
    data_length: u32,
    xa_attributes: u16,
    xa_file_number: u8,
    record_location: IsoLocation,
}

impl FileRecord {
    /// The identifier as stored, for example `POTTER.DIR;1`.
    pub fn identifier(&self) -> &[u8] {
        &self.identifier
    }

    /// Whether the ISO directory flag is set.
    pub fn is_directory(&self) -> bool {
        self.is_directory
    }

    /// LBA of the first logical block of the file.
    pub fn extent_lba(&self) -> u32 {
        self.extent_lba
    }

    /// Data length in bytes, from the directory record.
    pub fn data_length(&self) -> u32 {
        self.data_length
    }

    /// The CD-XA attribute word of the record.
    pub fn xa_attributes(&self) -> u16 {
        self.xa_attributes
    }

    /// The CD-XA file number of the record; every sector of the file must carry it.
    pub fn xa_file_number(&self) -> u8 {
        self.xa_file_number
    }

    /// Where the directory record itself is stored.
    pub fn record_location(&self) -> IsoLocation {
        self.record_location
    }
}

/// An opened image: its BIN reader, sector count, volume space size and root directory.
#[derive(Debug)]
pub struct Disc<R> {
    bin: R,
    bin_name: String,
    bin_len: u64,
    sector_count: u32,
    volume_space_size: u32,
    root: Vec<FileRecord>,
}

impl Disc<File> {
    /// Opens the image described by the CUE sheet at `cue_path`.
    ///
    /// The BIN is the `FILE` of the sheet, resolved in the directory of the sheet.
    pub fn open(cue_path: impl AsRef<Path>) -> Result<Self, DiscError> {
        let cue_path = cue_path.as_ref();
        let cue_bytes = fs::read(cue_path).map_err(|source| DiscError::Io {
            what: "read the CUE sheet",
            path: cue_path.to_path_buf(),
            source,
        })?;
        let sheet = cue::parse(&cue_bytes)?;
        let bin_path = cue_path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(&sheet.bin_name);
        let io_error = |source| DiscError::Io {
            what: "open the BIN",
            path: bin_path.clone(),
            source,
        };
        let bin = File::open(&bin_path).map_err(io_error)?;
        let metadata = bin.metadata().map_err(io_error)?;
        if !metadata.is_file() {
            return Err(DiscError::BinNotAFile { path: bin_path });
        }
        Self::with_sheet(sheet, bin, metadata.len())
    }
}

impl<R: Read + Seek> Disc<R> {
    /// Opens an image from CUE sheet bytes and an already opened BIN of `bin_len` bytes. The CUE
    /// sheet is validated as by [`Disc::open`]; its `FILE` name is only recorded.
    pub fn from_parts(cue_bytes: &[u8], bin: R, bin_len: u64) -> Result<Self, DiscError> {
        Self::with_sheet(cue::parse(cue_bytes)?, bin, bin_len)
    }

    fn with_sheet(sheet: cue::CueSheet, bin: R, bin_len: u64) -> Result<Self, DiscError> {
        let whole = bin_len
            .checked_rem(RAW_SECTOR_SIZE_U64)
            .is_some_and(|rest| rest == 0);
        let sector_count = bin_len
            .checked_div(RAW_SECTOR_SIZE_U64)
            .and_then(|count| u32::try_from(count).ok())
            .filter(|_| whole)
            .ok_or(DiscError::BinSize { size: bin_len })?;
        let mut disc = Self {
            bin,
            bin_name: sheet.bin_name,
            bin_len,
            sector_count,
            volume_space_size: 0,
            root: Vec::new(),
        };
        let pvd = disc.read_volume_descriptors()?;
        disc.volume_space_size = pvd.volume_space_size;
        disc.root = disc.read_root_directory(&pvd.root)?;
        Ok(disc)
    }

    /// The `FILE` name of the CUE sheet.
    pub fn bin_name(&self) -> &str {
        &self.bin_name
    }

    /// BIN size in bytes.
    pub fn bin_len(&self) -> u64 {
        self.bin_len
    }

    /// Raw sectors in the BIN.
    pub fn sector_count(&self) -> u32 {
        self.sector_count
    }

    /// The PVD volume space size in logical blocks.
    pub fn volume_space_size(&self) -> u32 {
        self.volume_space_size
    }

    /// The records of the root directory in stored order, without the self and parent records.
    pub fn root_entries(&self) -> &[FileRecord] {
        &self.root
    }

    /// The root record with exactly this identifier, which must describe plain Mode 2 Form 1
    /// file data.
    pub fn root_file(&self, identifier: &[u8]) -> Result<FileRecord, DiscError> {
        let record = self
            .root
            .iter()
            .find(|record| record.identifier == identifier)
            .ok_or_else(|| DiscError::FileNotFound {
                identifier: identifier.to_vec(),
            })?;
        check_plain_file(record)?;
        Ok(record.clone())
    }

    /// All bytes of a file: [`read_file_range`](Self::read_file_range) from offset 0 for its
    /// data length.
    pub fn read_file(&mut self, file: &FileRecord) -> Result<Vec<u8>, DiscError> {
        let len = usize::try_from(file.data_length).map_err(|_| DiscError::RangeOverflow {
            offset: 0,
            len: usize::MAX,
        })?;
        self.read_file_range(file, 0, len)
    }

    /// Exactly `len` bytes of a file from byte `offset`.
    ///
    /// The range must end at or before the data length of the file's directory record. Each
    /// sector the range touches is read and checked, including the CD-XA file number. A zero
    /// length inside the file reads nothing and returns no bytes.
    pub fn read_file_range(
        &mut self,
        file: &FileRecord,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, DiscError> {
        check_plain_file(file)?;
        let end = u64::try_from(len)
            .ok()
            .and_then(|len| offset.checked_add(len))
            .ok_or(DiscError::RangeOverflow { offset, len })?;
        if end > u64::from(file.data_length) {
            return Err(DiscError::RangeOutsideFile {
                identifier: file.identifier.clone(),
                offset,
                len,
                data_length: file.data_length,
            });
        }
        let mut out = Vec::with_capacity(len);
        let mut position = offset;
        while position < end {
            // position < end <= data_length <= u32::MAX, so the block index fits in u32.
            let block_index = position.checked_div(BLOCK_SIZE_U64).unwrap_or_default();
            let lba = u32::try_from(block_index)
                .ok()
                .and_then(|index| file.extent_lba.checked_add(index))
                .ok_or(DiscError::RangeOverflow { offset, len })?;
            let block = self.read_form1_block(lba, Some(file.xa_file_number))?;
            let start = position.checked_rem(BLOCK_SIZE_U64).unwrap_or_default();
            let block_end = block_index
                .checked_add(1)
                .and_then(|next| next.checked_mul(BLOCK_SIZE_U64))
                .unwrap_or(end)
                .min(end);
            let take = block_end.saturating_sub(position);
            let (Ok(start), Ok(take)) = (usize::try_from(start), usize::try_from(take)) else {
                return Err(DiscError::RangeOverflow { offset, len });
            };
            let piece = start
                .checked_add(take)
                .and_then(|stop| block.get(start..stop))
                .ok_or(DiscError::RangeOverflow { offset, len })?;
            out.extend_from_slice(piece);
            position = block_end;
        }
        Ok(out)
    }

    /// Reads raw sector `lba` and checks it as Mode 2 Form 1; with `file_number`, the subheader
    /// must also carry that CD-XA file number. Returns the 2048 bytes of user data.
    fn read_form1_block(&mut self, lba: u32, file_number: Option<u8>) -> Result<Block, DiscError> {
        let (subheader, data) = self.read_form1_sector(lba)?;
        let [found, ..] = subheader;
        if let Some(expected) = file_number
            && found != expected
        {
            return Err(DiscError::Sector {
                lba,
                problem: SectorProblem::FileNumber { found, expected },
            });
        }
        Ok(data)
    }

    /// Reads all 2352 original bytes of a checked Mode 2 Form 1 sector.
    ///
    /// This keeps the MSF/mode/subheaders needed by the native CD stream path. The same sync,
    /// position, mode, duplicate-subheader, Form 1 and EDC checks as file reads apply. No ISO file
    /// number is asserted for an absolute-sector read; callers retaining a file record must check
    /// that additional file-specific constraint themselves.
    pub fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; RAW_SECTOR_SIZE], DiscError> {
        let raw = self.read_raw_sector(lba)?;
        sector::check_form1(&raw, lba).map_err(|problem| DiscError::Sector { lba, problem })?;
        Ok(raw)
    }

    /// Read a CD streaming sector, accepting checked Mode 2 Form 1 or Form 2.
    /// Sync, MSF, mode, both subheaders and the appropriate form's EDC must match.
    /// The caller applies the CD filter and forwards XA audio without ISO reinterpretation.
    pub fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; RAW_SECTOR_SIZE], DiscError> {
        let raw = self.read_raw_sector(lba)?;
        sector::check_mode2(&raw, lba, true)
            .map_err(|problem| DiscError::Sector { lba, problem })?;
        Ok(raw)
    }

    /// Reads raw sector `lba` and checks it as Mode 2 Form 1. Returns the subheader and the
    /// 2048 bytes of user data.
    fn read_form1_sector(&mut self, lba: u32) -> Result<(sector::Subheader, Block), DiscError> {
        let raw = self.read_raw_sector(lba)?;
        let (subheader, data) =
            sector::check_form1(&raw, lba).map_err(|problem| DiscError::Sector { lba, problem })?;
        Ok((subheader, *data))
    }

    fn read_raw_sector(&mut self, lba: u32) -> Result<[u8; RAW_SECTOR_SIZE], DiscError> {
        let fail = |problem| DiscError::Sector { lba, problem };
        if lba >= self.sector_count {
            return Err(fail(SectorProblem::OutsideBin {
                sector_count: self.sector_count,
            }));
        }
        let start = sector::sector_start(lba).ok_or(fail(SectorProblem::ShortRead))?;
        let mut raw = [0; RAW_SECTOR_SIZE];
        self.bin
            .seek(SeekFrom::Start(start))
            .and_then(|_| self.bin.read_exact(&mut raw))
            .map_err(|error| match error.kind() {
                io::ErrorKind::UnexpectedEof => fail(SectorProblem::ShortRead),
                _ => fail(SectorProblem::Read(error)),
            })?;
        Ok(raw)
    }

    /// Reads the Primary Volume Descriptor at LBA 16 and the set terminator after it.
    ///
    /// The accepted reader scans up to 16 descriptors, but rejects every descriptor after the
    /// PVD that is not the terminator, so the terminator must be at LBA 17.
    fn read_volume_descriptors(&mut self) -> Result<iso::Pvd, DiscError> {
        let lba = iso::PVD_LBA;
        let block = self.read_form1_block(lba, None)?;
        iso::check_descriptor(&block, lba, iso::Descriptor::Primary)?;
        let pvd = iso::parse_pvd(&block, lba)?;
        let lba = iso::TERMINATOR_LBA;
        let block = self.read_form1_block(lba, None)?;
        iso::check_descriptor(&block, lba, iso::Descriptor::Terminator)?;
        Ok(pvd)
    }

    /// Reads and checks the root directory extent and returns its records after self and parent.
    fn read_root_directory(&mut self, root: &DirRecord) -> Result<Vec<FileRecord>, DiscError> {
        let fail = |problem| DiscError::Iso {
            location: root.location,
            problem,
        };
        let length = root.data_length;
        let whole_blocks = length.checked_rem(2048).is_some_and(|rest| rest == 0);
        if length == 0 || !whole_blocks {
            return Err(fail(IsoProblem::DirectoryLength { length }));
        }
        iso::check_extent_bounds(root, self.sector_count, self.volume_space_size)?;

        // Records first, then the subheader file numbers, which the self record defines (the
        // order of the accepted reader).
        let mut records = Vec::new();
        let mut subheaders = Vec::new();
        for index in 0..iso::sectors_for_length(length) {
            let lba = root.extent.saturating_add(index);
            let (subheader, block) = self.read_form1_sector(lba)?;
            iso::parse_directory_block(&block, lba, &mut records)?;
            subheaders.push((lba, subheader));
        }
        let [self_record, parent_record, children @ ..] = records.as_slice() else {
            return Err(fail(IsoProblem::TooFewRecords));
        };
        let self_ok = self_record.identifier == [0]
            && self_record.is_directory
            && self_record.extent == root.extent
            && self_record.data_length == length;
        if !self_ok {
            return Err(iso_error_at(self_record, IsoProblem::SelfRecord));
        }
        // The parent of the root directory is the root directory itself.
        let parent_ok = parent_record.identifier == [1]
            && parent_record.is_directory
            && parent_record.extent == root.extent
            && parent_record.data_length == length;
        if !parent_ok {
            return Err(iso_error_at(parent_record, IsoProblem::ParentRecord));
        }
        let expected = self_record.xa.map(|xa| xa.file_number).unwrap_or_default();
        for (lba, [found, ..]) in subheaders {
            if found != expected {
                return Err(DiscError::Sector {
                    lba,
                    problem: SectorProblem::FileNumber { found, expected },
                });
            }
        }

        let mut seen_identifiers: Vec<&[u8]> = Vec::new();
        let mut seen_paths: BTreeMap<Vec<u8>, bool> = BTreeMap::new();
        let mut entries = Vec::with_capacity(children.len());
        for child in children {
            if child.identifier == [0] || child.identifier == [1] {
                return Err(iso_error_at(child, IsoProblem::ReservedIdentifier));
            }
            if seen_identifiers.contains(&child.identifier.as_slice()) {
                return Err(iso_error_at(child, IsoProblem::DuplicateIdentifier));
            }
            seen_identifiers.push(&child.identifier);
            let name = iso::normalized_name(&child.identifier, child.is_directory)
                .ok_or_else(|| iso_error_at(child, IsoProblem::UnsupportedIdentifier))?;
            if let Some(&other_is_directory) = seen_paths.get(&name)
                && (child.is_directory || other_is_directory)
            {
                return Err(iso_error_at(child, IsoProblem::AmbiguousPath));
            }
            seen_paths.insert(name, child.is_directory);
            iso::check_extent_bounds(child, self.sector_count, self.volume_space_size)?;
            let xa = child.xa.unwrap_or(iso::Xa {
                attributes: 0,
                file_number: 0,
            });
            entries.push(FileRecord {
                identifier: child.identifier.clone(),
                is_directory: child.is_directory,
                extent_lba: child.extent,
                data_length: child.data_length,
                xa_attributes: xa.attributes,
                xa_file_number: xa.file_number,
                record_location: child.location,
            });
        }
        Ok(entries)
    }
}

fn iso_error_at(record: &DirRecord, problem: IsoProblem) -> DiscError {
    DiscError::Iso {
        location: record.location,
        problem,
    }
}

/// A file record the reader can read: not a directory, CD-XA Mode 2 without Form 2, interleave,
/// CD-DA or directory attributes.
fn check_plain_file(record: &FileRecord) -> Result<(), DiscError> {
    if record.is_directory {
        return Err(DiscError::NotAFile {
            identifier: record.identifier.clone(),
        });
    }
    let unsupported =
        iso::XA_ATTR_FORM2 | iso::XA_ATTR_INTERLEAVED | iso::XA_ATTR_CDDA | iso::XA_ATTR_DIRECTORY;
    let attributes = record.xa_attributes;
    if attributes & unsupported != 0 || attributes & iso::XA_ATTR_MODE2 == 0 {
        return Err(DiscError::UnsupportedFileAttributes {
            identifier: record.identifier.clone(),
            attributes,
        });
    }
    Ok(())
}

/// `POTTER.DIR;1` and `POTTER.DAT;1` of an opened image, located through its root directory.
#[derive(Debug)]
pub struct PotterArchiveFiles<R> {
    disc: Disc<R>,
    index: FileRecord,
    data: FileRecord,
}

impl PotterArchiveFiles<File> {
    /// Opens the image from its CUE sheet ([`Disc::open`]) and locates the two archive files.
    pub fn open(cue_path: impl AsRef<Path>) -> Result<Self, DiscError> {
        Self::new(Disc::open(cue_path)?)
    }
}

impl<R: Read + Seek> PotterArchiveFiles<R> {
    /// Locates [`INDEX_IDENTIFIER`] and [`DATA_IDENTIFIER`] in the root directory of `disc`.
    pub fn new(disc: Disc<R>) -> Result<Self, DiscError> {
        let index = disc.root_file(INDEX_IDENTIFIER)?;
        let data = disc.root_file(DATA_IDENTIFIER)?;
        Ok(Self { disc, index, data })
    }

    /// The opened image.
    pub fn disc(&self) -> &Disc<R> {
        &self.disc
    }

    /// The directory record of `POTTER.DIR;1`.
    pub fn index_record(&self) -> &FileRecord {
        &self.index
    }

    /// The directory record of `POTTER.DAT;1`.
    pub fn data_record(&self) -> &FileRecord {
        &self.data
    }

    /// All bytes of `POTTER.DIR`: its directory-record data length.
    pub fn read_index(&mut self) -> Result<Vec<u8>, DiscError> {
        self.disc.read_file(&self.index)
    }

    /// Exactly `len` bytes of `POTTER.DAT` from byte `offset`; see [`Disc::read_file_range`].
    pub fn read_data(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, DiscError> {
        self.disc.read_file_range(&self.data, offset, len)
    }
}
