//! Source `5FBA0..5FDD8`: reached RAM-to-GPU image transfer, with exact clamp/write order.
//! The caller owns rectangle and image bytes. GPU ports, sync and DMA use required live services.
use crate::ActorError;

/// Actual source of image words. A caller-local buffer has no fabricated guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelSource<'a> {
    /// Existing guest-addressed buffer, possibly backed by a separately typed image owner.
    Memory(u32),
    /// Caller-local PIO words. Retaining this pointer in a queue or DMA register requires a
    /// separate owner and remains an explicit unsupported boundary.
    Local(&'a [u32]),
}

/// Rectangle argument in its actual owner. A native stack value has no fabricated guest address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rectangle {
    /// Rectangle in an existing guest-addressed owner, including a copied queue payload.
    Memory(u32),
    /// Caller-local x/y/width/height halfwords, equivalent to the original stack object.
    Local([u16; 4]),
}
impl Rectangle {
    /// Reads a complete local word at offset zero or four; memory arguments use their owner.
    pub fn local_word(self, offset: u32) -> Option<u32> {
        match (self, offset) {
            (Self::Local([x, y, _, _]), 0) => Some(u32::from(x) | (u32::from(y) << 16)),
            (Self::Local([_, _, w, h]), 4) => Some(u32::from(w) | (u32::from(h) << 16)),
            _ => None,
        }
    }
    /// Reads a source halfword from this actual rectangle owner.
    pub fn read16(&self, owner: &mut impl Owner, pc: u32, offset: u32) -> Result<u16, ActorError> {
        match *self {
            Self::Memory(a) => owner.read16(pc, a.wrapping_add(offset)),
            Self::Local(values) => values
                .get((offset / 2) as usize)
                .copied()
                .filter(|_| offset.is_multiple_of(2))
                .ok_or_else(|| fail(format!("local rectangle halfword {offset} at {pc:X}"))),
        }
    }
    /// Reads a source word from this actual rectangle owner.
    pub fn read32(&self, owner: &mut impl Owner, pc: u32, offset: u32) -> Result<u32, ActorError> {
        match *self {
            Self::Memory(a) => owner.read32(pc, a.wrapping_add(offset)),
            Self::Local(_) => self
                .local_word(offset)
                .ok_or_else(|| fail(format!("local rectangle word {offset} at {pc:X}"))),
        }
    }
    /// Completes a source halfword store to this actual rectangle owner.
    pub fn write16(
        &mut self,
        owner: &mut impl Owner,
        pc: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), ActorError> {
        match self {
            Self::Memory(a) => owner.write(pc, a.wrapping_add(offset), 2, value),
            Self::Local(values) => {
                let slot = values
                    .get_mut((offset / 2) as usize)
                    .filter(|_| offset.is_multiple_of(2))
                    .ok_or_else(|| fail(format!("local rectangle store {offset} at {pc:X}")))?;
                *slot = value as u16;
                owner.local_rectangle_store(pc, offset, value as u16);
                Ok(())
            }
        }
    }
}

/// Actual rectangle, scalar, image and GPU register owner.
pub trait Owner {
    /// Unsigned halfword read; the port applies signedness at each original LH site.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Actual source word read, including MMIO.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completed source store. Errors preserve all earlier writes.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Reads a PIO image word. The default requires four known source bytes.
    fn read_pixels(&mut self, pc: u32, address: u32) -> Result<[Option<u16>; 2], ActorError> {
        self.read32(pc, address)
            .map(|word| [Some(word as u16), Some((word >> 16) as u16)])
    }
    /// Writes image data; partial validity requires an actual GP0 image receiver.
    fn write_pixels(
        &mut self,
        pc: u32,
        address: u32,
        pixels: [Option<u16>; 2],
    ) -> Result<(), ActorError> {
        match pixels {
            [Some(lo), Some(hi)] => {
                self.write(pc, address, 4, u32::from(lo) | (u32::from(hi) << 16))
            }
            _ => Err(fail(format!(
                "GPU image payload receiver missing at {pc:X}/{address:X}"
            ))),
        }
    }
    /// Observes a completed caller-local rectangle store, without inventing a guest address.
    fn local_rectangle_store(&mut self, _pc: u32, _offset: u32, _value: u16) {}
    /// Executes source `608DC` at the actual call site.
    fn sync_start(&mut self, pc: u32) -> Result<(), ActorError>;
    /// Executes source `60910`; nonzero returns the original failure word.
    fn sync_poll(&mut self, pc: u32) -> Result<u32, ActorError>;
}
fn fail(message: String) -> ActorError {
    ActorError::Unsupported {
        what: message,
        site: None,
    }
}
fn pointer(
    owner: &mut impl Owner,
    pc: u32,
    address: u32,
    expected: u32,
) -> Result<u32, ActorError> {
    let value = owner.read32(pc, address)?;
    if value != expected {
        return Err(fail(format!(
            "GPU upload pointer {address:X} at {pc:X}: {value:X}, expected {expected:X}"
        )));
    }
    Ok(value)
}
/// Executes the original upload callback. Returns zero after actual submission, or FFFFFFFF
/// for nonpositive effective dimensions/source timeout. The explicit payload limit is shared
/// with the bounded DMA2 implementation, not a silent truncation of the source transfer.
pub fn execute_5fba0(
    owner: &mut impl Owner,
    rectangle: u32,
    pixels: u32,
) -> Result<u32, ActorError> {
    execute_rectangle_5fba0(owner, &mut Rectangle::Memory(rectangle), pixels)
}

/// Executes the same callback for a caller-local rectangle or an actual queue/RAM rectangle.
pub fn execute_rectangle_5fba0(
    owner: &mut impl Owner,
    rectangle: &mut Rectangle,
    pixels: u32,
) -> Result<u32, ActorError> {
    execute_source_5fba0(owner, rectangle, PixelSource::Memory(pixels))
}

/// Executes the same source callback with an actual caller-local PIO buffer when selected.
pub fn execute_source_5fba0(
    owner: &mut impl Owner,
    rectangle: &mut Rectangle,
    source: PixelSource<'_>,
) -> Result<u32, ActorError> {
    let mut offset = 0u32;
    owner.sync_start(0x5FBC4)?;
    let width = i32::from(rectangle.read16(owner, 0x5FBCC, 4)? as i16);
    let original_width = u32::from(rectangle.read16(owner, 0x5FBD0, 4)?);
    let width = if width < 0 {
        0
    } else {
        let maximum = i32::from(owner.read16(0x5FBE4, 0x74A84)? as i16);
        let max_bits = u32::from(owner.read16(0x5FBEC, 0x74A84)?);
        if maximum < width {
            max_bits
        } else {
            original_width
        }
    };
    let height = i32::from(rectangle.read16(owner, 0x5FC08, 6)? as i16);
    let original_height = u32::from(rectangle.read16(owner, 0x5FC0C, 6)?);
    rectangle.write16(owner, 0x5FC14, 4, width)?;
    let height = if height < 0 {
        0
    } else {
        let maximum = i32::from(owner.read16(0x5FC20, 0x74A86)? as i16);
        let max_bits = u32::from(owner.read16(0x5FC28, 0x74A86)?);
        if maximum < height {
            max_bits
        } else {
            original_height
        }
    };
    let width = i32::from(rectangle.read16(owner, 0x5FC48, 4)? as i16);
    let product = width.wrapping_mul(i32::from(height as i16));
    rectangle.write16(owner, 0x5FC54, 6, height)?;
    let plus_one = product.wrapping_add(1);
    let rounded = plus_one.wrapping_add(((plus_one as u32) >> 31) as i32);
    let words = rounded >> 1;
    let blocks = rounded >> 5;
    if words <= 0 {
        return Ok(u32::MAX);
    }
    if words as u32 > crate::startup_gpu_dma2::MAX_CONSUMED_WORDS {
        return Err(fail(format!(
            "GPU upload word count {words} exceeds native bound"
        )));
    }
    let remainder = words.wrapping_sub(blocks.wrapping_shl(4));
    let gp1 = pointer(owner, 0x5FC8C, 0x74B88, 0x1F801814)?;
    let mut ready = owner.read32(0x5FC94, gp1)? & 0x04000000;
    while ready == 0 {
        if owner.sync_poll(0x5FCAC)? != 0 {
            return Ok(u32::MAX);
        }
        let gp1 = pointer(owner, 0x5FCC0, 0x74B88, 0x1F801814)?;
        ready = owner.read32(0x5FCC8, gp1)? & 0x04000000;
    }
    let gp1 = pointer(owner, 0x5FCE0, 0x74B88, 0x1F801814)?;
    owner.write(0x5FCE8, gp1, 4, 0x04000000)?;
    let gp0 = pointer(owner, 0x5FCF0, 0x74B84, 0x1F801810)?;
    owner.write(0x5FCF8, gp0, 4, 0x01000000)?;
    let gp0 = pointer(owner, 0x5FD00, 0x74B84, 0x1F801810)?;
    owner.write(0x5FD10, gp0, 4, 0xA0000000)?; // s5 is set to zero at5FBD8 and never changed.
    let gp0 = pointer(owner, 0x5FD18, 0x74B84, 0x1F801810)?;
    let xy = rectangle.read32(owner, 0x5FD1C, 0)?;
    owner.write(0x5FD24, gp0, 4, xy)?;
    let gp0 = pointer(owner, 0x5FD2C, 0x74B84, 0x1F801810)?;
    let wh = rectangle.read32(owner, 0x5FD30, 4)?;
    owner.write(0x5FD38, gp0, 4, wh)?;
    for _ in 0..remainder {
        let word = match source {
            PixelSource::Memory(base) => owner.read_pixels(0x5FD4C, base.wrapping_add(offset))?,
            PixelSource::Local(words) => {
                let word = words.get((offset / 4) as usize).copied().ok_or_else(|| {
                    fail(format!(
                        "GPU local image word missing at offset {offset:X}, PC5FD4C"
                    ))
                })?;
                [Some(word as u16), Some((word >> 16) as u16)]
            }
        };
        offset = offset.wrapping_add(4);
        let gp0 = pointer(owner, 0x5FD58, 0x74B84, 0x1F801810)?;
        owner.write_pixels(0x5FD64, gp0, word)?;
    }
    if blocks != 0 {
        let gp1 = pointer(owner, 0x5FD74, 0x74B88, 0x1F801814)?;
        owner.write(0x5FD7C, gp1, 4, 0x04000002)?;
        let madr = pointer(owner, 0x5FD84, 0x74B8C, 0x1F8010A0)?;
        let PixelSource::Memory(base) = source else {
            return Err(fail(
                "GPU caller-local DMA pointer at5FD8C requires a retained owner".into(),
            ));
        };
        owner.write(0x5FD8C, madr, 4, base.wrapping_add(offset))?;
        let bcr = pointer(owner, 0x5FD98, 0x74B90, 0x1F8010A4)?;
        owner.write(0x5FDA0, bcr, 4, (blocks as u32).wrapping_shl(16) | 16)?;
        let chcr = pointer(owner, 0x5FDA8, 0x74B94, 0x1F8010A8)?;
        owner.write(0x5FDB0, chcr, 4, 0x01000201)?;
    }
    Ok(0)
}

/// Required diagnostic and submission services for original LoadImage wrapper `5E888`.
pub trait WrapperOwner: Owner {
    /// Original byte load of the diagnostic mode.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Actual `60D9C` diagnostic, required only on its selected branch.
    fn report(&mut self, pc: u32, format: u32, arguments: &[u32]) -> Result<(), ActorError>;
    /// Actual `60154(5FBA0, rectangle, 8, pixels)` queue entry.
    fn queue_image(
        &mut self,
        pc: u32,
        rectangle: Rectangle,
        pixels: u32,
    ) -> Result<u32, ActorError>;
    /// Actual `60154(600B8, packet, 0x14, 0)` entry selected by MoveImage `5E948`. There is no
    /// default: an owner without the real draw queue fails before the call.
    fn queue_move(&mut self, pc: u32, packet: u32) -> Result<u32, ActorError> {
        Err(fail(format!(
            "GPU MoveImage queue owner missing at {pc:X}/{packet:X}"
        )))
    }
    /// Actual queue operation for a typed caller-local source; the default only supports RAM.
    fn queue_image_source(
        &mut self,
        pc: u32,
        rectangle: Rectangle,
        source: PixelSource<'_>,
    ) -> Result<u32, ActorError> {
        match source {
            PixelSource::Memory(pixels) => self.queue_image(pc, rectangle, pixels),
            PixelSource::Local(_) => Err(fail("GPU local image queue owner missing".into())),
        }
    }
}

/// Executes the exact rectangle diagnostic gates in `5E644`. Diagnostic output never cancels
/// submission: the original helper returns after the reports, leaving its rectangle unchanged.
pub fn validate_rectangle_5e644(
    owner: &mut impl WrapperOwner,
    label: u32,
    rectangle: Rectangle,
) -> Result<(), ActorError> {
    let mode = owner.read8(0x5E65C, 0x74A82)?;
    let report = match mode {
        1 => {
            let w = i32::from(rectangle.read16(owner, 0x5E680, 4)? as i16);
            let max_w = i32::from(owner.read16(0x5E684, 0x74A84)? as i16);
            if max_w < w {
                true
            } else {
                let x = i32::from(rectangle.read16(owner, 0x5E698, 0)? as i16);
                if max_w < w.wrapping_add(x) {
                    true
                } else {
                    let y = i32::from(rectangle.read16(owner, 0x5E6B0, 2)? as i16);
                    let max_h = i32::from(owner.read16(0x5E6B4, 0x74A86)? as i16);
                    if max_h < y {
                        true
                    } else {
                        let h = i32::from(rectangle.read16(owner, 0x5E6C8, 6)? as i16);
                        max_h < y.wrapping_add(h) || w <= 0 || x < 0 || y < 0 || h <= 0
                    }
                }
            }
        }
        2 => true,
        _ => false,
    };
    if report {
        let target = owner.read32(0x5E718, 0x74A7C)?;
        if target != 0x60D9C {
            return Err(fail(format!(
                "GPU rectangle diagnostic target {target:X} at 5E718"
            )));
        }
        owner.report(0x5E720, if mode == 1 { 0x7BCD8 } else { 0x7BCF8 }, &[label])?;
        let x = i32::from(rectangle.read16(owner, 0x5E728, 0)? as i16) as u32;
        let y = i32::from(rectangle.read16(owner, 0x5E72C, 2)? as i16) as u32;
        let w = i32::from(rectangle.read16(owner, 0x5E730, 4)? as i16) as u32;
        let h = i32::from(rectangle.read16(owner, 0x5E734, 6)? as i16) as u32;
        let target = owner.read32(0x5E73C, 0x74A7C)?;
        if target != 0x60D9C {
            return Err(fail(format!(
                "GPU rectangle diagnostic target {target:X} at 5E73C"
            )));
        }
        owner.report(0x5E748, 0x7BCE4, &[x, y, w, h])?;
    }
    Ok(())
}

/// Original `5E888` wrapper, preserving table reads and validating actual callback targets.
pub fn execute_load_image_5e888(
    owner: &mut impl WrapperOwner,
    rectangle: Rectangle,
    pixels: u32,
) -> Result<u32, ActorError> {
    execute_load_source_5e888(owner, rectangle, PixelSource::Memory(pixels))
}

/// Original LoadImage wrapper with a typed caller-local source and no invented pointer.
pub fn execute_load_source_5e888(
    owner: &mut impl WrapperOwner,
    rectangle: Rectangle,
    source: PixelSource<'_>,
) -> Result<u32, ActorError> {
    validate_rectangle_5e644(owner, 0x7BD14, rectangle)?;
    let table = owner.read32(0x5E8B8, 0x74A78)?;
    let callback = owner.read32(0x5E8C0, table.wrapping_add(0x20))?;
    let queue = owner.read32(0x5E8C4, table.wrapping_add(8))?;
    if callback != 0x5FBA0 || queue != 0x60154 {
        return Err(fail(format!(
            "GPU image dispatch at 5E8CC: {queue:X}/{callback:X}"
        )));
    }
    owner.queue_image_source(0x5E8CC, rectangle, source)
}

/// Original MoveImage wrapper `5E948(rectangle, x, y)` in its exact read/store/call order.
///
/// After the `5E644` diagnostic, a zero signed width or height returns `-1` without stores. The
/// three packet words `74B24`, `74B20` and `74B28` are completed before the dispatch-table reads;
/// the prebuilt GP0(80h) list at `74B18` is then queued with byte count `0x14` and payload zero.
pub fn execute_move_image_5e948(
    owner: &mut impl WrapperOwner,
    rectangle: Rectangle,
    x: u32,
    y: u32,
) -> Result<u32, ActorError> {
    validate_rectangle_5e644(owner, 0x7BD2C, rectangle)?;
    if rectangle.read16(owner, 0x5E978, 4)? == 0 {
        return Ok(u32::MAX);
    }
    if rectangle.read16(owner, 0x5E988, 6)? == 0 {
        return Ok(u32::MAX);
    }
    let destination = y.wrapping_shl(16) | (x & 0xFFFF);
    let source = rectangle.read32(owner, 0x5E9B0, 0)?;
    let table = owner.read32(0x5E9B8, 0x74A78)?;
    owner.write(0x5E9C0, 0x74B24, 4, destination)?;
    owner.write(0x5E9C4, 0x74B20, 4, source)?;
    let size = rectangle.read32(owner, 0x5E9C8, 4)?;
    owner.write(0x5E9D0, 0x74B28, 4, size)?;
    let callback = owner.read32(0x5E9D4, table.wrapping_add(0x18))?;
    let queue = owner.read32(0x5E9D8, table.wrapping_add(8))?;
    if callback != 0x600B8 || queue != 0x60154 {
        return Err(fail(format!(
            "GPU MoveImage dispatch at 5E9E0: {queue:X}/{callback:X}"
        )));
    }
    owner.queue_move(0x5E9E0, 0x74B18)
}
