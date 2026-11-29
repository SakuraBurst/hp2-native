//! Shared VM/global adapter for the bounded callback-exit component.
//!
//! [`InitialCallbackGlobals`] owns the explicit input at `0x7E000` and the four reached outputs.
//! [`WorldCallbackExitOwner`] operates directly on the ordinary actor stack and object fields. It
//! does not create a mutable stack/global mirror. Adapter failures retain only the successfully
//! completed store prefix and prevent a success event from being emitted.

use crate::actor_bootstrap::ObjectId;
use crate::effect_nodes::Store;
use crate::initial_callback_exit::{CallbackExitOwner, CallbackStore, GlobalStoreSlot};
use crate::value::Value;
use crate::world::World;
use crate::{ActorError, Site, vm};

/// Typed global inputs/outputs of reached `0x1FA` calls, outside `LevelState::InitialMemory`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InitialCallbackGlobals {
    word_7e000: Option<u32>,
    outputs: [Option<u32>; 4],
}

impl InitialCallbackGlobals {
    /// Creates an owner with no inferred reaching input or prior output history.
    pub const fn new() -> Self {
        Self {
            word_7e000: None,
            outputs: [None; 4],
        }
    }

    /// Explicit reaching input; `None` remains a typed dependency rather than a zero default.
    pub const fn word_7e000(&self) -> Option<u32> {
        self.word_7e000
    }

    /// Supplies the explicit reaching input for a component run.
    pub fn set_word_7e000(&mut self, value: Option<u32>) {
        self.word_7e000 = value;
    }

    /// One output written by a reached `0x1FA` arm, or its unknown prior state.
    pub fn output(&self, slot: GlobalStoreSlot) -> Option<u32> {
        self.outputs.get(slot.index()).copied().flatten()
    }

    /// All four output slots in source address order.
    pub const fn outputs(&self) -> &[Option<u32>; 4] {
        &self.outputs
    }

    fn store_output(&mut self, slot: GlobalStoreSlot, value: u32) {
        if let Some(output) = self.outputs.get_mut(slot.index()) {
            *output = Some(value);
        }
    }
}

/// Direct adapter over one ordinary World actor and the unique callback-global owner.
pub struct WorldCallbackExitOwner<'a> {
    world: &'a mut World,
    actor: usize,
    globals: Option<&'a mut InitialCallbackGlobals>,
    observer: Option<&'a mut dyn vm::Observer>,
    script: Option<Site>,
    object_address: u32,
    frame: u32,
    heap_base: u32,
    error: Option<ActorError>,
    completed_stores: usize,
}

impl<'a> WorldCallbackExitOwner<'a> {
    /// Validates actor/object identity and writable inline scalar fields before any opcode effect.
    ///
    /// The component's object stores are infallible once this adapter exists. Frame-backed,
    /// truncated, or typed-pointer destinations are therefore rejected here, before an SP write.
    pub fn new(
        world: &'a mut World,
        actor: usize,
        globals: &'a mut InitialCallbackGlobals,
        expected_object: ObjectId,
    ) -> Result<Self, ActorError> {
        Self::new_inner(world, actor, Some(globals), None, expected_object, None)
    }

    /// Uses the existing engine-word map and reports completed stores to the ordinary VM observer.
    pub fn new_engine_observed(
        world: &'a mut World,
        actor: usize,
        expected_object: ObjectId,
        observer: &'a mut dyn vm::Observer,
        script: Site,
    ) -> Result<Self, ActorError> {
        Self::new_inner(
            world,
            actor,
            None,
            Some(observer),
            expected_object,
            Some(script),
        )
    }

    fn new_inner(
        world: &'a mut World,
        actor: usize,
        globals: Option<&'a mut InitialCallbackGlobals>,
        observer: Option<&'a mut dyn vm::Observer>,
        expected_object: ObjectId,
        script: Option<Site>,
    ) -> Result<Self, ActorError> {
        let actual = world.actor(actor)?.object;
        if script.is_some_and(|script| script.actor != actor) {
            return Err(ActorError::Range(
                "callback script actor differs from the World actor".into(),
            ));
        }
        if actual != expected_object.0 {
            return Err(ActorError::Range(format!(
                "callback object identity {actual:#x} differs from constructed {:#x}",
                expected_object.0
            )));
        }
        let object = &world.actor(actor)?.obj;
        if object.frame_blocks().is_some() {
            return Err(ActorError::Kind(
                "callback object requires an inline scalar record".into(),
            ));
        }
        object.u32(0x9C)?;
        // 8A overwrites only +AC/+AD. The adjacent +AE/+AF bytes are not read; an
        // unknown +AF must not block a valid halfword store. Reject typed destinations before
        // opcode effects without treating this shape check as a guest read.
        object.check_inline_halfword_store(0xAC)?;
        let object_address = world
            .guest
            .objects
            .get(actual)
            .copied()
            .filter(|address| *address != 0)
            .ok_or_else(|| {
                ActorError::Range(format!("callback object {actual} has no guest address"))
            })?;
        let frame = world.actor(actor)?.frame;
        let heap_base = world.guest.heap_base;
        Ok(Self {
            world,
            actor,
            globals,
            observer,
            script,
            object_address,
            frame,
            heap_base,
            error: None,
            completed_stores: 0,
        })
    }

    /// First adapter failure and number of component stores actually completed before it.
    pub fn into_result(self) -> (Option<ActorError>, usize) {
        (self.error, self.completed_stores)
    }

    fn fail(&mut self, error: ActorError) {
        if self.error.is_none() {
            self.error = Some(error);
        }
    }
}

impl CallbackExitOwner for WorldCallbackExitOwner<'_> {
    fn object_address(&self) -> u32 {
        self.object_address
    }

    fn operand_sp(&self) -> u32 {
        let sp = self.world.actor(self.actor).map_or(0, |actor| actor.sp);
        self.heap_base
            .wrapping_add(self.frame.wrapping_add(sp.wrapping_mul(4)))
    }

    fn operand_len(&self) -> usize {
        self.world.actor(self.actor).map_or(0, |actor| {
            usize::try_from(actor.sp).map_or(0, |value| value)
        })
    }

    fn store_operand_sp(&mut self, value: u32) {
        let expected = self.operand_sp().wrapping_sub(4);
        if value != expected {
            self.fail(ActorError::Range(format!(
                "callback SP store {value:#010x} does not match wrapping old SP-4 {expected:#010x}"
            )));
            return;
        }
        match self.world.actor_mut(self.actor) {
            Ok(actor) => {
                let Some(new_sp) = actor.sp.checked_sub(1) else {
                    self.fail(ActorError::Range("value stack underflow".into()));
                    return;
                };
                if let Err(error) = actor.set_stack_pointer(new_sp) {
                    self.fail(error);
                    return;
                }
                self.completed_stores = self.completed_stores.saturating_add(1);
            }
            Err(error) => self.fail(error),
        }
    }

    fn take_popped_operand(&mut self) -> Option<u32> {
        if self.error.is_some() {
            return None;
        }
        let sp = self.world.actor(self.actor).ok()?.sp;
        match self.world.local(self.actor, sp as i32) {
            Ok(Value::Int(value)) => Some(value as u32),
            Ok(Value::Ptr(pointer)) => {
                self.fail(ActorError::Kind(format!(
                    "callback operand is pointer {pointer:?}, not a scalar word"
                )));
                None
            }
            Err(error) => {
                self.fail(error);
                None
            }
        }
    }

    fn global_7e000(&self) -> Option<u32> {
        match &self.globals {
            Some(globals) => globals.word_7e000(),
            None => self.world.engine.words.get(&0x0007_E000),
        }
    }

    fn store_1fa_output(&mut self, slot: GlobalStoreSlot, value: u32) {
        if let Some(globals) = &mut self.globals {
            if matches!(slot, GlobalStoreSlot::Table { .. }) {
                self.fail(ActorError::Unsupported {
                    what: format!(
                        "0x1FA table arm {:#x} has no four-slot component owner",
                        slot.selector()
                    ),
                    site: None,
                });
                return;
            }
            globals.store_output(slot, value);
        } else {
            self.world.engine.words.insert(slot.address(), value);
        }
        self.completed_stores = self.completed_stores.saturating_add(1);
    }

    fn op_1fa_table_arm(&self, selector: u32) -> Option<GlobalStoreSlot> {
        if self.globals.is_some() {
            return None;
        }
        let word = |address: u32| {
            self.world
                .exe
                .bytes_at(address, 4)
                .ok()
                .and_then(|b| b.try_into().ok())
                .map(u32::from_le_bytes)
        };
        let target_pc = word(0x0007_AEDC_u32.checked_add(selector.checked_mul(4)?)?)?;
        let store = word(target_pc)?;
        let jump = word(target_pc.checked_add(4)?)?;
        // SW a1(5), imm(gp=28): opcode 0x2B; J 0x307D8 back to the common epilogue.
        if store >> 16 != 0xAF85 || jump != 0x0800_0000 | (0x0003_07D8 >> 2) {
            return None;
        }
        let address = 0x0007_C918u32.wrapping_add(store as u16 as i16 as i32 as u32);
        Some(GlobalStoreSlot::Table {
            selector,
            target_pc,
            address,
        })
    }

    fn flags_9c(&self) -> Option<u32> {
        self.world
            .actor(self.actor)
            .and_then(|actor| actor.obj.u32(0x9C))
            .ok()
    }

    fn store_flags_9c(&mut self, value: u32) {
        let result = self
            .world
            .actor_mut(self.actor)
            .and_then(|actor| actor.obj.set_u32(0x9C, value));
        match result {
            Ok(()) => self.completed_stores = self.completed_stores.saturating_add(1),
            Err(error) => self.fail(error),
        }
    }

    fn store_halfword_ac(&mut self, value: u16) {
        let result = self
            .world
            .actor_mut(self.actor)
            .and_then(|actor| actor.obj.set_u16(0xAC, value));
        match result {
            Ok(()) => self.completed_stores = self.completed_stores.saturating_add(1),
            Err(error) => self.fail(error),
        }
    }

    fn observe_store(&mut self, store: CallbackStore) {
        if self.error.is_some() {
            return;
        }
        let (Some(observer), Some(script)) = (&mut self.observer, self.script) else {
            return;
        };
        observer.store(
            self.actor,
            script,
            Store {
                pc: store.pc,
                address: store.address,
                width: store.width,
                value: store.value,
            },
        );
    }
}
