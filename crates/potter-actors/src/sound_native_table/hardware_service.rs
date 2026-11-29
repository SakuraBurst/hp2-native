//! Original hardware tail on the same live table, voices, SDK, CD/DMA and SPU allocator.
use super::*;
use crate::sound_context_init::ContextInitAccessError;
use crate::sound_native_machine::{self as machine, Machine};
use crate::sound_native_service as service;
use crate::sound_sdk_platform::{self as sdk, Platform};
use crate::sound_spu_allocator::{SpuAllocatorError, SpuAllocatorStore};
use crate::sound_voice_init::{SoundVoiceInit, VoiceAccessError};
use std::cell::RefCell;
/// Actual owner failure at a live hardware-tail operation.
#[derive(Debug)]
pub enum HardwareAccessError {
    /// A required initialized owner is unavailable or the call already failed.
    Lifecycle,
    /// Actual context field rejected an access.
    Context(ContextInitAccessError),
    /// Actual voice payload rejected an access.
    Voice(VoiceAccessError),
    /// Native CD/DMA/identity service failed.
    Machine(machine::Error),
    /// Actual SDK voice/register operation failed.
    Sdk(sdk::LiveVoiceError<machine::Error>),
    /// Actual context reverb attributes or SDK/device operation failed.
    Reverb(sdk::LiveReverbError<machine::Error>),
    /// Actual SPU reservation failed after its prefix.
    Spu(SpuAllocatorError),
    /// The exact source callee remains outside the currently integrated facade.
    Unsupported {
        /// Original callee or access PC.
        pc: u32,
    },
}
impl fmt::Display for HardwareAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native hardware tail: {self:?}")
    }
}
impl std::error::Error for HardwareAccessError {}
/// Terminal hardware-tail failure with all completed mutations retained.
#[derive(Debug)]
pub enum HardwareError {
    /// Guard rejected the owner before source execution.
    Guard(HardwareAccessError),
    /// Source pass failed after its completed prefix.
    Source(service::ServiceError<HardwareAccessError>),
}
impl fmt::Display for HardwareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native hardware service: {self:?}")
    }
}
impl std::error::Error for HardwareError {}
/// Completed native hardware-tail effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HardwareEvent {
    /// Original service calls, consumed returns and payload stores.
    Service(service::Event),
    /// Actual SPU reservation store.
    Spu(SpuAllocatorStore),
}
struct Owner<'a, 'o, O, F> {
    table: &'a mut LiveTable,
    platform: &'a mut Platform<Machine, O>,
    voices: &'a mut SoundVoiceInit,
    reservation: &'a [u32; 10],
    budget: usize,
    observe: &'a RefCell<&'o mut F>,
}
impl<O: FnMut(sdk::Event), F: FnMut(HardwareEvent)> service::WholeOwner for Owner<'_, '_, O, F> {
    type Error = HardwareAccessError;
    fn context_base(&self) -> u32 {
        self.table.context.core().global_context()
    }
    fn physical_voice_count(&self) -> usize {
        self.voices.voices().len()
    }
    fn voice_location(&self, address: u32) -> Option<service::VoiceLocation> {
        self.voices
            .voices()
            .iter()
            .enumerate()
            .find_map(|(index, node)| {
                let offset = address.wrapping_sub(node.guest_base());
                (offset < 0x54).then_some(service::VoiceLocation { index, offset })
            })
    }
    fn context_read_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error> {
        if width != 4 {
            return Err(HardwareAccessError::Unsupported { pc });
        }
        self.table
            .context
            .context_word(offset)
            .map_err(HardwareAccessError::Context)
    }
    fn context_store_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        if width != 4 {
            return Err(HardwareAccessError::Unsupported { pc });
        }
        let previous = self
            .table
            .context
            .context_word(offset)
            .map_err(HardwareAccessError::Context)?;
        self.table
            .context
            .store_core_word(pc, offset, value, &mut |_| {})
            .map_err(HardwareAccessError::Context)?;
        Ok(previous)
    }
    fn voice_read_bits(
        &mut self,
        _pc: u32,
        index: usize,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error> {
        self.voices
            .voices()
            .get(index)
            .ok_or(HardwareAccessError::Voice(VoiceAccessError::InvalidIndex {
                index,
            }))?
            .bits(offset, width)
            .ok_or(HardwareAccessError::Voice(
                VoiceAccessError::InvalidOffset { offset, width },
            ))
    }
    fn voice_store_bits(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        let previous = self.voice_read_bits(pc, index, offset, width)?;
        self.voices
            .store_voice_bits(index, pc, offset, width, value, &mut |_| {})
            .map_err(HardwareAccessError::Voice)?;
        Ok(previous)
    }
    fn call(&mut self, pc: u32, call: service::Call) -> Result<Option<u32>, Self::Error> {
        use service::Call;
        match call {
            Call::Deferred4C83C => {
                let loader = self
                    .table
                    .loader
                    .as_mut()
                    .ok_or(HardwareAccessError::Lifecycle)?;
                self.platform
                    .io_operation(
                        &mut self.table.context,
                        loader,
                        self.voices,
                        self.budget,
                        machine::IoCall::Deferred,
                    )
                    .map_err(HardwareAccessError::Machine)?;
                Ok(None)
            }
            Call::Key664EC { mode, mask } => self
                .platform
                .live_key(mode, mask)
                .map(|_| None)
                .map_err(HardwareAccessError::Sdk),
            Call::Apply66F2C { address } => {
                let node = self
                    .voices
                    .voices()
                    .iter()
                    .find(|n| n.guest_base().wrapping_add(0x14) == address)
                    .ok_or(HardwareAccessError::Unsupported { pc })?;
                self.platform
                    .live_voice_apply(node)
                    .map(Some)
                    .map_err(HardwareAccessError::Sdk)
            }
            Call::Status664CC { index } => self
                .platform
                .live_voice_status(index)
                .map(|value| Some(u32::from(value)))
                .map_err(HardwareAccessError::Sdk),
            Call::Reserve4C738 {
                descriptor,
                selector,
            } => self
                .table
                .spu
                .reserve_4c738_observed(descriptor, selector, self.reservation, |e| {
                    (self.observe.borrow_mut())(HardwareEvent::Spu(e))
                })
                .map(Some)
                .map_err(HardwareAccessError::Spu),
            Call::Reverb65A9C { address } => {
                if address
                    != self
                        .table
                        .context
                        .core()
                        .global_context()
                        .wrapping_add(0x7C)
                {
                    return Err(HardwareAccessError::Unsupported { pc });
                }
                self.platform
                    .live_reverb_apply(self.table.context.parts_mut().0, self.voices)
                    .map(Some)
                    .map_err(HardwareAccessError::Reverb)
            }
            Call::Mask6678C { mode: 8, mask } => self
                .platform
                .live_reverb_mask(mask)
                .map(Some)
                .map_err(HardwareAccessError::Sdk),
            Call::Mask6678C { .. } => Err(HardwareAccessError::Unsupported { pc }),
        }
    }
}
impl LiveTable {
    pub(crate) fn check_hardware_owners<O: FnMut(sdk::Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
    ) -> Result<(), HardwareError> {
        if !self.completed || self.ordinary_terminal {
            return Err(HardwareError::Guard(HardwareAccessError::Lifecycle));
        }
        let (sdk, machine) = platform
            .live_parts_mut()
            .ok_or(HardwareError::Guard(HardwareAccessError::Lifecycle))?;
        machine
            .check_dma_owners(&machine::DmaOwners {
                sdk,
                context: self.context.parts_mut().0,
                voices,
            })
            .map_err(|e| HardwareError::Guard(HardwareAccessError::Machine(e)))?;
        if !self.spu.belongs_to(self.context.core().identity())
            || self
                .loader
                .as_ref()
                .is_none_or(|l| !l.belongs_to(self.context.core().identity()))
        {
            return Err(HardwareError::Guard(HardwareAccessError::Machine(
                machine::Error::ForeignSoundOwner,
            )));
        }
        Ok(())
    }
    pub(crate) fn hardware_service<O: FnMut(sdk::Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
        reservation: &[u32; 10],
        budget: usize,
        mut observe: impl FnMut(HardwareEvent),
    ) -> Result<service::ServiceReport, HardwareError> {
        self.check_hardware_owners(platform, voices)?;
        let observer = RefCell::new(&mut observe);
        let result = service::service_4d8ac(
            &mut Owner {
                table: self,
                platform,
                voices,
                reservation,
                budget,
                observe: &observer,
            },
            service::ServiceLimits { max_nodes: 24 },
            &mut |e| (observer.borrow_mut())(HardwareEvent::Service(e)),
        )
        .map_err(HardwareError::Source);
        self.ordinary_terminal |= result.is_err();
        result
    }
}
