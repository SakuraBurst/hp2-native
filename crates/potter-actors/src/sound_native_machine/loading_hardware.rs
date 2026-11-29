//! Graphics access to the same interrupt, DMA-control and kernel owners during loading.
use super::*;

impl LoadingClock<'_> {
    /// Executes actual `5DD2C` against this kernel and these registers. An initialized kernel
    /// takes its original zero-return branch; unreached backend operations remain typed errors.
    pub fn reset_graphics_kernel(&mut self) -> Result<u32, Error> {
        let events = self.events;
        self.kernel
            .reset_5dd2c(
                &mut Hardware {
                    registers: self.registers,
                },
                |event| events.borrow_mut().push(Event::Kernel(event)),
            )
            .map_err(|error| Error::Kernel(Box::new(error)))
    }
    /// Reads the actual kernel scalar; dispatch pointers and the VBlank counter are not mirrored.
    pub fn kernel_word(&self, pc: u32, address: u32) -> Result<u32, Error> {
        self.kernel
            .word(address)
            .map_err(|_| Error::Register { pc, address })
    }
    /// Reads I_STAT/I_MASK from the machine delivering this callback.
    pub fn read_hardware_half(&self, pc: u32, address: u32) -> Result<u16, Error> {
        self.registers.read_half(pc, address)
    }
    /// Completes a halfword hardware store on the same interrupt owner.
    pub fn write_hardware_half(&mut self, pc: u32, address: u32, value: u16) -> Result<(), Error> {
        let before = self.registers.write_half(pc, address, value)?;
        let after = self.registers.read_half(pc, address)?;
        let bytes = |v: Option<u16>| [v.map(|v| v as u8), v.map(|v| (v >> 8) as u8), None, None];
        self.events
            .borrow_mut()
            .push(Event::Kernel(kernel::Event::Store(kernel::Store {
                pc,
                target: kernel::StoreTarget::Hardware,
                address,
                width: 2,
                before: bytes(before),
                after: bytes(Some(after)),
            })));
        Ok(())
    }
    /// Reads shared DMA control/status rather than a graphics-side copy.
    pub fn read_dma_control(&self, pc: u32, address: u32) -> Result<u32, Error> {
        if !matches!(address, DPCR | DICR) {
            return Err(Error::Register { pc, address });
        }
        self.registers.read_word(pc, address)
    }
    /// Completes a source write to shared DPCR/DICR and records its actual register result.
    pub fn write_dma_control(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error> {
        if !matches!(address, DPCR | DICR) {
            return Err(Error::Register { pc, address });
        }
        let before = self.registers.write_word(pc, address, value)?;
        let after = self.registers.read_word(pc, address)?;
        self.events
            .borrow_mut()
            .push(Event::Kernel(kernel::Event::Store(kernel::Store {
                pc,
                target: kernel::StoreTarget::Hardware,
                address,
                width: 4,
                before: before.map_or([None; 4], |v| v.to_le_bytes().map(Some)),
                after: after.to_le_bytes().map(Some),
            })));
        Ok(())
    }
    /// Executes the existing `5DD8C -> 678A4` on the same callback table and DICR owner.
    /// This registration does not invoke the callback or acknowledge pending device work.
    pub fn register_dma_callback(&mut self, index: u32, callback: u32) -> Result<u32, Error> {
        let events = self.events;
        self.kernel
            .register_5dd8c(
                index,
                callback,
                &mut Hardware {
                    registers: self.registers,
                },
                |event| events.borrow_mut().push(Event::Kernel(event)),
            )
            .map_err(|error| Error::Kernel(Box::new(error)))
    }
}

// 678A4 uses only hardware words. Other kernel operations remain explicit failures if reached.
struct Hardware<'a> {
    registers: &'a mut Registers,
}
impl kernel::Backend for Hardware<'_> {
    type Error = Error;
    fn read_half(&mut self, pc: u32, a: u32) -> Result<u16, Error> {
        self.registers.read_half(pc, a)
    }
    fn write_half(&mut self, pc: u32, a: u32, v: u16) -> Result<Option<u16>, Error> {
        self.registers.write_half(pc, a, v)
    }
    fn read_word(&mut self, pc: u32, a: u32) -> Result<u32, Error> {
        self.registers.read_word(pc, a)
    }
    fn write_word(&mut self, pc: u32, a: u32, v: u32) -> Result<Option<u32>, Error> {
        self.registers.write_word(pc, a, v)
    }
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x679D8,
        })
    }
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x67998,
        })
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        pc: u32,
        _: &NativeContinuation,
    ) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x675A8,
        })
    }
    fn cd_remove_67980(&mut self, pc: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x67980,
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
    fn invoke_callback(&mut self, pc: u32, address: u32, _: &mut KernelState) -> Result<(), Error> {
        Err(Error::Callback { pc, address })
    }
}

impl LoadingClock<'_> {
    /// Executes the negative `60EBC` entry, including its stable timer pair and retained-word read.
    /// The timer view aliases the enclosing SDK owner and reads never advance the native clock.
    pub fn query_vsync_counter(&mut self, limits: vsync::Limits) -> Result<u32, Error> {
        let previous = self
            .registers
            .vsync_timer
            .as_ref()
            .ok_or(Error::Register {
                pc: 0x60F08,
                address: 0x74C04,
            })?
            .value();
        let events = self.events;
        vsync::query_counter(previous, self, limits, |event| {
            events.borrow_mut().push(Event::LoadingVsync(event));
        })
        .map_err(|error| Error::LoadingVsync(Box::new(error)))
    }
}
impl vsync::Backend for LoadingClock<'_> {
    type Error = Error;
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.read_word_masked(pc, address, u32::MAX)
    }
    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, Error> {
        let value = match address {
            vsync::COUNTER => self.kernel_word(pc, address)?,
            0x1F801814 => self
                .registers
                .clock
                .gpu_status(mask)
                .map_err(Error::Clock)?,
            0x1F801110 => self.registers.clock.timer().map_err(Error::Clock)?,
            _ => return Err(Error::Register { pc, address }),
        };
        Ok(value & mask)
    }
    fn wait_progress(&mut self, _: vsync::WaitPoint) -> Result<(), Error> {
        Err(Error::BlockedWait)
    }
    fn diagnostic_6b3f0(&mut self, pc: u32, _: u32) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x6B3F0,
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

impl LoadingClock<'_> {
    /// Pure read of this machine's actual DMA6 channel.
    pub fn read_otc_register(&self, address: u32) -> Result<u32, Error> {
        self.registers.dma6.read_word(address).map_err(Error::Dma6)
    }
    /// Performs an actual source DMA6 store against caller-owned ordering-table memory.
    pub fn write_otc_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl crate::startup_otc_dma::MemoryOwner,
    ) -> Result<(), Error> {
        let dpcr = self.registers.read_word(pc, DPCR)?;
        let events = self.events;
        self.registers
            .dma6
            .write_word(address, value, dpcr, memory, &mut |event| {
                events.borrow_mut().push(Event::Dma6 { pc, event });
            })
            .map_err(Error::Dma6)
    }
    /// Gives an explicit loading wait one pending OTC completion opportunity. The elapsed
    /// channel cycles come from its armed pinned-source deadline, never from a read count.
    /// This advances the bounded graphics device scheduler; it does not invent CPU/raster time.
    /// Interrupt delivery remains with the enclosing machine kernel after this callback returns.
    pub fn progress_otc_wait(&mut self, pc: u32) -> Result<bool, Error> {
        let Some(cycles) = self.registers.dma6.completion_delay() else {
            return Ok(false);
        };
        self.advance_otc_dma(pc, cycles)
    }
    pub(super) fn advance_otc_dma(&mut self, pc: u32, cycles: u32) -> Result<bool, Error> {
        super::loading_gpu_dma::advance_otc_dma(self.registers, self.events, pc, cycles)
    }
}
