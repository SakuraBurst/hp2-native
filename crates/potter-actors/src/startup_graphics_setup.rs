//! Game graphics setup `11250`, `13B98` and allocation helper `13BF4`.
//!
//! Small game-local helpers `11190`/`111E0` and `13B74` execute inline. GPU SDK routines, frame
//! services, GTE control transfers and the real allocator remain required operations on one owner.
//! No source return is replaced with a constant and no guest address is invented for a stack object.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const DISPLAY_RECORDS: u32 = 0x0007_DDF0;
const DISPLAY_ENVIRONMENTS: u32 = 0x0007_DDB0;
const CURRENT_DISPLAY: u32 = 0x0007_CB94;
const CURRENT_OT: u32 = 0x0007_FC00;
const OT_BASE: u32 = 0x0008_51C4;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// Required nested calls and coprocessor transfers, with exact source PCs and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// GPU reset `5E374(a0)` at `11288`.
    Reset5E374 {
        /// Source `jal` PC.
        pc: u32,
        /// Original unmodified `a3` argument of `11250`.
        mode: u32,
    },
    /// Display mask `5E544(a0)` at `11290` or `11448`.
    DisplayMask5E544 {
        /// Source `jal` PC.
        pc: u32,
        /// Original mode argument.
        mode: u32,
    },
    /// Diagnostic status setter `5E4E8(a0)` at `11298`.
    DiagnosticStatus5E4E8 {
        /// Source `jal` PC.
        pc: u32,
        /// Original new status argument.
        status: u32,
    },
    /// Draw-environment constructor `60DFC` at `112BC` or `112FC`.
    DrawEnvironment60DFC {
        /// Source `jal` PC.
        pc: u32,
        /// Original `a0..a3`, followed by the halfword stack argument at caller `sp+0x10`.
        arguments: [u32; 5],
    },
    /// Display-environment constructor `62BCC` at `112E0` or `11318`.
    DisplayEnvironment62BCC {
        /// Source `jal` PC.
        pc: u32,
        /// Original `a0..a3`, followed by the halfword stack argument at caller `sp+0x10`.
        arguments: [u32; 5],
    },
    /// Required `5F164(a0,a1)` operation at `11328` or `11338`.
    Function5F164 {
        /// Source `jal` PC.
        pc: u32,
        /// Original `a0` and `a1` arguments.
        arguments: [u32; 2],
    },
    /// Required `5F1E4(a0,a1)` operation at `11350` or `11368`.
    Function5F1E4 {
        /// Source `jal` PC.
        pc: u32,
        /// Original `a0` and `a1` arguments.
        arguments: [u32; 2],
    },
    /// Draw-OT setup `5EB78(a0)` at `113C8`.
    DrawOt5EB78 {
        /// Source `jal` PC.
        pc: u32,
        /// Selected 92-byte display record.
        record: u32,
    },
    /// Display-environment upload `5EC38(a0)` at `113E4`.
    DisplayEnv5EC38 {
        /// Source `jal` PC.
        pc: u32,
        /// Selected 20-byte display environment.
        display: u32,
    },
    /// Required frame operation `141B8` at `113EC`.
    Function141B8 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Required present operation `11474` at `113F4`.
    Present11474 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Required draw operation `1429C` at `113FC`.
    Function1429C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// GPU synchronization `5E5DC(a0)` at `11404`, `11424` or `11440`.
    DrawSync5E5DC {
        /// Source `jal` PC.
        pc: u32,
        /// Original mode argument.
        mode: u32,
    },
    /// Clear-image `5E7F0` at `11438` with its caller-local rectangle and three color arguments.
    ClearImage5E7F0 {
        /// Source `jal` PC.
        pc: u32,
        /// Caller stack rectangle `x,y,width,height`; no fabricated guest pointer.
        rectangle: [u16; 4],
        /// Original red, green and blue arguments in `a1..a3`.
        color: [u32; 3],
    },
    /// GTE initialization `63590` at `13BA0`.
    GteInit63590 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Direct CTC2 transfer at `13B84`, `13BB8` or `13BBC`.
    GteControlWrite {
        /// Source CTC2 instruction PC.
        pc: u32,
        /// Destination control register: H=26, OFX=24 or OFY=25.
        register: u8,
        /// Full 32-bit value transferred to the GTE.
        value: u32,
    },
    /// Actual aligned allocator `107EC(a0)` used by `13BF4`.
    Allocate107EC {
        /// Source `jal` PC.
        pc: u32,
        /// Original byte count, including the source shift/rounding input.
        bytes: u32,
    },
}

impl Call {
    /// Guest PC of the source call or CTC2 instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Reset5E374 { pc, .. }
            | Self::DisplayMask5E544 { pc, .. }
            | Self::DiagnosticStatus5E4E8 { pc, .. }
            | Self::DrawEnvironment60DFC { pc, .. }
            | Self::DisplayEnvironment62BCC { pc, .. }
            | Self::Function5F164 { pc, .. }
            | Self::Function5F1E4 { pc, .. }
            | Self::DrawOt5EB78 { pc, .. }
            | Self::DisplayEnv5EC38 { pc, .. }
            | Self::Function141B8 { pc }
            | Self::Present11474 { pc }
            | Self::Function1429C { pc }
            | Self::DrawSync5E5DC { pc, .. }
            | Self::ClearImage5E7F0 { pc, .. }
            | Self::GteInit63590 { pc }
            | Self::GteControlWrite { pc, .. }
            | Self::Allocate107EC { pc, .. } => pc,
        }
    }
}

/// Actual scalar owner and required nested services for all three source entries.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes1312C..13190 on the current WAD/archive owners and returns the read record count.
    fn load_recording_1312c(&mut self) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: "recorded-input archive owner1312C".into(),
            site: None,
        })
    }
    /// Executes one required operation and returns its actual source `v0` where applicable.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn copy_color_11190(owner: &mut impl Owner, pointer: u32) -> Result<(), ActorError> {
    for (read_pc, write_pc, offset, destination) in [
        (0x11190, 0x11198, 0, 0x14F1),
        (0x1119C, 0x111A4, 1, 0x14F2),
        (0x111A8, 0x111B0, 2, 0x14F3),
    ] {
        let value = u32::from(owner.read8(read_pc, pointer.wrapping_add(offset))?);
        owner.write(write_pc, gp(destination), 1, value)?;
    }
    for (read_pc, write_pc, offset, destination) in [
        (0x111B4, 0x111BC, 0, 0x154D),
        (0x111C0, 0x111C8, 1, 0x154E),
        (0x111CC, 0x111D4, 2, 0x154F),
    ] {
        let value = u32::from(owner.read8(read_pc, pointer.wrapping_add(offset))?);
        owner.write(write_pc, gp(destination), 1, value)?;
    }
    Ok(())
}

/// Executes the shared source111E0 background-selection leaf, including11190 byte copies.
pub fn select_color_111e0(owner: &mut impl Owner, pointer: u32) -> Result<(), ActorError> {
    if pointer == 0 {
        owner.write(0x11208, gp(0x154C), 1, 0)?;
        owner.write(0x1120C, gp(0x14F0), 1, 0)?;
        return Ok(());
    }
    owner.write(0x111F0, gp(0x154C), 1, 1)?;
    owner.write(0x111F4, gp(0x14F0), 1, 1)?;
    copy_color_11190(owner, pointer)
}

/// Executes `11250(width,height,pointer,mode)` through `11470`.
///
/// Width and height are truncated by their original ANDI instructions. The second environment's
/// vertical flag is `0x100` exactly when the truncated height differs from `0x1E0`. The selected
/// display index is reloaded after `111E0` for each of `5EB78` and `5EC38`. The final `5E544(1)`
/// supplies the actual return value; errors retain the completed owner prefix.
pub fn execute_11250(
    owner: &mut impl Owner,
    width: u32,
    height: u32,
    pointer: u32,
    mode: u32,
) -> Result<u32, ActorError> {
    let width = width & 0xFFFF;
    let height = height & 0xFFFF;
    let vertical = if height == 0x1E0 { 0 } else { 0x100 };

    owner.call(Call::Reset5E374 { pc: 0x11288, mode })?;
    owner.call(Call::DisplayMask5E544 {
        pc: 0x11290,
        mode: 0,
    })?;
    owner.call(Call::DiagnosticStatus5E4E8 {
        pc: 0x11298,
        status: 0,
    })?;
    owner.call(Call::DrawEnvironment60DFC {
        pc: 0x112BC,
        arguments: [0x7DDF0, 0, 0, width, height],
    })?;
    owner.call(Call::DisplayEnvironment62BCC {
        pc: 0x112E0,
        arguments: [0x7DDB0, 0, vertical, width, height],
    })?;
    owner.call(Call::DrawEnvironment60DFC {
        pc: 0x112FC,
        arguments: [0x7DE4C, 0, vertical, width, height],
    })?;
    owner.call(Call::DisplayEnvironment62BCC {
        pc: 0x11318,
        arguments: [0x7DDC4, 0, 0, width, height],
    })?;
    owner.call(Call::Function5F164 {
        pc: 0x11328,
        arguments: [0x7DDD8, 0x7DDF0],
    })?;
    owner.call(Call::Function5F164 {
        pc: 0x11338,
        arguments: [0x7DDE4, 0x7DE4C],
    })?;
    owner.call(Call::Function5F1E4 {
        pc: 0x11350,
        arguments: [0x7DD98, 0x7DDF8],
    })?;
    owner.call(Call::Function5F1E4 {
        pc: 0x11368,
        arguments: [0x7DDA4, 0x7DE54],
    })?;

    let x = u32::from(owner.read16(0x11370, gp(0x274))?);
    let y = u32::from(owner.read16(0x11374, gp(0x278))?);
    for (pc, offset) in [
        (0x1137C, 0x14B8),
        (0x11380, 0x14A4),
        (0x11384, 0x14BA),
        (0x11388, 0x14A6),
    ] {
        owner.write(pc, gp(offset), 2, 0x100)?;
    }
    owner.write(0x1138C, gp(0x14BD), 1, 0)?;
    owner.write(0x11390, gp(0x14A9), 1, 0)?;
    owner.write(0x11394, gp(0x14B4), 2, x)?;
    owner.write(0x11398, gp(0x14A0), 2, x)?;
    owner.write(0x1139C, gp(0x14B6), 2, y)?;
    owner.write(0x113A0, gp(0x14A2), 2, y)?;
    select_color_111e0(owner, pointer)?;

    let selected = owner.read32(0x113AC, CURRENT_DISPLAY)?;
    owner.call(Call::DrawOt5EB78 {
        pc: 0x113C8,
        record: DISPLAY_RECORDS.wrapping_add(selected.wrapping_mul(92)),
    })?;
    let selected = owner.read32(0x113D0, CURRENT_DISPLAY)?;
    owner.call(Call::DisplayEnv5EC38 {
        pc: 0x113E4,
        display: DISPLAY_ENVIRONMENTS.wrapping_add(selected.wrapping_mul(20)),
    })?;
    owner.call(Call::Function141B8 { pc: 0x113EC })?;
    owner.call(Call::Present11474 { pc: 0x113F4 })?;
    owner.call(Call::Function1429C { pc: 0x113FC })?;
    owner.call(Call::DrawSync5E5DC {
        pc: 0x11404,
        mode: 0,
    })?;
    owner.call(Call::DrawSync5E5DC {
        pc: 0x11424,
        mode: 0,
    })?;
    owner.call(Call::ClearImage5E7F0 {
        pc: 0x11438,
        rectangle: [0, 0, 0x400, 0x200],
        color: [0, 0, 0],
    })?;
    owner.call(Call::DrawSync5E5DC {
        pc: 0x11440,
        mode: 0,
    })?;
    owner.call(Call::DisplayMask5E544 {
        pc: 0x11448,
        mode: 1,
    })
}

fn projection_13b74(owner: &mut impl Owner, argument: u32) -> Result<u32, ActorError> {
    let value = (argument & 0xFFFF).wrapping_mul(3) >> 1;
    owner.call(Call::GteControlWrite {
        pc: 0x13B84,
        register: 26,
        value,
    })?;
    owner.write(0x13B8C, 0x0008_0230, 4, value)?;
    Ok(value)
}

/// Executes `13B98` through `13BF0`, including `63590`, GTE projection setup and current-OT store.
///
/// `13B74(0xC0)` returns and stores `(0xC0*3)>>1 = 0x120`, but `13BD4` then replaces `v0` with the
/// display toggle. The final toggle-derived OT address uses wrapping `<<12` and addition, is stored
/// at `7FC00`, and remains the actual return value. GTE transfers are required calls, not no-ops.
pub fn execute_13b98(owner: &mut impl Owner) -> Result<u32, ActorError> {
    owner.call(Call::GteInit63590 { pc: 0x13BA0 })?;
    owner.call(Call::GteControlWrite {
        pc: 0x13BB8,
        register: 24,
        value: 0x0100_0000,
    })?;
    owner.call(Call::GteControlWrite {
        pc: 0x13BBC,
        register: 25,
        value: 0x00C0_0000,
    })?;
    projection_13b74(owner, 0xC0)?;
    let selected = owner.read32(0x13BD4, 0x0007_DB50)?;
    let current_ot = OT_BASE.wrapping_add(selected.wrapping_shl(12));
    owner.write(0x13BE8, CURRENT_OT, 4, current_ot)?;
    Ok(current_ot)
}

/// Executes `13BF4(mode)` through `13CC8` using the owner's actual `107EC` allocator.
///
/// Modes 1/2/3 allocate `0x14000`/`0x7000`/`0x20000`; every other mode uses `0xA000`. When
/// `[7DFC4]&0x20000` is set, both sizes instead come from `LHU([7E51C]+6)<<10`, with the pointer
/// reloaded after the first allocation. Each result is stored in source order at `80330`/`80334`;
/// the second result is returned. A null or otherwise unusual nonzero-free allocator result is not
/// rewritten, and a call error stops before all later effects.
pub fn execute_13bf4(owner: &mut impl Owner, mode: u32) -> Result<u32, ActorError> {
    let flags = owner.read32(0x13BFC, 0x0007_DFC4)?;
    let (first_size, first_pc) = if flags & 0x0002_0000 != 0 {
        let resource = owner.read32(0x13C14, 0x0007_E51C)?;
        let size = u32::from(owner.read16(0x13C1C, resource.wrapping_add(6))?).wrapping_shl(10);
        (size, 0x13C20)
    } else {
        match mode {
            1 => (0x0001_4000, 0x13C54),
            2 => (0x0000_7000, 0x13C70),
            3 => (0x0002_0000, 0x13C88),
            _ => (0x0000_A000, 0x13C98),
        }
    };
    let first = owner.call(Call::Allocate107EC {
        pc: first_pc,
        bytes: first_size,
    })?;

    let second_size = if flags & 0x0002_0000 != 0 {
        let resource = owner.read32(0x13C2C, 0x0007_E51C)?;
        owner.write(0x13C34, 0x0008_0330, 4, first)?;
        u32::from(owner.read16(0x13C38, resource.wrapping_add(6))?).wrapping_shl(10)
    } else {
        owner.write(0x13CA8, 0x0008_0330, 4, first)?;
        first_size
    };
    let second = owner.call(Call::Allocate107EC {
        pc: 0x13CAC,
        bytes: second_size,
    })?;
    owner.write(0x13CB8, 0x0008_0334, 4, second)?;
    Ok(second)
}
