//! Physical clock during4D5C0, before loader, stream, and second-command owners exist.
//! Archive DMA remains real. Any sound descriptor/CPU/transfer callback requiring an owner
//! not yet constructed fails at its actual access; no dummy context or completion is supplied.
use super::*;
use crate::sound_cd_complete::DescriptorStorage;
use crate::sound_transfer::Chunks;
struct NotConstructed;
impl DescriptorStorage for NotConstructed {
    type Error = storage::Error;
    fn descriptor_word(&self, _: u32, _: u32, _: u32) -> Result<Option<u32>, Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn store_descriptor_word(&mut self, _: u32, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn read_descriptor_bytes(
        &self,
        _: u32,
        _: u32,
        _: u32,
    ) -> Result<[Option<u8>; 4], Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn store_descriptor_bytes(
        &mut self,
        _: u32,
        _: u32,
        _: u32,
        _: [Option<u8>; 4],
    ) -> Result<(), Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn buffer_word(&self, _: u32, _: u32, _: u32) -> Result<Option<u32>, Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn read_cpu(&self, address: u32, pc: u32, output: &mut [u8]) -> Result<bool, Self::Error> {
        Err(storage::Error::CpuAddress {
            pc,
            address,
            bytes: output.len(),
        })
    }
    fn write_cpu(&mut self, address: u32, pc: u32, input: &[u8]) -> Result<(), Self::Error> {
        Err(storage::Error::CpuAddress {
            pc,
            address,
            bytes: input.len(),
        })
    }
}
impl Chunks for NotConstructed {
    type Error = storage::Error;
    fn word(&self, _: u32, _: u32, _: u32) -> Result<u32, Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
    fn store(&mut self, _: u32, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err(storage::Error::MissingAllocation)
    }
}
impl dma::StorageSource for NotConstructed {
    fn source(&self, address: u32) -> dma4::Source<'_> {
        dma4::Source {
            address,
            bytes: &[],
        }
    }
    fn overlaps_cpu(&self, _: u32, _: usize) -> bool {
        false
    }
}
impl Machine {
    pub(in crate::sound_native_machine) fn constructing_vsync(
        &mut self,
        timer: &mut vsync::State,
        context: &mut ContextInitState,
        value: u32,
        limits: vsync::Limits,
    ) -> Result<u32, Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        if !self
            .context_identity
            .as_ref()
            .is_some_and(|id| id.same_owner(context.identity()))
        {
            return Err(Error::ForeignSoundOwner);
        }
        if self.registers.dma4.pending_bytes().is_some() {
            return Err(Error::Lifecycle);
        }
        let previous_timer = timer.previous_timer();
        let result = timed_wait::run(
            timer,
            &mut Hardware {
                registers: &mut self.registers,
                kernel: &mut self.kernel,
                services: &mut self.services,
                previous_timer,
                limits,
                events: &self.events,
                budget: 128,
                outer: Some(Outer {
                    irq: &mut self.irq,
                    dma_irq: &mut self.dma_irq,
                    game: &mut self.game,
                }),
                dma: None,
            },
            &mut self.cd_sdk,
            context,
            &mut NotConstructed,
            value,
        );
        self.terminal |= result.is_err();
        result
    }
}
