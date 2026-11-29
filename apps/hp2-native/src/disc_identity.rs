//! Validate the boot identity before starting the loader, game, window or replay output.
use crate::hash::sha256_hex;
use hp2_potter_disc::{Disc, DiscError};
use std::{fmt, path::Path};
/// Verified NTSC-U executable fingerprint.
pub const US_GAM_SHA256: &str = "958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f";
/// Verified official archive directory fingerprint.
pub const OFFICIAL_DIR_SHA256: &str =
    "845e4ff35137604fe2793c375f8151806a774b7e5491a66d5b6c09dea0bc8179";
/// Archive directory fingerprint of another tested SLUS-01503 version (same executable and
/// scripts, different text).
pub const TESTED_DIR_SHA256: &str =
    "7437e37a9273ad1d66848c660592037a4b95bda80cb3cb408bcfcf016bb68d1d";
/// Supported boot with an archive that may differ from the verified official data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Data {
    /// Official NTSC-U data, including quick-start compatibility.
    Official,
    /// Another tested NTSC-U version: plays from the loader, without quick starts.
    Tested,
    /// Another archive with the supported NTSC-U boot.
    Unverified,
}
/// Read-only image validation result. Notices are printed only by the executable.
#[derive(Debug)]
pub struct Identity {
    /// Archive classification.
    pub data: Data,
    /// Actual executable fingerprint.
    pub us_gam_sha256: String,
    /// Actual archive-directory fingerprint.
    pub potter_dir_sha256: String,
}
impl Identity {
    /// Player-readable notes and warnings; a verified official image produces none.
    pub fn notices(&self) -> Vec<String> {
        let mut out = Vec::new();
        if self.us_gam_sha256 != US_GAM_SHA256 {
            out.push(format!(
                "warning: US.GAM {} is not the verified SLUS-01503 executable; continuing",
                self.us_gam_sha256
            ));
        }
        match self.data {
            Data::Official => {},
            Data::Tested => out.push("note: tested SLUS-01503 version: plays from the loader; quick starts are recorded on the Redump dump".into()),
            Data::Unverified => out.push(format!("warning: unverified SLUS-01503 data {}; continuing",self.potter_dir_sha256)),
        }
        out
    }
}
/// Disc rejection before any window or output directory is created.
#[derive(Debug)]
pub enum Error {
    /// An ISO or sector read failed.
    Disc(DiscError),
    /// SYSTEM.CNF has no unique valid BOOT entry.
    SystemCnf,
    /// The boot executable belongs to another version.
    Unsupported {
        /// Executable name read from BOOT.
        boot: String,
    },
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disc(e) => write!(f, "{e}"),
            Self::SystemCnf => write!(f, "invalid SYSTEM.CNF: expected BOOT=cdrom:\\SLUS_015.03;1"),
            Self::Unsupported { boot } => write!(
                f,
                "unsupported disc: boots {boot} (not SLUS-01503). hp2-native runs the NTSC-U release of Harry Potter and the Chamber of Secrets for PlayStation (SLUS-01503); PAL builds differ."
            ),
        }
    }
}
impl std::error::Error for Error {}
impl From<DiscError> for Error {
    fn from(e: DiscError) -> Self {
        Self::Disc(e)
    }
}
fn boot_name(bytes: &[u8]) -> Result<String, Error> {
    let text = std::str::from_utf8(bytes).map_err(|_| Error::SystemCnf)?;
    let mut boot = None;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        if key.trim() != "BOOT" {
            continue;
        }
        if boot.is_some() {
            return Err(Error::SystemCnf);
        }
        let value = value
            .trim()
            .strip_prefix("cdrom:\\")
            .and_then(|s| s.strip_suffix(";1"))
            .ok_or(Error::SystemCnf)?;
        if value.is_empty()
            || !value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
        {
            return Err(Error::SystemCnf);
        }
        boot = Some(value.to_owned());
    }
    boot.ok_or(Error::SystemCnf)
}
fn check_boot(bytes: &[u8]) -> Result<(), Error> {
    let boot = boot_name(bytes)?;
    if boot != "SLUS_015.03" {
        return Err(Error::Unsupported { boot });
    }
    Ok(())
}
fn classify(hash: &str, official: &str, tested: &str) -> Data {
    if hash == official {
        Data::Official
    } else if hash == tested {
        Data::Tested
    } else {
        Data::Unverified
    }
}
/// Read SYSTEM.CNF, then fingerprint US.GAM and POTTER.DIR without reading the full BIN.
pub fn inspect(cue: &Path) -> Result<Identity, Error> {
    let mut disc = Disc::open(cue)?;
    let cnf = disc.root_file(b"SYSTEM.CNF;1")?;
    check_boot(&disc.read_file(&cnf)?)?;
    let exe = disc.root_file(b"US.GAM;1")?;
    let dir = disc.root_file(b"POTTER.DIR;1")?;
    let us_gam_sha256 = sha256_hex(&disc.read_file(&exe)?);
    let potter_dir_sha256 = sha256_hex(&disc.read_file(&dir)?);
    let data = classify(&potter_dir_sha256, OFFICIAL_DIR_SHA256, TESTED_DIR_SHA256);
    Ok(Identity {
        data,
        us_gam_sha256,
        potter_dir_sha256,
    })
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[test]
    fn system_cnf_versions_and_malformed_input() {
        assert!(check_boot(b"BOOT=cdrom:\\SLUS_015.03;1\r\nTCB=4\r\n").is_ok());
        let error = check_boot(b"BOOT = cdrom:\\SLES_039.74;1\r\n").unwrap_err();
        assert!(matches!(&error,Error::Unsupported {boot} if boot=="SLES_039.74"));
        assert!(error.to_string().contains("PAL builds differ"));
        for bad in [
            &b"junk"[..],
            b"BOOT=cdrom:\\;1",
            b"BOOT=other",
            b"BOOT=cdrom:\\X;1\nBOOT=cdrom:\\Y;1",
            b"BOOT=cdrom:\\../X;1",
            b"\xff",
        ] {
            assert!(matches!(check_boot(bad), Err(Error::SystemCnf)));
        }
    }
    #[test]
    fn three_directory_cases_from_synthetic_bytes() {
        let official = sha256_hex(b"official directory");
        let tested = sha256_hex(b"tested directory");
        for (bytes, expected) in [
            (&b"official directory"[..], Data::Official),
            (&b"tested directory"[..], Data::Tested),
            (&b"changed directory"[..], Data::Unverified),
        ] {
            assert_eq!(classify(&sha256_hex(bytes), &official, &tested), expected);
        }
        let identity = Identity {
            data: Data::Official,
            us_gam_sha256: US_GAM_SHA256.into(),
            potter_dir_sha256: OFFICIAL_DIR_SHA256.into(),
        };
        assert!(identity.notices().is_empty());
    }
}
