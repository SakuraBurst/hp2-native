//! Native `5DF20` interrupt wrapper over the actual kernel and device owners.
//! A physical event and an installed native exception continuation are required by the caller.
use crate::sound_kernel_callbacks::{self as kernel, KernelState, NativeContinuation};

const I_STAT: u32 = 0x1F80_1070;
const I_MASK: u32 = 0x1F80_1074;

/// Required diagnostic and native exception-return services beyond ordinary kernel operations.
pub trait Backend: kernel::Backend {
    /// Executes the original diagnostic with the consumed halfword arguments.
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Self::Error>;
    /// Leaves this actual native interrupt invocation; this is not a restored guest CPU snapshot.
    fn return_from_exception(
        &mut self,
        pc: u32,
        continuation: &NativeContinuation,
    ) -> Result<(), Self::Error>;
}
/// Completed source effects. Bus write operands are separate from hardware W0C latch values.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Actual kernel payload or nested callback effect.
    Kernel(kernel::Event),
    /// Completed halfword device read.
    Read {
        /// Original instruction.
        pc: u32,
        /// Register address.
        address: u32,
        /// Read halfword.
        value: u16,
    },
    /// Completed hardware halfword store.
    Write {
        /// Original instruction.
        pc: u32,
        /// Register address.
        address: u32,
        /// Old latch value, if known.
        previous: Option<u16>,
        /// Source write operand.
        value: u16,
    },
    /// Completed store to the disjoint actual `74A20` diagnostic counter.
    Unhandled {
        /// Original instruction.
        pc: u32,
        /// Previous value.
        before: u32,
        /// Stored value.
        value: u32,
    },
    /// A required nonnull callback returned.
    Callback(u32),
    /// A diagnostic returned.
    Diagnostic {
        /// Original call.
        pc: u32,
        /// Format pointer.
        format: u32,
        /// Actual argument values.
        args: Vec<u32>,
    },
    /// The native exception-return service completed.
    Returned(u32),
}
/// First failed operation; no terminal failure permits a retry from another instruction.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// This invocation owner previously failed.
    Terminal,
    /// The actual native kernel has not installed its exception continuation.
    MissingContinuation,
    /// Another native kernel instance was supplied.
    ForeignKernel,
    /// The bounded source diagnostic word is absent.
    Truncated,
    /// Policy ended before another complete filtered-bit pass.
    PassLimit(u32),
    /// Actual kernel access failed.
    Access(kernel::AccessError),
    /// Required service failed at this source instruction.
    Backend {
        /// Failed source instruction.
        pc: u32,
        /// Original service error.
        source: E,
    },
}
/// Ordinary completed filtered passes and callbacks, independent of hardware delivery counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Completed filtered-bit passes.
    pub passes: u32,
    /// Nonnull callback calls which returned.
    pub callbacks: u32,
}
/// Single owner of `74A20`, bound to one actual kernel continuation on first invocation.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Isr {
    unhandled: u32,
    continuation: Option<NativeContinuation>,
    terminal: bool,
}
impl Isr {
    /// Reads the initialized diagnostic word without importing an interrupt/RAM snapshot.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, Error<std::convert::Infallible>> {
        Self::from_reader(|address| source.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Reads the same diagnostic word from another executable's own SDK data layout.
    pub fn from_reader(
        read: impl Fn(u32) -> Option<u8>,
    ) -> Result<Self, Error<std::convert::Infallible>> {
        let mut raw = [0; 4];
        for (i, b) in raw.iter_mut().enumerate() {
            *b = read(0x74A20 + i as u32).ok_or(Error::Truncated)?;
        }
        Ok(Self {
            unhandled: u32::from_le_bytes(raw),
            continuation: None,
            terminal: false,
        })
    }
    /// Actual diagnostic counter after its latest completed source store.
    pub const fn unhandled(&self) -> u32 {
        self.unhandled
    }
    /// Executes one actual interrupt wrapper; entry and all failures retain their completed prefix.
    pub fn run<B: Backend>(
        &mut self,
        state: &mut KernelState,
        backend: &mut B,
        pass_budget: u32,
        mut observe: impl FnMut(Event),
    ) -> Result<Summary, Error<B::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = self.inner(state, backend, pass_budget, &mut observe);
        self.terminal = result.is_err();
        result
    }
    fn inner<B: Backend>(
        &mut self,
        state: &mut KernelState,
        backend: &mut B,
        pass_budget: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<Summary, Error<B::Error>> {
        let continuation = state
            .continuation()
            .ok_or(Error::MissingContinuation)?
            .clone();
        if let Some(bound) = &self.continuation {
            if !bound.same_identity(&continuation) {
                return Err(Error::ForeignKernel);
            }
        } else {
            self.continuation = Some(continuation.clone());
        }
        let mut summary = Summary::default();
        if state.half(0x73988).map_err(Error::Access)? == 0 {
            let status = read(backend, 0x5DF60, I_STAT, observe)?;
            diagnostic(backend, 0x5DF68, 0x7BBAC, &[u32::from(status)], observe)?;
            returned(backend, 0x5DF70, &continuation, observe)?;
            return Ok(summary);
        }
        let filter = state.half(0x739B8).map_err(Error::Access)?;
        state
            .store_interrupt_active(0x5DF88, 1, &mut |e| observe(Event::Kernel(e)))
            .map_err(Error::Access)?;
        let status = read(backend, 0x5DF94, I_STAT, observe)?;
        let mask = read(backend, 0x5DF98, I_MASK, observe)?;
        let mut selected = filter & status & mask;
        while selected != 0 {
            if summary.passes >= pass_budget {
                return Err(Error::PassLimit(summary.passes));
            }
            let mut index = 0u32;
            while selected != 0 && index < 11 {
                if selected & 1 != 0 {
                    let value = !(1u16.wrapping_shl(index));
                    let previous =
                        backend
                            .write_half(0x5DFE0, I_STAT, value)
                            .map_err(|source| Error::Backend {
                                pc: 0x5DFE0,
                                source,
                            })?;
                    observe(Event::Write {
                        pc: 0x5DFE0,
                        address: I_STAT,
                        previous,
                        value,
                    });
                    let callback = state.callback_5e0f0(index).map_err(Error::Access)?;
                    if callback != 0 {
                        backend
                            .invoke_callback(0x5DFF4, callback, state)
                            .map_err(|source| Error::Backend {
                                pc: 0x5DFF4,
                                source,
                            })?;
                        observe(Event::Callback(callback));
                        summary.callbacks = summary.callbacks.wrapping_add(1);
                    }
                }
                selected >>= 1;
                index = index.wrapping_add(1);
            }
            summary.passes = summary.passes.wrapping_add(1);
            let filter = state.half(0x739B8).map_err(Error::Access)?;
            let status = read(backend, 0x5E028, I_STAT, observe)?;
            let mask = read(backend, 0x5E02C, I_MASK, observe)?;
            selected = filter & status & mask;
        }
        let status = read(backend, 0x5E050, I_STAT, observe)?;
        let mask = read(backend, 0x5E054, I_MASK, observe)?;
        if status & mask != 0 {
            let previous = self.unhandled;
            self.store_count(0x5E088, previous.wrapping_add(1), observe);
            if (previous as i32) >= 0x801 {
                let status = read(backend, 0x5E094, I_STAT, observe)?;
                let mask = read(backend, 0x5E098, I_MASK, observe)?;
                diagnostic(
                    backend,
                    0x5E09C,
                    0x7BBC8,
                    &[u32::from(status), u32::from(mask)],
                    observe,
                )?;
                self.store_count(0x5E0B0, 0, observe);
                let previous =
                    backend
                        .write_half(0x5E0B8, I_STAT, 0)
                        .map_err(|source| Error::Backend {
                            pc: 0x5E0B8,
                            source,
                        })?;
                observe(Event::Write {
                    pc: 0x5E0B8,
                    address: I_STAT,
                    previous,
                    value: 0,
                });
            }
        } else {
            self.store_count(0x5E0C0, 0, observe);
        }
        state
            .store_interrupt_active(0x5E0CC, 0, &mut |e| observe(Event::Kernel(e)))
            .map_err(Error::Access)?;
        returned(backend, 0x5E0C8, &continuation, observe)?;
        Ok(summary)
    }
    fn store_count(&mut self, pc: u32, value: u32, observe: &mut dyn FnMut(Event)) {
        let before = std::mem::replace(&mut self.unhandled, value);
        observe(Event::Unhandled { pc, before, value });
    }
}
fn read<B: Backend>(
    backend: &mut B,
    pc: u32,
    address: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u16, Error<B::Error>> {
    let value = backend
        .read_half(pc, address)
        .map_err(|source| Error::Backend { pc, source })?;
    observe(Event::Read { pc, address, value });
    Ok(value)
}
fn diagnostic<B: Backend>(
    backend: &mut B,
    pc: u32,
    format: u32,
    args: &[u32],
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<B::Error>> {
    backend
        .diagnostic_60d9c(pc, format, args)
        .map_err(|source| Error::Backend { pc, source })?;
    observe(Event::Diagnostic {
        pc,
        format,
        args: args.to_vec(),
    });
    Ok(())
}
fn returned<B: Backend>(
    backend: &mut B,
    pc: u32,
    continuation: &NativeContinuation,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<B::Error>> {
    backend
        .return_from_exception(pc, continuation)
        .map_err(|source| Error::Backend { pc, source })?;
    observe(Event::Returned(pc));
    Ok(())
}
