//! Reached GPU SDK calls composed with one GP0/VRAM owner and the machine's actual DMA/IRQ state.
//! Guest scalar/packet memory remains borrowed from the caller; no RAM or register snapshots are
//! installed here. This is the graphics device layer, not the full scene-loading orchestrator.
mod backend;
mod frame;
pub use backend::{Clock, Memory};
mod image;
pub(crate) mod runtime;
pub use image::ImageSource;

use crate::{
    ActorError, effect_nodes::Store, engine_globals::Globals, sound_native_machine::LoadingClock,
    sound_sdk_vsync as vsync, startup_gpu_control as control, startup_gpu_dma2 as dma2,
    startup_gpu_queue as queue, startup_gpu_reset as reset, startup_gpu_service as service,
    startup_gpu_transfer as transfer, startup_otc_dma as otc, startup_ui_primitives as primitives,
};
use hp2_psx_gpu_subset::{Device, RASTER_STATUS_MASK};

/// Actual original entry selected by the loading/scene caller.
#[derive(Debug, Clone, Copy)]
pub enum Operation {
    /// Complete source ResetGraph `5E374`, requiring an established entry GPU and kernel profile.
    Reset(u32),
    /// Source `5E4E8` diagnostic-level setter.
    DiagnosticLevel(u32),
    /// Source `60DFC` draw-environment initializer, including its caller stack height.
    InitDrawEnv([u32; 5]),
    /// Source `62BCC` display-environment initializer, including its caller stack height.
    InitDisplayEnv([u32; 5]),
    /// Source `5EB78` uploads the selected draw environment through the actual queue.
    DrawEnv(u32),
    /// Source `5F164` builds the two-word drawing-area packet from its rectangle.
    AreaPacket {
        /// Actual packet address.
        packet: u32,
        /// Actual rectangle address.
        rectangle: u32,
    },
    /// Source `5F1E4` builds the drawing-offset packet.
    OffsetPacket {
        /// Actual packet address.
        packet: u32,
        /// Actual coordinate-pair address.
        coordinates: u32,
    },
    /// Source `60664`, including its real device reset and data-port version probe.
    LowReset(u32),
    /// Source `5E544` display enable/disable helper.
    DisplayMask(u32),
    /// Source `5EA00` and its actual OTC transfer.
    ClearOt {
        /// Ordering-table address.
        ot: u32,
        /// Word count.
        length: u32,
    },
    /// Source `5EC38` on the caller's actual display environment.
    DisplayEnv(u32),
    /// Source `5EB08`, queue submission and DMA2 receiver.
    DrawOt(u32),
    /// Source DrawPrim `5EAAC`: synchronize the queue and submit the packet's GP0 words.
    DrawPrimitive(u32),
    /// Source `5E5DC` and `607A0` queue/device synchronization.
    DrawSync(u32),
    /// Source `60404`, also used by the registered DMA2 callback.
    QueueService,
    /// Source image callback `5FBA0` on a caller-owned rectangle and pixel span.
    UploadImage {
        /// Actual rectangle address, modified by the source clamps.
        rectangle: u32,
        /// Actual first image word.
        pixels: u32,
    },
    /// Original `5E888` wrapper with a real memory rectangle or a typed native stack value.
    LoadImage {
        /// Actual rectangle owner.
        rectangle: crate::startup_gpu_upload::Rectangle,
        /// Actual first image word.
        pixels: u32,
    },
    /// Original `5E760` or `5E7F0`, with a real or caller-local rectangle.
    ClearImage {
        /// Actual rectangle owner, clamped only inside the selected callback.
        rectangle: crate::startup_gpu_upload::Rectangle,
        /// Original red, green and blue arguments.
        color: [u32; 3],
        /// Selects `5E7F0`, which sets the packed color's bit31 before queueing.
        high_bit: bool,
    },
    /// Source `5A070` with register and stack arguments in their actual order.
    LoadingBar([u32; 8]),
    /// Original MoveImage `5E948` with a real or caller-local source rectangle.
    MoveImage {
        /// Actual source rectangle owner.
        rectangle: crate::startup_gpu_upload::Rectangle,
        /// Destination X argument.
        x: u32,
        /// Destination Y argument.
        y: u32,
    },
}
/// Completed source effects owned specifically by this graphics adapter.
#[derive(Debug, Clone, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Scalar or packet store on the caller's actual memory.
    Store(Store),
    /// A completed byte copy whose source value remains unknown; no zero store is asserted.
    UnknownByteCopy {
        /// Actual source load PC.
        read_pc: u32,
        /// Actual store PC.
        pc: u32,
        /// Source scalar byte.
        source: u32,
        /// Destination byte, whose former validity is replaced.
        destination: u32,
    },
    /// Native diagnostic output. This retained text is the console backend; there is no BIOS I/O.
    Console {
        /// Source caller of the formatting helper.
        pc: u32,
        /// Exact formatted bytes for the bounded supported diagnostic.
        text: String,
    },
    /// Completed PIO image store, preserving each halfword's validity.
    ImagePort {
        /// Actual source store PC.
        pc: u32,
        /// Two image halfwords.
        pixels: [Option<u16>; 2],
    },
    /// Completed store to a caller-local rectangle, which has no guest address.
    LocalRectangleStore {
        /// Original source PC.
        pc: u32,
        /// Byte offset in the eight-byte rectangle.
        offset: u32,
        /// Stored halfword.
        value: u16,
    },
    /// Completed GP0/GP1 device store. DMA payloads have the machine's DMA2 journal instead.
    Port {
        /// Source store PC.
        pc: u32,
        /// GPU data/control port address.
        address: u32,
        /// Actual written word.
        value: u32,
    },
    /// A completed alternate-loading present, read from the actual shown VRAM buffer.
    /// Consecutive identical pictures share one payload and retain their source present count.
    LoadingPicture {
        /// Exact 512x240 RGB5 display words.
        pixels: Vec<u16>,
        /// Number of consecutive completed presents with these pixels.
        presents: u32,
    },
}
/// Move-only GPU state; queue/scalar memory and hardware IRQs are supplied by their live owners.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct GraphicsDevice {
    gpu: Device,
    limits: vsync::Limits,
    events: Vec<Event>,
    terminal: bool,
    queue_memory: Option<Globals>,
}
fn failure(error: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native graphics: {error}"))
}
impl GraphicsDevice {
    /// Drop completed diagnostics without changing VRAM, queue, IRQ or display state.
    /// Undelivered loading presents remain until [`Self::take_loading_pictures`] moves them.
    pub fn discard_diagnostics(&mut self) {
        self.events
            .retain(|event| matches!(event, Event::LoadingPicture { .. }));
    }

    pub(crate) fn record_frame_store(&mut self, store: Store) {
        self.events.push(Event::Store(store));
    }
    /// Takes the actual GPU owner. No reset or resource writes happen implicitly.
    pub fn new(gpu: Device, limits: vsync::Limits) -> Self {
        Self {
            gpu,
            limits,
            events: Vec::new(),
            terminal: false,
            queue_memory: None,
        }
    }
    /// Actual retained GPU, including any command prefix before failure.
    pub const fn gpu(&self) -> &Device {
        &self.gpu
    }
    /// Imports one CPU-rasterized simulation picture into its original draw buffer (ADR0040).
    /// This boundary changes VRAM only; it executes no guest command or machine-clock step.
    pub fn import_transition_frame(
        &mut self,
        rectangle: hp2_psx_gpu_subset::Rect,
        pixels: &[u16],
    ) -> Result<(), ActorError> {
        if self.terminal
            || rectangle.w != 512
            || rectangle.h != 240
            || pixels.len() != rectangle.len()
        {
            return Err(failure("invalid transition picture"));
        }
        self.gpu
            .load_image(
                rectangle,
                &pixels.iter().copied().map(Some).collect::<Vec<_>>(),
            )
            .map_err(failure)
    }
    /// Completes a caller-local LoadImage payload without inventing a guest stack pointer.
    /// Unknown source halfwords remain unknown in VRAM, as with guest-addressed image transfers.
    pub fn load_local_image(
        &mut self,
        rectangle: hp2_psx_gpu_subset::Rect,
        pixels: &[Option<u16>],
    ) -> Result<(), ActorError> {
        self.gpu.load_image(rectangle, pixels).map_err(failure)
    }
    /// Completed VRAM-to-CPU rectangle transfer for StoreImage, retaining unknown halfwords.
    /// The caller owns synchronization, its destination allocation, and SDK call ordering.
    pub fn store_image(
        &self,
        rectangle: hp2_psx_gpu_subset::Rect,
    ) -> Result<Vec<Option<u16>>, ActorError> {
        let vram = self
            .gpu
            .stream()
            .ok_or_else(|| failure("StoreImage receiver missing"))?
            .gpu()
            .vram();
        let mut pixels = Vec::with_capacity(rectangle.len());
        for y in u32::from(rectangle.y)..u32::from(rectangle.y) + u32::from(rectangle.h) {
            for x in u32::from(rectangle.x)..u32::from(rectangle.x) + u32::from(rectangle.w) {
                let provenance = vram
                    .provenance(x, y)
                    .ok_or_else(|| failure("StoreImage rectangle bounds"))?;
                pixels.push(if provenance == hp2_psx_gpu_subset::Provenance::Unwritten {
                    None
                } else {
                    vram.word(x, y)
                });
            }
        }
        Ok(pixels)
    }
    pub(super) fn record_loading_picture(&mut self, globals: &Globals) -> Result<(), ActorError> {
        let rect = hp2_psx_gpu_subset::Rect {
            x: globals.read(0x5F130, 0x74AEC, 2)? as u16,
            y: globals.read(0x5F130, 0x74AEE, 2)? as u16,
            w: 512,
            h: 240,
        };
        let pixels = self
            .store_image(rect)?
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| failure("alternate loading display has unknown pixels"))?;
        if let Some(Event::LoadingPicture {
            pixels: previous,
            presents,
        }) = self
            .events
            .iter_mut()
            .rev()
            .find(|e| matches!(e, Event::LoadingPicture { .. }))
            && *previous == pixels
        {
            *presents = presents
                .checked_add(1)
                .ok_or_else(|| failure("loading present count overflow"))?;
        } else {
            self.events.push(Event::LoadingPicture {
                pixels,
                presents: 1,
            });
        }
        Ok(())
    }
    /// Removes completed loading readbacks for host presentation without changing the GPU.
    pub fn take_loading_pictures(&mut self) -> Vec<(Vec<u16>, u32)> {
        let mut pictures = Vec::new();
        for event in std::mem::take(&mut self.events) {
            match event {
                Event::LoadingPicture { pixels, presents } => pictures.push((pixels, presents)),
                event => self.events.push(event),
            }
        }
        pictures
    }
    /// Completed source effects in execution order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    /// Executes one original entry; `None` denotes a source return discarded by the caller.
    /// Any error is terminal and leaves all earlier device, packet and interrupt effects intact.
    pub fn execute(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
        op: Operation,
    ) -> Result<Option<u32>, ActorError> {
        self.execute_payload(globals, clock, op, None)
    }

    /// Executes one source call with a borrowed view of the actual image allocation.
    /// No extra synchronization is inserted. If an upload is queued, its owner must retain the
    /// allocation and supply it again to every later call that can consume that queue record.
    pub fn execute_with_image(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
        op: Operation,
        image: ImageSource<'_>,
    ) -> Result<Option<u32>, ActorError> {
        self.execute_payload(globals, clock, op, Some(image))
    }

    /// Executes the same SDK kernels with an executable-specific scalar owner and clock.
    /// SDK address relocation belongs to that owner; no US.GAM bytes are imported.
    pub fn execute_source<C: Clock>(
        &mut self,
        memory: &mut dyn Memory,
        clock: &mut C,
        op: Operation,
    ) -> Result<Option<u32>, ActorError> {
        self.execute_payload(memory, clock, op, None)
    }

    fn execute_payload<C: Clock>(
        &mut self,
        globals: &mut dyn Memory,
        clock: &mut C,
        op: Operation,
        image: Option<ImageSource<'_>>,
    ) -> Result<Option<u32>, ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let mut adapter = Adapter {
            graphics: self,
            globals,
            clock,
            image,
        };
        let result = match op {
            Operation::Reset(mode) => reset::execute_gpu_reset_5e374(&mut adapter, mode).map(Some),
            Operation::DiagnosticLevel(mode) => {
                reset::execute_gpu_diagnostic_status_5e4e8(&mut adapter, mode).map(Some)
            }
            Operation::InitDrawEnv(args) => {
                crate::startup_gpu_environment::execute_60dfc(&mut adapter, args).map(Some)
            }
            Operation::InitDisplayEnv(args) => {
                crate::startup_gpu_environment::execute_62bcc(&mut adapter, args).map(Some)
            }
            Operation::DrawEnv(record) => {
                crate::startup_gpu_draw_environment::execute_5eb78(&mut adapter, record).map(Some)
            }
            Operation::AreaPacket { packet, rectangle } => {
                crate::startup_gpu_environment::execute_5f164(&mut adapter, packet, rectangle)
                    .map(Some)
            }
            Operation::OffsetPacket {
                packet,
                coordinates,
            } => crate::startup_gpu_environment::execute_5f1e4(&mut adapter, packet, coordinates)
                .map(Some),
            Operation::LowReset(mode) => {
                reset::execute_gpu_low_level_reset_60664(&mut adapter, mode).map(Some)
            }
            Operation::DisplayMask(mode) => {
                reset::execute_gpu_status_5e544(&mut adapter, mode).map(Some)
            }
            Operation::ClearOt { ot, length } => {
                control::execute_clear_ot_5ea00(&mut adapter, ot, length).map(|()| None)
            }
            Operation::DisplayEnv(env) => {
                control::execute_display_env_5ec38(&mut adapter, env).map(|()| None)
            }
            Operation::DrawOt(ot) => {
                transfer::execute_draw_ot_5eb08(&mut adapter, ot).map(|()| None)
            }
            Operation::DrawPrimitive(packet) => adapter.draw_primitive(packet).map(Some),
            Operation::DrawSync(mode) => {
                service::execute_gpu_sync_5e5dc(&mut adapter, mode).map(Some)
            }
            Operation::QueueService => service::execute_gpu_service_60404(&mut adapter).map(Some),
            Operation::UploadImage { rectangle, pixels } => {
                crate::startup_gpu_upload::execute_5fba0(&mut adapter, rectangle, pixels).map(Some)
            }
            Operation::LoadImage { rectangle, pixels } => {
                crate::startup_gpu_upload::execute_load_image_5e888(&mut adapter, rectangle, pixels)
                    .map(Some)
            }
            Operation::ClearImage {
                rectangle,
                color: [r, g, b],
                high_bit,
            } => if high_bit {
                crate::startup_gpu_fill::execute_clear_image_5e7f0(&mut adapter, rectangle, r, g, b)
            } else {
                crate::startup_gpu_fill::execute_clear_image_5e760(&mut adapter, rectangle, r, g, b)
            }
            .map(Some),
            Operation::LoadingBar(args) => primitives::execute_5a070(&mut adapter, args).map(Some),
            Operation::MoveImage { rectangle, x, y } => {
                crate::startup_gpu_upload::execute_move_image_5e948(&mut adapter, rectangle, x, y)
                    .map(Some)
            }
        };
        self.terminal |= result.is_err();
        result
    }
}
struct Adapter<'a, C: Clock> {
    graphics: &'a mut GraphicsDevice,
    globals: &'a mut dyn Memory,
    clock: &'a mut C,
    image: Option<ImageSource<'a>>,
}
struct Ram<'a>(
    &'a mut dyn Memory,
    Option<ImageSource<'a>>,
    Option<&'a mut Globals>,
);
impl Ram<'_> {
    fn memory(&self, _a: u32) -> &dyn Memory {
        if let Some(queue) = self.2.as_deref() {
            return queue;
        }
        self.0
    }
    fn memory_mut(&mut self, _a: u32) -> &mut dyn Memory {
        if let Some(queue) = self.2.as_deref_mut() {
            return queue;
        }
        self.0
    }
}
impl dma2::MemoryOwner for Ram<'_> {
    fn read_command_word(&mut self, a: u32) -> Result<[Option<u8>; 4], dma2::MemoryError> {
        if a >= 0x200000 {
            return Err(dma2::MemoryError::OutOfBounds);
        }
        if a & 3 != 0 {
            return Err(dma2::MemoryError::Unaligned);
        }
        if self.1.is_some_and(|image| image.contains(a)) {
            return Err(dma2::MemoryError::Unknown);
        }
        Ok(self.memory(a).bytes(a))
    }
    fn read_word(&mut self, a: u32) -> Result<u32, dma2::MemoryError> {
        if a >= 0x200000 {
            return Err(dma2::MemoryError::OutOfBounds);
        }
        if a & 3 != 0 {
            return Err(dma2::MemoryError::Unaligned);
        }
        if self.1.is_some_and(|image| image.contains(a)) {
            return Err(dma2::MemoryError::Unknown);
        }
        self.memory(a)
            .read(0, a, 4)
            .map_err(|_| dma2::MemoryError::Unknown)
    }
    fn read_block_word(&mut self, a: u32) -> Result<dma2::BlockWord, dma2::MemoryError> {
        if let Some(image) = self.1 {
            image.read(a).map(dma2::BlockWord::Image)
        } else {
            self.read_word(a).map(dma2::BlockWord::Known)
        }
    }
}
impl otc::MemoryOwner for Ram<'_> {
    fn write_word(&mut self, a: u32, v: u32) -> Result<(), otc::MemoryError> {
        if a >= 0x200000 {
            return Err(otc::MemoryError::OutOfBounds);
        }
        self.memory_mut(a)
            .write(0, a, 4, v)
            .map_err(|_| otc::MemoryError::Unaligned)
    }
}
struct Gp0<'a>(&'a mut Device);
impl dma2::CommandSink for Gp0<'_> {
    fn write_partial_gp0(&mut self, bytes: [Option<u8>; 4]) -> Result<(), ActorError> {
        self.0.write_partial_data(bytes).map_err(failure)
    }
    fn write_image_word(&mut self, pixels: [Option<u16>; 2]) -> Result<(), ActorError> {
        self.0.write_image_word(pixels).map_err(failure)
    }
    fn block_request_low(&self) -> Result<bool, ActorError> {
        self.0
            .status_bits(0x10000000)
            .map(|status| status == 0)
            .map_err(failure)
    }

    fn write_gp0(&mut self, v: u32) -> Result<(), ActorError> {
        self.0.write_data(v).map_err(failure)
    }
}
impl<C: Clock> Adapter<'_, C> {
    fn draw_primitive(&mut self, packet: u32) -> Result<u32, ActorError> {
        let table = self.load(0x5EABC, 0x74A78, 4)?;
        let sync = self.load(0x5EAC8, table.wrapping_add(0x3C), 4)?;
        let words = self.load(0x5EACC, packet.wrapping_add(3), 1)?;
        if sync != 0x607A0 {
            return Err(failure("DrawPrim sync target"));
        }
        service::execute_gpu_sync_607a0(self, 0)?;
        let table = self.load(0x5EADC, 0x74A78, 4)?;
        if self.load(0x5EAE4, table.wrapping_add(0x14), 4)? != 0x60078 {
            return Err(failure("DrawPrim submit target"));
        }
        let control = self.load(0x60080, 0x74B88, 4)?;
        self.store(0x6008C, control, 4, 0x04000000)?;
        for i in 0..words {
            let value = self.load(
                0x60094,
                packet.wrapping_add(4).wrapping_add(i.wrapping_mul(4)),
                4,
            )?;
            let port = self.load(0x600A0, 0x74B84, 4)?;
            self.store(0x600AC, port, 4, value)?;
        }
        Ok(0)
    }
    fn memory(&self, _a: u32) -> &dyn Memory {
        if let Some(queue) = self.graphics.queue_memory.as_ref() {
            return queue;
        }
        self.globals
    }
    fn memory_mut(&mut self, _a: u32) -> &mut dyn Memory {
        if let Some(queue) = self.graphics.queue_memory.as_mut() {
            return queue;
        }
        self.globals
    }
    fn load(&mut self, pc: u32, a: u32, width: u8) -> Result<u32, ActorError> {
        match (a, width) {
            (0x74A18, 4) => self.clock.kernel_word(pc, a).map_err(failure),
            (0x1F801070 | 0x1F801074, 2) => self
                .clock
                .read_hardware_half(pc, a)
                .map(u32::from)
                .map_err(failure),
            (0x1F8010F0 | 0x1F8010F4, 4) => self.clock.read_dma_control(pc, a).map_err(failure),
            (dma2::MADR | dma2::BCR | dma2::CHCR, 4) => {
                self.clock.read_gpu_dma_register(a).map_err(failure)
            }
            (otc::MADR | otc::BCR | otc::CHCR, 4) => {
                self.clock.read_otc_register(a).map_err(failure)
            }
            (0x1F801810, 4) => self.graphics.gpu.read_data().map_err(failure),
            (0x1F801814, 4) => Ok(self
                .graphics
                .gpu
                .status_bits(!RASTER_STATUS_MASK)
                .map_err(failure)?
                | self
                    .clock
                    .raster_status(RASTER_STATUS_MASK)
                    .map_err(failure)?),
            _ if a >= 0x1F800000 => Err(failure(format!("unsupported read {pc:X}/{a:X}/{width}"))),
            _ => self.memory(a).read(pc, a, width),
        }
    }
    fn store(&mut self, pc: u32, a: u32, width: u8, v: u32) -> Result<(), ActorError> {
        match (a, width) {
            (0x1F801070 | 0x1F801074, 2) => {
                return self
                    .clock
                    .write_hardware_half(pc, a, v as u16)
                    .map_err(failure);
            }
            (0x1F8010F0 | 0x1F8010F4, 4) => {
                return self.clock.write_dma_control(pc, a, v).map_err(failure);
            }
            (dma2::MADR | dma2::BCR | dma2::CHCR, 4) => {
                return self
                    .clock
                    .write_gpu_dma_register(
                        pc,
                        a,
                        v,
                        &mut Ram(
                            self.globals,
                            self.image,
                            self.graphics.queue_memory.as_mut(),
                        ),
                        &mut Gp0(&mut self.graphics.gpu),
                    )
                    .map_err(failure);
            }
            (otc::MADR | otc::BCR | otc::CHCR, 4) => {
                return self
                    .clock
                    .write_otc_register(
                        pc,
                        a,
                        v,
                        &mut Ram(
                            self.globals,
                            self.image,
                            self.graphics.queue_memory.as_mut(),
                        ),
                    )
                    .map_err(failure);
            }
            (0x1F801810, 4) => self.graphics.gpu.write_data(v).map_err(failure)?,
            (0x1F801814, 4) => {
                self.graphics.gpu.write_control(v).map_err(failure)?;
                self.clock.display_control(pc, v).map_err(failure)?;
            }
            _ if a >= 0x1F800000 => {
                return Err(failure(format!("unsupported store {pc:X}/{a:X}/{width}")));
            }
            _ => {
                self.memory_mut(a).write(pc, a, width, v)?;
                let mask = match width {
                    1 => 0xFF,
                    2 => 0xFFFF,
                    _ => u32::MAX,
                };
                self.graphics.events.push(Event::Store(Store {
                    pc,
                    address: a,
                    width,
                    value: v & mask,
                }));
                return Ok(());
            }
        }
        self.graphics.events.push(Event::Port {
            pc,
            address: a,
            value: v,
        });
        Ok(())
    }
    fn wait(&mut self, pc: u32) -> Result<(), ActorError> {
        self.clock
            .progress_graphics_wait(pc)
            .map(|_| ())
            .map_err(failure)
    }
    fn mask(&mut self, mode: u32) -> Result<u32, ActorError> {
        transfer::execute_interrupt_mask_5de30(self, mode)
    }
    fn sync_start(&mut self) -> Result<u32, ActorError> {
        transfer::execute_sync_start_608dc(self)?;
        // Every ported caller discards this helper's v0; no readiness/result is asserted here.
        Ok(0)
    }
}
macro_rules! scalar_access {
    () => {
        fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
            self.load(p, a, 1).map(|v| v as u8)
        }
        fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
            self.load(p, a, 2).map(|v| v as u16)
        }
        fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
            self.load(p, a, 4)
        }
        fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.store(p, a, w, v)
        }
    };
}
impl<C: Clock> crate::startup_gpu_environment::Owner for Adapter<'_, C> {
    scalar_access!();
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.memory(address).read_masked_word(pc, address, mask)
    }
    fn call(&mut self, call: crate::startup_gpu_environment::Call) -> Result<u32, ActorError> {
        match call {}
    }
}
impl<C: Clock> crate::startup_gpu_draw_environment::Owner for Adapter<'_, C> {
    fn service(
        &mut self,
        call: crate::startup_gpu_draw_environment::Call,
    ) -> Result<u32, ActorError> {
        use crate::startup_gpu_draw_environment::Call;
        match call {
            Call::Queue60154 {
                callback,
                ot,
                copy_count,
                payload,
                ..
            } => queue::execute_gpu_queue_60154(self, callback, ot, copy_count, payload),
            Call::Memcpy6595C {
                destination,
                source,
                length,
                ..
            } => {
                for offset in 0..length {
                    let source = source.wrapping_add(offset);
                    let destination = destination.wrapping_add(offset);
                    if source >= 0x200000 || destination >= 0x200000 {
                        return Err(failure("draw-environment copy outside scalar payload"));
                    }
                    let byte = self
                        .memory(source)
                        .bytes(source & !3)
                        .get((source & 3) as usize)
                        .copied()
                        .flatten();
                    match byte {
                        Some(value) => {
                            self.memory_mut(destination).write(
                                0x65978,
                                destination,
                                1,
                                u32::from(value),
                            )?;
                        }
                        None => self.memory_mut(destination).retire(destination, 1),
                    }
                    match byte {
                        Some(value) => self.graphics.events.push(Event::Store(Store {
                            pc: 0x65978,
                            address: destination,
                            width: 1,
                            value: u32::from(value),
                        })),
                        None => self.graphics.events.push(Event::UnknownByteCopy {
                            read_pc: 0x6596C,
                            pc: 0x65978,
                            source,
                            destination,
                        }),
                    }
                }
                // The source returns its original destination; the 5EB78 caller discards it.
                Ok(destination)
            }
            _ => Err(failure(format!(
                "required draw-environment service {call:?}"
            ))),
        }
    }
}
impl<C: Clock> transfer::GenericOwner for Adapter<'_, C> {
    scalar_access!();
    fn wait_progress(&mut self, pc: u32) -> Result<(), ActorError> {
        self.wait(pc)
    }
    fn call(&mut self, call: transfer::Call) -> Result<u32, ActorError> {
        match call {
            transfer::Call::VSync60EBC { mode: u32::MAX, .. } => self
                .clock
                .query_vsync_counter(self.graphics.limits)
                .map_err(failure),
            transfer::Call::InterruptMask5DE30 { mode, .. } => self.mask(mode),
            transfer::Call::DrawQueue60154 {
                callback,
                ot,
                argument2,
                argument3,
                ..
            } => queue::execute_gpu_queue_60154(self, callback, ot, argument2 as i32, argument3),
            _ => Err(failure(format!("required transfer service {call:?}"))),
        }
    }
}
impl<C: Clock> queue::GenericOwner for Adapter<'_, C> {
    scalar_access!();
    fn read_copy_word(&mut self, _: u32, address: u32) -> Result<[Option<u8>; 4], ActorError> {
        Ok(self.memory(address).bytes(address))
    }
    fn write_copy_word(
        &mut self,
        pc: u32,
        address: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), ActorError> {
        if let [Some(a), Some(b), Some(c), Some(d)] = bytes {
            return self.store(pc, address, 4, u32::from_le_bytes([a, b, c, d]));
        }
        for (i, byte) in bytes.into_iter().enumerate() {
            let destination = address.wrapping_add(i as u32);
            if let Some(byte) = byte {
                self.store(pc, destination, 1, u32::from(byte))?;
            } else {
                self.memory_mut(destination).retire(destination, 1);
            }
        }
        Ok(())
    }
    fn fill_callback(
        &mut self,
        _: u32,
        mut rectangle: crate::startup_gpu_upload::Rectangle,
        color: u32,
    ) -> Result<u32, ActorError> {
        crate::startup_gpu_fill::execute_rectangle_5f970(self, &mut rectangle, color)
    }
    fn image_source_callback(
        &mut self,
        _: u32,
        mut rectangle: crate::startup_gpu_upload::Rectangle,
        source: crate::startup_gpu_upload::PixelSource<'_>,
    ) -> Result<u32, ActorError> {
        crate::startup_gpu_upload::execute_source_5fba0(self, &mut rectangle, source)
    }
    fn image_callback(
        &mut self,
        _: u32,
        mut rectangle: crate::startup_gpu_upload::Rectangle,
        pixels: u32,
    ) -> Result<u32, ActorError> {
        crate::startup_gpu_upload::execute_rectangle_5fba0(self, &mut rectangle, pixels)
    }
    fn call(&mut self, call: queue::Call) -> Result<u32, ActorError> {
        match call {
            queue::Call::SyncStart608DC { .. } => self.sync_start(),
            queue::Call::SyncPoll60910 { .. } => transfer::execute_sync_poll_60910(self),
            queue::Call::Service60404 { .. } => service::execute_gpu_service_60404(self),
            queue::Call::InterruptMask5DE30 { mode, .. } => self.mask(mode),
            queue::Call::RegisterCallback5DD8C { kind, callback, .. } => self
                .clock
                .register_dma_callback(kind, callback)
                .map_err(failure),
        }
    }
}
impl<C: Clock> service::GenericOwner for Adapter<'_, C> {
    scalar_access!();
    fn fill_callback(&mut self, _: u32, rectangle: u32, color: u32) -> Result<u32, ActorError> {
        crate::startup_gpu_fill::execute_5f970(self, rectangle, color)
    }
    fn image_callback(&mut self, _: u32, rectangle: u32, pixels: u32) -> Result<u32, ActorError> {
        crate::startup_gpu_upload::execute_5fba0(self, rectangle, pixels)
    }
    fn call(&mut self, call: service::Call) -> Result<u32, ActorError> {
        match call {
            service::Call::SyncStart608DC { .. } => self.sync_start(),
            service::Call::SyncPoll60910 { .. } => transfer::execute_sync_poll_60910(self),
            service::Call::Service60404 { .. } => service::execute_gpu_service_60404(self),
            service::Call::InterruptMask5DE30 { mode, .. } => self.mask(mode),
            service::Call::RegisterCallback5DD8C { kind, callback, .. } => self
                .clock
                .register_dma_callback(kind, callback)
                .map_err(failure),
            service::Call::Callback600B8 { ot, .. } => queue::execute_callback_600b8(self, ot),
            service::Call::Sync607A0 { mode, .. } => service::execute_gpu_sync_607a0(self, mode),
            _ => Err(failure(format!("required queue service {call:?}"))),
        }
    }
}
impl<C: Clock> crate::startup_gpu_fill::Owner for Adapter<'_, C> {
    fn queue_fill(
        &mut self,
        _: u32,
        rectangle: crate::startup_gpu_upload::Rectangle,
        color: u32,
    ) -> Result<u32, ActorError> {
        queue::execute_rectangle_queue_60154(self, 0x5F970, rectangle, 8, color)
    }
    fn call(&mut self, call: crate::startup_gpu_fill::Call) -> Result<u32, ActorError> {
        match call {
            crate::startup_gpu_fill::Call::GpuStatus60100 { command, .. } => {
                crate::startup_gpu_fill::execute_query_60100(self, command)
            }
            crate::startup_gpu_fill::Call::Submit600B8 { ot, .. } => {
                queue::execute_callback_600b8(self, ot)
            }
        }
    }
}
impl<C: Clock> control::GenericOwner for Adapter<'_, C> {
    scalar_access!();
    fn call(&mut self, call: control::Call) -> Result<(), ActorError> {
        match call {
            control::Call::Gp1 {
                writer_pc,
                address,
                command,
                ..
            } => self.store(writer_pc, address, 4, command),
            control::Call::ClearOtDma5F890 { ot, length, .. } => {
                transfer::execute_clear_ot_dma_5f890(self, ot, length).map(|_| ())
            }
            _ => Err(failure(format!("required control service {call:?}"))),
        }
    }
}
impl<C: Clock> reset::GenericOwner for Adapter<'_, C> {
    scalar_access!();
    fn call(&mut self, call: reset::Call) -> Result<u32, ActorError> {
        match call {
            reset::Call::InterruptMask5DE30 { mode, .. } => self.mask(mode),
            reset::Call::KernelReset5DD2C { .. } => {
                self.clock.reset_graphics_kernel().map_err(failure)
            }
            reset::Call::BiosGpuWord679F8 { command, .. } => {
                let bound = self.graphics.limits.counter_reads;
                crate::startup_bios_gpu::write_command(self, command, bound)
            }
            reset::Call::ResetReport60D9C {
                pc,
                format: 0x7BC20,
                table,
                status,
            } => {
                let text = format!("ResetGraph:jtb={table:08x},env={status:08x}\n");
                let length = text.len() as u32;
                self.graphics.events.push(Event::Console { pc, text });
                Ok(length)
            }
            reset::Call::FallbackReset60664 { mode, .. } => {
                reset::execute_gpu_low_level_reset_60664(self, mode)
            }
            reset::Call::Gp1Command6005C { command, .. } => {
                let address = self.load(0x60060, 0x74B88, 4)?;
                if address != 0x1F801814 {
                    return Err(failure("foreign GP1 pointer"));
                }
                self.store(0x6006C, address, 4, command)?;
                Ok(address)
            }
            _ => Err(failure(format!("required reset service {call:?}"))),
        }
    }
}
impl<C: Clock> primitives::Owner for Adapter<'_, C> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.load(p, a, 1).map(|v| v as u8)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.load(p, a, 4)
    }
    fn read_masked_word(&mut self, p: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.memory(a).read_masked_word(p, a, m)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.store(p, a, w, v)
    }
}

impl<C: Clock> crate::startup_gpu_upload::Owner for Adapter<'_, C> {
    fn read_pixels(&mut self, pc: u32, address: u32) -> Result<[Option<u16>; 2], ActorError> {
        match self.image {
            Some(image) => image
                .read(address)
                .map_err(|e| failure(format!("image read {pc:X}/{address:X}: {e:?}"))),
            None => self
                .load(pc, address, 4)
                .map(|v| [Some(v as u16), Some((v >> 16) as u16)]),
        }
    }
    fn write_pixels(
        &mut self,
        pc: u32,
        address: u32,
        pixels: [Option<u16>; 2],
    ) -> Result<(), ActorError> {
        if address != 0x1F801810 {
            return Err(failure("foreign image output port"));
        }
        self.graphics
            .gpu
            .write_image_word(pixels)
            .map_err(failure)?;
        self.graphics.events.push(Event::ImagePort { pc, pixels });
        Ok(())
    }
    fn local_rectangle_store(&mut self, pc: u32, offset: u32, value: u16) {
        self.graphics
            .events
            .push(Event::LocalRectangleStore { pc, offset, value });
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.load(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.load(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.store(pc, a, w, v)
    }
    fn sync_start(&mut self, _: u32) -> Result<(), ActorError> {
        transfer::execute_sync_start_608dc(self)
    }
    fn sync_poll(&mut self, _: u32) -> Result<u32, ActorError> {
        transfer::execute_sync_poll_60910(self)
    }
}

impl<C: Clock> crate::startup_gpu_upload::WrapperOwner for Adapter<'_, C> {
    fn queue_move(&mut self, _: u32, packet: u32) -> Result<u32, ActorError> {
        queue::execute_gpu_queue_60154(self, 0x600B8, packet, 0x14, 0)
    }
    fn queue_image_source(
        &mut self,
        _: u32,
        rectangle: crate::startup_gpu_upload::Rectangle,
        source: crate::startup_gpu_upload::PixelSource<'_>,
    ) -> Result<u32, ActorError> {
        queue::execute_source_queue_60154(self, 0x5FBA0, rectangle, 8, source)
    }
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.load(pc, address, 1).map(|v| v as u8)
    }
    fn report(&mut self, pc: u32, format: u32, arguments: &[u32]) -> Result<(), ActorError> {
        Err(failure(format!(
            "required image diagnostic {pc:X}/{format:X}/{arguments:?}"
        )))
    }
    fn queue_image(
        &mut self,
        _: u32,
        rectangle: crate::startup_gpu_upload::Rectangle,
        pixels: u32,
    ) -> Result<u32, ActorError> {
        queue::execute_rectangle_queue_60154(self, 0x5FBA0, rectangle, 8, pixels)
    }
}

impl<C: Clock> crate::startup_bios_gpu::Owner for Adapter<'_, C> {
    fn read(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        if address == 0x1F801814 {
            let state = self
                .graphics
                .gpu
                .status_bits(mask & !RASTER_STATUS_MASK)
                .map_err(failure)?;
            let raster = if mask & RASTER_STATUS_MASK != 0 {
                self.clock
                    .raster_status(mask & RASTER_STATUS_MASK)
                    .map_err(failure)?
            } else {
                0
            };
            Ok((state | raster) & mask)
        } else {
            self.load(pc, address, 4).map(|v| v & mask)
        }
    }
    fn write(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, 4, value)
    }
    fn wait(&mut self, pc: u32) -> Result<(), ActorError> {
        self.wait(pc)
    }
    fn timeout_report(&mut self, label: u32, status: u32) -> Result<(), ActorError> {
        let label = match label {
            0xBFC0DED0 => "GPU_sync(FG)",
            0xBFC0DEE0 => "GPU_sync(BG)",
            0xBFC0DEF0 => "GPU_sync(BG2)",
            _ => return Err(failure("unknown BIOS GPU timeout label")),
        };
        self.graphics.events.push(Event::Console {
            pc: 0xBFC0427C,
            text: format!("{label} timeout: gp1={status:08x}\n"),
        });
        Ok(())
    }
}
