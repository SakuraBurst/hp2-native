//! Source `5A280..5A3F8`: alternate loading progress over the outgoing double buffer.
use crate::{ActorError, startup_draw_mode, startup_frame_packets::GenericOwner};
struct DrawMode<'a, T>(&'a mut T);
impl<T: GenericOwner> startup_draw_mode::Owner for DrawMode<'_, T> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.0.read8(p, a)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.0.read16(p, a)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.write(p, a, w, v)
    }
}
fn link(o: &mut impl GenericOwner, packet: u32, ot: u32, pcs: [u32; 5]) -> Result<(), ActorError> {
    let high = o.read_masked_word(pcs[0], packet, 0xFF000000)?;
    let next = o.read_masked_word(pcs[1], ot, 0xFFFFFF)?;
    o.write(pcs[2], packet, 4, (high & 0xFF000000) | (next & 0xFFFFFF))?;
    let high = o.read_masked_word(pcs[3], ot, 0xFF000000)?;
    o.write(pcs[4], ot, 4, (high & 0xFF000000) | (packet & 0xFFFFFF))
}
/// Emits the source subtractive quad on counts 0/1 modulo 4 and always advances `7F778`.
pub fn execute(o: &mut impl GenericOwner) -> Result<(), ActorError> {
    let count = u32::from(o.read8(0x5A284, 0x7F774)?).wrapping_add(1);
    o.write(0x5A2AC, 0x7F774, 1, count)?;
    if count & 3 < 2 {
        let index = o.read32(0x5A2DC, 0x7DB50)?;
        let pointer = 0x7F77Cu32.wrapping_add(index.wrapping_mul(4));
        let p = o.read32(0x5A2EC, pointer)?;
        for (pc, offset, width, value) in [
            (0x5A2F4, 3, 1, 5),
            (0x5A2FC, 7, 1, 0x2A),
            (0x5A304, 0x14, 2, 511),
            (0x5A308, 0xC, 2, 511),
            (0x5A310, 0x16, 2, 240),
            (0x5A314, 0x12, 2, 240),
            (0x5A31C, 4, 1, 0),
            (0x5A320, 5, 1, 0),
            (0x5A324, 6, 1, 8),
            (0x5A338, 0x10, 2, 0),
            (0x5A33C, 8, 2, 0),
            (0x5A340, 0xE, 2, 0),
            (0x5A344, 0xA, 2, 0),
        ] {
            o.write(pc, p.wrapping_add(offset), width, value)?;
        }
        let ot = o.read32(0x5A32C, 0x7FC00)?;
        link(o, p, ot, [0x5A330, 0x5A348, 0x5A358, 0x5A35C, 0x5A36C])?;
        startup_draw_mode::execute(&mut DrawMode(o), [p.wrapping_add(0x18), 0, 1, 0x40, 0])?;
        let ot = o.read32(0x5A380, 0x7FC00)?;
        link(
            o,
            p.wrapping_add(0x18),
            ot,
            [0x5A384, 0x5A388, 0x5A398, 0x5A39C, 0x5A3AC],
        )?;
        let index = o.read32(0x5A3B4, 0x7DB50)?;
        o.write(
            0x5A3C4,
            0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
            4,
            p.wrapping_add(0x24),
        )?;
    }
    let count = u32::from(o.read16(0x5A3CC, 0x7F778)?).wrapping_add(1);
    o.write(0x5A3F0, 0x7F778, 2, count)
}
