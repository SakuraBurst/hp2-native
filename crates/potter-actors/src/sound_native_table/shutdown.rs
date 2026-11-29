//! Source52414: retire the actual context before zeroing live table/global aliases.
use super::*;
use crate::sound_native_machine::Machine;
use crate::sound_sdk_platform::{self as sdk, Platform};
use crate::sound_voice_init::SoundVoiceInit;
/// Source-ordered completed retirement effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetireEvent {
    /// Actual50238/4D790/668EC effects, before the first table reset byte.
    Context(sdk::ShutdownEvent),
    /// Actual table/global reset store, including erased adopted loader pointer aliases.
    Table(Store),
}
/// First retirement failure; it cannot authorize a replacement context/World.
#[derive(Debug)]
pub enum RetireError {
    /// Existing lifetime/capability checks rejected the operation before any effect.
    Guard(HardwareError),
    /// Sound context shutdown failed after its completed prefix.
    Context(sdk::ShutdownError),
    /// Table payload access failed after context shutdown.
    Table(Error<Infallible>),
    /// Actual adopted loader alias retirement failed.
    Loader(crate::sound_loader_storage::Error),
}
impl fmt::Display for RetireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native sound table retirement: {self:?}")
    }
}
impl std::error::Error for RetireError {}
impl LiveTable {
    /// Whether source50260 completed on this exact context, preserving its historical payload.
    pub const fn is_retired(&self) -> bool {
        self.context.core().is_retired()
    }
    /// Original10844/107EC between52414 and52324, on the same CPU allocator.
    /// Retired record/stream owners cannot be used through this restricted accessor.
    pub(crate) fn retired_allocator(
        &mut self,
    ) -> Result<&mut crate::sound_init::SoundInitAllocator, RetireError> {
        if !self.completed || self.ordinary_terminal || !self.is_retired() {
            return Err(RetireError::Table(Error::NotComplete));
        }
        Ok(&mut self.cpu)
    }
    /// Execute10348's original10844 on this retired table's actual CPU cursor.
    pub fn rollback_retired_scene(
        &mut self,
        address: u32,
        pc: u32,
        mut observe: impl FnMut(crate::sound_init::SoundAllocatorEvent),
    ) -> Result<crate::sound_init::SoundRollbackOutcome, RetireError> {
        Ok(self
            .retired_allocator()?
            .rollback_address_observed(address, pc, &mut observe))
    }
    /// Execute190F0/4C30C107EC calls between the completed retirement and52324.
    pub fn allocate_retired_scene(
        &mut self,
        bytes: u32,
        pc: u32,
        mut observe: impl FnMut(crate::sound_init::SoundAllocatorEvent),
    ) -> Result<u32, RetireError> {
        Ok(self
            .retired_allocator()?
            .allocate_aligned_observed(bytes, pc, &mut observe))
    }
    pub(crate) fn can_reconstruct(&self) -> bool {
        self.completed
            && !self.ordinary_terminal
            && self.is_retired()
            && self.spu.belongs_to(self.context.core().identity())
    }
    pub(crate) fn into_reconstruction(mut self) -> Result<Table, Box<Self>> {
        if !self.completed
            || self.ordinary_terminal
            || !self.is_retired()
            || self.spu.detach_retired(self.context.core()).is_err()
        {
            return Err(Box::new(self));
        }
        // Source52414 completed before this transfer. Old allocations lose authority here;
        // CPU/SPU allocators, pending scratch, and outer scalar bytes keep their actual history.
        Ok(Table {
            context: ContextInitState::new(),
            cpu: self.cpu,
            spu: self.spu,
            pending: self.pending,
            globals: self.globals,
            aux: self.aux,
            headers: Vec::new(),
            attempts: Vec::new(),
            failed_driver: None,
            aux_68: None,
            aux_4000: None,
            loader: None,
            mode1: None,
            master_mode1: None,
            ordinary: std::array::from_fn(|_| None),
            zone: None,
            ordinary_terminal: false,
            resident: None,
            started: false,
            completed: false,
        })
    }
    pub(crate) fn retire_52414<O: FnMut(sdk::Event)>(
        &mut self,
        platform: &mut Platform<Machine, O>,
        voices: &mut SoundVoiceInit,
        budget: usize,
        mut observe: impl FnMut(RetireEvent),
    ) -> Result<(), RetireError> {
        self.check_hardware_owners(platform, voices)
            .map_err(RetireError::Guard)?;
        let result = (|| {
            platform
                .shutdown_live_context_50238(
                    &mut self.context,
                    self.loader.as_mut().ok_or(RetireError::Loader(
                        crate::sound_loader_storage::Error::MissingAllocation,
                    ))?,
                    voices,
                    budget,
                    |e| observe(RetireEvent::Context(e)),
                )
                .map_err(RetireError::Context)?;
            for (base, count) in [
                (0x7D9F4, 0xC),
                (0x7DA00, 0x18),
                (AUX_BASE, AUX_BYTES as u32),
            ] {
                for offset in 0..count {
                    self.resource_store(0x657D4, base + offset, 1, 0, &mut |e| {
                        if let Event::Resource(s) = e {
                            observe(RetireEvent::Table(s))
                        }
                    })
                    .map_err(RetireError::Table)?;
                }
            }
            for (pc, address) in [
                (0x52464, 0x7DA18),
                (0x52468, 0x7DA1C),
                (0x5246C, 0x7DA20),
                (0x52470, 0x7DA24),
                (0x52474, 0x7DA28),
            ] {
                self.resource_store(pc, address, 4, 0, &mut |e| {
                    if let Event::Resource(s) = e {
                        observe(RetireEvent::Table(s))
                    }
                })
                .map_err(RetireError::Table)?;
            }
            let loader = self.loader.as_mut().ok_or(RetireError::Loader(
                crate::sound_loader_storage::Error::MissingAllocation,
            ))?;
            for buffer in [false, true] {
                observe(RetireEvent::Table(
                    loader
                        .retire_pointer_52414(self.context.core(), buffer)
                        .map_err(RetireError::Loader)?,
                ));
            }
            Ok(())
        })();
        self.ordinary_terminal |= result.is_err();
        if result.is_ok() {
            // Old records lose authority with the completed context retirement.
            // Transfer backing before an intervening rollback/allocation can reuse it.
            for attempt in &mut self.attempts {
                if let Construction::Complete(driver) = attempt {
                    driver.retire_record_backing(&mut self.cpu);
                }
            }
        }
        result
    }
}
