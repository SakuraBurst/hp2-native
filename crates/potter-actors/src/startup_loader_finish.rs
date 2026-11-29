//! Native PORT/END and `17644` return path, with real nested services and source-ordered bytes.
//! The caller retains the chunk loop, its end counter, initial arguments and actual world pointer.
use crate::ActorError;
mod current;
/// Required external operations; no current-memory or graphics result is supplied implicitly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Source `107EC`, returning its actual allocation pointer.
    Allocate(u32),
    /// Source `10CF4(destination,length)` on the current selected file.
    Read(u32, u32),
    /// Source `10F1C`, returning the actual reader-position arithmetic.
    Position,
    /// Complete `526A4` on the actual zone and mode1 owners. Its first argument is unused.
    RelocateSound(u32),
    /// Source `10CC4`, including the original callback reset.
    Close,
    /// Source `5E5DC(0)`.
    DrawSync,
    /// Source `5E888` with typed caller-local rectangle and actual resource pointer.
    LoadImage([u16; 4], u32),
}
/// Actual physical, scalar, current-memory and nested-service owners.
pub trait Owner {
    /// Little-endian unsigned source load, with width1/2/4 and its original PC.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Completed source store; failure keeps all earlier effects.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Actual nested operation. Allocate and Position require the real source return word.
    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, ActorError>;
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
}
impl<O: Owner> Walk<'_, O> {
    fn step(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.budget == 0 {
            return Err(ActorError::Range(format!("loader finish budget at {pc:X}")));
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
        self.owner.write(
            pc,
            a,
            w,
            v & match w {
                1 => 255,
                2 => 65535,
                _ => u32::MAX,
            },
        )
    }
    fn c(&mut self, pc: u32, c: Call) -> Result<Option<u32>, ActorError> {
        self.step(pc)?;
        self.owner.call(pc, c)
    }
    fn value(&mut self, pc: u32, c: Call) -> Result<u32, ActorError> {
        self.c(pc, c)?
            .ok_or_else(|| ActorError::Range(format!("loader finish missing return at {pc:X}")))
    }
    fn portals(&mut self) -> Result<(), ActorError> {
        let count = self.r(0x5A78C, 0x7F70C, 4)?;
        if count == 0 {
            return Ok(());
        }
        let sectors = self.r(0x5A7A0, 0x80404, 4)?;
        let mut portal = self.r(0x5A7A8, 0x802C8, 4)?;
        for _ in 0..count {
            let first = self.r(0x5A7B0, portal, 4)?;
            let second = self.r(0x5A7C4, add(portal, 4), 4)?;
            self.w(0x5A7CC, portal, 4, add(sectors, mul(first, 12)))?;
            self.w(0x5A7E0, add(portal, 4), 4, add(sectors, mul(second, 12)))?;
            portal = add(portal, 32);
        }
        Ok(())
    }
    fn zones(&mut self, world: u32) -> Result<(), ActorError> {
        if self.r(0x18EFC, 0x7E500, 4)? == 0 {
            return Ok(());
        }
        let count = self.r(0x18F0C, add(world, 12), 4)?;
        let zones = self.value(0x18F10, Call::Allocate(count))?;
        let mut count = self.r(0x18F18, add(world, 12), 4)?;
        self.w(0x18F20, 0x7E4C8, 4, zones)?;
        let mut i = 0;
        while i < count {
            let base = self.r(0x18F30, 0x7E4C8, 4)?;
            self.w(0x18F3C, add(base, i), 1, 0)?;
            count = self.r(0x18F40, add(world, 12), 4)?;
            i = add(i, 1);
        }
        let mut count = self.r(0x18F58, 0x7E500, 4)?;
        let mut sector_index = 0;
        while sector_index < count {
            let table = self.r(0x18F70, 0x80404, 4)?;
            let offset = mul(sector_index, 12);
            let mut cells = self.r(0x18F7C, add(add(table, offset), 2), 1)?;
            let mut index = self.r(0x18F80, add(add(table, offset), 4), 2)?;
            let mut j = 0;
            let mut table = table;
            while j < cells {
                let list = self.r(0x18F90, 0x7E540, 4)?;
                let cell = self.r(0x18FA0, add(list, mul(index, 2)), 2)?;
                let zones = self.r(0x18FA8, 0x7E4C8, 4)?;
                let zone = self.r(0x18FAC, add(add(table, offset), 1), 1)?;
                self.w(0x18FB4, add(zones, cell), 1, zone)?;
                table = self.r(0x18FBC, 0x80404, 4)?;
                cells = self.r(0x18FC8, add(add(table, offset), 2), 1)?;
                index = add(index, 1);
                j = add(j, 1);
            }
            count = self.r(0x18FE0, 0x7E500, 4)?;
            sector_index = add(sector_index, 1);
        }
        Ok(())
    }
    fn texture(&mut self) -> Result<(), ActorError> {
        self.c(0x23C60, Call::DrawSync)?;
        self.c(
            0x23C74,
            Call::LoadImage([0x3C0, 0x100, 0x10, 0x40], 0x5C6E8),
        )?;
        self.c(0x23C7C, Call::DrawSync)?;
        self.c(0x23C9C, Call::DrawSync)?;
        self.c(0x23CA8, Call::LoadImage([0x3C0, 0x140, 0x10, 1], 0x5C6C8))?;
        self.c(0x23CB0, Call::DrawSync)?;
        Ok(())
    }
}
/// Actual PORT allocation and loader-loop continuation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PortReport {
    /// Real `107EC` result.
    pub base: u32,
    /// Actual resource sector count.
    pub sectors: u32,
    /// Actual resource portal count.
    pub portals: u32,
    /// Next source PC in the WAD loop.
    pub next_pc: u32,
}
/// Executes17E58..17ED0, including both pointer stores per portal in5A788.
pub fn load_port(
    owner: &mut impl Owner,
    bytes: u32,
    budget: usize,
) -> Result<PortReport, ActorError> {
    let mut w = Walk { owner, budget };
    let base = w.value(0x17E5C, Call::Allocate(bytes))?;
    w.c(0x17E6C, Call::Read(base, bytes))?;
    let sectors = w.r(0x17E74, base, 4)?;
    w.w(0x17E80, 0x7E500, 4, sectors)?;
    let portals = w.r(0x17E84, add(base, 4), 4)?;
    let records = add(base, 8);
    w.w(0x17E9C, 0x802C8, 4, records)?;
    w.w(0x17EA4, 0x7F70C, 4, portals)?;
    let sector_records = add(records, mul(portals, 32));
    w.w(0x17EB4, 0x80404, 4, sector_records)?;
    w.w(0x17EC0, 0x7E540, 4, add(sector_records, mul(sectors, 12)))?;
    w.portals()?;
    Ok(PortReport {
        base,
        sectors,
        portals,
        next_pc: 0x179B4,
    })
}
/// Executes17A78..17AB0 and returns the wrapping16-bit caller-local end counter.
/// A nonzero END length relocates sound on the actual archive position; no END payload is read.
pub fn end_chunk(
    owner: &mut impl Owner,
    length: u32,
    counter: u16,
    budget: usize,
) -> Result<u16, ActorError> {
    let mut w = Walk { owner, budget };
    if length != 0 {
        let position = w.value(0x17A88, Call::Position)?;
        w.c(0x17A94, Call::RelocateSound(position))?;
    }
    w.w(0x17AA4, 0x7DFF4, 4, 100)?;
    Ok(counter.wrapping_add(1))
}
/// Executes18EF0..190EC on the actual world and original four loader arguments.
/// It returns the same world pointer only after close, zones, texture and selected history stores.
pub fn finish(
    owner: &mut impl Owner,
    world: u32,
    args: [u32; 4],
    budget: usize,
) -> Result<u32, ActorError> {
    let mut w = Walk { owner, budget };
    w.c(0x18EF0, Call::Close)?;
    w.zones(world)?;
    let mode = w.r(0x18FFC, 0x7DBB8, 4)?;
    for (pc, a, width, v) in [
        (0x19008, 0x7DC68, 4, 0),
        (0x19010, 0x7DC64, 4, 0),
        (0x19018, 0x7F71C, 1, 0),
        (0x19020, 0x7CE34, 4, 1),
    ] {
        w.w(pc, a, width, v)?;
    }
    if !matches!(mode, 8 | 1 | 5 | 11 | 6) {
        w.texture()?;
    }
    if args[2] != 999 && args[1] != 0 {
        w.save_previous()?;
        w.save_level(args[1], args[2])?;
        for ((pc, address), value) in [
            (0x190A0, 0x7E4D0),
            (0x190A8, 0x7E4C4),
            (0x190B0, 0x80350),
            (0x190B8, 0x7F480),
        ]
        .into_iter()
        .zip(args)
        {
            w.w(pc, address, 4, value)?;
        }
    }
    Ok(world)
}
