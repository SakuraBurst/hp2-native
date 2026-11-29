//! SLUS device adapter for the shared kernel, VSync and graphics SDK implementations.
use super::*;
use hp2_potter_actors::startup_graphics_device::Clock as GraphicsClock;
use hp2_potter_actors::{
    sound_kernel_callbacks::{self as kernel, KernelState, NativeContinuation},
    sound_native_clock::Clock as Raster,
    sound_native_services::NativeServices,
    sound_sdk_vsync as vsync, startup_gpu_dma2 as dma2, startup_otc_dma as otc,
};

pub(super) struct Clock {
    pub kernel: KernelState,
    pub hardware: Hardware,
    pub timer: vsync::State,
}
pub(super) struct Hardware {
    pub raster: Raster,
    pub services: NativeServices,
    pub mask: Option<u16>,
    pub pending: u16,
    pub dpcr: Option<u32>,
    pub dicr: Option<u32>,
    pub dma2: dma2::Channel,
    pub dma6: otc::Channel,
}
pub(super) struct Backend<'a> {
    pub hardware: &'a mut Hardware,
    pub memory: Option<&'a mut Memory>,
}
impl Clock {
    pub fn stop_callback(&mut self) -> Result<(), ActorError> {
        self.kernel
            .stop_5e238(
                &mut Backend {
                    hardware: &mut self.hardware,
                    memory: None,
                },
                |_| {},
            )
            .map(|_| ())
            .map_err(|e| error(format!("SLUS102528 {e:?}")))
    }
    pub fn stop_pad(&mut self) -> Result<(), ActorError> {
        self.hardware
            .services
            .change_clear_rcnt(3, 1)
            .map_err(error)
    }
    pub fn new(memory: &Memory) -> Result<Self, ActorError> {
        let kernel = KernelState::from_reader(|a| profile::View::image_byte(memory, a))
            .map_err(|e| error(format!("SLUS kernel image: {e:?}")))?;
        let mut raster = Raster::native_epoch();
        // The native GPU reset service establishes the powered-on display mode.
        raster.gp1(0).map_err(|e| error(format!("{e:?}")))?;
        Ok(Self {
            kernel,
            timer: vsync::State::from_reader(|a| profile::View::image_byte(memory, a))
                .map_err(|e| error(format!("SLUS VSync image: {e:?}")))?,
            hardware: Hardware {
                raster,
                services: NativeServices::new().map_err(error)?,
                mask: None,
                pending: 0,
                dpcr: None,
                dicr: None,
                dma2: dma2::Channel::new(),
                dma6: otc::Channel::new(),
            },
        })
    }
    pub fn vblank(&mut self, memory: &mut Memory) -> Result<u16, ActorError> {
        let edge = self
            .hardware
            .raster
            .advance_to_vblank()
            .map_err(|e| error(format!("{e:?}")))?;
        let lines = edge.lines();
        self.hardware
            .raster
            .consume(edge)
            .map_err(|e| error(format!("{e:?}")))?;
        self.hardware.pending |= 1;
        self.kernel
            .deliver_vblank(
                &mut Backend {
                    hardware: &mut self.hardware,
                    memory: Some(memory),
                },
                |_| {},
            )
            .map_err(|e| error(format!("SLUS VBlank: {e:?}")))?;
        self.hardware.pending &= !1;
        Ok(lines)
    }
}
impl kernel::Backend for Backend<'_> {
    type Error = ActorError;
    fn read_half(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        match a {
            0x1F801070 => Ok(self.hardware.pending),
            0x1F801074 => self
                .hardware
                .mask
                .ok_or_else(|| error(format!("SLUS I_MASK missing at {pc:x}"))),
            _ => Err(error(format!("SLUS kernel half read {pc:x}/{a:x}"))),
        }
    }
    fn write_half(&mut self, pc: u32, a: u32, value: u16) -> Result<Option<u16>, ActorError> {
        match a {
            0x1F801070 => {
                let old = self.hardware.pending;
                self.hardware.pending &= value;
                Ok(Some(old))
            }
            0x1F801074 => Ok(self.hardware.mask.replace(value)),
            _ => Err(error(format!("SLUS kernel half store {pc:x}/{a:x}"))),
        }
    }
    fn read_word(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        match a {
            0x1F8010F0 => self.hardware.dpcr,
            0x1F8010F4 => self.hardware.dicr,
            _ => None,
        }
        .ok_or_else(|| error(format!("SLUS kernel register missing {pc:x}/{a:x}")))
    }
    fn write_word(&mut self, pc: u32, a: u32, v: u32) -> Result<Option<u32>, ActorError> {
        match a {
            0x1F8010F0 => Ok(self.hardware.dpcr.replace(v)),
            0x1F8010F4 => {
                let old = self.hardware.dicr;
                let flags = old.unwrap_or(0) & 0x7F000000 & !v;
                self.hardware.dicr = Some((v & 0x00FF803F) | flags);
                Ok(old)
            }
            0x1F801114 => Ok(self
                .hardware
                .raster
                .write_timer_mode(v as u16)
                .map(u32::from)),
            _ => Err(error(format!("SLUS kernel word store {pc:x}/{a:x}"))),
        }
    }
    fn critical_enter_679d8(&mut self, _: u32) -> Result<(), ActorError> {
        self.hardware.services.enter_critical();
        Ok(())
    }
    fn critical_exit_67998(&mut self, _: u32) -> Result<(), ActorError> {
        self.hardware.services.exit_critical();
        Ok(())
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        _: u32,
        c: &NativeContinuation,
    ) -> Result<(), ActorError> {
        self.hardware.services.bind_continuation(c).map_err(error)
    }
    fn cd_remove_67980(&mut self, _: u32) -> Result<(), ActorError> {
        self.hardware.services.cd_remove(|_| {}).map_err(error)
    }
    fn change_clear_pad_679b8(&mut self, _: u32, value: u32) -> Result<(), ActorError> {
        self.hardware.services.change_clear_pad(value);
        Ok(())
    }
    fn change_clear_rcnt_679c8(&mut self, _: u32, i: u32, v: u32) -> Result<(), ActorError> {
        self.hardware
            .services
            .change_clear_rcnt(i, v)
            .map_err(error)
    }
    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        _: &mut KernelState,
    ) -> Result<(), ActorError> {
        match address {
            0x100000 => self
                .memory
                .as_deref_mut()
                .ok_or_else(|| error("SLUS VBlank memory missing"))?
                .vblank()
                .map_err(error),
            _ => Err(error(format!("SLUS kernel callback {pc:x}/{address:x}"))),
        }
    }
}
impl kernel::StopBackend for Backend<'_> {
    fn reset_entry_int_679e8(&mut self, _: u32, c: &NativeContinuation) -> Result<(), ActorError> {
        self.hardware.services.reset_entry_int(c).map_err(error)
    }
}

/// Disjoint borrows used while the common ISR owns the real kernel continuation.
pub(super) struct Borrowed<'a> {
    pub kernel: &'a mut KernelState,
    pub hardware: &'a mut Hardware,
    pub timer: &'a mut vsync::State,
}
impl<'a> Borrowed<'a> {
    pub fn new(clock: &'a mut Clock) -> Self {
        Self {
            kernel: &mut clock.kernel,
            hardware: &mut clock.hardware,
            timer: &mut clock.timer,
        }
    }
    pub fn register_cd(&mut self, index: u32, callback: u32) -> Result<(), ActorError> {
        self.kernel
            .register_5dd5c(
                index,
                callback,
                &mut Backend {
                    hardware: self.hardware,
                    memory: None,
                },
                |_| {},
            )
            .map_err(|e| error(format!("{e:?}")))?;
        Ok(())
    }
}
macro_rules! graphics_clock {
    ($owner:ty) => {
        impl GraphicsClock for $owner {
            type Error = ActorError;
            fn display_control(&mut self, _: u32, v: u32) -> Result<(), ActorError> {
                self.hardware
                    .raster
                    .gp1(v)
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn raster_status(&self, mask: u32) -> Result<u32, ActorError> {
                self.hardware
                    .raster
                    .gpu_status(mask)
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn kernel_word(&self, _: u32, a: u32) -> Result<u32, ActorError> {
                self.kernel.word(a).map_err(|e| error(format!("{e:?}")))
            }
            fn read_hardware_half(&self, pc: u32, a: u32) -> Result<u16, ActorError> {
                match a {
                    0x1F801070 => Some(self.hardware.pending),
                    0x1F801074 => self.hardware.mask,
                    _ => None,
                }
                .ok_or_else(|| error(format!("SLUS half read {pc:x}/{a:x}")))
            }
            fn write_hardware_half(&mut self, pc: u32, a: u32, v: u16) -> Result<(), ActorError> {
                kernel::Backend::write_half(
                    &mut Backend {
                        hardware: &mut self.hardware,
                        memory: None,
                    },
                    pc,
                    a,
                    v,
                )
                .map(|_| ())
            }
            fn read_dma_control(&self, pc: u32, a: u32) -> Result<u32, ActorError> {
                match a {
                    0x1F8010F0 => self.hardware.dpcr,
                    0x1F8010F4 => self.hardware.dicr,
                    _ => None,
                }
                .ok_or_else(|| error(format!("SLUS DMA read {pc:x}/{a:x}")))
            }
            fn write_dma_control(&mut self, pc: u32, a: u32, v: u32) -> Result<(), ActorError> {
                kernel::Backend::write_word(
                    &mut Backend {
                        hardware: &mut self.hardware,
                        memory: None,
                    },
                    pc,
                    a,
                    v,
                )
                .map(|_| ())
            }
            fn read_gpu_dma_register(&self, a: u32) -> Result<u32, ActorError> {
                self.hardware
                    .dma2
                    .read_word(a)
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn read_otc_register(&self, a: u32) -> Result<u32, ActorError> {
                self.hardware
                    .dma6
                    .read_word(a)
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn write_gpu_dma_register(
                &mut self,
                _: u32,
                a: u32,
                v: u32,
                memory: &mut impl dma2::MemoryOwner,
                sink: &mut impl dma2::CommandSink,
            ) -> Result<(), ActorError> {
                let dpcr = self.read_dma_control(0, 0x1F8010F0)?;
                self.hardware
                    .dma2
                    .write_word(a, v, dpcr, memory, sink, &mut |_| {})
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn write_otc_register(
                &mut self,
                _: u32,
                a: u32,
                v: u32,
                memory: &mut impl otc::MemoryOwner,
            ) -> Result<(), ActorError> {
                let dpcr = self.read_dma_control(0, 0x1F8010F0)?;
                self.hardware
                    .dma6
                    .write_word(a, v, dpcr, memory, &mut |_| {})
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn progress_graphics_wait(&mut self, _: u32) -> Result<bool, ActorError> {
                let gpu = self.hardware.dma2.completion_delay();
                let otc = self.hardware.dma6.completion_delay();
                let Some(cycles) = [gpu, otc].into_iter().flatten().min() else {
                    return Ok(false);
                };
                let gpu = self
                    .hardware
                    .dma2
                    .advance_cycles(cycles, &mut |_| {})
                    .is_some();
                let otc = self
                    .hardware
                    .dma6
                    .advance_cycles(cycles, &mut |_| {})
                    .is_some();
                if let Some(control) = self.hardware.dicr.as_mut() {
                    if gpu && *control & (1 << 18) != 0 {
                        *control |= 1 << 26;
                    }
                    if otc && *control & (1 << 22) != 0 {
                        *control |= 1 << 30;
                    }
                    if *control & 0x8000 != 0
                        || (*control & 0x800000 != 0 && *control & 0x7F000000 != 0)
                    {
                        self.hardware.pending |= 8;
                    }
                }
                Ok(gpu || otc)
            }
            fn query_vsync_counter(&mut self, limits: vsync::Limits) -> Result<u32, ActorError> {
                self.timer
                    .vsync(
                        u32::MAX,
                        &mut Timer {
                            hardware: &mut self.hardware,
                            kernel: &self.kernel,
                        },
                        limits,
                        |_| {},
                    )
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn register_dma_callback(&mut self, i: u32, callback: u32) -> Result<u32, ActorError> {
                self.kernel
                    .register_5dd8c(
                        i,
                        callback,
                        &mut Backend {
                            hardware: &mut self.hardware,
                            memory: None,
                        },
                        |_| {},
                    )
                    .map_err(|e| error(format!("{e:?}")))
            }
            fn reset_graphics_kernel(&mut self) -> Result<u32, ActorError> {
                self.kernel
                    .reset_5dd2c(
                        &mut Backend {
                            hardware: &mut self.hardware,
                            memory: None,
                        },
                        |_| {},
                    )
                    .map_err(|e| error(format!("{e:?}")))
            }
        }
    };
}
graphics_clock!(Clock);
graphics_clock!(Borrowed<'_>);

struct Timer<'a> {
    hardware: &'a mut Hardware,
    kernel: &'a KernelState,
}
impl vsync::Backend for Timer<'_> {
    type Error = ActorError;
    fn read_word(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        match a {
            0x1F801110 => self
                .hardware
                .raster
                .timer()
                .map_err(|e| error(format!("{e:?}"))),
            0x1F801814 => self
                .hardware
                .raster
                .gpu_status(0x80400000)
                .map_err(|e| error(format!("{e:?}"))),
            0x755D4 => self.kernel.word(a).map_err(|e| error(format!("{e:?}"))),
            _ => Err(error(format!("SLUS VSync read {pc:x}/{a:x}"))),
        }
    }
    fn wait_progress(&mut self, point: vsync::WaitPoint) -> Result<(), ActorError> {
        Err(error(format!("SLUS synchronous VSync wait {point:?}")))
    }
    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), ActorError> {
        Err(error(format!("SLUS VSync diagnostic {pc:x}/{format:x}")))
    }
    fn change_clear_pad_679b8(&mut self, _: u32, v: u32) -> Result<(), ActorError> {
        self.hardware.services.change_clear_pad(v);
        Ok(())
    }
    fn change_clear_rcnt_679c8(&mut self, _: u32, counter: u32, v: u32) -> Result<(), ActorError> {
        self.hardware
            .services
            .change_clear_rcnt(counter, v)
            .map_err(error)
    }
}

/// Sector allowance on the same explicit 60-Hz/263-line profile as the native SPU.
pub(super) fn sectors(credit: &mut u32, per_second: u32, lines: u16) -> Result<u32, ActorError> {
    let elapsed = per_second
        .checked_mul(u32::from(lines))
        .and_then(|delta| credit.checked_add(delta))
        .ok_or_else(|| error("CD raster interval exhausted"))?;
    let whole = elapsed / (60 * 263);
    *credit = elapsed % (60 * 263);
    Ok(whole)
}

#[cfg(test)]
mod timing_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn partial_first_vblank_and_remainder_reach_the_actual_mixer() {
        let mut audio = super::super::movie::Audio::default();
        let mut credit = 0;
        assert_eq!(sectors(&mut credit, 150, 243).unwrap(), 2);
        audio.vblank(243).unwrap();
        assert_eq!(audio.mixer.sample_clock(), 679);
        assert_eq!(sectors(&mut credit, 150, 20).unwrap(), 0);
        audio.vblank(20).unwrap();
        assert_eq!(audio.mixer.sample_clock(), 735);
        assert_eq!(sectors(&mut credit, 150, 263).unwrap(), 3);
        audio.vblank(263).unwrap();
        assert_eq!(audio.mixer.sample_clock(), 1470);
        assert_eq!(audio.pcm.len(), 1470);
        assert_eq!(sectors(&mut credit, 150, 0).unwrap(), 0);
        audio.vblank(0).unwrap();
        assert_eq!(audio.mixer.sample_clock(), 1470);
    }

    #[test]
    fn single_and_double_speed_conserve_a_second_and_overflow_has_no_store() {
        for rate in [75, 150] {
            let mut credit = 0;
            let mut total = 0;
            for _ in 0..60 {
                total += sectors(&mut credit, rate, 263).unwrap();
            }
            assert_eq!(total, rate);
            assert_eq!(credit, 0);
        }
        let mut credit = u32::MAX;
        assert!(sectors(&mut credit, 150, 263).is_err());
        assert_eq!(credit, u32::MAX);
    }
}
