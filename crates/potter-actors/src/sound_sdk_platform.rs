//! Context construction using one SDK reset/transfer owner and the native reached SDK helpers.
//! Kernel, clock and physical device services remain required; this module supplies no timing,
//! successful kernel returns or initial hardware snapshot.

use std::{cell::RefCell, convert::Infallible, fmt};

use crate::sound_context_init::ContextInitInput;
use crate::sound_context_services::ContextPlatform;
use crate::sound_sdk_control::Device;
use crate::sound_sdk_key as key;
use crate::sound_sdk_mix as mix;
use crate::sound_sdk_pio::BusyDevice;
use crate::sound_sdk_reset::{self as reset, ResetDevice, ResetState};
use crate::sound_sdk_reverb as reverb;
use crate::sound_sdk_transfer::{self as transfer, SdkTransfer};
use crate::sound_sdk_voice::{self as voice, PitchTables};
use crate::sound_sdk_vsync as vsync;
use crate::sound_voice_init::{VoiceServiceCall, VoiceServicePayload};

/// Required real services, beyond the native SDK routines composed here.
pub trait Backend: ResetDevice + vsync::Backend<Error = <Self as Device>::Error> {
    /// Timed construction wait; untimed component backends use the ordinary SDK call.
    fn construction_vsync(
        &mut self,
        _: &mut vsync::State,
        _: &mut crate::sound_context_init::ContextInitState,
        _: u32,
        _: vsync::Limits,
    ) -> Option<Result<u32, <Self as Device>::Error>> {
        None
    }

    /// Binds this backend to the same native context before constructing its voices.
    fn bind_context(
        &mut self,
        context: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), <Self as Device>::Error>;
}

/// Completed source accesses and service returns. Failed accesses do not emit completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Actual native VSync helper operations over the required kernel/device clock.
    Vsync(vsync::Event),
    /// Reset's source-ordered stores and completed external calls.
    Reset(reset::Event),
    /// Source-ordered transfer-global store.
    Sdk(transfer::Store),
    /// Actual read or write after reset, through the same SDK/device owners.
    Access {
        /// Original instruction.
        pc: u32,
        /// Actual SDK address or SPU address.
        address: u32,
        /// Access width.
        width: u8,
        /// Scalar read or written.
        value: u32,
        /// True for a completed write.
        write: bool,
    },
    /// Only the source-consumed register bits are established by this read.
    MaskedRead {
        /// Original read instruction.
        pc: u32,
        /// Actual SPU address.
        address: u32,
        /// Bits required by the following source operation.
        mask: u16,
        /// Returned masked value; other bits are not claimed known.
        value: u16,
    },
    /// A required busy delay completed, including delays nested inside programmed I/O.
    Busy {
        /// Original call instruction.
        pc: u32,
    },
    /// A callee returned; its result is recorded even when the caller ignores it.
    Return {
        /// Original call instruction.
        pc: u32,
        /// Actual native/backend return.
        value: u32,
    },
}

/// Rejected access to an actual shared SDK owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AccessFailure {
    /// Original source instruction.
    pub pc: u32,
    /// Actual accessed address.
    pub address: u32,
    /// Underlying owner error.
    pub source: GlobalError,
}
/// Independent SDK owner access errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalError {
    /// Reset/global window access failed.
    Reset(reset::AccessError),
    /// SDK transfer window access failed.
    Transfer(transfer::Error),
}
/// A voice read failed at the actual SDK or device access.
#[derive(Debug, PartialEq, Eq)]
pub enum RegisterFailure<E> {
    /// Same SDK global owner rejected the access.
    Global(AccessFailure),
    /// Actual device rejected the access.
    Device {
        /// Original source instruction.
        pc: u32,
        /// Device error.
        source: E,
    },
}
/// Immutable source parsing failure.
#[derive(Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// Backend already belongs to a different VSync lifetime.
    ClockBinding,
    /// VSync initialized-data window and device pointers.
    Vsync(vsync::ResourceError),
    /// Reset initialized-data windows.
    Reset(reset::ResourceError),
    /// Transfer initialized-data window.
    Transfer(transfer::Error),
    /// Pitch tables.
    Pitch(voice::PitchError),
    /// Reverb tables.
    Reverb(reverb::ResourceError),
}
/// First failed operation, retaining all preceding stores in their actual owners.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Required backend lifetime binding failed.
    Binding(E),
    /// Initialization must run once before voice calls; failed work cannot be retried silently.
    Lifecycle,
    /// Call address does not refer to the supplied native payload.
    Payload(VoiceServiceCall),
    /// Allocator work must be routed through `NativeContextServices`.
    AllocatorCall,
    /// Reset failure.
    Reset(reset::Error<E>),
    /// Key helper failure.
    Key(key::Error<AccessFailure, E>),
    /// Common descriptor failure.
    Mix(mix::Error<mix::MissingField, E>),
    /// Voice read failure.
    Voice(voice::Error<RegisterFailure<E>>),
    /// Reverb volume/enable helper failure.
    ReverbControl(reverb::Error<AccessFailure, E, Infallible>),
    /// Reverb configuration failure, including the explicit optional clear boundary.
    ReverbConfigure(reverb::Error<AccessFailure, E, reverb::MissingClearError>),
    /// Same-context reverb readback failed.
    Readback(mix::ReadbackError<AccessFailure>),
    /// Transfer-global access failed.
    Sdk(transfer::Error),
    /// Required clock failed.
    Clock(vsync::Error<E>),
}
impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native SDK context platform: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for Error<E> {}

/// Move-only SDK owners, immutable resource tables and required backend used by one constructor.
#[derive(hp2_checkpoint::Snapshot)]
pub struct Platform<B, O> {
    reset: ResetState,
    transfer: SdkTransfer,
    pitch: PitchTables,
    reverb: reverb::ResourceReverbTables,
    reverb_clear: crate::sound_sdk_reverb_clear::Block,
    vsync: vsync::State,
    vsync_limits: vsync::Limits,
    backend: B,
    observe: O,
    initialized: bool,
    terminal: bool,
}
impl<B, O> Platform<B, O> {
    /// Parses immutable source data and takes a real backend without executing any service.
    pub fn from_us_gam(
        source: &[u8],
        mut backend: B,
        vsync_limits: vsync::Limits,
        observe: O,
    ) -> Result<Self, ResourceError>
    where
        B: Backend,
    {
        let vsync = vsync::State::from_us_gam(source).map_err(ResourceError::Vsync)?;
        vsync::Backend::bind_timer_view(&mut backend, vsync.timer_view())
            .map_err(|_| ResourceError::ClockBinding)?;
        Ok(Self {
            reset: ResetState::from_us_gam(source).map_err(ResourceError::Reset)?,
            transfer: SdkTransfer::from_us_gam(source).map_err(ResourceError::Transfer)?,
            pitch: PitchTables::from_us_gam(source).map_err(ResourceError::Pitch)?,
            reverb: reverb::ResourceReverbTables::from_us_gam(source)
                .map_err(ResourceError::Reverb)?,
            reverb_clear: crate::sound_sdk_reverb_clear::Block::from_us_gam(source)
                .map_err(ResourceError::Reverb)?,
            vsync,
            vsync_limits,
            backend,
            observe,
            initialized: false,
            terminal: false,
        })
    }
    /// Actual SDK reset state, never a reconstructed mirror.
    pub const fn reset_state(&self) -> &ResetState {
        &self.reset
    }
    /// Actual SDK transfer state, shared with reset and callback installation.
    pub const fn transfer(&self) -> &SdkTransfer {
        &self.transfer
    }
    /// Actual required backend after completed writes/services.
    pub const fn backend(&self) -> &B {
        &self.backend
    }
    // Output capture carries no live SDK authority: PCM produced during52414 still belongs
    // to the same backend after shutdown, and must survive until the host drains it.
    pub(crate) fn output_backend_mut(&mut self) -> &mut B {
        &mut self.backend
    }
    /// Actual two-word VSync owner after the native helper's completed writes.
    pub const fn vsync_state(&self) -> &vsync::State {
        &self.vsync
    }
    /// Whether a stateful call failed.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }
    /// Borrows the same initialized SDK/backend pair for subsequent native driver operations.
    /// Failed or uninitialized constructor services cannot expose a working pair.
    pub fn live_parts_mut(&mut self) -> Option<(&mut SdkTransfer, &mut B)> {
        if !self.initialized || self.terminal {
            return None;
        }
        Some((&mut self.transfer, &mut self.backend))
    }
    /// Moves the actual owners to the integrating sound service after construction.
    pub fn into_parts(self) -> (ResetState, SdkTransfer, vsync::State, B, O) {
        (
            self.reset,
            self.transfer,
            self.vsync,
            self.backend,
            self.observe,
        )
    }
}

impl<O> Platform<crate::sound_native_machine::Machine, O> {
    pub(crate) fn with_graphics_clock<T>(
        &mut self,
        operation: impl FnOnce(
            &mut crate::sound_native_machine::LoadingClock<'_>,
        ) -> Result<T, crate::sound_native_machine::Error>,
    ) -> Result<T, crate::sound_native_machine::Error> {
        use crate::sound_native_machine::Error;
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = self.backend.with_graphics_clock(&self.vsync, operation);
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, Error::ForeignSoundOwner));
        result
    }

    pub(crate) fn construct_record(
        &mut self,
        owners: crate::sound_native_table::ConstructorOwners<'_>,
        voices: &mut crate::sound_voice_init::SoundVoiceInit,
        input: crate::sound_native_machine::RecordInput<'_>,
        observe: &mut dyn FnMut(crate::sound_mode1::Store),
    ) -> Result<
        crate::sound_mode1::ConstructOutcome,
        crate::sound_native_table::StartError<crate::sound_native_machine::Error>,
    > {
        use crate::sound_native_machine::{Error, IoOwners, RecordOwners};
        use crate::sound_native_table::StartError;
        if !self.initialized || self.terminal {
            return Err(StartError::Native(Error::Lifecycle));
        }
        let loader = owners.loader.ok_or(StartError::Native(Error::Lifecycle))?;
        let result = self.backend.construct_record(
            RecordOwners {
                io: IoOwners {
                    context: owners.context,
                    loader,
                    sdk: &mut self.transfer,
                    voices,
                },
                driver: owners.driver,
            },
            &mut self.vsync,
            self.vsync_limits,
            input,
            observe,
        );
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, StartError::Native(Error::ForeignSoundOwner)));
        result
    }
    pub(crate) fn io_operation(
        &mut self,
        context: &mut crate::sound_context_owner::SoundContextOwner,
        loader: &mut crate::sound_loader_storage::LoaderStorage,
        voices: &mut crate::sound_voice_init::SoundVoiceInit,
        budget: usize,
        call: crate::sound_native_machine::IoCall,
    ) -> Result<Option<u32>, crate::sound_native_machine::Error> {
        use crate::sound_native_machine::{Error, IoOwners};
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = self.backend.io_operation(
            IoOwners {
                context,
                loader,
                sdk: &mut self.transfer,
                voices,
            },
            &mut self.vsync,
            self.vsync_limits,
            budget,
            call,
        );
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, Error::ForeignSoundOwner));
        result
    }
    pub(crate) fn load_spsx<T: crate::sound_spsx_load::OrdinaryResourceTable>(
        &mut self,
        owners: crate::sound_native_machine::SpsxOwners<'_, T>,
        input: crate::sound_native_machine::SpsxInput,
        observe: &mut dyn FnMut(crate::sound_spsx_load::Event),
    ) -> Result<u32, crate::sound_native_machine::SpsxLoadError<T::Error>> {
        use crate::sound_native_machine::{Error, SpsxLoadError};
        if !self.initialized || self.terminal {
            return Err(SpsxLoadError::NativeCd(Error::Lifecycle));
        }
        let result =
            self.backend
                .load_spsx(owners, &mut self.vsync, self.vsync_limits, input, observe);
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, SpsxLoadError::NativeCd(Error::ForeignSoundOwner)));
        result
    }
    /// Executes one reached CD SDK call with the original live context, adopted loader and clock.
    /// Foreign or standalone component loader storage is rejected before any SDK/device effect.
    /// `None` is the ignored return of Flush; no artificial ordinary result is supplied for it.
    pub fn cd_call(
        &mut self,
        owner: &mut crate::sound_context_owner::SoundContextOwner,
        loader: &mut crate::sound_loader_storage::LoaderStorage,
        call: crate::sound_native_machine::CdCall<'_>,
        budget: usize,
    ) -> Result<Option<u32>, crate::sound_native_machine::Error> {
        if !self.initialized || self.terminal {
            return Err(crate::sound_native_machine::Error::Lifecycle);
        }
        let result = self.backend.cd_operation(
            owner,
            loader,
            &mut self.vsync,
            self.vsync_limits,
            budget,
            Some(call),
        );
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, crate::sound_native_machine::Error::ForeignSoundOwner));
        result
    }
    /// Advances actual pending CD/DMA3 work and delivers its interrupt through the same kernel.
    /// This is an I/O scheduling opportunity, without a fabricated VBlank duration or readiness value.
    pub fn progress_cd(
        &mut self,
        owner: &mut crate::sound_context_owner::SoundContextOwner,
        loader: &mut crate::sound_loader_storage::LoaderStorage,
        budget: usize,
    ) -> Result<(), crate::sound_native_machine::Error> {
        if !self.initialized || self.terminal {
            return Err(crate::sound_native_machine::Error::Lifecycle);
        }
        let result = self
            .backend
            .cd_operation(
                owner,
                loader,
                &mut self.vsync,
                self.vsync_limits,
                budget,
                None,
            )
            .map(|_| ());
        self.terminal |= result
            .as_ref()
            .is_err_and(|e| !matches!(e, crate::sound_native_machine::Error::ForeignSoundOwner));
        result
    }
    /// Installs the checked medium and executes native CD initialization with this exact VSync,
    /// kernel and device owner. The budget is an execution cap, never an original timeout value.
    pub fn initialize_cd<S: crate::sound_native_cd::SectorSource + 'static>(
        &mut self,
        source: S,
        budget: usize,
    ) -> Result<u32, crate::sound_native_machine::Error>
    where
        S::Error: std::error::Error + 'static,
    {
        if self.terminal {
            return Err(crate::sound_native_machine::Error::Lifecycle);
        }
        let result = self
            .backend
            .initialize_cd(source, &mut self.vsync, self.vsync_limits, budget);
        self.terminal |= result.is_err();
        result
    }
}

impl<B: Backend, O: FnMut(Event)> ContextPlatform for Platform<B, O> {
    fn context_wait(
        &mut self,
        context: &mut crate::sound_context_init::ContextInitState,
        value: u32,
    ) -> Option<Result<(), Self::Error>> {
        self.backend
            .construction_vsync(&mut self.vsync, context, value, self.vsync_limits)
            .map(|r| {
                let result = r
                    .map(|value| (self.observe)(Event::Return { pc: 0x4D5F8, value }))
                    .map_err(Error::Binding);
                self.terminal |= result.is_err();
                result
            })
    }

    type Error = Error<<B as Device>::Error>;
    fn bind_context(
        &mut self,
        context: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Self::Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        self.backend.bind_context(context).map_err(Error::Binding)?;
        self.transfer
            .bind_context(context.identity())
            .map_err(Error::Sdk)?;
        self.reset
            .bind_context(context.identity())
            .map_err(Error::Sdk)
    }
    fn initialize_62a7c(&mut self, _: &ContextInitInput) -> Result<(), Self::Error> {
        if self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        // 62A84 JAL 6BE90, with a0=0 in its delay slot 62A88.
        let observe = RefCell::new(&mut self.observe);
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe,
        };
        let result = self
            .reset
            .reset(0, &mut self.transfer, &mut device, |event| {
                // Hardware effects (including nested PIO) are reported at their actual device access.
                // Keep reset's globals and call returns, without duplicating its hardware projection.
                if !matches!(event, reset::Event::Store(store) if store.address >= 0x1F80_1C00) {
                    emit(&observe, Event::Reset(event));
                }
            })
            .map_err(Error::Reset);
        self.initialized = result.is_ok();
        self.terminal = result.is_err();
        result
    }
    fn voice_call(
        &mut self,
        call: VoiceServiceCall,
        mut payload: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = self.voice_inner(call, &mut payload);
        self.terminal = result.is_err();
        result
    }
}
impl<B: Backend, O: FnMut(Event)> Platform<B, O> {
    fn voice_inner(
        &mut self,
        call: VoiceServiceCall,
        payload: &mut VoiceServicePayload<'_>,
    ) -> Result<(), Error<<B as Device>::Error>> {
        let observe = RefCell::new(&mut self.observe);
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe,
        };
        let mut globals = Globals {
            reset: &mut self.reset,
            transfer: &mut self.transfer,
            observe: &observe,
        };
        match call {
            VoiceServiceCall::Reset664EC { first, second } => {
                key::key(&mut globals, &mut device, first, second).map_err(Error::Key)
            }
            VoiceServiceCall::Init60EBC { value } => {
                let value = self
                    .vsync
                    .vsync(value, device.backend, self.vsync_limits, |event| {
                        emit(&observe, Event::Vsync(event));
                    })
                    .map_err(Error::Clock)?;
                emit(&observe, Event::Return { pc: 0x4D5F8, value });
                Ok(())
            }
            VoiceServiceCall::Voice6696C { index, address } => {
                if payload
                    .voices()
                    .get(index)
                    .map(|node| node.guest_base().wrapping_add(0x14))
                    != Some(address)
                {
                    return Err(Error::Payload(call));
                }
                let mut registers = VoiceRegisters {
                    globals: &globals,
                    device: &mut device,
                };
                voice::read_voice(index, payload, &mut registers, &self.pitch)
                    .map(|_| ())
                    .map_err(Error::Voice)
            }
            VoiceServiceCall::Init6614C {
                address,
                descriptor,
            } => {
                check_context(payload, call, address, 0x54)?;
                mix::apply(&descriptor, &mut device).map_err(Error::Mix)
            }
            VoiceServiceCall::Reset65F9C { first, second } => {
                reverb::set_volumes_65f9c(&mut globals, &mut device, first, second, &mut |_| {})
                    .map_err(Error::ReverbControl)
            }
            VoiceServiceCall::Set667BC { value } => {
                let value =
                    reverb::set_enabled_667bc(&mut globals, &mut device, value, &mut |_| {})
                        .map_err(Error::ReverbControl)?;
                emit(&observe, Event::Return { pc: 0x4D71C, value });
                Ok(())
            }
            VoiceServiceCall::Set66D5C { value } => {
                let value = reverb::configure_66d5c(
                    &mut globals,
                    &mut device,
                    &mut reverb::MissingClear,
                    &self.reverb,
                    value,
                    &mut |_| {},
                )
                .map_err(Error::ReverbConfigure)?;
                emit(&observe, Event::Return { pc: 0x4D724, value });
                Ok(())
            }
            VoiceServiceCall::Descriptor4C738 { .. } => Err(Error::AllocatorCall),
            VoiceServiceCall::Mask65A4C { address, .. } => {
                check_context(payload, call, address, 0x7C)?;
                mix::read_reverb(&ReverbReadback(&globals), 0x7C, payload).map_err(Error::Readback)
            }
            VoiceServiceCall::Callback666CC { callback } => {
                let value = globals
                    .transfer
                    .set_callback(callback, |store| emit(&observe, Event::Sdk(store)))
                    .map_err(Error::Sdk)?;
                emit(&observe, Event::Return { pc: 0x4D754, value });
                Ok(())
            }
        }
    }
}
fn check_context<E>(
    payload: &VoiceServicePayload<'_>,
    call: VoiceServiceCall,
    address: u32,
    offset: u32,
) -> Result<(), Error<E>> {
    if payload.context_base().map(|base| base.wrapping_add(offset)) != Some(address) {
        return Err(Error::Payload(call));
    }
    Ok(())
}
fn emit<O: FnMut(Event)>(observe: &RefCell<&mut O>, event: Event) {
    (observe.borrow_mut())(event);
}

struct DeviceView<'a, 'o, B, O> {
    backend: &'a mut B,
    observe: &'a RefCell<&'o mut O>,
}
impl<B: Device, O: FnMut(Event)> Device for DeviceView<'_, '_, B, O> {
    type Error = B::Error;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        let value = self.backend.read_half(pc, offset)?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address: 0x1F80_1C00u32.wrapping_add(offset),
                width: 2,
                value: u32::from(value),
                write: false,
            },
        );
        Ok(value)
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Self::Error> {
        let value = self.backend.read_half_masked(pc, offset, mask)?;
        emit(
            self.observe,
            Event::MaskedRead {
                pc,
                address: 0x1F80_1C00u32.wrapping_add(offset),
                mask,
                value,
            },
        );
        Ok(value)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        self.backend.write_half(pc, offset, value)?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address: 0x1F80_1C00u32.wrapping_add(offset),
                width: 2,
                value: u32::from(value),
                write: true,
            },
        );
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Self::Error> {
        self.backend.diagnostic(pc, format, argument)
    }
}
impl<B: BusyDevice, O: FnMut(Event)> BusyDevice for DeviceView<'_, '_, B, O> {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.backend.busy_6eac4(pc)?;
        emit(self.observe, Event::Busy { pc });
        Ok(())
    }
}
impl<B: ResetDevice, O: FnMut(Event)> ResetDevice for DeviceView<'_, '_, B, O> {
    fn read_dma_control(&mut self, pc: u32) -> Result<u32, Self::Error> {
        self.backend.read_dma_control(pc)
    }
    fn write_dma_control(&mut self, pc: u32, value: u32) -> Result<(), Self::Error> {
        self.backend.write_dma_control(pc, value)
    }
    fn call_5dd2c(&mut self, pc: u32, argument: u32) -> Result<(), Self::Error> {
        self.backend.call_5dd2c(pc, argument)
    }
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.backend.critical_enter_679d8(pc)
    }
    fn callback_install_6f51c(&mut self, pc: u32, handler: u32) -> Result<(), Self::Error> {
        self.backend.callback_install_6f51c(pc, handler)
    }
    fn open_event_6f914(
        &mut self,
        pc: u32,
        spec: u32,
        size: u32,
        mode: u32,
        flags: u32,
    ) -> Result<u32, Self::Error> {
        self.backend.open_event_6f914(pc, spec, size, mode, flags)
    }
    fn enable_event_6f924(&mut self, pc: u32, handle: u32) -> Result<(), Self::Error> {
        self.backend.enable_event_6f924(pc, handle)
    }
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error> {
        self.backend.critical_exit_67998(pc)
    }
}
struct Globals<'a, 'o, O> {
    reset: &'a mut ResetState,
    transfer: &'a mut SdkTransfer,
    observe: &'a RefCell<&'o mut O>,
}
impl<O: FnMut(Event)> Globals<'_, '_, O> {
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, AccessFailure> {
        let value = if (0x7A4B4..0x7A4DC).contains(&address) {
            let offset = address.wrapping_sub(0x7A4B4);
            (if width == 2 {
                self.transfer.half(offset).map(u32::from)
            } else {
                self.transfer.word(offset)
            })
            .map_err(GlobalError::Transfer)
        } else {
            (if width == 2 {
                self.reset.half(address).map(u32::from)
            } else {
                self.reset.word(address)
            })
            .map_err(GlobalError::Reset)
        }
        .map_err(|source| AccessFailure {
            pc,
            address,
            source,
        })?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address,
                width,
                value,
                write: false,
            },
        );
        Ok(value)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), AccessFailure> {
        if (0x7A4B4..0x7A4DC).contains(&address) {
            self.transfer
                .store(pc, address.wrapping_sub(0x7A4B4), width, value, &mut |_| {})
                .map_err(GlobalError::Transfer)
        } else {
            self.reset
                .store(pc, address, width, value, &mut |_| {})
                .map_err(GlobalError::Reset)
        }
        .map_err(|source| AccessFailure {
            pc,
            address,
            source,
        })?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address,
                width,
                value: if width == 2 { value & 0xFFFF } else { value },
                write: true,
            },
        );
        Ok(())
    }
}
impl<O: FnMut(Event)> key::Globals for Globals<'_, '_, O> {
    type Error = AccessFailure;
    fn half(&self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.read(pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error> {
        self.write(pc, address, width, value)
    }
}
impl<O: FnMut(Event)> reverb::Globals for Globals<'_, '_, O> {
    type Error = AccessFailure;
    fn half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.read(pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error> {
        self.write(pc, address, width, value)
    }
}
struct ReverbReadback<'a, 'b, 'o, O>(&'a Globals<'b, 'o, O>);
impl<O: FnMut(Event)> mix::Descriptor for ReverbReadback<'_, '_, '_, O> {
    type Error = AccessFailure;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.0
            .read(pc, 0x75A80u32.wrapping_add(offset), 2)
            .map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        self.0.read(pc, 0x75A80u32.wrapping_add(offset), 4)
    }
}
struct VoiceRegisters<'a, 'b, 'o, B, O> {
    globals: &'a Globals<'b, 'o, O>,
    device: &'a mut DeviceView<'b, 'o, B, O>,
}
impl<B: Device, O: FnMut(Event)> voice::Registers for VoiceRegisters<'_, '_, '_, B, O> {
    type Error = RegisterFailure<B::Error>;
    fn spu_half(&mut self, offset: u32, pc: u32) -> Result<u16, Self::Error> {
        self.device
            .read_half(pc, offset)
            .map_err(|source| RegisterFailure::Device { pc, source })
    }
    fn pitch_base(&mut self, voice: u32, pc: u32) -> Result<u16, Self::Error> {
        self.globals
            .read(pc, 0x75A98u32.wrapping_add(voice.wrapping_mul(2)), 2)
            .map(|v| v as u16)
            .map_err(RegisterFailure::Global)
    }
    fn address_shift(&mut self, pc: u32) -> Result<u32, Self::Error> {
        self.globals
            .read(pc, 0x7A4C4, 4)
            .map_err(RegisterFailure::Global)
    }
}

mod live_voice;
pub use live_voice::{LiveVoiceError, VoiceField};
mod live_reverb;
pub use live_reverb::{LiveReverbError, ReverbField};
mod shutdown;
pub use shutdown::{ShutdownError, ShutdownEvent};
