//! DMA4 services using current CD loader/stream CPU bytes and the same mutable descriptors.
use super::*;
use crate::sound_cd_complete::DescriptorStorage;
use crate::sound_cd_storage;
pub(in crate::sound_native_machine) trait StorageSource:
    DescriptorStorage<Error = sound_cd_storage::Error> + Chunks<Error = sound_cd_storage::Error>
{
    fn source(&self, address: u32) -> dma4::Source<'_>;
    fn overlaps_cpu(&self, address: u32, bytes: usize) -> bool;
}
impl StorageSource for sound_cd_storage::Storage<'_> {
    fn overlaps_cpu(&self, address: u32, bytes: usize) -> bool {
        self.overlaps_cpu(address, bytes)
    }
    fn source(&self, address: u32) -> dma4::Source<'_> {
        self.dma_source(address)
    }
}
pub(in crate::sound_native_machine) struct Parts<'a> {
    pub(in crate::sound_native_machine) state: &'a mut DmaState,
    pub(in crate::sound_native_machine) sdk: &'a mut SdkTransfer,
    pub(in crate::sound_native_machine) voices: &'a mut SoundVoiceInit,
}
impl Parts<'_> {
    pub(in crate::sound_native_machine) fn reborrow(&mut self) -> Parts<'_> {
        Parts {
            state: self.state,
            sdk: self.sdk,
            voices: self.voices,
        }
    }
}
pub(in crate::sound_native_machine) fn operation(
    state: &mut DmaState,
    sdk: &mut SdkTransfer,
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
    source: dma4::Source<'_>,
    call: transfer::Call,
) -> Result<(), Error> {
    match call {
        transfer::Call::SetAddress(address) => {
            sdk.set_address(address, |e| events.borrow_mut().push(Event::Sdk(e)))
                .map_err(Error::Sdk)?;
        }
        transfer::Call::Write {
            source: address,
            bytes,
        } => {
            let mut device = DmaView {
                registers,
                events,
                source,
            };
            sdk.write(
                address,
                bytes,
                &mut SdkBackend {
                    state,
                    device: &mut device,
                },
                |e| events.borrow_mut().push(Event::Sdk(e)),
            )
            .map_err(|e| Error::SdkWrite(Box::new(e)))?;
        }
    }
    Ok(())
}
struct Backend<'a> {
    state: &'a mut DmaState,
    sdk: &'a mut SdkTransfer,
    registers: &'a mut Registers,
    events: &'a RefCell<Vec<Event>>,
}
impl<S: StorageSource> transfer::Backend<S> for Backend<'_> {
    type Error = Error;
    fn call(
        &mut self,
        call: transfer::Call,
        _: &mut ContextInitState,
        _: &mut SoundVoiceInit,
        chunks: &mut S,
        _: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Error> {
        let address = match call {
            transfer::Call::SetAddress(_) => 0,
            transfer::Call::Write { source, .. } => source,
        };
        operation(
            self.state,
            self.sdk,
            self.registers,
            self.events,
            chunks.source(address),
            call,
        )
    }
}
pub(in crate::sound_native_machine) struct CompleteParts<'a> {
    pub(in crate::sound_native_machine) transfer: Parts<'a>,
    pub(in crate::sound_native_machine) context: &'a mut ContextInitState,
    pub(in crate::sound_native_machine) registers: &'a mut Registers,
    pub(in crate::sound_native_machine) services: &'a mut NativeServices,
    pub(in crate::sound_native_machine) events: &'a RefCell<Vec<Event>>,
}
struct Completion<'a, S> {
    context: &'a mut ContextInitState,
    voices: &'a mut SoundVoiceInit,
    services: &'a mut NativeServices,
    chunks: &'a mut S,
}
impl<S: StorageSource> sdk_dma::Completion<DmaView<'_>> for Completion<'_, S> {
    type Error = Error;
    fn callback_6e604(
        &mut self,
        callback: u32,
        pc: u32,
        state: &mut DmaState,
        sdk: &mut SdkTransfer,
        device: &mut DmaView<'_>,
        _: &mut dyn FnMut(sdk_dma::Event),
    ) -> Result<(), Error> {
        if callback != 0x4CA2C {
            return Err(Error::Callback {
                pc,
                address: callback,
            });
        }
        let events = device.events;
        transfer::complete_irq(
            self.context,
            self.voices,
            self.chunks,
            &mut Backend {
                state,
                sdk,
                registers: device.registers,
                events,
            },
            |e| events.borrow_mut().push(Event::Transfer(e)),
        )
        .map_err(|e| Error::StreamTransfer(Box::new(e)))?;
        Ok(())
    }
    fn deliver_event_6b610(
        &mut self,
        pc: u32,
        _: &mut DmaState,
        _: &mut SdkTransfer,
        device: &mut DmaView<'_>,
        _: &mut dyn FnMut(sdk_dma::Event),
    ) -> Result<(), Error> {
        self.services.deliver(
            0xF0000009,
            0x20,
            &mut |address, _, _| Err(Error::Callback { pc, address }),
            |e| device.events.borrow_mut().push(Event::Registry(e)),
        )
    }
}
pub(in crate::sound_native_machine) fn complete_chunks<S: StorageSource>(
    parts: CompleteParts<'_>,
    chunks: &mut S,
) -> Result<(), Error> {
    let events = parts.events;
    parts
        .transfer
        .state
        .complete_6e574(
            parts.transfer.sdk,
            &mut DmaView {
                registers: parts.registers,
                events,
                source: dma4::Source {
                    address: 0,
                    bytes: &[],
                },
            },
            &mut Completion {
                context: parts.context,
                voices: parts.transfer.voices,
                services: parts.services,
                chunks,
            },
            &mut |e| events.borrow_mut().push(Event::SdkDma(e)),
        )
        .map_err(|e| Error::SdkCompletion(Box::new(e)))
}
/// Physical progress and actual DICR/I_STAT latching only. Delivery remains the caller's kernel run.
pub(in crate::sound_native_machine) fn progress_payload(
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
) -> Result<DmaProgress, Error> {
    let dpcr = registers.read_word(0, DPCR)?;
    let completion = match registers
        .dma4
        .progress(&mut registers.spu, dpcr, &mut |e| {
            events.borrow_mut().push(Event::Dma4(e))
        })
        .map_err(Error::Dma4)?
    {
        dma4::Progress::Idle => return Ok(DmaProgress::Idle),
        dma4::Progress::Blocked => return Ok(DmaProgress::Blocked),
        dma4::Progress::Completed(token) => token,
    };
    let transfer = registers.dma4.consume(completion).map_err(Error::Dma4)?;
    let control = registers.dicr_control.ok_or(Error::Register {
        pc: 0,
        address: DICR,
    })?;
    let old = dma_signal(control, registers.dma_flags);
    if control & (1 << 20) != 0 {
        registers.dma_flags |= 1 << 4;
    }
    if !old && dma_signal(control, registers.dma_flags) {
        registers.pending |= 8;
    }
    events.borrow_mut().push(Event::DmaLatched {
        generation: transfer.generation,
        flags: registers.dma_flags,
        pending: registers.pending,
    });
    Ok(DmaProgress::Completed {
        transfer,
        delivery: DmaDelivery::NotRequested,
    })
}
