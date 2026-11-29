//! Original outer transition10160 and scene-reload10328, with required surviving native services.
//! This source composition does not authorize a World replacement or manufacture service success.
use crate::ActorError;
/// Source-selected native call, including arguments established by its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// JAL instruction selecting this operation.
    pub pc: u32,
    /// Original callee.
    pub target: u32,
    /// Only established argument registers, in source register order.
    pub arguments: Arguments,
}
/// Exact call shapes. No value is supplied for an unestablished register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arguments {
    /// No argument is established by this caller.
    None,
    /// The caller establishes a0 only.
    One(u32),
    /// The caller establishes a0,a1,a2.
    Three(u32, u32, u32),
}
/// Live engine/current scalar owner and required native callees.
pub trait Owner {
    /// Source byte or word read with independent validity.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Complete source store, preserving prior effects if a later operation fails.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Execute the exact selected call or return an error. There is no default successful callee.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}
fn call(o: &mut impl Owner, pc: u32, target: u32, arguments: Arguments) -> Result<u32, ActorError> {
    o.call(Call {
        pc,
        target,
        arguments,
    })
}
/// Source27A34. Its positive branch has a real8035C store; mode2 reads no current selectors.
pub fn keep_scene(o: &mut impl Owner) -> Result<bool, ActorError> {
    let mode = o.read(0x27A38, 0x7DBB8, 4)?;
    if !matches!(mode, 1 | 4 | 5 | 11) {
        return Ok(false);
    }
    if o.read(0x27A64, 0x7E4D0, 4)? != 1 {
        return Ok(false);
    }
    if o.read(0x27A78, 0x7E4C4, 4)? != 0 {
        return Ok(false);
    }
    if o.read(0x27A8C, 0x80350, 4)? != 0 {
        return Ok(false);
    }
    if o.read(0x27AA0, 0x7F480, 4)? != 3 {
        return Ok(false);
    }
    o.write(0x27AB4, 0x8035C, 4, 0)?;
    Ok(true)
}
/// Source10160..10194 after a nonzero post-state return. The caller must retain the completed
/// prefix and make failures terminal; a successful return alone is not loading authority.
pub fn leave_frame(o: &mut impl Owner) -> Result<(), ActorError> {
    if !keep_scene(o)? {
        call(o, 0x10170, 0x60B44, Arguments::One(0))?;
        call(o, 0x10178, 0x60DDC, Arguments::One(0))?;
        call(o, 0x10180, 0x52414, Arguments::None)?;
    }
    call(o, 0x10188, 0x60C7C, Arguments::One(3))?;
    Ok(())
}
/// Source10328..10480. Surviving scalar/current, clock, GPU, archive and CPU allocator owners
/// must be supplied continuously.111E0 updates graphics colors; the following27E88 state
/// entry, outside this function, selects17644 and the new room's constructors.
pub fn reload(o: &mut impl Owner) -> Result<(), ActorError> {
    if !keep_scene(o)? {
        let retained = o.read(0x10344, 0x7E120, 4)?;
        call(o, 0x10348, 0x10844, Arguments::One(retained))?;
        call(o, 0x10350, 0x190F0, Arguments::None)?;
        call(o, 0x10358, 0x4C30C, Arguments::None)?;
        if o.read(0x10364, 0x7E160, 4)? != 3 {
            call(o, 0x10374, 0x52324, Arguments::None)?;
            let mode = o.read(0x10380, 0x7DBB8, 4)?;
            if matches!(mode, 1 | 5 | 8) {
                call(o, 0x103A4, 0x53580, Arguments::One(0x7CA58))?;
            } else {
                call(o, 0x103B8, 0x53580, Arguments::One(0x7CA68))?;
                call(o, 0x103C4, 0x53644, Arguments::One(0x7CA78))?;
            }
            for (driver, read_pc, pc) in [
                (0, 0x103D8, 0x103DC),
                (1, 0x103E8, 0x103EC),
                (2, 0x103F8, 0x103FC),
            ] {
                let volume = (o.read(read_pc, 0x844D6, 1)? as u8 as i8 as i32) as u32;
                call(o, pc, 0x5254C, Arguments::Three(driver, volume, 0x80))?;
            }
            let mode = (o.read(0x10404, 0x844D8, 1)? as u8 as i8 as i32) as u32;
            call(o, 0x10408, 0x525EC, Arguments::One(mode))?;
        }
    }
    let counter = o.read(0x10414, 0x7FBF4, 4)?;
    o.write(0x1041C, 0x7FBB0, 4, 0)?;
    o.write(0x10424, 0x7FBF8, 4, 0)?;
    o.write(0x1042C, 0x803F4, 4, counter)?;
    call(o, 0x10430, 0x13B74, Arguments::One(0xA0))?;
    let counter = o.read(0x10444, 0x7FBF4, 4)?;
    o.write(0x10450, 0x7DC08, 1, 0)?;
    o.write(0x10458, 0x8035C, 4, 1)?;
    o.write(0x10460, 0x7DBC8, 4, counter)?;
    call(o, 0x10464, 0x111E0, Arguments::One(0x7CB88))?;
    o.write(0x10478, 0x7DBD0, 4, 0)
}
