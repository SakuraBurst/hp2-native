//! Source50238 and4D790 on the retained live context, SDK, kernel and clock.
use super::*;
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_native_machine::{self as machine, DmaOwners, Machine};
use crate::sound_sdk_control as control;
use crate::sound_sdk_quit as quit;
use crate::sound_voice_init::SoundVoiceInit;

/// Completed shutdown wrapper effects; nested SDK, DMA and clock diagnostics stay on their owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShutdownEvent {
    /// Actual context store, including the first delay-slot write and final global clear.
    Context(ContextInitEvent),
    /// Actual SDK quit stores and kernel calls.
    Quit(quit::Event),
    /// Completed source callee; unconsumed void returns remain absent.
    Call {
        /// Source JAL instruction.
        pc: u32,
        /// Original callee.
        target: u32,
        /// Actual scalar return when represented by that callee.
        result: Option<u32>,
    },
}
/// First failure, retaining all completed writes and making the platform terminal.
#[derive(Debug)]
pub enum ShutdownError {
    /// The platform was not live or the context is already retired.
    Lifecycle,
    /// Native identity/device service rejected the operation.
    Native(machine::Error),
    /// Actual SDK IRQ operation failed.
    Control(control::Error<machine::Error>),
    /// Context subword access failed.
    Context(ContextInitAccessError),
    /// Actual key/reverb mask operation failed.
    Key(key::Error<AccessFailure, machine::Error>),
    /// SDK transfer callback access failed.
    Sdk(transfer::Error),
    /// Common mix helper failed.
    Mix(mix::Error<ReverbField, machine::Error>),
    /// Actual reverb attributes or DMA/event clear failed.
    Reverb(LiveReverbError<machine::Error>),
    /// Actual SDK reverb volume/enable operation failed.
    ReverbControl(reverb::Error<AccessFailure, machine::Error, Infallible>),
    /// Actual VSync failed after its completed prefix.
    Clock(vsync::Error<machine::Error>),
    /// Actual SDK registration shutdown failed.
    Quit(quit::Error<machine::Error>),
}
impl fmt::Display for ShutdownError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound shutdown: {self:?}")
    }
}
impl std::error::Error for ShutdownError {}
struct MixAttributes<'a>(&'a crate::sound_context_init::ContextPayload);
impl MixAttributes<'_> {
    fn bits(&self, pc: u32, offset: u32, width: u8) -> Result<u32, ReverbField> {
        let offset = offset.wrapping_add(0x54);
        self.0
            .bits(offset, width)
            .ok()
            .flatten()
            .ok_or(ReverbField { pc, offset, width })
    }
}
impl mix::Descriptor for MixAttributes<'_> {
    type Error = ReverbField;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, ReverbField> {
        self.bits(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, ReverbField> {
        self.bits(pc, offset, 4)
    }
}
trait Target {
    fn core(&self) -> &ContextInitState;
    fn core_mut(&mut self) -> &mut ContextInitState;
    fn wait<O: FnMut(Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
    ) -> Result<u32, ShutdownError>;
}
struct CoreTarget<'a>(&'a mut ContextInitState);
impl Target for CoreTarget<'_> {
    fn core(&self) -> &ContextInitState {
        self.0
    }
    fn core_mut(&mut self) -> &mut ContextInitState {
        self.0
    }
    fn wait<O: FnMut(Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        _: &mut SoundVoiceInit,
    ) -> Result<u32, ShutdownError> {
        platform
            .vsync
            .vsync(0, &mut platform.backend, platform.vsync_limits, |e| {
                (platform.observe)(Event::Vsync(e))
            })
            .map_err(ShutdownError::Clock)
    }
}
struct LiveTarget<'a> {
    context: &'a mut crate::sound_context_owner::SoundContextOwner,
    loader: &'a mut crate::sound_loader_storage::LoaderStorage,
    budget: usize,
}
impl Target for LiveTarget<'_> {
    fn core(&self) -> &ContextInitState {
        self.context.core()
    }
    fn core_mut(&mut self) -> &mut ContextInitState {
        self.context.parts_mut().0
    }
    fn wait<O: FnMut(Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
    ) -> Result<u32, ShutdownError> {
        platform
            .io_operation(
                self.context,
                self.loader,
                voices,
                self.budget,
                machine::IoCall::VSync(0),
            )
            .map_err(ShutdownError::Native)?
            .ok_or(ShutdownError::Lifecycle)
    }
}
impl<O> Platform<Machine, O> {
    pub(crate) fn check_retired_archive(
        &self,
        context: &ContextInitState,
    ) -> Result<(), machine::Error> {
        if self.initialized || self.terminal || !context.is_retired() {
            return Err(machine::Error::Lifecycle);
        }
        if !self.reset.belongs_to(context.identity())
            || !self.transfer.belongs_to(context.identity())
        {
            return Err(machine::Error::ForeignSoundOwner);
        }
        self.backend.check_retired_context(context)
    }
    pub(crate) fn archive_machine(
        &mut self,
        context: &ContextInitState,
    ) -> Result<&mut machine::Machine, machine::Error> {
        if context.is_retired() {
            self.check_retired_archive(context)?;
        } else if !self.initialized || self.terminal {
            return Err(machine::Error::Lifecycle);
        }
        Ok(&mut self.backend)
    }
    pub(crate) fn retired_archive_clock<T>(
        &mut self,
        context: &ContextInitState,
        operation: impl FnOnce(&mut machine::LoadingClock<'_>) -> Result<T, machine::Error>,
    ) -> Result<T, machine::Error> {
        self.check_retired_archive(context)?;
        let result = self.backend.with_graphics_clock(&self.vsync, operation);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn retired_archive_cd(
        &mut self,
        owner: &mut crate::sound_context_owner::SoundContextOwner,
        loader: &mut crate::sound_loader_storage::LoaderStorage,
        operation: Option<machine::CdCall<'_>>,
        budget: usize,
    ) -> Result<Option<u32>, machine::Error> {
        self.check_retired_archive(owner.core())?;
        if operation.as_ref().is_some_and(|call| {
            !matches!(
                call,
                machine::CdCall::ArchiveReadStart
                    | machine::CdCall::ArchiveSetMode
                    | machine::CdCall::Complete {
                        command: 9,
                        parameters: None
                    }
                    | machine::CdCall::SectorCallback(_)
            )
        }) {
            return Err(machine::Error::Lifecycle);
        }
        let result = self.backend.cd_operation(
            owner,
            loader,
            &mut self.vsync,
            self.vsync_limits,
            budget,
            operation,
        );
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, machine::Error::ForeignSoundOwner));
        result
    }
}
impl<O: FnMut(Event)> Platform<Machine, O> {
    pub(crate) fn detach_retired_graphics(
        &mut self,
        old: &ContextInitState,
    ) -> Result<(), machine::Error> {
        if self.initialized
            || self.terminal
            || !self.reset.belongs_to(old.identity())
            || !self.transfer.belongs_to(old.identity())
        {
            return Err(machine::Error::ForeignSoundOwner);
        }
        self.backend.detach_retired_graphics(old)
    }
    pub(crate) fn prepare_reconstruction(
        &mut self,
        old: &ContextInitState,
    ) -> Result<(), machine::Error> {
        if self.initialized || self.terminal || !old.is_retired() {
            return Err(machine::Error::Lifecycle);
        }
        self.backend.check_retired_context(old)?;
        if !self.reset.belongs_to(old.identity()) || !self.transfer.belongs_to(old.identity()) {
            return Err(machine::Error::ForeignSoundOwner);
        }
        self.reset
            .detach_retired(old)
            .map_err(|_| machine::Error::ForeignSoundOwner)?;
        self.transfer
            .detach_retired(old)
            .map_err(|_| machine::Error::ForeignSoundOwner)?;
        self.backend.detach_retired_context(old)
    }
    pub(crate) fn retired_sdk_mode(
        &mut self,
        context: &ContextInitState,
        mode: u32,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, machine::Error> {
        if self.initialized || self.terminal || !context.is_retired() {
            return Err(machine::Error::Lifecycle);
        }
        if !self.reset.belongs_to(context.identity())
            || !self.transfer.belongs_to(context.identity())
        {
            return Err(machine::Error::ForeignSoundOwner);
        }
        self.backend.check_retired_context(context)?;
        let result = self.backend.sdk_mode(mode, observe);
        self.terminal |= result.is_err();
        result
    }
    /// Executes the nonnull native50238 shutdown, including4D790 and668EC.
    /// This retires sound context services only; it grants no World/heap replacement authority.
    pub fn shutdown_context_50238(
        &mut self,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        observe: impl FnMut(ShutdownEvent),
    ) -> Result<(), ShutdownError> {
        self.shutdown_target(&mut CoreTarget(context), voices, observe)
    }
    pub(crate) fn shutdown_live_context_50238(
        &mut self,
        context: &mut crate::sound_context_owner::SoundContextOwner,
        loader: &mut crate::sound_loader_storage::LoaderStorage,
        voices: &mut SoundVoiceInit,
        budget: usize,
        observe: impl FnMut(ShutdownEvent),
    ) -> Result<(), ShutdownError> {
        self.shutdown_target(
            &mut LiveTarget {
                context,
                loader,
                budget,
            },
            voices,
            observe,
        )
    }
    fn shutdown_target<T: Target>(
        &mut self,
        context: &mut T,
        voices: &mut SoundVoiceInit,
        mut observe: impl FnMut(ShutdownEvent),
    ) -> Result<(), ShutdownError> {
        if !self.initialized || self.terminal || context.core().global_context() == 0 {
            return Err(ShutdownError::Lifecycle);
        }
        self.backend
            .check_dma_owners(&DmaOwners {
                sdk: &mut self.transfer,
                context: context.core_mut(),
                voices,
            })
            .map_err(ShutdownError::Native)?;
        if !self.reset.belongs_to(context.core().identity()) {
            return Err(ShutdownError::Native(machine::Error::ForeignSoundOwner));
        }
        let result = (|| {
            context
                .core_mut()
                .store_context_word(0x5024C, 0, 0, &mut |e| observe(ShutdownEvent::Context(e)))
                .map_err(ShutdownError::Context)?;
            self.shutdown_device_4d790(context, voices, &mut observe)?;
            observe(ShutdownEvent::Call {
                pc: 0x50248,
                target: 0x4D790,
                result: None,
            });
            self.shutdown_vsync(context, voices, 0x50250, &mut observe)?;
            quit::execute(
                &mut self.reset,
                &mut self.transfer,
                &mut self.backend,
                |e| observe(ShutdownEvent::Quit(e)),
            )
            .map_err(ShutdownError::Quit)?;
            observe(ShutdownEvent::Call {
                pc: 0x50258,
                target: 0x668EC,
                result: None,
            });
            context
                .core_mut()
                .finish_shutdown_50260(&mut |e| observe(ShutdownEvent::Context(e)));
            Ok(())
        })();
        self.terminal |= result.is_err();
        if result.is_ok() {
            self.initialized = false;
        }
        result
    }
    fn shutdown_vsync<T: Target>(
        &mut self,
        context: &mut T,
        voices: &mut SoundVoiceInit,
        pc: u32,
        observe: &mut impl FnMut(ShutdownEvent),
    ) -> Result<(), ShutdownError> {
        let value = context.wait(self, voices)?;
        observe(ShutdownEvent::Call {
            pc,
            target: 0x60EBC,
            result: Some(value),
        });
        Ok(())
    }
    fn shutdown_device_4d790<T: Target>(
        &mut self,
        context: &mut T,
        voices: &mut SoundVoiceInit,
        observe: &mut impl FnMut(ShutdownEvent),
    ) -> Result<(), ShutdownError> {
        let value =
            control::set_irq_enabled(&mut self.backend, 0).map_err(ShutdownError::Control)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D7A0,
            target: 0x65FCC,
            result: Some(value),
        });
        let value = control::set_irq_callback(&mut self.transfer, &mut self.backend, 0, |s| {
            (self.observe)(Event::Sdk(s))
        })
        .map_err(ShutdownError::Control)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D7A8,
            target: 0x6610C,
            result: Some(value),
        });
        let value = self
            .transfer
            .set_callback(0, |s| (self.observe)(Event::Sdk(s)))
            .map_err(ShutdownError::Sdk)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D7B0,
            target: 0x666CC,
            result: Some(value),
        });
        self.live_key(0, 0xFFFFFF).map_err(|e| match e {
            LiveVoiceError::Key(e) => ShutdownError::Key(e),
            _ => ShutdownError::Lifecycle,
        })?;
        observe(ShutdownEvent::Call {
            pc: 0x4D7C0,
            target: 0x664EC,
            result: None,
        });
        self.shutdown_vsync(context, voices, 0x4D7C8, observe)?;
        for (pc, offset, width, value) in [
            (0x4D7D8, 0x7C, 4, 7),
            (0x4D7E0, 0x80, 4, 0x105),
            (0x4D7E8, 0x86, 2, 0),
            (0x4D7EC, 0x84, 2, 0),
            (0x4D7F0, 0x54, 4, 3),
            (0x4D7F4, 0x5A, 2, 0),
            (0x4D7F8, 0x58, 2, 0),
        ] {
            context
                .core_mut()
                .store_context_bits(pc, offset, width, value, &mut |e| {
                    observe(ShutdownEvent::Context(e))
                })
                .map_err(ShutdownError::Context)?;
        }
        mix::apply(&MixAttributes(context.core().context()), &mut self.backend)
            .map_err(ShutdownError::Mix)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D7FC,
            target: 0x6614C,
            result: None,
        });
        let value = self
            .live_reverb_apply(context.core_mut(), voices)
            .map_err(ShutdownError::Reverb)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D804,
            target: 0x65A9C,
            result: Some(value),
        });
        let observe_sdk = RefCell::new(&mut self.observe);
        let mut globals = Globals {
            reset: &mut self.reset,
            transfer: &mut self.transfer,
            observe: &observe_sdk,
        };
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe_sdk,
        };
        reverb::set_volumes_65f9c(&mut globals, &mut device, 0, 0, &mut |_| {})
            .map_err(ShutdownError::ReverbControl)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D810,
            target: 0x65F9C,
            result: None,
        });
        let value = key::reverb_mask_6678c(&mut globals, &mut device, 0, 0xFFFFFF)
            .map_err(ShutdownError::Key)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D820,
            target: 0x6678C,
            result: Some(value),
        });
        let value = reverb::set_enabled_667bc(&mut globals, &mut device, 0, &mut |_| {})
            .map_err(ShutdownError::ReverbControl)?;
        observe(ShutdownEvent::Call {
            pc: 0x4D828,
            target: 0x667BC,
            result: Some(value),
        });
        Ok(())
    }
}
