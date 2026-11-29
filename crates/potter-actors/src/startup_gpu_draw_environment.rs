//! Native draw-OT wrapper `5EB78` and draw-packet builder `5F41C`.
//!
//! Scalar accesses and the reached clipping/offset helpers share the A70 environment owner. Queue
//! submission, diagnostics and the final `6595C` copy are typed required services; this component
//! does not emulate a GPU or turn an unported nested call into a successful no-op.

use crate::ActorError;
use crate::startup_gpu_environment::{
    Owner as EnvironmentOwner, execute_5f6ac, execute_5f7dc, execute_5f744,
};

const DISPATCH_POINTER: u32 = 0x0007_4A78;
const ERROR_CALLBACK: u32 = 0x0007_4A7C;
const STATUS: u32 = 0x0007_4A82;
const COPY_DESTINATION: u32 = 0x0007_4A90;
const SCREEN_WIDTH: u32 = 0x0007_4A84;
const SCREEN_HEIGHT: u32 = 0x0007_4A86;
const REPORT_TARGET: u32 = 0x0006_0D9C;
const QUEUE_TARGET: u32 = 0x0006_0154;
const CALLBACK_TARGET: u32 = 0x0006_00B8;

/// Required nested operations with their exact source call sites and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual `60D9C(format, display)` diagnostic callback.
    Report60D9C {
        /// Source indirect call `5EBBC`.
        pc: u32,
        /// Source format-string argument `7BD7C`.
        format: u32,
        /// Original 92-byte display record.
        display: u32,
    },
    /// Complete table-selected `60154(callback, ot, 0x40, 0)` queue submission.
    Queue60154 {
        /// Source indirect call `5EC04`.
        pc: u32,
        /// Callback loaded from dispatch table `+0x18`, exactly `600B8`.
        callback: u32,
        /// Draw packet list at `display+0x1C`.
        ot: u32,
        /// Original signed copy-count argument, exactly `0x40`.
        copy_count: i32,
        /// Original payload argument, exactly zero.
        payload: u32,
    },
    /// Complete `6595C(74A90, display, 0x5C)` byte copy.
    Memcpy6595C {
        /// Source direct call `5EC14`.
        pc: u32,
        /// Destination derived as `74A82+0x0E`.
        destination: u32,
        /// Original display record.
        source: u32,
        /// Original byte count, exactly `0x5C`.
        length: u32,
    },
}

impl Call {
    /// Guest PC of the source nested call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Report60D9C { pc, .. }
            | Self::Queue60154 { pc, .. }
            | Self::Memcpy6595C { pc, .. } => pc,
        }
    }
}

/// Caller-owned scalar storage and typed nested services.
pub trait Owner: EnvironmentOwner {
    /// Executes one required nested operation and returns its actual source `v0`.
    fn service(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn unsupported<T>(what: String) -> Result<T, ActorError> {
    Err(ActorError::Unsupported { what, site: None })
}

/// Executes complete `5EB78(display)` through its return delay slot.
///
/// Status values below two skip diagnostics. The dispatch pointer is read before the packet-link
/// OR/store at `5EBF4`; table `+0x18` must contain `600B8` and table `+8` must contain `60154`.
/// The actual queue and 92-byte copy remain required services. Source `v0` returns `display`.
pub fn execute_5eb78(owner: &mut impl Owner, display: u32) -> Result<u32, ActorError> {
    if owner.read8(0x0005_EB94, STATUS)? >= 2 {
        let target = owner.read32(0x0005_EBB4, ERROR_CALLBACK)?;
        if target != REPORT_TARGET {
            return unsupported(format!(
                "startup draw report target {target:#x} at 0x5ebb4, expected {REPORT_TARGET:#x}"
            ));
        }
        owner.service(Call::Report60D9C {
            pc: 0x0005_EBBC,
            format: 0x0007_BD7C,
            display,
        })?;
    }

    let output = display.wrapping_add(0x1C);
    execute_5f41c(owner, output, display)?;

    let packet = owner.read_masked_word(0x0005_EBE4, output, 0xFF00_0000)?;
    let table = owner.read32(0x0005_EBEC, DISPATCH_POINTER)?;
    owner.write(0x0005_EBF4, output, 4, packet | 0x00FF_FFFF)?;
    let callback = owner.read32(0x0005_EBF8, table.wrapping_add(0x18))?;
    let target = owner.read32(0x0005_EBFC, table.wrapping_add(8))?;
    if callback != CALLBACK_TARGET {
        return unsupported(format!(
            "startup draw queue callback {callback:#x} at 0x5ebf8, expected {CALLBACK_TARGET:#x}"
        ));
    }
    if target != QUEUE_TARGET {
        return unsupported(format!(
            "startup draw queue target {target:#x} at 0x5ebfc, expected {QUEUE_TARGET:#x}"
        ));
    }
    owner.service(Call::Queue60154 {
        pc: 0x0005_EC04,
        callback,
        ot: output,
        copy_count: 0x40,
        payload: 0,
    })?;
    owner.service(Call::Memcpy6595C {
        pc: 0x0005_EC14,
        destination: COPY_DESTINATION,
        source: display,
        length: 0x5C,
    })?;
    Ok(display)
}

fn lower_right(first: u16, size: u16) -> u32 {
    let sum = u32::from(first)
        .wrapping_add(u32::from(size))
        .wrapping_sub(1);
    i32::from(sum as u16 as i16) as u32
}

fn clip_dimension(
    owner: &mut impl EnvironmentOwner,
    value: u16,
    dimension_address: u32,
    signed_pc: u32,
    unsigned_pc: u32,
) -> Result<u16, ActorError> {
    let signed = i32::from(value as i16);
    if signed < 0 {
        return Ok(0);
    }
    let signed_dimension = i32::from(owner.read16(signed_pc, dimension_address)? as i16);
    let above_limit = signed_dimension.wrapping_sub(1) < signed;
    let unsigned_dimension = owner.read16(unsigned_pc, dimension_address)?;
    if above_limit {
        Ok(unsigned_dimension.wrapping_sub(1))
    } else {
        Ok(value)
    }
}

/// Executes pure source helper `5F68C(dfe, dtd, tpage)`.
///
/// The `LUI` and `ANDI` delay slots execute on both branch paths. Thus the base is `E1000000`,
/// plus `0x200` for nonzero `dtd`; the texture bits always include `tpage&0x9FF`, plus `0x400`
/// for nonzero `dfe`.
pub const fn execute_5f68c(dfe: u32, dtd: u32, tpage: u32) -> u32 {
    let base = 0xE100_0000 | if dtd != 0 { 0x200 } else { 0 };
    let texture = (tpage & 0x9FF) | if dfe != 0 { 0x400 } else { 0 };
    base | texture
}

/// Executes pure local texture-window helper `5F7F8(rectangle)`.
///
/// A null rectangle returns zero without reads. Otherwise the helper reads unsigned x/y bytes,
/// signed width/height halfwords, negates and masks each size before the original arithmetic shift.
pub fn execute_5f7f8(owner: &mut impl EnvironmentOwner, rectangle: u32) -> Result<u32, ActorError> {
    if rectangle == 0 {
        return Ok(0);
    }
    let x = u32::from(owner.read8(0x0005_F808, rectangle)?) >> 3;
    let width = (i32::from(owner.read16(0x0005_F818, rectangle.wrapping_add(4))? as i16)
        .wrapping_neg() as u32
        & 0xFF)
        >> 3;
    let y = u32::from(owner.read8(0x0005_F830, rectangle.wrapping_add(2))?) >> 3;
    let height = (i32::from(owner.read16(0x0005_F844, rectangle.wrapping_add(6))? as i16)
        .wrapping_neg() as u32
        & 0xFF)
        >> 3;
    Ok(0xE200_0000 | (x << 10) | (y << 15) | (height << 5) | width)
}

/// Executes complete `5F41C(output, display)` through its return delay slot.
///
/// The builder returns the original final `v0`, six without a background fill and nine with one.
/// The `5F4B0` delay-slot store writes the draw-mode word before entering `5F7F8`; `output+0x14`
/// receives the later texture-window result. Fill width/height use signed clamping against the
/// current screen bounds, while all source reloads and both alignment branches retain their PCs.
pub fn execute_5f41c(owner: &mut impl Owner, output: u32, display: u32) -> Result<u32, ActorError> {
    let x = i32::from(owner.read16(0x0005_F434, display)? as i16) as u32;
    let y = i32::from(owner.read16(0x0005_F438, display.wrapping_add(2))? as i16) as u32;
    let area = execute_5f6ac(owner, x, y)?;
    owner.write(0x0005_F444, output.wrapping_add(4), 4, area)?;

    let width = owner.read16(0x0005_F448, display.wrapping_add(4))?;
    let x = owner.read16(0x0005_F44C, display)?;
    let y = owner.read16(0x0005_F450, display.wrapping_add(2))?;
    let right = lower_right(x, width);
    let height = owner.read16(0x0005_F460, display.wrapping_add(6))?;
    let bottom = lower_right(y, height);
    let limit = execute_5f744(owner, right, bottom)?;
    owner.write(0x0005_F47C, output.wrapping_add(8), 4, limit)?;

    let offset_x = i32::from(owner.read16(0x0005_F480, display.wrapping_add(8))? as i16) as u32;
    let offset_y = i32::from(owner.read16(0x0005_F484, display.wrapping_add(10))? as i16) as u32;
    let offset = execute_5f7dc(offset_x, offset_y);
    owner.write(0x0005_F490, output.wrapping_add(12), 4, offset)?;

    let dfe = u32::from(owner.read8(0x0005_F494, display.wrapping_add(0x17))?);
    let dtd = u32::from(owner.read8(0x0005_F498, display.wrapping_add(0x16))?);
    let tpage = u32::from(owner.read16(0x0005_F49C, display.wrapping_add(0x14))?);
    let mode = execute_5f68c(dfe, dtd, tpage);
    owner.write(0x0005_F4B0, output.wrapping_add(0x10), 4, mode)?;
    let texture_window = execute_5f7f8(owner, display.wrapping_add(0x0C))?;
    owner.write(0x0005_F4B4, output.wrapping_add(0x14), 4, texture_window)?;
    owner.write(0x0005_F4BC, output.wrapping_add(0x18), 4, 0xE600_0000)?;

    if owner.read8(0x0005_F4C0, display.wrapping_add(0x18))? == 0 {
        owner.write(0x0005_F674, output.wrapping_add(3), 1, 6)?;
        return Ok(6);
    }

    let x = owner.read16(0x0005_F4D0, display)?;
    let y = owner.read16(0x0005_F4DC, display.wrapping_add(2))?;
    let width = owner.read16(0x0005_F4E8, display.wrapping_add(4))?;
    let height = owner.read16(0x0005_F4F4, display.wrapping_add(6))?;
    let width = clip_dimension(owner, width, SCREEN_WIDTH, 0x0005_F514, 0x0005_F528)?;
    let height = clip_dimension(owner, height, SCREEN_HEIGHT, 0x0005_F54C, 0x0005_F560)?;

    let (command, x, y) = if x & 0x3F != 0 || width & 0x3F != 0 {
        let offset_x = owner.read16(0x0005_F5B4, display.wrapping_add(8))?;
        let x = x.wrapping_sub(offset_x);
        let offset_y = owner.read16(0x0005_F5C8, display.wrapping_add(10))?;
        let y = y.wrapping_sub(offset_y);
        (0x6000_0000, x, y)
    } else {
        (0x0200_0000, x, y)
    };

    let color_pc = if command == 0x6000_0000 {
        (0x0005_F5D8, 0x0005_F5DC, 0x0005_F5EC)
    } else {
        (0x0005_F634, 0x0005_F638, 0x0005_F648)
    };
    let store_pcs = if command == 0x6000_0000 {
        (0x0005_F5F8, 0x0005_F604, 0x0005_F614)
    } else {
        (0x0005_F654, 0x0005_F660, 0x0005_F66C)
    };
    let blue = u32::from(owner.read8(color_pc.0, display.wrapping_add(0x1B))?);
    let green = u32::from(owner.read8(color_pc.1, display.wrapping_add(0x1A))?);
    let red = u32::from(owner.read8(color_pc.2, display.wrapping_add(0x19))?);
    let color = command | (blue << 16) | (green << 8) | red;
    owner.write(store_pcs.0, output.wrapping_add(0x1C), 4, color)?;
    let position = u32::from(x) | (u32::from(y) << 16);
    owner.write(store_pcs.1, output.wrapping_add(0x20), 4, position)?;
    let size = u32::from(width) | (u32::from(height) << 16);
    owner.write(store_pcs.2, output.wrapping_add(0x24), 4, size)?;
    owner.write(0x0005_F674, output.wrapping_add(3), 1, 9)?;
    Ok(9)
}
