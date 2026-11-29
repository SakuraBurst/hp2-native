//! Loader fade and ordinary draw callbacks share scene globals, packets and the sound clock.
use super::*;
use crate::{effect_nodes::Store, startup_fade_state as source, startup_ui_owner::State};

/// Completed effects of the fade's scalar, packet and sound operations, in source order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeEvent {
    /// Actual scalar or packet store.
    Store(Store),
    /// Actual retained sound-context target/step store.
    Sound(crate::sound_context_init::ContextInitEvent),
}
impl InitialVm {
    /// Select a source fade from a live script or outer post call, on the retained sound owner.
    pub fn select_scene_fade(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        selector: u32,
        observe: &mut dyn FnMut(FadeEvent),
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = source::execute_select(
            &mut Adapter {
                vm: self,
                world,
                level,
                observe,
            },
            selector,
            |_| {},
        );
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
    /// Executes ordinary `2B4D4`, including `29768` and `62A9C`, on the same scene packet bytes.
    /// Frame clear and input mapping precede this call in `10720`; no frame is advanced here.
    pub fn execute_fade_draw(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        observe: &mut dyn FnMut(FadeEvent),
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = source::execute_draw(
            &mut Adapter {
                vm: self,
                world,
                level,
                observe,
            },
            |_| {},
        );
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
    /// Executes loader `275D0(selector)` with both original VSync calls and actual sound writes.
    /// The caller is responsible for invoking this at the loader's causal boundary, once.
    pub fn execute_loader_fade(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        selector: u32,
        observe: &mut dyn FnMut(FadeEvent),
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = source::execute_275d0(
            &mut Adapter {
                vm: self,
                world,
                level,
                observe,
            },
            selector,
            |_| {},
        );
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
    observe: &'a mut dyn FnMut(FadeEvent),
}
impl Adapter<'_> {
    fn state(&mut self) -> State<'_> {
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .write(pc, address, width, value, |s| {
            (self.observe)(FadeEvent::Store(s))
        })
    }
}
impl source::Owner for Adapter<'_> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.state().read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        match call {
            source::Call::Secondary2B7E8 => {
                crate::startup_duel_flash::execute_2b7e8(self)?;
                Ok(0)
            }
            source::Call::Draw29768 => {
                crate::startup_fade_draw::execute_29768(self)?;
                Ok(0) // The caller does not consume v0.
            }
            source::Call::VSync60EBC { .. } => self.vm.sound_vsync(self.world, 0),
            source::Call::Sound52520 { a0, a1 } => {
                self.vm
                    .set_sound_volume_ramp(self.world, [a0, a1], |event| {
                        (self.observe)(FadeEvent::Sound(event))
                    })?;
                Ok(0) // 520B0 establishes v0=0 on both context branches.
            }
            source::Call::Dynamic2B500 {
                target: 0x29EAC | 0x2A298,
            } => {
                let source::Call::Dynamic2B500 { target } = call else {
                    return Err(ActorError::Range("iris call".into()));
                };
                crate::startup_iris_fade::execute(self, target == 0x2A298)?;
                Ok(0) //2B4D4 discards this callback's v0.
            }
            source::Call::Dynamic2B500 {
                target: 0x2B2D0 | 0x2B338,
            } => {
                let source::Call::Dynamic2B500 { target } = call else {
                    return Err(ActorError::Range("striped fade call".into()));
                };
                crate::startup_striped_fade::execute(self, target == 0x2B338)?;
                Ok(0)
            }
            call => Err(ActorError::Unsupported {
                what: format!("native fade callee {call:?} at {:#x}", call.pc()),
                site: None,
            }),
        }
    }
}
impl crate::startup_iris_fade::Owner for Adapter<'_> {
    fn sine(&mut self, angle: u32) -> Result<i32, ActorError> {
        Ok(self.world.tables.sin(angle as i32))
    }
}

impl crate::startup_fade_draw::Owner for Adapter<'_> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.state().read(pc, address, 4)
    }
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        if (0x7D170..0x7D19C).contains(&address) {
            let bytes = self
                .world
                .exe
                .bytes_at(address, 4)
                .map_err(|e| ActorError::Range(e.to_string()))?;
            let word = u32::from_le_bytes(
                bytes
                    .try_into()
                    .map_err(|_| ActorError::Range("fade source table word".into()))?,
            );
            return Ok(word & mask);
        }
        self.state().read_masked_word(pc, address, mask)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_fade_draw::Call) -> Result<(), ActorError> {
        match call {
            crate::startup_fade_draw::Call::Call62A9C { args, .. } => {
                crate::startup_draw_mode::execute(self, args)
            }
        }
    }
}
impl crate::startup_draw_mode::Owner for Adapter<'_> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.state().read(pc, address, 1).map(|value| value as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.state().read(pc, address, 2).map(|value| value as u16)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
}
