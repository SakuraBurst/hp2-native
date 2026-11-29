//! Bounded native DMA6 ordering-table clear channel.
//!
//! Register stores and payload writes follow the pinned PCSX-Redux OTC path. Completion is
//! returned to the machine owner, which alone advances time and owns DPCR, DICR and interrupts.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

/// DMA6 memory address register.
pub const MADR: u32 = 0x1F80_10E0;
/// DMA6 block control register.
pub const BCR: u32 = 0x1F80_10E4;
/// DMA6 channel control register.
pub const CHCR: u32 = 0x1F80_10E8;
/// DPCR bit enabling DMA6, supplied by the shared register owner.
pub const DPCR_ENABLE: u32 = 0x0800_0000;
/// The reached `5F890` start value after the DMA6 writable-bit mask.
pub const SUPPORTED_CHCR: u32 = 0x1100_0002;
/// Largest reached clear-OT request accepted by this bounded component.
pub const MAX_WORDS: u32 = 0x400;
const START_AND_TRIGGER: u32 = 0x1100_0000;
const CHCR_WRITABLE: u32 = 0x5100_0000;
const ADDRESS_MASK: u32 = 0x00FF_FFFF;

/// Bounded main-memory write boundary supplied by the actual machine owner.
pub trait MemoryOwner {
    /// Writes one aligned little-endian word or reports why it was not completed.
    fn write_word(&mut self, address: u32, value: u32) -> Result<(), MemoryError>;
}

/// Typed memory failure; the channel adds the exact transfer prefix and store identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    /// The addressed word is outside owned memory.
    OutOfBounds,
    /// The owner rejected an unaligned word.
    Unaligned,
}

/// Register, arm or payload failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A previous arm or payload failure makes this channel terminal.
    Terminal,
    /// The address is not one of the three DMA6 channel registers.
    Address(u32),
    /// No writer established this register.
    Missing(u32),
    /// A register store attempted to reconfigure or retrigger an active transfer.
    Busy,
    /// A triggered mode other than reached `0x1100_0002` was requested.
    UnsupportedChcr(u32),
    /// The transfer exceeds the reached `0x400`-word (1024) bound.
    UnsupportedCount(u32),
    /// Unaligned MADR is not silently rounded into a supported transfer.
    UnalignedAddress(u32),
    /// Native generation exhausted.
    GenerationExhausted,
    /// A memory store failed after exactly `completed_words` successful payload stores.
    Memory {
        /// Failed normalized guest address.
        address: u32,
        /// Value that was not written.
        value: u32,
        /// Successful reverse-link/terminator stores before this failure.
        completed_words: u32,
        /// Owner failure.
        reason: MemoryError,
    },
}

/// Observable completed channel and payload operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A register store completed, including the DMA6 register masks.
    RegisterWrite {
        /// Register address.
        address: u32,
        /// Stored register value.
        value: u32,
    },
    /// One reverse link completed.
    Link {
        /// Zero-based link index.
        index: u32,
        /// Normalized destination address.
        address: u32,
        /// Written 24-bit link.
        value: u32,
    },
    /// The final ordering-table terminator completed.
    Terminator {
        /// Normalized destination address.
        address: u32,
    },
    /// Payload completed and the pinned `arm + count` delay was armed.
    Armed {
        /// Native transfer generation.
        generation: u64,
        /// Original BCR word count.
        words: u32,
        /// Pinned scheduler delay; zero still requires explicit progress.
        delay: u32,
    },
    /// CHCR completion bits cleared and one completion was returned.
    Completed {
        /// Native transfer generation.
        generation: u64,
        /// Original BCR word count.
        words: u32,
        /// CHCR after clearing bits 24 and 28.
        chcr: u32,
    },
}

/// One completed transfer for the root to latch in shared DICR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Native transfer generation.
    pub generation: u64,
    /// Original BCR word count; the final terminator overwrites the last reverse link.
    pub words: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Stage {
    Idle,
    Active,
    Failed,
}

#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
struct Pending {
    generation: u64,
    words: u32,
    remaining: u32,
}

/// DMA6 register and transfer owner with initially unknown registers.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Channel {
    madr: Option<u32>,
    bcr: Option<u32>,
    chcr: Option<u32>,
    pending: Option<Pending>,
    stage: Stage,
    next_generation: u64,
}

impl Default for Channel {
    fn default() -> Self {
        Self::new()
    }
}

impl Channel {
    /// Creates an idle channel without inventing reset register values.
    pub fn new() -> Self {
        Self {
            madr: None,
            bcr: None,
            chcr: None,
            pending: None,
            stage: Stage::Idle,
            next_generation: 1,
        }
    }

    /// Pure register read: it never advances a transfer or creates a completion.
    pub fn read_word(&self, address: u32) -> Result<u32, Error> {
        match address {
            MADR => self.madr,
            BCR => self.bcr,
            CHCR => self.chcr,
            _ => return Err(Error::Address(address)),
        }
        .ok_or(Error::Missing(address))
    }

    /// Whether an arm or memory failure made this channel terminal.
    pub const fn is_terminal(&self) -> bool {
        matches!(self.stage, Stage::Failed)
    }

    /// Stores a DMA6 register and executes a valid start against actual owner memory.
    ///
    /// DPCR is sampled only for this start. A disabled or trigger-off start remains busy without
    /// payload effects. Arm and payload failures are terminal, so retries cannot duplicate writes.
    pub fn write_word(
        &mut self,
        address: u32,
        value: u32,
        dpcr: u32,
        memory: &mut impl MemoryOwner,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if self.stage == Stage::Failed {
            return Err(Error::Terminal);
        }
        let stored = match address {
            MADR => value & ADDRESS_MASK,
            BCR => value,
            CHCR => (value & CHCR_WRITABLE) | 2,
            _ => return Err(Error::Address(address)),
        };
        match address {
            MADR => self.madr = Some(stored),
            BCR => self.bcr = Some(stored),
            CHCR => self.chcr = Some(stored),
            _ => return Err(Error::Address(address)),
        }
        observe(Event::RegisterWrite {
            address,
            value: stored,
        });
        if self.pending.is_some() {
            self.stage = Stage::Failed;
            return Err(Error::Busy);
        }
        if address != CHCR
            || stored & START_AND_TRIGGER != START_AND_TRIGGER
            || dpcr & DPCR_ENABLE == 0
        {
            return Ok(());
        }
        let result = self.arm(stored, memory, observe);
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    /// Remaining pinned scheduler cycles until the armed completion; inspecting it is pure.
    pub fn completion_delay(&self) -> Option<u32> {
        if self.stage != Stage::Active {
            return None;
        }
        self.pending.as_ref().map(|pending| pending.remaining)
    }

    pub(crate) fn pending_generation(&self) -> Option<u64> {
        if self.stage != Stage::Active {
            return None;
        }
        self.pending.as_ref().map(|pending| pending.generation)
    }

    /// Advances only this channel's pinned completion delay.
    ///
    /// Payload writes happen at arm, but CHCR bits 24/28 clear only when the accumulated cycles
    /// reach BCR. A zero-count transfer therefore completes on the first `advance_cycles(0)`.
    /// The returned token is produced once; root owns DICR latching and interrupt delivery.
    pub fn advance_cycles(
        &mut self,
        cycles: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Option<Completion> {
        if self.stage != Stage::Active {
            return None;
        }
        let pending = self.pending.as_ref().copied()?;
        if cycles < pending.remaining {
            self.pending = Some(Pending {
                remaining: pending.remaining - cycles,
                ..pending
            });
            return None;
        }
        self.pending = None;
        self.stage = Stage::Idle;
        let chcr = self.chcr? & !START_AND_TRIGGER;
        self.chcr = Some(chcr);
        let completion = Completion {
            generation: pending.generation,
            words: pending.words,
        };
        observe(Event::Completed {
            generation: pending.generation,
            words: pending.words,
            chcr,
        });
        Some(completion)
    }

    fn arm(
        &mut self,
        chcr: u32,
        memory: &mut impl MemoryOwner,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if chcr != SUPPORTED_CHCR {
            return Err(Error::UnsupportedChcr(chcr));
        }
        let count = self.bcr.ok_or(Error::Missing(BCR))?;
        if count > MAX_WORDS {
            return Err(Error::UnsupportedCount(count));
        }
        let stored_madr = self.madr.ok_or(Error::Missing(MADR))?;
        if stored_madr & 3 != 0 {
            return Err(Error::UnalignedAddress(stored_madr));
        }
        let generation = self.next_generation;
        let following = generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let original = stored_madr & 0x007F_FFFC;
        let mut cursor = original;
        let mut completed_words = 0;
        for index in 0..count {
            let value = cursor.wrapping_sub(4) & ADDRESS_MASK;
            if let Err(reason) = memory.write_word(cursor, value) {
                return Err(Error::Memory {
                    address: cursor,
                    value,
                    completed_words,
                    reason,
                });
            }
            observe(Event::Link {
                index,
                address: cursor,
                value,
            });
            completed_words += 1;
            cursor = cursor.wrapping_sub(4);
        }
        // The pinned implementation increments the payload pointer even when BCR is zero.
        let terminator = cursor.wrapping_add(4);
        if let Err(reason) = memory.write_word(terminator, 0x00FF_FFFF) {
            return Err(Error::Memory {
                address: terminator,
                value: 0x00FF_FFFF,
                completed_words,
                reason,
            });
        }
        observe(Event::Terminator {
            address: terminator,
        });
        self.next_generation = following;
        self.pending = Some(Pending {
            generation,
            words: count,
            remaining: count,
        });
        self.stage = Stage::Active;
        observe(Event::Armed {
            generation,
            words: count,
            delay: count,
        });
        Ok(())
    }
}
