//! Bounded source sector transfer through a required physical DMA3 owner.
use super::irq::read_device;
use super::{CommandServices, Event, IoError, SdkCd};

/// Required DMA3/register reads in addition to the command engine's actual device/clock operations.
/// `write32` must launch a real transfer into the retained destination owner; `wait_progress` may
/// settle that transfer. Neither operation may manufacture an empty payload or a completed CHCR.
pub trait SectorServices: CommandServices {
    /// Reads the actual DPCR or DMA3 CHCR word at the original source instruction.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
}
impl SdkCd {
    /// Executes `6B510` using its own immutable pointer table and actual native DMA3 services.
    /// Words are used by the original OR with `0x10000`, not silently clamped or converted to bytes.
    pub fn sector_6b510<S: SectorServices>(
        &mut self,
        destination: u32,
        words: u32,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        self.write_device(services, 0x6B514, 0x759FC, 0x6B51C, 0, observe)?;
        self.write_device(services, 0x6B524, 0x75A00, 0x6B52C, 0x80, observe)?;
        self.sector_write_word(services, 0x6B534, 0x75A08, 0x6B53C, 0x20943, observe)?;
        self.sector_write_word(services, 0x6B544, 0x75A04, 0x6B54C, 0x1323, observe)?;
        let dpcr_address = self.read(0x6B554, 0x75A0C, 4)?;
        let dpcr = read_word(services, 0x6B55C, dpcr_address, observe)?;
        write_word(services, 0x6B568, dpcr_address, dpcr | 0x8000, observe)?;
        self.sector_write_word(services, 0x6B570, 0x75A14, 0x6B578, destination, observe)?;
        self.sector_write_word(
            services,
            0x6B584,
            0x75A18,
            0x6B58C,
            words | 0x10000,
            observe,
        )?;
        // This pointer is loaded once, outside the readiness polling loop.
        let status_address = self.read(0x6B594, 0x759FC, 4)?;
        let mut ready = false;
        for _ in 0..loop_budget {
            if read_device(services, 0x6B59C, status_address, observe)? & 0x40 != 0 {
                ready = true;
                break;
            }
            progress(services, self, 0x6B59C, observe)?;
        }
        if !ready {
            return Err(IoError::LoopBudget { pc: 0x6B59C });
        }
        self.sector_write_word(services, 0x6B5B4, 0x75A10, 0x6B5BC, 0x11000000, observe)?;
        let chcr_address = self.read(0x6B5C4, 0x75A10, 4)?;
        if read_word(services, 0x6B5CC, chcr_address, observe)? & 0x01000000 != 0 {
            let mut complete = false;
            for _ in 0..loop_budget {
                // The original repeats one busy read before any native scheduling opportunity.
                if read_word(services, 0x6B5E4, chcr_address, observe)? & 0x01000000 == 0 {
                    complete = true;
                    break;
                }
                progress(services, self, 0x6B5E4, observe)?;
            }
            if !complete {
                return Err(IoError::LoopBudget { pc: 0x6B5E4 });
            }
        }
        self.sector_write_word(services, 0x6B5FC, 0x75A04, 0x6B604, 0x1325, observe)?;
        Ok(0)
    }
    /// Executes the `61A4C` wrapper and returns its original `sltiu(v0, 1)` result.
    pub fn sector_61a4c<S: SectorServices>(
        &mut self,
        destination: u32,
        words: u32,
        services: &mut S,
        loop_budget: usize,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, IoError<S::Error>> {
        self.sector_6b510(destination, words, services, loop_budget, observe)
            .map(|v| u32::from(v == 0))
    }
    fn sector_write_word<S: SectorServices>(
        &self,
        services: &mut S,
        pointer_pc: u32,
        pointer: u32,
        pc: u32,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), IoError<S::Error>> {
        let address = self.read(pointer_pc, pointer, 4)?;
        write_word(services, pc, address, value, observe)
    }
}
fn read_word<S: SectorServices>(
    services: &mut S,
    pc: u32,
    address: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, IoError<S::Error>> {
    let value = services
        .read32(pc, address)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::ReadWord { pc, address, value });
    Ok(value)
}
fn write_word<S: SectorServices>(
    services: &mut S,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<S::Error>> {
    services
        .write32(pc, address, value)
        .map_err(|error| IoError::Device { pc, error })?;
    observe(Event::WriteWord { pc, address, value });
    Ok(())
}
fn progress<S: SectorServices>(
    services: &mut S,
    sdk: &mut SdkCd,
    pc: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), IoError<S::Error>> {
    services
        .wait_progress(sdk, pc, observe)
        .map_err(|error| IoError::Device { pc, error })
}
