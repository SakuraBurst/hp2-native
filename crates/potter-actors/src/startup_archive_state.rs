//! Main-archive sector buffers and scalar state, separate from the sound stream descriptors.
//!
//! The sixteen buffer pointers come from executable data at `7CADC`. Buffer bytes and BSS
//! scalars start unknown. Opening a file, executing callbacks and choosing the initial BSS
//! boundary remain caller operations; constructing this owner does none of them.

use crate::{ActorError, effect_nodes::Store, engine_globals::Globals};

const POINTERS: u32 = 0x7CADC;
const SECTOR_BYTES: usize = 0x800;

/// Completed effects on this archive owner, including physical DMA writes.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A completed original scalar instruction.
    Store(Store),
    /// Actual bytes delivered by one DMA transaction; this is not a CPU store instruction.
    DmaWrite {
        /// Actual destination address.
        address: u32,
        /// Delivered bytes in memory order.
        bytes: Vec<u8>,
    },
}

#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Buffer {
    base: u32,
    bytes: Vec<Option<u8>>,
}

/// Move-only main-archive state shared by its reader and both interrupt callbacks.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct State {
    pointers: [u32; 16],
    buffers: Vec<Buffer>,
    globals: Globals,
    // Lent, not copied, to the SDK while it executes the synchronous response writes.
    response: Option<[Option<u8>; 8]>,
    events: Vec<Event>,
    index: Option<(u32, Vec<u8>)>,
}

fn error(message: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native archive owner: {message}"))
}

fn scalar(address: u32) -> bool {
    matches!(address, 0x7DD20..=0x7DD23 | 0x7DD40..=0x7DD47 | 0x7DD58..=0x7DD97)
}

impl State {
    /// Reads the immutable pointer table. No sector or BSS contents are inferred from it.
    /// Invalid pointer spans are native ownership guards, not original MIPS checks.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ActorError> {
        let offset = usize::try_from(POINTERS - 0xF800).map_err(error)?;
        let raw = source
            .get(offset..offset + 64)
            .ok_or_else(|| error("missing executable buffer pointer table"))?;
        let mut pointers = [0; 16];
        let mut buffers: Vec<Buffer> = Vec::new();
        for (pointer, raw) in pointers.iter_mut().zip(raw.chunks_exact(4)) {
            let bytes: [u8; 4] = raw.try_into().map_err(error)?;
            let base = u32::from_le_bytes(bytes);
            let end = base
                .checked_add(0x800)
                .ok_or_else(|| error("buffer wraps"))?;
            if base == 0 || !base.is_multiple_of(4) || end > 0x200000 {
                return Err(error("buffer outside aligned guest RAM"));
            }
            if buffers
                .iter()
                .any(|b| base < b.base + 0x800 && end > b.base)
                || (base < POINTERS + 64 && end > POINTERS)
                || (base < 0x7DD98 && end > 0x7DD20)
            {
                return Err(error("overlapping archive buffers or scalar storage"));
            }
            *pointer = base;
            buffers.push(Buffer {
                base,
                bytes: vec![None; SECTOR_BYTES],
            });
        }
        Ok(Self {
            pointers,
            buffers,
            globals: Globals::new(),
            response: Some([None; 8]),
            events: Vec::new(),
            index: None,
        })
    }

    /// Explicit earlier109BC boundary: checked POTTER.DIR bytes, their executable-derived
    /// allocation coordinate, and the ISO-derived POTTER.DAT position. No boot I/O is claimed.
    pub fn install_index_boundary(
        &mut self,
        index: &[u8],
        base: u32,
        data_lba: u32,
    ) -> Result<(), ActorError> {
        if self.index.is_some() || !base.is_multiple_of(4) {
            return Err(error("index boundary already installed or unaligned"));
        }
        let count = u32::from_le_bytes(
            index
                .get(..4)
                .and_then(|b| b.try_into().ok())
                .ok_or_else(|| error("index count missing"))?,
        );
        if u64::from(count) * 20 + 4 != index.len() as u64 {
            return Err(error("index boundary length"));
        }
        base.checked_add(count.checked_mul(20).ok_or_else(|| error("index size"))?)
            .ok_or_else(|| error("index address overflow"))?;
        self.globals.write(0, 0x7DD80, 4, base)?;
        self.globals.write(0, 0x7DD94, 4, count)?;
        for (i, byte) in crate::sound_cd_dispatch::cd_int_to_pos(data_lba)
            .iter()
            .enumerate()
        {
            self.globals
                .write(0, 0x7DD40 + i as u32, 1, u32::from(*byte))?;
        }
        self.index = Some((
            base,
            index
                .get(4..)
                .ok_or_else(|| error("archive index header"))?
                .to_vec(),
        ));
        Ok(())
    }

    /// Actual pointer-table values, without a synthesized fixed-address ring.
    pub const fn pointers(&self) -> &[u32; 16] {
        &self.pointers
    }

    /// Retained validity of one actual ring buffer.
    pub fn buffer(&self, index: usize) -> Option<&[Option<u8>]> {
        self.buffers
            .get(index)
            .map(|buffer| buffer.bytes.as_slice())
    }

    /// Completed owner effects, in execution order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Releases completed observations and their storage, preserving all live archive state.
    pub(crate) fn discard_events(&mut self) {
        self.events = Vec::new();
    }

    fn buffer_span(
        &self,
        address: u32,
        length: usize,
    ) -> Result<Option<(usize, usize)>, ActorError> {
        let length = u32::try_from(length).map_err(error)?;
        let end = address
            .checked_add(length)
            .ok_or_else(|| error("access wraps"))?;
        for (index, buffer) in self.buffers.iter().enumerate() {
            let buffer_end = buffer.base + 0x800;
            if address < buffer_end && end > buffer.base {
                if address < buffer.base || end > buffer_end {
                    return Err(error("access crosses a sector buffer boundary"));
                }
                return Ok(Some((index, (address - buffer.base) as usize)));
            }
        }
        Ok(None)
    }

    /// Validates a proposed DMA destination without changing validity or publishing an event.
    pub fn owns_dma(&self, address: u32, length: usize) -> Result<bool, ActorError> {
        if length == 0 {
            return Err(error("empty DMA span"));
        }
        self.buffer_span(address, length).map(|span| span.is_some())
    }

    /// Strict unsigned scalar read on this owner. Unknown bytes never fall through to another owner.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
            return Err(error(format!(
                "unaligned {width}-byte read {address:#x} at {pc:#x}"
            )));
        }
        if width == 4 && (POINTERS..POINTERS + 64).contains(&address) {
            return self
                .pointers
                .get(((address - POINTERS) / 4) as usize)
                .copied()
                .ok_or_else(|| error("pointer table index"));
        }
        if let Some((base, bytes)) = &self.index
            && let Some(offset) = address.checked_sub(*base)
            && let Some(span) = bytes.get(offset as usize..offset as usize + usize::from(width))
        {
            return Ok(span
                .iter()
                .enumerate()
                .fold(0, |v, (i, b)| v | (u32::from(*b) << (i * 8))));
        }
        if (0x7DD58..0x7DD60).contains(&address) {
            let start = (address - 0x7DD58) as usize;
            let span = self
                .response
                .as_ref()
                .and_then(|r| r.get(start..start + usize::from(width)))
                .ok_or_else(|| error("archive response is lent or read crosses its boundary"))?;
            let mut value = 0;
            for (index, byte) in span.iter().enumerate() {
                value |= u32::from(byte.ok_or_else(|| error("unknown archive response byte"))?)
                    << (index * 8);
            }
            return Ok(value);
        }
        if scalar(address) && scalar(address.wrapping_add(u32::from(width) - 1)) {
            return self.globals.read(pc, address, width);
        }
        let (index, offset) = self
            .buffer_span(address, usize::from(width))?
            .ok_or_else(|| error(format!("unowned read {address:#x} at {pc:#x}")))?;
        let bytes = self
            .buffers
            .get(index)
            .and_then(|b| b.bytes.get(offset..offset + usize::from(width)))
            .ok_or_else(|| error("buffer read bounds"))?;
        let mut value = 0;
        for (index, byte) in bytes.iter().enumerate() {
            value |=
                u32::from(byte.ok_or_else(|| {
                    error(format!("unknown byte in read {address:#x} at {pc:#x}"))
                })?) << (index * 8);
        }
        Ok(value)
    }

    /// Completes an original scalar write. Only the archive's declared scalars are writable here.
    pub fn write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), ActorError> {
        if !matches!(width, 1 | 2 | 4)
            || !scalar(address)
            || !scalar(address.wrapping_add(u32::from(width) - 1))
        {
            return Err(error(format!(
                "unowned {width}-byte store {address:#x} at {pc:#x}"
            )));
        }
        if !address.is_multiple_of(u32::from(width)) {
            return Err(error("unaligned archive store"));
        }
        if (0x7DD58..0x7DD60).contains(&address) {
            let start = (address - 0x7DD58) as usize;
            let span = self
                .response
                .as_mut()
                .and_then(|r| r.get_mut(start..start + usize::from(width)))
                .ok_or_else(|| error("archive response is lent or store crosses its boundary"))?;
            for (slot, byte) in span.iter_mut().zip(value.to_le_bytes()) {
                *slot = Some(byte);
            }
        } else {
            self.globals.write(pc, address, width, value)?;
        }
        self.events.push(Event::Store(Store {
            pc,
            address,
            width,
            value,
        }));
        Ok(())
    }

    pub(crate) fn position_parameters(&self) -> [Option<u8>; 4] {
        self.globals.bytes(0x7DD20)
    }

    pub(crate) fn take_response(&mut self) -> Result<[Option<u8>; 8], ActorError> {
        self.response
            .take()
            .ok_or_else(|| error("archive response already lent"))
    }

    pub(crate) fn restore_response(&mut self, response: [Option<u8>; 8]) -> Result<(), ActorError> {
        if self.response.is_some() {
            return Err(error("archive response not lent"));
        }
        self.response = Some(response);
        Ok(())
    }

    /// Receives bytes from the actual DMA3 transfer. `false` means wholly outside this owner.
    /// A partial overlap fails before mutation so a sound-storage fallback cannot hide it.
    pub fn write_dma(&mut self, address: u32, input: &[u8]) -> Result<bool, ActorError> {
        if input.is_empty() {
            return Err(error("empty DMA write"));
        }
        let Some((index, offset)) = self.buffer_span(address, input.len())? else {
            return Ok(false);
        };
        let bytes = self
            .buffers
            .get_mut(index)
            .and_then(|b| b.bytes.get_mut(offset..offset + input.len()))
            .ok_or_else(|| error("buffer write bounds"))?;
        for (destination, source) in bytes.iter_mut().zip(input) {
            *destination = Some(*source);
        }
        self.events.push(Event::DmaWrite {
            address,
            bytes: input.to_vec(),
        });
        Ok(true)
    }
}
