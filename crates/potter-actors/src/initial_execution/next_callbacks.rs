//! Source-backed handlers for the reached 147 prefix through the D9 constructor boundary.

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, Site, vm};

/// Completed handler diagnostics for the bounded next-callback prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum NextCallbackReport {
    /// Op6A: turn heading toward the designated player's live x/z position.
    TurnToPlayer {
        /// Player object captured before the operand pop.
        player: usize,
        /// Complete unsigned maximum turn.
        step: u32,
        /// Resulting24bit heading.
        heading: u32,
    },
    /// Op159: squared three-dimensional distance through original Square0.
    DistanceSquared {
        /// Explicit point popped in z/y/x order.
        point: [i32; 3],
        /// Wrapping sum of three GTE MAC squares, without square root or fixed-point shift.
        result: i32,
    },
    /// Op67: wrapping addition to pitch, masked to24bits.
    AddPitch {
        /// Pitch read after the completed stack pop, before reading the operand.
        before: u32,
        /// Complete raw operand.
        operand: u32,
        /// Written pitch.
        after: u32,
    },
    /// Op6E: turn both heading and inverted pitch toward the explicit point.
    TurnToPoint {
        /// Target coordinates in source x/y/z order.
        point: [i32; 3],
        /// Raw unsigned maximum angular displacement.
        step: u32,
        /// Final heading and pitch, each masked to24bits.
        angles: [u32; 2],
    },
    /// Op164: all active effect records belonging to this object were moved to the free list.
    RecycleEffects,
    /// Op11E: clears only the color-override byte in the `40FD8` return delay slot.
    ClearColorOverride,
    /// Op135: one additional original logic-tick unit in the shared accumulator.
    TickBacklog {
        /// Accumulator before the wrapping add.
        before: u32,
        /// Accumulator after the source store4800C.
        after: u32,
    },
    /// OpC3: unsigned fixed-point maximum update of the scheduler counter.
    CounterMaximum {
        /// Full operand before logical shift.
        operand: u32,
        /// Previous counter.
        before: u32,
        /// Selected maximum.
        after: u32,
    },
    /// OpC2: signed fixed-point value and delta assigned for the scheduler tail.
    CounterDelta {
        /// First popped word shifted arithmetically by twelve.
        delta: i32,
        /// Second popped word shifted arithmetically by twelve.
        value: i32,
    },
    /// Op1AB: two groups of four camera words copied to the current object.
    CameraTransform {
        /// Camera object-table identity captured before reading its words.
        source: usize,
        /// Words at +24..+40, in source load order.
        words: [u32; 8],
    },
    /// Op137: inline Boolean toggles object+A0 bit00400000.
    InlineFlag137 {
        /// Complete inline word; any nonzero value enables the bit.
        inline: u32,
        /// Flags before the selected source store.
        flags_before: u32,
        /// Flags after the selected source store.
        flags_after: u32,
    },
    /// Ops115/116: move laterally using the heading plus one quarter turn.
    MoveLateral {
        /// Complete signed distance word.
        operand: u32,
        /// Signed x/z deltas from the full 64-bit products shifted by twelve.
        delta: [i32; 2],
    },
    /// Ops17A/17B/17C: save the masked fixed-point angle in the creation record.
    DescriptorAngle {
        /// Complete operand before arithmetic shift and mask.
        operand: u32,
        /// Actual record halfword address.
        address: u32,
        /// Low twelve bits after shifting by twelve.
        value: u16,
    },
    /// Op `0xDC`: move backward in the horizontal heading direction.
    MoveBackward {
        /// Complete distance word before wrapping negation.
        operand: u32,
        /// Signed x/z deltas from the full 64-bit products shifted by twelve.
        delta: [i32; 2],
    },
    /// Op `0x52`: advance the primary animation to the clamped requested frame.
    AnimationSeek {
        /// Complete operand before the unsigned fixed-point shift.
        operand: u32,
        /// Clamped frame; absent when the animation record was null.
        target: Option<u32>,
        /// Number of source loop iterations completed.
        advanced: u32,
    },
    /// Op `0x1BB`: inclusive signed rectangle test against the designated player.
    PlayerInRectangle {
        /// Normalized x-min/x-max/z-min/z-max bounds from the creation records.
        bounds: [i32; 4],
        /// Player x/z read before the operand cursor changes.
        player: [i32; 2],
        /// Unscaled Boolean word pushed to the original stack location.
        result: u32,
    },
    /// Op181: actual source move of the current primary record to the list head.
    MoveToHead {
        /// Primary head after all completed stores.
        head: Option<usize>,
    },
    /// Op1E7: current primary moved to the actual next-chain tail without changing saved-next.
    MoveToTail {
        /// Primary head after all completed stores.
        head: Option<usize>,
    },
    /// Op `0x82`: one low-half operand, flags update and conditional pair request.
    Op82 {
        /// Low 16 bits read at `0x3ECAC`.
        value: u16,
        /// Complete object flags before clearing bit `0x20`.
        flags_before: u32,
        /// Complete final object flags.
        flags_after: u32,
        /// Whether the previously clear bit `0x4` caused the global pair request.
        pair_requested: bool,
    },
    /// Op `0xD3`: three low-half operands in original pop order.
    OpD3 {
        /// Values written at `object+0x120`, `+0x11E` and `+0x11C`.
        values: [u16; 3],
    },
    /// Op `0x14C`: the second popped halfword and its typed E4-relative target.
    Op14C {
        /// Low halfword read at `0x40EE8`.
        value: u16,
        /// Typed destination written at `0x40EF0`.
        target: Ptr,
    },
    /// Op `0x5A`: one low-half operand stored at `object+0x150`.
    Op5A {
        /// Low 16 bits read at `0x3EC2C`.
        value: u16,
    },
    /// Op `0x55`: broadcasts the low halfword of one full-word operand to all three scales.
    Op55 {
        /// Complete word read before truncation by the source SH stores.
        operand: u32,
    },
    /// Ops `0x56..0x58`: store one scale halfword from a full-word operand.
    ScaleAxis {
        /// Object halfword written by the handler.
        offset: u16,
        /// Complete word before the halfword truncation.
        operand: u32,
    },
    /// Op `0x59`: one complete operand stored at `object+0x14C`.
    Op59 {
        /// Complete word read at `0x3EC10`.
        value: u32,
    },
    /// Op `0x2A`: set or clear object flag `0x20` according to the inline argument.
    Op2A {
        /// Complete object flags before the store.
        flags_before: u32,
        /// Complete object flags after the store.
        flags_after: u32,
    },
    /// Op `0xC7`: store the current native object handle at `0x0007DCB4`.
    OpC7 {
        /// Native object-table index written by the handler.
        object: usize,
        /// Previous represented value; `None` is not an implicit zero input.
        previous: Option<usize>,
        /// Guest compatibility address emitted to the observer.
        guest: u32,
    },
    /// Op `0xC6`: designate the current object as camera and set flag 08000000.
    OpC6 {
        /// Native object-table index, not actor-vector index.
        object: usize,
        /// Previously designated camera object.
        previous_camera: usize,
        /// Flags read before the global store.
        flags_before: u32,
        /// Flags committed in the JR delay slot.
        flags_after: u32,
    },
    /// Op `0xB4`: store the current object at `0x0007DCA0` and set flag `0x800`.
    OpB4 {
        /// Native object-table index written to the existing player owner.
        object: usize,
        /// Previous player object-table index.
        previous_player: usize,
        /// Complete object flags before the OR.
        flags_before: u32,
        /// Complete object flags after the OR.
        flags_after: u32,
        /// Guest compatibility address emitted to the observer.
        guest: u32,
    },
    /// Op `0x2E`: set or clear flag 10000000 at object +9C.
    Op2E {
        /// Flags read on the selected source branch.
        flags_before: u32,
        /// Flags stored in its JR delay slot.
        flags_after: u32,
    },
    /// Op `0x31`: set or clear object flag `0x2` at `object+0xA0` by the inline argument.
    Op31 {
        /// Complete flags before the store.
        flags_before: u32,
        /// Complete flags after the store.
        flags_after: u32,
    },
    /// Op `0x18C`: clears the template flag bits0..2 without resetting other descriptor fields.
    Op18C {
        /// Complete flags read at545AC.
        flags_before: u32,
        /// Flags stored at545B8.
        flags_after: u32,
    },
    /// Op `0x1D4`: clear the secondary mask, then set bits `operand>>12..31`.
    Op1D4 {
        /// Complete raw operand before the unsigned 12-bit shift.
        operand: u32,
        /// First bit; values of 32 or greater suppress the iterative stores.
        first_bit: u32,
        /// Secondary heap offset returned by B6 before the required `+144` re-reads.
        block: u32,
        /// Final mask after all completed stores.
        final_mask: u32,
    },
    /// Op EC/ED/170: relink after/before the designated player or camera.
    ObjectRelink {
        /// True for ED (before), false for EC (after).
        before: bool,
        /// Original global read by this wrapper.
        target_global: u32,
        /// Actual designated object identity.
        target: usize,
        /// Active primary head after the completed source stores.
        head: Option<usize>,
        /// Whether a nullable target caused a retry yield.
        yielded: bool,
    },
    /// Source7F/40404: animation pointer cleared, then flag bit3 cleared.
    AnimationClear7F {
        /// Flags loaded before either source store.
        flags_before: u32,
    },
    /// Source188/55310: low halfword copied to the effect descriptor at7DA82.
    DescriptorHalf188 {
        /// Unshifted low halfword of the popped word.
        value: u16,
    },
    /// Shared D9/1E8 prefix through435A8, before dynamic construction or relink.
    /// The historical variant name is retained for diagnostics compatibility.
    D9Prefix {
        /// DPSX record popped at `0x436B4`.
        record: u32,
        /// Five inline words in their original ascending-address order.
        inline: [u32; 5],
        /// Script position after the fifth cursor store at `0x4360C`.
        next_pc: u32,
        /// Inline operand count; only zero has a proven zero-operand prefix here.
        operand_count: u32,
    },
}

fn object_address(world: &World, actor: usize) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("next callback object {object} has no guest compatibility address"),
            site: None,
        })
}

fn stack_offset(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    let actor = world.actor(actor)?;
    Ok(actor.frame.wrapping_add(sp.wrapping_mul(4)))
}

fn guest_stack_pointer(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    Ok(world
        .guest
        .heap_base
        .wrapping_add(stack_offset(world, actor, sp)?))
}

fn observe(
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
) {
    observer.store(
        actor,
        site,
        Store {
            pc,
            address,
            width,
            value,
        },
    );
}

fn store_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    new_sp: u32,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?;
    let guest_sp = guest_stack_pointer(world, actor, new_sp)?;
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    observe(
        actor,
        site,
        observer,
        pc,
        address.wrapping_add(4),
        4,
        guest_sp,
    );
    Ok(())
}

fn pop_sp(world: &World, actor: usize) -> Result<u32, ActorError> {
    world
        .actor(actor)?
        .sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))
}

fn pop_half(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
) -> Result<u16, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, pc, new_sp)?;
    let offset = stack_offset(world, actor, new_sp)?;
    world.heap.u16(offset)
}

fn pop_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    _operation: &str,
) -> Result<u32, ActorError> {
    let new_sp = world.actor(actor)?.sp.wrapping_sub(1);
    store_sp(world, actor, site, observer, pc, new_sp)?;
    let value = world.load(Ptr::Heap(stack_offset(world, actor, new_sp)?))?;
    world.guest_word(value)
}

fn store_object_half(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u16,
    value: u16,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?.wrapping_add(u32::from(offset));
    world
        .actor_mut(actor)?
        .obj
        .set_u16(u32::from(offset), value)?;
    observe(actor, site, observer, pc, address, 2, u32::from(value));
    Ok(())
}

fn store_object_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u16,
    value: u32,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?.wrapping_add(u32::from(offset));
    world
        .actor_mut(actor)?
        .obj
        .set_u32(u32::from(offset), value)?;
    observe(actor, site, observer, pc, address, 4, value);
    Ok(())
}

fn store_heap_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: u32,
) -> Result<(), ActorError> {
    let address = world.guest_address(Ptr::Heap(offset))?;
    world.heap.set_u32(offset, value)?;
    observe(actor, site, observer, pc, address, 4, value);
    Ok(())
}

fn secondary_at(world: &World, actor: usize) -> Result<u32, ActorError> {
    let pointer = world.actor(actor)?.obj.value(0x144)?;
    match world.as_ptr(pointer, "op0x1d4 secondary block")? {
        Ptr::Heap(offset) => Ok(offset),
        other => Err(ActorError::Unsupported {
            what: format!("op0x1d4 secondary block {other:?} is outside the shared heap"),
            site: None,
        }),
    }
}

fn execute_82(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0003_ECA4, new_sp)?;
    let flags_before = world.actor(actor)?.obj.u32(0xA0)?;
    let value = world.heap.u16(stack_offset(world, actor, new_sp)?)?;
    let cleared = flags_before & !0x20;
    store_object_word(world, actor, site, observer, 0x0003_ECB8, 0xA0, cleared)?;
    store_object_half(world, actor, site, observer, 0x0003_ECC0, 0x122, value)?;
    let pair_requested = flags_before & 4 == 0;
    let flags_after = if pair_requested {
        let flags = cleared | 4;
        store_object_word(world, actor, site, observer, 0x0003_ECC8, 0xA0, flags)?;
        world.engine.pair_request = 1;
        observe(actor, site, observer, 0x0003_ECD4, 0x0007_E530, 4, 1);
        flags
    } else {
        cleared
    };
    Ok(NextCallbackReport::Op82 {
        value,
        flags_before,
        flags_after,
        pair_requested,
    })
}

fn execute_d3(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let first = pop_half(world, actor, site, observer, 0x0003_D92C)?;
    store_object_half(world, actor, site, observer, 0x0003_D938, 0x120, first)?;
    let second = pop_half(world, actor, site, observer, 0x0003_D940)?;
    store_object_half(world, actor, site, observer, 0x0003_D94C, 0x11E, second)?;
    let third = pop_half(world, actor, site, observer, 0x0003_D954)?;
    store_object_half(world, actor, site, observer, 0x0003_D960, 0x11C, third)?;
    Ok(NextCallbackReport::OpD3 {
        values: [first, second, third],
    })
}

fn execute_14c(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let pointer = world.actor(actor)?.obj.value(0xE4)?;
    let first_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0004_0EDC, first_sp)?;
    let second_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0004_0EE4, second_sp)?;
    let value = world.heap.u16(stack_offset(world, actor, second_sp)?)?;
    let pointer = world.as_ptr(pointer, "op0x14c E4 pointer")?;
    let target = match pointer {
        Ptr::Field { actor, offset } => Ptr::Field {
            actor,
            offset: offset
                .checked_add(0x26)
                .ok_or_else(|| ActorError::Range("op0x14c field target overflow".into()))?,
        },
        Ptr::Heap(offset) => Ptr::Heap(
            offset
                .checked_add(0x26)
                .ok_or_else(|| ActorError::Range("op0x14c heap target overflow".into()))?,
        ),
        other => {
            return Err(ActorError::Unsupported {
                what: format!("op0x14c E4 target {other:?} is outside Field/Heap owners"),
                site: Some(site),
            });
        }
    };
    let target_address = world.guest_address(target)?;
    match target {
        Ptr::Field { actor, offset } => world
            .actor_mut(actor)?
            .obj
            .set_u16(u32::from(offset), value)?,
        Ptr::Heap(offset) => world.heap.set_u16(offset, value)?,
        _ => {
            return Err(ActorError::Range("op0x14c target changed type".into()));
        }
    }
    observe(
        actor,
        site,
        observer,
        0x0004_0EF0,
        target_address,
        2,
        u32::from(value),
    );
    let final_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0004_0F04, final_sp)?;
    Ok(NextCallbackReport::Op14C { value, target })
}

fn execute_5a(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let value = pop_half(world, actor, site, observer, 0x0003_EC28)?;
    store_object_half(world, actor, site, observer, 0x0003_EC34, 0x150, value)?;
    Ok(NextCallbackReport::Op5A { value })
}

fn execute_55(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let operand = pop_word(world, actor, site, observer, 0x0004_1138, "op0x55 word")?;
    for (pc, offset) in [(0x41144, 0xD4), (0x41148, 0xD2), (0x41150, 0xD0)] {
        store_object_half(world, actor, site, observer, pc, offset, operand as u16)?;
    }
    Ok(NextCallbackReport::Op55 { operand })
}

fn execute_59(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let value = pop_word(world, actor, site, observer, 0x0003_EC0C, "op0x59 word")?;
    store_object_word(world, actor, site, observer, 0x0003_EC18, 0x14C, value)?;
    Ok(NextCallbackReport::Op59 { value })
}

fn execute_scale_axis(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let (pop_pc, store_pc, offset) = match site.word & 0xFFFF {
        0x56 => (0x41160, 0x4116C, 0xD0),
        0x57 => (0x4117C, 0x41188, 0xD2),
        0x58 => (0x41198, 0x411A4, 0xD4),
        _ => return Err(ActorError::Range("single-axis scale opcode".into())),
    };
    let operand = pop_word(world, actor, site, observer, pop_pc, "scale word")?;
    store_object_half(
        world,
        actor,
        site,
        observer,
        store_pc,
        offset,
        operand as u16,
    )?;
    Ok(NextCallbackReport::ScaleAxis { offset, operand })
}

fn execute_animation_seek(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let operand = pop_word(world, actor, site, observer, 0x0004_0AA4, "animation frame")?;
    let record = world.actor(actor)?.obj.value(0x138)?;
    if record.is_zero() {
        return Ok(NextCallbackReport::AnimationSeek {
            operand,
            target: None,
            advanced: 0,
        });
    }
    let pointer = world.as_ptr(record, "animation seek record")?;
    let last = world
        .guest_word(descriptor_word(world, pointer, 8)?)?
        .wrapping_sub(1);
    let requested = operand >> 12;
    let target = if (last as i32) < (requested as i32) {
        last
    } else {
        requested
    };
    let mut advanced = 0u32;
    loop {
        let frame = world.actor(actor)?.obj.u32(0x13C)?;
        if frame == target {
            break;
        }
        if advanced == 1_000_000 {
            return Err(ActorError::Unsupported {
                what: "op0x52 bounded frame-loop policy".into(),
                site: Some(site),
            });
        }
        let record = world.actor(actor)?.obj.value(0x138)?;
        let next = frame.wrapping_add(1);
        store_object_word(world, actor, site, observer, 0x0004_0AE0, 0x13C, next)?;
        let pointer = world.as_ptr(record, "animation seek loop record")?;
        let count = world.guest_word(descriptor_word(world, pointer, 8)?)?;
        if next == count {
            store_object_word(world, actor, site, observer, 0x0004_0AF4, 0x13C, 0)?;
        }
        let pointer = world.as_ptr(
            world.actor(actor)?.obj.value(0x138)?,
            "animation seek callback record",
        )?;
        if world.guest_word(descriptor_word(world, pointer, 0x10)?)? != 0 {
            let model = world.actor(actor)?.obj.value(0xCC)?;
            let frame = world.actor(actor)?.obj.u32(0x13C)?;
            return Err(ActorError::Unsupported {
                what: format!("animation seek callback235F8 at40B18 model={model:?} frame={frame}"),
                site: Some(site),
            });
        }
        advanced = advanced.wrapping_add(1);
    }
    Ok(NextCallbackReport::AnimationSeek {
        operand,
        target: Some(target),
        advanced,
    })
}

fn execute_move_backward(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let operand = pop_word(
        world,
        actor,
        site,
        observer,
        0x0004_1444,
        "backward distance",
    )?;
    let angle = world.actor(actor)?.obj.i32(0x28)?;
    let x = world.actor(actor)?.obj.i32(0x34)?;
    let distance = (operand as i32).wrapping_neg();
    let dx = crate::math::fixmul(distance, world.tables.sin(angle >> 12));
    let angle = world.actor(actor)?.obj.i32(0x28)?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        0x0004_1490,
        0x34,
        x.wrapping_add(dx) as u32,
    )?;
    let dz = crate::math::fixmul(distance, world.tables.cos(angle >> 12));
    let z = world.actor(actor)?.obj.i32(0x3C)?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        0x0004_14D8,
        0x3C,
        z.wrapping_add(dz) as u32,
    )?;
    Ok(NextCallbackReport::MoveBackward {
        operand,
        delta: [dx, dz],
    })
}

fn execute_turn_to_point(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let step = pop_word(world, actor, site, observer, 0x3F0EC, "op6E")?;
    let z = pop_word(world, actor, site, observer, 0x3F0F8, "op6E")? as i32;
    let y = pop_word(world, actor, site, observer, 0x3F114, "op6E")? as i32;
    let x = pop_word(world, actor, site, observer, 0x3F130, "op6E")? as i32;
    let point = [x, y, z];
    // 4B078: target-position, Square12, horizontal SquareRoot0, then yaw/pitch ratan2.
    // Both helper outputs precede either object-angle store.
    let obj = &world.actor(actor)?.obj;
    let delta = [
        x.wrapping_sub(obj.i32(0x34)?),
        y.wrapping_sub(obj.i32(0x38)?),
        z.wrapping_sub(obj.i32(0x3C)?),
    ];
    let square = crate::natives::square12(delta);
    let horizontal = world.tables.sqrt(square[0].wrapping_add(square[2]))?;
    let yaw = (world.tables.ratan2(delta[0], delta[2])? & 0xFFF) << 12;
    let pitch = (world.tables.ratan2(delta[1], horizontal)? & 0xFFF) << 12;
    let heading = world.actor(actor)?.obj.i32(0x28)?;
    let heading = crate::natives::turn_toward(heading, yaw, step as i32) as u32;
    store_object_word(world, actor, site, observer, 0x3F1BC, 0x28, heading)?;
    let old_pitch = world.actor(actor)?.obj.i32(0x24)?;
    let inverted = 0x0100_0000i32.wrapping_sub(pitch);
    let pitch = crate::natives::turn_toward(old_pitch, inverted, step as i32) as u32;
    store_object_word(world, actor, site, observer, 0x3F240, 0x24, pitch)?;
    Ok(NextCallbackReport::TurnToPoint {
        point,
        step,
        angles: [heading, pitch],
    })
}

fn execute_turn_to_player(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let player = world.player; // 3F778 precedes the stack store, position reads follow it.
    let step = pop_word(world, actor, site, observer, 0x3F780, "op6A")?;
    let x = world.guest_word(crate::props::object_word(world, player, 0x34)?)? as i32;
    let own_x = world.actor(actor)?.obj.i32(0x34)?;
    let z = world.guest_word(crate::props::object_word(world, player, 0x3C)?)? as i32;
    let own_z = world.actor(actor)?.obj.i32(0x3C)?;
    let target = (world
        .tables
        .ratan2(x.wrapping_sub(own_x), z.wrapping_sub(own_z))?
        & 0xFFF)
        << 12;
    let before = world.actor(actor)?.obj.i32(0x28)?;
    let heading = crate::natives::turn_toward(before, target, step as i32) as u32;
    store_object_word(world, actor, site, observer, 0x3F804, 0x28, heading)?;
    Ok(NextCallbackReport::TurnToPlayer {
        player,
        step,
        heading,
    })
}

fn execute_add_pitch(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x44258, sp)?;
    let before = world.actor(actor)?.obj.u32(0x24)?; // 4425C precedes operand44260
    let operand = world.heap.u32(stack_offset(world, actor, sp)?)?;
    let after = before.wrapping_add(operand) & 0x00FF_FFFF;
    store_object_word(world, actor, site, observer, 0x44274, 0x24, after)?;
    Ok(NextCallbackReport::AddPitch {
        before,
        operand,
        after,
    })
}

fn execute_distance_squared(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let z = pop_word(world, actor, site, observer, 0x40594, "op159")? as i32;
    let y = pop_word(world, actor, site, observer, 0x405B0, "op159")? as i32;
    let x = pop_word(world, actor, site, observer, 0x405CC, "op159")? as i32;
    let point = [x, y, z];
    let obj = &world.actor(actor)?.obj;
    let position = [obj.i32(0x34)?, obj.i32(0x38)?, obj.i32(0x3C)?];
    let result = crate::natives::distance_squared_4ae7c(position, point);
    let sp = world.actor(actor)?.sp;
    let offset = stack_offset(world, actor, sp)?;
    store_heap_word(world, actor, site, observer, 0x405E8, offset, result as u32)?;
    store_sp(world, actor, site, observer, 0x405F0, sp.wrapping_add(1))?;
    Ok(NextCallbackReport::DistanceSquared { point, result })
}

fn execute_camera_transform(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let source = world.camera;
    let address = object_address(world, actor)?;
    let mut words = [0u32; 8];
    for (chunk, base, pc) in [(0usize, 0x24u32, 0x455D8u32), (4, 0x34, 0x455F8)] {
        let values = [
            crate::props::object_word(world, source, base)?,
            crate::props::object_word(world, source, base.wrapping_add(4))?,
            crate::props::object_word(world, source, base.wrapping_add(8))?,
            crate::props::object_word(world, source, base.wrapping_add(12))?,
        ];
        for (index, value) in values.into_iter().enumerate() {
            let offset = base.wrapping_add((index as u32).wrapping_mul(4));
            let bits = world.guest_word(value)?;
            world.actor_mut(actor)?.obj.set_value(offset, value)?;
            observe(
                actor,
                site,
                observer,
                pc.wrapping_add((index as u32).wrapping_mul(4)),
                address.wrapping_add(offset),
                4,
                bits,
            );
            let slot = words
                .get_mut(chunk + index)
                .ok_or_else(|| ActorError::Range("camera transform diagnostic index".into()))?;
            *slot = bits;
        }
    }
    Ok(NextCallbackReport::CameraTransform { source, words })
}

fn execute_inline_flag137(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let cursor = world.as_ptr(world.actor(actor)?.obj.value(0)?, "op137 inline cursor")?;
    let Ptr::Dpsx(cursor) = cursor else {
        return Err(ActorError::Kind("op137 script cursor".into()));
    };
    let inline = world.guest_word(world.load(Ptr::Dpsx(cursor))?)?;
    let next = Ptr::Dpsx(cursor.wrapping_add(4));
    let guest_next = world.guest_address(next)?;
    let address = object_address(world, actor)?;
    world.actor_mut(actor)?.obj.set_value(0, Value::Ptr(next))?;
    observe(actor, site, observer, 0x4037C, address, 4, guest_next);
    let flags_before = world.actor(actor)?.obj.u32(0xA0)?;
    let (pc, flags_after) = if inline != 0 {
        (0x40390, flags_before | 0x0040_0000)
    } else {
        (0x403A8, flags_before & !0x0040_0000)
    };
    store_object_word(world, actor, site, observer, pc, 0xA0, flags_after)?;
    Ok(NextCallbackReport::InlineFlag137 {
        inline,
        flags_before,
        flags_after,
    })
}

fn execute_move_lateral(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let sp = world.actor(actor)?.sp.wrapping_sub(1);
    let backwards = site.word & 0x3FF == 0x116;
    store_sp(
        world,
        actor,
        site,
        observer,
        if backwards { 0x416CC } else { 0x4161C },
        sp,
    )?;
    let (angle, operand) = if backwards {
        let operand = world.guest_word(world.load(Ptr::Heap(stack_offset(world, actor, sp)?))?)?;
        (world.actor(actor)?.obj.i32(0x28)?, operand)
    } else {
        let angle = world.actor(actor)?.obj.i32(0x28)?;
        (
            angle,
            world.guest_word(world.load(Ptr::Heap(stack_offset(world, actor, sp)?))?)?,
        )
    };
    let x = world.actor(actor)?.obj.i32(0x34)?;
    let distance = if backwards {
        (operand as i32).wrapping_neg()
    } else {
        operand as i32
    };
    let dx = crate::math::fixmul(
        distance,
        world.tables.sin((angle >> 12).wrapping_add(0x400)),
    );
    let angle = world.actor(actor)?.obj.i32(0x28)?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        if backwards { 0x41720 } else { 0x4166C },
        0x34,
        x.wrapping_add(dx) as u32,
    )?;
    let dz = crate::math::fixmul(
        distance,
        world.tables.sin((angle >> 12).wrapping_add(0x800)),
    );
    let z = world.actor(actor)?.obj.i32(0x3C)?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        if backwards { 0x41768 } else { 0x416B4 },
        0x3C,
        z.wrapping_add(dz) as u32,
    )?;
    Ok(NextCallbackReport::MoveLateral {
        operand,
        delta: [dx, dz],
    })
}

fn execute_descriptor_angle(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let (pop_pc, store_pc, offset) = match site.word & 0x3FF {
        0x17A => (0x3EE54, 0x3EE6C, 8u32),
        0x17B => (0x3EE7C, 0x3EE94, 10u32),
        0x17C => (0x3EEA4, 0x3EEBC, 12u32),
        _ => return Err(ActorError::Range("creation angle opcode".into())),
    };
    let operand = pop_word(world, actor, site, observer, pop_pc, "creation angle")?;
    let record = world.as_ptr(
        world.actor(actor)?.obj.value(0x1C)?,
        "creation angle record",
    )?;
    let address = world.guest_address(record)?.wrapping_add(offset);
    let value = (((operand as i32) >> 12) & 0xFFF) as u16;
    match record {
        Ptr::Dpsx(base) => world.store_dpsx_half(base.wrapping_add(offset), value)?,
        Ptr::Heap(base) => world.heap.set_u16(base.wrapping_add(offset), value)?,
        Ptr::Field {
            actor: target,
            offset: base,
        } => world
            .actor_mut(target)?
            .obj
            .set_u16(u32::from(base).wrapping_add(offset), value)?,
        Ptr::Object(object) => match world.objects.get(object) {
            Some(crate::world::ObjectEntry::Ported(target)) => {
                let target = *target;
                world.actor_mut(target)?.obj.set_u16(offset, value)?;
            }
            Some(crate::world::ObjectEntry::Static(_)) => {
                if let Some(crate::world::ObjectEntry::Static(block)) =
                    world.objects.get_mut(object)
                {
                    block.set_u16(offset, value)?;
                }
            }
            _ => return Err(ActorError::Range("creation angle object".into())),
        },
        _ => {
            return Err(ActorError::Unsupported {
                what: format!("creation angle record {record:?}"),
                site: Some(site),
            });
        }
    }
    observe(
        actor,
        site,
        observer,
        store_pc,
        address,
        2,
        u32::from(value),
    );
    Ok(NextCallbackReport::DescriptorAngle {
        operand,
        address,
        value,
    })
}

fn descriptor_word(world: &World, pointer: Ptr, offset: u16) -> Result<Value, ActorError> {
    match pointer {
        Ptr::Dpsx(base) => world.load(Ptr::Dpsx(base.wrapping_add(u32::from(offset)))),
        Ptr::Heap(base) => world.load(Ptr::Heap(base.wrapping_add(u32::from(offset)))),
        Ptr::Object(object) => crate::props::object_word(world, object, u32::from(offset)),
        Ptr::Field {
            actor,
            offset: base,
        } => world.load(Ptr::Field {
            actor,
            offset: base
                .checked_add(offset)
                .ok_or_else(|| ActorError::Range("rectangle field offset".into()))?,
        }),
        _ => Err(ActorError::Kind(format!(
            "rectangle descriptor {pointer:?}"
        ))),
    }
}

fn execute_player_rectangle(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let first = world.as_ptr(
        world.actor(actor)?.obj.value(0x1C)?,
        "rectangle first record",
    )?;
    let next = descriptor_word(world, first, 0)?;
    let second = if next.is_zero() {
        world.actor(actor)?.obj.value(0x14)?
    } else {
        next
    };
    // 3FC24..3FC30: all four coordinates precede the only operand-cursor store.
    let x1 = world.guest_word(descriptor_word(world, first, 0x10)?)? as i32;
    let z1 = world.guest_word(descriptor_word(world, first, 0x18)?)? as i32;
    let second = world.as_ptr(second, "rectangle second record")?;
    let x2 = world.guest_word(descriptor_word(world, second, 0x10)?)? as i32;
    let z2 = world.guest_word(descriptor_word(world, second, 0x18)?)? as i32;
    let bounds = [x1.min(x2), x1.max(x2), z1.min(z2), z1.max(z2)];
    let old_sp = world.actor(actor)?.sp;
    let z = world.guest_word(crate::props::object_word(world, world.player, 0x3C)?)? as i32;
    let x = world.guest_word(crate::props::object_word(world, world.player, 0x34)?)? as i32;
    let destination = Ptr::Heap(stack_offset(world, actor, old_sp)?);
    store_sp(
        world,
        actor,
        site,
        observer,
        0x0003_FC74,
        old_sp.wrapping_add(1),
    )?;
    let result = u32::from(x >= bounds[0] && x <= bounds[1] && z >= bounds[2] && z <= bounds[3]);
    let address = world.guest_address(destination)?;
    world.store(destination, Value::Int(result as i32))?;
    observe(actor, site, observer, 0x0003_FCA0, address, 4, result);
    Ok(NextCallbackReport::PlayerInRectangle {
        bounds,
        player: [x, z],
        result,
    })
}

fn execute_2a(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    arg: i32,
) -> Result<NextCallbackReport, ActorError> {
    let flags_before = world.actor(actor)?.obj.u32(0x9C)?;
    let (pc, flags_after) = if arg != 0 {
        (0x0003_EC7C, flags_before | 0x20)
    } else {
        (0x0003_EC90, flags_before & !0x20)
    };
    store_object_word(world, actor, site, observer, pc, 0x9C, flags_after)?;
    Ok(NextCallbackReport::Op2A {
        flags_before,
        flags_after,
    })
}

fn execute_c7(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let guest = object_address(world, actor)?;
    let object = world.actor(actor)?.object;
    let previous = world.engine.object_7dcb4;
    world.engine.object_7dcb4 = Some(object);
    observe(actor, site, observer, 0x0004_1240, 0x0007_DCB4, 4, guest);
    Ok(NextCallbackReport::OpC7 {
        object,
        previous,
        guest,
    })
}

fn execute_c6(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let flags_before = world.actor(actor)?.obj.u32(0x9C)?;
    let guest = object_address(world, actor)?;
    let object = world.actor(actor)?.object;
    let previous_camera = world.camera;
    world.camera = object;
    observe(actor, site, observer, 0x0004_1258, 0x0007_DCAC, 4, guest);
    let flags_after = flags_before | 0x0800_0000;
    store_object_word(world, actor, site, observer, 0x0004_1264, 0x9C, flags_after)?;
    Ok(NextCallbackReport::OpC6 {
        object,
        previous_camera,
        flags_before,
        flags_after,
    })
}

fn execute_b4(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let flags_before = world.actor(actor)?.obj.u32(0x9C)?;
    let guest = object_address(world, actor)?;
    let object = world.actor(actor)?.object;
    let previous_player = world.player;
    world.player = object;
    observe(actor, site, observer, 0x0004_12A4, 0x0007_DCA0, 4, guest);
    let flags_after = flags_before | 0x800;
    store_object_word(world, actor, site, observer, 0x0004_12B0, 0x9C, flags_after)?;
    Ok(NextCallbackReport::OpB4 {
        object,
        previous_player,
        flags_before,
        flags_after,
        guest,
    })
}

fn execute_2e(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    arg: i32,
) -> Result<NextCallbackReport, ActorError> {
    let flags_before = world.actor(actor)?.obj.u32(0x9C)?;
    let (pc, flags_after) = if arg != 0 {
        (0x402E0, flags_before | 0x1000_0000)
    } else {
        (0x402F4, flags_before & 0xEFFF_FFFF)
    };
    store_object_word(world, actor, site, observer, pc, 0x9C, flags_after)?;
    Ok(NextCallbackReport::Op2E {
        flags_before,
        flags_after,
    })
}

fn execute_31(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    arg: i32,
) -> Result<NextCallbackReport, ActorError> {
    let flags_before = world.actor(actor)?.obj.u32(0xA0)?;
    let (pc, flags_after) = if arg != 0 {
        (0x0003_D97C, flags_before | 2)
    } else {
        (0x0003_D990, flags_before & !2)
    };
    store_object_word(world, actor, site, observer, pc, 0xA0, flags_after)?;
    Ok(NextCallbackReport::Op31 {
        flags_before,
        flags_after,
    })
}

fn execute_18c(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let (template, journal) = super::effect_template(world, site, "op0x18c")?;
    let flags_before = template.flags();
    let flags_after = flags_before & 0xFFFF_FFF8;
    let mut context = super::NativeContext {
        actor,
        site,
        observer,
    };
    super::write_template(
        template,
        journal,
        &mut context,
        0x0005_45B8,
        0x40,
        4,
        flags_after,
    )?;
    Ok(NextCallbackReport::Op18C {
        flags_before,
        flags_after,
    })
}

fn execute_1d4(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let new_sp = pop_sp(world, actor)?;
    store_sp(world, actor, site, observer, 0x0004_6F00, new_sp)?;
    let operand = world.heap.u32(stack_offset(world, actor, new_sp)?)?;
    let block = crate::initial_secondary::ensure(world, actor, site, observer)?;
    let mask_offset = secondary_at(world, actor)?
        .checked_add(0x0C)
        .ok_or_else(|| ActorError::Range("op0x1d4 mask address overflow".into()))?;
    store_heap_word(world, actor, site, observer, 0x0004_6F18, mask_offset, 0)?;
    let first_bit = operand >> 12;
    let mut final_mask = 0;
    let mut bit = first_bit;
    while bit < 32 {
        let mask_offset = secondary_at(world, actor)?
            .checked_add(0x0C)
            .ok_or_else(|| ActorError::Range("op0x1d4 mask address overflow".into()))?;
        final_mask = world.heap.u32(mask_offset)? | 1u32.wrapping_shl(bit);
        store_heap_word(
            world,
            actor,
            site,
            observer,
            0x0004_6F40,
            mask_offset,
            final_mask,
        )?;
        bit = bit.wrapping_add(1);
    }
    Ok(NextCallbackReport::Op1D4 {
        operand,
        first_bit,
        block,
        final_mask,
    })
}

fn execute_player_relink(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    before: bool,
) -> Result<NextCallbackReport, ActorError> {
    let (target_global, target) = if matches!(site.word & 0xFFFF, 0x170 | 0x171) {
        (0x7DCAC, world.camera)
    } else {
        (0x7DCA0, world.player)
    };
    // Loaded-scene adoption represents the source null7DCA0/7DCAC by this sentinel.
    //4394C/452F0 pass null through to43844/437D0: rewind the opcode and yield until
    // the new scene's B4/B5 designates the player/camera. Never turn null into an object ID.
    let nullable = (target != usize::MAX).then_some(target);
    let report = if before {
        crate::startup_relink::before(world, actor, nullable, site, observer)?
    } else {
        crate::startup_relink::after(world, actor, nullable, site, observer)?
    };
    Ok(NextCallbackReport::ObjectRelink {
        target_global,
        before,
        target,
        head: report.head,
        yielded: report.yielded,
    })
}

fn execute_counters(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    match site.word & 0xFFFF {
        0x135 => {
            let before = world.engine.accumulator;
            let after = before.wrapping_add(0x100);
            world.engine.accumulator = after;
            observe(actor, site, observer, 0x4800C, 0x7F1C8, 4, after);
            Ok(NextCallbackReport::TickBacklog { before, after })
        }
        0xC3 => {
            let operand = pop_word(world, actor, site, observer, 0x3EB18, "counter maximum")?;
            let before = world.engine.word(0x7DF90)?;
            let after = before.max(operand >> 12);
            if before < operand >> 12 {
                world.engine.words.insert(0x7DF90, after);
                observe(actor, site, observer, 0x3EB3C, 0x7DF90, 4, after);
            }
            Ok(NextCallbackReport::CounterMaximum {
                operand,
                before,
                after,
            })
        }
        _ => {
            let delta =
                pop_word(world, actor, site, observer, 0x3EB54, "counter delta")? as i32 >> 12;
            let value =
                pop_word(world, actor, site, observer, 0x3EB60, "counter value")? as i32 >> 12;
            world.engine.words.insert(0x7DF80, delta as u32);
            observe(actor, site, observer, 0x3EB74, 0x7DF80, 4, delta as u32);
            world.engine.words.insert(0x7DF7C, value as u32);
            observe(actor, site, observer, 0x3EB7C, 0x7DF7C, 4, value as u32);
            Ok(NextCallbackReport::CounterDelta { delta, value })
        }
    }
}

pub(super) fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let arg = (site.word as i32) >> 16;
    match site.word & 0xFFFF {
        0x6E => execute_turn_to_point(world, actor, site, observer),
        0x67 => execute_add_pitch(world, actor, site, observer),
        0x6A => execute_turn_to_player(world, actor, site, observer),
        0x159 => execute_distance_squared(world, actor, site, observer),
        0x164 => {
            crate::effects::recycle_owner_observed(world, actor, |store| {
                observe(
                    actor,
                    site,
                    observer,
                    store.pc,
                    store.address,
                    store.width,
                    store.value,
                );
            })?;
            Ok(NextCallbackReport::RecycleEffects)
        }
        0x11E => {
            let address = object_address(world, actor)?.wrapping_add(0x15B);
            world.actor_mut(actor)?.obj.set_u8(0x15B, 0)?;
            observe(actor, site, observer, 0x40FD8, address, 1, 0);
            Ok(NextCallbackReport::ClearColorOverride)
        }
        0x135 | 0xC2 | 0xC3 => execute_counters(world, actor, site, observer),
        0x181 => {
            let report = crate::startup_relink::to_head(world, actor, site, observer)?;
            Ok(NextCallbackReport::MoveToHead { head: report.head })
        }
        0x1E7 => {
            let report = crate::startup_relink::to_tail(world, actor, site, observer)?;
            Ok(NextCallbackReport::MoveToTail { head: report.head })
        }
        0x7F => {
            let flags_before = world.actor(actor)?.obj.u32(0x9C)?;
            let address = world.guest_address(Ptr::Field {
                actor,
                offset: 0x138,
            })?;
            world.actor_mut(actor)?.obj.set_value(0x138, Value::ZERO)?;
            observer.store(
                actor,
                site,
                Store {
                    pc: 0x4040C,
                    address,
                    width: 4,
                    value: 0,
                },
            );
            let flags = flags_before & !8;
            let address = world.guest_address(Ptr::Field {
                actor,
                offset: 0x9C,
            })?;
            world.actor_mut(actor)?.obj.set_u32(0x9C, flags)?;
            observer.store(
                actor,
                site,
                Store {
                    pc: 0x40418,
                    address,
                    width: 4,
                    value: flags,
                },
            );
            Ok(NextCallbackReport::AnimationClear7F { flags_before })
        }
        0x188 => {
            let value = pop_half(world, actor, site, observer, 0x5531C)?;
            let (template, journal) = super::effect_template(world, site, "op188")?;
            super::write_template(
                template,
                journal,
                &mut super::NativeContext {
                    actor,
                    site,
                    observer,
                },
                0x55328,
                0x3E,
                2,
                u32::from(value),
            )?;
            Ok(NextCallbackReport::DescriptorHalf188 { value })
        }
        0xEC | 0x171 => execute_player_relink(world, actor, site, observer, false),
        0xED | 0x170 => execute_player_relink(world, actor, site, observer, true),
        0x82 => execute_82(world, actor, site, observer),
        0xD3 => execute_d3(world, actor, site, observer),
        0x14C => execute_14c(world, actor, site, observer),
        0x5A => execute_5a(world, actor, site, observer),
        0x55 => execute_55(world, actor, site, observer),
        0x52 => execute_animation_seek(world, actor, site, observer),
        0xDC => execute_move_backward(world, actor, site, observer),
        0x115 | 0x116 => execute_move_lateral(world, actor, site, observer),
        0x137 => execute_inline_flag137(world, actor, site, observer),
        0x1AB => execute_camera_transform(world, actor, site, observer),
        0x17A..=0x17C => execute_descriptor_angle(world, actor, site, observer),
        0x56..=0x58 => execute_scale_axis(world, actor, site, observer),
        0x1BB => execute_player_rectangle(world, actor, site, observer),
        0x59 => execute_59(world, actor, site, observer),
        0x2A => execute_2a(world, actor, site, observer, arg),
        0xC6 => execute_c6(world, actor, site, observer),
        0xC7 => execute_c7(world, actor, site, observer),
        0xB4 => execute_b4(world, actor, site, observer),
        0x2E => execute_2e(world, actor, site, observer, arg),
        0x31 => execute_31(world, actor, site, observer, arg),
        0x18C => execute_18c(world, actor, site, observer),
        0x1D4 => execute_1d4(world, actor, site, observer),
        op => Err(ActorError::Range(format!(
            "next-callback handler {op:#x} is outside the proven prefix"
        ))),
    }
}

fn store_script_pc(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    source_pc: u32,
    script_pc: u32,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?;
    let guest_pc = world.guest_address(Ptr::Dpsx(script_pc))?;
    world
        .actor_mut(actor)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(script_pc)))?;
    observe(actor, site, observer, source_pc, address, 4, guest_pc);
    Ok(())
}

pub(super) fn execute_d9_prefix(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<NextCallbackReport, ActorError> {
    let new_sp = world.actor(actor)?.sp.wrapping_sub(1);
    let pop_pc = match site.word & 0x3FF {
        0x93 => 0x43648,
        0xD9 => 0x436B0,
        0x1E8 => 0x4371C,
        _ => return Err(ActorError::Range("constructor wrapper opcode".into())),
    };
    store_sp(world, actor, site, observer, pop_pc, new_sp)?;
    let value = world.load(Ptr::Heap(stack_offset(world, actor, new_sp)?))?;
    let record = match world.as_ptr(value, "op0xd9 creation record")? {
        Ptr::Dpsx(record) => record,
        other => {
            return Err(ActorError::Unsupported {
                what: format!("op0xd9 record {other:?} is outside the DPSX owner"),
                site: Some(site),
            });
        }
    };
    let mut cursor = site
        .pc
        .checked_add(4)
        .ok_or_else(|| ActorError::Range("op0xd9 inline address overflow".into()))?;
    let mut inline = [0u32; 5];
    for (index, store_pc) in [
        0x0004_35C0,
        0x0004_35D4,
        0x0004_35E8,
        0x0004_35FC,
        0x0004_360C,
    ]
    .into_iter()
    .enumerate()
    {
        let word = world.dpsx_u32(cursor)?;
        let slot = inline
            .get_mut(index)
            .ok_or_else(|| ActorError::Range("op0xd9 inline report index".into()))?;
        *slot = word;
        cursor = cursor
            .checked_add(4)
            .ok_or_else(|| ActorError::Range("op0xd9 inline cursor overflow".into()))?;
        store_script_pc(world, actor, site, observer, store_pc, cursor)?;
    }
    let [operand_count, _, _, _, _] = inline;
    Ok(NextCallbackReport::D9Prefix {
        record,
        inline,
        next_pc: cursor,
        operand_count,
    })
}
