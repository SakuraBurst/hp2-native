//! Native source walk `18260..18EA8`; it executes actual reads, relocations and nested calls.
//! Immutable parsing remains separate. Scalar aliases and subword validity belong to the caller.
use crate::ActorError;
mod colors;
mod helpers;
mod world;
pub use helpers::execute_helper;

/// Reached nested operations, with actual arguments rather than precomputed parser outputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// `107EC(bytes)`; requires the actual allocation return word.
    Allocate(u32),
    /// `10CF4(destination,bytes)` on the selected stream.
    Read(u32, u32),
    /// `111E0(pointer)` background state and color bytes.
    Background(u32),
    /// `486B4(mode)` on the current environment pointer.
    Environment(u32),
    /// `173EC(world)` publishes element words from the extra records.
    ElementWords(u32),
    /// `53514(auxiliary,table)` on the current sound owner.
    SoundTables(u32, u32),
    /// `60D9C(format)` diagnostic call, with no additional consumed arguments.
    Diagnostic(u32),
    /// `1EC0C(count)` including its real allocation and global publication.
    LightAllocation(u32),
    /// Actual `5E5DC(mode)` in the conditional environment texture-copy path.
    DrawSync(u32),
    /// Actual `5E948(rectangle,x,y)`; the stack rectangle is a typed value, not a guest pointer.
    MoveImage([u16; 4], u32, u32),
}
/// Source storage and actual nested callees. Every failed operation preserves its completed prefix.
pub trait Owner {
    /// Actual little-endian LBU in the environment/color callees.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Actual little-endian LHU.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Actual little-endian LW.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Actual SH or SW, including delay-slot stores.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes a typed callee at its source JAL. Allocate must return the actual pointer.
    fn call(&mut self, pc: u32, operation: Operation) -> Result<Option<u32>, ActorError>;
}
/// State retained by the enclosing `17644` caller across its WAD chunk loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Original chunk length.
    pub chunk_len: u32,
    /// Current s6, initialized by the enclosing loader before its first chunk.
    pub previous_world: u32,
    /// Caller-local `sp+64`, cleared by `17690` before the loop.
    pub previous_chain: u32,
    /// Finite host bound on source memory/call operations; exhaustion is an error.
    pub budget: usize,
}
/// Successful loader-loop continuation and actual caller registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Actual chunk allocation.
    pub allocation: u32,
    /// Final s1; it need not equal the chunk's end because some tail fields are only read.
    pub cursor: u32,
    /// Final s6 used by the enclosing loader return.
    pub world: u32,
    /// Final caller-local chain pointer.
    pub previous_chain: u32,
    /// Next source instruction in the WAD loop.
    pub next_pc: u32,
}
fn add(a: u32, b: u32) -> u32 {
    a.wrapping_add(b)
}
fn mul(a: u32, b: u32) -> u32 {
    a.wrapping_mul(b)
}
struct Walk<'a, O> {
    owner: &'a mut O,
    budget: usize,
    cursor: u32,
    world: u32,
    chain: u32,
}
impl<O: Owner> Walk<'_, O> {
    fn step(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.budget == 0 {
            return Err(ActorError::Range(format!(
                "DPSX phase host budget at {pc:#X}"
            )));
        }
        self.budget -= 1;
        Ok(())
    }
    fn r(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.owner.read32(pc, address)
    }
    fn h(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.owner.read16(pc, address).map(u32::from)
    }
    fn b(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.owner.read8(pc, address).map(u32::from)
    }
    fn sb(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.step(pc)?;
        self.owner.write(pc, address, 1, value & 0xFF)
    }
    fn w(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.step(pc)?;
        self.owner.write(pc, address, 4, value)
    }
    fn sh(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.step(pc)?;
        self.owner.write(pc, address, 2, value & 0xFFFF)
    }
    fn c(&mut self, pc: u32, op: Operation) -> Result<Option<u32>, ActorError> {
        self.step(pc)?;
        self.owner.call(pc, op)
    }
    fn alloc(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError> {
        self.c(pc, Operation::Allocate(bytes))?
            .ok_or_else(|| ActorError::Range(format!("DPSX allocation has no return at {pc:#X}")))
    }
    fn take(&mut self, pc: u32) -> Result<u32, ActorError> {
        let v = self.r(pc, self.cursor)?;
        self.cursor = add(self.cursor, 4);
        Ok(v)
    }

    fn models(&mut self) -> Result<(), ActorError> {
        let count = self.take(0x182C4)?;
        for _ in 0..count {
            let header = self.cursor;
            let n1 = self.r(0x182D8, add(header, 0x48))?;
            let n1_again = self.r(0x182DC, add(header, 0x48))?;
            let n2 = self.r(0x182E0, add(header, 0x54))?;
            self.cursor = add(self.cursor, 0x68);
            self.w(0x182E8, add(header, 0x4C), self.cursor)?;
            self.cursor = add(self.cursor, mul(n1, 8));
            self.w(0x182F8, add(header, 0x50), self.cursor)?;
            self.cursor = add(self.cursor, mul(n1_again, 8));
            self.w(0x1830C, add(header, 0x58), self.cursor)?;
            self.cursor = add(self.cursor, mul(n2, 20));
            let a = self.h(0x18314, add(header, 0x5C))?;
            let b = self.h(0x18318, add(header, 0x5E))?;
            self.w(0x18320, add(header, 0x64), self.cursor)?;
            let c = self.h(0x18324, add(header, 0x60))?;
            self.cursor = add(self.cursor, mul(add(add(a, b), c), 32));
        }
        Ok(())
    }
    fn animations(&mut self) -> Result<(), ActorError> {
        self.w(0x18348, 0x7DFF4, 36)?;
        let count = self.take(0x1834C)?;
        for _ in 0..count {
            let h = self.cursor;
            let words = self.r(0x18360, h)?;
            let sentinel = self.r(0x18364, add(h, 0xC))?;
            self.cursor = add(self.cursor, 0x30);
            self.w(0x1836C, add(h, 4), self.cursor)?;
            self.cursor = add(self.cursor, mul(words, 4));
            if sentinel == 1 {
                self.w(0x18388, add(h, 0xC), 0)?;
            } else {
                let count = self.r(0x1838C, add(h, 8))?;
                self.w(0x18390, add(h, 0xC), self.cursor)?;
                self.cursor = add(self.cursor, mul(count, 8));
            }
            if self.r(0x1839C, add(h, 0x10))? != 0 {
                let count = self.r(0x183AC, add(h, 8))?;
                self.w(0x183B0, add(h, 0x14), self.cursor)?;
                self.cursor = add(self.cursor, mul(count, 4));
            }
            let count = self.r(0x183BC, add(h, 8))?;
            let keys = self.r(0x183C0, add(h, 0x20))?;
            self.w(0x183C4, add(h, 0x1C), self.cursor)?;
            self.cursor = add(self.cursor, mul(count, 4));
            if keys != 0 {
                self.w(0x183DC, add(h, 0x24), self.cursor)?;
                self.cursor = add(self.cursor, mul(keys, 4));
                self.w(0x183E4, add(h, 0x2C), 0)?;
                self.w(0x183E8, add(h, 0x28), 0)?;
            }
            let mut frames = self.r(0x183EC, add(h, 8))?;
            let mut index = 0;
            while index < frames {
                if self.r(0x18400, add(h, 0x10))? != 0 {
                    let table = self.r(0x18410, add(h, 0x14))?;
                    self.w(0x18420, add(table, mul(index, 4)), self.cursor)?;
                    let length = if index == 0 {
                        mul(self.r(0x18448, add(h, 0x10))?, 8)
                    } else {
                        let n = self.r(0x18424, add(h, 0x10))?;
                        mul(add(n, n & 1), 2)
                    };
                    self.cursor = add(self.cursor, length);
                }
                if self.r(0x18458, add(h, 0x20))? == 0 {
                    let table = self.r(0x18468, add(h, 0x1C))?;
                    self.w(0x18474, add(table, mul(index, 4)), self.cursor)?;
                    let count = self.r(0x18478, add(h, 0x18))?;
                    self.cursor = add(self.cursor, mul(count, 24));
                } else {
                    let table = self.r(0x18494, add(h, 0x1C))?;
                    self.w(0x184A0, add(table, mul(index, 4)), 0)?;
                }
                frames = self.r(0x184A4, add(h, 8))?;
                index = add(index, 1);
            }
            let mut keys = self.r(0x184B8, add(h, 0x20))?;
            let mut index = 0;
            while index < keys {
                let table = self.r(0x184D4, add(h, 0x24))?;
                self.w(0x184E0, add(table, mul(index, 4)), self.cursor)?;
                let count = self.r(0x184E4, add(h, 0x18))?;
                keys = self.r(0x184E8, add(h, 0x20))?;
                self.cursor = add(self.cursor, mul(count, 16));
                index = add(index, 1);
            }
        }
        Ok(())
    }
    fn meshes(&mut self) -> Result<(), ActorError> {
        self.w(0x18510, 0x7DFF4, 60)?;
        if self.r(0x18514, 0x7DFC4)? & 0x40000 != 0 {
            let count = self.take(0x18528)? & 0xFFFF;
            self.cursor = add(self.cursor, mul(count, 0xC00));
        }
        let lists = self.take(0x1854C)?;
        self.w(0x18558, 0x7DFF4, 72)?;
        for _ in 0..lists {
            let n = self.take(0x18564)?;
            self.cursor = add(self.cursor, mul(n, 4));
        }
        let count = self.take(0x18584)?;
        self.w(0x18594, 0x7F1D0, self.cursor)?;
        self.cursor = add(self.cursor, mul(count, 0x68));
        if count == 0 {
            return Ok(());
        }
        let mut header = self.r(0x185B8, 0x7F1D0)?;
        for _ in 0..count {
            let vertices = self.r(0x185C0, add(header, 0x48))?;
            let faces = self.r(0x185C4, add(header, 0x54))?;
            let c = self.h(0x185C8, add(header, 0x60))?;
            self.w(0x185CC, add(header, 0x4C), self.cursor)?;
            self.cursor = add(self.cursor, mul(vertices, 8));
            self.w(0x185E4, add(header, 0x58), self.cursor)?;
            self.cursor = add(self.cursor, mul(faces, 12));
            let a = self.h(0x185EC, add(header, 0x5C))?;
            let b = self.h(0x185F0, add(header, 0x5E))?;
            self.w(0x185F8, add(header, 0x64), self.cursor)?;
            self.cursor = add(self.cursor, mul(add(add(a, b), c), 32));
            header = add(header, 0x68);
        }
        Ok(())
    }
    fn tail(&mut self) -> Result<(), ActorError> {
        if self.r(0x18CB4, 0x7DFC4)? & 8 != 0 {
            let meshes = self.r(0x18CCC, 0x7F1D0)?;
            for global in [0x7F3FC, 0x7F400] {
                self.w(0x18CE0, global, self.cursor)?;
                let mut count = self.r(0x18CE4, self.world)?;
                self.cursor = add(self.cursor, mul(count, 4));
                let mut index = 0;
                while index < count {
                    let table = self.r(0x18CFC, global)?;
                    self.w(0x18D08, add(table, mul(index, 4)), self.cursor)?;
                    let indices = self.r(0x18D0C, add(self.world, 0x4C))?;
                    let mesh = self.r(0x18D18, add(indices, mul(index, 4)))?;
                    let faces = self.r(0x18D38, add(add(meshes, mul(mesh, 0x68)), 0x54))?;
                    count = self.r(0x18D54, self.world)?;
                    index = add(index, 1);
                    self.cursor = add(self.cursor, mul(faces, 52));
                }
            }
        }
        let sound_flags = self.r(0x18D78, 0x7DFE8)?;
        let table = self.cursor;
        if sound_flags & 1 != 0 {
            let size = self.r(0x18D8C, self.cursor)?;
            self.cursor = add(table, if sound_flags & 0x12 != 0 { 8 } else { 4 });
            self.cursor = add(self.cursor, size);
            if sound_flags & 0x12 != 0 {
                let mut auxiliary = 0;
                if self.r(0x18DAC, 0x7DFC4)? & 0x200 != 0 {
                    auxiliary = self.cursor;
                    let n = self.take(0x18DC4)?;
                    self.cursor = add(self.cursor, mul(n, 40));
                }
                self.c(0x18DE0, Operation::SoundTables(auxiliary, table))?;
            } else if self.r(0x18DF0, 0x7DFC4)? & 0x200 != 0 {
                self.c(0x18E08, Operation::Diagnostic(0x7CD40))?;
                let n = self.take(0x18E10)?;
                self.cursor = add(self.cursor, mul(n, 40));
            }
        }
        let flags = self.r(0x18E28, 0x7DFC4)?;
        if flags & 0x8000000 != 0 {
            self.cursor = add(self.cursor, 8);
        }
        if flags & 0x100000 != 0 {
            let count = if flags & 0x1000000 != 0 {
                7
            } else if flags & 0x2000000 != 0 {
                10
            } else {
                6
            };
            self.cursor = add(self.cursor, count * 0xC00);
        }
        let flags = self.r(0x18E84, 0x7DFC4)?;
        let count = if flags & 0x40000000 != 0 {
            self.r(0x18E98, self.cursor)?
        } else {
            0x200
        };
        self.c(0x18E9C, Operation::LightAllocation(count))?;
        Ok(())
    }
}
/// Executes the full DPSX caller phase on one owner, retaining every source-ordered failure prefix.
pub fn execute(owner: &mut impl Owner, input: Input) -> Result<Report, ActorError> {
    let mut w = Walk {
        owner,
        budget: input.budget,
        cursor: 0,
        world: input.previous_world,
        chain: input.previous_chain,
    };
    w.w(0x18264, 0x7DFF4, 12)?;
    let allocation = w.alloc(0x18268, input.chunk_len)?;
    w.w(0x1827C, 0x7E0FC, allocation)?;
    w.c(0x18280, Operation::Read(allocation, input.chunk_len))?;
    w.cursor = w.r(0x18294, 0x7E0FC)?;
    w.w(0x1829C, 0x7DFF4, 24)?;
    w.c(0x182A0, Operation::Background(0x7CB88))?;
    let flags = w.take(0x182A8)?;
    w.w(0x182B0, 0x7DFC4, flags)?;
    let callback = w.r(0x182B4, w.cursor)?;
    w.cursor = add(w.cursor, 0x804);
    w.w(0x182C0, 0x7E000, callback)?;
    w.models()?;
    w.animations()?;
    w.meshes()?;
    w.world()?;
    w.colors()?;
    w.tail()?;
    Ok(Report {
        allocation,
        cursor: w.cursor,
        world: w.world,
        previous_chain: w.chain,
        next_pc: 0x179B4,
    })
}
