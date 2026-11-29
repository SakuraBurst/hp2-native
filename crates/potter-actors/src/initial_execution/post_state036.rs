//! Post-state source calls on the retained scene and sound owners.
use super::*;
use crate::{effect_nodes::Store, startup_post_state as source, startup_ui_owner::State};

/// Completed effects of the post-state caller, including nested sound operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PostStateEvent {
    /// Completed scalar source store.
    Store(Store),
    /// Actual sound service event, in caller order.
    Sound(crate::sound_native_table::TickEvent),
}

impl InitialVm {
    /// Executes original `52520` on the sound context bound to this VM and World.
    /// It writes the target and signed step only; actual progression remains on the sound clock.
    pub fn set_sound_volume_ramp(
        &mut self,
        world: &World,
        arguments: [u32; 2],
        observe: impl FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<(), ActorError> {
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .set_volume_ramp(world, arguments, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
    /// Executes `26568` on this VM's bound World and the actual current/progress storage.
    /// Transition callees without an implementation fail at their typed call boundary; their
    /// preceding stores remain committed. A foreign World is rejected before source effects.
    pub fn execute_post_state(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        sound_limits: crate::sound_native_tick::Limits,
        observe: &mut dyn FnMut(PostStateEvent),
    ) -> Result<u32, ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        self.effected = true;
        let result = source::execute(&mut Adapter {
            vm: self,
            world,
            level,
            sound_limits,
            observe,
        });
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
    sound_limits: crate::sound_native_tick::Limits,
    observe: &'a mut dyn FnMut(PostStateEvent),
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
}
impl source::Engine for Adapter<'_> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.state().read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.state().read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.state().read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let mut state = State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        };
        state.write(pc, address, width, value, |s| {
            (self.observe)(PostStateEvent::Store(s))
        })
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        match call {
            source::Call::Source2B534 { a0, .. } => {
                self.vm
                    .select_scene_fade(self.world, self.level, a0, &mut |event| {
                        if let FadeEvent::Store(store) = event {
                            (self.observe)(PostStateEvent::Store(store));
                        }
                    })?;
                Ok(0)
            }
            source::Call::Source17598 { a0, a1 } => source::capture_17598(self, a0, a1).map(|_| 0),
            source::Call::Source34EC4 => {
                crate::startup_memory_menu::initialize(&mut CardInit(self)).map(|_| 1)
            }
            source::Call::Source52488 => {
                let key = self.vm.owner.key();
                self.vm
                    .sound_owner
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("post card sound owner".into()))?
                    .ui_pause_drivers((&self.world.lifecycle, &key), true, &mut |e| {
                        if let crate::startup_native_sound::Event::Group(s) = e {
                            (self.observe)(PostStateEvent::Sound(
                                crate::sound_native_table::TickEvent::Payload(s),
                            ));
                        }
                    })
            }
            source::Call::Source34930 => self.save_image().map(|_| 0),
            source::Call::Source299A8 => self.read32(0x299A8, 0x7D148),
            source::Call::Source2B7B0 => {
                self.write(0x2B7B4, 0x7DB5C, 4, 0)?;
                // This leaf leaves v0 unchanged; 26694 established one before this call.
                Ok(1)
            }
            source::Call::Source52684 => {
                self.vm.tick_sound(self.world, self.sound_limits, |e| {
                    (self.observe)(PostStateEvent::Sound(e))
                })?;
                Ok(0) // The caller discards this return, after actual sound effects.
            }
        }
    }
}

struct CardInit<'a, 'b>(&'a mut Adapter<'b>);
impl crate::startup_main_menu::Owner for CardInit<'_, '_> {
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if (0x7CE4C..0x7CE52).contains(&a) {
            return self
                .0
                .world
                .exe
                .bytes_at(a, 1)
                .map_err(|e| ActorError::Range(e.to_string()))
                .and_then(|b| {
                    b.first()
                        .copied()
                        .map(u32::from)
                        .ok_or_else(|| ActorError::Range("24D84 table byte".into()))
                });
        }
        self.0.state().read(p, a, w)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        source::Engine::write(self.0, p, a, w, v)
    }
    fn call(&mut self, c: crate::startup_main_menu::Call) -> Result<u32, ActorError> {
        if let crate::startup_main_menu::Call::CardSync(mode) = c {
            let mut stores = Vec::new();
            let r = self
                .0
                .vm
                .sound_owner
                .as_mut()
                .ok_or_else(|| ActorError::Range("card init sound".into()))?
                .card_sync(mode, &mut stores);
            for s in stores {
                source::Engine::write(self.0, s.pc, s.address, s.width, s.value)?;
            }
            return r;
        }
        crate::unsupported(format!("in-game card init {c:?}"))
    }
}

impl Adapter<'_> {
    fn save_image(&mut self) -> Result<(), ActorError> {
        use crate::startup_gpu_upload::Rectangle;
        use crate::startup_graphics_device::{ImageSource, Operation};
        for (pc, a, v) in [
            (0x275AC, 0x7F728, 255),
            (0x275B4, 0x7F724, 0),
            (0x275BC, 0x7E374, 0),
            (0x275C4, 0x7E480, 0),
        ] {
            source::Engine::write(self, pc, a, 1, v)?;
        }
        if self.world.exe.c_string_at(0x7D670)? != "FE5_SAVE.IMG" {
            return crate::unsupported("34930 image name");
        }
        let events = std::cell::RefCell::new(&mut self.observe);
        let bytes = self
            .vm
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("34930 sound owner".into()))?
            .read_card_image(
                self.world,
                self.sound_limits,
                &mut |e| (events.borrow_mut())(PostStateEvent::Sound(e)),
                &mut |s| (events.borrow_mut())(PostStateEvent::Store(s)),
            )?;
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return crate::unsupported("34930 odd image bytes");
        }
        let mut words = pairs
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        for (i, c) in words.iter_mut().take(256).enumerate() {
            if *c == 0x8000 {
                *c = 0;
                source::Engine::write(self, 0x349A8, 0x80FC0 + i as u32 * 2, 2, 0)?;
            }
        }
        let known = vec![true; words.len()];
        let image = ImageSource::new(0x80FC0, &words, &known)?;
        self.vm
            .execute_graphics_image(self.world, Operation::DrawSync(0), image)?;
        for (offset, rectangle) in [
            (0x200, [0x3D0, 0x19F, 0x30, 0x60]),
            (0, [0x300, 0x1FF, 0x100, 1]),
        ] {
            let start = (offset / 2) as usize;
            let image = ImageSource::new(
                0x80FC0 + offset,
                words
                    .get(start..)
                    .ok_or_else(|| ActorError::Range("34930 image span".into()))?,
                known
                    .get(start..)
                    .ok_or_else(|| ActorError::Range("34930 image validity".into()))?,
            )?;
            self.vm
                .execute_graphics_image(self.world, Operation::DrawSync(0), image)?;
            self.vm.execute_graphics_image(
                self.world,
                Operation::LoadImage {
                    rectangle: Rectangle::Local(rectangle),
                    pixels: 0x80FC0 + offset,
                },
                image,
            )?;
            self.vm
                .execute_graphics_image(self.world, Operation::DrawSync(0), image)?;
        }
        Ok(())
    }
}
impl InitialVm {
    pub(super) fn execute_memory_chest(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        use source::Engine;
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        let mut adapter = Adapter {
            vm: self,
            world,
            level,
            sound_limits: crate::sound_native_tick::Limits {
                nodes: 64,
                callbacks_per_node: 64,
                dispatch: 1024,
            },
            observe: &mut |event| match event {
                PostStateEvent::Store(store) => observer.store(actor, site, store),
                PostStateEvent::Sound(crate::sound_native_table::TickEvent::Payload(store)) => {
                    observer.startup_sound(site, crate::startup_native_sound::Event::Group(store))
                }
                PostStateEvent::Sound(_) => {}
            },
        };
        let mut quidditch = false;
        if adapter.read32(0x24D98, 0x844C0)? & 0xFFFF00 == 0x030100 {
            let map = adapter.read16(0x24DB4, 0x844C4)?;
            for i in 0..6u32 {
                if crate::startup_main_menu::Owner::read(
                    &mut CardInit(&mut adapter),
                    0x24DBC,
                    0x7CE4C + i,
                    1,
                )? == u32::from(map)
                {
                    quidditch = true;
                    break;
                }
            }
        }
        if quidditch {
            let index = adapter.read8(0x47A54, 0x8022C)?;
            adapter.write(0x47A60, 0x84A91 + u32::from(index), 1, 3)?;
            if adapter.read8(0x47A68, 0x8022C)? < 5 {
                let index = adapter.read8(0x47A80, 0x8022C)?;
                adapter.write(0x47A8C, 0x84A92 + u32::from(index), 1, 1)?;
            }
            crate::startup_scene_select::reconcile(&mut CardInit(&mut adapter))?;
        }
        adapter.write(0x47AA0, 0x7DBA0, 4, 0)?;
        adapter.write(0x47AA8, 0x7DBD0, 4, 2)?;
        adapter.call(source::Call::Source52488)?;
        adapter.call(source::Call::Source52684)?;
        adapter.call(source::Call::Source34930)?;
        adapter.call(source::Call::Source34EC4)?;
        Ok(())
    }
}
impl crate::startup_scene_select::Owner for CardInit<'_, '_> {
    fn read(&mut self, pc: u32, a: u32, width: u8) -> Result<u32, ActorError> {
        crate::startup_main_menu::Owner::read(self, pc, a, width)
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        crate::startup_main_menu::Owner::write(self, pc, a, width, value)
    }
    fn call(&mut self, c: crate::startup_scene_select::Call) -> Result<u32, ActorError> {
        crate::unsupported(format!("47A34 reconcile service {c:?}"))
    }
}
