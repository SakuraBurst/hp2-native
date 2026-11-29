//! Stateless raw-source native voice allocation and voice/record start helpers.
//!
//! The integrating owner resolves addresses only in its actual context, physical voice and record
//! allocations. This module has no voice pool, record mirror, null-success fallback or hardware
//! model. Every completed store is reported only after the owner has mutated its state.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required nested source calls on the same actual owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4D2A8(voice)`, implemented by the shared native list body.
    Unlink4D2A8 {
        /// Actual selected physical voice allocation.
        voice: u32,
    },
    /// `4D280(voice, context+0x18)`, implemented by the shared native list body.
    Insert4D280 {
        /// Actual selected physical voice allocation.
        voice: u32,
        /// Exact active-list sentinel address.
        tail: u32,
    },
    /// `664CC(voice+0x0C, stack+0x10)`; returns the halfword written by the callee.
    Status664CC {
        /// Original voice index read at `4DE34`.
        index: u32,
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
    /// Executes a required typed callee on the same owner, observing its completed stores.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error>;
}

/// Narrow capability for an opaque priority-byte copy; other scalar reads stay strict.
pub trait PriorityOwner: WholeOwner {
    /// Completes the original `SB` without inventing a value for unknown source data.
    fn store_priority(
        &mut self,
        pc: u32,
        record: u32,
        priority: Option<u8>,
    ) -> Result<Store, Self::Error>;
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
                "native voice start access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native voice start {call:?} at {pc:05X}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes `4DA5C(context, record, channel, priority)` on actual raw allocations.
///
/// The three record writes precede list selection and remain on exhaustion. The return is the
/// original Boolean from `4DAFC`: one after allocation, zero when both lists are empty. The actual
/// voice pointer remains in the record channel. List return registers are ignored.
pub fn allocate_voice_4da5c<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    record: u32,
    channel: u32,
    priority: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    store(
        owner,
        0x4DA88,
        record.wrapping_add(0x3C),
        1,
        priority,
        observe,
    )?;
    allocate_after_priority(owner, context, record, channel, observe)
}

/// Executes `4DA5C` with the possibly unknown byte copied by `4F4F4`.
/// This argument is used only by the first `SB`; it affects no allocation decision or return.
pub fn allocate_with_priority_4da5c<O: PriorityOwner>(
    owner: &mut O,
    context: u32,
    record: u32,
    channel: u32,
    priority: Option<u8>,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let effect = owner
        .store_priority(0x4DA88, record, priority)
        .map_err(|source| Error::Access {
            pc: 0x4DA88,
            address: record.wrapping_add(0x3C),
            width: 1,
            source,
        })?;
    observe(effect);
    allocate_after_priority(owner, context, record, channel, observe)
}

fn allocate_after_priority<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    record: u32,
    channel: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let channel_offset = 0x10u32.wrapping_add(channel.wrapping_mul(4));
    store(owner, 0x4DA8C, record.wrapping_add(0x3A), 1, 0, observe)?;
    store(
        owner,
        0x4DA90,
        record.wrapping_add(channel_offset),
        4,
        0,
        observe,
    )?;

    let mut voice = read(owner, 0x4DA94, context.wrapping_add(8), 4)?;
    if voice == 0 {
        voice = read(owner, 0x4DAA4, context.wrapping_add(0x10), 4)?;
        if voice == 0 {
            return Ok(0);
        }
    }
    required_call(owner, 0x4DAB8, Call::Unlink4D2A8 { voice }, observe)?;
    required_call(
        owner,
        0x4DAC4,
        Call::Insert4D280 {
            voice,
            tail: context.wrapping_add(0x18),
        },
        observe,
    )?;

    store(owner, 0x4DAD8, voice.wrapping_add(8), 4, record, observe)?;
    store(
        owner,
        0x4DADC,
        record.wrapping_add(channel_offset),
        4,
        voice,
        observe,
    )?;
    store(
        owner,
        0x4DAE4,
        voice.wrapping_add(0x10),
        4,
        u32::MAX,
        observe,
    )?;
    let pending = read(owner, 0x4DAE8, context.wrapping_add(0x20), 4)?;
    let mask = read(owner, 0x4DAEC, voice.wrapping_add(0x14), 4)?;
    store(
        owner,
        0x4DAF8,
        context.wrapping_add(0x20),
        4,
        pending | mask,
        observe,
    )?;
    Ok(1)
}

/// Executes `4DCFC(voice, sample_data)`; a null voice returns before any owner read.
pub fn set_sample_data_4dcfc<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    sample_data: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let previous = read(owner, 0x4DD04, voice.wrapping_add(0x30), 4)?;
    if previous == sample_data {
        return Ok(());
    }
    let changed = read(owner, 0x4DD14, voice.wrapping_add(0x18), 4)?;
    store(
        owner,
        0x4DD18,
        voice.wrapping_add(0x30),
        4,
        sample_data,
        observe,
    )?;
    store(
        owner,
        0x4DD20,
        voice.wrapping_add(0x18),
        4,
        changed | 0x80,
        observe,
    )
}

/// Executes `4DD5C(voice, flags_4e, flags_50)` with unsigned halfword comparisons.
pub fn set_voice_flags_4dd5c<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    flags_4e: u32,
    flags_50: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let previous = read(owner, 0x4DD68, voice.wrapping_add(0x4E), 2)?;
    if previous != flags_4e & 0xFFFF {
        let changed = read(owner, 0x4DD78, voice.wrapping_add(0x18), 4)?;
        store(
            owner,
            0x4DD7C,
            voice.wrapping_add(0x4E),
            2,
            flags_4e,
            observe,
        )?;
        store(
            owner,
            0x4DD84,
            voice.wrapping_add(0x18),
            4,
            changed | 0x0002_0000,
            observe,
        )?;
    }
    let previous = read(owner, 0x4DD88, voice.wrapping_add(0x50), 2)?;
    if previous != flags_50 & 0xFFFF {
        let changed = read(owner, 0x4DD98, voice.wrapping_add(0x18), 4)?;
        store(
            owner,
            0x4DD9C,
            voice.wrapping_add(0x50),
            2,
            flags_50,
            observe,
        )?;
        store(
            owner,
            0x4DDA4,
            voice.wrapping_add(0x18),
            4,
            changed | 0x0004_0000,
            observe,
        )?;
    }
    Ok(())
}

/// Executes `4DDB0(context, voice, enabled)` with its exact gates and high-bit updates.
pub fn update_stream_mask_4ddb0<O: WholeOwner>(
    owner: &mut O,
    context: u32,
    voice: u32,
    enabled: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if read(owner, 0x4DDB0, context.wrapping_add(0x80), 4)? == 0 || voice == 0 {
        return Ok(());
    }
    let mask = read(owner, 0x4DDC8, voice.wrapping_add(0x14), 4)?;
    if enabled != 0 {
        let previous = read(owner, 0x4DDD4, context.wrapping_add(0x2C), 4)?;
        if previous & mask != 0 {
            return Ok(());
        }
        store(
            owner,
            0x4DDF4,
            context.wrapping_add(0x2C),
            4,
            previous | 0x8000_0000 | mask,
            observe,
        )
    } else {
        let previous = read(owner, 0x4DDF8, context.wrapping_add(0x2C), 4)?;
        if previous & mask == 0 {
            return Ok(());
        }
        store(
            owner,
            0x4DE18,
            context.wrapping_add(0x2C),
            4,
            (previous & !mask) | 0x8000_0000,
            observe,
        )
    }
}

/// Executes `4DE24(voice)` and returns the signed `LH` result as a 32-bit value.
///
/// A null voice returns the zero-initialized stack halfword without reading the voice or calling
/// `664CC`. For a nonnull voice the typed callee result represents its actual stack-halfword write.
pub fn read_voice_status_4de24<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    if voice == 0 {
        return Ok(0);
    }
    let index = read(owner, 0x4DE34, voice.wrapping_add(0x0C), 4)?;
    let status = owner
        .call(0x4DE38, Call::Status664CC { index }, observe)
        .map_err(|source| Error::Call {
            pc: 0x4DE38,
            call: Call::Status664CC { index },
            source,
        })?;
    Ok((status as u16) as i16 as i32 as u32)
}

fn required_call<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    owner
        .call(pc, call, observe)
        .map(|_| ())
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
