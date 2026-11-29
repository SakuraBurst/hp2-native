//! Native SLUS loader main and device owners, before the US.GAM root is constructed.
//! Source waits suspend this state machine; rendering never advances it.
use hp2_potter_actors::{
    ActorError,
    sound_init::{SoundAllocatorState, SoundInitAllocator},
    startup_graphics_device::{GraphicsDevice, Operation},
};
use hp2_potter_boot_image::slus_memory::Memory;
use hp2_potter_disc::{Disc, FileRecord};
use hp2_psx_gpu_subset::{Device, DitherSetting, Vram};
use std::path::Path;
mod cd;
mod clock;
mod exec;
mod image;
mod movie;
mod profile;
mod screen;
mod session;
mod sound;
pub use session::Picture;
#[cfg(feature = "desktop")]
pub(crate) use session::Session;
/// Headless SLUS/root capture preserving RGB24 precision.
pub mod headless;

fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native SLUS: {e}"))
}
const LIMITS: hp2_potter_actors::sound_sdk_vsync::Limits =
    hp2_potter_actors::sound_sdk_vsync::Limits {
        timer_pairs: 2,
        parity_reads: 2,
        counter_reads: 32769,
    };
/// Source continuation currently awaiting devices or a VBlank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Main1001AC is initializing the archive through100680.
    Initialize,
    ///101EBC has toggled the display and suspended at VSync.
    Screen,
    /// Source10014C waits for its own counter to exceed the 300-VBlank deadline.
    Black,
    /// Source100364/1011F0 is playing EA.STR.
    Movie,
    /// Source101FE0 is loading an image.
    Image,
    /// Main waits for240 VBlanks after LEGAL.IMG.
    Legal,
    /// BIOS Load/Exec is transferring to US.GAM.
    Exec,
    /// The caller must construct the same native US.GAM root as the boot entry.
    Complete,
}
/// Completed source phase entry, measured on the native VBlank clock from main.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Milestone {
    /// Source call or wait entry.
    pub pc: u32,
    /// Physical VBlanks since main1001AC.
    pub vblank: u64,
}
/// Move-only loader. It reads only the user's SLUS image and checked disc sectors.
pub struct Loader {
    memory: Memory,
    clock: clock::Clock,
    allocator: SoundInitAllocator,
    disc: Disc<std::fs::File>,
    cue: std::path::PathBuf,
    bios_disc: Option<Disc<std::fs::File>>,
    source: Vec<u8>,
    directory_file: FileRecord,
    data_file: FileRecord,
    directory: Vec<u8>,
    cd: cd::Cd,
    init_index: Option<u32>,
    init_copied: u32,
    phase: Phase,
    screen_next: Option<screen::Next>,
    wait_until: Option<u32>,
    milestones: Vec<Milestone>,
    messages: Vec<String>,
    terminal: bool,
    movie: Option<movie::Movie>,
    movie_frame: u32,
    audio: movie::Audio,
    sound: sound::State,
    image: Option<image::Image>,
    image_checkpoint: Option<hp2_potter_actors::sound_init::SoundAllocatorCheckpoint>,
    legal_next: bool,
    loading: Option<exec::Load>,
}
impl Loader {
    /// Executes crt0 and the nonwaiting main prefix. No US.GAM root exists yet.
    pub fn new(cue: &Path) -> Result<Self, ActorError> {
        let mut disc = Disc::open(cue).map_err(error)?;
        let file = disc.root_file(b"SLUS_015.03;1").map_err(error)?;
        let source = disc.read_file(&file).map_err(error)?;
        let mut memory = Memory::load(&source).map_err(error)?;
        let crt0 = memory.crt0_prefix().map_err(error)?;
        // BIOS A0(39h) InitHeap registers this source-selected span; the loader uses
        // its separate100484 bump allocator, not BIOS malloc, on the reached path.
        if crt0.heap & 3 != 0 || crt0.heap_bytes == 0 {
            return Err(error("BIOS InitHeap invalid span"));
        }
        let mut clock = clock::Clock::new(&memory)?;
        //1051D8: no constructor entries (10520C); preserve the once-only guard.
        if memory.read(0x1051DC, 0x10FA2C, 4).map_err(error)? == 0 {
            memory.write(0x1051FC, 0x10FA2C, 4, 1).map_err(error)?;
        }
        use hp2_potter_actors::startup_graphics_device::Clock;
        clock.reset_graphics_kernel()?;
        memory.initialize_main_heap().map_err(error)?;
        let allocator = SoundInitAllocator::new(SoundAllocatorState {
            min: memory.read(0x1004D4, 0x111110, 4).map_err(error)?,
            max: memory.read(0x1004E8, 0x111114, 4).map_err(error)?,
            cursor: memory.read(0x1004B4, 0x111118, 4).map_err(error)?,
        });
        let directory_file = disc.root_file(b"POTTER.DIR;1").map_err(error)?;
        let data_file = disc.root_file(b"POTTER.DAT;1").map_err(error)?;
        let mut device = Device::new(Vram::new(), DitherSetting::GameDependent);
        device.write_control(0).map_err(error)?;
        let mut cd = cd::Cd::new(cue, &memory, GraphicsDevice::new(device, LIMITS))?;
        cd.initialize(&mut clock, &mut memory)?;
        let mut sound = sound::State::new(&memory)?;
        let mut audio = movie::Audio::default();
        //100690 invokes the same SPU SDK initialization before the directory read;
        // main1001D8 invokes it again after100680 returns.
        sound.initialize(&mut audio, &mut clock)?;
        let mut loader = Self {
            memory,
            clock,
            allocator,
            disc,
            cue: cue.to_owned(),
            // BIOS has installed its filesystem to load SLUS before this entry boundary.
            bios_disc: Some(Disc::open(cue).map_err(error)?),
            source,
            directory_file,
            data_file,
            directory: Vec::new(),
            cd,
            init_index: None,
            init_copied: 0,
            phase: Phase::Initialize,
            screen_next: None,
            wait_until: None,
            milestones: vec![Milestone {
                pc: 0x1001AC,
                vblank: 0,
            }],
            messages: Vec::new(),
            terminal: false,
            movie: None,
            movie_frame: 0,
            audio,
            sound,
            image: None,
            image_checkpoint: None,
            legal_next: true,
            loading: None,
        };
        //100680: CdInit, ISO file lookup and initial CD-ring scalars. Native ISO parsing
        // supplies the same checked extent and size; sector payloads arrive below in time.
        for (pc, a, v) in [
            (0x1006D0, 0x111160, 2048),
            (0x1006D8, 0x11115C, 0),
            (0x1006DC, 0x11116C, 0),
            (0x1006E0, 0x111184, 1),
            (0x1006F0, 0x111164, loader.directory_file.extent_lba()),
            (0x1006F4, 0x111170, 0),
        ] {
            loader.store(pc, a, 4, v)?;
        }
        loader.cd.callback(0x100588)?;
        loader.clock.register_dma_callback(3, 0x10062C)?;
        loader.cd.command(
            &mut loader.clock,
            &mut loader.memory,
            14,
            Some(&[0x80]),
            true,
        )?;
        loader
            .cd
            .restart_archive(&mut loader.clock, &mut loader.memory)?;
        Ok(loader)
    }
    /// Current source phase.
    pub const fn phase(&self) -> Phase {
        self.phase
    }
    /// Phase entries in source order.
    pub fn milestones(&self) -> &[Milestone] {
        &self.milestones
    }
    /// Physically produced VBlank count from main, independent of presentation calls.
    pub fn vblanks(&self) -> u64 {
        self.clock.hardware.raster.edges()
    }
    /// Loader-owned counter read by10014C and main's LEGAL wait.
    pub fn counter(&self) -> Result<u32, ActorError> {
        self.read(0x100150, 0x111100, 4)
    }
    fn read(&self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.memory.read(pc, a, w).map_err(error)
    }
    fn store(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.memory.write(pc, a, w, v).map_err(error)
    }
    fn allocate(&mut self, n: u32) -> Result<u32, ActorError> {
        let at = self.allocator.allocate_aligned(n);
        self.store(0x1004C4, 0x111118, 4, self.allocator.state().cursor)?;
        Ok(at)
    }
    fn gpu(&mut self, op: Operation) -> Result<(), ActorError> {
        self.cd
            .graphics
            .execute_source(&mut profile::View(&mut self.memory), &mut self.clock, op)
            .map(|_| ())
    }
    fn mark(&mut self, pc: u32) {
        self.milestones.push(Milestone {
            pc,
            vblank: self.vblanks(),
        });
    }
    /// Completed main BIOS printf messages, in source order.
    pub fn bios_messages(&self) -> &[String] {
        &self.messages
    }
    fn printf(&mut self, pointer: u32) -> Result<(), ActorError> {
        let mut bytes = Vec::new();
        for offset in 0..1024 {
            let byte = self.read(0x105268, pointer.wrapping_add(offset), 1)? as u8;
            if byte == 0 {
                self.messages
                    .push(String::from_utf8_lossy(&bytes).into_owned());
                return Ok(());
            }
            bytes.push(byte);
        }
        Err(error("BIOS printf unterminated loader message"))
    }
    /// Advances one host frame by its physical VBlanks. Every source wait remains resumable.
    pub fn step(&mut self, vblanks: u32) -> Result<(), ActorError> {
        if self.terminal {
            return Err(error("terminal loader"));
        }
        self.audio.pcm.clear();
        let result = self.step_inner(vblanks);
        self.terminal |= result.is_err();
        result
    }
    fn step_inner(&mut self, vblanks: u32) -> Result<(), ActorError> {
        for _ in 0..vblanks {
            if self.phase == Phase::Complete {
                break;
            }
            let lines = self.clock.vblank(&mut self.memory)?;
            self.cd.vblank(&mut self.clock, &mut self.memory, lines)?;
            if self.phase != Phase::Movie {
                self.cd.ready.clear();
            }
            match self.phase {
                Phase::Initialize => {
                    self.cd.ready.clear();
                    if self.init_index.is_none() {
                        if self
                            .cd
                            .copy_available(&mut self.clock, &mut self.memory, 0x11118C, 4)?
                            != 4
                        {
                            continue;
                        }
                        let count = self.read(0x100740, 0x11118C, 4)?;
                        let index = self.allocate(count.wrapping_mul(20))?;
                        self.store(0x100760, 0x11117C, 4, index)?;
                        self.init_index = Some(index);
                    }
                    let count = self.read(0x100758, 0x11118C, 4)?.wrapping_mul(20);
                    let index = self
                        .init_index
                        .ok_or_else(|| error("100760 index missing"))?;
                    while self.init_copied < count {
                        let copied = self.cd.copy_available(
                            &mut self.clock,
                            &mut self.memory,
                            index + self.init_copied,
                            count - self.init_copied,
                        )?;
                        if copied == 0 {
                            break;
                        }
                        self.init_copied += copied;
                    }
                    if self.init_copied == count {
                        self.directory
                            .extend_from_slice(&(count / 20).to_le_bytes());
                        for i in 0..count {
                            self.directory
                                .push(self.read(0x10076C, index + i, 1)? as u8);
                        }
                        self.store(0x100778, 0x111184, 4, 1)?;
                        self.cd
                            .command(&mut self.clock, &mut self.memory, 9, None, true)?;
                        self.sound.initialize(&mut self.audio, &mut self.clock)?;
                        self.store(0x1001F4, 0x1110AC, 1, 0)?;
                        self.configure_screen(512, 240, Some(0x11109C), 3)?;
                        self.screen_next = Some(screen::Next::Initialize);
                        self.phase = Phase::Screen;
                    }
                }
                Phase::Screen => {
                    self.complete_screen()?;
                    match self
                        .screen_next
                        .take()
                        .ok_or_else(|| error("SLUS screen caller missing"))?
                    {
                        screen::Next::Initialize => self.finish_initialize()?,
                        screen::Next::Movie => {
                            self.movie = Some(self.begin_movie()?);
                            self.phase = Phase::Movie;
                        }
                        screen::Next::Image => {
                            self.mark(0x101FE0);
                            self.phase = Phase::Image;
                        }
                    }
                }
                Phase::Black => {
                    if self.counter()?
                        > self
                            .wait_until
                            .ok_or_else(|| error("10014C deadline missing"))?
                    {
                        self.store(0x100180, 0x1110FC, 4, 1)?;
                        self.store(0x100190, 0x1110F4, 4, 240)?;
                        self.mark(0x100364);
                        self.prepare_movie_screen()?;
                        self.screen_next = Some(screen::Next::Movie);
                        self.phase = Phase::Screen;
                    }
                }
                Phase::Movie => {
                    let mut movie = self
                        .movie
                        .take()
                        .ok_or_else(|| error("movie owner missing"))?;
                    let complete = self.movie_vblank(&mut movie)?;
                    if !complete {
                        self.movie = Some(movie);
                    }
                }
                Phase::Image => {
                    if self.image.is_none() {
                        self.image_checkpoint = Some(self.allocator.checkpoint());
                        self.image = Some(self.begin_image(self.legal_next)?);
                    }
                    let mut image = self
                        .image
                        .take()
                        .ok_or_else(|| error("image owner missing"))?;
                    if !self.image_vblank(&mut image)? {
                        self.image = Some(image);
                    }
                }
                Phase::Legal => {
                    if self.counter()?
                        >= self
                            .wait_until
                            .ok_or_else(|| error("LEGAL deadline missing"))?
                    {
                        self.mark(0x101FE0);
                        self.legal_next = false;
                        self.phase = Phase::Image;
                    }
                }
                Phase::Exec => {
                    if self.loading.is_none() {
                        self.loading = Some(self.begin_exec()?);
                    }
                    let mut load = self
                        .loading
                        .take()
                        .ok_or_else(|| error("BIOS Load owner missing"))?;
                    if !self.exec_vblank(&mut load, lines)? {
                        self.loading = Some(load);
                    }
                }
                Phase::Complete => {}
            }
            self.audio.vblank(lines)?;
        }
        Ok(())
    }
    fn finish_initialize(&mut self) -> Result<(), ActorError> {
        self.clear_vram()?;
        self.initialize_pad()?;
        self.store(0x100214, 0x1110AC, 1, 0)?;
        self.memory.install_vblank_counter().map_err(error)?;
        self.clock
            .kernel
            .register_6767c(4, 0x100000, |_| {})
            .map_err(|e| error(format!("{e:?}")))?;
        for (pc, address) in [(0x101B10, 0x1111C0), (0x101B20, 0x1111C4)] {
            let at = self.allocate(0xA000)?;
            self.store(pc, address, 4, at)?;
        }
        self.mark(0x10014C);
        self.wait_until = Some(self.counter()?.wrapping_add(300));
        self.phase = Phase::Black;
        Ok(())
    }
    /// Last movie frame presented by1011F0; zero before the first completed picture.
    pub const fn movie_frame(&self) -> u32 {
        self.movie_frame
    }
    /// Drains the current simulation frame's SPU PCM batch.
    pub fn take_audio(&mut self) -> Vec<[i16; 2]> {
        std::mem::take(&mut self.audio.pcm)
    }
    /// Cumulative native mixer observations.
    pub fn audio_features(&self) -> &hp2_psx_spu::Features {
        self.audio.features()
    }
    /// RGB24 scanout of the actual320-pixel display region selected by source.
    pub fn rgb24(&self) -> Result<Vec<u8>, ActorError> {
        let vram = self
            .cd
            .graphics
            .gpu()
            .stream()
            .ok_or_else(|| error("GPU receiver missing"))?
            .gpu()
            .vram();
        let y = (self.read(0x101498, 0x1110A8, 4)? ^ 1) as u16 * 256;
        vram.display_rgb24(0, y, 320, 240).map_err(error)
    }
    /// Current source display in raw RGB5. The movie uses the separate RGB24 presentation path.
    pub fn rgb5(&self) -> Result<Vec<u16>, ActorError> {
        let vram = self
            .cd
            .graphics
            .gpu()
            .stream()
            .ok_or_else(|| error("GPU receiver missing"))?
            .gpu()
            .vram();
        let y = (self.read(0x101ED8, 0x1110A8, 4)? ^ 1) * 256;
        (0..240)
            .flat_map(|row| (0..512).map(move |x| (x, row + y)))
            .map(|(x, y)| vram.word(x, y).ok_or_else(|| error("display bounds")))
            .collect()
    }
}
