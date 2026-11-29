//! Reached DMA3 device-to-CPU transfer. The channel belongs to the actual Drive FIFO owner.
use super::{Drive, Event, SectorSource};
use std::rc::Rc;
const MADR: u32 = 0x1F8010B0;
const BCR: u32 = 0x1F8010B4;
const CHCR: u32 = 0x1F8010B8;
/// Required destination view of actual native CPU allocations; no RAM/reference-output substitute.
pub trait DmaDestination {
    /// Actual destination validation or write failure, retaining any completed destination prefix.
    type Error;
    /// Writes the given FIFO bytes at the normalized 24-bit address.
    fn write_cd_bytes(&mut self, address: u32, bytes: &[u8]) -> Result<(), Self::Error>;
}
/// DMA3 state or unsupported-variant failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaFault {
    /// A previous stateful operation failed.
    Terminal,
    /// Address is outside DMA3.
    Address(u32),
    /// No reaching writer established this register.
    Missing(u32),
    /// A pending/ready job forbids another register mutation.
    Busy,
    /// Only the reached manual device-to-CPU control word is supported.
    UnsupportedControl(u32),
    /// Only the SDK's high block field of one is established.
    UnsupportedBlock(u32),
    /// Destination is not word aligned.
    Alignment(u32),
    /// FIFO generation, cursor or enabled length changed after arm.
    FifoChanged,
    /// A ready completion must be consumed before further progress.
    Ready,
    /// Completion capability belongs to a different Drive owner.
    ForeignCompletion,
    /// No matching ready completion exists.
    StaleCompletion,
    /// The next unique transfer generation is exhausted.
    Generation,
}
/// Actual DMA progress failure; destination failures do not become successful completion.
#[derive(Debug, PartialEq, Eq)]
pub enum DmaError<E> {
    /// Channel state rejected the operation.
    Channel(DmaFault),
    /// Actual native CPU destination rejected the write.
    Destination(E),
}
/// Source register and physical transfer diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum DmaEvent {
    /// Completed source register store, even if subsequent validation fails.
    Write {
        /// Source instruction.
        pc: u32,
        /// Actual register.
        address: u32,
        /// Stored value, after the MADR 24-bit mask.
        value: u32,
    },
    /// Actual pending transfer captured this FIFO lifetime and cursor.
    Armed {
        /// Unique transfer generation.
        generation: u64,
        /// Actual buffer generation.
        sector: u64,
        /// Cursor in the currently enabled sector.
        offset: usize,
        /// Normalized destination address.
        address: u32,
    },
    /// CPU destination accepted the actual FIFO bytes; cursor then advanced by this size.
    Payload {
        /// Unique transfer generation.
        generation: u64,
        /// Normalized destination address.
        address: u32,
        /// Actual copied byte count, capped at available FIFO bytes.
        bytes: usize,
    },
    /// Physical busy bit cleared. MADR and BCR retain the actual written values.
    Complete {
        /// Unique transfer generation.
        generation: u64,
        /// Actual resulting CHCR.
        chcr: u32,
    },
}
#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Pending {
    generation: u64,
    sector: u64,
    cursor: usize,
    visible: usize,
    address: u32,
    requested: usize,
}
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub(super) struct Channel {
    owner: Rc<()>,
    madr: Option<u32>,
    bcr: Option<u32>,
    chcr: Option<u32>,
    pending: Option<Pending>,
    ready: Option<Completed>,
    next: u64,
}
impl Channel {
    pub(super) fn new() -> Self {
        Self {
            owner: Rc::new(()),
            madr: None,
            bcr: None,
            chcr: None,
            pending: None,
            ready: None,
            next: 1,
        }
    }
}
/// Move-only completion capability bound to this actual Drive and DMA3 lifetime.
#[derive(Debug)]
pub struct DmaCompletion {
    owner: Rc<()>,
    result: Completed,
}
/// Completed transfer information, available only after consuming its matching capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Completed {
    /// Unique transfer generation.
    pub generation: u64,
    /// Buffer generation supplying the actual payload.
    pub sector: u64,
    /// Original FIFO cursor.
    pub offset: usize,
    /// Normalized destination address.
    pub address: u32,
    /// Actual completed byte count.
    pub bytes: usize,
}
/// Progress is driven by actual pending work, without inferred elapsed CPU/disc time.
#[derive(Debug)]
pub enum DmaProgress {
    /// No pending transfer.
    Idle,
    /// Actual DPCR channel-3 enable is clear.
    Blocked,
    /// Payload and busy clear completed. The composition must consume and latch its DMA interrupt.
    Completed(DmaCompletion),
}
impl<S: SectorSource> Drive<S> {
    /// Reads actual DMA3 registers without advancing the FIFO or creating completion events.
    pub fn dma_read_word(&self, address: u32) -> Result<u32, DmaFault> {
        match address {
            MADR => self.dma.madr,
            BCR => self.dma.bcr,
            CHCR => self.dma.chcr,
            _ => return Err(DmaFault::Address(address)),
        }
        .ok_or(DmaFault::Missing(address))
    }
    /// Stores a source word and arms CHCR's reached variant against this exact FIFO lifetime.
    pub fn dma_write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), DmaFault> {
        if self.terminal {
            return Err(DmaFault::Terminal);
        }
        let value = if address == MADR {
            value & 0xFFFFFF
        } else {
            value
        };
        match address {
            MADR => self.dma.madr = Some(value),
            BCR => self.dma.bcr = Some(value),
            CHCR => self.dma.chcr = Some(value),
            _ => return Err(DmaFault::Address(address)),
        }
        self.events
            .push(Event::Dma(DmaEvent::Write { pc, address, value }));
        let result = (|| {
            if self.dma.pending.is_some() || self.dma.ready.is_some() {
                return Err(DmaFault::Busy);
            }
            if address != CHCR {
                return Ok(());
            }
            if value != 0x11000000 {
                return Err(DmaFault::UnsupportedControl(value));
            }
            let address = self.dma.madr.ok_or(DmaFault::Missing(MADR))?;
            if address & 3 != 0 {
                return Err(DmaFault::Alignment(address));
            }
            let bcr = self.dma.bcr.ok_or(DmaFault::Missing(BCR))?;
            if bcr >> 16 != 1 {
                return Err(DmaFault::UnsupportedBlock(bcr));
            }
            let requested = if bcr & 0xFFFF == 0 {
                usize::MAX
            } else {
                ((bcr & 0xFFFF) * 4) as usize
            };
            let generation = self.dma.next;
            self.dma.next = generation.checked_add(1).ok_or(DmaFault::Generation)?;
            self.dma.pending = Some(Pending {
                generation,
                sector: self.generation,
                cursor: self.cursor,
                visible: self.visible,
                address,
                requested,
            });
            self.events.push(Event::Dma(DmaEvent::Armed {
                generation,
                sector: self.generation,
                offset: self.cursor,
                address,
            }));
            Ok(())
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Copies actual FIFO bytes into the native destination, then clears busy and creates one token.
    /// A failed destination preserves its own write prefix and leaves the FIFO cursor unconsumed.
    pub fn dma_progress<D: DmaDestination>(
        &mut self,
        dpcr: u32,
        destination: &mut D,
    ) -> Result<DmaProgress, DmaError<D::Error>> {
        if self.terminal {
            return Err(DmaError::Channel(DmaFault::Terminal));
        }
        if self.dma.ready.is_some() {
            return Err(DmaError::Channel(DmaFault::Ready));
        }
        let Some(pending) = self.dma.pending.as_ref() else {
            return Ok(DmaProgress::Idle);
        };
        if dpcr & 0x8000 == 0 {
            return Ok(DmaProgress::Blocked);
        }
        let result = (|| {
            if pending.sector != self.generation
                || pending.cursor != self.cursor
                || pending.visible != self.visible
            {
                return Err(DmaError::Channel(DmaFault::FifoChanged));
            }
            let bytes = pending
                .requested
                .min(self.visible.saturating_sub(self.cursor));
            let end = self
                .cursor
                .checked_add(bytes)
                .ok_or(DmaError::Channel(DmaFault::FifoChanged))?;
            let payload = self
                .data
                .get(self.cursor..end)
                .ok_or(DmaError::Channel(DmaFault::FifoChanged))?;
            destination
                .write_cd_bytes(pending.address, payload)
                .map_err(DmaError::Destination)?;
            self.cursor = end;
            if bytes != 0 && self.cursor == self.visible {
                self.data_requested = false;
            }
            let completed = Completed {
                generation: pending.generation,
                sector: pending.sector,
                offset: pending.cursor,
                address: pending.address,
                bytes,
            };
            self.events.push(Event::Dma(DmaEvent::Payload {
                generation: pending.generation,
                address: pending.address,
                bytes,
            }));
            let chcr = self
                .dma
                .chcr
                .ok_or(DmaError::Channel(DmaFault::Missing(CHCR)))?
                & !0x01000000;
            self.dma.chcr = Some(chcr);
            self.events.push(Event::Dma(DmaEvent::Complete {
                generation: pending.generation,
                chcr,
            }));
            self.dma.ready = Some(completed);
            Ok(DmaProgress::Completed(DmaCompletion {
                owner: Rc::clone(&self.dma.owner),
                result: completed,
            }))
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Consumes one matching completion before the composition changes shared DICR/I_STAT.
    pub fn dma_consume(&mut self, completion: DmaCompletion) -> Result<Completed, DmaFault> {
        if self.terminal {
            return Err(DmaFault::Terminal);
        }
        if !Rc::ptr_eq(&self.dma.owner, &completion.owner) {
            return Err(DmaFault::ForeignCompletion);
        }
        if self.dma.ready != Some(completion.result) {
            return Err(DmaFault::StaleCompletion);
        }
        self.dma.ready = None;
        self.dma.pending = None;
        Ok(completion.result)
    }
}
