//! Source668EC: retire the SPU SDK callback/event registration on its surviving kernel.
//! This operation does not grant authority to replace a World or rebind a live sound context.
use crate::effect_nodes::Store;
use crate::sound_sdk_reset::ResetState;
use crate::sound_sdk_transfer::SdkTransfer;
/// Required existing kernel event services, in addition to the source critical/callback calls.
pub trait Device {
    /// Native kernel/service error.
    type Error;
    /// Enter source critical section; no new kernel is created.
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Replace the actual kernel callback through6F51C.
    fn callback_install_6f51c(&mut self, pc: u32, callback: u32) -> Result<(), Self::Error>;
    /// Leave source critical section only if all earlier calls completed.
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Source6F54C disables the actual event produced by this kernel's OpenEvent.
    fn disable_event_6f54c(&mut self, pc: u32, handle: u32) -> Result<(), Self::Error>;
    /// Source6F55C closes that event; a guest word never authorizes a foreign registry.
    fn close_event_6f55c(&mut self, pc: u32, handle: u32) -> Result<(), Self::Error>;
}
/// Completed SDK stores and kernel calls; failures retain every preceding effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Completed source store on the actual reset/transfer payload.
    Store(Store),
    /// Completed required kernel operation.
    Call {
        /// Source JAL instruction.
        pc: u32,
        /// Source callee.
        target: u32,
        /// Established a0, or zero for the argument-less critical operations.
        argument: u32,
    },
}
/// First failed source operation, without rollback or an invented successful callee.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Reset/global owner has already failed.
    Terminal,
    /// Source reset-global access failure.
    Reset(crate::sound_sdk_reset::AccessError),
    /// Source transfer-global access failure.
    Sdk(crate::sound_sdk_transfer::Error),
    /// Required kernel operation failed after its completed prefix.
    Device {
        /// Actual call site.
        pc: u32,
        /// Backend failure.
        error: E,
    },
}
/// Executes668EC..6695C. Returns whether flag75ACC was exactly one and shutdown ran.
/// In particular flag2 is a source skip, not a Boolean initialized flag.
/// The flag clear and callback-word clear in JAL delay slots complete before their callees.
pub fn execute<D: Device>(
    reset: &mut ResetState,
    sdk: &mut SdkTransfer,
    device: &mut D,
    mut observe: impl FnMut(Event),
) -> Result<bool, Error<D::Error>> {
    if reset.is_terminal() {
        return Err(Error::Terminal);
    }
    let result = execute_inner(reset, sdk, device, &mut observe);
    if result.is_err() {
        reset.mark_terminal();
    }
    result
}
fn execute_inner<D: Device>(
    reset: &mut ResetState,
    sdk: &mut SdkTransfer,
    device: &mut D,
    observe: &mut impl FnMut(Event),
) -> Result<bool, Error<D::Error>> {
    if reset.word(0x75ACC).map_err(Error::Reset)? != 1 {
        return Ok(false);
    }
    reset
        .store(0x6690C, 0x75ACC, 4, 0, &mut |e| {
            if let crate::sound_sdk_reset::Event::Store(s) = e {
                observe(Event::Store(Store {
                    pc: s.pc,
                    address: s.address,
                    width: s.width,
                    value: s.value,
                }));
            }
        })
        .map_err(Error::Reset)?;
    device
        .critical_enter_679d8(0x66908)
        .map_err(|error| Error::Device { pc: 0x66908, error })?;
    observe(Event::Call {
        pc: 0x66908,
        target: 0x679D8,
        argument: 0,
    });
    for (pc, offset) in [(0x66918, 0x20), (0x66924, 0x24)] {
        sdk.store(pc, offset, 4, 0, &mut |s| {
            observe(Event::Store(Store {
                pc: s.pc,
                address: s.address,
                width: s.width,
                value: s.value,
            }))
        })
        .map_err(Error::Sdk)?;
    }
    device
        .callback_install_6f51c(0x66920, 0)
        .map_err(|error| Error::Device { pc: 0x66920, error })?;
    observe(Event::Call {
        pc: 0x66920,
        target: 0x6F51C,
        argument: 0,
    });
    let handle = reset.word(0x75A64).map_err(Error::Reset)?;
    device
        .disable_event_6f54c(0x66930, handle)
        .map_err(|error| Error::Device { pc: 0x66930, error })?;
    observe(Event::Call {
        pc: 0x66930,
        target: 0x6F54C,
        argument: handle,
    });
    let handle = reset.word(0x75A64).map_err(Error::Reset)?;
    device
        .close_event_6f55c(0x66940, handle)
        .map_err(|error| Error::Device { pc: 0x66940, error })?;
    observe(Event::Call {
        pc: 0x66940,
        target: 0x6F55C,
        argument: handle,
    });
    device
        .critical_exit_67998(0x66948)
        .map_err(|error| Error::Device { pc: 0x66948, error })?;
    observe(Event::Call {
        pc: 0x66948,
        target: 0x67998,
        argument: 0,
    });
    Ok(true)
}
