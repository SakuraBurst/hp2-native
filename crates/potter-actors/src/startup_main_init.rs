//! Main-loop entry10064..100DC after the selected state loader returns.
//! The reached mode2/zero-TPSX-frame path includes13108,59028,23D5C,53A2C and13CCC/13BF4.
//! Mode 3 loads original archive DEM records through the same resource owner; the TPSX table runs
//! [`crate::startup_tpsx_animation::init_23d5c`] (reached type 8 only).
use crate::{ActorError, startup_graphics_setup as graphics};

/// Actual graphics-pool allocation and the count reloaded after that allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pool {
    /// Actual53960 allocator return.
    pub base: u32,
    /// Count read at53970, which controls the following loop.
    pub count: u32,
    /// Wrapping byte count passed to53960, derived from the earlier5394C read.
    pub bytes: u32,
}
/// Source return before10720; no ordinary game update has run yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Absent only when the actual8035C gate skipped every initialization callee.
    pub pool: Option<Pool>,
    /// Actual second13BF4 allocation return, absent on the same skip branch.
    pub second_packet_buffer: Option<u32>,
    /// Next actual caller PC.
    pub next_pc: u32,
}
fn error(message: &str) -> ActorError {
    ActorError::Range(format!("main-loop initialization: {message}"))
}
struct Walk<'a, O> {
    owner: &'a mut O,
    remaining: usize,
}
impl<O: graphics::Owner> Walk<'_, O> {
    fn step(&mut self) -> Result<(), ActorError> {
        if self.remaining == 0 {
            return Err(error("host operation budget exhausted"));
        }
        self.remaining -= 1;
        Ok(())
    }
    fn input(&mut self, mode: u32) -> Result<(), ActorError> {
        let demo = u32::from(mode == 3);
        for (pc, address, value) in [
            (0x13110, 0x7DFB0, 0),
            (0x13114, 0x7DFA8, 0),
            (0x13118, 0x7DF98, 0),
            (0x1311C, 0x7DFB4, demo),
            (0x13120, 0x7DF84, 0),
        ] {
            self.write(pc, address, 4, value)?;
        }
        if demo != 0 {
            let count = self.owner.load_recording_1312c()?;
            return self.write(0x13198, 0x7DFA0, 4, count);
        }
        self.write(0x13198, 0x7DFA0, 4, 99)
    }
    fn ui(&mut self) -> Result<(), ActorError> {
        for base in [0x7E558u32, 0x7EBCC] {
            for (pc, offset, width, value) in [
                (0x58FF8, 0x5A8, 2, 0x1000),
                (0x59000, 0, 1, 0),
                (0x59004, 1, 1, 0),
                (0x59008, 2, 1, 0),
                (0x5900C, 0x5CA, 2, 0),
                (0x59010, 0x5B0, 4, 0),
                (0x59014, 0x5B4, 4, u32::MAX),
                (0x59018, 0x5B8, 4, 0),
                (0x5901C, 0x5E0, 4, 0),
                (0x59024, 0x5F0, 4, 0),
            ] {
                self.write(pc, base.wrapping_add(offset), width, value)?;
            }
        }
        Ok(())
    }
    fn textures(&mut self) -> Result<(), ActorError> {
        // 23D5C: the reached type-8 table (attic) or the empty Burrow table.
        crate::startup_tpsx_animation::init_23d5c(self)
    }
    fn pool(&mut self) -> Result<Pool, ActorError> {
        let bytes = self.read32(0x5394C, 0x7DFF0)?.wrapping_mul(68);
        let base = self.call(graphics::Call::Allocate107EC { pc: 0x53960, bytes })?;
        let count = self.read32(0x53970, 0x7DFF0)?;
        self.write(0x53974, 0x7DA38, 4, base)?;
        self.write(0x53978, 0x7DA3C, 4, 0)?;
        self.write(0x5397C, 0x7DA40, 4, 0)?;
        let mut record = base;
        for _ in 0..count {
            let mut previous = self.read32(0x5398C, 0x7DA40)?;
            if previous != 0 {
                self.write(0x5399C, previous.wrapping_add(4), 4, record)?;
                previous = self.read32(0x539A0, 0x7DA40)?;
            }
            self.write(0x539A8, record.wrapping_add(4), 4, 0)?;
            self.write(0x539AC, 0x7DA40, 4, record)?;
            self.write(0x539B0, record, 4, previous)?;
            record = record.wrapping_add(68);
        }
        Ok(Pool { base, count, bytes })
    }
    fn nodes(&mut self) -> Result<(), ActorError> {
        self.write(0x539E0, 0x7DA30, 4, 0)?;
        self.write(0x539E4, 0x7DA34, 4, 0)?;
        let mut record = 0x70938u32;
        for _ in 0..48 {
            let mut previous = self.read32(0x539E8, 0x7DA34)?;
            if previous != 0 {
                self.write(0x539F8, previous.wrapping_add(4), 4, record)?;
                previous = self.read32(0x539FC, 0x7DA34)?;
            }
            self.write(0x53A04, 0x7DA34, 4, record)?;
            self.write(0x53A08, record, 4, previous)?;
            self.write(0x53A0C, record.wrapping_add(4), 4, 0)?;
            self.write(0x53A10, record.wrapping_add(12), 2, 0)?;
            record = record.wrapping_add(84);
        }
        for i in 0..4 {
            self.write(0x57C1C, 0x80610 + i * 0x24C + 0x234, 4, 0)?;
            self.write(0x57C20, 0x80610 + i * 0x24C + 0x238, 4, 0)?;
        }
        Ok(())
    }
    fn packets(&mut self) -> Result<u32, ActorError> {
        let mode = if self.read32(0x13CD0, 0x7F3C4)? != 0 {
            if self.read32(0x13CE4, 0x7DFC4)? & 0x40 != 0 {
                3
            } else {
                1
            }
        } else {
            let flags = self.read32(0x13D04, 0x7DFC4)?;
            if flags & 0x20 != 0 {
                2
            } else if flags & 0x40 != 0 {
                1
            } else {
                0
            }
        };
        graphics::execute_13bf4(self, mode)
    }
}
use graphics::Owner;
impl<O: Owner> crate::startup_tpsx_animation::Owner for Walk<'_, O> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        match width {
            1 => self.read8(pc, address).map(u32::from),
            2 => self.read16(pc, address).map(u32::from),
            4 => self.read32(pc, address),
            _ => Err(error("texture-animation read width")),
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        Owner::write(self, pc, address, width, value)
    }
}
impl<O: Owner> Owner for Walk<'_, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.step()?;
        self.owner.read8(pc, address)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.step()?;
        self.owner.read16(pc, address)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.step()?;
        self.owner.read32(pc, address)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.step()?;
        self.owner.write(pc, address, width, value)
    }
    fn call(&mut self, call: graphics::Call) -> Result<u32, ActorError> {
        self.step()?;
        self.owner.call(call)
    }
}
/// Execute actual initialization and every completed store up to, but excluding,10720.
/// Allocation and the live7FBF4 clock read must use the caller's existing native owners.
pub fn execute(owner: &mut impl Owner, budget: usize) -> Result<Report, ActorError> {
    let mut w = Walk {
        owner,
        remaining: budget,
    };
    let (pool, second_packet_buffer) = if w.read32(0x10068, 0x8035C)? != 0 {
        let mode = w.read32(0x1007C, 0x7DBB8)?;
        w.input(mode)?;
        w.ui()?;
        w.textures()?;
        let pool = w.pool()?;
        w.nodes()?;
        (Some(pool), Some(w.packets()?))
    } else {
        (None, None)
    };
    let counter = w.read32(0x100C4, 0x7FBF4)?;
    w.write(0x100D0, 0x7F1C8, 4, 0x800)?;
    w.write(0x100D8, 0x7F278, 4, counter)?;
    Ok(Report {
        pool,
        second_packet_buffer,
        next_pc: 0x100DC,
    })
}
