//! Move-only composition of the physical UNIF loader and optional source loading-bar suffix.
//!
//! The selected UNIF stream must already be open. Allocation, archive I/O, loader globals and GPU
//! operations use their existing native owners. File selection and the earlier loading-bar
//! resource read remain explicit inputs. Every failure is terminal and retains completed effects.

use hp2_potter_language_frame::text::{FontTables, FontVram};

use crate::{
    ActorError,
    effect_nodes::Store,
    sound_init::SoundAllocatorEvent,
    sound_native_machine,
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform, startup_font_cache_init, startup_font_install,
    startup_font_payload::{AllocationBases, Kind, Payload},
    startup_gpu_upload::Rectangle,
    startup_graphics_device::{GraphicsDevice, ImageSource, Operation},
    startup_loading_service::Session,
    startup_native_archive::{Read, Reader},
    startup_native_text::NativeText,
};

const ICON_ROWS: u32 = 0x0006_FF28;
const IMAGE_X: u32 = 0x0007_DCD8;
const FONT_Y: u32 = 0x0007_DCDC;
const DIRTY: u32 = 0x0007_DCE0;

fn error(message: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup font construction: {message}"))
}

fn service_error(value: crate::sound_native_startup::Error) -> ActorError {
    error(value)
}

/// Borrows the three live owners required by one construction attempt.
pub struct Context<'a, O> {
    /// Loader globals, old text and actual graphics device.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Native CD, DMA, callback and graphics-clock services.
    pub services: &'a mut Services<O>,
    /// Shared allocator and native owner identities.
    pub table: &'a mut LiveTable,
}

/// Original UNIF byte count and explicit host execution bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Unmodified `107EC`/`10CF4` byte count.
    pub chunk_len: u32,
    /// Bound on archive copy and polling iterations.
    pub copy_budget: usize,
    /// Bound for each nested native archive I/O helper.
    pub io_budget: usize,
}

/// Successful bounded endpoint and the scalar values used by representation handoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Source allocation bases and `17D64` endpoint.
    pub installation: startup_font_install::Report,
    /// Actual X/Y words read after successful source installation.
    pub vram: FontVram,
    /// Current dirty flag retained from the existing text owner.
    pub dirty: bool,
    /// Completed source suffix when requested, absent for the original bounded `run` API.
    pub loading_tail: Option<startup_font_install::TailReport>,
}

/// Allocation and texture data retained independently of the new `Session` text owner.
#[derive(Debug)]
pub struct Handoff {
    report: Report,
    bases: AllocationBases,
    texture_tail: Vec<Option<u8>>,
}

impl Handoff {
    /// Bounded source result and final scalar handoff inputs.
    pub const fn report(&self) -> Report {
        self.report
    }

    /// Actual bases returned by the three shared allocator calls.
    pub const fn bases(&self) -> AllocationBases {
        self.bases
    }

    /// Texture bytes beyond the initialized `48*159*2` active region.
    pub fn texture_tail(&self) -> &[Option<u8>] {
        &self.texture_tail
    }
}

/// One terminal-or-successful physical UNIF construction.
///
/// The payload and reader remain owned here on every failure. On success the new text moves into
/// the same loading session, while allocation bases, texture tail and the replaced old text remain
/// available for ownership diagnostics. Neither this type nor `NativeText` is cloneable.
#[derive(Debug)]
pub struct Construction {
    payload: Option<Payload>,
    reader: Reader,
    stores: Vec<Store>,
    allocator_events: Vec<SoundAllocatorEvent>,
    handoff: Option<Handoff>,
    retired_text: Option<crate::startup_loading_service::LoadingFont>,
    terminal: bool,
}

impl Construction {
    /// Creates an unused composition without allocating or touching the archive stream.
    pub fn new() -> Self {
        Self {
            payload: Some(Payload::new()),
            reader: Reader::new(),
            stores: Vec::new(),
            allocator_events: Vec::new(),
            handoff: None,
            retired_text: None,
            terminal: false,
        }
    }

    /// Actual physical allocations and byte validity after success prerequisites or failure.
    pub const fn payload(&self) -> Option<&Payload> {
        self.payload.as_ref()
    }

    /// Archive reader, including its own completed copy/global store journal and terminal state.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }

    /// Completed install/cache stores in source order, excluding the reader's separate journal.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }

    /// Completed shared allocator events; no rollback is synthesized after a later failure.
    pub fn allocator_events(&self) -> &[SoundAllocatorEvent] {
        &self.allocator_events
    }

    /// Successful allocation/texture-tail handoff, absent before completion and after failure.
    pub const fn handoff(&self) -> Option<&Handoff> {
        self.handoff.as_ref()
    }

    /// Previous session text, moved rather than cloned only after checked successful handoff.
    pub fn retired_text(&self) -> Option<&NativeText> {
        self.retired_text
            .as_ref()
            .and_then(|font| font.loaded().ok())
    }
    /// Actual previous font entry, including an explicitly absent pre-UNIF payload.
    pub const fn retired_font(&self) -> Option<&crate::startup_loading_service::LoadingFont> {
        self.retired_text.as_ref()
    }

    /// Whether the bounded source and checked session handoff both completed.
    pub const fn is_complete(&self) -> bool {
        self.handoff.is_some()
    }

    /// Whether a failure or completed run forbids another attempt.
    pub const fn is_terminal(&self) -> bool {
        self.terminal || self.is_complete()
    }

    /// Executes `17AB4..17D64` once against the selected stream and actual owners.
    ///
    /// The old text remains the callback owner during resource reading. Its dirty flag survives
    /// cache reinitialization, which has no source writer for that flag. Any error preserves the physical
    /// payload and completed prefix; successful `17D64` does not select the loading-bar branch.
    pub fn run<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        tables: &FontTables,
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        self.run_selected(context, input, tables, None, None)
    }

    /// Executes the same physical installation and `17D64..17DF4` before moving its text owner.
    /// The loading image is the caller-retained 336-byte resource loaded by `19428`.
    pub fn run_with_loading_bar<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        tables: &FontTables,
        loading_bar: &[u8],
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        self.run_selected(context, input, tables, Some(loading_bar), None)
    }

    /// Install frontend font storage after transferring actual reused TPSX decoder bytes.
    /// The previous physical owner loses these spans; only source writes may replace them.
    pub fn run_with_reused_storage<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        tables: &FontTables,
        loading_bar: &[u8],
        previous: &mut crate::startup_tpsx_construction::Payload,
    ) -> Result<Report, ActorError> {
        self.run_selected(context, input, tables, Some(loading_bar), Some(previous))
    }

    fn run_selected<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        tables: &FontTables,
        loading_bar: Option<&[u8]>,
        previous: Option<&mut crate::startup_tpsx_construction::Payload>,
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        if self.is_terminal() {
            return Err(error("retry after failure or completion"));
        }
        // Reject a foreign pair before the first allocator mutation.
        context
            .services
            .check_table(context.table)
            .map_err(service_error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(service_error)?;
        // A failed loading callback or an already moved session cannot begin new allocations.
        context.session.update(|_| Ok(()))?;
        let result = self.run_inner(context, input, tables, loading_bar, previous);
        self.terminal |= result.is_err();
        result
    }

    fn run_inner<O>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
        tables: &FontTables,
        loading_bar: Option<&[u8]>,
        previous: Option<&mut crate::startup_tpsx_construction::Payload>,
    ) -> Result<Report, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        let Context {
            session,
            services,
            table,
        } = context;
        let (installation, loading_tail) = {
            let payload = self
                .payload
                .as_mut()
                .ok_or_else(|| error("physical payload missing before installation"))?;
            let mut adapter = Adapter {
                payload,
                previous,
                reader: &mut self.reader,
                session,
                services,
                table,
                tables,
                loading_bar,
                input,
                stores: &mut self.stores,
                allocator_events: &mut self.allocator_events,
            };
            let installation = startup_font_install::execute(&mut adapter, input.chunk_len)?;
            let tail = if loading_bar.is_some() {
                Some(startup_font_install::finish_loading_tail(
                    &mut adapter,
                    installation,
                )?)
            } else {
                None
            };
            (installation, tail)
        };

        // These are native representation-handoff reads after installation and its optional tail,
        // not invented source fetches.
        let (x, y, dirty) = session.update(|parts| {
            Ok((
                parts.globals.read(0, IMAGE_X, 4)?,
                parts.globals.read(0, FONT_Y, 4)?,
                parts.text.dirty(),
            ))
        })?;
        let vram = FontVram {
            x: x as i32,
            y: y as i32,
        };

        let payload = &mut self.payload;
        let handoff = &mut self.handoff;
        let retired_text = &mut self.retired_text;
        session.update(move |parts| {
            let physical = payload
                .take()
                .ok_or_else(|| error("physical payload missing at handoff"))?;
            let completed = match physical.finish(tables, vram, dirty) {
                Ok(completed) => completed,
                Err(failure) => {
                    let (physical, source_error) = failure.into_parts();
                    *payload = Some(physical);
                    return Err(source_error);
                }
            };
            let report = Report {
                installation,
                vram,
                dirty,
                loading_tail,
            };
            let (cache, bases, texture_tail) = completed.into_parts();
            let mut text = NativeText::from_initialized_cache(cache, *tables);
            text.select_physical_packets(bases.font())?;
            // The cache owns this flag; discard any stale diagnostic scalar mirror.
            parts.globals.remove(&DIRTY);
            let previous = std::mem::replace(&mut parts.text, text.into());
            *retired_text = Some(previous);
            *handoff = Some(Handoff {
                report,
                bases,
                texture_tail,
            });
            Ok(report)
        })
    }
}

impl Default for Construction {
    fn default() -> Self {
        Self::new()
    }
}

struct Adapter<'a, 'tables, O> {
    payload: &'a mut Payload,
    previous: Option<&'a mut crate::startup_tpsx_construction::Payload>,
    reader: &'a mut Reader,
    session: &'a mut Session<GraphicsDevice>,
    services: &'a mut Services<O>,
    table: &'a mut LiveTable,
    tables: &'tables FontTables,
    loading_bar: Option<&'tables [u8]>,
    input: Input,
    stores: &'a mut Vec<Store>,
    allocator_events: &'a mut Vec<SoundAllocatorEvent>,
}

impl<O> Adapter<'_, '_, O>
where
    O: FnMut(sound_sdk_platform::Event),
{
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if let Some(value) = self.payload.read(pc, address, width)? {
            return Ok(value);
        }
        if (ICON_ROWS..ICON_ROWS.wrapping_add(self.tables.icon_rows.len() as u32))
            .contains(&address)
        {
            if width != 1 {
                return Err(error(format!(
                    "non-byte immutable icon-row read at {pc:#x}/{address:#x}/{width}"
                )));
            }
            let index = usize::try_from(address.wrapping_sub(ICON_ROWS))
                .map_err(|_| error("icon-row host index"))?;
            return self
                .tables
                .icon_rows
                .get(index)
                .copied()
                .map(u32::from)
                .ok_or_else(|| error("icon-row index disappeared"));
        }
        self.session
            .update(|parts| parts.globals.read(pc, address, width))
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if address == 0x7DFF8 {
            if width != 4 {
                return Err(error("partial loading watchdog store"));
            }
            self.services
                .write_loading_watchdog(pc, value)
                .map_err(service_error)?;
        } else if !self.payload.write(pc, address, width, value)? {
            self.session
                .update(|parts| parts.globals.write(pc, address, width, value))?;
        }
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            4 => u32::MAX,
            _ => return Err(error(format!("invalid completed store width {width}"))),
        };
        self.stores.push(Store {
            pc,
            address,
            width,
            value: value & mask,
        });
        Ok(())
    }

    fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError> {
        let kind = match (pc, bytes) {
            (0x0001_7AB8, _) => Kind::Font,
            (0x0001_7AF8, 0x6000) => Kind::Texture,
            (0x0001_7B08, 0x300) => Kind::Slots,
            _ => {
                return Err(error(format!("foreign allocation call {pc:#x}/{bytes:#x}")));
            }
        };
        let events = &mut *self.allocator_events;
        let base = self
            .table
            .allocate_scene_observed(bytes, pc, |event| events.push(event))
            .map_err(error)?;
        self.payload.claim(kind, base, bytes)?;
        if let Some(previous) = self.previous.as_deref_mut() {
            self.payload.adopt_reused(kind, previous)?;
        }
        Ok(base)
    }

    fn read_font(&mut self, pc: u32, destination: u32, bytes: u32) -> Result<u32, ActorError> {
        if pc != 0x0001_7AC8
            || bytes != self.input.chunk_len
            || self.payload.base(Kind::Font) != Some(destination)
        {
            return Err(error(format!(
                "foreign UNIF read {pc:#x}/{destination:#x}/{bytes:#x}"
            )));
        }
        self.reader.read(
            self.services,
            self.table,
            self.payload,
            Read {
                address: destination,
                bytes,
                copy_budget: self.input.copy_budget,
                io_budget: self.input.io_budget,
            },
        )?;
        Ok(0)
    }

    fn initialize_cache(&mut self) -> Result<u32, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        startup_font_cache_init::execute(self)?;
        let session = &mut *self.session;
        self.services
            .with_graphics_clock(self.table, |clock| {
                session
                    .update(|parts| {
                        parts
                            .graphics
                            .initialize_font_palette(&mut parts.globals, clock)
                    })
                    .map_err(|value| sound_native_machine::Error::Loading(Box::new(value)))
            })
            .map_err(service_error)?;
        Ok(0)
    }

    fn draw_sync(&mut self, pc: u32, mode: u32) -> Result<u32, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        let (base, words, known) = if pc == 0x17DC0 {
            loading_image_words(self.loading_bar)?
        } else {
            image_words(self.payload)?
        };
        let image = ImageSource::new(base, &words, &known)?;
        let session = &mut *self.session;
        self.services
            .with_graphics_clock(self.table, |clock| {
                session
                    .update(|parts| {
                        parts
                            .graphics
                            .execute_with_image(
                                &mut parts.globals,
                                clock,
                                Operation::DrawSync(mode),
                                image,
                            )?
                            .ok_or_else(|| error("DrawSync returned no source value"))
                    })
                    .map_err(|value| sound_native_machine::Error::Loading(Box::new(value)))
            })
            .map_err(service_error)
    }

    fn load_image(&mut self, rectangle: [u16; 4], source: u32) -> Result<u32, ActorError>
    where
        O: FnMut(sound_sdk_platform::Event),
    {
        let (base, words, known) = if source == 0x7E164 {
            loading_image_words(self.loading_bar)?
        } else {
            image_words(self.payload)?
        };
        let image = ImageSource::new(base, &words, &known)?;
        let session = &mut *self.session;
        self.services
            .with_graphics_clock(self.table, |clock| {
                session
                    .update(|parts| {
                        parts
                            .graphics
                            .execute_with_image(
                                &mut parts.globals,
                                clock,
                                Operation::LoadImage {
                                    rectangle: Rectangle::Local(rectangle),
                                    pixels: source,
                                },
                                image,
                            )?
                            .ok_or_else(|| error("LoadImage returned no source value"))
                    })
                    .map_err(|value| sound_native_machine::Error::Loading(Box::new(value)))
            })
            .map_err(service_error)
    }
}

fn loading_image_words(bytes: Option<&[u8]>) -> Result<(u32, Vec<u16>, Vec<bool>), ActorError> {
    let bytes = bytes.ok_or_else(|| error("missing retained loading image"))?;
    if bytes.len() != 336 {
        return Err(error("loading image must contain 336 bytes"));
    }
    let (pairs, _) = bytes.as_chunks::<2>();
    let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    Ok((0x7E164, words, vec![true; 168]))
}

fn image_words(payload: &Payload) -> Result<(u32, Vec<u16>, Vec<bool>), ActorError> {
    // Expose the actual allocation; source clamps and queued reads remain GPU operations.
    let base = payload
        .base(Kind::Font)
        .ok_or_else(|| error("image before font allocation"))?;
    let bytes = payload
        .bytes(Kind::Font)
        .ok_or_else(|| error("font allocation missing"))?;
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(error("font image view is not word aligned"));
    }
    let mut words = Vec::with_capacity(bytes.len() / 2);
    let mut known = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        match pair {
            [Some(low), Some(high)] => {
                words.push(u16::from_le_bytes([*low, *high]));
                known.push(true);
            }
            [None, None] => {
                words.push(0);
                known.push(false);
            }
            _ => {
                return Err(error(format!(
                    "partially known font image halfword in {base:#x}"
                )));
            }
        }
    }
    Ok((base, words, known))
}

macro_rules! font_owner {
    ($trait:path) => {
        impl<O> $trait for Adapter<'_, '_, O>
        where
            O: FnMut(sound_sdk_platform::Event),
        {
            fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
                self.read(pc, address, 1).map(|value| value as u8)
            }
            fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
                self.read(pc, address, 2).map(|value| value as u16)
            }
            fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
                self.read(pc, address, 4)
            }
            fn write(
                &mut self,
                pc: u32,
                address: u32,
                width: u8,
                value: u32,
            ) -> Result<(), ActorError> {
                Adapter::write(self, pc, address, width, value)
            }
        }
    };
}

font_owner!(startup_font_cache_init::Owner);

impl<O> startup_font_install::Owner for Adapter<'_, '_, O>
where
    O: FnMut(sound_sdk_platform::Event),
{
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }

    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }

    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }

    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        Adapter::write(self, pc, address, width, value)
    }

    fn call(&mut self, call: startup_font_install::Call) -> Result<u32, ActorError> {
        use startup_font_install::Call;
        match call {
            Call::Allocate107ec { pc, bytes } => self.allocate(pc, bytes),
            Call::Read10cf4 {
                pc,
                destination,
                bytes,
            } => self.read_font(pc, destination, bytes),
            Call::Cache5b054 => self.initialize_cache(),
            Call::DrawSync5e5dc { pc, mode } => self.draw_sync(pc, mode),
            Call::LoadImage5e888 {
                rectangle, source, ..
            } => self.load_image(rectangle, source),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::unwrap_used)]

    use super::*;

    const FONT: u32 = 0x1000;

    fn payload() -> Payload {
        let mut payload = Payload::new();
        payload.claim(Kind::Font, FONT, 0x100).unwrap();
        payload
    }

    #[test]
    fn image_view_preserves_known_halfwords_and_unknown_padding() {
        let mut payload = payload();
        assert!(payload.write(0x10, FONT, 2, 0x5678).unwrap());
        let (base, words, known) = image_words(&payload).unwrap();
        assert_eq!(base, FONT);
        assert_eq!(words.len(), 128);
        assert_eq!(words[0], 0x5678);
        assert!(known[0]);
        assert!(known[1..].iter().all(|v| !v));
        assert_eq!(payload.read(0x20, FONT, 2).unwrap(), Some(0x5678));
        assert!(payload.read(0x20, FONT + 2, 2).is_err());
    }

    #[test]
    fn image_view_rejects_a_partially_known_halfword_without_losing_it() {
        let mut payload = payload();
        assert!(payload.write(0x10, FONT, 1, 0xA5).unwrap());
        assert!(image_words(&payload).is_err());
        assert_eq!(payload.bytes(Kind::Font).unwrap()[0], Some(0xA5));
        assert_eq!(payload.bytes(Kind::Font).unwrap()[1], None);
    }

    #[test]
    fn image_view_retains_wholly_unknown_halfwords() {
        let payload = payload();
        let (_, words, known) = image_words(&payload).unwrap();
        assert_eq!(words.len(), 128);
        assert!(known.iter().all(|v| !v));
    }

    #[test]
    fn image_view_rejects_missing_allocation() {
        assert!(image_words(&Payload::new()).is_err());
    }
}
