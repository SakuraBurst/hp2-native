//! Incremental GP0 input over one actual raster/VRAM owner.
//!
//! Packet tags do not delimit commands: a command may span multiple linked-list records or DMA
//! submissions. This receiver retains that prefix and executes only complete supported commands.
use crate::{Gpu, GpuError, Rect, command_len, decode};

#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Upload {
    rect: Rect,
    pixels: Vec<Option<u16>>,
}

/// One GP0 receiver and its raster state. It owns no DMA channel, IRQ or timing state.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Gp0Stream {
    gpu: Gpu,
    words: Vec<u32>,
    known: Vec<u32>,
    needed: Option<usize>,
    completed: u64,
    terminal: bool,
    upload: Option<Upload>,
}
impl Gp0Stream {
    /// Takes an existing raster/VRAM owner with an empty command receiver.
    pub fn new(gpu: Gpu) -> Self {
        Self {
            gpu,
            words: Vec::new(),
            known: Vec::new(),
            needed: None,
            completed: 0,
            terminal: false,
            upload: None,
        }
    }
    /// Actual retained renderer; inspection performs no command work.
    pub const fn gpu(&self) -> &Gpu {
        &self.gpu
    }
    pub(crate) fn set_display_mode(&mut self, mode: u8) {
        self.gpu.set_display_mode(mode);
    }
    /// Current command prefix, including the last received word when execution failed.
    pub fn pending_words(&self) -> &[u32] {
        &self.words
    }
    /// Bit validity of the retained command words. Unknown bytes in `pending_words` are only
    /// placeholders; they are never established in the source owner or silently consumed.
    pub fn pending_word_validity(&self) -> &[u32] {
        &self.known
    }
    /// Number of completely executed commands, independent of DMA/tag boundaries.
    pub const fn completed_commands(&self) -> u64 {
        self.completed
    }
    /// Whether an unsupported command or raster error forbids retrying the command prefix.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// The pinned core's DMA-request-low condition for the supported polygon processor.
    /// The integrating owner also checks actual GP1 DMA direction equals two.
    pub fn partial_polygon(&self) -> bool {
        self.words
            .first()
            .is_some_and(|word| matches!(word >> 24, 0x20..=0x3F))
    }
    /// Receives one source GP0 word and, if complete, executes it on the same raster owner.
    /// A failed command retains earlier commands, its received bytes and any raster prefix.
    pub fn write_word(&mut self, word: u32) -> Result<(), GpuError> {
        self.write_partial_word(word.to_le_bytes().map(Some))
    }
    /// Accepts command bytes with explicit validity. Reached quads discard only unused UV/CLUT
    /// fields or the high padding byte of later Gouraud colors; RGB and coordinates stay strict.
    /// Required bytes are checked before executing the complete command on the raster owner.
    pub fn write_partial_word(&mut self, bytes: [Option<u8>; 4]) -> Result<(), GpuError> {
        let mut word = 0u32;
        let mut known = 0u32;
        for (i, byte) in bytes.into_iter().enumerate() {
            if let Some(byte) = byte {
                word |= u32::from(byte) << (i * 8);
                known |= 255 << (i * 8);
            }
        }
        if self.terminal {
            return Err(GpuError::Unsupported {
                what: "terminal GP0 receiver",
                value: word,
            });
        }
        let result = self.receive(word, known);
        self.terminal |= result.is_err();
        result
    }
    fn receive(&mut self, word: u32, known: u32) -> Result<(), GpuError> {
        if self.upload.is_some() {
            if known != u32::MAX {
                return Err(GpuError::Unsupported {
                    what: "partial command bytes in image payload",
                    value: known,
                });
            }
            return self.receive_image([Some(word as u16), Some((word >> 16) as u16)]);
        }
        self.words.push(word);
        self.known.push(known);
        let needed = if let Some(needed) = self.needed {
            needed
        } else {
            if known & 0xFF00_0000 != 0xFF00_0000 {
                return Err(GpuError::Unsupported {
                    what: "unknown GP0 opcode",
                    value: known,
                });
            }
            let needed = if word >> 29 == 5 {
                3
            } else {
                command_len(word)?
            };
            self.needed = Some(needed);
            needed
        };
        if self.words.len() < needed {
            return Ok(());
        }
        self.validate_known()?;
        if self.words.first().is_some_and(|word| word >> 29 == 5) {
            let xy = *self.words.get(1).ok_or(GpuError::Internal("upload XY"))?;
            let wh = *self.words.get(2).ok_or(GpuError::Internal("upload size"))?;
            let rect = Rect {
                x: xy as u16,
                y: (xy >> 16) as u16,
                w: ((wh as u16).wrapping_sub(1) & 0x3FF).wrapping_add(1),
                h: (((wh >> 16) as u16).wrapping_sub(1) & 0x1FF).wrapping_add(1),
            };
            self.upload = Some(Upload {
                rect,
                pixels: Vec::with_capacity(rect.len()),
            });
            return Ok(());
        }
        let next = self.completed.checked_add(1).ok_or(GpuError::Unsupported {
            what: "GP0 command ordinal exhausted",
            value: word,
        })?;
        let (command, _) = decode(&self.words)?;
        self.gpu.execute(&command)?;
        self.completed = next;
        self.words.clear();
        self.known.clear();
        self.needed = None;
        Ok(())
    }

    fn validate_known(&self) -> Result<(), GpuError> {
        let flat_quad = self
            .words
            .first()
            .is_some_and(|w| matches!(w >> 24, 0x2C | 0x2E));
        let fade_quad = self.words.first().is_some_and(|w| w >> 24 == 0x3A);
        let page_quad = self
            .words
            .first()
            .is_some_and(|w| matches!(w >> 24, 0x3C | 0x3E));
        let direct = flat_quad
            && self
                .known
                .get(4)
                .is_some_and(|m| m & 0x0180_0000 == 0x0180_0000)
            && self.words.get(4).is_some_and(|w| (w >> 23) & 3 >= 2);
        for (i, known) in self.known.iter().copied().enumerate() {
            // decode: vertex2/3 UV high halves are ignored; Sampler<Direct15> never reads CLUT.
            let mask = if (flat_quad && (matches!(i, 6 | 8) || (i == 2 && direct)))
                || (page_quad && matches!(i, 8 | 11))
            {
                0xFFFF
            } else if (fade_quad && matches!(i, 2 | 4 | 6)) || (page_quad && matches!(i, 3 | 6 | 9))
            {
                // Gouraud RGB has no fourth channel. Source2B080..2B0A0 writes exactly
                // three bytes; command::decode and the pinned soft GPU mask to 24 bits.
                0xFFFFFF
            } else {
                u32::MAX
            };
            if known & mask != mask {
                return Err(GpuError::UnknownCommandBits {
                    word: i,
                    missing: mask & !known,
                });
            }
        }
        Ok(())
    }

    /// Actual retained image payload, including unknown source halfwords. The three raw header
    /// words remain in `pending_words` until the whole upload executes.
    pub fn pending_image_pixels(&self) -> Option<&[Option<u16>]> {
        self.upload.as_ref().map(|upload| upload.pixels.as_slice())
    }
    /// Receives two image pixels from an owned source whose validity is known separately.
    /// Unknown data is allowed only within an established image payload, never as command words.
    pub fn write_image_word(&mut self, pixels: [Option<u16>; 2]) -> Result<(), GpuError> {
        if self.terminal {
            return Err(GpuError::Unsupported {
                what: "terminal GP0 receiver",
                value: 0,
            });
        }
        let result = self.receive_image(pixels);
        self.terminal |= result.is_err();
        result
    }
    fn receive_image(&mut self, pixels: [Option<u16>; 2]) -> Result<(), GpuError> {
        let upload = self.upload.as_mut().ok_or(GpuError::Unsupported {
            what: "image payload without a GP0 upload header",
            value: 0,
        })?;
        for pixel in pixels {
            if upload.pixels.len() < upload.rect.len() {
                upload.pixels.push(pixel);
            }
        }
        if upload.pixels.len() != upload.rect.len() {
            return Ok(());
        }
        let next = self
            .completed
            .checked_add(1)
            .ok_or(GpuError::Internal("GP0 command ordinal exhausted"))?;
        // Pinned BlitRamVram buffers every payload word, then submits the full image once.
        self.gpu.load_image(upload.rect, &upload.pixels)?;
        self.completed = next;
        self.upload = None;
        self.words.clear();
        self.known.clear();
        self.needed = None;
        Ok(())
    }
    /// Applies an established native `LoadImage` result between commands, preserving unknown
    /// source pixels. This is the existing explicit image-transfer boundary, not a GP0(A0h) port.
    pub fn load_image(&mut self, rectangle: Rect, data: &[Option<u16>]) -> Result<(), GpuError> {
        if self.terminal || !self.words.is_empty() {
            return Err(GpuError::Unsupported {
                what: "image transfer during a partial or failed GP0 command",
                value: 0,
            });
        }
        let result = self.gpu.load_image(rectangle, data);
        self.terminal |= result.is_err();
        result
    }
    /// Moves the actual renderer out; callers retain responsibility for any partial input.
    pub fn into_gpu(self) -> Gpu {
        self.gpu
    }
}

#[cfg(test)]
mod page_tests {
    use super::*;
    #[test]
    fn page_quad_discards_uv_padding_but_requires_rgb() {
        let run = |unknown_rgb: bool| {
            let mut stream =
                Gp0Stream::new(Gpu::new(crate::Vram::new(), crate::DitherSetting::Off));
            let mut words = vec![[Some(0u8); 4]; 12];
            if let Some(w) = words.first_mut() {
                *w = 0x3C808080u32.to_le_bytes().map(Some);
            }
            for i in [8, 11] {
                if let Some(w) = words.get_mut(i) {
                    *w = [Some(0), Some(0), None, None];
                }
            }
            if unknown_rgb && let Some(w) = words.get_mut(6) {
                *w = [None, Some(0), Some(0), None];
            }
            for w in words {
                stream.write_partial_word(w)?;
            }
            Ok::<_, GpuError>(stream)
        };
        assert!(run(false).is_ok());
        assert!(matches!(
            run(true),
            Err(GpuError::UnknownCommandBits { word: 6, .. })
        ));
    }
}
