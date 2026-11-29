//! Source SDK mode switch `60C7C`, including its conditional per-port recovery calls.
//!
//! This function is not GPU DisplayMask (`5E544`). Its scalar/port history belongs to the caller;
//! it does not synthesize PAD interrupts or initialize the counters it reads.
use crate::{ActorError, effect_nodes::Store, engine_globals::Globals};

/// Actual indirect recovery call selected by `60C7C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Call {
    /// Source JALR instruction.
    pub pc: u32,
    /// Target freshly loaded from `75948`.
    pub target: u32,
    /// Port record argument, including the second port's delay-slot `+F0`.
    pub argument: u32,
}

/// Executes `60C7C..60D90` on existing SDK scalars and returns its previous packed mode.
/// A failed recovery call retains earlier mode stores but not the following counter reset.
pub fn execute(
    globals: &mut Globals,
    mode: u32,
    mut call: impl FnMut(&mut Globals, Call) -> Result<(), ActorError>,
    mut observe: impl FnMut(Store),
) -> Result<u32, ActorError> {
    struct Adapter<'a, C, O> {
        globals: &'a mut Globals,
        call: C,
        observe: O,
    }
    impl<C, O> Owner for Adapter<'_, C, O>
    where
        C: FnMut(&mut Globals, Call) -> Result<(), ActorError>,
        O: FnMut(Store),
    {
        fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
            self.globals.read(pc, address, width)
        }
        fn write(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
            self.globals.write(pc, address, 4, value)?;
            (self.observe)(Store {
                pc,
                address,
                width: 4,
                value,
            });
            Ok(())
        }
        fn call(&mut self, call: Call) -> Result<(), ActorError> {
            (self.call)(self.globals, call)
        }
    }
    execute_owner(
        &mut Adapter {
            globals,
            call: &mut call,
            observe: &mut observe,
        },
        mode,
    )
}

/// Short-borrow access to the single SDK scalar owner and conditional recovery operation.
pub trait Owner {
    /// Reads an actual source word; unknown bytes remain errors.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Performs one source word store.
    fn write(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError>;
    /// Executes the selected recovery before the following counter reset.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

/// Runs the same `60C7C` source on a retained platform owner without mirroring its globals.
pub fn execute_owner(owner: &mut impl Owner, mode: u32) -> Result<u32, ActorError> {
    let second = owner.read(0x60C80, 0x75998, 4)?;
    let first = owner.read(0x60C88, 0x75994, 4)?;
    let previous = second.wrapping_shl(1) | u32::from(first == 0);
    if previous == mode {
        return Ok(previous);
    }
    owner.write(0x60CBC, 0x7597C, 0)?;
    if mode & 1 != 0 {
        let count = owner.read(0x60CD0, 0x8B9E8, 4)?;
        owner.write(0x60CD8, 0x75994, 0)?;
        if count as i32 >= 150 {
            let argument = owner.read(0x60CEC, 0x75978, 4)?;
            let target = owner.read(0x60CF4, 0x75948, 4)?;
            owner.call(Call {
                pc: 0x60CFC,
                target,
                argument,
            })?;
        }
        owner.write(0x60D08, 0x8B9E8, 0)?;
    } else {
        owner.write(0x60D10, 0x75994, 1)?;
    }
    if mode & 2 != 0 {
        let count = owner.read(0x60D28, 0x8B9EC, 4)?;
        owner.write(0x60D30, 0x75998, 1)?;
        if count as i32 >= 150 {
            let argument = owner.read(0x60D44, 0x75978, 4)?.wrapping_add(0xF0);
            let target = owner.read(0x60D4C, 0x75948, 4)?;
            owner.call(Call {
                pc: 0x60D54,
                target,
                argument,
            })?;
        }
        owner.write(0x60D60, 0x8B9EC, 0)?;
    } else {
        owner.write(0x60D68, 0x75998, 0)?;
    }
    owner.write(0x60D74, 0x7597C, 1)?;
    Ok(previous)
}
