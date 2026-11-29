//! Source-ordered MODE0 SPSX loading at `502DC..50410`.
//!
//! A suspended call retains its actual resource, allocator and transfer owners. A false `4C914`
//! result is a pending wait, never success; resumption does not repeat allocation or relocation.
//! Transfer completion still requires the backend's actual IRQ and is not inferred from a poll.
use crate::sound_context_init::ContextInitState;
use crate::sound_spsx_load::{OrdinaryResourceTable, SPU_DESCRIPTOR_ADDRESS, Store, StoreTarget};
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError, SpuAllocatorStore};
use crate::sound_transfer::{self, Backend, Chunks};
use crate::sound_voice_init::SoundVoiceInit;

/// Source effects, including every event emitted by the shared transfer helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Offered source call to `4C914` before its effects or failure.
    Poll {
        /// Original call site.
        pc: u32,
    },
    /// Offered `4C948` at `50318`; its return bits are ignored by the loader.
    Enqueue(sound_transfer::Input),
    /// Completed actual transfer-helper effect.
    Transfer(sound_transfer::Event),
    /// Completed SPU allocator store.
    Spu(SpuAllocatorStore),
    /// Completed resource store.
    Store(Store),
}
/// Required transfer service. A component adapter must expose its real context identity/address.
pub trait Transfers {
    /// Service failure with the completed source prefix retained.
    type Error;
    /// Actual sound context address read by `50280`.
    fn context_base(&self) -> u32;
    /// Executes one `4C914` invocation; no completion may be invented for a false return.
    fn poll(&mut self, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error>;
    /// Executes `4C948` against the same owners.
    fn enqueue(
        &mut self,
        input: sound_transfer::Input,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
}
/// Actual borrowed context and second command pool, with required descriptor/backend services.
pub struct NativeTransfers<'a, C, B> {
    context: &'a mut ContextInitState,
    voices: &'a mut SoundVoiceInit,
    chunks: &'a mut C,
    backend: &'a mut B,
}
impl<'a, C, B> NativeTransfers<'a, C, B> {
    /// Borrows existing owners; the transfer helpers enforce their private context binding.
    pub const fn new(
        context: &'a mut ContextInitState,
        voices: &'a mut SoundVoiceInit,
        chunks: &'a mut C,
        backend: &'a mut B,
    ) -> Self {
        Self {
            context,
            voices,
            chunks,
            backend,
        }
    }
}
impl<C: Chunks, B: Backend<C>> Transfers for NativeTransfers<'_, C, B> {
    type Error = sound_transfer::Error<C::Error, B::Error>;
    fn context_base(&self) -> u32 {
        self.context.global_context()
    }
    fn poll(&mut self, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error> {
        sound_transfer::poll(self.context, self.voices, self.chunks, self.backend, |e| {
            observe(Event::Transfer(e))
        })
    }
    fn enqueue(
        &mut self,
        input: sound_transfer::Input,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        sound_transfer::enqueue(
            self.context,
            self.voices,
            self.chunks,
            self.backend,
            input,
            |e| observe(Event::Transfer(e)),
        )
    }
}
/// Result of executing until the next false poll or the source return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The original busy loop will invoke `4C914` again at this call site.
    Waiting {
        /// Original `jal` instruction.
        pc: u32,
    },
    /// Source return value, including a genuine null allocation/context result.
    Returned(u32),
}
/// Terminal error; the call cannot be retried from a diagnostically advanced position.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<S, T> {
    /// The call previously returned or failed.
    Terminal,
    /// Actual transfer failure.
    Transfer(S),
    /// Actual allocator failure.
    Allocator(SpuAllocatorError),
    /// Required header/descriptor access failed.
    Resource(T),
    /// Null resource dereferenced at `50324`, after the transfer was offered.
    NullResource,
}
/// Result of the actual nested IRQ helper, preserving descriptor/backend/resource error types.
pub type IrqResult<C, B, T> = Result<
    u32,
    Error<
        sound_transfer::Error<<C as Chunks>::Error, <B as Backend<C>>::Error>,
        <T as OrdinaryResourceTable>::Error,
    >,
>;
#[derive(Clone, Copy)]
enum Stage {
    Entry,
    Before,
    After,
    Terminal,
}
/// One borrowed MODE0 call. Resource and allocator identities cannot change while it is waiting.
pub struct Load<'a, S, T> {
    transfers: S,
    allocator: &'a mut SpuAllocator,
    resource: Option<&'a mut T>,
    bytes: u32,
    cpu_source: u32,
    stage: Stage,
}
impl<'a, S: Transfers, T: OrdinaryResourceTable> Load<'a, S, T> {
    /// Takes the actual owners and MODE0 arguments `a3` and the fifth stack argument.
    pub const fn new(
        transfers: S,
        allocator: &'a mut SpuAllocator,
        resource: Option<&'a mut T>,
        bytes: u32,
        cpu_source: u32,
    ) -> Self {
        Self {
            transfers,
            allocator,
            resource,
            bytes,
            cpu_source,
            stage: Stage::Entry,
        }
    }
    /// Continues the original call, yielding only at a false transfer poll.
    pub fn step(
        &mut self,
        mut observe: impl FnMut(Event),
    ) -> Result<Progress, Error<S::Error, T::Error>> {
        let stage = std::mem::replace(&mut self.stage, Stage::Terminal);
        if matches!(stage, Stage::Terminal) {
            return Err(Error::Terminal);
        }
        if matches!(stage, Stage::Entry) && self.transfers.context_base() == 0 {
            return Ok(Progress::Returned(0));
        }
        if matches!(stage, Stage::Entry | Stage::Before) {
            observe(Event::Poll { pc: 0x502E0 });
            if self.transfers.poll(&mut observe).map_err(Error::Transfer)? == 0 {
                self.stage = Stage::Before;
                return Ok(Progress::Waiting { pc: 0x502E0 });
            }
            let spu = self
                .allocator
                .allocate_4c6bc_observed(SPU_DESCRIPTOR_ADDRESS, self.bytes, |e| {
                    observe(Event::Spu(e))
                })
                .map_err(Error::Allocator)?;
            if spu == 0 {
                return Ok(Progress::Returned(0));
            }
            let input = sound_transfer::Input {
                chunk: 0,
                source: self.cpu_source,
                destination: spu,
                bytes: self.bytes,
            };
            observe(Event::Enqueue(input));
            self.transfers
                .enqueue(input, &mut observe)
                .map_err(Error::Transfer)?;
            let resource = self.resource.as_deref_mut().ok_or(Error::NullResource)?;
            if resource.resource_address() == 0 {
                return Err(Error::NullResource);
            }
            relocate(resource, spu, &mut observe).map_err(Error::Resource)?;
        }
        observe(Event::Poll { pc: 0x503FC });
        if self.transfers.poll(&mut observe).map_err(Error::Transfer)? == 0 {
            self.stage = Stage::After;
            return Ok(Progress::Waiting { pc: 0x503FC });
        }
        let resource = self.resource.as_deref().ok_or(Error::NullResource)?;
        Ok(Progress::Returned(resource.resource_address()))
    }
}
impl<C: Chunks, B: Backend<C>, T: OrdinaryResourceTable> Load<'_, NativeTransfers<'_, C, B>, T> {
    /// Delivers an actual external completion IRQ while this call owns the pending transfer.
    /// This does not synthesize a completion merely because the loader is waiting.
    pub fn complete_irq(&mut self, mut observe: impl FnMut(Event)) -> IrqResult<C, B, T> {
        if matches!(self.stage, Stage::Terminal) {
            return Err(Error::Terminal);
        }
        let t = &mut self.transfers;
        let result = sound_transfer::complete_irq(t.context, t.voices, t.chunks, t.backend, |e| {
            observe(Event::Transfer(e))
        })
        .map_err(Error::Transfer);
        if result.is_err() {
            self.stage = Stage::Terminal;
        }
        result
    }
}
fn relocate<T: OrdinaryResourceTable>(
    resource: &mut T,
    spu: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), T::Error> {
    let count = resource.header_word(0, 0x50324)?;
    for (pc, offset) in [(0x5032C, 8), (0x50334, 4)] {
        resource.store_header_word_at(offset, 0, pc)?;
        observe(Event::Store(Store {
            pc,
            target: StoreTarget::Resource { offset },
            address: resource.resource_address().wrapping_add(offset),
            width: 4,
            value: 0,
        }));
    }
    if count == 0 {
        return Ok(());
    }
    let mut cumulative = 0u32;
    let mut index = 0u32;
    loop {
        let size = resource.descriptor_word(index, 0x10, 0x50350)? & 0xFFFFF;
        word(
            resource,
            index,
            0x50358,
            0x10,
            spu.wrapping_add(cumulative),
            observe,
        )?;
        word(
            resource,
            index,
            0x50378,
            0,
            (size >> 4).wrapping_mul(28),
            observe,
        )?;
        let flags = resource.descriptor_half(index, 0xE, 0x50388)?;
        // 5039C is the branch delay slot and runs regardless of this comparison.
        cumulative = cumulative.wrapping_add(size);
        if flags & 0x1F < 4 {
            half(resource, index, 0x503A4, 0xE, flags | 4, observe)?;
        }
        if resource.descriptor_half(index, 0xA, 0x503B4)? != 0 {
            let flags = resource.descriptor_half(index, 0xC, 0x503C4)?;
            if (flags >> 8) & 0x7F < 0x20 {
                half(resource, index, 0x503E0, 0xC, flags | 0x2000, observe)?;
            }
        }
        let count = resource.header_word(0, 0x503E4)?;
        index = index.wrapping_add(1);
        if index >= count {
            return Ok(());
        }
    }
}
fn word<T: OrdinaryResourceTable>(
    resource: &mut T,
    index: u32,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), T::Error> {
    let base = resource.descriptor_address(index, pc)?;
    resource.store_descriptor_word_at(index, offset, value, pc)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::ResourceDescriptor { index, offset },
        address: base.wrapping_add(offset),
        width: 4,
        value,
    }));
    Ok(())
}
fn half<T: OrdinaryResourceTable>(
    resource: &mut T,
    index: u32,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<(), T::Error> {
    let base = resource.descriptor_address(index, pc)?;
    resource.store_descriptor_half_at(index, offset, value, pc)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::ResourceDescriptor { index, offset },
        address: base.wrapping_add(offset),
        width: 2,
        value: u32::from(value),
    }));
    Ok(())
}
