//! Stateless raw native mode-1 command-4 stream play wrapper and voice-key leaf.
//!
//! The integrating actual owner resolves every driver, command, record, stream, context and voice
//! address. Required wrapper callees remain explicit typed calls on that same owner; this module
//! owns no stream, context or voice mirror.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required nested calls made by wrapper `4F8C0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4F6AC(driver, record)`.
    Driver4F6AC {
        /// Actual driver passed to the wrapper.
        driver: u32,
        /// Live record read from command `+0C`.
        record: u32,
    },
    /// `4DBC0(driver[8], voice)` for one channel.
    VoiceKey4DBC0 {
        /// Live driver context read afresh for this channel.
        context: u32,
        /// Live channel voice pointer, including zero.
        voice: u32,
    },
    /// `4D418(driver+20, current, driver[58])`, with the exact source `v0` preserved.
    Requeue4D418 {
        /// Actual driver queue header.
        queue: u32,
        /// Actual current command payload.
        current: u32,
        /// Live driver minimum delay.
        delay: u32,
        /// Source `v0`: one on both early paths, two after the channel loop.
        entry_v0: u32,
    },
}

/// Short-borrow raw access and typed calls over the one actual sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at an exact source address and width.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Completes a typed store and returns its actual before/after record only after mutation.
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Executes a required callee on the same owner and observes its completed stores.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}

/// First typed access or required-call failure; the completed prefix remains in the owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A raw owner read or store failed at this exact source instruction.
    Access {
        /// Original load/store instruction, including delay-slot stores.
        pc: u32,
        /// Wrapping diagnostic guest address.
        address: u32,
        /// Source width in bytes.
        width: u8,
        /// Owner failure.
        source: E,
    },
    /// A required call failed after all source arguments were consumed.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native stream play access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native stream play {call:?} at {pc:05X}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes raw mode-1 command-4 wrapper `4F8C0(driver, current)` over the actual owner.
pub fn stream_play_4f8c0<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    current: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4F8E4, current.wrapping_add(0x0C), 4)?;
    let stream = read(owner, 0x4F8EC, record.wrapping_add(0x18), 4)?;
    required_call(
        owner,
        0x4F8F0,
        Call::Driver4F6AC { driver, record },
        observe,
    )?;

    let state = read(owner, 0x4F8F8, record.wrapping_add(0x3A), 1)?;
    let mut entry_v0 = 1;
    if state == 1 {
        let position = read(owner, 0x4F908, stream.wrapping_add(0x34), 4)?;
        let gate = read(owner, 0x4F90C, stream.wrapping_add(0x44), 4)?;
        if position >= gate {
            let mut channels = read(owner, 0x4F920, record.wrapping_add(0x3E), 1)?;
            let mut channel = 0u32;
            let mut cursor = record;
            while channel < channels {
                let context = read(owner, 0x4F934, driver.wrapping_add(8), 4)?;
                let voice = read(owner, 0x4F938, cursor.wrapping_add(0x10), 4)?;
                required_call(
                    owner,
                    0x4F93C,
                    Call::VoiceKey4DBC0 { context, voice },
                    observe,
                )?;
                cursor = cursor.wrapping_add(4);
                channels = read(owner, 0x4F944, record.wrapping_add(0x3E), 1)?;
                channel = channel.wrapping_add(1);
            }
            entry_v0 = 2;
            store(
                owner,
                0x4F95C,
                record.wrapping_add(0x3A),
                1,
                entry_v0,
                observe,
            )?;
        }
    }

    let delay = read(owner, 0x4F964, driver.wrapping_add(0x58), 4)?;
    required_call(
        owner,
        0x4F968,
        Call::Requeue4D418 {
            queue: driver.wrapping_add(0x20),
            current,
            delay,
            entry_v0,
        },
        observe,
    )
}

/// Executes voice-key leaf `4DBC0(context, voice)` with exact raw writes and no external callee.
pub fn voice_key_4dbc0<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    voice: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    store(owner, 0x4DBC8, voice.wrapping_add(0x10), 4, 1, observe)?;
    let mask = read(owner, 0x4DBCC, voice.wrapping_add(0x14), 4)?;
    let active = read(owner, 0x4DBD0, context.wrapping_add(0x28), 4)?;
    if active & mask != 0 {
        store(
            owner,
            0x4DBE8,
            context.wrapping_add(0x28),
            4,
            active & !mask,
            observe,
        )?;
    }
    let pending = read(owner, 0x4DBEC, context.wrapping_add(0x24), 4)?;
    store(
        owner,
        0x4DBF8,
        context.wrapping_add(0x24),
        4,
        pending | mask,
        observe,
    )
}

fn required_call<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    owner
        .call(pc, call, observe)
        .map_err(|source| Error::Call { pc, call, source })
}

fn read<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .read_bits(pc, address, width)
        .map_err(|source| Error::Access {
            pc,
            address,
            width,
            source,
        })
}

fn store<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_bits(pc, address, width, value)
        .map_err(|source| Error::Access {
            pc,
            address,
            width,
            source,
        })?;
    observe(store);
    Ok(())
}
