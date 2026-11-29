//! World-position line prefix55FB8..56518. Screen-position lines remain a typed boundary.
use super::*;

/// Original line's endpoint projections and optional completed GP0 packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineSteps {
    /// Position minus signed velocity, doubled when flag10000000 is set.
    pub endpoint: [i32; 3],
    /// Camera-space translations computed before either RTPS.
    pub translations: [[i32; 3]; 2],
    /// Original projected SXY before y scaling.
    pub projected: [u32; 2],
    /// Original SZ3 results.
    pub depths: [u16; 2],
    /// Arithmetic average used for the near test and ordering-table bucket.
    pub depth: i32,
    /// GP0(40/42), or no packet when mean depth is below256.
    pub packet: Option<Packet>,
}

/// Execute the world-position line prefix. `current` is the live draw-pass GTE matrix:
/// emitted lines restore the camera, but near-rejected lines leave the second matrix live.
/// The following point/quad tests still execute; this function does not replace them.
pub fn draw_line(
    index: u16,
    r: &Record,
    view: &View,
    template: [i16; 9],
    current: &mut Matrix,
) -> Result<LineSteps, ActorError> {
    if r.flags & FLAG_SCREEN != 0 {
        return unsupported("screen-position effect line at56054");
    }
    let factor = if r.flags & 0x1000_0000 != 0 { 2 } else { 1 };
    let [x, y, z] = r.position;
    let [vx, vy, vz] = r.velocity.map(|v| i32::from(v).wrapping_mul(factor));
    let endpoint = [x.wrapping_sub(vx), y.wrapping_sub(vy), z.wrapping_sub(vz)];
    let translations = [
        element_translation(current, r.position),
        element_translation(current, endpoint),
    ];
    let s = view.screen;
    let mut g = Gte {
        rt: template,
        ofx: s.ofx,
        ofy: s.ofy,
        h: s.h,
        dqa: s.dqa,
        dqb: s.dqb,
        ..Gte::default()
    };
    let mut projected = [0; 2];
    let mut depths = [0; 2];
    for ((translation, xy), z) in translations.iter().zip(&mut projected).zip(&mut depths) {
        g.tr = *translation;
        g.rtps([0; 3]);
        *xy = g.sxy[2];
        *z = g.sz[3];
    }
    *current = Matrix {
        m: template,
        t: g.tr,
    };
    let [z0, z1] = depths;
    let depth = (i32::from(z0) + i32::from(z1)) >> 1;
    let packet = if depth < 0x100 {
        None
    } else {
        let bucket = if depth >> 5 > 0x100 {
            (depth >> 8) + 0xE0
        } else {
            depth >> 5
        } as u32;
        let [r0, g0, b0] = r.channels.map(u32::from);
        let code = if r.flags & FLAG_OPAQUE != 0 {
            0x40
        } else {
            0x42
        };
        let [a, b] = projected.map(|xy| word(half(xy), five_eighths(high(xy))));
        *current = view.camera;
        Some(Packet {
            bucket,
            face: usize::from(index),
            words: vec![
                0x0300_0000,
                (code << 24) | (b0 << 16) | (g0 << 8) | r0,
                a,
                b,
            ],
        })
    };
    Ok(LineSteps {
        endpoint,
        translations,
        projected,
        depths,
        depth,
        packet,
    })
}
