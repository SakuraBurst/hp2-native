//! Slot-one BIOS memory-card device, independent of libmcrd and guest RAM.
//!
//! Each transferred 128-byte frame takes two VBlanks (one simulation frame).
//! Reads and polling never advance time. Images and open descriptors are external
//! to checkpoints; a boundary with a transfer in flight is rejected.
use crate::ActorError;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

/// Raw PlayStation memory-card image size.
pub const IMAGE_SIZE: usize = 1024 * 128;
const BLOCK: usize = 0x2000;
/// BIOS completion event classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// Software/file completion.
    Software,
    /// Raw sector completion.
    Hardware,
}
/// One delivered BIOS event, with optional completed read bytes.
#[derive(Debug)]
pub struct Completion {
    /// Event class.
    pub class: Class,
    /// BIOS event specifier: IOE, NEW or TIMOUT.
    pub spec: u32,
    /// Bytes returned by a completed read.
    pub bytes: Vec<u8>,
}
struct Pending {
    ticks: usize,
    result: Completion,
    write: Option<(usize, Vec<u8>)>,
}
struct File {
    fd: u32,
    block: usize,
    size: usize,
    offset: usize,
    asynchronous: bool,
}
/// BIOS directory entry; fields follow the 40-byte DIRENTRY layout.
#[derive(Debug, PartialEq, Eq)]
pub struct DirEntry {
    /// Zero-terminated card filename.
    pub name: [u8; 20],
    /// Allocation attributes from the directory frame.
    pub attr: u32,
    /// File length in bytes.
    pub size: u32,
    /// BIOS enumeration link (zero for the last entry).
    pub next: u32,
    /// First physical card block.
    pub head: u32,
}
/// Physical card and BIOS transfer state. The image is never a source of guest state.
#[derive(Default)]
pub struct Device {
    image: Option<Vec<u8>>,
    path: Option<PathBuf>,
    new: bool,
    allow_new_write: bool,
    pending: Option<Pending>,
    file: Option<File>,
    next_fd: u32,
    enumeration: usize,
}
impl hp2_checkpoint::Snapshot for Device {
    fn encode(&self, _: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        if self.pending.is_some() {
            return Err(hp2_checkpoint::Error::new(
                "memory-card operation in flight",
            ));
        }
        Ok(())
    }
    fn decode(_: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        Ok(Self::default())
    }
}
fn error(what: impl Into<String>) -> ActorError {
    ActorError::Range(format!("memory card: {}", what.into()))
}
fn frame_mut(image: &mut [u8], frame: usize) -> Result<&mut [u8], ActorError> {
    let start = frame
        .checked_mul(128)
        .ok_or_else(|| error("frame overflow"))?;
    image
        .get_mut(
            start
                ..start
                    .checked_add(128)
                    .ok_or_else(|| error("frame overflow"))?,
        )
        .ok_or_else(|| error("frame outside image"))
}
fn checksum(frame: &mut [u8]) -> Result<(), ActorError> {
    let xor = frame
        .get(..127)
        .ok_or_else(|| error("short frame"))?
        .iter()
        .fold(0, |a, b| a ^ b);
    *frame.get_mut(127).ok_or_else(|| error("short frame"))? = xor;
    Ok(())
}
impl Device {
    /// Builds the documented formatted layout, without importing an emulator image.
    pub fn formatted_image() -> Result<Vec<u8>, ActorError> {
        let mut image = vec![0; IMAGE_SIZE];
        for n in [0, 63] {
            let f = frame_mut(&mut image, n)?;
            f.get_mut(..2)
                .ok_or_else(|| error("header"))?
                .copy_from_slice(b"MC");
            checksum(f)?;
        }
        for n in 1..36 {
            let f = frame_mut(&mut image, n)?;
            if n < 16 {
                *f.get_mut(0).ok_or_else(|| error("directory"))? = 0xA0;
            } else {
                f.get_mut(..4)
                    .ok_or_else(|| error("bad sector"))?
                    .fill(0xFF);
            }
            f.get_mut(8..10).ok_or_else(|| error("next"))?.fill(0xFF);
            checksum(f)?;
        }
        Ok(image)
    }
    /// Inserts a checked raw image; insertion always reports NEW.
    pub fn attach(&mut self, image: Vec<u8>) -> Result<(), ActorError> {
        if image.len() != IMAGE_SIZE {
            return Err(error(format!(
                "raw image size {}, expected {IMAGE_SIZE}",
                image.len()
            )));
        }
        *self = Self {
            image: Some(image),
            new: true,
            next_fd: 1,
            ..Self::default()
        };
        Ok(())
    }
    /// Opens an external raw image, creating a formatted image only when absent.
    pub fn attach_file(&mut self, path: &Path) -> Result<(), ActorError> {
        let image = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Self::formatted_image()?,
            Err(e) => return Err(error(format!("{}: {e}", path.display()))),
        };
        self.attach(image)
            .map_err(|e| error(format!("{}: {e}", path.display())))?;
        self.path = Some(path.to_owned());
        if !path.exists() {
            self.persist()?;
        }
        Ok(())
    }
    fn persist(&self) -> Result<(), ActorError> {
        if let (Some(path), Some(image)) = (&self.path, &self.image) {
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent)
                    .map_err(|e| error(format!("{}: {e}", path.display())))?;
            }
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| error(e.to_string()))?
                .as_nanos();
            let mut name = path.as_os_str().to_os_string();
            name.push(format!(".tmp-{}-{stamp}", std::process::id()));
            let temp = PathBuf::from(name);
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)
                .map_err(|e| error(format!("{}: {e}", path.display())))?;
            let result = (|| {
                file.write_all(image)?;
                file.sync_all()?;
                // Close the source before Windows replaces the existing card. std::fs::rename
                // uses replace-existing file semantics on both supported hosts.
                drop(file);
                std::fs::rename(&temp, path)
            })();
            if result.is_err() {
                let _ = std::fs::remove_file(&temp);
            }
            result.map_err(|e| error(format!("{}: {e}", path.display())))?;
        }
        Ok(())
    }
    /// Current raw image, for host backup and diagnostics.
    pub fn image(&self) -> Option<&[u8]> {
        self.image.as_deref()
    }
    /// Whether slot one is populated.
    pub fn present(&self) -> bool {
        self.image.is_some()
    }
    /// Whether a BIOS operation is in flight.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    fn request(
        &mut self,
        class: Class,
        spec: u32,
        bytes: Vec<u8>,
        write: Option<(usize, Vec<u8>)>,
        ticks: usize,
    ) -> Result<(), ActorError> {
        if self.pending.is_some() {
            return Err(error("overlapping BIOS requests"));
        }
        self.pending = Some(Pending {
            ticks,
            result: Completion { class, spec, bytes },
            write,
        });
        Ok(())
    }
    fn formatted(&self) -> bool {
        self.image.as_deref().and_then(|i| i.get(..2)) == Some(b"MC")
    }
    /// BIOS _card_info for port zero.
    pub fn info(&mut self, port: u32) -> Result<(), ActorError> {
        Self::port(port)?;
        self.request(
            Class::Software,
            if !self.present() {
                0x100
            } else if self.new {
                0x2000
            } else {
                4
            },
            vec![],
            None,
            1,
        )
    }
    /// BIOS _card_load: the directory is always read directly from the image.
    pub fn load(&mut self, port: u32) -> Result<(), ActorError> {
        Self::port(port)?;
        self.request(
            Class::Software,
            if !self.present() {
                0x100
            } else if !self.formatted() {
                0x2000
            } else {
                4
            },
            vec![],
            None,
            1,
        )
    }
    /// BIOS _new_card allows the following raw write to acknowledge insertion.
    pub fn new_card(&mut self) {
        self.allow_new_write = true;
    }
    fn port(port: u32) -> Result<(), ActorError> {
        if port == 0 {
            Ok(())
        } else {
            crate::unsupported("memory card port other than zero")
        }
    }
    /// BIOS _card_read; data becomes visible only with its hardware completion.
    pub fn read_frame(&mut self, port: u32, frame: u32) -> Result<(), ActorError> {
        Self::port(port)?;
        let start = (frame as usize)
            .checked_mul(128)
            .ok_or_else(|| error("frame overflow"))?;
        let bytes = self
            .image
            .as_ref()
            .ok_or_else(|| error("raw read without card"))?
            .get(
                start
                    ..start
                        .checked_add(128)
                        .ok_or_else(|| error("frame overflow"))?,
            )
            .ok_or_else(|| error("frame outside image"))?
            .to_vec();
        self.request(Class::Hardware, 4, bytes, None, 2)
    }
    /// BIOS _card_write; only a successful completed write clears NEW.
    pub fn write_frame(&mut self, port: u32, frame: u32, bytes: &[u8]) -> Result<(), ActorError> {
        Self::port(port)?;
        if bytes.len() != 128 {
            return Err(error("raw write needs 128 bytes"));
        }
        let start = (frame as usize)
            .checked_mul(128)
            .ok_or_else(|| error("frame overflow"))?;
        let end = start
            .checked_add(128)
            .ok_or_else(|| error("frame overflow"))?;
        self.image
            .as_ref()
            .and_then(|i| i.get(start..end))
            .ok_or_else(|| error("frame outside image"))?;
        let spec = if self.new && !self.allow_new_write {
            0x2000
        } else {
            4
        };
        self.request(
            Class::Hardware,
            spec,
            vec![],
            if spec == 4 {
                Some((start, bytes.to_vec()))
            } else {
                None
            },
            2,
        )
    }
    /// Advances one VBlank, committing and persisting a completed write before delivery.
    pub fn vblank(&mut self) -> Result<Option<Completion>, ActorError> {
        let Some(p) = &mut self.pending else {
            return Ok(None);
        };
        p.ticks = p.ticks.saturating_sub(1);
        if p.ticks != 0 {
            return Ok(None);
        }
        let p = self
            .pending
            .take()
            .ok_or_else(|| error("lost completion"))?;
        if let Some((start, bytes)) = p.write {
            self.image
                .as_mut()
                .and_then(|i| i.get_mut(start..start + bytes.len()))
                .ok_or_else(|| error("write extent"))?
                .copy_from_slice(&bytes);
            self.new = false;
            self.allow_new_write = false;
            self.persist()?;
        }
        Ok(Some(p.result))
    }
    fn entries(&self) -> Result<Vec<DirEntry>, ActorError> {
        let image = self
            .image
            .as_ref()
            .ok_or_else(|| error("directory without card"))?;
        // BIOS directory enumeration fails without a valid frame-zero MC identifier.
        // Raw reads/writes remain available to the game's formatting routine.
        if !self.formatted() {
            return Ok(vec![]);
        }
        let mut entries = vec![];
        for block in 1..16 {
            let f = image
                .get(block * 128..(block + 1) * 128)
                .ok_or_else(|| error("directory extent"))?;
            let attr = *f.first().ok_or_else(|| error("directory attr"))?;
            if attr == 0x51 {
                if f.iter().fold(0, |a, b| a ^ b) != 0 {
                    return Err(error("directory checksum"));
                }
                let mut name = [0; 20];
                name.copy_from_slice(f.get(10..30).ok_or_else(|| error("directory name"))?);
                let size = u32::from_le_bytes(
                    f.get(4..8)
                        .ok_or_else(|| error("directory size"))?
                        .try_into()
                        .map_err(|_| error("size"))?,
                );
                entries.push(DirEntry {
                    name,
                    attr: u32::from(attr),
                    size,
                    next: 0,
                    head: block as u32,
                });
            } else if !matches!(attr, 0xA0..=0xA3 | 0x52 | 0x53) {
                return crate::unsupported(format!("memory card allocation attribute {attr:#x}"));
            }
        }
        Ok(entries)
    }
    /// BIOS firstfile, reached wildcard enumeration of slot one.
    pub fn firstfile(&mut self, pattern: &str) -> Result<Option<DirEntry>, ActorError> {
        if pattern != "bu00:*" {
            return crate::unsupported("memory card firstfile pattern");
        }
        self.enumeration = 0;
        self.nextfile()
    }
    /// BIOS nextfile; the directory is read anew for each call.
    pub fn nextfile(&mut self) -> Result<Option<DirEntry>, ActorError> {
        let e = self.entries()?.into_iter().nth(self.enumeration);
        self.enumeration += 1;
        Ok(e)
    }
    /// BIOS open for an existing single-block file, in synchronous or asynchronous mode.
    pub fn open(&mut self, path: &str, mode: u32) -> Result<u32, ActorError> {
        if self.file.is_some() {
            return Err(error("open file already active"));
        }
        if mode & !0x8003 != 0 {
            return crate::unsupported(format!("memory card open mode {mode:#x}"));
        }
        let name = path
            .strip_prefix("bu00:")
            .ok_or_else(|| error("file port/name"))?
            .as_bytes();
        let entry = self
            .entries()?
            .into_iter()
            .find(|e| e.name.split(|b| *b == 0).next() == Some(name))
            .ok_or_else(|| error("file not found"))?;
        if entry.size as usize > BLOCK {
            return crate::unsupported("multi-block memory-card file");
        }
        let fd = self.next_fd;
        self.next_fd = self
            .next_fd
            .checked_add(1)
            .ok_or_else(|| error("descriptor overflow"))?;
        self.file = Some(File {
            fd,
            block: entry.head as usize,
            size: entry.size as usize,
            offset: 0,
            asynchronous: mode & 0x8000 != 0,
        });
        Ok(fd)
    }
    fn file_mut(&mut self, fd: u32) -> Result<&mut File, ActorError> {
        self.file
            .as_mut()
            .filter(|f| f.fd == fd)
            .ok_or_else(|| error("stale file descriptor"))
    }
    /// BIOS lseek, absolute offsets as used by libmcrd.
    pub fn seek(&mut self, fd: u32, offset: usize) -> Result<usize, ActorError> {
        let f = self.file_mut(fd)?;
        if offset > f.size {
            return Err(error("seek outside file"));
        }
        f.offset = offset;
        Ok(offset)
    }
    fn extent(&mut self, fd: u32, len: usize) -> Result<(usize, bool), ActorError> {
        if self.pending.is_some() {
            return Err(error("file transfer in flight"));
        }
        let f = self.file_mut(fd)?;
        let end = f
            .offset
            .checked_add(len)
            .filter(|e| *e <= f.size)
            .ok_or_else(|| error("transfer outside file"))?;
        let start = f.block * BLOCK + f.offset;
        f.offset = end;
        Ok((start, f.asynchronous))
    }
    /// BIOS read. Synchronous calls return bytes; asynchronous calls deliver them with SwCARD.
    pub fn read(&mut self, fd: u32, len: usize) -> Result<Option<Vec<u8>>, ActorError> {
        let (start, asynchronous) = self.extent(fd, len)?;
        let bytes = self
            .image
            .as_ref()
            .and_then(|i| i.get(start..start + len))
            .ok_or_else(|| error("read extent"))?
            .to_vec();
        if asynchronous {
            self.request(Class::Software, 4, bytes, None, len.div_ceil(128) * 2)?;
            Ok(None)
        } else {
            Ok(Some(bytes))
        }
    }
    /// BIOS write; asynchronous calls commit at completion, synchronous calls commit immediately.
    pub fn write(&mut self, fd: u32, bytes: &[u8]) -> Result<(), ActorError> {
        let (start, asynchronous) = self.extent(fd, bytes.len())?;
        if asynchronous {
            self.request(
                Class::Software,
                4,
                vec![],
                Some((start, bytes.to_vec())),
                bytes.len().div_ceil(128) * 2,
            )
        } else {
            self.image
                .as_mut()
                .and_then(|i| i.get_mut(start..start + bytes.len()))
                .ok_or_else(|| error("write extent"))?
                .copy_from_slice(bytes);
            self.new = false;
            self.persist()
        }
    }
    /// BIOS close; stale handles are rejected.
    pub fn close(&mut self, fd: u32) -> Result<(), ActorError> {
        self.file_mut(fd)?;
        if self.pending.is_some() {
            return Err(error("close during transfer"));
        }
        self.file = None;
        Ok(())
    }
}
/// ADR0051: the only allowed low-RAM source of the libcard write test.
pub fn bios_test_frame() -> [u8; 128] {
    let mut bytes = [0; 128];
    for (at, value) in [(4, 0x275A0C80u32), (8, 0x03400008), (0x60, 2), (0x68, 0xFF)] {
        if let Some(dst) = bytes.get_mut(at..at + 4) {
            dst.copy_from_slice(&value.to_le_bytes());
        }
    }
    bytes
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    fn finish(d: &mut Device) -> Completion {
        loop {
            if let Some(e) = d.vblank().unwrap() {
                return e;
            }
        }
    }
    #[test]
    fn unformatted_card_reports_new_without_writes() {
        let image = vec![0; IMAGE_SIZE];
        let mut d = Device::default();
        d.attach(image.clone()).unwrap();
        d.info(0).unwrap();
        assert_eq!(finish(&mut d).spec, 0x2000);
        d.load(0).unwrap();
        assert_eq!(finish(&mut d).spec, 0x2000);
        assert_eq!(d.firstfile("bu00:*").unwrap(), None);
        assert_eq!(d.image(), Some(image.as_slice()));
        assert!(d.open("bu00:missing", 1).is_err());
    }

    #[test]
    fn formatted_layout_and_new_events() {
        let image = Device::formatted_image().unwrap();
        for n in (0..36).chain([63]) {
            assert_eq!(
                image[n * 128..(n + 1) * 128].iter().fold(0, |a, b| a ^ b),
                0
            );
        }
        assert_eq!(&image[..2], b"MC");
        assert_eq!(&image[63 * 128..64 * 128], &image[..128]);
        let mut d = Device::default();
        d.info(0).unwrap();
        assert_eq!(finish(&mut d).spec, 0x100);
        d.attach(image).unwrap();
        d.info(0).unwrap();
        assert_eq!(finish(&mut d).spec, 0x2000);
        d.load(0).unwrap();
        assert_eq!(finish(&mut d).spec, 4);
        assert_eq!(d.firstfile("bu00:*").unwrap(), None);
        assert_eq!(d.nextfile().unwrap(), None);
        d.write_frame(0, 63, &bios_test_frame()).unwrap();
        assert_eq!(finish(&mut d).spec, 0x2000);
        d.new_card();
        d.write_frame(0, 63, &bios_test_frame()).unwrap();
        assert!(d.vblank().unwrap().is_none());
        assert_eq!(d.vblank().unwrap().unwrap().spec, 4);
        d.info(0).unwrap();
        assert_eq!(finish(&mut d).spec, 4);
    }
    #[test]
    fn file_modes_and_stale_handles() {
        let mut image = Device::formatted_image().unwrap();
        let f = &mut image[128..256];
        f[0] = 0x51;
        f[4..8].copy_from_slice(&0x2000u32.to_le_bytes());
        f[10..22].copy_from_slice(b"BASLUS-01503");
        checksum(f).unwrap();
        let mut d = Device::default();
        d.attach(image).unwrap();
        let e = d.firstfile("bu00:*").unwrap().unwrap();
        assert_eq!(e.size, 0x2000);
        assert_eq!(e.head, 1);
        assert!(d.nextfile().unwrap().is_none());
        for mode in [1, 0x8001] {
            let fd = d.open("bu00:BASLUS-01503", mode).unwrap();
            assert!(d.seek(fd, BLOCK + 1).is_err());
            d.seek(fd, 0x200).unwrap();
            d.write(fd, &[42; 128]).unwrap();
            if mode & 0x8000 != 0 {
                assert_eq!(finish(&mut d).class, Class::Software);
            }
            d.seek(fd, 0x200).unwrap();
            let bytes = d
                .read(fd, 128)
                .unwrap()
                .unwrap_or_else(|| finish(&mut d).bytes);
            assert_eq!(bytes, [42; 128]);
            d.close(fd).unwrap();
            assert!(d.read(fd, 1).is_err());
        }
        assert!(d.attach(vec![0; 127]).is_err());
        assert!(d.read_frame(0, 1024).is_err());
        assert!(d.info(16).is_err());
    }
    #[test]
    fn invalid_file_is_not_overwritten_and_completed_writes_persist() {
        let parent = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = parent.join(format!(
            "hp2-card-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let bad = root.join("bad.mcd");
        std::fs::write(&bad, [1, 2, 3]).unwrap();
        let mut d = Device::default();
        assert!(
            d.attach_file(&bad)
                .unwrap_err()
                .to_string()
                .contains(&bad.display().to_string())
        );
        assert_eq!(std::fs::read(&bad).unwrap(), [1, 2, 3]);
        let path = root.join("card.mcd");
        d.attach_file(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap().len(), IMAGE_SIZE);
        d.new_card();
        d.write_frame(0, 63, &bios_test_frame()).unwrap();
        assert_ne!(
            &std::fs::read(&path).unwrap()[63 * 128..64 * 128],
            &bios_test_frame()
        );
        finish(&mut d);
        assert_eq!(
            &std::fs::read(&path).unwrap()[63 * 128..64 * 128],
            &bios_test_frame()
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
