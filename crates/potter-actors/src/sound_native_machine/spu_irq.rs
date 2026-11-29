//! Actual game SPU callback on the retained context, SDK globals and register owner.
use super::*;
use crate::sound_command_storage::{Store, read_bytes};
use crate::sound_context_init::ContextInitState;
use crate::sound_native_spu_irq as source;
use crate::sound_sdk_transfer::SdkTransfer;
struct Context<'a>(&'a mut ContextInitState);
impl source::WholeOwner for Context<'_> {
    type Error = Error;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Error> {
        if address == source::GLOBAL_CONTEXT && width == 4 {
            return Ok(self.0.global_context());
        }
        let base = self.0.global_context();
        read_bytes(
            self.0.context().bytes(),
            pc,
            base,
            address.wrapping_sub(base),
            width,
        )
        .map_err(Error::SoundPayload)
    }
    fn store_bits(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<Store, Error> {
        let base = self.0.global_context();
        let offset = address.wrapping_sub(base);
        if width != 4 || !address.is_multiple_of(4) {
            return Err(Error::SoundPayload(
                crate::sound_command_storage::CommandStorageError::InvalidOffset {
                    pc,
                    address,
                    width,
                },
            ));
        }
        let bytes = self
            .0
            .context()
            .bytes()
            .get(offset as usize..(offset as usize).saturating_add(4))
            .ok_or(Error::SoundPayload(
                crate::sound_command_storage::CommandStorageError::ForeignAddress { pc, address },
            ))?;
        let before = [
            bytes.first().copied().flatten(),
            bytes.get(1).copied().flatten(),
            bytes.get(2).copied().flatten(),
            bytes.get(3).copied().flatten(),
        ];
        self.0
            .store_context_word(pc, offset, value, &mut |_| {})
            .map_err(Error::SoundContext)?;
        Ok(Store {
            pc,
            address,
            width,
            before,
            after: value.to_le_bytes().map(Some),
        })
    }
}
struct DeviceOwner<'a> {
    registers: &'a mut Registers,
    events: &'a RefCell<Vec<Event>>,
}
impl Device for DeviceOwner<'_> {
    type Error = Error;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Error> {
        self.read_half_masked(pc, offset, u16::MAX)
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Error> {
        let value = self
            .registers
            .spu
            .read_half_masked(pc, offset, mask)
            .map_err(Error::Spu)?;
        self.events.borrow_mut().push(Event::SpuRead {
            pc,
            offset,
            mask,
            value,
        });
        Ok(value)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Error> {
        self.registers
            .spu
            .write_half(pc, offset, value)
            .map_err(Error::Spu)?;
        self.registers
            .mixer
            .write(offset, value, &self.registers.spu);
        self.events
            .borrow_mut()
            .push(Event::SpuWrite { pc, offset, value });
        Ok(())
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
pub(super) fn invoke(
    context: &mut ContextInitState,
    sdk: &SdkTransfer,
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
) -> Result<(), Error> {
    if !sdk.belongs_to(context.identity()) {
        return Err(Error::ForeignSoundOwner);
    }
    source::callback_4d840(
        &mut Context(context),
        sdk,
        &mut DeviceOwner { registers, events },
        &mut |store| events.borrow_mut().push(Event::SpuIrqStore(store)),
    )
    .map(|_| ())
    .map_err(|e| Error::SpuIrq(Box::new(e)))
}
