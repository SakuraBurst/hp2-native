//! SLUS CD SDK composition over the shared checked native drive and DMA3.
use super::*;
use hp2_potter_actors::startup_graphics_device::Clock as GraphicsClock;
use hp2_potter_actors::{
    sound_kernel_callbacks as kernel, sound_kernel_dma as dma_irq,
    sound_kernel_interrupt as interrupt,
};
use hp2_potter_actors::{
    sound_native_cd as native, sound_sdk_cd as sdk, startup_archive_callbacks as archive,
};
use sdk::{CommandServices, Device, InterruptServices};
use std::{cell::RefCell, rc::Rc};

type Delivery = Rc<RefCell<Option<(u32, [u8; 2352])>>>;
struct Source {
    disc: Disc<std::fs::File>,
    delivery: Delivery,
}
impl native::SectorSource for Source {
    type Error = hp2_potter_disc::DiscError;
    fn sector_count(&self) -> u32 {
        self.disc.sector_count()
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.disc.read_raw_form1_sector(lba)
    }
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        let raw = self.disc.read_raw_mode2_sector(lba)?;
        *self.delivery.borrow_mut() = Some((lba, raw));
        Ok(raw)
    }
}
pub(super) struct Cd {
    sdk: sdk::SdkCd,
    pub graphics: GraphicsDevice,
    irq: Option<interrupt::Isr>,
    dma_irq: Option<dma_irq::Isr>,
    drive: native::Drive<Source>,
    delivery: Delivery,
    credit: u32,
    delay: Option<u32>,
    common: Option<u32>,
    pub ready: Vec<(u32, [u8; 2352])>,
}
fn sdk_address(a: u32) -> u32 {
    match a {
        0x7562C..=0x75927 => a + 0x9A934,
        0x74C44..=0x75043 => a + 0x9AE6C,
        0x759FC..=0x75A1B => a + 0x9A53C,
        _ => a,
    }
}
fn archive_address(a: u32) -> u32 {
    match a {
        0x7CADC..=0x7CB1B => a + 0x94500,
        0x7DD20..=0x7DD3F => a + 0x933FC,
        0x7DD58..=0x7DD83 => a + 0x933FC,
        0x7DD88..=0x7DD97 => a + 0x933F8,
        _ => a,
    }
}
impl Cd {
    pub fn new(cue: &Path, memory: &Memory, graphics: GraphicsDevice) -> Result<Self, ActorError> {
        let sdk =
            sdk::SdkCd::from_reader(|a| memory.read(0, sdk_address(a), 1).ok().map(|v| v as u8))
                .map_err(|e| error(format!("SLUS CD resources {e:?}")))?;
        let delivery = Rc::new(RefCell::new(None));
        let source = Source {
            disc: Disc::open(cue).map_err(error)?,
            delivery: Rc::clone(&delivery),
        };
        let irq = interrupt::Isr::from_reader(|a| profile::View::image_byte(memory, a))
            .map_err(|e| error(format!("SLUS interrupt resources{e:?}")))?;
        let dma_irq = dma_irq::Isr::from_reader(|a| profile::View::image_byte(memory, a))
            .map_err(|e| error(format!("SLUS DMA IRQ resources{e:?}")))?;
        Ok(Self {
            sdk,
            graphics,
            irq: Some(irq),
            dma_irq: Some(dma_irq),
            drive: native::Drive::new(source),
            delivery,
            credit: 0,
            delay: None,
            common: None,
            ready: Vec::new(),
        })
    }
    pub fn initialize(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
    ) -> Result<(), ActorError> {
        let mut view = View {
            drive: &mut self.drive,
            clock: clock::Borrowed::new(clock),
            memory,
            graphics: &mut self.graphics,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            delay: &mut self.delay,
            common: &mut self.common,
        };
        let result = self
            .sdk
            .initialize_68aa0(&mut view, 4096, &mut |_| {})
            .map_err(|e| error(format!("SLUS CdInit {e:?}")))?;
        if result != 0 {
            return Err(error(format!("SLUS CdInit returned {result:x}")));
        }
        Ok(())
    }
    pub fn callback(&mut self, target: u32) -> Result<(), ActorError> {
        self.sdk
            .callback_60ddc(target, &mut |_| {})
            .map(|_| ())
            .map_err(error)
    }
    pub fn command(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
        command: u32,
        bytes: Option<&[u8]>,
        complete: bool,
    ) -> Result<(), ActorError> {
        let mut view = View {
            drive: &mut self.drive,
            clock: clock::Borrowed::new(clock),
            memory,
            graphics: &mut self.graphics,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            delay: &mut self.delay,
            common: &mut self.common,
        };
        let mut backend = sdk::CommandBackend {
            services: &mut view,
            loop_budget: 4096,
        };
        let parameters = bytes.map(sdk::Parameters::Local);
        let result = if complete {
            self.sdk
                .command_6292c(command, parameters, None, &mut backend, &mut |_| {})
        } else {
            self.sdk
                .command_626bc(command, parameters, None, &mut backend, &mut |_| {})
        }
        .map_err(|e| error(format!("SLUS CD command{command:x} {e:?}")))?;
        if result != 1 {
            return Err(error(format!(
                "SLUS CD wrapper command{command:x} returned {result:x}"
            )));
        }
        Ok(())
    }
    pub fn read(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
        lba: u32,
        command: u32,
    ) -> Result<(), ActorError> {
        let pos = hp2_potter_actors::sound_cd_dispatch::cd_int_to_pos(lba);
        let bytes = [Some(pos[0]), Some(pos[1]), Some(pos[2]), None];
        let mut view = View {
            drive: &mut self.drive,
            clock: clock::Borrowed::new(clock),
            memory,
            graphics: &mut self.graphics,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            delay: &mut self.delay,
            common: &mut self.common,
        };
        let result = self
            .sdk
            .command_6292c(
                command,
                Some(sdk::Parameters::LocalPartial(&bytes)),
                None,
                &mut sdk::CommandBackend {
                    services: &mut view,
                    loop_budget: 4096,
                },
                &mut |_| {},
            )
            .map_err(|e| error(format!("SLUS CdRead {e:?}")))?;
        if result != 1 {
            return Err(error(format!("SLUS CdRead result{result:x}")));
        }
        Ok(())
    }
    pub fn restart_archive(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
    ) -> Result<(), ActorError> {
        let mut view = View {
            drive: &mut self.drive,
            clock: clock::Borrowed::new(clock),
            memory,
            graphics: &mut self.graphics,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            delay: &mut self.delay,
            common: &mut self.common,
        };
        hp2_potter_actors::startup_archive_read::restart(
            &mut Archive {
                view: &mut view,
                sdk: &mut self.sdk,
            },
            4096,
        )
    }
    pub fn copy_available(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
        destination: u32,
        length: u32,
    ) -> Result<u32, ActorError> {
        let mut available = memory.read(0x100984, 0x11115C, 4).map_err(error)?;
        if available == 0 {
            if memory.read(0x100A54, 0x111178, 4).map_err(error)?
                == memory.read(0x100A58, 0x111188, 4).map_err(error)?
            {
                return Ok(0);
            }
            available = memory.read(0x100A68, 0x111160, 4).map_err(error)?;
        }
        let count = length.min(available);
        let mut view = View {
            drive: &mut self.drive,
            clock: clock::Borrowed::new(clock),
            memory,
            graphics: &mut self.graphics,
            irq: &mut self.irq,
            dma_irq: &mut self.dma_irq,
            delay: &mut self.delay,
            common: &mut self.common,
        };
        let diagnostic = (
            view.memory.read(0, 0x11115C, 4),
            view.memory.read(0, 0x111178, 4),
            view.memory.read(0, 0x111188, 4),
            view.memory.read(0, 0x111184, 4),
            view.memory.read(0, 0x11118C, 4),
        );
        hp2_potter_actors::startup_archive_read::execute(
            &mut Archive {
                view: &mut view,
                sdk: &mut self.sdk,
            },
            destination,
            count,
            hp2_potter_actors::startup_archive_read::copy_budget(count)?,
        )
        .map_err(|e| {
            error(format!(
                "archive dst{destination:x} count{count} state{diagnostic:?}: {e}"
            ))
        })?;
        Ok(count)
    }
    pub fn vblank(
        &mut self,
        clock: &mut clock::Clock,
        memory: &mut Memory,
        lines: u16,
    ) -> Result<(), ActorError> {
        let rate = if self.drive.mode() & 0x80 != 0 {
            150
        } else {
            75
        };
        for _ in 0..clock::sectors(&mut self.credit, rate, lines)? {
            self.drive
                .progress()
                .map_err(|e| error(format!("SLUS timed CD {e:?}")))?;
            let mut view = View {
                drive: &mut self.drive,
                clock: clock::Borrowed::new(clock),
                memory,
                graphics: &mut self.graphics,
                irq: &mut self.irq,
                dma_irq: &mut self.dma_irq,
                delay: &mut self.delay,
                common: &mut self.common,
            };
            view.dispatch(&mut self.sdk, &mut |_| {})?;
            // A response/control phase does not consume a physical sector. Settle it before
            // the next scheduled delivery, without increasing sector credit or VBlank time.
            for _ in 0..4 {
                view.drive
                    .progress_control()
                    .map_err(|e| error(format!("SLUS CD control {e:?}")))?;
                view.dispatch(&mut self.sdk, &mut |_| {})?;
            }
            if let Some(raw) = self.delivery.borrow_mut().take() {
                self.ready.push(raw);
            }
        }
        Ok(())
    }
}
struct View<'a> {
    drive: &'a mut native::Drive<Source>,
    clock: clock::Borrowed<'a>,
    memory: &'a mut Memory,
    delay: &'a mut Option<u32>,
    common: &'a mut Option<u32>,
    graphics: &'a mut GraphicsDevice,
    irq: &'a mut Option<interrupt::Isr>,
    dma_irq: &'a mut Option<dma_irq::Isr>,
}
impl View<'_> {
    fn dispatch(
        &mut self,
        sdk: &mut sdk::SdkCd,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), ActorError> {
        if self.drive.irq_pending() {
            self.clock.hardware.pending |= 4;
        }
        if !self.clock.hardware.services.dispatch_enabled()
            || self
                .clock
                .hardware
                .mask
                .is_none_or(|m| m & self.clock.hardware.pending == 0)
            || self
                .clock
                .kernel
                .half(0x7398A)
                .map_err(|e| error(format!("{e:?}")))?
                != 0
        {
            return Ok(());
        }
        let mut irq = self
            .irq
            .take()
            .ok_or_else(|| error("SLUS recursive interrupt entry"))?;
        let result = irq
            .run(
                self.clock.kernel,
                &mut Irq {
                    hardware: self.clock.hardware,
                    timer: self.clock.timer,
                    memory: self.memory,
                    drive: self.drive,
                    graphics: self.graphics,
                    irq: self.irq,
                    dma_irq: self.dma_irq,
                    delay: self.delay,
                    common: self.common,
                    sdk,
                    observe,
                },
                32,
                |_| {},
            )
            .map_err(|e| error(format!("SLUS exception {e:?}")));
        *self.irq = Some(irq);
        result.map(|_| ())
    }
}

impl Device for View<'_> {
    type Error = ActorError;
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.drive
            .read8(pc, a)
            .map_err(|e| error(format!("CD read {e:?}")))
    }
    fn write8(&mut self, pc: u32, a: u32, v: u8) -> Result<(), ActorError> {
        self.drive
            .write8(pc, a, v)
            .map_err(|e| error(format!("CD write {e:?}")))
    }
}
impl InterruptServices for View<'_> {
    fn callback(
        &mut self,
        sdk: &mut sdk::SdkCd,
        pc: u32,
        target: u32,
        status: u32,
        _: u32,
        _: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), ActorError> {
        match target {
            0x100588 => {
                let mut owner = Archive { view: self, sdk };
                archive::sector(&mut owner, status, 8)?;
                Ok(())
            }
            // St's own header/ring consumer receives the actual delivery after SDK INT1.
            0x108210 if status == 1 => Ok(()),
            _ => Err(error(format!(
                "SLUS CD callback{pc:x}/{target:x} status{status}"
            ))),
        }
    }
}
impl CommandServices for View<'_> {
    fn vblank_60ebc(&mut self, _: u32) -> Result<u32, ActorError> {
        self.clock.query_vsync_counter(LIMITS)
    }
    fn depth_5de20(&mut self, _: u32) -> Result<u16, ActorError> {
        self.clock
            .kernel
            .half(0x7398A)
            .map_err(|e| error(format!("{e:?}")))
    }
    fn wait_progress(
        &mut self,
        sdk: &mut sdk::SdkCd,
        _: u32,
        observe: &mut dyn FnMut(sdk::Event),
    ) -> Result<(), ActorError> {
        struct Destination<'a>(&'a mut Memory);
        impl native::DmaDestination for Destination<'_> {
            type Error = ActorError;
            fn write_cd_bytes(&mut self, a: u32, b: &[u8]) -> Result<(), ActorError> {
                for (i, v) in b.iter().enumerate() {
                    self.0
                        .write(0x10B954, a + i as u32, 1, u32::from(*v))
                        .map_err(error)?;
                }
                Ok(())
            }
        }
        if let native::DmaProgress::Completed(token) = self
            .drive
            .dma_progress(
                self.clock.read_dma_control(0x6B568, 0x1F8010F0)?,
                &mut Destination(self.memory),
            )
            .map_err(|e| error(format!("CD DMA3 {e:?}")))?
        {
            self.drive
                .dma_consume(token)
                .map_err(|e| error(format!("CD DMA3 completion {e:?}")))?;
            if let Some(dicr) = self.clock.hardware.dicr.as_mut() {
                if *dicr & (1 << 19) != 0 {
                    *dicr |= 1 << 27;
                }
                if *dicr & 0x800000 != 0 && *dicr & 0x7F000000 != 0 {
                    self.clock.hardware.pending |= 8;
                }
            }
        }
        self.drive
            .progress_control()
            .map_err(|e| error(format!("CD progress {e:?}")))?;
        self.dispatch(sdk, observe)
    }
    fn write32(&mut self, pc: u32, a: u32, v: u32) -> Result<(), ActorError> {
        match a {
            0x1F801020 => {
                *self.delay = Some(v);
                Ok(())
            }
            0x1F801018 => {
                *self.common = Some(v);
                Ok(())
            }
            0x1F8010F0 => self.clock.write_dma_control(pc, a, v),
            0x1F8010B0 | 0x1F8010B4 | 0x1F8010B8 => self
                .drive
                .dma_write_word(pc, a, v)
                .map_err(|e| error(format!("CD DMA register {e:?}"))),
            _ => Err(error(format!("CD word store{pc:x}/{a:x}"))),
        }
    }
}
impl sdk::InitServices for View<'_> {
    fn reset_5dd2c(&mut self, _: u32) -> Result<(), ActorError> {
        self.clock.reset_graphics_kernel().map(|_| ())
    }
    fn register_5dd5c(&mut self, _: u32, i: u32, callback: u32) -> Result<(), ActorError> {
        self.clock.register_cd(i, callback)
    }
}
impl sdk::SectorServices for View<'_> {
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        match a {
            0x1F8010F0 => self.clock.read_dma_control(pc, a),
            0x1F8010B8 => self
                .drive
                .dma_read_word(a)
                .map_err(|e| error(format!("CD DMA read {e:?}"))),
            _ => Err(error(format!("CD word read{pc:x}/{a:x}"))),
        }
    }
}
struct Archive<'a, 'b> {
    view: &'a mut View<'b>,
    sdk: &'a mut sdk::SdkCd,
}
impl archive::GenericOwner for Archive<'_, '_> {
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.view
            .memory
            .read(profile::source_pc(pc), archive_address(a), 4)
            .map_err(error)
    }
    fn write32(&mut self, pc: u32, a: u32, v: u32) -> Result<(), ActorError> {
        self.view
            .memory
            .write(profile::source_pc(pc), archive_address(a), 4, v)
            .map_err(error)
    }
    fn get_sector61a4c(&mut self, _: u32, a: u32, n: u32) -> Result<u32, ActorError> {
        self.sdk
            .sector_61a4c(a, n, self.view, 4096, &mut |_| {})
            .map_err(|e| error(format!("SLUS GetSector {e:?}")))
    }
    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError> {
        Err(error(format!("SLUS archive sector not ready{pc:x}")))
    }
}

impl hp2_potter_actors::startup_archive_read::Owner for Archive<'_, '_> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.view
            .memory
            .read(profile::source_pc(pc), archive_address(a), 1)
            .map(|v| v as u8)
            .map_err(error)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        archive::GenericOwner::read32(self, pc, a)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.view
            .memory
            .write(profile::source_pc(pc), archive_address(a), w, v)
            .map_err(error)
    }
    fn complete9_null(&mut self) -> Result<u32, ActorError> {
        self.sdk
            .command_6292c(
                9,
                None,
                None,
                &mut sdk::CommandBackend {
                    services: self.view,
                    loop_budget: 4096,
                },
                &mut |_| {},
            )
            .map_err(|e| error(format!("SLUS archive Pause {e:?}")))
    }
    fn int_to_pos(&mut self, sector: u32, a: u32) -> Result<(), ActorError> {
        for (i, b) in hp2_potter_actors::sound_cd_dispatch::cd_int_to_pos(sector)
            .into_iter()
            .enumerate()
        {
            self.write(0x625AC, a + i as u32, 1, u32::from(b))?;
        }
        Ok(())
    }
    fn complete6(&mut self, a: u32, _: u32) -> Result<u32, ActorError> {
        let bytes = std::array::from_fn::<_, 4, _>(|i| {
            self.view
                .memory
                .read(0x100A04, archive_address(a) + i as u32, 1)
                .ok()
                .map(|v| v as u8)
        });
        self.sdk
            .command_6292c(
                6,
                Some(sdk::Parameters::Partial {
                    address: a,
                    bytes: &bytes,
                }),
                None,
                &mut sdk::CommandBackend {
                    services: self.view,
                    loop_budget: 4096,
                },
                &mut |_| {},
            )
            .map_err(|e| error(format!("SLUS archive Read {e:?}")))
    }
    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError> {
        Err(error(format!(
            "SLUS archive read suspended incorrectly at {pc:x}"
        )))
    }
}

struct Irq<'a, 'b> {
    hardware: &'a mut clock::Hardware,
    timer: &'a mut hp2_potter_actors::sound_sdk_vsync::State,
    memory: &'a mut Memory,
    drive: &'a mut native::Drive<Source>,
    graphics: &'a mut GraphicsDevice,
    irq: &'a mut Option<interrupt::Isr>,
    dma_irq: &'a mut Option<dma_irq::Isr>,
    delay: &'a mut Option<u32>,
    common: &'a mut Option<u32>,
    sdk: &'b mut sdk::SdkCd,
    observe: &'b mut dyn FnMut(sdk::Event),
}
impl Irq<'_, '_> {
    fn base(&mut self) -> clock::Backend<'_> {
        clock::Backend {
            hardware: self.hardware,
            memory: Some(self.memory),
        }
    }
}
impl kernel::Backend for Irq<'_, '_> {
    type Error = ActorError;
    fn read_half(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        kernel::Backend::read_half(&mut self.base(), p, a)
    }
    fn write_half(&mut self, p: u32, a: u32, v: u16) -> Result<Option<u16>, ActorError> {
        kernel::Backend::write_half(&mut self.base(), p, a, v)
    }
    fn read_word(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        kernel::Backend::read_word(&mut self.base(), p, a)
    }
    fn write_word(&mut self, p: u32, a: u32, v: u32) -> Result<Option<u32>, ActorError> {
        kernel::Backend::write_word(&mut self.base(), p, a, v)
    }
    fn critical_enter_679d8(&mut self, p: u32) -> Result<(), ActorError> {
        kernel::Backend::critical_enter_679d8(&mut self.base(), p)
    }
    fn critical_exit_67998(&mut self, p: u32) -> Result<(), ActorError> {
        kernel::Backend::critical_exit_67998(&mut self.base(), p)
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        p: u32,
        c: &kernel::NativeContinuation,
    ) -> Result<(), ActorError> {
        kernel::Backend::custom_exit_from_exception_675a8(&mut self.base(), p, c)
    }
    fn cd_remove_67980(&mut self, p: u32) -> Result<(), ActorError> {
        kernel::Backend::cd_remove_67980(&mut self.base(), p)
    }
    fn change_clear_pad_679b8(&mut self, p: u32, v: u32) -> Result<(), ActorError> {
        kernel::Backend::change_clear_pad_679b8(&mut self.base(), p, v)
    }
    fn change_clear_rcnt_679c8(&mut self, p: u32, i: u32, v: u32) -> Result<(), ActorError> {
        kernel::Backend::change_clear_rcnt_679c8(&mut self.base(), p, i, v)
    }
    fn invoke_callback(
        &mut self,
        p: u32,
        a: u32,
        kernel: &mut kernel::KernelState,
    ) -> Result<(), ActorError> {
        if a == 0x67724 {
            let mut dma = self
                .dma_irq
                .take()
                .ok_or_else(|| error("SLUS recursive DMA exception"))?;
            let result = dma
                .run(kernel, self, 32, |_| {})
                .map_err(|e| error(format!("SLUS DMA exception {e:?}")));
            *self.dma_irq = Some(dma);
            return result.map(|_| ());
        }
        if a == 0x60404 {
            return self
                .graphics
                .execute_source(
                    &mut profile::View(self.memory),
                    &mut clock::Borrowed {
                        kernel,
                        hardware: self.hardware,
                        timer: self.timer,
                    },
                    Operation::QueueService,
                )
                .map(|_| ());
        }
        let mut view = View {
            drive: self.drive,
            clock: clock::Borrowed {
                kernel,
                hardware: self.hardware,
                timer: self.timer,
            },
            memory: self.memory,
            graphics: self.graphics,
            irq: self.irq,
            dma_irq: self.dma_irq,
            delay: self.delay,
            common: self.common,
        };
        match a {
            0x68DF4 => self
                .sdk
                .interrupt_68df4(&mut view, 4096, self.observe)
                .map_err(|e| error(format!("SLUS CD IRQ {e:?}"))),
            0x10062C => archive::dma_complete(&mut Archive {
                view: &mut view,
                sdk: self.sdk,
            }),
            _ => Err(error(format!("SLUS indirect IRQ callback{p:x}/{a:x}"))),
        }
    }
}
impl interrupt::Backend for Irq<'_, '_> {
    fn diagnostic_60d9c(&mut self, _: u32, _: u32, _: &[u32]) -> Result<(), ActorError> {
        Ok(())
    }
    fn return_from_exception(
        &mut self,
        _: u32,
        c: &kernel::NativeContinuation,
    ) -> Result<(), ActorError> {
        if !self
            .hardware
            .services
            .continuation()
            .is_some_and(|bound| bound.same_identity(c))
        {
            return Err(error("SLUS foreign exception continuation"));
        }
        Ok(())
    }
}
impl dma_irq::Backend for Irq<'_, '_> {
    fn diagnostic_60d9c(&mut self, p: u32, f: u32, a: &[u32]) -> Result<(), ActorError> {
        interrupt::Backend::diagnostic_60d9c(self, p, f, a)
    }
}
