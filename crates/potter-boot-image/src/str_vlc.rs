//! SLUS1015AC table expansion and1015F8's version-two STR VLC branch.
//! Source tables are supplied from the user's executable; no game bytes are embedded here.
#![allow(clippy::as_conversions, clippy::arithmetic_side_effects)]
use std::fmt;
/// A malformed or unsupported compressed frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The source table did not contain108 run/level byte pairs.
    Table,
    /// Input ended before a required bit or header.
    Truncated(usize),
    /// Unsupported bitstream version.
    Version(u16),
    /// Invalid MDEC command or quantization header.
    Header,
    /// Expansion exceeds the command count or SLUS allocation.
    Size,
    /// A selected source table offset is outside its expanded payload.
    Code(u32),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SLUS VLC: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Expanded source scratchpad table, created exactly as1015AC.
pub struct Table {
    codes: [u16; 216],
}
/// One MDEC command and DMA0 parameter stream.
#[derive(Debug)]
pub struct Decoded {
    /// Original3800 command; DecDCTin107CFC subsequently selects RGB24.
    pub command: u32,
    /// Parameter words, padded with sourceFE00 halfwords to the declared length.
    pub words: Vec<u32>,
    /// Complete DC/EOB blocks preceding the end marker.
    pub blocks: usize,
}
impl Table {
    /// Expand the216 bytes addressed by SLUS1015B4.
    pub fn new(pairs: &[u8]) -> Result<Self, Error> {
        if pairs.len() != 216 {
            return Err(Error::Table);
        }
        let mut codes = [0; 216];
        for (i, pair) in pairs.chunks_exact(2).enumerate() {
            let run = u16::from(*pair.first().ok_or(Error::Table)?);
            let level = u16::from(*pair.get(1).ok_or(Error::Table)?);
            if run > 63 {
                return Err(Error::Table);
            }
            *codes.get_mut(i * 2).ok_or(Error::Table)? = (run << 10) | level;
            *codes.get_mut(i * 2 + 1).ok_or(Error::Table)? =
                (run << 10) | (level.wrapping_neg() & 1023);
        }
        Ok(Self { codes })
    }
    fn lookup(&self, v: u32, index: u32, bits: u32) -> Result<(u16, u32), Error> {
        if index & 1 != 0 {
            return Err(Error::Code(v));
        }
        Ok((
            *self.codes.get((index / 2) as usize).ok_or(Error::Code(v))?,
            bits,
        ))
    }
    fn ac(&self, v: u32) -> Result<(u16, u32), Error> {
        if v & 0x80000000 != 0 {
            if v & 0x40000000 == 0 {
                return Ok((0xFE00, 2));
            }
            return Ok((if v & 0x20000000 != 0 { 1023 } else { 1 }, 3));
        }
        if v & 0x40000000 != 0 {
            if v & 0x20000000 != 0 {
                return Ok((if v & 0x10000000 != 0 { 0x7FF } else { 0x401 }, 4));
            }
            if v & 0x10000000 != 0 {
                return Ok((if v & 0x8000000 != 0 { 0xBFF } else { 0x801 }, 5));
            }
            return Ok((if v & 0x8000000 != 0 { 0x3FE } else { 2 }, 5));
        }
        if v & 0x20000000 != 0 {
            return if v.wrapping_shl(3) & 0xC0000000 != 0 {
                self.lookup(v, 0x19C + ((v >> 25) & 14), 6)
            } else {
                self.lookup(v, 0x180 + ((v >> 22) & 30), 9)
            };
        }
        let leading = v.leading_zeros();
        if v >> 26 == 1 {
            return Ok((((v >> 10) & 65535) as u16, 22));
        }
        if leading == 32 {
            return Err(Error::Code(v));
        }
        let shifted = v.wrapping_shl(leading);
        if v >> 26 > 1 {
            return self.lookup(
                v,
                ((shifted >> 27) & 14) + ((leading - 3) << 4),
                leading + 4,
            );
        }
        if leading > 6 {
            return self.lookup(
                v,
                ((shifted >> 25) & 62) + ((leading - 6) << 6),
                leading + 6,
            );
        }
        self.lookup(v, 0x20 + ((shifted >> 26) & 30), 11)
    }
    /// Decode only the proven version-two branch; invalid input returns a typed position boundary.
    pub fn decode_v2(&self, payload: &[u8]) -> Result<Decoded, Error> {
        let command = u32::from_le_bytes(
            payload
                .get(..4)
                .ok_or(Error::Truncated(0))?
                .try_into()
                .map_err(|_| Error::Truncated(0))?,
        );
        let q = u16::from_le_bytes(
            payload
                .get(4..6)
                .ok_or(Error::Truncated(0))?
                .try_into()
                .map_err(|_| Error::Truncated(0))?,
        );
        let version = u16::from_le_bytes(
            payload
                .get(6..8)
                .ok_or(Error::Truncated(0))?
                .try_into()
                .map_err(|_| Error::Truncated(0))?,
        );
        if version != 2 {
            return Err(Error::Version(version));
        }
        if command >> 16 != 0x3800 || q > 63 {
            return Err(Error::Header);
        }
        let count = (command & 65535) as usize;
        if count
            .checked_mul(4)
            .and_then(|n| n.checked_add(4))
            .is_none_or(|n| n > 0x25800)
        {
            return Err(Error::Size);
        }
        let mut bits = Bits {
            bytes: payload.get(8..).ok_or(Error::Truncated(0))?,
            at: 0,
        };
        let mut codes = Vec::with_capacity(count * 2);
        let mut blocks = 0usize;
        loop {
            let dc = bits.get(10)? as u16;
            if dc == 511 {
                break;
            }
            codes.push(dc | (q << 10));
            blocks += 1;
            loop {
                // The MIPS pipeline prefetches32 bits, but a prefix can consume as few
                // as two. Unconsumed lanes beyond this packet cannot determine its code.
                let (lookahead, available) = bits.prefix32()?;
                let (code, n) = self.ac(lookahead).map_err(|e| {
                    if available < 32 {
                        Error::Truncated(bits.at + available as usize + 64)
                    } else {
                        e
                    }
                })?;
                bits.get(n)?;
                codes.push(code);
                if codes.len() > count * 2 {
                    return Err(Error::Size);
                }
                if code == 0xFE00 {
                    break;
                }
            }
        }
        if codes.len() > count * 2 {
            return Err(Error::Size);
        }
        codes.resize(count * 2, 0xFE00);
        let words = codes
            .chunks_exact(2)
            .map(|p| {
                u32::from(*p.first().unwrap_or(&0)) | (u32::from(*p.get(1).unwrap_or(&0)) << 16)
            })
            .collect();
        Ok(Decoded {
            command,
            words,
            blocks,
        })
    }
}
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    fn prefix32(&self) -> Result<(u32, u32), Error> {
        let available = self
            .bytes
            .len()
            .checked_mul(8)
            .ok_or(Error::Size)?
            .saturating_sub(self.at)
            .min(32) as u32;
        if available == 0 {
            return Err(Error::Truncated(self.at + 64));
        }
        let prefix = self.peek(available)?;
        Ok((
            if available == 32 {
                prefix
            } else {
                prefix << (32 - available)
            },
            available,
        ))
    }
    fn peek(&self, n: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for offset in 0..n as usize {
            let bit = self.at.checked_add(offset).ok_or(Error::Size)?;
            // SLUS swaps halfwords in each LW; bits are MSB-first inside each LE halfword.
            let byte = bit / 16 * 2 + (1 - (bit % 16) / 8);
            let b = *self.bytes.get(byte).ok_or(Error::Truncated(bit + 64))?;
            v = (v << 1) | u32::from((b >> (7 - (bit % 8))) & 1);
        }
        Ok(v)
    }
    fn get(&mut self, n: u32) -> Result<u32, Error> {
        let v = self.peek(n)?;
        self.at = self.at.checked_add(n as usize).ok_or(Error::Size)?;
        Ok(v)
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn unsupported_and_truncated_streams_do_not_guess() {
        let t = Table::new(&[0; 216]).unwrap();
        assert_eq!(t.decode_v2(&[]).unwrap_err(), Error::Truncated(0));
        let mut p = vec![0; 16];
        p.get_mut(..4)
            .unwrap()
            .copy_from_slice(&0x38000001u32.to_le_bytes());
        assert_eq!(t.decode_v2(&p).unwrap_err(), Error::Version(0));
        *p.get_mut(6).unwrap() = 2;
        assert!(matches!(
            t.decode_v2(&p),
            Err(Error::Code(_) | Error::Truncated(0) | Error::Size)
        ));
        assert!(matches!(Table::new(&[0; 214]), Err(Error::Table)));
    }
    #[test]
    fn short_prefetch_preserves_consumed_bit_validation() {
        let table = Table::new(&[0; 216]).unwrap();
        let packet = |bits: &str| {
            let mut bytes = 0x38000001u32.to_le_bytes().to_vec();
            bytes.extend_from_slice(&[0, 0, 2, 0]);
            for part in bits.as_bytes().chunks_exact(16) {
                let mut value = 0u16;
                for bit in part {
                    value = (value << 1) | u16::from(*bit == b'1');
                }
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes
        };
        // Only32 bits follow the header: a valid two-bit EOB has less than32-bit lookahead.
        let valid = packet("00000000001001111111110000000000");
        assert_eq!(table.decode_v2(&valid).unwrap().words, [0xFE000000]);
        // DC plus the escape prefix exactly fill16 bits. The16-bit escape value is missing.
        let truncated = packet("0000000000000001");
        assert!(matches!(
            table.decode_v2(&truncated),
            Err(Error::Truncated(_))
        ));
    }
    #[test]
    fn one_dc_eob_and_end_marker() {
        let t = Table::new(&[0; 216]).unwrap();
        let bits = format!("{:010b}10{:010b}{}", 0, 511, "0".repeat(42));
        let mut p = 0x38000001u32.to_le_bytes().to_vec();
        p.extend_from_slice(&[0, 0, 2, 0]);
        for part in bits.as_bytes().chunks_exact(16) {
            let mut v = 0u16;
            for b in part {
                v = (v << 1) | u16::from(*b == b'1');
            }
            p.extend_from_slice(&v.to_le_bytes());
        }
        let d = t.decode_v2(&p).unwrap();
        assert_eq!(d.blocks, 1);
        assert_eq!(d.words, [0xFE000000]);
    }
}
