//! Native GPU reset wrapper `5E374`, low-level reset `60664`, version probe `60A54`,
//! bounded byte fill `60B1C`, and status setters `5E544`/`5E4E8`.
//!
//! All scalar and MMIO operations belong to one [`GenericOwner`]. GP0 `1F801810` is the data
//! port and GP1 `1F801814` is the status/control port. Kernel reset, BIOS GPU-word submission and interrupt
//! mask exchange are required calls on their existing shared owners, never successful no-ops.

use crate::ActorError;

const DISPATCH_POINTER: u32 = 0x0007_4A78;
const ERROR_CALLBACK: u32 = 0x0007_4A7C;
const DIAGNOSTIC_STATUS: u32 = 0x0007_4A80;
const QUEUE_STATUS: u32 = 0x0007_4A81;
const STATUS: u32 = 0x0007_4A82;
const REVERSE: u32 = 0x0007_4A83;
const CACHE: u32 = 0x0007_4AEC;
const GP0_POINTER: u32 = 0x0007_4B84;
const GP1_POINTER: u32 = 0x0007_4B88;
const D2_CHCR_POINTER: u32 = 0x0007_4B94;
const DPCR_POINTER: u32 = 0x0007_4BA4;
const QUEUE_WRITE: u32 = 0x0007_4BA8;
const QUEUE_READ: u32 = 0x0007_4BAC;
const SAVED_RESET_RESULT: u32 = 0x0007_4BB8;
const QUEUE_RECORDS: u32 = 0x0008_7D04;
const GP0_DATA: u32 = 0x1F80_1810;
const GP1: u32 = 0x1F80_1814;
const D2_CHCR: u32 = 0x1F80_10A8;
const DPCR: u32 = 0x1F80_10F0;
const REPORT_TARGET: u32 = 0x0006_0D9C;
const FALLBACK_RESET_TARGET: u32 = 0x0006_0664;
const GP1_TARGET: u32 = 0x0006_005C;
const MAX_MEMSET: u32 = 0x1800;

/// Required nested operations with exact source call sites and original arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Direct `60D9C(7BC20, 74A38, 74A80)` made for reset modes zero and three.
    ResetReport60D9C {
        /// Source `jal 60D9C`, exactly `5E3D4`.
        pc: u32,
        /// Format string at `7BC20`.
        format: u32,
        /// Dispatch table at `74A38`.
        table: u32,
        /// Diagnostic block at `74A80`.
        status: u32,
    },
    /// Indirect `60D9C(format, mode)` diagnostic with one source argument.
    ModeReport60D9C {
        /// Source indirect call in `5E374` or `5E544`.
        pc: u32,
        /// Original format string address.
        format: u32,
        /// Original mode/status argument.
        mode: u32,
    },
    /// Four-argument diagnostic made by `5E4E8` after its status-byte store.
    DiagnosticReport60D9C {
        /// Source indirect call `5E528`.
        pc: u32,
        /// Format string at `7BC54`.
        format: u32,
        /// New status byte.
        status: u32,
        /// Byte at `74A80`.
        diagnostic: u32,
        /// Byte at `74A83`.
        reverse: u32,
    },
    /// Actual shared `KernelState::reset_5dd2c`; an already initialized kernel returns its real zero.
    KernelReset5DD2C {
        /// Source `jal 5DD2C`, exactly `5E3F4`.
        pc: u32,
    },
    /// Actual `679F8` / BIOS A0(49h) submits one GP0 word from the masked dispatch pointer.
    BiosGpuWord679F8 {
        /// Source `jal 679F8`, exactly `5E40C`.
        pc: u32,
        /// Low 24 bits of the initialized dispatch-table pointer.
        command: u32,
    },
    /// Existing transfer port for the actual `5DE30(mode)` interrupt-mask exchange.
    InterruptMask5DE30 {
        /// Source `jal 5DE30` in `60664`.
        pc: u32,
        /// Original mask argument.
        mode: u32,
    },
    /// Table-selected `60664(1)` fallback for reset modes other than 0, 3 and 5.
    FallbackReset60664 {
        /// Source indirect call `5E4CC`.
        pc: u32,
        /// Original argument, exactly one.
        mode: u32,
    },
    /// Table-selected `6005C(command)` GP1 helper; its device store is required, not optional.
    Gp1Command6005C {
        /// Source indirect call `5E5C0`.
        pc: u32,
        /// Original GP1 command word.
        command: u32,
    },
}

impl Call {
    /// Guest PC of the source nested call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::ResetReport60D9C { pc, .. }
            | Self::ModeReport60D9C { pc, .. }
            | Self::DiagnosticReport60D9C { pc, .. }
            | Self::KernelReset5DD2C { pc }
            | Self::BiosGpuWord679F8 { pc, .. }
            | Self::InterruptMask5DE30 { pc, .. }
            | Self::FallbackReset60664 { pc, .. }
            | Self::Gp1Command6005C { pc, .. } => pc,
        }
    }
}

/// Actual scalar, GPU/DMA MMIO and shared kernel owners used by these source functions.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one typed nested operation and returns its original `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn unsupported<T>(what: String) -> Result<T, ActorError> {
    Err(ActorError::Unsupported { what, site: None })
}

fn hardware_address(
    owner: &mut impl GenericOwner,
    pc: u32,
    pointer: u32,
    expected: u32,
) -> Result<u32, ActorError> {
    let actual = owner.read32(pc, pointer)?;
    if actual != expected {
        return unsupported(format!(
            "startup GPU reset pointer {pointer:#x} at {pc:#x}: {actual:#x}, expected {expected:#x}"
        ));
    }
    Ok(actual)
}

fn require_target(target: u32, expected: u32, pc: u32, what: &str) -> Result<(), ActorError> {
    if target == expected {
        Ok(())
    } else {
        unsupported(format!(
            "startup GPU reset {what} target {target:#x} at {pc:#x}, expected {expected:#x}"
        ))
    }
}

/// Executes source `60B1C(destination, value, length)` one byte at a time.
///
/// The original loop has no alignment or word-tail specialization: zero writes nothing and every
/// other length writes exactly `length` low bytes of `value` at `60B28`. The explicit `0x1800`
/// maximum is this bounded component's policy, equal to the largest actual reset request.
pub fn execute_memset_60b1c(
    owner: &mut impl GenericOwner,
    destination: u32,
    value: u32,
    length: u32,
) -> Result<(), ActorError> {
    if length > MAX_MEMSET {
        return unsupported(format!(
            "startup GPU memset length {length:#x} exceeds bounded {MAX_MEMSET:#x} policy"
        ));
    }
    for offset in 0..length {
        owner.write(
            0x0006_0B28,
            destination.wrapping_add(offset),
            1,
            value & 0xFF,
        )?;
    }
    Ok(())
}

/// Executes complete `60A54(mode)` GPU version probe and returns its original 0/1/2 result.
///
/// `GP1(1000_0007)` requests GPU information; the response and subsequent drawing-environment
/// word are transferred through GP0 DATA, not through the GP1 status/control port. Device response
/// values are always read from the owner. The `60AE4` GP1 store is the branch's jump delay slot.
pub fn execute_gpu_version_probe_60a54(
    owner: &mut impl GenericOwner,
    mode: u32,
) -> Result<u32, ActorError> {
    let gp1 = hardware_address(owner, 0x0006_0A5C, GP1_POINTER, GP1)?;
    owner.write(0x0006_0A64, gp1, 4, 0x1000_0007)?;
    let gp0 = hardware_address(owner, 0x0006_0A6C, GP0_POINTER, GP0_DATA)?;
    let response = owner.read32(0x0006_0A74, gp0)?;
    if response & 0x00FF_FFFF == 2 {
        if mode & 8 == 0 {
            return Ok(1);
        }
        let gp1 = hardware_address(owner, 0x0006_0AD8, GP1_POINTER, GP1)?;
        owner.write(0x0006_0AE4, gp1, 4, 0x0900_0001)?;
        return Ok(2);
    }

    let gp1 = hardware_address(owner, 0x0006_0A90, GP1_POINTER, GP1)?;
    let control = owner.read32(0x0006_0A98, gp1)?;
    owner.write(0x0006_0AA8, gp0, 4, (control & 0x3FFF) | 0xE100_1000)?;
    let gp0 = hardware_address(owner, 0x0006_0AB0, GP0_POINTER, GP0_DATA)?;
    let _discarded = owner.read32(0x0006_0AB8, gp0)?;
    Ok(0)
}

/// Executes complete `60664(mode)` low-level reset in original branch and delay-slot order.
///
/// Modes 0/5 clear DMA2, enable its DMA bit, write GP1 zero at `60714`, then fill 0x1800 queue
/// bytes. Modes 1/3 instead issue GP1 `0200_0000` and `0100_0000`; modes 2/4/6/7 skip both device
/// sequences. Only mode 0 enters `60A54`; all other modes return zero from `60784`.
pub fn execute_gpu_low_level_reset_60664(
    owner: &mut impl GenericOwner,
    mode: u32,
) -> Result<u32, ActorError> {
    let saved = owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_0674,
        mode: 0,
    })?;
    owner.write(0x0006_0680, QUEUE_READ, 4, 0)?;
    let read = owner.read32(0x0006_0688, QUEUE_READ)?;
    owner.write(0x0006_0690, SAVED_RESET_RESULT, 4, saved)?;
    owner.write(0x0006_069C, QUEUE_WRITE, 4, read)?;

    match mode & 7 {
        0 | 5 => {
            let d2_chcr = hardware_address(owner, 0x0006_06D8, D2_CHCR_POINTER, D2_CHCR)?;
            owner.write(0x0006_06E0, d2_chcr, 4, 0x401)?;
            let dpcr = hardware_address(owner, 0x0006_06E8, DPCR_POINTER, DPCR)?;
            let control = owner.read32(0x0006_06F4, dpcr)?;
            owner.write(0x0006_0700, dpcr, 4, control | 0x800)?;
            let gp1 = hardware_address(owner, 0x0006_0708, GP1_POINTER, GP1)?;
            owner.write(0x0006_0714, gp1, 4, 0)?;
            execute_memset_60b1c(owner, QUEUE_RECORDS, 0, MAX_MEMSET)?;
        }
        1 | 3 => {
            let d2_chcr = hardware_address(owner, 0x0006_0724, D2_CHCR_POINTER, D2_CHCR)?;
            owner.write(0x0006_072C, d2_chcr, 4, 0x401)?;
            let dpcr = hardware_address(owner, 0x0006_0734, DPCR_POINTER, DPCR)?;
            let control = owner.read32(0x0006_073C, dpcr)?;
            owner.write(0x0006_0748, dpcr, 4, control | 0x800)?;
            let gp1 = hardware_address(owner, 0x0006_0750, GP1_POINTER, GP1)?;
            owner.write(0x0006_0758, gp1, 4, 0x0200_0000)?;
            let gp1 = hardware_address(owner, 0x0006_0760, GP1_POINTER, GP1)?;
            owner.write(0x0006_0768, gp1, 4, 0x0100_0000)?;
        }
        _ => {}
    }

    let saved = owner.read32(0x0006_0770, SAVED_RESET_RESULT)?;
    owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_0774,
        mode: saved,
    })?;
    if mode & 7 == 0 {
        execute_gpu_version_probe_60a54(owner, mode)
    } else {
        Ok(0)
    }
}

/// Executes complete `5E374(mode)` GPU reset wrapper and returns its actual final `v0`.
///
/// Modes 0/3 emit the direct reset diagnostic before clearing state; mode 5 omits it. All three
/// execute the shared kernel reset, BIOS GPU-word submission and `60664`. Other modes preserve the optional
/// diagnostic and dispatch-table fallback `60664(1)` instead of being folded into a reset.
pub fn execute_gpu_reset_5e374(
    owner: &mut impl GenericOwner,
    mode: u32,
) -> Result<u32, ActorError> {
    match mode & 7 {
        0 | 3 => {
            owner.call(Call::ResetReport60D9C {
                pc: 0x0005_E3D4,
                format: 0x0007_BC20,
                table: 0x0007_4A38,
                status: DIAGNOSTIC_STATUS,
            })?;
        }
        5 => {}
        _ => {
            if owner.read8(0x0005_E488, STATUS)? >= 2 {
                let target = owner.read32(0x0005_E4A8, ERROR_CALLBACK)?;
                require_target(target, REPORT_TARGET, 0x0005_E4B0, "mode report")?;
                owner.call(Call::ModeReport60D9C {
                    pc: 0x0005_E4B0,
                    format: 0x0007_BC40,
                    mode,
                })?;
            }
            let table = owner.read32(0x0005_E4BC, DISPATCH_POINTER)?;
            let target = owner.read32(0x0005_E4C4, table.wrapping_add(0x34))?;
            require_target(target, FALLBACK_RESET_TARGET, 0x0005_E4CC, "fallback reset")?;
            return owner.call(Call::FallbackReset60664 {
                pc: 0x0005_E4CC,
                mode: 1,
            });
        }
    }

    execute_memset_60b1c(owner, DIAGNOSTIC_STATUS, 0, 0x80)?;
    owner.call(Call::KernelReset5DD2C { pc: 0x0005_E3F4 })?;
    let table = owner.read32(0x0005_E404, DISPATCH_POINTER)?;
    owner.call(Call::BiosGpuWord679F8 {
        pc: 0x0005_E40C,
        command: table & 0x00FF_FFFF,
    })?;
    let version = execute_gpu_low_level_reset_60664(owner, mode)?;
    owner.write(0x0005_E420, DIAGNOSTIC_STATUS, 1, version & 0xFF)?;
    let status = u32::from(owner.read8(0x0005_E424, DIAGNOSTIC_STATUS)?);
    owner.write(0x0005_E42C, QUEUE_STATUS, 1, 1)?;
    let first = owner.read16(0x0005_E43C, 0x0007_4B00_u32.wrapping_add(status << 2))?;
    let status = u32::from(owner.read8(0x0005_E440, DIAGNOSTIC_STATUS)?);
    owner.write(0x0005_E44C, 0x0007_4A84, 2, u32::from(first))?;
    let second = owner.read16(0x0005_E458, 0x0007_4B0C_u32.wrapping_add(status << 2))?;
    owner.write(0x0005_E464, 0x0007_4A86, 2, u32::from(second))?;
    execute_memset_60b1c(owner, 0x0007_4A90, u32::MAX, 0x5C)?;
    execute_memset_60b1c(owner, CACHE, u32::MAX, 0x14)?;
    Ok(u32::from(owner.read8(0x0005_E478, DIAGNOSTIC_STATUS)?))
}

/// Executes complete `5E4E8(new_status)` and returns the previous byte at `74A82`.
///
/// The new byte is stored before any diagnostic target validation. A nonzero new value reloads
/// all diagnostic arguments after that store; zero skips the call and returns the old byte.
pub fn execute_gpu_diagnostic_status_5e4e8(
    owner: &mut impl GenericOwner,
    new_status: u32,
) -> Result<u32, ActorError> {
    let previous = u32::from(owner.read8(0x0005_E4FC, STATUS)?);
    owner.write(0x0005_E500, STATUS, 1, new_status & 0xFF)?;
    if new_status & 0xFF != 0 {
        let target = owner.read32(0x0005_E514, ERROR_CALLBACK)?;
        let status = u32::from(owner.read8(0x0005_E518, STATUS)?);
        let diagnostic = u32::from(owner.read8(0x0005_E51C, DIAGNOSTIC_STATUS)?);
        let reverse = u32::from(owner.read8(0x0005_E520, REVERSE)?);
        require_target(target, REPORT_TARGET, 0x0005_E528, "diagnostic report")?;
        owner.call(Call::DiagnosticReport60D9C {
            pc: 0x0005_E528,
            format: 0x0007_BC54,
            status,
            diagnostic,
            reverse,
        })?;
    }
    Ok(previous)
}

/// Executes complete `5E544(mode)` and returns the table-selected GP1 helper's actual `v0`.
///
/// Status at least two emits the optional diagnostic. Mode zero fills the 20-byte cache with `FF`
/// before dispatch; nonzero mode selects command `0300_0000`, while zero selects `0300_0001`.
pub fn execute_gpu_status_5e544(
    owner: &mut impl GenericOwner,
    mode: u32,
) -> Result<u32, ActorError> {
    if owner.read8(0x0005_E55C, STATUS)? >= 2 {
        let target = owner.read32(0x0005_E57C, ERROR_CALLBACK)?;
        require_target(target, REPORT_TARGET, 0x0005_E584, "status report")?;
        owner.call(Call::ModeReport60D9C {
            pc: 0x0005_E584,
            format: 0x0007_BCB0,
            mode,
        })?;
    }
    if mode == 0 {
        execute_memset_60b1c(owner, CACHE, u32::MAX, 0x14)?;
    }
    let table = owner.read32(0x0005_E5A8, DISPATCH_POINTER)?;
    let target = owner.read32(0x0005_E5B8, table.wrapping_add(0x10))?;
    require_target(target, GP1_TARGET, 0x0005_E5C0, "GP1 command")?;
    owner.call(Call::Gp1Command6005C {
        pc: 0x0005_E5C0,
        command: if mode == 0 { 0x0300_0001 } else { 0x0300_0000 },
    })
}
