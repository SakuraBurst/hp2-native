//! Native `4D1C8` read-command insertion into the actual context command pool.
//!
//! `4CE8C` dispatch is an explicit service. Its return bits are preserved. A typed failure keeps
//! completed stores; the enclosing loader owns terminal/retry policy.
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use std::fmt;

/// Bounded source descriptor access, kept separate from command storage.
pub trait ReadDescriptor {
    /// Descriptor-specific access failure.
    type Error;
    /// Source-compatible address of this descriptor.
    fn guest_base(&self) -> u32;
    /// Reads a known descriptor word at the indicated original instruction.
    fn word(&self, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error>;
}
/// Original scalar read arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadInput {
    /// File byte position, shifted unsigned by eleven.
    pub file_position: u32,
    /// Destination-relative byte offset.
    pub offset: u32,
    /// Byte count, rounded with wrapping addition to a 2048-byte multiple.
    pub bytes: u32,
}
/// Immediate dispatch boundary operating on the same borrowed context command pool.
pub trait ReadDispatch {
    /// Dispatch-specific terminal failure.
    type Error;
    /// Executes `4CE8C` for a checked command index and returns its full original result bits.
    fn dispatch(
        &mut self,
        context: &mut ContextInitState,
        command: usize,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error>;
}
/// Source failure with all earlier writes retained in their real owner.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadError<D, S> {
    /// The source dereferences the descriptor before its nullable-buffer gate.
    NullDescriptor,
    /// Descriptor access failed at a source read.
    Descriptor {
        /// Original read instruction.
        pc: u32,
        /// Adapter error.
        source: D,
    },
    /// Required descriptor bytes lack a reaching writer.
    MissingDescriptor {
        /// Original read instruction.
        pc: u32,
        /// Descriptor byte offset.
        offset: u32,
    },
    /// Context or command access failed.
    Context {
        /// Original instruction at the attempted access.
        pc: u32,
        /// Checked owner error.
        source: ContextInitAccessError,
    },
    /// Context/command word lacks a reaching writer.
    MissingWord {
        /// Original read instruction.
        pc: u32,
        /// Byte offset in the context or command record.
        offset: u32,
    },
    /// Immediate `4CE8C` dispatch failed after the queue-prefix stores.
    Dispatch(S),
}
impl<D: fmt::Display, S: fmt::Display> fmt::Display for ReadError<D, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullDescriptor => f.write_str("null read descriptor at 4D1D0"),
            Self::Descriptor { pc, source } => write!(f, "read descriptor at {pc:#x}: {source}"),
            Self::MissingDescriptor { pc, offset } => {
                write!(f, "missing read descriptor +{offset:#x} at {pc:#x}")
            }
            Self::Context { pc, source } => write!(f, "read command owner at {pc:#x}: {source}"),
            Self::MissingWord { pc, offset } => {
                write!(f, "missing read command/context +{offset:#x} at {pc:#x}")
            }
            Self::Dispatch(source) => write!(f, "read dispatch 4CE8C: {source}"),
        }
    }
}
impl<D: std::error::Error + 'static, S: std::error::Error + 'static> std::error::Error
    for ReadError<D, S>
{
}

/// Executes `4D1C8` and reports each completed store before the next source action.
pub fn request<D: ReadDescriptor, S: ReadDispatch>(
    context: &mut ContextInitState,
    descriptor: &D,
    input: ReadInput,
    service: &mut S,
    mut observe: impl FnMut(ContextInitEvent),
) -> Result<u32, ReadError<D::Error, S::Error>> {
    if descriptor.guest_base() == 0 {
        return Err(ReadError::NullDescriptor);
    }
    let buffer = descriptor
        .word(0, 0x4D1D0)
        .map_err(|source| ReadError::Descriptor {
            pc: 0x4D1D0,
            source,
        })?
        .ok_or(ReadError::MissingDescriptor {
            pc: 0x4D1D0,
            offset: 0,
        })?;
    if buffer == 0 {
        return Ok(0);
    }
    let address = context_word(context, 0x16C, 0x4D1E8)?;
    let command = context
        .command_index(address)
        .map_err(|source| ReadError::Context {
            pc: 0x4D1F0,
            source,
        })?;
    if command_word(context, command, 4, 0x4D1F0)? != 0 {
        return Ok(0);
    }
    for (pc, offset, value) in [
        (0x4D204, 0xC, input.file_position >> 11),
        (0x4D214, 8, input.bytes.wrapping_add(0x7FF) & !0x7FF),
        (0x4D21C, 0x18, descriptor.guest_base()),
        (0x4D220, 0x10, input.offset),
        (0x4D228, 4, 1),
    ] {
        context
            .store_command_word(pc, command, offset, value, &mut observe)
            .map_err(|source| ReadError::Context { pc, source })?;
    }
    let serial = descriptor
        .word(0x5C, 0x4D22C)
        .map_err(|source| ReadError::Descriptor {
            pc: 0x4D22C,
            source,
        })?
        .ok_or(ReadError::MissingDescriptor {
            pc: 0x4D22C,
            offset: 0x5C,
        })?;
    context
        .store_command_word(0x4D234, command, 0x14, serial, &mut observe)
        .map_err(|source| ReadError::Context {
            pc: 0x4D234,
            source,
        })?;
    let next = command_word(context, command, 0, 0x4D240)?;
    let head = context_word(context, 0x168, 0x4D244)?;
    context
        .store_context_word(0x4D250, 0x16C, next, &mut observe)
        .map_err(|source| ReadError::Context {
            pc: 0x4D250,
            source,
        })?;
    if head == address {
        context
            .store_command_word(0x4D258, command, 4, 2, &mut observe)
            .map_err(|source| ReadError::Context {
                pc: 0x4D258,
                source,
            })?;
        service
            .dispatch(context, command, &mut observe)
            .map_err(ReadError::Dispatch)
    } else {
        Ok(0)
    }
}
fn context_word<D, S>(
    context: &ContextInitState,
    offset: u32,
    pc: u32,
) -> Result<u32, ReadError<D, S>> {
    context
        .context_word(offset)
        .map_err(|source| ReadError::Context { pc, source })?
        .ok_or(ReadError::MissingWord { pc, offset })
}
fn command_word<D, S>(
    context: &ContextInitState,
    index: usize,
    offset: u32,
    pc: u32,
) -> Result<u32, ReadError<D, S>> {
    context
        .command_word(index, offset)
        .map_err(|source| ReadError::Context { pc, source })?
        .ok_or(ReadError::MissingWord { pc, offset })
}
