//! The pose of a keyframed actor (task 015): `fn_000236FC`, which the actor draw of `fn_00020270`
//! calls (`0x000210E8`) for an animation record with keys (`[rec+0x20] != 0`, `[rec+0x2C] != 1`),
//! writing one 0x18-byte segment matrix per segment to `0x0007FC04`.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | keys around the frame: the last key with key frame `<=` frame, the next key, the factor `((f - f0) << 12) / (f1 - f0)` | `fn_00059C50`, `fn_00059AC8` | [`keys_around`] |
//! | the secondary animation of the block `[obj+0x144]` (`+0x10` record, `+0x14` frame, `+0x1C` weight) | `0x0002373C..0x000237B0` | [`pose`] |
//! | per segment: the key entries or their interpolation; with a secondary weight `0 < w < 0x1000` both interpolations and their blend; `w == 0x1000` the secondary alone | `0x0002397C..0x00023C04` | [`pose`] |
//! | interpolation of two entries: copy for `t == 0`, else rotation `fn_0005BA88` and translation `fn_00059B18` | `fn_00059B98` | [`interpolate`] |
//! | rotation: `MVMVA` dot product with a sign test, `GPF`/`GPL` weighted sum | `fn_0005BA88` | [`blend_rotation`] |
//! | rotation halfwords to a 3 x 3 matrix with `SQR`, `GPF` | `fn_0005B908` | [`rotation_matrix`] |
//!
//! The overlay `[sec+0]` selects segments through `[sec+0xC]` and aligns the translation of the
//! anchor segment `[obj+0x155]` with the main animation (`0x000237D4..0x00023950`).
//! `0x000210C0` uses the loaded per-frame matrices when the record has no keys or sets mode 1.
//! The GTE work registers the routines leave behind are not state of the slice: every value that
//! reaches the pose is a register the routine itself sets, with one exception kept as the guest has
//! it: the third `IR` of the last `GPF` of [`rotation_matrix`] is the saturated product of the one
//! before it.

use hp2_potter_static_world::dpsx::{AnimationRecord, SegmentKey};
use hp2_potter_static_world::gte::{Gte, MvmvaMatrix, MvmvaTranslation, MvmvaVector};

use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, unsupported};

pub mod presentation;

/// One segment matrix of the pose (the 0x18 bytes at `0x0007FC04 + 0x18 * i`): rotation
/// (`+0..+0x11`) and translation halfwords (`+0x12..+0x16`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentMatrix {
    /// Row-major rotation.
    pub rotation: [i16; 9],
    /// Translation.
    pub translation: [i16; 3],
}

impl SegmentMatrix {
    /// The 0x18 bytes as the guest stores them.
    pub fn to_bytes(&self) -> [u8; 0x18] {
        let mut out = [0u8; 0x18];
        let halves = self.rotation.iter().chain(self.translation.iter());
        for (o, h) in out.chunks_exact_mut(2).zip(halves) {
            o.copy_from_slice(&h.to_le_bytes());
        }
        out
    }
}

/// The animation records of the chunk with keys, by `DPSX` offset.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Animations {
    records: std::collections::BTreeMap<u32, AnimationRecord>,
}

impl Animations {
    /// The records of a decoded chunk.
    pub fn new(records: &[AnimationRecord]) -> Self {
        Self {
            records: records
                .iter()
                .map(|r| (r.range.start as u32, r.clone()))
                .collect(),
        }
    }

    /// The record at `DPSX` offset `offset`.
    pub fn at(&self, offset: u32) -> Result<&AnimationRecord, ActorError> {
        self.records.get(&offset).ok_or_else(|| {
            ActorError::Range(format!(
                "DPSX offset {offset:#x} is not a 0x30 record of the chunk"
            ))
        })
    }
}

/// The key blocks around `frame` (`fn_00059C50`): index of the last key with key frame `<= frame`
/// (walking down from the last key), the index of the key after it (`None` for the last key) and
/// the factor `fn_00059AC8` (`0` for an exact key or without a next key).
pub fn keys_around(
    rec: &AnimationRecord,
    frame: u32,
) -> Result<(usize, Option<usize>, i16), ActorError> {
    let mut i = rec.keys.len();
    let mut next = None;
    let kf = loop {
        let k = i
            .checked_sub(1)
            .ok_or_else(|| ActorError::Range(format!("frame {frame} before the first key")))?;
        let f = u32::from(rec.keys.get(k).map_or(0, |b| b.frame));
        if frame >= f {
            i = k;
            break f;
        }
        next = Some(k);
        i = k;
    };
    if kf == frame {
        return Ok((i, next, 0));
    }
    let Some(n) = next else {
        return Ok((i, None, 0));
    };
    let f1 = u32::from(rec.keys.get(n).map_or(0, |b| b.frame));
    let num = (frame.wrapping_sub(kf) as i32).wrapping_shl(12);
    let den = f1.wrapping_sub(kf) as i32;
    let q = num
        .checked_div(den)
        .ok_or_else(|| ActorError::Range("key factor division (fn_00059AC8)".into()))?;
    Ok((i, Some(n), q as i16))
}

/// `fn_00059B18`: the translation halfwords of `a` moved toward `b` by `t / 4096`.
fn lerp_translation(a: &SegmentKey, b: &SegmentKey, t: i16) -> [i16; 3] {
    let mut out = [0i16; 3];
    for ((o, x), y) in out.iter_mut().zip(a.translation).zip(b.translation) {
        let d = (i32::from(y) - i32::from(x)).wrapping_mul(i32::from(t)) >> 12;
        *o = (x as u16).wrapping_add(d as u16) as i16;
    }
    out
}

/// `fn_0005BA88(a, b, t)`: `MVMVA` (`sf = 1`, RT row 0 = the first three halfwords of `b`, `V0` =
/// those of `a`; only `MAC1` is read) plus `(a3 * b3) >> 12` is the dot product; for a negative one
/// `t` is negated; `GPF` with `IR0 = 0x1000 - t` (the unnegated `t`) on `a`, `GPL` with `IR0 = t`
/// on `b`, the fourth halfword `(a3 * (0x1000 - t)) >> 12 + (b3 * t) >> 12`.
pub fn blend_rotation(a: [i16; 4], b: [i16; 4], t: i16) -> [i16; 4] {
    let [a0, a1, a2, a3] = a;
    let [b0, b1, b2, b3] = b;
    let mut g = Gte {
        v: [[a0, a1, a2], [0; 3], [0; 3]],
        // c0 = b0 | b1 << 16, c1 = b2 sign-extended (R13 = b2, R21 = its sign); the other rows are
        // whatever the GTE held, and only MAC1 is read.
        rt: [b0, b1, b2, if b2 < 0 { -1 } else { 0 }, 0, 0, 0, 0, 0],
        ..Gte::default()
    };
    let mac1 = g.mvmva(
        true,
        false,
        MvmvaMatrix::Rotation,
        MvmvaVector::V0,
        MvmvaTranslation::None,
    )[0];
    let dot = mac1.wrapping_add(i32::from(a3).wrapping_mul(i32::from(b3)) >> 12);
    let w = 0x1000i32.wrapping_sub(i32::from(t));
    let t = if dot < 0 { t.wrapping_neg() } else { t };
    g.ir0 = w as i16;
    g.ir = [a0, a1, a2];
    g.gpf(true, false);
    let w3 = i32::from(a3).wrapping_mul(w) >> 12;
    g.ir0 = t;
    g.ir = [b0, b1, b2];
    g.gpl(true, false);
    let t3 = i32::from(b3).wrapping_mul(i32::from(t)) >> 12;
    [
        g.mac[0] as i16,
        g.mac[1] as i16,
        g.mac[2] as i16,
        w3.wrapping_add(t3) as i16,
    ]
}

/// `fn_00059B98(a, b, t)`: `a` itself for `t == 0`, else the blended rotation and translation (the
/// last halfword of the result is not written by the guest and is not used).
pub fn interpolate(
    a: &SegmentKey,
    b: Option<&SegmentKey>,
    t: i16,
) -> Result<SegmentKey, ActorError> {
    if t == 0 {
        return Ok(*a);
    }
    let b = b.ok_or_else(|| ActorError::Range("interpolation without a next key".into()))?;
    Ok(SegmentKey {
        rotation: blend_rotation(a.rotation, b.rotation, t),
        translation: lerp_translation(a, b, t),
        tail: a.tail,
    })
}

/// `fn_0005B908(q)`: `SQR` (`sf = 1, lm = 1`) of the first three halfwords plus `(h3 * h3) >> 12`
/// is `n`; `s = 0x2000000 / n` (`div` without a zero test: an error here); `GPF` (`sf = 1`) with
/// `IR0 = s` on `(h1, h2, h3)`, then with `IR0 = h0`, `h1`, `h2` on those products (the last with
/// the `IR3` the one before left); the matrix from the sums at `0x0005BA04..0x0005BA84`.
pub fn rotation_matrix(q: [i16; 4]) -> Result<[i16; 9], ActorError> {
    let [h0, h1, h2, h3] = q;
    let mut g = Gte {
        ir: [h0, h1, h2],
        ..Gte::default()
    };
    g.sqr(true, true);
    let n = g.mac[0]
        .wrapping_add(g.mac[1])
        .wrapping_add(g.mac[2])
        .wrapping_add(i32::from(h3).wrapping_mul(i32::from(h3)) >> 12);
    let s = 0x0200_0000i32
        .checked_div(n)
        .filter(|_| n != 0)
        .ok_or_else(|| ActorError::Range("rotation of a zero quaternion (0x0005B968)".into()))?;
    g.ir0 = s as i16;
    g.ir = [h1, h2, h3];
    g.gpf(true, false);
    let [p1, p2, p3] = g.mac;
    let set = |g: &mut Gte, ir0: i16| {
        g.ir0 = ir0;
        g.ir = [p1 as i16, p2 as i16, p3 as i16];
    };
    set(&mut g, h0);
    g.gpf(true, false);
    let [h0h1, h0h2, h0h3] = g.mac;
    set(&mut g, h1);
    g.gpf(true, false);
    let [h1h1, h1h2, h1h3] = g.mac;
    // IR1, IR2 from the products, IR3 as the previous GPF left it.
    g.ir0 = h2;
    g.ir = [p2 as i16, p3 as i16, g.ir[2]];
    g.gpf(true, false);
    let [h2h2, h2h3, _] = g.mac;
    let h3h3 = p3.wrapping_mul(i32::from(h3)) >> 12;
    let one = 0x1000i32;
    let m = [
        one.wrapping_sub(h2h2).wrapping_sub(h3h3),
        h0h3.wrapping_add(h1h2),
        h1h3.wrapping_sub(h0h2),
        h1h2.wrapping_sub(h0h3),
        one.wrapping_sub(h1h1).wrapping_sub(h3h3),
        h2h3.wrapping_add(h0h1),
        h1h3.wrapping_add(h0h2),
        h2h3.wrapping_sub(h0h1),
        one.wrapping_sub(h1h1).wrapping_sub(h2h2),
    ];
    Ok(m.map(|v| v as i16))
}

fn record_offset(world: &World, v: Value) -> Result<u32, ActorError> {
    match world.as_ptr(v, "animation record")? {
        Ptr::Dpsx(o) => Ok(o),
        p => Err(ActorError::Kind(format!("animation record {p:?}"))),
    }
}

fn entry(rec: &AnimationRecord, key: usize, segment: usize) -> Result<&SegmentKey, ActorError> {
    rec.keys
        .get(key)
        .and_then(|b| b.segments.get(segment))
        .ok_or_else(|| ActorError::Range(format!("key {key} segment {segment}")))
}

fn frame_matrices(
    world: &World,
    record: u32,
    animation: &AnimationRecord,
    frame: u32,
) -> Result<Vec<SegmentMatrix>, ActorError> {
    if frame >= animation.frames {
        return Err(ActorError::Range(format!(
            "frame {frame} outside per-frame matrix record {record:#x} ({} frames)",
            animation.frames
        )));
    }
    let dpsx = |slot, label| match world.dpsx_ptr(slot)? {
        Some(Ptr::Dpsx(offset)) => Ok(offset),
        _ => Err(ActorError::Kind(format!(
            "per-frame matrix {label} at {slot:#x} must address DPSX"
        ))),
    };
    let table = dpsx(record.wrapping_add(0x1C), "table")?;
    let slot = table
        .checked_add(
            frame
                .checked_mul(4)
                .ok_or_else(|| ActorError::Range("matrix frame index".into()))?,
        )
        .ok_or_else(|| ActorError::Range("matrix frame table offset".into()))?;
    let first = dpsx(slot, "frame")?;
    let bytes = animation
        .segments
        .checked_mul(0x18)
        .ok_or_else(|| ActorError::Range("matrix frame size".into()))?;
    let end = first
        .checked_add(bytes)
        .ok_or_else(|| ActorError::Range("matrix frame extent".into()))?;
    if world.dpsx.get(first as usize..end as usize).is_none() {
        return Err(ActorError::Range(format!(
            "matrix frame {first:#x}..{end:#x} outside DPSX"
        )));
    }
    let mut matrices = Vec::with_capacity(animation.segments as usize);
    for offset in (first..end).step_by(0x18) {
        let mut matrix = SegmentMatrix {
            rotation: [0; 9],
            translation: [0; 3],
        };
        for (i, half) in matrix
            .rotation
            .iter_mut()
            .chain(&mut matrix.translation)
            .enumerate()
        {
            *half = world.dpsx_i16(offset + i as u32 * 2)?;
        }
        matrices.push(matrix);
    }
    Ok(matrices)
}

/// Destination of the `21134` store, after the render pass has selected a pose.
pub(crate) fn frame_matrix_store(world: &World, record: u32) -> Result<Option<Ptr>, ActorError> {
    if world.dpsx_u32(record.wrapping_add(0x20))? == 0
        || world.dpsx_u32(record.wrapping_add(0x2C))? != 1
    {
        return Ok(None);
    }
    let offset = 0x10;
    match world.dpsx_ptr(record.wrapping_add(0x28))? {
        Some(Ptr::Dpsx(base)) => Ok(Some(Ptr::Dpsx(base.wrapping_add(offset)))),
        Some(Ptr::Heap(base)) => Ok(Some(Ptr::Heap(base.wrapping_add(offset)))),
        target => unsupported(format!("21134 frame matrix record target {target:?}")),
    }
}

/// `fn_000236FC` for actor `a`: the segment matrices of its current animation state.
pub fn pose(
    world: &World,
    animations: &Animations,
    a: usize,
) -> Result<Vec<SegmentMatrix>, ActorError> {
    pose_sampled(world, animations, a, None)
}

/// The same key/quaternion sampler with optional presentation-only fractional frames.
/// Records, segment masks and anchor selection still come from the current World.
pub fn pose_sampled(
    world: &World,
    animations: &Animations,
    a: usize,
    frames: Option<&presentation::Frames>,
) -> Result<Vec<SegmentMatrix>, ActorError> {
    let ac = world.actor(a)?;
    let record = record_offset(world, ac.obj.value(0x138)?)?;
    let rec = animations.at(record)?;
    let frame = ac.obj.u32(0x13C)?;
    if rec.keys.is_empty() || world.dpsx_u32(record.wrapping_add(0x2C))? == 1 {
        // This table is indexed by the simulation frame even during presentation.
        return frame_matrices(world, record, rec, frame);
    }
    let main = presentation::keys(rec, frames.map_or(u64::from(frame) << 12, |s| s.main))?;
    let sec = world.secondary(a)?;
    let mut overlay = None;
    let mut blend = None;
    let mut weight = 0u32;
    if let Some(s) = sec {
        let overlay_rec = world.heap.value(s)?;
        if !overlay_rec.is_zero() {
            let overlay_rec = animations.at(record_offset(world, overlay_rec)?)?;
            overlay = Some((
                overlay_rec,
                presentation::keys(
                    overlay_rec,
                    frames
                        .and_then(|f| f.overlay)
                        .unwrap_or(u64::from(world.heap.u32(s + 4)?) << 12),
                )?,
            ));
        }
        let srec = world.heap.value(s + 0x10)?;
        if !srec.is_zero() {
            weight = world.heap.u32(s + 0x1C)?;
            if let Some(value) = frames.and_then(|f| f.weight) {
                weight = value;
            }
            let srec = animations.at(record_offset(world, srec)?)?;
            // 0x00023784..0x000237B0: the secondary keys only with a non-zero weight.
            let keys = if weight != 0 {
                Some(presentation::keys(
                    srec,
                    frames
                        .and_then(|f| f.secondary)
                        .unwrap_or(u64::from(world.heap.u32(s + 0x14)?) << 12),
                )?)
            } else {
                None
            };
            blend = Some((srec, keys));
        }
    }
    let mut offset = [0i16; 3];
    if let Some((overlay_rec, overlay_keys)) = overlay {
        let anchor = usize::from(ac.obj.u8(0x155)?);
        let key = key_at(rec, main, anchor)?;
        // The source computes the anchor rotation even though only its translation survives.
        rotation_matrix(key.rotation)?;
        let overlay_key = key_at(overlay_rec, overlay_keys, anchor)?;
        for ((out, main), overlay) in offset
            .iter_mut()
            .zip(key.translation)
            .zip(overlay_key.translation)
        {
            *out = main.wrapping_sub(overlay);
        }
    }
    let segments = rec.segments as usize;
    let mut out = Vec::with_capacity(segments);
    for i in 0..segments {
        // 0x0002397C..0x00023A50: which keys this segment takes.
        let masked = if overlay.is_some() {
            world
                .heap
                .u32(sec.ok_or_else(|| ActorError::Range("overlay without block".into()))? + 0xC)?
                & 1u32.wrapping_shl(i as u32)
                != 0
        } else {
            false
        };
        let (r, (k0, k1, t)) = match (overlay, masked, blend) {
            (Some(keys), true, _) => keys,
            (_, _, Some((srec, Some(skeys)))) if weight == 0x1000 => (srec, skeys),
            _ => (rec, main),
        };
        let a0 = entry(r, k0, i)?;
        let a1 = match k1 {
            Some(k) => Some(entry(r, k, i)?),
            None => None,
        };
        let key = if t == 0 && blend.is_none() {
            // 0x00023A7C: the key entry itself.
            *a0
        } else {
            match blend {
                Some((srec, Some((s0, s1, st)))) if !masked && weight != 0 && weight < 0x1000 => {
                    // 0x00023B14..0x00023B58: both interpolations, then their blend by the weight.
                    let q1 = interpolate(a0, a1, t)?;
                    let b0 = entry(srec, s0, i)?;
                    let b1 = match s1 {
                        Some(k) => Some(entry(srec, k, i)?),
                        None => None,
                    };
                    let q2 = interpolate(b0, b1, st)?;
                    interpolate(&q1, Some(&q2), weight as i16)?
                }
                _ => interpolate(a0, a1, t)?,
            }
        };
        let mut translation = key.translation;
        if masked {
            for (value, delta) in translation.iter_mut().zip(offset) {
                *value = value.wrapping_add(delta);
            }
        }
        out.push(SegmentMatrix {
            rotation: rotation_matrix(key.rotation)?,
            translation,
        });
    }
    Ok(out)
}

fn key_at(
    rec: &AnimationRecord,
    (k0, k1, t): (usize, Option<usize>, i16),
    segment: usize,
) -> Result<SegmentKey, ActorError> {
    let first = entry(rec, k0, segment)?;
    if t == 0 {
        return Ok(*first);
    }
    let next = k1.map(|k| entry(rec, k, segment)).transpose()?;
    interpolate(first, next, t)
}
