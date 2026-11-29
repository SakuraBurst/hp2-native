//! Shared access to one scene GPU across ordinary SDK calls and machine DMA2 callbacks.
//!
//! The sparse scalar/packet storage remains one owner shared with World. Object, resource,
//! current-memory, clock and frame owners remain separate; there is no generic guest RAM.
//! World snapshots clone the scalar storage deeply and cannot authorize access to this GPU.
use std::{
    cell::{Ref, RefCell, RefMut},
    rc::Rc,
};

use super::{Globals, GraphicsDevice, Operation, failure};
use crate::{
    ActorError,
    sound_native_machine::{self as machine, GraphicsService, LoadingClock},
};

const SPANS: [(u32, u32); 2] = [(0x74A38, 0x18C), (0x87D04, 64 * 96)];
pub(super) fn queue_address(address: u32) -> bool {
    SPANS
        .iter()
        .any(|&(base, size)| address >= base && address < base + size)
}

/// Non-clonable scene handle. The only second handle is a private machine callback.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub(crate) struct Retained(Rc<RefCell<GraphicsDevice>>);
impl Retained {
    pub(crate) fn new(device: GraphicsDevice) -> Self {
        Self(Rc::new(RefCell::new(device)))
    }
    pub(crate) fn check_detachment(&self) -> Result<(), ActorError> {
        if Rc::strong_count(&self.0) != 2 {
            return Err(failure("graphics callback identity/count"));
        }
        let device = self
            .0
            .try_borrow()
            .map_err(|_| failure("graphics callback active"))?;
        if device.terminal {
            return Err(failure("terminal graphics transfer"));
        }
        Ok(())
    }
    pub(crate) fn into_loading(self) -> Result<GraphicsDevice, ActorError> {
        let cell =
            Rc::try_unwrap(self.0).map_err(|_| failure("graphics callback still owns scene"))?;
        let mut graphics = cell.into_inner();
        if graphics.terminal {
            return Err(failure("terminal graphics transfer"));
        }
        // Both queue and caller now resolve the same original storage through Session.globals.
        graphics.queue_memory = None;
        Ok(graphics)
    }
    pub(crate) fn inspect(&self) -> Option<Ref<'_, GraphicsDevice>> {
        self.0.try_borrow().ok()
    }
    pub(crate) fn borrow_mut(&mut self) -> Result<RefMut<'_, GraphicsDevice>, ActorError> {
        self.0
            .try_borrow_mut()
            .map_err(|_| failure("scene graphics already borrowed"))
    }
    /// Preflight before attaching either the machine or the shared scalar owner.
    pub(crate) fn check_attachment(&self) -> Result<(), ActorError> {
        let graphics = self
            .0
            .try_borrow()
            .map_err(|_| failure("scene graphics already borrowed"))?;
        if graphics.terminal || graphics.queue_memory.is_some() {
            return Err(failure("terminal or already attached scene graphics"));
        }
        Ok(())
    }
    pub(crate) fn attach(&mut self, globals: &mut Globals) -> Result<(), ActorError> {
        self.check_attachment()?;
        let mut device = self.borrow_mut()?;
        device.queue_memory = Some(globals.share());
        Ok(())
    }
    pub(crate) fn check_memory(&self, globals: &Globals) -> Result<(), ActorError> {
        let graphics = self
            .0
            .try_borrow()
            .map_err(|_| failure("scene graphics already borrowed"))?;
        if graphics
            .queue_memory
            .as_ref()
            .is_some_and(|memory| !memory.same_owner(globals))
        {
            return Err(failure("foreign scene scalar/packet owner"));
        }
        Ok(())
    }
    pub(crate) fn callback(&self) -> Box<dyn GraphicsService> {
        Box::new(Callback(Rc::clone(&self.0)))
    }
}
struct Callback(Rc<RefCell<GraphicsDevice>>);
impl GraphicsService for Callback {
    fn checkpoint(
        &self,
        encoder: &mut hp2_checkpoint::Encoder,
    ) -> Result<(), hp2_checkpoint::Error> {
        hp2_checkpoint::Snapshot::encode(&self.0, encoder)
    }
    fn gpu_dma_callback(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), machine::Error> {
        let mut graphics = self.0.try_borrow_mut().map_err(|_| {
            machine::Error::Loading(Box::new(failure("scene graphics already borrowed")))
        })?;
        if graphics.queue_memory.is_none() {
            return Err(machine::Error::Loading(Box::new(failure(
                "scene queue not attached",
            ))));
        }
        graphics
            .execute(&mut Globals::new(), clock, Operation::QueueService)
            .map(|_| ())
            .map_err(|e| machine::Error::Loading(Box::new(e)))
    }
}

impl hp2_checkpoint::Snapshot for Box<dyn GraphicsService> {
    fn encode(&self, encoder: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        self.checkpoint(encoder)
    }
    fn decode(decoder: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        Ok(Box::new(Callback(hp2_checkpoint::Snapshot::decode(
            decoder,
        )?)))
    }
}

impl GraphicsDevice {
    /// Actual adopted SDK queue bytes, including unknown lanes. `None` means this device still
    /// uses the explicit caller scalar owner, or the requested word is outside the SDK spans.
    pub fn queue_word_bytes(&self, address: u32) -> Option<[Option<u8>; 4]> {
        if address & 3 != 0 || !queue_address(address) {
            return None;
        }
        self.queue_memory.as_ref().map(|queue| queue.bytes(address))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use crate::{
        sound_native_clock::Clock,
        sound_sdk_vsync::{Limits, State},
    };
    use hp2_psx_gpu_subset::{Device, DitherSetting, Vram};
    fn fixture() -> (machine::Machine, State, Globals, Retained) {
        let source = hp2_test_data::us_gam().unwrap();
        let mut clock = Clock::native_epoch();
        clock.gp1(0).unwrap();
        let mut machine = machine::Machine::from_us_gam(&source, clock).unwrap();
        machine.initialize().unwrap();
        let timer = State::from_us_gam(&source).unwrap();
        let mut globals = Globals::new();
        for address in (0x74A38u32..0x74BC4).step_by(4) {
            let i = (address - 0xF800) as usize;
            globals.insert(
                address,
                u32::from_le_bytes(source[i..i + 4].try_into().unwrap()),
            );
        }
        // Explicit SDK wrapper component inputs; this test does not claim native menu history.
        globals.write(0, 0x74A81, 1, 1).unwrap();
        globals.write(0, 0x74A82, 1, 0).unwrap();
        let mut retained = Retained::new(GraphicsDevice::new(
            Device::new(Vram::new(), DitherSetting::GameDependent),
            Limits {
                timer_pairs: 2,
                parity_reads: 2,
                counter_reads: 32769,
            },
        ));
        machine
            .with_graphics_clock(&timer, |clock| {
                retained
                    .borrow_mut()
                    .unwrap()
                    .execute(&mut globals, clock, Operation::LowReset(0))
                    .unwrap();
                Ok(())
            })
            .unwrap();
        retained.attach(&mut globals).unwrap();
        (machine, timer, globals, retained)
    }
    #[test]
    fn callback_consumes_packets_written_after_attachment_on_the_same_gpu() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut machine, timer, mut globals, mut retained) = fixture();
        let snapshot = globals.clone();
        assert!(retained.check_memory(&snapshot).is_err());
        assert!(retained.attach(&mut globals).is_err());
        // Both the queued record and its external packet are produced AFTER the owner handoff.
        for (a, v) in [
            (0x74BA8, 1),
            (0x74BAC, 0),
            (0x74A88, 0),
            (0x74A8C, 0),
            (0x87D04, 0x600B8),
            (0x87D08, 0x120000),
            (0x87D0C, 0),
            (0x120000, 0x01FFFFFF),
            (0x120004, 0xE1000200),
        ] {
            globals.insert(a, v);
        }
        let prefix = retained
            .inspect()
            .unwrap()
            .gpu()
            .stream()
            .unwrap()
            .completed_commands();
        let mut callback = retained.callback();
        machine
            .with_graphics_clock(&timer, |clock| callback.gpu_dma_callback(clock))
            .unwrap();
        assert_eq!(globals.read(0, 0x74BAC, 4).unwrap(), 1);
        assert_eq!(snapshot.read(0, 0x74BAC, 4).unwrap(), 0);
        let gpu = retained.inspect().unwrap();
        assert_eq!(gpu.gpu().stream().unwrap().completed_commands(), prefix + 1);
        assert!(gpu.events().iter().any(
            |e| matches!(e, super::super::Event::Store(s) if s.pc == 0x60574 && s.value == 1)
        ));
    }
    #[test]
    fn malformed_queue_keeps_interrupt_mask_store_prefix_and_is_terminal() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (mut machine, timer, mut globals, retained) = fixture();
        for (a, v) in [
            (0x74BA8, 1),
            (0x74BAC, 0),
            (0x74A8C, 0),
            (0x87D04, 0xDEADBEEF),
            (0x87D08, 0x120000),
            (0x87D0C, 0),
        ] {
            globals.insert(a, v);
        }
        let prefix = retained.inspect().unwrap().events().len();
        let mut callback = retained.callback();
        machine.with_graphics_clock(&timer, |clock| {
            let error = callback.gpu_dma_callback(clock).unwrap_err();
            assert!(error.to_string().contains("record callback"), "{error}");
            let gpu = retained.inspect().unwrap();
            assert!(gpu.terminal);
            assert!(matches!(&gpu.events()[prefix..], [super::super::Event::Store(s)] if s.pc == 0x60450));
            let count = gpu.events().len();
            drop(gpu);
            assert!(callback.gpu_dma_callback(clock).is_err());
            assert_eq!(retained.inspect().unwrap().events().len(), count);
            // Controlled component catches the failure only to inspect the unchanged retry prefix.
            Ok(())
        }).unwrap();
        assert_eq!(globals.read(0, 0x74BAC, 4).unwrap(), 0);
        assert!(retained.check_attachment().is_err());
    }
}
