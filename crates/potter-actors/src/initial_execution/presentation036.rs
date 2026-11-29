//! Scene graphics retain the loader's GPU and borrow the sound machine's actual timer/IRQ owner.
use super::*;
use crate::startup_graphics_device::{GraphicsDevice, Operation};

impl InitialVm {
    /// Moves the retained loading GPU into this VM before execution, bound to the actual World.
    /// This operation neither resets VRAM nor replaces any scene scalar or packet storage.
    pub fn install_graphics_owner(
        &mut self,
        world: &World,
        graphics: GraphicsDevice,
    ) -> Result<(), ActorError> {
        if self.effected || self.graphics_owner.is_some() || self.control.failure.is_some() {
            return Err(ActorError::Range(
                "graphics owner must be installed once before initial execution".into(),
            ));
        }
        self.graphics_owner = Some((
            world.lifecycle.key(),
            crate::startup_graphics_device::runtime::Retained::new(graphics),
        ));
        Ok(())
    }

    /// Read-only retained GPU and completed source events; inspection never advances drawing.
    pub fn graphics_owner(&self) -> Option<std::cell::Ref<'_, GraphicsDevice>> {
        self.graphics_owner
            .as_ref()
            .and_then(|(_, graphics)| graphics.inspect())
    }

    /// Borrows the actual scene GPU only after validating World, text, language, sound and
    /// scalar/packet ownership. This read-only boundary executes no simulation or graphics calls.
    pub fn graphics_for_world(
        &self,
        world: &World,
    ) -> Result<std::cell::Ref<'_, GraphicsDevice>, ActorError> {
        self.check_runtime_owners(world)?;
        self.graphics_owner()
            .ok_or_else(|| ActorError::Range("scene graphics already borrowed".into()))
    }

    /// Attaches the retained scene GPU to actual DMA2 callbacks after loading has been disabled.
    /// Shares the actual sparse scalar/packet owner with its exact byte validity. This does not
    /// copy the queue, ordering tables or packet buffers, nor reset the retained GPU.
    pub fn attach_graphics_callbacks(&mut self, world: &mut World) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        if self.effected {
            return Err(ActorError::Range(
                "graphics callback handoff after VM execution".into(),
            ));
        }
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native graphics owner missing".into()))?;
        graphics.check_attachment()?;
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?;
        sound.check_graphics_service_install(world, &self.owner.key())?;
        // No callbacks run during registration. Both owners were validated before sharing storage.
        sound.install_graphics_service(world, graphics.callback())?;
        graphics.attach(&mut world.engine.words)
    }

    pub(super) fn check_graphics_operation(&self, world: &World) -> Result<(), ActorError> {
        let (key, graphics) = self
            .graphics_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native graphics owner missing".into()))?;
        if !key.matches(&world.lifecycle.key()) {
            return Err(ActorError::Range(
                "native graphics owner belongs to another World".into(),
            ));
        }
        graphics.check_memory(&world.engine.words)?;
        self.check_sound_operation(world)
    }

    /// Executes a source graphics call on this World's actual scalars and the retained machine.
    /// An operation failure is terminal; foreign-owner rejection happens before any effects.
    pub fn execute_graphics(
        &mut self,
        world: &mut World,
        operation: Operation,
    ) -> Result<Option<u32>, ActorError> {
        self.check_graphics_operation(world)?;
        let key = self.owner.key();
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?;
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native graphics owner missing".into()))?;
        let result = sound.with_graphics_clock(&world.lifecycle, &key, |clock| {
            graphics
                .borrow_mut()?
                .execute(&mut world.engine.words, clock, operation)
        });
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Imports the deterministic CPU picture for the explicit book transition (ADR0040).
    /// Ownership checks precede the sole VRAM mutation; no game state or clock is changed.
    pub fn import_transition_frame(
        &mut self,
        world: &World,
        rectangle: hp2_psx_gpu_subset::Rect,
        pixels: &[u16],
    ) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native graphics owner missing".into()))?;
        graphics
            .borrow_mut()?
            .import_transition_frame(rectangle, pixels)
    }

    /// Transfers completed alternate-loading pictures to the host presentation queue.
    /// Only diagnostic readbacks move; the retained VRAM and all clock state stay in place.
    pub fn take_loading_pictures(
        &mut self,
        world: &World,
    ) -> Result<Vec<(Vec<u16>, u32)>, ActorError> {
        self.check_graphics_operation(world)?;
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("loading graphics owner".into()))?;
        Ok(graphics.borrow_mut()?.take_loading_pictures())
    }
    pub(super) fn execute_graphics_image(
        &mut self,
        world: &mut World,
        operation: Operation,
        image: crate::startup_graphics_device::ImageSource<'_>,
    ) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        let key = self.owner.key();
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("storybook sound owner".into()))?;
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("storybook graphics owner".into()))?;
        sound.with_graphics_clock(&world.lifecycle, &key, |clock| {
            graphics
                .borrow_mut()?
                .execute_with_image(&mut world.engine.words, clock, operation, image)
                .map(|_| ())
        })
    }
    /// Runs physical `5B354` on the retained text/GPU/machine and this World's image pointer.
    /// Cache dirty/used bits clear only after actual sync/upload/sync completes on that GPU.
    pub fn finish_physical_text_frame(&mut self, world: &mut World) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        let key = self.owner.key();
        let text = self
            .text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?;
        text.check_binding(world, &key)?;
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?;
        let (_, graphics) = self
            .graphics_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native graphics owner missing".into()))?;
        let result = sound.with_graphics_clock(&world.lifecycle, &key, |clock| {
            graphics.borrow_mut()?.finish_bound_font(
                &mut world.engine.words,
                text,
                clock,
                (&world.lifecycle, &key),
            )
        });
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}

/// Original frame-packet entry selected by the scene caller; no frame count is inferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameOperation {
    /// `141B8`: toggle and clear the next ordering table and select its packet cursor.
    Clear,
    /// `11474`: actual VSync, display selection, optional clear, then head insertion.
    Present,
    /// `1429C`: finish the retained font and submit the selected ordering table.
    Submit,
}
impl InitialVm {
    /// Executes a complete frame-packet helper on the retained scene owners.
    /// Ordinary VSync goes through the same native sound machine; no callback is fabricated.
    pub fn execute_frame_packets(
        &mut self,
        world: &mut World,
        operation: FrameOperation,
        observe: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<(), ActorError> {
        self.check_graphics_operation(world)?;
        self.text_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?
            .check_binding(world, &self.owner.key())?;
        let mut adapter = FrameAdapter {
            vm: self,
            world,
            observe,
        };
        let result = match operation {
            FrameOperation::Clear => crate::startup_frame_packets::execute_141b8(&mut adapter),
            FrameOperation::Present => crate::startup_frame_packets::execute_11474(&mut adapter),
            FrameOperation::Submit => crate::startup_frame_packets::execute_1429c(&mut adapter),
        };
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}
struct FrameAdapter<'a> {
    vm: &'a mut InitialVm,
    world: &'a mut World,
    observe: &'a mut dyn FnMut(crate::effect_nodes::Store),
}

/// Completed scalar or sound effects in their actual frame-end interleaving.
#[derive(Debug)]
pub enum FrameEndEvent {
    /// Actual frame/SDK scalar store; the counter stays on its machine owner.
    Store(crate::effect_nodes::Store),
    /// Original `52684` logical sound effects.
    Sound(crate::sound_native_table::TickEvent),
}

impl InitialVm {
    /// Executes source `60C7C` on the retained machine port state for this World.
    pub fn execute_sdk_mode(
        &mut self,
        world: &World,
        mode: u32,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        self.check_sound_operation(world)?;
        let result = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?
            .sdk_mode(world, mode, observe);
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Performs the source main-loop entry `100C4..100D8` after scene initialization.
    /// Reads the retained machine clock before storing the initial backlog and previous counter.
    /// The caller invokes this once at the corresponding state transition, never per frame.
    pub fn enter_main_loop(
        &mut self,
        world: &mut World,
        observe: &mut dyn FnMut(FrameEndEvent),
    ) -> Result<u32, ActorError> {
        self.check_graphics_operation(world)?;
        self.check_sound_operation(world)?;
        let result = crate::startup_frame_end::enter_main_loop(&mut FrameEndAdapter {
            vm: self,
            world,
            sound_limits: crate::sound_native_tick::Limits {
                nodes: 0,
                callbacks_per_node: 0,
                dispatch: 0,
            },
            observe,
        });
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }

    /// Executes original `5A66C` on this same World, font, GPU, sound and clock.
    /// Source SDK mode words must have established producers or explicit entry inputs; an
    /// unreached indirect recovery call remains an error with its completed prefix preserved.
    pub fn execute_frame_end(
        &mut self,
        world: &mut World,
        sound_limits: crate::sound_native_tick::Limits,
        observe: &mut dyn FnMut(FrameEndEvent),
    ) -> Result<crate::startup_frame_end::Report, ActorError> {
        self.check_graphics_operation(world)?;
        self.text_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?
            .check_binding(world, &self.owner.key())?;
        let result = crate::startup_frame_end::execute_owner(&mut FrameEndAdapter {
            vm: self,
            world,
            sound_limits,
            observe,
        });
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}

struct FrameEndAdapter<'a> {
    vm: &'a mut InitialVm,
    world: &'a mut World,
    sound_limits: crate::sound_native_tick::Limits,
    observe: &'a mut dyn FnMut(FrameEndEvent),
}
impl crate::startup_frame_end::Owner for FrameEndAdapter<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        use crate::startup_frame_end::{ACCUMULATE_ADDRESS, ACCUMULATOR_ADDRESS};
        match (address, width) {
            (0x7FBF4, 4) => self
                .vm
                .sound_owner
                .as_ref()
                .and_then(|sound| sound.services().platform().backend().game_counter())
                .ok_or_else(|| {
                    ActorError::Range(format!("native frame counter missing at {pc:#x}"))
                }),
            (ACCUMULATOR_ADDRESS, 4) => Ok(self.world.engine.accumulator),
            (ACCUMULATE_ADDRESS, 1) => Ok(u32::from(self.world.engine.accumulate)),
            _ => self.world.engine.words.read(pc, address, width),
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        use crate::startup_frame_end::{ACCUMULATE_ADDRESS, ACCUMULATOR_ADDRESS};
        match (address, width) {
            (ACCUMULATOR_ADDRESS, 4) => self.world.engine.accumulator = value,
            (ACCUMULATE_ADDRESS, 1) => self.world.engine.accumulate = value as u8 != 0,
            _ => self.world.engine.words.write(pc, address, width, value)?,
        }
        let store = crate::effect_nodes::Store {
            pc,
            address,
            width,
            value,
        };
        if let Some((_, graphics)) = self.vm.graphics_owner.as_mut() {
            graphics.borrow_mut()?.record_frame_store(store);
        }
        (self.observe)(FrameEndEvent::Store(store));
        Ok(())
    }
    fn call(&mut self, call: crate::startup_frame_end::Call) -> Result<(), ActorError> {
        use crate::startup_frame_end::Call;
        match call {
            Call::DrawSync0 => self
                .vm
                .execute_graphics(self.world, Operation::DrawSync(0))
                .map(|_| ()),
            Call::SoundTick52684 => self.vm.tick_sound(self.world, self.sound_limits, |event| {
                (self.observe)(FrameEndEvent::Sound(event))
            }),
            Call::VSync0 => self.vm.sound_vsync(self.world, 0).map(|_| ()),
            Call::Present11474 | Call::DrawUpload1429C => self.vm.execute_frame_packets(
                self.world,
                if call == Call::Present11474 {
                    FrameOperation::Present
                } else {
                    FrameOperation::Submit
                },
                &mut |store| (self.observe)(FrameEndEvent::Store(store)),
            ),
            Call::SdkMode3 | Call::SdkMode0 => self
                .vm
                .execute_sdk_mode(
                    self.world,
                    if call == Call::SdkMode3 { 3 } else { 0 },
                    |store| (self.observe)(FrameEndEvent::Store(store)),
                )
                .map(|_| ()),
        }
    }
}
impl crate::startup_frame_packets::GenericOwner for FrameAdapter<'_> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.world.engine.words.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.world.engine.words.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        if a == 0x7F428 {
            return Ok(self.world.engine.static_far as u32);
        }
        self.world.engine.words.read(pc, a, 4)
    }
    fn read_masked_word(&mut self, pc: u32, a: u32, mask: u32) -> Result<u32, ActorError> {
        self.world.engine.words.read_masked_word(pc, a, mask)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.world.engine.words.write(pc, address, width, value)?;
        let mask = match width {
            1 => 255,
            2 => 65535,
            _ => u32::MAX,
        };
        let store = crate::effect_nodes::Store {
            pc,
            address,
            width,
            value: value & mask,
        };
        if let Some((_, graphics)) = self.vm.graphics_owner.as_mut() {
            graphics.borrow_mut()?.record_frame_store(store);
        }
        (self.observe)(store);
        Ok(())
    }
    fn call(&mut self, call: crate::startup_frame_packets::Call) -> Result<(), ActorError> {
        use crate::startup_frame_packets::Call;
        let operation = match call {
            Call::VSync60EBC { mode } => return self.vm.sound_vsync(self.world, mode).map(|_| ()),
            Call::FontEnd5B354 => return self.vm.finish_physical_text_frame(self.world),
            Call::ClearOt5EA00 { ot, length } => Operation::ClearOt { ot, length },
            Call::DisplayEnv5EC38 { display, .. } => Operation::DisplayEnv(display),
            Call::DrawOt5EB08 { ot } => Operation::DrawOt(ot),
            Call::Call5E760 {
                record,
                red,
                green,
                blue,
            } => Operation::ClearImage {
                rectangle: crate::startup_gpu_upload::Rectangle::Memory(record),
                color: [u32::from(red), u32::from(green), u32::from(blue)],
                high_bit: false,
            },
        };
        self.vm.execute_graphics(self.world, operation).map(|_| ())
    }
}
