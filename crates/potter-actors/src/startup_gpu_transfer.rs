//! Native clear-OT DMA `5F890`, its sync helpers and the `5EB08` draw-OT wrapper.
//!
//! Scalar and MMIO accesses retain their original instruction addresses on one [`GenericOwner`].
//! The owner must connect DMA6 writes to a real bounded linked-list device; this component does
//! not emulate or acknowledge that transfer itself. `VSync`, diagnostics, interrupt-mask exchange and the large
//! draw-queue backend are explicit typed calls rather than successful no-ops.

use crate::ActorError;

const DISPATCH_POINTER: u32 = 0x0007_4A78;
const ERROR_CALLBACK: u32 = 0x0007_4A7C;
const STATUS: u32 = 0x0007_4A82;
const GP1_POINTER: u32 = 0x0007_4B88;
const D2_MADR_POINTER: u32 = 0x0007_4B8C;
const D2_CHCR_POINTER: u32 = 0x0007_4B94;
const D6_MADR_POINTER: u32 = 0x0007_4B98;
const D6_BCR_POINTER: u32 = 0x0007_4B9C;
const D6_CHCR_POINTER: u32 = 0x0007_4BA0;
const DPCR_POINTER: u32 = 0x0007_4BA4;
const QUEUE_WRITE: u32 = 0x0007_4BA8;
const QUEUE_READ: u32 = 0x0007_4BAC;
const SAVED_RESET_RESULT: u32 = 0x0007_4BB8;
const SYNC_DEADLINE: u32 = 0x0007_4BBC;
const SYNC_POLLS: u32 = 0x0007_4BC0;
const GP1: u32 = 0x1F80_1814;
const D2_MADR: u32 = 0x1F80_10A0;
const D2_CHCR: u32 = 0x1F80_10A8;
const D6_MADR: u32 = 0x1F80_10E0;
const D6_BCR: u32 = 0x1F80_10E4;
const D6_CHCR: u32 = 0x1F80_10E8;
const DPCR: u32 = 0x1F80_10F0;
const DRAW_TARGET: u32 = 0x0006_0154;
const DRAW_CALLBACK: u32 = 0x0006_00B8;
const REPORT_TARGET: u32 = 0x0006_0D9C;
const DMA_ACTIVE: u32 = 0x0100_0000;

/// Required nested operations, including the source `v0` whenever a caller consumes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual `60EBC(-1)` software-clock query/wait boundary.
    VSync60EBC {
        /// Source `jal` in `608DC` or `60910`.
        pc: u32,
        /// Source `a0`, always `0xFFFF_FFFF` in these helpers.
        mode: u32,
    },
    /// Direct `60D9C` diagnostic made by the draw wrapper.
    DrawReport60D9C {
        /// Source indirect call `5EB3C`.
        pc: u32,
        /// Format string at `7BD68`.
        format: u32,
        /// Source `a1`, the ordering-table argument.
        ot: u32,
    },
    /// Five-argument DMA timeout diagnostic at `609AC`.
    TimeoutReport60D9C {
        /// Source direct call `609AC`.
        pc: u32,
        /// Format string at `7BDC8`.
        format: u32,
        /// Source `a1`: `(74BA8 - 74BAC) & 0x3F`.
        queue_delta: u32,
        /// Source `a2`: the second GPU status read.
        gpu_status: u32,
        /// Source `a3`: DMA2 channel control.
        dma2_chcr: u32,
        /// Original fifth stack argument at `sp+0x10`: DMA2 memory address.
        dma2_madr: u32,
    },
    /// Actual `5DE30(mode)` interrupt-mask exchange (LHU then SH to I_MASK).
    InterruptMask5DE30 {
        /// Source call `609B4` or `60A30`.
        pc: u32,
        /// Source `a0`; the second call uses the first call's returned `v0`.
        mode: u32,
    },
    /// Complete synchronous `60154(callback, ot, 0, 0)` draw-queue backend.
    ///
    /// The initialized callback is original text address `600B8`, not a RAM descriptor. The
    /// implementation must keep that code identity and the OT storage valid for the entire call,
    /// perform its queue submission and source waits, and not retain guest pointers afterwards.
    DrawQueue60154 {
        /// Source indirect call `5EB60`.
        pc: u32,
        /// Source `a0`, loaded from dispatch-table offset `0x18`.
        callback: u32,
        /// Source `a1`, the ordering-table address minus four supplied by `1429C`.
        ot: u32,
        /// Source `a2`, explicitly zero.
        argument2: u32,
        /// Source `a3`, explicitly zero.
        argument3: u32,
    },
}

impl Call {
    /// Guest PC of the source nested call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::VSync60EBC { pc, .. }
            | Self::DrawReport60D9C { pc, .. }
            | Self::TimeoutReport60D9C { pc, .. }
            | Self::InterruptMask5DE30 { pc, .. }
            | Self::DrawQueue60154 { pc, .. } => pc,
        }
    }
}

/// Actual scalar, MMIO, clock and GPU owners used by the source functions.
///
/// A failed write is not a completed store. Implementations return the original nested `v0`;
/// callers discard it only where the MIPS caller does so. Returning zero for `VSync` or mask exchange
/// without executing the real service is not a valid implementation.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Gives the actual native device scheduler an opportunity at an original busy poll.
    /// This is a host scheduling boundary, not a guest read or synthetic completion.
    fn wait_progress(&mut self, pc: u32) -> Result<(), ActorError>;
    /// Executes one typed nested operation and returns its source `v0`.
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
            "startup GPU transfer pointer {pointer:#x} at {pc:#x}: {actual:#x}, expected {expected:#x}"
        ));
    }
    Ok(actual)
}

/// Executes `5DE30..5DE44`: returns the old IRQ mask and writes the low half of `mask`.
/// The pointer is the kernel's initialized `74A18`; the mask register must be shared with
/// interrupt delivery. This routine does not reset the GPU or dispatch an interrupt itself.
pub fn execute_interrupt_mask_5de30(
    owner: &mut impl GenericOwner,
    mask: u32,
) -> Result<u32, ActorError> {
    let address = hardware_address(owner, 0x5DE34, 0x74A18, 0x1F80_1074)?;
    let previous = owner.read16(0x5DE3C, address)?;
    owner.write(0x5DE44, address, 2, mask & 0xFFFF)?;
    Ok(u32::from(previous))
}

/// Executes the source sync deadline/count reset on the shared clock owner.
pub fn execute_sync_start_608dc(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let now = owner.call(Call::VSync60EBC {
        pc: 0x0006_08E4,
        mode: 0xFFFF_FFFF,
    })?;
    owner.write(0x0006_08F4, SYNC_DEADLINE, 4, now.wrapping_add(0xF0))?;
    owner.write(0x0006_08FC, SYNC_POLLS, 4, 0)
}

fn execute_timeout_60964(owner: &mut impl GenericOwner) -> Result<u32, ActorError> {
    let gp1 = hardware_address(owner, 0x0006_0968, GP1_POINTER, GP1)?;
    let _discarded_status = owner.read32(0x0006_0974, gp1)?;
    let queue_write = owner.read32(0x0006_097C, QUEUE_WRITE)?;
    let d2_madr = hardware_address(owner, 0x0006_0984, D2_MADR_POINTER, D2_MADR)?;
    let queue_read = owner.read32(0x0006_098C, QUEUE_READ)?;
    let dma2_madr = owner.read32(0x0006_0990, d2_madr)?;
    let d2_chcr = hardware_address(owner, 0x0006_09A0, D2_CHCR_POINTER, D2_CHCR)?;
    let gpu_status = owner.read32(0x0006_09A4, gp1)?;
    let dma2_chcr = owner.read32(0x0006_09A8, d2_chcr)?;
    owner.call(Call::TimeoutReport60D9C {
        pc: 0x0006_09AC,
        format: 0x0007_BDC8,
        queue_delta: queue_write.wrapping_sub(queue_read) & 0x3F,
        gpu_status,
        dma2_chcr,
        dma2_madr,
    })?;
    let reset_result = owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_09B4,
        mode: 0,
    })?;
    owner.write(0x0006_09C0, QUEUE_READ, 4, 0)?;
    let cleared_read = owner.read32(0x0006_09C8, QUEUE_READ)?;
    owner.write(0x0006_09D0, SAVED_RESET_RESULT, 4, reset_result)?;
    owner.write(0x0006_09D8, QUEUE_WRITE, 4, cleared_read)?;
    let d2_chcr = hardware_address(owner, 0x0006_09E0, D2_CHCR_POINTER, D2_CHCR)?;
    owner.write(0x0006_09E8, d2_chcr, 4, 0x401)?;
    let dpcr = hardware_address(owner, 0x0006_09F0, DPCR_POINTER, DPCR)?;
    let control = owner.read32(0x0006_09F8, dpcr)?;
    owner.write(0x0006_0A04, dpcr, 4, control | 0x800)?;
    let gp1 = hardware_address(owner, 0x0006_0A0C, GP1_POINTER, GP1)?;
    owner.write(0x0006_0A14, gp1, 4, 0x0200_0000)?;
    let gp1 = hardware_address(owner, 0x0006_0A1C, GP1_POINTER, GP1)?;
    owner.write(0x0006_0A24, gp1, 4, 0x0100_0000)?;
    let reset_result = owner.read32(0x0006_0A2C, SAVED_RESET_RESULT)?;
    owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_0A30,
        mode: reset_result,
    })?;
    Ok(0xFFFF_FFFF)
}

/// Polls the source sync timeout, including the complete recovery side effects.
pub fn execute_sync_poll_60910(owner: &mut impl GenericOwner) -> Result<u32, ActorError> {
    owner.wait_progress(0x60910)?;
    let now = owner.call(Call::VSync60EBC {
        pc: 0x0006_0918,
        mode: 0xFFFF_FFFF,
    })?;
    let deadline = owner.read32(0x0006_0924, SYNC_DEADLINE)?;
    if (deadline as i32) < (now as i32) {
        return execute_timeout_60964(owner);
    }
    let previous = owner.read32(0x0006_0940, SYNC_POLLS)?;
    owner.write(0x0006_0950, SYNC_POLLS, 4, previous.wrapping_add(1))?;
    if 0x000F_0000i32 < previous as i32 {
        execute_timeout_60964(owner)
    } else {
        Ok(0)
    }
}

/// Executes `5F890(ot, length)`: returns `length` on completion, `u32::MAX` on timeout.
///
/// `D6_CHCR = 0x1100_0002` is the `608DC` call's delay-slot store, so DMA starts before the first
/// clock query. Polling retains signed deadline/count comparisons and the complete timeout path.
/// Actual DMA6 traversal, linked-list writes and device completion remain on the MMIO owner.
pub fn execute_clear_ot_dma_5f890(
    owner: &mut impl GenericOwner,
    ot: u32,
    length: u32,
) -> Result<u32, ActorError> {
    let dpcr = hardware_address(owner, 0x0005_F8A0, DPCR_POINTER, DPCR)?;
    let control = owner.read32(0x0005_F8AC, dpcr)?;
    owner.write(0x0005_F8B8, dpcr, 4, control | 0x0800_0000)?;
    let d6_chcr = hardware_address(owner, 0x0005_F8C0, D6_CHCR_POINTER, D6_CHCR)?;
    owner.write(0x0005_F8C8, d6_chcr, 4, 0)?;
    let d6_madr = hardware_address(owner, 0x0005_F8D8, D6_MADR_POINTER, D6_MADR)?;
    let last = ot.wrapping_add(length.wrapping_shl(2).wrapping_sub(4));
    owner.write(0x0005_F8E0, d6_madr, 4, last)?;
    let d6_bcr = hardware_address(owner, 0x0005_F8E8, D6_BCR_POINTER, D6_BCR)?;
    owner.write(0x0005_F8F0, d6_bcr, 4, length)?;
    let d6_chcr = hardware_address(owner, 0x0005_F8F8, D6_CHCR_POINTER, D6_CHCR)?;
    owner.write(0x0005_F904, d6_chcr, 4, 0x1100_0002)?;
    execute_sync_start_608dc(owner)?;

    let d6_chcr = hardware_address(owner, 0x0005_F90C, D6_CHCR_POINTER, D6_CHCR)?;
    let mut control = owner.read32(0x0005_F914, d6_chcr)?;
    while control & DMA_ACTIVE != 0 {
        if execute_sync_poll_60910(owner)? != 0 {
            // BNEZ 5F934 executes ADDIU v0, zero, -1 in its delay slot.
            return Ok(u32::MAX);
        }
        let d6_chcr = hardware_address(owner, 0x0005_F940, D6_CHCR_POINTER, D6_CHCR)?;
        control = owner.read32(0x0005_F948, d6_chcr)?;
    }
    Ok(length)
}

/// Executes complete `5EB08(ot)` through the initialized `60154` draw-queue boundary.
///
/// The diagnostic target is checked before its indirect call. Dispatch entries are loaded after
/// that diagnostic, in source order `table+0x18` then `table+8`. The backend's `v0` is discarded
/// because this wrapper's parent does not consume it.
pub fn execute_draw_ot_5eb08(owner: &mut impl GenericOwner, ot: u32) -> Result<(), ActorError> {
    if owner.read8(0x0005_EB0C, STATUS)? >= 2 {
        let target = owner.read32(0x0005_EB34, ERROR_CALLBACK)?;
        if target != REPORT_TARGET {
            return unsupported(format!(
                "startup GPU transfer draw report target {target:#x} at 0x5eb34, expected {REPORT_TARGET:#x}"
            ));
        }
        owner.call(Call::DrawReport60D9C {
            pc: 0x0005_EB3C,
            format: 0x0007_BD68,
            ot,
        })?;
    }
    let table = owner.read32(0x0005_EB4C, DISPATCH_POINTER)?;
    let callback = owner.read32(0x0005_EB54, table.wrapping_add(0x18))?;
    let target = owner.read32(0x0005_EB58, table.wrapping_add(8))?;
    if target != DRAW_TARGET {
        return unsupported(format!(
            "startup GPU transfer draw target {target:#x} at 0x5eb58, expected {DRAW_TARGET:#x}"
        ));
    }
    if callback != DRAW_CALLBACK {
        return unsupported(format!(
            "startup GPU transfer draw callback {callback:#x} at 0x5eb54, expected {DRAW_CALLBACK:#x}"
        ));
    }
    owner.call(Call::DrawQueue60154 {
        pc: 0x0005_EB60,
        callback,
        ot,
        argument2: 0,
        argument3: 0,
    })?;
    Ok(())
}
