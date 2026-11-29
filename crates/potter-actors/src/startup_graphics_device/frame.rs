//! Physical loading-frame calls over the retained GPU, packet globals, font and machine clock.
use super::*;
use crate::{
    startup_frame_packets as frame, startup_loading_draw::Call, startup_loading_service::Graphics,
    startup_native_text::NativeText,
};

struct FrameAdapter<'a, 'clock> {
    gpu: &'a mut GraphicsDevice,
    globals: &'a mut Globals,
    text: &'a mut NativeText,
    clock: &'a mut LoadingClock<'clock>,
}
impl FrameAdapter<'_, '_> {
    fn execute(&mut self, op: Operation) -> Result<(), ActorError> {
        self.gpu.execute(self.globals, self.clock, op).map(|_| ())
    }
}
impl frame::GenericOwner for FrameAdapter<'_, '_> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.globals.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.globals.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.globals.read(pc, a, 4)
    }
    fn read_masked_word(&mut self, pc: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.globals.read_masked_word(pc, a, m)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.globals.write(pc, address, width, value)?;
        let mask = match width {
            1 => 255,
            2 => 65535,
            _ => u32::MAX,
        };
        self.gpu.events.push(Event::Store(Store {
            pc,
            address,
            width,
            value: value & mask,
        }));
        Ok(())
    }
    fn call(&mut self, call: frame::Call) -> Result<(), ActorError> {
        match call {
            frame::Call::ClearOt5EA00 { ot, length } => {
                self.execute(Operation::ClearOt { ot, length })
            }
            frame::Call::DisplayEnv5EC38 { display, .. } => {
                self.execute(Operation::DisplayEnv(display))
            }
            frame::Call::DrawOt5EB08 { ot } => self.execute(Operation::DrawOt(ot)),
            frame::Call::FontEnd5B354 => {
                self.gpu
                    .finish_loading_font(self.globals, self.text, self.clock)
            }
            _ => Err(failure(format!("required frame service {call:?}"))),
        }
    }
}
impl Graphics for GraphicsDevice {
    fn call(
        &mut self,
        globals: &mut Globals,
        text: &mut NativeText,
        clock: &mut LoadingClock<'_>,
        call: Call,
    ) -> Result<(), ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let mut adapter = FrameAdapter {
            gpu: self,
            globals,
            text,
            clock,
        };
        let result = (|| match call {
            Call::ClearOt141B8 { .. } => frame::execute_141b8(&mut adapter),
            Call::Present11598 { .. } => frame::execute_11598(&mut adapter),
            Call::Upload1429C { .. } => {
                frame::execute_1429c(&mut adapter)?;
                if adapter.globals.read(0x5A4EC, 0x7F778, 2)? != 0 {
                    adapter.gpu.record_loading_picture(adapter.globals)?;
                }
                Ok(())
            }
            Call::Call5A070 { args, .. } => adapter.execute(Operation::LoadingBar(args)),
            Call::DrawSync5E5DC { mode, .. } => adapter.execute(Operation::DrawSync(mode)),
            Call::MoveImage5E948 {
                rectangle, x, y, ..
            } => adapter.execute(Operation::MoveImage {
                rectangle: crate::startup_gpu_upload::Rectangle::Local(rectangle),
                x,
                y,
            }),
            Call::Progress5A280 { .. } => crate::startup_loading_progress::execute(&mut adapter),
            _ => Err(failure(format!("required loading service {call:?}"))),
        })();
        self.terminal |= result.is_err();
        result
    }
    fn service_queue(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
    ) -> Result<(), ActorError> {
        self.execute(globals, clock, Operation::QueueService)
            .map(|_| ())
    }
}
