//! Native chunk streaming service `506CC..5083C`.
//!
//! The component borrows one actual owner for the nullable chunk, its descriptor words and the
//! current context. Calls `4C948`, `4D1C8` and `4CD80` are mandatory services, not simulated
//! readiness. A callee may mutate the same owner, so every source load after a call reads it again.
//! The function has no lifecycle or retry state; the integrating owner must supply any new epoch.

use std::fmt;

/// Exact external calls made by the source function.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Call {
    /// `4C948(context, chunk, source, destination, amount)`.
    Transfer4C948 {
        /// Current `gp`-selected context address.
        context: u32,
        /// Actual chunk address.
        chunk: u32,
        /// Wrapping sum of chunk words `+54` and `+2C`.
        source: u32,
        /// Wrapping sum of chunk words `+58` and `+38`.
        destination: u32,
        /// Stack argument, possibly clamped to `0x2000`.
        amount: u32,
    },
    /// `4D1C8(chunk, position, 0, bytes)`.
    Read4D1C8 {
        /// Actual chunk address.
        chunk: u32,
        /// Current chunk word `+14`.
        position: u32,
        /// Original zero offset argument.
        offset: u32,
        /// Unsigned minimum of chunk `+4C` and remaining `+10`.
        bytes: u32,
    },
    /// `4CD80(buffer)` using the current chunk word `+0`.
    Release4CD80 {
        /// Actual buffer identity/address read immediately before the call.
        buffer: u32,
    },
}

/// Required mutable owner and backend services. No descriptor or context snapshot is retained.
pub trait Owner {
    /// Owner access or required service failure.
    type Error;

    /// Returns the current `gp`-selected context address at the indicated source load.
    fn context_address(&self, pc: u32) -> u32;
    /// Reads one actual chunk word, preserving unknown reaching bytes as `None`.
    fn chunk_word(&self, chunk: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error>;
    /// Reads one actual context word, preserving unknown reaching bytes as `None`.
    fn context_word(&self, context: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error>;
    /// Completes one actual chunk word store.
    fn store_chunk(
        &mut self,
        chunk: u32,
        offset: u32,
        pc: u32,
        value: u32,
    ) -> Result<(), Self::Error>;
    /// Executes a required call against this same owner and returns its full `v0` bits.
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, Self::Error>;
}

/// One completed source word store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original store instruction, including delay slots.
    pub pc: u32,
    /// Actual chunk compatibility address, calculated with wrapping addition.
    pub address: u32,
    /// Store width in bytes; this function stores words only.
    pub width: u8,
    /// Stored value after source wrapping arithmetic.
    pub value: u32,
}

/// Source-ordered completed effects and service results.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A chunk store completed in the actual owner.
    Store(Store),
    /// A required service is about to be called. A failing call has no matching `Return` event.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Full source arguments.
        call: Call,
    },
    /// A required service returned, including returns ignored by the source caller.
    Return {
        /// Original `jal` instruction.
        pc: u32,
        /// Full returned `v0` bits.
        value: u32,
    },
}

/// First failed operation. Every earlier completed mutation remains in the actual owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Actual chunk-word access failed.
    Chunk {
        /// Original load instruction.
        pc: u32,
        /// Required wrapping chunk address.
        address: u32,
        /// Owner failure.
        source: E,
    },
    /// Actual context-word access failed.
    Context {
        /// Original load instruction.
        pc: u32,
        /// Required wrapping context address.
        address: u32,
        /// Owner failure.
        source: E,
    },
    /// A required chunk word has no reaching writer.
    MissingChunk {
        /// Original load instruction.
        pc: u32,
        /// Required wrapping chunk address.
        address: u32,
    },
    /// A required context word has no reaching writer.
    MissingContext {
        /// Original load instruction.
        pc: u32,
        /// Required wrapping context address.
        address: u32,
    },
    /// A chunk store failed; its completion event is not emitted.
    Store {
        /// Original store instruction.
        pc: u32,
        /// Target wrapping chunk address.
        address: u32,
        /// Owner failure.
        source: E,
    },
    /// A required external call failed after the completed source prefix.
    Service {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Backend failure, never converted to an ordinary source return.
        source: E,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Chunk {
                pc,
                address,
                source,
            } => {
                write!(f, "chunk service read {address:#x} at {pc:#x}: {source}")
            }
            Self::Context {
                pc,
                address,
                source,
            } => {
                write!(
                    f,
                    "chunk service context read {address:#x} at {pc:#x}: {source}"
                )
            }
            Self::MissingChunk { pc, address } => {
                write!(f, "missing chunk service word {address:#x} at {pc:#x}")
            }
            Self::MissingContext { pc, address } => {
                write!(
                    f,
                    "missing chunk service context word {address:#x} at {pc:#x}"
                )
            }
            Self::Store {
                pc,
                address,
                source,
            } => {
                write!(f, "chunk service store {address:#x} at {pc:#x}: {source}")
            }
            Self::Service { pc, call, source } => {
                write!(f, "chunk service call {call:?} at {pc:#x}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes one source call. Null returns `FFFFFFFF` without any owner access or event.
///
/// Nonzero returns from all three services are recorded and otherwise ignored. Release instead
/// returns zero because `50820` sets `s2` in the jump delay slot before `4CD80` executes.
pub fn service<O: Owner>(
    owner: &mut O,
    chunk: u32,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<O::Error>> {
    if chunk == 0 {
        return Ok(u32::MAX);
    }
    let destination = chunk_word(owner, chunk, 0x58, 0x506EC)?;
    let mut amount = chunk_word(owner, chunk, 0x24, 0x506F0)?;
    if destination != 0 && (amount as i32) >= 0x2001 {
        amount = 0x2000;
    }
    if amount != 0 {
        let destination = chunk_word(owner, chunk, 0x58, 0x50710)?;
        if destination == 0 {
            return finish_without_destination(owner, chunk, &mut observe);
        }
        let context = owner.context_address(0x50720);
        let source = chunk_word(owner, chunk, 0x54, 0x50724)?
            .wrapping_add(chunk_word(owner, chunk, 0x2C, 0x50728)?);
        let destination = destination.wrapping_add(chunk_word(owner, chunk, 0x38, 0x5072C)?);
        let call = Call::Transfer4C948 {
            context,
            chunk,
            source,
            destination,
            amount,
        };
        service_call(owner, 0x50738, call, &mut observe)?;

        let old_38 = chunk_word(owner, chunk, 0x38, 0x50740)?;
        let old_24 = chunk_word(owner, chunk, 0x24, 0x50744)?;
        store(
            owner,
            chunk,
            0x38,
            0x5074C,
            old_38.wrapping_add(amount),
            &mut observe,
        )?;
        let old_2c = chunk_word(owner, chunk, 0x2C, 0x50750)?;
        store(
            owner,
            chunk,
            0x24,
            0x50758,
            old_24.wrapping_sub(amount),
            &mut observe,
        )?;
        store(
            owner,
            chunk,
            0x2C,
            0x50760,
            old_2c.wrapping_add(amount),
            &mut observe,
        )?;
    }

    if chunk_word(owner, chunk, 0x58, 0x50764)? == 0 {
        return finish_without_destination(owner, chunk, &mut observe);
    }
    let context = owner.context_address(0x50774);
    let first = context_word(owner, context, 0x168, 0x5077C)?;
    let second = context_word(owner, context, 0x16C, 0x50780)?;
    if first != second {
        return Ok(u32::MAX);
    }
    let current = chunk_word(owner, chunk, 0x20, 0x50790)?;
    let limit = chunk_word(owner, chunk, 0x28, 0x50794)?;
    if current < limit {
        return Ok(u32::MAX);
    }
    let remaining = chunk_word(owner, chunk, 0x10, 0x507A8)?;
    store(owner, chunk, 0x20, 0x507AC, 0, &mut observe)?;
    store(owner, chunk, 0x2C, 0x507B4, 0, &mut observe)?;
    if remaining == 0 {
        return release(owner, chunk, &mut observe);
    }
    let capacity = chunk_word(owner, chunk, 0x4C, 0x507B8)?;
    let bytes = capacity.min(remaining);
    let position = chunk_word(owner, chunk, 0x14, 0x507D4)?;
    let call = Call::Read4D1C8 {
        chunk,
        position,
        offset: 0,
        bytes,
    };
    service_call(owner, 0x507D8, call, &mut observe)?;
    let old_14 = chunk_word(owner, chunk, 0x14, 0x507E0)?;
    let old_10 = chunk_word(owner, chunk, 0x10, 0x507E4)?;
    store(owner, chunk, 0x28, 0x507E8, bytes, &mut observe)?;
    store(
        owner,
        chunk,
        0x14,
        0x507F4,
        old_14.wrapping_add(bytes),
        &mut observe,
    )?;
    store(
        owner,
        chunk,
        0x10,
        0x507FC,
        old_10.wrapping_sub(bytes),
        &mut observe,
    )?;
    Ok(u32::MAX)
}

fn finish_without_destination<O: Owner>(
    owner: &mut O,
    chunk: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<O::Error>> {
    let remaining = chunk_word(owner, chunk, 0x24, 0x50800)?;
    let current = chunk_word(owner, chunk, 0x20, 0x50804)?;
    if (remaining as i32) < (current as i32) {
        return Ok(u32::MAX);
    }
    release(owner, chunk, observe)
}

fn release<O: Owner>(
    owner: &mut O,
    chunk: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<O::Error>> {
    let buffer = chunk_word(owner, chunk, 0, 0x50818)?;
    service_call(owner, 0x5081C, Call::Release4CD80 { buffer }, observe)?;
    Ok(0)
}

fn service_call<O: Owner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<O::Error>> {
    observe(Event::Call { pc, call });
    let value = owner
        .call(pc, call)
        .map_err(|source| Error::Service { pc, call, source })?;
    observe(Event::Return { pc, value });
    Ok(())
}

fn chunk_word<O: Owner>(
    owner: &O,
    chunk: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<O::Error>> {
    let address = chunk.wrapping_add(offset);
    owner
        .chunk_word(chunk, offset, pc)
        .map_err(|source| Error::Chunk {
            pc,
            address,
            source,
        })?
        .ok_or(Error::MissingChunk { pc, address })
}

fn context_word<O: Owner>(
    owner: &O,
    context: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<O::Error>> {
    let address = context.wrapping_add(offset);
    owner
        .context_word(context, offset, pc)
        .map_err(|source| Error::Context {
            pc,
            address,
            source,
        })?
        .ok_or(Error::MissingContext { pc, address })
}

fn store<O: Owner>(
    owner: &mut O,
    chunk: u32,
    offset: u32,
    pc: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<O::Error>> {
    let address = chunk.wrapping_add(offset);
    owner
        .store_chunk(chunk, offset, pc, value)
        .map_err(|source| Error::Store {
            pc,
            address,
            source,
        })?;
    observe(Event::Store(Store {
        pc,
        address,
        width: 4,
        value,
    }));
    Ok(())
}
