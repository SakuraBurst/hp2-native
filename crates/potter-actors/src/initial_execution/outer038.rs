//! Source10160 on the current World and its retained sound/kernel owners.
use super::*;
use crate::{startup_outer_reload as source, startup_ui_owner::State};
/// Completed outer leave prefix; this does not claim that10328/new-scene loading ran.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OuterLeaveEvent {
    /// Completed actual engine/current or SDK mode store.
    Store(crate::effect_nodes::Store),
    /// Completed actual sound context/table shutdown effect.
    Retire(crate::sound_native_table::RetireEvent),
    /// Source callee completed; the caller discards its return.
    Call(source::Call),
}
impl InitialVm {
    pub(crate) fn execute_outer_leave(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        observe: &mut dyn FnMut(OuterLeaveEvent),
    ) -> Result<(), ActorError> {
        self.check_runtime_owners(world)?;
        world.check_history_owner(Some(level))?;
        let result = source::leave_frame(&mut Adapter {
            vm: self,
            world,
            level,
            observe,
        });
        self.outer_left = result.is_ok();
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}
struct Adapter<'a> {
    vm: &'a mut InitialVm,
    world: &'a mut World,
    level: &'a mut LevelState,
    observe: &'a mut dyn FnMut(OuterLeaveEvent),
}
impl source::Owner for Adapter<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .read(pc, address, width)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .write(pc, address, width, value, |s| {
            (self.observe)(OuterLeaveEvent::Store(s))
        })
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        let value = if call.pc == 0x10188
            && call.target == 0x60C7C
            && call.arguments == source::Arguments::One(3)
        {
            self.vm
                .execute_sdk_mode(self.world, 3, |s| (self.observe)(OuterLeaveEvent::Store(s)))?
        } else {
            self.vm
                .sound_owner
                .as_mut()
                .ok_or_else(|| ActorError::Range("missing outer leave sound owner".into()))?
                .leave_scene_call(self.world, call, &mut |e| {
                    (self.observe)(OuterLeaveEvent::Retire(e))
                })?
        };
        (self.observe)(OuterLeaveEvent::Call(call));
        Ok(value)
    }
}

/// Actual survivors after completed10160. The application must execute10328 on these owners;
/// a storage handoff alone does not authorize constructing another World.
pub struct ReloadOwners {
    /// Same sound CPU/SPU allocator and retired context.
    pub table: crate::sound_native_table::LiveTable,
    /// Same machine, SDK, clock, kernel, medium and archive.
    pub services: crate::sound_native_startup::Services<fn(crate::sound_sdk_platform::Event)>,
    /// Same graphics, language, font and scalar bytes, attached later to loading callbacks.
    pub session:
        crate::startup_loading_service::Session<crate::startup_graphics_device::GraphicsDevice>,
    /// Current source resource owner; its next actual reset increments the resource epoch.
    pub resources: crate::initial_resource_owner::InitialResourceOwner,
    /// Existing reset/current provenance, without a second reset or pre-Burrow gap.
    pub history: crate::startup_preconstructor::History,
}
impl InitialVm {
    /// Retires scene-bound handles after the exact source leave prefix. Foreign/incomplete
    /// requests fail before taking any service or detaching the actual GPU callback.
    pub fn take_reload_owners(
        &mut self,
        initial: &mut crate::initial_objects::InitialState,
        world: &mut World,
        level: &mut LevelState,
    ) -> Result<ReloadOwners, ActorError> {
        self.check_runtime_owners(world)?;
        initial.check_installed_world(world)?;
        world.check_history_owner(Some(level))?;
        if !self.outer_left
            || self.control.failure.is_some()
            || !self
                .sound_owner
                .as_ref()
                .is_some_and(|s| s.table().is_retired())
        {
            return Err(ActorError::Range(
                "scene handoff before completed10160".into(),
            ));
        }
        world
            .progress_history
            .as_ref()
            .ok_or_else(|| ActorError::Range("missing retained history".into()))?
            .check_current_bytes(level)?;
        let (_, graphics) = self
            .graphics_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("missing retained graphics".into()))?;
        graphics.check_detachment()?;
        //10160 frees allocations without clearing them. Mode6's mapper and later retry
        //still read those addresses. Move actual live pool bytes, including partial validity,
        //back to retained physical storage before replacing the World. No guest store runs.
        let menu = world.engine.word(0x7DBB8)? == 6;
        let mut globals = crate::startup_loaded_scene::restore_for_loading(world, level)?;
        if menu {
            crate::startup_loaded_scene::retain_menu_pool_memory(world, &mut globals)?;
        }
        let sound = self
            .sound_owner
            .take()
            .ok_or_else(|| ActorError::Range("missing retained sound".into()))?;
        let (table, services) = match sound.into_retired_parts(world, &self.owner.key()) {
            Ok(parts) => parts,
            Err(rejected) => {
                let (sound, error) = *rejected;
                self.sound_owner = Some(sound);
                self.control.failure = Some(error.clone());
                return Err(error);
            }
        };
        let (_, graphics) = self
            .graphics_owner
            .take()
            .ok_or_else(|| ActorError::Range("missing graphics transfer".into()))?;
        let graphics = graphics.into_loading()?;
        let mut text = self
            .text_owner
            .take()
            .ok_or_else(|| ActorError::Range("missing text transfer".into()))?;
        text.return_to_loading(world, &self.owner.key())?;
        let (_, language) = self
            .language_owner
            .take()
            .ok_or_else(|| ActorError::Range("missing language transfer".into()))?;
        let session =
            crate::startup_loading_service::Session::new(crate::startup_loading_service::Parts {
                globals,
                text: text.into(),
                language,
                graphics,
                stores: Vec::new(),
            });
        let pending = world
            .progress_history
            .take()
            .ok_or_else(|| ActorError::Range("missing history transfer".into()))?
            .into_pending_for_scene()?;
        let history = crate::startup_preconstructor::History::from_retired_scene(
            &session,
            level,
            pending,
            initial.take_startup_journal(),
        )?;
        let resources = self
            .resource_owner
            .take()
            .ok_or_else(|| ActorError::Range("missing resource transfer".into()))?;
        self.outer_left = false;
        // The old VM cannot execute without its moved owners. Old driver is already terminal.
        Ok(ReloadOwners {
            table,
            services,
            session,
            history,
            resources,
        })
    }
}
