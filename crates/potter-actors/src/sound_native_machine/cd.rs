//! Shared kernel/clock/CD SDK composition. The device owns the checked medium, never a result stream.
use super::*;
use crate::sound_native_cd::{self as native, SectorSource};
use crate::sound_sdk_cd::{self as sdk, CommandServices, InitServices, InterruptServices, SdkCd};
pub(super) type NativeDrive =
    native::Drive<Box<dyn SectorSource<Error = Box<dyn std::error::Error>>>>;
struct EraseSource<S>(S);
impl<S: SectorSource> SectorSource for EraseSource<S>
where
    S::Error: std::error::Error + 'static,
{
    fn checkpoint_compatible(&self) -> bool {
        self.0.checkpoint_compatible()
    }
    type Error = Box<dyn std::error::Error>;
    fn sector_count(&self) -> u32 {
        self.0.sector_count()
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.0
            .read_raw_form1_sector(lba)
            .map_err(|e| Box::new(e) as Self::Error)
    }
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.0
            .read_raw_mode2_sector(lba)
            .map_err(|e| Box::new(e) as Self::Error)
    }
}
impl Registers {
    pub(super) fn cd_read(&mut self, pc: u32, address: u32) -> Result<u8, Error> {
        sdk::Device::read8(self.cd.as_mut().ok_or(Error::CdLifecycle)?, pc, address)
            .map_err(Error::Cd)
    }
    pub(super) fn cd_write(
        &mut self,
        pc: u32,
        address: u32,
        value: u8,
        events: &RefCell<Vec<Event>>,
    ) -> Result<(), Error> {
        let result = sdk::Device::write8(
            self.cd.as_mut().ok_or(Error::CdLifecycle)?,
            pc,
            address,
            value,
        )
        .map_err(Error::Cd);
        self.cd_observe(events);
        result
    }
    pub(super) fn cd_observe(&mut self, events: &RefCell<Vec<Event>>) {
        if let Some(cd) = self.cd.as_mut() {
            for event in cd.take_events() {
                let asserted = matches!(event, native::Event::InterruptAsserted { .. });
                events.borrow_mut().push(Event::Cd(event));
                if asserted {
                    self.pending |= 4;
                    events.borrow_mut().push(Event::CdLatched {
                        pending: self.pending,
                    });
                }
            }
        }
    }
}
struct IrqDevice<'a> {
    registers: &'a mut Registers,
    events: &'a RefCell<Vec<Event>>,
}
impl sdk::Device for IrqDevice<'_> {
    type Error = Error;
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, Error> {
        self.registers.cd_read(pc, address)
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Error> {
        self.registers.cd_write(pc, address, value, self.events)
    }
}
impl InterruptServices for IrqDevice<'_> {
    fn callback(
        &mut self,
        _: &mut SdkCd,
        pc: u32,
        target: u32,
        _: u32,
        _: u32,
        _: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: target,
        })
    }
}
struct Callbacks<'a> {
    sdk: &'a mut SdkCd,
    observe: &'a mut dyn FnMut(sdk::Event),
    budget: usize,
}
impl CallbackService for Callbacks<'_> {
    fn invoke(
        &mut self,
        pc: u32,
        address: u32,
        _: &mut KernelState,
        registers: &mut Registers,
        _: &mut NativeServices,
        events: &RefCell<Vec<Event>>,
    ) -> Result<(), Error> {
        if address != 0x68DF4 {
            return Err(Error::Callback { pc, address });
        }
        self.sdk
            .interrupt_68df4(
                &mut IrqDevice { registers, events },
                self.budget,
                self.observe,
            )
            .map_err(|e| Error::SdkCd(Box::new(e)))?;
        Ok(())
    }
}
struct View<'a> {
    kernel: &'a mut KernelState,
    irq: &'a mut interrupt::Isr,
    dma_irq: &'a mut kernel_dma::Isr,
    registers: &'a mut Registers,
    services: &'a mut NativeServices,
    game: &'a mut GameClock,
    clock_state: &'a mut vsync::State,
    limits: vsync::Limits,
    events: &'a RefCell<Vec<Event>>,
    budget: usize,
}
impl sdk::Device for View<'_> {
    type Error = Error;
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, Error> {
        self.registers.cd_read(pc, address)
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Error> {
        self.registers.cd_write(pc, address, value, self.events)
    }
}
impl InterruptServices for View<'_> {
    fn callback(
        &mut self,
        _: &mut SdkCd,
        pc: u32,
        target: u32,
        _: u32,
        _: u32,
        _: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: target,
        })
    }
}
pub(super) struct ClockView<'a> {
    pub(super) registers: &'a Registers,
    pub(super) kernel: &'a KernelState,
}
impl vsync::Backend for ClockView<'_> {
    type Error = Error;
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.read_word_masked(pc, address, u32::MAX)
    }
    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, Error> {
        let value = match address {
            vsync::COUNTER => self
                .kernel
                .word(address)
                .map_err(|_| Error::Register { pc, address }),
            0x1F801814 => self.registers.clock.gpu_status(mask).map_err(Error::Clock),
            0x1F801110 => self.registers.clock.timer().map_err(Error::Clock),
            _ => Err(Error::Register { pc, address }),
        }?;
        Ok(value & mask)
    }
    fn wait_progress(&mut self, _: vsync::WaitPoint) -> Result<(), Error> {
        Err(Error::BlockedWait)
    }
    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: format,
        })
    }
    fn change_clear_pad_679b8(&mut self, pc: u32, _: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x679B8,
        })
    }
    fn change_clear_rcnt_679c8(&mut self, pc: u32, _: u32, _: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x679C8,
        })
    }
}
impl CommandServices for View<'_> {
    fn vblank_60ebc(&mut self, _: u32) -> Result<u32, Error> {
        let mut clock = ClockView {
            registers: self.registers,
            kernel: self.kernel,
        };
        self.clock_state
            .vsync(u32::MAX, &mut clock, self.limits, |e| {
                self.events.borrow_mut().push(Event::CdVsync(e))
            })
            .map_err(|e| Error::CdVsync(Box::new(e)))
    }
    fn depth_5de20(&mut self, pc: u32) -> Result<u16, Error> {
        self.kernel.half(0x7398A).map_err(|_| Error::Register {
            pc,
            address: 0x7398A,
        })
    }
    fn wait_progress(
        &mut self,
        sdk: &mut SdkCd,
        _: u32,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        let result = self
            .registers
            .cd
            .as_mut()
            .ok_or(Error::CdLifecycle)?
            .progress()
            .map_err(Error::Cd);
        self.registers.cd_observe(self.events);
        result?;
        if !self.services.dispatch_enabled()
            || self
                .registers
                .mask
                .is_none_or(|m| m & self.registers.pending == 0)
        {
            return Ok(());
        }
        let mut callbacks = Callbacks {
            sdk,
            observe,
            budget: self.budget,
        };
        let mut view = KernelView {
            dma_irq: self.dma_irq,
            core: KernelCore {
                services: self.services,
                registers: self.registers,
                game: self.game,
                events: self.events,
                callbacks: &mut callbacks,
            },
        };
        self.irq
            .run(self.kernel, &mut view, 32, |e| {
                self.events.borrow_mut().push(Event::Interrupt(e))
            })
            .map_err(|e| Error::Interrupt(Box::new(e)))?;
        Ok(())
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error> {
        self.registers.write_word(pc, address, value).map(|_| ())
    }
}
impl InitServices for View<'_> {
    fn reset_5dd2c(&mut self, _: u32) -> Result<(), Error> {
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: self.dma_irq,
            core: KernelCore {
                services: self.services,
                registers: self.registers,
                game: self.game,
                events: self.events,
                callbacks: &mut callbacks,
            },
        };
        self.kernel
            .reset_5dd2c(&mut view, |e| {
                self.events.borrow_mut().push(Event::Kernel(e))
            })
            .map_err(|e| Error::Kernel(Box::new(e)))?;
        Ok(())
    }
    fn register_5dd5c(&mut self, _: u32, index: u32, callback: u32) -> Result<(), Error> {
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: self.dma_irq,
            core: KernelCore {
                services: self.services,
                registers: self.registers,
                game: self.game,
                events: self.events,
                callbacks: &mut callbacks,
            },
        };
        self.kernel
            .register_5dd5c(index, callback, &mut view, |e| {
                self.events.borrow_mut().push(Event::Kernel(e))
            })
            .map_err(|e| Error::Kernel(Box::new(e)))?;
        Ok(())
    }
}
impl Machine {
    /// Actual CD SDK data owner; inspection cannot replace its state or callbacks.
    pub const fn cd_sdk(&self) -> &SdkCd {
        &self.cd_sdk
    }
    /// Actual installed CD mode, absent before installing the checked medium.
    pub fn cd_mode(&self) -> Option<u8> {
        self.registers.cd.as_ref().map(|d| d.mode())
    }
    pub(crate) fn initialize_cd<S: SectorSource + 'static>(
        &mut self,
        source: S,
        clock_state: &mut vsync::State,
        limits: vsync::Limits,
        budget: usize,
    ) -> Result<u32, Error>
    where
        S::Error: std::error::Error + 'static,
    {
        if !self.initialized || self.terminal || self.registers.cd.is_some() {
            return Err(Error::CdLifecycle);
        }
        self.registers.cd = Some(native::Drive::new(Box::new(EraseSource(source))));
        let mut view = View {
            kernel: &mut self.kernel,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            registers: &mut self.registers,
            services: &mut self.services,
            game: &mut self.game,
            clock_state,
            limits,
            events: &self.events,
            budget,
        };
        let result = self
            .cd_sdk
            .initialize_68aa0(&mut view, budget, &mut |e| {
                self.events.borrow_mut().push(Event::SdkCd(e))
            })
            .map_err(|e| Error::SdkCd(Box::new(e)));
        self.terminal |= result.is_err();
        result
    }
}
