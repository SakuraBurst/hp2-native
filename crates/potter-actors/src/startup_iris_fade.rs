//! Original32-segment round fade29EAC/2A298 on the current packet and scalar owners.
use crate::{
    ActorError,
    startup_fade_draw::{Call, Owner as DrawOwner},
};

/// Same packet owner plus the source signed sine table718F8.
pub trait Owner: DrawOwner {
    /// Signed halfword selected by the source masked angle.
    fn sine(&mut self, angle: u32) -> Result<i32, ActorError>;
}
fn link(
    o: &mut impl Owner,
    packet: u32,
    ot: u32,
    pcs: [u32; 5],
    tag: Option<u32>,
) -> Result<(), ActorError> {
    let tag = match tag {
        Some(v) => v,
        None => o.read_masked_word(pcs[0], packet, 0xFF000000)?,
    };
    let head = o.read_masked_word(pcs[1], ot, 0xFFFFFF)?;
    o.write(pcs[2], packet, 4, tag | head)?;
    let head = o.read_masked_word(pcs[3], ot, 0xFF000000)?;
    o.write(pcs[4], ot, 4, head | (packet & 0xFFFFFF))
}
fn x(radius: i32, sine: i32) -> u16 {
    let v = radius.wrapping_mul(sine) >> 13;
    v.wrapping_add(v.wrapping_shl(16) >> 17).wrapping_add(256) as u16
}
fn y(radius: i32, sine: i32) -> u16 {
    (radius.wrapping_mul(sine) >> 13).wrapping_add(120) as u16
}
/// Draw the exact flat/Gouraud ring and advance the original transition counter once.
/// `opening` selects2A298; false selects29EAC. Completed stores survive a later error.
pub fn execute(o: &mut impl Owner, opening: bool) -> Result<(), ActorError> {
    let d = if opening { 0x3EC } else { 0 };
    let position = o.read32(0x29EC8 + d, 0x7D14C)? as i32;
    let radius = 256i32.wrapping_sub(position);
    let inner = 192i32.wrapping_sub(position);
    let mut points = Vec::with_capacity(41);
    for i in 0..41u32 {
        let s = o.sine(i.wrapping_mul(128) & 0xFFF)?;
        let c = o.sine(1024u32.wrapping_add(i.wrapping_mul(128)) & 0xFFF)?;
        let outer_x = (s >> 4).wrapping_add((s >> 4) >> 1).wrapping_add(256) as u16;
        let outer_y = (c >> 4).wrapping_add(120) as u16;
        let (ix, iy) = if position < 192 {
            (x(inner, s), y(inner, c))
        } else {
            (256, 120)
        };
        points.push([x(radius, s), y(radius, c), outer_x, outer_y, ix, iy]);
    }
    let index = o.read32(0x29FFC + d, 0x7DB50)?;
    let mut packet = o.read32(0x2A010 + d, 0x7F77Cu32.wrapping_add(index.wrapping_mul(4)))?;
    for i in 0..32usize {
        let a = points
            .get(i)
            .ok_or_else(|| ActorError::Range("iris point".into()))?;
        let b = points
            .get(i + 1)
            .ok_or_else(|| ActorError::Range("iris next point".into()))?;
        o.write(0x2A020 + d, packet.wrapping_add(3), 1, 5)?;
        o.write(0x2A044 + d, packet.wrapping_add(7), 1, 0x2A)?;
        for (pc, offset) in [(0x2A048, 4), (0x2A04C, 5), (0x2A050, 6)] {
            o.write(pc + d, packet.wrapping_add(offset), 1, 255)?;
        }
        let ot = o.read32(0x2A05C + d, 0x7FC00)?;
        for (pc, offset, v) in [
            (0x2A064, 8, a[0]),
            (0x2A070, 10, a[1]),
            (0x2A07C, 12, b[0]),
            (0x2A088, 14, b[1]),
            (0x2A094, 16, a[2]),
            (0x2A0A0, 18, a[3]),
            (0x2A0AC, 20, b[2]),
            (0x2A0B8, 22, b[3]),
        ] {
            o.write(pc + d, packet.wrapping_add(offset), 2, u32::from(v))?;
        }
        link(
            o,
            packet,
            ot,
            [
                0x2A0BC + d,
                0x2A0C0 + d,
                0x2A0D0 + d,
                0x2A0D4 + d,
                0x2A0E4 + d,
            ],
            None,
        )?;
        let gradient = packet.wrapping_add(24);
        o.write(0x2A0EC + d, gradient.wrapping_add(3), 1, 8)?;
        o.write(0x2A0F4 + d, gradient.wrapping_add(7), 1, 0x3A)?;
        for (pc, offset, v) in [
            (0x2A0F8, 4, 255),
            (0x2A0FC, 5, 255),
            (0x2A100, 6, 255),
            (0x2A104, 12, 255),
            (0x2A108, 13, 255),
            (0x2A10C, 14, 255),
            (0x2A110, 20, 0),
            (0x2A114, 21, 0),
            (0x2A118, 22, 0),
            (0x2A11C, 28, 0),
            (0x2A120, 29, 0),
            (0x2A124, 30, 0),
        ] {
            o.write(pc + d, gradient.wrapping_add(offset), 1, v)?;
        }
        let ot = o.read32(0x2A130 + d, 0x7FC00)?;
        let tag = o.read_masked_word(0x2A134 + d, gradient, 0xFF000000)?;
        for (pc, offset, v) in [
            (0x2A138, 8, a[0]),
            (0x2A144, 10, a[1]),
            (0x2A150, 16, b[0]),
            (0x2A15C, 18, b[1]),
            (0x2A168, 24, a[4]),
            (0x2A174, 26, a[5]),
            (0x2A180, 32, b[4]),
            (0x2A18C, 34, b[5]),
        ] {
            o.write(pc + d, gradient.wrapping_add(offset), 2, u32::from(v))?;
        }
        link(
            o,
            gradient,
            ot,
            [
                0x2A134 + d,
                0x2A190 + d,
                0x2A1A0 + d,
                0x2A1A8 + d,
                0x2A1B8 + d,
            ],
            Some(tag),
        )?;
        packet = packet.wrapping_add(60);
    }
    if opening {
        let position = o.read32(0x2A5B4, 0x7D14C)?;
        let step = o.read32(0x2A5B8, 0x7D150)?;
        let position = position.wrapping_sub(step);
        o.write(0x2A5D0, 0x7D14C, 4, position)?;
        if (0u32.wrapping_sub(step.wrapping_mul(2)) as i32) >= position as i32 {
            o.write(0x299B8, 0x7D148, 4, 1)?;
            o.write(0x299C0, 0x7DB58, 4, 0)?;
        }
    } else {
        if o.read32(0x2A1C8, 0x7D148)? == 0 {
            let position = o.read32(0x2A1D8, 0x7D14C)?;
            let step = o.read32(0x2A1DC, 0x7D150)?;
            o.write(0x2A1E8, 0x7D14C, 4, position.wrapping_add(step))?;
        }
        let step = o.read32(0x2A1EC, 0x7D150)?;
        let position = o.read32(0x2A1F0, 0x7D14C)?;
        if (step.wrapping_mul(2).wrapping_add(256) as i32) < position as i32 {
            o.write(0x299D0, 0x7D148, 4, 1)?;
        }
    }
    let pc = if opening { 0x2A5F4 } else { 0x2A220 };
    o.call(Call::Call62A9C {
        pc,
        args: [packet, 0, 1, 0x40, 0],
    })?;
    let d = if opening { 0x3D4 } else { 0 };
    let ot = o.read32(0x2A238 + d, 0x7FC00)?;
    link(
        o,
        packet,
        ot,
        [
            0x2A23C + d,
            0x2A240 + d,
            0x2A254 + d,
            0x2A258 + d,
            0x2A26C + d,
        ],
        None,
    )?;
    let index = o.read32(0x2A274 + d, 0x7DB50)?;
    o.write(
        0x2A284 + d,
        0x7F77Cu32.wrapping_add(index.wrapping_mul(4)),
        4,
        packet.wrapping_add(12),
    )
}
