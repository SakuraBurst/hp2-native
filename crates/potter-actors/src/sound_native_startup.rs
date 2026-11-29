//! Fresh sound-table construction through native kernel, SDK, DMA and mode-1 services.
//!
//! The raster epoch, CPU allocator and caller-local diagnostic address remain explicit initial
//! boundaries. No hardware read stream or external completion input enters this composition.
use crate::sound_command_storage::CommandStorageError;
use crate::sound_context_init::{
    ContextInitEvent, ContextInitInput, ContextInitService, ContextInitState,
};
use crate::sound_context_services::{ContextServicesError, NativeContextServices};
use crate::sound_driver_mode1::{self as mode1, ConstructorService, Mode1Setup};
use crate::sound_init::SoundInitAllocator;
use crate::sound_native_clock::Clock;
use crate::sound_native_driver::{Driver, Event as DriverEvent, Mode1Service};
use crate::sound_native_machine::{self as machine, Machine};
use crate::sound_native_mode1::{self as native_mode1, NativeMode1};
use crate::sound_native_table;
use crate::sound_sdk_platform::{self as sdk_platform, Platform};
use crate::sound_sdk_vsync;
use crate::sound_spu_allocator::SpuAllocator;
use crate::sound_voice_init::SoundVoiceInit;

/// Exact startup-service failure, retaining actual owners and completed event prefixes.
#[derive(Debug)]
pub enum Error {
    /// Actual successor table constructor failed after its completed prefix.
    Table(Box<sound_native_table::Error<Error>>),
    /// Actual retained resource access failed.
    ResourceAccess(sound_native_table::Error<std::convert::Infallible>),
    /// Actual source52414 table/context retirement failed after its completed prefix.
    Retire(Box<sound_native_table::RetireError>),
    /// Native raw start/record/CD path failed after its completed prefix.
    Start(Box<sound_native_table::StartError<machine::Error>>),
    /// Source driver pause/resume failed after its completed prefix.
    Pause(Box<sound_native_table::TickAccessError>),
    /// Native clock/dispatch failed after its completed prefix.
    Tick(Box<sound_native_table::TickError>),
    /// Actual hardware-tail service failed, retaining its completed effects.
    Hardware(Box<sound_native_table::HardwareError>),
    /// Native zone resource initialization/loader service failed.
    Zone(Box<sound_native_table::ZoneError>),
    /// Actual registration, upload or relocation of an ordinary SPSX sample bank failed.
    Ordinary(Box<sound_native_table::OrdinaryError>),
    /// A required immutable reservation-table word is absent.
    Resource,
    /// Native machine initialization failed.
    Machine(machine::Error),
    /// SDK immutable resource parsing failed.
    SdkResource(sdk_platform::ResourceError),
    /// Actual native context/voice construction failed.
    Context(ContextServicesError<sdk_platform::Error<machine::Error>>),
    /// The constructor cannot obtain a complete native SDK/voice owner pair.
    Lifecycle,
    /// Actual mode-1 constructor failed, including its local transfer/IRQ prefix.
    Mode1(mode1::Error<CommandStorageError, native_mode1::Error>),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "native sound startup service: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Diagnostics retained for one actual mode-1 helper call; these do not supply runtime state.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Mode1Run {
    /// Actual local buffer after each fill attempt.
    pub fills: Vec<native_mode1::FillAttempt>,
    /// Completed adapter events, including failed call boundaries.
    pub events: Vec<native_mode1::Event>,
}
/// Failed reconstruction retains the actual prefix; retry never receives a fabricated live table.
pub struct ReconstructionFailure {
    /// Exact source or owner error.
    pub error: Error,
    /// Retired original table when transfer did not start.
    pub retired: Option<sound_native_table::LiveTable>,
    /// Partial successor after transfer started.
    pub next: Option<sound_native_table::Table>,
}
/// Native services retained across the one outer 52324 constructor and its three drivers.
#[derive(hp2_checkpoint::Snapshot)]
pub struct Services<O> {
    context: NativeContextServices<Platform<Machine, O>>,
    mode1: Mode1Setup,
    local_address: u32,
    runs: Vec<Mode1Run>,
    handlers: crate::sound_native_tick::HandlerTables,
}
impl<O> Services<O> {
    /// Executes52414 on this service's exact live table, keeping its clock/kernel/archive owners.
    pub fn retire_table_52414(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
        observe: impl FnMut(sound_native_table::RetireEvent),
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .retire_52414(platform, voices, budget, observe)
            .map_err(|e| Error::Retire(Box::new(e)))
    }
    pub(crate) fn detach_retired_graphics(
        &mut self,
        table: &sound_native_table::LiveTable,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        if !table.can_reconstruct() {
            return Err(Error::Lifecycle);
        }
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .detach_retired_graphics(table.context())
            .map_err(Error::Machine)
    }
    /// Consumes a successfully retired context and constructs its successor on the same
    /// machine, SDK bytes, native clock, kernel, archive and CPU/SPU allocator owners.
    pub fn reconstruct_retired(
        &mut self,
        retired: sound_native_table::LiveTable,
        mut observe: impl FnMut(sound_native_table::Event),
    ) -> Result<sound_native_table::LiveTable, Box<ReconstructionFailure>>
    where
        O: FnMut(sdk_platform::Event),
    {
        if !retired.can_reconstruct() {
            return Err(Box::new(ReconstructionFailure {
                error: Error::Lifecycle,
                retired: Some(retired),
                next: None,
            }));
        }
        if let Err(error) = self.context.prepare_reconstruction(retired.context()) {
            return Err(Box::new(ReconstructionFailure {
                error: Error::Machine(error),
                retired: Some(retired),
                next: None,
            }));
        }
        let mut table = match retired.into_reconstruction() {
            Ok(table) => table,
            Err(retired) => {
                return Err(Box::new(ReconstructionFailure {
                    error: Error::Lifecycle,
                    retired: Some(*retired),
                    next: None,
                }));
            }
        };
        self.mode1 = Mode1Setup::new();
        if let Err(error) = table
            .construct(self, &mut observe)
            .map_err(|e| Error::Table(Box::new(e)))
        {
            return Err(Box::new(ReconstructionFailure {
                error,
                retired: None,
                next: Some(table),
            }));
        }
        if let Err(error) = table.adopt_loader() {
            return Err(Box::new(ReconstructionFailure {
                error: Error::ResourceAccess(error),
                retired: None,
                next: Some(table),
            }));
        }
        table.into_live().map_err(|failed| {
            Box::new(ReconstructionFailure {
                error: Error::Lifecycle,
                retired: None,
                next: Some(failed.table),
            })
        })
    }
    /// Drain PCM produced by this same retained native machine.
    pub fn take_audio(&mut self) -> Option<machine::AudioBatch> {
        let (platform, _) = self.context.completed_parts_mut()?;
        Some(platform.output_backend_mut().take_audio())
    }

    /// Clears optional device and MODE1 observations on the existing initialized owners.
    /// Drop observations only; retained machine, clock, storage and callbacks do not progress.
    pub fn discard_diagnostics(&mut self) {
        self.runs.clear();
        if let Some((platform, _)) = self.context.completed_parts_mut()
            && let Some((_, machine)) = platform.live_parts_mut()
        {
            machine.discard_diagnostics();
        }
    }

    /// Attaches the single main-archive buffer owner after checking the actual table lifetime.
    pub fn install_archive(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        state: crate::startup_archive_state::State,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine.install_archive(state).map_err(Error::Machine)
    }

    /// Initializes the memory-card driver on this table's shared VBlank machine.
    pub fn start_memcard(&mut self, table: &mut sound_native_table::LiveTable) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine.start_memcard().map_err(Error::Machine)
    }
    /// Borrows the card on the existing native machine without advancing any clock.
    pub fn with_memcard<T>(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        operation: impl FnOnce(&mut crate::memcard::Card) -> Result<T, crate::ActorError>,
    ) -> Result<T, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        operation(machine.memcard_mut())
            .map_err(|e| Error::Machine(machine::Error::Memcard(Box::new(e))))
    }
    /// Execute65074(mode,0,0) on the actual native memory-card task owner.
    pub fn memcard_sync(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        mode: u32,
    ) -> Result<i32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .memcard_mut()
            .sync(mode, |_| {})
            .map(|v| v.0)
            .map_err(|e| Error::Machine(crate::sound_native_machine::Error::Memcard(Box::new(e))))
    }
    /// Installs the native PAD boundary on the same platform after validating this table owner.
    pub fn install_pad(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        state: crate::startup_sdk_pad::State,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine.install_pad(state).map_err(Error::Machine)
    }

    /// Enables functional CD/DMA scheduling at each subsequent actual physical sample.
    /// Install once at native sample epoch zero. Original command, IRQ and DMA logic still runs;
    /// this policy does not claim original disc latency or create time on status reads.
    pub fn enable_physical_io_progress(
        &mut self,
        table: &mut sound_native_table::LiveTable,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .enable_physical_io_progress()
            .map_err(Error::Machine)
    }

    /// Executes the SDK mode switch on its retained platform owner; no Engine mirror is used.
    pub fn sdk_mode(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        mode: u32,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        if table.is_retired() {
            let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
            return platform
                .retired_sdk_mode(table.context(), mode, observe)
                .map_err(Error::Machine);
        }
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine.sdk_mode(mode, observe).map_err(Error::Machine)
    }

    /// Reads the same archive storage used by actual CD DMA and callbacks; no time advances.
    pub fn archive_read(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_archive_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let machine = platform
            .archive_machine(table.context())
            .map_err(Error::Machine)?;
        machine
            .archive_read(pc, address, width)
            .map_err(Error::Machine)
    }

    /// Completes an actual archive scalar store against the retained machine owner.
    pub fn archive_write(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_archive_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let machine = platform
            .archive_machine(table.context())
            .map_err(Error::Machine)?;
        machine
            .archive_write(pc, address, width, value)
            .map_err(Error::Machine)
    }

    /// Reads the actual game-frame counter; absence is an error, never an implicit zero.
    pub fn game_counter(&mut self, table: &mut sound_native_table::LiveTable) -> Result<u32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_archive_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let machine = platform
            .archive_machine(table.context())
            .map_err(Error::Machine)?;
        machine.game_counter().ok_or(Error::Lifecycle)
    }

    /// Completes a source software-counter store on the same checked machine.
    pub fn write_game_counter(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        pc: u32,
        value: u32,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .write_game_counter(pc, value)
            .map_err(Error::Machine)
    }
    /// Borrows the retained machine and its actual SDK timer for source graphics operations.
    /// The table/platform/voice identities are checked before entering the operation.
    pub fn with_graphics_clock<T>(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        operation: impl FnOnce(&mut machine::LoadingClock<'_>) -> Result<T, machine::Error>,
    ) -> Result<T, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.check_archive_table(table)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        if table.is_retired() {
            return platform
                .retired_archive_clock(table.context(), operation)
                .map_err(Error::Machine);
        }
        platform
            .with_graphics_clock(operation)
            .map_err(Error::Machine)
    }

    /// Attaches the loader's single drawing/font owner after native sound construction.
    pub fn install_loading_service(
        &mut self,
        service: Box<dyn machine::LoadingService>,
    ) -> Result<(), Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .install_loading_service(service)
            .map_err(Error::Machine)
    }
    /// Executes a reaching loader watchdog store on the actual callback counter.
    pub fn write_loading_watchdog(&mut self, pc: u32, value: u32) -> Result<(), Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .write_loading_watchdog(pc, value)
            .map_err(Error::Machine)
    }
    /// Removes the callback only after the reaching disable store, preserving its payload.
    pub fn take_loading_service(
        &mut self,
    ) -> Result<Option<Box<dyn machine::LoadingService>>, Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine.take_loading_service().map_err(Error::Machine)
    }
    pub(crate) fn check_graphics_service_install(&mut self) -> Result<(), Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .check_graphics_service_install()
            .map_err(Error::Machine)
    }
    pub(crate) fn install_graphics_service(
        &mut self,
        service: Box<dyn machine::GraphicsService>,
    ) -> Result<(), Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .install_graphics_service(service)
            .map_err(Error::Machine)
    }
    pub(crate) fn check_archive_table(
        &mut self,
        table: &mut sound_native_table::LiveTable,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        if !table.is_retired() {
            return self.check_table(table);
        }
        if !table.can_reconstruct() {
            return Err(Error::Lifecycle);
        }
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .check_retired_archive(table.context())
            .map_err(Error::Machine)
    }
    pub(crate) fn check_table(
        &mut self,
        table: &mut sound_native_table::LiveTable,
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .check_hardware_owners(platform, voices)
            .map_err(|e| Error::Hardware(Box::new(e)))
    }
    /// Verify that the installed loading callback belongs to this exact retained session.
    pub fn check_loading_session<G>(
        &mut self,
        session: &crate::startup_loading_service::Session<G>,
    ) -> Result<(), Error> {
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (_, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        machine
            .check_loading_session(session.identity())
            .map_err(Error::Machine)
    }

    /// Installs the actual checked medium and runs CD SDK init before starting sound construction.
    pub fn initialize_cd<S: crate::sound_native_cd::SectorSource + 'static>(
        &mut self,
        source: S,
        budget: usize,
    ) -> Result<u32, Error>
    where
        S::Error: std::error::Error + 'static,
    {
        self.context
            .initial_platform_mut()
            .ok_or(Error::Lifecycle)?
            .initialize_cd(source, budget)
            .map_err(Error::Machine)
    }
    /// Runs a reached CD call on the table's actual live context and adopted loader allocations.
    pub fn cd_call(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        call: machine::CdCall<'_>,
        budget: usize,
    ) -> Result<Option<u32>, Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        if owner.core().is_retired() {
            return platform
                .retired_archive_cd(owner, loader, Some(call), budget)
                .map_err(Error::Machine);
        }
        platform
            .cd_call(owner, loader, call, budget)
            .map_err(Error::Machine)
    }
    /// Executes 52B80 and shared 511A0 with the actual retained CD SDK and stream owners.
    /// The caller-local parameter address remains an explicit diagnostic entry coordinate.
    pub fn start(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        selector: u32,
        request: &mut dyn crate::startup_sound_request::Request,
        parameter_address: u32,
        budget: usize,
        observe: &mut dyn FnMut(sound_native_table::StartEvent),
    ) -> Result<i32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .check_hardware_owners(platform, voices)
            .map_err(|e| Error::Hardware(Box::new(e)))?;
        let mut constructor = NativeRecord {
            platform,
            voices,
            parameter_address,
            source: None,
        };
        table
            .start_with_constructor(selector, request, &mut constructor, budget, observe)
            .map_err(|e| Error::Start(Box::new(e)))
    }
    /// Direct51CC4 call from53088; preserves request slotFFFF and group command13.
    pub(crate) fn start_zone(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        request: &mut dyn crate::startup_sound_request::Request,
        parameter_address: u32,
        budget: usize,
        source: sound_native_table::DpsxMapping<'_>,
        observe: &mut dyn FnMut(sound_native_table::StartEvent),
    ) -> Result<i32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .check_hardware_owners(platform, voices)
            .map_err(|e| Error::Hardware(Box::new(e)))?;
        let mut constructor = NativeRecord {
            platform,
            voices,
            parameter_address,
            source: Some(source),
        };
        table
            .start_zone_with_constructor(request, &mut constructor, budget, observe)
            .map_err(|e| Error::Start(Box::new(e)))
    }
    /// Executes 52D24/51784 on the actual selected record and current request.
    pub fn adjust(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        selector: u32,
        request: &mut dyn crate::startup_sound_request::Request,
        parameter_address: u32,
        budget: usize,
        observe: &mut dyn FnMut(sound_native_table::StartEvent),
    ) -> Result<u32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.adjust_with_source(
            table,
            selector,
            request,
            parameter_address,
            budget,
            None,
            observe,
        )
    }
    // 51494/514AC consume the current DPSX selector allocation produced by the loader.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn adjust_with_source(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        selector: u32,
        request: &mut dyn crate::startup_sound_request::Request,
        parameter_address: u32,
        budget: usize,
        source: Option<sound_native_table::DpsxMapping<'_>>,
        observe: &mut dyn FnMut(sound_native_table::StartEvent),
    ) -> Result<u32, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .check_hardware_owners(platform, voices)
            .map_err(|e| Error::Hardware(Box::new(e)))?;
        let mut constructor = NativeRecord {
            platform,
            voices,
            parameter_address,
            source,
        };
        table
            .adjust_with_constructor(selector, request, &mut constructor, budget, observe)
            .map_err(|e| Error::Start(Box::new(e)))
    }
    /// Executes 52A84 and MODE0 using the table's actual descriptors, SPU allocator and DMA owner.
    pub fn load_ordinary(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        input: sound_native_table::OrdinaryInput<'_>,
        budget: usize,
        observe: impl FnMut(sound_native_table::OrdinaryEvent),
    ) -> Result<u32, Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (sdk, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .load_ordinary(
                sound_native_table::ordinary_hardware(machine, sdk, voices),
                input,
                budget,
                observe,
            )
            .map_err(|e| Error::Ordinary(Box::new(e)))
    }
    /// Loads the resident bank from checked resource bytes, through the same CPU/SPU and driver owners.
    /// File-open/read calls preceding 535A0 remain the supplied resource boundary.
    pub fn load_resident(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        input: sound_native_table::ResidentInput<'_>,
        budget: usize,
        observe: impl FnMut(sound_native_table::OrdinaryEvent),
    ) -> Result<u32, Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (sdk, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .load_resident(
                sound_native_table::ordinary_hardware(machine, sdk, voices),
                input,
                budget,
                observe,
            )
            .map_err(|e| Error::Ordinary(Box::new(e)))
    }
    /// Complete535C0..53638 after the same table's physical resident archive read and close.
    pub fn finish_resident_read(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
        observe: impl FnMut(sound_native_table::OrdinaryEvent),
    ) -> Result<u32, Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (sdk, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .finish_resident_read(
                sound_native_table::ordinary_hardware(machine, sdk, voices),
                budget,
                observe,
            )
            .map_err(|e| Error::Ordinary(Box::new(e)))
    }
    /// Executes one original 528B4 call on the actual slot-three header and zone payload.
    /// Physical progress and the 4D8C0 deferred-transfer prefix are separate scheduling operations.
    pub fn update_zone(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        input: sound_native_table::ZoneUpdate,
        observe: impl FnMut(sound_native_table::ZoneEvent),
    ) -> Result<(), Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .update_zone(platform, voices, input, observe)
            .map_err(|e| Error::Zone(Box::new(e)))
    }
    pub(crate) fn raw_image_52814(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        start: Option<(u32, u32, u32)>,
        parameter_address: u32,
        budget: usize,
        observe: &mut impl FnMut(sound_native_table::ZoneEvent),
    ) -> Result<u32, Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .raw_52814(platform, voices, start, parameter_address, budget, observe)
            .map_err(|e| Error::Zone(Box::new(e)))
    }
    /// Establishes native sample epoch zero from the actual settled reset voices.
    /// This must precede active hardware key-ons; no original absolute timing is inferred.
    pub fn begin_timing(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        owed: crate::sound_spu_cursor::InitialOwedSamples,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(
                owner,
                loader,
                voices,
                32,
                machine::IoCall::BeginTiming(owed),
            )
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Advances an explicit number of native SPU samples and delivers actual interrupt edges.
    /// This component operation does not advance the raster clock or infer a source duration.
    pub fn advance_samples(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        samples: u64,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(
                owner,
                loader,
                voices,
                budget,
                machine::IoCall::Samples(samples),
            )
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Advances to the next native VBlank using the explicit 60-Hz functional sample policy.
    /// Physical voice/IRQ work completes before that edge is delivered to the same kernel.
    pub fn advance_to_vblank(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(owner, loader, voices, budget, machine::IoCall::VBlank)
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Executes the original SDK VSync on retained timer words and the same physical owners.
    /// Unsatisfied counter waits advance real native samples and dispatch their interrupts.
    pub fn vsync(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        argument: u32,
        budget: usize,
    ) -> Result<u32, Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(
                owner,
                loader,
                voices,
                budget,
                machine::IoCall::VSync(argument),
            )
            .map_err(Error::Machine)?
            .ok_or(Error::Lifecycle)
    }
    /// Advances actual CD/DMA3/DMA4 work and delivers the shared kernel's pending callbacks.
    pub fn progress_io(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        if owner.core().is_retired() {
            return platform
                .retired_archive_cd(owner, loader, None, budget)
                .map(|_| ())
                .map_err(Error::Machine);
        }
        platform
            .io_operation(owner, loader, voices, budget, machine::IoCall::Progress)
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Executes only original 4C83C, also called by the sound-service prefix at 4D8C0.
    /// This does not claim execution of the rest of that service.
    pub fn service_deferred_transfers(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(owner, loader, voices, budget, machine::IoCall::Deferred)
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Executes the original 4CB1C background CD queue on the same native owners.
    pub fn service_cd_queue(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .io_operation(owner, loader, voices, budget, machine::IoCall::Background)
            .map(|_| ())
            .map_err(Error::Machine)
    }
    /// Executes original 52684/4FE68 with actual current-command queues and native callees.
    pub fn tick(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        limits: crate::sound_native_tick::Limits,
        io_budget: usize,
        observe: impl FnMut(sound_native_table::TickEvent),
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.tick_inner(table, None, limits, io_budget, observe)
    }
    pub(crate) fn tick_with_world(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        world: &mut crate::world::World,
        limits: crate::sound_native_tick::Limits,
        io_budget: usize,
        observe: impl FnMut(sound_native_table::TickEvent),
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        self.tick_inner(table, Some(world), limits, io_budget, observe)
    }
    fn tick_inner(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        world: Option<&mut crate::world::World>,
        limits: crate::sound_native_tick::Limits,
        io_budget: usize,
        observe: impl FnMut(sound_native_table::TickEvent),
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let mut hardware = self.tick_parts_mut().ok_or(Error::Lifecycle)?;
        hardware.world = world;
        table
            .tick(hardware, limits, io_budget, observe)
            .map_err(|e| Error::Tick(Box::new(e)))
    }
    /// Executes52488/524D4 on all three actual driver slots without advancing the sound clock.
    pub fn pause_drivers(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        pause: bool,
        observe: impl FnMut(sound_native_table::TickEvent),
    ) -> Result<(), Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let hardware = self.tick_parts_mut().ok_or(Error::Lifecycle)?;
        table
            .pause_drivers(hardware, pause, observe)
            .map_err(|e| Error::Pause(Box::new(e)))
    }
    pub(crate) fn tick_parts_mut(&mut self) -> Option<sound_native_table::TickHardware<'_, O>> {
        let (platform, voices, reservation) = self.context.completed_service_parts_mut()?;
        Some(sound_native_table::TickHardware {
            platform,
            voices,
            reservation,
            handlers: &self.handlers,
            mode1: &mut self.mode1,
            world: None,
        })
    }
    /// Executes the original 4D8AC tail over the same context, voices and SDK/device owners.
    pub fn service_hardware(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
        observe: impl FnMut(sound_native_table::HardwareEvent),
    ) -> Result<crate::sound_native_service::ServiceReport, Error>
    where
        O: FnMut(sdk_platform::Event),
    {
        let (platform, voices, reservation) = self
            .context
            .completed_service_parts_mut()
            .ok_or(Error::Lifecycle)?;
        table
            .hardware_service(platform, voices, reservation, budget, observe)
            .map_err(|error| Error::Hardware(Box::new(error)))
    }
    /// Advances actual pending I/O and delivers CD callbacks on the same constructed owners.
    pub fn progress_cd(
        &mut self,
        table: &mut sound_native_table::LiveTable,
        budget: usize,
    ) -> Result<(), Error> {
        let (owner, loader) = table.cd_parts_mut().ok_or(Error::Lifecycle)?;
        let (platform, _) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        platform
            .progress_cd(owner, loader, budget)
            .map_err(Error::Machine)
    }
    /// Initializes actual native services and parses immutable SDK/reservation data.
    /// The configured Clock epoch and caller-local address are explicit native startup inputs.
    pub fn from_us_gam(
        source: &[u8],
        clock: Clock,
        local_address: u32,
        limits: sound_sdk_vsync::Limits,
        observe: O,
    ) -> Result<Self, Error> {
        let mut reservation = [0u32; 10];
        for (index, value) in reservation.iter_mut().enumerate() {
            let start = (0x7D928usize - 0xF800)
                .checked_add(index.checked_mul(4).ok_or(Error::Resource)?)
                .ok_or(Error::Resource)?;
            let end = start.checked_add(4).ok_or(Error::Resource)?;
            let raw = source
                .get(start..end)
                .and_then(|b| b.try_into().ok())
                .ok_or(Error::Resource)?;
            *value = u32::from_le_bytes(raw);
        }
        let mut machine = Machine::from_us_gam(source, clock).map_err(Error::Machine)?;
        machine.initialize().map_err(Error::Machine)?;
        let platform =
            Platform::from_us_gam(source, machine, limits, observe).map_err(Error::SdkResource)?;
        Ok(Self {
            context: NativeContextServices::new(platform, reservation),
            mode1: Mode1Setup::new(),
            local_address,
            runs: Vec::new(),
            handlers: crate::sound_native_tick::HandlerTables::from_us_gam(source)
                .ok_or(Error::Resource)?,
        })
    }
    /// Actual SDK/backend owner after the completed or failed constructor prefix.
    pub const fn platform(&self) -> &Platform<Machine, O> {
        self.context.platform()
    }
    /// Actual voice and second-command owner, including partial initialization.
    pub const fn voices(&self) -> Option<&SoundVoiceInit> {
        self.context.voices()
    }
    /// Same mode-1 private and special-record owners used by all driver attempts.
    pub const fn mode1(&self) -> &Mode1Setup {
        &self.mode1
    }
    /// Retained native fill and IRQ diagnostics for each helper call.
    pub fn mode1_runs(&self) -> &[Mode1Run] {
        &self.runs
    }
}
impl<O: FnMut(sdk_platform::Event)> ContextInitService for Services<O> {
    type Error = Error;
    fn service_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Error> {
        self.context.service_62a7c(input).map_err(Error::Context)
    }
    fn service_4d5c0(
        &mut self,
        context: &mut ContextInitState,
        input: &ContextInitInput,
        cpu: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Error> {
        self.context
            .service_4d5c0(context, input, cpu, spu, observe)
            .map_err(Error::Context)
    }
}
impl<O: FnMut(sdk_platform::Event)> sound_native_table::Services for Services<O> {
    fn mode1(
        &mut self,
        driver: &mut Driver,
        context: &mut ContextInitState,
        cpu: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(DriverEvent),
    ) -> Result<u32, Error> {
        let (platform, voices) = self.context.completed_parts_mut().ok_or(Error::Lifecycle)?;
        let (sdk, machine) = platform.live_parts_mut().ok_or(Error::Lifecycle)?;
        let mut native = NativeMode1::new(machine, sdk, self.local_address);
        let result = ConstructorService::new(&mut self.mode1, voices, spu, &mut native)
            .mode1(driver, context, cpu, observe);
        self.runs.push(Mode1Run {
            fills: native.attempts().to_vec(),
            events: native.take_events(),
        });
        result.map_err(Error::Mode1)
    }
}

struct NativeRecord<'a, O> {
    platform: &'a mut Platform<Machine, O>,
    voices: &'a mut SoundVoiceInit,
    parameter_address: u32,
    source: Option<sound_native_table::DpsxMapping<'a>>,
}
impl<O> sound_native_table::RecordConstructor for NativeRecord<'_, O> {
    type Error = machine::Error;
    fn source_bits(
        &self,
        _pc: u32,
        address: u32,
        width: u8,
    ) -> Result<Option<u32>, sound_native_table::StartError<Self::Error>> {
        Ok(self.source.as_ref().and_then(|s| s.bits(address, width)))
    }
    fn construct(
        &mut self,
        owners: sound_native_table::ConstructorOwners<'_>,
        input: crate::sound_native_record::NativeConstructInput<'_>,
        budget: usize,
        observe: &mut dyn FnMut(crate::sound_mode1::Store),
    ) -> Result<crate::sound_mode1::ConstructOutcome, sound_native_table::StartError<machine::Error>>
    {
        self.platform.construct_record(
            owners,
            self.voices,
            machine::RecordInput {
                record: input,
                parameter_address: self.parameter_address,
                budget,
            },
            observe,
        )
    }
}
