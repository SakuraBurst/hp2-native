//! Stateless raw native mode-1 command-2 stream start (`4F490..4F6A8`).
//!
//! Every pointer and field is resolved through the integrating actual owner. Required nested
//! calls remain explicit typed boundaries; this component owns no record, stream or voice mirror.

use std::fmt;

use crate::sound_command_storage::Store;

/// Required source calls, including arguments established in delay slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4DA5C(driver+8, record, channel, record[3C])`.
    Allocate4DA5C {
        /// Live driver context.
        context: u32,
        /// Actual sound record.
        record: u32,
        /// Unsigned channel index.
        channel: u32,
        /// Live allocation selector byte.
        selector: Option<u8>,
    },
    /// `4F2AC(driver, command)` after a failed channel allocation.
    Release4F2AC {
        /// Actual driver.
        driver: u32,
        /// Actual current command payload.
        command: u32,
    },
    /// `4F308(driver, command, 5)`; command opcode 5 is stored in its delay slot.
    Command5_4F308 {
        /// Actual driver.
        driver: u32,
        /// Actual current command payload.
        command: u32,
    },
    /// `4E3F8(driver, command)` with the live volume word stored in its delay slot.
    Command9_4E3F8 {
        /// Actual driver.
        driver: u32,
        /// Actual current command payload.
        command: u32,
        /// Live record `+3B` byte, consumed as the command `+4` word.
        volume: u32,
    },
    /// `4E354(driver, command)` with the live pitch word stored in its delay slot.
    Command8_4E354 {
        /// Actual driver.
        driver: u32,
        /// Actual current command payload.
        command: u32,
        /// Live record `+24` word, consumed as the command `+4` word.
        pitch: u32,
    },
    /// `4DD2C(voice, stream[58] + signed_low(channel*stream[50]))`.
    LoopTarget4DD2C {
        /// Live channel voice pointer.
        voice: u32,
        /// Wrapping loop-target argument.
        target: u32,
    },
    /// `4DCFC(voice, stream[58] + signed_low(channel*stream[50]))`.
    LoopPoint4DCFC {
        /// Live channel voice pointer retained from this iteration's first load.
        voice: u32,
        /// Wrapping loop-point argument.
        target: u32,
    },
    /// `4DD5C(voice, 1F1F, 1FC8)`.
    Voice4DD5C {
        /// Live channel voice pointer retained for this iteration.
        voice: u32,
    },
    /// `4DDB0(driver[8], voice, record[42])`.
    Voice4DDB0 {
        /// Live driver context.
        context: u32,
        /// Live channel voice pointer retained for this iteration.
        voice: u32,
        /// Zero-extended record `+42` halfword.
        argument: u32,
    },
    /// `4D418(driver+20, command, driver[58])`, with inherited `v0 == 4`.
    Requeue4D418 {
        /// Actual driver queue header.
        queue: u32,
        /// Actual current command payload.
        command: u32,
        /// Live driver minimum delay.
        delay: u32,
        /// Constant 4 established at `4F670`, not the preceding channel LBU.
        entry_v0: u32,
    },
}

/// Short-borrow raw access and typed calls over the one actual sound owner.
pub trait WholeOwner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads known bits at an exact source address and width.
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error>;
    /// Loads record `+3C` for its opaque copy to the same byte at `4DA88`.
    /// Unknown contents remain unknown; ownership/access failures still return an error.
    fn priority_byte(&mut self, pc: u32, record: u32) -> Result<Option<u8>, Self::Error> {
        self.read_bits(pc, record.wrapping_add(0x3C), 1)
            .map(|v| Some(v as u8))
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
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native stream start access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Call { pc, call, source } => {
                write!(f, "native stream start {call:?} at {pc:05X}: {source}")
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes raw mode-1 command-2 handler `4F490(driver, command)` over the actual owner.
pub fn stream_start_4f490<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4F4B8, command.wrapping_add(0x0C), 4)?;
    let stream = read(owner, 0x4F4C0, record.wrapping_add(0x18), 4)?;
    let state = read(owner, 0x4F4C4, record.wrapping_add(0x3A), 1)?;
    let descriptor = read(owner, 0x4F4C8, record.wrapping_add(0x44), 4)?;
    if state == 2 {
        return Ok(());
    }

    if state == 0 {
        let mut channels = read(owner, 0x4F4DC, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < channels {
            let context = read(owner, 0x4F4F0, driver.wrapping_add(8), 4)?;
            let selector =
                owner
                    .priority_byte(0x4F4F4, record)
                    .map_err(|source| Error::Access {
                        pc: 0x4F4F4,
                        address: record.wrapping_add(0x3C),
                        width: 1,
                        source,
                    })?;
            let allocated = required_call(
                owner,
                0x4F4F8,
                Call::Allocate4DA5C {
                    context,
                    record,
                    channel,
                    selector,
                },
                observe,
            )?;
            channel = channel.wrapping_add(1);
            if allocated == 0 {
                let _ = required_call(
                    owner,
                    0x4F50C,
                    Call::Release4F2AC { driver, command },
                    observe,
                )?;
                return Ok(());
            }
            channels = read(owner, 0x4F51C, record.wrapping_add(0x3E), 1)?;
        }
    }
    // 4F4D8 executes in BNEZ's delay slot; both continuing paths store one.
    store(owner, 0x4F534, record.wrapping_add(0x3A), 1, 1, observe)?;

    let stream_period = read(owner, 0x4F538, stream.wrapping_add(0x50), 4)?;
    let channels = read(owner, 0x4F53C, record.wrapping_add(0x3E), 1)?;
    let descriptor_period = read(owner, 0x4F540, stream.wrapping_add(0x4C), 4)?;
    for (pc, offset) in [
        (0x4F548, 0x28),
        (0x4F54C, 0x2C),
        (0x4F550, 0x24),
        (0x4F554, 0x38),
        (0x4F558, 0x3C),
        (0x4F55C, 0x40),
        (0x4F560, 0x34),
    ] {
        store(owner, pc, stream.wrapping_add(offset), 4, 0, observe)?;
    }
    store(owner, 0x4F564, stream.wrapping_add(0x48), 4, 4, observe)?;
    store(owner, 0x4F568, stream.wrapping_add(0x60), 4, 0, observe)?;
    store(
        owner,
        0x4F570,
        stream.wrapping_add(0x0C),
        4,
        channels,
        observe,
    )?;
    store(
        owner,
        0x4F574,
        stream.wrapping_add(0x20),
        4,
        descriptor_period,
        observe,
    )?;
    store(
        owner,
        0x4F578,
        stream.wrapping_add(0x30),
        4,
        descriptor_period,
        observe,
    )?;
    let available = read(owner, 0x4F57C, descriptor.wrapping_add(0x0C), 4)?;
    let countdown = if available < stream_period {
        available
    } else {
        stream_period
    };
    let flags = read(owner, 0x4F594, stream.wrapping_add(8), 4)?;
    store(
        owner,
        0x4F59C,
        stream.wrapping_add(0x44),
        4,
        countdown,
        observe,
    )?;
    store(
        owner,
        0x4F5A4,
        stream.wrapping_add(8),
        4,
        flags & 1,
        observe,
    )?;

    store(owner, 0x4F5B0, command, 2, 5, observe)?;
    let _ = required_call(
        owner,
        0x4F5AC,
        Call::Command5_4F308 { driver, command },
        observe,
    )?;
    let volume = read(owner, 0x4F5B8, record.wrapping_add(0x3B), 1)?;
    store(owner, 0x4F5C4, command.wrapping_add(4), 4, volume, observe)?;
    let _ = required_call(
        owner,
        0x4F5C0,
        Call::Command9_4E3F8 {
            driver,
            command,
            volume,
        },
        observe,
    )?;
    let pitch = read(owner, 0x4F5CC, record.wrapping_add(0x24), 4)?;
    store(owner, 0x4F5D8, command.wrapping_add(4), 4, pitch, observe)?;
    let _ = required_call(
        owner,
        0x4F5D4,
        Call::Command8_4E354 {
            driver,
            command,
            pitch,
        },
        observe,
    )?;

    let mut channels = read(owner, 0x4F5DC, record.wrapping_add(0x3E), 1)?;
    let mut channel = 0u32;
    let mut cursor = record;
    while channel < channels {
        let stride = read(owner, 0x4F5F0, stream.wrapping_add(0x50), 4)?;
        let offset = signed_mult_low(channel, stride);
        let voice = read(owner, 0x4F5FC, cursor.wrapping_add(0x10), 4)?;
        let base = read(owner, 0x4F600, stream.wrapping_add(0x58), 4)?;
        let _ = required_call(
            owner,
            0x4F60C,
            Call::LoopTarget4DD2C {
                voice,
                target: base.wrapping_add(offset),
            },
            observe,
        )?;
        let stride = read(owner, 0x4F614, stream.wrapping_add(0x50), 4)?;
        let offset = signed_mult_low(channel, stride);
        cursor = cursor.wrapping_add(4);
        let base = read(owner, 0x4F628, stream.wrapping_add(0x58), 4)?;
        let _ = required_call(
            owner,
            0x4F630,
            Call::LoopPoint4DCFC {
                voice,
                target: base.wrapping_add(offset),
            },
            observe,
        )?;
        let _ = required_call(owner, 0x4F640, Call::Voice4DD5C { voice }, observe)?;
        let context = read(owner, 0x4F648, driver.wrapping_add(8), 4)?;
        let argument = read(owner, 0x4F64C, record.wrapping_add(0x42), 2)?;
        let _ = required_call(
            owner,
            0x4F650,
            Call::Voice4DDB0 {
                context,
                voice,
                argument,
            },
            observe,
        )?;
        channels = read(owner, 0x4F658, record.wrapping_add(0x3E), 1)?;
        channel = channel.wrapping_add(1);
    }

    store(owner, 0x4F674, command, 2, 4, observe)?;
    let delay = read(owner, 0x4F678, driver.wrapping_add(0x58), 4)?;
    let _ = required_call(
        owner,
        0x4F67C,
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

fn signed_mult_low(left: u32, right: u32) -> u32 {
    (left as i32).wrapping_mul(right as i32) as u32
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
