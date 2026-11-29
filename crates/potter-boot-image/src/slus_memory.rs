//! SLUS-owned image/BSS/heap bytes, separate from US.GAM and device storage.
//! This is a source-memory component, not a runnable loader or a MIPS interpreter.
#![allow(clippy::as_conversions)]
use std::{fmt, ops::Range};
/// Failure at a specific source memory operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The PlayStation executable header or complete payload differs from the supported executable layout.
    Image,
    /// A source access belongs to another owner or has an unsupported width.
    Address {
        /// Source instruction.
        pc: u32,
        /// Guest address before RAM mirroring.
        address: u32,
        /// Access width.
        width: u8,
    },
    /// A read consumes a byte no completed store or image load established.
    Unknown {
        /// Source instruction.
        pc: u32,
        /// First missing guest byte.
        address: u32,
    },
    /// A host allocation/range overflowed.
    Size,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SLUS memory: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Arguments of the BIOS InitHeap call at 108A94, after the completed crt0 store prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Crt0 {
    /// Original 10519C/1051BC pointer, including KSEG0.
    pub heap: u32,
    /// Original unsigned subtraction, not a host allocation length.
    pub heap_bytes: u32,
    /// Stack pointer selected by 105154..105168.
    pub stack: u32,
    /// SLUS global pointer, distinct from the US.GAM root's globals.
    pub gp: u32,
}
/// Known bytes in the upper 1 MiB of PS1 RAM. Guest RAM mirrors alias this one owner.
#[derive(Debug)]
pub struct Memory {
    bytes: Vec<Option<u8>>,
}
fn word(b: &[u8], at: usize) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(
        b.get(at..at.checked_add(4).ok_or(Error::Size)?)
            .ok_or(Error::Image)?
            .try_into()
            .map_err(|_| Error::Image)?,
    ))
}
impl Memory {
    /// Load the user's PlayStation executable at 100000. Unloaded RAM stays unknown.
    pub fn load(exe: &[u8]) -> Result<Self, Error> {
        if exe.get(..8) != Some(b"PS-X EXE")
            || word(exe, 0x10)? != 0x105130
            || word(exe, 0x18)? != 0x100000
            || word(exe, 0x1c)? != 0x11800
        {
            return Err(Error::Image);
        }
        let payload = exe.get(0x800..0x12000).ok_or(Error::Image)?;
        let mut bytes = vec![None; 0x100000];
        for (to, &from) in bytes.iter_mut().zip(payload) {
            *to = Some(from);
        }
        Ok(Self { bytes })
    }
    fn range(pc: u32, address: u32, width: u8) -> Result<Range<usize>, Error> {
        let fail = || Error::Address { pc, address, width };
        let ram = address & 0x1fff_ffff;
        if ram >= 0x800000 || !matches!(width, 1 | 2 | 4) {
            return Err(fail());
        }
        let physical = ram & 0x1f_ffff;
        let start = physical.checked_sub(0x100000).ok_or_else(fail)? as usize;
        let end = start
            .checked_add(usize::from(width))
            .filter(|&e| e <= 0x100000)
            .ok_or_else(fail)?;
        Ok(start..end)
    }
    /// Read only valid bytes, naming the first missing byte instead of supplying a default.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, Error> {
        let r = Self::range(pc, address, width)?;
        let mut out = [0; 4];
        for (i, b) in self.bytes.get(r).ok_or(Error::Size)?.iter().enumerate() {
            *out.get_mut(i).ok_or(Error::Size)? = b.ok_or(Error::Unknown {
                pc,
                address: address.wrapping_add(i as u32),
            })?;
        }
        Ok(u32::from_le_bytes(out))
    }
    /// A completed source store, preserving byte width and aliasing.
    pub fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Error> {
        let r = Self::range(pc, address, width)?;
        for (dst, src) in self
            .bytes
            .get_mut(r)
            .ok_or(Error::Size)?
            .iter_mut()
            .zip(value.to_le_bytes())
        {
            *dst = Some(src);
        }
        Ok(())
    }
    /// Retires a transferred byte span without supplying replacement bytes.
    pub fn retire(&mut self, address: u32, width: u8) {
        if let Ok(range) = Self::range(0, address, width)
            && let Some(bytes) = self.bytes.get_mut(range)
        {
            bytes.fill(None);
        }
    }
    /// Execute 105130..1051BC through the BIOS InitHeap call boundary.
    /// The saved incoming return address is unknown; it is not invented from a reference run.
    pub fn crt0_prefix(&mut self) -> Result<Crt0, Error> {
        for a in (0x1110b0..0x117330).step_by(4) {
            self.write(0x105140, a, 4, 0)?;
        }
        let top = self.read(0x105158, 0x10fd94, 4)?.wrapping_sub(8);
        let reserve = self.read(0x105180, 0x10fd90, 4)?;
        let size = top.wrapping_sub(reserve).wrapping_sub(0x117330);
        self.write(0x105194, 0x10fa34, 4, size)?;
        self.write(0x1051a0, 0x10fa30, 4, 0x80117330)?;
        self.bytes
            .get_mut(0x1136c..0x11370)
            .ok_or(Error::Size)?
            .fill(None);
        Ok(Crt0 {
            heap: 0x80117334,
            heap_bytes: size,
            stack: top | 0x80000000,
            gp: 0x110f58,
        })
    }
    /// Source 100484: initialize the loader's own bump allocator (separate from BIOS malloc).
    pub fn initialize_main_heap(&mut self) -> Result<(), Error> {
        let start = self.read(0x100494, 0x10fa30, 4)? & 0x07ff_ffff;
        self.write(0x10049c, 0x111114, 4, 0x1fe000)?;
        self.write(0x1004a4, 0x111110, 4, start)?;
        self.write(0x1004a8, 0x111118, 4, start)
    }
    /// Source 100508/1004B4. This preserves guest wrapping; it does not allocate host bytes.
    pub fn allocate(&mut self, bytes: u32) -> Result<u32, Error> {
        let count = bytes.wrapping_add(3) & !3;
        let at = self.read(0x1004b4, 0x111118, 4)?;
        self.write(0x1004c4, 0x111118, 4, at.wrapping_add(count))?;
        Ok(at)
    }
    /// Source 100018: reset gp+1A8 before installing callback 100000.
    pub fn install_vblank_counter(&mut self) -> Result<(), Error> {
        self.write(0x100024, 0x111100, 4, 0)
    }
    /// Source callback 100000 increments its own SLUS counter once per VBlank.
    pub fn vblank(&mut self) -> Result<(), Error> {
        let count = self.read(0x100000, 0x111100, 4)?;
        self.write(0x10000c, 0x111100, 4, count.wrapping_add(1))
    }
}
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use super::*;
    fn image() -> Vec<u8> {
        let mut b = vec![0; 0x12000];
        b[..8].copy_from_slice(b"PS-X EXE");
        for (a, v) in [(0x10, 0x105130u32), (0x18, 0x100000), (0x1c, 0x11800)] {
            b[a..a + 4].copy_from_slice(&v.to_le_bytes());
        }
        b
    }
    #[test]
    fn unknown_partial_validity_alias_and_rejected_foreign_owners() {
        let mut m = Memory::load(&image()).unwrap();
        assert!(matches!(
            m.read(1, 0x117330, 4),
            Err(Error::Unknown {
                address: 0x117330,
                ..
            })
        ));
        m.write(2, 0x117331, 1, 0xab).unwrap();
        assert_eq!(m.read(3, 0x80517331, 1).unwrap(), 0xab);
        assert!(matches!(
            m.read(4, 0x117330, 4),
            Err(Error::Unknown {
                address: 0x117330,
                ..
            })
        ));
        assert!(matches!(
            m.write(5, 0x7dbb8, 4, 0),
            Err(Error::Address { .. })
        ));
        assert!(matches!(
            m.write(5, 0x1fffff, 4, 0),
            Err(Error::Address { .. })
        ));
        assert_eq!(Memory::load(&image()[..0x11fff]).err(), Some(Error::Image));
    }
    #[test]
    fn crt0_clears_bss_allocator_aligns_and_counter_wraps() {
        let mut m = Memory::load(&image()).unwrap();
        m.write(0, 0x10fd94, 4, 0x800000).unwrap();
        m.write(0, 0x10fd90, 4, 0x8000).unwrap();
        let c = m.crt0_prefix().unwrap();
        assert_eq!(c.stack, 0x807ffff8);
        assert_eq!(c.gp, 0x110f58);
        assert_eq!(m.read(0, 0x11732c, 4).unwrap(), 0);
        assert!(matches!(m.read(0, 0x11136c, 4), Err(Error::Unknown { .. })));
        m.initialize_main_heap().unwrap();
        assert_eq!(m.allocate(5).unwrap(), 0x117330);
        assert_eq!(m.allocate(1).unwrap(), 0x117338);
        m.install_vblank_counter().unwrap();
        m.vblank().unwrap();
        assert_eq!(m.read(0, 0x111100, 4).unwrap(), 1);
        m.write(0, 0x111100, 4, u32::MAX).unwrap();
        m.vblank().unwrap();
        assert_eq!(m.read(0, 0x111100, 4).unwrap(), 0);
    }
}
