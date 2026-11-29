//! Composition of the context constructor with the actual voice helper and SPU reservation.
//!
//! Platform initialization is an explicit fallible interface. This composition does not supply
//! hardware success, infer a previous context, or provide audible output. All allocations and
//! payload writes use the owners borrowed by the outer `50104` constructor.
use crate::sound_context_init::{
    ContextInitAccessError, ContextInitEvent, ContextInitInput, ContextInitService,
    ContextInitState,
};
use crate::sound_init::SoundInitAllocator;
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError};
use crate::sound_voice_init::{
    SoundVoiceInit, VoiceInitError, VoiceInitService, VoiceServiceCall, VoiceServicePayload,
};
use std::cell::RefCell;
use std::fmt;

/// Platform operations still outside the native context/voice construction.
pub trait ContextPlatform {
    /// Physical VSync on the actual partially constructed context, when the backend is timed.
    fn context_wait(
        &mut self,
        _: &mut ContextInitState,
        _: u32,
    ) -> Option<Result<(), Self::Error>> {
        None
    }

    /// A real platform failure; there is no default-success implementation.
    type Error;
    /// Binds native platform owners to the actual context before its voice helper runs.
    fn bind_context(&mut self, context: &ContextInitState) -> Result<(), Self::Error>;
    /// Executes the initialization requested by source `62A7C`.
    fn initialize_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Self::Error>;
    /// Executes an SDK/hardware call. `Descriptor4C738` is handled by the native allocator instead.
    fn voice_call(
        &mut self,
        call: VoiceServiceCall,
        payload: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error>;
}

/// Failure of one nested source service.
#[derive(Debug)]
pub enum ContextCallError<E> {
    /// Explicit platform call failed.
    Platform(E),
    /// The real SPU descriptor allocator rejected the call.
    Spu(SpuAllocatorError),
}
impl<E: fmt::Display> fmt::Display for ContextCallError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(e) => e.fmt(f),
            Self::Spu(e) => e.fmt(f),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for ContextCallError<E> {}

/// Failure of the context-service composition, with partial voice storage retained by its owner.
#[derive(Debug)]
pub enum ContextServicesError<E> {
    /// A second initialization or helper attempt was rejected before calling its service.
    AlreadyStarted,
    /// Initial `62A7C` platform failure.
    Initialize(E),
    /// Native platform lifetime binding failed before voice-helper effects.
    Binding(E),
    /// Voice/helper failure at its exact nested source boundary.
    Voice(VoiceInitError<ContextInitAccessError, ContextCallError<E>>),
}
impl<E: fmt::Display> fmt::Display for ContextServicesError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyStarted => f.write_str("sound context services already started"),
            Self::Initialize(e) => write!(f, "sound 62A7C initialization: {e}"),
            Self::Voice(e) => e.fmt(f),
            Self::Binding(e) => write!(f, "sound context platform binding: {e}"),
        }
    }
}
impl<E: std::error::Error + 'static> std::error::Error for ContextServicesError<E> {}

/// Move-only service owner retaining the actual constructed or partially constructed voice storage.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct NativeContextServices<P> {
    platform: P,
    reservation_table: [u32; 10],
    started: bool,
    voices: Option<SoundVoiceInit>,
    voice_completed: bool,
}
impl<P> NativeContextServices<P> {
    /// Takes the platform and source-resource words from `0x7D928`, without running initialization.
    pub const fn new(platform: P, reservation_table: [u32; 10]) -> Self {
        Self {
            platform,
            reservation_table,
            started: false,
            voices: None,
            voice_completed: false,
        }
    }
    /// Borrows the platform's resulting state without creating another mutable owner.
    pub const fn platform(&self) -> &P {
        &self.platform
    }
    pub(crate) fn initial_platform_mut(&mut self) -> Option<&mut P> {
        if self.started {
            None
        } else {
            Some(&mut self.platform)
        }
    }
    /// Borrows actual voice/second-command storage, including a retained failure prefix.
    pub const fn voices(&self) -> Option<&SoundVoiceInit> {
        self.voices.as_ref()
    }
    /// Whether the voice helper returned successfully.
    pub const fn voice_completed(&self) -> bool {
        self.voice_completed
    }
    /// Borrows the actual platform and completed voice owner for subsequent driver construction.
    /// Failed or incomplete voice construction cannot expose a working service pair.
    pub fn completed_parts_mut(&mut self) -> Option<(&mut P, &mut SoundVoiceInit)> {
        if !self.voice_completed {
            return None;
        }
        self.voices
            .as_mut()
            .map(|voices| (&mut self.platform, voices))
    }
    pub(crate) fn completed_service_parts_mut(
        &mut self,
    ) -> Option<(&mut P, &mut SoundVoiceInit, &[u32; 10])> {
        if !self.voice_completed {
            return None;
        }
        self.voices
            .as_mut()
            .map(|voices| (&mut self.platform, voices, &self.reservation_table))
    }
    /// Moves platform and voice storage to the integrating sound owner.
    pub fn into_parts(self) -> (P, Option<SoundVoiceInit>) {
        (self.platform, self.voices)
    }
}

impl<P: ContextPlatform> ContextInitService for NativeContextServices<P> {
    type Error = ContextServicesError<P::Error>;
    fn service_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Self::Error> {
        if self.started {
            return Err(ContextServicesError::AlreadyStarted);
        }
        self.started = true;
        self.platform
            .initialize_62a7c(input)
            .map_err(ContextServicesError::Initialize)
    }
    fn service_4d5c0(
        &mut self,
        context: &mut ContextInitState,
        input: &ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error> {
        if !self.started || self.voices.is_some() {
            return Err(ContextServicesError::AlreadyStarted);
        }
        self.platform
            .bind_context(context)
            .map_err(ContextServicesError::Binding)?;
        let observer = RefCell::new(observe);
        let mut calls = CallAdapter {
            platform: &mut self.platform,
            spu,
            table: &self.reservation_table,
            observer: &observer,
        };
        match SoundVoiceInit::construct_observed(
            context,
            input.word_00,
            allocator,
            &mut calls,
            |event| {
                (observer.borrow_mut())(ContextInitEvent::Voice(event));
            },
        ) {
            Ok(mut report) => {
                report.state.bind_context(context.identity().clone());
                self.voices = Some(report.state);
                self.voice_completed = true;
                Ok(())
            }
            Err(mut failure) => {
                failure.state.bind_context(context.identity().clone());
                self.voices = Some(*failure.state);
                Err(ContextServicesError::Voice(failure.error))
            }
        }
    }
}
struct CallAdapter<'a, 'o, P> {
    platform: &'a mut P,
    spu: &'a mut SpuAllocator,
    table: &'a [u32; 10],
    observer: &'a RefCell<&'o mut dyn FnMut(ContextInitEvent)>,
}
impl<P: ContextPlatform> VoiceInitService for CallAdapter<'_, '_, P> {
    fn context_wait(
        &mut self,
        context: &mut ContextInitState,
        value: u32,
    ) -> Option<Result<(), Self::Error>> {
        self.platform
            .context_wait(context, value)
            .map(|r| r.map_err(ContextCallError::Platform))
    }

    type Error = ContextCallError<P::Error>;
    fn call(
        &mut self,
        call: VoiceServiceCall,
        payload: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        if let VoiceServiceCall::Descriptor4C738 {
            descriptor,
            argument,
        } = call
        {
            self.spu
                .reserve_4c738_observed(descriptor, argument, self.table, |store| {
                    (self.observer.borrow_mut())(ContextInitEvent::SpuAllocator(store));
                })
                .map_err(ContextCallError::Spu)?;
            Ok(())
        } else {
            self.platform
                .voice_call(call, payload)
                .map_err(ContextCallError::Platform)
        }
    }
}

impl<O: FnMut(crate::sound_sdk_platform::Event)>
    NativeContextServices<
        crate::sound_sdk_platform::Platform<crate::sound_native_machine::Machine, O>,
    >
{
    pub(crate) fn prepare_reconstruction(
        &mut self,
        old: &ContextInitState,
    ) -> Result<(), crate::sound_native_machine::Error> {
        if !self.voice_completed || self.voices.is_none() {
            return Err(crate::sound_native_machine::Error::Lifecycle);
        }
        self.platform.prepare_reconstruction(old)?;
        self.voices = None;
        self.voice_completed = false;
        self.started = false;
        Ok(())
    }
}
