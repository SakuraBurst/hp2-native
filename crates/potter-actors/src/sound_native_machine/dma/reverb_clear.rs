//! SDK reverb clear on the existing DMA4, game context, SDK and event-registry owners.
use super::*;
use crate::sound_sdk_platform::{AccessFailure, GlobalError};
use crate::sound_sdk_reset::ResetState;
use crate::sound_sdk_reverb::{Globals, ResourceReverbTables};
use crate::sound_sdk_reverb_clear::{self as clear, Block};

struct Owner<'a, 'b> {
    machine: &'a mut Machine,
    reset: &'a mut ResetState,
    owners: &'a mut DmaOwners<'b>,
    block: &'a Block,
}
impl Owner<'_, '_> {
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, AccessFailure> {
        if (0x7A4B4..0x7A4DC).contains(&address) {
            let sdk = &self.owners.sdk;
            (if width == 2 {
                sdk.half(address - 0x7A4B4).map(u32::from)
            } else {
                sdk.word(address - 0x7A4B4)
            })
            .map_err(GlobalError::Transfer)
        } else {
            (if width == 2 {
                self.reset.half(address).map(u32::from)
            } else {
                self.reset.word(address)
            })
            .map_err(GlobalError::Reset)
        }
        .map_err(|source| AccessFailure {
            pc,
            address,
            source,
        })
    }
}
impl Globals for Owner<'_, '_> {
    type Error = AccessFailure;
    fn half(&mut self, pc: u32, address: u32) -> Result<u16, AccessFailure> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn word(&mut self, pc: u32, address: u32) -> Result<u32, AccessFailure> {
        self.read(pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), AccessFailure> {
        if (0x7A4B4..0x7A4DC).contains(&address) {
            self.owners
                .sdk
                .store(pc, address - 0x7A4B4, width, value, &mut |_| {})
                .map_err(GlobalError::Transfer)
        } else {
            self.reset
                .store(pc, address, width, value, &mut |_| {})
                .map_err(GlobalError::Reset)
        }
        .map_err(|source| AccessFailure {
            pc,
            address,
            source,
        })
    }
}
impl clear::Owner for Owner<'_, '_> {
    type ServiceError = Error;
    fn command(&mut self, _: u32, command: u32, arg1: u32, arg2: u32) -> Result<u32, Error> {
        self.machine
            .dma_state
            .command_6e630(
                command,
                arg1,
                arg2,
                self.owners.sdk,
                &mut DmaView {
                    registers: &mut self.machine.registers,
                    events: &self.machine.events,
                    source: dma4::Source {
                        address: self.block.address(),
                        bytes: self.block.bytes(),
                    },
                },
                &mut |e| self.machine.events.borrow_mut().push(Event::SdkDma(e)),
            )
            .map_err(|e| Error::SdkDma(Box::new(e)))
    }
    fn wait_event(&mut self, _: u32, handle: u32) -> Result<(), Error> {
        use crate::sound_kernel_events::Wait;
        // 6F1A8 has returned from this chunk's producer before the 6F1BC WaitEvent boundary.
        // Complete that physical job here even when a previous music IRQ already left the SDK
        // event Pending. BIOS events coalesce: consuming the older event first would otherwise
        // skip progress and let 6F18C change the SPU cursor underneath the unfinished chunk.
        if self.machine.progress_dma4_source(
            self.owners,
            dma4::Source {
                address: self.block.address(),
                bytes: self.block.bytes(),
            },
        )? == DmaProgress::Blocked
        {
            return Err(Error::BlockedWait);
        }
        let events = &self.machine.events;
        // Only the real completion can deliver an event; a blocked channel/interrupt cannot
        // manufacture the delivery required by BIOS WaitEvent.
        match self
            .machine
            .services
            .wait_event_6fcc4(handle, |e| events.borrow_mut().push(Event::Registry(e)))
            .map_err(Error::Service)?
        {
            Wait::Complete => Ok(()),
            Wait::Inactive | Wait::AwaitDelivery => Err(Error::BlockedWait),
        }
    }
}
impl Machine {
    /// Executes6F08C using the same live context, SDK, physical channel and kernel registry.
    /// Invalid/foreign owners are rejected before any effect; failures poison the active machine.
    pub fn clear_reverb(
        &mut self,
        reset: &mut ResetState,
        owners: &mut DmaOwners<'_>,
        tables: &ResourceReverbTables,
        block: &Block,
        index: u32,
    ) -> Result<u32, Error> {
        self.check_dma_owners(owners)?;
        if !reset.belongs_to(owners.context.identity()) {
            return Err(Error::ForeignSoundOwner);
        }
        if reset.is_terminal() {
            return Err(Error::Lifecycle);
        }
        let events = std::rc::Rc::clone(&self.events);
        let result = clear::execute(
            &mut Owner {
                machine: self,
                reset,
                owners,
                block,
            },
            tables,
            index,
            |e| events.borrow_mut().push(Event::ReverbClear(e)),
        )
        .map_err(|e| Error::ReverbClear(Box::new(e)));
        if result.is_err() {
            self.terminal = true;
            reset.mark_terminal();
        }
        result
    }
}
