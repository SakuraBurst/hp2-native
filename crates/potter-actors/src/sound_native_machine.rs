//! Native kernel/event/clock, logical SPU and independent audible synthesis for native sound.
//!
//! The caller transfers an actual configured native Clock. Its epoch is explicit and is not a
//! recovered BIOS raster phase. This owner imports no hardware snapshot or reference read stream.
//! Direct local-buffer DMA uses the same SPU, kernel and game command owners. Other callback bodies
//! remain typed boundaries until installed.
use crate::sound_kernel_callbacks::{self as kernel, KernelState, NativeContinuation};
use crate::sound_kernel_dma as kernel_dma;
use crate::sound_kernel_events::EventId;
use crate::sound_kernel_interrupt as interrupt;
use crate::sound_native_clock::{self as clock, Clock};
use crate::sound_native_services::{NativeServices, ServiceError};
use crate::sound_sdk_control::Device;
use crate::sound_sdk_pio::BusyDevice;
use crate::sound_sdk_reset::ResetDevice;
use crate::sound_sdk_vsync as vsync;
use crate::sound_spu_device::{self as spu, LogicalSpu};
use std::cell::RefCell;
mod archive;
mod cd;
mod cd_game;
mod loading_gpu_dma;
mod loading_hardware;
mod loading_otc;
mod pad;
mod spu_irq;
pub use cd_game::{CdCall, SpsxLoadError};
pub(crate) use cd_game::{IoCall, IoOwners, RecordInput, RecordOwners, SpsxInput, SpsxOwners};
mod dma;
use crate::sound_native_dma4 as dma4;
pub use dma::{
    DmaDelivery, DmaOwners, DmaProgress, FillTransfers, MissingChunk, ResourceTransfers,
};
const I_STAT: u32 = 0x1F801070;
const I_MASK: u32 = 0x1F801074;
const DPCR: u32 = 0x1F8010F0;
const DICR: u32 = 0x1F8010F4;

/// Completed native source or physical-clock effect.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// One functional native I/O opportunity before an actual physical sample.
    /// This schedules causal CD/DMA work; it is not an original CD latency measurement.
    PhysicalIo {
        /// Next sample, not yet committed by the SPU when this opportunity starts.
        sample: u64,
    },
    /// Completed SDK port-mode or timeout counter store on its single platform owner.
    PadStore(crate::effect_nodes::Store),
    /// Completed GP1 display-control command on the shared raster clock.
    /// This records clock configuration; framebuffer/FIFO effects belong to the drawing owner.
    DisplayControl {
        /// Original command write PC.
        pc: u32,
        /// Written GP1 word.
        command: u32,
    },
    /// Explicit native sample origin after all reset voices have a phase-independent proof.
    SpuTimingStarted {
        /// Key-on interpolation input, not an inferred original phase.
        owed: crate::sound_spu_cursor::InitialOwedSamples,
    },
    /// Completed sample on all 24 actual logical voices; reads do not produce this event.
    SpuSample {
        /// Last complete sample epoch.
        epoch: u64,
    },
    /// A physical SPU decode raised the interrupt line, including a partial failing sample.
    SpuLatched {
        /// Sample during which the clear-to-set transition happened.
        sample: u64,
        /// Actual I_STAT after latching bit 9.
        pending: u16,
    },
    /// Completed actual context write in the delivered SPU IRQ callback.
    SpuIrqStore(crate::sound_command_storage::Store),
    /// Actual background CD read queue service on the same context and SDK.
    CdService(crate::sound_cd_service::Event),
    /// Actual read-request/dispatch context and command stores.
    CdReadContext(crate::sound_context_init::ContextInitEvent),
    /// Source game CD completion/callback effects on the same live context and storage.
    CdGame(crate::sound_cd_complete::Event),
    /// A real DMA3 completion reached shared DICR/I_STAT.
    Dma3Latched {
        /// Actual consumed transfer information.
        transfer: crate::sound_native_cd::Completed,
        /// Resulting DMA flags.
        flags: u8,
        /// Resulting I_STAT.
        pending: u16,
    },
    /// Actual native CD command, response, sector or DMA3 event.
    Cd(crate::sound_native_cd::Event),
    /// Actual CD SDK source effect on its one retained owner.
    SdkCd(crate::sound_sdk_cd::Event),
    /// Actual VSync source reads made by the CD wait against the shared clock owner.
    CdVsync(vsync::Event),
    /// Nested negative VSync executed by the actual loading graphics service.
    LoadingVsync(vsync::Event),
    /// Actual DMA6 operation on the same machine, including source store or scheduler wait site.
    Dma6 {
        /// Original store or host wait boundary.
        pc: u32,
        /// Completed channel effect.
        event: crate::startup_otc_dma::Event,
    },
    /// One-shot OTC completion latched into the actual shared interrupt registers.
    Dma6Latched {
        /// Resulting DICR flags.
        flags: u8,
        /// Resulting I_STAT.
        pending: u16,
    },
    /// Actual linked-list DMA2 effect, on this machine's retained channel.
    Dma2 {
        /// Source store or explicit device wait site.
        pc: u32,
        /// Completed channel effect.
        event: crate::startup_gpu_dma2::Event,
    },
    /// DMA2 completion or bus error latched the shared hardware state.
    Dma2Latched {
        /// Whether the post-arming wrapper found a non-FFFFFF termination.
        bus_error: bool,
        /// Actual DICR control bits.
        control: u32,
        /// Actual DMA flags.
        flags: u8,
        /// Actual I_STAT.
        pending: u16,
    },
    /// The controller's real unmasked cause latched I_STAT bit 2.
    CdLatched {
        /// Resulting actual I_STAT value.
        pending: u16,
    },
    /// Completed direct SDK device read; DMA helper reads also retain their SDK-specific stream.
    SpuRead {
        /// Original source access.
        pc: u32,
        /// SPU register byte offset.
        offset: u32,
        /// Required bits; unrequested bits are not claimed known.
        mask: u16,
        /// Actual returned bits.
        value: u16,
    },
    /// Completed direct SDK device write, including a write before a later callback error.
    SpuWrite {
        /// Original source access.
        pc: u32,
        /// SPU register byte offset.
        offset: u32,
        /// Stored halfword.
        value: u16,
    },
    /// Completed native logical SPU settling operation; no raster duration is inferred.
    SpuBusy {
        /// Original helper call.
        pc: u32,
    },
    /// Explicit native bus configuration derived from a firmware writer, without executing BIOS.
    BusConfiguration {
        /// Original configuration writer used as the independent source anchor.
        source_anchor: u32,
        /// Configured logical register.
        address: u32,
        /// Previous value, if established.
        previous: Option<u32>,
        /// Configured full word.
        value: u32,
    },
    /// Actual physical DMA4 payload and register effects.
    Dma4(dma4::Event),
    /// Actual SDK DMA helper effects.
    SdkDma(crate::sound_sdk_dma::Event),
    /// Actual source6F08C wrapper stores and completed DMA/event calls.
    ReverbClear(crate::sound_sdk_reverb_clear::Event),
    /// Actual SDK transfer-global store.
    Sdk(crate::sound_sdk_transfer::Store),
    /// Actual game transfer callback effects.
    Transfer(crate::sound_transfer::Event),
    /// Actual source effects and calls from the chunk service.
    ChunkService(crate::sound_chunk_service::Event),
    /// Completed actual buffer release stores.
    Buffer(crate::sound_buffer::Store),
    /// Actual event-registry delivery effects.
    Registry(crate::sound_kernel_events::Event),
    /// A physical DMA4 completion latched the hardware interrupt state.
    DmaLatched {
        /// Unique physical transfer generation.
        generation: u64,
        /// Actual resulting DICR channel flags.
        flags: u8,
        /// Actual resulting I_STAT.
        pending: u16,
    },
    /// Source kernel effects, including the actual software counter increment.
    Kernel(kernel::Event),
    /// Outer source interrupt wrapper effects.
    Interrupt(interrupt::Event),
    /// Actual nested DMA interrupt handler effects.
    DmaInterrupt(kernel_dma::IsrEvent),
    /// A physical native VBlank edge occurred; no software increment is implied by this event.
    VBlank {
        /// Physical edge ordinal in this native epoch.
        ordinal: u64,
        /// Hblank edges traversed.
        lines: u16,
    },
    /// Original game callback/init store, with unknown BSS validity before its reaching writer.
    GameStore {
        /// Original instruction.
        pc: u32,
        /// Actual address.
        address: u32,
        /// Original width.
        width: u8,
        /// Previous scalar, if known.
        previous: Option<u32>,
        /// Completed scalar.
        value: u32,
    },
    /// An ordinary diagnostic service completed; its return is ignored by the source.
    Diagnostic {
        /// Source call.
        pc: u32,
        /// Original format pointer.
        format: u32,
        /// Actual scalar arguments.
        args: Vec<u32>,
    },
}
/// First explicit failure of native services or an unported dependency.
#[derive(Debug)]
pub enum Error {
    /// Native memory-card task failed.
    Memcard(Box<crate::ActorError>),
    /// SDK PAD counter/mode source access failed after its completed prefix.
    Pad(Box<crate::ActorError>),
    /// Main-archive reader or sector-buffer access failed, retaining its actual prefix.
    Archive(Box<crate::ActorError>),
    /// Actual sound context source access failed.
    SoundContext(crate::sound_context_init::ContextInitAccessError),
    /// Actual sound context byte-valid access failed.
    SoundPayload(crate::sound_command_storage::CommandStorageError),
    /// SPU IRQ callback stopped after its completed source prefix.
    SpuIrq(Box<crate::sound_native_spu_irq::Error<Error, Error>>),
    /// Actual background CD service failed after its completed source prefix.
    CdService(
        Box<
            crate::sound_cd_service::ServiceError<
                crate::sound_cd_dispatch::CdDispatchError<crate::sound_cd_storage::Error, Error>,
                Error,
                crate::sound_cd_storage::Error,
            >,
        >,
    ),
    /// Native read enqueue or its immediate CD dispatch failed.
    CdRequest(
        Box<
            crate::sound_read_request::ReadError<
                crate::sound_cd_storage::Error,
                crate::sound_cd_dispatch::CdDispatchError<crate::sound_cd_storage::Error, Error>,
            >,
        >,
    ),
    /// Physical CD DMA3 rejected a request.
    Dma3(crate::sound_native_cd::DmaFault),
    /// Actual OTC channel rejected an operation after its completed prefix.
    Dma6(crate::startup_otc_dma::Error),
    /// Actual GPU channel failed, retaining its completed command/register prefix.
    Dma2(Box<crate::startup_gpu_dma2::Error>),
    /// CD CPU/descriptor storage rejected an actual access.
    CdStorage(crate::sound_cd_storage::Error),
    /// Game CD callback failed after its actual completed prefix.
    CdGame(Box<crate::sound_cd_complete::Error<crate::sound_cd_storage::Error, Error>>),
    /// Original CD command wrapper failed after its actual source prefix.
    CdWrapper(Box<crate::sound_sdk_cd::Error<crate::sound_sdk_cd::IoError<Error>>>),
    /// Actual native CD operation failed, retaining its prefix.
    Cd(crate::sound_native_cd::Error<Box<dyn std::error::Error>>),
    /// The original CD SDK path failed.
    SdkCd(Box<crate::sound_sdk_cd::IoError<Error>>),
    /// The original VSync helper failed inside a CD wait.
    CdVsync(Box<vsync::Error<Error>>),
    /// Loading graphics counter query failed after its completed accesses.
    LoadingVsync(Box<vsync::Error<Error>>),
    /// Native CD source is absent, or its one-shot installation has already occurred.
    CdLifecycle,
    /// Physical DMA4 rejected the operation, retaining completed register/payload effects.
    Dma4(dma4::Error),
    /// Actual SDK transfer-global access failed.
    Sdk(crate::sound_sdk_transfer::Error),
    /// Source6F08C stopped after its completed prefix on the same SDK/DMA/event owners.
    ReverbClear(
        Box<crate::sound_sdk_reverb_clear::Error<crate::sound_sdk_platform::AccessFailure, Error>>,
    ),
    /// Actual SDK DMA helper failed.
    SdkDma(Box<crate::sound_sdk_dma::Error<Error>>),
    /// Actual SDK write failed before its cursor suffix.
    SdkWrite(Box<crate::sound_sdk_transfer::WriteError<Error>>),
    /// Actual DMA callback failed, retaining its source prefix.
    SdkCompletion(Box<crate::sound_sdk_dma::CompletionError<Error, Error>>),
    /// Actual game transfer helper failed.
    GameTransfer(Box<crate::sound_transfer::Error<MissingChunk, Error>>),
    /// Actual loader/stream transfer failed on shared descriptor and CPU owners.
    StreamTransfer(Box<crate::sound_transfer::Error<crate::sound_cd_storage::Error, Error>>),
    /// Actual chunk service failed after its completed source prefix.
    ChunkService(Box<crate::sound_chunk_service::Error<Error>>),
    /// The requested CPU source does not match the actual retained CPU span.
    Source {
        /// Requested source address.
        address: u32,
        /// Requested byte count.
        bytes: u32,
    },
    /// SDK, context, voice pool or machine belongs to a different native sound lifetime.
    ForeignSoundOwner,
    /// Immutable input is missing or differs from the bounded supported resource layout.
    Resource,
    /// Native platform lifecycle forbids repeating failed initialization.
    Lifecycle,
    /// Register has no reaching writer or is outside this bounded device.
    Register {
        /// Source instruction.
        pc: u32,
        /// Actual address.
        address: u32,
    },
    /// Actual logical SPU operation failed.
    Spu(spu::Error),
    /// Actual native clock operation failed.
    Clock(clock::Error),
    /// Native service rejected the operation.
    Service(ServiceError),
    /// Actual kernel execution failed, retaining its full prefix.
    Kernel(Box<kernel::Error<Error>>),
    /// Actual interrupt wrapper failed, retaining its full prefix.
    Interrupt(Box<interrupt::Error<Error>>),
    /// Actual nested DMA interrupt execution failed.
    DmaInterrupt(Box<kernel_dma::Error<Error>>),
    /// Required callback has no installed native body for the currently borrowed owners.
    Callback {
        /// Source call.
        pc: u32,
        /// Actual callback key.
        address: u32,
    },
    /// The original wait cannot receive a VBlank with this native dispatch/mask state.
    BlockedWait,
    /// A nonzero watchdog requires an installed `5A4E8` service, after the counter store.
    Watchdog(u32),
    /// Actual loading-screen service failed after its completed native prefix.
    Loading(Box<crate::ActorError>),
}
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "native sound machine: {self:?}")
    }
}
impl std::error::Error for Error {}

#[derive(hp2_checkpoint::Snapshot)]
struct Registers {
    clock: Clock,
    vsync_timer: Option<vsync::TimerView>,
    spu: LogicalSpu,
    mixer: hp2_psx_spu::Mixer,
    #[snapshot(empty)]
    pcm: Vec<[i16; 2]>,
    sample_pacing: clock::FunctionalSamplePacing,
    // No external native events exist at construction. Writable configuration starts unknown.
    pending: u16,
    mask: Option<u16>,
    dpcr: Option<u32>,
    dicr_control: Option<u32>,
    dma_flags: u8,
    dma4: dma4::Channel,
    dma6: crate::startup_otc_dma::Channel,
    dma2: crate::startup_gpu_dma2::Channel,
    spu_delay: Option<u32>,
    cd: Option<cd::NativeDrive>,
    archive: Option<crate::startup_archive_state::State>,
    pad: Option<crate::startup_sdk_pad::State>,
    physical_io: bool,
    cd_delay: Option<u32>,
    cd_common: Option<u32>,
}
impl Registers {
    fn read_half(&self, pc: u32, address: u32) -> Result<u16, Error> {
        match address {
            I_STAT => Ok(self.pending),
            I_MASK => self.mask.ok_or(Error::Register { pc, address }),
            _ => Err(Error::Register { pc, address }),
        }
    }
    fn write_half(&mut self, pc: u32, address: u32, value: u16) -> Result<Option<u16>, Error> {
        match address {
            I_STAT => {
                let old = self.pending;
                self.pending &= value;
                Ok(Some(old))
            }
            I_MASK => Ok(self.mask.replace(value)),
            _ => Err(Error::Register { pc, address }),
        }
    }
    fn read_word(&self, pc: u32, address: u32) -> Result<u32, Error> {
        match address {
            0x1F801020 => self.cd_delay.ok_or(Error::Register { pc, address }),
            0x1F801018 => self.cd_common.ok_or(Error::Register { pc, address }),
            dma4::MADR | dma4::BCR | dma4::CHCR => {
                self.dma4.read_word(pc, address).map_err(Error::Dma4)
            }
            crate::sound_sdk_dma::SPU_DELAY => {
                self.spu_delay.ok_or(Error::Register { pc, address })
            }
            DPCR => self.dpcr.ok_or(Error::Register { pc, address }),
            DICR => {
                let control = self.dicr_control.ok_or(Error::Register { pc, address })?;
                let flags = u32::from(self.dma_flags) << 24;
                let irq = dma_signal(control, self.dma_flags);
                Ok(control | flags | if irq { 0x80000000 } else { 0 })
            }
            _ => Err(Error::Register { pc, address }),
        }
    }
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<Option<u32>, Error> {
        match address {
            0x1F801020 => Ok(self.cd_delay.replace(value)),
            0x1F801018 => Ok(self.cd_common.replace(value)),
            crate::sound_sdk_dma::SPU_DELAY => Ok(self.spu_delay.replace(value)),
            DPCR => Ok(self.dpcr.replace(value)),
            DICR => {
                let old = self.read_word(pc, address).ok();
                self.dicr_control = Some(value & 0x00FF803F);
                self.dma_flags &= !((value >> 24) as u8) & 0x7F;
                if old.is_none_or(|old| old & 0x80000000 == 0) && dma_signal(value, self.dma_flags)
                {
                    self.pending |= 8;
                }
                Ok(old)
            }
            0x1F801114 => Ok(self.clock.write_timer_mode(value as u16).map(u32::from)),
            _ => Err(Error::Register { pc, address }),
        }
    }
}
fn dma_signal(control: u32, flags: u8) -> bool {
    control & 0x8000 != 0 || (control & 0x800000 != 0 && flags != 0)
}
trait CallbackService {
    fn invoke(
        &mut self,
        pc: u32,
        address: u32,
        kernel: &mut KernelState,
        registers: &mut Registers,
        services: &mut NativeServices,
        events: &RefCell<Vec<Event>>,
    ) -> Result<(), Error>;
}
struct MissingCallbacks;
impl CallbackService for MissingCallbacks {
    fn invoke(
        &mut self,
        pc: u32,
        address: u32,
        _: &mut KernelState,
        _: &mut Registers,
        _: &mut NativeServices,
        _: &RefCell<Vec<Event>>,
    ) -> Result<(), Error> {
        Err(Error::Callback { pc, address })
    }
}
/// Borrow of the actual game loading counter during the VBlank callback.
/// Writes are recorded in the machine journal; no copied counter is committed on return.
pub struct LoadingClock<'a> {
    watchdog: &'a mut u32,
    registers: &'a mut Registers,
    kernel: &'a mut KernelState,
    events: &'a RefCell<Vec<Event>>,
}
impl LoadingClock<'_> {
    /// Applies the clock effects of an actual GP1 command on the machine's same raster owner.
    /// The graphics service must also apply any framebuffer/display effects it models.
    pub fn display_control(&mut self, pc: u32, command: u32) -> Result<(), Error> {
        self.registers.clock.gp1(command).map_err(Error::Clock)?;
        self.events
            .borrow_mut()
            .push(Event::DisplayControl { pc, command });
        Ok(())
    }
    /// Reads only established raster bits of GPUSTAT. Other device bits remain graphics-owned.
    pub fn raster_status(&self, mask: u32) -> Result<u32, Error> {
        self.registers.clock.gpu_status(mask).map_err(Error::Clock)
    }
    /// Current counter at `7DFF8`, including writes by the called loading service.
    pub const fn watchdog(&self) -> u32 {
        *self.watchdog
    }
    /// Completes a reaching source store to `7DFF8` on the shared owner.
    pub fn write_watchdog(&mut self, pc: u32, value: u32) {
        let previous = std::mem::replace(self.watchdog, value);
        self.events.borrow_mut().push(Event::GameStore {
            pc,
            address: 0x7DFF8,
            width: 4,
            previous: Some(previous),
            value,
        });
    }
}

/// Required `5A600 -> 5A4E8` body, borrowing the actual loading counter.
/// The implementation owns or borrows the same font, drawing and loader globals as the caller.
/// Merely installing a service does not establish that its nested GPU/text operations exist.
pub trait LoadingService {
    /// Identity of a retained loading-session payload, when this is such a callback.
    /// Standalone callback components have no session and cannot authorize physical construction.
    fn session_identity(&self) -> Option<&crate::startup_loading_service::SessionIdentity> {
        None
    }
    /// Executes the loading callback. Failure retains counter and service effects before return.
    fn draw(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), Error>;
    /// Executes the registered `60404` DMA2 callback against the same retained graphics owner.
    /// A service without that body fails explicitly instead of acknowledging it as a no-op.
    fn gpu_dma_callback(&mut self, pc: u32, _: &mut LoadingClock<'_>) -> Result<(), Error> {
        Err(Error::Callback {
            pc,
            address: 0x60404,
        })
    }
}

/// Runtime DMA2 service retained after the loading-screen callback has been removed.
/// It must borrow the scene's actual GPU and queue, never an independent device snapshot.
pub trait GraphicsService {
    /// Encodes only a supported native graphics callback graph. External callbacks are rejected.
    fn checkpoint(&self, _: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        Err(hp2_checkpoint::Error::new(
            "unsupported graphics checkpoint callback",
        ))
    }
    /// Executes original `60404` with the interrupt handler's actual clock/register owner.
    fn gpu_dma_callback(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), Error>;
}

#[derive(hp2_checkpoint::Snapshot)]
struct GameClock {
    frame: Option<u32>,
    mode: Option<u8>,
    watchdog: u32,
    memcard: crate::memcard::Card,
    #[snapshot(empty)]
    loading: Option<Box<dyn LoadingService>>,
    graphics: Option<Box<dyn GraphicsService>>,
}
struct KernelCore<'a> {
    services: &'a mut NativeServices,
    registers: &'a mut Registers,
    game: &'a mut GameClock,
    events: &'a RefCell<Vec<Event>>,
    callbacks: &'a mut dyn CallbackService,
}
impl kernel::Backend for KernelCore<'_> {
    type Error = Error;
    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Error> {
        self.registers.read_half(pc, address)
    }
    fn write_half(&mut self, pc: u32, address: u32, value: u16) -> Result<Option<u16>, Error> {
        self.registers.write_half(pc, address, value)
    }
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.registers.read_word(pc, address)
    }
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<Option<u32>, Error> {
        self.registers.write_word(pc, address, value)
    }
    fn critical_enter_679d8(&mut self, _: u32) -> Result<(), Error> {
        self.services.enter_critical();
        Ok(())
    }
    fn critical_exit_67998(&mut self, _: u32) -> Result<(), Error> {
        self.services.exit_critical();
        Ok(())
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        _: u32,
        c: &NativeContinuation,
    ) -> Result<(), Error> {
        self.services.bind_continuation(c).map_err(Error::Service)
    }
    fn cd_remove_67980(&mut self, _: u32) -> Result<(), Error> {
        self.services.cd_remove(|_| {}).map_err(Error::Service)
    }
    fn change_clear_pad_679b8(&mut self, _: u32, value: u32) -> Result<(), Error> {
        self.services.change_clear_pad(value);
        Ok(())
    }
    fn change_clear_rcnt_679c8(&mut self, _: u32, index: u32, value: u32) -> Result<(), Error> {
        self.services
            .change_clear_rcnt(index, value)
            .map_err(Error::Service)
    }
    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), Error> {
        match address {
            0x60404 => {
                let mut clock = LoadingClock {
                    watchdog: &mut self.game.watchdog,
                    registers: self.registers,
                    kernel: state,
                    events: self.events,
                };
                if let Some(service) = self.game.graphics.as_mut() {
                    service.gpu_dma_callback(&mut clock)
                } else {
                    self.game
                        .loading
                        .as_mut()
                        .ok_or(Error::Callback { pc, address })?
                        .gpu_dma_callback(pc, &mut clock)
                }
            }
            0x65354 => self
                .game
                .memcard
                .vblank(|s| {
                    self.events.borrow_mut().push(Event::GameStore {
                        pc: s.pc,
                        address: s.address,
                        width: s.width,
                        previous: None,
                        value: s.value,
                    })
                })
                .map_err(|e| Error::Memcard(Box::new(e))),
            0x67610 => {
                self.game
                    .memcard
                    .deliver_device(|s| {
                        self.events.borrow_mut().push(Event::GameStore {
                            pc: s.pc,
                            address: s.address,
                            width: s.width,
                            previous: None,
                            value: s.value,
                        });
                    })
                    .map_err(|e| Error::Memcard(Box::new(e)))?;
                self.game.memcard.deliver_timeout(|s| {
                    self.events.borrow_mut().push(Event::GameStore {
                        pc: s.pc,
                        address: s.address,
                        width: s.width,
                        previous: None,
                        value: s.value,
                    })
                });
                let events = self.events;
                state
                    .deliver_vblank(self, |e| events.borrow_mut().push(Event::Kernel(e)))
                    .map_err(|e| Error::Kernel(Box::new(e)))?;
                Ok(())
            }
            0x5A5D4 => {
                let old = self.game.frame.ok_or(Error::Register {
                    pc: 0x5A5D8,
                    address: 0x7FBF4,
                })?;
                let watchdog = self.game.watchdog;
                let value = old.wrapping_add(1);
                self.game.frame = Some(value);
                self.events.borrow_mut().push(Event::GameStore {
                    pc: 0x5A5F4,
                    address: 0x7FBF4,
                    width: 4,
                    previous: Some(old),
                    value,
                });
                if watchdog != 0 {
                    let service = self
                        .game
                        .loading
                        .as_mut()
                        .ok_or(Error::Watchdog(watchdog))?;
                    let mut clock = LoadingClock {
                        watchdog: &mut self.game.watchdog,
                        registers: self.registers,
                        kernel: state,
                        events: self.events,
                    };
                    service.draw(&mut clock)?;
                    // 5A60C reloads the actual counter after the call; SLTIU caps its increment.
                    let current = clock.watchdog();
                    if current < 100 {
                        clock.write_watchdog(0x5A624, current.wrapping_add(1));
                    }
                }
                Ok(())
            }
            _ => self.callbacks.invoke(
                pc,
                address,
                state,
                self.registers,
                self.services,
                self.events,
            ),
        }
    }
}
impl interrupt::Backend for KernelCore<'_> {
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Error> {
        self.events.borrow_mut().push(Event::Diagnostic {
            pc,
            format,
            args: args.to_vec(),
        });
        Ok(())
    }
    fn return_from_exception(&mut self, _: u32, c: &NativeContinuation) -> Result<(), Error> {
        if !self
            .services
            .continuation()
            .is_some_and(|bound| bound.same_identity(c))
        {
            return Err(Error::Service(ServiceError::ForeignContinuation));
        }
        Ok(())
    }
}
impl kernel_dma::Backend for KernelCore<'_> {
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Error> {
        interrupt::Backend::diagnostic_60d9c(self, pc, format, args)
    }
}
struct KernelView<'a> {
    core: KernelCore<'a>,
    dma_irq: &'a mut kernel_dma::Isr,
}
impl kernel::Backend for KernelView<'_> {
    type Error = Error;
    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Error> {
        kernel::Backend::read_half(&mut self.core, pc, address)
    }
    fn write_half(&mut self, pc: u32, address: u32, value: u16) -> Result<Option<u16>, Error> {
        kernel::Backend::write_half(&mut self.core, pc, address, value)
    }
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        kernel::Backend::read_word(&mut self.core, pc, address)
    }
    fn write_word(&mut self, pc: u32, address: u32, value: u32) -> Result<Option<u32>, Error> {
        kernel::Backend::write_word(&mut self.core, pc, address, value)
    }
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Error> {
        kernel::Backend::critical_enter_679d8(&mut self.core, pc)
    }
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Error> {
        kernel::Backend::critical_exit_67998(&mut self.core, pc)
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        pc: u32,
        c: &NativeContinuation,
    ) -> Result<(), Error> {
        kernel::Backend::custom_exit_from_exception_675a8(&mut self.core, pc, c)
    }
    fn cd_remove_67980(&mut self, pc: u32) -> Result<(), Error> {
        kernel::Backend::cd_remove_67980(&mut self.core, pc)
    }
    fn change_clear_pad_679b8(&mut self, pc: u32, value: u32) -> Result<(), Error> {
        kernel::Backend::change_clear_pad_679b8(&mut self.core, pc, value)
    }
    fn change_clear_rcnt_679c8(&mut self, pc: u32, index: u32, value: u32) -> Result<(), Error> {
        kernel::Backend::change_clear_rcnt_679c8(&mut self.core, pc, index, value)
    }
    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), Error> {
        if address == 0x67724 {
            let events = self.core.events;
            self.dma_irq
                .run(state, &mut self.core, 32, |e| {
                    events.borrow_mut().push(Event::DmaInterrupt(e))
                })
                .map_err(|e| Error::DmaInterrupt(Box::new(e)))?;
            Ok(())
        } else {
            kernel::Backend::invoke_callback(&mut self.core, pc, address, state)
        }
    }
}
impl interrupt::Backend for KernelView<'_> {
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), Error> {
        interrupt::Backend::diagnostic_60d9c(&mut self.core, pc, format, args)
    }
    fn return_from_exception(&mut self, pc: u32, c: &NativeContinuation) -> Result<(), Error> {
        interrupt::Backend::return_from_exception(&mut self.core, pc, c)
    }
}
/// Native owners used by SDK Platform; hardware and kernel state are never reconstructed on reads.
#[derive(hp2_checkpoint::Snapshot)]
pub struct Machine {
    kernel: KernelState,
    irq: interrupt::Isr,
    dma_irq: kernel_dma::Isr,
    dma_state: crate::sound_sdk_dma::DmaState,
    cd_sdk: crate::sound_sdk_cd::SdkCd,
    context_identity: Option<crate::sound_voice_init::SoundContextIdentity>,
    services: NativeServices,
    registers: Registers,
    game: GameClock,
    events: std::rc::Rc<RefCell<Vec<Event>>>,
    initialized: bool,
    terminal: bool,
}
/// One completed native audio interval; this transport is absent from checkpoints.
#[derive(Default)]
pub struct AudioBatch {
    /// 44.1 kHz stereo frames.
    pub pcm: Vec<[i16; 2]>,
    /// Actual key-on observations on the mixer's timeline.
    pub key_ons: Vec<hp2_psx_spu::KeyOn>,
    /// Cumulative feature observations.
    pub features: hp2_psx_spu::Features,
    /// First sample following this batch.
    pub clock: u64,
}
impl Machine {
    /// Drains audible output without advancing any game or sound state.
    pub fn take_pcm(&mut self) -> Vec<[i16; 2]> {
        std::mem::take(&mut self.registers.pcm)
    }
    /// Drains output and bounded key-on diagnostics from the same native owner.
    pub fn take_audio(&mut self) -> AudioBatch {
        AudioBatch {
            pcm: self.take_pcm(),
            key_ons: self.registers.mixer.take_key_ons(),
            features: self.registers.mixer.features().clone(),
            clock: self.registers.mixer.sample_clock(),
        }
    }

    pub(crate) fn detach_retired_context(
        &mut self,
        old: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Error> {
        self.check_retired_context(old)?;
        self.context_identity = None;
        Ok(())
    }
    pub(crate) fn check_retired_context(
        &self,
        context: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        if !context.is_retired()
            || !self
                .context_identity
                .as_ref()
                .is_some_and(|id| id.same_owner(context.identity()))
        {
            return Err(Error::ForeignSoundOwner);
        }
        Ok(())
    }
    /// Borrows this machine's actual graphics registers between callbacks. The supplied SDK timer
    /// must be the same owner used by ordinary VSync; merely borrowing it advances no time.
    /// A failed graphics operation is terminal and preserves its completed device/IRQ prefix.
    pub fn with_graphics_clock<T>(
        &mut self,
        timer: &vsync::State,
        operation: impl FnOnce(&mut LoadingClock<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        vsync::Backend::bind_timer_view(self, timer.timer_view())?;
        let result = operation(&mut LoadingClock {
            watchdog: &mut self.game.watchdog,
            registers: &mut self.registers,
            kernel: &mut self.kernel,
            events: &self.events,
        });
        self.terminal |= result.is_err();
        result
    }
    /// Takes an actual configured native clock. No register snapshots or read-result tables enter.
    pub fn from_us_gam(source: &[u8], clock: Clock) -> Result<Self, Error> {
        let raw = source
            .get(0x7DFF8 - 0xF800..0x7DFFC - 0xF800)
            .and_then(|v| v.try_into().ok())
            .ok_or(Error::Resource)?;
        Ok(Self {
            kernel: KernelState::from_us_gam(source).map_err(|_| Error::Resource)?,
            irq: interrupt::Isr::from_us_gam(source).map_err(|_| Error::Resource)?,
            dma_irq: kernel_dma::Isr::from_us_gam(source).map_err(|_| Error::Resource)?,
            dma_state: crate::sound_sdk_dma::DmaState::from_us_gam(source)
                .map_err(|_| Error::Resource)?,
            cd_sdk: crate::sound_sdk_cd::SdkCd::from_us_gam(source).map_err(|_| Error::Resource)?,
            context_identity: None,
            services: NativeServices::new().map_err(Error::Service)?,
            registers: Registers {
                clock,
                vsync_timer: None,
                spu: LogicalSpu::unknown(),
                mixer: hp2_psx_spu::Mixer::default(),
                pcm: Vec::new(),
                sample_pacing: clock::FunctionalSamplePacing::default(),
                pending: 0,
                mask: None,
                dpcr: None,
                dicr_control: None,
                dma_flags: 0,
                dma4: dma4::Channel::new(),
                dma6: crate::startup_otc_dma::Channel::new(),
                dma2: crate::startup_gpu_dma2::Channel::new(),
                spu_delay: None,
                cd: None,
                archive: None,
                pad: None,
                physical_io: false,
                cd_delay: None,
                cd_common: None,
            },
            game: GameClock {
                frame: None,
                mode: None,
                watchdog: u32::from_le_bytes(raw),
                memcard: crate::memcard::Card::default(),
                loading: None,
                graphics: None,
            },
            events: std::rc::Rc::new(RefCell::new(Vec::new())),
            initialized: false,
            terminal: false,
        })
    }
    /// Configures the native SPU bus, then executes the original kernel reset and VBlank registration.
    /// This does not claim all of `10590`, BIOS, menu time, graphics initialization or earlier sound epochs.
    pub fn initialize(&mut self) -> Result<(), Error> {
        if self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = (|| {
            // SCPH-101 reset writer BFC00184/188/18C establishes this full bus configuration.
            // This is a native configuration operation, not execution of a BIOS instruction.
            let previous = self.registers.spu_delay.replace(0x200931E1);
            self.events.borrow_mut().push(Event::BusConfiguration {
                source_anchor: 0xBFC0018C,
                address: crate::sound_sdk_dma::SPU_DELAY,
                previous,
                value: 0x200931E1,
            });
            let mut callbacks = MissingCallbacks;
            let mut view = KernelView {
                dma_irq: &mut self.dma_irq,
                core: KernelCore {
                    services: &mut self.services,
                    registers: &mut self.registers,
                    game: &mut self.game,
                    events: &self.events,
                    callbacks: &mut callbacks,
                },
            };
            self.kernel
                .reset_5dd2c(&mut view, |e| {
                    self.events.borrow_mut().push(Event::Kernel(e))
                })
                .map_err(|e| Error::Kernel(Box::new(e)))?;
            let previous = self.game.mode.map(u32::from);
            self.game.mode = Some(0);
            self.events.borrow_mut().push(Event::GameStore {
                pc: 0x5A648,
                address: 0x7E554,
                width: 1,
                previous,
                value: 0,
            });
            let previous = self.game.frame.replace(0);
            self.events.borrow_mut().push(Event::GameStore {
                pc: 0x5A650,
                address: 0x7FBF4,
                width: 4,
                previous,
                value: 0,
            });
            if self.kernel.word(0x74A04).map_err(|_| Error::Resource)? != 0x6767C {
                return Err(Error::Resource);
            }
            // 5A654 -> 5DDBC loads a0=4 in the 5DDD8 indirect-call delay slot.
            self.kernel
                .register_6767c(4, 0x5A5D4, |e| {
                    self.events.borrow_mut().push(Event::Kernel(e))
                })
                .map_err(|_| Error::Resource)?;
            Ok(())
        })();
        self.initialized = result.is_ok();
        self.terminal = result.is_err();
        result
    }
    /// Runs the pre-level16F38 memory-card driver startup on the VBlank owner.
    pub fn start_memcard(&mut self) -> Result<(), Error> {
        self.game
            .memcard
            .start(|_| {})
            .map_err(|e| Error::Memcard(Box::new(e)))?;
        self.kernel
            .register_6767c(7, 0x65354, |e| {
                self.events.borrow_mut().push(Event::Kernel(e))
            })
            .map_err(|_| Error::Resource)?;
        Ok(())
    }
    /// Borrows the actual card owner; polling never advances the clock.
    pub fn memcard_mut(&mut self) -> &mut crate::memcard::Card {
        &mut self.game.memcard
    }
    /// Borrows the actual card owner for source reads.
    pub fn memcard(&self) -> &crate::memcard::Card {
        &self.game.memcard
    }
    /// Actual logical device, including bytes written by native reset/PIO.
    pub const fn spu(&self) -> &LogicalSpu {
        &self.registers.spu
    }
    /// Actual software counter and callback owner.
    pub const fn kernel(&self) -> &KernelState {
        &self.kernel
    }
    /// Actual native services, for diagnostics without mutable owner replacement.
    pub const fn services(&self) -> &NativeServices {
        &self.services
    }
    /// Actual configured clock and generated physical-event count.
    pub const fn clock(&self) -> &Clock {
        &self.registers.clock
    }
    /// Game frame counter established by `5A638`, reset by reaching source stores, and incremented by actual `5A5D4` callbacks.
    pub const fn game_counter(&self) -> Option<u32> {
        self.game.frame
    }
    /// Completes a reaching source store to the software game counter, without advancing time.
    pub fn write_game_counter(&mut self, pc: u32, value: u32) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let previous = self.game.frame.replace(value);
        self.events.borrow_mut().push(Event::GameStore {
            pc,
            address: 0x7FBF4,
            width: 4,
            previous,
            value,
        });
        Ok(())
    }
    /// Actual loading callback counter, not a timer estimate or recorded reference value.
    pub const fn loading_watchdog(&self) -> u32 {
        self.game.watchdog
    }
    /// Completes one loader source store to the actual counter. No VBlank is synthesized.
    pub fn write_loading_watchdog(&mut self, pc: u32, value: u32) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        LoadingClock {
            watchdog: &mut self.game.watchdog,
            registers: &mut self.registers,
            kernel: &mut self.kernel,
            events: &self.events,
        }
        .write_watchdog(pc, value);
        Ok(())
    }
    /// Installs the owned loading service before its callback becomes eligible.
    /// Replacement of an existing service or installation in a terminal machine is rejected.
    pub fn install_loading_service(
        &mut self,
        service: Box<dyn LoadingService>,
    ) -> Result<(), Error> {
        if self.terminal || self.game.loading.is_some() || self.game.graphics.is_some() {
            return Err(Error::Lifecycle);
        }
        self.game.loading = Some(service);
        Ok(())
    }
    pub(crate) fn detach_retired_graphics(
        &mut self,
        old: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Error> {
        self.check_retired_context(old)?;
        if self.game.watchdog != 0 || self.game.loading.is_some() || self.game.graphics.is_none() {
            return Err(Error::Lifecycle);
        }
        self.game.graphics = None;
        Ok(())
    }
    pub(crate) fn check_graphics_service_install(&self) -> Result<(), Error> {
        if self.terminal
            || !self.initialized
            || self.game.loading.is_some()
            || self.game.graphics.is_some()
            || self.game.watchdog != 0
        {
            Err(Error::Lifecycle)
        } else {
            Ok(())
        }
    }
    pub(crate) fn install_graphics_service(
        &mut self,
        service: Box<dyn GraphicsService>,
    ) -> Result<(), Error> {
        self.check_graphics_service_install()?;
        self.game.graphics = Some(service);
        Ok(())
    }
    pub(crate) fn check_loading_session(
        &self,
        identity: &crate::startup_loading_service::SessionIdentity,
    ) -> Result<(), Error> {
        if self.terminal {
            return Err(Error::Lifecycle);
        }
        match self
            .game
            .loading
            .as_ref()
            .and_then(|service| service.session_identity())
        {
            Some(actual) if actual.same(identity) => Ok(()),
            _ => Err(Error::ForeignSoundOwner),
        }
    }
    /// Moves the loading service out after a reaching writer disabled its callback.
    /// This preserves its font/cache for the subsequent scene owner rather than recreating it.
    pub fn take_loading_service(&mut self) -> Result<Option<Box<dyn LoadingService>>, Error> {
        if self.terminal || self.game.watchdog != 0 {
            return Err(Error::Lifecycle);
        }
        Ok(self.game.loading.take())
    }
    /// Drains diagnostics without changing the simulation or device state.
    pub fn take_events(&mut self) -> Vec<Event> {
        self.events.borrow_mut().drain(..).collect()
    }

    /// Drops observations only; clock/device/IRQ/controller and callback state do not progress.
    pub(crate) fn discard_diagnostics(&mut self) {
        self.events.borrow_mut().clear();
        if let Some(cd) = self.registers.cd.as_mut() {
            let _ = cd.take_events();
        }
        if let Some(archive) = self.registers.archive.as_mut() {
            archive.discard_events();
        }
    }
    /// Copies completed diagnostics without draining them or progressing any device.
    pub fn event_snapshot(&self) -> Vec<Event> {
        self.events.borrow().clone()
    }
    fn advance_vblank(&mut self) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        // A timed device can raise game callbacks between samples. That path requires the
        // retained context/SDK/storage owners, supplied by the live I/O facade below.
        if self.registers.spu.current_epoch().is_some() {
            return Err(Error::Lifecycle);
        }
        if !self.services.dispatch_enabled() || self.registers.mask.is_none_or(|mask| mask & 1 == 0)
        {
            return Err(Error::BlockedWait);
        }
        let graphics = loading_gpu_dma::GraphicsInterval::capture(&self.registers);
        let edge = self
            .registers
            .clock
            .advance_to_vblank()
            .map_err(Error::Clock)?;
        self.registers
            .mixer
            .render(735, &self.registers.spu, &mut self.registers.pcm);
        self.events.borrow_mut().push(Event::VBlank {
            ordinal: edge.ordinal(),
            lines: edge.lines(),
        });
        let lines = edge.lines();
        self.registers.clock.consume(edge).map_err(Error::Clock)?;
        self.registers.pending |= 1;
        loading_gpu_dma::advance_raster_graphics(
            &mut self.registers,
            &self.events,
            graphics,
            lines,
        )?;
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: &mut self.dma_irq,
            core: KernelCore {
                services: &mut self.services,
                registers: &mut self.registers,
                game: &mut self.game,
                events: &self.events,
                callbacks: &mut callbacks,
            },
        };
        self.irq
            .run(&mut self.kernel, &mut view, 32, |e| {
                self.events.borrow_mut().push(Event::Interrupt(e))
            })
            .map_err(|e| Error::Interrupt(Box::new(e)))?;
        pad::vblank(&mut self.registers, &self.events)?;
        Ok(())
    }
}
impl Device for Machine {
    type Error = Error;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Error> {
        let value = self
            .registers
            .spu
            .read_half(pc, offset)
            .map_err(Error::Spu)?;
        self.events.borrow_mut().push(Event::SpuRead {
            pc,
            offset,
            mask: u16::MAX,
            value,
        });
        Ok(value)
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Error> {
        let value = self
            .registers
            .spu
            .read_half_masked(pc, offset, mask)
            .map_err(Error::Spu)?;
        self.events.borrow_mut().push(Event::SpuRead {
            pc,
            offset,
            mask,
            value,
        });
        Ok(value)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Error> {
        self.registers
            .spu
            .write_half(pc, offset, value)
            .map_err(Error::Spu)?;
        self.registers
            .mixer
            .write(offset, value, &self.registers.spu);
        self.events
            .borrow_mut()
            .push(Event::SpuWrite { pc, offset, value });
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Error> {
        self.events.borrow_mut().push(Event::Diagnostic {
            pc,
            format,
            args: vec![argument],
        });
        Ok(())
    }
}
impl BusyDevice for Machine {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), Error> {
        self.registers.spu.busy_6eac4(pc).map_err(Error::Spu)?;
        self.events.borrow_mut().push(Event::SpuBusy { pc });
        Ok(())
    }
}
impl ResetDevice for Machine {
    fn read_dma_control(&mut self, pc: u32) -> Result<u32, Error> {
        self.registers.read_word(pc, DPCR)
    }
    fn write_dma_control(&mut self, pc: u32, value: u32) -> Result<(), Error> {
        self.registers.write_word(pc, DPCR, value).map(|_| ())
    }
    fn call_5dd2c(&mut self, _: u32, _: u32) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: &mut self.dma_irq,
            core: KernelCore {
                services: &mut self.services,
                registers: &mut self.registers,
                game: &mut self.game,
                events: &self.events,
                callbacks: &mut callbacks,
            },
        };
        self.kernel
            .reset_5dd2c(&mut view, |e| {
                self.events.borrow_mut().push(Event::Kernel(e))
            })
            .map_err(|e| Error::Kernel(Box::new(e)))?;
        Ok(())
    }
    fn critical_enter_679d8(&mut self, _: u32) -> Result<(), Error> {
        self.services.enter_critical();
        Ok(())
    }
    fn callback_install_6f51c(&mut self, _: u32, handler: u32) -> Result<(), Error> {
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: &mut self.dma_irq,
            core: KernelCore {
                services: &mut self.services,
                registers: &mut self.registers,
                game: &mut self.game,
                events: &self.events,
                callbacks: &mut callbacks,
            },
        };
        self.kernel
            .register_5dd8c(4, handler, &mut view, |e| {
                self.events.borrow_mut().push(Event::Kernel(e))
            })
            .map_err(|e| Error::Kernel(Box::new(e)))?;
        Ok(())
    }
    fn open_event_6f914(
        &mut self,
        _: u32,
        class: u32,
        spec: u32,
        mode: u32,
        callback: u32,
    ) -> Result<u32, Error> {
        self.services
            .open_event_6f914(class, spec, mode, callback)
            .map(|id| id.as_ref().map_or(u32::MAX, EventId::word))
            .map_err(Error::Service)
    }
    fn enable_event_6f924(&mut self, _: u32, handle: u32) -> Result<(), Error> {
        self.services
            .enable_event_6f924(handle)
            .map_err(Error::Service)
    }
    fn critical_exit_67998(&mut self, _: u32) -> Result<(), Error> {
        self.services.exit_critical();
        Ok(())
    }
}
impl crate::sound_sdk_quit::Device for Machine {
    type Error = Error;
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Error> {
        ResetDevice::critical_enter_679d8(self, pc)
    }
    fn callback_install_6f51c(&mut self, pc: u32, callback: u32) -> Result<(), Error> {
        ResetDevice::callback_install_6f51c(self, pc, callback)
    }
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Error> {
        ResetDevice::critical_exit_67998(self, pc)
    }
    fn disable_event_6f54c(&mut self, _: u32, handle: u32) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        self.services
            .disable_event_6f54c(handle)
            .map_err(Error::Service)
    }
    fn close_event_6f55c(&mut self, _: u32, handle: u32) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        self.services
            .close_event_6f55c(handle)
            .map_err(Error::Service)
    }
}
impl vsync::Backend for Machine {
    type Error = Error;
    fn bind_timer_view(&mut self, view: vsync::TimerView) -> Result<(), Error> {
        if let Some(existing) = &self.registers.vsync_timer {
            if !existing.same_owner(&view) {
                return Err(Error::ForeignSoundOwner);
            }
        } else {
            self.registers.vsync_timer = Some(view);
        }
        Ok(())
    }
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Error> {
        self.read_word_masked(pc, address, u32::MAX)
    }
    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, Error> {
        let value = match address {
            vsync::COUNTER => self
                .kernel
                .word(address)
                .map_err(|_| Error::Register { pc, address })?,
            0x1F801814 => self
                .registers
                .clock
                .gpu_status(mask)
                .map_err(Error::Clock)?,
            0x1F801110 => self.registers.clock.timer().map_err(Error::Clock)?,
            _ => return Err(Error::Register { pc, address }),
        };
        Ok(value & mask)
    }
    fn wait_progress(&mut self, point: vsync::WaitPoint) -> Result<(), Error> {
        match point {
            vsync::WaitPoint::Counter { .. } => {
                let result = self.advance_vblank();
                self.terminal |= result.is_err();
                result
            }
            _ => Err(Error::BlockedWait),
        }
    }
    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), Error> {
        self.events.borrow_mut().push(Event::Diagnostic {
            pc,
            format,
            args: Vec::new(),
        });
        Ok(())
    }
    fn change_clear_pad_679b8(&mut self, _: u32, value: u32) -> Result<(), Error> {
        self.services.change_clear_pad(value);
        Ok(())
    }
    fn change_clear_rcnt_679c8(&mut self, _: u32, index: u32, value: u32) -> Result<(), Error> {
        self.services
            .change_clear_rcnt(index, value)
            .map_err(Error::Service)
    }
}
impl crate::sound_sdk_platform::Backend for Machine {
    fn construction_vsync(
        &mut self,
        timer: &mut vsync::State,
        context: &mut crate::sound_context_init::ContextInitState,
        value: u32,
        limits: vsync::Limits,
    ) -> Option<Result<u32, Error>> {
        self.registers.spu.current_epoch()?;
        Some(self.constructing_vsync(timer, context, value, limits))
    }

    fn bind_context(
        &mut self,
        context: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Error> {
        if !self.initialized || self.terminal || self.context_identity.is_some() {
            return Err(Error::ForeignSoundOwner);
        }
        self.context_identity = Some(context.identity().clone());
        Ok(())
    }
}

impl crate::sound_sdk_control::IrqInstaller for Machine {
    type Error = Error;
    fn install(
        &mut self,
        callback: u32,
        _sdk: &mut crate::sound_sdk_transfer::SdkTransfer,
        _observe: &mut dyn FnMut(crate::sound_sdk_transfer::Store),
    ) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let mut callbacks = MissingCallbacks;
        let mut view = KernelView {
            dma_irq: &mut self.dma_irq,
            core: KernelCore {
                services: &mut self.services,
                registers: &mut self.registers,
                game: &mut self.game,
                events: &self.events,
                callbacks: &mut callbacks,
            },
        };
        // 6F234 preserves the callback in a1; 6F23C sets a0=9 in the JAL delay slot.
        let result = self.kernel.register_5dd5c(9, callback, &mut view, |e| {
            self.events.borrow_mut().push(Event::Kernel(e))
        });
        self.terminal = result.is_err();
        result.map(|_| ()).map_err(|e| Error::Kernel(Box::new(e)))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn discard_diagnostics_releases_archive_history_preserving_live_bytes_and_index() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let source = hp2_test_data::us_gam().unwrap();
        let mut machine = Machine::from_us_gam(&source, Clock::native_epoch()).unwrap();
        let mut archive = crate::startup_archive_state::State::from_us_gam(&source).unwrap();
        let mut index = 1u32.to_le_bytes().to_vec();
        index.extend(0u8..20);
        archive
            .install_index_boundary(&index, 0x180000, 16)
            .unwrap();
        let base = archive.pointers()[0];
        archive.write_dma(base, &[1, 2, 3, 4]).unwrap();
        archive.write(0x10E70, 0x7DD60, 4, 2044).unwrap();
        let buffer = archive.buffer(0).unwrap().to_vec();
        assert!(!archive.events().is_empty());
        machine.registers.archive = Some(archive);
        machine.discard_diagnostics();
        let archive = machine.registers.archive.as_ref().unwrap();
        assert!(archive.events().is_empty());
        assert_eq!(archive.buffer(0).unwrap(), buffer);
        assert_eq!(archive.read(0, 0x7DD60, 4).unwrap(), 2044);
        assert_eq!(archive.read(0, 0x7DD80, 4).unwrap(), 0x180000);
        assert_eq!(archive.read(0, 0x180000, 4).unwrap(), 0x03020100);
    }
}
