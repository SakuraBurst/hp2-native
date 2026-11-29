//! Reached post-constructor world setup `1BECC` and the loader's scalar reset helpers.
//! All memory and GTE effects belong to the supplied owner. Unsupported alternate render modes
//! fail at their reached boundary, preserving the preceding allocation and matrix stores.
use crate::ActorError;
mod matrices;
pub use matrices::execute_matrix_call;

/// Required native callees and direct GTE transfers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Original `107EC(bytes)`; return the actual allocator word.
    Allocate(u32),
    /// Original `13ED4` with native caller-local angles and a guest matrix destination.
    Rotate([i32; 3], u32),
    /// Original `4AD80(source,destination)`.
    Transpose(u32, u32),
    /// Original `63C48(left,inout)` on the same GTE owner.
    Multiply(u32, u32),
    /// Direct `CTC2`, including projection and color registers.
    Control(u8, u32),
}
/// Actual current/scalar/physical memory and native services.
pub trait Owner {
    /// Unsigned little-endian read, with source width 1, 2 or 4.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Original aligned word load whose unused bits are discarded by the reached GTE operand.
    /// Implementations may retain unknown masked-out bytes; this does not define those bytes.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4).map(|v| v & mask)
    }
    /// Completed little-endian write; a failure must retain earlier completed operations.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes a real callee/transfer; only Allocate consumes its return word.
    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, ActorError>;
}
fn error(s: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native world setup: {s}"))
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
            return Err(error(format!("operation budget at {pc:X}")));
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
    fn c(&mut self, pc: u32, c: Call) -> Result<Option<u32>, ActorError> {
        self.step(pc)?;
        self.owner.call(pc, c)
    }
    fn alloc(&mut self, pc: u32, n: u32) -> Result<u32, ActorError> {
        self.c(pc, Call::Allocate(n))?
            .ok_or_else(|| error(format!("missing allocation return at {pc:X}")))
    }
    fn copy_three(&mut self, pc: u32, src: u32, dst: u32) -> Result<(), ActorError> {
        let a = self.r(pc, src, 4)?;
        let b = self.r(pc + 4, add(src, 4), 4)?;
        let c = self.r(pc + 8, add(src, 8), 4)?;
        self.w(pc + 12, dst, 4, a)?;
        self.w(pc + 16, add(dst, 4), 4, b)?;
        self.w(pc + 20, add(dst, 8), 4, c)
    }
    fn copy_two(&mut self, pc: u32, src: u32, dst: u32) -> Result<(), ActorError> {
        let a = self.r(pc, src, 4)?;
        let b = self.r(pc + 4, add(src, 4), 4)?;
        self.w(pc + 8, dst, 4, a)?;
        self.w(pc + 12, add(dst, 4), 4, b)
    }
    fn world(&mut self, world: u32) -> Result<(), ActorError> {
        let allocation = self.alloc(0x1BEFC, 0x1000)?;
        let mode = self.r(0x1BF08, 0x7F3C4, 4)?;
        self.w(0x1BF10, 0x7E4C0, 4, allocation)?;
        let mut special = mode == 1;
        if !special {
            let mut header = self.r(0x1BF2C, 0x7E51C, 4)?;
            let count = self.r(0x1BF34, add(header, 0x18), 2)?;
            let mut i = 0u32;
            let mut offset = 0u32;
            if count != 0 {
                loop {
                    let records = self.r(0x1BF4C, add(header, 0x1C), 4)?;
                    let record = add(records, offset);
                    let flags = self.r(0x1BF58, add(record, 0x1E), 2)?;
                    if flags & 4 == 0 && self.r(0x1BF6C, add(record, 0x30), 2)? == 1 {
                        special = true;
                        break;
                    }
                    header = self.r(0x1BF80, 0x7E51C, 4)?;
                    let count = self.r(0x1BF88, add(header, 0x18), 2)?;
                    i = i.wrapping_add(1);
                    offset = offset.wrapping_add(0x54);
                    if i >= count {
                        break;
                    }
                }
            }
        }
        self.copy_three(0x1BFB0, add(world, 0x58), 0x7E354)?;
        self.copy_three(0x1BFC8, add(world, 0x64), 0x7E360)?;
        self.copy_two(0x1BFE0, add(world, 0x70), 0x7E36C)?;
        self.copy_three(0x1BFF8, add(world, 0x78), 0x7E334)?;
        self.copy_three(0x1C010, add(world, 0x84), 0x7E340)?;
        self.copy_two(0x1C028, add(world, 0x90), 0x7E34C)?;
        for i in 0..4 {
            self.copy_two(0x1C048 + i * 16, 0x7E354 + i * 8, 0x7E3FC + i * 8)?;
        }
        for i in 0..4 {
            self.copy_two(0x1C098 + i * 16, 0x7E334 + i * 8, 0x7E438 + i * 8)?;
        }
        for i in 0..4u32 {
            let angles = [0, (i << 22) as i32, 0];
            self.c(0x1C0EC, Call::Rotate(angles, 0x7E37C + i * 32))?;
            self.c(0x1C108, Call::Rotate(angles, 0x7E2B4 + i * 32))?;
            self.c(0x1C120, Call::Transpose(0x7E2B4 + i * 32, 0x7F1EC + i * 32))?;
            self.w(0x1C134, 0x7F208 + i * 32, 4, 0)?;
            self.w(0x1C138, 0x7F204 + i * 32, 4, 0)?;
            // This store is the JAL delay slot, before the callee sees memory.
            self.w(0x1C140, 0x7F200 + i * 32, 4, 0)?;
            self.c(0x1C13C, Call::Multiply(0x7E354, 0x7E2B4 + i * 32))?;
        }
        for (pc, register) in [(0x1C16C, 21), (0x1C170, 22), (0x1C174, 23)] {
            self.c(pc, Call::Control(register, 0))?;
        }
        let background = self.r(0x1C17C, 0x7E0F8, 4)?;
        let r = self.r(0x1C184, add(background, 0x44), 1)?;
        let g = self.r(0x1C188, add(background, 0x45), 1)?;
        let b = self.r(0x1C18C, add(background, 0x46), 1)?;
        for (pc, register, value) in [(0x1C19C, 13, r), (0x1C1A0, 14, g), (0x1C1A4, 15, b)] {
            self.c(pc, Call::Control(register, value << 4))?;
        }
        if special || self.r(0x1C1B4, 0x7DFC4, 4)? & 0x800 != 0 {
            let reciprocal = self.alloc(0x1C1C8, 0x8000)?;
            self.w(0x1C1D8, 0x80400, 4, reciprocal)?;
            self.w(0x1C1DC, reciprocal, 4, 0)?;
            let base = self.r(0x1C1E4, 0x80400, 4)?;
            for i in 1..0x2000 {
                self.w(0x1C20C, add(base, i * 4), 4, 0x0100_0000 / i)?;
            }
        }
        let mode = self.r(0x1C21C, 0x7F3C4, 4)?;
        if mode == 0 {
            return Err(error("unreached packet-template branch at1C310"));
        }
        let buffer = self.alloc(0x1C22C, 0x2000)?;
        self.w(0x1C238, 0x802BC, 4, buffer)?;
        if special {
            return Err(error("unreached RGB-distance branch at1C244"));
        }
        Ok(())
    }
}
/// Executes the reached nonzero-mode `1BECC` path, with actual live gate reads and matrix helpers.
/// `model_table` is the second original argument, unused on this branch; unsupported mode0 retains
/// the source prefix instead of inventing the packet-template result.
pub fn execute_1becc(
    owner: &mut impl Owner,
    world: u32,
    _model_table: u32,
    budget: usize,
) -> Result<(), ActorError> {
    Walk { owner, budget }.world(world)
}
/// Source `24C1C`, including `13B74(0xA0)` and the real GTE projection write.
pub fn execute_24c1c(owner: &mut impl Owner) -> Result<(), ActorError> {
    owner.call(0x13B84, Call::Control(26, 0xF0))?;
    owner.write(0x13B8C, 0x80230, 4, 0xF0)?;
    for (pc, a, w, v) in [
        (0x24C38, 0x7DB0E, 2, 0),
        (0x24C40, 0x7E100, 4, 0),
        (0x24C48, 0x7DB18, 4, 0x1000),
        (0x24C50, 0x7E104, 4, 0x1000),
        (0x24C58, 0x7E108, 4, 0),
    ] {
        owner.write(pc, a, w, v)?;
    }
    Ok(())
}
/// Source `38ACC` health/current reset, preserving both stores before its health gate.
pub fn execute_38acc(owner: &mut impl Owner) -> Result<(), ActorError> {
    let health = owner.read(0x38AD4, 0x84A7C, 4)?;
    owner.write(0x38AD8, 0x84A84, 2, 0)?;
    owner.write(0x38AE0, 0x844D4, 2, 0)?;
    if health == 0 {
        owner.write(0x38AE8, 0x84A7C, 4, 0x8000)?;
    }
    Ok(())
}
/// Source `12D54` counter reset, in exact store order.
pub fn execute_12d54(owner: &mut impl Owner) -> Result<(), ActorError> {
    for (i, offset) in [
        0x167C, 0x1680, 0x1674, 0x1670, 0x15FC, 0x1698, 0x16A4, 0x16A0,
    ]
    .into_iter()
    .enumerate()
    {
        owner.write(0x12D54 + i as u32 * 4, 0x7C918 + offset, 4, 0)?;
    }
    Ok(())
}
/// Source `1EC34` light records; untouched bytes (including record+17) remain untouched.
pub fn execute_1ec34(owner: &mut impl Owner) -> Result<(), ActorError> {
    owner.write(0x1EC38, 0x7E50C, 4, 0)?;
    for i in 0..8 {
        let a = 0x7F28C + i * 0x24;
        for (pc, offset, w, v) in [
            (0x1EC4C, 0x1C, 1, 0),
            (0x1EC50, 0x18, 4, 0),
            (0x1EC54, 0x14, 1, 1),
            (0x1EC58, 0x15, 1, 1),
            (0x1EC5C, 0x16, 1, 1),
        ] {
            owner.write(pc, a + offset, w, v)?;
        }
    }
    Ok(())
}
