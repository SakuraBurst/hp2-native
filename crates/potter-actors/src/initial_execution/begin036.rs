//! Original frame-entry order with the host-pad transport boundary.
use super::*;
use crate::startup_frame_begin as source;

/// Completed frame-entry effects, including its actual nested operations.
#[derive(Clone, Debug)]
pub enum FrameBeginEvent {
    /// Scalar or packet store on this World's actual storage.
    Store(crate::effect_nodes::Store),
    /// The native pad mapper's committed output (SDK pad transport is an input boundary).
    Mapper(crate::input::MapperOutput),
    /// Actual fade packet, state or sound effect.
    Fade(FadeEvent),
    /// Actual retained zone-resource effect.
    Zone(crate::sound_native_table::ZoneEvent),
}
impl InitialVm {
    /// Executes `10720` using the retained graphics, pad mapper, fade and sound zone owners.
    /// `buttons` is the active-low host pad input, as in the existing scene mapper. This does not
    /// port the original pad SDK initialization or advance the scene update/frame-end itself.
    pub fn execute_frame_begin(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        buttons: u16,
        zone_inputs: &SoundZoneInputs,
        observe: &mut dyn FnMut(FrameBeginEvent),
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_graphics_operation(world)?;
        self.text_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?
            .check_binding(world, &self.owner.key())?;
        self.effected = true;
        self.control.raw_buttons = buttons;
        let result = source::execute_10720(&mut Adapter {
            vm: self,
            world,
            level,
            buttons,
            zone_inputs,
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
    buttons: u16,
    zone_inputs: &'a SoundZoneInputs,
    observe: &'a mut dyn FnMut(FrameBeginEvent),
}
impl Adapter<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        crate::startup_ui_owner::State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .read(pc, address, width)
    }
    fn actuators(&mut self, capable: bool) -> Result<(), ActorError> {
        use source::Owner;
        let mut motors = [0, 0];
        let mut active = false;
        if self.read(0x133C8, 0x844DB, 1)? != 0 && capable {
            let mode = self.read(0x13400, 0x7DBB8, 4)?;
            if matches!(mode, 2 | 4)
                && (self.read(0x1341C, 0x7DBD0, 4)? == 0
                    || self.read(0x13430, 0x7F1C0, 1)? as u8 as i8 == 1)
                && self.read(0x13444, 0x7DB58, 4)? == 0
            {
                active = true;
                motors[0] = u32::from(self.read(0x1345C, 0x7DF90, 4)? != 0);
                motors[1] = self.read(0x13478, 0x7DF7C, 1)?;
            }
        }
        //13470/13480 or13484/13488: the SDK consumes these bytes. Host rumble is absent.
        self.write(
            if active { 0x13470 } else { 0x13484 },
            0x7DECE,
            1,
            motors[0],
        )?;
        self.write(
            if active { 0x13480 } else { 0x13488 },
            0x7DECF,
            1,
            motors[1],
        )
    }
}
impl source::Owner for Adapter<'_> {
    fn call(&mut self, call: source::Call) -> Result<(), ActorError> {
        match call {
            source::Call::Clear141B8 => {
                self.vm
                    .execute_frame_packets(self.world, FrameOperation::Clear, &mut |store| {
                        (self.observe)(FrameBeginEvent::Store(store))
                    })
            }
            source::Call::Input13208 { a0: 0 } => {
                let e = &self.world.engine;
                let recorded = e.words.read(0x134A8, 0x7DFB4, 4)? != 0;
                let mapper = if recorded {
                    let k = e.words.read(0x134C4, 0x7DF84, 4)?;
                    let count = e.words.read(0x134C8, 0x7DF9C, 4)?;
                    let row = if (k as i32) < (count as i32) {
                        let base = e
                            .words
                            .read(0x134DC, 0x7DF60, 4)?
                            .wrapping_add(k.wrapping_shl(3));
                        let mut row = [0; 8];
                        for (i, b) in row.iter_mut().enumerate() {
                            *b = e.words.read(0x134E8, base.wrapping_add(i as u32), 1)? as u8;
                        }
                        Some(row)
                    } else {
                        None
                    };
                    let (mapper, ticks) = crate::input::map_recorded_with_heading(
                        &self.world.tables,
                        self.buttons,
                        e.thresholds,
                        crate::input::MapperOutput {
                            camera_yaw: e.camera_angles[1],
                            ..e.mapper
                        },
                        row,
                        || {
                            if self.world.player == usize::MAX {
                                return Ok(None);
                            }
                            crate::props::object_word(self.world, self.world.player, 0x28)?
                                .int("recorded mapper player heading")
                                .map(Some)
                        },
                    )?;
                    if let Some(ticks) = ticks {
                        self.write(0x134F4, 0x7F1C8, 4, u32::from(ticks))?;
                        self.write(0x13564, 0x7DF84, 4, k.wrapping_add(1))?;
                        let remaining = self.world.engine.words.read(0x13558, 0x7DFA0, 4)?;
                        self.write(0x13568, 0x7DFA0, 4, remaining.wrapping_sub(1))?;
                    }
                    mapper
                } else {
                    crate::input::map_digital_with_heading(
                        &self.world.tables,
                        self.buttons,
                        crate::input::host_pad_kind(&e.words, self.vm.control.raw_axes)?,
                        e.thresholds,
                        e.camera_angles[1],
                        || {
                            if self.world.player == usize::MAX {
                                return Ok(None);
                            }
                            crate::props::object_word(self.world, self.world.player, 0x28)?
                                .int("digital mapper player heading")
                                .map(Some)
                        },
                        e.mapper.mode,
                    )?
                };
                if self.vm.control.raw_axes.is_some()
                    || self
                        .world
                        .engine
                        .words
                        .bytes(0x7DED8)
                        .get(1)
                        .copied()
                        .flatten()
                        .is_some_and(|v| v != 0)
                {
                    let capability = u32::from(self.vm.control.raw_axes.is_some());
                    self.write(
                        if capability != 0 { 0x133BC } else { 0x133C0 },
                        0x7DED9,
                        1,
                        capability,
                    )?;
                    self.actuators(capability != 0)?;
                }
                self.world.engine.mapper = mapper;
                (self.observe)(FrameBeginEvent::Mapper(mapper));
                Ok(())
            }
            source::Call::Input13208 { a0 } => Err(ActorError::Unsupported {
                what: format!("frame input selector {a0}"),
                site: None,
            }),
            source::Call::Fade2B4D4 => {
                self.vm
                    .execute_fade_draw(self.world, self.level, &mut |event| {
                        (self.observe)(FrameBeginEvent::Fade(event))
                    })
            }
            source::Call::Sound52658 => {
                self.vm
                    .update_sound_zone(self.world, self.zone_inputs, |event| {
                        (self.observe)(FrameBeginEvent::Zone(event))
                    })
            }
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        crate::startup_ui_owner::State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .write(pc, address, width, value, |store| {
            (self.observe)(FrameBeginEvent::Store(store))
        })
    }
}
impl InitialVm {
    pub(crate) fn poll_native_input(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        buttons: u16,
    ) -> Result<(), ActorError> {
        use source::Owner;
        self.control.raw_buttons = buttons;
        Adapter {
            vm: self,
            world,
            level,
            buttons,
            zone_inputs: &SoundZoneInputs {
                parameter_address: 0x807FFB00,
                budget: 128,
            },
            observe: &mut |_| {},
        }
        .call(source::Call::Input13208 { a0: 0 })
    }
}
