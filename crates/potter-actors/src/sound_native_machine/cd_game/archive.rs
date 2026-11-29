//! Main-archive callback on the same CD SDK, physical DMA and kernel owners.
use super::*;

struct Callback<'a, 'b, S> {
    sdk: &'a mut SdkCd,
    scope: Scope<'a, 'b, S>,
    observe: &'a mut dyn FnMut(sdk::Event),
}
fn actor(error: Error) -> crate::ActorError {
    crate::ActorError::Range(format!("native archive callback service: {error}"))
}
impl<S: dma::StorageSource> crate::startup_archive_callbacks::GenericOwner for Callback<'_, '_, S> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, crate::ActorError> {
        self.scope
            .hardware
            .registers
            .archive
            .as_ref()
            .ok_or_else(|| actor(Error::Lifecycle))?
            .read(pc, address, 4)
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), crate::ActorError> {
        self.scope
            .hardware
            .registers
            .archive
            .as_mut()
            .ok_or_else(|| actor(Error::Lifecycle))?
            .write(pc, address, 4, value)
    }
    fn get_sector61a4c(
        &mut self,
        _: u32,
        destination: u32,
        words: u32,
    ) -> Result<u32, crate::ActorError> {
        let budget = self.scope.hardware.budget;
        self.sdk
            .sector_61a4c(destination, words, &mut self.scope, budget, self.observe)
            .map_err(|e| actor(Error::SdkCd(Box::new(e))))
    }
    fn wait_poll(&mut self, _: u32) -> Result<(), crate::ActorError> {
        self.scope
            .hardware
            .progress(
                self.sdk,
                self.scope.context,
                self.scope.storage,
                self.observe,
            )
            .map(|_| ())
            .map_err(actor)
    }
}

pub(super) fn sector<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    status: u32,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<(), Error> {
    let budget = u32::try_from(hardware.budget).map_err(|_| Error::Resource)?;
    crate::startup_archive_callbacks::sector(
        &mut Callback {
            sdk,
            scope: Scope {
                hardware,
                context,
                storage,
            },
            observe,
        },
        status,
        budget,
    )
    .map_err(|e| Error::Archive(Box::new(e)))
}

pub(super) fn start<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<u32, Error> {
    command(sdk, hardware, context, storage, false, observe)
}
pub(super) fn set_mode<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<u32, Error> {
    command(sdk, hardware, context, storage, true, observe)
}
fn command<S: dma::StorageSource>(
    sdk: &mut SdkCd,
    hardware: &mut Hardware<'_>,
    context: &mut ContextInitState,
    storage: &mut S,
    mode: bool,
    observe: &mut dyn FnMut(sdk::Event),
) -> Result<u32, Error> {
    let state = hardware
        .registers
        .archive
        .as_mut()
        .ok_or(Error::Lifecycle)?;
    // The supported callbacks do not write this input parameter. Unknown byte+3 is retained
    // for the SDK's own source-width checks; it is not silently supplied by IntToPos.
    let parameters = state.position_parameters();
    // Move the actual eight-byte output owner into the SDK borrow. It cannot be read through
    // archive storage while lent, and is restored with its completed prefix even on failure.
    let mut response = state
        .take_response()
        .map_err(|e| Error::Archive(Box::new(e)))?;
    let budget = hardware.budget;
    let result = sdk
        .command_6292c(
            if mode { 14 } else { 6 },
            Some(if mode {
                sdk::Parameters::Local(&[0x80])
            } else {
                sdk::Parameters::Partial {
                    address: 0x7DD20,
                    bytes: &parameters,
                }
            }),
            Some(sdk::Response {
                address: 0x7DD58,
                bytes: &mut response,
            }),
            &mut sdk::CommandBackend {
                services: &mut Scope {
                    hardware,
                    context,
                    storage,
                },
                loop_budget: budget,
            },
            observe,
        )
        .map_err(|e| Error::CdWrapper(Box::new(e)));
    hardware
        .registers
        .archive
        .as_mut()
        .ok_or(Error::Lifecycle)?
        .restore_response(response)
        .map_err(|e| Error::Archive(Box::new(e)))?;
    result
}
