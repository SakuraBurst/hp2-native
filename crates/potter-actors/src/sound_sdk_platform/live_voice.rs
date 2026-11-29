//! Live source helpers over the existing SDK, voice attributes and physical register owner.
use super::*;
use crate::sound_sdk_voice_apply as apply;
use crate::sound_voice_init::VoiceNode;
/// Exact field whose source bits are unavailable in the actual voice payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceField {
    /// Original read instruction.
    pub pc: u32,
    /// Original voice-relative byte offset.
    pub offset: u32,
    /// Original access width.
    pub width: u8,
}
/// Live SDK failure; successful prefixes stay in the original SDK/device owners.
#[derive(Debug)]
pub enum LiveVoiceError<E> {
    /// Platform has not initialized or is terminal.
    Lifecycle,
    /// Key or reverb-mask helper failed.
    Key(key::Error<AccessFailure, E>),
    /// Voice-attribute helper failed.
    Apply(apply::Error<VoiceField, AccessFailure, E>),
    /// Direct envelope-register read failed.
    Status(apply::StatusError<E, Infallible>),
}
impl<E: fmt::Debug> fmt::Display for LiveVoiceError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "live SDK voice: {self:?}")
    }
}
impl<E: fmt::Debug> std::error::Error for LiveVoiceError<E> {}
struct Attributes<'a>(&'a VoiceNode);
impl Attributes<'_> {
    fn bits(&self, pc: u32, offset: u32, width: u8) -> Result<u32, VoiceField> {
        let offset = offset.wrapping_add(0x14);
        self.0
            .bits(offset, width)
            .flatten()
            .ok_or(VoiceField { pc, offset, width })
    }
}
impl apply::Attr for Attributes<'_> {
    type Error = VoiceField;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, VoiceField> {
        self.bits(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, VoiceField> {
        self.bits(pc, offset, 4)
    }
}
struct PitchGlobals<'a, 'o, O> {
    reset: &'a mut ResetState,
    observe: &'a RefCell<&'o mut O>,
}
impl<O: FnMut(Event)> apply::Globals for PitchGlobals<'_, '_, O> {
    type Error = AccessFailure;
    fn half(&self, pc: u32, address: u32) -> Result<u16, AccessFailure> {
        let value = self.reset.half(address).map_err(|source| AccessFailure {
            pc,
            address,
            source: GlobalError::Reset(source),
        })?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address,
                width: 2,
                value: u32::from(value),
                write: false,
            },
        );
        Ok(value)
    }
    fn store_half(&mut self, pc: u32, address: u32, value: u16) -> Result<(), AccessFailure> {
        self.reset
            .store(pc, address, 2, u32::from(value), &mut |_| {})
            .map_err(|source| AccessFailure {
                pc,
                address,
                source: GlobalError::Reset(source),
            })?;
        emit(
            self.observe,
            Event::Access {
                pc,
                address,
                width: 2,
                value: u32::from(value),
                write: true,
            },
        );
        Ok(())
    }
}
struct Output(u16);
impl apply::StatusOutput for Output {
    type Error = Infallible;
    fn store_half(&mut self, _: u32, value: u16) -> Result<(), Infallible> {
        self.0 = value;
        Ok(())
    }
}
impl<B: Backend, O: FnMut(Event)> Platform<B, O> {
    pub(crate) fn live_key(
        &mut self,
        mode: u32,
        mask: u32,
    ) -> Result<(), LiveVoiceError<<B as Device>::Error>> {
        if !self.initialized || self.terminal {
            return Err(LiveVoiceError::Lifecycle);
        }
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
        let result = key::key(&mut globals, &mut device, mode, mask).map_err(LiveVoiceError::Key);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn live_reverb_mask(
        &mut self,
        mask: u32,
    ) -> Result<u32, LiveVoiceError<<B as Device>::Error>> {
        if !self.initialized || self.terminal {
            return Err(LiveVoiceError::Lifecycle);
        }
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
        let result = key::replace_reverb_mask_6678c(&mut globals, &mut device, mask)
            .map_err(LiveVoiceError::Key);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn live_voice_apply(
        &mut self,
        node: &VoiceNode,
    ) -> Result<u32, LiveVoiceError<<B as Device>::Error>> {
        if !self.initialized || self.terminal {
            return Err(LiveVoiceError::Lifecycle);
        }
        let observe = RefCell::new(&mut self.observe);
        let mut globals = PitchGlobals {
            reset: &mut self.reset,
            observe: &observe,
        };
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe,
        };
        let result = apply::apply(
            &Attributes(node),
            &mut globals,
            &self.transfer,
            &self.pitch,
            &mut device,
        )
        .map_err(LiveVoiceError::Apply);
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn live_voice_status(
        &mut self,
        index: u32,
    ) -> Result<u16, LiveVoiceError<<B as Device>::Error>> {
        if !self.initialized || self.terminal {
            return Err(LiveVoiceError::Lifecycle);
        }
        let observe = RefCell::new(&mut self.observe);
        let mut device = DeviceView {
            backend: &mut self.backend,
            observe: &observe,
        };
        let mut output = Output(0); // Original 4DE30 initializes its caller-local halfword.
        let result = apply::status(index, &mut device, &mut output)
            .map(|_| output.0)
            .map_err(LiveVoiceError::Status);
        self.terminal |= result.is_err();
        result
    }
}
