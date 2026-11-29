//! Physical TPSX phase on the retained archive, allocator, loading session and GPU.
//!
//! The byte owner keeps the real RLE stores past its nominal allocation. Rolling the allocator
//! back does not erase those bytes: later pool construction can consume their actual residue.
//! File selection, the caller's copied rectangle template and earlier loading state are inputs.
use crate::{
    ActorError,
    effect_nodes::Store,
    sound_init::{SoundAllocatorEvent, SoundRollbackOutcome},
    sound_native_machine,
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform,
    startup_gpu_upload::Rectangle,
    startup_graphics_device::{GraphicsDevice, ImageSource, Operation},
    startup_loading_service::Session,
    startup_native_archive::{Destination, Read, Reader},
    startup_tpsx_phase as phase, startup_tpsx_rle as rle,
};

fn error(message: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup TPSX construction: {message}"))
}

/// Actual physical resource and scratch bytes, with independent validity.
/// Allocator rollback never clears this owner. It is move-only and contains no reference state.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Payload {
    session: crate::startup_loading_service::SessionIdentity,
    base: u32,
    chunk_len: u32,
    bytes: Vec<Option<u8>>,
    transferred: Vec<std::ops::Range<u32>>,
}
impl Payload {
    fn new(
        base: u32,
        chunk_len: u32,
        session: crate::startup_loading_service::SessionIdentity,
    ) -> Result<Self, ActorError> {
        if base == 0 || base & 3 != 0 || chunk_len == 0 {
            return Err(error("null, empty or unaligned chunk allocation"));
        }
        let mut payload = Self {
            session,
            base,
            chunk_len,
            bytes: Vec::new(),
            transferred: Vec::new(),
        };
        payload.extend_to(base, chunk_len)?;
        Ok(payload)
    }
    /// Actual chunk allocation return, also the beginning of this physical span.
    pub const fn base(&self) -> u32 {
        self.base
    }
    /// Chunk byte count, excluding all later decoder stores.
    pub const fn chunk_len(&self) -> u32 {
        self.chunk_len
    }
    /// Real written/allocated span including unknown alignment gaps and oversized decoder output.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    fn offset(&self, address: u32, width: u32) -> Result<std::ops::Range<usize>, ActorError> {
        let end = address
            .checked_add(width)
            .ok_or_else(|| error("physical span wraps"))?;
        if address < self.base || end > 0x200000 {
            return Err(error(format!(
                "physical span outside TPSX owner {address:#X}+{width:#X}"
            )));
        }
        if let Some(r) = self
            .transferred
            .iter()
            .find(|r| address < r.end && r.start < end)
        {
            return Err(error(format!(
                "physical span {address:#X}+{width:#X} already moved to its typed owner {:#X}..{:#X}",
                r.start, r.end
            )));
        }
        Ok((address - self.base) as usize..(end - self.base) as usize)
    }
    /// Commit a checked, disjoint storage transfer after its typed representation is prepared.
    /// No guest store occurs; subsequent access through this former owner is forbidden.
    pub(crate) fn check_release_spans(&self, spans: &[(u32, u32)]) -> Result<(), ActorError> {
        let mut ranges = Vec::new();
        for &(address, bytes) in spans {
            let range = self.offset(address, bytes)?;
            if range.end > self.bytes.len()
                || ranges.iter().any(|old: &std::ops::Range<usize>| {
                    range.start < old.end && old.start < range.end
                })
            {
                return Err(error("invalid physical storage transfer"));
            }
            ranges.push(range);
        }
        Ok(())
    }
    pub(crate) fn release_spans(&mut self, spans: &[(u32, u32)]) -> Result<(), ActorError> {
        self.check_release_spans(spans)?;
        for &(address, bytes) in spans {
            let range = (address - self.base) as usize..(address + bytes - self.base) as usize;
            self.transferred
                .push(self.base + range.start as u32..self.base + range.end as u32);
            for byte in self
                .bytes
                .get_mut(range)
                .ok_or_else(|| error("transfer span"))?
            {
                *byte = None;
            }
        }
        Ok(())
    }
    pub(crate) fn extend_to(&mut self, address: u32, width: u32) -> Result<(), ActorError> {
        let end = self.offset(address, width)?.end;
        if end > self.bytes.len() {
            self.bytes
                .try_reserve_exact(end - self.bytes.len())
                .map_err(|_| error("host allocation"))?;
            self.bytes.resize(end, None);
        }
        Ok(())
    }
    /// Transfer a later temporary allocation's final bytes over this earlier scratch span.
    /// Later writes replace validity too; no stale decoded byte survives an unknown new lane.
    pub(crate) fn adopt_temporary_tail(
        &mut self,
        address: u32,
        bytes: Vec<Option<u8>>,
    ) -> Result<(), ActorError> {
        let width = u32::try_from(bytes.len()).map_err(|_| error("temporary tail size"))?;
        self.extend_to(address, width)?;
        let range = self.offset(address, width)?;
        self.bytes
            .get_mut(range)
            .ok_or_else(|| error("temporary tail span"))?
            .copy_from_slice(&bytes);
        Ok(())
    }
    /// Inspects actual bytes without turning uninitialized or unwritten lanes into zeroes.
    pub fn view(&self, address: u32, bytes: u32) -> Result<Vec<Option<u8>>, ActorError> {
        let range = self.offset(address, bytes)?;
        Ok(range
            .map(|i| self.bytes.get(i).copied().flatten())
            .collect())
    }
    /// Move still-known lanes from the retired scalar/packet owner into an unwritten allocation.
    /// New loader writes win; absent residual bytes stay unknown. This is an ownership transfer,
    /// not a source store or a successful read of uninitialized memory.
    pub(crate) fn adopt_retained_globals(
        &mut self,
        globals: &mut crate::engine_globals::Globals,
        address: u32,
        width: u32,
    ) -> Result<(), ActorError> {
        self.extend_to(address, width)?;
        for (lane, index) in self.offset(address, width)?.enumerate() {
            let a = address + lane as u32;
            if self.bytes.get(index).is_some_and(Option::is_none) {
                let prior = globals
                    .bytes(a & !3)
                    .get((a & 3) as usize)
                    .copied()
                    .flatten();
                if let Some(slot) = self.bytes.get_mut(index) {
                    *slot = prior;
                }
            }
        }
        globals.retire(address, width);
        Ok(())
    }
    /// Read a complete aligned scalar from the actual remaining physical owner.
    /// Unknown lanes, moved spans and unsupported widths fail without changing the payload.
    pub fn read(&self, pc: u32, address: u32, width: u32) -> Result<u32, ActorError> {
        if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(width) {
            return Err(error(format!("unaligned read at {pc:#X}/{address:#X}")));
        }
        let mut value = 0;
        for (lane, index) in self.offset(address, width)?.enumerate() {
            let byte = self.bytes.get(index).copied().flatten().ok_or_else(|| {
                error(format!(
                    "unknown byte at {pc:#X}/{:#X}",
                    address + lane as u32
                ))
            })?;
            value |= u32::from(byte) << (8 * lane);
        }
        Ok(value)
    }
    pub(crate) fn write(
        &mut self,
        pc: u32,
        address: u32,
        width: u32,
        value: u32,
    ) -> Result<(), ActorError> {
        if !address.is_multiple_of(width) {
            return Err(error(format!("unaligned store at {pc:#X}/{address:#X}")));
        }
        self.extend_to(address, width)?;
        for (lane, index) in self.offset(address, width)?.enumerate() {
            *self
                .bytes
                .get_mut(index)
                .ok_or_else(|| error("physical byte disappeared"))? =
                Some((value >> (lane * 8)) as u8);
        }
        Ok(())
    }
    /// Commits the source `1EF2C` undo records in their reached order into the live `1EC18`
    /// allocation. Each record stores its color pointer at +4 before the original color at +0.
    /// Bytes beyond the written prefix, including unknown lanes, are preserved.
    pub fn write_lighting_undo(
        &mut self,
        base: u32,
        length: u32,
        dpsx_base: u32,
        entries: &[crate::world_light::ColorWrite],
    ) -> Result<(), ActorError> {
        for (index, entry) in entries.iter().enumerate() {
            let offset = u32::try_from(index)
                .ok()
                .and_then(|n| n.checked_mul(8))
                .ok_or_else(|| error("lighting undo offset"))?;
            if offset.checked_add(8).is_none_or(|end| end > length) {
                return Err(error("1EF2C undo record outside the 1EC18 allocation"));
            }
            let address = base
                .checked_add(offset)
                .ok_or_else(|| error("lighting undo address"))?;
            let color = u32::try_from(entry.color_index)
                .ok()
                .and_then(|i| i.checked_mul(4))
                .and_then(|i| dpsx_base.checked_add(i))
                .ok_or_else(|| error("lighting color pointer"))?;
            self.write(0x1EF2C, address + 4, 4, color)?;
            self.write(0x1EF2C, address, 4, entry.before)?;
        }
        Ok(())
    }
    pub(crate) fn belongs_to<G>(&self, session: &Session<G>) -> bool {
        self.session.same(session.identity())
    }
    fn image(&self, address: u32) -> Result<Image, ActorError> {
        let mut words = Vec::with_capacity(65536);
        let mut known = Vec::with_capacity(65536);
        for pair in self.view(address, 0x20000)?.chunks_exact(2) {
            match pair {
                [Some(lo), Some(hi)] => {
                    words.push(u16::from_le_bytes([*lo, *hi]));
                    known.push(true);
                }
                [None, None] => {
                    words.push(0);
                    known.push(false);
                }
                _ => return Err(error("partially known image halfword")),
            }
        }
        Ok(Image {
            base: address,
            words,
            known,
        })
    }
}
impl Destination for Payload {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        if address < self.base || address - self.base >= self.chunk_len {
            return Ok(false);
        }
        self.write(pc, address, 1, u32::from(value))?;
        Ok(true)
    }
}

/// Live services borrowed for this one source phase.
pub struct Context<'a, O> {
    /// Loader scalars and the retained text/graphics owners.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Actual native I/O, clock and interrupt owners.
    pub services: &'a mut Services<O>,
    /// Same CPU allocator as native sound and the later resource phases.
    pub table: &'a mut LiveTable,
}
/// Actual source argument and finite host guards. None of the guards means source completion.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Original `107EC`/`10CF4` byte count.
    pub chunk_len: u32,
    /// Bound for physical archive copies/polls.
    pub copy_budget: usize,
    /// Bound for each nested native I/O helper.
    pub io_budget: usize,
    /// Bound for RLE halfword accesses after its real allocation.
    pub decode_budget: usize,
    /// Bound for page uploads.
    pub upload_budget: usize,
}
/// Source completion, actual decoder counters and allocator rollback result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Completed source phase and physical cursor values.
    pub phase: phase::Report,
    /// Actual decoder return, absent on the raw pixel path.
    pub decode: Option<rle::Report>,
    /// Original unsigned-bound rollback decision.
    pub rollback: SoundRollbackOutcome,
}
struct Image {
    base: u32,
    words: Vec<u16>,
    known: Vec<bool>,
}
impl Image {
    fn source(&self) -> Result<ImageSource<'_>, ActorError> {
        ImageSource::new(self.base, &self.words, &self.known)
    }
}

/// One terminal-or-completed TPSX phase, retaining all physical prefixes and nested journals.
#[derive(Debug, Default)]
pub struct Construction {
    payload: Option<Payload>,
    image: Option<ResourceImage>,
    reader: Reader,
    stores: Vec<Store>,
    allocator_events: Vec<SoundAllocatorEvent>,
    decode: Option<rle::Report>,
    rollback: Option<SoundRollbackOutcome>,
    report: Option<Report>,
    terminal: bool,
}
/// Immutable bytes from this phase's actual file read, before decoder/allocator reuse.
/// Mutable texture records remain in the physical owner until their later typed transfer.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct ResourceImage {
    bytes: Vec<u8>,
}
impl ResourceImage {
    /// The actual source chunk; this accessor cannot replace its provenance.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
impl Construction {
    /// Creates an unused source phase without allocations or mutations.
    pub fn new() -> Self {
        Self::default()
    }
    /// Physical chunk/scratch owner after any completed source prefix.
    pub fn payload(&self) -> Option<&Payload> {
        self.payload.as_ref()
    }
    /// Actual archive copy journal and terminal status.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }
    /// Completed scalar and decoder stores in source order; archive copies remain reader-owned.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Actual allocator events, including any failed phase's completed allocation.
    pub fn allocator_events(&self) -> &[SoundAllocatorEvent] {
        &self.allocator_events
    }
    /// Successful source endpoint, absent after failure.
    pub const fn report(&self) -> Option<Report> {
        self.report
    }
    /// Whether retry would incorrectly execute a source prefix twice.
    pub const fn is_terminal(&self) -> bool {
        self.terminal || self.report.is_some()
    }
    /// Moves completed physical bytes to the next loader/pool owner. Failure returns this owner.
    pub fn into_payload(self) -> Result<Payload, Box<Self>> {
        self.into_loaded().map(|(payload, _)| payload)
    }
    pub(crate) fn into_loaded(mut self) -> Result<(Payload, ResourceImage), Box<Self>> {
        if self.report.is_none() || self.payload.is_none() || self.image.is_none() {
            return Err(Box::new(self));
        }
        match (self.payload.take(), self.image.take()) {
            (Some(p), Some(image)) => Ok((p, image)),
            (payload, image) => {
                self.payload = payload;
                self.image = image;
                Err(Box::new(self))
            }
        }
    }
    /// Executes `18054..1825C` once. `rectangles` is the caller's prior 32-byte template copy;
    /// rectangle bounds are checked only at the reached LoadImage call, after preceding sync.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        rectangles: &[[u16; 4]; 4],
    ) -> Result<Report, ActorError> {
        if self.is_terminal() {
            return Err(error("retry after failure or completion"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        context.session.update(|_| Ok(()))?;
        let result = phase::execute(
            &mut Adapter {
                construction: self,
                context,
                input,
                rectangles,
                active_image: None,
            },
            input.chunk_len,
            input.upload_budget,
        );
        let result = result.and_then(|phase| {
            Ok(Report {
                phase,
                decode: self.decode,
                rollback: self
                    .rollback
                    .ok_or_else(|| error("missing actual rollback"))?,
            })
        });
        match result {
            Ok(report) => {
                self.report = Some(report);
                Ok(report)
            }
            Err(e) => {
                self.terminal = true;
                Err(e)
            }
        }
    }
}

struct Adapter<'a, 'rect, O> {
    construction: &'a mut Construction,
    context: Context<'a, O>,
    input: Input,
    rectangles: &'rect [[u16; 4]; 4],
    active_image: Option<Image>,
}
impl<O: FnMut(sound_sdk_platform::Event)> Adapter<'_, '_, O> {
    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError> {
        let events = &mut self.construction.allocator_events;
        let base = self
            .context
            .table
            .allocate_scene_observed(bytes, pc, |e| events.push(e))
            .map_err(error)?;
        if pc == 0x1805C {
            self.construction.payload = Some(Payload::new(
                base,
                bytes,
                self.context.session.identity().clone(),
            )?);
        } else {
            // Keep original allocation size. This creates unknown nominal bytes without clearing
            // overlapping old data; real decoder stores may extend farther through the same owner.
            self.payload()?.extend_to(base, bytes)?;
        }
        Ok(base)
    }
    fn payload(&mut self) -> Result<&mut Payload, ActorError> {
        self.construction
            .payload
            .as_mut()
            .ok_or_else(|| error("missing allocation"))
    }
    fn graphics(&mut self, operation: Operation) -> Result<(), ActorError> {
        let image = self.active_image.as_ref().map(Image::source).transpose()?;
        let session = &mut *self.context.session;
        self.context
            .services
            .with_graphics_clock(self.context.table, |clock| {
                session
                    .update(|parts| {
                        let result = if let Some(image) = image {
                            parts.graphics.execute_with_image(
                                &mut parts.globals,
                                clock,
                                operation,
                                image,
                            )
                        } else {
                            parts.graphics.execute(&mut parts.globals, clock, operation)
                        };
                        result.map(|_| ())
                    })
                    .map_err(|e| sound_native_machine::Error::Loading(Box::new(e)))
            })
            .map_err(error)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> rle::Owner for Adapter<'_, '_, O> {
    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError> {
        self.allocate(pc, bytes)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.payload()?.read(pc, address, 2).map(|v| v as u16)
    }
    fn write16(&mut self, pc: u32, address: u32, value: u16) -> Result<(), ActorError> {
        self.payload()?.write(pc, address, 2, u32::from(value))?;
        self.construction.stores.push(Store {
            pc,
            address,
            width: 2,
            value: u32::from(value),
        });
        Ok(())
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> phase::Owner for Adapter<'_, '_, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.context
            .session
            .update(|p| p.globals.read(pc, address, 1))
            .map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if let Some(payload) = &self.construction.payload
            && address >= payload.base
        {
            return payload.read(pc, address, 4);
        }
        self.context
            .session
            .update(|p| p.globals.read(pc, address, 4))
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.context
            .session
            .update(|p| p.globals.write(pc, address, 4, value))?;
        self.construction.stores.push(Store {
            pc,
            address,
            width: 4,
            value,
        });
        Ok(())
    }
    fn call(&mut self, call: phase::Call) -> Result<Option<u32>, ActorError> {
        use phase::Call;
        match call {
            Call::Allocate { pc, bytes } => self.allocate(pc, bytes).map(Some),
            Call::Read {
                destination, bytes, ..
            } => {
                let payload = self
                    .construction
                    .payload
                    .as_mut()
                    .ok_or_else(|| error("read before allocation"))?;
                self.construction.reader.read(
                    self.context.services,
                    self.context.table,
                    payload,
                    Read {
                        address: destination,
                        bytes,
                        copy_budget: self.input.copy_budget,
                        io_budget: self.input.io_budget,
                    },
                )?;
                let bytes = payload
                    .view(destination, bytes)?
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| error("incomplete actual TPSX source bytes"))?;
                self.construction.image = Some(ResourceImage { bytes });
                Ok(None)
            }
            Call::Decode { source, pages, .. } => {
                let report = rle::execute(self, source, pages, self.input.decode_budget)?;
                self.construction.decode = Some(report);
                Ok(Some(report.output))
            }
            Call::DrawSync { .. } => {
                self.graphics(Operation::DrawSync(0))?;
                Ok(None)
            }
            Call::LoadImage {
                rectangle_index,
                pixels,
                ..
            } => {
                let rectangle = *self
                    .rectangles
                    .get(rectangle_index as usize)
                    .ok_or_else(|| error("caller rectangle table exhausted"))?;
                self.active_image = Some(self.payload()?.image(pixels)?);
                self.graphics(Operation::LoadImage {
                    rectangle: Rectangle::Local(rectangle),
                    pixels,
                })?;
                Ok(None)
            }
            Call::Rollback { pc, pointer } => {
                let events = &mut self.construction.allocator_events;
                self.construction.rollback = Some(
                    self.context
                        .table
                        .rollback_scene_address_observed(pointer, pc, |e| events.push(e))
                        .map_err(error)?,
                );
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod retained_residue049 {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{
        engine_globals::Globals,
        startup_language_text::LanguageText,
        startup_loading_service::{LoadingFont, Parts},
    };
    #[test]
    fn lighting_undo_stores_prefix_and_keeps_unwritten_lanes_unknown() {
        let session = Session::new(Parts {
            globals: Globals::new(),
            text: LoadingFont::Pending { dirty: false },
            language: LanguageText::from_loaded_payload(&vec![0; 0x14f * 4], 0, 0).unwrap(),
            graphics: (),
            stores: Vec::new(),
        });
        let base = 0x100000;
        let mut payload = Payload::new(base, 16, session.identity().clone()).unwrap();
        let entry = crate::world_light::ColorWrite {
            slot: 0,
            receiver: 0,
            group: 0,
            surface: 0,
            vertex: 0,
            orientation: crate::world_light::Orientation::from_group_flags(0),
            color_index: 3,
            before: 0x12345678,
            after: 0,
            distance_squared: 0,
            delta: 0,
        };
        assert!(
            payload
                .write_lighting_undo(base, 8, 0xC0000, &[entry, entry])
                .is_err()
        );
        assert_eq!(payload.read(0, base, 4).unwrap(), 0x12345678);
        assert_eq!(payload.read(0, base + 4, 4).unwrap(), 0xC000C);
        assert!(payload.read(0, base + 8, 4).is_err());
        payload
            .write_lighting_undo(base, 16, 0xC0000, &[entry])
            .unwrap();
        assert!(payload.read(0, base + 8, 4).is_err());
    }

    #[test]
    fn menu_reuse_moves_actual_lanes_and_rejects_retired_spans() {
        let session = Session::new(Parts {
            globals: Globals::new(),
            text: LoadingFont::Pending { dirty: false },
            language: LanguageText::from_loaded_payload(&vec![0; 0x14f * 4], 0, 0).unwrap(),
            graphics: (),
            stores: Vec::new(),
        });
        let base = 0x100000;
        let mut payload = Payload::new(base, 16, session.identity().clone()).unwrap();
        payload.write(1, base, 4, 0x11223344).unwrap();
        payload
            .adopt_temporary_tail(base, vec![Some(0xAA), None, Some(0xBB), None])
            .unwrap();
        assert_eq!(
            payload.view(base, 4).unwrap(),
            vec![Some(0xAA), None, Some(0xBB), None]
        );
        let mut font = crate::startup_font_payload::Payload::new();
        font.claim(crate::startup_font_payload::Kind::Font, base, 4)
            .unwrap();
        font.adopt_reused(crate::startup_font_payload::Kind::Font, &mut payload)
            .unwrap();
        assert_eq!(
            font.bytes(crate::startup_font_payload::Kind::Font).unwrap(),
            &[Some(0xAA), None, Some(0xBB), None]
        );
        assert!(font.read(2, base, 4).is_err());
        assert!(payload.view(base, 1).is_err());
        assert!(payload.adopt_temporary_tail(base, vec![Some(9)]).is_err());
        assert_eq!(payload.view(base + 4, 4).unwrap(), vec![None; 4]);
    }
    #[test]
    fn transferred_residue_keeps_new_writes_partial_validity_and_owner_boundaries() {
        let session = Session::new(Parts {
            globals: Globals::new(),
            text: LoadingFont::Pending { dirty: false },
            language: LanguageText::from_loaded_payload(&vec![0; 0x14f * 4], 0, 0).unwrap(),
            graphics: (),
            stores: Vec::new(),
        });
        let base = 0x100000;
        let mut payload = Payload::new(base, 16, session.identity().clone()).unwrap();
        let mut prior = Globals::new();
        prior.insert(base, 0x11223344);
        prior.write(1, base + 6, 1, 0xAA).unwrap();
        payload.write(2, base, 2, 0xCDEF).unwrap();
        payload.adopt_retained_globals(&mut prior, base, 8).unwrap();
        assert_eq!(payload.read(3, base, 4).unwrap(), 0x1122CDEF);
        assert!(payload.read(3, base + 4, 4).is_err());
        assert_eq!(
            payload.view(base + 4, 4).unwrap(),
            vec![None, None, Some(0xAA), None]
        );
        assert_eq!(prior.bytes(base), [None; 4]);
        assert_eq!(prior.bytes(base + 4), [None; 4]);
        payload.release_spans(&[(base + 8, 4)]).unwrap();
        prior.insert(base + 8, 0x12345678);
        assert!(
            payload
                .adopt_retained_globals(&mut prior, base + 8, 4)
                .is_err()
        );
        assert_eq!(prior.get(&(base + 8)), Some(0x12345678));
    }
}
