//! Source clear-OT helper composed with actual loading DMA6, kernel and scalar owners.
use super::*;
use crate::{
    ActorError, effect_nodes::Store, engine_globals::Globals, startup_gpu_transfer as port,
    startup_otc_dma as otc,
};

fn failure(error: impl std::fmt::Display) -> ActorError {
    ActorError::Range(error.to_string())
}
impl LoadingClock<'_> {
    /// Executes `5F890` on the actual DMA6 channel and provided linked OT storage. Immutable
    /// pointers and mutable sync globals must already exist in the caller's owner.
    pub fn clear_ot_5f890(
        &mut self,
        globals: &mut Globals,
        ot: u32,
        length: u32,
        limits: vsync::Limits,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        port::execute_clear_ot_dma_5f890(
            &mut Adapter {
                clock: self,
                globals,
                limits,
                observe,
            },
            ot,
            length,
        )
    }
}
struct Adapter<'a, 'clock> {
    clock: &'a mut LoadingClock<'clock>,
    globals: &'a mut Globals,
    limits: vsync::Limits,
    observe: &'a mut dyn FnMut(Store),
}
struct Memory<'a>(&'a mut Globals);
impl otc::MemoryOwner for Memory<'_> {
    fn write_word(&mut self, address: u32, value: u32) -> Result<(), otc::MemoryError> {
        if address >= 0x200000 {
            return Err(otc::MemoryError::OutOfBounds);
        }
        self.0
            .write(0, address, 4, value)
            .map_err(|_| otc::MemoryError::Unaligned)
    }
}
impl port::GenericOwner for Adapter<'_, '_> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.globals.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        if matches!(a, I_STAT | I_MASK) {
            return self.clock.read_hardware_half(pc, a).map_err(failure);
        }
        self.globals.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        match a {
            DPCR | DICR => self.clock.read_dma_control(pc, a).map_err(failure),
            otc::MADR | otc::BCR | otc::CHCR => self.clock.read_otc_register(a).map_err(failure),
            0x74A18 => self.clock.kernel_word(pc, a).map_err(failure),
            _ if a >= 0x1F800000 => Err(failure("unsupported graphics device read")),
            _ => self.globals.read(pc, a, 4),
        }
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        match (a, width) {
            (DPCR | DICR, 4) => return self.clock.write_dma_control(pc, a, value).map_err(failure),
            (otc::MADR | otc::BCR | otc::CHCR, 4) => {
                return self
                    .clock
                    .write_otc_register(pc, a, value, &mut Memory(self.globals))
                    .map_err(failure);
            }
            (I_STAT | I_MASK, 2) => {
                return self
                    .clock
                    .write_hardware_half(pc, a, value as u16)
                    .map_err(failure);
            }
            _ => (),
        }
        if a >= 0x1F800000 {
            return Err(failure("unsupported graphics device store"));
        }
        self.globals.write(pc, a, width, value)?;
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            _ => u32::MAX,
        };
        (self.observe)(Store {
            pc,
            address: a,
            width,
            value: value & mask,
        });
        Ok(())
    }
    fn wait_progress(&mut self, pc: u32) -> Result<(), ActorError> {
        self.clock
            .progress_graphics_wait(pc)
            .map(|_| ())
            .map_err(failure)
    }
    fn call(&mut self, call: port::Call) -> Result<u32, ActorError> {
        match call {
            port::Call::VSync60EBC { mode: u32::MAX, .. } => {
                self.clock.query_vsync_counter(self.limits).map_err(failure)
            }
            port::Call::InterruptMask5DE30 { mode, .. } => {
                port::execute_interrupt_mask_5de30(self, mode)
            }
            _ => Err(failure(format!(
                "loading clear-OT unreached graphics service {call:?}"
            ))),
        }
    }
}
