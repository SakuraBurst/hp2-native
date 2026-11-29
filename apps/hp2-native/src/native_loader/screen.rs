//! Source101C94 display construction and the loader's initial clear/pad prefix.
use super::*;
pub(super) enum Next {
    Initialize,
    Movie,
    Image,
}
impl Loader {
    pub(super) fn view_offset(&mut self) -> Result<(), ActorError> {
        hp2_potter_actors::startup_view_offset::execute(
            hp2_potter_actors::startup_view_offset::LOADER,
            |p, a, v| {
                if let Some(v) = v {
                    self.store(p, a, 2, v).map(|()| 0)
                } else {
                    self.read(p, a, 2)
                }
            },
        )
    }

    pub(super) fn configure_screen(
        &mut self,
        width: u16,
        height: u16,
        background: Option<u32>,
        mode: u32,
    ) -> Result<(), ActorError> {
        self.gpu(Operation::Reset(mode))?;
        self.gpu(Operation::DisplayMask(0))?;
        self.gpu(Operation::DiagnosticLevel(0))?;
        let other = if height == 480 { 0 } else { 256 };
        self.gpu(Operation::InitDrawEnv([
            0x111220,
            0,
            0,
            u32::from(width),
            u32::from(height),
        ]))?;
        self.gpu(Operation::InitDisplayEnv([
            0x1111E0,
            0,
            other,
            u32::from(width),
            u32::from(height),
        ]))?;
        self.gpu(Operation::InitDrawEnv([
            0x11127C,
            0,
            other,
            u32::from(width),
            u32::from(height),
        ]))?;
        self.gpu(Operation::InitDisplayEnv([
            0x1111F4,
            0,
            0,
            u32::from(width),
            u32::from(height),
        ]))?;
        for (packet, rectangle) in [(0x111208, 0x111220), (0x111214, 0x11127C)] {
            self.gpu(Operation::AreaPacket { packet, rectangle })?;
        }
        for (packet, coordinates) in [(0x1111C8, 0x111228), (0x1111D4, 0x111284)] {
            self.gpu(Operation::OffsetPacket {
                packet,
                coordinates,
            })?;
        }
        for (pc, a) in [
            (0x101DC4, 0x111200),
            (0x101DC8, 0x1111EC),
            (0x101DCC, 0x111202),
            (0x101DD0, 0x1111EE),
        ] {
            self.store(pc, a, 2, 256)?;
        }
        for (pc, source, dest) in [
            (0x101DD4, 0x1110A0, 0x1111FC),
            (0x101DD8, 0x1110A0, 0x1111E8),
            (0x101DDC, 0x1110A4, 0x1111FE),
            (0x101DE0, 0x1110A4, 0x1111EA),
        ] {
            let v = self.read(pc - 0x20, source, 2)?;
            self.store(pc, dest, 2, v)?;
        }
        let rgb24 = self.read(0x101DBC, 0x1110AC, 1)?;
        for (pc, a) in [(0x101DE4, 0x111205), (0x101DE8, 0x1111F1)] {
            self.store(pc, a, 1, rgb24)?;
        }
        hp2_potter_actors::startup_graphics_setup::select_color_111e0(
            &mut Color(profile::View(&mut self.memory)),
            background.unwrap_or(0),
        )?;
        let buffer = self.read(0x101DF4, 0x1110A8, 4)?;
        self.gpu(Operation::DrawEnv(0x111220 + buffer * 92))?;
        self.gpu(Operation::DisplayEnv(0x1111E0 + buffer * 20))?;
        self.clear_ot()?;
        hp2_potter_actors::startup_frame_packets::present_before_wait(
            &mut Present(self),
            hp2_potter_actors::startup_frame_packets::SLUS_PRESENT,
        )
    }
    pub(super) fn complete_screen(&mut self) -> Result<(), ActorError> {
        hp2_potter_actors::startup_frame_packets::present_after_wait(
            &mut Present(self),
            hp2_potter_actors::startup_frame_packets::SLUS_PRESENT,
        )?;
        self.gpu(Operation::DrawOt(
            self.read(0x101BA8, 0x1111BC, 4)?.wrapping_add(0xFFC),
        ))?;
        self.gpu(Operation::DrawSync(0))?;
        self.gpu(Operation::ClearImage {
            rectangle: hp2_potter_actors::startup_gpu_upload::Rectangle::Local([0, 0, 1024, 512]),
            color: [0; 3],
            high_bit: true,
        })?;
        self.gpu(Operation::DrawSync(0))?;
        self.gpu(Operation::DisplayMask(1))
    }
    fn clear_ot(&mut self) -> Result<(), ActorError> {
        let index = self.read(0x101B3C, 0x111098, 4)? ^ 1;
        self.store(0x101B4C, 0x111098, 4, index)?;
        let ot = 0x111370 + index * 4096;
        self.gpu(Operation::ClearOt { ot, length: 1024 })?;
        self.store(0x101B74, 0x1111BC, 4, ot)?;
        let packets = self.read(0x101B84, 0x1111C0 + index * 4, 4)?;
        self.store(0x101B8C, 0x1111B4 + index * 4, 4, packets)
    }
    pub(super) fn clear_vram(&mut self) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_graphics_device::Memory as _;
        // Offsets are indices in this native caller-local object, not an invented guest SP.
        // It is retained through100108 DrawSync, so queued packets cannot outlive it.
        let mut local = Local {
            source: profile::View(&mut self.memory),
            bytes: [None; 0xA8],
        };
        let graphics = &mut self.cd.graphics;
        let clock = &mut self.clock;
        graphics.execute_source(
            &mut local,
            clock,
            Operation::ClearImage {
                rectangle: hp2_potter_actors::startup_gpu_upload::Rectangle::Local([
                    0, 0, 1023, 511,
                ]),
                color: [0; 3],
                high_bit: false,
            },
        )?;
        graphics.execute_source(
            &mut local,
            clock,
            Operation::InitDrawEnv([0x20, 0, 0, 1024, 512]),
        )?;
        local.write(0x1000AC, 0x37, 1, 1)?;
        local.write(0x1000B4, 0x38, 1, 0)?;
        graphics.execute_source(&mut local, clock, Operation::DrawEnv(0x20))?;
        for (pc, a, w, v) in [
            (0x1000C4, 0x83, 1, 3),
            (0x1000CC, 0x87, 1, 0x40),
            (0x1000D0, 0x84, 1, 0),
            (0x1000D4, 0x85, 1, 0),
            (0x1000D8, 0x86, 1, 0),
            (0x1000DC, 0x88, 2, 0),
            (0x1000E0, 0x8A, 2, 511),
            (0x1000E4, 0x8C, 2, 1023),
            (0x1000EC, 0x8E, 2, 511),
        ] {
            local.write(pc, a, w, v)?;
        }
        graphics.execute_source(&mut local, clock, Operation::DrawPrimitive(0x80))?;
        for (pc, a, v) in [
            (0x1000F4, 0x88, 1023),
            (0x1000F8, 0x8A, 0),
            (0x1000FC, 0x8C, 1023),
            (0x100104, 0x8E, 511),
        ] {
            local.write(pc, a, 2, v)?;
        }
        graphics.execute_source(&mut local, clock, Operation::DrawPrimitive(0x80))?;
        graphics.execute_source(&mut local, clock, Operation::DrawSync(0))?;
        graphics.execute_source(
            &mut local,
            clock,
            Operation::InitDrawEnv([0x20, 1024, 512, 0, 0]),
        )?;
        graphics.execute_source(&mut local, clock, Operation::DrawEnv(0x20))?;
        Ok(())
    }
    pub(super) fn initialize_pad(&mut self) -> Result<(), ActorError> {
        //1023D4: caller-owned controller records; BIOS PAD transport is a native service.
        for (pc, a, width, value) in [
            (0x102410, 0x11133A, 1, 16),
            (0x102418, 0x111306, 1, 0),
            (0x10241C, 0x11130A, 1, 127),
            (0x102420, 0x11133E, 1, 0),
        ] {
            self.store(pc, a, width, value)?;
        }
        for base in [0x1112D8, 0x11130C] {
            for (pc, off, v) in [
                (0x102424, 0x2C, 1),
                (0x102428, 0x2D, 1),
                (0x10242C, 0x32, 127),
                (0x102430, 0x26, 0),
                (0x102434, 0x27, 0),
                (0x102438, 0x2F, 0),
                (0x10243C, 0x30, 0),
                (0x102440, 0x31, 0),
            ] {
                self.store(pc, base + off, 1, v)?;
            }
        }
        Ok(())
    }
}

// The shared SDK sees scoped native packet indices here. They never enter SLUS RAM or a snapshot.
struct Local<'a> {
    source: profile::View<'a>,
    bytes: [Option<u8>; 0xA8],
}
impl hp2_potter_actors::startup_graphics_device::Memory for Local<'_> {
    fn read(&self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if a >= 0xA8 {
            return self.source.read(pc, a, w);
        }
        let mut value = 0;
        for i in 0..u32::from(w) {
            let byte = self
                .bytes
                .get((a + i) as usize)
                .copied()
                .flatten()
                .ok_or_else(|| error(format!("local read {pc:x}/{a:x}/{w}")))?;
            value |= u32::from(byte) << (i * 8);
        }
        Ok(value)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if a >= 0xA8 {
            return self.source.write(pc, a, w, v);
        }
        for i in 0..u32::from(w) {
            *self
                .bytes
                .get_mut((a + i) as usize)
                .ok_or_else(|| error("local store bounds"))? = Some((v >> (i * 8)) as u8);
        }
        Ok(())
    }
    fn bytes(&self, a: u32) -> [Option<u8>; 4] {
        if a >= 0xA8 {
            return self.source.bytes(a);
        }
        std::array::from_fn(|i| self.bytes.get(a as usize + i).copied().flatten())
    }
    fn retire(&mut self, a: u32, w: u8) {
        if a >= 0xA8 {
            self.source.retire(a, w);
        } else {
            for i in 0..u32::from(w) {
                if let Some(b) = self.bytes.get_mut((a + i) as usize) {
                    *b = None;
                }
            }
        }
    }
}

struct Color<'a>(profile::View<'a>);
impl hp2_potter_actors::startup_graphics_setup::Owner for Color<'_> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        use hp2_potter_actors::startup_graphics_device::Memory as _;
        self.0.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        use hp2_potter_actors::startup_graphics_device::Memory as _;
        self.0.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        use hp2_potter_actors::startup_graphics_device::Memory as _;
        self.0.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_graphics_device::Memory as _;
        self.0.write(p, a, w, v)
    }
    fn call(
        &mut self,
        call: hp2_potter_actors::startup_graphics_setup::Call,
    ) -> Result<u32, ActorError> {
        Err(error(format!("SLUS background unexpected call{call:?}")))
    }
}

struct Present<'a>(&'a mut Loader);
impl hp2_potter_actors::startup_frame_packets::GenericOwner for Present<'_> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.0.read(profile::source_pc(p), a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.0.read(profile::source_pc(p), a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.0.read(profile::source_pc(p), a, 4)
    }
    fn read_masked_word(&mut self, p: u32, a: u32, mask: u32) -> Result<u32, ActorError> {
        let mut value = 0;
        for i in 0..4 {
            if mask & (255 << (i * 8)) != 0 {
                value |= self.0.read(profile::source_pc(p), a + i, 1)? << (i * 8);
            }
        }
        Ok(value & mask)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.store(profile::source_pc(p), a, w, v)
    }
    fn call(
        &mut self,
        call: hp2_potter_actors::startup_frame_packets::Call,
    ) -> Result<(), ActorError> {
        use hp2_potter_actors::startup_frame_packets::Call;
        match call {
            Call::DisplayEnv5EC38 { display, .. } => self.0.gpu(Operation::DisplayEnv(display)),
            Call::Call5E760 {
                record,
                red,
                green,
                blue,
            } => self.0.gpu(Operation::ClearImage {
                rectangle: hp2_potter_actors::startup_gpu_upload::Rectangle::Memory(record),
                color: [u32::from(red), u32::from(green), u32::from(blue)],
                high_bit: false,
            }),
            _ => Err(error(format!("SLUS present unexpected call{call:?}"))),
        }
    }
}
