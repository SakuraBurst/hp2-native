//! Actual SDK VSync over the same native clock, physical samples and callback owners.
use super::*;

struct Wait<'a, 'b, S> {
    hardware: &'a mut Hardware<'b>,
    sdk: &'a mut SdkCd,
    context: &'a mut ContextInitState,
    storage: &'a mut S,
}

impl<S: dma::StorageSource> vsync::Backend for Wait<'_, '_, S> {
    type Error = Error;

    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.read_word_masked(pc, address, u32::MAX)
    }

    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, Error> {
        cd::ClockView {
            registers: self.hardware.registers,
            kernel: self.hardware.kernel,
        }
        .read_word_masked(pc, address, mask)
    }

    fn wait_progress(&mut self, point: vsync::WaitPoint) -> Result<(), Error> {
        match point {
            vsync::WaitPoint::Counter { .. } => {
                let events = self.hardware.events;
                self.hardware
                    .advance_vblank(self.sdk, self.context, self.storage, &mut |event| {
                        events.borrow_mut().push(Event::SdkCd(event))
                    })
            }
            _ => Err(Error::BlockedWait),
        }
    }

    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), Error> {
        self.hardware.events.borrow_mut().push(Event::Diagnostic {
            pc,
            format,
            args: Vec::new(),
        });
        Ok(())
    }

    fn change_clear_pad_679b8(&mut self, _: u32, value: u32) -> Result<(), Error> {
        self.hardware.services.change_clear_pad(value);
        Ok(())
    }

    fn change_clear_rcnt_679c8(&mut self, _: u32, index: u32, value: u32) -> Result<(), Error> {
        self.hardware
            .services
            .change_clear_rcnt(index, value)
            .map_err(Error::Service)
    }
}

pub(super) fn run<S: dma::StorageSource>(
    clock: &mut vsync::State,
    hardware: &mut Hardware<'_>,
    sdk: &mut SdkCd,
    context: &mut ContextInitState,
    storage: &mut S,
    argument: u32,
) -> Result<u32, Error> {
    let events = hardware.events;
    let limits = hardware.limits;
    clock
        .vsync(
            argument,
            &mut Wait {
                hardware,
                sdk,
                context,
                storage,
            },
            limits,
            |event| events.borrow_mut().push(Event::CdVsync(event)),
        )
        .map_err(|error| Error::CdVsync(Box::new(error)))
}
