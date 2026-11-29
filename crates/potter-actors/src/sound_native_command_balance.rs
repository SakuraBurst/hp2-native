//! Stateless raw native balance command handler for both sound modes.
//!
//! The caller supplies the actual driver and current-command addresses. Every record, descriptor,
//! context and voice pointer is resolved by the actual owner at its source load. This module owns
//! no semantic sound mirror, clock, duration or hardware state.

use crate::sound_command_storage::Store;
use crate::sound_native_command_mix::{Error, GLOBAL_CONTEXT, WholeOwner, set_volume_4dc5c};

/// Executes shared command-10 handler `4E5AC(driver, command)` over the actual owner.
pub fn command10_4e5ac<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4E5C4, command.wrapping_add(0x0C), 4)?;
    let balance = read(owner, 0x4E5C8, command.wrapping_add(0x04), 4)?;
    store(
        owner,
        0x4E5D0,
        record.wrapping_add(0x30),
        4,
        balance,
        observe,
    )?;
    let right_balance = read(owner, 0x4E5D4, command.wrapping_add(0x08), 4)?;
    let state = read(owner, 0x4E5D8, record.wrapping_add(0x3A), 1)?;
    store(
        owner,
        0x4E5E4,
        record.wrapping_add(0x34),
        4,
        right_balance,
        observe,
    )?;
    if state == 0 {
        return Ok(());
    }
    if read(owner, 0x4E5E8, record.wrapping_add(0x3E), 1)? == 0 {
        return finish(owner, record, observe);
    }

    let mut index = 0u32;
    let mut current = record;
    loop {
        let selector = read(owner, 0x4E5FC, record.wrapping_add(0x3B), 1)?;
        let scale = read(owner, 0x4E600, driver.wrapping_add(0x5C), 4)?;
        let driver_product = signed_mult_low(scale, selector);
        let mode = read(owner, 0x4E610, driver.wrapping_add(0x4C), 4)?;
        let mut base = driver_product >> 7;
        let mut descriptor_loop = false;

        if mode == 0 {
            let descriptor = read(owner, 0x4E620, record.wrapping_add(0x44), 4)?;
            let descriptor_volume = read(owner, 0x4E628, descriptor.wrapping_add(6), 2)?;
            let descriptor_product = signed_mult_low(sign_extend_half(descriptor_volume), base);
            let descriptor_flags = read(owner, 0x4E634, descriptor.wrapping_add(8), 2)?;
            let context = read(owner, 0x4E638, GLOBAL_CONTEXT, 4)?;
            descriptor_loop = descriptor_flags & 8 != 0;
            let context_flags = read(owner, 0x4E640, context.wrapping_add(0x90), 4)?;
            base = arithmetic_shift(descriptor_product, 7);
            if context_flags & 4 != 0 && !descriptor_loop {
                base = arithmetic_shift(descriptor_product, 8);
            }
        }

        if !descriptor_loop {
            let context = read(owner, 0x4E66C, GLOBAL_CONTEXT, 4)?;
            let scale = read(owner, 0x4E674, context.wrapping_add(0xC0), 4)?;
            base = arithmetic_shift(signed_mult_low(base, scale), 12);
        }

        let volume_left = read(owner, 0x4E688, record.wrapping_add(0x28), 4)?;
        let left_base = arithmetic_shift(signed_mult_low(base, volume_left), 7);
        let balance_left = read(owner, 0x4E698, record.wrapping_add(0x30), 4)?;
        let mut left = signed_mult_low(balance_left, left_base) as u16;
        let volume_right = read(owner, 0x4E6A8, record.wrapping_add(0x2C), 4)?;
        let right_base = arithmetic_shift(signed_mult_low(base, volume_right), 7);
        let balance_right = read(owner, 0x4E6BC, record.wrapping_add(0x34), 4)?;
        let mut right = signed_mult_low(balance_right, right_base) as u16;

        let context = read(owner, 0x4E6C8, GLOBAL_CONTEXT, 4)?;
        if read(owner, 0x4E6D4, context.wrapping_add(0xA4), 4)? != 2 {
            left = halfword_abs(left);
            right = halfword_abs(right);
        }

        if read(owner, 0x4E710, context.wrapping_add(0xBC), 4)? == 0
            && read(owner, 0x4E720, record.wrapping_add(0x1C), 4)? & 0x40 != 0
        {
            let voice = read(owner, 0x4E734, current.wrapping_add(0x10), 4)?;
            let mut cached_left = 0u32;
            let mut cached_right = 0u32;
            if voice != 0 {
                cached_left = read(owner, 0x4E744, voice.wrapping_add(0x1C), 2)?;
                let current_voice = read(owner, 0x4E748, current.wrapping_add(0x10), 4)?;
                if current_voice != 0 {
                    cached_right = read(owner, 0x4E758, current_voice.wrapping_add(0x1E), 2)?;
                }
            }
            left = smooth_halfword(left, cached_left as u16);
            right = smooth_halfword(right, cached_right as u16);
        }

        let channels = read(owner, 0x4E7E4, record.wrapping_add(0x3E), 1)?;
        if channels >= 2 {
            if index == 0 {
                right = 0;
            } else {
                left = 0;
            }
        }
        let voice = read(owner, 0x4E80C, current.wrapping_add(0x10), 4)?;
        current = current.wrapping_add(4);
        set_volume_4dc5c(owner, voice, left, right, observe)?;
        let channels = read(owner, 0x4E81C, record.wrapping_add(0x3E), 1)?;
        index = index.wrapping_add(1);
        if index >= channels {
            return finish(owner, record, observe);
        }
    }
}

fn finish<O: WholeOwner>(
    owner: &mut O,
    record: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let flags = read(owner, 0x4E830, record.wrapping_add(0x1C), 4)?;
    store(
        owner,
        0x4E83C,
        record.wrapping_add(0x1C),
        4,
        flags | 0x40,
        observe,
    )
}

fn smooth_halfword(target: u16, cached: u16) -> u16 {
    let target = i32::from(target as i16);
    let cached = i32::from(cached as i16);
    if target < cached {
        if target + 0x100 < cached {
            return (cached - 0x100) as u16;
        }
    } else if cached < target && cached < target - 0x100 {
        return (cached + 0x100) as u16;
    }
    target as u16
}

fn signed_mult_low(left: u32, right: u32) -> u32 {
    (left as i32).wrapping_mul(right as i32) as u32
}

fn arithmetic_shift(value: u32, bits: u32) -> u32 {
    ((value as i32) >> bits) as u32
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
