//! Checked disc input for the native sound CD owner. Scene startup integration is separate.
use hp2_potter_actors::sound_native_cd::SectorSource;
use hp2_potter_disc::{Disc, DiscError};
use std::fs::File;
use std::path::Path;

/// Owns the same checked single-track CUE/BIN format used by the runtime asset loader.
pub struct DiscSource {
    disc: Disc<File>,
}
impl DiscSource {
    /// Opens the original medium without importing a CD status, queue or RAM snapshot.
    pub fn open(cue: &Path) -> Result<Self, DiscError> {
        Disc::open(cue).map(|disc| Self { disc })
    }
}
impl SectorSource for DiscSource {
    fn checkpoint_compatible(&self) -> bool {
        true
    }
    type Error = DiscError;
    fn sector_count(&self) -> u32 {
        self.disc.sector_count()
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.disc.read_raw_form1_sector(lba)
    }
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.disc.read_raw_mode2_sector(lba)
    }
}
