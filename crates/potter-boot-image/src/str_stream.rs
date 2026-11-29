//! The reached SLUS libcd St ring: 107520..107AC4, 10833C and 10843C.
//! Headers occupy 32-byte entries; compressed chunks occupy 2016 bytes per entry.
//! Only the source's ordered, channel-zero video branch is implemented. A malformed
//! sequence is a typed boundary rather than an invented frame or a padded payload.
#![allow(clippy::arithmetic_side_effects, clippy::as_conversions)]
use std::fmt;
/// An unimplemented or malformed St ring operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Wrong packet size or video discriminator.
    Packet,
    /// Unsupported stream type (header bits 10..14).
    Channel(u16),
    /// Invalid chunk index/count or a discontinuous frame.
    Sequence,
    /// The next contiguous allocation would overwrite an unreleased frame.
    Full,
    /// Release used an old or foreign handle.
    Handle,
    /// Host size calculation overflowed.
    Size,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SLUS St ring: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Header and compressed bytes borrowed by StGetNext, until StFreeRing.
#[derive(Debug)]
pub struct Frame {
    /// Source frame ordinal at header +8.
    pub number: u32,
    /// Width and height at +16/+18.
    pub size: [u16; 2],
    /// Compressed data, including the source's MDEC command/header.
    pub payload: Vec<u8>,
    handle: Handle,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Handle {
    index: usize,
    generation: u64,
}
#[derive(Debug)]
struct Entry {
    status: u16,
    generation: u64,
    count: usize,
    header: [u8; 32],
    payload: Vec<u8>,
}
/// Fixed-capacity source ring. Status 1 marks the unused tail before wrapping to entry zero.
#[derive(Debug)]
pub struct Ring {
    entries: Vec<Entry>,
    producer: usize,
    consumer: usize,
    assembling: Option<(usize, u16, u32)>,
    generation: u64,
}
fn u16_at(b: &[u8], at: usize) -> Result<u16, Error> {
    Ok(u16::from_le_bytes(
        b.get(at..at + 2)
            .ok_or(Error::Packet)?
            .try_into()
            .map_err(|_| Error::Packet)?,
    ))
}
fn u32_at(b: &[u8], at: usize) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        b.get(at..at + 4)
            .ok_or(Error::Packet)?
            .try_into()
            .map_err(|_| Error::Packet)?,
    ))
}
impl Ring {
    /// StSetRing's capacity in sector entries, bounded by SLUS 100C48's 64 entries.
    pub fn new(count: usize) -> Result<Self, Error> {
        if !(2..=64).contains(&count) {
            return Err(Error::Size);
        }
        Ok(Self {
            entries: (0..count)
                .map(|_| Entry {
                    status: 0,
                    generation: 0,
                    count: 0,
                    header: [0; 32],
                    payload: Vec::new(),
                })
                .collect(),
            producer: 0,
            consumer: 0,
            assembling: None,
            generation: 0,
        })
    }
    /// Feed exactly the 2048 user bytes of a video sector. Audio never enters this ring.
    pub fn push(&mut self, packet: &[u8]) -> Result<(), Error> {
        if packet.len() != 2048 || u16_at(packet, 0)? != 0x160 {
            return Err(Error::Packet);
        }
        let channel = (u16_at(packet, 2)? >> 10) & 31;
        if channel != 0 {
            return Err(Error::Channel(channel));
        }
        let chunk = u16_at(packet, 4)?;
        let count = usize::from(u16_at(packet, 6)?);
        let number = u32_at(packet, 8)?;
        if count == 0 || count >= self.entries.len() || usize::from(chunk) >= count {
            return Err(Error::Sequence);
        }
        if chunk == 0 {
            if self.assembling.is_some() {
                return Err(Error::Sequence);
            }
            let mut at = self.producer;
            if count >= self.entries.len() - at {
                if self.entries.first().is_none_or(|e| e.status != 0) {
                    return Err(Error::Full);
                }
                if let Some(e) = self.entries.get_mut(at) {
                    e.status = 1;
                }
                at = 0;
            }
            if self
                .entries
                .get(at..at + count)
                .is_none_or(|s| s.iter().any(|e| e.status != 0))
            {
                return Err(Error::Full);
            }
            self.generation = self.generation.wrapping_add(1);
            let e = self.entries.get_mut(at).ok_or(Error::Size)?;
            e.header
                .copy_from_slice(packet.get(..32).ok_or(Error::Packet)?);
            e.status = 3;
            e.count = count;
            e.generation = self.generation;
            e.payload = Vec::with_capacity(count.checked_mul(2016).ok_or(Error::Size)?);
            self.producer = at;
            self.assembling = Some((at, 0, number));
        }
        let (at, next, previous) = self.assembling.ok_or(Error::Sequence)?;
        let e = self.entries.get_mut(at).ok_or(Error::Size)?;
        if next != chunk || previous != number || e.count != count {
            return Err(Error::Sequence);
        }
        e.payload
            .extend_from_slice(packet.get(32..).ok_or(Error::Packet)?);
        self.producer += 1;
        if usize::from(chunk) + 1 == count {
            e.status = 2;
            self.assembling = None;
        } else {
            self.assembling = Some((at, chunk + 1, number));
        }
        Ok(())
    }
    /// StGetNext: only complete status-2 frames are borrowed and become status 4.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self
            .entries
            .get(self.consumer)
            .is_some_and(|e| e.status == 1)
        {
            self.entries
                .get_mut(self.consumer)
                .ok_or(Error::Size)?
                .status = 0;
            self.consumer = 0;
        }
        let e = self.entries.get_mut(self.consumer).ok_or(Error::Size)?;
        if e.status != 2 {
            return Ok(None);
        }
        let frame = Frame {
            number: u32_at(&e.header, 8)?,
            size: [u16_at(&e.header, 16)?, u16_at(&e.header, 18)?],
            payload: e.payload.clone(),
            handle: Handle {
                index: self.consumer,
                generation: e.generation,
            },
        };
        e.status = 4;
        Ok(Some(frame))
    }
    /// StFreeRing: a borrowed complete frame releases precisely its contiguous entries.
    pub fn release(&mut self, frame: &Frame) -> Result<(), Error> {
        let e = self.entries.get(frame.handle.index).ok_or(Error::Handle)?;
        if e.status != 4
            || e.generation != frame.handle.generation
            || frame.handle.index != self.consumer
        {
            return Err(Error::Handle);
        }
        let count = e.count;
        for e in self
            .entries
            .get_mut(self.consumer..self.consumer + count)
            .ok_or(Error::Size)?
        {
            e.status = 0;
            e.payload.clear();
        }
        self.consumer += count;
        Ok(())
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    fn packet(frame: u32, chunk: u16, count: u16) -> Vec<u8> {
        let mut p = vec![0; 2048];
        p[..2].copy_from_slice(&0x160u16.to_le_bytes());
        p[2..4].copy_from_slice(&0x8001u16.to_le_bytes());
        p[4..6].copy_from_slice(&chunk.to_le_bytes());
        p[6..8].copy_from_slice(&count.to_le_bytes());
        p[8..12].copy_from_slice(&frame.to_le_bytes());
        p
    }
    #[test]
    fn complete_frames_wrap_and_stale_release_is_rejected() {
        let mut r = Ring::new(5).unwrap();
        for n in 1..5 {
            r.push(&packet(n, 0, 2)).unwrap();
            assert!(r.next_frame().unwrap().is_none());
            r.push(&packet(n, 1, 2)).unwrap();
            let f = r.next_frame().unwrap().unwrap();
            assert_eq!(f.number, n);
            assert_eq!(f.payload.len(), 4032);
            r.release(&f).unwrap();
            assert_eq!(r.release(&f), Err(Error::Handle));
        }
    }
    #[test]
    fn discontinuity_foreign_channel_truncation_and_full_ring_are_explicit() {
        let mut r = Ring::new(3).unwrap();
        assert_eq!(r.push(&[0; 7]), Err(Error::Packet));
        let mut p = packet(1, 0, 2);
        p[3] = 0x84;
        assert_eq!(r.push(&p), Err(Error::Channel(1)));
        r.push(&packet(1, 0, 2)).unwrap();
        assert_eq!(r.push(&packet(2, 1, 2)), Err(Error::Sequence));
        r.push(&packet(1, 1, 2)).unwrap();
        assert_eq!(r.push(&packet(2, 0, 2)), Err(Error::Full));
    }
}
