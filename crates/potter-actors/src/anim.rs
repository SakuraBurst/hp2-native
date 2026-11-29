//! Animation timing and script event slots, run for each actor before its script in the object loop
//! (`fn_0003AC34` calls `fn_0003A2B0`, then `fn_0003A820`, then the VM).
//!
//! An animation record (a `0x30` record of the `DPSX` chunk) is read through the words the
//! loader's walk sets: `+0` event count, `+4` the event array (pointer), `+8` frame count, `+0xC`
//! root-motion array (pointer), `+0x10` callback word. An event is
//! two halfwords: the frame and the bits it ORs into `[obj+0x114]`.

use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, unsupported};

fn record(world: &World, v: Value) -> Result<u32, ActorError> {
    match world.as_ptr(v, "animation record")? {
        Ptr::Dpsx(r) => Ok(r),
        p => Err(ActorError::Kind(format!("animation record {p:?}"))),
    }
}

/// The event bits of `frame` in record `rec` (`0x0003A350..0x0003A39C`, `0x0003A6C0..0x0003A71C`).
fn event_bits(world: &World, rec: u32, frame: u32) -> Result<u16, ActorError> {
    let count = world.dpsx_u32(rec)?;
    if count == 0 {
        return Ok(0);
    }
    let Some(Ptr::Dpsx(events)) = world.dpsx_ptr(rec + 4)? else {
        return Err(ActorError::Range(
            "animation record with events but no event array".into(),
        ));
    };
    let mut bits = 0u16;
    for i in 0..count {
        let e = events + 4 * i;
        // `lhu` of the event frame compared with the whole frame word (0x0003A360..0x0003A368).
        let f = world.dpsx_u32(e)? & 0xFFFF;
        if f == frame {
            bits |= (world.dpsx_u32(e)? >> 16) as u16;
        }
    }
    Ok(bits)
}

/// `fn_0003A2B0` for actor `a`.
pub fn advance(world: &mut World, a: usize) -> Result<(), ActorError> {
    advance_observed(world, a, |_| {})
}

/// Advances animation and observes completed primary root-motion stores (3A438..3A490).
pub fn advance_observed(
    world: &mut World,
    a: usize,
    mut observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    world.actor_mut(a)?.obj.set_u16(0x114, 0)?;
    let f9c = world.actor(a)?.obj.u32(0x9C)?;
    if f9c & 0x8 != 0 {
        let ac = world.actor_mut(a)?;
        let frac = ac.obj.u16(0x142)?.wrapping_add(ac.obj.u16(0x140)?);
        ac.obj.set_u16(0x142, frac)?;
        while world.actor(a)?.obj.u16(0x142)? >= 0x1000 {
            let ac = world.actor_mut(a)?;
            let frac = ac.obj.u16(0x142)? - 0x1000;
            ac.obj.set_u16(0x142, frac)?;
            let rec = record(world, world.actor(a)?.obj.value(0x138)?)?;
            let f9c = world.actor(a)?.obj.u32(0x9C)?;
            let mut events = true;
            if f9c & 0x1_0000 != 0 {
                let sec = secondary(world, a)?;
                // 0x0003A31C: the secondary blend weight decides whose events count.
                if world.heap.u32(sec + 0x1C)? >= 0x801 {
                    events = false;
                }
            }
            if events {
                let frame = world.actor(a)?.obj.u32(0x13C)?;
                let bits = event_bits(world, rec, frame)?;
                let ac = world.actor_mut(a)?;
                let v = ac.obj.u16(0x114)? | bits;
                ac.obj.set_u16(0x114, v)?;
            }
            primary_motion(world, a, &mut observe)?;
            let frames = world.dpsx_u32(rec + 8)?;
            let frame = world.actor(a)?.obj.u32(0x13C)?;
            if frame == frames.wrapping_sub(1) {
                let ac = world.actor_mut(a)?;
                let f = ac.obj.u32(0x9C)?;
                ac.obj.set_u32(0x9C, f & !0x8)?;
                break;
            }
            world
                .actor_mut(a)?
                .obj
                .set_u32(0x13C, frame.wrapping_add(1))?;
            if world.dpsx_u32(rec + 0x10)? != 0 {
                return unsupported("animation callback fn_000235F8 (0x0003A4DC)");
            }
        }
    }
    let f9c = world.actor(a)?.obj.u32(0x9C)?;
    if f9c & 0x4000 != 0 {
        crate::overlay_animation::advance(world, a)?;
    }
    if f9c & 0x1_0000 != 0 {
        let sec = secondary(world, a)?;
        let frac = world
            .heap
            .u16(sec + 0x1A)?
            .wrapping_add(world.heap.u16(sec + 0x18)?);
        world.heap.set_u16(sec + 0x1A, frac)?;
        while world.heap.u16(sec + 0x1A)? >= 0x1000 {
            let frac = world.heap.u16(sec + 0x1A)? - 0x1000;
            world.heap.set_u16(sec + 0x1A, frac)?;
            let srec = record(world, world.heap.value(sec + 0x10)?)?;
            if world.heap.u32(sec + 0x1C)? >= 0x801 {
                let frame = world.heap.u32(sec + 0x14)?;
                let bits = event_bits(world, srec, frame)?;
                let ac = world.actor_mut(a)?;
                let v = ac.obj.u16(0x114)? | bits;
                ac.obj.set_u16(0x114, v)?;
            }
            let frames = world.dpsx_u32(srec + 8)?;
            let frame = world.heap.u32(sec + 0x14)?;
            if frame == frames.wrapping_sub(1) {
                // the last frame: with the fade flag 0x20000 straight to the fade (0x0003A750), else the
                // secondary animation stops (0x0003A754..0x0003A764)
                let f = world.actor(a)?.obj.u32(0x9C)?;
                if f & 0x2_0000 == 0 {
                    world.actor_mut(a)?.obj.set_u32(0x9C, f & 0xFFFE_FFFF)?;
                }
                break;
            }
            world.heap.set_u32(sec + 0x14, frame + 1)?;
            if world.dpsx_u32(srec + 0x10)? != 0 {
                return unsupported("secondary animation callback fn_000235F8 (0x0003A790)");
            }
        }
        // 0x0003A7B8..0x0003A80C: the fade flag lowers the weight [sec+0x1C] by 0x400 per tick; at zero
        // both secondary flags clear.
        let f = world.actor(a)?.obj.u32(0x9C)?;
        if f & 0x2_0000 != 0 {
            let weight = world.heap.u32(sec + 0x1C)?.wrapping_sub(0x400);
            world.heap.set_u32(sec + 0x1C, weight)?;
            if weight == 0 {
                world.heap.set_u32(sec + 0x1C, 0)?;
                world.actor_mut(a)?.obj.set_u32(0x9C, f & 0xFFFC_FFFF)?;
            }
        }
    }
    Ok(())
}

fn root_lane(world: &World, a: usize, lane: u32) -> Result<Option<i16>, ActorError> {
    let rec = record(world, world.actor(a)?.obj.value(0x138)?)?;
    match world.dpsx_ptr(rec.wrapping_add(0xC))? {
        None => Ok(None),
        Some(Ptr::Dpsx(root)) => {
            let frame = world.actor(a)?.obj.u32(0x13C)?;
            world
                .dpsx_i16(root.wrapping_add(frame.wrapping_mul(8)).wrapping_add(lane))
                .map(Some)
        }
        Some(p) => Err(ActorError::Kind(format!("animation root array {p:?}"))),
    }
}

fn primary_motion(
    world: &mut World,
    a: usize,
    observe: &mut dyn FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    let Some(x) = root_lane(world, a, 0)? else {
        return Ok(());
    };
    // Source reloads the record/frame for each lane. No object store precedes the
    // XYZ reads and ApplyMatrixLV, and the existing matrix is used without rebuilding it.
    let y = root_lane(world, a, 2)?.ok_or_else(|| ActorError::Range("root Y pointer".into()))?;
    let z = root_lane(world, a, 4)?.ok_or_else(|| ActorError::Range("root Z pointer".into()))?;
    let matrix = crate::natives::object_matrix(world, a)?;
    let delta = crate::natives::apply_matrix_lv(&matrix, [x, y, z].map(|v| i32::from(v) << 2));
    let address = object_address(world, a)?;
    for ((offset, pc), delta) in [(0x34, 0x3A438), (0x38, 0x3A450), (0x3C, 0x3A468)]
        .into_iter()
        .zip(delta)
    {
        let before = world.actor(a)?.obj.u32(offset)?;
        let value = before.wrapping_add((delta.wrapping_add(2) >> 2) as u32);
        world.actor_mut(a)?.obj.set_u32(offset, value)?;
        observe(crate::effect_nodes::Store {
            pc,
            address: address.wrapping_add(offset),
            width: 4,
            value,
        });
    }
    // The heading lane is fetched only after all three position stores have completed.
    let heading =
        root_lane(world, a, 6)?.ok_or_else(|| ActorError::Range("root heading pointer".into()))?;
    let before = world.actor(a)?.obj.u32(0x28)?;
    let value = before.wrapping_add((i32::from(heading) << 12) as u32);
    world.actor_mut(a)?.obj.set_u32(0x28, value)?;
    observe(crate::effect_nodes::Store {
        pc: 0x3A490,
        address: address.wrapping_add(0x28),
        width: 4,
        value,
    });
    Ok(())
}

fn secondary(world: &World, a: usize) -> Result<u32, ActorError> {
    world
        .secondary(a)?
        .ok_or_else(|| ActorError::Range("animation flag set without a secondary block".into()))
}

fn slot_word(world: &World, offset: u32) -> Result<u32, ActorError> {
    world.guest_word(world.heap.value(offset)?)
}

fn slot_base(world: &World, a: usize) -> Result<u32, ActorError> {
    match world.as_ptr(world.actor(a)?.obj.value(0xA8)?, "event slots")? {
        Ptr::Heap(o) => Ok(o),
        p => Err(ActorError::Kind(format!("event slots {p:?}"))),
    }
}

#[derive(Clone, Copy)]
struct HandlerPath {
    stack_store: u32,
    sp_store: u32,
    pc_store: u32,
    reload_slot_base: bool,
}

const GENERIC_HANDLER: HandlerPath = HandlerPath {
    stack_store: 0x3ABCC,
    sp_store: 0x3ABD8,
    pc_store: 0x3ABE8,
    reload_slot_base: false,
};
const KIND8_HANDLER: HandlerPath = HandlerPath {
    stack_store: 0x3A9AC,
    sp_store: 0x3A9B8,
    pc_store: 0x3A9CC,
    reload_slot_base: true,
};
const KIND40_HANDLER: HandlerPath = HandlerPath {
    stack_store: 0x3AAF0,
    sp_store: 0x3AAFC,
    pc_store: 0x3AB0C,
    reload_slot_base: false,
};

fn object_address(world: &World, a: usize) -> Result<u32, ActorError> {
    let object = world.actor(a)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .ok_or_else(|| ActorError::Range("event object address".into()))
}

fn observed_heap_store(
    world: &mut World,
    offset: u32,
    value: u32,
    pc: u32,
    observe: &mut dyn FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    world.heap.set_u32(offset, value)?;
    observe(crate::effect_nodes::Store {
        pc,
        address: world.guest.heap_base.wrapping_add(offset),
        width: 4,
        value,
    });
    Ok(())
}

/// Pushes the script position and jumps, returning the slot address reloaded for a kind-8 counter.
fn call_handler(
    world: &mut World,
    a: usize,
    slot_offset: u32,
    path: HandlerPath,
    observe: &mut dyn FnMut(crate::effect_nodes::Store),
) -> Result<u32, ActorError> {
    let actor = world.actor(a)?;
    let object_address = object_address(world, a)?;
    let stack_offset = actor.frame.wrapping_add(actor.sp.wrapping_mul(4));
    let stack = Ptr::Heap(stack_offset);
    let pc = actor.obj.value(0)?;
    let stack_value = world.guest_word(pc)?;
    let new_sp = actor.sp.wrapping_add(1);
    let new_sp_offset = actor.frame.wrapping_add(new_sp.wrapping_mul(4));
    let new_sp_address = world.guest.heap_base.wrapping_add(new_sp_offset);
    world.store(stack, pc)?;
    observe(crate::effect_nodes::Store {
        pc: path.stack_store,
        address: world.guest.heap_base.wrapping_add(stack_offset),
        width: 4,
        value: stack_value,
    });

    // The generic, kind-8 and kind-40 paths all reload A8 between the stack and SP stores.
    let first = slot_base(world, a)?.wrapping_add(slot_offset);
    world.actor_mut(a)?.set_stack_pointer(new_sp)?;
    observe(crate::effect_nodes::Store {
        pc: path.sp_store,
        address: object_address.wrapping_add(4),
        width: 4,
        value: new_sp_address,
    });
    let second = if path.reload_slot_base {
        slot_base(world, a)?.wrapping_add(slot_offset)
    } else {
        first
    };
    let handler = world.heap.value(first.wrapping_add(8))?;
    let handler_value = world.guest_word(handler)?;
    world.actor_mut(a)?.obj.set_value(0, handler)?;
    observe(crate::effect_nodes::Store {
        pc: path.pc_store,
        address: object_address,
        width: 4,
        value: handler_value,
    });
    Ok(second)
}

fn contact_flags(world: &World, a: usize) -> Result<u16, ActorError> {
    let pointer = world.actor(a)?.obj.value(0xE4)?;
    match pointer {
        Value::Ptr(Ptr::Field { actor, offset }) if actor == a => {
            world.actor(a)?.obj.u16(u32::from(offset).wrapping_add(6))
        }
        value => Err(ActorError::Unsupported {
            what: format!("event contact parameter block {value:?}"),
            site: None,
        }),
    }
}

/// `fn_0003A820` for actor `a`.
pub fn events(world: &mut World, a: usize) -> Result<(), ActorError> {
    events_observed(world, a, |_| {})
}

/// Runs the event slots and observes every completed store of the ported branches at its writer.
pub fn events_observed(
    world: &mut World,
    a: usize,
    mut observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    let count = world.actor(a)?.obj.u8(0xAE)?;
    let run = if count == 0 {
        false
    } else {
        let flags = world.actor(a)?.obj.u32(0x9C)?;
        flags & 0x40 == 0 && world.actor(a)?.obj.u16(0xAC)? == 0
    };
    if !run {
        // 0x0003AC08 reloads 0x9C on every early path; 0x0003AC14 clears bit 0x04000000.
        let address = object_address(world, a)?;
        let flags = world.actor(a)?.obj.u32(0x9C)?;
        let value = flags & 0xFBFF_FFFF;
        world.actor_mut(a)?.obj.set_u32(0x9C, value)?;
        observe(crate::effect_nodes::Store {
            pc: 0x3AC14,
            address: address.wrapping_add(0x9C),
            width: 4,
            value,
        });
        return Ok(());
    }

    let mut fire = 0u32;
    let mut index = 0u32;
    let mut slot_offset = 0u32;
    while index < u32::from(world.actor(a)?.obj.u8(0xAE)?) {
        let s = slot_base(world, a)?.wrapping_add(slot_offset);
        let kind = slot_word(world, s)?;
        match kind {
            0 => {}
            // 0x0003A92C: a countdown in 20.12 that reloads from +4.
            2 => {
                let t = (slot_word(world, s.wrapping_add(0xC))? as i32).wrapping_sub(0x1000);
                observed_heap_store(world, s.wrapping_add(0xC), t as u32, 0x3A938, &mut observe)?;
                let reloaded = slot_base(world, a)?.wrapping_add(slot_offset);
                if slot_word(world, reloaded.wrapping_add(0xC))? == 0 {
                    let r = slot_word(world, reloaded.wrapping_add(4))?;
                    fire = fire.wrapping_add(1);
                    observed_heap_store(
                        world,
                        reloaded.wrapping_add(0xC),
                        r,
                        0x3A964,
                        &mut observe,
                    )?;
                }
            }
            // 0x0003AA04..0x0003AA8C: [slot+4] -= 1; the new count 2 fires; 1 or 0 fires and reloads
            // [slot+4] = rand() % 90 + 2 (the library rand() fn_00062B7C, then the store at
            // 0x0003AA8C); 3 and above (unsigned, so also a count that went below 0) do nothing.
            0x10 => {
                let c = slot_word(world, s.wrapping_add(4))?.wrapping_sub(1);
                observed_heap_store(world, s.wrapping_add(4), c, 0x3AA10, &mut observe)?;
                let reloaded = slot_base(world, a)?.wrapping_add(slot_offset);
                let c = slot_word(world, reloaded.wrapping_add(4))?;
                if c < 3 {
                    fire = fire.wrapping_add(1);
                    if c < 2 {
                        crate::natives::take_rng_input(world)?;
                        let r = world.rand_at(0x0003_AA44);
                        let reloaded = slot_base(world, a)?.wrapping_add(slot_offset);
                        observed_heap_store(
                            world,
                            reloaded.wrapping_add(4),
                            r % 90 + 2,
                            0x3AA8C,
                            &mut observe,
                        )?;
                    }
                }
            }
            // 0x0003A968..0x0003A98C: fires on [obj+0x9C] & 0x04000000 (the contact bit of the
            // pair test, 0x0004B600), which it clears.
            4 => {
                let flags = world.actor(a)?.obj.u32(0x9C)?;
                if flags & 0x0400_0000 != 0 {
                    fire = fire.wrapping_add(1);
                    let value = flags & 0xFBFF_FFFF;
                    let address = object_address(world, a)?;
                    world.actor_mut(a)?.obj.set_u32(0x9C, value)?;
                    observe(crate::effect_nodes::Store {
                        pc: 0x3A98C,
                        address: address.wrapping_add(0x9C),
                        width: 4,
                        value,
                    });
                }
            }
            // 0x0003A990: repeated calls while +0xC counts down.
            8 => {
                if slot_word(world, s.wrapping_add(0xC))? != 0 {
                    loop {
                        let counter_slot =
                            call_handler(world, a, slot_offset, KIND8_HANDLER, &mut observe)?;
                        let counter = counter_slot.wrapping_add(0xC);
                        let value = slot_word(world, counter)?.wrapping_sub(1);
                        observed_heap_store(world, counter, value, 0x3A9DC, &mut observe)?;
                        let reloaded = slot_base(world, a)?
                            .wrapping_add(slot_offset)
                            .wrapping_add(0xC);
                        if slot_word(world, reloaded)? == 0 {
                            break;
                        }
                    }
                }
            }
            // 0x0003AA90..0x0003AAC4: a one-shot countdown in 20.12: fires at 0 and disarms the slot.
            0x20 => {
                let t = (slot_word(world, s.wrapping_add(0xC))? as i32).wrapping_sub(0x1000);
                observed_heap_store(world, s.wrapping_add(0xC), t as u32, 0x3AA9C, &mut observe)?;
                let reloaded = slot_base(world, a)?.wrapping_add(slot_offset);
                if slot_word(world, reloaded.wrapping_add(0xC))? == 0 {
                    fire = fire.wrapping_add(1);
                    observed_heap_store(world, reloaded, 0, 0x3AAC4, &mut observe)?;
                }
            }
            // 0x0003AAC8: an animation event bit: call the handler directly.
            0x40 => {
                let bits = u32::from(world.actor(a)?.obj.u16(0x114)?);
                let bit = slot_word(world, s.wrapping_add(4))?;
                if (bits >> (bit & 31)) & 1 != 0 {
                    call_handler(world, a, slot_offset, KIND40_HANDLER, &mut observe)?;
                }
            }
            // 0x0003AB98: the contact flags [[obj+0xE4]+6] & 0xC.
            0x200 => {
                if contact_flags(world, a)? & 0xC != 0 {
                    fire = fire.wrapping_add(1);
                }
            }
            k => return unsupported(format!("event slot kind {k:#x} (fn_0003A820)")),
        }
        if fire != 0 {
            call_handler(world, a, slot_offset, GENERIC_HANDLER, &mut observe)?;
            fire = 0;
        }
        index = index.wrapping_add(1);
        slot_offset = slot_offset.wrapping_add(0x10);
    }
    Ok(())
}
