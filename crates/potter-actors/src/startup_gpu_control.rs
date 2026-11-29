//! Reached SDK clear-OT `5EA00` and display-environment `5EC38` operations.
//!
//! Scalar source accesses stay on one [`GenericOwner`]. DMA6, diagnostics and GP1 writes are
//! explicit typed calls; this component neither emulates the SDK nor fabricates hardware waits.

use crate::ActorError;

const DISPATCH_POINTER: u32 = 0x0007_4A78;
const ERROR_CALLBACK: u32 = 0x0007_4A7C;
const STATUS: u32 = 0x0007_4A82;
const REVERSE: u32 = 0x0007_4A83;
const CACHE: u32 = 0x0007_4AEC;
const VIDEO_MODE: u32 = 0x0007_5614;
const RANGE_TABLE: u32 = 0x0007_4B54;
const MULTIPLIER_TABLE: u32 = 0x0007_4B7C;
const GP1_ADDRESS_POINTER: u32 = 0x0007_4B88;
const CLEAR_OT_TARGET: u32 = 0x0005_F890;
const GP1_TARGET: u32 = 0x0006_005C;
const REPORT_TARGET: u32 = 0x0006_0D9C;
const GP1_ADDRESS: u32 = 0x1F80_1814;
const TERMINATOR_END: u32 = 0x0007_4B2C;
const TERMINATOR_PACKET: u32 = 0x0007_4B40;
const ENV_BYTES: u32 = 20;

/// Required non-scalar operations, with their exact source and hardware identities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Reached `60D9C(format, display)` diagnostic callback.
    Report60D9C {
        /// Indirect-call instruction in `5EA00` or `5EC38`.
        pc: u32,
        /// Source format-string argument.
        format: u32,
        /// Source display or ordering-table argument.
        display: u32,
        /// Clear-OT's source `a2` length; display diagnostics do not consume an `a2` argument.
        length: Option<u32>,
    },
    /// Complete reached `5F890(ot, length)` DMA6 transfer and synchronization.
    ///
    /// An implementation must perform the bounded linked-list DMA semantics and its real wait.
    /// Returning success without those effects is not a valid implementation.
    ClearOtDma5F890 {
        /// Indirect-call instruction `5EA5C`.
        pc: u32,
        /// Ordering-table address from `5EA00(a0)`.
        ot: u32,
        /// Entry count from `5EA00(a1)`.
        length: u32,
    },
    /// Actual GP1 store in the JR delay slot of `6005C`.
    Gp1 {
        /// Indirect-call instruction in `5EC38`.
        pc: u32,
        /// Hardware store instruction `6006C`.
        writer_pc: u32,
        /// Address loaded through `74B88`, normally `1F801814`.
        address: u32,
        /// Raw GP1 command word.
        command: u32,
    },
}

impl Call {
    /// Source call instruction associated with this operation.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Report60D9C { pc, .. }
            | Self::ClearOtDma5F890 { pc, .. }
            | Self::Gp1 { pc, .. } => pc,
        }
    }
}

/// Actual scalar owner and required nested GPU/SDK services.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one typed operation on the same actual machine owners.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

fn unsupported<T>(what: String) -> Result<T, ActorError> {
    Err(ActorError::Unsupported { what, site: None })
}

fn report(
    owner: &mut impl GenericOwner,
    status_pc: u32,
    callback_pc: u32,
    call_pc: u32,
    format: u32,
    display: u32,
    length: Option<u32>,
) -> Result<(), ActorError> {
    if owner.read8(status_pc, STATUS)? < 2 {
        return Ok(());
    }
    let target = owner.read32(callback_pc, ERROR_CALLBACK)?;
    if target != REPORT_TARGET {
        return unsupported(format!(
            "startup GPU report target {target:#x} at {callback_pc:#x}, expected {REPORT_TARGET:#x}"
        ));
    }
    owner.call(Call::Report60D9C {
        pc: call_pc,
        format,
        display,
        length,
    })
}

fn gp1(
    owner: &mut impl GenericOwner,
    table_pc: u32,
    target_pc: u32,
    call_pc: u32,
    command: u32,
) -> Result<(), ActorError> {
    let table = owner.read32(table_pc, DISPATCH_POINTER)?;
    let target = owner.read32(target_pc, table.wrapping_add(0x10))?;
    if target != GP1_TARGET {
        return unsupported(format!(
            "startup GPU table target {target:#x} at {target_pc:#x}, expected {GP1_TARGET:#x}"
        ));
    }
    let address = owner.read32(0x0006_0060, GP1_ADDRESS_POINTER)?;
    if address != GP1_ADDRESS {
        return unsupported(format!(
            "startup GP1 address {address:#x} at 0x60060, expected {GP1_ADDRESS:#x}"
        ));
    }
    owner.call(Call::Gp1 {
        pc: call_pc,
        writer_pc: 0x0006_006C,
        address,
        command,
    })
}

fn signed_half(owner: &mut impl GenericOwner, pc: u32, address: u32) -> Result<i32, ActorError> {
    owner
        .read16(pc, address)
        .map(|value| i32::from(value as i16))
}

fn clamp_source(value: i32, minimum: i32, limit: i32) -> i32 {
    if value < minimum {
        minimum
    } else if value < limit {
        value
    } else {
        limit.wrapping_sub(1)
    }
}

/// Executes complete `5EA00(ot, length)` and its two terminator stores.
///
/// The dispatch pointer is `74A78`; only initialized table target `5F890` is supported. A foreign
/// target is rejected before any indirect call. Terminator writes occur only after the real DMA
/// boundary returns, in source order `74B40` then `[ot]`.
pub fn execute_clear_ot_5ea00(
    owner: &mut impl GenericOwner,
    ot: u32,
    length: u32,
) -> Result<(), ActorError> {
    report(
        owner,
        0x0005_EA04,
        0x0005_EA38,
        0x0005_EA40,
        0x0007_BD50,
        ot,
        Some(length),
    )?;
    let table = owner.read32(0x0005_EA4C, DISPATCH_POINTER)?;
    let target = owner.read32(0x0005_EA54, table.wrapping_add(0x2C))?;
    if target != CLEAR_OT_TARGET {
        return unsupported(format!(
            "startup clear-OT table target {target:#x} at 0x5ea54, expected {CLEAR_OT_TARGET:#x}"
        ));
    }
    owner.call(Call::ClearOtDma5F890 {
        pc: 0x0005_EA5C,
        ot,
        length,
    })?;
    owner.write(
        0x0005_EA8C,
        TERMINATOR_PACKET,
        4,
        0x0400_0000 | (TERMINATOR_END & 0x00FF_FFFF),
    )?;
    owner.write(0x0005_EA94, ot, 4, TERMINATOR_PACKET & 0x00FF_FFFF)
}

fn copy_cache(owner: &mut impl GenericOwner, display: u32) -> Result<(), ActorError> {
    for offset in 0..ENV_BYTES {
        let value = owner.read8(0x0006_596C, display.wrapping_add(offset))?;
        owner.write(0x0006_5978, CACHE.wrapping_add(offset), 1, u32::from(value))?;
    }
    Ok(())
}

/// Executes complete `5EC38(display)` including source cache gates and all reached GP1 commands.
///
/// Mode/range calculations preserve signed halfwords, wrapping 32-bit multiplication/addition and
/// the original clamps. Each dispatch target is reloaded and checked; arbitrary indirect calls are
/// never made. The final `6595C` copy performs twenty source-ordered byte loads and stores.
pub fn execute_display_env_5ec38(
    owner: &mut impl GenericOwner,
    display: u32,
) -> Result<(), ActorError> {
    report(
        owner,
        0x0005_EC58,
        0x0005_EC78,
        0x0005_EC80,
        0x0007_BDB0,
        display,
        None,
    )?;

    let y = owner.read16(0x0005_EC8C, display.wrapping_add(2))?;
    let x = owner.read16(0x0005_EC90, display)?;
    let origin = 0x0500_0000 | (u32::from(y) & 0x3FF).wrapping_shl(10) | (u32::from(x) & 0x3FF);
    gp1(owner, 0x0005_EC98, 0x0005_ECAC, 0x0005_ECB4, origin)?;

    let mode_cached = owner.read32(0x0005_ECBC, CACHE.wrapping_add(0x10))?
        == owner.read32(0x0005_ECC0, display.wrapping_add(0x10))?
        && signed_half(owner, 0x0005_ECD0, CACHE)? == signed_half(owner, 0x0005_ECD4, display)?
        && signed_half(owner, 0x0005_ECE8, CACHE.wrapping_add(2))?
            == signed_half(owner, 0x0005_ECEC, display.wrapping_add(2))?
        && signed_half(owner, 0x0005_ED00, CACHE.wrapping_add(4))?
            == signed_half(owner, 0x0005_ED04, display.wrapping_add(4))?
        && signed_half(owner, 0x0005_ED18, CACHE.wrapping_add(6))?
            == signed_half(owner, 0x0005_ED1C, display.wrapping_add(6))?;

    if !mode_cached {
        let video = owner.read32(0x0006_7A0C, VIDEO_MODE)? as u8;
        owner.write(0x0005_ED38, display.wrapping_add(0x12), 1, u32::from(video))?;
        let mut mode = 0x0800_0000u32;
        if video == 1 {
            mode |= 0x08;
        }
        if owner.read8(0x0005_ED50, display.wrapping_add(0x11))? != 0 {
            mode |= 0x10;
        }
        if owner.read8(0x0005_ED64, display.wrapping_add(0x10))? != 0 {
            mode |= 0x20;
        }
        if owner.read8(0x0005_ED7C, REVERSE)? != 0 {
            mode |= 0x80;
        }
        let width = signed_half(owner, 0x0005_ED90, display.wrapping_add(4))?;
        if width >= 281 {
            if width < 353 {
                mode |= 0x01;
            } else if width < 401 {
                mode |= 0x40;
            } else if width < 561 {
                mode |= 0x02;
            } else {
                mode |= 0x03;
            }
        }
        let video_for_height = owner.read8(0x0005_EDD8, display.wrapping_add(0x12))?;
        let height = signed_half(owner, 0x0005_EDDC, display.wrapping_add(6))?;
        let height_limit = if video_for_height == 0 { 257 } else { 289 };
        if height >= height_limit {
            mode |= 0x24;
        }
        gp1(owner, 0x0005_EDFC, 0x0005_EE04, 0x0005_EE0C, mode)?;
        owner.write(0x0005_EE18, display.wrapping_add(0x12), 1, 8)?;
    }

    let ranges_cached = signed_half(owner, 0x0005_EE24, CACHE.wrapping_add(8))?
        == signed_half(owner, 0x0005_EE28, display.wrapping_add(8))?
        && signed_half(owner, 0x0005_EE3C, CACHE.wrapping_add(10))?
            == signed_half(owner, 0x0005_EE40, display.wrapping_add(10))?
        && signed_half(owner, 0x0005_EE54, CACHE.wrapping_add(12))?
            == signed_half(owner, 0x0005_EE58, display.wrapping_add(12))?
        && signed_half(owner, 0x0005_EE6C, CACHE.wrapping_add(14))?
            == signed_half(owner, 0x0005_EE70, display.wrapping_add(14))?;
    if ranges_cached && owner.read8(0x0005_EE84, display.wrapping_add(0x12))? != 8 {
        return copy_cache(owner, display);
    }

    let video = owner.read32(0x0006_7A0C, VIDEO_MODE)? as u8;
    owner.write(0x0005_EE9C, display.wrapping_add(0x12), 1, u32::from(video))?;
    let screen_y = signed_half(owner, 0x0005_EEA4, display.wrapping_add(10))?;
    let mut vertical_start = screen_y.wrapping_add(if video == 0 { 16 } else { 19 });
    let screen_height = signed_half(owner, 0x0005_EEB4, display.wrapping_add(14))?;
    let mut vertical_end = vertical_start.wrapping_add(if screen_height == 0 {
        240
    } else {
        screen_height
    });

    let width = signed_half(owner, 0x0005_EEC8, display.wrapping_add(4))?;
    let category = if width < 281 {
        0u32
    } else if width < 353 {
        1
    } else if width < 401 {
        2
    } else if width < 561 {
        3
    } else {
        4
    };
    let screen_x = signed_half(owner, 0x0005_EF04, display.wrapping_add(8))?;
    let multiplier = i32::from(owner.read8(0x0005_EF10, MULTIPLIER_TABLE.wrapping_add(category))?);
    let video_for_table = owner.read8(0x0005_EF1C, display.wrapping_add(0x12))?;
    let table_offset = u32::from(video_for_table)
        .wrapping_mul(5)
        .wrapping_add(category)
        .wrapping_shl(2);
    let table = RANGE_TABLE.wrapping_add(table_offset);
    let range_start = i32::from(owner.read16(0x0005_EF3C, table)?);
    let range_end = i32::from(owner.read16(0x0005_EF48, table.wrapping_add(2))?);
    let horizontal_start = range_start.wrapping_add(screen_x.wrapping_mul(multiplier));
    let difference = range_end.wrapping_sub(range_start);
    let screen_width = signed_half(owner, 0x0005_EF4C, display.wrapping_add(12))?;
    let adjustment = if screen_width == 0 {
        difference
    } else {
        difference.wrapping_mul(screen_width) >> 8
    };
    let horizontal_end = horizontal_start.wrapping_add(adjustment);

    let (
        start_min,
        start_limit,
        end_limit,
        vertical_start_min,
        vertical_start_limit,
        vertical_end_limit,
        multiplier_pc,
    ) = if owner.read8(0x0005_EF70, display.wrapping_add(0x12))? == 0 {
        (500, 3251, 3291, 16, 258, 259, 0x5F030)
    } else {
        (540, 3221, 3261, 19, 304, 306, 0x5EFA0)
    };
    let horizontal_start = clamp_source(horizontal_start, start_min, start_limit);
    let minimum_multiplier =
        i32::from(owner.read8(multiplier_pc, MULTIPLIER_TABLE.wrapping_add(category))?);
    let horizontal_end = clamp_source(
        horizontal_end,
        horizontal_start.wrapping_add(minimum_multiplier.wrapping_mul(4)),
        end_limit,
    );
    vertical_start = clamp_source(vertical_start, vertical_start_min, vertical_start_limit);
    vertical_end = clamp_source(
        vertical_end,
        vertical_start.wrapping_add(2),
        vertical_end_limit,
    );

    let horizontal = 0x0600_0000
        | ((horizontal_start as u32) & 0x0FFF)
        | (((horizontal_end as u32) & 0x0FFF).wrapping_shl(12));
    gp1(owner, 0x0005_F0BC, 0x0005_F0C4, 0x0005_F0CC, horizontal)?;
    let vertical = 0x0700_0000
        | ((vertical_start as u32) & 0x03FF)
        | (((vertical_end as u32) & 0x03FF).wrapping_shl(10));
    gp1(owner, 0x0005_F0E8, 0x0005_F0F0, 0x0005_F0F8, vertical)?;
    copy_cache(owner, display)
}
