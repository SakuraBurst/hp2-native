//! Stateless native voice-stop, loop-target and record-channel recycling helpers.
//!
//! The integrating owner resolves only addresses in its actual context, physical voice and record
//! allocations. Unknown bytes, foreign pointers and failed stores are errors. This module keeps no
//! voice pool or logical record mirror and never invents hardware status.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required list calls whose source return registers are ignored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4D2A8(voice)`, implemented by the shared native list body.
    Unlink4D2A8 {
        /// Actual physical voice allocation.
        voice: u32,
    },
    /// `4D280(voice, context+0x10)`, implemented by the shared native list body.
    Insert4D280 {
        /// Actual physical voice allocation.
        voice: u32,
        /// Exact recyclable-list sentinel address.
        tail: u32,
    },
}

/// Short-borrow facade over the one actual native sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at a typed source width from an owned allocation.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Completes a typed store and returns its diagnostic record only after mutation.
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Executes a required list callee on the same owner, observing its completed stores.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}

/// First typed failure; all earlier completed owner mutations remain in place.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A raw-address read or store failed at this source instruction.
    Access {
        /// Original load/store instruction, including a delay-slot store.
        pc: u32,
        /// Exact diagnostic guest address.
        address: u32,
        /// Source access width in bytes.
        width: u8,
        /// Owner failure.
        source: E,
    },
    /// A required list call failed after the completed source prefix.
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
                "native voice stop access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native voice stop {call:?} at {pc:05X}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes `4DC04(context, voice)`, including its delay-slot argument of `0x1000` to `4DD2C`.
pub fn stop_voice_4dc04<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    voice: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let mask = read(owner, 0x4DC10, voice.wrapping_add(0x14), 4)?;
    let pending = read(owner, 0x4DC14, context.wrapping_add(0x24), 4)?;
    if pending & mask != 0 {
        store(
            owner,
            0x4DC2C,
            context.wrapping_add(0x24),
            pending & !mask,
            observe,
        )?;
    }
    let key_off = read(owner, 0x4DC30, context.wrapping_add(0x28), 4)?;
    store(
        owner,
        0x4DC3C,
        context.wrapping_add(0x28),
        key_off | mask,
        observe,
    )?;
    set_loop_target_4dd2c(owner, voice, 0x1000, observe)
}

/// Executes `4DD2C(voice, argument)`; a null voice returns before any owner read.
pub fn set_loop_target_4dd2c<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    argument: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let previous = read(owner, 0x4DD34, voice.wrapping_add(0x34), 4)?;
    if previous == argument {
        return Ok(());
    }
    let changed = read(owner, 0x4DD44, voice.wrapping_add(0x18), 4)?;
    store(owner, 0x4DD48, voice.wrapping_add(0x34), argument, observe)?;
    store(
        owner,
        0x4DD50,
        voice.wrapping_add(0x18),
        changed | 0x0001_0000,
        observe,
    )
}

/// Executes `4DB1C(context, record)` over the actual record channel-pointer array.
///
/// The channel count is read once at entry and again after every channel, including null voices.
/// For a nonnull voice, `context+0x20` is cleared by the `4DB78` delay-slot store before unlink.
/// List-call returns are ignored and never interpreted as Boolean success.
pub fn recycle_record_4db1c<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    record: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let mut channels = read(owner, 0x4DB40, record.wrapping_add(0x3E), 1)?;
    let mut index = 0u32;
    while index < channels {
        let channel_offset = 0x10u32.wrapping_add(index.wrapping_mul(4));
        let voice = read(owner, 0x4DB54, record.wrapping_add(channel_offset), 4)?;
        if voice != 0 {
            let mask = read(owner, 0x4DB64, voice.wrapping_add(0x14), 4)?;
            let pending = read(owner, 0x4DB68, context.wrapping_add(0x20), 4)?;
            store(
                owner,
                0x4DB78,
                context.wrapping_add(0x20),
                pending & !mask,
                observe,
            )?;
            required_call(owner, 0x4DB74, Call::Unlink4D2A8 { voice }, observe)?;
            required_call(
                owner,
                0x4DB80,
                Call::Insert4D280 {
                    voice,
                    tail: context.wrapping_add(0x10),
                },
                observe,
            )?;
            store(
                owner,
                0x4DB88,
                record.wrapping_add(channel_offset),
                0,
                observe,
            )?;
        }
        channels = read(owner, 0x4DB8C, record.wrapping_add(0x3E), 1)?;
        index = index.wrapping_add(1);
    }
    Ok(())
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
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_bits(pc, address, 4, value)
        .map_err(|source| Error::Access {
            pc,
            address,
            width: 4,
            source,
        })?;
    observe(store);
    Ok(())
}
