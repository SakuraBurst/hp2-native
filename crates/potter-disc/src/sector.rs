//! Raw CD-XA Mode 2 sectors of the BIN and the checks applied to every Form 1 sector read.
//!
//! Layout and EDC as in the accepted task-001 reader `tools/inspect_psx_disc.py`
//! (`check_mode2_sector`, `read_form1_block`, `compute_edc`), whose sources are PSX-SPX
//! "CDROM Sector Encoding" / `adjust_edc` and libcdio `sector.h`:
//!
//! | Raw bytes | Meaning |
//! |---|---|
//! | `0x000..0x00C` | sync `00 FF FF FF FF FF FF FF FF FF FF 00` |
//! | `0x00C..0x00F` | BCD minute, second, frame of absolute sector `LBA + 150` (the BIN starts at 00:02:00) |
//! | `0x00F` | mode, must be 2 |
//! | `0x010..0x014` | CD-XA subheader: file number, channel, submode, coding info |
//! | `0x014..0x018` | copy of the subheader, must be equal |
//! | `0x018..0x818` | Form 1 user data, 2048 bytes (submode bit `0x20` clear) |
//! | `0x818..0x81C` | EDC over `0x010..0x818`, little-endian |

use crate::error::SectorProblem;

/// Bytes of one raw sector in the BIN.
pub const RAW_SECTOR_SIZE: usize = 2352;

/// Bytes of Form 1 user data per sector: one ISO 9660 logical block.
pub const FORM1_DATA_SIZE: usize = 2048;

/// The absolute sector number of BIN sector 0 (00:02:00).
pub const BIN_FIRST_ABSOLUTE_SECTOR: u32 = 150;

const SYNC: [u8; 12] = [
    0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00,
];
const HEADER_MSF_OFFSET: usize = 0x00C;
const MODE_OFFSET: usize = 0x00F;
const SUBHEADER_OFFSET: usize = 0x010;
const SUBHEADER_COPY_OFFSET: usize = 0x014;
const USER_DATA_OFFSET: usize = 0x018;
const FORM1_EDC_OFFSET: usize = 0x818;
const SUBMODE_FORM2: u8 = 0x20;
const SECTORS_PER_MINUTE: u32 = 4500;
const SECTORS_PER_SECOND: u32 = 75;
const RAW_SECTOR_SIZE_U64: u64 = 2352;

/// The four CD-XA subheader bytes: file number, channel number, submode, coding information.
pub type Subheader = [u8; 4];

/// The raw BIN offset of byte `block_offset` of the Form 1 user data of `lba`, or `None` when it
/// does not fit in `u64`.
pub fn raw_offset(lba: u32, block_offset: usize) -> Option<u64> {
    u64::from(lba)
        .checked_mul(RAW_SECTOR_SIZE_U64)?
        .checked_add(u64::try_from(USER_DATA_OFFSET).ok()?)?
        .checked_add(u64::try_from(block_offset).ok()?)
}

/// The raw BIN offset of the first byte of raw sector `lba`.
pub(crate) fn sector_start(lba: u32) -> Option<u64> {
    u64::from(lba).checked_mul(RAW_SECTOR_SIZE_U64)
}

/// Checks a raw sector as a Mode 2 Form 1 sector of `lba`: sync, header MSF, mode, equal
/// subheader copies, Form 1, EDC, in this order. Returns the subheader and the user data.
pub(crate) fn check_form1(
    raw: &[u8; RAW_SECTOR_SIZE],
    lba: u32,
) -> Result<(Subheader, &[u8; FORM1_DATA_SIZE]), SectorProblem> {
    let subheader = check_mode2(raw, lba, false)?;
    let data = raw
        .get(USER_DATA_OFFSET..)
        .and_then(<[u8]>::first_chunk::<FORM1_DATA_SIZE>)
        .unwrap_or(&[0; FORM1_DATA_SIZE]);
    Ok((subheader, data))
}

/// Mode 2 stream sector, preserving either Form 1 or Form 2 user data.
pub(crate) fn check_mode2(
    raw: &[u8; RAW_SECTOR_SIZE],
    lba: u32,
    allow_form2: bool,
) -> Result<Subheader, SectorProblem> {
    if chunk::<12>(raw, 0) != SYNC {
        return Err(SectorProblem::Sync);
    }
    let found_msf = chunk::<3>(raw, HEADER_MSF_OFFSET);
    let expected_msf = expected_header_msf(lba);
    if expected_msf != Some(found_msf) {
        return Err(SectorProblem::HeaderMsf {
            found: found_msf,
            expected: expected_msf,
        });
    }
    let [mode] = chunk::<1>(raw, MODE_OFFSET);
    if mode != 2 {
        return Err(SectorProblem::Mode { found: mode });
    }
    let subheader = chunk::<4>(raw, SUBHEADER_OFFSET);
    let copy = chunk::<4>(raw, SUBHEADER_COPY_OFFSET);
    if subheader != copy {
        return Err(SectorProblem::SubheaderCopy { subheader, copy });
    }
    let [_, _, submode, _] = subheader;
    if submode & SUBMODE_FORM2 != 0 && !allow_form2 {
        return Err(SectorProblem::NotForm1 { submode });
    }
    let edc_offset = if submode & SUBMODE_FORM2 != 0 {
        2348
    } else {
        FORM1_EDC_OFFSET
    };
    let stored = u32::from_le_bytes(chunk::<4>(raw, edc_offset));
    let computed = compute_edc(raw.get(SUBHEADER_OFFSET..edc_offset).unwrap_or_default());
    if stored != computed {
        return Err(SectorProblem::Edc { stored, computed });
    }
    Ok(subheader)
}

/// The BCD minute, second and frame bytes of absolute sector `lba + 150`, or `None` beyond
/// minute 99.
pub(crate) fn expected_header_msf(lba: u32) -> Option<[u8; 3]> {
    let absolute = lba.checked_add(BIN_FIRST_ABSOLUTE_SECTOR)?;
    let minute = absolute.checked_div(SECTORS_PER_MINUTE)?;
    let rest = absolute.checked_rem(SECTORS_PER_MINUTE)?;
    let second = rest.checked_div(SECTORS_PER_SECOND)?;
    let frame = rest.checked_rem(SECTORS_PER_SECOND)?;
    if minute > 99 {
        return None;
    }
    Some([bcd(minute)?, bcd(second)?, bcd(frame)?])
}

/// `value` below 100 as two BCD digits.
fn bcd(value: u32) -> Option<u8> {
    let tens = u8::try_from(value.checked_div(10)?).ok()?;
    let ones = u8::try_from(value.checked_rem(10)?).ok()?;
    tens.checked_mul(16)?.checked_add(ones)
}

/// The CD-ROM EDC (reflected CRC-32 with polynomial `0xD8018001`, initial value 0) of `data`.
pub(crate) fn compute_edc(data: &[u8]) -> u32 {
    data.iter().fold(0, |edc, &byte| {
        let x = edc ^ u32::from(byte);
        let [low, ..] = x.to_le_bytes();
        let entry = EDC_TABLE.get(usize::from(low)).copied().unwrap_or_default();
        x.wrapping_shr(8) ^ entry
    })
}

const EDC_POLYNOMIAL: u32 = 0xD801_8001;

/// `EDC_TABLE[i]`: `i` shifted right eight times, XORed with the polynomial after every shift
/// that drops a set bit.
const EDC_TABLE: [u32; 256] = edc_table();

// Evaluated at compile time: the index stays below 256 and the counters cannot overflow, so a
// violation would stop the build rather than panic at run time.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
const fn edc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index: usize = 0;
    let mut value: u32 = 0;
    while index < 256 {
        let mut x = value;
        let mut bit = 0;
        while bit < 8 {
            let carry = x & 1;
            x >>= 1;
            if carry != 0 {
                x ^= EDC_POLYNOMIAL;
            }
            bit += 1;
        }
        table[index] = x;
        index += 1;
        value += 1;
    }
    table
}

/// `N` bytes of `bytes` from `offset`; zeros when the range is outside (never for the callers'
/// constant offsets).
fn chunk<const N: usize>(bytes: &[u8], offset: usize) -> [u8; N] {
    bytes
        .get(offset..)
        .and_then(<[u8]>::first_chunk::<N>)
        .copied()
        .unwrap_or([0; N])
}

#[cfg(test)]
mod tests {
    use super::{bcd, compute_edc, expected_header_msf, raw_offset};

    /// Bit-by-bit EDC without a table, written from the same definition.
    fn bitwise_edc(data: &[u8]) -> u32 {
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

    #[test]
    fn edc_table_matches_bitwise_definition() {
        let data: Vec<u8> = (0..=255).chain((0..=255).rev()).collect();
        assert_eq!(compute_edc(&data), bitwise_edc(&data));
        assert_eq!(compute_edc(&[]), 0);
        assert_eq!(compute_edc(b"\x01"), bitwise_edc(b"\x01"));
    }

    #[test]
    fn header_msf_is_bcd_of_lba_plus_150() {
        assert_eq!(expected_header_msf(0), Some([0x00, 0x02, 0x00]));
        assert_eq!(expected_header_msf(16), Some([0x00, 0x02, 0x16]));
        assert_eq!(expected_header_msf(1280), Some([0x00, 0x19, 0x05]));
        // Absolute sector 449 999 = 99:59:74, the last one with a two-digit minute.
        assert_eq!(expected_header_msf(449_849), Some([0x99, 0x59, 0x74]));
        assert_eq!(expected_header_msf(449_850), None);
        assert_eq!(expected_header_msf(u32::MAX), None);
        assert_eq!(bcd(45), Some(0x45));
    }

    #[test]
    fn raw_offsets_follow_the_sector_layout() {
        assert_eq!(raw_offset(0, 0), Some(0x18));
        assert_eq!(raw_offset(1280, 0), Some(3_010_584));
        assert_eq!(
            raw_offset(u32::MAX, 0),
            Some(u64::from(u32::MAX) * 2352 + 0x18)
        );
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod stream_tests078 {
    use super::*;
    #[test]
    fn form2_edc_subheaders_and_position_are_checked() {
        let mut raw = [0; RAW_SECTOR_SIZE];
        raw[..12].copy_from_slice(&SYNC);
        raw[12..15].copy_from_slice(&[0, 2, 0]);
        raw[15] = 2;
        raw[16..20].copy_from_slice(&[1, 1, 0x64, 1]);
        raw[20..24].copy_from_slice(&[1, 1, 0x64, 1]);
        let edc = compute_edc(&raw[16..2348]);
        raw[2348..].copy_from_slice(&edc.to_le_bytes());
        assert!(matches!(check_mode2(&raw, 0, true), Ok([1, 1, 0x64, 1])));
        assert!(matches!(
            check_form1(&raw, 0),
            Err(SectorProblem::NotForm1 { .. })
        ));
        raw[100] ^= 1;
        assert!(matches!(
            check_mode2(&raw, 0, true),
            Err(SectorProblem::Edc { .. })
        ));
        raw[20] ^= 1;
        assert!(matches!(
            check_mode2(&raw, 0, true),
            Err(SectorProblem::SubheaderCopy { .. })
        ));
        assert!(matches!(
            check_mode2(&raw, 1, true),
            Err(SectorProblem::HeaderMsf { .. })
        ));
    }
}
