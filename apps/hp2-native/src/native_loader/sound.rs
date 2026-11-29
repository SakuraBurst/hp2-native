//! Shared SPU SDK reset/quit on SLUS resources and the surviving source kernel.
use super::*;
use hp2_potter_actors::{
    sound_sdk_control::Device,
    sound_sdk_pio::BusyDevice,
    sound_sdk_reset::{ResetDevice, ResetState},
    sound_sdk_transfer::SdkTransfer,
    sound_spu_device::LogicalSpu,
};
fn address(a: u32) -> u32 {
    match a {
        0x75A64..=0x75ACF => a + 0x9A33C,
        0x7A4B4..=0x7A4FB => a + 0x95A2C,
        0x7A4FC..=0x7A4FF => a + 0x95E9C,
        0x7A90C..=0x7A917 => a + 0x95ABC,
        _ => a,
    }
}
pub(super) struct State {
    reset: ResetState,
    sdk: SdkTransfer,
}
impl State {
    pub fn new(memory: &Memory) -> Result<Self, ActorError> {
        Ok(Self {
            reset: ResetState::from_reader(|a| memory.read(0, address(a), 1).ok().map(|v| v as u8))
                .map_err(|e| error(format!("SLUS SPU reset resources{e:?}")))?,
            sdk: SdkTransfer::from_reader(|a| memory.read(0, address(a), 1).ok().map(|v| v as u8))
                .map_err(|e| error(format!("SLUS SPU transfer resources{e:?}")))?,
        })
    }
    pub fn initialize(
        &mut self,
        audio: &mut movie::Audio,
        clock: &mut clock::Clock,
    ) -> Result<(), ActorError> {
        self.reset
            .reset(
                0,
                &mut self.sdk,
                &mut Backend {
                    spu: &mut audio.spu,
                    mixer: &mut audio.mixer,
                    clock,
                },
                |_| {},
            )
            .map_err(|e| error(format!("SLUS1052D8 {e:?}")))
    }
    pub fn quit(
        &mut self,
        audio: &mut movie::Audio,
        clock: &mut clock::Clock,
    ) -> Result<(), ActorError> {
        hp2_potter_actors::sound_sdk_quit::execute(
            &mut self.reset,
            &mut self.sdk,
            &mut Backend {
                spu: &mut audio.spu,
                mixer: &mut audio.mixer,
                clock,
            },
            |_| {},
        )
        .map(|_| ())
        .map_err(|e| error(format!("SLUS105408 {e:?}")))
    }
}
struct Backend<'a> {
    spu: &'a mut LogicalSpu,
    mixer: &'a mut hp2_psx_spu::Mixer,
    clock: &'a mut clock::Clock,
}
impl Device for Backend<'_> {
    type Error = ActorError;
    fn read_half(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.spu
            .read_half(profile::source_pc(p), a)
            .map_err(|e| error(format!("{e:?}")))
    }
    fn read_half_masked(&mut self, p: u32, a: u32, m: u16) -> Result<u16, ActorError> {
        self.spu
            .read_half_masked(profile::source_pc(p), a, m)
            .map_err(|e| error(format!("{e:?}")))
    }
    fn write_half(&mut self, p: u32, a: u32, v: u16) -> Result<(), ActorError> {
        self.spu
            .write_half(profile::source_pc(p), a, v)
            .map_err(|e| error(format!("{e:?}")))?;
        self.mixer.write(a, v, self.spu);
        Ok(())
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), ActorError> {
        Ok(())
    }
}
impl BusyDevice for Backend<'_> {
    fn busy_6eac4(&mut self, p: u32) -> Result<(), ActorError> {
        self.spu
            .busy_6eac4(profile::source_pc(p))
            .map_err(|e| error(format!("{e:?}")))
    }
}
impl ResetDevice for Backend<'_> {
    fn read_dma_control(&mut self, p: u32) -> Result<u32, ActorError> {
        use hp2_potter_actors::startup_graphics_device::Clock as _;
        self.clock.read_dma_control(p, 0x1F8010F0)
    }
    fn write_dma_control(&mut self, p: u32, v: u32) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_graphics_device::Clock as _;
        self.clock.write_dma_control(p, 0x1F8010F0, v)
    }
    fn call_5dd2c(&mut self, _: u32, _: u32) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_graphics_device::Clock as _;
        self.clock.reset_graphics_kernel().map(|_| ())
    }
    fn critical_enter_679d8(&mut self, _: u32) -> Result<(), ActorError> {
        self.clock.hardware.services.enter_critical();
        Ok(())
    }
    fn callback_install_6f51c(&mut self, _: u32, handler: u32) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_graphics_device::Clock as _;
        self.clock.register_dma_callback(4, handler).map(|_| ())
    }
    fn open_event_6f914(
        &mut self,
        _: u32,
        class: u32,
        spec: u32,
        mode: u32,
        callback: u32,
    ) -> Result<u32, ActorError> {
        self.clock
            .hardware
            .services
            .open_event_6f914(class, spec, mode, callback)
            .map(|id| id.map_or(u32::MAX, |id| id.word()))
            .map_err(|e| error(format!("{e:?}")))
    }
    fn enable_event_6f924(&mut self, _: u32, id: u32) -> Result<(), ActorError> {
        self.clock
            .hardware
            .services
            .enable_event_6f924(id)
            .map_err(|e| error(format!("{e:?}")))
    }
    fn critical_exit_67998(&mut self, _: u32) -> Result<(), ActorError> {
        self.clock.hardware.services.exit_critical();
        Ok(())
    }
}
impl hp2_potter_actors::sound_sdk_quit::Device for Backend<'_> {
    type Error = ActorError;
    fn critical_enter_679d8(&mut self, p: u32) -> Result<(), ActorError> {
        ResetDevice::critical_enter_679d8(self, p)
    }
    fn callback_install_6f51c(&mut self, p: u32, h: u32) -> Result<(), ActorError> {
        ResetDevice::callback_install_6f51c(self, p, h)
    }
    fn critical_exit_67998(&mut self, p: u32) -> Result<(), ActorError> {
        ResetDevice::critical_exit_67998(self, p)
    }
    fn disable_event_6f54c(&mut self, _: u32, id: u32) -> Result<(), ActorError> {
        self.clock
            .hardware
            .services
            .disable_event_6f54c(id)
            .map_err(|e| error(format!("{e:?}")))
    }
    fn close_event_6f55c(&mut self, _: u32, id: u32) -> Result<(), ActorError> {
        self.clock
            .hardware
            .services
            .close_event_6f55c(id)
            .map_err(|e| error(format!("{e:?}")))
    }
}
