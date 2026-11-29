//! Bounded native DMA2 linked-list channel for the reached `600B8` GPU callback.
//!
//! Sizing and GP0 submission are separate passes, as in the pinned PCSX-Redux source. The shared
//! machine owner supplies DPCR, main-memory reads and the existing GP0 implementation; this module
//! owns no VRAM, DICR, clock or interrupt state.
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

mod block;

use crate::ActorError;
use std::collections::BTreeSet;

/// DMA2 memory address register.
pub const MADR: u32 = 0x1F80_10A0;
/// DMA2 block control register.
pub const BCR: u32 = 0x1F80_10A4;
/// DMA2 channel control register.
pub const CHCR: u32 = 0x1F80_10A8;
/// DPCR bit enabling DMA2, sampled from the shared owner at start.
pub const DPCR_ENABLE: u32 = 0x0000_0800;
/// Reached linked-list CHCR start value.
pub const SUPPORTED_CHCR: u32 = 0x0100_0401;
/// Reached RAM-to-GPU block DMA mode used by LoadImage.
pub const BLOCK_CHCR: u32 = 0x0100_0201;
/// Explicit native bound on sizing or execution tags in one transfer.
pub const MAX_TAGS: u32 = 4096;
/// Explicit native bound on the pinned sizing result, including its initial word.
pub const MAX_CONSUMED_WORDS: u32 = 1_048_576;
const START: u32 = 0x0100_0000;
const ADDRESS_MASK: u32 = 0x00FF_FFFF;
const WRAPPER_ADDRESS_MASK: u32 = 0x007F_FFFC;
const RAM_WORD_MASK: u32 = 0x001F_FFFC;
const END_BIT: u32 = 0x0080_0000;
const CHAIN_END: u32 = 0x00FF_FFFF;

/// A word read from ordinary memory or an explicitly bound image buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockWord {
    /// Fully known command/payload word from the actual RAM owner.
    Known(u32),
    /// Two image halfwords with validity retained from their typed image buffer.
    Image([Option<u16>; 2]),
}

/// Bounded main-memory read boundary supplied by the actual machine owner.
pub trait MemoryOwner {
    /// Reads one aligned little-endian word, including validity/unknown-state checks.
    fn read_word(&mut self, address: u32) -> Result<u32, MemoryError>;
    /// Reads command bytes without asserting unknown padding. Header reads remain strict; only
    /// the actual GP0 consumer may decide that a command field is unused.
    fn read_command_word(&mut self, address: u32) -> Result<[Option<u8>; 4], MemoryError> {
        self.read_word(address)
            .map(|word| word.to_le_bytes().map(Some))
    }
    /// Reads a block word. Partial validity is permitted only by an explicit image-buffer owner.
    /// Linked-list headers continue to require complete words.
    fn read_block_word(&mut self, address: u32) -> Result<BlockWord, MemoryError> {
        self.read_word(address).map(BlockWord::Known)
    }
}

/// Required existing GP0 implementation. Each successful call has actual command-word effects.
pub trait CommandSink {
    /// Consumes one GP0 word or returns the existing core's unchanged error.
    fn write_gp0(&mut self, word: u32) -> Result<(), ActorError>;
    /// Receives command bytes whose consumed fields must be validated by the same GP0 owner.
    fn write_partial_gp0(&mut self, _bytes: [Option<u8>; 4]) -> Result<(), ActorError> {
        Err(ActorError::Range(
            "GPU partial command receiver missing".into(),
        ))
    }
    /// Consumes typed image data only while the GP0 receiver is inside an actual upload.
    fn write_image_word(&mut self, _pixels: [Option<u16>; 2]) -> Result<(), ActorError> {
        Err(ActorError::Range("GPU image payload owner missing".into()))
    }
    /// Actual pinned DMA request gate sampled before each block. Linked-list DMA does not call it.
    fn block_request_low(&self) -> Result<bool, ActorError> {
        Err(ActorError::Range("GPU block request owner missing".into()))
    }
}

/// Typed memory failure; the channel adds pass, address and completed-prefix information.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryError {
    /// The addressed word is outside owned memory.
    OutOfBounds,
    /// The owner rejected an unaligned word.
    Unaligned,
    /// The owner does not know all four source bytes.
    Unknown,
}

/// Transfer pass associated with a failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Header-only delay computation.
    Sizing,
    /// Repeated header reads and actual GP0 payload submission.
    Execution,
    /// Post-arming wrapper traversal that determines the final MADR.
    RegisterUpdate,
}

/// Successfully completed prefix at a transfer failure. Counts do not include the failed operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// Successful sizing header reads.
    pub sizing_reads: u32,
    /// Fully sized tags.
    pub sized_tags: u32,
    /// Current pinned delay: initial one plus one header and payload count per sized tag.
    pub consumed_words: u32,
    /// Successful execution header and payload reads.
    pub execution_reads: u32,
    /// Fully executed tags.
    pub executed_tags: u32,
    /// GP0 words accepted by the sink.
    pub gp0_words: u32,
    /// Successful register-update header reads.
    pub register_update_reads: u32,
    /// Fully traversed register-update tags.
    pub register_update_tags: u32,
}

/// Explicit native execution bound that was exhausted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limit {
    /// More than [`MAX_TAGS`] tags would be traversed.
    Tags,
    /// The pinned sizing result would exceed [`MAX_CONSUMED_WORDS`].
    ConsumedWords,
}

/// Register, arm, traversal or GP0 failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The GP0 receiver rejected a command word retaining partial source validity.
    PartialCommand {
        /// Actual source payload address.
        address: u32,
        /// Source bytes, including those with no established writer.
        bytes: [Option<u8>; 4],
        /// Completed transfer prefix before rejection.
        progress: Progress,
        /// Unchanged receiver error.
        source: ActorError,
    },
    /// A previous start/traversal/GP0 failure makes this channel terminal.
    Terminal,
    /// The address is not one of the three DMA2 channel registers.
    Address(u32),
    /// No writer established this register.
    Missing(u32),
    /// A register store attempted to reconfigure or retrigger an active transfer.
    Busy,
    /// A triggered mode other than reached linked-list `0x0100_0401` was requested.
    UnsupportedChcr(u32),
    /// Zero block dimensions are outside the reached LoadImage mode.
    UnsupportedBlockCount(u32),
    /// Actual GPU request status was unavailable at a block boundary.
    BlockRequest {
        /// Completed prefix before the request read.
        progress: Progress,
        /// Device error unchanged.
        source: ActorError,
    },
    /// Native transfer generation exhausted.
    GenerationExhausted,
    /// A tag revisited an aligned header address instead of fabricating a terminator.
    Cycle {
        /// Pass that found the revisit.
        phase: Phase,
        /// Normalized revisited header address.
        address: u32,
        /// Successful prefix before detection.
        progress: Progress,
    },
    /// An explicit native bound was exhausted.
    Limit {
        /// Pass that reached the bound.
        phase: Phase,
        /// Exhausted bound.
        limit: Limit,
        /// Successful prefix before the rejected operation.
        progress: Progress,
    },
    /// A memory read failed; no failed read or later GP0 effect is counted.
    Memory {
        /// Pass performing the read.
        phase: Phase,
        /// Normalized or checked payload address.
        address: u32,
        /// Successful prefix before the failed read.
        progress: Progress,
        /// Owner failure.
        reason: MemoryError,
    },
    /// The actual GP0 receiver rejected a typed image payload after the preserved prefix.
    ImageCommand {
        /// Source image-buffer address.
        address: u32,
        /// Rejected halfwords and their validity.
        pixels: [Option<u16>; 2],
        /// Completed prefix.
        progress: Progress,
        /// Unchanged receiver error.
        source: ActorError,
    },
    /// The existing GP0 core rejected a word after the preserved accepted prefix.
    Command {
        /// Source payload address.
        address: u32,
        /// Rejected GP0 word.
        word: u32,
        /// Successful prefix before the rejected word.
        progress: Progress,
        /// Unchanged existing-core error.
        source: ActorError,
    },
}

/// Observable completed register, GP0 and timing operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Command bytes accepted by the actual GP0 consumer without changing their source validity.
    PartialGp0 {
        /// Actual source payload address.
        address: u32,
        /// Received bytes and validity.
        bytes: [Option<u8>; 4],
    },
    /// A register store completed.
    RegisterWrite {
        /// Register address.
        address: u32,
        /// Stored register value.
        value: u32,
    },
    /// One payload word was accepted by the actual GP0 sink.
    Gp0 {
        /// Source payload address.
        address: u32,
        /// Accepted word.
        word: u32,
    },
    /// One typed image word was accepted by the actual GP0 upload receiver.
    Image {
        /// Source image-buffer address.
        address: u32,
        /// Accepted halfwords and their validity.
        pixels: [Option<u16>; 2],
    },
    /// Sizing and GP0 execution completed and the exact pinned delay was armed.
    Armed {
        /// Native transfer generation.
        generation: u64,
        /// Executed tag count.
        tags: u32,
        /// `1 + sum(header_count + 1)`.
        consumed_words: u32,
        /// Completion delay passed to the root clock.
        delay: u32,
    },
    /// The wrapper ended at a non-`0xFFFFFF` pointer; the root must set DICR bit 15 and IRQ 8.
    BusError {
        /// Native transfer generation.
        generation: u64,
        /// Final low-24-bit MADR that caused the error.
        final_madr: u32,
    },
    /// The pinned GPU request gate stopped a block transfer permanently, leaving CHCR busy.
    Blocked {
        /// Words already accepted by GP0.
        words: u32,
        /// First unsent byte address, stored to actual MADR.
        madr: u32,
        /// Remaining block count and unchanged block size, stored to actual BCR.
        bcr: u32,
    },
    /// CHCR busy cleared and one completion was returned.
    Completed {
        /// Native transfer generation.
        generation: u64,
        /// Pinned sizing result.
        consumed_words: u32,
        /// CHCR after clearing bit 24.
        chcr: u32,
    },
}

/// One completed DMA2 transfer for the root to latch in shared DICR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Native transfer generation.
    pub generation: u64,
    /// Executed tag count.
    pub tags: u32,
    /// Pinned `gpuDmaChainSize` result, also the scheduled delay.
    pub consumed_words: u32,
    /// Low-24-bit next pointer whose bit 23 ended execution.
    pub final_madr: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Stage {
    Idle,
    Active,
    Stalled,
    Failed,
}

#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
struct Pending {
    generation: u64,
    tags: u32,
    consumed_words: u32,
    remaining: u32,
}

#[derive(Clone, Copy, Debug)]
struct Sized {
    progress: Progress,
}

/// DMA2 registers and linked-chain execution state with initially unknown register owners.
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

    /// Pure register read: it never advances time or creates a completion.
    pub fn read_word(&self, address: u32) -> Result<u32, Error> {
        match address {
            MADR => self.madr,
            BCR => self.bcr,
            CHCR => self.chcr,
            _ => return Err(Error::Address(address)),
        }
        .ok_or(Error::Missing(address))
    }

    /// Whether an arm, traversal or GP0 failure made this channel terminal.
    pub const fn is_terminal(&self) -> bool {
        matches!(self.stage, Stage::Failed)
    }

    /// Stores a DMA2 register and starts a valid linked chain against actual owners.
    ///
    /// DPCR is sampled only for this start. Trigger-off or DPCR-disabled stores have no memory or
    /// GP0 effects. Any start failure is terminal, preventing duplicate command effects on retry.
    pub fn write_word(
        &mut self,
        address: u32,
        value: u32,
        dpcr: u32,
        memory: &mut impl MemoryOwner,
        sink: &mut impl CommandSink,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if self.stage == Stage::Failed {
            return Err(Error::Terminal);
        }
        let stored = if address == MADR {
            value & ADDRESS_MASK
        } else {
            value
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
        if address != CHCR || stored & START == 0 || dpcr & DPCR_ENABLE == 0 {
            return Ok(());
        }
        let result = self.arm(stored, memory, sink, observe);
        if result.is_err() {
            self.stage = Stage::Failed;
        }
        result
    }

    /// Remaining armed delay; reads do not advance the channel.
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

    /// Advances only this channel's pinned scheduler delay and returns a completion once.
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
        let chcr = self.chcr? & !START;
        self.chcr = Some(chcr);
        let completion = Completion {
            generation: pending.generation,
            tags: pending.tags,
            consumed_words: pending.consumed_words,
            final_madr: self.madr?,
        };
        observe(Event::Completed {
            generation: pending.generation,
            consumed_words: pending.consumed_words,
            chcr,
        });
        Some(completion)
    }

    fn arm(
        &mut self,
        chcr: u32,
        memory: &mut impl MemoryOwner,
        sink: &mut impl CommandSink,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        if chcr == BLOCK_CHCR {
            return self.arm_block(memory, sink, observe);
        }
        if chcr != SUPPORTED_CHCR {
            return Err(Error::UnsupportedChcr(chcr));
        }
        self.bcr.ok_or(Error::Missing(BCR))?;
        let wrapper_start = self.madr.ok_or(Error::Missing(MADR))? & WRAPPER_ADDRESS_MASK;
        let start = wrapper_start & RAM_WORD_MASK;
        let generation = self.next_generation;
        let following = generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let sized = size_chain(start, memory)?;
        let mut progress = sized.progress;
        execute_chain(start, memory, sink, &mut progress, observe)?;
        self.next_generation = following;
        let pending = Pending {
            generation,
            tags: progress.executed_tags,
            consumed_words: progress.consumed_words,
            remaining: progress.consumed_words,
        };
        self.pending = Some(pending);
        self.stage = Stage::Active;
        observe(Event::Armed {
            generation,
            tags: pending.tags,
            consumed_words: pending.consumed_words,
            delay: pending.remaining,
        });
        // psxhw.h performs another traversal after dma2() has submitted and armed the job.
        let final_madr = update_madr(wrapper_start, memory, &mut progress)?;
        if final_madr != CHAIN_END {
            observe(Event::BusError {
                generation,
                final_madr,
            });
        }
        self.madr = Some(final_madr);
        observe(Event::RegisterWrite {
            address: MADR,
            value: final_madr,
        });
        Ok(())
    }
}

fn read_header(
    address: u32,
    phase: Phase,
    progress: &mut Progress,
    memory: &mut impl MemoryOwner,
) -> Result<u32, Error> {
    let header = memory.read_word(address).map_err(|reason| Error::Memory {
        phase,
        address,
        progress: *progress,
        reason,
    })?;
    match phase {
        Phase::Sizing => progress.sizing_reads += 1,
        Phase::Execution => progress.execution_reads += 1,
        Phase::RegisterUpdate => progress.register_update_reads += 1,
    }
    Ok(header)
}

fn visit(
    address: u32,
    seen: &mut BTreeSet<u32>,
    phase: Phase,
    progress: Progress,
) -> Result<(), Error> {
    if !seen.insert(address) {
        return Err(Error::Cycle {
            phase,
            address,
            progress,
        });
    }
    Ok(())
}

fn size_chain(start: u32, memory: &mut impl MemoryOwner) -> Result<Sized, Error> {
    let mut address = start;
    let mut seen = BTreeSet::new();
    let mut progress = Progress {
        consumed_words: 1,
        ..Progress::default()
    };
    loop {
        if progress.sized_tags == MAX_TAGS {
            return Err(Error::Limit {
                phase: Phase::Sizing,
                limit: Limit::Tags,
                progress,
            });
        }
        visit(address, &mut seen, Phase::Sizing, progress)?;
        let header = read_header(address, Phase::Sizing, &mut progress, memory)?;
        let addition = (header >> 24).checked_add(1).ok_or(Error::Limit {
            phase: Phase::Sizing,
            limit: Limit::ConsumedWords,
            progress,
        })?;
        let consumed = progress
            .consumed_words
            .checked_add(addition)
            .filter(|value| *value <= MAX_CONSUMED_WORDS)
            .ok_or(Error::Limit {
                phase: Phase::Sizing,
                limit: Limit::ConsumedWords,
                progress,
            })?;
        progress.consumed_words = consumed;
        progress.sized_tags += 1;
        let next = header & ADDRESS_MASK;
        if next & END_BIT != 0 {
            return Ok(Sized { progress });
        }
        address = next & RAM_WORD_MASK;
    }
}

fn execute_chain(
    start: u32,
    memory: &mut impl MemoryOwner,
    sink: &mut impl CommandSink,
    progress: &mut Progress,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error> {
    let mut address = start;
    let mut seen = BTreeSet::new();
    loop {
        if progress.executed_tags == MAX_TAGS {
            return Err(Error::Limit {
                phase: Phase::Execution,
                limit: Limit::Tags,
                progress: *progress,
            });
        }
        visit(address, &mut seen, Phase::Execution, *progress)?;
        let header = read_header(address, Phase::Execution, progress, memory)?;
        let count = header >> 24;
        for index in 0..count {
            let payload = address + (index + 1) * 4;
            if payload > RAM_WORD_MASK {
                return Err(Error::Memory {
                    phase: Phase::Execution,
                    address: payload,
                    progress: *progress,
                    reason: MemoryError::OutOfBounds,
                });
            }
            let bytes = memory
                .read_command_word(payload)
                .map_err(|reason| Error::Memory {
                    phase: Phase::Execution,
                    address: payload,
                    progress: *progress,
                    reason,
                })?;
            progress.execution_reads += 1;
            let event = if let [Some(a), Some(b), Some(c), Some(d)] = bytes {
                let word = u32::from_le_bytes([a, b, c, d]);
                sink.write_gp0(word).map_err(|source| Error::Command {
                    address: payload,
                    word,
                    progress: *progress,
                    source,
                })?;
                Event::Gp0 {
                    address: payload,
                    word,
                }
            } else {
                sink.write_partial_gp0(bytes)
                    .map_err(|source| Error::PartialCommand {
                        address: payload,
                        bytes,
                        progress: *progress,
                        source,
                    })?;
                Event::PartialGp0 {
                    address: payload,
                    bytes,
                }
            };
            progress.gp0_words += 1;
            observe(event);
        }
        progress.executed_tags += 1;
        let next = header & ADDRESS_MASK;
        if next & END_BIT != 0 {
            return Ok(next);
        }
        address = next & RAM_WORD_MASK;
    }
}

fn update_madr(
    start: u32,
    memory: &mut impl MemoryOwner,
    progress: &mut Progress,
) -> Result<u32, Error> {
    let mut address = start;
    let mut seen = BTreeSet::new();
    loop {
        if progress.register_update_tags == MAX_TAGS {
            return Err(Error::Limit {
                phase: Phase::RegisterUpdate,
                limit: Limit::Tags,
                progress: *progress,
            });
        }
        address &= WRAPPER_ADDRESS_MASK;
        visit(address, &mut seen, Phase::RegisterUpdate, *progress)?;
        // getPointer resolves the physical RAM mirror after the wrapper's distinct mask.
        let header = read_header(
            address & RAM_WORD_MASK,
            Phase::RegisterUpdate,
            progress,
            memory,
        )?;
        progress.register_update_tags += 1;
        address = header & ADDRESS_MASK;
        if address & END_BIT != 0 {
            return Ok(address);
        }
    }
}
