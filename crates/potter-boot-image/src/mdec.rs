//! Bounded MDEC command/DMA model for the SLUS RGB24 movie path.
//!
//! Quantization and scale tables come from device commands. IDCT uses signed integer
//! table entries and two transposed passes (`real_idct_core` in psx-spx). YUV uses the
//! documented decimal coefficients as exact rational values, stripping fractions toward
//! negative infinity before saturation. Device fractional precision remains undocumented;
//! this is the psx-spx algorithm, not a claim of bit-exact hardware output.
#![allow(clippy::as_conversions, clippy::arithmetic_side_effects)]
use std::{collections::VecDeque, fmt};
/// A rejected device command or incomplete transfer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Unsupported command word or output mode.
    Command(u32),
    /// Source issued a command before its preceding parameters completed.
    Busy,
    /// A colored command ended inside a six-block macroblock.
    TruncatedBlock,
    /// Quantization/scale commands have not supplied both required tables.
    Tables,
    /// Output FIFO cannot satisfy the requested DMA1 transfer.
    Output {
        /// Requested byte count.
        requested: usize,
        /// Currently available byte count.
        available: usize,
    },
    /// A host transfer size overflowed.
    Size,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MDEC: {self:?}")
    }
}
impl std::error::Error for Error {}
#[derive(Debug)]
struct Pending {
    command: u32,
    remaining: usize,
    words: Vec<u32>,
}
/// A native device with command parameters and a raw output FIFO.
#[derive(Debug, Default)]
pub struct Mdec {
    quant: Option<[[u8; 64]; 2]>,
    scale: Option<[i16; 64]>,
    pending: Option<Pending>,
    output: VecDeque<u8>,
}
impl Mdec {
    /// Abort input/output, retaining the installed quantization and scale tables.
    pub fn reset(&mut self) {
        self.pending = None;
        self.output.clear();
    }
    /// Whether the command still needs parameter words.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    /// Number of raw output bytes available without advancing another device.
    pub fn output_len(&self) -> usize {
        self.output.len()
    }
    /// Latch one command. Only the SLUS RGB24 decode, quant and scale commands are supported.
    pub fn command(&mut self, command: u32) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        let count = match command >> 29 {
            1 if command & 0x1DFF0000 == 0x10000000 => (command & 65535) as usize,
            2 if command == 0x40000001 => 32,
            3 if command == 0x60000000 => 32,
            _ => return Err(Error::Command(command)),
        };
        self.pending = Some(Pending {
            command,
            remaining: count,
            words: Vec::with_capacity(count),
        });
        if count == 0 {
            let p = self.pending.take().ok_or(Error::Busy)?;
            self.finish(p)?;
        }
        Ok(())
    }
    /// DMA0 input. A rejected excess transfer cannot become a second implicit command.
    pub fn dma0(&mut self, words: &[u32]) -> Result<(), Error> {
        let p = self.pending.as_mut().ok_or(Error::Busy)?;
        if words.len() > p.remaining {
            return Err(Error::Size);
        }
        p.words.extend_from_slice(words);
        p.remaining -= words.len();
        if p.remaining == 0 {
            let p = self.pending.take().ok_or(Error::Busy)?;
            self.finish(p)?;
        }
        Ok(())
    }
    fn finish(&mut self, p: Pending) -> Result<(), Error> {
        let bytes: Vec<u8> = p.words.into_iter().flat_map(u32::to_le_bytes).collect();
        match p.command >> 29 {
            2 => {
                let mut quant = self.quant.unwrap_or([[0; 64]; 2]);
                for (bank, chunk) in bytes.chunks_exact(64).enumerate() {
                    quant
                        .get_mut(bank)
                        .ok_or(Error::Size)?
                        .copy_from_slice(chunk);
                }
                self.quant = Some(quant);
            }
            3 => {
                let mut scale = [0; 64];
                for (out, pair) in scale.iter_mut().zip(bytes.chunks_exact(2)) {
                    *out = i16::from_le_bytes(pair.try_into().map_err(|_| Error::Size)?);
                }
                self.scale = Some(scale);
            }
            1 => {
                let quant = self.quant.ok_or(Error::Tables)?;
                let scale = self.scale.ok_or(Error::Tables)?;
                let codes: Vec<u16> = bytes
                    .chunks_exact(2)
                    .map(|b| {
                        u16::from_le_bytes([
                            b.first().copied().unwrap_or(0),
                            b.get(1).copied().unwrap_or(0),
                        ])
                    })
                    .collect();
                let mut input = codes.as_slice();
                while input.first() == Some(&0xFE00) {
                    input = input.get(1..).ok_or(Error::Size)?;
                }
                while !input.is_empty() {
                    let cr = block(&mut input, &quant[1], &scale)?;
                    let cb = block(&mut input, &quant[1], &scale)?;
                    for by in 0..2usize {
                        for bx in 0..2usize {
                            let y = block(&mut input, &quant[0], &scale)?;
                            for py in 0..8usize {
                                for px in 0..8usize {
                                    let ci = (by * 8 + py) / 2 * 8 + (bx * 8 + px) / 2;
                                    let yy = i32::from(*y.get(py * 8 + px).ok_or(Error::Size)?);
                                    let r = i32::from(*cr.get(ci).ok_or(Error::Size)?);
                                    let b = i32::from(*cb.get(ci).ok_or(Error::Size)?);
                                    self.output.extend(yuv_rgb(yy, r, b));
                                }
                            }
                        }
                    }
                    while input.first() == Some(&0xFE00) {
                        input = input.get(1..).ok_or(Error::Size)?;
                    }
                }
            }
            _ => return Err(Error::Command(p.command)),
        }
        Ok(())
    }
    /// Raw FIFO DMA1 read in Y1/Y2/Y3/Y4 block order.
    pub fn dma1(&mut self, bytes: usize) -> Result<Vec<u8>, Error> {
        if bytes > self.output.len() {
            return Err(Error::Output {
                requested: bytes,
                available: self.output.len(),
            });
        }
        Ok(self.output.drain(..bytes).collect())
    }
    /// Reorder one source DMA1 column of RGB24 macroblocks into its 16-pixel-wide RAM strip.
    /// This is the DMA channel's block-address permutation, before SLUS LoadImage.
    pub fn dma1_rgb24_column(&mut self, macroblocks: usize) -> Result<Vec<u8>, Error> {
        let size = macroblocks.checked_mul(768).ok_or(Error::Size)?;
        let raw = self.dma1(size)?;
        let mut out = vec![0; size];
        for mb in 0..macroblocks {
            for block in 0..4usize {
                for y in 0..8usize {
                    let source = mb * 768 + block * 192 + y * 24;
                    let destination = mb * 768 + ((block / 2) * 8 + y) * 48 + (block % 2) * 24;
                    out.get_mut(destination..destination + 24)
                        .ok_or(Error::Size)?
                        .copy_from_slice(raw.get(source..source + 24).ok_or(Error::Size)?);
                }
            }
        }
        Ok(out)
    }
}
// psx-spx yuv_to_rgb: retain the documented decimal coefficients until the
// final channel conversion. No emulator-specific coefficients or readbacks are used.
fn yuv_rgb(y: i32, cr: i32, cb: i32) -> [u8; 3] {
    [
        y * 10_000 + 14_020 * cr,
        y * 10_000 - 3_437 * cb - 7_143 * cr,
        y * 10_000 + 17_720 * cb,
    ]
    .map(|v| (v.div_euclid(10_000).clamp(-128, 127) + 128) as u8)
}
const ZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
fn pop(input: &mut &[u16]) -> Result<u16, Error> {
    let (&v, tail) = input.split_first().ok_or(Error::TruncatedBlock)?;
    *input = tail;
    Ok(v)
}
fn signed10(v: u16) -> i32 {
    i32::from(((v & 1023) << 6) as i16) >> 6
}
fn block(input: &mut &[u16], qt: &[u8; 64], scale: &[i16; 64]) -> Result<[i16; 64], Error> {
    let mut n = pop(input)?;
    while n == 0xFE00 {
        n = pop(input)?;
    }
    let q = i32::from((n >> 10) & 63);
    let mut k = 0usize;
    let mut data = [0i32; 64];
    let mut value = signed10(n) * i32::from(*qt.first().ok_or(Error::Size)?);
    loop {
        let at = if q == 0 {
            k
        } else {
            *ZAG.get(k).ok_or(Error::Size)?
        };
        *data.get_mut(at).ok_or(Error::Size)? =
            if q == 0 { signed10(n) * 2 } else { value }.clamp(-1024, 1023);
        n = pop(input)?;
        k += usize::from(n >> 10) + 1;
        if k > 63 {
            break;
        }
        value = (signed10(n) * i32::from(*qt.get(k).ok_or(Error::Size)?) * q + 4) >> 3;
    }
    for _ in 0..2 {
        let mut result = [0i32; 64];
        for y in 0..8usize {
            for x in 0..8usize {
                let mut sum = 0i64;
                for z in 0..8usize {
                    // 11-bit coefficients and signed 13-bit scale fit comfortably in i64.
                    sum += i64::from(*data.get(y + z * 8).ok_or(Error::Size)?)
                        * i64::from(*scale.get(x + z * 8).ok_or(Error::Size)? >> 3);
                }
                *result.get_mut(x + y * 8).ok_or(Error::Size)? = ((sum + 0xFFF) >> 13) as i32;
            }
        }
        data = result;
    }
    Ok(data.map(|v| v as i16))
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn yuv_decimal_coefficients_signs_and_saturation() {
        assert_eq!(yuv_rgb(0, 1, 0), [129, 127, 128]);
        assert_eq!(yuv_rgb(0, -1, 0), [126, 128, 128]);
        assert_eq!(yuv_rgb(0, 0, 1), [128, 127, 129]);
        assert_eq!(yuv_rgb(1023, 1023, 1023), [255, 68, 255]);
        assert_eq!(yuv_rgb(-1024, -1024, -1024), [0, 187, 0]);
    }
    #[test]
    fn partial_dma_and_bad_commands_are_explicit() {
        let mut d = Mdec::default();
        assert_eq!(d.command(0xE0000000), Err(Error::Command(0xE0000000)));
        d.command(0x60000000).unwrap();
        assert_eq!(d.command(0x40000001), Err(Error::Busy));
        d.dma0(&[0; 16]).unwrap();
        assert!(d.busy());
        d.dma0(&[0; 16]).unwrap();
        assert!(!d.busy());
        assert!(matches!(d.dma1(4), Err(Error::Output { .. })));
        d.command(0x40000001).unwrap();
        assert_eq!(d.dma0(&[0; 33]), Err(Error::Size));
        assert!(d.busy());
    }
    #[test]
    fn neutral_macroblock_and_truncation() {
        let mut d = Mdec::default();
        d.command(0x40000001).unwrap();
        d.dma0(&[0; 32]).unwrap();
        d.command(0x60000000).unwrap();
        d.dma0(&[0; 32]).unwrap();
        d.command(0x32000006).unwrap();
        d.dma0(&[0xFE000000; 6]).unwrap();
        assert_eq!(d.dma1_rgb24_column(1).unwrap(), vec![128; 768]);
        d.command(0x32000001).unwrap();
        assert_eq!(d.dma0(&[0xFE000000]), Err(Error::TruncatedBlock));
    }
}
