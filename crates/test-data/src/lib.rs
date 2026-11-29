//! Optional user-owned game resources for tests. No research data is required.
#![forbid(unsafe_code)]
use std::{
    io,
    path::{Path, PathBuf},
};
/// HP2_CUE, or the repository's official image. A missing image skips disc-backed tests.
pub fn disc() -> Option<PathBuf> {
    let cue = std::env::var_os("HP2_CUE")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../SLUS-01503.CUE"));
    if cue.is_file() {
        Some(cue)
    } else {
        eprintln!("skipped: no disc");
        None
    }
}
/// Read an ISO file through the checked sector/ISO reader.
pub fn iso(identifier: &[u8]) -> io::Result<Vec<u8>> {
    let cue = disc().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no disc"))?;
    let mut disc = hp2_potter_disc::Disc::open(cue).map_err(io::Error::other)?;
    let record = disc.root_file(identifier).map_err(io::Error::other)?;
    disc.read_file(&record).map_err(io::Error::other)
}
/// Read original executable bytes rather than a private extracted copy.
pub fn us_gam() -> io::Result<Vec<u8>> {
    iso(b"US.GAM;1")
}

/// Read an original WAD chunk with the production archive index and chunk walker.
pub fn wad_chunk(name: &str, tag: u32) -> io::Result<Vec<u8>> {
    use hp2_potter_static_world::{Archive, wad};
    struct Source {
        files: hp2_potter_disc::PotterArchiveFiles<std::fs::File>,
        index: Vec<u8>,
    }
    impl Archive for Source {
        type Error = String;
        fn data_offset(&mut self, name: &str) -> Result<u64, String> {
            let index =
                hp2_potter_archive::ArchiveIndex::parse(&self.index).map_err(|e| e.to_string())?;
            let name = std::ffi::CString::new(name).map_err(|e| e.to_string())?;
            index
                .lookup(&name)
                .map(|r| u64::from(r.data_offset()))
                .ok_or_else(|| "missing WAD".into())
        }
        fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
            self.files.read_data(offset, len).map_err(|e| e.to_string())
        }
    }
    let cue = disc().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no disc"))?;
    let mut files = hp2_potter_disc::PotterArchiveFiles::open(cue).map_err(io::Error::other)?;
    let index = files.read_index().map_err(io::Error::other)?;
    let mut source = Source { files, index };
    let base = source.data_offset(name).map_err(io::Error::other)?;
    let chunks = wad::walk(&mut source, name, base).map_err(io::Error::other)?;
    chunks
        .read_chunk(&mut source, tag)
        .map_err(io::Error::other)
}
