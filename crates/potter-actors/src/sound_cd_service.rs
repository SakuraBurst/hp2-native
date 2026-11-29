//! Native background CD/read queue service `4CB1C..4CC64` on the actual first command pool.
//!
//! Every `4CE8C` call goes through the existing `ReadDispatch` implementation. The readiness
//! tail at `4CC00` is part of the same function, not a separate wrapper or a timing source.

use std::fmt;

use crate::sound_cd_complete::DescriptorStorage;
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_read_request::ReadDispatch;

/// Exact critical/SDK operation required by the background service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ServiceCall {
    /// `626BC(a0, a1, a2)`; this function uses `(1,0,0)` and `(9,0,0)`.
    Call626Bc {
        /// Original `a0` command.
        command: u32,
        /// Original `a1`, zero here.
        argument_1: u32,
        /// Original `a2`, zero here.
        argument_2: u32,
    },
    /// `659CC()` whose full return word is tested for `0x10` or `0x2`.
    Call659Cc,
}

/// Required critical/SDK backend operating on the same actual context.
pub trait ServiceBackend {
    /// Backend-specific terminal failure.
    type Error;

    /// Executes one call and returns its original `v0` bits.
    fn call(
        &mut self,
        pc: u32,
        call: ServiceCall,
        context: &mut ContextInitState,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
}

/// Source-ordered service diagnostics, including nested actual dispatch stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Completed context or first-pool command store, including nested `4CE8C` stores.
    Context(ContextInitEvent),
    /// Actual `4CE8C` offered at its exact call site.
    Dispatch {
        /// Original `jal` instruction.
        pc: u32,
        /// Checked native index in the first read-command pool.
        command: usize,
    },
    /// Required critical/SDK call offered before its own effects or failure.
    Backend {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact typed call arguments.
        call: ServiceCall,
    },
}

/// Terminal service error with every earlier completed mutation retained.
#[derive(Debug, PartialEq, Eq)]
pub enum ServiceError<D, P, S> {
    /// Original `4CB30` would dereference a null context.
    NullContext,
    /// Context access failed.
    Context {
        /// Original context access instruction.
        pc: u32,
        /// Checked owner error.
        source: ContextInitAccessError,
    },
    /// Required context bytes have no reaching writer.
    MissingContext {
        /// Original load instruction.
        pc: u32,
        /// Context byte offset.
        offset: u32,
    },
    /// First-pool command access or link resolution failed.
    Command {
        /// Original command access instruction.
        pc: u32,
        /// Checked owner error.
        source: ContextInitAccessError,
    },
    /// Required first-pool command bytes have no reaching writer.
    MissingCommand {
        /// Original load instruction.
        pc: u32,
        /// Command byte offset.
        offset: u32,
    },
    /// Actual `4CE8C` failed after its own completed prefix.
    Dispatch {
        /// Original `jal` instruction.
        pc: u32,
        /// Dispatch error.
        source: D,
    },
    /// Required critical/SDK backend failed after its own completed prefix.
    Backend {
        /// Original `jal` instruction.
        pc: u32,
        /// Backend error.
        source: P,
    },
    /// Bounded descriptor/buffer provider rejected a skip-helper read.
    Storage {
        /// Original read instruction.
        pc: u32,
        /// Provider error.
        source: S,
    },
    /// Required descriptor bytes have no reaching writer.
    MissingDescriptor {
        /// Original read instruction.
        pc: u32,
        /// Actual descriptor pointer.
        descriptor: u32,
        /// Descriptor byte offset.
        offset: u32,
    },
    /// Descriptor or buffer word address is misaligned.
    Misaligned {
        /// Original read instruction.
        pc: u32,
        /// Rejected wrapping address.
        address: u32,
        /// Source width.
        width: u8,
    },
    /// Corrupt pool links did not reach a free/valid command within the owned bound.
    LinkLoop,
    /// Repeated dispatch/skip iterations did not reach the source tail within the owned bound.
    ServiceLoop,
}

impl<D: fmt::Display, P: fmt::Display, S: fmt::Display> fmt::Display for ServiceError<D, P, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullContext => f.write_str("null sound context at 4CB30"),
            Self::Context { pc, source } => write!(f, "CD service context at {pc:#x}: {source}"),
            Self::MissingContext { pc, offset } => {
                write!(f, "missing CD service context +{offset:#x} at {pc:#x}")
            }
            Self::Command { pc, source } => write!(f, "CD service command at {pc:#x}: {source}"),
            Self::MissingCommand { pc, offset } => {
                write!(f, "missing CD service command +{offset:#x} at {pc:#x}")
            }
            Self::Dispatch { pc, source } => write!(f, "CD service dispatch at {pc:#x}: {source}"),
            Self::Backend { pc, source } => write!(f, "CD service backend at {pc:#x}: {source}"),
            Self::Storage { pc, source } => write!(f, "CD service storage at {pc:#x}: {source}"),
            Self::MissingDescriptor {
                pc,
                descriptor,
                offset,
            } => write!(
                f,
                "missing CD service descriptor {descriptor:#x}+{offset:#x} at {pc:#x}"
            ),
            Self::Misaligned { pc, address, width } => write!(
                f,
                "misaligned CD service address {address:#x} width {width} at {pc:#x}"
            ),
            Self::LinkLoop => f.write_str("CD service first-pool link loop"),
            Self::ServiceLoop => f.write_str("CD service dispatch loop did not reach tail"),
        }
    }
}

impl<D, P, S> std::error::Error for ServiceError<D, P, S>
where
    D: std::error::Error + 'static,
    P: std::error::Error + 'static,
    S: std::error::Error + 'static,
{
}

/// Result of one background service call with its three independent error owners.
pub type ServiceResult<D, P, S> = Result<(), ServiceError<D, P, S>>;

/// Move-only service owner holding the actual dispatch and backend, never a cloned context.
#[derive(Debug)]
pub struct NativeCdService<D, P> {
    dispatch: D,
    backend: P,
}

impl<D, P> NativeCdService<D, P> {
    /// Takes the existing actual `4CE8C` dispatch and required critical/SDK backend.
    pub const fn new(dispatch: D, backend: P) -> Self {
        Self { dispatch, backend }
    }

    /// Borrows the actual dispatch and its retained state.
    pub const fn dispatch(&self) -> &D {
        &self.dispatch
    }

    /// Borrows the backend and its retained call/failure prefix.
    pub const fn backend(&self) -> &P {
        &self.backend
    }

    /// Returns both service owners.
    pub fn into_parts(self) -> (D, P) {
        (self.dispatch, self.backend)
    }
}

impl<D, P> NativeCdService<D, P>
where
    D: ReadDispatch,
    P: ServiceBackend,
{
    /// Executes `4CB1C..4CC64`, including its internal `4CC00` readiness tail.
    pub fn service_4cb1c<S: DescriptorStorage>(
        &mut self,
        context: &mut ContextInitState,
        storage: &S,
        observe: &mut dyn FnMut(Event),
    ) -> ServiceResult<D::Error, P::Error, S::Error> {
        if context.global_context() == 0 {
            return Err(ServiceError::NullContext);
        }
        let status = context_word(context, 0xC8, 0x4CB30)?;
        if status == 0 {
            return readiness(self, context, observe);
        }
        let head = context_word(context, 0x168, 0x4CB40)?;
        if status == 1 {
            backend_call(
                &mut self.backend,
                0x4CB58,
                ServiceCall::Call626Bc {
                    command: 1,
                    argument_1: 0,
                    argument_2: 0,
                },
                context,
                observe,
            )?;
            let ready = backend_call(
                &mut self.backend,
                0x4CB60,
                ServiceCall::Call659Cc,
                context,
                observe,
            )?;
            if ready & 0x10 != 0 {
                context_store(context, 0x4CB7C, 0xD4, 0x10, observe)?;
                context_store(context, 0x4CB84, 0xC8, status, observe)?;
                return Ok(());
            }
        }
        context_store(context, 0x4CB94, 0xC8, 0, observe)?;
        let mut current = context
            .command_index(head)
            .map_err(|source| ServiceError::Command {
                pc: 0x4CB90,
                source,
            })?;
        let mut call_pc = 0x4CB90;
        let mut clear_pc = 0x4CBA4;
        let mut tail_pc = 0x4CBB0;
        let mut head_pc = 0x4CBBC;
        for _ in 0..context.commands().len().saturating_add(1) {
            observe(Event::Dispatch {
                pc: call_pc,
                command: current,
            });
            let result = self
                .dispatch
                .dispatch(context, current, &mut |event| {
                    observe(Event::Context(event))
                })
                .map_err(|source| ServiceError::Dispatch {
                    pc: call_pc,
                    source,
                })?;
            if result == 0 {
                return readiness(self, context, observe);
            }
            command_store(context, current, clear_pc, 4, 0, observe)?;
            let next = skip_4c7d4(context, current, storage, observe)?;
            let next_address = command_base(context, next, call_pc)?;
            let tail = context_word(context, 0x16C, tail_pc)?;
            context_store(context, head_pc, 0x168, next_address, observe)?;
            if next_address == tail {
                return readiness(self, context, observe);
            }
            current = next;
            command_store(context, current, 0x4CBC4, 4, 2, observe)?;
            call_pc = 0x4CBC8;
            clear_pc = 0x4CBDC;
            tail_pc = 0x4CBE8;
            head_pc = 0x4CBF4;
        }
        Err(ServiceError::ServiceLoop)
    }
}

fn readiness<D, P, S>(
    service: &mut NativeCdService<D, P>,
    context: &mut ContextInitState,
    observe: &mut dyn FnMut(Event),
) -> Result<(), ServiceError<D::Error, P::Error, S>>
where
    D: ReadDispatch,
    P: ServiceBackend,
{
    let flags = context_word(context, 0x90, 0x4CC00)?;
    if flags & 2 == 0 {
        return Ok(());
    }
    let head = context_word(context, 0x168, 0x4CC14)?;
    let tail = context_word(context, 0x16C, 0x4CC18)?;
    if head != tail {
        return Ok(());
    }
    backend_call(
        &mut service.backend,
        0x4CC2C,
        ServiceCall::Call626Bc {
            command: 1,
            argument_1: 0,
            argument_2: 0,
        },
        context,
        observe,
    )?;
    let ready = backend_call(
        &mut service.backend,
        0x4CC34,
        ServiceCall::Call659Cc,
        context,
        observe,
    )?;
    if ready & 2 == 0 {
        backend_call(
            &mut service.backend,
            0x4CC4C,
            ServiceCall::Call626Bc {
                command: 9,
                argument_1: 0,
                argument_2: 0,
            },
            context,
            observe,
        )?;
    }
    Ok(())
}

fn skip_4c7d4<S: DescriptorStorage, D, P>(
    context: &mut ContextInitState,
    command: usize,
    storage: &S,
    observe: &mut dyn FnMut(Event),
) -> Result<usize, ServiceError<D, P, S::Error>> {
    let mut current = command;
    for _ in 0..context.commands().len().saturating_add(1) {
        let next = command_word(context, current, 0, 0x4C81C)?;
        current = context
            .command_index(next)
            .map_err(|source| ServiceError::Command {
                pc: 0x4C81C,
                source,
            })?;
        if command_word(context, current, 4, 0x4C824)? == 0 {
            return Ok(current);
        }
        let descriptor = command_word(context, current, 0x18, 0x4C7DC)?;
        if descriptor == 0 {
            return Ok(current);
        }
        let buffer = descriptor_word(storage, descriptor, 0, 0x4C7F4)?;
        if buffer != 0 {
            let serial = descriptor_word(storage, descriptor, 0x5C, 0x4C804)?;
            let queued = command_word(context, current, 0x14, 0x4C808)?;
            if serial == queued {
                return Ok(current);
            }
        }
        command_store(context, current, 0x4C818, 4, 0, observe)?;
    }
    Err(ServiceError::LinkLoop)
}

fn descriptor_word<S: DescriptorStorage, D, P>(
    storage: &S,
    descriptor: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, ServiceError<D, P, S::Error>> {
    aligned(descriptor, offset, pc)?;
    storage
        .descriptor_word(descriptor, offset, pc)
        .map_err(|source| ServiceError::Storage { pc, source })?
        .ok_or(ServiceError::MissingDescriptor {
            pc,
            descriptor,
            offset,
        })
}

fn aligned<D, P, S>(base: u32, offset: u32, pc: u32) -> Result<u32, ServiceError<D, P, S>> {
    let address = base.wrapping_add(offset);
    if address & 3 != 0 {
        return Err(ServiceError::Misaligned {
            pc,
            address,
            width: 4,
        });
    }
    Ok(address)
}

fn command_base<D, P, S>(
    context: &ContextInitState,
    command: usize,
    pc: u32,
) -> Result<u32, ServiceError<D, P, S>> {
    context
        .commands()
        .get(command)
        .map(|command| command.guest_base())
        .ok_or_else(|| ServiceError::Command {
            pc,
            source: ContextInitAccessError::InvalidCommandIndex { index: command },
        })
}

fn command_word<D, P, S>(
    context: &ContextInitState,
    command: usize,
    offset: u32,
    pc: u32,
) -> Result<u32, ServiceError<D, P, S>> {
    context
        .command_word(command, offset)
        .map_err(|source| ServiceError::Command { pc, source })?
        .ok_or(ServiceError::MissingCommand { pc, offset })
}

fn command_store<D, P, S>(
    context: &mut ContextInitState,
    command: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), ServiceError<D, P, S>> {
    context
        .store_command_word(pc, command, offset, value, &mut |event| {
            observe(Event::Context(event))
        })
        .map_err(|source| ServiceError::Command { pc, source })
}

fn context_word<D, P, S>(
    context: &ContextInitState,
    offset: u32,
    pc: u32,
) -> Result<u32, ServiceError<D, P, S>> {
    context
        .context_word(offset)
        .map_err(|source| ServiceError::Context { pc, source })?
        .ok_or(ServiceError::MissingContext { pc, offset })
}

fn context_store<D, P, S>(
    context: &mut ContextInitState,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), ServiceError<D, P, S>> {
    context
        .store_context_word(pc, offset, value, &mut |event| {
            observe(Event::Context(event))
        })
        .map_err(|source| ServiceError::Context { pc, source })
}

fn backend_call<P: ServiceBackend, D, S>(
    backend: &mut P,
    pc: u32,
    call: ServiceCall,
    context: &mut ContextInitState,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, ServiceError<D, P::Error, S>> {
    observe(Event::Backend { pc, call });
    backend
        .call(pc, call, context, observe)
        .map_err(|source| ServiceError::Backend { pc, source })
}
