//! Hand-built CUE/BIN fixtures: one valid image that is read from its CUE sheet through the ISO
//! structures to `POTTER.DIR` and `POTTER.DAT`, and one mutation for each check of the reader.
//!
//! The fixture encodes its sectors with its own bit-by-bit EDC, independent of the crate's
//! table-driven one.

use std::fs;
use std::io::Cursor;
use std::path::PathBuf;

use hp2_potter_disc::{
    CueError, DATA_IDENTIFIER, Disc, DiscError, INDEX_IDENTIFIER, IsoLocation, IsoProblem,
    PotterArchiveFiles, SectorProblem,
};

const RAW: usize = 2352;
const BLOCK: usize = 2048;
const PVD_LBA: u32 = 16;
const TERMINATOR_LBA: u32 = 17;
const ROOT_LBA: u32 = 18;
const DIR_LBA: u32 = 19;
const DAT_LBA: u32 = 20;
const SECTORS: u32 = 23;

const CUE: &[u8] =
    b"FILE \"FIXTURE.BIN\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n";

/// CD-XA attributes of a plain Mode 2 file and of a directory, as on the original disc.
const XA_FILE: u16 = 0x0D55;
const XA_DIRECTORY: u16 = 0x8D55;

type Block = [u8; BLOCK];

/// A change to the valid fixture.
type Mutation = fn(&mut Fixture);

/// The logical content of the fixture; [`Fixture::bin`] encodes it as raw sectors.
#[derive(Clone)]
struct Fixture {
    pvd: Block,
    terminator: Block,
    /// Encoded directory records of the root directory, in stored order.
    root_records: Vec<Vec<u8>>,
    /// Bytes placed right after the last record of the root block.
    root_tail: Vec<u8>,
    dir: Vec<u8>,
    dat: Vec<u8>,
    /// `(lba, subheader)` replacing the default subheader of a sector.
    subheaders: Vec<(u32, [u8; 4])>,
}

fn dir_bytes() -> Vec<u8> {
    // Two 20-byte records; the disc reader does not interpret them.
    let mut bytes = 2_u32.to_le_bytes().to_vec();
    for (name, offset) in [
        (&b"A.IMG\0\0\0\0\0\0\0"[..], 0_u32),
        (b"B.IMG\0\0\0\0\0\0\0", 2048),
    ] {
        bytes.extend_from_slice(name);
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        bytes.extend_from_slice(&offset.to_le_bytes());
    }
    bytes
}

fn dat_bytes() -> Vec<u8> {
    // 5000 bytes: two whole sectors and 904 bytes of a third.
    (0..5000_u32).map(|i| (i * 7 + 3) as u8).collect()
}

/// One directory record. `xa` is `(attributes, file number)`; `None` leaves the system use empty.
fn record(
    identifier: &[u8],
    extent: u32,
    length: u32,
    flags: u8,
    xa: Option<(u16, u8)>,
) -> Vec<u8> {
    let padding = usize::from(identifier.len().is_multiple_of(2));
    let system_use = if xa.is_some() { 14 } else { 0 };
    let len = 33 + identifier.len() + padding + system_use;
    let mut r = vec![0; len];
    r[0] = len as u8;
    r[2..6].copy_from_slice(&extent.to_le_bytes());
    r[6..10].copy_from_slice(&extent.to_be_bytes());
    r[10..14].copy_from_slice(&length.to_le_bytes());
    r[14..18].copy_from_slice(&length.to_be_bytes());
    r[18..25].copy_from_slice(&[99, 12, 31, 23, 59, 0, 0]);
    r[25] = flags;
    r[28..30].copy_from_slice(&1_u16.to_le_bytes());
    r[30..32].copy_from_slice(&1_u16.to_be_bytes());
    r[32] = identifier.len() as u8;
    r[33..33 + identifier.len()].copy_from_slice(identifier);
    if let Some((attributes, file_number)) = xa {
        let su = 33 + identifier.len() + padding;
        r[su + 4..su + 6].copy_from_slice(&attributes.to_be_bytes());
        r[su + 6..su + 8].copy_from_slice(b"XA");
        r[su + 8] = file_number;
    }
    r
}

fn file_record(identifier: &[u8], extent: u32, length: u32) -> Vec<u8> {
    record(identifier, extent, length, 0, Some((XA_FILE, 0)))
}

/// An empty file record of exactly `len` bytes (even, 54..=254) with a unique identifier
/// `F<nn>Z...Z.X;1` of odd length.
fn filler(n: usize, len: usize) -> Vec<u8> {
    assert!(len.is_multiple_of(2) && (54..=254).contains(&len), "{len}");
    let mut identifier = format!("F{n:02}").into_bytes();
    identifier.resize(len - 47 - 4, b'Z');
    identifier.extend_from_slice(b".X;1");
    let record = file_record(&identifier, DAT_LBA, 0);
    assert_eq!(record.len(), len);
    record
}

fn both_u32(block: &mut [u8], offset: usize, value: u32) {
    block[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    block[offset + 4..offset + 8].copy_from_slice(&value.to_be_bytes());
}

fn both_u16(block: &mut [u8], offset: usize, value: u16) {
    block[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
    block[offset + 2..offset + 4].copy_from_slice(&value.to_be_bytes());
}

impl Fixture {
    fn valid() -> Self {
        let mut pvd = [0; BLOCK];
        pvd[0] = 1;
        pvd[1..6].copy_from_slice(b"CD001");
        pvd[6] = 1;
        both_u32(&mut pvd, 80, SECTORS);
        both_u16(&mut pvd, 120, 1);
        both_u16(&mut pvd, 124, 1);
        both_u16(&mut pvd, 128, 2048);
        both_u32(&mut pvd, 132, 10);
        let root = record(&[0], ROOT_LBA, 2048, 0x02, None);
        pvd[156..156 + root.len()].copy_from_slice(&root);
        pvd[881] = 1;
        pvd[0x400..0x408].copy_from_slice(b"CD-XA001");

        let mut terminator = [0; BLOCK];
        terminator[0] = 255;
        terminator[1..6].copy_from_slice(b"CD001");
        terminator[6] = 1;

        let dir = dir_bytes();
        let dat = dat_bytes();
        Self {
            pvd,
            terminator,
            root_records: vec![
                record(&[0], ROOT_LBA, 2048, 0x02, Some((XA_DIRECTORY, 0))),
                record(&[1], ROOT_LBA, 2048, 0x02, Some((XA_DIRECTORY, 0))),
                // A subdirectory record: listed, never walked (it reuses the root extent).
                record(b"SUB", ROOT_LBA, 2048, 0x02, Some((XA_DIRECTORY, 0))),
                file_record(b"POTTER.DIR;1", DIR_LBA, dir.len() as u32),
                file_record(b"POTTER.DAT;1", DAT_LBA, dat.len() as u32),
            ],
            root_tail: Vec::new(),
            dir,
            dat,
            subheaders: Vec::new(),
        }
    }

    fn root_block(&self) -> Block {
        let mut block = [0; BLOCK];
        let mut at = 0;
        for record in self.root_records.iter().chain([&self.root_tail]) {
            block[at..at + record.len()].copy_from_slice(record);
            at += record.len();
        }
        block
    }

    /// The `(subheader, user data)` of every sector.
    fn blocks(&self) -> Vec<([u8; 4], Block)> {
        let mut blocks = vec![([0, 0, 0x08, 0], [0; BLOCK]); SECTORS as usize];
        blocks[PVD_LBA as usize].1 = self.pvd;
        blocks[TERMINATOR_LBA as usize] = ([0, 0, 0x89, 0], self.terminator);
        blocks[ROOT_LBA as usize] = ([0, 0, 0x89, 0], self.root_block());
        for (first, data) in [(DIR_LBA, &self.dir), (DAT_LBA, &self.dat)] {
            for (i, chunk) in data.chunks(BLOCK).enumerate() {
                let entry = &mut blocks[first as usize + i];
                entry.1[..chunk.len()].copy_from_slice(chunk);
                if (i + 1) * BLOCK >= data.len() {
                    entry.0 = [0, 0, 0x89, 0];
                }
            }
        }
        for &(lba, subheader) in &self.subheaders {
            blocks[lba as usize].0 = subheader;
        }
        blocks
    }

    fn bin(&self) -> Vec<u8> {
        let mut bin = Vec::with_capacity(SECTORS as usize * RAW);
        for (lba, (subheader, data)) in self.blocks().iter().enumerate() {
            bin.extend_from_slice(&encode_sector(lba as u32, *subheader, data));
        }
        bin
    }
}

fn bcd(value: u32) -> u8 {
    ((value / 10) * 16 + value % 10) as u8
}

/// Bit-by-bit CD-ROM EDC: reflected CRC-32, polynomial 0xD8018001, initial value 0.
fn edc(data: &[u8]) -> u32 {
    let mut edc = 0_u32;
    for &byte in data {
        edc ^= u32::from(byte);
        for _ in 0..8 {
            edc = if edc & 1 != 0 {
                (edc >> 1) ^ 0xD801_8001
            } else {
                edc >> 1
            };
        }
    }
    edc
}

/// A raw Mode 2 Form 1 sector of `lba`: sync, BCD header of LBA + 150, mode 2, subheader twice,
/// user data, EDC; the ECC bytes stay zero (the reader does not check them).
fn encode_sector(lba: u32, subheader: [u8; 4], data: &Block) -> [u8; RAW] {
    let mut raw = [0; RAW];
    raw[1..11].fill(0xFF);
    let absolute = lba + 150;
    raw[12] = bcd(absolute / 4500);
    raw[13] = bcd(absolute % 4500 / 75);
    raw[14] = bcd(absolute % 75);
    raw[15] = 2;
    raw[16..20].copy_from_slice(&subheader);
    raw[20..24].copy_from_slice(&subheader);
    raw[24..24 + BLOCK].copy_from_slice(data);
    let edc = edc(&raw[16..0x818]);
    raw[0x818..0x81C].copy_from_slice(&edc.to_le_bytes());
    raw
}

fn open(bin: Vec<u8>) -> Result<Disc<Cursor<Vec<u8>>>, DiscError> {
    let len = bin.len() as u64;
    Disc::from_parts(CUE, Cursor::new(bin), len)
}

fn open_files(bin: Vec<u8>) -> Result<PotterArchiveFiles<Cursor<Vec<u8>>>, DiscError> {
    PotterArchiveFiles::new(open(bin)?)
}

/// Offset of byte `offset` of raw sector `lba` in the BIN.
fn at(lba: u32, offset: usize) -> usize {
    lba as usize * RAW + offset
}

/// A fresh directory under the Cargo test temp directory.
fn temp_dir(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("hp2-potter-disc-synthetic")
        .join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn sector_problem(result: Result<impl std::fmt::Debug, DiscError>) -> (u32, SectorProblem) {
    match result {
        Err(DiscError::Sector { lba, problem }) => (lba, problem),
        other => panic!("expected a sector error, got {other:?}"),
    }
}

fn iso_problem(result: Result<impl std::fmt::Debug, DiscError>) -> (IsoLocation, IsoProblem) {
    match result {
        Err(DiscError::Iso { location, problem }) => (location, problem),
        other => panic!("expected an ISO error, got {other:?}"),
    }
}

fn root_location(offset: usize) -> IsoLocation {
    IsoLocation {
        lba: ROOT_LBA,
        offset,
    }
}

/// Block offset of root record `index` in the valid fixture.
fn record_offset(fixture: &Fixture, index: usize) -> usize {
    fixture.root_records[..index].iter().map(Vec::len).sum()
}

#[test]
fn valid_image_reads_from_cue_through_iso_to_dir_and_dat() {
    let fixture = Fixture::valid();
    let dir = temp_dir("valid");
    fs::write(dir.join("FIXTURE.CUE"), CUE).unwrap();
    fs::write(dir.join("FIXTURE.BIN"), fixture.bin()).unwrap();

    let mut files = PotterArchiveFiles::open(dir.join("FIXTURE.CUE")).unwrap();
    let disc = files.disc();
    assert_eq!(disc.bin_name(), "FIXTURE.BIN");
    assert_eq!(disc.bin_len(), u64::from(SECTORS) * RAW as u64);
    assert_eq!(disc.sector_count(), SECTORS);
    assert_eq!(disc.volume_space_size(), SECTORS);
    let identifiers: Vec<&[u8]> = disc.root_entries().iter().map(|r| r.identifier()).collect();
    assert_eq!(identifiers, [&b"SUB"[..], b"POTTER.DIR;1", b"POTTER.DAT;1"]);
    assert!(disc.root_entries()[0].is_directory());

    let index = files.index_record().clone();
    assert_eq!(index.identifier(), INDEX_IDENTIFIER);
    assert_eq!((index.extent_lba(), index.data_length()), (DIR_LBA, 44));
    assert_eq!(
        (index.xa_attributes(), index.xa_file_number()),
        (XA_FILE, 0)
    );
    assert_eq!(
        index.record_location(),
        root_location(record_offset(&fixture, 3))
    );
    assert_eq!(files.data_record().identifier(), DATA_IDENTIFIER);
    assert_eq!(files.data_record().extent_lba(), DAT_LBA);

    assert_eq!(files.read_index().unwrap(), fixture.dir);
    let dat = &fixture.dat;
    assert_eq!(&files.read_data(0, 5000).unwrap(), dat);
    // Inside one sector, across one boundary, across two boundaries, the partial last sector.
    for (offset, len) in [
        (5, 10),
        (2040, 16),
        (100, 4500),
        (4096, 904),
        (4999, 1),
        (5000, 0),
    ] {
        let bytes = files.read_data(offset, len).unwrap();
        assert_eq!(
            bytes,
            dat[offset as usize..offset as usize + len],
            "{offset}+{len}"
        );
    }
}

#[test]
fn accepted_cue_spellings_parse() {
    let fixture = Fixture::valid();
    for cue in [
        &b"FILE \"FIXTURE.BIN\" BINARY\nTRACK 01 MODE2/2352\nINDEX 01 00:00:00"[..],
        b"FILE \"FIXTURE.BIN\" BINARY\rTRACK 01 MODE2/2352\r\tINDEX 01 00:00:00\r",
        b"\r\n  \r\nFILE \"FIXTURE BIN\" BINARY\r\n\t TRACK 01 MODE2/2352\r\n\r\nINDEX 01 00:00:00\r\n",
    ] {
        let bin = fixture.bin();
        let len = bin.len() as u64;
        assert!(Disc::from_parts(cue, Cursor::new(bin), len).is_ok());
    }
}

#[test]
fn malformed_cue_sheets_are_rejected() {
    let file = "FILE \"X.BIN\" BINARY\r\n";
    let track = "  TRACK 01 MODE2/2352\r\n";
    let index = "    INDEX 01 00:00:00\r\n";
    let cases: Vec<(String, CueError)> = vec![
        (
            format!("{file}{track}{index}\u{e9}"),
            CueError::NotAscii { offset: 67 },
        ),
        (
            format!("REM COMMENT\r\n{file}{track}{index}"),
            CueError::UnsupportedLine { line: 1 },
        ),
        (
            format!("{file}{track}{index}  FLAGS DCP\r\n"),
            CueError::UnsupportedLine { line: 4 },
        ),
        (
            format!("FILE \"X.BIN\" WAVE\r\n{track}{index}"),
            CueError::UnsupportedLine { line: 1 },
        ),
        (
            format!("FILE \"\" BINARY\r\n{track}{index}"),
            CueError::UnsupportedLine { line: 1 },
        ),
        (
            format!("{file}  track 01 mode2/2352\r\n{index}"),
            CueError::UnsupportedLine { line: 2 },
        ),
        (
            format!("{file}  TRACK 01 MODE2/2352 \r\n{index}"),
            CueError::UnsupportedLine { line: 2 },
        ),
        (
            format!("{file}  TRACK 1 MODE2/2352\r\n{index}"),
            CueError::UnsupportedLine { line: 2 },
        ),
        (
            format!("{file}{track}    INDEX 01 0:00:00\r\n"),
            CueError::UnsupportedLine { line: 3 },
        ),
        (
            format!("{track}{file}{index}"),
            CueError::TrackBeforeFile { line: 1 },
        ),
        (
            format!("{file}{index}{track}"),
            CueError::IndexBeforeTrack { line: 2 },
        ),
        (
            format!("{file}{track}    INDEX 01 00:60:00\r\n"),
            CueError::InvalidMsf { line: 3 },
        ),
        (
            format!("{file}{track}    INDEX 01 00:00:75\r\n"),
            CueError::InvalidMsf { line: 3 },
        ),
        (String::new(), CueError::FileCount { found: 0 }),
        (
            format!("{file}{file}{track}{index}"),
            CueError::FileCount { found: 2 },
        ),
        (
            format!("FILE \"../X.BIN\" BINARY\r\n{track}{index}"),
            CueError::FileName { line: 1 },
        ),
        (
            format!("FILE \"A\\X.BIN\" BINARY\r\n{track}{index}"),
            CueError::FileName { line: 1 },
        ),
        (
            format!("FILE \"..\" BINARY\r\n{track}{index}"),
            CueError::FileName { line: 1 },
        ),
        (
            format!("FILE \"X\0.BIN\" BINARY\r\n{track}{index}"),
            CueError::FileName { line: 1 },
        ),
        (file.to_owned(), CueError::TrackCount { found: 0 }),
        (
            format!("{file}{track}{index}{track}{index}"),
            CueError::TrackCount { found: 2 },
        ),
        (
            format!("{file}  TRACK 01 MODE1/2352\r\n{index}"),
            CueError::UnsupportedTrack { line: 2 },
        ),
        (
            format!("{file}  TRACK 02 MODE2/2352\r\n{index}"),
            CueError::UnsupportedTrack { line: 2 },
        ),
        (
            format!("{file}  TRACK 01 AUDIO\r\n{index}"),
            CueError::UnsupportedTrack { line: 2 },
        ),
        (format!("{file}{track}"), CueError::IndexCount { found: 0 }),
        (
            format!("{file}{track}    INDEX 00 00:00:00\r\n{index}"),
            CueError::IndexCount { found: 2 },
        ),
        (
            format!("{file}{track}    INDEX 00 00:00:00\r\n"),
            CueError::UnsupportedIndex { line: 3 },
        ),
        (
            format!("{file}{track}    INDEX 01 00:02:00\r\n"),
            CueError::UnsupportedIndex { line: 3 },
        ),
    ];
    let bin = Fixture::valid().bin();
    for (cue, expected) in cases {
        let result = Disc::from_parts(cue.as_bytes(), Cursor::new(bin.clone()), bin.len() as u64);
        match result {
            Err(DiscError::Cue(error)) => assert_eq!(error, expected, "{cue:?}"),
            other => panic!("{cue:?}: expected {expected:?}, got {other:?}"),
        }
    }
}

#[test]
fn bin_must_exist_be_a_file_and_hold_whole_sectors() {
    let dir = temp_dir("bin-files");
    fs::write(dir.join("FIXTURE.CUE"), CUE).unwrap();
    let error = Disc::open(dir.join("FIXTURE.CUE")).unwrap_err();
    assert!(
        matches!(&error, DiscError::Io { what: "open the BIN", path, .. }
        if path.ends_with("FIXTURE.BIN"))
    );
    assert!(error.to_string().contains("FIXTURE.BIN"), "{error}");

    fs::create_dir(dir.join("FIXTURE.BIN")).unwrap();
    let error = Disc::open(dir.join("FIXTURE.CUE")).unwrap_err();
    // Windows refuses to open a directory as a file, so there the open itself fails.
    assert!(
        matches!(error, DiscError::BinNotAFile { .. })
            || (cfg!(windows)
                && matches!(
                    &error,
                    DiscError::Io {
                        what: "open the BIN",
                        ..
                    }
                )),
        "{error}"
    );

    let missing_cue = Disc::open(dir.join("MISSING.CUE")).unwrap_err();
    assert!(matches!(
        missing_cue,
        DiscError::Io {
            what: "read the CUE sheet",
            ..
        }
    ));

    let mut bin = Fixture::valid().bin();
    bin.truncate(bin.len() - 1);
    assert!(matches!(open(bin), Err(DiscError::BinSize { size }) if size == 23 * 2352 - 1));
    assert!(matches!(
        open(Vec::new()),
        Err(DiscError::Sector {
            lba: 16,
            problem: SectorProblem::OutsideBin { sector_count: 0 }
        })
    ));
    let huge = (u64::from(u32::MAX) + 1) * 2352;
    let result = Disc::from_parts(CUE, Cursor::new(Vec::new()), huge);
    assert!(matches!(result, Err(DiscError::BinSize { size }) if size == huge));
}

#[test]
fn short_raw_sector_is_an_error() {
    // The declared BIN length promises 23 sectors, the data ends 100 bytes early.
    let mut bin = Fixture::valid().bin();
    let declared = bin.len() as u64;
    bin.truncate(bin.len() - 100);
    let disc = Disc::from_parts(CUE, Cursor::new(bin), declared).unwrap();
    let mut files = PotterArchiveFiles::new(disc).unwrap();
    assert_eq!(files.read_data(0, 4096).unwrap().len(), 4096);
    let (lba, problem) = sector_problem(files.read_data(0, 5000));
    assert_eq!(lba, 22);
    assert!(matches!(problem, SectorProblem::ShortRead));
}

#[test]
fn raw_sector_checks_fail_with_the_sector_lba() {
    let valid = Fixture::valid().bin();
    let mutate = |offset: usize, value: u8| {
        let mut bin = valid.clone();
        bin[offset] = value;
        bin
    };

    // PVD sector: sync, header MSF, mode, subheader copy.
    let (lba, problem) = sector_problem(open(mutate(at(16, 5), 0xFE)));
    assert_eq!((lba, matches!(problem, SectorProblem::Sync)), (16, true));
    let (lba, problem) = sector_problem(open(mutate(at(16, 14), 0x15)));
    assert_eq!(lba, 16);
    assert!(matches!(
        problem,
        SectorProblem::HeaderMsf {
            found: [0x00, 0x02, 0x15],
            expected: Some([0x00, 0x02, 0x16])
        }
    ));
    let (lba, problem) = sector_problem(open(mutate(at(16, 15), 1)));
    assert_eq!(lba, 16);
    assert!(matches!(problem, SectorProblem::Mode { found: 1 }));
    let (lba, problem) = sector_problem(open(mutate(at(17, 0x15), 1)));
    assert_eq!(lba, 17);
    assert!(matches!(
        problem,
        SectorProblem::SubheaderCopy {
            subheader: [0, 0, 0x89, 0],
            copy: [0, 1, 0x89, 0]
        }
    ));

    // DAT sector 21: one user data byte changed after the EDC was computed.
    let mut files = open_files(mutate(at(21, 24 + 100), 0xAA)).unwrap();
    let (lba, problem) = sector_problem(files.read_data(2048, 10));
    assert_eq!(lba, 21);
    assert!(matches!(problem, SectorProblem::Edc { stored, computed } if stored != computed));
    // Sector 20 is still fine: only sectors a range touches are read.
    assert!(files.read_data(0, 2048).is_ok());
    // The EDC covers the subheader too.
    let mut files = open_files(mutate(at(20, 0x13), 0x01)).unwrap();
    let mut bin = mutate(at(20, 0x13), 0x01);
    bin[at(20, 0x17)] = 0x01;
    let (lba, problem) = sector_problem(files.read_data(0, 1));
    assert!(matches!(
        (lba, problem),
        (20, SectorProblem::SubheaderCopy { .. })
    ));
    let mut files = open_files(bin).unwrap();
    let (lba, problem) = sector_problem(files.read_data(0, 1));
    assert!(matches!((lba, problem), (20, SectorProblem::Edc { .. })));
}

#[test]
fn form2_and_foreign_file_numbers_are_rejected() {
    // Re-encoded with valid EDC, so only the subheader content is wrong.
    let mut fixture = Fixture::valid();
    fixture.subheaders = vec![(21, [0, 0, 0x28, 0])];
    let mut files = open_files(fixture.bin()).unwrap();
    let (lba, problem) = sector_problem(files.read_data(4000, 10));
    assert_eq!(lba, 21);
    assert!(matches!(problem, SectorProblem::NotForm1 { submode: 0x28 }));

    fixture.subheaders = vec![(22, [1, 0, 0x89, 0])];
    let mut files = open_files(fixture.bin()).unwrap();
    assert!(files.read_data(0, 4096).is_ok());
    let (lba, problem) = sector_problem(files.read_data(4096, 1));
    assert_eq!(lba, 22);
    assert!(matches!(
        problem,
        SectorProblem::FileNumber {
            found: 1,
            expected: 0
        }
    ));

    fixture.subheaders = vec![(19, [2, 0, 0x89, 0])];
    let mut files = open_files(fixture.bin()).unwrap();
    let (lba, problem) = sector_problem(files.read_index());
    assert!(matches!(
        (lba, problem),
        (
            19,
            SectorProblem::FileNumber {
                found: 2,
                expected: 0
            }
        )
    ));

    // The root directory sectors must carry the file number of the self record.
    fixture.subheaders = vec![(ROOT_LBA, [3, 0, 0x89, 0])];
    let (lba, problem) = sector_problem(open(fixture.bin()));
    assert!(matches!(
        (lba, problem),
        (
            ROOT_LBA,
            SectorProblem::FileNumber {
                found: 3,
                expected: 0
            }
        )
    ));
}

#[test]
fn volume_descriptor_contradictions_are_rejected() {
    let pvd = |offset| IsoLocation {
        lba: PVD_LBA,
        offset,
    };
    let cases: Vec<(Mutation, IsoLocation, IsoProblem)> = vec![
        (
            |f: &mut Fixture| f.pvd[1..6].copy_from_slice(b"CD002"),
            pvd(0),
            IsoProblem::StandardIdentifier { found: *b"CD002" },
        ),
        (
            |f: &mut Fixture| f.pvd[6] = 2,
            pvd(0),
            IsoProblem::DescriptorVersion { found: 2 },
        ),
        (
            |f: &mut Fixture| f.pvd[0] = 2,
            pvd(0),
            IsoProblem::NotPrimary { found: 2 },
        ),
        (
            |f: &mut Fixture| f.terminator[0] = 2,
            IsoLocation {
                lba: TERMINATOR_LBA,
                offset: 0,
            },
            IsoProblem::UnsupportedDescriptorType { found: 2 },
        ),
        (
            |f: &mut Fixture| f.terminator[1] = b'X',
            IsoLocation {
                lba: TERMINATOR_LBA,
                offset: 0,
            },
            IsoProblem::StandardIdentifier { found: *b"XD001" },
        ),
        (
            |f: &mut Fixture| f.pvd[87] = 0x18,
            pvd(80),
            IsoProblem::BothEndian {
                field: "volume space size",
                little: 23,
                big: 24,
            },
        ),
        (
            |f: &mut Fixture| f.pvd[123] = 2,
            pvd(120),
            IsoProblem::BothEndian {
                field: "volume set size",
                little: 1,
                big: 2,
            },
        ),
        (
            |f: &mut Fixture| both_u16(&mut f.pvd, 120, 2),
            pvd(120),
            IsoProblem::MultiVolume {
                set_size: 2,
                sequence: 1,
            },
        ),
        (
            |f: &mut Fixture| both_u16(&mut f.pvd, 124, 3),
            pvd(120),
            IsoProblem::MultiVolume {
                set_size: 1,
                sequence: 3,
            },
        ),
        (
            |f: &mut Fixture| both_u16(&mut f.pvd, 128, 512),
            pvd(128),
            IsoProblem::LogicalBlockSize { found: 512 },
        ),
        (
            |f: &mut Fixture| f.pvd[139] = 11,
            pvd(132),
            IsoProblem::BothEndian {
                field: "path table size",
                little: 10,
                big: 11,
            },
        ),
        (
            |f: &mut Fixture| f.pvd[881] = 2,
            pvd(881),
            IsoProblem::FileStructureVersion { found: 2 },
        ),
        (
            |f: &mut Fixture| f.pvd[0x405] = b'2',
            pvd(0x400),
            IsoProblem::CdXaSignature,
        ),
        (
            |f: &mut Fixture| f.pvd[156 + 33] = 1,
            pvd(156),
            IsoProblem::RootRecord,
        ),
        (
            |f: &mut Fixture| f.pvd[156 + 25] = 0,
            pvd(156),
            IsoProblem::RootRecord,
        ),
        (
            |f: &mut Fixture| f.pvd[156] = 36,
            pvd(156),
            IsoProblem::UnexpectedSystemUse,
        ),
        (
            |f: &mut Fixture| f.pvd[156 + 9] = 0x13,
            pvd(156),
            IsoProblem::BothEndian {
                field: "extent LBA",
                little: 18,
                big: 19,
            },
        ),
        (
            |f: &mut Fixture| both_u32(&mut f.pvd, 156 + 10, 1000),
            IsoLocation {
                lba: PVD_LBA,
                offset: 156,
            },
            IsoProblem::DirectoryLength { length: 1000 },
        ),
        (
            |f: &mut Fixture| both_u32(&mut f.pvd, 156 + 2, 22),
            pvd(156),
            IsoProblem::SelfRecord,
        ),
        (
            |f: &mut Fixture| both_u32(&mut f.pvd, 156 + 2, 23),
            pvd(156),
            IsoProblem::ExtentOutsideBin {
                extent: 23,
                sectors: 1,
                sector_count: 23,
            },
        ),
        (
            |f: &mut Fixture| both_u32(&mut f.pvd, 80, 18),
            pvd(156),
            IsoProblem::ExtentOutsideVolume {
                extent: 18,
                sectors: 1,
                volume_space_size: 18,
            },
        ),
    ];
    for (mutate, location, problem) in cases {
        let mut fixture = Fixture::valid();
        mutate(&mut fixture);
        let result = open(fixture.bin());
        if problem == IsoProblem::SelfRecord {
            // The root record now points at sector 22 (a DAT sector): its bytes do not parse as
            // the root directory; any ISO error there is acceptable.
            assert!(
                matches!(
                    result,
                    Err(DiscError::Iso { .. }) | Err(DiscError::Sector { .. })
                ),
                "{result:?}"
            );
            continue;
        }
        assert_eq!(
            iso_problem(result),
            (location, problem.clone()),
            "{problem:?}"
        );
    }
}

#[test]
fn directory_record_contradictions_are_rejected() {
    let valid = Fixture::valid();
    let dir_at = record_offset(&valid, 3);
    let dat_at = record_offset(&valid, 4);
    // Each case changes root record 3 (POTTER.DIR;1) unless the closure does more.
    let cases: Vec<(Mutation, usize, IsoProblem)> = vec![
        (
            |f: &mut Fixture| f.root_records[3][0] = 20,
            0,
            IsoProblem::RecordLength { length: 20 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][1] = 1,
            0,
            IsoProblem::ExtendedAttributeRecord { length: 1 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][5] = 1,
            0,
            IsoProblem::BothEndian {
                field: "extent LBA",
                little: 19 | 1 << 24,
                big: 19,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3][17] = 45,
            0,
            IsoProblem::BothEndian {
                field: "data length",
                little: 44,
                big: 45,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3][25] = 0x80,
            0,
            IsoProblem::MultiExtent { flags: 0x80 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][25] = 0x04,
            0,
            IsoProblem::UnsupportedFlags { flags: 0x04 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][25] = 0x01 | 0x10,
            0,
            IsoProblem::UnsupportedFlags { flags: 0x11 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][26] = 1,
            0,
            IsoProblem::Interleaved {
                unit_size: 1,
                gap: 0,
            },
        ),
        (
            |f: &mut Fixture| both_u16(&mut f.root_records[3], 28, 2),
            0,
            IsoProblem::VolumeSequence { found: 2 },
        ),
        (
            |f: &mut Fixture| f.root_records[3][32] = 0,
            0,
            IsoProblem::IdentifierLength {
                identifier_len: 0,
                record_len: 60,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3][32] = 40,
            0,
            IsoProblem::IdentifierLength {
                identifier_len: 40,
                record_len: 60,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3][45] = 7,
            0,
            IsoProblem::Padding,
        ),
        (
            |f: &mut Fixture| f.root_records[3][46 + 6] = b'Y',
            0,
            IsoProblem::NotXaSystemUse,
        ),
        (
            |f: &mut Fixture| {
                f.root_records[3][0] = 59;
                f.root_records[3].pop();
            },
            0,
            IsoProblem::NotXaSystemUse,
        ),
        (
            |f: &mut Fixture| f.root_records[3][46 + 4] = 0x8D,
            0,
            IsoProblem::XaDirectoryMismatch {
                flags: 0,
                attributes: 0x8D55,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3][25] = 0x02,
            0,
            IsoProblem::XaDirectoryMismatch {
                flags: 0x02,
                attributes: 0x0D55,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"potter.dir;1", DIR_LBA, 44),
            0,
            IsoProblem::UnsupportedIdentifier,
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"POTTER.DIR;0", DIR_LBA, 44),
            0,
            IsoProblem::UnsupportedIdentifier,
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(&[1], DIR_LBA, 44),
            0,
            IsoProblem::ReservedIdentifier,
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"POTTER.DAT;1", DIR_LBA, 44),
            1,
            IsoProblem::DuplicateIdentifier,
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"SUB.;1", DIR_LBA, 44),
            0,
            IsoProblem::AmbiguousPath,
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"POTTER.DIR;1", 22, 2049),
            0,
            IsoProblem::ExtentOutsideBin {
                extent: 22,
                sectors: 2,
                sector_count: 23,
            },
        ),
        (
            |f: &mut Fixture| f.root_records[3] = file_record(b"POTTER.DIR;1", u32::MAX, 4096),
            0,
            IsoProblem::ExtentOverflow,
        ),
        (
            |f: &mut Fixture| f.root_tail = vec![0, 0, 1],
            2,
            IsoProblem::BytesAfterLastRecord,
        ),
    ];
    for (mutate, which, problem) in cases {
        let mut fixture = valid.clone();
        mutate(&mut fixture);
        let offset = match which {
            0 => dir_at,
            1 => dat_at,
            _ => record_offset(&fixture, fixture.root_records.len()),
        };
        let got = iso_problem(open(fixture.bin()));
        assert_eq!(got, (root_location(offset), problem.clone()), "{problem:?}");
    }

    // A record that starts 48 bytes before the end of the block and claims 60 bytes. Filler
    // records (empty files) lead up to it.
    let mut fixture = valid.clone();
    let mut used: usize = fixture.root_records.iter().map(Vec::len).sum();
    let mut n = 0;
    while used < BLOCK - 48 {
        let len = (BLOCK - 48 - used).min(240);
        fixture.root_records.push(filler(n, len));
        used += len;
        n += 1;
    }
    assert_eq!(used, BLOCK - 48);
    fixture.root_tail = vec![60];
    let got = iso_problem(open(fixture.bin()));
    assert_eq!(
        got,
        (
            root_location(BLOCK - 48),
            IsoProblem::RecordCrossesBlock { length: 60 }
        )
    );

    // A file extent that ends outside the volume space but inside the BIN.
    let mut fixture = valid.clone();
    both_u32(&mut fixture.pvd, 80, 22);
    let got = iso_problem(open(fixture.bin()));
    assert_eq!(
        got,
        (
            root_location(dat_at),
            IsoProblem::ExtentOutsideVolume {
                extent: 20,
                sectors: 3,
                volume_space_size: 22
            }
        )
    );
}

#[test]
fn self_and_parent_records_are_checked() {
    let cases: Vec<(Mutation, usize, IsoProblem)> = vec![
        (
            |f: &mut Fixture| {
                f.root_records.truncate(1);
            },
            0,
            IsoProblem::TooFewRecords,
        ),
        (
            |f: &mut Fixture| f.root_records.swap(0, 1),
            0,
            IsoProblem::SelfRecord,
        ),
        (
            |f: &mut Fixture| {
                f.root_records[0] = record(&[0], ROOT_LBA, 4096, 0x02, Some((XA_DIRECTORY, 0)))
            },
            0,
            IsoProblem::SelfRecord,
        ),
        (
            |f: &mut Fixture| {
                f.root_records[1] = record(&[1], 5, 2048, 0x02, Some((XA_DIRECTORY, 0)))
            },
            48,
            IsoProblem::ParentRecord,
        ),
        (
            |f: &mut Fixture| {
                f.root_records[1] = record(&[1], ROOT_LBA, 2048, 0, Some((XA_FILE, 0)))
            },
            48,
            IsoProblem::ParentRecord,
        ),
    ];
    for (mutate, offset, problem) in cases {
        let mut fixture = Fixture::valid();
        mutate(&mut fixture);
        let location = if problem == IsoProblem::TooFewRecords {
            IsoLocation {
                lba: PVD_LBA,
                offset: 156,
            }
        } else {
            root_location(offset)
        };
        assert_eq!(
            iso_problem(open(fixture.bin())),
            (location, problem.clone()),
            "{problem:?}"
        );
    }
}

#[test]
fn archive_files_must_be_plain_form1_root_files() {
    let mut fixture = Fixture::valid();
    fixture.root_records.pop();
    assert!(
        matches!(open_files(fixture.bin()), Err(DiscError::FileNotFound { identifier }) if identifier == DATA_IDENTIFIER)
    );

    for attributes in [0x1D55_u16, 0x2D55, 0x4D55, 0x0555] {
        let mut fixture = Fixture::valid();
        fixture.root_records[4] = record(b"POTTER.DAT;1", DAT_LBA, 5000, 0, Some((attributes, 0)));
        let result = open_files(fixture.bin());
        assert!(
            matches!(result, Err(DiscError::UnsupportedFileAttributes { attributes: a, .. }) if a == attributes),
            "{attributes:04X}"
        );
    }

    let disc = open(Fixture::valid().bin()).unwrap();
    assert!(matches!(
        disc.root_file(b"SUB"),
        Err(DiscError::NotAFile { .. })
    ));
    assert!(matches!(
        disc.root_file(b"POTTER.DIR"),
        Err(DiscError::FileNotFound { .. })
    ));
    // The same checks guard direct reads with a record of the directory listing.
    let mut disc = disc;
    let sub = disc.root_entries()[0].clone();
    assert!(matches!(
        disc.read_file(&sub),
        Err(DiscError::NotAFile { .. })
    ));
}

#[test]
fn range_reads_stay_inside_the_logical_file() {
    let mut files = open_files(Fixture::valid().bin()).unwrap();
    assert_eq!(files.read_data(4990, 10).unwrap().len(), 10);
    assert_eq!(files.read_data(5000, 0).unwrap(), Vec::<u8>::new());
    assert!(matches!(
        files.read_data(4991, 10),
        Err(DiscError::RangeOutsideFile {
            offset: 4991,
            len: 10,
            data_length: 5000,
            ..
        })
    ));
    assert!(matches!(
        files.read_data(5001, 0),
        Err(DiscError::RangeOutsideFile { .. })
    ));
    // The bytes after the logical end in the last sector are not reachable.
    assert!(matches!(
        files.read_data(5000, 1),
        Err(DiscError::RangeOutsideFile { .. })
    ));
    assert!(matches!(
        files.read_data(u64::MAX, 1),
        Err(DiscError::RangeOverflow {
            offset: u64::MAX,
            len: 1
        })
    ));
    assert!(matches!(
        files.read_data(1, usize::MAX),
        Err(DiscError::RangeOverflow { .. }) | Err(DiscError::RangeOutsideFile { .. })
    ));
    // POTTER.DIR has its own length: 44 bytes in one sector.
    assert_eq!(files.read_index().unwrap().len(), 44);
}

#[test]
fn errors_name_their_place() {
    let mut bin = Fixture::valid().bin();
    bin[at(16, 5)] = 0xFE;
    let message = open(bin).unwrap_err().to_string();
    assert!(
        message.contains("LBA 16") && message.contains("0x9300") && message.contains("sync"),
        "{message}"
    );

    let mut fixture = Fixture::valid();
    fixture.root_records[3][25] = 0x80;
    let message = open(fixture.bin()).unwrap_err().to_string();
    assert!(
        message.contains("LBA 18")
            && message.contains("block offset 0x0")
            && message.contains("multi-extent"),
        "{message}"
    );

    let mut files = open_files(Fixture::valid().bin()).unwrap();
    let message = files.read_data(4991, 10).unwrap_err().to_string();
    assert!(
        message.contains("'POTTER.DAT;1'") && message.contains("5000"),
        "{message}"
    );

    let message = Disc::from_parts(b"FILE \"X\" WAVE", Cursor::new(Vec::new()), 0)
        .unwrap_err()
        .to_string();
    assert_eq!(
        message,
        "CUE sheet: line 1: unsupported directive or syntax"
    );
}

#[test]
fn raw_form1_read_preserves_header_and_payload_and_reuses_all_sector_checks() {
    let bin = Fixture::valid().bin();
    let mut disc = open(bin.clone()).unwrap();
    let raw = disc.read_raw_form1_sector(DAT_LBA).unwrap();
    assert_eq!(raw.as_slice(), &bin[at(DAT_LBA, 0)..at(DAT_LBA, RAW)]);
    assert_eq!(&raw[24..24 + BLOCK], &dat_bytes()[..BLOCK]);
    assert!(matches!(
        disc.read_raw_form1_sector(SECTORS),
        Err(DiscError::Sector {
            problem: SectorProblem::OutsideBin { .. },
            ..
        })
    ));
    for offset in [1, 12, 15, 20, 24, 0x818] {
        let mut malformed = bin.clone();
        malformed[at(DAT_LBA, offset)] ^= 1;
        let mut disc = open(malformed).unwrap();
        assert!(
            matches!(
                disc.read_raw_form1_sector(DAT_LBA),
                Err(DiscError::Sector { lba: DAT_LBA, .. })
            ),
            "offset {offset:X}"
        );
    }
    let mut fixture = Fixture::valid();
    fixture.subheaders.push((DAT_LBA, [0, 0, 0x28, 0]));
    let mut disc = open(fixture.bin()).unwrap();
    assert!(matches!(
        disc.read_raw_form1_sector(DAT_LBA),
        Err(DiscError::Sector {
            problem: SectorProblem::NotForm1 { .. },
            ..
        })
    ));
}
