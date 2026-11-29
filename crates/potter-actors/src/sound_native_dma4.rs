//! Bounded physical DMA4 Main RAM to SPU Sync1 transfers.
//!
//! Register stores arm a pending input; only explicit progress copies payload and creates a
//! completion capability. DICR/I_STAT, interrupt callbacks and timing remain outside this module.
use crate::sound_spu_device::{Error as SpuError, LogicalSpu};
use std::rc::Rc;

/// DMA4 memory address register.
pub const MADR: u32 = 0x1F80_10C0;
/// DMA4 block control register.
pub const BCR: u32 = 0x1F80_10C4;
/// DMA4 channel control register.
pub const CHCR: u32 = 0x1F80_10C8;
/// The only reached channel-control variant.
pub const SUPPORTED_CHCR: u32 = 0x0100_0201;
/// Original block size in 32-bit words.
pub const BLOCK_WORDS: u32 = 0x10;
/// Original block size in bytes.
pub const BLOCK_BYTES: u32 = BLOCK_WORDS * 4;
/// Largest block count produced by the reached 0x7EFF0-byte SDK request cap.
pub const MAX_BLOCKS: u32 = 0x1FC0;
/// Largest reached rounded transfer, 8128 blocks of 64 bytes.
pub const MAX_TRANSFER_BYTES: u32 = MAX_BLOCKS * BLOCK_BYTES;
const CHCR_BUSY: u32 = 0x0100_0000;
const DPCR_SPU_ENABLE: u32 = 1 << 19;

/// Actual source view supplied by the caller's native owner.
#[derive(Clone, Copy, Debug)]
pub struct Source<'a> {
    /// Original guest address, including an optional KSEG high byte.
    pub address: u32,
    /// Independently valid source bytes; unknown bytes are never replaced by zero.
    pub bytes: &'a [Option<u8>],
}

/// Completed source stores and physical transfer effects.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A source register store completed, before any arm validation failure.
    SourceWrite {
        /// Original instruction supplied by the SDK device adapter.
        pc: u32,
        /// Actual DMA4 register.
        address: u32,
        /// Stored value after the register's 24-bit MADR mask where applicable.
        value: u32,
    },
    /// A checked immutable input became pending.
    Armed {
        /// Native transfer generation.
        generation: u64,
        /// Normalized 24-bit source address.
        source: u32,
        /// SPU destination captured at arm.
        destination: u32,
        /// Full rounded transfer length.
        bytes: u32,
    },
    /// Actual SPU payload was copied before completion latches.
    PayloadCopied {
        /// Native transfer generation.
        generation: u64,
        /// Original SPU destination.
        destination: u32,
        /// Copied byte count.
        bytes: u32,
        /// Wrapped SPU cursor after the copy.
        next: u32,
    },
    /// Physical MADR/BCR/CHCR completion updates completed.
    RegistersCompleted {
        /// Native transfer generation.
        generation: u64,
        /// Advanced 24-bit MADR.
        madr: u32,
        /// BCR with a zero high block count.
        bcr: u32,
        /// CHCR with busy clear.
        chcr: u32,
    },
}

/// Channel failure with the completed source-write or payload prefix retained.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A previous stateful operation failed.
    Terminal,
    /// Register is outside bounded DMA4.
    Address {
        /// Rejected source access.
        pc: u32,
        /// Rejected register address.
        address: u32,
    },
    /// No source writer established this register.
    Missing {
        /// Consuming source access.
        pc: u32,
        /// Register without a writer.
        address: u32,
    },
    /// A register store arrived while an old job was pending or ready.
    Busy,
    /// Direction, count, alignment or another nonreached variant.
    UnsupportedChcr(u32),
    /// The bounded Sync1 block configuration is unsupported; zero fields are 64K hardware counts.
    UnsupportedBcr(u32),
    /// The guest address high byte is outside direct/KSEG views supported by this source adapter.
    UnsupportedAddress(u32),
    /// MADR or source view is not word-aligned.
    UnalignedAddress(u32),
    /// Source view and normalized MADR do not identify the same actual input.
    SourceIdentity {
        /// Normalized MADR.
        madr: u32,
        /// Normalized source view address.
        source: u32,
    },
    /// The requested source span crosses its 24-bit or guest-u32 address boundary.
    SourceSpan {
        /// Original source view address.
        address: u32,
        /// Requested transfer bytes.
        bytes: u32,
    },
    /// No actual source view accompanied a valid CHCR start.
    SourceRequired,
    /// Source view is shorter than the full rounded transfer.
    SourceTruncated {
        /// Required rounded bytes.
        required: u32,
        /// Actual supplied bytes.
        actual: usize,
    },
    /// A required source byte has no reaching writer.
    UnknownSourceByte {
        /// First unknown byte index.
        index: u32,
    },
    /// Native input storage could not be reserved.
    Allocation,
    /// SPU cursor has no reaching writer at arm.
    MissingCursor,
    /// A different SPU cursor was installed between arm and progress.
    CursorChanged {
        /// Cursor captured at arm.
        expected: u32,
        /// Cursor at progress.
        actual: u32,
    },
    /// Actual SPU payload operation failed.
    Spu(SpuError),
    /// A completion is already ready; another token cannot be generated.
    Ready,
    /// Native generation is exhausted.
    GenerationExhausted,
    /// Completion belongs to another channel owner.
    ForeignCompletion,
    /// No matching ready completion remains.
    StaleCompletion,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Stage {
    Idle,
    Armed,
    Ready,
    Failed,
}

#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Pending {
    generation: u64,
    source: u32,
    destination: u32,
    bytes: Vec<u8>,
}

/// One-shot completion capability. It is intentionally not Clone.
#[derive(Debug)]
pub struct Completion {
    owner: Rc<()>,
    generation: u64,
    bytes: u32,
    destination: u32,
}

impl Completion {
    /// Native transfer generation.
    pub const fn generation(&self) -> u64 {
        self.generation
    }
    /// Completed transfer byte count.
    pub const fn bytes(&self) -> u32 {
        self.bytes
    }
    /// Original SPU destination.
    pub const fn destination(&self) -> u32 {
        self.destination
    }
}

/// Progress without duplicating completion capabilities.
#[derive(Debug)]
pub enum Progress {
    /// No pending transfer.
    Idle,
    /// DPCR master enable is clear; no cursor or payload effect occurred.
    Blocked,
    /// Payload and physical registers completed; root must consume this token before another job.
    Completed(Completion),
}

/// Plain completion information returned after the one-shot token is consumed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completed {
    /// Native transfer generation.
    pub generation: u64,
    /// Normalized 24-bit source address.
    pub source: u32,
    /// Original SPU destination.
    pub destination: u32,
    /// Completed byte count.
    pub bytes: u32,
}

/// Move-only physical DMA4 owner.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Channel {
    identity: Rc<()>,
    madr: Option<u32>,
    bcr: Option<u32>,
    chcr: Option<u32>,
    pending: Option<Pending>,
    ready: Option<u64>,
    stage: Stage,
    next_generation: u64,
}

impl Default for Channel {
    fn default() -> Self {
        Self::new()
    }
}

impl Channel {
    /// Creates registers with unknown values and no transfer history.
    pub fn new() -> Self {
        Self {
            identity: Rc::new(()),
            madr: None,
            bcr: None,
            chcr: None,
            pending: None,
            ready: None,
            stage: Stage::Idle,
            next_generation: 1,
        }
    }

    /// Pure register read; it never arms or completes a transfer.
    pub fn read_word(&self, pc: u32, address: u32) -> Result<u32, Error> {
        match address {
            MADR => self.madr,
            BCR => self.bcr,
            CHCR => self.chcr,
            _ => return Err(Error::Address { pc, address }),
        }
        .ok_or(Error::Missing { pc, address })
    }

    /// Current pending byte count, retained for diagnostics after a failed new arm.
    pub fn pending_bytes(&self) -> Option<usize> {
        self.pending.as_ref().map(|pending| pending.bytes.len())
    }

    /// Current pending generation, including a ready completion.
    pub const fn pending_generation(&self) -> Option<u64> {
        match self.pending.as_ref() {
            Some(pending) => Some(pending.generation),
            None => None,
        }
    }

    /// Performs an actual source register store and, for CHCR, arms only the supported write variant.
    pub fn write_word(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        source: Option<Source<'_>>,
        spu: &LogicalSpu,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if self.stage == Stage::Failed {
            return Err(Error::Terminal);
        }
        let stored = if address == MADR {
            value & 0x00FF_FFFF
        } else {
            value
        };
        match address {
            MADR => self.madr = Some(stored),
            BCR => self.bcr = Some(stored),
            CHCR => self.chcr = Some(stored),
            _ => return Err(Error::Address { pc, address }),
        }
        observe(Event::SourceWrite {
            pc,
            address,
            value: stored,
        });
        if matches!(address, MADR | BCR) && self.pending.is_some() {
            self.stage = Stage::Failed;
            return Err(Error::Busy);
        }
        if address != CHCR {
            return Ok(());
        }
        let result = self.arm(value, source, spu, observe);
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    /// Copies the pending payload and produces one owner-bound completion capability.
    pub fn progress(
        &mut self,
        spu: &mut LogicalSpu,
        dpcr: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<Progress, Error> {
        if self.stage == Stage::Failed {
            return Err(Error::Terminal);
        }
        if self.stage == Stage::Ready {
            return Err(Error::Ready);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Ok(Progress::Idle);
        };
        if dpcr & DPCR_SPU_ENABLE == 0 {
            return Ok(Progress::Blocked);
        }
        let generation = pending.generation;
        let result = (|| {
            let actual = spu.transfer_address().ok_or(Error::MissingCursor)?;
            if actual != pending.destination {
                return Err(Error::CursorChanged {
                    expected: pending.destination,
                    actual,
                });
            }
            let next = spu.dma_write(&pending.bytes).map_err(Error::Spu)?;
            observe(Event::PayloadCopied {
                generation,
                destination: pending.destination,
                bytes: u32::try_from(pending.bytes.len()).unwrap_or(u32::MAX),
                next,
            });
            let madr = self
                .madr
                .ok_or(Error::Missing {
                    pc: 0,
                    address: MADR,
                })?
                .wrapping_add(u32::try_from(pending.bytes.len()).unwrap_or(u32::MAX))
                & 0x00FF_FFFF;
            let bcr = self.bcr.ok_or(Error::Missing {
                pc: 0,
                address: BCR,
            })? & 0x0000_FFFF;
            let chcr = self.chcr.ok_or(Error::Missing {
                pc: 0,
                address: CHCR,
            })? & !CHCR_BUSY;
            self.madr = Some(madr);
            self.bcr = Some(bcr);
            self.chcr = Some(chcr);
            observe(Event::RegistersCompleted {
                generation,
                madr,
                bcr,
                chcr,
            });
            self.ready = Some(generation);
            self.stage = Stage::Ready;
            Ok(Progress::Completed(Completion {
                owner: Rc::clone(&self.identity),
                generation,
                bytes: u32::try_from(pending.bytes.len()).unwrap_or(u32::MAX),
                destination: pending.destination,
            }))
        })();
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    /// Consumes a matching one-shot token and clears Ready before root raises DICR/I_STAT.
    pub fn consume(&mut self, completion: Completion) -> Result<Completed, Error> {
        if self.stage == Stage::Failed {
            return Err(Error::Terminal);
        }
        if self.stage != Stage::Ready {
            return Err(Error::StaleCompletion);
        }
        if self.ready != Some(completion.generation) {
            return Err(Error::StaleCompletion);
        }
        if !Rc::ptr_eq(&self.identity, &completion.owner) {
            return Err(Error::ForeignCompletion);
        }
        let pending = self.pending.as_ref().ok_or(Error::StaleCompletion)?;
        let completed = Completed {
            generation: pending.generation,
            source: pending.source,
            destination: pending.destination,
            bytes: u32::try_from(pending.bytes.len()).unwrap_or(u32::MAX),
        };
        self.pending = None;
        self.ready = None;
        self.stage = Stage::Idle;
        Ok(completed)
    }

    fn arm(
        &mut self,
        chcr: u32,
        source: Option<Source<'_>>,
        spu: &LogicalSpu,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if self.pending.is_some() {
            return Err(Error::Busy);
        }
        if chcr != SUPPORTED_CHCR {
            return Err(Error::UnsupportedChcr(chcr));
        }
        let bcr = self.bcr.ok_or(Error::Missing {
            pc: 0,
            address: BCR,
        })?;
        let blocks = bcr >> 16;
        if bcr & 0xFFFF != BLOCK_WORDS || blocks == 0 || blocks > MAX_BLOCKS {
            return Err(Error::UnsupportedBcr(bcr));
        }
        let madr = self.madr.ok_or(Error::Missing {
            pc: 0,
            address: MADR,
        })?;
        if madr & 3 != 0 {
            return Err(Error::UnalignedAddress(madr));
        }
        let source = source.ok_or(Error::SourceRequired)?;
        let source_address = normalize(source.address)?;
        if source_address & 3 != 0 {
            return Err(Error::UnalignedAddress(source_address));
        }
        if source_address != madr {
            return Err(Error::SourceIdentity {
                madr,
                source: source_address,
            });
        }
        let bytes = blocks
            .checked_mul(BLOCK_BYTES)
            .ok_or(Error::UnsupportedBcr(bcr))?;
        if bytes > MAX_TRANSFER_BYTES {
            return Err(Error::UnsupportedBcr(bcr));
        }
        if u64::from(source_address) + u64::from(bytes) > 0x0100_0000
            || u64::from(source.address) + u64::from(bytes) > 0x1_0000_0000
        {
            return Err(Error::SourceSpan {
                address: source.address,
                bytes,
            });
        }
        if source.bytes.len() < usize::try_from(bytes).unwrap_or(usize::MAX) {
            return Err(Error::SourceTruncated {
                required: bytes,
                actual: source.bytes.len(),
            });
        }
        let destination = spu.transfer_address().ok_or(Error::MissingCursor)?;
        let generation = self.next_generation;
        let following = generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let mut payload = Vec::new();
        payload
            .try_reserve_exact(usize::try_from(bytes).map_err(|_| Error::Allocation)?)
            .map_err(|_| Error::Allocation)?;
        for (index, byte) in source
            .bytes
            .iter()
            .take(usize::try_from(bytes).map_err(|_| Error::Allocation)?)
            .enumerate()
        {
            let Some(byte) = byte else {
                return Err(Error::UnknownSourceByte {
                    index: u32::try_from(index).unwrap_or(u32::MAX),
                });
            };
            payload.push(*byte);
        }
        self.next_generation = following;
        self.pending = Some(Pending {
            generation,
            source: madr,
            destination,
            bytes: payload,
        });
        self.ready = None;
        self.stage = Stage::Armed;
        observe(Event::Armed {
            generation,
            source: madr,
            destination,
            bytes,
        });
        Ok(())
    }
}

fn normalize(address: u32) -> Result<u32, Error> {
    match address >> 24 {
        0x00 | 0x80 | 0xA0 => Ok(address & 0x00FF_FFFF),
        _ => Err(Error::UnsupportedAddress(address)),
    }
}
