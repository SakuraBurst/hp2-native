//! Native GPU queue submission `60154` and its direct DMA2 callback `600B8`.
//!
//! All scalar and MMIO accesses retain their source PCs on one [`GenericOwner`]. Queue storage
//! and hardware pointers must belong to the actual machine owners. Synchronization, queue pumping,
//! reset and callback registration are typed required calls, never fabricated successful no-ops.

use crate::{
    ActorError,
    startup_gpu_upload::{PixelSource, Rectangle},
};

const GP1_POINTER: u32 = 0x0007_4B88;
const D2_MADR_POINTER: u32 = 0x0007_4B8C;
const D2_BCR_POINTER: u32 = 0x0007_4B90;
const D2_CHCR_POINTER: u32 = 0x0007_4B94;
const QUEUE_WRITE: u32 = 0x0007_4BA8;
const QUEUE_READ: u32 = 0x0007_4BAC;
const SAVED_RESET_RESULT: u32 = 0x0007_4BB0;
const STATUS: u32 = 0x0007_4A81;
const SUBMISSION_ACTIVE: u32 = 0x0007_4A88;
const SUBMISSION_PENDING: u32 = 0x0007_4A8C;
const QUEUE_RECORDS: u32 = 0x0008_7D04;
const QUEUE_PAYLOAD: u32 = 0x0008_7D10;
const QUEUE_STRIDE: u32 = 96;
const CALLBACK_TARGET: u32 = 0x0006_00B8;
const QUEUE_SERVICE_TARGET: u32 = 0x0006_0404;
const GP1: u32 = 0x1F80_1814;
const D2_MADR: u32 = 0x1F80_10A0;
const D2_BCR: u32 = 0x1F80_10A4;
const D2_CHCR: u32 = 0x1F80_10A8;
const DMA_ACTIVE: u32 = 0x0100_0000;
const GP1_READY: u32 = 0x0400_0000;

/// Required nested operations with their exact source call sites and arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual synchronization initializer `608DC`.
    SyncStart608DC {
        /// Source `jal 608DC`.
        pc: u32,
    },
    /// Actual synchronization poll `60910`; nonzero selects the timeout return.
    SyncPoll60910 {
        /// Source `jal 60910`.
        pc: u32,
    },
    /// Actual queue service `60404`.
    Service60404 {
        /// Source `jal 60404`.
        pc: u32,
    },
    /// Actual `5DE30(mode)` interrupt-mask exchange.
    InterruptMask5DE30 {
        /// Source `jal 5DE30`.
        pc: u32,
        /// Source `a0`.
        mode: u32,
    },
    /// Actual `5DD8C(2, 60404)` registration made on the queued path.
    RegisterCallback5DD8C {
        /// Source `jal 5DD8C`.
        pc: u32,
        /// Source `a0`, exactly two here.
        kind: u32,
        /// Source `a1`, the queue-service text address.
        callback: u32,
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
            | Self::RegisterCallback5DD8C { pc, .. } => pc,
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
    /// Reads a word used only by the following byte-preserving queue copy.
    fn read_copy_word(&mut self, pc: u32, address: u32) -> Result<[Option<u8>; 4], ActorError> {
        self.read32(pc, address).map(|v| v.to_le_bytes().map(Some))
    }
    /// Copies the four original lanes, including unobserved unknown packet padding.
    fn write_copy_word(
        &mut self,
        pc: u32,
        address: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), ActorError> {
        let bytes = bytes
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                ActorError::Range("unknown queue copy lanes require their owner".into())
            })?;
        self.write(
            pc,
            address,
            4,
            u32::from_le_bytes(
                bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| ActorError::Range("queue copy width".into()))?,
            ),
        )
    }
    /// Executes reached image callback `5FBA0` on this same owner.
    fn image_callback(
        &mut self,
        _pc: u32,
        _rectangle: Rectangle,
        _pixels: u32,
    ) -> Result<u32, ActorError> {
        unsupported("startup GPU image callback owner missing".into())
    }
    /// Executes the callback on its typed source. Caller-local words cannot be replaced by RAM.
    fn image_source_callback(
        &mut self,
        pc: u32,
        rectangle: Rectangle,
        source: PixelSource<'_>,
    ) -> Result<u32, ActorError> {
        match source {
            PixelSource::Memory(pixels) => self.image_callback(pc, rectangle, pixels),
            PixelSource::Local(_) => unsupported("GPU local image callback missing".into()),
        }
    }
    /// Executes `5F970` with the actual rectangle and packed color, not a pixel pointer.
    fn fill_callback(
        &mut self,
        _pc: u32,
        _rectangle: Rectangle,
        _color: u32,
    ) -> Result<u32, ActorError> {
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
            "startup GPU queue pointer {pointer:#x} at {pc:#x}: {actual:#x}, expected {expected:#x}"
        ));
    }
    Ok(actual)
}

fn queue_record(slot: u32) -> u32 {
    QUEUE_RECORDS.wrapping_add(slot.wrapping_mul(QUEUE_STRIDE))
}

fn queue_payload(slot: u32) -> u32 {
    QUEUE_PAYLOAD.wrapping_add(slot.wrapping_mul(QUEUE_STRIDE))
}

/// Executes native `600B8(ot, payload)` and returns its actual final `v0` (DMA2 CHCR address).
///
/// The payload argument is not read by this callback. All four hardware stores are real owner
/// operations; the final CHCR store at `600FC` is the JR delay-slot store.
pub fn execute_callback_600b8(owner: &mut impl GenericOwner, ot: u32) -> Result<u32, ActorError> {
    let gp1 = hardware_address(owner, 0x0006_00C0, GP1_POINTER, GP1)?;
    owner.write(0x0006_00C8, gp1, 4, 0x0400_0002)?;
    let d2_madr = hardware_address(owner, 0x0006_00D0, D2_MADR_POINTER, D2_MADR)?;
    owner.write(0x0006_00D8, d2_madr, 4, ot)?;
    let d2_bcr = hardware_address(owner, 0x0006_00E0, D2_BCR_POINTER, D2_BCR)?;
    owner.write(0x0006_00E8, d2_bcr, 4, 0)?;
    let d2_chcr = hardware_address(owner, 0x0006_00F0, D2_CHCR_POINTER, D2_CHCR)?;
    owner.write(0x0006_00FC, d2_chcr, 4, 0x0100_0401)?;
    Ok(d2_chcr)
}

/// Executes complete `60154(callback, ot, copy_count, payload)` in original branch order.
///
/// The ring has 64 slots of 96 bytes. A nonzero signed byte count selects payload storage and is
/// divided by four toward zero exactly as the MIPS add/shift sequence. The direct callback accepts
/// text targets `600B8`, `5FBA0` and `5F970`; a foreign target fails before callback writes. Queue
/// advancement at `603C0` is completed before entering typed `5DE30`, matching the JAL delay slot.
pub fn execute_gpu_queue_60154(
    owner: &mut impl GenericOwner,
    callback: u32,
    ot: u32,
    copy_count: i32,
    payload: u32,
) -> Result<u32, ActorError> {
    execute_rectangle_queue_60154(owner, callback, Rectangle::Memory(ot), copy_count, payload)
}

/// Queue entry with a typed caller-local rectangle, copied only on the actual queued branch.
/// Local arguments require the original eight-byte copy shape; DrawOT still requires memory.
pub fn execute_rectangle_queue_60154(
    owner: &mut impl GenericOwner,
    callback: u32,
    argument: Rectangle,
    copy_count: i32,
    payload: u32,
) -> Result<u32, ActorError> {
    execute_source_queue_60154(
        owner,
        callback,
        argument,
        copy_count,
        PixelSource::Memory(payload),
    )
}

/// Source queue entry with typed image data. The direct branch can consume a caller-local PIO
/// buffer. A queued local pointer currently fails at its actual `60378` store, preserving the
/// preceding callback registration and rectangle copy; it never writes a fabricated address.
pub fn execute_source_queue_60154(
    owner: &mut impl GenericOwner,
    callback: u32,
    argument: Rectangle,
    copy_count: i32,
    payload: PixelSource<'_>,
) -> Result<u32, ActorError> {
    if matches!(argument, Rectangle::Local(_))
        && (!matches!(callback, 0x5FBA0 | 0x5F970) || copy_count != 8)
    {
        return unsupported(
            "GPU local rectangle requires image/fill callback and eight-byte copy".into(),
        );
    }
    owner.call(Call::SyncStart608DC { pc: 0x0006_0178 })?;

    loop {
        let write = owner.read32(0x0006_01A4, QUEUE_WRITE)?;
        let read = owner.read32(0x0006_01AC, QUEUE_READ)?;
        if write.wrapping_add(1) & 0x3F != read {
            break;
        }
        if owner.call(Call::SyncPoll60910 { pc: 0x0006_0188 })? != 0 {
            return Ok(u32::MAX);
        }
        owner.call(Call::Service60404 { pc: 0x0006_0198 })?;
    }

    let reset_result = owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_01C0,
        mode: 0,
    })?;
    owner.write(0x0006_01D4, SAVED_RESET_RESULT, 4, reset_result)?;
    let status = owner.read8(0x0006_01D8, STATUS)?;
    owner.write(0x0006_01E4, SUBMISSION_ACTIVE, 4, 1)?;

    let direct = if status == 0 {
        true
    } else {
        let write = owner.read32(0x0006_01EC, QUEUE_WRITE)?;
        let read = owner.read32(0x0006_01F4, QUEUE_READ)?;
        if write != read {
            false
        } else {
            let d2_chcr = hardware_address(owner, 0x0006_0208, D2_CHCR_POINTER, D2_CHCR)?;
            if owner.read32(0x0006_0210, d2_chcr)? & DMA_ACTIVE != 0 {
                false
            } else {
                owner.read32(0x0006_0224, SUBMISSION_PENDING)? == 0
            }
        }
    };

    if direct {
        let gp1 = hardware_address(owner, 0x0006_0238, GP1_POINTER, GP1)?;
        while owner.read32(0x0006_0240, gp1)? & GP1_READY == 0 {}
        match (callback, argument) {
            (CALLBACK_TARGET, Rectangle::Memory(ot)) => {
                execute_callback_600b8(owner, ot)?;
            }
            (0x5FBA0, rectangle) => {
                owner.image_source_callback(0x60258, rectangle, payload)?;
            }
            (0x5F970, rectangle) => {
                let PixelSource::Memory(color) = payload else {
                    return unsupported("GPU fill requires a packed color argument".into());
                };
                owner.fill_callback(0x60258, rectangle, color)?;
            }
            _ => {
                return unsupported(format!(
                    "startup GPU queue direct callback {callback:#x} at 0x60258"
                ));
            }
        }
        let mode = owner.read32(0x0006_0264, SAVED_RESET_RESULT)?;
        owner.call(Call::InterruptMask5DE30 {
            pc: 0x0006_0268,
            mode,
        })?;
        return Ok(0);
    }

    owner.call(Call::RegisterCallback5DD8C {
        pc: 0x0006_0280,
        kind: 2,
        callback: QUEUE_SERVICE_TARGET,
    })?;

    if copy_count != 0 {
        let words = if copy_count < 0 {
            copy_count.wrapping_add(3)
        } else {
            copy_count
        } >> 2;
        let mut index = 0i32;
        while index < words {
            let offset = (index as u32).wrapping_shl(2);
            let value = match argument {
                Rectangle::Memory(ot) => owner.read_copy_word(0x602BC, ot.wrapping_add(offset))?,
                local => local
                    .local_word(offset)
                    .ok_or_else(|| {
                        ActorError::Range("local queue rectangle copy exceeds eight bytes".into())
                    })?
                    .to_le_bytes()
                    .map(Some),
            };
            let write = owner.read32(0x0006_02C8, QUEUE_WRITE)?;
            let address = queue_payload(write).wrapping_add((index as u32).wrapping_shl(2));
            owner.write_copy_word(0x0006_02E4, address, value)?;
            index = index.wrapping_add(1);
        }

        let record_write = owner.read32(0x0006_02F4, QUEUE_WRITE)?;
        let payload_write = owner.read32(0x0006_02FC, QUEUE_WRITE)?;
        owner.write(
            0x0006_0330,
            queue_record(record_write).wrapping_add(4),
            4,
            queue_payload(payload_write),
        )?;
    } else {
        let write = owner.read32(0x0006_0338, QUEUE_WRITE)?;
        let Rectangle::Memory(ot) = argument else {
            return unsupported("local queue rectangle without copy".into());
        };
        owner.write(0x0006_0354, queue_record(write).wrapping_add(4), 4, ot)?;
    }

    let write = owner.read32(0x0006_035C, QUEUE_WRITE)?;
    let PixelSource::Memory(payload) = payload else {
        return unsupported(
            "GPU queued caller-local image pointer at60378 requires a retained owner".into(),
        );
    };
    owner.write(0x0006_0378, queue_record(write).wrapping_add(8), 4, payload)?;
    let write = owner.read32(0x0006_0380, QUEUE_WRITE)?;
    owner.write(0x0006_039C, queue_record(write), 4, callback)?;
    let write = owner.read32(0x0006_03A4, QUEUE_WRITE)?;
    let mode = owner.read32(0x0006_03AC, SAVED_RESET_RESULT)?;
    let next = write.wrapping_add(1) & 0x3F;
    owner.write(0x0006_03C0, QUEUE_WRITE, 4, next)?;
    owner.call(Call::InterruptMask5DE30 {
        pc: 0x0006_03BC,
        mode,
    })?;
    owner.call(Call::Service60404 { pc: 0x0006_03C4 })?;
    let write = owner.read32(0x0006_03D0, QUEUE_WRITE)?;
    let read = owner.read32(0x0006_03D8, QUEUE_READ)?;
    Ok(write.wrapping_sub(read) & 0x3F)
}
