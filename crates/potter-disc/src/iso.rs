//! The ISO 9660 / CD-XA structures the reader uses: volume descriptors from LBA 16, the Primary
//! Volume Descriptor and the directory records of the root directory.
//!
//! Field offsets and checks repeat the accepted task-001 reader `tools/inspect_psx_disc.py`
//! (`read_volume_descriptors`, `parse_pvd`, `parse_directory_record`, `parse_directory_extent`,
//! `decode_identifier`, `check_extent_bounds`), whose sources are libcdio 2.4.0 `iso9660.h`
//! (`struct iso9660_pvd_s`, `struct iso9660_dir_s`, `iso_flag_enum_s`), `xa.h`
//! (`struct iso9660_xa_s`) and PSX-SPX "CDROM ISO Volume Descriptors" / "Format of a Directory
//! Record". Path tables are not read: the reader only needs the root directory, which the PVD
//! root record locates.

use crate::error::{IsoLocation, IsoProblem};
use crate::sector::FORM1_DATA_SIZE;

/// One ISO 9660 logical block.
pub(crate) type Block = [u8; FORM1_DATA_SIZE];

/// LBA of the Primary Volume Descriptor.
pub(crate) const PVD_LBA: u32 = 16;
/// LBA of the volume descriptor set terminator.
pub(crate) const TERMINATOR_LBA: u32 = 17;

const DESCRIPTOR_TYPE_PRIMARY: u8 = 1;
const DESCRIPTOR_TYPE_TERMINATOR: u8 = 255;
const STANDARD_IDENTIFIER: &[u8; 5] = b"CD001";
const PVD_VOLUME_SPACE_SIZE: usize = 80;
const PVD_VOLUME_SET_SIZE: usize = 120;
const PVD_VOLUME_SEQUENCE: usize = 124;
const PVD_LOGICAL_BLOCK_SIZE: usize = 128;
const PVD_PATH_TABLE_SIZE: usize = 132;
const PVD_ROOT_RECORD: usize = 156;
const PVD_FILE_STRUCTURE_VERSION: usize = 881;
const PVD_CD_XA_SIGNATURE: usize = 0x400;
const CD_XA_SIGNATURE: &[u8; 8] = b"CD-XA001";
const LOGICAL_BLOCK_SIZE: u32 = 2048;

const MIN_RECORD_LEN: u8 = 34;
const ROOT_RECORD_LEN: u8 = 34;
const FLAG_DIRECTORY: u8 = 0x02;
const FLAG_MULTI_EXTENT: u8 = 0x80;
/// Associated file, record, protection and the two reserved bits.
const FLAGS_UNSUPPORTED: u8 = 0x04 | 0x08 | 0x10 | 0x20 | 0x40;
const XA_SYSTEM_USE_LEN: usize = 14;

/// CD-XA attribute: Mode 2.
pub(crate) const XA_ATTR_MODE2: u16 = 0x0800;
/// CD-XA attribute: Mode 2 Form 2.
pub(crate) const XA_ATTR_FORM2: u16 = 0x1000;
/// CD-XA attribute: interleaved.
pub(crate) const XA_ATTR_INTERLEAVED: u16 = 0x2000;
/// CD-XA attribute: CD-DA.
pub(crate) const XA_ATTR_CDDA: u16 = 0x4000;
/// CD-XA attribute: directory.
pub(crate) const XA_ATTR_DIRECTORY: u16 = 0x8000;

/// The CD-XA system use record of a directory record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Xa {
    pub(crate) attributes: u16,
    pub(crate) file_number: u8,
}

/// One parsed directory record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DirRecord {
    pub(crate) location: IsoLocation,
    pub(crate) length: u8,
    pub(crate) identifier: Vec<u8>,
    pub(crate) is_directory: bool,
    pub(crate) extent: u32,
    pub(crate) data_length: u32,
    pub(crate) xa: Option<Xa>,
}

/// What the reader takes from the Primary Volume Descriptor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pvd {
    pub(crate) volume_space_size: u32,
    pub(crate) root: DirRecord,
}

fn iso_error(lba: u32, offset: usize, problem: IsoProblem) -> crate::DiscError {
    crate::DiscError::Iso {
        location: IsoLocation { lba, offset },
        problem,
    }
}

/// The volume descriptor a block must be.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Descriptor {
    Primary,
    Terminator,
}

/// Checks the standard identifier, the version and the type of a volume descriptor block.
pub(crate) fn check_descriptor(
    block: &Block,
    lba: u32,
    expected: Descriptor,
) -> Result<(), crate::DiscError> {
    let found = bytes::<5>(block, 1);
    if &found != STANDARD_IDENTIFIER {
        return Err(iso_error(lba, 0, IsoProblem::StandardIdentifier { found }));
    }
    let version = byte(block, 6);
    if version != 1 {
        return Err(iso_error(
            lba,
            0,
            IsoProblem::DescriptorVersion { found: version },
        ));
    }
    let kind = byte(block, 0);
    match expected {
        Descriptor::Primary if kind != DESCRIPTOR_TYPE_PRIMARY => {
            Err(iso_error(lba, 0, IsoProblem::NotPrimary { found: kind }))
        }
        Descriptor::Terminator if kind != DESCRIPTOR_TYPE_TERMINATOR => Err(iso_error(
            lba,
            0,
            IsoProblem::UnsupportedDescriptorType { found: kind },
        )),
        _ => Ok(()),
    }
}

/// Parses the Primary Volume Descriptor block at `lba`.
pub(crate) fn parse_pvd(block: &Block, lba: u32) -> Result<Pvd, crate::DiscError> {
    let volume_space_size = both_endian_u32(block, PVD_VOLUME_SPACE_SIZE, "volume space size")
        .map_err(|problem| iso_error(lba, PVD_VOLUME_SPACE_SIZE, problem))?;
    let set_size = both_endian_u16(block, PVD_VOLUME_SET_SIZE, "volume set size")
        .map_err(|problem| iso_error(lba, PVD_VOLUME_SET_SIZE, problem))?;
    let sequence = both_endian_u16(block, PVD_VOLUME_SEQUENCE, "volume sequence number")
        .map_err(|problem| iso_error(lba, PVD_VOLUME_SEQUENCE, problem))?;
    let block_size = both_endian_u16(block, PVD_LOGICAL_BLOCK_SIZE, "logical block size")
        .map_err(|problem| iso_error(lba, PVD_LOGICAL_BLOCK_SIZE, problem))?;
    // Not used further, but a both-byte-order mismatch is an inconsistent PVD (as in the accepted
    // reader, which reads every numeric PVD field).
    both_endian_u32(block, PVD_PATH_TABLE_SIZE, "path table size")
        .map_err(|problem| iso_error(lba, PVD_PATH_TABLE_SIZE, problem))?;
    if block_size != LOGICAL_BLOCK_SIZE {
        return Err(iso_error(
            lba,
            PVD_LOGICAL_BLOCK_SIZE,
            IsoProblem::LogicalBlockSize { found: block_size },
        ));
    }
    if set_size != 1 || sequence != 1 {
        return Err(iso_error(
            lba,
            PVD_VOLUME_SET_SIZE,
            IsoProblem::MultiVolume { set_size, sequence },
        ));
    }
    let version = byte(block, PVD_FILE_STRUCTURE_VERSION);
    if version != 1 {
        return Err(iso_error(
            lba,
            PVD_FILE_STRUCTURE_VERSION,
            IsoProblem::FileStructureVersion { found: version },
        ));
    }
    if &bytes::<8>(block, PVD_CD_XA_SIGNATURE) != CD_XA_SIGNATURE {
        return Err(iso_error(
            lba,
            PVD_CD_XA_SIGNATURE,
            IsoProblem::CdXaSignature,
        ));
    }
    let root = parse_record(block, PVD_ROOT_RECORD, lba, false)?;
    if root.length != ROOT_RECORD_LEN || root.identifier != [0] || !root.is_directory {
        return Err(iso_error(lba, PVD_ROOT_RECORD, IsoProblem::RootRecord));
    }
    Ok(Pvd {
        volume_space_size,
        root,
    })
}

/// Parses the directory record at byte `offset` of `block`. `require_xa` selects whether the
/// system use field must be a CD-XA record (directory extents) or empty (the PVD root record).
pub(crate) fn parse_record(
    block: &Block,
    offset: usize,
    lba: u32,
    require_xa: bool,
) -> Result<DirRecord, crate::DiscError> {
    let fail = |problem| iso_error(lba, offset, problem);
    let length = byte(block, offset);
    if length < MIN_RECORD_LEN {
        return Err(fail(IsoProblem::RecordLength { length }));
    }
    let record = offset
        .checked_add(usize::from(length))
        .and_then(|end| block.get(offset..end))
        .ok_or_else(|| fail(IsoProblem::RecordCrossesBlock { length }))?;
    let extended = byte(record, 1);
    if extended != 0 {
        return Err(fail(IsoProblem::ExtendedAttributeRecord {
            length: extended,
        }));
    }
    let extent = both_endian_u32(record, 2, "extent LBA").map_err(fail)?;
    let data_length = both_endian_u32(record, 10, "data length").map_err(fail)?;
    let flags = byte(record, 25);
    if flags & FLAG_MULTI_EXTENT != 0 {
        return Err(fail(IsoProblem::MultiExtent { flags }));
    }
    if flags & FLAGS_UNSUPPORTED != 0 {
        return Err(fail(IsoProblem::UnsupportedFlags { flags }));
    }
    let (unit_size, gap) = (byte(record, 26), byte(record, 27));
    if unit_size != 0 || gap != 0 {
        return Err(fail(IsoProblem::Interleaved { unit_size, gap }));
    }
    let sequence = both_endian_u16(record, 28, "volume sequence number").map_err(fail)?;
    if sequence != 1 {
        return Err(fail(IsoProblem::VolumeSequence { found: sequence }));
    }
    let identifier_len = byte(record, 32);
    let identifier_end = 33_usize.saturating_add(usize::from(identifier_len));
    let identifier = record
        .get(33..identifier_end)
        .filter(|_| identifier_len != 0)
        .ok_or_else(|| {
            fail(IsoProblem::IdentifierLength {
                identifier_len,
                record_len: length,
            })
        })?;
    let system_use_start = if identifier_len.is_multiple_of(2) {
        // An even-length identifier is followed by one padding byte, which must be zero.
        match record.get(identifier_end) {
            Some(0) => identifier_end.saturating_add(1),
            _ => return Err(fail(IsoProblem::Padding)),
        }
    } else {
        identifier_end
    };
    let system_use = record.get(system_use_start..).unwrap_or_default();
    let is_directory = flags & FLAG_DIRECTORY != 0;
    let xa = if require_xa {
        let xa = parse_xa(system_use).ok_or_else(|| fail(IsoProblem::NotXaSystemUse))?;
        if (xa.attributes & XA_ATTR_DIRECTORY != 0) != is_directory {
            return Err(fail(IsoProblem::XaDirectoryMismatch {
                flags,
                attributes: xa.attributes,
            }));
        }
        Some(xa)
    } else if system_use.is_empty() {
        None
    } else {
        return Err(fail(IsoProblem::UnexpectedSystemUse));
    };
    Ok(DirRecord {
        location: IsoLocation { lba, offset },
        length,
        identifier: identifier.to_vec(),
        is_directory,
        extent,
        data_length,
        xa,
    })
}

/// A 14-byte CD-XA system use record: group id, user id, attributes (all big-endian), `XA`,
/// file number, five reserved bytes.
fn parse_xa(system_use: &[u8]) -> Option<Xa> {
    let system_use: &[u8; XA_SYSTEM_USE_LEN] = system_use.try_into().ok()?;
    if bytes::<2>(system_use, 6) != *b"XA" {
        return None;
    }
    Some(Xa {
        attributes: u16::from_be_bytes(bytes::<2>(system_use, 4)),
        file_number: byte(system_use, 8),
    })
}

/// Parses every record of one block of a directory extent: records follow each other until a
/// zero length byte, after which the rest of the block must be zero.
pub(crate) fn parse_directory_block(
    block: &Block,
    lba: u32,
    records: &mut Vec<DirRecord>,
) -> Result<(), crate::DiscError> {
    let mut offset = 0;
    while offset < FORM1_DATA_SIZE {
        if byte(block, offset) == 0 {
            let rest = block.get(offset..).unwrap_or_default();
            if rest.iter().any(|&b| b != 0) {
                return Err(iso_error(lba, offset, IsoProblem::BytesAfterLastRecord));
            }
            break;
        }
        let record = parse_record(block, offset, lba, true)?;
        offset = offset.saturating_add(usize::from(record.length));
        records.push(record);
    }
    Ok(())
}

/// The name of a record with `;version` removed (and a trailing `.` of an empty extension), or
/// `None` when the identifier is not in the supported form:
///
/// - directory: `[A-Z0-9_]+`;
/// - file: `[A-Z0-9_]*` `.` `[A-Z0-9_]*`, optionally `;` and 1 to 5 digits with value
///   1..=32767, where the name or the extension is non-empty.
pub(crate) fn normalized_name(identifier: &[u8], is_directory: bool) -> Option<Vec<u8>> {
    let d_char = |b: &u8| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_';
    if is_directory {
        return (!identifier.is_empty() && identifier.iter().all(d_char))
            .then(|| identifier.to_vec());
    }
    let (name_ext, version) = match identifier.iter().position(|&b| b == b';') {
        Some(at) => (
            identifier.get(..at)?,
            Some(identifier.get(at.saturating_add(1)..)?),
        ),
        None => (identifier, None),
    };
    let dot = name_ext.iter().position(|&b| b == b'.')?;
    let (name, ext) = (name_ext.get(..dot)?, name_ext.get(dot.saturating_add(1)..)?);
    if !name.iter().all(d_char) || !ext.iter().all(d_char) || (name.is_empty() && ext.is_empty()) {
        return None;
    }
    if let Some(version) = version {
        let digits_ok = (1..=5).contains(&version.len()) && version.iter().all(u8::is_ascii_digit);
        let value = std::str::from_utf8(version).ok()?.parse::<u32>().ok()?;
        if !digits_ok || !(1..=32767).contains(&value) {
            return None;
        }
    }
    let mut normalized = name.to_vec();
    if !ext.is_empty() {
        normalized.push(b'.');
        normalized.extend_from_slice(ext);
    }
    Some(normalized)
}

/// Checks that the sectors of an extent lie inside the BIN and inside the volume space.
pub(crate) fn check_extent_bounds(
    record: &DirRecord,
    sector_count: u32,
    volume_space_size: u32,
) -> Result<(), crate::DiscError> {
    let fail = |problem| iso_error(record.location.lba, record.location.offset, problem);
    let sectors = sectors_for_length(record.data_length);
    let Some(last_index) = sectors.checked_sub(1) else {
        return Ok(());
    };
    let extent = record.extent;
    let last = extent
        .checked_add(last_index)
        .ok_or_else(|| fail(IsoProblem::ExtentOverflow))?;
    if last >= sector_count {
        return Err(fail(IsoProblem::ExtentOutsideBin {
            extent,
            sectors,
            sector_count,
        }));
    }
    if last >= volume_space_size {
        return Err(fail(IsoProblem::ExtentOutsideVolume {
            extent,
            sectors,
            volume_space_size,
        }));
    }
    Ok(())
}

/// Logical blocks a data length occupies: `ceil(length / 2048)`.
pub(crate) fn sectors_for_length(length: u32) -> u32 {
    let full = length.checked_div(LOGICAL_BLOCK_SIZE).unwrap_or_default();
    let partial = u32::from(length.checked_rem(LOGICAL_BLOCK_SIZE).unwrap_or_default() != 0);
    full.saturating_add(partial)
}

/// ISO 9660 7.3.3: a 32-bit number stored little-endian, then big-endian; the copies must agree.
fn both_endian_u32(record: &[u8], offset: usize, field: &'static str) -> Result<u32, IsoProblem> {
    let little = u32::from_le_bytes(bytes::<4>(record, offset));
    let big = u32::from_be_bytes(bytes::<4>(record, offset.saturating_add(4)));
    if little == big {
        Ok(little)
    } else {
        Err(IsoProblem::BothEndian { field, little, big })
    }
}

/// ISO 9660 7.2.3: a 16-bit number stored little-endian, then big-endian; the copies must agree.
fn both_endian_u16(record: &[u8], offset: usize, field: &'static str) -> Result<u32, IsoProblem> {
    let little = u32::from(u16::from_le_bytes(bytes::<2>(record, offset)));
    let big = u32::from(u16::from_be_bytes(bytes::<2>(
        record,
        offset.saturating_add(2),
    )));
    if little == big {
        Ok(little)
    } else {
        Err(IsoProblem::BothEndian { field, little, big })
    }
}

/// `N` bytes from `offset`, zeros when the range is outside `data`.
fn bytes<const N: usize>(data: &[u8], offset: usize) -> [u8; N] {
    data.get(offset..)
        .and_then(<[u8]>::first_chunk::<N>)
        .copied()
        .unwrap_or([0; N])
}

/// The byte at `offset`, zero when `offset` is outside `data`.
fn byte(data: &[u8], offset: usize) -> u8 {
    data.get(offset).copied().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{normalized_name, sectors_for_length};

    #[test]
    fn file_identifiers_follow_the_accepted_grammar() {
        let file = |id: &[u8]| normalized_name(id, false);
        assert_eq!(file(b"POTTER.DIR;1"), Some(b"POTTER.DIR".to_vec()));
        assert_eq!(file(b"SLUS_015.03;1"), Some(b"SLUS_015.03".to_vec()));
        assert_eq!(file(b"README.;1"), Some(b"README".to_vec()));
        assert_eq!(file(b".EXT"), Some(b".EXT".to_vec()));
        assert_eq!(file(b"A.B;32767"), Some(b"A.B".to_vec()));
        for bad in [
            &b"."[..],
            b"A.B;0",
            b"A.B;32768",
            b"A.B;123456",
            b"A.B;",
            b"A.B;1;2",
            b"a.b;1",
            b"A.B.C;1",
            b"AB;1",
            b"A B.C;1",
            b"A.B;+1",
        ] {
            assert_eq!(file(bad), None, "{}", String::from_utf8_lossy(bad));
        }
        assert_eq!(normalized_name(b"DATA_1", true), Some(b"DATA_1".to_vec()));
        assert_eq!(normalized_name(b"DATA.1", true), None);
        assert_eq!(normalized_name(b"", true), None);
    }

    #[test]
    fn sector_counts_round_up() {
        assert_eq!(sectors_for_length(0), 0);
        assert_eq!(sectors_for_length(1), 1);
        assert_eq!(sectors_for_length(2048), 1);
        assert_eq!(sectors_for_length(2049), 2);
        assert_eq!(sectors_for_length(7144), 4);
        assert_eq!(sectors_for_length(570_927_104), 278_773);
        assert_eq!(sectors_for_length(u32::MAX), 2_097_152);
    }
}
