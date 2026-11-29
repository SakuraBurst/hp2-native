//! Existing fade builders and the reached direct16/opaque11D7C packet path.
use super::*;
use hp2_potter_actors::{startup_draw_mode as mode, startup_fade_draw as draw};
impl Entry<'_> {
    fn masked(&self, pc: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        if (0x7D170..0x7D19C).contains(&a) {
            let b = self.assets.executable.bytes_at(a, 4)?;
            let value = u32::from_le_bytes(b.try_into().map_err(|_| error("menu fade table"))?);
            return Ok(value & m);
        }
        self.a
            .session
            .inspect(|p| p.globals.read_masked_word(pc, a, m))?
    }
    fn link(&mut self, packet: u32, ot: u32, pcs: [u32; 5]) -> Result<(), ActorError> {
        let tag = self.masked(pcs[0], packet, 0xFF000000)?;
        let head = self.masked(pcs[1], ot, 0xFFFFFF)?;
        self.write_mem(pcs[2], packet, 4, tag | head)?;
        let head = self.masked(pcs[3], ot, 0xFF000000)?;
        self.write_mem(pcs[4], ot, 4, head | (packet & 0xFFFFFF))
    }
    pub(super) fn background(&mut self) -> Result<(), ActorError> {
        // Exact27354..27394 arguments. Geometry follows the existing11D7C sprite-strips
        // model; these are its native packet writes, so the ordinary GPU remains the renderer.
        let mut remaining = 512i32;
        let mut x = 0u32;
        let mut tx = 512u32;
        let mut u_base = 512u32;
        while remaining > 0 {
            let index = self.read_mem(0x11E74, 0x7DB50, 4)?;
            let packet = self.read_mem(0x11E84, 0x7F77C + index * 4, 4)?;
            let width = remaining.min(64) as u32;
            for (pc, off, w, v) in [
                (0x11E9C, 3, 1, 4),
                (0x11EA4, 7, 1, 0x64),
                (0x11EA8, 8, 2, x),
                (0x11EB0, 16, 2, width),
                (0x11EB4, 10, 2, 0),
                (0x11EC4, 12, 1, u_base),
                (0x11ED8, 18, 2, 239),
                (0x11EE4, 6, 1, 128),
                (0x11EF0, 5, 1, 128),
                (0x11EF8, 14, 2, 0),
                (0x11EFC, 4, 1, 128),
                (0x11F08, 13, 1, 256),
            ] {
                self.write_mem(pc, packet + off, w, v)?;
            }
            let mut u = u_base & 255;
            while u >= 64 {
                u = u.wrapping_sub(64) & 255;
                self.write_mem(0x11F18, packet + 12, 1, u)?;
            }
            let ot = self.read_mem(0x11F60, 0x7FC00, 4)?;
            self.link(packet, ot, [0x11F64, 0x11F6C, 0x11F7C, 0x11F84, 0x11F94])?;
            let mode_packet = packet + 20;
            mode::execute(self, [mode_packet, 0, 1, 0x110 | ((tx & 0x3FF) >> 6), 0])?;
            x = x.wrapping_add(64);
            remaining -= 64;
            tx = tx.wrapping_add(64);
            let ot = self.read_mem(0x11FF8, 0x7FC00, 4)?;
            self.link(
                mode_packet,
                ot,
                [0x11FFC, 0x12004, 0x12014, 0x12018, 0x12028],
            )?;
            let index = self.read_mem(0x12034, 0x7DB50, 4)?;
            self.write_mem(0x12044, 0x7F77C + index * 4, 4, mode_packet + 12)?;
            u_base = u_base.wrapping_add(64);
        }
        Ok(())
    }
}
impl draw::Owner for Entry<'_> {
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read_mem(p, a, 4)
    }
    fn read_masked_word(&mut self, p: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.masked(p, a, m)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, c: draw::Call) -> Result<(), ActorError> {
        let draw::Call::Call62A9C { args, .. } = c;
        mode::execute(self, args)
    }
}
impl mode::Owner for Entry<'_> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read_mem(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read_mem(p, a, 2).map(|v| v as u16)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
}
impl hp2_potter_actors::startup_iris_fade::Owner for Entry<'_> {
    fn sine(&mut self, angle: u32) -> Result<i32, ActorError> {
        Ok(i32::from(
            self.assets
                .executable
                .i16_at(0x718F8 + (angle & 0xFFF) * 2)?,
        ))
    }
}
