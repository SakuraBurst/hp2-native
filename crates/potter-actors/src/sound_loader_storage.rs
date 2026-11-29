//! Actual loader scratch allocations at the end of `52324`, and their reached descriptor writers.
//! The CPU buffer starts with unknown bytes. Allocation and publication are not a successful read.
use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};
use crate::sound_spsx_load::{ChunkDescriptor, DescriptorError};

/// One completed loader pointer or descriptor store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Source store instruction.
    pub pc: u32,
    /// Actual guest address.
    pub address: u32,
    /// Stored word.
    pub value: u32,
}
/// Source-order scratch allocation diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Actual shared CPU allocator event.
    Cpu(SoundAllocatorEvent),
    /// Completed source store.
    Store(Store),
}
/// Scratch access or allocation failure.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Retirement requires the exact successfully retired context of this loader.
    Retirement,
    /// The one-shot tail already started.
    AlreadyStarted,
    /// The original allocation/pointer writer has not run.
    MissingAllocation,
    /// Descriptor access failed.
    Descriptor(DescriptorError),
    /// Pointer does not resolve to this actual descriptor.
    ForeignChunk {
        /// Source access.
        pc: u32,
        /// Rejected pointer.
        address: u32,
    },
    /// Host storage could not be reserved after the guest allocation.
    HostAllocation,
}
/// Move-only scratch owner sharing the constructor's actual CPU allocation history.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct LoaderStorage {
    context_identity: Option<crate::sound_voice_init::SoundContextIdentity>,
    started: bool,
    chunk_global: Option<u32>,
    read_global: Option<u32>,
    chunk: Option<ChunkDescriptor>,
    buffer: Vec<Option<u8>>,
}
impl Default for LoaderStorage {
    fn default() -> Self {
        Self::new()
    }
}
impl LoaderStorage {
    pub(crate) fn retire_pointer_52414(
        &mut self,
        context: &crate::sound_context_init::ContextInitState,
        buffer: bool,
    ) -> Result<crate::sound_command_storage::Store, Error> {
        if !context.is_retired() || !self.belongs_to(context.identity()) {
            return Err(Error::Retirement);
        }
        let (pc, address, target) = if buffer {
            (0x5247C, 0x7DA2C, &mut self.read_global)
        } else {
            (0x52478, 0x7D9F0, &mut self.chunk_global)
        };
        let previous = target.ok_or(Error::MissingAllocation)?;
        *target = Some(0);
        let before = previous.to_le_bytes().map(Some);
        Ok(crate::sound_command_storage::Store {
            pc,
            address,
            width: 4,
            before,
            after: [Some(0); 4],
        })
    }
    /// Creates unknown pointer globals and no allocated payload.
    pub const fn new() -> Self {
        Self {
            context_identity: None,
            started: false,
            chunk_global: None,
            read_global: None,
            chunk: None,
            buffer: Vec::new(),
        }
    }
    /// Takes the already allocated constructor payloads; no allocation or source store runs here.
    pub(crate) fn from_allocated(
        chunk: ChunkDescriptor,
        read_address: u32,
        buffer: Vec<Option<u8>>,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> Self {
        Self {
            context_identity: Some(identity.clone()),
            started: true,
            chunk_global: Some(chunk.guest_base()),
            read_global: Some(read_address),
            chunk: Some(chunk),
            buffer,
        }
    }
    pub(crate) fn belongs_to(
        &self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> bool {
        self.context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
    }
    /// Runs the two allocations and both pointer stores, even when a guest allocation returns zero.
    pub fn allocate_tail(
        &mut self,
        cpu: &mut SoundInitAllocator,
        mut observe: impl FnMut(Event),
    ) -> Result<(), Error> {
        if self.started {
            return Err(Error::AlreadyStarted);
        }
        self.started = true;
        let chunk = cpu.allocate_aligned_observed(0x68, 0x523E8, &mut |e| observe(Event::Cpu(e)));
        self.chunk = Some(ChunkDescriptor::new(chunk));
        self.chunk_global = Some(chunk);
        observe(Event::Store(Store {
            pc: 0x523F0,
            address: 0x7D9F0,
            value: chunk,
        }));
        let buffer =
            cpu.allocate_aligned_observed(0x4000, 0x523F4, &mut |e| observe(Event::Cpu(e)));
        if buffer != 0 {
            self.buffer
                .try_reserve_exact(0x4000)
                .map_err(|_| Error::HostAllocation)?;
            self.buffer.resize(0x4000, None);
        }
        self.read_global = Some(buffer);
        observe(Event::Store(Store {
            pc: 0x52408,
            address: 0x7DA2C,
            value: buffer,
        }));
        Ok(())
    }
    /// Actual global `gp+10D8`, including a completed null store.
    pub const fn chunk_global(&self) -> Option<u32> {
        self.chunk_global
    }
    /// Actual global `gp+1114`, including a completed null store.
    pub const fn read_global(&self) -> Option<u32> {
        self.read_global
    }
    /// Current chunk payload; its pointer may be a retained null allocation.
    pub const fn chunk(&self) -> Option<&ChunkDescriptor> {
        self.chunk.as_ref()
    }
    /// Read-buffer bytes, unknown until the actual read service writes them.
    pub fn buffer(&self) -> &[Option<u8>] {
        &self.buffer
    }
    pub(crate) fn parts_mut(
        &mut self,
    ) -> Result<(&mut ChunkDescriptor, u32, &mut [Option<u8>]), Error> {
        Ok((
            self.chunk.as_mut().ok_or(Error::MissingAllocation)?,
            self.read_global.ok_or(Error::MissingAllocation)?,
            &mut self.buffer,
        ))
    }
    /// Executes the four reached chunk stores `52958..5296C` before the MODE1 loader call.
    pub fn prepare_language_chunk(&mut self, mut observe: impl FnMut(Event)) -> Result<(), Error> {
        let pointer = self.chunk_global.ok_or(Error::MissingAllocation)?;
        let buffer = self.read_global.ok_or(Error::MissingAllocation)?;
        let chunk = self.chunk.as_mut().ok_or(Error::MissingAllocation)?;
        for (pc, offset, value) in [
            (0x52958, 0x54, buffer),
            (0x52960, 0x4C, 0x4000),
            (0x52968, 4, 2),
            (0x5296C, 0xC, 1),
        ] {
            chunk
                .store_word_at(pc, offset, value)
                .map_err(Error::Descriptor)?;
            observe(Event::Store(Store {
                pc,
                address: pointer.wrapping_add(offset),
                value,
            }));
        }
        Ok(())
    }
    /// Executes the existing loader on the sole allocated chunk without exposing replacement.
    pub fn load<C, B, R, T>(
        &mut self,
        services: crate::sound_spsx_load::LoadServices<'_, C, B, R, T>,
        input: crate::sound_spsx_load::LoadInput,
        observe: impl FnMut(crate::sound_spsx_load::Event),
    ) -> Result<crate::sound_spsx_load::LoadResult<C, B, R, T>, Error>
    where
        C: crate::sound_spsx_load::ContextAccess,
        B: crate::sound_mode1::BufferService,
        R: crate::sound_spsx_load::ReadService<C, B>,
        T: crate::sound_spsx_load::OrdinaryResourceTable,
    {
        let descriptor = self.chunk.as_mut().ok_or(Error::MissingAllocation)?;
        Ok(crate::sound_spsx_load::load_50274(
            descriptor, services, input, observe,
        ))
    }
}
impl crate::sound_transfer::Chunks for LoaderStorage {
    type Error = Error;
    fn word(&self, address: u32, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        let chunk = self.chunk.as_ref().ok_or(Error::MissingAllocation)?;
        if chunk.guest_base() != address {
            return Err(Error::ForeignChunk { pc, address });
        }
        chunk.read_word_at(pc, offset).map_err(Error::Descriptor)
    }
    fn store(&mut self, address: u32, offset: u32, pc: u32, value: u32) -> Result<(), Self::Error> {
        let chunk = self.chunk.as_mut().ok_or(Error::MissingAllocation)?;
        if chunk.guest_base() != address {
            return Err(Error::ForeignChunk { pc, address });
        }
        chunk
            .store_word_at(pc, offset, value)
            .map_err(Error::Descriptor)
    }
}
