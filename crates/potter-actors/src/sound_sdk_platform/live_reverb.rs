//! Reverb attributes and optional DMA clear using the same live context and SDK owners.
use super::*;
use crate::sound_context_init::ContextInitState;
use crate::sound_native_machine::{self as machine, DmaOwners, Machine};
use crate::sound_sdk_reverb_apply as apply;
use crate::sound_voice_init::SoundVoiceInit;

/// Actual context attribute whose source bits are unavailable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReverbField {
    /// Original read instruction.
    pub pc: u32,
    /// Actual context-relative byte offset.
    pub offset: u32,
    /// Source access width.
    pub width: u8,
}
/// Failure of a live reverb operation, retaining all completed SDK/device writes.
#[derive(Debug)]
pub enum LiveReverbError<E> {
    /// Platform has not initialized or a prior operation failed.
    Lifecycle,
    /// Native ownership validation failed before any reverb effect.
    Owner(E),
    /// Source helper failed after its completed prefix.
    Apply(apply::Error<ReverbField, AccessFailure, E, E>),
}
impl<E: fmt::Debug> fmt::Display for LiveReverbError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "live SDK reverb: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for LiveReverbError<E> {}
struct Attributes<'a, 'b>(&'a RefCell<&'b mut ContextInitState>);
impl Attributes<'_, '_> {
    fn bits(&self, pc: u32, offset: u32, width: u8) -> Result<u32, ReverbField> {
        let offset = offset.wrapping_add(0x7C);
        self.0
            .borrow()
            .context()
            .bits(offset, width)
            .ok()
            .flatten()
            .ok_or(ReverbField { pc, offset, width })
    }
}
impl apply::Attr for Attributes<'_, '_> {
    type Error = ReverbField;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, ReverbField> {
        self.bits(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, ReverbField> {
        self.bits(pc, offset, 4)
    }
}
struct NativeClear<'a, 'b> {
    context: &'a RefCell<&'b mut ContextInitState>,
    voices: &'a mut SoundVoiceInit,
    tables: &'a reverb::ResourceReverbTables,
    block: &'a crate::sound_sdk_reverb_clear::Block,
}
impl<O: FnMut(Event)> reverb::ClearWithOwners<Globals<'_, '_, O>, DeviceView<'_, '_, Machine, O>>
    for NativeClear<'_, '_>
{
    type Error = machine::Error;
    fn clear(
        &mut self,
        _: u32,
        index: u32,
        globals: &mut Globals<'_, '_, O>,
        device: &mut DeviceView<'_, '_, Machine, O>,
    ) -> Result<(), machine::Error> {
        device
            .backend
            .clear_reverb(
                globals.reset,
                &mut DmaOwners {
                    sdk: globals.transfer,
                    context: &mut self.context.borrow_mut(),
                    voices: self.voices,
                },
                self.tables,
                self.block,
                index,
            )
            .map(|_| ())
    }
}
impl<O: FnMut(Event)> Platform<Machine, O> {
    pub(crate) fn live_reverb_apply(
        &mut self,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
    ) -> Result<u32, LiveReverbError<machine::Error>> {
        if !self.initialized || self.terminal {
            return Err(LiveReverbError::Lifecycle);
        }
        self.backend
            .check_dma_owners(&DmaOwners {
                sdk: &mut self.transfer,
                context,
                voices,
            })
            .map_err(LiveReverbError::Owner)?;
        if !self.reset.belongs_to(context.identity()) {
            return Err(LiveReverbError::Owner(machine::Error::ForeignSoundOwner));
        }
        let context = RefCell::new(context);
        let observe = RefCell::new(&mut self.observe);
        let mut globals = Globals {
            reset: &mut self.reset,
            transfer: &mut self.transfer,
            observe: &observe,
        };
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe,
        };
        let result = apply::apply_65a9c(
            &Attributes(&context),
            &mut globals,
            &mut device,
            &mut NativeClear {
                context: &context,
                voices,
                tables: &self.reverb,
                block: &self.reverb_clear,
            },
            &self.reverb,
            &mut |_| {},
        )
        .map_err(LiveReverbError::Apply);
        self.terminal |= result.is_err();
        result
    }
}
