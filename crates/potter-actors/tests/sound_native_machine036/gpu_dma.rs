//! Physical DMA2 and GPU receiver sharing actual machine interrupts; explicit packet inputs.
use super::*;
use hp2_potter_actors::{
    ActorError,
    sound_native_machine::{Error, LoadingClock, LoadingService},
    startup_gpu_dma2 as dma2,
};
use hp2_psx_gpu_subset::{Device, DitherSetting, Vram};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
struct Ram(BTreeMap<u32, u32>);
impl dma2::MemoryOwner for Ram {
    fn read_word(&mut self, address: u32) -> Result<u32, dma2::MemoryError> {
        self.0
            .get(&address)
            .copied()
            .ok_or(dma2::MemoryError::Unknown)
    }
}
struct Sink<'a>(&'a mut Device);
impl dma2::CommandSink for Sink<'_> {
    fn write_gp0(&mut self, word: u32) -> Result<(), ActorError> {
        self.0
            .write_data(word)
            .map_err(|e| ActorError::Range(e.to_string()))
    }
}
struct Probe {
    device: Rc<RefCell<Device>>,
    end: u32,
    fail: bool,
}
impl LoadingService for Probe {
    fn draw(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), Error> {
        let control = clock.read_dma_control(0, 0x1F8010F4)?;
        clock.write_dma_control(0, 0x1F8010F4, (control & !0x8000) | 0x840000)?;
        let dpcr = clock.read_dma_control(0, 0x1F8010F0)?;
        clock.write_dma_control(0, 0x1F8010F0, dpcr | 0x800)?;
        let mut memory = Ram(BTreeMap::from([
            (0x120000, 0x02120020),
            (0x120004, 0xE1000200),
            (0x120008, if self.fail { 0xFF000000 } else { 0x020000FF }),
            (0x120020, 0x02000000 | self.end),
            (0x120024, 0x00020020),
            (0x120028, 0x00010010),
        ]));
        let mut device = self.device.borrow_mut();
        let mut sink = Sink(&mut device);
        clock.write_gpu_dma_register(0x600D8, dma2::MADR, 0x120000, &mut memory, &mut sink)?;
        clock.write_gpu_dma_register(0x600E8, dma2::BCR, 0, &mut memory, &mut sink)?;
        let result = clock.write_gpu_dma_register(
            0x600FC,
            dma2::CHCR,
            dma2::SUPPORTED_CHCR,
            &mut memory,
            &mut sink,
        );
        if self.fail {
            assert!(matches!(
                result,
                Err(Error::Dma2(error)) if matches!(*error, dma2::Error::Command {
                    progress: dma2::Progress { gp0_words: 1, .. }, ..
                })
            ));
            assert!(!clock.progress_gpu_dma_wait(0x60910)?);
            assert_eq!(clock.read_gpu_dma_register(dma2::MADR)?, 0x120000);
            assert_eq!(clock.read_dma_control(0, 0x1F8010F4)? & 0x84008000, 0);
            assert!(
                clock
                    .write_gpu_dma_register(0, dma2::CHCR, 0, &mut memory, &mut sink)
                    .is_err()
            );
        } else {
            result?;
            assert_eq!(clock.read_gpu_dma_register(dma2::MADR)?, self.end);
            for _ in 0..3 {
                assert_eq!(
                    clock.read_gpu_dma_register(dma2::CHCR)?,
                    dma2::SUPPORTED_CHCR
                );
            }
            if self.end != 0xFFFFFF {
                assert_eq!(
                    clock.read_dma_control(0, 0x1F8010F4)? & 0x80008000,
                    0x80008000
                );
                assert_eq!(clock.read_hardware_half(0, 0x1F801070)? & 8, 8);
            } else {
                assert_eq!(clock.read_dma_control(0, 0x1F8010F4)? & 0x84008000, 0);
            }
            assert!(clock.progress_gpu_dma_wait(0x60910)?);
            assert!(!clock.progress_gpu_dma_wait(0x60910)?);
            assert_eq!(clock.read_gpu_dma_register(dma2::CHCR)?, 0x401);
            assert_eq!(
                clock.read_dma_control(0, 0x1F8010F4)? & 0x84000000,
                0x84000000
            );
            assert_eq!(clock.read_hardware_half(0, 0x1F801070)? & 8, 8);
        }
        // Explicit component acknowledgement before the real outer ISR resumes.
        clock.write_dma_control(0, 0x1F8010F4, (control & !0x8000) | 0x04000000)?;
        clock.write_hardware_half(0, 0x1F801070, !8)?;
        Ok(())
    }
}
fn run(end: u32, fail: bool) -> (Vec<Event>, Rc<RefCell<Device>>) {
    let source = source();
    let mut machine = machine(&source);
    let device = Rc::new(RefCell::new(Device::new(
        Vram::new(),
        DitherSetting::GameDependent,
    )));
    device.borrow_mut().write_control(0).unwrap();
    machine
        .install_loading_service(Box::new(Probe {
            device: device.clone(),
            end,
            fail,
        }))
        .unwrap();
    machine.write_loading_watchdog(0x17DEC, 1).unwrap();
    let mut wait = vsync::State::from_us_gam(&source).unwrap();
    wait.vsync(0, &mut machine, LIMITS, |_| {}).unwrap();
    assert_eq!(machine.clock().edges(), 1);
    (machine.take_events(), device)
}
#[test]
fn linked_commands_reach_one_vram_and_completion_latches_shared_interrupts_once() {
    let (events, device) = run(0xFFFFFF, false);
    assert_eq!(
        device.borrow().stream().unwrap().gpu().vram().word(32, 2),
        Some(31)
    );
    assert_eq!(device.borrow().stream().unwrap().completed_commands(), 2);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                Event::Dma2Latched {
                    bus_error: false,
                    ..
                }
            ))
            .count(),
        1
    );
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::Dma2Latched {
            bus_error: true,
            ..
        }
    )));
}
#[test]
fn wrapper_bus_error_latches_force_irq_before_final_madr_and_before_completion() {
    let (events, _) = run(0x800000, false);
    let armed = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Dma2 {
                    event: dma2::Event::Armed { .. },
                    ..
                }
            )
        })
        .unwrap();
    let bus = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Dma2Latched {
                    bus_error: true,
                    ..
                }
            )
        })
        .unwrap();
    let madr = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Dma2 {
                    event: dma2::Event::RegisterWrite {
                        address: dma2::MADR,
                        value: 0x800000
                    },
                    ..
                }
            )
        })
        .unwrap();
    let complete = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Dma2Latched {
                    bus_error: false,
                    ..
                }
            )
        })
        .unwrap();
    assert!(armed < bus && bus < madr && madr < complete);
}
#[test]
fn gp0_failure_keeps_prior_state_and_never_fabricates_dma_completion() {
    let (events, device) = run(0xFFFFFF, true);
    assert_eq!(
        device.borrow().stream().unwrap().gpu().status_tpage_bits(),
        0x200
    );
    assert_eq!(
        device.borrow().stream().unwrap().pending_words(),
        &[0xFF000000]
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Dma2Latched { .. }))
    );
}

struct OtcRam(BTreeMap<u32, u32>);
impl hp2_potter_actors::startup_otc_dma::MemoryOwner for OtcRam {
    fn write_word(
        &mut self,
        a: u32,
        v: u32,
    ) -> Result<(), hp2_potter_actors::startup_otc_dma::MemoryError> {
        self.0.insert(a, v);
        Ok(())
    }
}
struct OverlapProbe(u32);
impl LoadingService for OverlapProbe {
    fn draw(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), Error> {
        use hp2_potter_actors::startup_otc_dma as otc;
        let control = clock.read_dma_control(0, 0x1F8010F4)?;
        clock.write_dma_control(0, 0x1F8010F4, control | 0xC40000)?;
        let dpcr = clock.read_dma_control(0, 0x1F8010F0)?;
        clock.write_dma_control(0, 0x1F8010F0, dpcr | 0x8000800)?;
        let mut gpu = Device::new(Vram::new(), DitherSetting::GameDependent);
        gpu.write_control(0).unwrap();
        let mut sink = Sink(&mut gpu);
        let mut memory = Ram(BTreeMap::from([
            (0x120000, 0x01FFFFFF),
            (0x120004, 0xE1000200),
        ]));
        for (a, v) in [
            (dma2::MADR, 0x120000),
            (dma2::BCR, 0),
            (dma2::CHCR, dma2::SUPPORTED_CHCR),
        ] {
            clock.write_gpu_dma_register(0, a, v, &mut memory, &mut sink)?;
        }
        let mut memory = OtcRam(BTreeMap::new());
        for (a, v) in [
            (otc::MADR, 0x110100),
            (otc::BCR, self.0),
            (otc::CHCR, 0x11000002),
        ] {
            clock.write_otc_register(0, a, v, &mut memory)?;
        }
        assert!(clock.progress_graphics_wait(0x60910)?);
        assert_eq!(
            clock.read_gpu_dma_register(dma2::CHCR)? & 0x1000000,
            if self.0 < 3 { 0x1000000 } else { 0 }
        );
        assert_eq!(
            clock.read_otc_register(otc::CHCR)? & 0x1000000,
            if self.0 > 3 { 0x1000000 } else { 0 }
        );
        if self.0 != 3 {
            assert!(clock.progress_graphics_wait(0x60910)?);
        }
        assert!(!clock.progress_graphics_wait(0x60910)?);
        assert_eq!(gpu.stream().unwrap().completed_commands(), 1);
        clock.write_dma_control(0, 0x1F8010F4, control | 0x44000000)?;
        clock.write_hardware_half(0, 0x1F801070, !8)?;
        Ok(())
    }
}
#[test]
fn overlapping_graphics_channels_advance_together_and_ties_follow_pinned_dispatch_order() {
    for count in [1, 3, 5] {
        let source = source();
        let mut machine = machine(&source);
        machine
            .install_loading_service(Box::new(OverlapProbe(count)))
            .unwrap();
        machine.write_loading_watchdog(0x17DEC, 1).unwrap();
        let mut wait = vsync::State::from_us_gam(&source).unwrap();
        wait.vsync(0, &mut machine, LIMITS, |_| {}).unwrap();
        let completion: Vec<_> = machine
            .take_events()
            .iter()
            .filter_map(|e| match e {
                Event::Dma2Latched {
                    bus_error: false, ..
                } => Some(2),
                Event::Dma6Latched { .. } => Some(6),
                _ => None,
            })
            .collect();
        assert_eq!(completion, if count < 3 { vec![6, 2] } else { vec![2, 6] });
        assert_eq!(machine.clock().edges(), 1);
    }
}

struct IntervalProbe {
    seen: Rc<RefCell<Vec<u8>>>,
    rearmed: bool,
}
impl LoadingService for IntervalProbe {
    fn draw(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), Error> {
        assert_eq!(clock.read_gpu_dma_register(dma2::CHCR)? & 0x1000000, 0);
        self.seen.borrow_mut().push(0);
        Ok(())
    }
    fn gpu_dma_callback(&mut self, _: u32, clock: &mut LoadingClock<'_>) -> Result<(), Error> {
        self.seen.borrow_mut().push(2);
        if !self.rearmed {
            self.rearmed = true;
            arm_interval_gpu(clock)?;
        }
        Ok(())
    }
}
fn arm_interval_gpu(clock: &mut LoadingClock<'_>) -> Result<(), Error> {
    let mut memory = Ram(BTreeMap::from([(0x120000, 0x01FFFFFF), (0x120004, 0)]));
    let mut device = Device::new(Vram::new(), DitherSetting::GameDependent);
    device.write_control(0).unwrap();
    for (a, v) in [
        (dma2::MADR, 0x120000),
        (dma2::BCR, 0),
        (dma2::CHCR, dma2::SUPPORTED_CHCR),
    ] {
        clock.write_gpu_dma_register(0, a, v, &mut memory, &mut Sink(&mut device))?;
    }
    Ok(())
}
#[test]
fn ordinary_vblank_completes_prior_gpu_before_isr_but_not_work_rearmed_by_callback() {
    let source = source();
    let mut machine = machine(&source);
    let mut timer = vsync::State::from_us_gam(&source).unwrap();
    let seen = Rc::new(RefCell::new(Vec::new()));
    machine
        .install_loading_service(Box::new(IntervalProbe {
            seen: seen.clone(),
            rearmed: false,
        }))
        .unwrap();
    machine.write_loading_watchdog(0x1234, 1).unwrap();
    machine
        .with_graphics_clock(&timer, |clock| {
            let control = clock.read_dma_control(0, 0x1F8010F4)?;
            clock.write_dma_control(0, 0x1F8010F4, control | 0x840000)?;
            let dpcr = clock.read_dma_control(0, 0x1F8010F0)?;
            clock.write_dma_control(0, 0x1F8010F0, dpcr | 0x800)?;
            clock.register_dma_callback(2, 0x60404)?;
            arm_interval_gpu(clock)
        })
        .unwrap();
    machine.take_events();
    timer.vsync(0, &mut machine, LIMITS, |_| {}).unwrap();
    assert_eq!(&*seen.borrow(), &[0, 2]);
    machine
        .with_graphics_clock(&timer, |clock| {
            assert_ne!(clock.read_gpu_dma_register(dma2::CHCR)? & 0x1000000, 0);
            Ok(())
        })
        .unwrap();
    let events = machine.take_events();
    let edge = events
        .iter()
        .position(|e| matches!(e, Event::VBlank { .. }))
        .unwrap();
    let completion = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Dma2Latched {
                    bus_error: false,
                    ..
                }
            )
        })
        .unwrap();
    let rearm = events
        .iter()
        .rposition(|e| {
            matches!(
                e,
                Event::Dma2 {
                    event: dma2::Event::Armed { .. },
                    ..
                }
            )
        })
        .unwrap();
    assert!(edge < completion && completion < rearm);
    timer.vsync(0, &mut machine, LIMITS, |_| {}).unwrap();
    assert_eq!(&*seen.borrow(), &[0, 2, 0, 2]);
    machine
        .with_graphics_clock(&timer, |clock| {
            assert_eq!(clock.read_gpu_dma_register(dma2::CHCR)? & 0x1000000, 0);
            assert!(!clock.progress_graphics_wait(0)?);
            Ok(())
        })
        .unwrap();
}
