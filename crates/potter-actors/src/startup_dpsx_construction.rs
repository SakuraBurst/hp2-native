//! Physical DPSX allocation/read/relocation with the actual TPSX, sound, clock and loading owners.
//! Earlier resource phases and selected archive position remain explicit caller operations.
use crate::{
    ActorError,
    effect_nodes::Store,
    sound_context_init::ContextInitEvent,
    sound_init::SoundAllocatorEvent,
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform, startup_dpsx_phase as phase,
    startup_graphics_device::{GraphicsDevice, Operation as GraphicsOperation},
    startup_loading_service::Session,
    startup_native_archive::{Destination, Read, Reader},
    startup_tpsx_construction::Payload,
};
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup DPSX construction: {e}"))
}

/// Existing callback/physical-reader/allocator owners; their identities must match.
pub struct Context<'a, O> {
    /// Actual loader and graphics state.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Native CD, clock and callbacks.
    pub services: &'a mut Services<O>,
    /// Sole sound context and shared CPU allocator.
    pub table: &'a mut LiveTable,
}
/// Actual source arguments and host execution bounds.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Original DPSX chunk length and enclosing caller's prior world/chain.
    pub phase: phase::Input,
    /// Archive byte-copy/poll bound.
    pub copy_budget: usize,
    /// Bound for each actual CD operation.
    pub io_budget: usize,
    /// Bound for each game-local nested callee.
    pub helper_budget: usize,
}
/// Immutable source bytes and checked layout from the actual archive read, before native
/// relocation. This is parser metadata, separate from the single mutable physical payload.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct ResourceImage {
    bytes: Vec<u8>,
    parsed: hp2_potter_static_world::dpsx::DpsxWorld,
    marks: Option<(u32, u32)>,
}
impl ResourceImage {
    /// Original bytes read by this loader, without a second archive/fixture lookup.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// Checked offset metadata derived from those same immutable bytes.
    pub const fn parsed(&self) -> &hp2_potter_static_world::dpsx::DpsxWorld {
        &self.parsed
    }
    /// Actual186A4 allocation, retained independently of the writable80354 selector.
    pub const fn marks_allocation(&self) -> Option<(u32, u32)> {
        self.marks
    }
}
/// One move-only construction attempt; all physical prefixes survive a failure.
#[derive(Debug)]
pub struct Construction {
    payload: Payload,
    reader: Reader,
    allocation: Option<(u32, u32)>,
    stores: Vec<Store>,
    allocator_events: Vec<SoundAllocatorEvent>,
    context_events: Vec<ContextInitEvent>,
    report: Option<phase::Report>,
    terminal: bool,
    image: Option<ResourceImage>,
}
impl Construction {
    /// Takes the physical TPSX owner, retaining actual material records and scratch residue.
    pub fn new(payload: Payload) -> Self {
        Self {
            payload,
            reader: Reader::new(),
            allocation: None,
            stores: Vec::new(),
            allocator_events: Vec::new(),
            context_events: Vec::new(),
            report: None,
            terminal: false,
            image: None,
        }
    }
    /// Physical bytes after actual source writes, with independent unknown-byte validity.
    pub const fn payload(&self) -> &Payload {
        &self.payload
    }
    /// Completed physical archive copies and reader state.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }
    /// Completed DPSX and callee writes, excluding the reader's own copies.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Actual allocations including their failed-prefix effects.
    pub fn allocator_events(&self) -> &[SoundAllocatorEvent] {
        &self.allocator_events
    }
    /// Actual context-field mutations, preserving previous values and source identity.
    pub fn context_events(&self) -> &[ContextInitEvent] {
        &self.context_events
    }
    /// Successful loader-loop endpoint, absent after any source failure.
    pub const fn report(&self) -> Option<phase::Report> {
        self.report
    }
    /// Whether repeating source execution is forbidden.
    pub const fn is_terminal(&self) -> bool {
        self.terminal || self.report.is_some()
    }
    /// Transfers successful physical state and its actual endpoint once.
    pub fn into_payload(self) -> Result<(Payload, phase::Report), Box<Self>> {
        self.into_loaded()
            .map(|(payload, report, _)| (payload, report))
    }
    pub(crate) fn into_loaded(
        mut self,
    ) -> Result<(Payload, phase::Report, ResourceImage), Box<Self>> {
        if let Some(report) = self.report
            && let Some(image) = self.image.take()
        {
            Ok((self.payload, report, image))
        } else {
            Err(Box::new(self))
        }
    }
    /// Executes the source phase once on the retained owners. Foreign owners fail before writes.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<phase::Report, ActorError> {
        if self.is_terminal() {
            return Err(error("retry after failure or completion"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        if !self.payload.belongs_to(context.session) {
            return Err(error("foreign physical payload"));
        }
        context.session.update(|_| Ok(()))?;
        let result = phase::execute(
            &mut Adapter {
                construction: self,
                context,
                input,
            },
            input.phase,
        );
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
struct Adapter<'a, O> {
    construction: &'a mut Construction,
    context: Context<'a, O>,
    input: Input,
}
impl<O: FnMut(sound_sdk_platform::Event)> Adapter<'_, O> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if let Some(value) = self.context.table.loader_read(pc, address, width)? {
            return Ok(value);
        }
        if address >= self.construction.payload.base() {
            return self
                .construction
                .payload
                .read(pc, address, u32::from(width));
        }
        self.context
            .session
            .update(|p| p.globals.read(pc, address, width))
    }
}
struct ReadDestination<'a> {
    payload: &'a mut Payload,
    base: u32,
    bytes: u32,
}
impl Destination for ReadDestination<'_> {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        if address < self.base || address - self.base >= self.bytes {
            return Ok(false);
        }
        self.payload.write(pc, address, 1, u32::from(value))?;
        Ok(true)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> phase::Owner for Adapter<'_, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let events = &mut self.construction.context_events;
        if !self
            .context
            .table
            .loader_write(pc, address, width, value, &mut |e| events.push(e))?
        {
            if address >= self.construction.payload.base() {
                self.construction
                    .payload
                    .write(pc, address, u32::from(width), value)?;
            } else {
                self.context
                    .session
                    .update(|p| p.globals.write(pc, address, width, value))?;
            }
        }
        self.construction.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
    fn call(&mut self, pc: u32, operation: phase::Operation) -> Result<Option<u32>, ActorError> {
        match operation {
            phase::Operation::Allocate(bytes) => {
                let events = &mut self.construction.allocator_events;
                let base = self
                    .context
                    .table
                    .allocate_scene_observed(bytes, pc, |e| events.push(e))
                    .map_err(error)?;
                self.construction.payload.extend_to(base, bytes)?;
                if pc == 0x186A4 {
                    self.construction
                        .image
                        .as_mut()
                        .ok_or_else(|| error("marks before actual DPSX read"))?
                        .marks = Some((base, bytes));
                }
                if pc == 0x18268 {
                    self.construction.allocation = Some((base, bytes));
                }
                Ok(Some(base))
            }
            phase::Operation::Read(base, bytes) => {
                if self.construction.allocation != Some((base, bytes)) {
                    return Err(error("foreign DPSX read"));
                }
                let destination = &mut ReadDestination {
                    payload: &mut self.construction.payload,
                    base,
                    bytes,
                };
                self.construction.reader.read(
                    self.context.services,
                    self.context.table,
                    destination,
                    Read {
                        address: base,
                        bytes,
                        copy_budget: self.input.copy_budget,
                        io_budget: self.input.io_budget,
                    },
                )?;
                let raw = self
                    .construction
                    .payload
                    .view(base, bytes)?
                    .into_iter()
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| error("incomplete actual DPSX source bytes"))?;
                let parsed = hp2_potter_static_world::dpsx::DpsxWorld::parse(&raw)?;
                self.construction.image = Some(ResourceImage {
                    bytes: raw,
                    parsed,
                    marks: None,
                });
                Ok(None)
            }
            phase::Operation::DrawSync(mode) => {
                let session = &mut *self.context.session;
                self.context
                    .services
                    .with_graphics_clock(self.context.table, |clock| {
                        session
                            .update(|p| {
                                p.graphics
                                    .execute(
                                        &mut p.globals,
                                        clock,
                                        GraphicsOperation::DrawSync(mode),
                                    )
                                    .map(|_| ())
                            })
                            .map_err(|e| crate::sound_native_machine::Error::Loading(Box::new(e)))
                    })
                    .map_err(error)?;
                Ok(None)
            }
            phase::Operation::MoveImage(rectangle, x, y) => {
                if pc != 0x4C4F4 {
                    return Err(error(format!("foreign MoveImage call at {pc:X}")));
                }
                let session = &mut *self.context.session;
                let result = self
                    .context
                    .services
                    .with_graphics_clock(self.context.table, |clock| {
                        session
                            .update(|p| {
                                p.graphics.execute(
                                    &mut p.globals,
                                    clock,
                                    GraphicsOperation::MoveImage {
                                        rectangle: crate::startup_gpu_upload::Rectangle::Local(
                                            rectangle,
                                        ),
                                        x,
                                        y,
                                    },
                                )
                            })
                            .map_err(|e| crate::sound_native_machine::Error::Loading(Box::new(e)))
                    })
                    .map_err(error)?;
                Ok(result)
            }
            phase::Operation::Diagnostic(_) => Err(error(format!(
                "unreached external operation at {pc:X}: {operation:?}"
            ))),
            _ => {
                phase::execute_helper(self, operation, self.input.helper_budget)?;
                Ok(None)
            }
        }
    }
}
