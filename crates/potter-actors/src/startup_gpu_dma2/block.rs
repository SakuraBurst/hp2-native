//! Reached nonzero RAM→GPU blocks: pinned gpu.cc439..474 and psxhw.h wrapper suffix.
use super::*;
impl Channel {
    pub(super) fn arm_block(
        &mut self,
        memory: &mut impl MemoryOwner,
        sink: &mut impl CommandSink,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        let bcr = self.bcr.ok_or(Error::Missing(BCR))?;
        let madr = self.madr.ok_or(Error::Missing(MADR))?;
        let bs = bcr & 0xFFFF;
        let blocks = bcr >> 16;
        if bs == 0 || blocks == 0 {
            return Err(Error::UnsupportedBlockCount(bcr));
        }
        let size = blocks.wrapping_mul(bs);
        let mut progress = Progress {
            consumed_words: size,
            ..Progress::default()
        };
        if size > MAX_CONSUMED_WORDS {
            return Err(Error::Limit {
                phase: Phase::Execution,
                limit: Limit::ConsumedWords,
                progress,
            });
        }
        let generation = self.next_generation;
        let following = generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        let start = madr & RAM_WORD_MASK;
        let mut done = 0u32;
        while done < size {
            if sink
                .block_request_low()
                .map_err(|source| Error::BlockRequest { progress, source })?
            {
                let current = madr.wrapping_add(done.wrapping_mul(4)) & ADDRESS_MASK;
                let remaining = (((size - done) / bs) << 16) | bs;
                self.madr = Some(current);
                observe(Event::RegisterWrite {
                    address: MADR,
                    value: current,
                });
                self.bcr = Some(remaining);
                observe(Event::RegisterWrite {
                    address: BCR,
                    value: remaining,
                });
                self.stage = Stage::Stalled;
                observe(Event::Blocked {
                    words: done,
                    madr: current,
                    bcr: remaining,
                });
                return Ok(());
            }
            for offset in 0..bs {
                let address = start.wrapping_add(done.wrapping_add(offset).wrapping_mul(4));
                let word = memory
                    .read_block_word(address)
                    .map_err(|reason| Error::Memory {
                        phase: Phase::Execution,
                        address,
                        progress,
                        reason,
                    })?;
                progress.execution_reads = progress.execution_reads.wrapping_add(1);
                let event = match word {
                    BlockWord::Known(word) => {
                        sink.write_gp0(word).map_err(|source| Error::Command {
                            address,
                            word,
                            progress,
                            source,
                        })?;
                        Event::Gp0 { address, word }
                    }
                    BlockWord::Image(pixels) => {
                        sink.write_image_word(pixels)
                            .map_err(|source| Error::ImageCommand {
                                address,
                                pixels,
                                progress,
                                source,
                            })?;
                        Event::Image { address, pixels }
                    }
                };
                progress.gp0_words = progress.gp0_words.wrapping_add(1);
                observe(event);
            }
            done = done.wrapping_add(bs);
        }
        let delay = size.wrapping_mul(7) / bs;
        self.next_generation = following;
        self.pending = Some(Pending {
            generation,
            tags: 0,
            consumed_words: size,
            remaining: delay,
        });
        self.stage = Stage::Active;
        observe(Event::Armed {
            generation,
            tags: 0,
            consumed_words: size,
            delay,
        });
        // The wrapper applies register updates after GPU submission and scheduling.
        let final_madr = madr.wrapping_add(size.wrapping_mul(4)) & ADDRESS_MASK;
        self.madr = Some(final_madr);
        observe(Event::RegisterWrite {
            address: MADR,
            value: final_madr,
        });
        self.bcr = Some(bs);
        observe(Event::RegisterWrite {
            address: BCR,
            value: bs,
        });
        Ok(())
    }
}
