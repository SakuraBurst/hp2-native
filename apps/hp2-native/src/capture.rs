//! Capture directories never overwrite an existing path or file.
use crate::json::Json;
use std::{
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};
/// Why a headless run or an output write failed.
#[derive(Debug)]
pub enum CaptureError {
    /// The output path already exists.
    OutputExists(PathBuf),
    /// Loading or drawing the level preview failed.
    Preview(crate::level_preview::PreviewError),
    /// Creating or writing an output failed.
    Write {
        /// The path.
        path: PathBuf,
        /// The operating-system error.
        source: io::Error,
    },
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutputExists(path) => write!(
                f,
                "output {} already exists; choose a new directory (nothing was overwritten)",
                path.display()
            ),
            Self::Preview(error) => write!(f, "{error}"),
            Self::Write { path, source } => write!(f, "cannot write {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for CaptureError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Preview(error) => Some(error),
            Self::Write { source, .. } => Some(source),
            Self::OutputExists(_) => None,
        }
    }
}

/// Fails when `path` exists (also as a dangling symlink), so a run can stop before any work.
pub fn ensure_absent(path: &Path) -> Result<(), CaptureError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(CaptureError::OutputExists(path.to_path_buf())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(source) => Err(CaptureError::Write {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// A new output directory: created by this run, files created new inside it.
#[derive(Debug)]
pub struct OutputDir {
    root: PathBuf,
    files: Vec<String>,
}

impl OutputDir {
    /// Creates `root`; fails when it exists. Its parent must exist.
    pub fn create(root: &Path) -> Result<Self, CaptureError> {
        fs::create_dir(root).map_err(|source| {
            if source.kind() == io::ErrorKind::AlreadyExists {
                CaptureError::OutputExists(root.to_path_buf())
            } else {
                CaptureError::Write {
                    path: root.to_path_buf(),
                    source,
                }
            }
        })?;
        Ok(Self {
            root: root.to_path_buf(),
            files: Vec::new(),
        })
    }

    /// Creates the subdirectory `relative`.
    pub fn create_subdir(&self, relative: &str) -> Result<(), CaptureError> {
        let path = self.root.join(relative);
        fs::create_dir(&path).map_err(|source| CaptureError::Write { path, source })
    }

    /// Writes a new file `relative` (which must not exist) and records its name.
    pub fn write(&mut self, relative: &str, bytes: &[u8]) -> Result<(), CaptureError> {
        let path = self.root.join(relative);
        let result = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file: File| {
                file.write_all(bytes)?;
                file.sync_all()
            });
        result.map_err(|source| CaptureError::Write { path, source })?;
        self.files.push(relative.to_owned());
        Ok(())
    }

    /// Opens a create-new streaming output and records its name. The caller must
    /// flush/finalize the stream before writing the final manifest.
    pub fn stream(&mut self, relative: &str) -> Result<File, CaptureError> {
        let path = self.root.join(relative);
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|source| CaptureError::Write { path, source })?;
        self.files.push(relative.to_owned());
        Ok(file)
    }

    /// The files written so far, relative to the root, in write order.
    pub fn files(&self) -> &[String] {
        &self.files
    }
}

/// The frame layouts.
pub fn frame_format_json() -> Json {
    Json::obj([
        (
            "rgb5_le",
            "512 x 240 raw 16-bit words, little-endian, row-major; red/green/blue in bits \
             0-4/5-9/10-14; all 16 bits as read"
                .into(),
        ),
        (
            "rgba8",
            "512 x 240 x 4 bytes, row-major R, G, B, A; each 5-bit channel v becomes \
             (v << 3) | (v >> 2); A = 255 for every pixel (presentation policy, not derived from \
             bit 15)"
                .into(),
        ),
    ])
}
