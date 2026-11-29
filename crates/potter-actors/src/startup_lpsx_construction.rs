//! Physical `17DF8..17E50` LPSX loading on the same table allocator and archive reader.
//! The existing `192B0` resource owner performs the record copies; no second pointer-table owner
//! is created. Its reset precedes this phase. File selection and language remain caller inputs.
use crate::{
    ActorError,
    initial_resource_owner::{InitialResourceOwner, ResourceOwnerEvent, ResourceSourceAllocation},
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform,
    startup_graphics_device::GraphicsDevice,
    startup_loading_service::Session,
    startup_native_archive::{Destination, Read, Reader},
};

fn error(value: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup LPSX construction: {value}"))
}

/// Physical byte-copy destination, kept after rollback because `10CF4` writes the second buffer.
#[derive(Debug)]
pub struct Payload {
    allocation: ResourceSourceAllocation,
    bytes: Vec<Option<u8>>,
}
impl Payload {
    fn new(allocation: ResourceSourceAllocation) -> Result<Self, ActorError> {
        if allocation.pointer == 0
            || allocation.pointer & 3 != 0
            || allocation
                .pointer
                .checked_add(allocation.bytes)
                .is_none_or(|end| end > 0x200000)
        {
            return Err(error("physical source allocation outside supported memory"));
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(allocation.bytes as usize)
            .map_err(|_| error("host allocation"))?;
        bytes.resize(allocation.bytes as usize, None);
        Ok(Self { allocation, bytes })
    }
    /// Actual second allocation and unmodified read length.
    pub const fn allocation(&self) -> ResourceSourceAllocation {
        self.allocation
    }
    /// Completed physical bytes, including partial validity after a reader failure.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    fn known(&self) -> Result<Vec<u8>, ActorError> {
        self.bytes
            .iter()
            .copied()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error("incomplete physical read"))
    }
}
impl Destination for Payload {
    fn write_byte(&mut self, _: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        let Some(offset) = address.checked_sub(self.allocation.pointer) else {
            return Ok(false);
        };
        let Some(byte) = self.bytes.get_mut(offset as usize) else {
            return Ok(false);
        };
        *byte = Some(value);
        Ok(true)
    }
}
/// Existing loading/clock/allocator owners, checked before the first source allocation.
pub struct Context<'a, O> {
    /// Retained loading callback and graphics state.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Actual disc, CD/DMA and callback services.
    pub services: &'a mut Services<O>,
    /// Shared allocator used for both temporary buffers and all `192B0` record allocations.
    pub table: &'a mut LiveTable,
}
/// Source arguments and finite execution bounds.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Original chunk length passed to both allocations and the read.
    pub chunk_len: u32,
    /// Actual selected language for the record-major offset table.
    pub language: u32,
    /// Physical archive copy/poll bound.
    pub copy_budget: usize,
    /// Bound for each nested native CD operation.
    pub io_budget: usize,
}
/// Complete physical phase and native pointer-table publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Actual second buffer; allocator had already rolled back before reading it.
    pub source: ResourceSourceAllocation,
    /// Final `7DFEC` after `192B0`.
    pub table_pointer: u32,
    /// Actual completed `19378` table-cell stores.
    pub records: usize,
    /// Source continuation in the WAD loop.
    pub next_pc: u32,
}
/// One source attempt, owning both the original resource table and physical input prefix.
#[derive(Debug)]
pub struct Construction {
    resource: InitialResourceOwner,
    payload: Option<Payload>,
    reader: Reader,
    events: Vec<ResourceOwnerEvent>,
    report: Option<Report>,
    terminal: bool,
}
/// Complete move-only handoff; no raw mutable record copy accompanies `resource`.
pub struct Handoff {
    /// Sole native record and pointer-table owner.
    pub resource: InitialResourceOwner,
    /// Separate original temporary input, which does not overlap the record destinations.
    pub payload: Payload,
    /// Physical read diagnostics and failure state.
    pub reader: Reader,
    /// Actual allocations, rollback and resource stores in producer order.
    pub events: Vec<ResourceOwnerEvent>,
    /// Complete endpoint.
    pub report: Report,
}
impl Construction {
    /// Takes the existing reset resource owner without replaying its reset or any allocator call.
    pub fn new(resource: InitialResourceOwner) -> Self {
        Self {
            resource,
            payload: None,
            reader: Reader::new(),
            events: Vec::new(),
            report: None,
            terminal: false,
        }
    }
    /// Current native owner, including its completed prefix on failure.
    pub const fn resource(&self) -> &InitialResourceOwner {
        &self.resource
    }
    /// Physical destination once the original temporary allocations have completed.
    pub fn payload(&self) -> Option<&Payload> {
        self.payload.as_ref()
    }
    /// Actual archive copy journal.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }
    /// Actual resource events, independent of the reader's nested byte-store journal.
    pub fn events(&self) -> &[ResourceOwnerEvent] {
        &self.events
    }
    /// Whether failure or completion forbids a retry.
    pub const fn is_terminal(&self) -> bool {
        self.terminal || self.report.is_some()
    }
    /// Successful phase endpoint, absent after any failure.
    pub const fn report(&self) -> Option<Report> {
        self.report
    }
    /// Moves every completed owner to the loader/VM. On failure returns the unchanged construction.
    pub fn into_handoff(self) -> Result<Handoff, Box<Self>> {
        if self.report.is_none() || self.payload.is_none() {
            return Err(Box::new(self));
        }
        let Self {
            resource,
            payload,
            reader,
            events,
            report,
            terminal,
        } = self;
        match (payload, report) {
            (Some(payload), Some(report)) => Ok(Handoff {
                resource,
                payload,
                reader,
                events,
                report,
            }),
            (payload, report) => Err(Box::new(Self {
                resource,
                payload,
                reader,
                events,
                report,
                terminal,
            })),
        }
    }
    /// Allocates twice, rolls back, reads actual sectors, then runs the existing source record copier.
    /// Loading callbacks retain the same session throughout; resource scalars live in `resource`.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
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
        let result = self.run_inner(context, input);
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
    fn run_inner<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<Report, ActorError> {
        let events = &mut self.events;
        let source = self
            .resource
            .prepare_lpsx_observed_state(
                input.chunk_len,
                context.table.scene_allocator().map_err(error)?,
                |e, _| events.push(e),
            )
            .map_err(error)?;
        self.payload = Some(Payload::new(source)?);
        let payload = self
            .payload
            .as_mut()
            .ok_or_else(|| error("missing read destination"))?;
        self.reader.read(
            context.services,
            context.table,
            payload,
            Read {
                address: source.pointer,
                bytes: source.bytes,
                copy_budget: input.copy_budget,
                io_budget: input.io_budget,
            },
        )?;
        let bytes = payload.known()?;
        self.resource
            .finish_lpsx_observed_state(
                &bytes,
                input.language,
                context.table.scene_allocator().map_err(error)?,
                |e, _| events.push(e),
            )
            .map_err(error)?;
        Ok(Report {
            source,
            table_pointer: self.resource.current_global_pointer(),
            records: self.resource.published_cells(),
            next_pc: 0x179B4,
        })
    }
}
