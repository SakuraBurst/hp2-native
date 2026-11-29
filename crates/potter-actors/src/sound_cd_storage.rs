//! CD completion borrowing the actual loader, stream descriptors, buffer records and CPU bytes.
use crate::sound_buffer::{BufferContext, BufferError};
use crate::sound_cd_complete::{self, CdDevice, DescriptorStorage, Event};
use crate::sound_context_init::ContextInitState;
use crate::sound_context_owner::SoundContextOwner;
use crate::sound_loader_storage::{self, LoaderStorage};
use crate::sound_mode1::{StreamContext, StreamError};
use crate::sound_spsx_load::{ChunkDescriptor, DescriptorError};

/// Actual bounded storage/ownership error, before any rejected access changes bytes.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// An overlapping native storage borrow prevented a source access.
    BorrowConflict,
    /// Constructor allocation bytes/pointers have no reaching writers.
    MissingAllocation,
    /// Host storage allocation failed.
    HostAllocation,
    /// Loader access failed.
    Loader(sound_loader_storage::Error),
    /// Loader descriptor access failed.
    Descriptor(DescriptorError),
    /// Actual stream descriptor access failed.
    Stream(StreamError),
    /// A raw stream result cannot be represented without discarding byte validity.
    PartialDescriptor {
        /// Actual descriptor pointer.
        address: u32,
        /// Descriptor field offset.
        offset: u32,
    },
    /// Actual buffer record access failed.
    Buffer(BufferError),
    /// No allocated CPU buffer owns the complete requested span, or two spans alias.
    CpuAddress {
        /// Original source/device instruction.
        pc: u32,
        /// Rejected CPU address.
        address: u32,
        /// Requested byte count.
        bytes: usize,
    },
}
#[derive(Debug, hp2_checkpoint::Snapshot)]
struct CpuBuffer {
    base: u32,
    bytes: Vec<Option<u8>>,
}
/// Actual CPU buffers allocated by the stream constructor. Bytes start unknown, not zeroed.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct CpuBuffers {
    buffers: Vec<CpuBuffer>,
}
impl CpuBuffers {
    pub(crate) fn from_constructor(state: &ContextInitState) -> Result<Self, Error> {
        let mut buffers: Vec<CpuBuffer> = Vec::new();
        buffers
            .try_reserve_exact(state.stream().slots().len())
            .map_err(|_| Error::HostAllocation)?;
        for slot in state.stream().slots() {
            let base = slot
                .words()
                .get(0x54 / 4)
                .copied()
                .flatten()
                .ok_or(Error::MissingAllocation)?;
            let length = slot
                .words()
                .get(0x4C / 4)
                .copied()
                .flatten()
                .ok_or(Error::MissingAllocation)?;
            if base == 0 || length != 0x8000 || base.checked_add(length).is_none() {
                return Err(Error::MissingAllocation);
            }
            if buffers
                .iter()
                .any(|b| overlaps(base, 0x8000, b.base, b.bytes.len()))
            {
                return Err(Error::CpuAddress {
                    pc: 0x500B4,
                    address: base,
                    bytes: 0x8000,
                });
            }
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(0x8000)
                .map_err(|_| Error::HostAllocation)?;
            bytes.resize(0x8000, None);
            buffers.push(CpuBuffer { base, bytes });
        }
        Ok(Self { buffers })
    }
    // Temporarily lends an actual caller-owned static image span to DMA3.
    pub(crate) fn attach_external(
        &mut self,
        base: u32,
        bytes: Vec<Option<u8>>,
    ) -> Result<(), Error> {
        if base == 0
            || base
                .checked_add(u32::try_from(bytes.len()).map_err(|_| Error::HostAllocation)?)
                .is_none()
            || self
                .buffers
                .iter()
                .any(|b| overlaps(base, bytes.len(), b.base, b.bytes.len()))
        {
            return Err(Error::CpuAddress {
                pc: 0x5286C,
                address: base,
                bytes: bytes.len(),
            });
        }
        self.buffers.push(CpuBuffer { base, bytes });
        Ok(())
    }
    pub(crate) fn take_external(&mut self, base: u32) -> Result<Vec<Option<u8>>, Error> {
        let index = self
            .buffers
            .iter()
            .position(|b| b.base == base)
            .ok_or(Error::MissingAllocation)?;
        Ok(self.buffers.remove(index).bytes)
    }
    /// Read-only diagnostics retaining unknown bytes of the actual allocation.
    pub fn buffer(&self, index: usize) -> Option<(u32, &[Option<u8>])> {
        self.buffers
            .get(index)
            .map(|buffer| (buffer.base, buffer.bytes.as_slice()))
    }
}
/// Temporary borrows of actual live owners. It cannot replace any payload or mint a context.
pub struct Storage<'a> {
    chunk: &'a mut ChunkDescriptor,
    loader_base: u32,
    loader_bytes: &'a mut [Option<u8>],
    buffers: &'a mut BufferContext,
    streams: &'a mut StreamContext,
    cpu: &'a mut CpuBuffers,
}
impl Storage<'_> {
    /// Detects any physical overlap, including partial spans and unknown payload bytes.
    pub(crate) fn overlaps_cpu(&self, address: u32, bytes: usize) -> bool {
        let address = u64::from(address & 0x00FF_FFFF);
        let end = address.saturating_add(bytes as u64);
        std::iter::once((self.loader_base, self.loader_bytes.len()))
            .chain(self.cpu.buffers.iter().map(|b| (b.base, b.bytes.len())))
            .any(|(base, len)| {
                let physical = u64::from(base & 0x00FF_FFFF);
                base != 0 && address < physical.saturating_add(len as u64) && end > physical
            })
    }
    pub(crate) fn streams(&self) -> &StreamContext {
        self.streams
    }
    pub(crate) fn streams_mut(&mut self) -> &mut StreamContext {
        self.streams
    }
    pub(crate) fn loader_chunk(&self) -> &ChunkDescriptor {
        self.chunk
    }
    pub(crate) fn loader_chunk_mut(&mut self) -> &mut ChunkDescriptor {
        self.chunk
    }
    pub(crate) fn loader_buffer_prefix<E>(
        &mut self,
        address: u32,
        bytes: u32,
        observe: impl FnMut(crate::sound_buffer::Store),
    ) -> Result<crate::sound_buffer::RequestOutcome, crate::sound_buffer::RequestError<E>> {
        crate::sound_buffer::request_prefix_4cc7c(Some(self.buffers), address, bytes, observe)
    }
    pub(crate) fn loader_buffer_serial(
        &self,
        id: crate::sound_buffer::BufferId,
    ) -> Result<u32, BufferError> {
        self.buffers.serial_4cc68(Some(id))
    }
    pub(crate) fn loader_buffer_release(
        &mut self,
        address: u32,
        observe: impl FnMut(crate::sound_buffer::Store),
    ) -> Result<(), Error> {
        let id = if address == 0 || self.buffers.mode() != 1 {
            None
        } else {
            let id = self.chunk.buffer_id().ok_or(Error::MissingAllocation)?;
            if address != id.guest_address() {
                return Err(Error::Buffer(BufferError::ForeignAddress { address }));
            }
            Some(id)
        };
        self.buffers
            .release_4cd80(id, observe)
            .map(|_| ())
            .map_err(Error::Buffer)
    }
    /// A source read observes the current CPU bytes at the SDK write, never an earlier read snapshot.
    /// Invalid/ambiguous spans stay empty so the physical channel rejects them after its CHCR store.
    pub(crate) fn dma_source(&self, address: u32) -> crate::sound_native_dma4::Source<'_> {
        let mut found = None;
        if matches!(address >> 24, 0 | 0x80 | 0xA0) {
            let physical = address & 0x00FF_FFFF;
            for (base, bytes) in std::iter::once((self.loader_base, &*self.loader_bytes)).chain(
                self.cpu
                    .buffers
                    .iter()
                    .map(|b| (b.base, b.bytes.as_slice())),
            ) {
                if base == 0 || !matches!(base >> 24, 0 | 0x80 | 0xA0) {
                    continue;
                }
                let offset = physical
                    .checked_sub(base & 0x00FF_FFFF)
                    .and_then(|v| usize::try_from(v).ok());
                if let Some(bytes) = offset
                    .filter(|offset| *offset < bytes.len())
                    .and_then(|offset| bytes.get(offset..))
                {
                    if found.is_some() {
                        return crate::sound_native_dma4::Source {
                            address,
                            bytes: &[],
                        };
                    }
                    found = Some(bytes);
                }
            }
        }
        crate::sound_native_dma4::Source {
            address,
            bytes: found.unwrap_or(&[]),
        }
    }
    fn cpu_span(
        &self,
        pc: u32,
        address: u32,
        bytes: usize,
    ) -> Result<(usize, std::ops::Range<usize>), Error> {
        let mut result = None;
        for (index, (base, length)) in std::iter::once((self.loader_base, self.loader_bytes.len()))
            .chain(
                self.cpu
                    .buffers
                    .iter()
                    .map(|buffer| (buffer.base, buffer.bytes.len())),
            )
            .enumerate()
        {
            if base != 0
                && let Some(range) = span(base, length, address, bytes)
            {
                if result.is_some() {
                    return Err(Error::CpuAddress { pc, address, bytes });
                }
                result = Some((index, range));
            }
        }
        result.ok_or(Error::CpuAddress { pc, address, bytes })
    }
}
impl DescriptorStorage for Storage<'_> {
    type Error = Error;
    fn descriptor_word(&self, address: u32, offset: u32, _pc: u32) -> Result<Option<u32>, Error> {
        if address == self.chunk.guest_base() && address != 0 {
            self.chunk.word(offset).map_err(Error::Descriptor)
        } else {
            self.streams()
                .word_at_address(address, offset)
                .map_err(Error::Stream)
        }
    }
    fn store_descriptor_word(
        &mut self,
        address: u32,
        offset: u32,
        pc: u32,
        value: u32,
    ) -> Result<(), Error> {
        if address == self.chunk.guest_base() && address != 0 {
            self.chunk
                .store_word_at(pc, offset, value)
                .map_err(Error::Descriptor)
        } else {
            self.streams_mut()
                .store_at_address(address, offset, value)
                .map_err(Error::Stream)
        }
    }
    fn read_descriptor_bytes(
        &self,
        address: u32,
        offset: u32,
        pc: u32,
    ) -> Result<[Option<u8>; 4], Error> {
        if address == self.chunk.guest_base() && address != 0 {
            self.chunk
                .read_bytes_at(pc, offset)
                .map_err(Error::Descriptor)
        } else {
            stream_read_bytes(self.streams, address, offset)
        }
    }
    fn store_descriptor_bytes(
        &mut self,
        address: u32,
        offset: u32,
        pc: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), Error> {
        if address == self.chunk.guest_base() && address != 0 {
            return self
                .chunk
                .store_bytes_at(pc, offset, bytes)
                .map_err(Error::Descriptor);
        }
        let current = stream_read_bytes(self.streams, address, offset)?;
        if bytes.iter().all(Option::is_some) {
            let value = known_word(bytes).ok_or(Error::PartialDescriptor { address, offset })?;
            self.streams_mut()
                .store_at_address(address, offset, value)
                .map_err(Error::Stream)
        } else if bytes.iter().all(Option::is_none) && current.iter().all(Option::is_none) {
            Ok(())
        } else {
            Err(Error::PartialDescriptor { address, offset })
        }
    }
    fn buffer_word(&self, address: u32, offset: u32, _pc: u32) -> Result<Option<u32>, Error> {
        self.buffers
            .word_at_address(address, offset)
            .map_err(Error::Buffer)
    }
    fn read_cpu(&self, address: u32, pc: u32, output: &mut [u8]) -> Result<bool, Error> {
        let (index, range) = self.cpu_span(pc, address, output.len())?;
        let source = if index == 0 {
            &*self.loader_bytes
        } else {
            self.cpu
                .buffers
                .get(index.saturating_sub(1))
                .map(|buffer| buffer.bytes.as_slice())
                .ok_or(Error::CpuAddress {
                    pc,
                    address,
                    bytes: output.len(),
                })?
        }
        .get(range)
        .ok_or(Error::CpuAddress {
            pc,
            address,
            bytes: output.len(),
        })?;
        if source.iter().any(Option::is_none) {
            return Ok(false);
        }
        for (out, byte) in output.iter_mut().zip(source) {
            if let Some(byte) = byte {
                *out = *byte;
            }
        }
        Ok(true)
    }
    fn write_cpu(&mut self, address: u32, pc: u32, input: &[u8]) -> Result<(), Error> {
        let (index, range) = self.cpu_span(pc, address, input.len())?;
        let target = if index == 0 {
            &mut *self.loader_bytes
        } else {
            self.cpu
                .buffers
                .get_mut(index.saturating_sub(1))
                .map(|buffer| buffer.bytes.as_mut_slice())
                .ok_or(Error::CpuAddress {
                    pc,
                    address,
                    bytes: input.len(),
                })?
        }
        .get_mut(range)
        .ok_or(Error::CpuAddress {
            pc,
            address,
            bytes: input.len(),
        })?;
        for (target, byte) in target.iter_mut().zip(input) {
            *target = Some(*byte);
        }
        Ok(())
    }
}
impl crate::sound_transfer::Chunks for Storage<'_> {
    type Error = Error;
    fn word(&self, address: u32, offset: u32, pc: u32) -> Result<u32, Error> {
        self.descriptor_word(address, offset, pc)?
            .ok_or(Error::PartialDescriptor { address, offset })
    }
    fn store(&mut self, address: u32, offset: u32, pc: u32, value: u32) -> Result<(), Error> {
        self.store_descriptor_word(address, offset, pc, value)
    }
}
/// Result of the same-owner callback composition, preserving the nested source error.
pub type CompletionResult<E> = Result<Result<(), sound_cd_complete::Error<Error, E>>, Error>;
/// Executes `4CDB0` with the context's actual current first-pool command and storage owners.
pub fn callback<D, E>(
    owner: &mut SoundContextOwner,
    loader: &mut LoaderStorage,
    status: u32,
    device: &mut D,
    observe: &mut dyn FnMut(Event),
) -> CompletionResult<E>
where
    D: for<'a> CdDevice<Storage<'a>, Error = E>,
{
    let (core, buffers, streams, cpu) = owner.completion_parts_mut();
    let (chunk, loader_base, loader_bytes) = loader.parts_mut().map_err(Error::Loader)?;
    let mut storage = Storage {
        chunk,
        loader_base,
        loader_bytes,
        buffers,
        streams,
        cpu,
    };
    Ok(sound_cd_complete::callback_4cdb0(
        core,
        status,
        &mut storage,
        device,
        observe,
    ))
}
pub(crate) fn with_native_storage<T>(
    owner: &mut SoundContextOwner,
    loader: &mut LoaderStorage,
    action: impl FnOnce(&mut ContextInitState, &mut Storage<'_>) -> T,
) -> Result<T, Error> {
    let (core, buffers, streams, cpu) = owner.completion_parts_mut();
    let (chunk, loader_base, loader_bytes) = loader.parts_mut().map_err(Error::Loader)?;
    let mut storage = Storage {
        chunk,
        loader_base,
        loader_bytes,
        buffers,
        streams,
        cpu,
    };
    Ok(action(core, &mut storage))
}
fn stream_read_bytes(
    streams: &StreamContext,
    address: u32,
    offset: u32,
) -> Result<[Option<u8>; 4], Error> {
    for index in 0..streams.count() {
        let base = streams
            .array_base()
            .wrapping_add(index.wrapping_mul(crate::sound_mode1::STREAM_SLOT_STRIDE));
        if base != address {
            continue;
        }
        let bytes = streams
            .slot_bytes(index as usize)
            .ok_or(Error::PartialDescriptor { address, offset })?;
        let start =
            usize::try_from(offset).map_err(|_| Error::PartialDescriptor { address, offset })?;
        let end = start
            .checked_add(4)
            .ok_or(Error::PartialDescriptor { address, offset })?;
        let source = bytes
            .get(start..end)
            .ok_or(Error::PartialDescriptor { address, offset })?;
        let mut result = [None; 4];
        for (index, byte) in source.iter().enumerate() {
            if let Some(slot) = result.get_mut(index) {
                *slot = *byte;
            }
        }
        return Ok(result);
    }
    Err(Error::Stream(StreamError::ForeignAddress { address }))
}

fn known_word(bytes: [Option<u8>; 4]) -> Option<u32> {
    let mut value = 0u32;
    for (index, byte) in bytes.into_iter().enumerate() {
        let shift = u32::try_from(index).ok()?.checked_mul(8)?;
        value |= u32::from(byte?) << shift;
    }
    Some(value)
}

fn span(base: u32, length: usize, address: u32, bytes: usize) -> Option<std::ops::Range<usize>> {
    let offset = usize::try_from(address.checked_sub(base)?).ok()?;
    let end = offset.checked_add(bytes)?;
    (end <= length).then_some(offset..end)
}
fn overlaps(a: u32, an: usize, b: u32, bn: usize) -> bool {
    let a = u64::from(a);
    let b = u64::from(b);
    a < b.saturating_add(u64::try_from(bn).unwrap_or(u64::MAX))
        && b < a.saturating_add(u64::try_from(an).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod external_image_tests {
    use super::*;
    #[test]
    #[allow(clippy::unwrap_used)]
    fn overlap_overflow_and_stale_destination_are_errors() {
        let mut cpu = CpuBuffers {
            buffers: Vec::new(),
        };
        cpu.attach_external(0x80FC0, vec![None; 0x2800]).unwrap();
        assert!(cpu.attach_external(0x82FC0, vec![None; 2048]).is_err());
        assert!(cpu.attach_external(u32::MAX, vec![None; 2]).is_err());
        assert_eq!(cpu.take_external(0x80FC0).unwrap().len(), 0x2800);
        assert!(cpu.take_external(0x80FC0).is_err());
    }
}
