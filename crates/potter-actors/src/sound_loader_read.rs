//! Loader read composition borrowing its actual descriptor and current buffer records.
//! This closes the `4D1C8 -> 4CE8C` helper handoff; SDK/CD behavior remains a required service.
use crate::sound_buffer::{
    self, BufferContext, BufferError, BufferId, RequestError, RequestOutcome,
};
use crate::sound_cd_dispatch::{
    CdCall, CdDispatchError, CdPlatform, DescriptorLookup, NativeCdDispatch,
};
use crate::sound_context_init::{ContextInitEvent, ContextInitState};
use crate::sound_mode1::BufferService;
use crate::sound_spsx_load::{ChunkDescriptor, DescriptorError, Event, ReadCall, ReadService};
use std::cell::RefCell;

/// Required current device mode and critical command service for `4CC7C`.
pub trait BufferPlatform {
    /// Platform-specific failure.
    type Error;
    /// Runs `659DC` and returns its actual byte result.
    fn read_659dc(&mut self) -> Result<u32, Self::Error>;
    /// Runs `6292C` with the actual mutable caller-local word and original arguments.
    fn critical_6292c(&mut self, a0: u32, word: &mut u32, a2: u32) -> Result<u32, Self::Error>;
}
/// Buffer helper/service failure retaining the allocated record and completed stores.
#[derive(Debug, PartialEq, Eq)]
pub enum BufferFailure<E> {
    /// Actual allocation/helper failure, including readiness input errors.
    Request(RequestError<E>),
    /// Actual typed buffer identity/read failure.
    Buffer(BufferError),
}
/// Access to current raw-pointer bytes, without interpreting a queued serial as a live handle.
pub trait CurrentBuffers {
    /// Reads the actual current `+20` serial or rejects a pointer outside the owned records.
    fn current_serial(&self, address: u32) -> Result<Option<u32>, BufferError>;
}
impl CurrentBuffers for BufferContext {
    fn current_serial(&self, address: u32) -> Result<Option<u32>, BufferError> {
        self.word_at_address(address, 0x20)
    }
}
/// Borrowed buffer-service adapter; there is no second buffer payload or serial counter.
pub struct NativeBuffers<'a, P> {
    context: &'a mut BufferContext,
    platform: &'a mut P,
    loop_budget: usize,
}
impl<'a, P> NativeBuffers<'a, P> {
    /// Borrows the actual buffer owner and required platform service.
    pub const fn new(
        context: &'a mut BufferContext,
        platform: &'a mut P,
        loop_budget: usize,
    ) -> Self {
        Self {
            context,
            platform,
            loop_budget,
        }
    }
}
impl<P> CurrentBuffers for NativeBuffers<'_, P> {
    fn current_serial(&self, address: u32) -> Result<Option<u32>, BufferError> {
        self.context.current_serial(address)
    }
}
impl<P: BufferPlatform> BufferService for NativeBuffers<'_, P> {
    type Error = BufferFailure<P::Error>;
    fn request_4cc7c(
        &mut self,
        _context_part: u32,
        word_54: u32,
        word_4c: u32,
        observe: &mut dyn FnMut(sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::Error> {
        // Source 4CC7C replaces incoming a0 with the global context; only a1/a2 are consumed.
        let platform = RefCell::new(&mut self.platform);
        sound_buffer::request_4cc7c_fallible(
            Some(self.context),
            word_54,
            word_4c,
            self.loop_budget,
            &mut || platform.borrow_mut().read_659dc(),
            &mut |a0, word, a2| platform.borrow_mut().critical_6292c(a0, word, a2),
            observe,
        )
        .map_err(BufferFailure::Request)
    }
    fn serial_4cc68(&mut self, buffer: BufferId) -> Result<u32, Self::Error> {
        self.context
            .serial_4cc68(Some(buffer))
            .map_err(BufferFailure::Buffer)
    }
}
/// Lookup failure against the actual loader descriptor or buffer owner.
#[derive(Debug, PartialEq, Eq)]
pub enum LookupError {
    /// The queued descriptor pointer does not designate the borrowed loader descriptor.
    ForeignDescriptor {
        /// Original source read.
        pc: u32,
        /// Rejected pointer.
        address: u32,
    },
    /// Descriptor source access failed.
    Descriptor(DescriptorError),
    /// Current buffer source access failed.
    Buffer(BufferError),
}
struct Lookup<'a, B> {
    descriptor: &'a ChunkDescriptor,
    buffers: &'a B,
}
impl<B: CurrentBuffers> DescriptorLookup for Lookup<'_, B> {
    type Error = LookupError;
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error> {
        if descriptor != self.descriptor.guest_base() {
            return Err(LookupError::ForeignDescriptor {
                pc,
                address: descriptor,
            });
        }
        self.descriptor
            .read_word_at(pc, offset)
            .map(Some)
            .map_err(LookupError::Descriptor)
    }
    fn buffer_serial(&self, buffer: u32, _pc: u32) -> Result<Option<u32>, Self::Error> {
        self.buffers
            .current_serial(buffer)
            .map_err(LookupError::Buffer)
    }
}
struct Platform<'a, P>(&'a mut P);
impl<P: CdPlatform> CdPlatform for Platform<'_, P> {
    type Error = P::Error;
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        context: &mut ContextInitState,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        self.0.call(pc, call, context, observe)
    }
}
/// Native loader read adapter owning only its required CD platform.
pub struct NativeCdRead<P> {
    platform: P,
}
impl<P> NativeCdRead<P> {
    /// Takes the required SDK/CD platform; no buffer or descriptor snapshot is accepted.
    pub const fn new(platform: P) -> Self {
        Self { platform }
    }
    /// Borrows the retained platform state.
    pub const fn platform(&self) -> &P {
        &self.platform
    }
}
impl<B: BufferService + CurrentBuffers, P: CdPlatform> ReadService<ContextInitState, B>
    for NativeCdRead<P>
{
    type Error = crate::sound_read_request::ReadError<
        DescriptorError,
        CdDispatchError<LookupError, P::Error>,
    >;
    fn read_4d1c8(
        &mut self,
        descriptor: &ChunkDescriptor,
        context: &mut ContextInitState,
        buffer: &mut B,
        call: ReadCall,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        let mut dispatch = NativeCdDispatch::new(
            Lookup {
                descriptor,
                buffers: buffer,
            },
            Platform(&mut self.platform),
        );
        crate::sound_read_request::request(
            context,
            descriptor,
            crate::sound_read_request::ReadInput {
                file_position: call.file_position,
                offset: call.offset,
                bytes: call.length,
            },
            &mut dispatch,
            |event| observe(Event::ReadContext(event)),
        )
    }
}
/// Exact composed read error without any erased descriptor/platform failure.
pub type NativeReadError<P> = crate::sound_read_request::ReadError<
    DescriptorError,
    CdDispatchError<LookupError, <P as CdPlatform>::Error>,
>;
/// Source loader result retaining every actual helper's error type.
pub type NativeLoadResult<B, P, T> = Result<
    u32,
    crate::sound_spsx_load::LoadError<
        crate::sound_context_init::ContextInitAccessError,
        BufferFailure<<B as BufferPlatform>::Error>,
        NativeReadError<P>,
        <T as crate::sound_spsx_load::OrdinaryResourceTable>::Error,
    >,
>;
/// External owners and required services for a load against one constructed context owner.
pub struct Services<'a, B, P, T> {
    /// The original shared SPU allocator.
    pub allocator: &'a mut crate::sound_spu_allocator::SpuAllocator,
    /// Actual resource header/descriptor owner, or the original null pointer.
    pub resource: Option<&'a mut T>,
    /// Required buffer device/critical-command provider.
    pub buffer_platform: &'a mut B,
    /// Actual CD read platform retained across loader invocations.
    pub read: &'a mut NativeCdRead<P>,
    /// Explicit host bound for a still-pending critical helper loop; exhaustion is an error.
    pub loop_budget: usize,
}
/// Runs the loader, buffer allocation, read enqueue and CD dispatch on the same constructor owners.
/// The buffer records cannot be exchanged for an equal-coordinate foreign context through this API.
pub fn load_mode1<
    B: BufferPlatform,
    P: CdPlatform,
    T: crate::sound_spsx_load::OrdinaryResourceTable,
>(
    owner: &mut crate::sound_context_owner::SoundContextOwner,
    loader: &mut crate::sound_loader_storage::LoaderStorage,
    services: Services<'_, B, P, T>,
    input: crate::sound_spsx_load::LoadInput,
    observe: impl FnMut(Event),
) -> Result<NativeLoadResult<B, P, T>, crate::sound_loader_storage::Error> {
    let (context, buffers, _) = owner.parts_mut();
    let mut buffers = NativeBuffers::new(buffers, services.buffer_platform, services.loop_budget);
    loader.load(
        crate::sound_spsx_load::LoadServices {
            context,
            allocator: services.allocator,
            buffer: &mut buffers,
            resource: services.resource,
            read: services.read,
        },
        input,
        observe,
    )
}
