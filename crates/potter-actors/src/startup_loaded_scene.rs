//! Actual loader-return tail: pool/constructor ownership, world matrices, HUD, lights and fade.
//! The caller supplies the already completed WAD result and retains the same native services.
use crate::{
    ActorError,
    effect_nodes::Store,
    level_state::LevelState,
    sound_init::SoundAllocatorEvent,
    sound_native_startup::Services,
    sound_native_table::LiveTable,
    sound_sdk_platform,
    startup_graphics_device::GraphicsDevice,
    startup_loader_tail as tail,
    startup_loading_service::Session,
    startup_pool_construction::{self as pool, Pools},
    startup_wad_chunks::Handoff,
    startup_world_setup as setup,
};
use hp2_potter_static_world::{Executable, gte::Gte};
mod adapter;
mod main_menu;
mod resources;
pub use resources::Resources;
mod runtime_objects;
pub use runtime_objects::RuntimeObjects;
mod scalars;
pub use scalars::WorldInputs;
pub(crate) use scalars::{restore_for_loading, retain_menu_pool_memory};
mod world;
pub use world::{PresentationResources, WorldOwners};
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native loaded scene: {e}"))
}
/// Actual ongoing scene owners, borrowed rather than recreated for each nested source call.
pub struct Context<'a, O> {
    /// Same loading/font/graphics owner as the WAD.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Same clock, callbacks and CD/sound machine.
    pub services: &'a mut Services<O>,
    /// Actual sound table and CPU allocator.
    pub table: &'a mut LiveTable,
    /// Same current/saved owner and reset epoch.
    pub level: &'a mut LevelState,
    /// Immutable checked source tables.
    pub executable: &'a Executable,
}
/// Explicit caller temporary and bounded native execution limits.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    /// Fourth transform word inherited by the original constructor's CPU temporary.
    pub transform_word_0c: i32,
    /// Bound on each native pool/world memory-operation phase.
    pub operations: usize,
    /// Nested I/O dispatch budget passed to the actual SDK VSync service. Counter waits retain
    /// the service's separately configured finite VSync limits.
    pub io: usize,
}
/// Move-only continuation through27FA8..280A8, preserving every nested failure owner.
pub struct Construction {
    loaded: Option<Handoff>,
    prefix: Option<pool::Construction>,
    pools: Option<Pools>,
    stores: Vec<Store>,
    allocations: Vec<SoundAllocatorEvent>,
    sound: Vec<crate::sound_context_init::ContextInitEvent>,
    // Reached matrix arithmetic scratch. Every consumed RT/V0 lane is set before MVMVA;
    // untouched CP2 registers are outside this native model and not claimed as original state.
    gte: Gte,
    complete: bool,
    terminal: bool,
    resources: Option<Resources>,
    main_init: Option<crate::startup_main_init::Report>,
    runtime_objects: Option<RuntimeObjects>,
    world: Option<crate::world::World>,
    loading_parts: Option<crate::startup_loading_service::Parts<GraphicsDevice>>,
}
impl Construction {
    /// Consume the actual WAD result without executing any guest source operation.
    pub fn new(loaded: Handoff) -> Self {
        Self {
            loaded: Some(loaded),
            prefix: None,
            pools: None,
            stores: Vec::new(),
            allocations: Vec::new(),
            sound: Vec::new(),
            gte: Gte::default(),
            complete: false,
            terminal: false,
            resources: None,
            main_init: None,
            runtime_objects: None,
            world: None,
            loading_parts: None,
        }
    }
    /// Completed selected caller/post-setup stores; pool/constructor stores stay in their owners.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Actual post-constructor CPU allocator mutations.
    pub fn allocations(&self) -> &[SoundAllocatorEvent] {
        &self.allocations
    }
    /// Actual52520 context mutations, preserved through either VSync failure.
    pub fn sound_events(&self) -> &[crate::sound_context_init::ContextInitEvent] {
        &self.sound
    }
    /// The same adopted constructors/frame owner, including partial failed traversal.
    pub const fn pools(&self) -> Option<&Pools> {
        self.pools.as_ref()
    }
    /// A failed3BFA0 prefix, before physical adoption.
    pub const fn pool_prefix(&self) -> Option<&pool::Construction> {
        self.prefix.as_ref()
    }
    /// Reached GTE subset; untouched registers have no original-state equality claim.
    pub const fn matrices(&self) -> &Gte {
        &self.gte
    }
    /// True only after actual loader-tail return; this does not mean initial scripts ran.
    pub const fn is_complete(&self) -> bool {
        self.complete
    }
    /// A failed source prefix cannot be retried.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// Actual loaded geometry, texture records, zones and stamps after their one-time transfer.
    pub const fn resources(&self) -> Option<&Resources> {
        self.resources.as_ref()
    }
    /// Same source-created graphics and UI storage after its move into typed runtime owners.
    pub const fn runtime_objects(&self) -> Option<&RuntimeObjects> {
        self.runtime_objects.as_ref()
    }
    /// Adopt main-init outputs once, preserving every known and unknown byte. No reset is run.
    /// Source errors and rejected foreign owners leave all original storage available.
    pub fn adopt_runtime_objects(
        &mut self,
        session: &mut Session<GraphicsDevice>,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if self.terminal || self.runtime_objects.is_some() {
            return Err(error("runtime object transfer repeated or terminal"));
        }
        let report = self
            .main_init
            .ok_or_else(|| error("main initialization incomplete"))?;
        let pool = report
            .pool
            .ok_or_else(|| error("graphics initialization skipped"))?;
        let loaded = &mut self
            .pools
            .as_mut()
            .ok_or_else(|| error("pools missing"))?
            .loaded;
        if !loaded.physical.belongs_to(session) || !loaded.level.matches(&level.owner_key()) {
            return Err(error("foreign runtime object transfer owners"));
        }
        session.check_live()?;
        let objects = session.inspect(|p| RuntimeObjects::prepare(loaded, &p.globals, pool))??;
        // All remaining scalar removals are infallible; perform retirement and removal under the
        // same session borrow so a callback cannot see a second typed owner between these steps.
        session.update(|p| {
            loaded.physical.release_spans(&[(pool.base, pool.bytes)])?;
            for &(base, bytes) in RuntimeObjects::GLOBAL_SPANS {
                for address in (base..base + bytes).step_by(4) {
                    p.globals.remove(&address);
                }
            }
            Ok(())
        })?;
        self.runtime_objects = Some(objects);
        Ok(())
    }
    /// Complete the mode1/5/8/11 caller after level loading, before main initialization.
    pub fn run_frontend_entry<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<(), ActorError> {
        if !self.complete || self.terminal || self.main_init.is_some() || self.resources.is_some() {
            return Err(error("main menu entry out of order"));
        }
        let mode = context
            .session
            .inspect(|p| p.globals.read(0x10034, 0x7DBB8, 4))??;
        let mut adapter = adapter::Adapter {
            construction: self,
            context,
            input,
        };
        let result = match mode {
            4 => crate::startup_options::after_level(&mut adapter),
            1 => crate::startup_main_menu::after_level(&mut adapter),
            5 => crate::startup_memory_menu::after_level(&mut adapter),
            8 => crate::startup_language_menu::after_level(&mut adapter),
            11 => crate::startup_card_analysis::after_level(&mut adapter),
            10 => crate::startup_chapter::after_level(&mut adapter),
            _ => Err(error("frontend entry mode")),
        };
        self.terminal |= result.is_err();
        result
    }
    /// Actual post-loader main initialization endpoint, absent until100DC is reached.
    pub const fn main_init(&self) -> Option<crate::startup_main_init::Report> {
        self.main_init
    }
    /// Continue the actual state-loader caller through input/UI/graphics initialization.
    /// This precedes resource transfer because13BF4 still reads the loaded world header.
    pub fn run_main_init<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<crate::startup_main_init::Report, ActorError> {
        if !self.complete || self.terminal || self.main_init.is_some() || self.resources.is_some() {
            return Err(error("main initialization out of order or repeated"));
        }
        let pools = self.pools.as_ref().ok_or_else(|| error("pools missing"))?;
        if !pools.loaded.physical.belongs_to(context.session)
            || !pools.loaded.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign main initialization owners"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        context.session.check_live()?;
        let result = crate::startup_main_init::execute(
            &mut adapter::Adapter {
                construction: self,
                context,
                input,
            },
            input.operations,
        );
        match result {
            Ok(report) => {
                self.main_init = Some(report);
                Ok(report)
            }
            Err(error) => {
                self.terminal = true;
                Err(error)
            }
        }
    }
    /// Change physical storage into the representations used by World, without reloading or
    /// resetting it. Every validation precedes retirement of the old spans. This does not create
    /// a World or claim that the subsequent main-loop initialization has run.
    pub fn adopt_resources(
        &mut self,
        session: &Session<GraphicsDevice>,
        level: &LevelState,
        executable: &Executable,
    ) -> Result<(), ActorError> {
        if !self.complete || self.terminal || self.resources.is_some() {
            return Err(error(
                "resource transfer before completion or already consumed",
            ));
        }
        let pools = self.pools.as_mut().ok_or_else(|| error("pools missing"))?;
        let loaded = &mut pools.loaded;
        if !loaded.physical.belongs_to(session) || !loaded.level.matches(&level.owner_key()) {
            return Err(error("foreign resource transfer owners"));
        }
        session.check_live()?;
        let resources =
            session.inspect(|p| Resources::prepare(loaded, &p.globals, executable))??;
        loaded.physical.release_spans(resources.spans())?;
        self.resources = Some(resources);
        Ok(())
    }
    /// Execute the source tail once. Owner mismatch rejects before effects.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: Input,
    ) -> Result<(), ActorError> {
        if self.complete || self.terminal {
            return Err(error("loader tail retry"));
        }
        let loaded = self
            .loaded
            .as_ref()
            .ok_or_else(|| error("WAD owner moved"))?;
        if !loaded.physical.belongs_to(context.session)
            || !loaded.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign WAD/current owners"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        let world = loaded.world;
        let result = tail::execute(
            &mut adapter::Adapter {
                construction: self,
                context,
                input,
            },
            world,
        );
        self.complete = result.is_ok();
        self.terminal = result.is_err();
        result
    }
    /// Remaining actual physical bytes, before or after pool ownership transfer.
    pub fn physical(&self) -> Option<&crate::startup_tpsx_construction::Payload> {
        self.pools
            .as_ref()
            .map(|p| &p.loaded.physical)
            .or_else(|| self.prefix.as_ref().map(|p| p.loaded().physical()))
            .or_else(|| self.loaded.as_ref().map(|p| &p.physical))
    }
}
