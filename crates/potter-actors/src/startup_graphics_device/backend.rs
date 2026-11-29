//! Shared SDK memory and device boundaries for the US.GAM and SLUS owners.
use super::*;
/// Executable-specific scalar/packet storage. Reads preserve independent byte validity.
pub trait Memory {
    /// Reads the requested established little-endian value.
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Completes a source-width store.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Reads four independently valid byte lanes.
    fn bytes(&self, address: u32) -> [Option<u8>; 4];
    /// Retires only the specified byte lanes.
    fn retire(&mut self, address: u32, width: u8);
    /// Reads only byte lanes consumed by the following source mask.
    fn read_masked_word(&self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        let mut value = 0;
        for (i, byte) in self.bytes(address).into_iter().enumerate() {
            let shift = (i as u32) * 8;
            if mask & (255 << shift) != 0 {
                value |= u32::from(byte.ok_or_else(|| {
                    failure(format!("missing masked byte {pc:x}/{address:x}/{i}"))
                })?) << shift;
            }
        }
        Ok(value & mask)
    }
}
impl Memory for Globals {
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        Globals::read(self, pc, address, width)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        Globals::write(self, pc, address, width, value)
    }
    fn bytes(&self, address: u32) -> [Option<u8>; 4] {
        Globals::bytes(self, address)
    }
    fn retire(&mut self, address: u32, width: u8) {
        Globals::retire(self, address, u32::from(width));
    }
    fn read_masked_word(&self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        Globals::read_masked_word(self, pc, address, mask)
    }
}
/// Required shared IRQ, DMA and display effects of SDK calls.
pub trait Clock {
    /// Source/device failure with the completed prefix retained.
    type Error: std::fmt::Display;
    /// Executes the shared device operation `display_control`.
    fn display_control(&mut self, pc: u32, command: u32) -> Result<(), Self::Error>;
    /// Executes the shared device operation `raster_status`.
    fn raster_status(&self, mask: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `kernel_word`.
    fn kernel_word(&self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `read_hardware_half`.
    fn read_hardware_half(&self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Executes the shared device operation `write_hardware_half`.
    fn write_hardware_half(&mut self, pc: u32, address: u32, value: u16)
    -> Result<(), Self::Error>;
    /// Executes the shared device operation `read_dma_control`.
    fn read_dma_control(&self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `write_dma_control`.
    fn write_dma_control(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error>;
    /// Executes the shared device operation `read_gpu_dma_register`.
    fn read_gpu_dma_register(&self, address: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `read_otc_register`.
    fn read_otc_register(&self, address: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `write_gpu_dma_register`.
    fn write_gpu_dma_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl dma2::MemoryOwner,
        sink: &mut impl dma2::CommandSink,
    ) -> Result<(), Self::Error>;
    /// Executes the shared device operation `write_otc_register`.
    fn write_otc_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl otc::MemoryOwner,
    ) -> Result<(), Self::Error>;
    /// Executes the shared device operation `progress_graphics_wait`.
    fn progress_graphics_wait(&mut self, pc: u32) -> Result<bool, Self::Error>;
    /// Executes the shared device operation `query_vsync_counter`.
    fn query_vsync_counter(&mut self, limits: vsync::Limits) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `register_dma_callback`.
    fn register_dma_callback(&mut self, index: u32, callback: u32) -> Result<u32, Self::Error>;
    /// Executes the shared device operation `reset_graphics_kernel`.
    fn reset_graphics_kernel(&mut self) -> Result<u32, Self::Error>;
}
impl Clock for LoadingClock<'_> {
    type Error = crate::sound_native_machine::Error;
    fn display_control(&mut self, pc: u32, command: u32) -> Result<(), Self::Error> {
        LoadingClock::display_control(self, pc, command)
    }
    fn raster_status(&self, mask: u32) -> Result<u32, Self::Error> {
        LoadingClock::raster_status(self, mask)
    }
    fn kernel_word(&self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        LoadingClock::kernel_word(self, pc, address)
    }
    fn read_hardware_half(&self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        LoadingClock::read_hardware_half(self, pc, address)
    }
    fn write_hardware_half(
        &mut self,
        pc: u32,
        address: u32,
        value: u16,
    ) -> Result<(), Self::Error> {
        LoadingClock::write_hardware_half(self, pc, address, value)
    }
    fn read_dma_control(&self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        LoadingClock::read_dma_control(self, pc, address)
    }
    fn write_dma_control(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error> {
        LoadingClock::write_dma_control(self, pc, address, value)
    }
    fn read_gpu_dma_register(&self, address: u32) -> Result<u32, Self::Error> {
        LoadingClock::read_gpu_dma_register(self, address)
    }
    fn read_otc_register(&self, address: u32) -> Result<u32, Self::Error> {
        LoadingClock::read_otc_register(self, address)
    }
    fn write_gpu_dma_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl dma2::MemoryOwner,
        sink: &mut impl dma2::CommandSink,
    ) -> Result<(), Self::Error> {
        LoadingClock::write_gpu_dma_register(self, pc, address, value, memory, sink)
    }
    fn write_otc_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl otc::MemoryOwner,
    ) -> Result<(), Self::Error> {
        LoadingClock::write_otc_register(self, pc, address, value, memory)
    }
    fn progress_graphics_wait(&mut self, pc: u32) -> Result<bool, Self::Error> {
        LoadingClock::progress_graphics_wait(self, pc)
    }
    fn query_vsync_counter(&mut self, limits: vsync::Limits) -> Result<u32, Self::Error> {
        LoadingClock::query_vsync_counter(self, limits)
    }
    fn register_dma_callback(&mut self, index: u32, callback: u32) -> Result<u32, Self::Error> {
        LoadingClock::register_dma_callback(self, index, callback)
    }
    fn reset_graphics_kernel(&mut self) -> Result<u32, Self::Error> {
        LoadingClock::reset_graphics_kernel(self)
    }
}
