//! Source6F08C: chunked reverb-buffer DMA and actual SDK event wait.
//! The required owner supplies the same globals, DMA channel and registry throughout the call.
use crate::sound_sdk_reverb::{self as reverb, Globals, ResourceReverbTables};

/// Immutable CPU source used by every clear chunk, parsed from the original resource.
#[derive(hp2_checkpoint::Snapshot)]
pub struct Block {
    bytes: [Option<u8>; 1024],
}
impl Block {
    /// Reads the complete initialized-data block at7A92C; no RAM snapshot is accepted.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, reverb::ResourceError> {
        let bytes = source
            .get(0x7A92C - 0xF800..0x7A92C - 0xF800 + 1024)
            .ok_or(reverb::ResourceError {
                address: 0x7A92C,
                width: 1024,
            })?;
        Ok(Self {
            bytes: std::array::from_fn(|i| bytes.get(i).copied()),
        })
    }
    /// Actual original CPU address of this immutable source.
    pub const fn address(&self) -> u32 {
        0x7A92C
    }
    /// Complete source byte validity, for the actual DMA channel.
    pub const fn bytes(&self) -> &[Option<u8>; 1024] {
        &self.bytes
    }
}

/// Required source callees on the same owner as the globals. No default successes are supplied.
pub trait Owner: Globals {
    /// DMA/event failure independent of global accesses.
    type ServiceError;
    /// Executes6E630; the caller deliberately ignores its actual return.
    fn command(
        &mut self,
        pc: u32,
        command: u32,
        arg1: u32,
        arg2: u32,
    ) -> Result<u32, Self::ServiceError>;
    /// Waits on the actual75A64 event, through physical DMA completion and kernel dispatch.
    fn wait_event(&mut self, pc: u32, handle: u32) -> Result<(), Self::ServiceError>;
}
/// Completed wrapper effects; nested DMA/kernel effects remain on their own owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A completed source global store.
    Store(reverb::Store),
    /// A completed source DMA command and its source-ignored return.
    Command {
        /// Source JAL instruction.
        pc: u32,
        /// Command selector in a0.
        command: u32,
        /// Established a1, or zero when unused by this command.
        arg1: u32,
        /// Established a2, or zero when unused by this command.
        arg2: u32,
        /// Actual callee return, ignored by the source wrapper.
        result: u32,
    },
    /// Actual event wait completed.
    Wait {
        /// Source JAL instruction.
        pc: u32,
        /// Actual SDK-opened event word.
        handle: u32,
    },
}
/// First failure, retaining the complete preceding store/callee prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<G, S> {
    /// Shared SDK/global view rejected an access.
    Global {
        /// Actual failing access instruction.
        pc: u32,
        /// Shared SDK/global address.
        address: u32,
        /// Provider failure.
        source: G,
    },
    ///6EB2C rejected a required access or a bounded table.
    Address(reverb::Error<G, std::convert::Infallible, std::convert::Infallible>),
    /// A required DMA or event operation failed.
    Service {
        /// Actual failing JAL instruction.
        pc: u32,
        /// Required service failure.
        source: S,
    },
}
/// Executes6F08C..6F21C, returning the source zero or unsigned-encoded minus one.
/// A caller must make a failed operation terminal; restoration is a success suffix, not cleanup.
pub fn execute<O: Owner>(
    owner: &mut O,
    tables: &ResourceReverbTables,
    index: u32,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<O::Error, O::ServiceError>> {
    let Some(address) = usize::try_from(index).ok().and_then(|i| tables.address(i)) else {
        return Ok(u32::MAX);
    };
    if reverb::check_address_6eb2c(owner, address).map_err(Error::Address)? != 0 {
        return Ok(u32::MAX);
    }
    let shift = word(owner, if index == 0 { 0x6F0F8 } else { 0x6F118 }, 0x7A4C4)? & 31;
    let (mut remaining, mut destination) = if index == 0 {
        (0x10u32.wrapping_shl(shift), 0xFFF0u32.wrapping_shl(shift))
    } else {
        (
            0x10000u32.wrapping_sub(address).wrapping_shl(shift),
            address.wrapping_shl(shift),
        )
    };
    let mode = word(owner, 0x6F12C, 0x7A4B8)?;
    if mode == 1 {
        store(owner, 0x6F140, 0x7A4B8, 0, &mut observe)?;
    }
    let callback = if word(owner, 0x6F14C, 0x7A4D4)? != 0 {
        let saved = word(owner, 0x6F160, 0x7A4D4)?;
        store(owner, 0x6F170, 0x7A4D4, 0, &mut observe)?;
        saved
    } else {
        0
    };
    loop {
        let last = remaining <= 0x400;
        let count = if last { remaining } else { 0x400 };
        for (pc, command, arg1, arg2) in [
            (0x6F18C, 2, destination, 0),
            (0x6F194, 1, 0, 0),
            (0x6F1A8, 3, 0x7A92C, count),
        ] {
            let result = owner
                .command(pc, command, arg1, arg2)
                .map_err(|source| Error::Service { pc, source })?;
            observe(Event::Command {
                pc,
                command,
                arg1,
                arg2,
                result,
            });
        }
        // Both arithmetic operations precede WaitEvent (one is its JAL delay slot).
        let handle = word(owner, 0x6F1B4, 0x75A64)?;
        remaining = remaining.wrapping_sub(0x400);
        destination = destination.wrapping_add(0x400);
        owner
            .wait_event(0x6F1BC, handle)
            .map_err(|source| Error::Service {
                pc: 0x6F1BC,
                source,
            })?;
        observe(Event::Wait {
            pc: 0x6F1BC,
            handle,
        });
        if last {
            break;
        }
    }
    if mode == 1 {
        store(owner, 0x6F1D8, 0x7A4B8, mode, &mut observe)?;
    }
    if callback != 0 {
        store(owner, 0x6F1F4, 0x7A4D4, callback, &mut observe)?;
    }
    Ok(0)
}
fn word<O: Owner>(
    owner: &mut O,
    pc: u32,
    address: u32,
) -> Result<u32, Error<O::Error, O::ServiceError>> {
    owner.word(pc, address).map_err(|source| Error::Global {
        pc,
        address,
        source,
    })
}
fn store<O: Owner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut impl FnMut(Event),
) -> Result<(), Error<O::Error, O::ServiceError>> {
    owner
        .store(pc, address, 4, value)
        .map_err(|source| Error::Global {
            pc,
            address,
            source,
        })?;
    observe(Event::Store(reverb::Store {
        pc,
        address,
        width: 4,
        value,
    }));
    Ok(())
}
