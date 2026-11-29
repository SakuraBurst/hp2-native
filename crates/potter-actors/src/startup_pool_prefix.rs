//! Actual `3BFA0..3C154`: allocations, primary/secondary reset and VM-global reset, before `3BE18`.
//! The allocator and physical bytes are supplied by the ongoing loader, never reconstructed from
//! a reference pool snapshot. Live bounds and free-list heads are reloaded in source order.
use crate::ActorError;
/// Actual scalar/physical owner and original wrapping allocator.
pub trait Owner {
    /// Unsigned little-endian read with source width 2 or 4.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Completed source byte/halfword/word store.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes `107EC` and returns the actual guest allocation word.
    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError>;
}
/// Actual allocation coordinates and sizes; these are outputs, not entry fixtures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Initial frame-pool allocation.
    pub frames: u32,
    /// Source capacity read at `3BFB0`.
    pub frame_words: u32,
    /// Primary-pool allocation.
    pub primary: u32,
    /// Capacity used by the primary allocation, from world+8.
    pub primary_count: u32,
    /// Secondary-pool allocation.
    pub secondary: u32,
    /// Capacity used by the secondary allocation, from world+34.
    pub secondary_count: u32,
    /// Pair-storage allocation.
    pub pairs: u32,
    /// Pair count from the independently reloaded primary capacity.
    pub pair_count: u32,
}
fn add(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}
struct Walk<'a, O> {
    owner: &'a mut O,
    budget: usize,
}
impl<O: Owner> Walk<'_, O> {
    fn step(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.budget == 0 {
            return Err(ActorError::Range(format!(
                "native pool prefix budget at{pc:X}"
            )));
        }
        self.budget -= 1;
        Ok(())
    }
    fn r(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.owner.read(pc, a, w)
    }
    fn w(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.step(pc)?;
        self.owner.write(pc, a, w, v)
    }
    fn alloc(&mut self, pc: u32, n: u32) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.owner.allocate(pc, n)
    }
    fn secondary(&mut self, base: u32) -> Result<(), ActorError> {
        for (pc, offset, v) in [
            (0x3BD50, 0xB0, 0x1000),
            (0x3BD58, 0, 0),
            (0x3BD5C, 4, 0),
            (0x3BD60, 0x9C, 0),
            (0x3BD64, 0xA0, 0),
            (0x3BD68, 0xC, 0),
            (0x3BD6C, 0x10, 0),
            (0x3BD70, 0x14, 0),
            (0x3BD74, 0x18, 0),
            (0x3BD78, 0x1C, 0),
            (0x3BD7C, 0xB4, 0x8000),
            (0x3BD80, 0xB8, 0),
            (0x3BD88, 0xBC, 0),
        ] {
            self.w(pc, add(base, offset), 4, v)?;
        }
        Ok(())
    }
    fn primary(&mut self, base: u32) -> Result<(), ActorError> {
        self.secondary(base)?;
        for (pc, offset, w, v) in [
            (0x3BDA8, 0x157, 1, 0xFF),
            (0x3BDAC, 0x156, 1, 0xFF),
            (0x3BDB4, 0x9C, 4, 0),
            (0x3BDB8, 0xA0, 4, 0),
            (0x3BDBC, 0xD8, 4, 0),
            (0x3BDC0, 0xCC, 4, 0),
            (0x3BDC4, 0x138, 4, 0),
            (0x3BDC8, 0x140, 2, 0x1000),
            (0x3BDCC, 0x13C, 4, 0),
            (0x3BDD0, 0x144, 4, 0),
            (0x3BDD4, 0x15B, 1, 0),
            (0x3BDD8, 0xD4, 2, 0x1000),
            (0x3BDDC, 0xD2, 2, 0x1000),
            (0x3BDE0, 0xD0, 2, 0x1000),
            (0x3BDE4, 0xE4, 4, 0),
            (0x3BDE8, 0x116, 2, 0),
            (0x3BDEC, 0x118, 4, 0),
            (0x3BDF0, 0x120, 2, 0),
            (0x3BDF4, 0x11E, 2, 0),
            (0x3BDF8, 0x11C, 2, 0),
            (0x3BDFC, 0x122, 2, 0x400),
            (0x3BE00, 0x15C, 4, 0),
            (0x3BE04, 0x154, 1, 0),
        ] {
            self.w(pc, add(base, offset), w, v)?;
        }
        Ok(())
    }
    fn run(&mut self, world: u32) -> Result<Report, ActorError> {
        let frame_words = self.r(0x3BFB0, 0x7DFC0, 4)?;
        for (pc, a) in [
            (0x3BFC4, 0x7DC9C),
            (0x3BFCC, 0x803EC),
            (0x3BFD4, 0x803E8),
            (0x3BFDC, 0x7E474),
            (0x3BFE4, 0x7DCA0),
            (0x3BFEC, 0x7DCA4),
            (0x3BFF4, 0x7DCAC),
            (0x3BFFC, 0x7DCA8),
            (0x3C004, 0x7DCB0),
            (0x3C00C, 0x7DCB4),
            (0x3C014, 0x7DCB8),
            (0x3C01C, 0x7DCBC),
            (0x3C024, 0x7DCC0),
            (0x3C02C, 0x7DCC4),
        ] {
            self.w(pc, a, 4, 0)?;
        }
        let frames = self.alloc(0x48534, frame_words.wrapping_shl(2))?;
        self.w(
            0x48540,
            add(frames, 8),
            2,
            frame_words.wrapping_sub(3) & 65535,
        )?;
        self.w(0x48548, frames, 4, 0)?;
        self.w(0x4854C, add(frames, 4), 4, 0)?;
        self.w(0x48550, add(frames, 10), 2, 0)?;
        self.w(0x48560, 0x7E470, 4, frame_words)?;
        self.w(0x4856C, 0x7D8CC, 4, frames)?;
        self.w(0x48570, 0x7D8D0, 4, frames)?;
        // Original source multiplies by48 here, although the allocation above is words*4.
        self.w(
            0x48578,
            0x7D8D4,
            4,
            add(frames, frame_words.wrapping_mul(48)),
        )?;
        let primary_count = self.r(0x3C038, add(world, 8), 2)?;
        let primary = self.alloc(0x3C058, primary_count.wrapping_mul(364))?;
        let secondary_count = self.r(0x3C060, add(world, 0x34), 4)?;
        self.w(0x3C068, 0x7E0AC, 4, primary)?;
        let secondary = self.alloc(0x3C07C, secondary_count.wrapping_mul(204))?;
        let n = self.r(0x3C084, add(world, 8), 2)?;
        self.w(0x3C08C, 0x7E0B0, 4, secondary)?;
        let pair_count = n.wrapping_mul(2).wrapping_add(n >> 1);
        self.w(0x3C0A0, 0x7E52C, 4, pair_count)?;
        let pairs = self.alloc(0x3C0A4, pair_count.wrapping_shl(3))?;
        let mut cursor = self.r(0x3C0B0, 0x7E0AC, 4)?;
        let count = self.r(0x3C0B4, add(world, 8), 2)?;
        self.w(0x3C0BC, 0x7E524, 4, pairs)?;
        self.w(0x3C0C4, 0x7E528, 4, 0)?;
        let mut i = 0u32;
        if count != 0 {
            loop {
                self.primary(cursor)?;
                let head = self.r(0x3C0DC, 0x7DCBC, 4)?;
                i = i.wrapping_add(1);
                self.w(0x3C0E8, 0x7DCBC, 4, cursor)?;
                self.w(0x3C0EC, add(cursor, 12), 4, head)?;
                let count = self.r(0x3C0F0, add(world, 8), 2)?;
                cursor = add(cursor, 364);
                if i >= count {
                    break;
                }
            }
        }
        let count = self.r(0x3C104, add(world, 0x34), 4)?;
        let mut cursor = self.r(0x3C10C, 0x7E0B0, 4)?;
        let mut i = 0u32;
        if count != 0 {
            loop {
                self.secondary(cursor)?;
                let head = self.r(0x3C124, 0x7DCC4, 4)?;
                i = i.wrapping_add(1);
                self.w(0x3C130, 0x7DCC4, 4, cursor)?;
                self.w(0x3C134, add(cursor, 12), 4, head)?;
                let count = self.r(0x3C138, add(world, 0x34), 4)?;
                cursor = add(cursor, 204);
                if i >= count {
                    break;
                }
            }
        }
        for i in 0..256 {
            self.w(0x43C30, 0x7F7EC + i * 4, 4, 0)?;
        }
        Ok(Report {
            frames,
            frame_words,
            primary,
            primary_count,
            secondary,
            secondary_count,
            pairs,
            pair_count,
        })
    }
}
/// Executes the complete bounded prefix and leaves the caller at `3C154`, before constructors.
pub fn execute(owner: &mut impl Owner, world: u32, budget: usize) -> Result<Report, ActorError> {
    Walk { owner, budget }.run(world)
}
