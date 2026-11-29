//! Original object-pair contact pass `fn_0004B694` and its pair test `fn_0004B32C`.
//!
//! The pass consumes the list produced by [`crate::pairs::rebuild`] in list order. A pair test first
//! rejects hidden/removed objects and a broad squared-distance bound, then compares every segment of
//! the second object with every segment of the first (the latter in reverse order). Segment geometry
//! comes from `fn_0004B130`: segment zero is the object's base vector/radius, and later segments are
//! animated bones with radii from the descriptor array at `+0x118`.
//!
//! The geometric test is exactly `distance_squared_4ae7c(a, b) < ((rA + rB)^2 low32) >> 12`; equality
//! is not contact. Response halfwords precede contact stores. Each primary contact stores the other
//! object at `+0xE0`, its segment byte at `+0x154`, then sets `0x04000000` at `+0x9C`. The last store is
//! a request to the existing kind-4 event-slot consumer (`fn_0003A820` on the next object phase), not
//! proof that a script handler has run. Every first strict segment overlap returns from that pair
//! after the conditional stores, including when both primary masks are zero. The outer pass still
//! continues with the next pair.

use crate::actor::Block;
use crate::natives;
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, unsupported};

/// The contact bit written at `+0x9C` and consumed by event slots of kind 4.
pub const CONTACT_FLAG: u32 = 0x0400_0000;
/// Number of 16-byte segment records that fit in the original function's stack scratch area.
pub const SEGMENT_SCRATCH_CAPACITY: u32 = 32;

/// A checked object-table handle used by the pair pass and its diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectHandle(usize);

impl ObjectHandle {
    /// A handle for an object-table index. The world validates it when the handle is used.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// The object-table index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// One object field store made by `fn_0004B32C`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContactEffect {
    /// `sh` of the capped penetration at `+0x130`.
    Response {
        /// Pair index in the consumed list (zero for a standalone [`run_pair`]).
        pair: usize,
        /// Object being changed.
        object: ObjectHandle,
        /// Signed old halfword.
        old: i16,
        /// Penetration before the 16-bit store.
        penetration: i32,
        /// Signed value after truncation to a halfword.
        new: i16,
        /// Original store PC.
        pc: u32,
    },
    /// `sh` of the 12-bit response direction at `+0x132`.
    Direction {
        /// Pair index in the consumed list.
        pair: usize,
        /// Object being changed.
        object: ObjectHandle,
        /// Signed old halfword, if both bytes were known before this store.
        old: Option<i16>,
        /// Direction before the 16-bit store.
        direction: i32,
        /// Signed value after truncation to a halfword.
        new: i16,
        /// Original store PC.
        pc: u32,
    },
    /// `sw` of the other object at `+0xE0`.
    Other {
        /// Pair index in the consumed list.
        pair: usize,
        /// Object being changed.
        object: ObjectHandle,
        /// The other object, preserved as a typed handle in the event.
        other: ObjectHandle,
        /// Native value previously held by the field.
        old: Value,
        /// Original store PC (`0x0004B608` or `0x0004B634`).
        pc: u32,
    },
    /// `sb` of the other object's segment index at `+0x154`.
    Segment {
        /// Pair index in the consumed list.
        pair: usize,
        /// Object being changed.
        object: ObjectHandle,
        /// Old byte.
        old: u8,
        /// Low eight bits of the other object's segment index.
        segment: u8,
        /// Original store PC (`0x0004B60C` or `0x0004B638`).
        pc: u32,
    },
    /// `sw` of `old | CONTACT_FLAG` at `+0x9C`.
    ContactFlag {
        /// Pair index in the consumed list.
        pair: usize,
        /// Object being changed.
        object: ObjectHandle,
        /// Old flags.
        old: u32,
        /// New flags.
        new: u32,
        /// Original store PC (`0x0004B614` or `0x0004B644`).
        pc: u32,
    },
}

/// The kind-4 event request caused by a contact-flag store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotRequest {
    /// Pair index in the consumed list.
    pub pair: usize,
    /// Object whose next object-phase event pass can consume the request.
    pub object: ObjectHandle,
    /// Other object supplied at `+0xE0`.
    pub other: ObjectHandle,
    /// Other object's segment supplied at `+0x154`.
    pub segment: u8,
}

/// An ordered output of a pair test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairEvent {
    /// A real object store.
    Effect(ContactEffect),
    /// A request retained for the existing kind-4 consumer; it is not a completed callback.
    Kind4(SlotRequest),
}

/// Result of one `fn_0004B32C` call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PairReport {
    /// Number of segment-pair distance tests after the broad test.
    pub segment_tests: u32,
    /// Number of strict geometric overlaps, including ones that store nothing.
    pub overlaps: u32,
    /// Ordered stores and kind-4 requests.
    pub events: Vec<PairEvent>,
    /// Whether the first strict segment overlap ended this pair early, regardless of its masks.
    pub early_return: bool,
}

/// Result of the whole `fn_0004B694` pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassReport {
    /// Pair entries presented to `fn_0004B32C`, including entries rejected by its first predicates.
    pub pairs_tested: u32,
    /// Sum of segment-pair distance tests.
    pub segment_tests: u32,
    /// Sum of strict geometric overlaps.
    pub overlaps: u32,
    /// Ordered stores and kind-4 requests across all pairs.
    pub events: Vec<PairEvent>,
    /// Number of pairs ended by their first strict segment overlap, regardless of its masks.
    pub early_returns: u32,
}

#[derive(Clone, Copy, Debug)]
struct Segment {
    position: [i32; 3],
    radius: i32,
}

fn block(world: &World, object: ObjectHandle) -> Result<&Block, ActorError> {
    match world.objects.get(object.0) {
        Some(ObjectEntry::Ported(a)) => Ok(&world.actor(*a)?.obj),
        Some(ObjectEntry::Static(b)) => Ok(b),
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!(
            "pair contact: object {} was removed",
            object.0
        ))),
        None => Err(ActorError::Range(format!(
            "pair contact: object {} is outside the table",
            object.0
        ))),
    }
}

fn block_mut(world: &mut World, object: ObjectHandle) -> Result<&mut Block, ActorError> {
    match world.objects.get(object.0) {
        Some(ObjectEntry::Ported(a)) => {
            let a = *a;
            Ok(&mut world.actor_mut(a)?.obj)
        }
        Some(ObjectEntry::Static(_)) => match world.objects.get_mut(object.0) {
            Some(ObjectEntry::Static(b)) => Ok(b),
            _ => Err(ActorError::Range(
                "pair contact: object entry changed".into(),
            )),
        },
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!(
            "pair contact: object {} was removed",
            object.0
        ))),
        None => Err(ActorError::Range(format!(
            "pair contact: object {} is outside the table",
            object.0
        ))),
    }
}

fn u32_at(world: &World, object: ObjectHandle, offset: u32) -> Result<u32, ActorError> {
    block(world, object)?.u32(offset)
}

fn i32_at(world: &World, object: ObjectHandle, offset: u32) -> Result<i32, ActorError> {
    block(world, object)?.i32(offset)
}

fn u16_at(world: &World, object: ObjectHandle, offset: u32) -> Result<u16, ActorError> {
    block(world, object)?.u16(offset)
}

fn i16_at(world: &World, object: ObjectHandle, offset: u32) -> Result<i16, ActorError> {
    block(world, object)?.i16(offset)
}

fn position(world: &World, object: ObjectHandle) -> Result<[i32; 3], ActorError> {
    Ok([
        i32_at(world, object, 0x34)?,
        i32_at(world, object, 0x38)?,
        i32_at(world, object, 0x3C)?,
    ])
}

fn matrix(world: &World, object: ObjectHandle) -> Result<[i16; 9], ActorError> {
    let mut m = [0i16; 9];
    for (k, v) in m.iter_mut().enumerate() {
        *v = i16_at(world, object, 0x64 + 2 * k as u32)?;
    }
    Ok(m)
}

fn dpsx_record(world: &World, value: Value) -> Result<Option<u32>, ActorError> {
    if value.is_zero() {
        return Ok(None);
    }
    match world.as_ptr(value, "pair-contact animation record")? {
        Ptr::Dpsx(r) => Ok(Some(r)),
        p => Err(ActorError::Kind(format!(
            "pair-contact animation record {p:?}"
        ))),
    }
}

fn per_frame(world: &World, rec: u32, frame: u32) -> Result<Option<u32>, ActorError> {
    let Some(Ptr::Dpsx(table)) = world.dpsx_ptr(rec + 0x1C)? else {
        return Ok(None);
    };
    let at = table
        .checked_add(
            frame
                .checked_mul(4)
                .ok_or_else(|| ActorError::Range("pair-contact animation frame offset".into()))?,
        )
        .ok_or_else(|| ActorError::Range("pair-contact animation frame pointer".into()))?;
    match world.dpsx_ptr(at)? {
        Some(Ptr::Dpsx(p)) => Ok(Some(p)),
        Some(p) => Err(ActorError::Kind(format!(
            "pair-contact per-frame bone record {p:?}"
        ))),
        None => Ok(None),
    }
}

fn keys_around(world: &World, rec: u32, frame: u32) -> Result<(u32, Option<u32>, i16), ActorError> {
    let count = world.dpsx_u32(rec + 0x20)?;
    let Some(Ptr::Dpsx(table)) = world.dpsx_ptr(rec + 0x24)? else {
        return Err(ActorError::Range(
            "pair-contact keyframed record without a key table".into(),
        ));
    };
    let mut k0 = None;
    let mut k1;
    let mut t0 = count.wrapping_sub(1) as i32;
    let mut kf;
    loop {
        k1 = k0;
        let idx = u32::try_from(t0)
            .map_err(|_| ActorError::Range("pair-contact key index below zero".into()))?;
        let at = table
            .checked_add(
                idx.checked_mul(4)
                    .ok_or_else(|| ActorError::Range("pair-contact key offset".into()))?,
            )
            .ok_or_else(|| ActorError::Range("pair-contact key pointer".into()))?;
        let Some(Ptr::Dpsx(key)) = world.dpsx_ptr(at)? else {
            return Err(ActorError::Range("pair-contact null key".into()));
        };
        k0 = Some(key);
        kf = (world.dpsx_u32(key + 0xC)? >> 16) & 0xFFFF;
        t0 = t0.wrapping_sub(1);
        if frame >= kf {
            break;
        }
    }
    let k0 = k0.ok_or_else(|| ActorError::Range("pair-contact missing key".into()))?;
    if kf == frame {
        return Ok((k0, k1, 0));
    }
    let Some(k1) = k1 else {
        return Ok((k0, None, 0));
    };
    let f1 = (world.dpsx_u32(k1 + 0xC)? >> 16) & 0xFFFF;
    let num = (frame.wrapping_sub(kf) as i32).wrapping_shl(12);
    let den = f1.wrapping_sub(kf) as i32;
    let factor = num
        .checked_div(den)
        .ok_or_else(|| ActorError::Range("pair-contact key factor division".into()))?;
    Ok((k0, Some(k1), factor as i16))
}

fn lerp3(x: [i16; 3], y: [i16; 3], factor: i16) -> [i16; 3] {
    let mut out = [0i16; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let a = x.get(k).copied().unwrap_or(0);
        let b = y.get(k).copied().unwrap_or(0);
        let d = (i32::from(b) - i32::from(a)).wrapping_mul(i32::from(factor)) >> 12;
        *o = (a as u16).wrapping_add(d as u16) as i16;
    }
    out
}

fn lerp_key(world: &World, k0: u32, k1: Option<u32>, factor: i16) -> Result<[i16; 3], ActorError> {
    let mut out = [0i16; 3];
    for (k, o) in out.iter_mut().enumerate() {
        let offset = 8 + 2 * k as u32;
        let a = world.dpsx_i16(k0 + offset)?;
        let b = match k1 {
            Some(k1) => world.dpsx_i16(k1 + offset)?,
            None => {
                return Err(ActorError::Range(
                    "pair-contact interpolation without a next key".into(),
                ));
            }
        };
        let d = (i32::from(b) - i32::from(a)).wrapping_mul(i32::from(factor)) >> 12;
        *o = (a as u16).wrapping_add(d as u16) as i16;
    }
    Ok(out)
}

fn secondary(world: &World, object: ObjectHandle) -> Result<Option<u32>, ActorError> {
    match world.objects.get(object.0) {
        Some(ObjectEntry::Ported(a)) => world.secondary(*a),
        Some(ObjectEntry::Static(b)) => match b.value(0x144)? {
            Value::Int(0) => Ok(None),
            v => match world.as_ptr(v, "pair-contact secondary block")? {
                Ptr::Heap(o) => Ok(Some(o)),
                p => Err(ActorError::Kind(format!(
                    "pair-contact secondary block {p:?}"
                ))),
            },
        },
        _ => Err(ActorError::Range(format!(
            "pair-contact secondary block of removed object {}",
            object.0
        ))),
    }
}

/// `fn_00059CE4` as called by `fn_0004B130`, including secondary-animation blending.
fn keyframed_bone(world: &World, object: ObjectHandle, bone: u32) -> Result<[i32; 3], ActorError> {
    let rec = dpsx_record(world, block(world, object)?.value(0x138)?)?
        .ok_or_else(|| ActorError::Range("pair-contact keyframed bone without a record".into()))?;
    let frame = u32_at(world, object, 0x13C)?;
    let (k0, k1, factor) = keys_around(world, rec, frame)?;
    let secondary = secondary(world, object)?;
    if let Some(sec) = secondary
        && world.heap.u32(sec)? != 0
    {
        return unsupported(
            "pair-contact keyframed bone with secondary block word zero unset (0x00059D40)",
        );
    }
    let k0 = k0
        .checked_add(
            16u32
                .checked_mul(bone)
                .ok_or_else(|| ActorError::Range("pair-contact keyframed bone offset".into()))?,
        )
        .ok_or_else(|| ActorError::Range("pair-contact keyframed bone pointer".into()))?;
    let k1 = k1.map(|k| k.wrapping_add(16u32.wrapping_mul(bone)));
    let secondary_rec = match secondary {
        Some(sec) => match world.heap.value(sec + 0x10)? {
            Value::Int(0) => None,
            v => Some((sec, v)),
        },
        None => None,
    };
    if factor == 0 && secondary_rec.is_none() {
        return Ok([
            i32::from(world.dpsx_i16(k0 + 8)?),
            i32::from(world.dpsx_i16(k0 + 0xA)?),
            i32::from(world.dpsx_i16(k0 + 0xC)?),
        ]);
    }
    if let Some((sec, value)) = secondary_rec {
        let weight = world.heap.u32(sec + 0x1C)?;
        if weight != 0 && weight < 0x1000 {
            // 59F94 only tests the pointer for nonzero. 59FAC/59FB4 reject the
            // inactive blend before dereferencing its record at 59FC8/59FCC.
            let srec = dpsx_record(world, value)?.ok_or_else(|| {
                ActorError::Range("pair-contact secondary animation without a record".into())
            })?;
            let sf = world.heap.u32(sec + 0x14)?;
            let (s0, s1, st) = keys_around(world, srec, sf)?;
            let a = if factor == 0 {
                lerp_key(world, k0, Some(k0), 0)?
            } else {
                lerp_key(world, k0, k1, factor)?
            };
            let b = if st == 0 {
                lerp_key(world, s0, Some(s0), 0)?
            } else {
                lerp_key(world, s0, s1, st)?
            };
            let out = lerp3(a, b, weight as i16);
            return Ok(out.map(i32::from));
        }
    }
    let out = if factor == 0 {
        lerp_key(world, k0, Some(k0), 0)?
    } else {
        lerp_key(world, k0, k1, factor)?
    };
    Ok(out.map(i32::from))
}

fn base_segment(world: &World, object: ObjectHandle) -> Result<Segment, ActorError> {
    let v = [
        i32::from(i16_at(world, object, 0x11C)?),
        i32::from(i16_at(world, object, 0x11E)?),
        i32::from(i16_at(world, object, 0x120)?),
    ];
    let out = natives::apply_matrix_lv(&matrix(world, object)?, v);
    let p = position(world, object)?;
    Ok(Segment {
        position: [
            out.first()
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.first().copied().unwrap_or(0)),
            out.get(1)
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.get(1).copied().unwrap_or(0)),
            out.get(2)
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.get(2).copied().unwrap_or(0)),
        ],
        radius: i32::from(i16_at(world, object, 0x122)?),
    })
}

fn segment_descriptor(world: &World, object: ObjectHandle, index: u32) -> Result<u32, ActorError> {
    let descriptor = match world.as_ptr(
        block(world, object)?.value(0x118)?,
        "pair-contact segment descriptors",
    )? {
        Ptr::Heap(o) => o,
        p => {
            return Err(ActorError::Kind(format!(
                "pair-contact segment descriptors {p:?}"
            )));
        }
    };
    let at =
        descriptor
            .checked_add((index - 1).checked_mul(4).ok_or_else(|| {
                ActorError::Range("pair-contact segment descriptor offset".into())
            })?)
            .ok_or_else(|| ActorError::Range("pair-contact segment descriptor pointer".into()))?;
    Ok(at)
}

/// `fn_0004B130`: segment `index` in the original zero-based numbering.
fn segment(world: &World, object: ObjectHandle, index: u32) -> Result<Segment, ActorError> {
    if index == 0 {
        return base_segment(world, object);
    }
    let rec = dpsx_record(world, block(world, object)?.value(0x138)?)?;
    if rec.is_none() {
        return base_segment(world, object);
    }
    let rec = rec.ok_or_else(|| ActorError::Range("pair-contact animation record".into()))?;
    let frame = u32_at(world, object, 0x13C)?;
    let keyframed = world.dpsx_u32(rec + 0x20)? != 0;
    let frame_record = per_frame(world, rec, frame)?;
    let v = if keyframed && frame_record.is_none() {
        // 4B194..4B1A0 reads the bone only on the keyframed fallback.
        let at = segment_descriptor(world, object, index)?;
        let bone = u32::from(world.heap.u8(at)?);
        keyframed_bone(world, object, bone)?
    } else {
        let at = frame_record
            .and_then(|r| r.checked_add(24u32.checked_mul(index)?))
            .ok_or_else(|| ActorError::Range("pair-contact per-frame bone pointer".into()))?;
        [
            i32::from(world.dpsx_i16(at + 0x12)?),
            i32::from(world.dpsx_i16(at + 0x14)?),
            i32::from(world.dpsx_i16(at + 0x16)?),
        ]
    };
    let out = natives::apply_matrix_lv(&matrix(world, object)?, v);
    let p = position(world, object)?;
    // 4B28C..4B298 reads the descriptor radius after the geometry path.
    let at = segment_descriptor(world, object, index)?;
    let radius = i32::from(world.heap.u16(at + 2)?);
    Ok(Segment {
        position: [
            out.first()
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.first().copied().unwrap_or(0)),
            out.get(1)
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.get(1).copied().unwrap_or(0)),
            out.get(2)
                .copied()
                .unwrap_or(0)
                .wrapping_add(p.get(2).copied().unwrap_or(0)),
        ],
        radius,
    })
}

fn hidden(world: &World, object: ObjectHandle) -> Result<bool, ActorError> {
    let a0 = u32_at(world, object, 0xA0)?;
    Ok(a0 & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880)
}

fn removed(world: &World, object: ObjectHandle) -> Result<bool, ActorError> {
    if matches!(world.objects.get(object.0), Some(ObjectEntry::Removed)) {
        return Ok(true);
    }
    Ok(u32_at(world, object, 0x9C)? & 4 != 0)
}

fn push_response(
    world: &mut World,
    report: &mut PairReport,
    pair: usize,
    object: ObjectHandle,
    penetration: i32,
    pc: u32,
) -> Result<bool, ActorError> {
    let old = i16_at(world, object, 0x130)?;
    if i32::from(old) >= penetration {
        return Ok(false);
    }
    block_mut(world, object)?.set_u16(0x130, penetration as u16)?;
    report
        .events
        .push(PairEvent::Effect(ContactEffect::Response {
            pair,
            object,
            old,
            penetration,
            new: penetration as i16,
            pc,
        }));
    Ok(true)
}

fn push_direction(
    world: &mut World,
    report: &mut PairReport,
    pair: usize,
    object: ObjectHandle,
    direction: i32,
    pc: u32,
) -> Result<(), ActorError> {
    // The source SH never reads the previous direction. Observing diagnostics must not
    // introduce an LH dependency on an unwritten halfword in a partial object.
    let record = block(world, object)?;
    let known = record
        .known_bytes()
        .is_none_or(|masks| masks.get(0x130 / 4).is_some_and(|mask| mask & 12 == 12));
    let old = if known {
        Some(record.i16(0x132)?)
    } else {
        None
    };
    block_mut(world, object)?.set_u16(0x132, direction as u16)?;
    report
        .events
        .push(PairEvent::Effect(ContactEffect::Direction {
            pair,
            object,
            old,
            direction,
            new: direction as i16,
            pc,
        }));
    Ok(())
}

fn response(
    world: &mut World,
    report: &mut PairReport,
    pair: usize,
    object: ObjectHandle,
    penetration: i32,
    direction: i32,
    pcs: (u32, u32),
) -> Result<(), ActorError> {
    if push_response(world, report, pair, object, penetration, pcs.0)? {
        push_direction(world, report, pair, object, direction, pcs.1)?;
    }
    Ok(())
}

fn response_with_late_direction(
    world: &mut World,
    report: &mut PairReport,
    pair: usize,
    object: ObjectHandle,
    positions: ([i32; 3], [i32; 3]),
    penetration: i32,
    pcs: (u32, u32),
) -> Result<(), ActorError> {
    if push_response(world, report, pair, object, penetration, pcs.0)? {
        // The original stores +0x130 before calling fn_0004AFAC. A heading error must not roll it back.
        let direction = natives::heading_4afac(world, positions.0, positions.1)? >> 12;
        push_direction(world, report, pair, object, direction, pcs.1)?;
    }
    Ok(())
}

fn primary(
    world: &mut World,
    report: &mut PairReport,
    pair: usize,
    object: ObjectHandle,
    other: ObjectHandle,
    segment: u32,
    pcs: (u32, u32, u32),
) -> Result<(), ActorError> {
    let old_other = block(world, object)?.value(0xE0)?;
    let other_value = match world.objects.get(object.0) {
        Some(ObjectEntry::Ported(_)) => Value::Ptr(Ptr::Object(other.0)),
        Some(ObjectEntry::Static(_)) => {
            let address = world.guest.objects.get(other.0).copied().ok_or_else(|| {
                ActorError::Range(format!("pair-contact guest address of object {}", other.0))
            })?;
            Value::Int(address as i32)
        }
        _ => {
            return Err(ActorError::Range(format!(
                "pair-contact store into object {}",
                object.0
            )));
        }
    };
    block_mut(world, object)?.set_value(0xE0, other_value)?;
    report.events.push(PairEvent::Effect(ContactEffect::Other {
        pair,
        object,
        other,
        old: old_other,
        pc: pcs.0,
    }));

    let old_segment = block(world, object)?.u8(0x154)?;
    block_mut(world, object)?.set_u8(0x154, segment as u8)?;
    report
        .events
        .push(PairEvent::Effect(ContactEffect::Segment {
            pair,
            object,
            old: old_segment,
            segment: segment as u8,
            pc: pcs.1,
        }));

    let old_flags = u32_at(world, object, 0x9C)?;
    let new_flags = old_flags | CONTACT_FLAG;
    block_mut(world, object)?.set_u32(0x9C, new_flags)?;
    report
        .events
        .push(PairEvent::Effect(ContactEffect::ContactFlag {
            pair,
            object,
            old: old_flags,
            new: new_flags,
            pc: pcs.2,
        }));
    report.events.push(PairEvent::Kind4(SlotRequest {
        pair,
        object,
        other,
        segment: segment as u8,
    }));
    Ok(())
}

fn pair_test(
    world: &mut World,
    first: ObjectHandle,
    second: ObjectHandle,
    pair: usize,
) -> Result<PairReport, ActorError> {
    let mut report = PairReport::default();
    if matches!(world.objects.get(first.0), Some(ObjectEntry::Removed))
        || matches!(world.objects.get(second.0), Some(ObjectEntry::Removed))
    {
        return Ok(report);
    }
    if hidden(world, first)?
        || removed(world, first)?
        || hidden(world, second)?
        || removed(world, second)?
    {
        return Ok(report);
    }
    let broad = natives::distance_squared_4ae7c(position(world, first)?, position(world, second)?);
    if broad as u32 > 0x1000 {
        return Ok(report);
    }

    let first_count = u32::from(u16_at(world, first, 0x116)?) + 1;
    if first_count > SEGMENT_SCRATCH_CAPACITY {
        return unsupported(format!(
            "pair contact: {first_count} first-object segments exceed the 32-record stack scratch (0x0004B3F4)"
        ));
    }
    let mut first_segments = Vec::new();
    for index in 0..first_count {
        first_segments.push(segment(world, first, index)?);
    }
    let second_count = u32::from(u16_at(world, second, 0x116)?) + 1;
    for second_index in 0..second_count {
        let second_segment = segment(world, second, second_index)?;
        for first_index in (0..first_count).rev() {
            let first_segment = first_segments
                .get(first_index as usize)
                .copied()
                .ok_or_else(|| ActorError::Range("pair-contact first segment".into()))?;
            report.segment_tests = report.segment_tests.wrapping_add(1);
            let distance =
                natives::distance_squared_4ae7c(first_segment.position, second_segment.position);
            let radius = first_segment.radius.wrapping_add(second_segment.radius);
            let bound = radius.wrapping_mul(radius) >> 12;
            if distance >= bound {
                continue;
            }
            report.overlaps = report.overlaps.wrapping_add(1);

            let first_168 = u32_at(world, first, 0x168)? & u32_at(world, second, 0xA4)? != 0;
            let second_168 = u32_at(world, second, 0x168)? & u32_at(world, first, 0xA4)? != 0;
            if first_168 && second_168 {
                let penetration = radius.wrapping_sub(world.tables.sqrt(distance)?) >> 1;
                let penetration = if penetration >= 0x12D {
                    0x12C
                } else {
                    penetration
                };
                let direction =
                    natives::heading_4afac(world, first_segment.position, second_segment.position)?
                        >> 12;
                response(
                    world,
                    &mut report,
                    pair,
                    first,
                    penetration,
                    direction,
                    (0x0004_B504, 0x0004_B508),
                )?;
                response(
                    world,
                    &mut report,
                    pair,
                    second,
                    penetration,
                    direction.wrapping_add(0x800) & 0xFFF,
                    (0x0004_B524, 0x0004_B52C),
                )?;
            } else if second_168 {
                let penetration = radius.wrapping_sub(world.tables.sqrt(distance)?);
                let penetration = if penetration >= 0x12D {
                    0x12C
                } else {
                    penetration
                };
                response_with_late_direction(
                    world,
                    &mut report,
                    pair,
                    second,
                    (second_segment.position, first_segment.position),
                    penetration,
                    (0x0004_B580, 0x0004_B58C),
                )?;
            } else if first_168 {
                let penetration = radius.wrapping_sub(world.tables.sqrt(distance)?);
                let penetration = if penetration >= 0x12D {
                    0x12C
                } else {
                    penetration
                };
                response_with_late_direction(
                    world,
                    &mut report,
                    pair,
                    first,
                    (first_segment.position, second_segment.position),
                    penetration,
                    (0x0004_B5E0, 0x0004_B5E8),
                )?;
            }

            if u32_at(world, first, 0x164)? & u32_at(world, second, 0xA4)? != 0 {
                primary(
                    world,
                    &mut report,
                    pair,
                    first,
                    second,
                    second_index,
                    (0x0004_B608, 0x0004_B60C, 0x0004_B614),
                )?;
            }
            if u32_at(world, second, 0x164)? & u32_at(world, first, 0xA4)? != 0 {
                primary(
                    world,
                    &mut report,
                    pair,
                    second,
                    first,
                    first_index,
                    (0x0004_B634, 0x0004_B638, 0x0004_B644),
                )?;
            }
            // 4B628 branches to the epilogue when B's primary mask is zero;
            // the nonzero path also jumps there at 4B640 (store in delay slot).
            report.early_return = true;
            return Ok(report);
        }
    }
    Ok(report)
}

/// Run one pair test with pair index zero in its diagnostics. This is the controlled-experiment API;
/// production uses [`run`] so list order and pair indices come from the existing native pair list.
pub fn run_pair(
    world: &mut World,
    first: ObjectHandle,
    second: ObjectHandle,
) -> Result<PairReport, ActorError> {
    pair_test(world, first, second, 0)
}

/// Run `fn_0004B694` once over the world's existing pair list.
///
/// `None` means that the continuation did not carry the original list; it is not an empty list and is
/// rejected rather than silently treating the pass as a no-op. The coordinator must create the initial
/// list through the native rebuild before the first pass. Removed table entries are filtered just like
/// objects carrying removal bit `+0x9C & 4`.
pub fn run(world: &mut World) -> Result<PassReport, ActorError> {
    let pairs = world
        .pairs
        .list
        .clone()
        .ok_or_else(|| ActorError::Unsupported {
            what: "pair contact before the initial native pair-list rebuild (fn_0004B694)".into(),
            site: None,
        })?;
    let mut report = PassReport::default();
    for (index, (a, b)) in pairs.into_iter().enumerate() {
        let pair = pair_test(world, ObjectHandle::new(a), ObjectHandle::new(b), index)?;
        report.pairs_tested = report.pairs_tested.wrapping_add(1);
        report.segment_tests = report.segment_tests.wrapping_add(pair.segment_tests);
        report.overlaps = report.overlaps.wrapping_add(pair.overlaps);
        report.early_returns = report
            .early_returns
            .wrapping_add(u32::from(pair.early_return));
        report.events.extend(pair.events);
    }
    Ok(report)
}
