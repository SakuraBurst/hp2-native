//! Native read-command CD dispatch `4CE8C..4CF7C` and position conversion `625AC..626AC`.
//!
//! The adapter operates on the actual context command pool. Descriptor/buffer storage and every
//! required SDK/CD call are explicit fallible boundaries; no stale command is revalidated through
//! a buffer handle before the source serial comparison.

use std::fmt;

use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_read_request::ReadDispatch;

/// Required bounded access to actual loader descriptors and their current buffer serials.
pub trait DescriptorLookup {
    /// Descriptor/buffer adapter failure.
    type Error;

    /// Reads an aligned descriptor word at its exact source instruction.
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error>;

    /// Reads buffer `+0x20` through the actual buffer pointer supplied by descriptor `+0`.
    fn buffer_serial(&self, buffer: u32, pc: u32) -> Result<Option<u32>, Self::Error>;
}

/// Three BCD bytes written by `625AC` at context offsets `+0xD0..+0xD2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CdPosition {
    /// BCD minute byte at context `+0xD0`.
    pub minute: u8,
    /// BCD second byte at context `+0xD1`.
    pub second: u8,
    /// BCD frame byte at context `+0xD2`.
    pub frame: u8,
}

/// Exact required external call and its typed arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CdCall {
    /// Target `60DDC`; `a0` is zero at `4CED4` or callback `4CDB0` at `4CF54`.
    Call60Ddc {
        /// Original `a0` value.
        argument: u32,
    },
    /// Target `666AC`, with no arguments at `4CEDC`.
    Call666Ac,
    /// Target `627F8`; `Some` denotes `a1 = context+0xD0`, `None` denotes `a1 = 0`.
    Call627F8 {
        /// Original `a0` value: two or six in this helper.
        command: u32,
        /// Position bytes when the original second argument is `context+0xD0`.
        position: Option<CdPosition>,
    },
    /// Target `65F7C`; its full return word selects the status branch.
    Call65F7c {
        /// Original `a0`, one in this helper.
        command: u32,
        /// Original `a1`, zero in this helper.
        argument: u32,
    },
    /// Target `60B44` with callback `4CE14`.
    Call60B44 {
        /// Original callback address in `a0`.
        callback: u32,
    },
}

/// Required SDK/CD implementation operating on the same borrowed context.
pub trait CdPlatform {
    /// Platform-specific terminal failure.
    type Error;

    /// Executes one exact call and returns its original `v0` bits.
    ///
    /// The implementation may perform real nested context effects through `observe` before
    /// returning an error. Only `Call65F7c` has its successful return consumed by this helper.
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        context: &mut ContextInitState,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error>;
}

/// Terminal dispatch failure; all earlier completed stores remain in the actual context.
#[derive(Debug, PartialEq, Eq)]
pub enum CdDispatchError<D, P> {
    /// Context command access failed.
    Command {
        /// Original command access instruction.
        pc: u32,
        /// Checked owner error.
        source: ContextInitAccessError,
    },
    /// A command word required by the source has no reaching writer.
    MissingCommand {
        /// Original command load instruction.
        pc: u32,
        /// Byte offset in the command record.
        offset: u32,
    },
    /// The source dereferences a null descriptor at `4CEA8`.
    NullDescriptor,
    /// Descriptor adapter rejected an actual source read.
    Descriptor {
        /// Original descriptor load instruction.
        pc: u32,
        /// Actual descriptor pointer from command `+0x18`.
        descriptor: u32,
        /// Descriptor byte offset.
        offset: u32,
        /// Adapter error.
        source: D,
    },
    /// Required descriptor bytes have no reaching writer.
    MissingDescriptor {
        /// Original descriptor load instruction.
        pc: u32,
        /// Actual descriptor pointer.
        descriptor: u32,
        /// Descriptor byte offset.
        offset: u32,
    },
    /// Actual buffer storage rejected the `4CEB8` serial read.
    Buffer {
        /// Actual buffer pointer from descriptor `+0`.
        buffer: u32,
        /// Adapter error.
        source: D,
    },
    /// Actual buffer `+0x20` has no reaching writer.
    MissingBufferSerial {
        /// Actual buffer pointer.
        buffer: u32,
    },
    /// A context store failed at its exact source instruction.
    Context {
        /// Original store instruction, including delay slots.
        pc: u32,
        /// Checked owner error.
        source: ContextInitAccessError,
    },
    /// Required SDK/CD call failed after preserving its own completed prefix.
    Platform {
        /// Original `jal` instruction.
        pc: u32,
        /// Platform error.
        source: P,
    },
}

impl<D: fmt::Display, P: fmt::Display> fmt::Display for CdDispatchError<D, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command { pc, source } => write!(f, "CD command access at {pc:#x}: {source}"),
            Self::MissingCommand { pc, offset } => {
                write!(f, "missing CD command +{offset:#x} at {pc:#x}")
            }
            Self::NullDescriptor => f.write_str("null CD descriptor at 4CEA8"),
            Self::Descriptor {
                pc,
                descriptor,
                offset,
                source,
            } => write!(
                f,
                "CD descriptor {descriptor:#x}+{offset:#x} at {pc:#x}: {source}"
            ),
            Self::MissingDescriptor {
                pc,
                descriptor,
                offset,
            } => write!(
                f,
                "missing CD descriptor {descriptor:#x}+{offset:#x} at {pc:#x}"
            ),
            Self::Buffer { buffer, source } => {
                write!(f, "CD buffer {buffer:#x} serial at 4CEB8: {source}")
            }
            Self::MissingBufferSerial { buffer } => {
                write!(f, "missing CD buffer {buffer:#x} serial at 4CEB8")
            }
            Self::Context { pc, source } => write!(f, "CD context store at {pc:#x}: {source}"),
            Self::Platform { pc, source } => write!(f, "CD platform call at {pc:#x}: {source}"),
        }
    }
}

impl<D, P> std::error::Error for CdDispatchError<D, P>
where
    D: std::error::Error + 'static,
    P: std::error::Error + 'static,
{
}

/// Native `4CE8C` implementation owning only its lookup and platform services.
#[derive(Debug)]
pub struct NativeCdDispatch<R, P> {
    lookup: R,
    platform: P,
}

impl<R, P> NativeCdDispatch<R, P> {
    /// Takes required descriptor and platform implementations without borrowing/cloning a context.
    pub const fn new(lookup: R, platform: P) -> Self {
        Self { lookup, platform }
    }

    /// Borrows descriptor/buffer lookup results and their retained failure state.
    pub const fn lookup(&self) -> &R {
        &self.lookup
    }

    /// Borrows the platform, including its completed call/failure prefix.
    pub const fn platform(&self) -> &P {
        &self.platform
    }

    /// Returns the two service owners.
    pub fn into_parts(self) -> (R, P) {
        (self.lookup, self.platform)
    }
}

/// Pure `625AC` conversion, including wrapping `position + 150` and signed source arithmetic.
pub fn cd_int_to_pos(position: u32) -> [u8; 3] {
    let frames = position.wrapping_add(150) as i32;
    let total_seconds = frames / 75;
    let minutes = total_seconds / 60;
    [
        bcd(minutes),
        bcd(total_seconds.wrapping_sub(minutes.wrapping_mul(60))),
        bcd(frames.wrapping_sub(total_seconds.wrapping_mul(75))),
    ]
}

fn bcd(value: i32) -> u8 {
    let tens = value / 10;
    tens.wrapping_mul(16)
        .wrapping_add(value.wrapping_sub(tens.wrapping_mul(10))) as u8
}

impl<R, P> ReadDispatch for NativeCdDispatch<R, P>
where
    R: DescriptorLookup,
    P: CdPlatform,
{
    type Error = CdDispatchError<R::Error, P::Error>;

    fn dispatch(
        &mut self,
        context: &mut ContextInitState,
        command: usize,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        let descriptor = command_word(context, command, 0x18, 0x4CEA0)?;
        if descriptor == 0 {
            return Err(CdDispatchError::NullDescriptor);
        }
        let buffer = descriptor_word(&self.lookup, descriptor, 0, 0x4CEA8)?;
        if buffer == 0 {
            return Ok(u32::MAX);
        }
        let current = self
            .lookup
            .buffer_serial(buffer, 0x4CEB8)
            .map_err(|source| CdDispatchError::Buffer { buffer, source })?
            .ok_or(CdDispatchError::MissingBufferSerial { buffer })?;
        let queued = command_word(context, command, 0x14, 0x4CEBC)?;
        if current != queued {
            return Ok(u32::MAX);
        }

        platform_call(
            &mut self.platform,
            0x4CED4,
            CdCall::Call60Ddc { argument: 0 },
            context,
            observe,
        )?;
        platform_call(
            &mut self.platform,
            0x4CEDC,
            CdCall::Call666Ac,
            context,
            observe,
        )?;
        let file_position = command_word(context, command, 0xC, 0x4CEE8)?;
        let [minute, second, frame] = cd_int_to_pos(file_position);
        let position = CdPosition {
            minute,
            second,
            frame,
        };
        for (pc, offset, value) in [
            (0x62658, 0xD2, frame),
            (0x62680, 0xD1, second),
            (0x626AC, 0xD0, minute),
        ] {
            context_store(context, pc, offset, 1, u32::from(value), observe)?;
        }
        platform_call(
            &mut self.platform,
            0x4CEFC,
            CdCall::Call627F8 {
                command: 2,
                position: Some(position),
            },
            context,
            observe,
        )?;
        let status = platform_call(
            &mut self.platform,
            0x4CF08,
            CdCall::Call65F7c {
                command: 1,
                argument: 0,
            },
            context,
            observe,
        )?;

        if status == 0 {
            context_store(context, 0x4CF24, 0xD4, 4, 0x40, observe)?;
            let callback_data = descriptor_word(&self.lookup, descriptor, 4, 0x4CF28)?;
            context_store(context, 0x4CF34, 0xD8, 4, callback_data, observe)?;
            platform_call(
                &mut self.platform,
                0x4CF30,
                CdCall::Call60B44 { callback: 0x4CE14 },
                context,
                observe,
            )?;
        } else {
            context_store(context, 0x4CF48, 0xD4, 4, 0x20, observe)?;
            let callback_data = descriptor_word(&self.lookup, descriptor, 4, 0x4CF4C)?;
            context_store(context, 0x4CF58, 0xD8, 4, callback_data, observe)?;
            platform_call(
                &mut self.platform,
                0x4CF54,
                CdCall::Call60Ddc { argument: 0x4CDB0 },
                context,
                observe,
            )?;
            platform_call(
                &mut self.platform,
                0x4CF60,
                CdCall::Call627F8 {
                    command: 6,
                    position: None,
                },
                context,
                observe,
            )?;
        }
        Ok(0)
    }
}

fn command_word<D, P>(
    context: &ContextInitState,
    command: usize,
    offset: u32,
    pc: u32,
) -> Result<u32, CdDispatchError<D, P>> {
    context
        .command_word(command, offset)
        .map_err(|source| CdDispatchError::Command { pc, source })?
        .ok_or(CdDispatchError::MissingCommand { pc, offset })
}

fn descriptor_word<D, P, R: DescriptorLookup<Error = D>>(
    lookup: &R,
    descriptor: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, CdDispatchError<D, P>> {
    lookup
        .descriptor_word(descriptor, offset, pc)
        .map_err(|source| CdDispatchError::Descriptor {
            pc,
            descriptor,
            offset,
            source,
        })?
        .ok_or(CdDispatchError::MissingDescriptor {
            pc,
            descriptor,
            offset,
        })
}

fn context_store<D, P>(
    context: &mut ContextInitState,
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(ContextInitEvent),
) -> Result<(), CdDispatchError<D, P>> {
    context
        .store_context_bits(pc, offset, width, value, observe)
        .map_err(|source| CdDispatchError::Context { pc, source })
}

fn platform_call<D, P: CdPlatform>(
    platform: &mut P,
    pc: u32,
    call: CdCall,
    context: &mut ContextInitState,
    observe: &mut dyn FnMut(ContextInitEvent),
) -> Result<u32, CdDispatchError<D, P::Error>> {
    platform
        .call(pc, call, context, observe)
        .map_err(|source| CdDispatchError::Platform { pc, source })
}
