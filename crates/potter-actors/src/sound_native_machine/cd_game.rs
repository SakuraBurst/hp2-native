//! Native game CD callbacks and real sector DMA on shared context/storage/kernel owners.
mod archive;
mod background;
mod chunk;
mod construction;
mod loader;
mod record;
mod timed_wait;
pub use loader::LoadError as SpsxLoadError;
#[cfg(test)]
mod tests;
use super::*;
use crate::sound_cd_complete::{self as complete, CdDevice};
use crate::sound_cd_storage::{self as storage, Storage};
use crate::sound_context_init::ContextInitState;
use crate::sound_context_owner::SoundContextOwner;
use crate::sound_loader_storage::LoaderStorage;
use crate::sound_native_cd::{self as native, DmaDestination};
use crate::sound_sdk_cd::{self as sdk, CommandServices, InterruptServices, SdkCd, SectorServices};

/// Exact reached CD SDK entry points. Each operation runs its original helper on retained state.
pub enum CdCall<'a> {
    /// Source `10DA4 -> 6292C(6, 7DD20, 7DD58)` on the actual main-archive owner.
    /// Position byte validity and the mutable response buffer are retained across the call.
    ArchiveReadStart,
    /// Source10C68 mode14 call with local80 byte and actual7DD58 response owner.
    ArchiveSetMode,
    /// `4D1C8` on the actual descriptor, first queue and CD dispatch service.
    Request {
        /// Actual loader or stream descriptor address.
        descriptor: u32,
        /// Original read-request scalar arguments.
        input: crate::sound_read_request::ReadInput,
    },
    /// `626BC`, waiting for ACK but not its later completion response.
    Ack {
        /// Original command argument.
        command: u32,
        /// Actual nullable parameter bytes.
        parameters: Option<sdk::Parameters<'a>>,
    },
    /// `627F8`, whose final command is asynchronous.
    Async {
        /// Original command argument.
        command: u32,
        /// Actual nullable parameter bytes.
        parameters: Option<sdk::Parameters<'a>>,
    },
    /// `6292C`, including its final completion wait.
    Complete {
        /// Original command argument.
        command: u32,
        /// Actual nullable parameter bytes.
        parameters: Option<sdk::Parameters<'a>>,
    },
    /// `65F7C` / `67F88` with a null response destination.
    Sync(u32),
    /// `666AC` / `688DC`, clearing actual pending controller causes.
    Flush,
    /// `659CC`, the actual SDK status byte without progress.
    Status,
    /// `659DC`, the actual SDK mode byte without progress.
    Mode,
    /// `60DDC`, replacing the sector callback and returning the old pointer.
    SectorCallback(u32),
    /// `60B44`, replacing the completion callback and returning the old pointer.
    CompletionCallback(u32),
}
/// Borrowed actual owners for the internal native MODE1 path.
pub(crate) struct SpsxOwners<'a, T> {
    pub(crate) context: &'a mut SoundContextOwner,
    pub(crate) loader: &'a mut LoaderStorage,
    pub(crate) allocator: &'a mut crate::sound_spu_allocator::SpuAllocator,
    pub(crate) resource: Option<&'a mut T>,
}
/// Scalar original arguments plus a finite host execution cap.
pub(crate) struct SpsxInput {
    pub(crate) load: crate::sound_spsx_load::LoadInput,
    pub(crate) parameter_address: u32,
    pub(crate) budget: usize,
}
pub(crate) struct IoOwners<'a> {
    pub(crate) context: &'a mut SoundContextOwner,
    pub(crate) loader: &'a mut LoaderStorage,
    pub(crate) sdk: &'a mut crate::sound_sdk_transfer::SdkTransfer,
    pub(crate) voices: &'a mut crate::sound_voice_init::SoundVoiceInit,
}
pub(crate) enum IoCall {
    Transfer {
        pc: u32,
        context: u32,
        input: crate::sound_transfer::Input,
    },
    BeginTiming(crate::sound_spu_cursor::InitialOwedSamples),
    Samples(u64),
    VBlank,
    VSync(u32),
    Progress,
    Deferred,
    Background,
    Service(u32),
}
struct Outer<'a> {
    irq: &'a mut interrupt::Isr,
    dma_irq: &'a mut kernel_dma::Isr,
    game: &'a mut GameClock,
}
struct Hardware<'a> {
    registers: &'a mut Registers,
    kernel: &'a mut KernelState,
    services: &'a mut NativeServices,
    previous_timer: u32,
    limits: vsync::Limits,
    events: &'a RefCell<Vec<Event>>,
    budget: usize,
    outer: Option<Outer<'a>>,
    dma: Option<dma::Parts<'a>>,
}
struct Sink<'a, S> {
    sound: &'a mut S,
    archive: Option<&'a mut crate::startup_archive_state::State>,
}
impl<S: dma::StorageSource> DmaDestination for Sink<'_, S> {
    type Error = Error;
    fn write_cd_bytes(&mut self, address: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        if let Some(archive) = self.archive.as_mut()
            && archive
                .owns_dma(address, bytes.len())
                .map_err(|e| Error::Archive(Box::new(e)))?
        {
            if self.sound.overlaps_cpu(address, bytes.len()) {
                return Err(Error::Archive(Box::new(crate::ActorError::Range(
                    "archive DMA destination aliases sound CPU storage".into(),
                ))));
            }
            archive
                .write_dma(address, bytes)
                .map_err(|e| Error::Archive(Box::new(e)))?;
            return Ok(());
        }
        self.sound
            .write_cpu(address, 0x6B5BC, bytes)
            .map_err(Error::CdStorage)
    }
}
impl Hardware<'_> {
    fn progress<S: dma::StorageSource>(
        &mut self,
        sdk: &mut SdkCd,
        context: &mut ContextInitState,
        storage: &mut S,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<native::Progress, Error> {
        if self.dma.is_some() {
            dma::progress_payload(self.registers, self.events)?;
        }
        let dpcr = self.registers.read_word(0, DPCR)?;
        let cd = self.registers.cd.as_mut().ok_or(Error::CdLifecycle)?;
        let dma = cd.dma_progress(
            dpcr,
            &mut Sink {
                sound: storage,
                archive: self.registers.archive.as_mut(),
            },
        );
        // A failed CPU write retains the actual DMA store prefix before returning its typed error.
        let result = match dma {
            Ok(native::DmaProgress::Idle) => cd.progress().map(|p| (p, None)).map_err(Error::Cd),
            Ok(native::DmaProgress::Blocked) => Ok((native::Progress::Idle, None)),
            Ok(native::DmaProgress::Completed(token)) => cd
                .dma_consume(token)
                .map(|transfer| (native::Progress::Idle, Some(transfer)))
                .map_err(Error::Dma3),
            Err(native::DmaError::Channel(e)) => Err(Error::Dma3(e)),
            Err(native::DmaError::Destination(e)) => Err(e),
        };
        self.registers.cd_observe(self.events);
        let (result, completed) = result?;
        if let Some(transfer) = completed {
            let control = self.registers.dicr_control.ok_or(Error::Register {
                pc: 0,
                address: DICR,
            })?;
            let old = dma_signal(control, self.registers.dma_flags);
            if control & (1 << 19) != 0 {
                self.registers.dma_flags |= 1 << 3;
            }
            if !old && dma_signal(control, self.registers.dma_flags) {
                self.registers.pending |= 8;
            }
            self.events.borrow_mut().push(Event::Dma3Latched {
                transfer,
                flags: self.registers.dma_flags,
                pending: self.registers.pending,
            });
        }
        self.dispatch_pending(sdk, context, storage, observe)?;
        Ok(result)
    }
    fn dispatch_pending<S: dma::StorageSource>(
        &mut self,
        sdk: &mut SdkCd,
        context: &mut ContextInitState,
        storage: &mut S,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        if self.kernel.half(0x7398A).map_err(|_| Error::Resource)? != 0
            || !self.services.dispatch_enabled()
            || self
                .registers
                .mask
                .is_none_or(|mask| mask & self.registers.pending == 0)
        {
            return Ok(());
        }
        let outer = self.outer.as_mut().ok_or(Error::Lifecycle)?;
        let mut callbacks = GameCallbacks {
            sdk,
            context,
            storage,
            previous_timer: self.previous_timer,
            limits: self.limits,
            budget: self.budget,
            observe,
            dma: self.dma.as_mut().map(dma::Parts::reborrow),
        };
        let mut view = KernelView {
            dma_irq: outer.dma_irq,
            core: KernelCore {
                services: self.services,
                registers: self.registers,
                game: outer.game,
                events: self.events,
                callbacks: &mut callbacks,
            },
        };
        outer
            .irq
            .run(self.kernel, &mut view, 32, |e| {
                self.events.borrow_mut().push(Event::Interrupt(e))
            })
            .map_err(|e| Error::Interrupt(Box::new(e)))?;
        Ok(())
    }
    fn advance_samples<S: dma::StorageSource>(
        &mut self,
        sdk: &mut SdkCd,
        context: &mut ContextInitState,
        storage: &mut S,
        samples: u64,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        let current = self
            .registers
            .spu
            .current_epoch()
            .ok_or(Error::Spu(spu::Error::TimingNotEnabled))?;
        current
            .checked_add(samples)
            .ok_or(Error::Clock(clock::Error::Exhausted))?;
        self.dispatch_pending(sdk, context, storage, observe)?;
        for offset in 0..samples {
            let sample = current.wrapping_add(offset).wrapping_add(1);
            if self.registers.physical_io {
                self.events.borrow_mut().push(Event::PhysicalIo { sample });
                self.progress(sdk, context, storage, observe)?;
            }
            let before = self.registers.spu.irq_flag();
            let result = self.registers.spu.step_sample();
            // Even a later failing voice cannot undo an earlier decode's hardware edge.
            if before == Some(false) && self.registers.spu.irq_flag() == Some(true) {
                self.registers.pending |= 1 << 9;
                self.events.borrow_mut().push(Event::SpuLatched {
                    sample,
                    pending: self.registers.pending,
                });
            }
            let report = result.map_err(Error::Spu)?;
            self.events.borrow_mut().push(Event::SpuSample {
                epoch: report.epoch,
            });
            // Deliver on the same owners before the next sample, so IRQ acknowledge and
            // later RAM/register writes affect only subsequent device work.
            self.dispatch_pending(sdk, context, storage, observe)?;
        }
        Ok(())
    }
    fn advance_vblank<S: dma::StorageSource>(
        &mut self,
        sdk: &mut SdkCd,
        context: &mut ContextInitState,
        storage: &mut S,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        let graphics = super::loading_gpu_dma::GraphicsInterval::capture(self.registers);
        let current = self
            .registers
            .spu
            .current_epoch()
            .ok_or(Error::Spu(spu::Error::TimingNotEnabled))?;
        let lines = self
            .registers
            .clock
            .lines_until_vblank()
            .map_err(Error::Clock)?;
        let projection = self
            .registers
            .sample_pacing
            .project(current, lines)
            .map_err(Error::Clock)?;
        self.advance_samples(
            sdk,
            context,
            storage,
            projection.target().saturating_sub(current),
            observe,
        )?;
        let completed = self
            .registers
            .spu
            .current_epoch()
            .ok_or(Error::Spu(spu::Error::TimingNotEnabled))?;
        self.registers
            .sample_pacing
            .commit(projection, completed)
            .map_err(Error::Clock)?;
        let edge = self
            .registers
            .clock
            .advance_to_vblank()
            .map_err(Error::Clock)?;
        self.registers
            .mixer
            .render(735, &self.registers.spu, &mut self.registers.pcm);
        self.events.borrow_mut().push(Event::VBlank {
            ordinal: edge.ordinal(),
            lines: edge.lines(),
        });
        self.registers.clock.consume(edge).map_err(Error::Clock)?;
        self.registers.pending |= 1;
        super::loading_gpu_dma::advance_raster_graphics(
            self.registers,
            self.events,
            graphics,
            lines,
        )?;
        self.dispatch_pending(sdk, context, storage, observe)?;
        super::pad::vblank(self.registers, self.events)
    }
}
struct GameCallbacks<'a, S> {
    sdk: &'a mut SdkCd,
    context: &'a mut ContextInitState,
    storage: &'a mut S,
    previous_timer: u32,
    limits: vsync::Limits,
    budget: usize,
    observe: &'a mut dyn FnMut(sdk::Event),
    dma: Option<dma::Parts<'a>>,
}
impl<S: dma::StorageSource> CallbackService for GameCallbacks<'_, S> {
    fn invoke(
        &mut self,
        pc: u32,
        address: u32,
        kernel: &mut KernelState,
        registers: &mut Registers,
        services: &mut NativeServices,
        events: &RefCell<Vec<Event>>,
    ) -> Result<(), Error> {
        if address == 0x10968 {
            return super::archive::complete(registers);
        }
        if address == 0x4D840 {
            let transfer = self.dma.as_mut().ok_or(Error::Callback { pc, address })?;
            return super::spu_irq::invoke(self.context, transfer.sdk, registers, events);
        }
        if address == 0x6E574 {
            let transfer = self.dma.as_mut().ok_or(Error::Callback { pc, address })?;
            return dma::complete_chunks(
                dma::CompleteParts {
                    transfer: transfer.reborrow(),
                    context: self.context,
                    registers,
                    services,
                    events,
                },
                self.storage,
            );
        }
        if address != 0x68DF4 {
            return Err(Error::Callback { pc, address });
        }
        let mut hardware = Hardware {
            registers,
            kernel,
            services,
            previous_timer: self.previous_timer,
            limits: self.limits,
            events,
            budget: self.budget,
            outer: None,
            dma: self.dma.as_mut().map(dma::Parts::reborrow),
        };
        let mut scope = Scope {
            hardware: &mut hardware,
            context: self.context,
            storage: self.storage,
        };
        self.sdk
            .interrupt_68df4(&mut scope, self.budget, self.observe)
            .map_err(|e| Error::SdkCd(Box::new(e)))?;
        Ok(())
    }
}
struct Scope<'a, 'b, S> {
    hardware: &'a mut Hardware<'b>,
    context: &'a mut ContextInitState,
    storage: &'a mut S,
}
impl<S: dma::StorageSource> sdk::Device for Scope<'_, '_, S> {
    type Error = Error;
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, Error> {
        self.hardware.registers.cd_read(pc, address)
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Error> {
        self.hardware
            .registers
            .cd_write(pc, address, value, self.hardware.events)
    }
}
impl<S: dma::StorageSource> InterruptServices for Scope<'_, '_, S> {
    fn callback(
        &mut self,
        sdk: &mut SdkCd,
        pc: u32,
        target: u32,
        status: u32,
        _: u32,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), Error> {
        if target == 0x108C4 {
            return archive::sector(
                sdk,
                self.hardware,
                self.context,
                self.storage,
                status,
                observe,
            );
        }
        let events = self.hardware.events;
        let mut device = GameDevice {
            sdk,
            hardware: self.hardware,
            observe,
        };
        let mut game_observe = |e| events.borrow_mut().push(Event::CdGame(e));
        let result = match target {
            0x4CDB0 => complete::callback_4cdb0(
                self.context,
                status,
                self.storage,
                &mut device,
                &mut game_observe,
            ),
            0x4CE14 => complete::callback_4ce14(
                self.context,
                status,
                self.storage,
                &mut device,
                &mut game_observe,
            ),
            _ => {
                return Err(Error::Callback {
                    pc,
                    address: target,
                });
            }
        };
        result.map_err(|e| Error::CdGame(Box::new(e)))
    }
}
impl<S: dma::StorageSource> CommandServices for Scope<'_, '_, S> {
    fn vblank_60ebc(&mut self, _: u32) -> Result<u32, Error> {
        let hw = &mut self.hardware;
        vsync::query_counter(
            hw.previous_timer,
            &mut cd::ClockView {
                registers: hw.registers,
                kernel: hw.kernel,
            },
            hw.limits,
            |e| hw.events.borrow_mut().push(Event::CdVsync(e)),
        )
        .map_err(|e| Error::CdVsync(Box::new(e)))
    }
    fn depth_5de20(&mut self, pc: u32) -> Result<u16, Error> {
        self.hardware
            .kernel
            .half(0x7398A)
            .map_err(|_| Error::Register {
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
        self.hardware
            .progress(sdk, self.context, self.storage, observe)
            .map(|_| ())
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error> {
        if matches!(address, 0x1F8010B0 | 0x1F8010B4 | 0x1F8010B8) {
            let result = self
                .hardware
                .registers
                .cd
                .as_mut()
                .ok_or(Error::CdLifecycle)?
                .dma_write_word(pc, address, value)
                .map_err(Error::Dma3);
            self.hardware.registers.cd_observe(self.hardware.events);
            result
        } else {
            self.hardware
                .registers
                .write_word(pc, address, value)
                .map(|_| ())
        }
    }
}
impl<S: dma::StorageSource> SectorServices for Scope<'_, '_, S> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        if matches!(address, 0x1F8010B0 | 0x1F8010B4 | 0x1F8010B8) {
            self.hardware
                .registers
                .cd
                .as_ref()
                .ok_or(Error::CdLifecycle)?
                .dma_read_word(address)
                .map_err(Error::Dma3)
        } else {
            self.hardware.registers.read_word(pc, address)
        }
    }
}
struct GameDevice<'a, 'b> {
    sdk: &'a mut SdkCd,
    hardware: &'a mut Hardware<'b>,
    observe: &'a mut dyn FnMut(sdk::Event),
}
impl<S: dma::StorageSource> CdDevice<S> for GameDevice<'_, '_> {
    type Error = Error;
    fn call(
        &mut self,
        _: u32,
        call: complete::CdCall,
        context: &mut ContextInitState,
        storage: &mut S,
        _: &mut dyn FnMut(complete::Event),
    ) -> Result<(), Error> {
        let budget = self.hardware.budget;
        let mut scope = Scope {
            hardware: self.hardware,
            context,
            storage,
        };
        match call {
            complete::CdCall::Call61A4C { destination, words } => {
                self.sdk
                    .sector_61a4c(destination, words, &mut scope, budget, self.observe)
                    .map_err(|e| Error::SdkCd(Box::new(e)))?;
            }
            complete::CdCall::Call60Ddc { callback } => {
                self.sdk
                    .callback_60ddc(callback, self.observe)
                    .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e))))?;
            }
            complete::CdCall::Call60B44 { callback } => {
                self.sdk
                    .callback_60b44(callback, self.observe)
                    .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e))))?;
            }
            complete::CdCall::Call627F8 { command } => {
                self.sdk
                    .command_627f8(
                        command,
                        None,
                        &mut sdk::CommandBackend {
                            services: &mut scope,
                            loop_budget: budget,
                        },
                        self.observe,
                    )
                    .map_err(|e| Error::CdWrapper(Box::new(e)))?;
            }
        }
        Ok(())
    }
}
fn call<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    call: CdCall<'_>,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<Option<u32>, Error> {
    if matches!(call, CdCall::ArchiveSetMode) {
        return archive::set_mode(sdk, hardware, context, storage, observe).map(Some);
    }
    if matches!(call, CdCall::ArchiveReadStart) {
        return archive::start(sdk, hardware, context, storage, observe).map(Some);
    }
    if let CdCall::Request { descriptor, input } = call {
        return request(sdk, hardware, context, storage, descriptor, input, observe).map(Some);
    }
    let budget = hardware.budget;
    let mut scope = Scope {
        hardware,
        context,
        storage,
    };
    let mut backend = sdk::CommandBackend {
        services: &mut scope,
        loop_budget: budget,
    };
    match call {
        CdCall::ArchiveReadStart | CdCall::ArchiveSetMode => Err(Error::Lifecycle),
        CdCall::Request { .. } => Err(Error::Lifecycle),
        CdCall::Ack {
            command,
            parameters,
        } => sdk
            .command_626bc(command, parameters, None, &mut backend, observe)
            .map(Some)
            .map_err(|e| Error::CdWrapper(Box::new(e))),
        CdCall::Async {
            command,
            parameters,
        } => sdk
            .command_627f8(command, parameters, &mut backend, observe)
            .map(Some)
            .map_err(|e| Error::CdWrapper(Box::new(e))),
        CdCall::Complete {
            command,
            parameters,
        } => sdk
            .command_6292c(command, parameters, None, &mut backend, observe)
            .map(Some)
            .map_err(|e| Error::CdWrapper(Box::new(e))),
        CdCall::Sync(mode) => sdk
            .sync_67f88(mode, None, &mut scope, budget, observe)
            .map(Some)
            .map_err(|e| Error::SdkCd(Box::new(e))),
        CdCall::Flush => {
            sdk.flush_688dc(&mut scope, budget, observe)
                .map_err(|e| Error::SdkCd(Box::new(e)))?;
            Ok(None)
        }
        CdCall::Status => sdk
            .status_659cc()
            .map(Some)
            .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e)))),
        CdCall::Mode => sdk
            .mode_659dc()
            .map(Some)
            .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e)))),
        CdCall::SectorCallback(value) => sdk
            .callback_60ddc(value, observe)
            .map(Some)
            .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e)))),
        CdCall::CompletionCallback(value) => sdk
            .callback_60b44(value, observe)
            .map(Some)
            .map_err(|e| Error::SdkCd(Box::new(sdk::IoError::Storage(e)))),
    }
}

struct Shared<'a, S> {
    storage: &'a RefCell<&'a mut S>,
}
impl<S: dma::StorageSource> crate::sound_cd_dispatch::DescriptorLookup for Shared<'_, S> {
    type Error = storage::Error;
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error> {
        self.storage
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .descriptor_word(descriptor, offset, pc)
    }
    fn buffer_serial(&self, buffer: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        self.storage
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .buffer_word(buffer, 0x20, pc)
    }
}
struct Descriptor<'a, S> {
    storage: &'a RefCell<&'a mut S>,
    address: u32,
}
impl<S: dma::StorageSource> crate::sound_read_request::ReadDescriptor for Descriptor<'_, S> {
    type Error = storage::Error;
    fn guest_base(&self) -> u32 {
        self.address
    }
    fn word(&self, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        self.storage
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .descriptor_word(self.address, offset, pc)
    }
}
struct DispatchPlatform<'a, 'b, S> {
    sdk: &'a mut SdkCd,
    hardware: &'a mut Hardware<'b>,
    storage: &'a RefCell<&'a mut S>,
    observe: &'a mut dyn FnMut(sdk::Event),
}
impl<S: dma::StorageSource> crate::sound_cd_dispatch::CdPlatform for DispatchPlatform<'_, '_, S> {
    type Error = Error;
    fn call(
        &mut self,
        _: u32,
        offered: crate::sound_cd_dispatch::CdCall,
        context: &mut ContextInitState,
        _: &mut dyn FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<u32, Error> {
        use crate::sound_cd_dispatch::CdCall as D;
        let mut storage = self
            .storage
            .try_borrow_mut()
            .map_err(|_| Error::CdStorage(storage::Error::BorrowConflict))?;
        // Borrow all four actual bytes. Setloc copies D3 with its validity; only the first
        // three bytes are sent to the device, where a value is required.
        let bytes = context
            .context()
            .bytes()
            .get(0xD0..0xD4)
            .unwrap_or(&[])
            .to_vec();
        let call = match offered {
            D::Call60Ddc { argument } => CdCall::SectorCallback(argument),
            D::Call666Ac => CdCall::Flush,
            D::Call627F8 { command, position } => CdCall::Async {
                command,
                parameters: position.map(|_| sdk::Parameters::Partial {
                    address: context.global_context().wrapping_add(0xD0),
                    bytes: &bytes,
                }),
            },
            D::Call65F7c {
                command,
                argument: 0,
            } => CdCall::Sync(command),
            D::Call65F7c { .. } => return Err(Error::Resource),
            D::Call60B44 { callback } => CdCall::CompletionCallback(callback),
        };
        // 4CE8C only consumes the Sync result. Its other calls have ignored returns.
        super::cd_game::call(
            self.sdk,
            self.hardware,
            context,
            &mut **storage,
            call,
            self.observe,
        )
        .map(|v| v.unwrap_or(0))
    }
}
fn request<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    address: u32,
    input: crate::sound_read_request::ReadInput,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<u32, Error> {
    let events = hardware.events;
    let storage = RefCell::new(storage);
    let descriptor = Descriptor {
        storage: &storage,
        address,
    };
    let mut dispatch = crate::sound_cd_dispatch::NativeCdDispatch::new(
        Shared { storage: &storage },
        DispatchPlatform {
            sdk,
            hardware,
            storage: &storage,
            observe,
        },
    );
    crate::sound_read_request::request(context, &descriptor, input, &mut dispatch, |e| {
        events.borrow_mut().push(Event::CdReadContext(e))
    })
    .map_err(|e| Error::CdRequest(Box::new(e)))
}
pub(crate) struct RecordOwners<'a> {
    pub(crate) io: IoOwners<'a>,
    pub(crate) driver: &'a mut crate::sound_native_driver::Driver,
}
pub(crate) struct RecordInput<'a> {
    pub(crate) record: crate::sound_native_record::NativeConstructInput<'a>,
    pub(crate) parameter_address: u32,
    pub(crate) budget: usize,
}
impl Machine {
    pub(crate) fn construct_record(
        &mut self,
        owners: RecordOwners<'_>,
        clock: &mut vsync::State,
        limits: vsync::Limits,
        input: RecordInput<'_>,
        observe: &mut dyn FnMut(crate::sound_mode1::Store),
    ) -> Result<crate::sound_mode1::ConstructOutcome, crate::sound_native_table::StartError<Error>>
    {
        use crate::sound_native_table::StartError;
        let identity = owners.io.context.core().identity();
        if !self
            .context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
            || !owners.io.sdk.belongs_to(identity)
            || !owners.io.voices.belongs_to(identity)
            || !owners.io.loader.belongs_to(identity)
            || owners
                .driver
                .check_context(owners.io.context.core())
                .is_err()
        {
            return Err(StartError::Native(Error::ForeignSoundOwner));
        }
        if !self.initialized || self.terminal || self.registers.cd.is_none() {
            return Err(StartError::Native(Error::CdLifecycle));
        }
        let result = storage::with_native_storage(
            owners.io.context,
            owners.io.loader,
            |context, storage| {
                let mut hardware = Hardware {
                    registers: &mut self.registers,
                    kernel: &mut self.kernel,
                    services: &mut self.services,
                    previous_timer: clock.previous_timer(),
                    limits,
                    events: &self.events,
                    budget: input.budget,
                    outer: Some(Outer {
                        irq: &mut self.irq,
                        dma_irq: &mut self.dma_irq,
                        game: &mut self.game,
                    }),
                    dma: Some(dma::Parts {
                        state: &mut self.dma_state,
                        sdk: owners.io.sdk,
                        voices: owners.io.voices,
                    }),
                };
                record::run(
                    &mut self.cd_sdk,
                    &mut hardware,
                    record::Parts {
                        context,
                        storage,
                        driver: owners.driver,
                    },
                    input.record,
                    input.parameter_address,
                    observe,
                )
                .map_err(StartError::Constructor)
            },
        )
        .map_err(|error| StartError::Native(Error::CdStorage(error)))
        .and_then(|r| r);
        self.terminal |= result.is_err();
        result
    }

    pub(crate) fn io_operation(
        &mut self,
        owners: IoOwners<'_>,
        clock: &mut vsync::State,
        limits: vsync::Limits,
        budget: usize,
        operation: IoCall,
    ) -> Result<Option<u32>, Error> {
        let identity = owners.context.core().identity();
        if !self
            .context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
            || !owners.sdk.belongs_to(identity)
            || !owners.voices.belongs_to(identity)
        {
            return Err(Error::ForeignSoundOwner);
        }
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        if !owners.loader.belongs_to(owners.context.core().identity()) {
            return Err(Error::ForeignSoundOwner);
        }
        if self.registers.cd.is_none() {
            return Err(Error::CdLifecycle);
        }
        let result =
            storage::with_native_storage(owners.context, owners.loader, |context, storage| {
                let mut hardware = Hardware {
                    registers: &mut self.registers,
                    kernel: &mut self.kernel,
                    services: &mut self.services,
                    previous_timer: clock.previous_timer(),
                    limits,
                    events: &self.events,
                    budget,
                    outer: Some(Outer {
                        irq: &mut self.irq,
                        dma_irq: &mut self.dma_irq,
                        game: &mut self.game,
                    }),
                    dma: Some(dma::Parts {
                        state: &mut self.dma_state,
                        sdk: owners.sdk,
                        voices: owners.voices,
                    }),
                };
                match operation {
                    IoCall::Transfer {
                        pc,
                        context: address,
                        input,
                    } => crate::sound_chunk_service::Owner::call(
                        &mut chunk::Owner {
                            sdk: &mut self.cd_sdk,
                            hardware: &mut hardware,
                            context,
                            storage,
                        },
                        pc,
                        crate::sound_chunk_service::Call::Transfer4C948 {
                            context: address,
                            chunk: input.chunk,
                            source: input.source,
                            destination: input.destination,
                            amount: input.bytes,
                        },
                    )
                    .map(Some),
                    IoCall::BeginTiming(owed) => {
                        hardware
                            .registers
                            .spu
                            .begin_timing(owed)
                            .map_err(Error::Spu)?;
                        self.events
                            .borrow_mut()
                            .push(Event::SpuTimingStarted { owed });
                        Ok(None)
                    }
                    IoCall::Samples(samples) => hardware
                        .advance_samples(&mut self.cd_sdk, context, storage, samples, &mut |e| {
                            self.events.borrow_mut().push(Event::SdkCd(e));
                        })
                        .map(|_| None),
                    IoCall::VBlank => hardware
                        .advance_vblank(&mut self.cd_sdk, context, storage, &mut |e| {
                            self.events.borrow_mut().push(Event::SdkCd(e));
                        })
                        .map(|_| None),
                    IoCall::VSync(argument) => timed_wait::run(
                        clock,
                        &mut hardware,
                        &mut self.cd_sdk,
                        context,
                        storage,
                        argument,
                    )
                    .map(Some),
                    IoCall::Progress => hardware
                        .progress(&mut self.cd_sdk, context, storage, &mut |e| {
                            self.events.borrow_mut().push(Event::SdkCd(e))
                        })
                        .map(|_| None),
                    IoCall::Deferred => chunk::Owner {
                        sdk: &mut self.cd_sdk,
                        hardware: &mut hardware,
                        context,
                        storage,
                    }
                    .deferred()
                    .map(|_| None),
                    IoCall::Background => {
                        background::run(&mut self.cd_sdk, &mut hardware, context, storage)
                            .map(|_| None)
                    }
                    IoCall::Service(address) => crate::sound_chunk_service::service(
                        &mut chunk::Owner {
                            sdk: &mut self.cd_sdk,
                            hardware: &mut hardware,
                            context,
                            storage,
                        },
                        address,
                        |e| self.events.borrow_mut().push(Event::ChunkService(e)),
                    )
                    .map(Some)
                    .map_err(|e| Error::ChunkService(Box::new(e))),
                }
            })
            .map_err(Error::CdStorage)
            .and_then(|r| r);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn load_spsx<T: crate::sound_spsx_load::OrdinaryResourceTable>(
        &mut self,
        owners: SpsxOwners<'_, T>,
        clock: &mut vsync::State,
        limits: vsync::Limits,
        input: SpsxInput,
        observe: &mut dyn FnMut(crate::sound_spsx_load::Event),
    ) -> Result<u32, SpsxLoadError<T::Error>> {
        let identity = owners.context.core().identity();
        if !self
            .context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
            || !owners.loader.belongs_to(identity)
            || !owners.allocator.belongs_to(identity)
        {
            return Err(SpsxLoadError::NativeCd(Error::ForeignSoundOwner));
        }
        if !self.initialized || self.terminal || self.registers.cd.is_none() {
            return Err(SpsxLoadError::NativeCd(Error::CdLifecycle));
        }
        let result =
            storage::with_native_storage(owners.context, owners.loader, |context, storage| {
                let mut hardware = Hardware {
                    registers: &mut self.registers,
                    kernel: &mut self.kernel,
                    services: &mut self.services,
                    previous_timer: clock.previous_timer(),
                    limits,
                    events: &self.events,
                    budget: input.budget,
                    dma: None,
                    outer: Some(Outer {
                        irq: &mut self.irq,
                        dma_irq: &mut self.dma_irq,
                        game: &mut self.game,
                    }),
                };
                loader::run(
                    &mut self.cd_sdk,
                    &mut hardware,
                    loader::LoadParts {
                        context,
                        storage,
                        allocator: owners.allocator,
                        resource: owners.resource,
                    },
                    loader::Input {
                        load: input.load,
                        parameter_address: input.parameter_address,
                    },
                    observe,
                )
            })
            .map_err(|e| SpsxLoadError::NativeCd(Error::CdStorage(e)))
            .and_then(|r| r);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn cd_operation(
        &mut self,
        owner: &mut SoundContextOwner,
        loader: &mut LoaderStorage,
        clock: &mut vsync::State,
        limits: vsync::Limits,
        budget: usize,
        operation: Option<CdCall<'_>>,
    ) -> Result<Option<u32>, Error> {
        let identity = owner.core().identity();
        if !self
            .context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
            || !loader.belongs_to(identity)
        {
            return Err(Error::ForeignSoundOwner);
        }
        if !self.initialized || self.terminal || self.registers.cd.is_none() {
            return Err(Error::CdLifecycle);
        }
        let result =
            storage::with_native_storage(owner, loader, |context, storage: &mut Storage<'_>| {
                let mut hardware = Hardware {
                    registers: &mut self.registers,
                    kernel: &mut self.kernel,
                    services: &mut self.services,
                    previous_timer: clock.previous_timer(),
                    limits,
                    events: &self.events,
                    budget,
                    dma: None,
                    outer: Some(Outer {
                        irq: &mut self.irq,
                        dma_irq: &mut self.dma_irq,
                        game: &mut self.game,
                    }),
                };
                let mut observe = |e| self.events.borrow_mut().push(Event::SdkCd(e));
                if let Some(operation) = operation {
                    call(
                        &mut self.cd_sdk,
                        &mut hardware,
                        context,
                        storage,
                        operation,
                        &mut observe,
                    )
                } else {
                    hardware
                        .progress(&mut self.cd_sdk, context, storage, &mut observe)
                        .map(|_| None)
                }
            })
            .map_err(Error::CdStorage)
            .and_then(|r| r);
        self.terminal |= result.is_err();
        result
    }
}

impl Machine {
    /// Selects the explicit native I/O scheduling policy once, at sample epoch zero.
    /// Every subsequent sample through the live I/O owner offers one causal CD/DMA step before
    /// voice readout. It supplies no sector contents, completion flags or original latency.
    pub fn enable_physical_io_progress(&mut self) -> Result<(), Error> {
        if !self.initialized
            || self.terminal
            || self.registers.physical_io
            || self.registers.spu.current_epoch() != Some(0)
            || self.registers.cd.is_none()
        {
            return Err(Error::Lifecycle);
        }
        self.registers.physical_io = true;
        Ok(())
    }
    /// Whether sample-bound I/O progress was explicitly selected; inspection does not advance it.
    pub const fn physical_io_progress(&self) -> bool {
        self.registers.physical_io
    }
}
