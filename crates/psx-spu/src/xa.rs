//! CD-ROM XA stereo 4-bit, 37.8 kHz ADPCM and the psx-spx 7:6 zigzag resampler.
//! The decoder accepts the 18 sound groups after the raw sector subheader. History and
//! interpolation phase span sectors; routing/filter selection belongs to the CD owner.
#![allow(clippy::indexing_slicing)]
use std::fmt;
/// A rejected XA sector payload. No predictor or interpolation state changes on rejection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Exactly 2304 sound-group bytes are required.
    Length(usize),
    /// Only stereo, 37.8 kHz, 4-bit, without emphasis is implemented.
    Coding(u8),
    /// The repeated sound-group parameter copies disagree.
    Header(usize),
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "XA ADPCM: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Decoder history for one uninterrupted CD stream, initially silent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoder {
    history: [[i32; 2]; 2],
    ring: [[i16; 2]; 32],
    position: usize,
    sixstep: u8,
}
impl Default for Decoder {
    fn default() -> Self {
        Self {
            history: [[0; 2]; 2],
            ring: [[0; 2]; 32],
            position: 0,
            sixstep: 6,
        }
    }
}
impl Decoder {
    /// Decode one selected audio sector and append 2352 stereo frames at 44.1 kHz.
    /// Coefficients and per-product arithmetic shifts follow psx-spx CDROM Format.
    pub fn decode(
        &mut self,
        coding: u8,
        groups: &[u8],
        out: &mut Vec<[i16; 2]>,
    ) -> Result<(), Error> {
        if coding != 1 {
            return Err(Error::Coding(coding));
        }
        if groups.len() != 2304 {
            return Err(Error::Length(groups.len()));
        }
        for (n, g) in groups.chunks_exact(128).enumerate() {
            if g[..4] != g[4..8] || g[8..12] != g[12..16] {
                return Err(Error::Header(n));
            }
        }
        const FILTER: [(i32, i32); 4] = [(0, 0), (60, 0), (115, -52), (98, -55)];
        for g in groups.chunks_exact(128) {
            for block in 0..4 {
                for j in 0..28 {
                    let mut pair = [0; 2];
                    for (side, sample) in pair.iter_mut().enumerate() {
                        let h = g[4 + block * 2 + side];
                        let shift = if h & 15 > 12 { 9 } else { h & 15 };
                        let (a, b) = FILTER[usize::from((h >> 4) & 3)];
                        let nibble = (g[16 + block + j * 4] >> (side * 4)) & 15;
                        let input = i32::from(((u16::from(nibble)) << 12) as i16) >> shift;
                        let [old, older] = self.history[side];
                        let value =
                            (input + ((old * a + older * b + 32) >> 6)).clamp(-32768, 32767);
                        self.history[side] = [value, old];
                        *sample = value as i16;
                    }
                    self.ring[self.position] = pair;
                    self.position = (self.position + 1) & 31;
                    self.sixstep -= 1;
                    if self.sixstep == 0 {
                        self.sixstep = 6;
                        for phase in 0..7 {
                            let mut pair = [0; 2];
                            for (side, sample) in pair.iter_mut().enumerate() {
                                let sum: i32 = ZIGZAG
                                    .iter()
                                    .enumerate()
                                    .map(|(i, row)| {
                                        (i32::from(
                                            self.ring[self.position.wrapping_sub(i + 1) & 31][side],
                                        ) * row[phase])
                                            >> 15
                                    })
                                    .sum();
                                *sample = sum.clamp(-32768, 32767) as i16;
                            }
                            out.push(pair);
                        }
                    }
                }
            }
        }
        Ok(())
    }
}
const ZIGZAG: [[i32; 7]; 29] = [
    [0, 0, 0, 0, -1, 2, -5],
    [0, 0, 0, -1, 3, -8, 17],
    [0, 0, -1, 3, -8, 16, -35],
    [0, -2, 3, -8, 17, -35, 70],
    [0, 0, -2, 6, -16, 43, -23],
    [-2, 3, -5, 5, 10, 26, -68],
    [10, -19, 31, -27, 107, -235, 347],
    [-34, 60, -74, 166, -365, 635, -839],
    [65, -75, 179, -424, 848, -1352, 2062],
    [-84, 162, -402, 882, -1571, 2810, -4681],
    [52, -227, 689, -1471, 3021, -5882, 15367],
    [9, 306, -926, 2488, -6016, 21472, 21472],
    [-266, -67, 1272, -4532, 26516, 15367, -5882],
    [1024, -615, -1446, 29883, 9036, -4681, 2810],
    [-2680, 3229, 31033, 3229, -2680, 2062, -1352],
    [9036, 29883, -1446, -615, 1024, -839, 635],
    [26516, -4532, 1272, -67, -266, 347, -235],
    [-6016, 2488, -926, 306, 9, -68, 26],
    [3021, -1471, 689, -227, 52, -23, 43],
    [-1571, 882, -402, 162, -84, 70, -35],
    [848, -424, 179, -75, 65, -35, 16],
    [-365, 166, -74, 60, -34, 17, -8],
    [107, -27, 31, -19, 10, -5, 2],
    [10, 5, -5, 3, -1, 0, 0],
    [-16, 6, -2, 0, 0, 0, 0],
    [17, -8, 3, -2, 1, 0, 0],
    [-8, 3, -1, 0, 0, 0, 0],
    [3, -1, 0, 0, 0, 0, 0],
    [-1, 0, 0, 0, 0, 0, 0],
];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    #[test]
    fn stereo_signs_rate_and_continuity() {
        let mut sector = vec![0x08; 2304];
        for g in sector.chunks_exact_mut(128) {
            g[16..].fill(0xf1);
        }
        let mut d = Decoder::default();
        let mut out = Vec::new();
        d.decode(1, &sector, &mut out).unwrap();
        assert_eq!(out.len(), 2352);
        assert!(out.iter().skip(100).all(|p| p[0] > 0 && p[1] < 0));
        let mut second = Vec::new();
        d.decode(1, &sector, &mut second).unwrap();
        assert_eq!(second.len(), 2352);
        assert!(second.iter().all(|p| p[0] > 0 && p[1] < 0));
    }
    #[test]
    fn malformed_input_keeps_history_and_output() {
        let mut d = Decoder::default();
        let before = d.clone();
        let mut out = vec![[1, 2]];
        assert_eq!(d.decode(0, &[0; 2304], &mut out), Err(Error::Coding(0)));
        assert_eq!(d.decode(1, &[0; 2303], &mut out), Err(Error::Length(2303)));
        let mut data = [0; 2304];
        data[128 + 4] = 1;
        assert_eq!(d.decode(1, &data, &mut out), Err(Error::Header(1)));
        assert_eq!(d, before);
        assert_eq!(out, [[1, 2]]);
    }
}
