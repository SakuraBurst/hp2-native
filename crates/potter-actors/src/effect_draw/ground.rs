//! Ground-plane textured quads of56BC8..570BC; every exit joins the camera restore at578BC.
use super::*;

pub(super) fn draw(
    index: u16,
    r: &Record,
    inputs: &Inputs,
    current: &mut Matrix,
) -> Result<(Steps, Outcome), ActorError> {
    let texture = source_half(r, r.cycle)
        .ok_or_else(|| ActorError::Range("56B6C ground texture cycle".into()))?;
    let record = inputs.textures.record(u32::from(texture))?;
    let scale = (r.h38 >> 4) as i16;
    let tpage = (((record.words[1] >> 16) & 0x9F) | ((r.flags >> 16) & 0x60)) as u16;
    //56BCC..56CAC: signed magnitude high/low split, MVMVA sf=0 and sf=1 with TR.
    let translation = element_translation(current, r.position);
    //56CB0..56D40: the second template has its XZ entries replaced by sin/cos * scale.
    let angle = i32::from(r.h3c);
    let cosine = inputs
        .tables
        .sin(angle.wrapping_add(0x400))
        .wrapping_mul(i32::from(scale))
        >> 12;
    let sine = inputs.tables.sin(angle).wrapping_mul(i32::from(scale)) >> 12;
    let mut local = inputs.shapes.rotation;
    for (i, entry) in local.iter_mut().enumerate() {
        *entry = match i {
            0 | 8 => sine as i16,
            2 => cosine.wrapping_neg() as i16,
            4 => scale,
            6 => cosine as i16,
            _ => *entry,
        };
    }
    //56D44..56DDC: transform each local column by the live camera RT; store saturated IR.
    let mut g = Gte {
        rt: current.m,
        ..Gte::default()
    };
    let [a, b, c, d, e, f, h, i, j] = local;
    let mut rotation = [0; 9];
    for (column, vector) in [[a, d, h], [b, e, i], [c, f, j]].into_iter().enumerate() {
        g.ir = vector;
        g.mvmva_rt_ir(true);
        for (entry, value) in rotation.iter_mut().skip(column).step_by(3).zip(g.ir) {
            *entry = value;
        }
    }
    let matrix = Matrix {
        m: rotation,
        t: translation,
    };
    let s = inputs.view.screen;
    g = Gte {
        rt: matrix.m,
        tr: matrix.t,
        ofx: s.ofx,
        ofy: s.ofy,
        h: s.h,
        dqa: s.dqa,
        dqb: s.dqb,
        ..Gte::default()
    };
    let [c0, c1, c2, c3] = inputs.shapes.ground_corners;
    g.v = [c0, c1, c2];
    g.rtpt();
    let [xy0, xy1, xy2] = g.sxy;
    let [_, z0, z1, z2] = g.sz;
    g.rtps(c3);
    let corners = [xy0, xy1, xy2, g.sxy[2]];
    let depth = ((u32::from(z0) + u32::from(z1) + u32::from(z2) + u32::from(g.sz[3])) >> 2) as u16;
    *current = inputs.view.camera;
    let mut steps = Steps {
        texture,
        record,
        scale,
        tpage,
        matrix,
        corner3: corners[3],
        depth,
        corners,
        clip: 0,
        rotated: corners,
        scaled: [0; 4],
    };
    if depth < 0x100 {
        return Ok((steps, Outcome::Near));
    }
    //56EC4..56F84: scale signed Y halfwords before testing all four screen sides.
    let scaled = corners.map(|xy| word(half(xy), five_eighths(high(xy))));
    let mut clip = 0;
    for xy in scaled {
        let (x, y) = (half(xy), high(xy));
        if x < 0 {
            clip += 1;
        }
        if x >= 512 {
            clip += 0x10;
        }
        if y < 0 {
            clip += 0x100;
        }
        if y >= 384 {
            clip += 0x1000;
        }
    }
    steps.scaled = scaled;
    steps.clip = clip;
    if clip & 0x4444 != 0 {
        return Ok((steps, Outcome::Outside));
    }
    let z = u32::from(depth);
    let bucket = if z >> 5 > 0x100 {
        (z >> 8) + 0xE0
    } else {
        z >> 5
    };
    let code = if r.flags & FLAG_OPAQUE != 0 {
        0x2C
    } else {
        0x2E
    };
    let [red, green, blue] = r.channels.map(u32::from);
    let [w0, w1, w2] = record.words;
    Ok((
        steps,
        Outcome::Drawn(Packet {
            bucket,
            face: usize::from(index),
            words: vec![
                0x0900_0000,
                (code << 24) | (blue << 16) | (green << 8) | red,
                scaled[0],
                (w1 & 0xFFFF) | (w0 & 0xFFFF0000),
                scaled[1],
                (w0 & 0xFFFF) | (u32::from(tpage) << 16),
                scaled[2],
                w2 >> 16,
                scaled[3],
                w2 & 0xFFFF,
            ],
        }),
    ))
}
