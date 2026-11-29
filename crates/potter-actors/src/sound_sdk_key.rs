//! Native key-on/off SDK helper `664EC..666A4`, retaining the actual SDK pending-bit owners.
use crate::sound_sdk_control::Device;

/// Required access to the existing SDK globals and BSS command halfwords.
pub trait Globals {
    /// Actual owner access failure.
    type Error;
    /// Reads an established halfword at the original address and instruction.
    fn half(&self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Reads an established word at the original address and instruction.
    fn word(&self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Completes a source store through the actual owner, preserving width and neighbors.
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error>;
}
/// First failed source access, after retaining the completed prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<S, D> {
    /// Existing SDK owner rejected a read or write.
    State(S),
    /// Actual device read/write failed.
    Device(D),
}
/// Executes `664EC` with the original argument word and low-24 voice mask.
/// Arguments other than zero and one perform no state or device accesses.
pub fn key<S: Globals, D: Device>(
    state: &mut S,
    device: &mut D,
    argument: u32,
    mask: u32,
) -> Result<(), Error<S::Error, D::Error>> {
    if argument > 1 {
        return Ok(());
    }
    let mask = mask & 0xFF_FFFF;
    let high = mask >> 16;
    let on = argument == 1;
    let mode_pc = if on { 0x66510 } else { 0x665D4 };
    let buffered = state.word(mode_pc, 0x75AC8).map_err(Error::State)? & 1 != 0;
    if !buffered {
        if on {
            let previous = state.word(0x665B4, 0x75A68).map_err(Error::State)?;
            device
                .write_half(0x665C4, 0x188, mask as u16)
                .map_err(Error::Device)?;
            device
                .write_half(0x665CC, 0x18A, high as u16)
                .map_err(Error::Device)?;
            state
                .store(0x6669C, 0x75A68, 4, previous | mask)
                .map_err(Error::State)?;
        } else {
            device
                .write_half(0x66680, 0x18C, mask as u16)
                .map_err(Error::Device)?;
            device
                .write_half(0x66684, 0x18E, high as u16)
                .map_err(Error::Device)?;
            let previous = state.word(0x6668C, 0x75A68).map_err(Error::State)?;
            state
                .store(0x6669C, 0x75A68, 4, previous & !mask)
                .map_err(Error::State)?;
        }
        return Ok(());
    }
    let (low_pc, high_pc, address, dirty_read, dirty_store, mask_read, mask_store) = if on {
        (
            0x6652C, 0x66530, 0x8BFF0, 0x66538, 0x66548, 0x66550, 0x66560,
        )
    } else {
        (
            0x665F0, 0x665F4, 0x8BFF4, 0x665FC, 0x6660C, 0x66614, 0x66624,
        )
    };
    state
        .store(low_pc, address, 2, mask & 0xFFFF)
        .map_err(Error::State)?;
    state
        .store(high_pc, address + 2, 2, high)
        .map_err(Error::State)?;
    let dirty = state.word(dirty_read, 0x75A94).map_err(Error::State)?;
    state
        .store(dirty_store, 0x75A94, 4, dirty | 1)
        .map_err(Error::State)?;
    let previous = state.word(mask_read, 0x75A90).map_err(Error::State)?;
    state
        .store(
            mask_store,
            0x75A90,
            4,
            if on {
                previous | mask
            } else {
                previous & !mask
            },
        )
        .map_err(Error::State)?;
    let (address, low_read, low_again, low_store, high_read, high_again, high_store) = if on {
        (
            0x8BFF4, 0x66564, 0x66578, 0x66584, 0x66588, 0x6659C, 0x665AC,
        )
    } else {
        (
            0x8BFF0, 0x66628, 0x6663C, 0x66648, 0x6664C, 0x66660, 0x66670,
        )
    };
    if u32::from(state.half(low_read, address).map_err(Error::State)?) & mask != 0 {
        let previous = state.half(low_again, address).map_err(Error::State)?;
        state
            .store(low_store, address, 2, u32::from(previous) & !mask)
            .map_err(Error::State)?;
    }
    if u32::from(state.half(high_read, address + 2).map_err(Error::State)?) & high != 0 {
        let previous = state.half(high_again, address + 2).map_err(Error::State)?;
        state
            .store(high_store, address + 2, 2, u32::from(previous) & !high)
            .map_err(Error::State)?;
    }
    Ok(())
}

/// Executes reached `6678C(8, mask)` through the source mask helper.
pub fn replace_reverb_mask_6678c<S: Globals, D: Device>(
    state: &mut S,
    device: &mut D,
    mask: u32,
) -> Result<u32, Error<S::Error, D::Error>> {
    reverb_mask_6678c(state, device, 8, mask)
}
/// Executes6678C/6F25C for the reverb pairCC/CD, including modes0(clear),1(set),8(replace).
/// Other modes retain the source's initial register reads and return the prior24-bit mask.
pub fn reverb_mask_6678c<S: Globals, D: Device>(
    state: &mut S,
    device: &mut D,
    mode: u32,
    mask: u32,
) -> Result<u32, Error<S::Error, D::Error>> {
    let buffered = state.word(0x6F264, 0x75AC8).map_err(Error::State)? & 1 != 0;
    let (high, low) = if buffered {
        (
            state.half(0x6F290, 0x8C002).map_err(Error::State)?,
            state.half(0x6F29C, 0x8C000).map_err(Error::State)?,
        )
    } else {
        (
            device.read_half(0x6F290, 0x19A).map_err(Error::Device)?,
            device.read_half(0x6F29C, 0x198).map_err(Error::Device)?,
        )
    };
    let old = u32::from(low) | ((u32::from(high) & 0xFF) << 16);
    if !matches!(mode, 0 | 1 | 8) {
        return Ok(old);
    }
    let (mode_pc, low_read, low_write, high_read, high_write, dirty_read, dirty_write) = match mode
    {
        0 => (
            0x6F3A0, 0x6F3C0, 0x6F3D4, 0x6F3E0, 0x6F3F4, 0x6F3FC, 0x6F40C,
        ),
        1 => (
            0x6F2E4, 0x6F308, 0x6F314, 0x6F31C, 0x6F330, 0x6F338, 0x6F348,
        ),
        _ => (0x6F474, 0, 0x6F49C, 0, 0x6F4A8, 0x6F4B8, 0x6F4C8),
    };
    let buffered = state.word(mode_pc, 0x75AC8).map_err(Error::State)? & 1 != 0;
    let combine = |old: u16, bits: u16| match mode {
        0 => old & !bits,
        1 => old | bits,
        _ => bits,
    };
    if buffered {
        let low = if mode == 8 {
            0
        } else {
            state.half(low_read, 0x8C000).map_err(Error::State)?
        };
        state
            .store(low_write, 0x8C000, 2, u32::from(combine(low, mask as u16)))
            .map_err(Error::State)?;
        let high = if mode == 8 {
            0
        } else {
            state.half(high_read, 0x8C002).map_err(Error::State)?
        };
        state
            .store(
                high_write,
                0x8C002,
                2,
                u32::from(combine(high, ((mask >> 16) & 0xFF) as u16)),
            )
            .map_err(Error::State)?;
        let dirty = state.word(dirty_read, 0x75A94).map_err(Error::State)?;
        state
            .store(dirty_write, 0x75A94, 4, dirty | 8)
            .map_err(Error::State)?;
    } else {
        let (low_read, low_write, high_read, high_write) = match mode {
            0 => (0x6F428, 0x6F43C, 0x6F448, 0x6F454),
            1 => (0x6F364, 0x6F370, 0x6F378, 0x6F384),
            _ => (0, 0x6F4EC, 0, 0x6F4F8),
        };
        let low = if mode == 8 {
            0
        } else {
            device.read_half(low_read, 0x198).map_err(Error::Device)?
        };
        device
            .write_half(low_write, 0x198, combine(low, mask as u16))
            .map_err(Error::Device)?;
        let high = if mode == 8 {
            0
        } else {
            device.read_half(high_read, 0x19A).map_err(Error::Device)?
        };
        device
            .write_half(
                high_write,
                0x19A,
                combine(high, ((mask >> 16) & 0xFF) as u16),
            )
            .map_err(Error::Device)?;
    }
    Ok(match mode {
        0 => old & !(mask & 0xFFFFFF),
        1 => old | (mask & 0xFFFFFF),
        _ => mask & 0xFFFFFF,
    })
}
