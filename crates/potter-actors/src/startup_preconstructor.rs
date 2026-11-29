//! Actual early current reset and loader prelude, retaining their one-shot history authority.
//! Earlier scene/SDK initialization and file-open are surrounding operations, not inferred here.
use crate::{
    ActorError,
    effect_nodes::Store,
    level_state::LevelState,
    progress_history::{CURRENT_BEGIN, CURRENT_END, PendingHistory, RESET_RANGES, RESET_STORE_PC},
    startup_events::{StartupCurrentReset, StartupEventKind, StartupJournal},
    startup_lifecycle::OwnerKey,
    startup_loader_prelude,
    startup_loading_service::{Session, SessionIdentity},
};
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native preconstructor history: {e}"))
}
/// Explicit incoming state from the preceding scene, between the reset epoch and Burrow loader.
/// These scalars are not native036 outputs; original provenance is recorded separately,
/// including earlier selection, visit, previous-loader, script/flag and UI-counter writers.
/// No byte100/101, actor payload, pointer or RAM bundle is accepted here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreBurrowInputs {
    /// Enclosing selected scene tuple844C0..C3: BSS low byte and3CA04/3CA74/3CA38 outputs.
    pub selected_scene: [u8; 4],
    /// Selected progress halfword844C4, previous3CA90 output.
    pub selected_progress: u16,
    /// Previous loader bytes844CE/CF, last17624/17628 outputs before this WAD (FFFF).
    pub previous_loader_pair: u16,
    /// Prior level1/7 visit84AA9, last17750 before this WAD (one).
    pub prior_visit: u8,
    /// Interaction byte0 from scriptCAD34/op175; declared original value1.
    pub byte_zero: u8,
    /// Global flag byte8, last16D64 atvsync14047; declared original value8.
    pub global_byte_8: u8,
    /// Global flag byte49, last16D64 atvsync6031; declared original value16.
    pub global_byte_49: u8,
    /// Prior-scene scalar8485C, last43F14 atvsync6031; declared original value0x1000.
    pub word_8485c: u32,
    /// Prior-scene UI elapsed counter, last2865C atvsync14047; declared value0xED9.
    pub previous_scene_ticks: u32,
    /// Earlier menu audio configuration844D6, reloaded signed by10328; explicit prior-scene input.
    pub sound_volume: u8,
    /// Earlier menu output selection844D8, reloaded signed by10328.
    pub sound_output_mode: u8,
}
/// Move-only authority issued by actual reset/prelude execution on a particular loading/current
/// pair. Public callers can inspect its ledger but cannot supply a replacement stream.
#[derive(Debug)]
pub struct History {
    session: SessionIdentity,
    level: OwnerKey,
    pending: PendingHistory,
    journal: StartupJournal,
    prepared: bool,
    retained_scene: bool,
    scene_reset_complete: bool,
    terminal: bool,
}
impl History {
    /// Fresh main/crt0 current owner, without a preceding scene or boundary inputs.
    /// The caller has cleared current and saved BSS through60B74.
    pub fn from_root<G>(session: &Session<G>, level: &LevelState) -> Result<Self, ActorError> {
        let memory = level
            .initial_memory()
            .ok_or_else(|| error("root current owner"))?;
        validate_root_memory(memory)?;
        let mut h = Self::new(session, level, 0);
        h.retained_scene = true;
        for address in (CURRENT_BEGIN..CURRENT_END).step_by(4) {
            let value = memory.read_current_u32(address).map_err(error)?;
            h.observe(Store {
                pc: 0x60B74,
                address,
                width: 4,
                value,
            })?;
        }
        Ok(h)
    }
    /// Execute the first38900(0x100,0) and observe its actual reset stores.
    pub fn reset_root_current<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || self.prepared
            || self.terminal
            || self.pending.reset_complete()
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid or repeated root reset"));
        }
        struct Root<'a, G> {
            h: &'a mut History,
            s: &'a mut Session<G>,
            l: &'a mut LevelState,
        }
        impl<G> crate::startup_main_menu::Owner for Root<'_, G> {
            fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
                self.h.read_retained(self.s, self.l, p, a, w)
            }
            fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
                if p == RESET_STORE_PC {
                    let range = RESET_RANGES
                        .iter()
                        .find(|r| (r.begin..r.end).contains(&a))
                        .ok_or_else(|| error("root reset range"))?;
                    if w != 1 || v != 0 {
                        return Err(error("root reset instruction"));
                    }
                    let memory = self
                        .l
                        .initial_memory_mut()
                        .ok_or_else(|| error("root reset owner"))?;
                    let before = memory.current_byte(a).map_err(error)?;
                    memory.write_current_u8(a, 0).map_err(error)?;
                    let store = Store {
                        pc: p,
                        address: a,
                        width: w,
                        value: v,
                    };
                    self.h.journal.record_current_reset(StartupCurrentReset {
                        epoch: self.h.pending.epoch(),
                        call_pc: range.call_pc,
                        before,
                        store,
                    });
                    self.h
                        .pending
                        .observe_completed_reset(range.call_pc, a, before)
                        .map_err(error)?;
                } else {
                    self.h.write_retained(
                        self.s,
                        self.l,
                        Store {
                            pc: p,
                            address: a,
                            width: w,
                            value: v,
                        },
                    )?;
                }
                Ok(())
            }
            fn call(&mut self, c: crate::startup_main_menu::Call) -> Result<u32, ActorError> {
                Err(error(format!("root reset call {c:?}")))
            }
        }
        crate::startup_main_menu::reset_current(
            &mut Root {
                h: self,
                s: session,
                l: level,
            },
            0x100,
        )
    }
    /// Start the next source-selected retained load after a state-specific caller completed10160.
    /// Current byte provenance remains continuous; no new reset or boundary input is inserted.
    pub fn next_menu_reload<G>(
        &mut self,
        session: &Session<G>,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || !self.prepared
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid next menu reload"));
        }
        self.pending.check_current_owner_bytes(level)?;
        self.prepared = false;
        self.scene_reset_complete = false;
        Ok(())
    }
    ///282D4..282FC copies saved storage into current without defining unknown saved lanes.
    /// The four source SW PCs repeat for each16-byte iteration. Later28318/28320 stores
    /// remain separate operations so their source order and failure prefix are observable.
    pub fn restore_saved_current<G>(
        &mut self,
        session: &Session<G>,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid saved/current restore owner"));
        }
        self.pending.check_current_owner_bytes(level)?;
        let memory = level
            .initial_memory_mut()
            .ok_or_else(|| error("missing restore current owner"))?;
        for index in 0..crate::level_state::INITIAL_GLOBAL_WORDS {
            let address = crate::level_state::INITIAL_CURRENT_ADDRESS + index as u32 * 4;
            let mut before = [None; 4];
            for (lane, byte) in before.iter_mut().enumerate() {
                *byte = memory.current_byte(address + lane as u32).map_err(error)?;
            }
            let (value, known) = memory.restore_saved_word(index).map_err(error)?;
            let store = Store {
                pc: 0x282E4 + (index as u32 % 4) * 4,
                address,
                width: 4,
                value,
            };
            self.pending
                .observe_saved_restore(store, known, before)
                .map_err(error)?;
            // The memory event carries the byte-valid source copy; a full known store is
            // also a conventional loader store in the compact startup journal.
            if known == 0xF {
                self.journal.record(StartupEventKind::LoaderGlobal(store));
            }
        }
        Ok(())
    }
    /// Source-selected outer reload access on the retained current/scalar owners, before17644.
    pub fn read_retained<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, ActorError> {
        if !self.retained_scene
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid retained reload access"));
        }
        crate::startup_scene_select::Owner::read(
            &mut Adapter {
                history: self,
                session,
                level,
                budget: 1,
            },
            pc,
            address,
            width,
        )
    }
    /// Complete one source-selected reload store, retaining current-byte writer provenance.
    pub fn write_retained<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        store: Store,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid retained reload store"));
        }
        startup_loader_prelude::Owner::write(
            &mut Adapter {
                history: self,
                session,
                level,
                budget: 1,
            },
            store.pc,
            store.address,
            store.width,
            store.value,
        )
    }
    pub(crate) fn from_retired_scene<G>(
        session: &Session<G>,
        level: &LevelState,
        pending: PendingHistory,
        journal: StartupJournal,
    ) -> Result<Self, ActorError> {
        pending.check_current_owner_bytes(level)?;
        Ok(Self {
            session: session.identity().clone(),
            level: level.owner_key(),
            pending,
            journal,
            prepared: false,
            retained_scene: true,
            scene_reset_complete: false,
            terminal: false,
        })
    }
    /// Execute only the actual275A4/17644 prelude on the retained scene's current owner.
    /// The prior native reset and every bit's writer provenance survive; no new-game gap is admitted.
    pub fn prepare_retained_scene<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
    ) -> Result<(), ActorError> {
        self.begin_retained_scene(session, level, budget)?;
        self.finish_retained_scene(session, level, arguments, budget)
    }
    /// Execute275A4 once, before the state-entry services and17644 prelude.
    pub fn begin_retained_scene<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        budget: usize,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || self.scene_reset_complete
            || self.prepared
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid retained-scene reset"));
        }
        let result = startup_loader_prelude::execute_scene_reset(&mut Adapter {
            history: self,
            session,
            level,
            budget,
        });
        self.scene_reset_complete = result.is_ok();
        self.terminal = result.is_err();
        result
    }
    /// Execute17644's scalar prelude after the actual intervening state-entry services.
    pub fn finish_retained_scene<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
    ) -> Result<(), ActorError> {
        if !self.retained_scene
            || !self.scene_reset_complete
            || self.prepared
            || self.terminal
            || !self.matches(session.identity(), &level.owner_key())
        {
            return Err(error("invalid retained-scene prelude"));
        }
        let result = startup_loader_prelude::execute_prelude(
            &mut Adapter {
                history: self,
                session,
                level,
                budget,
            },
            arguments,
            |_| {},
        );
        self.prepared = result.is_ok();
        self.terminal = result.is_err();
        result
    }
    /// Whether the prior-scene gap has its separately declared inputs, not invented native writes.
    pub fn has_preburrow_inputs(&self) -> bool {
        self.pending
            .actual_events()
            .iter()
            .filter(|e| matches!(e, crate::progress_history::ActualEvent::BoundaryInput(_)))
            .count()
            == 22
    }
    pub(crate) fn check_binding(
        &self,
        initial: &crate::initial_objects::InitialState,
        level: &LevelState,
    ) -> Result<(), ActorError> {
        if !self.prepared
            || self.terminal
            || !(self.retained_scene || self.has_preburrow_inputs())
            || !self.level.matches(&level.owner_key())
            || !initial.can_adopt_current_history()
        {
            return Err(error(
                "incomplete, foreign or already bound constructor history",
            ));
        }
        self.pending.check_current_owner_bytes(level)
    }
    /// Caller checked the private producing capability and current bytes before consuming it.
    pub(crate) fn bind(
        self,
        initial: &mut crate::initial_objects::InitialState,
        level: &LevelState,
    ) -> crate::startup_constructor_setup::HistoryTransfer {
        initial.adopt_current_history(self.level, self.journal);
        crate::startup_constructor_setup::HistoryTransfer::from_actual_preconstructor(
            initial,
            level,
            self.pending,
        )
    }
    /// Bind the actual owners before the first reset store. Epoch is an explicit caller identity.
    pub fn new<G>(session: &Session<G>, level: &LevelState, epoch: u64) -> Self {
        Self {
            session: session.identity().clone(),
            level: level.owner_key(),
            pending: PendingHistory::new(epoch),
            journal: StartupJournal::new(),
            prepared: false,
            retained_scene: false,
            scene_reset_complete: false,
            terminal: false,
        }
    }
    /// Completed history, including the prefix of a failed attempt.
    pub const fn pending(&self) -> &PendingHistory {
        &self.pending
    }
    /// Actual selected source stores, recorded at their mutation hooks.
    pub const fn journal(&self) -> &StartupJournal {
        &self.journal
    }
    /// Records a completed11668 result from the caller that still owns the outgoing scene.
    /// This diagnostic event does not write current memory or alter the allocator.
    pub fn record_transition_image(&mut self, report: crate::startup_transition_image::Report) {
        self.journal
            .record(StartupEventKind::TransitionImage(Box::new(report)));
    }
    /// True only after all fixed/reset/prelude operations completed.
    pub const fn is_prepared(&self) -> bool {
        self.prepared
    }
    /// A failed source prefix is terminal and cannot be retried.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    pub(crate) fn matches(&self, session: &SessionIdentity, level: &OwnerKey) -> bool {
        self.session.same(session) && self.level.matches(level)
    }
    pub(crate) fn observe_spsx_dma_tail(&mut self, tail: crate::sound_native_table::DmaTail) {
        self.journal.record(StartupEventKind::SpsxDmaTail(tail));
    }
    pub(crate) fn observe(&mut self, store: Store) -> Result<(), ActorError> {
        self.journal.record(StartupEventKind::LoaderGlobal(store));
        if (CURRENT_BEGIN..CURRENT_END).contains(&store.address) {
            self.pending
                .observe_completed_current(store, [None; 4])
                .map_err(error)?;
        }
        Ok(())
    }
    /// Execute the selected38900(-1,0) prefix, three actual1380byte clears, fixed389B0..389D8 and sparse81byte389EC reset,
    /// selected10424/10478 and275A4 caller stores and declared17644 prelude. The intervening prior-scene
    /// execution and other10328 SDK operations remain outside this subset.
    /// Finite budget stops before its next operation, retaining every prior byte and event.
    /// Foreign owners are rejected without poisoning this unused attempt or mutating either pair.
    pub fn prepare<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
    ) -> Result<(), ActorError> {
        self.prepare_inner(session, level, arguments, budget, None, false)
    }
    /// Execute the reset and then admit the separately declared prior-scene bytes before prelude.
    /// The gap is recorded as BoundaryInput events, never as alleged native source stores.
    pub fn prepare_with_inputs<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
        inputs: PreBurrowInputs,
    ) -> Result<(), ActorError> {
        if (
            inputs.selected_scene,
            inputs.selected_progress,
            inputs.previous_loader_pair,
            inputs.prior_visit,
            inputs.byte_zero,
            inputs.global_byte_8,
            inputs.global_byte_49,
            inputs.word_8485c,
            inputs.previous_scene_ticks,
            inputs.sound_volume,
            inputs.sound_output_mode,
        ) != ([0, 1, 2, 0], 1, 0xFFFF, 1, 1, 8, 16, 0x1000, 0xED9, 127, 1)
        {
            return Err(error(
                "inputs differ from declared historical startup fixture",
            ));
        }
        self.prepare_inner(session, level, arguments, budget, Some(inputs), false)
    }
    /// Extend the earlier native reset through its source358C8 call38334(1).
    /// The preceding7E110 byte remains an explicit engine input; spell/current outputs are produced.
    pub fn prepare_with_progress_reset<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
        inputs: PreBurrowInputs,
    ) -> Result<(), ActorError> {
        // Keep the existing declared boundary validation before any new reset effect.
        if (
            inputs.selected_scene,
            inputs.selected_progress,
            inputs.previous_loader_pair,
            inputs.prior_visit,
            inputs.byte_zero,
            inputs.global_byte_8,
            inputs.global_byte_49,
            inputs.word_8485c,
            inputs.previous_scene_ticks,
            inputs.sound_volume,
            inputs.sound_output_mode,
        ) != ([0, 1, 2, 0], 1, 0xFFFF, 1, 1, 8, 16, 0x1000, 0xED9, 127, 1)
        {
            return Err(error(
                "inputs differ from declared historical startup fixture",
            ));
        }
        self.prepare_inner(session, level, arguments, budget, Some(inputs), true)
    }
    fn prepare_inner<G>(
        &mut self,
        session: &mut Session<G>,
        level: &mut LevelState,
        arguments: [u32; 4],
        budget: usize,
        inputs: Option<PreBurrowInputs>,
        progress_reset: bool,
    ) -> Result<(), ActorError> {
        if !self.matches(session.identity(), &level.owner_key()) {
            return Err(error("foreign owners"));
        }
        if self.retained_scene {
            return Err(error(
                "retained scene cannot execute a new-game reset or admit historical fixture inputs",
            ));
        }
        if self.prepared || self.terminal {
            return Err(error("reset/prelude retry"));
        }
        session.update(|_| Ok(()))?;
        let result = (|| {
            let mut adapter = Adapter {
                history: self,
                session,
                level,
                budget,
            };
            if progress_reset {
                // Selected new-game caller prefix, before its38900 invocation at358AC.
                startup_loader_prelude::Owner::write(&mut adapter, 0x3587C, 0x80210, 1, 0)?;
                startup_loader_prelude::Owner::write(&mut adapter, 0x35884, 0x8020C, 1, 0)?;
            }
            for (pc, address, width, value) in [
                // Actual reset epoch6: a0=-1,a1=0,RA358B4. The a0==100 branch is not taken.
                (0x3891C, 0x84A88, 4, 0),
                (0x38934, 0x803F0, 2, u32::MAX),
                (0x38938, 0x84AFC, 2, u32::MAX),
                (0x38948, 0x84A80, 4, 0x8000),
                (0x3894C, 0x84A7C, 4, 0x8000),
                (0x38950, 0x844D4, 2, 0),
                (0x38954, 0x844DC, 1, 0),
                (0x3895C, 0x7E160, 4, 0),
            ] {
                startup_loader_prelude::Owner::write(&mut adapter, pc, address, width, value)?;
            }
            for range in RESET_RANGES {
                for address in range.begin..range.end {
                    adapter.step(RESET_STORE_PC)?;
                    let memory = adapter
                        .level
                        .initial_memory_mut()
                        .ok_or_else(|| error("missing current owner"))?;
                    let before = memory.current_byte(address).map_err(error)?;
                    memory.write_current_u8(address, 0).map_err(error)?;
                    adapter
                        .history
                        .journal
                        .record_current_reset(StartupCurrentReset {
                            epoch: adapter.history.pending.epoch(),
                            call_pc: range.call_pc,
                            before,
                            store: Store {
                                pc: RESET_STORE_PC,
                                address,
                                width: 1,
                                value: 0,
                            },
                        });
                    adapter
                        .history
                        .pending
                        .observe_completed_reset(range.call_pc, address, before)
                        .map_err(error)?;
                }
            }
            // Unconditional stores after the three clears. These produce the HUD counters
            // later consumed by2C7C8, without importing the old current-memory snapshot.
            for (pc, address, width, value) in [
                (0x389B0, 0x84860, 4, 0),
                (0x389B4, 0x84864, 4, 0),
                (0x389B8, 0x84868, 4, 0),
                (0x389BC, 0x8486C, 4, 0),
                (0x389C0, 0x84854, 4, 0),
                (0x389C4, 0x84850, 4, 0),
                (0x389C8, 0x84858, 4, 0),
                (0x389CC, 0x8485C, 4, 0),
                (0x389D0, 0x84A84, 2, 0),
                (0x389D4, 0x844D2, 1, 1),
                (0x389D8, 0x844D3, 1, 1),
            ] {
                startup_loader_prelude::Owner::write(&mut adapter, pc, address, width, value)?;
            }
            // 389DC..38A0C: nine rows, nine bytes each, row stride ten. The tenth lane
            // is untouched, including on a finite-budget failure in the inner loop.
            for row in 0..9 {
                for column in 0..9 {
                    startup_loader_prelude::Owner::write(
                        &mut adapter,
                        0x389EC,
                        0x84A98 + row * 10 + column,
                        1,
                        0,
                    )?;
                }
            }
            if progress_reset {
                crate::startup_scene_select::reset_progress(&mut adapter)?;
            }
            if let Some(inputs) = inputs {
                let memory = adapter
                    .level
                    .initial_memory_mut()
                    .ok_or_else(|| error("missing current owner"))?;
                memory
                    .write_current_u32(0x844C0, u32::from_le_bytes(inputs.selected_scene))
                    .map_err(error)?;
                memory
                    .write_current_u16(0x844C4, inputs.selected_progress)
                    .map_err(error)?;
                memory
                    .write_current_u16(0x844CE, inputs.previous_loader_pair)
                    .map_err(error)?;
                for (address, value) in [
                    (0x844D6, inputs.sound_volume),
                    (0x844D8, inputs.sound_output_mode),
                    (0x84AA9, inputs.prior_visit),
                    (0x844DD, inputs.byte_zero),
                    (0x84718, inputs.global_byte_8),
                    (0x84741, inputs.global_byte_49),
                ] {
                    memory.write_current_u8(address, value).map_err(error)?;
                }
                memory
                    .write_current_u32(0x8485C, inputs.word_8485c)
                    .map_err(error)?;
                memory
                    .write_current_u32(0x84A88, inputs.previous_scene_ticks)
                    .map_err(error)?;
                adapter
                    .history
                    .pending
                    .record_preburrow_inputs(adapter.level)?;
            }
            for s in crate::initial_loader_globals::PRELOADER_FRAME_STORES {
                startup_loader_prelude::Owner::write(
                    &mut adapter,
                    s.pc,
                    s.address,
                    s.width,
                    s.value,
                )?;
            }
            startup_loader_prelude::execute_scene_reset(&mut adapter)?;
            startup_loader_prelude::execute_prelude(&mut adapter, arguments, |_| {})
        })();
        self.prepared = result.is_ok();
        self.terminal = result.is_err();
        result
    }
}
struct Adapter<'a, G> {
    history: &'a mut History,
    session: &'a mut Session<G>,
    level: &'a mut LevelState,
    budget: usize,
}
impl<G> Adapter<'_, G> {
    fn step(&mut self, pc: u32) -> Result<(), ActorError> {
        if self.budget == 0 {
            return Err(error(format!("operation budget at{pc:X}")));
        }
        self.budget -= 1;
        Ok(())
    }
}
impl<G> startup_loader_prelude::Owner for Adapter<'_, G> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.step(pc)?;
        self.session
            .update(|p| p.globals.read(pc, address, 1))
            .map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.step(pc)?;
        self.session.update(|p| p.globals.read(pc, address, 4))
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.step(pc)?;
        if (CURRENT_BEGIN..CURRENT_END).contains(&address) {
            let m = self
                .level
                .initial_memory_mut()
                .ok_or_else(|| error("missing current owner"))?;
            match width {
                1 => m.write_current_u8(address, value as u8),
                2 => m.write_current_u16(address, value as u16),
                4 => m.write_current_u32(address, value),
                _ => return Err(error("current store width")),
            }
            .map_err(error)?;
        } else {
            self.session
                .update(|p| p.globals.write(pc, address, width, value))?;
        }
        self.history.observe(Store {
            pc,
            address,
            width,
            // The owner above stores only these lanes. Journal the completed memory value,
            // not the untruncated source register (e.g. SH/SB of -1 during scene reset).
            value: match width {
                1 => u32::from(value as u8),
                2 => u32::from(value as u16),
                _ => value,
            },
        })
    }
}

impl<G> crate::startup_scene_select::Owner for Adapter<'_, G> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.step(pc)?;
        if (CURRENT_BEGIN..CURRENT_END).contains(&address) {
            let m = self
                .level
                .initial_memory()
                .ok_or_else(|| error("missing current owner"))?;
            match width {
                1 => m.read_current_u8(address).map(u32::from),
                2 => m.read_current_u16(address).map(u32::from),
                4 => m.read_current_u32(address),
                _ => return Err(error("progress reset width")),
            }
            .map_err(error)
        } else {
            self.session.update(|p| p.globals.read(pc, address, width))
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        startup_loader_prelude::Owner::write(self, pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_scene_select::Call) -> Result<u32, ActorError> {
        Err(error(format!("unexpected progress reset call {call:?}")))
    }
}

fn validate_root_memory(memory: &crate::level_state::InitialMemory) -> Result<(), ActorError> {
    for address in CURRENT_BEGIN..CURRENT_END {
        if memory.read_current_u8(address).map_err(error)? != 0
            || memory
                .read_saved_u8(address + CURRENT_END - CURRENT_BEGIN)
                .map_err(error)?
                != 0
        {
            return Err(error("root current/saved is not cleared crt0 BSS"));
        }
    }
    Ok(())
}
#[cfg(test)]
mod root_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::level_state::InitialMemory;
    #[test]
    fn root_requires_written_crt0_bytes_in_both_current_and_saved() {
        assert!(validate_root_memory(&InitialMemory::unknown()).is_err());
        let mut m = InitialMemory::new([0; 416], [0; 416]);
        assert!(validate_root_memory(&m).is_ok());
        m.write_saved_u32(0x84B40, 1).unwrap();
        assert!(validate_root_memory(&m).is_err());
        m.write_saved_u32(0x84B40, 0).unwrap();
        m.write_current_u8(0x844C1, 1).unwrap();
        assert!(validate_root_memory(&m).is_err());
    }
}
