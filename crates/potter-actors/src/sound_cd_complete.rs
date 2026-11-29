//! Native CD-sector completion `4CF80..4D1C4` and entry callbacks `4CDB0`/`4CE14`.
//!
//! Commands belong to the actual first read-command pool in `ContextInitState`. Descriptor,
//! buffer and CPU bytes remain in the required bounded storage provider. Device sector reads
//! receive that same provider, so their payload writes reach the real CPU byte owner.

use std::fmt;

use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};

/// Required bounded descriptor, buffer and CPU storage. Unknown bytes are never replaced by zero.
pub trait DescriptorStorage {
    /// Storage-specific terminal failure.
    type Error;

    /// Reads one aligned actual descriptor word, or `None` when any byte is unknown.
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error>;

    /// Completes one aligned actual descriptor word store.
    fn store_descriptor_word(
        &mut self,
        descriptor: u32,
        offset: u32,
        pc: u32,
        value: u32,
    ) -> Result<(), Self::Error>;

    /// Reads four exact descriptor bytes with independent validity.
    fn read_descriptor_bytes(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<[Option<u8>; 4], Self::Error>;

    /// Completes one exact four-byte descriptor store without requiring a scalar value.
    fn store_descriptor_bytes(
        &mut self,
        descriptor: u32,
        offset: u32,
        pc: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), Self::Error>;

    /// Reads one aligned actual buffer word, or `None` when any byte is unknown.
    fn buffer_word(&self, buffer: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error>;

    /// Reads an actual CPU span. `Ok(false)` means that the complete span is not known.
    fn read_cpu(&self, address: u32, pc: u32, output: &mut [u8]) -> Result<bool, Self::Error>;

    /// Writes an actual CPU span, including device sector payloads and source flag bytes.
    fn write_cpu(&mut self, address: u32, pc: u32, input: &[u8]) -> Result<(), Self::Error>;
}

/// Exact external call required by completion or its entry callbacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum CdCall {
    /// `61A4C(destination, words)`; the provider writes the sector payload into actual CPU storage.
    Call61A4C {
        /// Wrapping CPU destination from buffer `+0x1C` and command `+0x10`.
        destination: u32,
        /// Three words for the position header or `0x200` for the complete sector.
        words: u32,
    },
    /// `60DDC(callback)` with zero or the actual `4CDB0` entry address.
    Call60Ddc {
        /// Original callback argument.
        callback: u32,
    },
    /// `60B44(callback)` used by `4CE14`.
    Call60B44 {
        /// Original callback argument.
        callback: u32,
    },
    /// `627F8(command, 0)` used by completion and `4CE14`.
    Call627F8 {
        /// Original command argument.
        command: u32,
    },
}

/// Required device implementation borrowing the same context and storage as the native helper.
pub trait CdDevice<S: DescriptorStorage> {
    /// Device-specific terminal failure.
    type Error;

    /// Executes one call. No timing, payload, success or completion is supplied by this module.
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        context: &mut ContextInitState,
        storage: &mut S,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}

/// One completed descriptor or CPU store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original storing instruction, including delay slots.
    pub pc: u32,
    /// Actual wrapping guest address used for compatibility diagnostics.
    pub address: u32,
    /// Source width: one for CPU flags, four for descriptor words.
    pub width: u8,
    /// Complete scalar stored at that width.
    pub value: u32,
}

/// One completed raw counter addition, retaining unknown byte validity and provenance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CounterStore {
    /// Original counter read instruction.
    pub read_pc: u32,
    /// Original counter store instruction.
    pub store_pc: u32,
    /// Actual counter address.
    pub address: u32,
    /// Operation width, always four for this source path.
    pub width: u8,
    /// Wrapping delta applied by the source instruction.
    pub delta: u32,
    /// Exact bytes read before the addition.
    pub before: [Option<u8>; 4],
    /// Exact bytes stored after the addition.
    pub after: [Option<u8>; 4],
}

/// Source-ordered completion diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Completed context or first-pool command store.
    Context(ContextInitEvent),
    /// Completed actual descriptor store.
    Descriptor(Store),
    /// Completed actual CPU byte store.
    Cpu(Store),
    /// Completed raw counter store with unknown or partially unknown result bytes.
    Counter(CounterStore),
    /// Required device call offered before its own effects or failure.
    Device {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact typed arguments.
        call: CdCall,
    },
}

/// Terminal error with every earlier completed store retained in its actual owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<S, D> {
    /// First-pool command access failed.
    Command {
        /// Original command access or pointer-resolution instruction.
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
    /// Source attempted to dereference a null descriptor where no null branch exists.
    NullDescriptor {
        /// Original descriptor load instruction.
        pc: u32,
    },
    /// A descriptor or buffer word pointer is misaligned.
    Misaligned {
        /// Original access instruction.
        pc: u32,
        /// Rejected wrapping address.
        address: u32,
        /// Required source width.
        width: u8,
    },
    /// Required descriptor bytes have no reaching writer.
    MissingDescriptor {
        /// Original load instruction.
        pc: u32,
        /// Actual descriptor pointer.
        descriptor: u32,
        /// Descriptor byte offset.
        offset: u32,
    },
    /// Required buffer bytes have no reaching writer.
    MissingBuffer {
        /// Original load instruction.
        pc: u32,
        /// Actual buffer pointer.
        buffer: u32,
        /// Buffer byte offset.
        offset: u32,
    },
    /// Required CPU bytes have no reaching device writer.
    MissingCpu {
        /// Original byte load instruction.
        pc: u32,
        /// Actual CPU address.
        address: u32,
        /// Requested span width.
        width: u8,
    },
    /// Bounded storage rejected an access at the exact source point.
    Storage {
        /// Original access instruction.
        pc: u32,
        /// Provider error.
        source: S,
    },
    /// Required device call failed after its own completed prefix.
    Device {
        /// Original `jal` instruction.
        pc: u32,
        /// Provider error.
        source: D,
    },
    /// Corrupt first-pool links did not reach a free/valid command within the owned pool bound.
    LinkLoop,
}

impl<S: fmt::Display, D: fmt::Display> fmt::Display for Error<S, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command { pc, source } => write!(f, "CD command at {pc:#x}: {source}"),
            Self::MissingCommand { pc, offset } => {
                write!(f, "missing CD command +{offset:#x} at {pc:#x}")
            }
            Self::Context { pc, source } => write!(f, "CD context at {pc:#x}: {source}"),
            Self::MissingContext { pc, offset } => {
                write!(f, "missing CD context +{offset:#x} at {pc:#x}")
            }
            Self::NullDescriptor { pc } => write!(f, "null CD descriptor at {pc:#x}"),
            Self::Misaligned { pc, address, width } => {
                write!(
                    f,
                    "misaligned CD address {address:#x} width {width} at {pc:#x}"
                )
            }
            Self::MissingDescriptor {
                pc,
                descriptor,
                offset,
            } => write!(
                f,
                "missing CD descriptor {descriptor:#x}+{offset:#x} at {pc:#x}"
            ),
            Self::MissingBuffer { pc, buffer, offset } => {
                write!(f, "missing CD buffer {buffer:#x}+{offset:#x} at {pc:#x}")
            }
            Self::MissingCpu { pc, address, width } => {
                write!(f, "missing CD CPU {address:#x} width {width} at {pc:#x}")
            }
            Self::Storage { pc, source } => write!(f, "CD storage at {pc:#x}: {source}"),
            Self::Device { pc, source } => write!(f, "CD device at {pc:#x}: {source}"),
            Self::LinkLoop => f.write_str("CD first-pool link loop"),
        }
    }
}

impl<S, D> std::error::Error for Error<S, D>
where
    S: std::error::Error + 'static,
    D: std::error::Error + 'static,
{
}

/// Pure `6252C..625A8` conversion of three actual BCD bytes, including wrapping subtraction of 150.
pub fn cd_pos_to_int(bytes: [u8; 3]) -> u32 {
    let [minute, second, frame] = bytes;
    let minute = bcd_digit(minute);
    let second = bcd_digit(second);
    let frame = bcd_digit(frame);
    minute
        .wrapping_mul(60)
        .wrapping_add(second)
        .wrapping_mul(75)
        .wrapping_add(frame)
        .wrapping_sub(150)
}

fn bcd_digit(byte: u8) -> u32 {
    let high = u32::from(byte >> 4);
    high.wrapping_mul(10).wrapping_add(u32::from(byte & 0xF))
}

/// Adds two little-endian words while preserving exactly provable result bytes.
///
/// Every unknown input byte is enumerated over all 256 values with both possible carry states.
/// A result byte is `Some` only when every possibility agrees on that byte. Carry beyond the top
/// byte is discarded with original 32-bit wrapping semantics.
pub fn add_wrapping_bytes(input: [Option<u8>; 4], delta: [u8; 4]) -> [Option<u8>; 4] {
    let mut carries = [true, false];
    let mut output = [None; 4];
    for byte_index in 0..4usize {
        let input_byte = input.get(byte_index).copied().flatten();
        let delta_byte = delta.get(byte_index).copied().unwrap_or(0);
        let mut results = [false; 256];
        let mut next_carries = [false; 2];
        for value in 0..=255u32 {
            if input_byte.is_some_and(|expected| u32::from(expected) != value) {
                continue;
            }
            for (carry_index, carry) in [false, true].into_iter().enumerate() {
                if !carries.get(carry_index).copied().unwrap_or(false) {
                    continue;
                }
                let sum = value
                    .wrapping_add(u32::from(delta_byte))
                    .wrapping_add(u32::from(carry));
                if let Some(slot) = results.get_mut((sum & 0xFF) as usize) {
                    *slot = true;
                }
                if let Some(slot) = next_carries.get_mut(usize::from(sum > 0xFF)) {
                    *slot = true;
                }
            }
        }
        let mut unique = None;
        for (value, present) in results.into_iter().enumerate() {
            if !present {
                continue;
            }
            let Ok(value) = u8::try_from(value) else {
                continue;
            };
            if unique.is_some() {
                unique = None;
                break;
            }
            unique = Some(value);
        }
        if let Some(slot) = output.get_mut(byte_index) {
            *slot = unique;
        }
        carries = next_carries;
    }
    output
}

/// Executes primary `4CF80` for a checked index in the actual first read-command pool.
pub fn complete_4cf80<S, D>(
    context: &mut ContextInitState,
    command: usize,
    storage: &mut S,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    let descriptor = command_word(context, command, 0x18, 0x4CFA0)?;
    if descriptor == 0 {
        return Err(Error::NullDescriptor { pc: 0x4CFA8 });
    }
    let buffer = descriptor_word(storage, descriptor, 0, 0x4CFA8)?;
    let expected = command_word(context, command, 0xC, 0x4CFAC)?;
    if buffer == 0 {
        command_store(context, command, 0x4D13C, 8, 0, observe)?;
        return finish_if_empty(context, command, storage, device, observe);
    }
    let active = buffer_word(storage, buffer, 4, 0x4CFB8)?;
    if active & 1 == 0 {
        command_store(context, command, 0x4D13C, 8, 0, observe)?;
        return finish_if_empty(context, command, storage, device, observe);
    }
    let serial = descriptor_word(storage, descriptor, 0x5C, 0x4CFCC)?;
    let queued = command_word(context, command, 0x14, 0x4CFD0)?;
    if serial != queued {
        command_store(context, command, 0x4D13C, 8, 0, observe)?;
        return finish_if_empty(context, command, storage, device, observe);
    }

    let buffer_base = buffer_word(storage, buffer, 0x1C, 0x4CFE0)?;
    let destination_offset = command_word(context, command, 0x10, 0x4CFE4)?;
    let destination = buffer_base.wrapping_add(destination_offset);
    device_call(
        device,
        0x4CFF0,
        CdCall::Call61A4C {
            destination,
            words: 3,
        },
        context,
        storage,
        observe,
    )?;
    let position = [
        cpu_byte(storage, destination, 0x6252C)?,
        cpu_byte(storage, destination.wrapping_add(1), 0x62530)?,
        cpu_byte(storage, destination.wrapping_add(2), 0x62580)?,
    ];
    if cd_pos_to_int(position) != expected {
        let old = context_word(context, 0xCC, 0x4D010)?;
        let next = old.wrapping_add(1);
        context_store(context, 0x4D028, 0xCC, next, observe)?;
        if old < 3 {
            return Ok(());
        }
        device_call(
            device,
            0x4D02C,
            CdCall::Call60Ddc { callback: 0 },
            context,
            storage,
            observe,
        )?;
        context_store(context, 0x4D03C, 0xCC, 0, observe)?;
        context_store(context, 0x4D044, 0xC8, 2, observe)?;
        return Ok(());
    }

    device_call(
        device,
        0x4D048,
        CdCall::Call61A4C {
            destination,
            words: 0x200,
        },
        context,
        storage,
        observe,
    )?;
    let old_offset = command_word(context, command, 0x10, 0x4D050)?;
    command_store(
        context,
        command,
        0x4D058,
        0xC,
        expected.wrapping_add(1),
        observe,
    )?;
    let new_offset = old_offset.wrapping_add(0x800);
    command_store(context, command, 0x4D060, 0x10, new_offset, observe)?;
    let buffer_size = buffer_word(storage, buffer, 0x18, 0x4D064)?;
    if new_offset >= buffer_size {
        command_store(context, command, 0x4D078, 0x10, 0, observe)?;
    }
    let remaining = command_word(context, command, 8, 0x4D07C)?.wrapping_sub(0x800);
    command_store(context, command, 0x4D088, 8, remaining, observe)?;
    let descriptor_24 = descriptor_word(storage, descriptor, 0x24, 0x4D08C)?;
    let flags = descriptor_word(storage, descriptor, 8, 0x4D090)?;
    descriptor_store(
        storage,
        descriptor,
        0x24,
        0x4D098,
        descriptor_24.wrapping_add(0x800),
        observe,
    )?;
    counter_add_800(storage, descriptor, observe)?;
    if flags & 1 != 0 {
        let channels = descriptor_word(storage, descriptor, 0xC, 0x4D0B0)?;
        if channels != 0 {
            channel_flags(
                context,
                command,
                storage,
                descriptor,
                destination,
                old_offset,
                observe,
            )?;
        }
    }
    finish_if_empty(context, command, storage, device, observe)
}

/// Resolves context `+0x168` in the actual first pool and executes primary completion.
pub fn complete_current_4cf80<S, D>(
    context: &mut ContextInitState,
    storage: &mut S,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    let address = context_word(context, 0x168, 0x4CDD0)?;
    let command = context
        .command_index(address)
        .map_err(|source| Error::Command {
            pc: 0x4CDD0,
            source,
        })?;
    complete_4cf80(context, command, storage, device, observe)
}

/// Executes `4CDB0`; only low status byte values one and five have effects.
pub fn callback_4cdb0<S, D>(
    context: &mut ContextInitState,
    status: u32,
    storage: &mut S,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    match status & 0xFF {
        1 => complete_current_4cf80(context, storage, device, observe),
        5 => {
            device_call(
                device,
                0x4CDF0,
                CdCall::Call60Ddc { callback: 0 },
                context,
                storage,
                observe,
            )?;
            context_store(context, 0x4CE00, 0xC8, 1, observe)
        }
        _ => Ok(()),
    }
}

/// Executes `4CE14`; only low status byte values two and five have effects.
pub fn callback_4ce14<S, D>(
    context: &mut ContextInitState,
    status: u32,
    storage: &mut S,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    match status & 0xFF {
        2 => {
            context_store(context, 0x4CE38, 0xD4, 0x20, observe)?;
            device_call(
                device,
                0x4CE34,
                CdCall::Call60B44 { callback: 0 },
                context,
                storage,
                observe,
            )?;
            device_call(
                device,
                0x4CE40,
                CdCall::Call60Ddc { callback: 0x4CDB0 },
                context,
                storage,
                observe,
            )?;
            device_call(
                device,
                0x4CE4C,
                CdCall::Call627F8 { command: 6 },
                context,
                storage,
                observe,
            )
        }
        5 => {
            device_call(
                device,
                0x4CE68,
                CdCall::Call60B44 { callback: 0 },
                context,
                storage,
                observe,
            )?;
            context_store(context, 0x4CE78, 0xC8, 1, observe)
        }
        _ => Ok(()),
    }
}

fn channel_flags<S: DescriptorStorage, D>(
    context: &mut ContextInitState,
    command: usize,
    storage: &mut S,
    descriptor: u32,
    destination: u32,
    old_offset: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D>> {
    let mut index = 0u32;
    let mut flag_6_address = destination.wrapping_add(1);
    let mut flag_3_address = destination.wrapping_add(0x800).wrapping_sub(0xF);
    loop {
        if old_offset == 0 {
            cpu_store(storage, flag_6_address, 0x4D0D8, 6, observe)?;
        }
        if command_word(context, command, 0x10, 0x4D0DC)? == 0 {
            let current = descriptor_word(storage, descriptor, 0x60, 0x4D0EC)?;
            let limit = descriptor_word(storage, descriptor, 0x18, 0x4D0F0)?;
            let skip = if current < limit {
                false
            } else {
                descriptor_word(storage, descriptor, 8, 0x4D104)? & 2 != 0
            };
            if !skip {
                cpu_store(storage, flag_3_address, 0x4D118, 3, observe)?;
            }
        }
        flag_3_address = flag_3_address.wrapping_sub(0x400);
        flag_6_address = flag_6_address.wrapping_add(0x400);
        index = index.wrapping_add(1);
        let count = descriptor_word(storage, descriptor, 0xC, 0x4D120)?;
        if index >= count {
            break;
        }
    }
    Ok(())
}

fn finish_if_empty<S, D>(
    context: &mut ContextInitState,
    command: usize,
    storage: &mut S,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    if command_word(context, command, 8, 0x4D140)? != 0 {
        context_store(context, 0x4D1A4, 0xCC, 0, observe)?;
        return Ok(());
    }
    command_store(context, command, 0x4D154, 4, 0, observe)?;
    let next = skip_4c7d4(context, command, storage, observe)?;
    let next_address = command_base(context, next, 0x4D158)?;
    context_store(context, 0x4D168, 0x168, next_address, observe)?;
    device_call(
        device,
        0x4D164,
        CdCall::Call60Ddc { callback: 0 },
        context,
        storage,
        observe,
    )?;
    let tail = context_word(context, 0x16C, 0x4D174)?;
    context_store(context, 0x4D180, 0xD4, 0, observe)?;
    if next_address == tail {
        device_call(
            device,
            0x4D194,
            CdCall::Call627F8 { command: 9 },
            context,
            storage,
            observe,
        )?;
    } else {
        context_store(context, 0x4D18C, 0xC8, 6, observe)?;
    }
    context_store(context, 0x4D1A4, 0xCC, 0, observe)
}

fn skip_4c7d4<S: DescriptorStorage, D>(
    context: &mut ContextInitState,
    command: usize,
    storage: &mut S,
    observe: &mut dyn FnMut(Event),
) -> Result<usize, Error<S::Error, D>> {
    let mut current = command;
    for _ in 0..context.commands().len().saturating_add(1) {
        let next = command_word(context, current, 0, 0x4C81C)?;
        current = context
            .command_index(next)
            .map_err(|source| Error::Command {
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
    Err(Error::LinkLoop)
}

fn command_base<S, D>(
    context: &ContextInitState,
    command: usize,
    pc: u32,
) -> Result<u32, Error<S, D>> {
    context
        .commands()
        .get(command)
        .map(|command| command.guest_base())
        .ok_or_else(|| Error::Command {
            pc,
            source: ContextInitAccessError::InvalidCommandIndex { index: command },
        })
}

fn command_word<S, D>(
    context: &ContextInitState,
    command: usize,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<S, D>> {
    context
        .command_word(command, offset)
        .map_err(|source| Error::Command { pc, source })?
        .ok_or(Error::MissingCommand { pc, offset })
}

fn command_store<S, D>(
    context: &mut ContextInitState,
    command: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S, D>> {
    context
        .store_command_word(pc, command, offset, value, &mut |event| {
            observe(Event::Context(event))
        })
        .map_err(|source| Error::Command { pc, source })
}

fn context_word<S, D>(
    context: &ContextInitState,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<S, D>> {
    context
        .context_word(offset)
        .map_err(|source| Error::Context { pc, source })?
        .ok_or(Error::MissingContext { pc, offset })
}

fn context_store<S, D>(
    context: &mut ContextInitState,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S, D>> {
    context
        .store_context_word(pc, offset, value, &mut |event| {
            observe(Event::Context(event))
        })
        .map_err(|source| Error::Context { pc, source })
}

fn descriptor_word<S: DescriptorStorage, D>(
    storage: &S,
    descriptor: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<S::Error, D>> {
    aligned(descriptor, offset, pc)?;
    storage
        .descriptor_word(descriptor, offset, pc)
        .map_err(|source| Error::Storage { pc, source })?
        .ok_or(Error::MissingDescriptor {
            pc,
            descriptor,
            offset,
        })
}

fn counter_add_800<S: DescriptorStorage, D>(
    storage: &mut S,
    descriptor: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D>> {
    let address = aligned(descriptor, 0x60, 0x4D09C)?;
    let before = storage
        .read_descriptor_bytes(descriptor, 0x60, 0x4D09C)
        .map_err(|source| Error::Storage {
            pc: 0x4D09C,
            source,
        })?;
    let after = add_wrapping_bytes(before, [0, 8, 0, 0]);
    storage
        .store_descriptor_bytes(descriptor, 0x60, 0x4D0AC, after)
        .map_err(|source| Error::Storage {
            pc: 0x4D0AC,
            source,
        })?;
    if let Some(value) = known_word(after) {
        observe(Event::Descriptor(Store {
            pc: 0x4D0AC,
            address,
            width: 4,
            value,
        }));
    } else {
        observe(Event::Counter(CounterStore {
            read_pc: 0x4D09C,
            store_pc: 0x4D0AC,
            address,
            width: 4,
            delta: 0x800,
            before,
            after,
        }));
    }
    Ok(())
}

fn known_word(bytes: [Option<u8>; 4]) -> Option<u32> {
    let mut value = 0u32;
    for (index, byte) in bytes.into_iter().enumerate() {
        let shift = u32::try_from(index).ok()?.checked_mul(8)?;
        value |= u32::from(byte?) << shift;
    }
    Some(value)
}

fn descriptor_store<S: DescriptorStorage, D>(
    storage: &mut S,
    descriptor: u32,
    offset: u32,
    pc: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D>> {
    let address = aligned(descriptor, offset, pc)?;
    storage
        .store_descriptor_word(descriptor, offset, pc, value)
        .map_err(|source| Error::Storage { pc, source })?;
    observe(Event::Descriptor(Store {
        pc,
        address,
        width: 4,
        value,
    }));
    Ok(())
}

fn buffer_word<S: DescriptorStorage, D>(
    storage: &S,
    buffer: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<S::Error, D>> {
    aligned(buffer, offset, pc)?;
    storage
        .buffer_word(buffer, offset, pc)
        .map_err(|source| Error::Storage { pc, source })?
        .ok_or(Error::MissingBuffer { pc, buffer, offset })
}

fn aligned<S, D>(base: u32, offset: u32, pc: u32) -> Result<u32, Error<S, D>> {
    let address = base.wrapping_add(offset);
    if address & 3 != 0 {
        return Err(Error::Misaligned {
            pc,
            address,
            width: 4,
        });
    }
    Ok(address)
}

fn cpu_byte<S: DescriptorStorage, D>(
    storage: &S,
    address: u32,
    pc: u32,
) -> Result<u8, Error<S::Error, D>> {
    let mut output = [0u8; 1];
    if !storage
        .read_cpu(address, pc, &mut output)
        .map_err(|source| Error::Storage { pc, source })?
    {
        return Err(Error::MissingCpu {
            pc,
            address,
            width: 1,
        });
    }
    let [value] = output;
    Ok(value)
}

fn cpu_store<S: DescriptorStorage, D>(
    storage: &mut S,
    address: u32,
    pc: u32,
    value: u8,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D>> {
    storage
        .write_cpu(address, pc, &[value])
        .map_err(|source| Error::Storage { pc, source })?;
    observe(Event::Cpu(Store {
        pc,
        address,
        width: 1,
        value: u32::from(value),
    }));
    Ok(())
}

fn device_call<S, D>(
    device: &mut D,
    pc: u32,
    call: CdCall,
    context: &mut ContextInitState,
    storage: &mut S,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<S::Error, D::Error>>
where
    S: DescriptorStorage,
    D: CdDevice<S>,
{
    observe(Event::Device { pc, call });
    device
        .call(pc, call, context, storage, observe)
        .map_err(|source| Error::Device { pc, source })
}
