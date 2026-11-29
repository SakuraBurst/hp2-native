//! Stateless native mode-1 heartbeat, stream advance and reached release helpers.
//!
//! The integrating owner borrows the actual driver records, current command, context, mode-1
//! private payload, stream slots and voices. Unknown bytes and foreign pointers are errors; no
//! legacy semantic stream or voice pool is consulted.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required source calls whose return registers are ignored by these functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4D418(driver+20, command, delay)`, with the dispatcher's handler address inherited in `v0`.
    Requeue4D418 {
        /// Actual driver whose current payload is requeued.
        driver: u32,
        /// Actual current command payload.
        command: u32,
        /// Live driver minimum delay at `+58`.
        delay: u32,
        /// Actual inherited v0 at the call (handler address or source-assigned command code).
        entry_v0: u32,
    },
    /// `4D4F8(driver+20, record)`.
    Remove4D4F8 {
        /// Actual driver queue header.
        queue: u32,
        /// Record pointer compared against queued payloads.
        record: u32,
    },
    /// `4DC04(context, voice)` for one active channel.
    Voice4DC04 {
        /// Live driver context pointer.
        context: u32,
        /// Voice pointer read from the record channel array.
        voice: u32,
    },
    /// `4DB1C(context, record)`.
    Recycle4DB1C {
        /// Live driver context pointer.
        context: u32,
        /// Actual record being stopped.
        record: u32,
    },
    /// `4CD80(buffer)` before the stream and record cleanup stores.
    Release4CD80 {
        /// Actual stream slot used to resolve its owned buffer identity.
        stream: u32,
        /// Live stream `+0` buffer pointer, including zero.
        buffer: u32,
    },
}

/// Short-borrow operations on the one actual native sound owner.
pub trait Owner {
    /// Owner access or required callee failure.
    type Error;

    /// Number of physical records allocated for this actual driver.
    fn record_count(&self, driver: u32) -> usize;
    /// Reads the live global context selected by the original `gp` load.
    fn global_context(&mut self, pc: u32) -> Result<u32, Self::Error>;
    /// Reads a typed driver field.
    fn driver_bits(
        &mut self,
        pc: u32,
        driver: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads a typed record field, including its channel-pointer array.
    fn record_bits(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads the actual current command at `driver+3C`; other command pointers are foreign.
    fn current_bits(
        &mut self,
        pc: u32,
        driver: u32,
        command: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads a typed context field.
    fn context_bits(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads this driver's actual mode-1 private payload.
    fn private_bits(
        &mut self,
        pc: u32,
        driver: u32,
        private: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads a typed voice field from the actual constructed voice owner.
    fn voice_bits(
        &mut self,
        pc: u32,
        voice: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;
    /// Reads a typed field from the actual acquired stream slot.
    fn stream_bits(
        &mut self,
        pc: u32,
        stream: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error>;

    /// Completes a current-command store and reports it only after mutation.
    fn store_current(
        &mut self,
        pc: u32,
        driver: u32,
        command: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Completes a record store and reports it only after mutation.
    fn store_record(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Completes a context store and reports it only after mutation.
    fn store_context(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Completes a mode-1 private-payload store and reports it only after mutation.
    fn store_private(
        &mut self,
        pc: u32,
        driver: u32,
        private: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Completes a stream-slot store and reports it only after mutation.
    fn store_stream(
        &mut self,
        pc: u32,
        stream: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;

    /// Executes `4D418` on the actual current payload, discarding its return register.
    fn requeue_current(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        self.requeue_current_value(pc, call, observe).map(|_| ())
    }
    /// Executes `4D418`, returning its old insertion link or inherited `v0` when full.
    fn requeue_current_value(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error>;
    /// Executes an exact required stop-helper callee, with no default-success implementation.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
    /// Executes the actual buffer release, resolving the buffer through the supplied stream owner.
    fn release_buffer(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}

/// First typed failure; every earlier completed owner mutation is retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A typed owner read or store failed at this source instruction.
    Access {
        /// Source load/store instruction.
        pc: u32,
        /// Owner failure.
        source: E,
    },
    /// A required call failed after the completed source prefix.
    Call {
        /// Source `jal` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
    /// The original unsigned division trapped on a zero divisor.
    DivideByZero {
        /// Original `break 7` instruction.
        pc: u32,
        /// Divisor established by the source instructions.
        divisor: u32,
    },
    /// A nonnull record link remained after traversing every physical record.
    RecordLimit {
        /// Actual driver being traversed.
        driver: u32,
        /// Next nonnull link, which may be a cycle or foreign pointer.
        record: u32,
        /// Physical record count of this driver.
        budget: usize,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Access { pc, source } => {
                write!(f, "native stream tick access at {pc:#x}: {source}")
            }
            Self::Call { pc, call, source } => {
                write!(f, "native stream tick call {call:?} at {pc:#x}: {source}")
            }
            Self::DivideByZero { pc, divisor } => {
                write!(f, "native stream tick division by {divisor} at {pc:#x}")
            }
            Self::RecordLimit {
                driver,
                record,
                budget,
            } => write!(
                f,
                "native stream record budget {budget} exhausted at {record:#x} for {driver:#x}"
            ),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes the whole `4FAA4..4FB60` heartbeat over the actual owner.
pub fn heartbeat_4faa4<O: Owner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let context = driver_bits(owner, 0x4FAC8, driver, 8, 4)?;
    let delay = driver_bits(owner, 0x4FACC, driver, 0x58, 4)?;
    let private = driver_bits(owner, 0x4FAD0, driver, 4, 4)?;
    let requeue = Call::Requeue4D418 {
        driver,
        command,
        delay,
        entry_v0: 0x4FAA4,
    };
    owner
        .requeue_current(0x4FAD4, requeue, &mut observe)
        .map_err(|source| Error::Call {
            pc: 0x4FAD4,
            call: requeue,
            source,
        })?;
    let current = context_bits(owner, 0x4FADC, context, 0x48, 4)?;
    let previous = private_bits(owner, 0x4FAE0, driver, private, 0x0C, 4)?;
    let delta = current.wrapping_sub(previous);
    let store = owner
        .store_private(0x4FAF0, driver, private, 0x0C, 4, current)
        .map_err(|source| Error::Access {
            pc: 0x4FAF0,
            source,
        })?;
    observe(store);
    if delta == 0 {
        return Ok(());
    }

    let mut record = driver_bits(owner, 0x4FAF4, driver, 0x18, 4)?;
    let budget = owner.record_count(driver);
    let mut traversed = 0usize;
    while record != 0 {
        if traversed >= budget {
            return Err(Error::RecordLimit {
                driver,
                record,
                budget,
            });
        }
        traversed = traversed.saturating_add(1);
        let kind = record_bits(owner, 0x4FB04, record, 0x3A, 1)?;
        if kind == 2 {
            let status = advance_4f990(owner, record, delta, &mut observe)?;
            if status == 0 {
                let store = owner
                    .store_current(0x4FB24, driver, command, 0x0C, 4, record)
                    .map_err(|source| Error::Access {
                        pc: 0x4FB24,
                        source,
                    })?;
                observe(store);
                release_4f2ac(owner, driver, command, &mut observe)?;
            }
        }
        record = record_bits(owner, 0x4FB30, record, 0, 4)?;
    }
    Ok(())
}

/// Executes `4F990..4FAA4`, returning the actual reloaded voice `+10` status.
pub fn advance_4f990<O: Owner>(
    owner: &mut O,
    record: u32,
    delta: u32,
    mut observe: impl FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let voice = record_bits(owner, 0x4F994, record, 0x10, 4)?;
    let status = voice_bits(owner, 0x4F99C, voice, 0x10, 4)?;
    let stream = record_bits(owner, 0x4F9A0, record, 0x18, 4)?;
    if (status as i32) < 2 {
        return voice_bits(owner, 0x4FA98, voice, 0x10, 4);
    }
    let countdown = stream_bits(owner, 0x4F9B0, stream, 0x48, 4)?;
    if (countdown as i32) > 0 {
        let store = owner
            .store_stream(0x4F9C0, stream, 0x48, 4, countdown.wrapping_sub(delta))
            .map_err(|source| Error::Access {
                pc: 0x4F9C0,
                source,
            })?;
        observe(store);
        return Ok(u32::MAX);
    }

    let channels = stream_channels(owner, 0x4F9CC, record)?;
    let period = stream_bits(owner, 0x4F9D0, stream, 0x4C, 4)?;
    if channels == 0 {
        return Err(Error::DivideByZero {
            pc: 0x4F9E4,
            divisor: 0,
        });
    }
    let quotient = period / channels;
    let scale = record_bits(owner, 0x4F9EC, record, 0x24, 4)?.wrapping_shl(9);
    let low = delta.wrapping_mul(scale);
    let high = ((u64::from(low) * 0xBE37_C63Bu64) >> 32) as u32;
    let advance = high >> 13;
    let accumulator = stream_bits(owner, 0x4FA0C, stream, 0x40, 4)?;
    if quotient == 0 {
        return Err(Error::DivideByZero {
            pc: 0x4FA28,
            divisor: 0,
        });
    }
    let remainder = accumulator.wrapping_add(advance) % quotient;
    store_stream(owner, 0x4FA34, stream, 0x40, remainder, &mut observe)?;

    let channels = stream_channels(owner, 0x4FA38, record)?;
    let consumed = advance.wrapping_mul(channels);
    let remaining = stream_bits(owner, 0x4FA44, stream, 0x34, 4)?.wrapping_sub(consumed);
    store_stream(owner, 0x4FA50, stream, 0x34, remaining, &mut observe)?;

    let channels = stream_channels(owner, 0x4FA54, record)?;
    let consumed = advance.wrapping_mul(channels);
    let remaining_now = stream_bits(owner, 0x4FA60, stream, 0x34, 4)?;
    let position = stream_bits(owner, 0x4FA64, stream, 0x30, 4)?.wrapping_add(consumed);
    store_stream(owner, 0x4FA74, stream, 0x30, position, &mut observe)?;
    if (remaining_now as i32) < 0 {
        store_stream(owner, 0x4FA78, stream, 0x34, 0, &mut observe)?;
    }
    let position = stream_bits(owner, 0x4FA7C, stream, 0x30, 4)?;
    let period = stream_bits(owner, 0x4FA80, stream, 0x4C, 4)?;
    if position > period {
        store_stream(owner, 0x4FA94, stream, 0x30, period, &mut observe)?;
    }
    voice_bits(owner, 0x4FA98, voice, 0x10, 4)
}

/// Executes `4F2AC..4F308`, including reached stop and release calls in exact store order.
pub fn release_4f2ac<O: Owner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = current_bits(owner, 0x4F2BC, driver, command, 0x0C, 4)?;
    let stream = record_bits(owner, 0x4F2C4, record, 0x18, 4)?;
    if stream == 0 {
        return Ok(());
    }
    stop_4df84(owner, driver, command, &mut observe)?;
    let buffer = stream_bits(owner, 0x4F2DC, stream, 0, 4)?;
    let release = Call::Release4CD80 { stream, buffer };
    owner
        .release_buffer(0x4F2E0, release, &mut observe)
        .map_err(|source| Error::Call {
            pc: 0x4F2E0,
            call: release,
            source,
        })?;
    store_stream(owner, 0x4F2E8, stream, 0, 0, &mut observe)?;
    store_stream(owner, 0x4F2EC, stream, 8, 0, &mut observe)?;
    store_record(owner, 0x4F2F0, record, 0x18, 0, &mut observe)?;
    Ok(())
}

/// Executes shared command1 `4DE7C`: key-off channels and schedule the mode-selected cleanup.
/// Mode1 requeues command3 immediately; other modes use command4/minimum delay only at count40=0.
pub fn request_stop_4de7c<O: Owner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: impl FnMut(Store),
) -> Result<(), Error<O::Error>> {
    request_stop_value_4de7c(owner, driver, command, observe).map(|_| ())
}

/// Executes `4DE7C`, retaining the `v0` consumed by the group-stop caller at `4EE68`.
pub fn request_stop_value_4de7c<O: Owner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    mut observe: impl FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let record = current_bits(owner, 0x4DE9C, driver, command, 0x0C, 4)?;
    if record_bits(owner, 0x4DEA4, record, 0x3A, 1)? != 0 {
        let mut count = record_bits(owner, 0x4DEB4, record, 0x3E, 1)?;
        let mut index = 0u32;
        while index < count {
            let context = driver_bits(owner, 0x4DEC8, driver, 8, 4)?;
            let voice = record_bits(
                owner,
                0x4DECC,
                record,
                0x10u32.wrapping_add(index.wrapping_mul(4)),
                4,
            )?;
            required_call(
                owner,
                0x4DED0,
                Call::Voice4DC04 { context, voice },
                &mut observe,
            )?;
            count = record_bits(owner, 0x4DED8, record, 0x3E, 1)?;
            index = index.wrapping_add(1);
        }
        store_record(owner, 0x4DEF0, record, 0x3A, 3, &mut observe)?;
    }
    let flags = record_bits(owner, 0x4DEF4, record, 0x1C, 4)?;
    store_record(
        owner,
        0x4DF04,
        record,
        0x1C,
        (flags & 0xFFFF_FFEF) | 0x20,
        &mut observe,
    )?;
    let mode = driver_bits(owner, 0x4DF08, driver, 0x4C, 4)?;
    let (opcode, pc) = if mode == 1 {
        if record_bits(owner, 0x4DF18, record, 0x3A, 1)? == 0 {
            return Ok(3);
        }
        (3, 0x4DF28)
    } else {
        let count = record_bits(owner, 0x4DF3C, record, 0x40, 2)?;
        if count != 0 {
            return Ok(count);
        }
        (4, 0x4DF50)
    };
    let store = owner
        .store_current(pc, driver, command, 0, 2, opcode)
        .map_err(|source| Error::Access { pc, source })?;
    observe(store);
    let delay = if mode == 1 {
        0
    } else {
        driver_bits(owner, 0x4DF54, driver, 0x58, 4)?
    };
    let call = Call::Requeue4D418 {
        driver,
        command,
        delay,
        entry_v0: opcode,
    };
    owner
        .requeue_current_value(0x4DF5C, call, &mut observe)
        .map_err(|source| Error::Call {
            pc: 0x4DF5C,
            call,
            source,
        })
}

/// Executes the small reached stop helper `4DF84..4E06C`; its three callees remain required calls.
pub fn stop_4df84<O: Owner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = current_bits(owner, 0x4DFA0, driver, command, 0x0C, 4)?;
    required_call(
        owner,
        0x4DFA8,
        Call::Remove4D4F8 {
            queue: driver.wrapping_add(0x20),
            record,
        },
        &mut observe,
    )?;
    let kind = record_bits(owner, 0x4DFB0, record, 0x3A, 1)?;
    if kind == 0 {
        return Ok(());
    }
    if kind == 2 {
        let mut index = 0u32;
        let mut channels = record_bits(owner, 0x4DFC8, record, 0x3E, 1)?;
        while index < channels {
            let context = driver_bits(owner, 0x4DFDC, driver, 8, 4)?;
            let voice = record_bits(
                owner,
                0x4DFE0,
                record,
                0x10u32.wrapping_add(index.wrapping_mul(4)),
                4,
            )?;
            required_call(
                owner,
                0x4DFE4,
                Call::Voice4DC04 { context, voice },
                &mut observe,
            )?;
            channels = record_bits(owner, 0x4DFEC, record, 0x3E, 1)?;
            index = index.wrapping_add(1);
        }
    }
    let context = driver_bits(owner, 0x4E000, driver, 8, 4)?;
    required_call(
        owner,
        0x4E004,
        Call::Recycle4DB1C { context, record },
        &mut observe,
    )?;
    let flags = record_bits(owner, 0x4E00C, record, 0x1C, 4)?;
    if flags & 0x80 != 0 {
        let context = global_context(owner, 0x4E020)?;
        let context_flags = context_bits(owner, 0x4E028, context, 0x90, 4)?;
        store_context(
            owner,
            0x4E034,
            context,
            0x90,
            context_flags & 0xFFFF_FFFB,
            &mut observe,
        )?;
    }
    let final_flags = record_bits(owner, 0x4E03C, record, 0x1C, 4)?;
    store_record(owner, 0x4E044, record, 0x3A, 0, &mut observe)?;
    store_record(
        owner,
        0x4E04C,
        record,
        0x1C,
        final_flags & 0x9FFF_FE05,
        &mut observe,
    )?;
    Ok(())
}

fn required_call<O: Owner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    owner
        .call(pc, call, observe)
        .map_err(|source| Error::Call { pc, call, source })
}

fn stream_channels<O: Owner>(owner: &mut O, pc: u32, record: u32) -> Result<u32, Error<O::Error>> {
    record_bits(owner, pc, record, 0x3E, 1)
}

fn global_context<O: Owner>(owner: &mut O, pc: u32) -> Result<u32, Error<O::Error>> {
    owner
        .global_context(pc)
        .map_err(|source| Error::Access { pc, source })
}

fn driver_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .driver_bits(pc, driver, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn record_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    record: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .record_bits(pc, record, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn current_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    command: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .current_bits(pc, driver, command, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn context_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    context: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .context_bits(pc, context, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn private_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    private: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .private_bits(pc, driver, private, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn voice_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    voice: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .voice_bits(pc, voice, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn stream_bits<O: Owner>(
    owner: &mut O,
    pc: u32,
    stream: u32,
    offset: u32,
    width: u8,
) -> Result<u32, Error<O::Error>> {
    owner
        .stream_bits(pc, stream, offset, width)
        .map_err(|source| Error::Access { pc, source })
}

fn store_record<O: Owner>(
    owner: &mut O,
    pc: u32,
    record: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let width = if offset == 0x3A { 1 } else { 4 };
    let store = owner
        .store_record(pc, record, offset, width, value)
        .map_err(|source| Error::Access { pc, source })?;
    observe(store);
    Ok(())
}

fn store_context<O: Owner>(
    owner: &mut O,
    pc: u32,
    context: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_context(pc, context, offset, 4, value)
        .map_err(|source| Error::Access { pc, source })?;
    observe(store);
    Ok(())
}

fn store_stream<O: Owner>(
    owner: &mut O,
    pc: u32,
    stream: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let store = owner
        .store_stream(pc, stream, offset, 4, value)
        .map_err(|source| Error::Access { pc, source })?;
    observe(store);
    Ok(())
}
