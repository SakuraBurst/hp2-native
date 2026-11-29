//! Fractional presentation sampling of the integer states drawn by vanilla236FC.
//! No animation clock, event, root motion or World field is changed.

use crate::{ActorError, world::World};
use hp2_potter_static_world::dpsx::AnimationRecord;

/// Fractional frame inputs, in units of 1/4096 of an animation frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frames {
    /// Primary frame13C, without the ignored simulation fraction142.
    pub main: u64,
    /// Optional overlay frame.
    pub overlay: Option<u64>,
    /// Optional secondary blend frame.
    pub secondary: Option<u64>,
    /// Secondary weight, already in source units0..4096.
    pub weight: Option<u32>,
}

/// Immutable record bindings and sampler inputs for one actor lifetime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// Main animation resource offset.
    pub record: u32,
    /// Overlay record and segment selection.
    pub overlay: Option<(u32, u32, u8)>,
    /// Secondary record.
    pub secondary: Option<u32>,
    /// The frames vanilla actually renders.
    pub frames: Frames,
}

/// Read only the actor's animation inputs. Rigid models have no pose.
pub fn capture(world: &World, actor: usize) -> Result<Option<Input>, ActorError> {
    let ac = world.actor(actor)?;
    let value = ac.obj.value(0x138)?;
    if value.is_zero() {
        return Ok(None);
    }
    let mut out = Input {
        record: super::record_offset(world, value)?,
        overlay: None,
        secondary: None,
        frames: Frames {
            main: u64::from(ac.obj.u32(0x13C)?) << 12,
            overlay: None,
            secondary: None,
            weight: None,
        },
    };
    if let Some(s) = world.secondary(actor)? {
        let overlay = world.heap.value(s)?;
        if !overlay.is_zero() {
            out.overlay = Some((
                super::record_offset(world, overlay)?,
                world.heap.u32(s + 0xC)?,
                ac.obj.u8(0x155)?,
            ));
            out.frames.overlay = Some(u64::from(world.heap.u32(s + 4)?) << 12);
        }
        let secondary = world.heap.value(s + 0x10)?;
        if !secondary.is_zero() {
            out.secondary = Some(super::record_offset(world, secondary)?);
            out.frames.secondary = Some(u64::from(world.heap.u32(s + 0x14)?) << 12);
            out.frames.weight = Some(world.heap.u32(s + 0x1C)?);
        }
    }
    Ok(Some(out))
}

/// Keys surrounding a fractional frame. Integer endpoints delegate to the vanilla
/// sampler, preserving its exact fixed-point arithmetic and boundary behavior.
pub fn keys(rec: &AnimationRecord, frame: u64) -> Result<(usize, Option<usize>, i16), ActorError> {
    let integer = u32::try_from(frame >> 12)
        .map_err(|_| ActorError::Range("presentation frame width".into()))?;
    if frame & 4095 == 0 {
        return super::keys_around(rec, integer);
    }
    let mut next: Option<usize> = None;
    for (i, key) in rec.keys.iter().enumerate().rev() {
        let start = u64::from(key.frame) << 12;
        if frame >= start {
            let Some(n) = next else {
                return Ok((i, None, 0));
            };
            let end = rec
                .keys
                .get(n)
                .ok_or_else(|| ActorError::Range("presentation next key".into()))?;
            let span = u64::from(end.frame)
                .checked_sub(u64::from(key.frame))
                .filter(|n| *n > 0)
                .ok_or_else(|| ActorError::Range("presentation key order".into()))?;
            let factor = (frame - start) / span;
            return Ok((i, Some(n), factor as i16));
        }
        next = Some(i);
    }
    Err(ActorError::Range(
        "presentation frame before first key".into(),
    ))
}
