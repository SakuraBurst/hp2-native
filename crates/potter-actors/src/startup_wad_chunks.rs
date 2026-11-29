//! Continuous17644 chunk loop on one selected archive, allocator, loading and current-memory owner.
//! File-open, prelude/current reset and outer constructor tail are explicit surrounding operations.
//! This supported path follows actual Burrow headers; a different order is a typed policy error.
use crate::{
    ActorError,
    initial_resource_owner::InitialResourceOwner,
    level_state::LevelState,
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform, startup_dpsx_construction as dpsx, startup_finish_construction as finish,
    startup_font_construction as font,
    startup_graphics_device::GraphicsDevice,
    startup_loading_service::{Session, SessionIdentity},
    startup_lpsx_construction as lpsx,
    startup_native_archive::Reader,
    startup_spsx_construction as spsx, startup_tpsx_construction as tpsx,
};
use hp2_potter_language_frame::text::FontTables;
use hp2_potter_static_world::{Executable, wad};
mod menu;
mod run;
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native WAD chunks: {e}"))
}
/// Actual long-lived owners, with no reference data or preloaded chunk outputs.
pub struct Context<'a, O> {
    /// Same loading/font/GPU session throughout all chunks.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Actual archive and clock services.
    pub services: &'a mut Services<O>,
    /// Shared sound resources and CPU allocator.
    pub table: &'a mut LiveTable,
    /// Same current memory used by prelude and the following constructors.
    pub level: &'a mut LevelState,
    /// Checked immutable executable tables/images.
    pub executable: &'a Executable,
    /// Earlier boot RAM read from `FE0_REFL.IMG`, retained across map loads for `23C2C`.
    pub reflection: &'a crate::startup_reflection_image::ReflectionImage,
    /// Checked executable font tables.
    pub font_tables: &'a FontTables,
    /// Actual retained336-byte FE2_LBAR resource.
    pub loading_bar: &'a [u8],
}
/// Original caller arguments and finite execution guards.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Actual original four17644 arguments.
    pub arguments: [u32; 4],
    /// Selected LPSX language.
    pub language: u32,
    /// Source memory-operation/decode bound per phase.
    pub operations: usize,
    /// Explicit component guard or length-derived allowance for each actual archive read.
    pub copy: crate::startup_archive_read::CopyBudget,
    /// Native I/O bound per nested service.
    pub io: usize,
    /// Native sound-load bound per selected ordinary bank.
    pub ordinary: usize,
    /// Maximum TPSX uploads, checked against actual page count.
    pub uploads: usize,
}
/// A header read by two actual10CF4 calls; END length is not consumed as payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Header {
    /// Actual source tag word.
    pub tag: u32,
    /// Actual source length word.
    pub bytes: u32,
}
/// Retained per-phase diagnostics and move-only owners on success or failure.
pub struct Construction {
    session: SessionIdentity,
    level: crate::startup_lifecycle::OwnerKey,
    reader: Reader,
    local: [Option<u8>; 4],
    magic: Option<u32>,
    headers: Vec<Header>,
    tpsx: Option<tpsx::Construction>,
    textures: Option<tpsx::ResourceImage>,
    physical: Option<tpsx::Payload>,
    spsx: spsx::Construction,
    font: font::Construction,
    lpsx: Option<lpsx::Construction>,
    language: Option<lpsx::Handoff>,
    dpsx: Option<dpsx::Construction>,
    dpsx_report: Option<crate::startup_dpsx_phase::Report>,
    finish: Option<finish::Construction>,
    terminal: bool,
    world: Option<u32>,
    history: Option<crate::startup_preconstructor::History>,
}
/// Successful transfer; outer callers still execute the original constructor/reset tail.
pub struct Handoff {
    pub(crate) read_manifest: ReadManifest,
    /// Completed constructor-resource table; moved once, never reloaded into a fresh owner.
    pub(crate) resources: InitialResourceOwner,
    /// Source-loaded physical geometry, portals, zones and retained scratch residue.
    pub(crate) physical: tpsx::Payload,
    /// Actual DPSX allocation and world pointer.
    pub(crate) dpsx: crate::startup_dpsx_phase::Report,
    /// Actual17644 return word.
    pub(crate) world: u32,
    pub(crate) level: crate::startup_lifecycle::OwnerKey,
    pub(crate) history: Option<crate::startup_preconstructor::History>,
    pub(crate) geometry: crate::startup_dpsx_construction::ResourceImage,
    pub(crate) textures: tpsx::ResourceImage,
    pub(crate) port: finish::PortImage,
}
/// Immutable header reads from the actual native WAD stream, retained for renderer metadata.
#[derive(hp2_checkpoint::Snapshot)]
pub struct ReadManifest {
    /// Discarded original first word.
    pub header: u32,
    /// Every consumed tag and length, throughEND.
    pub headers: Vec<Header>,
}
impl Handoff {
    /// Return the same loaded resource owner when a state-specific menu leaves. This performs
    /// no reset; the following original loader owns that operation and resource epoch change.
    pub fn into_menu_reload_resources(
        self,
        session: &mut Session<GraphicsDevice>,
        level: &LevelState,
    ) -> Result<InitialResourceOwner, ActorError> {
        if !self.physical.belongs_to(session) || !self.level.matches(&level.owner_key()) {
            return Err(error("foreign menu reload owners"));
        }
        // New menu loader writes take precedence over earlier pool residue. Released packet
        // spans already have their sole owner in Globals; their payload lanes are absent here.
        session.update(|p| {
            for (i, byte) in self.physical.bytes().iter().enumerate() {
                if let Some(byte) = byte {
                    p.globals
                        .write(0, self.physical.base() + i as u32, 1, u32::from(*byte))?;
                }
            }
            Ok(())
        })?;
        Ok(self.resources)
    }
    /// Move the retained current ledger to a state-specific caller that does not construct actors.
    /// The loaded payload, session and current owner must still be this17644 invocation's owners.
    pub fn take_retained_history(
        &mut self,
        session: &Session<GraphicsDevice>,
        level: &LevelState,
    ) -> Result<crate::startup_preconstructor::History, ActorError> {
        if !self.physical.belongs_to(session) || !self.level.matches(&level.owner_key()) {
            return Err(error("foreign state-specific history handoff"));
        }
        self.history
            .take()
            .ok_or_else(|| error("state-specific history already moved"))
    }
    /// Immutable metadata from this actual native TPSX read.
    pub const fn textures(&self) -> &tpsx::ResourceImage {
        &self.textures
    }
    /// Actual native PORT source read and allocation layout.
    pub const fn port(&self) -> &finish::PortImage {
        &self.port
    }
    /// Immutable metadata from this actual native DPSX read; mutable values remain physical-owned.
    pub const fn geometry(&self) -> &crate::startup_dpsx_construction::ResourceImage {
        &self.geometry
    }
    /// Actual early reset/loader history, absent for a standalone chunk component entry.
    pub const fn history(&self) -> Option<&crate::startup_preconstructor::History> {
        self.history.as_ref()
    }
    /// Actual loader return, with no writable public replacement.
    pub const fn world(&self) -> u32 {
        self.world
    }
    /// Actual DPSX phase report retained by the producing construction.
    pub const fn dpsx(&self) -> &crate::startup_dpsx_phase::Report {
        &self.dpsx
    }
    /// The actual loaded resource owner.
    pub const fn resources(&self) -> &InitialResourceOwner {
        &self.resources
    }
    /// Retained physical bytes, for inspection without changing provenance.
    pub const fn physical(&self) -> &tpsx::Payload {
        &self.physical
    }
}
impl Construction {
    /// Takes the actual reset resource owner and binds the existing session/current identities.
    pub fn new(
        resource: InitialResourceOwner,
        session: &Session<GraphicsDevice>,
        level: &LevelState,
    ) -> Self {
        Self {
            session: session.identity().clone(),
            level: level.owner_key(),
            reader: Reader::new(),
            local: [None; 4],
            magic: None,
            headers: Vec::new(),
            tpsx: Some(tpsx::Construction::new()),
            textures: None,
            physical: None,
            spsx: spsx::Construction::new(),
            font: font::Construction::new(),
            lpsx: Some(lpsx::Construction::new(resource)),
            language: None,
            dpsx: None,
            dpsx_report: None,
            finish: None,
            terminal: false,
            world: None,
            history: None,
        }
    }
    /// Retain the actual earlier reset/prelude authority before the first WAD read.
    /// Rejected input is returned intact; a matching guest address or detached ledger is insufficient.
    pub fn attach_history(
        &mut self,
        history: crate::startup_preconstructor::History,
    ) -> Result<(), Box<crate::startup_preconstructor::History>> {
        if self.history.is_some()
            || self.magic.is_some()
            || self.terminal
            || self.world.is_some()
            || !history.is_prepared()
            || history.is_terminal()
            || !history.matches(&self.session, &self.level)
        {
            return Err(Box::new(history));
        }
        self.history = Some(history);
        Ok(())
    }
    /// Live current history, including a failed loader's completed prefix.
    pub const fn history(&self) -> Option<&crate::startup_preconstructor::History> {
        self.history.as_ref()
    }
    /// Actual sequential header inventory, including the last successfully read rejected header.
    pub fn headers(&self) -> &[Header] {
        &self.headers
    }
    /// Source local/global copy diagnostics, independent from physical phase readers.
    pub const fn reader(&self) -> &Reader {
        &self.reader
    }
    /// Latest native local bytes, retaining partial validity after a failed read.
    pub const fn local_word(&self) -> &[Option<u8>; 4] {
        &self.local
    }
    /// Whether a source or supported-policy error forbids retry.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// Actual source return after complete physical chunks and final history writes.
    pub const fn world(&self) -> Option<u32> {
        self.world
    }
    /// Current TPSX owner before its completed payload is transferred.
    pub const fn textures(&self) -> Option<&tpsx::Construction> {
        self.tpsx.as_ref()
    }
    /// Current LPSX construction, including a failed record-copy prefix.
    pub const fn script_resources(&self) -> Option<&lpsx::Construction> {
        self.lpsx.as_ref()
    }
    /// Completed SPSX and partial effects retained in this owner.
    pub const fn sound(&self) -> &spsx::Construction {
        &self.spsx
    }
    /// Completed UNIF and partial effects retained in this owner.
    pub const fn font(&self) -> &font::Construction {
        &self.font
    }
    /// Final PORT/END/return owner, if reached.
    pub const fn finish(&self) -> Option<&finish::Construction> {
        self.finish.as_ref()
    }
    /// Executes the continuous selected-file window once; a rejected owner causes no mutations.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<u32, ActorError> {
        if self.terminal || self.world.is_some() {
            return Err(error("retry after failure or completion"));
        }
        if !self.session.same(context.session.identity())
            || !self.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign session or current owner"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        context.session.update(|_| Ok(()))?;
        let result = self.run_inner(context, input);
        match result {
            Ok(world) => {
                self.world = Some(world);
                Ok(world)
            }
            Err(e) => {
                self.terminal = true;
                Err(e)
            }
        }
    }
    /// Moves completed owners after the actual loader return; failures retain this whole object.
    pub fn into_handoff(mut self) -> Result<Handoff, Box<Self>> {
        if self.terminal
            || self.magic.is_none()
            || self.world.is_none()
            || self.language.is_none()
            || self.dpsx_report.is_none()
            || self.textures.is_none()
            || !self
                .finish
                .as_ref()
                .is_some_and(finish::Construction::is_complete)
        {
            return Err(Box::new(self));
        }
        // All options were validated before consumption; these matches preserve ownership on error.
        let Some(header) = self.magic else {
            return Err(Box::new(self));
        };
        let Some(language) = self.language.take() else {
            return Err(Box::new(self));
        };
        let Some(dpsx) = self.dpsx_report else {
            self.language = Some(language);
            return Err(Box::new(self));
        };
        let Some(world) = self.world else {
            self.language = Some(language);
            return Err(Box::new(self));
        };
        let Some(finish) = self.finish.take() else {
            self.language = Some(language);
            return Err(Box::new(self));
        };
        let Some(textures) = self.textures.take() else {
            self.finish = Some(finish);
            self.language = Some(language);
            return Err(Box::new(self));
        };
        match finish.into_loaded() {
            Ok((physical, geometry, port)) => Ok(Handoff {
                read_manifest: ReadManifest {
                    header,
                    headers: self.headers,
                },
                resources: language.resource,
                physical,
                dpsx,
                world,
                level: self.level,
                history: self.history,
                geometry,
                textures,
                port,
            }),
            Err(finish) => {
                self.finish = Some(*finish);
                self.language = Some(language);
                self.textures = Some(textures);
                Err(Box::new(self))
            }
        }
    }
}
