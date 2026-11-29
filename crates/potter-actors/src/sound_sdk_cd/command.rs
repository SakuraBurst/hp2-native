//! Exact command/wait/reset source paths; physical progress is supplied by the owning native engine.
use super::irq::{callback, read_device, write_device};
use super::{Backend, Command, Event, InterruptServices, IoError, Parameters, Response, SdkCd};
use crate::sound_command_storage::{CommandStorageError, Store};

/// Required clock/kernel/device services for command execution, with separate causal wait progress.
pub trait CommandServices: InterruptServices {
    /// Runs `60EBC(-1)` against the actual kernel/clock owner; no invented counter increment.
    fn vblank_60ebc(&mut self, pc: u32) -> Result<u32, Self::Error>;
    /// Returns the actual `5DE20` kernel interrupt depth.
    fn depth_5de20(&mut self, pc: u32) -> Result<u16, Self::Error>;
    /// Gives the native engine an opportunity at an unsatisfied source wait. Any SDK changes must
    /// follow actual pending device events and the same SDK interrupt path, not a target value.
    fn wait_progress(
        &mut self,
        sdk: &mut SdkCd,
        pc: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
    /// Completes the original full-word MMIO write, including CD_DELAY.
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error>;
}
/// Required original kernel reset and IRQ-registration operations during CD initialization.
pub trait InitServices: CommandServices {
    /// Executes the shared kernel's `5DD2C`; the CD globals' preceding delay-slot store is complete.
    fn reset_5dd2c(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Executes the shared kernel's `5DD5C(2, 68DF4)` and retains its actual callback registration.
    fn register_5dd5c(&mut self, pc: u32, index: u32, callback: u32) -> Result<(), Self::Error>;
}
/// Wrapper adapter that invokes the native source methods instead of supplying command outcomes.
pub struct CommandBackend<'a, S> {
    /// Actual required engine services, borrowed without cloning their owners.
    pub services: &'a mut S,
    /// Explicit diagnostic cap per source wait, separate from the original timeout.
    pub loop_budget: usize,
}
impl<S: CommandServices> Backend for CommandBackend<'_, S> {
    type Error = IoError<S::Error>;
    fn command_684d0(
        &mut self,
        sdk: &mut SdkCd,
        call: Command<'_>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        sdk.execute_684d0(call, self.services, self.loop_budget, observe)
    }
    fn sync_67f88(
        &mut self,
        sdk: &mut SdkCd,
        mode: u32,
        response: Option<Response<'_>>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        sdk.sync_67f88(mode, response, self.services, self.loop_budget, observe)
    }
}
impl SdkCd {
    /// Executes the source command function, including prior sync, SDK mode/position stores, actual
    /// parameter FIFO writes and the original blocking ACK path. Nonzero async skips only the wait.
    pub fn execute_684d0<S: CommandServices>(
        &mut self,
        call: Command<'_>,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        let command = call.command & 255;
        let offset = command.wrapping_mul(4);
        if (self.read(0x684D4, 0x75634, 4)? as i32) >= 2 {
            let name = self.read(0x68524, 0x75650u32.wrapping_add(offset), 4)?;
            diagnostic(observe, 0x6852C, 0x7C590, [Some(name), None, None, None]);
        }
        let count_address = 0x75870u32.wrapping_add(offset);
        let count = self.read(0x68544, count_address, 4)?;
        if count != 0 && call.parameters.is_none() {
            if (self.read(0x68560, 0x75634, 4)? as i32) > 0 {
                let name = self.read(0x68578, 0x75650u32.wrapping_add(offset), 4)?;
                diagnostic(observe, 0x68580, 0x7C598, [Some(name), None, None, None]);
            }
            return Ok(u32::MAX - 1);
        }
        observe(Event::Sync {
            pc: 0x68590,
            mode: 0,
        });
        // The original intentionally ignores the ordinary result, including a timed-out -1.
        self.sync_67f88(0, None, services, loop_budget, observe)?;
        if command == 2 {
            for index in 0..4u32 {
                let value = parameter_byte(call.parameters, 0x685B0, index)?;
                self.store_optional_byte(0x685BC, 0x75644u32.wrapping_add(index), value, observe)?;
            }
        }
        if command == 14 {
            let value = parameter(call.parameters, 0x685E0, 0)?;
            self.store(0x685E8, 0x75648, 1, u32::from(value), observe)?;
        }
        self.store(0x685F8, 0x75908, 1, 0, observe)?;
        if self.read(0x68604, 0x75770u32.wrapping_add(offset), 4)? != 0 {
            self.store(0x68614, 0x75909, 1, 0, observe)?;
        }
        self.write_device(services, 0x6861C, 0x758F0, 0x68624, 0, observe)?;
        let mut count = self.read(0x68630, count_address, 4)? as i32;
        let mut index = 0u32;
        while (index as i32) < count {
            if usize::try_from(index).map_or(true, |index| index >= loop_budget) {
                return Err(IoError::LoopBudget { pc: 0x68648 });
            }
            let address = self.read(0x6864C, 0x75900, 4)?;
            let value = parameter(call.parameters, 0x68650, index)?;
            write_device(services, 0x68658, address, value, observe)?;
            count = self.read(0x6865C, count_address, 4)? as i32;
            index = index.wrapping_add(1);
        }
        let address = self.read(0x68674, 0x758FC, 4)?;
        self.store(0x6867C, 0x75649, 1, call.command, observe)?;
        write_device(services, 0x68680, address, command as u8, observe)?;
        if call.asynchronous != 0 {
            return Ok(0);
        }
        let time = vblank(services, 0x6868C, observe)?;
        self.store(0x686A4, 0x8B9BC, 4, time.wrapping_add(0x3C0), observe)?;
        self.store(0x686AC, 0x8B9C0, 4, 0, observe)?;
        let mut ready = self.read(0x686B0, 0x75908, 1)?;
        self.store(0x686C0, 0x8B9C4, 4, 0x7C5A8, observe)?;
        let mut iterations = 0usize;
        while ready == 0 {
            if iterations >= loop_budget {
                return Err(IoError::LoopBudget { pc: 0x686E4 });
            }
            iterations = iterations.saturating_add(1);
            if self.timed_out(services, 0x686E4, loop_budget, observe)? {
                return Ok(u32::MAX);
            }
            let depth = depth(services, 0x687A4, observe)?;
            if depth != 0 {
                self.dispatch_wait(services, 0x687B8, loop_budget, observe)?;
            }
            ready = self.read(0x68854, 0x75908, 1)?;
            if ready == 0 {
                progress(services, self, 0x686E4, observe)?;
            }
        }
        self.copy_output(call.response, 0x68878, 0x68884, observe)?;
        Ok(if self.read(0x6889C, 0x75908, 1)? == 5 {
            u32::MAX
        } else {
            0
        })
    }

    /// Executes `67F88` against this same SDK owner. Ordinary timeout returns -1; diagnostic loop
    /// exhaustion remains a typed failure. Nonzero mode returns zero when completion is pending.
    pub fn sync_67f88<S: CommandServices>(
        &mut self,
        mode: u32,
        response: Option<Response<'_>>,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        let time = vblank(services, 0x67FBC, observe)?;
        self.store(0x67FEC, 0x8B9BC, 4, time.wrapping_add(0x3C0), observe)?;
        self.store(0x67FFC, 0x8B9C0, 4, 0, observe)?;
        self.store(0x68004, 0x8B9C4, 4, 0x7C57C, observe)?;
        for _ in 0..loop_budget {
            if self.timed_out(services, 0x68008, loop_budget, observe)? {
                return Ok(u32::MAX);
            }
            if depth(services, 0x680C8, observe)? != 0 {
                self.dispatch_wait(services, 0x680DC, loop_budget, observe)?;
            }
            let status = self.read(0x68178, 0x75908, 1)?;
            if status == 2 || status == 5 {
                self.store(0x68194, 0x75908, 1, 2, observe)?;
                self.copy_output(response, 0x681B0, 0x681BC, observe)?;
                return Ok(status);
            }
            if mode != 0 {
                return Ok(0);
            }
            progress(services, self, 0x68008, observe)?;
        }
        Err(IoError::LoopBudget { pc: 0x68008 })
    }

    /// Executes `688DC`, acknowledging actual pending causes, resetting SDK statuses and writing
    /// `0x1325` through the resource-derived `758F8` pointer in the final JR delay slot.
    pub fn flush_688dc<S: CommandServices>(
        &mut self,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<S::Error>> {
        self.clear_irqs(services, 0x688E0, loop_budget, observe)?;
        self.reset_status(services, 0x68968, observe)?;
        let address = self.read(0x689A0, 0x758F8, 4)?;
        write_word(services, 0x689AC, address, 0x1325, observe)
    }

    /// Executes original `68AA0` through actual shared kernel registration and command services.
    /// Initialized data alone is not accepted as successful hardware or SDK initialization.
    pub fn initialize_68aa0<S: InitServices>(
        &mut self,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        diagnostic(observe, 0x68AB0, 0x7C5E8, [None; 4]);
        diagnostic(observe, 0x68AC4, 0x7C5F4, [Some(0x7590C), None, None, None]);
        for (pc, address, width) in [
            (0x68AD0, 0x75649, 1),
            (0x68AD8, 0x75648, 1),
            (0x68AE0, 0x75630, 4),
            (0x68AE8, 0x7562C, 4),
            (0x68AF0, 0x7563C, 4),
            (0x68AFC, 0x75638, 4),
        ] {
            self.store(pc, address, width, 0, observe)?;
        }
        services
            .reset_5dd2c(0x68AF8)
            .map_err(|error| IoError::Device { pc: 0x68AF8, error })?;
        services
            .register_5dd5c(0x68B08, 2, 0x68DF4)
            .map_err(|error| IoError::Device { pc: 0x68B08, error })?;
        self.clear_irqs(services, 0x68B14, loop_budget, observe)?;
        self.reset_status(services, 0x68BA4, observe)?;
        let address = self.read(0x68BDC, 0x758F8, 4)?;
        write_word(services, 0x68BE8, address, 0x1325, observe)?;
        self.init_command(services, 0x68BE4, 1, loop_budget, observe)?;
        if self.read(0x68BF0, 0x75638, 4)? & 0x10 != 0 {
            self.init_command(services, 0x68C0C, 1, loop_budget, observe)?;
        }
        if self.init_command(services, 0x68C20, 10, loop_budget, observe)? != 0 {
            return Ok(u32::MAX);
        }
        if self.init_command(services, 0x68C3C, 12, loop_budget, observe)? != 0 {
            return Ok(u32::MAX);
        }
        observe(Event::Sync {
            pc: 0x68C4C,
            mode: 0,
        });
        Ok(
            if self.sync_67f88(0, None, services, loop_budget, observe)? == 2 {
                0
            } else {
                u32::MAX
            },
        )
    }
    fn init_command<S: CommandServices>(
        &mut self,
        services: &mut S,
        pc: u32,
        command: u32,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        observe(Event::Command {
            pc,
            command,
            asynchronous: 0,
        });
        self.execute_684d0(
            Command {
                command,
                parameters: None,
                response: None,
                asynchronous: 0,
            },
            services,
            loop_budget,
            observe,
        )
    }
    fn clear_irqs<S: CommandServices>(
        &mut self,
        services: &mut S,
        base: u32,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<S::Error>> {
        // 688E0 and 68B14 share this exact instruction-relative hardware loop.
        self.write_device(services, base, 0x758F0, base.wrapping_add(8), 1, observe)?;
        let address = self.read(base.wrapping_add(0x10), 0x758F4, 4)?;
        let mut cause = read_device(services, base.wrapping_add(0x18), address, observe)? & 7;
        let mut iterations = 0usize;
        while cause != 0 {
            if iterations >= loop_budget {
                return Err(IoError::LoopBudget {
                    pc: base.wrapping_add(0x30),
                });
            }
            iterations = iterations.saturating_add(1);
            self.write_device(
                services,
                base.wrapping_add(0x34),
                0x758F0,
                base.wrapping_add(0x3C),
                1,
                observe,
            )?;
            self.write_device(
                services,
                base.wrapping_add(0x44),
                0x758F4,
                base.wrapping_add(0x4C),
                7,
                observe,
            )?;
            self.write_device(
                services,
                base.wrapping_add(0x54),
                0x75900,
                base.wrapping_add(0x5C),
                7,
                observe,
            )?;
            let address = self.read(base.wrapping_add(0x64), 0x758F4, 4)?;
            cause = read_device(services, base.wrapping_add(0x6C), address, observe)? & 7;
        }
        Ok(())
    }
    fn reset_status<S: CommandServices>(
        &mut self,
        services: &mut S,
        base: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<S::Error>> {
        // 68968 and 68BA4 differ only in temporary registers; all memory instructions align.
        self.store(base, 0x7590A, 1, 0, observe)?;
        let value = self.read(base.wrapping_add(4), 0x7590A, 1)?;
        self.store(base.wrapping_add(0xC), 0x75909, 1, value, observe)?;
        let address = self.read(base.wrapping_add(0x14), 0x758F0, 4)?;
        self.store(base.wrapping_add(0x1C), 0x75908, 1, 2, observe)?;
        write_device(services, base.wrapping_add(0x20), address, 0, observe)?;
        self.write_device(
            services,
            base.wrapping_add(0x28),
            0x758F4,
            base.wrapping_add(0x30),
            0,
            observe,
        )
    }
    fn timed_out<S: CommandServices>(
        &mut self,
        services: &mut S,
        base: u32,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<bool, IoError<S::Error>> {
        let now = vblank(services, base, observe)?;
        let deadline = self.read(base.wrapping_add(0xC), 0x8B9BC, 4)?;
        let expired = if (deadline as i32) < (now as i32) {
            true
        } else {
            let old = self.read(base.wrapping_add(0x24), 0x8B9C0, 4)?;
            self.store(
                base.wrapping_add(0x38),
                0x8B9C0,
                4,
                old.wrapping_add(1),
                observe,
            )?;
            (old as i32) > 0x3C0000
        };
        if !expired {
            return Ok(false);
        }
        diagnostic(observe, base.wrapping_add(0x50), 0x7C4F4, [None; 4]);
        let first = self.read(base.wrapping_add(0x58), 0x75908, 1)?;
        let second = self.read(base.wrapping_add(0x5C), 0x75909, 1)?;
        let name = self.read(base.wrapping_add(0x64), 0x8B9C4, 4)?;
        let second_name = self.read(
            base.wrapping_add(0x74),
            0x756D0u32.wrapping_add(second.wrapping_mul(4)),
            4,
        )?;
        let last = self.read(base.wrapping_add(0x7C), 0x75649, 1)?;
        let command_name = self.read(
            base.wrapping_add(0x90),
            0x75650u32.wrapping_add(last.wrapping_mul(4)),
            4,
        )?;
        let first_name = self.read(
            base.wrapping_add(0x94),
            0x756D0u32.wrapping_add(first.wrapping_mul(4)),
            4,
        )?;
        diagnostic(
            observe,
            base.wrapping_add(0x9C),
            0x7C504,
            [
                Some(name),
                Some(command_name),
                Some(first_name),
                Some(second_name),
            ],
        );
        self.flush_688dc(services, loop_budget, observe)?;
        Ok(true)
    }
    fn dispatch_wait<S: CommandServices>(
        &mut self,
        services: &mut S,
        base: u32,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<S::Error>> {
        // Source duplicate at 680DC / 687B8. This is the manual dispatcher used inside an IRQ.
        let address = self.read(base, 0x758F0, 4)?;
        let bank = read_device(services, base.wrapping_add(8), address, observe)? & 3;
        for _ in 0..loop_budget {
            let returned = self.poll_67a24(services, loop_budget, observe)?;
            if returned == 0 {
                return self.write_device(
                    services,
                    base.wrapping_add(0x90),
                    0x758F0,
                    base.wrapping_add(0x98),
                    bank,
                    observe,
                );
            }
            if returned & 4 != 0 {
                let target = self.read(base.wrapping_add(0x34), 0x75630, 4)?;
                if target != 0 {
                    let status = self.read(base.wrapping_add(0x44), 0x75909, 1)?;
                    callback(
                        services,
                        self,
                        base.wrapping_add(0x4C),
                        target,
                        status,
                        0x8B9AC,
                        observe,
                    )?;
                }
            }
            if returned & 2 != 0 {
                let target = self.read(base.wrapping_add(0x64), 0x7562C, 4)?;
                if target != 0 {
                    let status = self.read(base.wrapping_add(0x74), 0x75908, 1)?;
                    callback(
                        services,
                        self,
                        base.wrapping_add(0x7C),
                        target,
                        status,
                        0x8B9A4,
                        observe,
                    )?;
                }
            }
        }
        Err(IoError::LoopBudget {
            pc: base.wrapping_add(0x14),
        })
    }
    fn copy_output<E>(
        &self,
        response: Option<Response<'_>>,
        read_pc: u32,
        store_pc: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<E>> {
        let Some(response) = response else {
            return Ok(());
        };
        for offset in 0..8u32 {
            let value = self.read(read_pc, 0x8B9A4u32.wrapping_add(offset), 1)? as u8;
            let address = response.address.wrapping_add(offset);
            if sdk_address(address) {
                return Err(CommandStorageError::ExternalPayloadAlias {
                    pc: store_pc,
                    address,
                }
                .into());
            }
            if address == 0 {
                return Err(CommandStorageError::NullAddress {
                    pc: store_pc,
                    address,
                }
                .into());
            }
            let slot = response.bytes.get_mut(offset as usize).ok_or(
                CommandStorageError::InvalidOffset {
                    pc: store_pc,
                    address,
                    width: 1,
                },
            )?;
            let before = [*slot, None, None, None];
            *slot = Some(value);
            observe(Event::Store(Store {
                pc: store_pc,
                address,
                width: 1,
                before,
                after: [Some(value), None, None, None],
            }));
        }
        Ok(())
    }
}
fn parameter<E>(
    parameters: Option<Parameters<'_>>,
    pc: u32,
    offset: u32,
) -> Result<u8, IoError<E>> {
    let address = parameters.map_or(offset, |p| p.address().wrapping_add(offset));
    parameter_byte(parameters, pc, offset)?.ok_or_else(|| {
        CommandStorageError::MissingBytes {
            pc,
            address,
            width: 1,
            bytes: [None; 4],
        }
        .into()
    })
}
fn parameter_byte<E>(
    parameters: Option<Parameters<'_>>,
    pc: u32,
    offset: u32,
) -> Result<Option<u8>, IoError<E>> {
    let parameters = parameters.ok_or(CommandStorageError::NullAddress { pc, address: 0 })?;
    let address = parameters.address().wrapping_add(offset);
    if !matches!(
        parameters,
        Parameters::Local(_) | Parameters::LocalPartial(_)
    ) && sdk_address(address)
    {
        return Err(CommandStorageError::ExternalPayloadAlias { pc, address }.into());
    }
    if !matches!(
        parameters,
        Parameters::Local(_) | Parameters::LocalPartial(_)
    ) && address == 0
    {
        return Err(CommandStorageError::NullAddress { pc, address }.into());
    }
    parameters.byte(offset as usize).ok_or_else(|| {
        CommandStorageError::InvalidOffset {
            pc,
            address,
            width: 1,
        }
        .into()
    })
}
fn sdk_address(address: u32) -> bool {
    (super::GLOBAL_BASE..super::GLOBAL_END).contains(&address)
        || (super::WORK_BASE..super::WORK_END).contains(&address)
        || (0x74C44..0x75044).contains(&address)
        || (0x759FC..0x75A1C).contains(&address)
}
fn diagnostic(observe: &mut dyn FnMut(Event), pc: u32, format: u32, args: [Option<u32>; 4]) {
    observe(Event::Diagnostic { pc, format, args });
}
fn vblank<S: CommandServices>(
    services: &mut S,
    pc: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, IoError<S::Error>> {
    let value = services
        .vblank_60ebc(pc)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::VBlankRead { pc, value });
    Ok(value)
}
fn depth<S: CommandServices>(
    services: &mut S,
    pc: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u16, IoError<S::Error>> {
    let value = services
        .depth_5de20(pc)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::Depth { pc, value });
    Ok(value)
}
fn progress<S: CommandServices>(
    services: &mut S,
    sdk: &mut SdkCd,
    pc: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<S::Error>> {
    services
        .wait_progress(sdk, pc, observe)
        .map_err(|error| IoError::Device { pc, error })
}
fn write_word<S: CommandServices>(
    services: &mut S,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<S::Error>> {
    services
        .write32(pc, address, value)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::WriteWord { pc, address, value });
    Ok(())
}
