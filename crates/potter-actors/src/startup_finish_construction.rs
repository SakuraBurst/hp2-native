//! PORT/END/loader return on the retained physical payload, current memory, CD, sound and GPU.
//! Incoming chunk lengths/loader arguments are caller operations; no original RAM is installed.
use crate::{
    ActorError,
    effect_nodes::Store,
    level_state::LevelState,
    sound_init::SoundAllocatorEvent,
    sound_native_startup::Services,
    sound_native_table::{LiveTable, ZoneEvent},
    sound_sdk_platform, startup_dpsx_construction,
    startup_graphics_device::{GraphicsDevice, Operation},
    startup_lifecycle::OwnerKey,
    startup_loader_finish as source,
    startup_loading_service::Session,
    startup_native_archive::{Destination, Read, Reader},
    startup_tpsx_construction::Payload,
};
mod adapter;
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("startup loader finish construction: {e}"))
}
/// Existing owners, checked before the first operation in each phase.
pub struct Context<'a, O> {
    /// Actual callback and graphics owner.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Actual machine, clock and CD archive.
    pub services: &'a mut Services<O>,
    /// Sole sound resources and shared allocator.
    pub table: &'a mut LiveTable,
    /// The same current/saved owner that will be installed into the World.
    pub level: &'a mut LevelState,
    /// RAM populated by the boot `10688..106A4` read, consumed by `23C2C`.
    pub reflection: &'a crate::startup_reflection_image::ReflectionImage,
}
/// Finite host bounds; these never supply original timing or completion.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Source memory-operation bound for each phase.
    pub operations: usize,
    /// Explicit component guard or length-derived allowance for the actual PORT read.
    pub copy: crate::startup_archive_read::CopyBudget,
    /// Bound per native CD helper.
    pub io: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Port,
    End,
    Finish,
    Complete,
}
/// Move-only continuation of a completed DPSX phase through the actual17644 return.
#[derive(Debug)]
pub struct Construction {
    payload: Payload,
    level: OwnerKey,
    world: u32,
    reader: Reader,
    phase: Phase,
    terminal: bool,
    allocation: Option<(u32, u32)>,
    port: Option<source::PortReport>,
    port_bytes: Option<Vec<u8>>,
    zones: Option<(u32, u32)>,
    stores: Vec<Store>,
    allocator_events: Vec<SoundAllocatorEvent>,
    sound_events: Vec<ZoneEvent>,
    geometry: startup_dpsx_construction::ResourceImage,
}
/// Immutable actual PORT read and the source-produced allocation/layout report.
/// The relocated words, zones and traversal stamps still belong to the physical payload.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct PortImage {
    bytes: Vec<u8>,
    report: source::PortReport,
    zones: Option<(u32, u32)>,
}
impl PortImage {
    /// Original bytes obtained before5A788 mutates the portal sector words.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    /// Actual native allocation and layout, rather than caller-supplied guest coordinates.
    pub const fn report(&self) -> source::PortReport {
        self.report
    }
    /// Actual18F10 allocation, retained independently of the writable7E4C8 selector.
    pub const fn zones_allocation(&self) -> Option<(u32, u32)> {
        self.zones
    }
}
impl Construction {
    /// Takes the DPSX physical owner and binds the actual level-memory owner.
    pub fn new(
        dpsx: startup_dpsx_construction::Construction,
        level: &LevelState,
    ) -> Result<Self, Box<startup_dpsx_construction::Construction>> {
        let (payload, report, geometry) = dpsx.into_loaded()?;
        Ok(Self {
            payload,
            level: level.owner_key(),
            world: report.world,
            reader: Reader::new(),
            phase: Phase::Port,
            terminal: false,
            allocation: None,
            port: None,
            port_bytes: None,
            zones: None,
            stores: Vec::new(),
            allocator_events: Vec::new(),
            sound_events: Vec::new(),
            geometry,
        })
    }
    /// Retained bytes, including all failed prefixes.
    pub const fn payload(&self) -> &Payload {
        &self.payload
    }
    /// Actual physical-reader journal and terminal state.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }
    /// Source scalar/current/physical stores, including mode1 relocation stores.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Actual allocation effects in producer order.
    pub fn allocator_events(&self) -> &[SoundAllocatorEvent] {
        &self.allocator_events
    }
    /// Completed sound-zone mutations.
    pub fn sound_events(&self) -> &[ZoneEvent] {
        &self.sound_events
    }
    /// Actual PORT allocation and counts, only after successful execution.
    pub const fn port(&self) -> Option<source::PortReport> {
        self.port
    }
    /// Whether this continuation reached the actual loader return.
    pub fn is_complete(&self) -> bool {
        self.phase == Phase::Complete
    }
    /// Whether a source failure forbids retry.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    fn check<O: FnMut(sound_sdk_platform::Event)>(
        &self,
        context: &mut Context<'_, O>,
        phase: Phase,
    ) -> Result<(), ActorError> {
        if self.terminal || self.phase != phase {
            return Err(error("retry or wrong phase"));
        }
        if !self.level.matches(&context.level.owner_key())
            || !self.payload.belongs_to(context.session)
        {
            return Err(error("foreign current or physical owner"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)
    }
    /// Allocates and reads actual PORT bytes, then executes5A788 on this same payload.
    pub fn load_port<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        mut context: Context<'_, O>,
        bytes: u32,
        limits: Limits,
    ) -> Result<source::PortReport, ActorError> {
        self.check(&mut context, Phase::Port)?;
        context.session.update(|_| Ok(()))?;
        let result = source::load_port(
            &mut adapter::Adapter {
                construction: self,
                context,
                limits,
                history: None,
            },
            bytes,
            limits.operations,
        );
        match result {
            Ok(report) => {
                self.port = Some(report);
                self.phase = Phase::End;
                Ok(report)
            }
            Err(e) => {
                self.terminal = true;
                Err(e)
            }
        }
    }
    /// Uses actual10F1C position for the selected END relocation, preserving both sound owners.
    pub fn end_chunk<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        mut context: Context<'_, O>,
        length: u32,
        counter: u16,
        limits: Limits,
    ) -> Result<u16, ActorError> {
        self.check(&mut context, Phase::End)?;
        let result = source::end_chunk(
            &mut adapter::Adapter {
                construction: self,
                context,
                limits,
                history: None,
            },
            length,
            counter,
            limits.operations,
        );
        match result {
            Ok(v) => {
                self.phase = Phase::Finish;
                Ok(v)
            }
            Err(e) => {
                self.terminal = true;
                Err(e)
            }
        }
    }
    /// Closes actual callbacks and builds zones/textures/current history before returning world.
    pub fn finish<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        arguments: [u32; 4],
        limits: Limits,
    ) -> Result<u32, ActorError> {
        self.finish_with_history(context, arguments, limits, None)
    }
    pub(crate) fn finish_with_history<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        mut context: Context<'_, O>,
        arguments: [u32; 4],
        limits: Limits,
        history: Option<&mut crate::startup_preconstructor::History>,
    ) -> Result<u32, ActorError> {
        self.check(&mut context, Phase::Finish)?;
        if let Some(history) = history.as_ref()
            && (!history.is_prepared()
                || !history.matches(context.session.identity(), &context.level.owner_key()))
        {
            return Err(error("foreign or incomplete current history"));
        }
        let world = self.world;
        let result = source::finish(
            &mut adapter::Adapter {
                construction: self,
                context,
                limits,
                history,
            },
            world,
            arguments,
            limits.operations,
        );
        match result {
            Ok(v) => {
                self.phase = Phase::Complete;
                Ok(v)
            }
            Err(e) => {
                self.terminal = true;
                Err(e)
            }
        }
    }
    /// Moves actual physical state only after the completed loader return.
    pub fn into_payload(self) -> Result<Payload, Box<Self>> {
        self.into_loaded().map(|(payload, _, _)| payload)
    }
    pub(crate) fn into_loaded(
        mut self,
    ) -> Result<(Payload, startup_dpsx_construction::ResourceImage, PortImage), Box<Self>> {
        if self.is_complete() && !self.terminal && self.port_bytes.is_some() && self.port.is_some()
        {
            match (self.port_bytes.take(), self.port) {
                (Some(bytes), Some(report)) => Ok((
                    self.payload,
                    self.geometry,
                    PortImage {
                        bytes,
                        report,
                        zones: self.zones,
                    },
                )),
                (bytes, _) => {
                    self.port_bytes = bytes;
                    Err(Box::new(self))
                }
            }
        } else {
            Err(Box::new(self))
        }
    }
}
