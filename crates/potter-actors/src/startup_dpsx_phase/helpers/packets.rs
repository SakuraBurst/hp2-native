use super::*;
impl<O: Owner> Walk<'_, O> {
    pub(super) fn environment_packets(&mut self, environment: u32) -> Result<(), ActorError> {
        // The source LWL/LWR pair addresses the same aligned four-byte constant. Keep both reads.
        let _ = self.r(0x4C38C, 0x7D910)?;
        let color = self.r(0x4C390, 0x7D910)?;
        for (pc, address, value) in [
            (0x4C3A4, 0x80338, 0x7D000),
            (0x4C3AC, 0x80340, 0x7D000),
            (0x4C3B4, 0x7F3E0, 0x7D000),
            (0x4C3BC, 0x803F8, 0),
            (0x4C3C4, 0x7F284, 0),
            (0x4C3CC, 0x8033C, 0x7D000),
            (0x4C3D4, 0x80344, 0x7D000),
            (0x4C3DC, 0x7F3E4, 0x7D000),
        ] {
            self.w(pc, address, value)?;
        }
        let mut copied = false;
        for buffer in 0..2u32 {
            let mesh = self.r(0x4C3F4, add(environment, 0x24))?;
            let mut count = self.r(0x4C400, add(mesh, 0x54))?;
            let mut packet = self.r(0x4C404, add(0x7F3F4, mul(buffer, 4)))?;
            let mut index = 0;
            while index < count {
                let faces = self.r(0x4C420, add(mesh, 0x58))?;
                let face = add(faces, mul(index, 20));
                let flags = self.h(0x4C42C, add(face, 0x12))?;
                if flags & 0x800 != 0 {
                    let material = self.h(0x4C440, add(face, 0x10))?;
                    let table = self.r(0x4C454, 0x80358)?;
                    let texture = add(table, mul(material, 12));
                    let first = self.b(0x4C460, texture)?;
                    let second = self.b(0x4C464, add(texture, 4))?;
                    if (first as i32 - second as i32).abs() < 2 {
                        if !copied {
                            copied = true;
                            self.copy_environment_texture(texture)?;
                        }
                        let page = self.h(0x4C52C, add(texture, 6))?;
                        for (pc, offset, value) in [
                            (0x4C534, 11, 0xE1),
                            (0x4C538, 9, 0xE1),
                            (0x4C540, 10, 1),
                            (0x4C544, 8, 6),
                            (0x4C548, 4, 1),
                            (0x4C54C, 5, 0xE6),
                            (0x4C550, 0, 6),
                            (0x4C554, 1, 0xE6),
                        ] {
                            self.sb(pc, add(texture, offset), value)?;
                        }
                        self.sh(0x4C55C, add(texture, 6), page | 0x1F)?;
                    }
                    for (read, source, write, target) in [
                        (0x4C560, 6, 0x4C568, 0x16),
                        (0x4C56C, 2, 0x4C574, 0xE),
                        (0x4C578, 0, 0x4C580, 0xC),
                        (0x4C584, 4, 0x4C58C, 0x14),
                        (0x4C590, 8, 0x4C598, 0x1C),
                        (0x4C59C, 10, 0x4C5A4, 0x24),
                    ] {
                        let value = self.h(read, add(texture, source))?;
                        self.sh(write, add(packet, target), value)?;
                    }
                    self.sb(0x4C5B0, add(packet, 3), 9)?;
                    self.w(0x4C5B8, add(packet, 4), color)?;
                    self.sb(0x4C5C0, add(packet, 7), 0x2C)?;
                } else {
                    let material = self.h(0x4C5C4, add(face, 0x10))?;
                    let table = self.r(0x4C5D8, 0x80358)?;
                    let texture = add(table, mul(material, 12));
                    for (read, source, write, target) in [
                        (0x4C5E4, 6, 0x4C5EC, 0x16),
                        (0x4C5F0, 2, 0x4C5F8, 0xE),
                        (0x4C5FC, 8, 0x4C604, 0xC),
                        (0x4C608, 10, 0x4C610, 0x14),
                        (0x4C614, 4, 0x4C61C, 0x1C),
                    ] {
                        let value = self.h(read, add(texture, source))?;
                        self.sh(write, add(packet, target), value)?;
                    }
                    self.sb(0x4C628, add(packet, 3), 7)?;
                    self.w(0x4C630, add(packet, 4), color)?;
                    self.sb(0x4C634, add(packet, 7), 0x24)?;
                }
                packet = add(packet, 0x34);
                count = self.r(0x4C644, add(mesh, 0x54))?;
                index = add(index, 1);
            }
        }
        Ok(())
    }
    fn copy_environment_texture(&mut self, texture: u32) -> Result<(), ActorError> {
        let page = self.h(0x4C4A0, add(texture, 6))?;
        let x_page = (page & 0xF) << 6;
        let y_page = (page << 4) & 0x100;
        for y in 0..8 {
            for x in 0..8 {
                let sx = self.b(0x4C4BC, add(texture, 4))?;
                let sy = self.b(0x4C4CC, add(texture, 5))?;
                let rectangle = [add(sx, x_page) as u16, add(sy, y_page) as u16, 1, 1];
                self.c(0x4C4E4, Operation::DrawSync(0))?;
                self.c(
                    0x4C4F4,
                    Operation::MoveImage(rectangle, x + 0x3C0, y + 0x1E0),
                )?;
                self.c(0x4C4FC, Operation::DrawSync(0))?;
            }
        }
        Ok(())
    }
}
