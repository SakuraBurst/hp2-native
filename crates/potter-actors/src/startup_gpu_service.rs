//! Native GPU queue pump `60404`, draw synchronization `607A0` and wrapper `5E5DC`.
//!
//! Every scalar and MMIO access retains its source PC on one [`GenericOwner`]. Nested callbacks,
//! interrupt-mask exchanges and the existing synchronization ports are explicit typed calls; this
//! component does not acknowledge a device, register a callback or fabricate a successful wait.

use crate::ActorError;

const ERROR_CALLBACK: u32 = 0x0007_4A7C;
const DISPATCH_POINTER: u32 = 0x0007_4A78;
const STATUS: u32 = 0x0007_4A82;
const SUBMISSION_ACTIVE: u32 = 0x0007_4A88;
const SUBMISSION_PENDING: u32 = 0x0007_4A8C;
const GP1_POINTER: u32 = 0x0007_4B88;
const D2_CHCR_POINTER: u32 = 0x0007_4B94;
const QUEUE_WRITE: u32 = 0x0007_4BA8;
const QUEUE_READ: u32 = 0x0007_4BAC;
const SAVED_RESET_RESULT: u32 = 0x0007_4BB4;
const QUEUE_RECORDS: u32 = 0x0008_7D04;
const QUEUE_STRIDE: u32 = 96;
const GP1: u32 = 0x1F80_1814;
const D2_CHCR: u32 = 0x1F80_10A8;
const CALLBACK_TARGET: u32 = 0x0006_00B8;
const SYNC_TARGET: u32 = 0x0006_07A0;
const REPORT_TARGET: u32 = 0x0006_0D9C;
const DMA_ACTIVE: u32 = 0x0100_0000;
const GP1_READY: u32 = 0x0400_0000;

/// Required nested operations with their exact source call sites and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Existing synchronization initializer `608DC`.
    SyncStart608DC {
        /// Source `jal 608DC`.
        pc: u32,
    },
    /// Existing synchronization poll `60910`; nonzero selects the timeout return.
    SyncPoll60910 {
        /// Source `jal 60910`.
        pc: u32,
    },
    /// Complete queue service `60404` required by `607A0`.
    Service60404 {
        /// Source `jal 60404`.
        pc: u32,
    },
    /// Actual `5DE30(mode)` LHU/SH interrupt-mask exchange.
    InterruptMask5DE30 {
        /// Source `jal 5DE30`.
        pc: u32,
        /// Source `a0`.
        mode: u32,
    },
    /// Actual `5DD8C(2, 0)` registration on the almost-full pump path.
    RegisterCallback5DD8C {
        /// Source `jal 5DD8C`.
        pc: u32,
        /// Source `a0`, exactly two here.
        kind: u32,
        /// Source `a1`, exactly zero here.
        callback: u32,
    },
    /// Actual nested `600B8(ot, payload)` record or pending callback.
    Callback600B8 {
        /// Source indirect call `60554` or `6062C`.
        pc: u32,
        /// Source `a0`, loaded from a record or from the pending callback pointer.
        ot: u32,
        /// Source `a1` for a record callback. The pending path does not establish `a1`.
        payload: Option<u32>,
    },
    /// Optional `60D9C(format, mode)` diagnostic in wrapper `5E5DC`.
    Report60D9C {
        /// Source indirect call `5E610`.
        pc: u32,
        /// Source format string at `7BCC4`.
        format: u32,
        /// Original wrapper argument passed as `a1`.
        mode: u32,
    },
    /// Complete table-selected `607A0(mode)` draw synchronization.
    Sync607A0 {
        /// Source indirect call `5E62C`.
        pc: u32,
        /// Original wrapper argument passed as `a0`.
        mode: u32,
    },
}

impl Call {
    /// Guest PC of the source nested call.
    pub const fn pc(self) -> u32 {
        match self {
            Self::SyncStart608DC { pc }
            | Self::SyncPoll60910 { pc }
            | Self::Service60404 { pc }
            | Self::InterruptMask5DE30 { pc, .. }
            | Self::RegisterCallback5DD8C { pc, .. }
            | Self::Callback600B8 { pc, .. }
            | Self::Report60D9C { pc, .. }
            | Self::Sync607A0 { pc, .. } => pc,
        }
    }
}

/// Actual scalar, queue and MMIO owner plus required nested machine services.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes the reached image callback on the actual copied queue rectangle.
    fn image_callback(
        &mut self,
        _pc: u32,
        _rectangle: u32,
        _pixels: u32,
    ) -> Result<u32, ActorError> {
        unsupported("startup GPU image callback owner missing".into())
    }
    /// Executes `5F970` on the queued rectangle and its packed color argument.
    fn fill_callback(&mut self, _pc: u32, _rectangle: u32, _color: u32) -> Result<u32, ActorError> {
        unsupported("startup GPU fill callback owner missing".into())
    }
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
            "startup GPU service pointer {pointer:#x} at {pc:#x}: {actual:#x}, expected {expected:#x}"
        ));
    }
    Ok(actual)
}

fn queue_record(slot: u32) -> u32 {
    QUEUE_RECORDS.wrapping_add(slot.wrapping_mul(QUEUE_STRIDE))
}

fn require_record_callback(target: u32) -> Result<(), ActorError> {
    if matches!(target, CALLBACK_TARGET | 0x5FBA0 | 0x5F970) {
        Ok(())
    } else {
        unsupported(format!(
            "startup GPU service record callback {target:#x} at 0x6054c, expected {CALLBACK_TARGET:#x}"
        ))
    }
}

/// Executes complete `60404` and returns its actual final `v0`.
///
/// The initial DMA-active exit returns one from the `6042C` branch delay slot. Ring slots have
/// 96-byte stride. The three callback operands use their own source `QUEUE_READ` loads, and the
/// pending callback is rejected unless it is actual `600B8`; no foreign indirect target is called.
pub fn execute_gpu_service_60404(owner: &mut impl GenericOwner) -> Result<u32, ActorError> {
    let d2_chcr = hardware_address(owner, 0x0006_0408, D2_CHCR_POINTER, D2_CHCR)?;
    let busy = owner.read32(0x0006_041C, d2_chcr)? & DMA_ACTIVE;
    if busy != 0 {
        return Ok(1);
    }

    let reset_result = owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_0430,
        mode: 0,
    })?;
    let write = owner.read32(0x0006_043C, QUEUE_WRITE)?;
    let read = owner.read32(0x0006_0444, QUEUE_READ)?;
    owner.write(0x0006_0450, SAVED_RESET_RESULT, 4, reset_result)?;

    if write != read {
        let d2_chcr = hardware_address(owner, 0x0006_0458, D2_CHCR_POINTER, D2_CHCR)?;
        if owner.read32(0x0006_0460, d2_chcr)? & DMA_ACTIVE == 0 {
            loop {
                let read = owner.read32(0x0006_0480, QUEUE_READ)?;
                let write = owner.read32(0x0006_0488, QUEUE_WRITE)?;
                if read.wrapping_add(1) & 0x3F == write
                    && owner.read32(0x0006_04A0, SUBMISSION_PENDING)? == 0
                {
                    owner.call(Call::RegisterCallback5DD8C {
                        pc: 0x0006_04B0,
                        kind: 2,
                        callback: 0,
                    })?;
                }

                let gp1 = hardware_address(owner, 0x0006_04BC, GP1_POINTER, GP1)?;
                let mut status = owner.read32(0x0006_04C4, gp1)?;
                while status & GP1_READY == 0 {
                    status = owner.read32(0x0006_04D8, gp1)?;
                }

                let target_read = owner.read32(0x0006_04F0, QUEUE_READ)?;
                let ot_read = owner.read32(0x0006_04F8, QUEUE_READ)?;
                let ot = owner.read32(0x0006_051C, queue_record(ot_read).wrapping_add(4))?;
                let payload_read = owner.read32(0x0006_0524, QUEUE_READ)?;
                let payload =
                    owner.read32(0x0006_0540, queue_record(payload_read).wrapping_add(8))?;
                let target = owner.read32(0x0006_054C, queue_record(target_read))?;
                require_record_callback(target)?;
                if target == 0x5FBA0 {
                    owner.image_callback(0x60554, ot, payload)?;
                } else if target == 0x5F970 {
                    owner.fill_callback(0x60554, ot, payload)?;
                } else {
                    owner.call(Call::Callback600B8 {
                        pc: 0x0006_0554,
                        ot,
                        payload: Some(payload),
                    })?;
                }

                let read = owner.read32(0x0006_0560, QUEUE_READ)?;
                owner.write(0x0006_0574, QUEUE_READ, 4, read.wrapping_add(1) & 0x3F)?;
                let write = owner.read32(0x0006_057C, QUEUE_WRITE)?;
                let read = owner.read32(0x0006_0584, QUEUE_READ)?;
                if write == read {
                    break;
                }
                let d2_chcr = hardware_address(owner, 0x0006_0598, D2_CHCR_POINTER, D2_CHCR)?;
                if owner.read32(0x0006_05A0, d2_chcr)? & DMA_ACTIVE != 0 {
                    break;
                }
            }
        }
    }

    let reset_result = owner.read32(0x0006_05B8, SAVED_RESET_RESULT)?;
    owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_05BC,
        mode: reset_result,
    })?;
    let write = owner.read32(0x0006_05C8, QUEUE_WRITE)?;
    let read = owner.read32(0x0006_05D0, QUEUE_READ)?;
    if write == read {
        let d2_chcr = hardware_address(owner, 0x0006_05E4, D2_CHCR_POINTER, D2_CHCR)?;
        if owner.read32(0x0006_05EC, d2_chcr)? & DMA_ACTIVE == 0
            && owner.read32(0x0006_0608, SUBMISSION_ACTIVE)? != 0
        {
            let pending = owner.read32(0x0006_0618, SUBMISSION_PENDING)?;
            if pending != 0 {
                owner.write(0x0006_0628, SUBMISSION_ACTIVE, 4, 0)?;
                if pending != CALLBACK_TARGET {
                    return unsupported(format!(
                        "startup GPU service pending callback {pending:#x} at 0x60618, expected {CALLBACK_TARGET:#x}"
                    ));
                }
                owner.call(Call::Callback600B8 {
                    pc: 0x0006_062C,
                    ot: pending,
                    payload: None,
                })?;
            }
        }
    }

    let write = owner.read32(0x0006_0638, QUEUE_WRITE)?;
    let read = owner.read32(0x0006_0640, QUEUE_READ)?;
    Ok(write.wrapping_sub(read) & 0x3F)
}

/// Executes complete `607A0(mode)` through the existing queue and synchronization ports.
///
/// Mode zero waits for an empty queue, inactive DMA2 and ready GP1, returning `u32::MAX` when
/// `60910` is nonzero. Once the queue is empty, its `607FC` device loop never rereads the queue.
/// Nonzero mode pumps a nonempty queue once and returns its original delta, or zero only for an
/// originally empty queue with inactive DMA2 and ready GP1; otherwise one.
pub fn execute_gpu_sync_607a0(owner: &mut impl GenericOwner, mode: u32) -> Result<u32, ActorError> {
    if mode == 0 {
        owner.call(Call::SyncStart608DC { pc: 0x0006_07B0 })?;
        loop {
            let write = owner.read32(0x0006_07DC, QUEUE_WRITE)?;
            let read = owner.read32(0x0006_07E4, QUEUE_READ)?;
            if write == read {
                break;
            }
            owner.call(Call::Service60404 { pc: 0x0006_07C0 })?;
            if owner.call(Call::SyncPoll60910 { pc: 0x0006_07C8 })? != 0 {
                return Ok(u32::MAX);
            }
        }

        loop {
            let d2_chcr = hardware_address(owner, 0x0006_0810, D2_CHCR_POINTER, D2_CHCR)?;
            if owner.read32(0x0006_0818, d2_chcr)? & DMA_ACTIVE == 0 {
                let gp1 = hardware_address(owner, 0x0006_0830, GP1_POINTER, GP1)?;
                if owner.read32(0x0006_0838, gp1)? & GP1_READY != 0 {
                    return Ok(0);
                }
            }
            if owner.call(Call::SyncPoll60910 { pc: 0x0006_07FC })? != 0 {
                return Ok(u32::MAX);
            }
        }
    }

    let write = owner.read32(0x0006_0858, QUEUE_WRITE)?;
    let read = owner.read32(0x0006_0860, QUEUE_READ)?;
    let delta = write.wrapping_sub(read) & 0x3F;
    if delta != 0 {
        owner.call(Call::Service60404 { pc: 0x0006_0878 })?;
    }
    let d2_chcr = hardware_address(owner, 0x0006_0884, D2_CHCR_POINTER, D2_CHCR)?;
    let dma_active = owner.read32(0x0006_088C, d2_chcr)? & DMA_ACTIVE != 0;
    if !dma_active {
        let gp1 = hardware_address(owner, 0x0006_08A4, GP1_POINTER, GP1)?;
        if owner.read32(0x0006_08AC, gp1)? & GP1_READY != 0 {
            return Ok(delta);
        }
    }
    if delta == 0 { Ok(1) } else { Ok(delta) }
}

/// Executes complete `5E5DC(mode)`, including its optional diagnostic and table sync call.
pub fn execute_gpu_sync_5e5dc(owner: &mut impl GenericOwner, mode: u32) -> Result<u32, ActorError> {
    if owner.read8(0x0005_E5E0, STATUS)? >= 2 {
        let target = owner.read32(0x0005_E608, ERROR_CALLBACK)?;
        if target != REPORT_TARGET {
            return unsupported(format!(
                "startup GPU service report target {target:#x} at 0x5e608, expected {REPORT_TARGET:#x}"
            ));
        }
        owner.call(Call::Report60D9C {
            pc: 0x0005_E610,
            format: 0x0007_BCC4,
            mode,
        })?;
    }
    let table = owner.read32(0x0005_E61C, DISPATCH_POINTER)?;
    let target = owner.read32(0x0005_E624, table.wrapping_add(0x3C))?;
    if target != SYNC_TARGET {
        return unsupported(format!(
            "startup GPU service sync target {target:#x} at 0x5e624, expected {SYNC_TARGET:#x}"
        ));
    }
    owner.call(Call::Sync607A0 {
        pc: 0x0005_E62C,
        mode,
    })
}
