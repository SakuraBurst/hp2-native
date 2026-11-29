//! GPU DMA2 uses the same DICR/I_STAT owner as sound, CD and OTC.
use super::*;
use crate::startup_gpu_dma2 as dma2;

impl LoadingClock<'_> {
    /// Pure read of this machine's retained GPU DMA channel; it never completes a transfer.
    pub fn read_gpu_dma_register(&self, address: u32) -> Result<u32, Error> {
        self.registers
            .dma2
            .read_word(address)
            .map_err(|error| Error::Dma2(Box::new(error)))
    }
    /// Writes the actual DMA2 register using the supplied live packet RAM and GP0 receiver.
    /// The enclosing initialized kernel must have established DPCR and DICR first.
    /// A wrapper bus error updates shared interrupts before the final MADR store event.
    pub fn write_gpu_dma_register(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
        memory: &mut impl dma2::MemoryOwner,
        sink: &mut impl dma2::CommandSink,
    ) -> Result<(), Error> {
        let dpcr = self.registers.read_word(pc, DPCR)?;
        self.registers
            .dicr_control
            .ok_or(Error::Register { pc, address: DICR })?;
        let registers = &mut self.registers;
        let control = &mut registers.dicr_control;
        let pending = &mut registers.pending;
        let flags = registers.dma_flags;
        let events = self.events;
        registers
            .dma2
            .write_word(address, value, dpcr, memory, sink, &mut |event| {
                events.borrow_mut().push(Event::Dma2 { pc, event });
                if matches!(event, dma2::Event::BusError { .. }) {
                    // psxhw.h wrapper sets forceIRQ and I_STAT directly, independent of enable bits.
                    if let Some(control) = control.as_mut() {
                        *control |= 0x8000;
                        *pending |= 8;
                        events.borrow_mut().push(Event::Dma2Latched {
                            bus_error: true,
                            control: *control,
                            flags,
                            pending: *pending,
                        });
                    }
                }
            })
            .map_err(|error| Error::Dma2(Box::new(error)))
    }
    /// Advances an explicit graphics wait to the channel's actual armed completion deadline.
    /// It changes no raster/CPU phase and leaves callback delivery to the shared kernel.
    pub fn progress_gpu_dma_wait(&mut self, pc: u32) -> Result<bool, Error> {
        let Some(cycles) = self.registers.dma2.completion_delay() else {
            return Ok(false);
        };
        self.advance_gpu_dma(pc, cycles)
    }
    fn advance_gpu_dma(&mut self, pc: u32, cycles: u32) -> Result<bool, Error> {
        advance_gpu_dma(self.registers, self.events, pc, cycles)
    }
}

impl LoadingClock<'_> {
    /// Advances both graphics channels by the same interval to the earliest armed deadline.
    /// Equal deadlines use the pinned CPU scheduler order, GPU DMA before OTC. This is a bounded
    /// graphics wait policy; it makes no assertion about elapsed CPU instructions or raster time.
    pub fn progress_graphics_wait(&mut self, pc: u32) -> Result<bool, Error> {
        let gpu = self.registers.dma2.completion_delay();
        let otc = self.registers.dma6.completion_delay();
        let Some(cycles) = [gpu, otc].into_iter().flatten().min() else {
            return Ok(false);
        };
        let gpu_done = if gpu.is_some() {
            self.advance_gpu_dma(pc, cycles)?
        } else {
            false
        };
        let otc_done = if otc.is_some() {
            self.advance_otc_dma(pc, cycles)?
        } else {
            false
        };
        Ok(gpu_done || otc_done)
    }
}

pub(super) fn advance_gpu_dma(
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
    pc: u32,
    cycles: u32,
) -> Result<bool, Error> {
    let control = registers
        .dicr_control
        .ok_or(Error::Register { pc, address: DICR })?;
    let completed = registers.dma2.advance_cycles(cycles, &mut |event| {
        events.borrow_mut().push(Event::Dma2 { pc, event });
    });
    if completed.is_none() {
        return Ok(false);
    }
    let old = dma_signal(control, registers.dma_flags);
    if control & (1 << 18) != 0 {
        registers.dma_flags |= 1 << 2;
    }
    if !old && dma_signal(control, registers.dma_flags) {
        registers.pending |= 8;
    }
    events.borrow_mut().push(Event::Dma2Latched {
        bus_error: false,
        control,
        flags: registers.dma_flags,
        pending: registers.pending,
    });
    Ok(true)
}
pub(super) fn advance_otc_dma(
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
    pc: u32,
    cycles: u32,
) -> Result<bool, Error> {
    let control = registers
        .dicr_control
        .ok_or(Error::Register { pc, address: DICR })?;
    let completed = registers.dma6.advance_cycles(cycles, &mut |event| {
        events.borrow_mut().push(Event::Dma6 { pc, event });
    });
    if completed.is_none() {
        return Ok(false);
    }
    let old = dma_signal(control, registers.dma_flags);
    if control & (1 << 22) != 0 {
        registers.dma_flags |= 1 << 6;
    }
    if !old && dma_signal(control, registers.dma_flags) {
        registers.pending |= 8;
    }
    events.borrow_mut().push(Event::Dma6Latched {
        flags: registers.dma_flags,
        pending: registers.pending,
    });
    Ok(true)
}

/// Private snapshot of work already armed at the start of a native raster interval.
#[derive(Clone, Copy)]
pub(super) struct GraphicsInterval {
    gpu: Option<u64>,
    otc: Option<u64>,
}
impl GraphicsInterval {
    pub(super) fn capture(registers: &Registers) -> Self {
        Self {
            gpu: registers.dma2.pending_generation(),
            otc: registers.dma6.pending_generation(),
        }
    }
}

/// Bounded native raster policy: pinned RCNT truncates33868800/(60*263) to2146cycles/line.
/// Physical edge/latch precedes this boundary; the common kernel ISR follows it. Earlier
/// subframe instruction timing is not reconstructed. Work armed during sample callbacks is
/// excluded by its private generation, so it never receives time from before it existed.
pub(super) fn advance_raster_graphics(
    registers: &mut Registers,
    events: &RefCell<Vec<Event>>,
    interval: GraphicsInterval,
    lines: u16,
) -> Result<(), Error> {
    let mut budget = u32::from(lines)
        .checked_mul(2146)
        .ok_or(Error::Clock(clock::Error::Exhausted))?;
    loop {
        let gpu = interval
            .gpu
            .filter(|g| registers.dma2.pending_generation() == Some(*g))
            .and_then(|_| registers.dma2.completion_delay());
        let otc = interval
            .otc
            .filter(|g| registers.dma6.pending_generation() == Some(*g))
            .and_then(|_| registers.dma6.completion_delay());
        let Some(deadline) = [gpu, otc].into_iter().flatten().min() else {
            break;
        };
        let step = deadline.min(budget);
        // Exclusive register borrow covers the generation check and both advances. No callback
        // executes here; the event sink only appends diagnostics. Scheduler origin has no MIPS PC.
        if gpu.is_some() {
            advance_gpu_dma(registers, events, 0, step)?;
        }
        if otc.is_some() {
            advance_otc_dma(registers, events, 0, step)?;
        }
        budget -= step;
        if budget == 0 {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
