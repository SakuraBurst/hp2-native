#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
use super::*;
use crate::startup_otc_dma as otc;
struct Memory;
impl dma2::MemoryOwner for Memory {
    fn read_word(&mut self, a: u32) -> Result<u32, dma2::MemoryError> {
        match a {
            0x100000 => Ok(0x01FFFFFF),
            0x100004 => Ok(0),
            _ => Err(dma2::MemoryError::Unknown),
        }
    }
}
impl otc::MemoryOwner for Memory {
    fn write_word(&mut self, _: u32, _: u32) -> Result<(), otc::MemoryError> {
        Ok(())
    }
}
struct Sink;
impl dma2::CommandSink for Sink {
    fn write_gp0(&mut self, word: u32) -> Result<(), crate::ActorError> {
        assert_eq!(word, 0);
        Ok(())
    }
}
fn machine() -> Machine {
    let source = hp2_test_data::us_gam().unwrap();
    let mut machine = Machine::from_us_gam(&source, Clock::native_epoch()).unwrap();
    machine.registers.dicr_control = Some(0xC40000);
    machine
}
fn arm(registers: &mut Registers, gpu: bool, words: u32) {
    if gpu {
        for (a, v) in [
            (dma2::MADR, 0x100000),
            (dma2::BCR, 0),
            (dma2::CHCR, dma2::SUPPORTED_CHCR),
        ] {
            registers
                .dma2
                .write_word(a, v, 0x800, &mut Memory, &mut Sink, &mut |_| {})
                .unwrap();
        }
    }
    for (a, v) in [
        (otc::MADR, 0x100000),
        (otc::BCR, words),
        (otc::CHCR, 0x11000002),
    ] {
        registers
            .dma6
            .write_word(a, v, 0x8000000, &mut Memory, &mut |_| {})
            .unwrap();
    }
}
struct LongChain(Vec<u8>);
impl dma2::MemoryOwner for LongChain {
    fn read_word(&mut self, a: u32) -> Result<u32, dma2::MemoryError> {
        let offset = a
            .checked_sub(0x100000)
            .ok_or(dma2::MemoryError::OutOfBounds)?;
        let index = (offset / 0x400) as usize;
        let count = *self.0.get(index).ok_or(dma2::MemoryError::OutOfBounds)?;
        if offset % 0x400 == 0 {
            let link = if index + 1 == self.0.len() {
                0xFFFFFF
            } else {
                a + 0x400
            };
            Ok((u32::from(count) << 24) | link)
        } else {
            Ok(0)
        }
    }
}
fn arm_long(registers: &mut Registers, counts: Vec<u8>) {
    let mut memory = LongChain(counts);
    for (a, v) in [
        (dma2::MADR, 0x100000),
        (dma2::BCR, 0),
        (dma2::CHCR, dma2::SUPPORTED_CHCR),
    ] {
        registers
            .dma2
            .write_word(a, v, 0x800, &mut memory, &mut Sink, &mut |_| {})
            .unwrap();
    }
}
#[test]
fn raster_budget_is_bounded_and_does_not_force_later_completion() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut m = machine();
    arm_long(&mut m.registers, vec![255; 10]);
    let ticket = GraphicsInterval::capture(&m.registers);
    advance_raster_graphics(&mut m.registers, &m.events, ticket, 1).unwrap();
    // The pinned chain sizer starts at one, then adds one plus each tag count.
    assert_eq!(m.registers.dma2.completion_delay(), Some(415));
    assert_eq!(m.registers.pending, 0);
    assert!(m.events.borrow().is_empty());
    let ticket = GraphicsInterval::capture(&m.registers);
    advance_raster_graphics(&mut m.registers, &m.events, ticket, 1).unwrap();
    assert_eq!(m.registers.dma2.completion_delay(), None);
    assert_eq!(m.registers.pending, 8);
    assert_eq!(m.registers.dma_flags, 4);
}
#[test]
fn due_zero_equal_and_tied_deadlines_latch_once_in_source_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for words in [0, 3] {
        let mut m = machine();
        arm(&mut m.registers, true, words);
        let ticket = GraphicsInterval::capture(&m.registers);
        advance_raster_graphics(&mut m.registers, &m.events, ticket, 1).unwrap();
        let order: Vec<_> = m
            .events
            .borrow()
            .iter()
            .filter_map(|event| match event {
                Event::Dma2Latched { .. } => Some(2),
                Event::Dma6Latched { .. } => Some(6),
                _ => None,
            })
            .collect();
        assert_eq!(order, if words == 0 { vec![6, 2] } else { vec![2, 6] });
        let count = m.events.borrow().len();
        advance_raster_graphics(&mut m.registers, &m.events, ticket, 1).unwrap();
        assert_eq!(m.events.borrow().len(), count);
    }
}
#[test]
fn rearmed_equal_coordinate_and_equal_delay_work_cannot_receive_prior_interval() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut m = machine();
    arm(&mut m.registers, true, 3);
    let old = GraphicsInterval::capture(&m.registers);
    advance_raster_graphics(&mut m.registers, &m.events, old, 1).unwrap();
    arm(&mut m.registers, true, 3);
    let count = m.events.borrow().len();
    advance_raster_graphics(&mut m.registers, &m.events, old, 263).unwrap();
    assert_eq!(m.registers.dma2.completion_delay(), Some(3));
    assert_eq!(m.registers.dma6.completion_delay(), Some(3));
    assert_eq!(m.events.borrow().len(), count);
    let current = GraphicsInterval::capture(&m.registers);
    advance_raster_graphics(&mut m.registers, &m.events, current, 1).unwrap();
    assert_eq!(m.registers.dma2.completion_delay(), None);
    assert_eq!(m.registers.dma6.completion_delay(), None);
}

#[test]
fn gpu_exact_boundary_completes_on_that_interval() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut m = machine();
    let mut counts = vec![255; 8];
    counts.push(96);
    arm_long(&mut m.registers, counts);
    assert_eq!(m.registers.dma2.completion_delay(), Some(2146));
    let ticket = GraphicsInterval::capture(&m.registers);
    advance_raster_graphics(&mut m.registers, &m.events, ticket, 1).unwrap();
    assert_eq!(m.registers.dma2.completion_delay(), None);
    assert_eq!(m.registers.pending, 8);
}
