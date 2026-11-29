//! Source1011F0,100F84/101058 and DMA1 callback100D40 movie continuations.
use super::*;
use hp2_potter_actors::startup_graphics_device::Clock as _;
use hp2_potter_boot_image::{mdec::Mdec, str_stream::Ring, str_vlc::Table};
use hp2_psx_spu::{Bus, Mixer, xa::Decoder};
use std::collections::VecDeque;

pub(super) struct Movie {
    ring: Ring,
    table: Table,
    mdec: Mdec,
    xa: Decoder,
    checkpoint: hp2_potter_actors::sound_init::SoundAllocatorCheckpoint,
    current: Option<u32>,
    waiting: Option<(u32, bool)>,
    displayed: u32,
    volume: i16,
    limit: u32,
}
pub(super) struct Audio {
    pub mixer: Mixer,
    pub spu: hp2_potter_actors::sound_spu_device::LogicalSpu,
    queued: VecDeque<[i16; 2]>,
    pacing: hp2_potter_actors::sound_native_clock::FunctionalSamplePacing,
    pub pcm: Vec<[i16; 2]>,
}
impl Default for Audio {
    fn default() -> Self {
        Self {
            mixer: Mixer::default(),
            spu: hp2_potter_actors::sound_spu_device::LogicalSpu::unknown(),
            queued: VecDeque::new(),
            pacing: hp2_potter_actors::sound_native_clock::FunctionalSamplePacing::default(),
            pcm: Vec::new(),
        }
    }
}
impl Audio {
    pub fn vblank(&mut self, lines: u16) -> Result<(), ActorError> {
        let projection = self
            .pacing
            .project(self.mixer.sample_clock(), lines)
            .map_err(|e| error(format!("SLUS SPU cadence {e:?}")))?;
        let count = usize::try_from(projection.target() - projection.current()).map_err(error)?;
        let samples = (0..count)
            .map(|_| self.queued.pop_front().unwrap_or([0; 2]))
            .collect::<Vec<_>>();
        struct Input<'a> {
            samples: &'a [[i16; 2]],
            spu: &'a hp2_potter_actors::sound_spu_device::LogicalSpu,
        }
        impl Bus for Input<'_> {
            fn reg(&self, a: u32) -> u16 {
                self.spu.reg(a)
            }
            fn ram(&self, a: u32) -> u8 {
                self.spu.ram(a)
            }
            fn cd_sample(&self, i: usize) -> [i16; 2] {
                self.samples.get(i).copied().unwrap_or([0; 2])
            }
        }
        self.mixer.render(
            count,
            &Input {
                samples: &samples,
                spu: &self.spu,
            },
            &mut self.pcm,
        );
        self.pacing
            .commit(projection, self.mixer.sample_clock())
            .map_err(|e| error(format!("SLUS SPU cadence {e:?}")))
    }
    pub fn write(&mut self, p: u32, a: u32, v: u16) -> Result<(), ActorError> {
        use hp2_potter_actors::sound_sdk_control::Device as _;
        self.spu
            .write_half(p, a, v)
            .map_err(|e| error(format!("{e:?}")))?;
        self.mixer.write(a, v, &self.spu);
        Ok(())
    }
    pub fn features(&self) -> &hp2_psx_spu::Features {
        self.mixer.features()
    }
}
impl Loader {
    pub(super) fn prepare_movie_screen(&mut self) -> Result<(), ActorError> {
        //100364: configure RGB24, then reset the software buffer index before1011F0.
        self.store(0x1003B8, 0x110F58, 4, 0)?;
        self.view_offset()?;
        self.store(0x1003F8, 0x1110AC, 1, 1)?;
        self.configure_screen(320, 240, None, 3)?;
        Ok(())
    }
    pub(super) fn begin_movie(&mut self) -> Result<Movie, ActorError> {
        self.store(0x100410, 0x1110A8, 4, 0)?;
        self.mark(0x1011F0);
        let file = self
            .disc
            .root_entries()
            .iter()
            .find(|f| f.identifier() == b"EA.STR;1" && !f.is_directory())
            .cloned()
            .ok_or_else(|| error("EA.STR ISO entry missing"))?;
        self.cd.initialize(&mut self.clock, &mut self.memory)?;
        self.cd.ready.clear();
        self.store(0x10125C, 0x11110C, 4, 0)?;
        self.store(0x101264, 0x111108, 4, 90)?;
        let checkpoint = self.allocator.checkpoint();
        for (pc, a, n) in [
            (0x101288, 0x1110B0, 0x25800),
            (0x101298, 0x1110B4, 0x25800),
            (0x1012A8, 0x1110B8, 0x5A00),
            (0x1012BC, 0x1110BC, 0x5A00),
            (0x1012D4, 0x1110F8, 0x24800),
        ] {
            let ptr = self.allocate(n)?;
            self.store(pc, a, 4, ptr)?;
        }
        self.store(0x1012E0, 0x1110EC, 4, 1)?;
        self.store(0x1012E8, 0x1110F0, 4, 0)?;
        self.store(0x100C24, 0x111104, 4, 0)?;
        let table = Table::new(self.source_bytes(0x10E67C, 216)?).map_err(error)?;
        let mut mdec = Mdec::default();
        mdec.command(0x40000001).map_err(error)?;
        mdec.dma0(&self.source_words(0x10FB94, 128)?)
            .map_err(error)?;
        mdec.command(0x60000000).map_err(error)?;
        mdec.dma0(&self.source_words(0x10FC18, 128)?)
            .map_err(error)?;
        //100CA8 initializes the two stripe rectangles and all decoding indices.
        for (pc, a, w, v) in [
            (0x100CB4, 0x1110CE, 2, 240),
            (0x100CBC, 0x1110D6, 2, 240),
            (0x100CD0, 0x1110D2, 2, 256),
            (0x100CDC, 0x1110E0, 2, 24),
            (0x100CEC, 0x1110C8, 2, 0),
            (0x100CF4, 0x1110CA, 2, 0),
            (0x100CFC, 0x1110CC, 2, 480),
            (0x100D04, 0x1110D0, 2, 0),
            (0x100D0C, 0x1110D4, 2, 480),
            (0x100D14, 0x1110DC, 2, 0),
            (0x100D1C, 0x1110DE, 2, 0),
            (0x100D20, 0x1110D8, 4, 0),
            (0x100D24, 0x1110C4, 4, 0),
            (0x100D28, 0x1110C0, 4, 0),
            (0x100D2C, 0x1110E4, 4, 0),
            (0x100D34, 0x1110E2, 2, 240),
        ] {
            self.store(pc, a, w, v)?;
        }
        //1082CC,1083FC,10841C. Only source-consumed CD enable bit is exposed to Mixer.
        // The two optional main-volume stores in10C908 are overwritten by1083FC
        // before a source wait or audible sample; only the final writes survive here.
        self.audio.write(0x10C954, 0x1AA, 0xC001)?;
        for (pc, a) in [
            (0x10C948, 0x1B0),
            (0x10C94C, 0x1B2),
            (0x1083FC, 0x180),
            (0x1083FC, 0x182),
            (0x10841C, 0x1B0),
            (0x10841C, 0x1B2),
        ] {
            self.audio.write(pc, a, 0x3FFF)?;
        }
        let pos = hp2_potter_actors::sound_cd_dispatch::cd_int_to_pos(file.extent_lba());
        for (i, b) in pos.into_iter().enumerate() {
            self.store(
                0x101334 + i as u32 * 8,
                0x1110E8 + i as u32,
                1,
                u32::from(b),
            )?;
        }
        self.cd
            .read(&mut self.clock, &mut self.memory, file.extent_lba(), 21)?;
        self.cd
            .command(&mut self.clock, &mut self.memory, 14, Some(&[0xC0]), false)?;
        self.cd.callback(0x108210)?;
        self.clock.register_dma_callback(3, 0x10D7E8)?;
        self.cd
            .command(&mut self.clock, &mut self.memory, 27, None, false)?;
        Ok(Movie {
            ring: Ring::new(64).map_err(error)?,
            table,
            mdec,
            xa: Decoder::default(),
            checkpoint,
            current: None,
            waiting: None,
            displayed: 0,
            volume: 0x3FFF,
            limit: 90,
        })
    }
    fn source_bytes(&self, a: u32, n: usize) -> Result<&[u8], ActorError> {
        let start = a
            .checked_sub(0x100000)
            .and_then(|a| a.checked_add(0x800))
            .ok_or_else(|| error("SLUS image address"))? as usize;
        self.source
            .get(
                start
                    ..start
                        .checked_add(n)
                        .ok_or_else(|| error("SLUS source size"))?,
            )
            .ok_or_else(|| error("SLUS source truncated"))
    }
    fn source_words(&self, a: u32, n: usize) -> Result<Vec<u32>, ActorError> {
        self.source_bytes(a, n)?
            .chunks_exact(4)
            .map(|b| Ok(u32::from_le_bytes(b.try_into().map_err(error)?)))
            .collect()
    }
    pub(super) fn movie_vblank(&mut self, movie: &mut Movie) -> Result<bool, ActorError> {
        for (_, raw) in std::mem::take(&mut self.cd.ready) {
            let sub = raw.get(16..20).ok_or_else(|| error("EA subheader"))?;
            let mode = *sub.get(2).ok_or_else(|| error("EA submode"))?;
            if mode & 4 != 0 && sub.get(1) == Some(&1) {
                let mut pcm = Vec::new();
                movie
                    .xa
                    .decode(
                        *sub.get(3).ok_or_else(|| error("EA coding"))?,
                        raw.get(24..2328).ok_or_else(|| error("EA XA payload"))?,
                        &mut pcm,
                    )
                    .map_err(error)?;
                self.audio.queued.extend(pcm);
            } else if mode & 8 != 0 {
                movie
                    .ring
                    .push(raw.get(24..2072).ok_or_else(|| error("EA video payload"))?)
                    .map_err(error)?;
            }
        }
        if let Some((next, stop)) = movie.waiting.take() {
            //101458 VSync yielded at the preceding boundary; now present the completed frame.
            let buffer = self.read(0x101464, 0x1110A8, 4)? ^ 1;
            self.store(0x101488, 0x1110A8, 4, buffer)?;
            self.gpu(Operation::DrawEnv(0x111220 + buffer * 92))?;
            self.gpu(Operation::DisplayEnv(0x1111E0 + buffer * 20))?;
            movie.displayed = movie
                .current
                .ok_or_else(|| error("movie current frame missing"))?;
            self.movie_frame = movie.displayed;
            if movie.displayed > movie.limit - 16 {
                movie.volume = movie.volume.wrapping_sub(0x400).max(0);
                self.audio.write(0x101504, 0x1B0, movie.volume as u16)?;
                self.audio.write(0x101504, 0x1B2, movie.volume as u16)?;
                if movie.volume == 0 {
                    self.store(0x1014E8, 0x1110F0, 4, 1)?;
                }
            }
            if stop {
                self.finish_movie(movie)?;
                return Ok(true);
            }
            movie.current = Some(next);
            self.output_movie_frame(movie)?;
        }
        if movie.current.is_none() {
            if let Some((frame, _)) = self.next_movie_frame(movie)? {
                movie.current = Some(frame);
                self.output_movie_frame(movie)?;
            }
        } else if movie.waiting.is_none()
            && let Some((frame, stop)) = self.next_movie_frame(movie)?
        {
            movie.waiting = Some((frame, stop));
        }
        Ok(false)
    }
    fn next_movie_frame(&mut self, movie: &mut Movie) -> Result<Option<(u32, bool)>, ActorError> {
        let Some(frame) = movie.ring.next_frame().map_err(error)? else {
            return Ok(None);
        };
        let number = frame.number;
        let previous = self.read(0x100FE4, 0x11110C, 4)?;
        let stop = number >= movie.limit || number < previous;
        if stop {
            self.store(0x100FFC, 0x1110F0, 4, 1)?;
        }
        self.store(0x101010, 0x11110C, 4, number)?;
        let decoded = movie.table.decode_v2(&frame.payload).map_err(|e| {
            error(format!(
                "frame {number} payload {}: {e}",
                frame.payload.len()
            ))
        })?;
        if frame.size != [320, 240] {
            return Err(error(format!(
                "1011F0 unsupported frame geometry {:?}",
                frame.size
            )));
        }
        let buffer = self.read(0x101084, 0x1110C0, 4)? ^ 1;
        self.store(0x101098, 0x1110C0, 4, buffer)?;
        let base = self.read(0x1010A4, 0x1110B0 + buffer * 4, 4)?;
        self.store(0x1015F8, base, 4, decoded.command)?;
        for (i, w) in decoded.words.into_iter().enumerate() {
            self.store(0x1015F8, base + 4 + (i as u32) * 4, 4, w)?;
        }
        movie.ring.release(&frame).map_err(error)?;
        Ok(Some((number, stop)))
    }
    fn output_movie_frame(&mut self, movie: &mut Movie) -> Result<(), ActorError> {
        let buffer = self.read(0x1013B4, 0x1110C0, 4)?;
        let base = self.read(0x1013C4, 0x1110B0 + buffer * 4, 4)?;
        let command = self.read(0x107CFC, base, 4)?;
        let count = command & 0xFFFF;
        let words = (0..count)
            .map(|i| self.read(0x107CFC, base + 4 + i * 4, 4))
            .collect::<Result<Vec<_>, _>>()?;
        movie
            .mdec
            .command((command & !0x08000000) | 0x02000000)
            .map_err(error)?;
        movie.mdec.dma0(&words).map_err(error)?;
        let output = self.read(0x100DB8, 0x1110D8, 4)?;
        for col in 0..20 {
            // The native DMA1 completion is a device scheduling boundary. Complete an
            // already armed GPU transfer before the next stripe reuses its alternating RAM.
            hp2_potter_actors::startup_graphics_device::Clock::progress_graphics_wait(
                &mut self.clock,
                0x107D78,
            )?;
            let strip = movie.mdec.dma1_rgb24_column(15).map_err(error)?;
            let dma_buffer = self.read(0x100D84, 0x1110C4, 4)?;
            let at = self.read(0x100D98, 0x1110B8 + dma_buffer * 4, 4)?;
            for (i, w) in strip.chunks_exact(4).enumerate() {
                self.store(
                    0x107D78,
                    at + (i as u32) * 4,
                    4,
                    u32::from_le_bytes(w.try_into().map_err(error)?),
                )?;
            }
            self.store(0x100D7C, 0x1110E2, 2, 239)?;
            self.store(0x100D14, 0x1110DC, 2, col * 24)?;
            self.store(0x100D1C, 0x1110DE, 2, output * 256)?;
            self.gpu(Operation::LoadImage {
                rectangle: hp2_potter_actors::startup_gpu_upload::Rectangle::Memory(0x1110DC),
                pixels: at,
            })?;
            self.store(0x100DCC, 0x1110E2, 2, 240)?;
            self.store(0x100DE4, 0x1110C4, 4, dma_buffer ^ 1)?;
        }
        self.gpu(Operation::DrawSync(0))?;
        self.store(0x100F3C, 0x1110D8, 4, output ^ 1)?;
        self.store(0x100F4C, 0x1110E4, 4, 1)?;
        self.store(0x100F58, 0x1110DC, 2, 0)?;
        self.store(0x100F6C, 0x1110DE, 2, (output ^ 1) * 256)?;
        self.store(0x101194, 0x1110E4, 4, 0)
    }
    fn finish_movie(&mut self, movie: &Movie) -> Result<(), ActorError> {
        self.audio.write(0x10152C, 0x1B0, 0)?;
        self.audio.write(0x10152C, 0x1B2, 0)?;
        self.cd
            .command(&mut self.clock, &mut self.memory, 14, Some(&[0x80]), true)?;
        self.clock.register_dma_callback(3, 0)?;
        self.cd.callback(0)?;
        self.cd
            .command(&mut self.clock, &mut self.memory, 9, None, true)?;
        self.cd.ready.clear();
        //100560/1004D4 uses the same inclusive bounded rollback as US.GAM107B8.
        self.allocator.rollback(movie.checkpoint);
        self.store(0x1004FC, 0x111118, 4, self.allocator.state().cursor)?;
        self.store(0x100460, 0x1110AC, 1, 0)?;
        self.configure_screen(512, 240, None, 3)?;
        self.view_offset()?;
        self.screen_next = Some(screen::Next::Image);
        self.phase = Phase::Screen;
        Ok(())
    }
}
