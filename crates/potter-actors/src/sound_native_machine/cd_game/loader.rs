//! Native owner facade for the shared MODE1 SPSX loader flow.
//!
//! CD operations execute on the retained SDK, hardware, context and storage owners. The facade
//! does not copy descriptor or RAM state, synthesize command completion, or provide a CD backend.
use super::{Hardware, request};
use crate::sound_buffer::{BufferId, RequestError, RequestOutcome};
use crate::sound_cd_storage::Storage;
use crate::sound_context_init::{ContextInitAccessError, ContextInitState};
use crate::sound_native_machine::{Error as NativeError, Event as NativeEvent};
use crate::sound_sdk_cd::SdkCd;
use crate::sound_spsx_load::owner::{self, Failure, Owner};
use crate::sound_spsx_load::{
    DescriptorError, Event, OrdinaryResourceTable, ReadCall, Store, StoreTarget,
};
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError};
use std::fmt;

/// Actual mutable owners borrowed by one native MODE1 loader call.
pub(super) struct LoadParts<'a, 'b, T> {
    /// Live integrating sound context.
    pub(super) context: &'a mut ContextInitState,
    /// Live loader descriptor, buffer records, stream descriptors and CPU payload storage.
    pub(super) storage: &'a mut Storage<'b>,
    /// Live SPU descriptor allocator.
    pub(super) allocator: &'a mut SpuAllocator,
    /// Optional ordinary-resource header and descriptor table, required only after the read suffix.
    pub(super) resource: Option<&'a mut T>,
}

/// Scalar loader arguments and the diagnostic address of the original CD parameter stack word.
pub(super) struct Input {
    /// Original MODE1 loader arguments.
    pub(super) load: crate::sound_spsx_load::LoadInput,
    /// Original `sp+0x10` address passed to `6292C`; this is not a RAM fixture.
    pub(super) parameter_address: u32,
}

/// Native MODE1 loader failure after preservation of every completed source effect.
#[derive(Debug)]
pub enum LoadError<E> {
    /// MODE0 and all other unported modes stop before any branch-specific effect.
    UnsupportedMode {
        /// Original mode argument.
        mode: u32,
    },
    /// Bounded context access failed.
    Context(ContextInitAccessError),
    /// A required chunk descriptor access failed or its bytes are unknown.
    Descriptor(DescriptorError),
    /// The actual SPU allocator rejected its descriptor or reservation input.
    Allocator(SpuAllocatorError),
    /// `4CC7C` failed, including an actual native `659DC` or `6292C` failure after allocation.
    BufferRequest(RequestError<NativeError>),
    /// `4CC68` failed after the descriptor `+8` and `+0` stores.
    BufferSerial(crate::sound_buffer::BufferError),
    /// Native read enqueue or its immediate CD dispatch failed.
    NativeCd(NativeError),
    /// Ordinary-resource access failed at the current source point.
    Resource(E),
    /// Source `504FC` attempted to use a missing or null ordinary-resource header.
    NullResource,
    /// A positive buffer result lacked its typed allocation identity.
    MissingBufferIdentity,
}

impl<E: fmt::Debug> fmt::Display for LoadError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedMode { mode } => write!(f, "SPSX loader mode {mode} is not ported"),
            Self::Context(error) => write!(f, "SPSX context access failed: {error}"),
            Self::Descriptor(error) => error.fmt(f),
            Self::Allocator(error) => write!(f, "SPSX SPU allocation failed: {error}"),
            Self::BufferRequest(error) => write!(f, "SPSX buffer request failed: {error:?}"),
            Self::BufferSerial(error) => write!(f, "SPSX buffer serial failed: {error:?}"),
            Self::NativeCd(error) => write!(f, "SPSX native CD request failed: {error}"),
            Self::Resource(error) => write!(f, "SPSX resource mutation failed: {error:?}"),
            Self::NullResource => f.write_str("null SPSX resource header at 504FC"),
            Self::MissingBufferIdentity => {
                f.write_str("positive buffer result has no typed identity")
            }
        }
    }
}

impl<E: fmt::Debug> std::error::Error for LoadError<E> {}

/// Executes the shared source-ordered MODE1 flow on the actual native owners.
pub(super) fn run<T: OrdinaryResourceTable>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    parts: LoadParts<'_, '_, T>,
    input: Input,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, LoadError<T::Error>> {
    let mut native = NativeOwner {
        sdk,
        hardware,
        parts,
        parameter_address: input.parameter_address,
    };
    owner::load(&mut native, input.load, observe)
}

struct NativeOwner<'a, 'b, 'c, 'd, T> {
    sdk: &'a mut SdkCd,
    hardware: &'a mut Hardware<'b>,
    parts: LoadParts<'c, 'd, T>,
    parameter_address: u32,
}

impl<T: OrdinaryResourceTable> NativeOwner<'_, '_, '_, '_, T> {
    fn resource(&self) -> Result<&T, LoadError<T::Error>> {
        self.parts
            .resource
            .as_deref()
            .ok_or(LoadError::NullResource)
    }

    fn resource_mut(&mut self) -> Result<&mut T, LoadError<T::Error>> {
        self.parts
            .resource
            .as_deref_mut()
            .ok_or(LoadError::NullResource)
    }
}

impl<T: OrdinaryResourceTable> Owner for NativeOwner<'_, '_, '_, '_, T> {
    type Error = LoadError<T::Error>;

    fn failure(&self, failure: Failure) -> Self::Error {
        match failure {
            Failure::UnsupportedMode(mode) => LoadError::UnsupportedMode { mode },
            Failure::MissingBufferIdentity => LoadError::MissingBufferIdentity,
        }
    }

    fn context_base(&self) -> u32 {
        self.parts.context.global_context()
    }

    fn context_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.parts
            .context
            .context_word(offset)
            .map_err(LoadError::Context)?
            .ok_or(LoadError::Descriptor(DescriptorError::MissingWord {
                pc,
                offset,
            }))
    }

    fn context_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        self.parts
            .context
            .store_context_word(pc, offset, value, &mut |_| {})
            .map_err(LoadError::Context)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::Context { offset },
            address: self.parts.context.global_context().wrapping_add(offset),
            width: 4,
            value,
        }));
        Ok(())
    }

    fn rollback(
        &mut self,
        address: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        self.parts
            .allocator
            .rollback_4c6f0_observed(
                crate::sound_spsx_load::SPU_DESCRIPTOR_ADDRESS,
                address,
                |event| observe(Event::Spu(event)),
            )
            .map_err(LoadError::Allocator)
    }

    fn allocate(&mut self, bytes: u32, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error> {
        self.parts
            .allocator
            .allocate_4c6bc_observed(
                crate::sound_spsx_load::SPU_DESCRIPTOR_ADDRESS,
                bytes,
                |event| observe(Event::Spu(event)),
            )
            .map_err(LoadError::Allocator)
    }

    fn chunk_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.parts
            .storage
            .loader_chunk()
            .read_word_at(pc, offset)
            .map_err(LoadError::Descriptor)
    }

    fn chunk_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        let descriptor = self.parts.storage.loader_chunk_mut();
        descriptor
            .store_word_at(pc, offset, value)
            .map_err(LoadError::Descriptor)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::Descriptor { offset },
            address: descriptor.guest_base().wrapping_add(offset),
            width: 4,
            value,
        }));
        Ok(())
    }

    fn bind_buffer(&mut self, id: BufferId) -> Result<(), Self::Error> {
        self.parts
            .storage
            .loader_chunk_mut()
            .bind_buffer(id)
            .map_err(LoadError::Descriptor)
    }

    fn buffer_request(
        &mut self,
        _context: u32,
        address: u32,
        bytes: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<RequestOutcome, Self::Error> {
        super::record::request_4cc7c(
            self.sdk,
            self.hardware,
            super::record::BufferParts {
                context: self.parts.context,
                storage: self.parts.storage,
                parameter_address: self.parameter_address,
            },
            address,
            bytes,
            &mut |event| observe(Event::Buffer(event)),
        )
        .map_err(LoadError::BufferRequest)
    }

    fn buffer_serial(&mut self, id: BufferId) -> Result<u32, Self::Error> {
        self.parts
            .storage
            .loader_buffer_serial(id)
            .map_err(LoadError::BufferSerial)
    }

    fn read(&mut self, call: ReadCall, _observe: &mut dyn FnMut(Event)) -> Result<(), Self::Error> {
        let address = self.parts.storage.loader_chunk().guest_base();
        let events = self.hardware.events;
        request(
            self.sdk,
            self.hardware,
            self.parts.context,
            self.parts.storage,
            address,
            crate::sound_read_request::ReadInput {
                file_position: call.file_position,
                offset: call.offset,
                bytes: call.length,
            },
            &mut |event| events.borrow_mut().push(NativeEvent::SdkCd(event)),
        )
        .map_err(LoadError::NativeCd)?;
        Ok(())
    }

    fn resource_address(&self) -> Result<u32, Self::Error> {
        let address = self.resource()?.resource_address();
        if address == 0 {
            Err(LoadError::NullResource)
        } else {
            Ok(address)
        }
    }

    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.resource()?
            .header_word(offset, pc)
            .map_err(LoadError::Resource)
    }

    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        self.resource()?
            .descriptor_word(index, offset, pc)
            .map_err(LoadError::Resource)
    }

    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Self::Error> {
        self.resource()?
            .descriptor_half(index, offset, pc)
            .map_err(LoadError::Resource)
    }

    fn header_store(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        let resource = self.resource_mut()?;
        resource
            .store_header_word_at(offset, value, pc)
            .map_err(LoadError::Resource)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::Resource { offset },
            address: resource.resource_address().wrapping_add(offset),
            width: 4,
            value,
        }));
        Ok(())
    }

    fn word_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        let resource = self.resource_mut()?;
        let base = resource
            .descriptor_address(index, pc)
            .map_err(LoadError::Resource)?;
        resource
            .store_descriptor_word_at(index, offset, value, pc)
            .map_err(LoadError::Resource)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::ResourceDescriptor { index, offset },
            address: base.wrapping_add(offset),
            width: 4,
            value,
        }));
        Ok(())
    }

    fn half_store(
        &mut self,
        index: u32,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        let resource = self.resource_mut()?;
        let base = resource
            .descriptor_address(index, pc)
            .map_err(LoadError::Resource)?;
        resource
            .store_descriptor_half_at(index, offset, value, pc)
            .map_err(LoadError::Resource)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::ResourceDescriptor { index, offset },
            address: base.wrapping_add(offset),
            width: 2,
            value: u32::from(value),
        }));
        Ok(())
    }
}
