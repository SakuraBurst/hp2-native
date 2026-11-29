//! Stateless raw native pitch and volume command handlers for both sound modes.
//!
//! The caller supplies the actual driver and current-command addresses. Record, descriptor,
//! context and voice pointers are resolved by the one actual owner at each source load. This
//! module owns no semantic sound mirror, clock, duration or hardware state. Both channel loops
//! are bounded by the byte channel count and reread that count after every voice leaf.

use std::fmt;

use crate::sound_command_storage::Store;

/// Original global cell loaded by the `gp+0xFFC` instructions.
pub const GLOBAL_CONTEXT: u32 = 0x0007_D914;
/// Immutable mode-0 handler table selected at `4F248`.
pub const MODE0_HANDLER_TABLE: u32 = 0x0007_08C8;
/// Immutable mode-1 handler table selected at `4FE04`.
pub const MODE1_HANDLER_TABLE: u32 = 0x0007_090C;

/// Immutable mode-0 words at `708C8`, indexed directly by the command opcode.
pub const MODE0_HANDLERS: [u32; 17] = [
    0x4DE54, 0x4DE7C, 0x4E06C, 0x4DF84, 0x4E2E0, 0x4F224, 0x4E85C, 0x4E928, 0x4E354, 0x4E3F8,
    0x4E5AC, 0x4F224, 0x4E9F4, 0x4F078, 0x4EDF0, 0x4F148, 0x4EEB8,
];
/// Immutable mode-1 words at `7090C`, indexed directly by the command opcode.
pub const MODE1_HANDLERS: [u32; 11] = [
    0x4FAA4, 0x4DE7C, 0x4F490, 0x4F2AC, 0x4F8C0, 0x4F308, 0x4E85C, 0x4E928, 0x4E354, 0x4E3F8,
    0x4E5AC,
];

/// Original dispatcher whose immutable table supplies the handler word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Table `708C8`, selected by `4F22C`.
    Mode0,
    /// Table `7090C`, selected by `4FDE8`.
    Mode1,
}

/// Returns the immutable source-table word at `table + opcode*4`.
pub fn dispatch_word(mode: Mode, opcode: u16) -> Option<u32> {
    let words = match mode {
        Mode::Mode0 => MODE0_HANDLERS.as_slice(),
        Mode::Mode1 => MODE1_HANDLERS.as_slice(),
    };
    words.get(usize::from(opcode)).copied()
}

/// Short-borrow raw access to the actual context, command, record, descriptor and voice owners.
pub trait WholeOwner {
    /// Owner access failure.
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
}

/// First typed access failure; all earlier completed stores remain in place.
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
                "native command mix access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes shared command-8 handler `4E354(driver, command)` over the actual owner.
pub fn command8_4e354<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let _ = driver;
    let record = read(owner, 0x4E368, command.wrapping_add(0x0C), 4)?;
    let value = read(owner, 0x4E36C, command.wrapping_add(0x04), 4)?;
    let flags = read(owner, 0x4E370, record.wrapping_add(0x1C), 4)?;
    store(owner, 0x4E380, record.wrapping_add(0x24), 4, value, observe)?;
    if flags & 2 != 0 {
        return Ok(());
    }
    if read(owner, 0x4E384, record.wrapping_add(0x3A), 1)? == 0 {
        return Ok(());
    }
    if read(owner, 0x4E394, record.wrapping_add(0x3E), 1)? == 0 {
        return Ok(());
    }

    let mut index = 0u32;
    loop {
        let rate = read(owner, 0x4E3A8, record.wrapping_add(0x24), 4)?;
        let pitch = read(owner, 0x4E3AC, record.wrapping_add(0x20), 4)?;
        let voice = read(
            owner,
            0x4E3B8,
            record
                .wrapping_add(0x10)
                .wrapping_add(index.wrapping_mul(4)),
            4,
        )?;
        let source = signed_mult_low(rate, pitch) >> 12;
        set_pitch_4dcb4(owner, voice, source, observe)?;
        let channels = read(owner, 0x4E3CC, record.wrapping_add(0x3E), 1)?;
        index = index.wrapping_add(1);
        if index >= channels {
            return Ok(());
        }
    }
}

/// Executes raw pitch leaf `4DCB4(voice, source)`; a null voice performs no owner access.
pub fn set_pitch_4dcb4<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    source: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let shifted = source.wrapping_shl(12);
    let product = u64::from(shifted) * u64::from(0xBE37_C63Bu32);
    let converted = ((product >> 32) as u32) >> 15;
    let previous = read(owner, 0x4DCC8, voice.wrapping_add(0x28), 2)?;
    let signed_converted = (converted.wrapping_shl(16) as i32 >> 16) as u32;
    if previous == signed_converted {
        return Ok(());
    }
    let flags = read(owner, 0x4DCE4, voice.wrapping_add(0x18), 4)?;
    store(
        owner,
        0x4DCE8,
        voice.wrapping_add(0x28),
        2,
        converted,
        observe,
    )?;
    store(
        owner,
        0x4DCF0,
        voice.wrapping_add(0x18),
        4,
        flags | 0x10,
        observe,
    )
}

/// Executes shared command-9 handler `4E3F8(driver, command)` over the actual owner.
pub fn command9_4e3f8<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E40C, command.wrapping_add(0x0C), 4)?;
    let selector = read(owner, 0x4E410, command.wrapping_add(0x04), 1)?;
    let state = read(owner, 0x4E414, record.wrapping_add(0x3A), 1)?;
    store(
        owner,
        0x4E420,
        record.wrapping_add(0x3B),
        1,
        selector,
        observe,
    )?;
    if state == 0 {
        return Ok(());
    }
    if read(owner, 0x4E424, record.wrapping_add(0x3E), 1)? == 0 {
        return Ok(());
    }

    let mut index = 0u32;
    loop {
        let selector = read(owner, 0x4E434, record.wrapping_add(0x3B), 1)?;
        let scale = read(owner, 0x4E438, driver.wrapping_add(0x5C), 4)?;
        let driver_product = signed_mult_low(scale, selector);
        let mode = read(owner, 0x4E448, driver.wrapping_add(0x4C), 4)?;
        let mut base = driver_product >> 7;
        let mut descriptor_loop = false;

        if mode == 0 {
            let descriptor = read(owner, 0x4E458, record.wrapping_add(0x44), 4)?;
            let descriptor_volume = read(owner, 0x4E460, descriptor.wrapping_add(6), 2)?;
            let descriptor_product = signed_mult_low(sign_extend_half(descriptor_volume), base);
            let descriptor_flags = read(owner, 0x4E46C, descriptor.wrapping_add(8), 2)?;
            let context = read(owner, 0x4E470, GLOBAL_CONTEXT, 4)?;
            descriptor_loop = descriptor_flags & 8 != 0;
            let context_flags = read(owner, 0x4E478, context.wrapping_add(0x90), 4)?;
            base = arithmetic_shift(descriptor_product, 7);
            if context_flags & 4 != 0 && !descriptor_loop {
                base = arithmetic_shift(descriptor_product, 8);
            }
        }

        if !descriptor_loop {
            let context = read(owner, 0x4E4A4, GLOBAL_CONTEXT, 4)?;
            let scale = read(owner, 0x4E4AC, context.wrapping_add(0xC0), 4)?;
            base = arithmetic_shift(signed_mult_low(base, scale), 12);
        }

        let volume_left = read(owner, 0x4E4C0, record.wrapping_add(0x28), 4)?;
        let left_base = arithmetic_shift(signed_mult_low(base, volume_left), 7);
        let balance_left = read(owner, 0x4E4D0, record.wrapping_add(0x30), 4)?;
        let mut left = signed_mult_low(balance_left, left_base) as u16;
        let volume_right = read(owner, 0x4E4E0, record.wrapping_add(0x2C), 4)?;
        let right_base = arithmetic_shift(signed_mult_low(base, volume_right), 7);
        let balance_right = read(owner, 0x4E4F4, record.wrapping_add(0x34), 4)?;
        let mut right = signed_mult_low(balance_right, right_base) as u16;

        let context = read(owner, 0x4E500, GLOBAL_CONTEXT, 4)?;
        if read(owner, 0x4E50C, context.wrapping_add(0xA4), 4)? != 2 {
            left = halfword_abs(left);
            right = halfword_abs(right);
        }
        let channels = read(owner, 0x4E548, record.wrapping_add(0x3E), 1)?;
        if channels >= 2 {
            if index == 0 {
                right = 0;
            } else {
                left = 0;
            }
        }
        let voice = read(
            owner,
            0x4E574,
            record
                .wrapping_add(0x10)
                .wrapping_add(index.wrapping_mul(4)),
            4,
        )?;
        set_volume_4dc5c(owner, voice, left, right, observe)?;
        let channels = read(owner, 0x4E580, record.wrapping_add(0x3E), 1)?;
        index = index.wrapping_add(1);
        if index >= channels {
            return Ok(());
        }
    }
}

/// Executes raw volume leaf `4DC5C(voice, &left_right)`; a null voice performs no owner access.
pub fn set_volume_4dc5c<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    left: u16,
    right: u16,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    if voice == 0 {
        return Ok(());
    }
    let previous_left = read(owner, 0x4DC64, voice.wrapping_add(0x1C), 2)?;
    if previous_left as u16 != left {
        let flags = read(owner, 0x4DC78, voice.wrapping_add(0x18), 4)?;
        store(
            owner,
            0x4DC7C,
            voice.wrapping_add(0x1C),
            2,
            u32::from(left),
            observe,
        )?;
        store(
            owner,
            0x4DC84,
            voice.wrapping_add(0x18),
            4,
            flags | 1,
            observe,
        )?;
    }
    let previous_right = read(owner, 0x4DC88, voice.wrapping_add(0x1E), 2)?;
    if previous_right as u16 != right {
        let flags = read(owner, 0x4DC9C, voice.wrapping_add(0x18), 4)?;
        store(
            owner,
            0x4DCA0,
            voice.wrapping_add(0x1E),
            2,
            u32::from(right),
            observe,
        )?;
        store(
            owner,
            0x4DCA8,
            voice.wrapping_add(0x18),
            4,
            flags | 2,
            observe,
        )?;
    }
    Ok(())
}

fn signed_mult_low(left: u32, right: u32) -> u32 {
    (left as i32).wrapping_mul(right as i32) as u32
}

fn arithmetic_shift(value: u32, bits: u32) -> u32 {
    ((value as i32) >> bits) as u32
}

/// Executes command 6, `4E85C`: zero reached voice pitches and then set the record pause bit.
/// The mode-0 descriptor-loop gate returns without changing the record bit.
pub fn command6_4e85c<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E870, command.wrapping_add(0xC), 4)?;
    if read(owner, 0x4E878, record.wrapping_add(0x1C), 4)? & 2 != 0 {
        return Ok(());
    }
    if read(owner, 0x4E88C, record.wrapping_add(0x3A), 1)? != 0 {
        if read(owner, 0x4E89C, driver.wrapping_add(0x4C), 4)? == 0 {
            let descriptor = read(owner, 0x4E8AC, record.wrapping_add(0x44), 4)?;
            if read(owner, 0x4E8B4, descriptor.wrapping_add(8), 2)? & 8 != 0 {
                return Ok(());
            }
        }
        let mut count = read(owner, 0x4E8C8, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < count {
            let voice = read(
                owner,
                0x4E8DC,
                record
                    .wrapping_add(0x10)
                    .wrapping_add(channel.wrapping_mul(4)),
                4,
            )?;
            set_pitch_4dcb4(owner, voice, 0, observe)?;
            count = read(owner, 0x4E8EC, record.wrapping_add(0x3E), 1)?;
            channel = channel.wrapping_add(1);
        }
    }
    let flags = read(owner, 0x4E900, record.wrapping_add(0x1C), 4)?;
    store(
        owner,
        0x4E90C,
        record.wrapping_add(0x1C),
        4,
        flags | 2,
        observe,
    )
}

/// Executes command 7, `4E928`: restore each reached voice from the live record rate, then
/// clear the pause bit. A source failure retains earlier voice stores and leaves later effects undone.
pub fn command7_4e928<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E93C, command.wrapping_add(0xC), 4)?;
    if read(owner, 0x4E944, record.wrapping_add(0x1C), 4)? & 2 == 0 {
        return Ok(());
    }
    if read(owner, 0x4E958, record.wrapping_add(0x3A), 1)? != 0 {
        if read(owner, 0x4E968, driver.wrapping_add(0x4C), 4)? == 0 {
            let descriptor = read(owner, 0x4E978, record.wrapping_add(0x44), 4)?;
            if read(owner, 0x4E980, descriptor.wrapping_add(8), 2)? & 8 != 0 {
                return Ok(());
            }
        }
        let mut count = read(owner, 0x4E994, record.wrapping_add(0x3E), 1)?;
        let mut channel = 0u32;
        while channel < count {
            let voice = read(
                owner,
                0x4E9A8,
                record
                    .wrapping_add(0x10)
                    .wrapping_add(channel.wrapping_mul(4)),
                4,
            )?;
            let rate = read(owner, 0x4E9AC, record.wrapping_add(0x24), 4)?;
            set_pitch_4dcb4(owner, voice, rate, observe)?;
            count = read(owner, 0x4E9B8, record.wrapping_add(0x3E), 1)?;
            channel = channel.wrapping_add(1);
        }
    }
    let flags = read(owner, 0x4E9CC, record.wrapping_add(0x1C), 4)?;
    store(
        owner,
        0x4E9D8,
        record.wrapping_add(0x1C),
        4,
        flags & !2,
        observe,
    )
}

fn sign_extend_half(value: u32) -> u32 {
    (value as u16 as i16) as i32 as u32
}

fn halfword_abs(value: u16) -> u16 {
    let signed = i32::from(value as i16);
    if signed < 0 {
        signed.wrapping_neg() as u16
    } else {
        value
    }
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
