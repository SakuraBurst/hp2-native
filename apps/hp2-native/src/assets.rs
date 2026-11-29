//! ISO and archive provenance used by native resource loading.
use hp2_potter_disc::FileRecord;
/// Where a file of the archive lies in the image (from its ISO directory record).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveFile {
    /// The ISO identifier, for example `POTTER.DIR;1`.
    pub identifier: String,
    /// First LBA of the extent.
    pub extent_lba: u32,
    /// Data length in bytes.
    pub data_length: u32,
    /// CD-XA attribute word.
    pub xa_attributes: u16,
    /// CD-XA file number.
    pub xa_file_number: u8,
}

/// ISO identifier of the NTSC-U game executable.
pub const US_GAM_IDENTIFIER: &[u8] = b"US.GAM;1";

/// One lookup the build made, for the manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lookup {
    /// The name looked up.
    pub name: String,
    /// The record index.
    pub record_index: usize,
    /// The raw 20 bytes of the record.
    pub record_raw: Vec<u8>,
    /// Its data offset (`field_10`).
    pub data_offset: u32,
}

pub(crate) fn file_info(record: &FileRecord) -> ArchiveFile {
    ArchiveFile {
        identifier: String::from_utf8_lossy(record.identifier()).into_owned(),
        extent_lba: record.extent_lba(),
        data_length: record.data_length(),
        xa_attributes: record.xa_attributes(),
        xa_file_number: record.xa_file_number(),
    }
}
