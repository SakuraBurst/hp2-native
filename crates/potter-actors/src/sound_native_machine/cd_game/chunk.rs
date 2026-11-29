//! Native 506CC services on the actual CD buffers, DMA4 queue and shared interrupt owners.
use super::*;
use crate::sound_cd_complete::DescriptorStorage;
use crate::sound_chunk_service::{self as chunk, Call};
use crate::sound_transfer::{self as transfer, Backend};

pub(super) struct Owner<'a, 'b, 'c> {
    pub(super) sdk: &'a mut SdkCd,
    pub(super) hardware: &'a mut Hardware<'b>,
    pub(super) context: &'a mut ContextInitState,
    pub(super) storage: &'a mut Storage<'c>,
}
struct Enqueue<'a, 'b> {
    hardware: &'a mut Hardware<'b>,
    transfer: &'a mut crate::sound_sdk_transfer::SdkTransfer,
    state: &'a mut crate::sound_sdk_dma::DmaState,
}
impl Backend<Storage<'_>> for Enqueue<'_, '_> {
    type Error = Error;
    fn call(
        &mut self,
        call: transfer::Call,
        _: &mut ContextInitState,
        _: &mut crate::sound_voice_init::SoundVoiceInit,
        storage: &mut Storage<'_>,
        _: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Error> {
        let address = match call {
            transfer::Call::SetAddress(_) => 0,
            transfer::Call::Write { source, .. } => source,
        };
        dma::operation(
            self.state,
            self.transfer,
            self.hardware.registers,
            self.hardware.events,
            storage.dma_source(address),
            call,
        )?;
        if matches!(call, transfer::Call::Write { .. }) {
            // A hardware DMA4 takes time: 4C8FC/4CB00 writes ctx+38 only after start returns.
            // Copy and latch here, but deliver the IRQ through the next ordinary device step;
            // dispatching inside Write would let 4CA2C complete the previous queue head twice.
            dma::progress_payload(self.hardware.registers, self.hardware.events)?;
        }
        Ok(())
    }
}
impl Owner<'_, '_, '_> {
    pub(super) fn deferred(&mut self) -> Result<(), Error> {
        let events = self.hardware.events;
        let parts = self.hardware.dma.take().ok_or(Error::Lifecycle)?;
        let result = transfer::service_deferred(
            self.context,
            parts.voices,
            self.storage,
            &mut Enqueue {
                hardware: self.hardware,
                transfer: parts.sdk,
                state: parts.state,
            },
            |e| events.borrow_mut().push(Event::Transfer(e)),
        )
        .map_err(|e| Error::StreamTransfer(Box::new(e)));
        self.hardware.dma = Some(parts);
        result
    }
}
impl chunk::Owner for Owner<'_, '_, '_> {
    type Error = Error;
    fn context_address(&self, _: u32) -> u32 {
        self.context.global_context()
    }
    fn chunk_word(&self, address: u32, offset: u32, pc: u32) -> Result<Option<u32>, Error> {
        self.storage
            .descriptor_word(address, offset, pc)
            .map_err(Error::CdStorage)
    }
    fn context_word(&self, address: u32, offset: u32, pc: u32) -> Result<Option<u32>, Error> {
        if address != self.context.global_context() {
            return Err(Error::Register { pc, address });
        }
        self.context
            .context_word(offset)
            .map_err(|_| Error::Register {
                pc,
                address: address.wrapping_add(offset),
            })
    }
    fn store_chunk(&mut self, address: u32, offset: u32, pc: u32, value: u32) -> Result<(), Error> {
        self.storage
            .store_descriptor_word(address, offset, pc, value)
            .map_err(Error::CdStorage)
    }
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, Error> {
        let events = self.hardware.events;
        match call {
            Call::Transfer4C948 {
                context,
                chunk,
                source,
                destination,
                amount,
            } => {
                if context != self.context.global_context() {
                    return Err(Error::Register {
                        pc,
                        address: context,
                    });
                }
                let parts = self.hardware.dma.take().ok_or(Error::Lifecycle)?;
                let result = transfer::enqueue(
                    self.context,
                    parts.voices,
                    self.storage,
                    &mut Enqueue {
                        hardware: self.hardware,
                        transfer: parts.sdk,
                        state: parts.state,
                    },
                    transfer::Input {
                        chunk,
                        source,
                        destination,
                        bytes: amount,
                    },
                    |e| events.borrow_mut().push(Event::Transfer(e)),
                )
                .map_err(|e| Error::StreamTransfer(Box::new(e)));
                self.hardware.dma = Some(parts);
                result
            }
            Call::Read4D1C8 {
                chunk,
                position,
                offset,
                bytes,
            } => request(
                self.sdk,
                self.hardware,
                self.context,
                self.storage,
                chunk,
                crate::sound_read_request::ReadInput {
                    file_position: position,
                    offset,
                    bytes,
                },
                &mut |e| events.borrow_mut().push(Event::SdkCd(e)),
            ),
            Call::Release4CD80 { buffer } => {
                self.storage
                    .loader_buffer_release(buffer, |e| events.borrow_mut().push(Event::Buffer(e)))
                    .map_err(Error::CdStorage)?;
                // Source 4CD8C assigns v0=1 before both release gates. Caller ignores these bits.
                Ok(1)
            }
        }
    }
}
