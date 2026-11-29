//! DMA composition for direct local-buffer and ordinary SPSX uploads.
mod reverb_clear;
mod stream;
use super::*;
use crate::sound_context_init::ContextInitState;
use crate::sound_sdk_dma::{self as sdk_dma, DmaDevice, DmaState};
use crate::sound_sdk_transfer::{self as sdk_transfer, SdkTransfer};
use crate::sound_spu_fill::{self as fill, Block};
use crate::sound_transfer::{self as transfer, Chunks};
use crate::sound_voice_init::SoundVoiceInit;
pub(super) use stream::{
    CompleteParts, Parts, StorageSource, complete_chunks, operation, progress_payload,
};

/// A nonnull descriptor is outside the direct local-buffer upload path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingChunk {
    /// Actual source instruction.
    pub pc: u32,
    /// Actual descriptor pointer.
    pub address: u32,
    /// Requested field offset.
    pub offset: u32,
}
struct NoChunks;
impl Chunks for NoChunks {
    type Error = MissingChunk;
    fn word(&self, address: u32, offset: u32, pc: u32) -> Result<u32, MissingChunk> {
        Err(MissingChunk {
            pc,
            address,
            offset,
        })
    }
    fn store(&mut self, address: u32, offset: u32, pc: u32, _: u32) -> Result<(), MissingChunk> {
        Err(MissingChunk {
            pc,
            address,
            offset,
        })
    }
}
/// Same SDK and game owners used by the constructor and direct transfer queue.
pub struct DmaOwners<'a> {
    /// Actual SDK transfer globals, including the installed callback.
    pub sdk: &'a mut SdkTransfer,
    /// Actual constructor context.
    pub context: &'a mut ContextInitState,
    /// Actual second command pool, bound to this context.
    pub voices: &'a mut SoundVoiceInit,
}
/// Whether a pending physical interrupt was delivered through the actual kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaDelivery {
    /// There was no unmasked DMA request.
    NotRequested,
    /// The native critical gate prevents delivery; the interrupt remains latched.
    Deferred,
    /// The actual outer and DMA handlers returned.
    Serviced,
}
/// Result of explicit device progress, without guessed clock duration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaProgress {
    /// No pending physical transfer.
    Idle,
    /// The channel is disabled by actual DPCR.
    Blocked,
    /// Physical payload and channel registers completed, followed by actual interrupt gating.
    Completed {
        /// Consumed one-shot physical completion.
        transfer: dma4::Completed,
        /// Actual interrupt disposition.
        delivery: DmaDelivery,
    },
}
struct DmaView<'a> {
    registers: &'a mut Registers,
    events: &'a RefCell<Vec<Event>>,
    source: dma4::Source<'a>,
}
impl Device for DmaView<'_> {
    type Error = Error;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Error> {
        self.registers.spu.read_half(pc, offset).map_err(Error::Spu)
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Error> {
        self.registers
            .spu
            .read_half_masked(pc, offset, mask)
            .map_err(Error::Spu)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Error> {
        self.registers
            .spu
            .write_half(pc, offset, value)
            .map_err(Error::Spu)
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Error> {
        self.events.borrow_mut().push(Event::Diagnostic {
            pc,
            format,
            args: vec![argument],
        });
        Ok(())
    }
}
impl BusyDevice for DmaView<'_> {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), Error> {
        self.registers.spu.busy_6eac4(pc).map_err(Error::Spu)
    }
}
impl DmaDevice for DmaView<'_> {
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.registers.read_word(pc, address)
    }
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error> {
        if matches!(address, dma4::MADR | dma4::BCR | dma4::CHCR) {
            self.registers
                .dma4
                .write_word(
                    pc,
                    address,
                    value,
                    Some(source_at(
                        self.source,
                        self.registers
                            .dma4
                            .read_word(pc, dma4::MADR)
                            .unwrap_or(self.source.address & 0x00FF_FFFF),
                    )),
                    &self.registers.spu,
                    &mut |e| self.events.borrow_mut().push(Event::Dma4(e)),
                )
                .map_err(Error::Dma4)
        } else {
            self.registers.write_word(pc, address, value).map(|_| ())
        }
    }
}
struct SdkBackend<'a, 'b> {
    state: &'a mut DmaState,
    device: &'a mut DmaView<'b>,
}
impl sdk_transfer::Transfer for SdkBackend<'_, '_> {
    type Error = Error;
    fn transfer(
        &mut self,
        request: sdk_transfer::Request,
        sdk: &mut SdkTransfer,
        _: &mut dyn FnMut(sdk_transfer::Store),
    ) -> Result<(), Error> {
        // DMA source validation belongs to the physical CHCR arm, after all actual SDK stores.
        // The PIO variant requires a concrete source slice before entering that separate helper.
        let mut bytes = Vec::new();
        let source: &[u8] = if request.operation == sdk_transfer::Operation::Pio {
            let span = source_at(self.device.source, request.source & 0x00FF_FFFF);
            if span.address != request.source {
                return Err(Error::Source {
                    address: request.source,
                    bytes: request.bytes,
                });
            }
            let count = usize::try_from(request.bytes).map_err(|_| Error::Resource)?;
            let input = span.bytes.get(..count).ok_or(Error::Source {
                address: request.source,
                bytes: request.bytes,
            })?;
            bytes
                .try_reserve_exact(count)
                .map_err(|_| Error::Resource)?;
            for byte in input {
                bytes.push(byte.ok_or(Error::Source {
                    address: request.source,
                    bytes: request.bytes,
                })?);
            }
            &bytes
        } else {
            &[]
        };
        let events = self.device.events;
        self.state
            .transfer_6e8b0(
                request.source,
                source,
                request.bytes,
                sdk,
                self.device,
                &mut |e| events.borrow_mut().push(Event::SdkDma(e)),
            )
            .map_err(|e| Error::SdkDma(Box::new(e)))?;
        Ok(())
    }
}
struct GameBackend<'a, 'b> {
    state: &'a mut DmaState,
    sdk: &'a mut SdkTransfer,
    device: &'a mut DmaView<'b>,
}
impl transfer::Backend<NoChunks> for GameBackend<'_, '_> {
    type Error = Error;
    fn call(
        &mut self,
        call: transfer::Call,
        _: &mut ContextInitState,
        _: &mut SoundVoiceInit,
        _: &mut NoChunks,
        _: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Error> {
        operation(
            self.state,
            self.sdk,
            self.device.registers,
            self.device.events,
            self.device.source,
            call,
        )
    }
}
struct Complete<'a> {
    context: &'a mut ContextInitState,
    voices: &'a mut SoundVoiceInit,
    services: &'a mut NativeServices,
}
impl sdk_dma::Completion<DmaView<'_>> for Complete<'_> {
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
            &mut NoChunks,
            &mut GameBackend { state, sdk, device },
            |e| events.borrow_mut().push(Event::Transfer(e)),
        )
        .map_err(|e| Error::GameTransfer(Box::new(e)))?;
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
struct Callbacks<'a, 'b> {
    owners: &'a mut DmaOwners<'b>,
    source: dma4::Source<'a>,
    state: &'a mut DmaState,
}
impl CallbackService for Callbacks<'_, '_> {
    fn invoke(
        &mut self,
        pc: u32,
        address: u32,
        _: &mut KernelState,
        registers: &mut Registers,
        services: &mut NativeServices,
        events: &RefCell<Vec<Event>>,
    ) -> Result<(), Error> {
        if address == 0x4D840 {
            return super::spu_irq::invoke(self.owners.context, self.owners.sdk, registers, events);
        }
        if address != 0x6E574 {
            return Err(Error::Callback { pc, address });
        }
        self.state
            .complete_6e574(
                self.owners.sdk,
                &mut DmaView {
                    registers,
                    events,
                    source: self.source,
                },
                &mut Complete {
                    context: self.owners.context,
                    voices: self.owners.voices,
                    services,
                },
                &mut |e| events.borrow_mut().push(Event::SdkDma(e)),
            )
            .map_err(|e| Error::SdkCompletion(Box::new(e)))
    }
}
impl Machine {
    fn guard_dma_owners(&self, owners: &DmaOwners<'_>) -> Result<(), Error> {
        let identity = owners.context.identity();
        if !owners.context.completed()
            || owners.context.is_retired()
            || !self
                .context_identity
                .as_ref()
                .is_some_and(|bound| bound.same_owner(identity))
            || !owners.sdk.belongs_to(identity)
            || !owners.voices.belongs_to(identity)
        {
            return Err(Error::ForeignSoundOwner);
        }
        Ok(())
    }
    pub(crate) fn check_dma_owners(&self, owners: &DmaOwners<'_>) -> Result<(), Error> {
        self.guard_dma_owners(owners)?;
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        Ok(())
    }
    /// Pure inspection of actual DMA/kernel MMIO; it never advances time or copies payload.
    pub fn dma_register(&self, address: u32) -> Result<u32, Error> {
        match address {
            I_STAT | I_MASK => self.registers.read_half(0, address).map(u32::from),
            _ => self.registers.read_word(0, address),
        }
    }
    /// Advances one already armed physical job and delivers its interrupt with the same game owners.
    pub fn progress_dma4(
        &mut self,
        owners: &mut DmaOwners<'_>,
        block: &Block,
    ) -> Result<DmaProgress, Error> {
        self.progress_dma4_source(
            owners,
            dma4::Source {
                address: block.address(),
                bytes: block.bytes(),
            },
        )
    }
    fn progress_dma4_source(
        &mut self,
        owners: &mut DmaOwners<'_>,
        source: dma4::Source<'_>,
    ) -> Result<DmaProgress, Error> {
        self.guard_dma_owners(owners)?;
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = (|| {
            let completed = match progress_payload(&mut self.registers, &self.events)? {
                DmaProgress::Idle => return Ok(DmaProgress::Idle),
                DmaProgress::Blocked => return Ok(DmaProgress::Blocked),
                DmaProgress::Completed { transfer, .. } => transfer,
            };
            let delivery = self.dispatch_dma4_source(owners, source)?;
            Ok(DmaProgress::Completed {
                transfer: completed,
                delivery,
            })
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Services an already latched DMA interrupt; this method never copies SPU payload.
    pub fn dispatch_dma4(
        &mut self,
        owners: &mut DmaOwners<'_>,
        block: &Block,
    ) -> Result<DmaDelivery, Error> {
        self.dispatch_dma4_source(
            owners,
            dma4::Source {
                address: block.address(),
                bytes: block.bytes(),
            },
        )
    }
    fn dispatch_dma4_source(
        &mut self,
        owners: &mut DmaOwners<'_>,
        source: dma4::Source<'_>,
    ) -> Result<DmaDelivery, Error> {
        self.guard_dma_owners(owners)?;
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let mask = self.registers.mask.ok_or(Error::Register {
            pc: 0,
            address: I_MASK,
        })?;
        if self.registers.pending & mask & 8 == 0 {
            return Ok(DmaDelivery::NotRequested);
        }
        if !self.services.dispatch_enabled() {
            return Ok(DmaDelivery::Deferred);
        }
        let mut callbacks = Callbacks {
            owners,
            source,
            state: &mut self.dma_state,
        };
        let mut view = KernelView {
            dma_irq: &mut self.dma_irq,
            core: KernelCore {
                services: &mut self.services,
                registers: &mut self.registers,
                game: &mut self.game,
                events: &self.events,
                callbacks: &mut callbacks,
            },
        };
        let result = self
            .irq
            .run(&mut self.kernel, &mut view, 32, |e| {
                self.events.borrow_mut().push(Event::Interrupt(e))
            })
            .map_err(|e| Error::Interrupt(Box::new(e)));
        self.terminal |= result.is_err();
        result.map(|_| DmaDelivery::Serviced)
    }
}
struct MachineBackend<'a> {
    machine: &'a mut Machine,
    sdk: &'a mut SdkTransfer,
    source: dma4::Source<'a>,
}
impl transfer::Backend<NoChunks> for MachineBackend<'_> {
    type Error = Error;
    fn call(
        &mut self,
        call: transfer::Call,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        chunks: &mut NoChunks,
        observe: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Error> {
        let mut device = DmaView {
            registers: &mut self.machine.registers,
            events: &self.machine.events,
            source: self.source,
        };
        transfer::Backend::call(
            &mut GameBackend {
                state: &mut self.machine.dma_state,
                sdk: self.sdk,
                device: &mut device,
            },
            call,
            context,
            voices,
            chunks,
            observe,
        )?;
        if matches!(call, transfer::Call::Write { .. }) {
            // The SDK producer has returned. The original 4C948 critical depth remains active;
            // a completed DMA therefore follows the actual 4CA2C -> deferred-count path.
            self.machine.progress_dma4_source(
                &mut DmaOwners {
                    sdk: self.sdk,
                    context,
                    voices,
                },
                self.source,
            )?;
        }
        Ok(())
    }
}
/// The direct-upload service for 4FB60, with physical progress after the SDK producer returns.
/// It supplies no external completion count and no descriptor fixture.
pub struct FillTransfers<'a> {
    machine: &'a mut Machine,
    owners: DmaOwners<'a>,
}
impl<'a> FillTransfers<'a> {
    /// Borrows the same machine, SDK, context and second command pool throughout the fill.
    pub const fn new(machine: &'a mut Machine, owners: DmaOwners<'a>) -> Self {
        Self { machine, owners }
    }
}
impl fill::Transfers for FillTransfers<'_> {
    type Error = Error;
    fn enqueue(
        &mut self,
        input: transfer::Input,
        block: &Block,
        observe: &mut dyn FnMut(fill::Event),
    ) -> Result<u32, Error> {
        self.machine.guard_dma_owners(&self.owners)?;
        if self.machine.terminal {
            return Err(Error::Lifecycle);
        }
        let result = (|| {
            let events = std::rc::Rc::clone(&self.machine.events);
            let value = transfer::enqueue(
                self.owners.context,
                self.owners.voices,
                &mut NoChunks,
                &mut MachineBackend {
                    machine: self.machine,
                    sdk: self.owners.sdk,
                    source: dma4::Source {
                        address: block.address(),
                        bytes: block.bytes(),
                    },
                },
                input,
                |e| {
                    events.borrow_mut().push(Event::Transfer(e));
                    observe(fill::Event::Transfer(e));
                },
            )
            .map_err(|e| Error::GameTransfer(Box::new(e)))?;
            Ok(value)
        })();
        self.machine.terminal |= result.is_err();
        result
    }
    fn poll(&mut self, block: &Block, observe: &mut dyn FnMut(fill::Event)) -> Result<u32, Error> {
        self.machine.guard_dma_owners(&self.owners)?;
        if self.machine.terminal {
            return Err(Error::Lifecycle);
        }
        let events = std::rc::Rc::clone(&self.machine.events);
        let result = transfer::poll(
            self.owners.context,
            self.owners.voices,
            &mut NoChunks,
            &mut MachineBackend {
                machine: self.machine,
                sdk: self.owners.sdk,
                source: dma4::Source {
                    address: block.address(),
                    bytes: block.bytes(),
                },
            },
            |e| {
                events.borrow_mut().push(Event::Transfer(e));
                observe(fill::Event::Transfer(e));
            },
        )
        .map_err(|e| Error::GameTransfer(Box::new(e)));
        self.machine.terminal |= result.is_err();
        result
    }
}

// Resolve a subspan only when it remains inside this actual immutable CPU owner. Invalid
// coordinates retain the original span so the physical channel rejects it AFTER CHCR is stored.
fn source_at(source: dma4::Source<'_>, madr: u32) -> dma4::Source<'_> {
    if !matches!(source.address >> 24, 0 | 0x80 | 0xA0) {
        return source;
    }
    let Some(offset) = madr.checked_sub(source.address & 0x00FF_FFFF) else {
        return source;
    };
    let Some(address) = source.address.checked_add(offset) else {
        return source;
    };
    let Some(bytes) = usize::try_from(offset)
        .ok()
        .and_then(|i| source.bytes.get(i..))
    else {
        return source;
    };
    dma4::Source { address, bytes }
}

/// Direct MODE0 upload service borrowing an actual immutable CPU sample span.
/// Completion runs through the same physical DMA4, SDK and game interrupt owners as constructor fills.
pub struct ResourceTransfers<'a> {
    machine: &'a mut Machine,
    owners: DmaOwners<'a>,
    source: dma4::Source<'a>,
}
impl<'a> ResourceTransfers<'a> {
    /// Checks the context lifetime before any registration or transfer effect.
    pub fn new(
        machine: &'a mut Machine,
        owners: DmaOwners<'a>,
        source: dma4::Source<'a>,
    ) -> Result<Self, Error> {
        machine.guard_dma_owners(&owners)?;
        if !machine.initialized || machine.terminal {
            return Err(Error::Lifecycle);
        }
        Ok(Self {
            machine,
            owners,
            source,
        })
    }
}
impl crate::sound_spsx_mode0::Transfers for ResourceTransfers<'_> {
    type Error = Error;
    fn context_base(&self) -> u32 {
        self.owners.context.global_context()
    }
    fn enqueue(
        &mut self,
        input: transfer::Input,
        observe: &mut dyn FnMut(crate::sound_spsx_mode0::Event),
    ) -> Result<u32, Error> {
        self.machine.guard_dma_owners(&self.owners)?;
        if self.machine.terminal {
            return Err(Error::Lifecycle);
        }
        let events = std::rc::Rc::clone(&self.machine.events);
        let result = transfer::enqueue(
            self.owners.context,
            self.owners.voices,
            &mut NoChunks,
            &mut MachineBackend {
                machine: self.machine,
                sdk: self.owners.sdk,
                source: self.source,
            },
            input,
            |e| {
                events.borrow_mut().push(Event::Transfer(e));
                observe(crate::sound_spsx_mode0::Event::Transfer(e));
            },
        )
        .map_err(|e| Error::GameTransfer(Box::new(e)));
        self.machine.terminal |= result.is_err();
        result
    }
    fn poll(
        &mut self,
        observe: &mut dyn FnMut(crate::sound_spsx_mode0::Event),
    ) -> Result<u32, Error> {
        self.machine.guard_dma_owners(&self.owners)?;
        if self.machine.terminal {
            return Err(Error::Lifecycle);
        }
        let events = std::rc::Rc::clone(&self.machine.events);
        let result = transfer::poll(
            self.owners.context,
            self.owners.voices,
            &mut NoChunks,
            &mut MachineBackend {
                machine: self.machine,
                sdk: self.owners.sdk,
                source: self.source,
            },
            |e| {
                events.borrow_mut().push(Event::Transfer(e));
                observe(crate::sound_spsx_mode0::Event::Transfer(e));
            },
        )
        .map_err(|e| Error::GameTransfer(Box::new(e)));
        self.machine.terminal |= result.is_err();
        result
    }
}
