//! Stateless raw ordinary sample start and completion handlers (`4E06C..4E350`).
//!
//! The integrating owner resolves every address in its actual sound state. Required nested calls
//! remain typed boundaries on that owner; this module has no record, stream, voice or queue mirror.

use std::fmt;

use crate::sound_command_storage::Store;
mod group;
pub use group::{group_complete_4f148, group_play_4eeb8, group_start_4f078, group_stop_4edf0};

/// Required source calls, including values established in delay slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// One original shared62B7C draw (the call PC identifies its return address).
    Random62B7C,
    /// `4DA5C(driver[8], record, channel, record[3C])`, returning the original Boolean.
    Allocate4DA5C {
        /// Live driver context.
        context: u32,
        /// Actual sound record.
        record: u32,
        /// Unsigned channel index passed before the source delay-slot increment.
        channel: u32,
        /// Opaque byte copied to record `+3C` by the callee's first `SB`.
        priority: Option<u8>,
    },
    /// `4E3F8(driver, command, record[3B])`; command `+4` is stored in its delay slot.
    Volume4E3F8 {
        /// Actual driver.
        driver: u32,
        /// Actual current command.
        command: u32,
        /// Zero-extended live record `+3B` byte.
        volume: u32,
    },
    /// `4E354(driver, command, record[24])`; command `+4` is stored in its delay slot.
    Pitch4E354 {
        /// Actual driver.
        driver: u32,
        /// Actual current command.
        command: u32,
        /// Live record `+24` word.
        pitch: u32,
    },
    /// `4DD2C(voice, 1000)` for record `+40 == 1`, otherwise `4DD2C(voice, descriptor[10])`.
    LoopTarget4DD2C {
        /// Live channel voice retained for this iteration.
        voice: u32,
        /// Exact second source argument.
        target: u32,
    },
    /// `4DCFC(voice, descriptor[10])`, with the descriptor word reloaded after `4DD2C`.
    LoopPoint4DCFC {
        /// Live channel voice retained for this iteration.
        voice: u32,
        /// Live descriptor `+10` word.
        sample_data: u32,
    },
    /// `4DD5C(voice, descriptor[0C], descriptor[0E])`.
    VoiceFlags4DD5C {
        /// Live channel voice retained for this iteration.
        voice: u32,
        /// Zero-extended descriptor `+0C` halfword.
        flags_4e: u32,
        /// Zero-extended descriptor `+0E` halfword.
        flags_50: u32,
    },
    /// `4DDB0(driver[8], voice, record[42])`.
    StreamMask4DDB0 {
        /// Live driver context.
        context: u32,
        /// Live channel voice retained for this iteration.
        voice: u32,
        /// Zero-extended record `+42` halfword.
        enabled: u32,
    },
    /// `4DBC0(driver[8], voice)` after a fresh context load.
    VoiceKey4DBC0 {
        /// Live driver context.
        context: u32,
        /// Live channel voice retained for this iteration.
        voice: u32,
    },
    /// `4DF84(driver, command)` after retry exhaustion or ordinary completion.
    Stop4DF84 {
        /// Actual driver.
        driver: u32,
        /// Actual current command.
        command: u32,
    },
    /// Command12 stops one currently retained channel voice.
    StopVoice4DC04 {
        /// Live context reloaded for this call.
        context: u32,
        /// Voice from record+10+4*channel.
        voice: u32,
    },
    /// Command12 recycles the live record through its existing native owner.
    RecycleRecord4DB1C {
        /// Live context reloaded after the channel loop.
        context: u32,
        /// Actual record selected by command+0C.
        record: u32,
    },
    /// Removes queued commands naming one matching group record before stopping it.
    Remove4D4F8 {
        /// Actual driver queue header.
        queue: u32,
        /// Matching record pointer.
        record: u32,
    },
    /// `4DE7C(driver, command)`, returning its actual `v0` for the following requeue.
    RequestStop4DE7C {
        /// Actual driver.
        driver: u32,
        /// Actual current command.
        command: u32,
    },
    /// `4D418(driver+20, command, delay)` with the exact live entry `v0`.
    Requeue4D418 {
        /// Actual driver queue header.
        queue: u32,
        /// Actual current command.
        command: u32,
        /// Selected live delay.
        delay: u32,
        /// Source `v0`, not a fabricated Boolean or callee return.
        entry_v0: u32,
    },
}

/// Short-borrow raw access and typed calls over the one actual sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at an exact source address and width.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Loads record `+3C` for the opaque same-byte `SB` at `4DA88`.
    /// Unknown contents remain unknown; ownership/access failures still return an error.
    fn priority_byte(&mut self, pc: u32, record: u32) -> Result<Option<u8>, Self::Error> {
        self.read_bits(pc, record.wrapping_add(0x3C), 1)
            .map(|value| Some(value as u8))
    }
    /// Completes a typed store and returns its actual before/after record only after mutation.
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error>;
    /// Executes a required callee on the same owner and returns its actual `v0`.
    fn call(
        &mut self,
        pc: u32,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error>;
}

/// First typed access or required-call failure; the completed prefix remains in the owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A logical-record link revisits an already consumed record.
    Cycle {
        /// Source link load.
        pc: u32,
        /// Revisited address.
        address: u32,
    },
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
    /// A required call failed after all arguments and delay-slot stores were consumed.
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
            Self::Cycle { pc, address } => write!(f, "sample group cycle at {pc:X}/{address:X}"),
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native sample start access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native sample start {call:?} at {pc:05X}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes raw ordinary command-2 handler `4E06C(driver, command)` over the actual owner.
pub fn sample_start_4e06c<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E094, command.wrapping_add(0x0C), 4)?;
    let flags = read(owner, 0x4E09C, record.wrapping_add(0x1C), 4)?;
    if flags & 0x10 != 0 {
        return Ok(());
    }

    if read(owner, 0x4E0B0, record.wrapping_add(0x3A), 1)? == 0 {
        let mut channels = read(owner, 0x4E0C0, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < channels {
            let context = read(owner, 0x4E0D4, driver.wrapping_add(8), 4)?;
            let priority =
                owner
                    .priority_byte(0x4E0D8, record)
                    .map_err(|source| Error::Access {
                        pc: 0x4E0D8,
                        address: record.wrapping_add(0x3C),
                        width: 1,
                        source,
                    })?;
            let allocated = required_call(
                owner,
                0x4E0DC,
                Call::Allocate4DA5C {
                    context,
                    record,
                    channel,
                    priority,
                },
                observe,
            )?;
            channel = channel.wrapping_add(1);
            if allocated == 0 {
                let retry = read(owner, 0x4E0EC, record.wrapping_add(0x3F), 1)?;
                store(
                    owner,
                    0x4E104,
                    record.wrapping_add(0x3F),
                    1,
                    retry.wrapping_add(1),
                    observe,
                )?;
                if retry >= 4 {
                    let _ = required_call(
                        owner,
                        0x4E28C,
                        Call::Stop4DF84 { driver, command },
                        observe,
                    )?;
                    return Ok(());
                }
                let delay = read(owner, 0x4E10C, driver.wrapping_add(0x58), 4)?;
                let _ = required_call(
                    owner,
                    0x4E2B0,
                    Call::Requeue4D418 {
                        queue: driver.wrapping_add(0x20),
                        command,
                        delay,
                        entry_v0: 1,
                    },
                    observe,
                )?;
                return Ok(());
            }
            channels = read(owner, 0x4E118, record.wrapping_add(0x3E), 1)?;
        }
        store(owner, 0x4E130, record.wrapping_add(0x3A), 1, 2, observe)?;
    }

    let volume = read(owner, 0x4E138, record.wrapping_add(0x3B), 1)?;
    store(owner, 0x4E144, command.wrapping_add(4), 4, volume, observe)?;
    let _ = required_call(
        owner,
        0x4E140,
        Call::Volume4E3F8 {
            driver,
            command,
            volume,
        },
        observe,
    )?;
    let pitch = read(owner, 0x4E14C, record.wrapping_add(0x24), 4)?;
    store(owner, 0x4E158, command.wrapping_add(4), 4, pitch, observe)?;
    let _ = required_call(
        owner,
        0x4E154,
        Call::Pitch4E354 {
            driver,
            command,
            pitch,
        },
        observe,
    )?;

    let mut channels = read(owner, 0x4E15C, record.wrapping_add(0x3E), 1)?;
    let mut channel = 0u32;
    let mut cursor = record;
    let mut descriptor = 0u32;
    while channel < channels {
        descriptor = read(owner, 0x4E170, record.wrapping_add(0x44), 4)?;
        let descriptor_flags = read(owner, 0x4E178, descriptor.wrapping_add(8), 2)?;
        let voice = read(owner, 0x4E17C, cursor.wrapping_add(0x10), 4)?;
        if descriptor_flags & 8 != 0 {
            let flags = read(owner, 0x4E18C, record.wrapping_add(0x1C), 4)?;
            store(
                owner,
                0x4E198,
                record.wrapping_add(0x1C),
                4,
                flags | 0x100,
                observe,
            )?;
        }
        let mode = read(owner, 0x4E19C, record.wrapping_add(0x40), 2)?;
        let target = if mode == 1 {
            0x1000
        } else {
            read(owner, 0x4E1B8, descriptor.wrapping_add(0x10), 4)?
        };
        let _ = required_call(
            owner,
            0x4E1C0,
            Call::LoopTarget4DD2C { voice, target },
            observe,
        )?;
        cursor = cursor.wrapping_add(4);
        let sample_data = read(owner, 0x4E1C8, descriptor.wrapping_add(0x10), 4)?;
        let _ = required_call(
            owner,
            0x4E1CC,
            Call::LoopPoint4DCFC { voice, sample_data },
            observe,
        )?;
        let flags_4e = read(owner, 0x4E1D4, descriptor.wrapping_add(0x0C), 2)?;
        let flags_50 = read(owner, 0x4E1D8, descriptor.wrapping_add(0x0E), 2)?;
        let _ = required_call(
            owner,
            0x4E1DC,
            Call::VoiceFlags4DD5C {
                voice,
                flags_4e,
                flags_50,
            },
            observe,
        )?;
        let context = read(owner, 0x4E1E4, driver.wrapping_add(8), 4)?;
        let enabled = read(owner, 0x4E1E8, record.wrapping_add(0x42), 2)?;
        let _ = required_call(
            owner,
            0x4E1EC,
            Call::StreamMask4DDB0 {
                context,
                voice,
                enabled,
            },
            observe,
        )?;
        let context = read(owner, 0x4E1F4, driver.wrapping_add(8), 4)?;
        let _ = required_call(
            owner,
            0x4E1F8,
            Call::VoiceKey4DBC0 { context, voice },
            observe,
        )?;
        channels = read(owner, 0x4E200, record.wrapping_add(0x3E), 1)?;
        channel = channel.wrapping_add(1);
    }

    if descriptor == 0 || read(owner, 0x4E21C, record.wrapping_add(0x40), 2)? == 0 {
        return Ok(());
    }
    let pitch = read(owner, 0x4E22C, record.wrapping_add(0x24), 4)?;
    let quotient = if pitch == 0 {
        None
    } else {
        let base = read(owner, 0x4E23C, descriptor, 4)?;
        base.wrapping_mul(1000).checked_div(pitch)
    };
    let delay = match quotient {
        Some(quotient) => {
            let minimum = read(owner, 0x4E26C, driver.wrapping_add(0x58), 4)?;
            quotient.max(minimum)
        }
        None => read(owner, 0x4E29C, driver.wrapping_add(0x58), 4)?,
    };
    store(owner, 0x4E2A0, command, 2, 4, observe)?;
    let _ = required_call(
        owner,
        0x4E2B0,
        Call::Requeue4D418 {
            queue: driver.wrapping_add(0x20),
            command,
            delay,
            entry_v0: 4,
        },
        observe,
    )?;
    Ok(())
}

/// Executes raw ordinary command-4 completion handler `4E2E0(driver, command)`.
pub fn sample_complete_4e2e0<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E2E8, command.wrapping_add(0x0C), 4)?;
    let stream = read(owner, 0x4E2F0, record.wrapping_add(0x10), 4)?;
    if stream != 0 {
        let linked = read(owner, 0x4E300, stream.wrapping_add(0x10), 4)?;
        if linked != 0 {
            let delay = read(owner, 0x4E310, driver.wrapping_add(0x58), 4)?;
            let _ = required_call(
                owner,
                0x4E314,
                Call::Requeue4D418 {
                    queue: driver.wrapping_add(0x20),
                    command,
                    delay,
                    entry_v0: linked,
                },
                observe,
            )?;
            return Ok(());
        }
    }
    let flags = read(owner, 0x4E324, record.wrapping_add(0x1C), 4)?;
    if flags & 0x10 != 0 {
        return Ok(());
    }
    store(owner, 0x4E338, record.wrapping_add(0x3A), 1, 3, observe)?;
    let _ = required_call(owner, 0x4E33C, Call::Stop4DF84 { driver, command }, observe)?;
    Ok(())
}

fn required_call<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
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

/// Executes mode-zero command12/4E9F4, including all gates and the live channel-count reload.
pub fn sample_toggle_4e9f4<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4EA0C, command.wrapping_add(12), 4)?;
    let flags = read(owner, 0x4EA14, record.wrapping_add(0x1C), 4)?;
    if flags & 0x20 != 0 || flags & 8 == 0 {
        return Ok(());
    }
    let state = read(owner, 0x4EA34, record.wrapping_add(0x3A), 1)?;
    if state == 3 {
        return Ok(());
    }
    if flags & 0x10 != 0 {
        store(
            owner,
            0x4EA50,
            record.wrapping_add(0x1C),
            4,
            flags & !0x10,
            observe,
        )?;
        return sample_start_4e06c(owner, driver, command, observe);
    }
    if state == 2 {
        let mut count = read(owner, 0x4EA70, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < count {
            let context = read(owner, 0x4EA84, driver.wrapping_add(8), 4)?;
            let voice = read(
                owner,
                0x4EA88,
                record
                    .wrapping_add(0x10)
                    .wrapping_add(channel.wrapping_mul(4)),
                4,
            )?;
            required_call(
                owner,
                0x4EA8C,
                Call::StopVoice4DC04 { context, voice },
                observe,
            )?;
            count = read(owner, 0x4EA94, record.wrapping_add(0x3E), 1)?;
            channel = channel.wrapping_add(1);
        }
    }
    let context = read(owner, 0x4EAA8, driver.wrapping_add(8), 4)?;
    required_call(
        owner,
        0x4EAAC,
        Call::RecycleRecord4DB1C { context, record },
        observe,
    )?;
    let flags = read(owner, 0x4EAB4, record.wrapping_add(0x1C), 4)?;
    store(owner, 0x4EAB8, record.wrapping_add(0x3A), 1, 0, observe)?;
    store(
        owner,
        0x4EAC0,
        record.wrapping_add(0x1C),
        4,
        flags | 0x10,
        observe,
    )
}
