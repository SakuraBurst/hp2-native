//! World-position4000 branch5652C..56B60. The source projects a zero vector at the
//! translated position; size is a screen-space nibble, independent of projected depth.
use super::*;
/// Actual values and optional extra62A9C packet of a world-position point record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointSteps {
    /// Actual translation/matrix used for RTPS.
    pub matrix: Matrix,
    /// SXY before the source y conversion.
    pub projected: u32,
    /// Actual SZ3 used by the near test and bucket.
    pub depth: u16,
    /// Arithmetic y*5/8 conversion, with signed-halfword truncation.
    pub center: u32,
    /// Unsigned h38>>12, the source rectangle size.
    pub size: u16,
    /// Separate packet linked after a semi-transparent even-size rectangle.
    /// OT head insertion executes this before that rectangle.
    pub draw_mode: Option<Packet>,
}
/// Execute5652C after the caller's mark/point gates. Screen-position input remains unsupported.
/// Every supported exit restores the original camera for the next record.
pub fn draw_point(
    index: u16,
    r: &Record,
    view: &View,
    template: [i16; 9],
    current: &mut Matrix,
) -> Result<(PointSteps, Outcome), ActorError> {
    if r.flags & FLAG_SCREEN != 0 {
        return unsupported("screen-position4000 effect at56544");
    }
    let matrix = Matrix {
        m: template,
        t: element_translation(current, r.position),
    };
    let s = view.screen;
    let mut g = Gte {
        rt: matrix.m,
        tr: matrix.t,
        ofx: s.ofx,
        ofy: s.ofy,
        h: s.h,
        dqa: s.dqa,
        dqb: s.dqb,
        ..Gte::default()
    };
    g.rtps([0; 3]);
    let projected = g.sxy[2];
    let depth = g.sz[3];
    let size = r.h38 >> 12;
    let mut steps = PointSteps {
        matrix,
        projected,
        depth,
        center: 0,
        size,
        draw_mode: None,
    };
    // Every point exit restores the original camera at56B14 or578BC, including near rejection.
    *current = view.camera;
    if depth < 0x100 {
        return Ok((steps, Outcome::Near));
    }
    let (x, y) = (half(projected), five_eighths(high(projected)));
    steps.center = word(x, y);
    if !(0..512).contains(&x) || !(0..384).contains(&y) {
        return Ok((steps, Outcome::Outside));
    }
    let z = u32::from(depth);
    let bucket = if z >> 5 > 0x100 {
        (z >> 8) + 0xE0
    } else {
        z >> 5
    };
    let [red, green, blue] = r.channels.map(u32::from);
    let color = red | (green << 8) | (blue << 16);
    let opaque = r.flags & FLAG_OPAQUE != 0;
    let words = if size & 1 != 0 {
        let code = if opaque { 0x28 } else { 0x2A };
        let n = i32::from(size);
        vec![
            0x0500_0000,
            (code << 24) | color,
            word(x, y),
            word(x + n, y),
            word(x, y + n),
            word(x + n, y + n),
        ]
    } else {
        let code = if opaque { 0x60 } else { 0x62 };
        if !opaque {
            steps.draw_mode = Some(Packet {
                bucket,
                face: usize::from(index),
                words: vec![0x0200_0000, 0xE100_0328, 0],
            });
        }
        vec![
            0x0300_0000,
            (code << 24) | color,
            word(x, y),
            u32::from(size) | (u32::from(size) << 16),
        ]
    };
    Ok((
        steps,
        Outcome::Drawn(Packet {
            bucket,
            face: usize::from(index),
            words,
        }),
    ))
}
