//! Physical pool prefix on the successful WAD handoff's existing allocator and memory.
//! This ends before constructor traversal; it does not claim a new World or reset current memory.
use crate::{
    ActorError, actor::Block, effect_nodes::Store, level_state::LevelState,
    sound_init::SoundAllocatorEvent, sound_native_startup::Services, sound_native_table::LiveTable,
    sound_sdk_platform, startup_graphics_device::GraphicsDevice, startup_loading_service::Session,
    startup_pool_prefix as source, startup_wad_chunks::Handoff,
};
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native pool construction: {e}"))
}
mod constructors;
/// Actual long-lived services; their identities are checked before every entry.
pub struct Context<'a, O> {
    /// Same loading/font/graphics payload as the WAD producer.
    pub session: &'a mut Session<GraphicsDevice>,
    /// Actual sound/CD/clock machine.
    pub services: &'a mut Services<O>,
    /// Same shared allocator and sound table.
    pub table: &'a mut LiveTable,
    /// Same current-memory owner, retained for the constructor/World handoff.
    pub level: &'a LevelState,
}
/// Move-only construction, retaining every written physical byte on failure.
pub struct Construction {
    loaded: Handoff,
    vm_globals: Block,
    stores: Vec<Store>,
    allocations: Vec<SoundAllocatorEvent>,
    report: Option<source::Report>,
    terminal: bool,
    adoption_error: Option<ActorError>,
}
/// Move-only actual pool owners, ready for the subsequent constructor traversal.
/// Current reset/history is a separate earlier operation; adoption does not perform it.
pub struct Pools {
    pub(crate) initial: crate::initial_objects::InitialState,
    pub(crate) vm_globals: Block,
    pub(crate) loaded: Handoff,
    pub(crate) report: source::Report,
    stores: Vec<Store>,
    allocations: Vec<SoundAllocatorEvent>,
    pub(crate) history: Option<crate::startup_constructor_setup::HistoryTransfer>,
    constructor_terminal: bool,
    constructor_complete: bool,
    pub(crate) transform_word_0c: Option<i32>,
}
impl Pools {
    /// Whether actual3BE18 traversal and source language stores returned successfully.
    pub const fn constructors_complete(&self) -> bool {
        self.constructor_complete
    }
    /// A failed constructor or post-constructor prefix cannot be retried.
    pub const fn constructors_terminal(&self) -> bool {
        self.constructor_terminal
    }
    /// Bind the actual earlier reset/loader ledger to these newly adopted constructors once.
    /// This neither resets current memory nor imports a diagnostic event list.
    pub fn bind_current_history(
        &mut self,
        session: &Session<GraphicsDevice>,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if self.history.is_some()
            || !self.loaded.physical.belongs_to(session)
            || !self.loaded.level.matches(&level.owner_key())
        {
            return Err(error(
                "foreign or already bound constructor/current history",
            ));
        }
        let history = self
            .loaded
            .history
            .as_ref()
            .ok_or_else(|| error("actual preconstructor history missing"))?;
        if !history.matches(session.identity(), &level.owner_key()) {
            return Err(error("foreign history"));
        }
        history.check_binding(&self.initial, level)?;
        let history = self
            .loaded
            .history
            .take()
            .ok_or_else(|| error("history moved"))?;
        self.history = Some(history.bind(&mut self.initial, level));
        Ok(())
    }
    /// Retained bound history, subsequently moved into the actual constructed World.
    pub const fn history(&self) -> Option<&crate::startup_constructor_setup::HistoryTransfer> {
        self.history.as_ref()
    }
    /// Actual typed primary/secondary/frame owners, with retained byte validity.
    pub const fn initial(&self) -> &crate::initial_objects::InitialState {
        &self.initial
    }
    /// Same source-created VM-global Block, moved without reconstruction.
    pub const fn vm_globals(&self) -> &Block {
        &self.vm_globals
    }
    /// Remaining physical WAD bytes. Transferred pool spans reject access through this owner.
    pub const fn loaded(&self) -> &Handoff {
        &self.loaded
    }
    /// Original completed producer's allocator coordinates.
    pub const fn report(&self) -> source::Report {
        self.report
    }
    /// Actual source store history; adoption adds no guest stores.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Actual allocator history; adoption allocates no guest memory.
    pub fn allocations(&self) -> &[SoundAllocatorEvent] {
        &self.allocations
    }
}
impl Construction {
    /// Consumes the actual successful WAD result; no address-only report can substitute for it.
    pub fn new(loaded: Handoff) -> Self {
        Self {
            loaded,
            vm_globals: Block::unknown(1024, "native pool VM globals"),
            stores: Vec::new(),
            allocations: Vec::new(),
            report: None,
            terminal: false,
            adoption_error: None,
        }
    }
    /// Original WAD owners, still retained after a partial failure.
    pub const fn loaded(&self) -> &Handoff {
        &self.loaded
    }
    /// Source-created VM-global owner, subsequently used by constructors and scripts.
    pub const fn vm_globals(&self) -> &Block {
        &self.vm_globals
    }
    /// Completed stores in their original order.
    pub fn stores(&self) -> &[Store] {
        &self.stores
    }
    /// Original allocator mutations, including failure prefixes.
    pub fn allocations(&self) -> &[SoundAllocatorEvent] {
        &self.allocations
    }
    /// Completed source output at3C154, only after all pool andVM resets.
    pub const fn report(&self) -> Option<source::Report> {
        self.report
    }
    /// Whether execution failed and retry is forbidden.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// Failed host representation validation, retaining the original construction and bytes.
    pub const fn adoption_error(&self) -> Option<&ActorError> {
        self.adoption_error.as_ref()
    }
    /// Move successful physical spans to their typed owners once. Validation occurs before the
    /// original bytes are retired; no guest reset, allocation, current write or journal replay.
    pub fn into_pools(mut self) -> Result<Pools, Box<Self>> {
        let result = (|| {
            let report = self
                .report
                .ok_or_else(|| error("pool adoption before completion"))?;
            if self.terminal {
                return Err(error("pool adoption after failure"));
            }
            let initial = crate::initial_objects::InitialState::adopt_native_pool_prefix(
                report,
                &self.loaded.physical,
            )?;
            self.loaded.physical.release_spans(&[
                (
                    report.frames,
                    report
                        .frame_words
                        .checked_mul(4)
                        .ok_or_else(|| error("frame span"))?,
                ),
                (
                    report.primary,
                    report
                        .primary_count
                        .checked_mul(364)
                        .ok_or_else(|| error("primary span"))?,
                ),
                (
                    report.secondary,
                    report
                        .secondary_count
                        .checked_mul(204)
                        .ok_or_else(|| error("secondary span"))?,
                ),
            ])?;
            Ok((initial, report))
        })();
        match result {
            Ok((initial, report)) => Ok(Pools {
                initial,
                report,
                loaded: self.loaded,
                vm_globals: self.vm_globals,
                stores: self.stores,
                allocations: self.allocations,
                history: None,
                constructor_terminal: false,
                constructor_complete: false,
                transform_word_0c: None,
            }),
            Err(e) => {
                self.adoption_error = Some(e);
                Err(Box::new(self))
            }
        }
    }
    /// Executes the source prefix once. Foreign owners are rejected before effects.
    pub fn run<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        budget: usize,
    ) -> Result<source::Report, ActorError> {
        if self.terminal || self.report.is_some() {
            return Err(error("retry after completion or failure"));
        }
        if !self.loaded.physical.belongs_to(context.session)
            || !self.loaded.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign loading or current owner"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        context.session.update(|_| Ok(()))?;
        let world = self.loaded.world;
        let result = source::execute(
            &mut Adapter {
                construction: self,
                context,
            },
            world,
            budget,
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
}
fn vm(address: u32) -> bool {
    (0x7F7EC..0x7FBEC).contains(&address)
}
impl<O: FnMut(sound_sdk_platform::Event)> source::Owner for Adapter<'_, O> {
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if vm(a) {
            return match w {
                2 => self.construction.vm_globals.u16(a - 0x7F7EC).map(u32::from),
                4 => self.construction.vm_globals.u32(a - 0x7F7EC),
                _ => Err(error("VM read width")),
            };
        }
        if a >= self.construction.loaded.physical.base() {
            return self.construction.loaded.physical.read(pc, a, u32::from(w));
        }
        self.context.session.update(|p| p.globals.read(pc, a, w))
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if vm(a) {
            match w {
                1 => self.construction.vm_globals.set_u8(a - 0x7F7EC, v as u8)?,
                2 => self
                    .construction
                    .vm_globals
                    .set_u16(a - 0x7F7EC, v as u16)?,
                4 => self.construction.vm_globals.set_u32(a - 0x7F7EC, v)?,
                _ => return Err(error("VM store width")),
            }
        } else if a >= self.construction.loaded.physical.base() {
            self.construction
                .loaded
                .physical
                .write(pc, a, u32::from(w), v)?;
        } else {
            self.context
                .session
                .update(|p| p.globals.write(pc, a, w, v))?;
        }
        self.construction.stores.push(Store {
            pc,
            address: a,
            width: w,
            value: v,
        });
        if let Some(history) = self.construction.loaded.history.as_mut() {
            history.observe(Store {
                pc,
                address: a,
                width: w,
                value: v,
            })?;
        }
        Ok(())
    }
    fn allocate(&mut self, pc: u32, n: u32) -> Result<u32, ActorError> {
        let events = &mut self.construction.allocations;
        let base = self
            .context
            .table
            .allocate_scene_observed(n, pc, |e| events.push(e))
            .map_err(error)?;
        //107EC does not clear memory. Move retained decoder/packet bytes into this allocation
        //before the following reset stores overwrite their own lanes.
        self.context.session.update(|p| {
            self.construction
                .loaded
                .physical
                .adopt_retained_globals(&mut p.globals, base, n)
        })?;
        Ok(base)
    }
}
