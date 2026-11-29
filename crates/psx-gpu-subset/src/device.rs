//! Reached GP1 controls and GP0 receiver over one VRAM owner.
//! Raster parity/interlace bits remain owned by the integrating clock. Readback transfers and
//! image readbacks are outside this device. GP0 uploads are bounded to rectangles entirely inside
//! the existing 1024×512 VRAM; native `load_image` remains a separate completed-transfer boundary.
use crate::{DitherSetting, Gp0Stream, Gpu, GpuError, Rect, Vram};

/// Status bits supplied exclusively by the actual native raster clock.
pub const RASTER_STATUS_MASK: u32 = 0x80400000;

/// Move-only reached GPU device. Construction does not fabricate reset/configuration writes.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Device {
    initial_vram: Option<Vram>,
    stream: Option<Gp0Stream>,
    status: Option<u32>,
    data: Option<u32>,
    raw_environment: [u32; 4],
    controls: [Option<u32>; 9],
    dither: DitherSetting,
    terminal: bool,
}
fn unsupported(what: &'static str, value: u32) -> GpuError {
    GpuError::Unsupported { what, value }
}
impl Device {
    /// Takes the actual VRAM without asserting a GPU reset or initialized control state.
    pub fn new(vram: Vram, dither: DitherSetting) -> Self {
        Self {
            initial_vram: Some(vram),
            stream: None,
            status: None,
            data: None,
            raw_environment: [0; 4],
            controls: [None; 9],
            dither,
            terminal: false,
        }
    }
    /// Actual initialized GP0 receiver. It is absent until a source GP1(00h) reset.
    pub const fn stream(&self) -> Option<&Gp0Stream> {
        self.stream.as_ref()
    }
    /// Last established source control, including display origin/ranges retained for presentation.
    pub fn control(&self, command: usize) -> Option<u32> {
        self.controls.get(command).copied().flatten()
    }
    /// Actual retained GP0 data-read word. Unsupported transfers cannot supply fake readbacks.
    pub fn read_data(&self) -> Result<u32, GpuError> {
        self.data
            .ok_or_else(|| unsupported("GPU data has no reset writer", 0))
    }
    /// Pure read of non-raster GPU status bits. The caller combines this with its actual clock.
    pub fn status_bits(&self, mask: u32) -> Result<u32, GpuError> {
        if mask & RASTER_STATUS_MASK != 0 {
            return Err(unsupported("raster status belongs to the clock", mask));
        }
        // Pinned readStatusFromBus overrides bit 13 for NTSC 480i using measured field timing.
        // That timing is outside the native clock's reached progressive profile.
        if mask & 0x2000 != 0 && self.control(8).is_some_and(|mode| mode & 0x2C == 0x24) {
            return Err(unsupported("480i field status is not implemented", mask));
        }
        let stream = self
            .stream
            .as_ref()
            .ok_or_else(|| unsupported("GPU has no reset writer", mask))?;
        let mut value = self
            .status
            .ok_or_else(|| unsupported("GPU status has no reset writer", mask))?;
        value = (value & !0x7FF) | stream.gpu().status_tpage_bits();
        // Pinned gpu.cc readStatus: FIFO-query direction advertises an accepting FIFO; polygon
        // input in direction two suppresses the request until its real command is complete.
        if value & 0x60000000 == 0x20000000 {
            value |= 0x02000000;
        }
        if value & 0x60000000 == 0x40000000 && stream.partial_polygon() {
            value &= !0x12000000;
        }
        Ok(value & mask)
    }
    /// Applies a source GP1 command. The integrating owner must also apply its clock effects.
    /// Unknown commands and failed work are terminal, preserving the earlier prefix.
    pub fn write_control(&mut self, command: u32) -> Result<(), GpuError> {
        if self.terminal {
            return Err(unsupported("terminal GPU device", command));
        }
        let result = self.control_inner(command);
        self.terminal |= result.is_err();
        result
    }
    fn control_inner(&mut self, command: u32) -> Result<(), GpuError> {
        let opcode = command >> 24;
        if let Some(slot) = usize::try_from(opcode)
            .ok()
            .and_then(|i| self.controls.get_mut(i))
        {
            *slot = Some(command);
        }
        if opcode == 0 {
            let vram = self
                .stream
                .take()
                .map(|s| s.into_gpu().into_vram())
                .or_else(|| self.initial_vram.take())
                .ok_or_else(|| unsupported("GPU VRAM owner missing", command))?;
            self.stream = Some(Gp0Stream::new(Gpu::new(vram, self.dither)));
            self.status = Some(0x14802000);
            self.data = Some(0x400);
            self.raw_environment = [0; 4];
            if let Some(mode) = self.controls.get_mut(8) {
                *mode = Some(0x08000000);
            }
            return Ok(());
        }
        let status = self
            .status
            .as_mut()
            .ok_or_else(|| unsupported("GPU control before reset", command))?;
        match opcode {
            // Pinned soft renderer CtrlClearFifo is empty; GP1(00h) is the actual receiver reset.
            1 => (),
            2 => *status &= !0x01000000,
            3 => *status = (*status & !0x00800000) | ((command & 1) << 23),
            4 => *status = (*status & !0x60000000) | ((command & 3) << 29),
            5..=7 => (), // Actual retained origin/range controls above; no GPUSTAT bits change.
            8 => {
                self.stream
                    .as_mut()
                    .ok_or(GpuError::Internal("reset GPU stream"))?
                    .set_display_mode(command as u8);
                let width = ((command >> 6) & 1) | ((command & 3) << 1);
                *status = (*status & !0x003F0000)
                    | (width << 16)
                    | ((command & 4) << 17)
                    | ((command & 8) << 17)
                    | ((command & 16) << 17);
            }
            16 => {
                let query = command & 7;
                if (2..=5).contains(&query) {
                    self.data = self.raw_environment.get((query - 2) as usize).copied();
                }
                // Unknown queries, including seven, preserve dataRet in the pinned core.
            }
            _ => return Err(unsupported("unreached GP1 command", command)),
        }
        Ok(())
    }
    /// Receives one actual GP0 word, preserving commands split across DMA tags/submissions.
    pub fn write_partial_data(&mut self, bytes: [Option<u8>; 4]) -> Result<(), GpuError> {
        if let [Some(a), Some(b), Some(c), Some(d)] = bytes {
            return self.write_data(u32::from_le_bytes([a, b, c, d]));
        }
        if self.terminal {
            return Err(unsupported("terminal GPU device", 0));
        }
        let result = self.stream.as_mut().map_or_else(
            || Err(unsupported("GP0 before reset", 0)),
            |stream| stream.write_partial_word(bytes),
        );
        self.terminal |= result.is_err();
        result
    }
    /// Receives one completely known GP0 word, preserving split commands and raw GP1 query state.
    pub fn write_data(&mut self, word: u32) -> Result<(), GpuError> {
        if self.terminal {
            return Err(unsupported("terminal GPU device", word));
        }
        let result = (|| {
            let stream = self
                .stream
                .as_mut()
                .ok_or_else(|| unsupported("GP0 before reset", word))?;
            let environment = stream.pending_words().is_empty().then_some(word >> 24);
            stream.write_word(word)?;
            if let Some(opcode @ 0xE2..=0xE5) = environment
                && let Some(slot) = self.raw_environment.get_mut((opcode - 0xE2) as usize)
            {
                *slot = word & if opcode == 0xE5 { 0x3FFFFF } else { 0xFFFFF };
            }
            Ok(())
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Receives an actual upload payload with separately known source-halfword validity.
    pub fn write_image_word(&mut self, pixels: [Option<u16>; 2]) -> Result<(), GpuError> {
        if self.terminal {
            return Err(unsupported("terminal GPU device", 0));
        }
        let result = self.stream.as_mut().map_or_else(
            || Err(unsupported("image word before reset", 0)),
            |stream| stream.write_image_word(pixels),
        );
        self.terminal |= result.is_err();
        result
    }
    /// Applies the existing explicit native image-transfer result to the same VRAM.
    pub fn load_image(&mut self, rectangle: Rect, data: &[Option<u16>]) -> Result<(), GpuError> {
        if self.terminal {
            return Err(unsupported("terminal GPU device", 0));
        }
        let result = self.stream.as_mut().map_or_else(
            || Err(unsupported("image before reset", 0)),
            |stream| stream.load_image(rectangle, data),
        );
        self.terminal |= result.is_err();
        result
    }
}
