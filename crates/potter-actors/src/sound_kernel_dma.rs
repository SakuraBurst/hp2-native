//! Bounded native DMA interrupt service `67724..678A4` on actual kernel and DICR owners.
//! Hardware delivery is a backend responsibility; no callback is invoked implicitly by address.
use crate::sound_kernel_callbacks::{
    AccessError, Backend as KernelBackend, KernelState, NativeContinuation,
};

const DICR_POINTER: u32 = 0x755E4;
const CHANNEL_BASE_RESOURCE: u32 = 0x75608;
const EXPECTED_CHANNEL_BASE: u32 = 0x1F80_1080;
const DIAGNOSTIC_FORMAT: u32 = 0x7C388;
const CHANNEL_FORMAT: u32 = 0x7C3A4;

/// Required native diagnostic service in addition to the kernel backend.
pub trait Backend: KernelBackend {
    /// Executes `60D9C` with actual format and argument values.
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Self::Error>;
}

/// Resource validation failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// The source does not contain the channel-base pointer.
    Truncated,
    /// The immutable channel base is missing or has an unexpected value.
    ChannelBase {
        /// Actual resource value.
        actual: u32,
    },
}

/// ISR-specific failure with the completed prefix retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A previous ISR run failed; retry performs no effects.
    Terminal,
    /// First run has no native continuation to bind.
    MissingContinuation,
    /// A different KernelState instance was supplied.
    ForeignKernel,
    /// Explicit execution policy ended before another source pass; retry is terminal.
    PassLimit {
        /// Complete outer passes before the limit.
        passes: u32,
    },
    /// Actual kernel payload access failed.
    Access(AccessError),
    /// Required backend operation failed at its source PC.
    Backend {
        /// Original instruction.
        pc: u32,
        /// Backend-specific failure.
        error: E,
    },
}

impl<E> From<AccessError> for Error<E> {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

/// One callback or diagnostic event.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum IsrEvent {
    /// Completed source hardware read.
    Read {
        /// Original load instruction.
        pc: u32,
        /// Actual MMIO address.
        address: u32,
        /// Actual read result.
        value: u32,
    },
    /// Completed bus write; the write operand is distinct from the resulting W1C register value.
    HardwareWrite {
        /// Original store instruction.
        pc: u32,
        /// Actual MMIO address.
        address: u32,
        /// Register value before the store, when the backend knows it.
        previous: Option<u32>,
        /// Original write operand.
        value: u32,
    },
    /// Native callback under an actual callback key.
    Callback {
        /// Original JALR instruction.
        pc: u32,
        /// Actual callback key.
        address: u32,
    },
    /// Native diagnostic with actual argument values.
    Diagnostic {
        /// Original diagnostic call instruction.
        pc: u32,
        /// Original format pointer.
        format: u32,
        /// Actual argument list.
        args: Vec<u32>,
    },
}

/// Ordinary completion counters, valid only for this bounded ISR call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// Actual nonnull callbacks invoked.
    pub callbacks: u32,
    /// `60D9C` diagnostic calls invoked.
    pub diagnostics: u32,
    /// Channel-register reads after the format diagnostic.
    pub channel_reads: u32,
    /// Complete outer passes through the initial pending-bit snapshot.
    pub passes: u32,
}

/// Move-only ISR owner bound to one KernelState continuation identity.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Isr {
    channel_base: u32,
    continuation: Option<NativeContinuation>,
    terminal: bool,
}

impl Isr {
    /// Validates the immutable channel-register base and creates an unbound ISR.
    pub fn from_us_gam(bytes: &[u8]) -> Result<Self, ResourceError> {
        Self::from_reader(|address| bytes.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Validates the same channel pointer from another executable's own SDK layout.
    pub fn from_reader(read: impl Fn(u32) -> Option<u8>) -> Result<Self, ResourceError> {
        let mut raw = [0; 4];
        for (i, b) in raw.iter_mut().enumerate() {
            *b = read(CHANNEL_BASE_RESOURCE + i as u32).ok_or(ResourceError::Truncated)?;
        }
        let actual = u32::from_le_bytes(raw);
        if actual != EXPECTED_CHANNEL_BASE {
            return Err(ResourceError::ChannelBase { actual });
        }
        Ok(Self {
            channel_base: actual,
            continuation: None,
            terminal: false,
        })
    }

    /// Executes the bounded ISR using actual callback words and backend DICR operations.
    pub fn run<B: Backend>(
        &mut self,
        kernel: &mut KernelState,
        backend: &mut B,
        pass_budget: u32,
        mut observe: impl FnMut(IsrEvent),
    ) -> Result<Summary, Error<B::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = (|| {
            self.bind(kernel)?;
            let mut summary = Summary::default();
            let word = read_word(backend, 0x6774C, kernel.word(DICR_POINTER)?, &mut observe)?;
            let mut flags = (word >> 24) & 0x7F;
            while flags != 0 {
                if summary.passes >= pass_budget {
                    return Err(Error::PassLimit {
                        passes: summary.passes,
                    });
                }
                let mut index = 0u32;
                while flags != 0 && index < 7 {
                    if flags & 1 != 0 {
                        let current =
                            read_word(backend, 0x677A4, kernel.word(DICR_POINTER)?, &mut observe)?;
                        let mask = 0x00FF_FFFF | 1u32.wrapping_shl(index.wrapping_add(24));
                        write_word(
                            backend,
                            0x677B0,
                            kernel.word(DICR_POINTER)?,
                            current & mask,
                            &mut observe,
                        )?;
                        let callback = kernel.callback_678a4(index)?;
                        if callback != 0 {
                            backend
                                .invoke_callback(0x677C4, callback, kernel)
                                .map_err(|error| Error::Backend { pc: 0x677C4, error })?;
                            observe(IsrEvent::Callback {
                                pc: 0x677C4,
                                address: callback,
                            });
                            summary.callbacks = summary.callbacks.wrapping_add(1);
                        }
                    }
                    flags >>= 1;
                    index = index.wrapping_add(1);
                }
                summary.passes = summary.passes.wrapping_add(1);
                flags = (read_word(backend, 0x677E8, kernel.word(DICR_POINTER)?, &mut observe)?
                    >> 24)
                    & 0x7F;
            }
            let word = read_word(backend, 0x6780C, kernel.word(DICR_POINTER)?, &mut observe)?;
            let diagnostic = (word & 0xFF00_0000) == 0x8000_0000
                || (read_word(backend, 0x67824, kernel.word(DICR_POINTER)?, &mut observe)?
                    & 0x8000)
                    != 0;
            if diagnostic {
                let value = read_word(backend, 0x67840, kernel.word(DICR_POINTER)?, &mut observe)?;
                diagnostic_60d9c(backend, 0x67844, DIAGNOSTIC_FORMAT, &[value], &mut observe)?;
                summary.diagnostics = summary.diagnostics.wrapping_add(1);
                for index in 0u32..7 {
                    let value = read_word(
                        backend,
                        0x67868,
                        self.channel_base.wrapping_add(index.wrapping_mul(16)),
                        &mut observe,
                    )?;
                    diagnostic_60d9c(
                        backend,
                        0x6786C,
                        CHANNEL_FORMAT,
                        &[index, value],
                        &mut observe,
                    )?;
                    summary.diagnostics = summary.diagnostics.wrapping_add(1);
                    summary.channel_reads = summary.channel_reads.wrapping_add(1);
                }
            }
            Ok(summary)
        })();
        if result.is_err() {
            self.terminal = true;
        }
        result
    }

    fn bind<E>(&mut self, kernel: &KernelState) -> Result<(), Error<E>> {
        let required = kernel.continuation();
        if let Some(current) = self.continuation.as_ref() {
            let Some(required) = required else {
                return Err(Error::ForeignKernel);
            };
            if !current.same_identity(required) {
                return Err(Error::ForeignKernel);
            }
        } else {
            let Some(required) = required else {
                return Err(Error::MissingContinuation);
            };
            self.continuation = Some(required.clone());
        }
        Ok(())
    }
}

fn read_word<B: KernelBackend>(
    backend: &mut B,
    pc: u32,
    address: u32,
    observe: &mut dyn FnMut(IsrEvent),
) -> Result<u32, Error<B::Error>> {
    let value = backend
        .read_word(pc, address)
        .map_err(|error| Error::Backend { pc, error })?;
    observe(IsrEvent::Read { pc, address, value });
    Ok(value)
}

fn write_word<B: KernelBackend>(
    backend: &mut B,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(IsrEvent),
) -> Result<(), Error<B::Error>> {
    let previous = backend
        .write_word(pc, address, value)
        .map_err(|error| Error::Backend { pc, error })?;
    observe(IsrEvent::HardwareWrite {
        pc,
        address,
        previous,
        value,
    });
    Ok(())
}

fn diagnostic_60d9c<B: Backend>(
    backend: &mut B,
    pc: u32,
    format: u32,
    args: &[u32],
    observe: &mut dyn FnMut(IsrEvent),
) -> Result<(), Error<B::Error>> {
    backend
        .diagnostic_60d9c(pc, format, args)
        .map_err(|error| Error::Backend { pc, error })?;
    observe(IsrEvent::Diagnostic {
        pc,
        format,
        args: args.to_vec(),
    });
    Ok(())
}
