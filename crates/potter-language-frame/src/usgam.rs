//! Read-only view of the `US.GAM` PlayStation executable and the tables the frame needs from it.
//!
//! A RAM address `a` of the loaded program is file offset `0x800 + (a - 0x00010000)`: the PlayStation executable
//! header (task 001/003) gives load address `0x00010000` and payload size `0x6E000`, and the task 007
//! payload snapshot equals the file bytes `0x800..0x6E800` at the US.GAM entry. Only initialized
//! data inside that payload is read here; nothing is copied into the source.

use crate::FrameError;

/// Load address of the payload.
pub const LOAD_ADDRESS: u32 = 0x0001_0000;
/// Payload size from the header.
pub const PAYLOAD_SIZE: u32 = 0x0006_E000;
/// Header size of a PlayStation executable.
pub const HEADER_SIZE: usize = 0x800;
/// Initial PC of US.GAM.
pub const ENTRY_PC: u32 = 0x0006_0B64;

/// Data addresses read from US.GAM, with what reads them.
pub mod addr {
    /// `s16 sin[4096]`, `sin(i * 2 pi / 4096) * 4096`: `fn_00016020` and `fn_0001641C` (`lui 0x7` +
    /// `addiu 0x18F8`).
    pub const SINE: u32 = 0x0007_18F8;
    /// MATRIX template copied to the stack by `fn_00016128` (`addiu -0x336C` from `0x80000`).
    pub const MATRIX: u32 = 0x0007_CC94;
    /// 16 halfwords: 4-pixel 1-bit pattern -> 4 nibbles, copied to the stack by `fn_0005AF0C`.
    pub const GLYPH_NIBBLES: u32 = 0x0007_DCE4;
    /// 15 icon character codes, copied to the stack by `fn_0005B354`.
    pub const ICON_CODES: u32 = 0x0007_DD04;
    /// 8 row offsets of the icon images, read by the UNIF branch of `fn_00017644` (`0x0006FF28`).
    pub const ICON_ROWS: u32 = 0x0006_FF28;
    /// Static terminator packets the libgpu `ClearOTagR` (`0x0005EA00`) links to: header at
    /// `0x00074B2C` (`0x04FFFFFF` + 4 words) and the packet at `0x00074B40` whose header it sets to
    /// `0x04074B2C`.
    pub const TERM_END: u32 = 0x0007_4B2C;
    /// See [`TERM_END`].
    pub const TERM_MOVE: u32 = 0x0007_4B40;
    /// `"T%1dI%1dM%03d"`, the WAD name format `fn_00017644` uses for its fourth argument 3.
    pub const WAD_FORMAT: u32 = 0x0007_CD28;
    /// `".WAD"`.
    pub const WAD_SUFFIX: u32 = 0x0007_CD38;
    /// `"AMERICAN.BIN"`, the string table `fn_000190F0` loads in state 8.
    pub const STRINGS_NAME: u32 = 0x0007_CD80;
    /// `"FE5_TTL1.IMG"` (argument `a0` at call site `0x000276E4`).
    pub const TTL1_NAME: u32 = 0x0007_CF30;
    /// `"FE5_TTL2.IMG"` (call site `0x00027718`).
    pub const TTL2_NAME: u32 = 0x0007_CF40;
    /// `"FE6_FL3.IMG"` (call site `0x00027C30`).
    pub const FL3_NAME: u32 = 0x0007_D084;
    /// `"FE5_TTL3.IMG"` (argument `a0` at call site `0x000277E0`, the state-8 branch
    /// `0x00027790..0x000277AC`).
    pub const TTL3_NAME: u32 = 0x0007_CF50;
    /// Halfword brightness shifts of the lightning effect, one per 4 bytes, ended by `-1`:
    /// `fn_00012654` reads entry `flash_state - 1` at `0x0001297C` (end check) and `0x00012A04`
    /// (color `(0x7F >> entry) + 0x80`, or `0x80` for entry `0xFF`).
    pub const FLASH_LEVELS: u32 = 0x0007_38F8;
    /// Three 20-byte records of string-table names (`AMERICAN.BIN`, `FRENCH.BIN`,
    /// `SPANISH.BIN`); `fn_000190F0` looks up record `[0x000802D0]` (`0x000190F4..0x00019118`)
    /// outside state 8.
    pub const STRING_TABLE_NAMES: u32 = 0x0007_CD80;
}

/// Entries of [`addr::FLASH_LEVELS`] read at most (the table of this executable ends after 10).
pub const FLASH_LEVELS_MAX: usize = 64;
/// Records of [`addr::STRING_TABLE_NAMES`].
pub const STRING_TABLE_COUNT: usize = 3;
/// Size of one record of [`addr::STRING_TABLE_NAMES`] (`sll 2; addu; sll 2` = 20 bytes).
pub const STRING_TABLE_STRIDE: u32 = 20;

/// The executable bytes, checked.
#[derive(Clone, Copy, Debug)]
pub struct UsGam<'a> {
    bytes: &'a [u8],
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([
        *s.first()?,
        *s.get(1)?,
        *s.get(2)?,
        *s.get(3)?,
    ]))
}

impl<'a> UsGam<'a> {
    /// Checks the PlayStation executable header fields this crate relies on.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, FrameError> {
        let bad = |what: &'static str| FrameError::UsGam(what);
        if bytes.get(..8) != Some(b"PS-X EXE".as_slice()) {
            return Err(bad("no PS-X EXE magic"));
        }
        if le32(bytes, 0x10) != Some(ENTRY_PC) {
            return Err(bad("initial PC differs"));
        }
        if le32(bytes, 0x18) != Some(LOAD_ADDRESS) {
            return Err(bad("load address differs"));
        }
        if le32(bytes, 0x1C) != Some(PAYLOAD_SIZE) {
            return Err(bad("payload size differs"));
        }
        if bytes.len() < HEADER_SIZE + PAYLOAD_SIZE as usize {
            return Err(bad("file shorter than header + payload"));
        }
        Ok(Self { bytes })
    }

    /// `len` bytes of the loaded image at RAM address `address`. A range that starts below the
    /// payload, ends past it or whose end does not fit in `usize` is an error, never a panic.
    pub fn bytes_at(&self, address: u32, len: usize) -> Result<&'a [u8], FrameError> {
        let rel = address
            .checked_sub(LOAD_ADDRESS)
            .ok_or(FrameError::UsGam("address below the payload"))?;
        let outside = FrameError::UsGam("address range outside the payload");
        let len64 = u64::try_from(len).map_err(|_| outside.clone())?;
        let end_rel = u64::from(rel).checked_add(len64).ok_or(outside.clone())?;
        if end_rel > u64::from(PAYLOAD_SIZE) {
            return Err(outside);
        }
        let start = usize::try_from(rel)
            .ok()
            .and_then(|r| r.checked_add(HEADER_SIZE))
            .ok_or(FrameError::UsGam("address range outside the file"))?;
        let end = start
            .checked_add(len)
            .ok_or(FrameError::UsGam("address range outside the file"))?;
        self.bytes
            .get(start..end)
            .ok_or(FrameError::UsGam("address range outside the file"))
    }

    /// A NUL-terminated string of at most 32 bytes at `address`.
    pub fn c_string(&self, address: u32) -> Result<String, FrameError> {
        let raw = self.bytes_at(address, 32)?;
        let end = raw
            .iter()
            .position(|&b| b == 0)
            .ok_or(FrameError::UsGam("string not terminated"))?;
        let s = raw.get(..end).ok_or(FrameError::UsGam("string"))?;
        String::from_utf8(s.to_vec()).map_err(|_| FrameError::UsGam("string is not ASCII"))
    }

    /// Little-endian 16-bit words at `address`. A `count` whose byte length overflows `usize` is
    /// an error.
    pub fn halfwords(&self, address: u32, count: usize) -> Result<Vec<u16>, FrameError> {
        let len = count
            .checked_mul(2)
            .ok_or(FrameError::UsGam("halfword count too large"))?;
        Ok(self
            .bytes_at(address, len)?
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect())
    }

    /// Little-endian 32-bit words at `address`. A `count` whose byte length overflows `usize` is
    /// an error.
    pub fn words(&self, address: u32, count: usize) -> Result<Vec<u32>, FrameError> {
        let len = count
            .checked_mul(4)
            .ok_or(FrameError::UsGam("word count too large"))?;
        Ok(self
            .bytes_at(address, len)?
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect())
    }
}

/// The entries of [`addr::FLASH_LEVELS`] before the first `-1`; a table without one within
/// [`FLASH_LEVELS_MAX`] entries is an error.
fn read_flash_levels(exe: &UsGam<'_>) -> Result<Vec<i16>, FrameError> {
    let words = exe.halfwords(addr::FLASH_LEVELS, FLASH_LEVELS_MAX * 2)?;
    let entries: Vec<i16> = words.iter().step_by(2).map(|w| w.cast_signed()).collect();
    let end = entries
        .iter()
        .position(|&e| e == -1)
        .ok_or(FrameError::UsGam(
            "flash level table without its -1 end marker",
        ))?;
    Ok(entries.get(..end).unwrap_or(&[]).to_vec())
}

/// The tables of US.GAM the frame uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tables {
    /// 4096 sine values.
    pub sine: Vec<i16>,
    /// Rotation part of the MATRIX template, row-major.
    pub rotation: [i16; 9],
    /// Translation part of the template.
    pub translation: [i32; 3],
    /// 4-pixel pattern -> 4 nibbles.
    pub glyph_nibbles: [u16; 16],
    /// Icon character codes.
    pub icon_codes: [u8; 15],
    /// Icon image row offsets.
    pub icon_rows: [u8; 8],
    /// Words 1..=4 of the packet at `0x00074B40`.
    pub term_move_words: [u32; 4],
    /// Header and 4 words of the packet at `0x00074B2C`.
    pub term_end: [u32; 5],
    /// The WAD name format string.
    pub wad_format: String,
    /// The WAD name suffix.
    pub wad_suffix: String,
    /// The string table name.
    pub strings_name: String,
    /// The three image names.
    pub ttl1_name: String,
    /// See [`Tables::ttl1_name`].
    pub ttl2_name: String,
    /// See [`Tables::ttl1_name`].
    pub fl3_name: String,
    /// `FE5_TTL3.IMG`, the lightning image of the effect (task 011).
    pub ttl3_name: String,
    /// The lightning brightness shifts before their `-1` end marker (task 011).
    pub flash_levels: Vec<i16>,
    /// The string-table names indexed by the selected language (task 011, handoff only).
    pub string_table_names: Vec<String>,
}

impl Tables {
    /// Reads every table.
    pub fn read(exe: &UsGam<'_>) -> Result<Self, FrameError> {
        let sine = exe
            .halfwords(addr::SINE, 4096)?
            .into_iter()
            .map(u16::cast_signed)
            .collect();
        let m = exe.halfwords(addr::MATRIX, 9)?;
        let t = exe.words(addr::MATRIX + 20, 3)?;
        let mut rotation = [0i16; 9];
        for (dst, src) in rotation.iter_mut().zip(m) {
            *dst = src.cast_signed();
        }
        let mut translation = [0i32; 3];
        for (dst, src) in translation.iter_mut().zip(t) {
            *dst = src.cast_signed();
        }
        let mut glyph_nibbles = [0u16; 16];
        glyph_nibbles.copy_from_slice(&exe.halfwords(addr::GLYPH_NIBBLES, 16)?);
        let mut icon_codes = [0u8; 15];
        icon_codes.copy_from_slice(exe.bytes_at(addr::ICON_CODES, 15)?);
        let mut icon_rows = [0u8; 8];
        icon_rows.copy_from_slice(exe.bytes_at(addr::ICON_ROWS, 8)?);
        let mut term_move_words = [0u32; 4];
        term_move_words.copy_from_slice(&exe.words(addr::TERM_MOVE + 4, 4)?);
        let mut term_end = [0u32; 5];
        term_end.copy_from_slice(&exe.words(addr::TERM_END, 5)?);
        Ok(Self {
            sine,
            rotation,
            translation,
            glyph_nibbles,
            icon_codes,
            icon_rows,
            term_move_words,
            term_end,
            wad_format: exe.c_string(addr::WAD_FORMAT)?,
            wad_suffix: exe.c_string(addr::WAD_SUFFIX)?,
            strings_name: exe.c_string(addr::STRINGS_NAME)?,
            ttl1_name: exe.c_string(addr::TTL1_NAME)?,
            ttl2_name: exe.c_string(addr::TTL2_NAME)?,
            fl3_name: exe.c_string(addr::FL3_NAME)?,
            ttl3_name: exe.c_string(addr::TTL3_NAME)?,
            flash_levels: read_flash_levels(exe)?,
            string_table_names: (0..STRING_TABLE_COUNT as u32)
                .map(|k| exe.c_string(addr::STRING_TABLE_NAMES + k * STRING_TABLE_STRIDE))
                .collect::<Result<_, _>>()?,
        })
    }

    /// The brightness shift of flash state `state` (entry `state - 1`), `None` past the table's
    /// end marker.
    pub fn flash_level(&self, state: u8) -> Option<i16> {
        self.flash_levels
            .get(usize::from(state).checked_sub(1)?)
            .copied()
    }

    /// The sine value at `index & 0xFFF`.
    pub fn sin(&self, index: i32) -> i16 {
        let i = usize::try_from(index & 0xfff).unwrap_or(0);
        self.sine.get(i).copied().unwrap_or(0)
    }

    /// The WAD name `fn_00017644(1, 0, 1, 3)` builds (arguments from `fn_00027898` for state 8:
    /// bytes 1 and 0 at `0x000844C1/2`, halfword 1 at `0x000844C4` and format 3 at `0x000844C3`).
    pub fn wad_name(&self, p1: u32, p2: u32, p3: u32) -> Result<String, FrameError> {
        if self.wad_format != "T%1dI%1dM%03d" {
            return Err(FrameError::UsGam("WAD name format differs"));
        }
        Ok(format!("T{p1:01}I{p2:01}M{p3:03}{}", self.wad_suffix))
    }
}
