//! Actual 4CB1C composition, borrowing SDK/hardware/storage only during each operation.
use super::*;
use crate::sound_cd_complete::DescriptorStorage;
use crate::sound_cd_service::{self as background, ServiceBackend};
use crate::sound_read_request::ReadDispatch;
struct Parts<'a, 'b, S> {
    sdk: &'a mut SdkCd,
    hardware: &'a mut Hardware<'b>,
    storage: &'a mut S,
    observe: &'a mut dyn FnMut(sdk::Event),
}
struct Access<'a, 'b, 'c, S>(&'a RefCell<Parts<'b, 'c, S>>);
impl<S: dma::StorageSource> ReadDispatch for Access<'_, '_, '_, S> {
    type Error = crate::sound_cd_dispatch::CdDispatchError<storage::Error, Error>;
    fn dispatch(
        &mut self,
        context: &mut ContextInitState,
        command: usize,
        observe: &mut dyn FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        let mut parts = self.0.try_borrow_mut().map_err(|_| {
            crate::sound_cd_dispatch::CdDispatchError::Platform {
                pc: 0x4CE8C,
                source: Error::CdStorage(storage::Error::BorrowConflict),
            }
        })?;
        let Parts {
            sdk,
            hardware,
            storage,
            observe: sdk_observe,
        } = &mut *parts;
        let storage = RefCell::new(&mut **storage);
        crate::sound_cd_dispatch::NativeCdDispatch::new(
            Shared { storage: &storage },
            DispatchPlatform {
                sdk,
                hardware,
                storage: &storage,
                observe: &mut **sdk_observe,
            },
        )
        .dispatch(context, command, observe)
    }
}
impl<S: dma::StorageSource> ServiceBackend for Access<'_, '_, '_, S> {
    type Error = Error;
    fn call(
        &mut self,
        _: u32,
        operation: background::ServiceCall,
        context: &mut ContextInitState,
        _: &mut dyn FnMut(background::Event),
    ) -> Result<u32, Error> {
        let mut parts = self
            .0
            .try_borrow_mut()
            .map_err(|_| Error::CdStorage(storage::Error::BorrowConflict))?;
        let Parts {
            sdk,
            hardware,
            storage,
            observe,
        } = &mut *parts;
        let operation = match operation {
            background::ServiceCall::Call626Bc {
                command,
                argument_1: 0,
                argument_2: 0,
            } => CdCall::Ack {
                command,
                parameters: None,
            },
            background::ServiceCall::Call626Bc { .. } => return Err(Error::Resource),
            background::ServiceCall::Call659Cc => CdCall::Status,
        };
        call(
            sdk,
            hardware,
            context,
            &mut **storage,
            operation,
            &mut **observe,
        )?
        .ok_or(Error::Lifecycle)
    }
}
impl<S: dma::StorageSource> DescriptorStorage for Access<'_, '_, '_, S> {
    type Error = storage::Error;
    fn descriptor_word(&self, d: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        self.0
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .descriptor_word(d, offset, pc)
    }
    fn store_descriptor_word(
        &mut self,
        d: u32,
        offset: u32,
        pc: u32,
        v: u32,
    ) -> Result<(), Self::Error> {
        self.0
            .try_borrow_mut()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .store_descriptor_word(d, offset, pc, v)
    }
    fn read_descriptor_bytes(
        &self,
        d: u32,
        offset: u32,
        pc: u32,
    ) -> Result<[Option<u8>; 4], Self::Error> {
        self.0
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .read_descriptor_bytes(d, offset, pc)
    }
    fn store_descriptor_bytes(
        &mut self,
        d: u32,
        offset: u32,
        pc: u32,
        v: [Option<u8>; 4],
    ) -> Result<(), Self::Error> {
        self.0
            .try_borrow_mut()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .store_descriptor_bytes(d, offset, pc, v)
    }
    fn buffer_word(&self, b: u32, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        self.0
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .buffer_word(b, offset, pc)
    }
    fn read_cpu(&self, address: u32, pc: u32, out: &mut [u8]) -> Result<bool, Self::Error> {
        self.0
            .try_borrow()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .read_cpu(address, pc, out)
    }
    fn write_cpu(&mut self, address: u32, pc: u32, input: &[u8]) -> Result<(), Self::Error> {
        self.0
            .try_borrow_mut()
            .map_err(|_| storage::Error::BorrowConflict)?
            .storage
            .write_cpu(address, pc, input)
    }
}
pub(super) fn run<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
) -> Result<(), Error> {
    let events = hardware.events;
    let mut observe = |e| events.borrow_mut().push(Event::SdkCd(e));
    let parts = RefCell::new(Parts {
        sdk,
        hardware,
        storage,
        observe: &mut observe,
    });
    background::NativeCdService::new(Access(&parts), Access(&parts))
        .service_4cb1c(context, &Access(&parts), &mut |e| {
            events.borrow_mut().push(Event::CdService(e))
        })
        .map_err(|e| Error::CdService(Box::new(e)))
}
