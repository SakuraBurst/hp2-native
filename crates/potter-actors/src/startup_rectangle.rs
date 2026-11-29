//! Startup-only rectangle-path clamp from `fn_0003FD90` (opcode `0x205`).

use std::collections::BTreeSet;

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::{ObjectEntry, World};
use crate::{ActorError, Site};

const MAX_RECORDS: u32 = 65_536;

/// The source path that produced the stack result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Outcome {
    /// The original position was inside one rectangle; no clamp search completed.
    Inside,
    /// The full cycle completed and a strictly closer clamped position was retained.
    Found,
    /// The full cycle completed without a strictly closer clamped position.
    NotFound,
}

/// Completed rectangle-path clamp diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Actor stack pointer before the source pop.
    pub old_sp: u32,
    /// Actor stack pointer after the result push.
    pub final_sp: u32,
    /// Full guest bits of the popped radius operand.
    pub operand: u32,
    /// Initial object `+0x1C` value, preserved in its native representation.
    pub initial_record: Value,
    /// Selected source path.
    pub outcome: Outcome,
    /// Number of rectangle pairs whose four coordinates were read.
    pub rectangles_read: u32,
    /// Best record retained by the search, or the initial record on the inside path.
    pub best_record: Value,
    /// Best clamped position, or the unchanged original position when none was retained.
    pub position: [i32; 2],
    /// Signed low-word threshold after the last retained improvement.
    pub threshold: i32,
    /// Value pushed onto the actor stack.
    pub result: u32,
}

fn object_address(world: &World, actor: usize) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| {
            ActorError::Range(format!(
                "startup rectangle guest address of object {object}"
            ))
        })
}

fn object_value(world: &World, actor: usize, offset: u32) -> Result<Value, ActorError> {
    world.actor(actor)?.obj.value(offset)
}

fn object_word(world: &World, actor: usize, offset: u32) -> Result<u32, ActorError> {
    world.guest_word(object_value(world, actor, offset)?)
}

fn stack_offset(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    let frame = world.actor(actor)?.frame;
    Ok(frame.wrapping_add(sp.wrapping_mul(4)))
}

fn stack_address(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    Ok(world
        .guest
        .heap_base
        .wrapping_add(stack_offset(world, actor, sp)?))
}

fn emit(observer: &mut dyn vm::Observer, actor: usize, site: Site, store: Store) {
    observer.store(actor, site, store);
}

fn store_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    sp: u32,
) -> Result<(), ActorError> {
    let object = object_address(world, actor)?;
    let stack = stack_address(world, actor, sp)?;
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc,
            address: object.wrapping_add(4),
            width: 4,
            value: stack,
        },
    );
    Ok(())
}

fn store_object(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: Value,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?.wrapping_add(offset);
    let bits = world.guest_word(value)?;
    world.actor_mut(actor)?.obj.set_value(offset, value)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc,
            address,
            width: 4,
            value: bits,
        },
    );
    Ok(())
}

fn store_object_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: i32,
) -> Result<(), ActorError> {
    store_object(world, actor, site, observer, pc, offset, Value::Int(value))
}

fn object_record_word(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.value(offset),
        Some(ObjectEntry::Static(block)) => block.value(offset),
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!(
            "startup rectangle removed record object {object}"
        ))),
        None => Err(ActorError::Range(format!(
            "startup rectangle record object {object}"
        ))),
    }
}

fn record_word(world: &World, record: Ptr, offset: u32) -> Result<Value, ActorError> {
    match record {
        Ptr::Dpsx(base) => world.load(Ptr::Dpsx(base.wrapping_add(offset))),
        Ptr::Heap(base) => world.load(Ptr::Heap(base.wrapping_add(offset))),
        Ptr::Field {
            actor,
            offset: base,
        } => {
            let relative = u16::try_from(offset)
                .map_err(|_| ActorError::Range("startup rectangle field relative offset".into()))?;
            let offset = base.checked_add(relative).ok_or_else(|| {
                ActorError::Range("startup rectangle field offset overflow".into())
            })?;
            world.load(Ptr::Field { actor, offset })
        }
        Ptr::Object(object) => object_record_word(world, object, offset),
        other => Err(ActorError::Unsupported {
            what: format!("startup rectangle record pointer {other:?}"),
            site: None,
        }),
    }
}

fn record_pointer(world: &World, value: Value, pc: u32) -> Result<Ptr, ActorError> {
    world.as_ptr(value, &format!("startup rectangle record at {pc:#010x}"))
}

fn push_result(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    result_pc: u32,
    sp_pc: u32,
    result: u32,
) -> Result<u32, ActorError> {
    let sp = world.actor(actor)?.sp;
    let destination = Ptr::Heap(stack_offset(world, actor, sp)?);
    let address = world.guest_address(destination)?;
    world.store(destination, Value::Int(result as i32))?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: result_pc,
            address,
            width: 4,
            value: result,
        },
    );
    let final_sp = sp.wrapping_add(1);
    store_sp(world, actor, site, observer, sp_pc, final_sp)?;
    Ok(final_sp)
}

fn clamp(value: i32, minimum: i32, maximum: i32) -> i32 {
    if value < minimum {
        minimum
    } else if value > maximum {
        maximum
    } else {
        value
    }
}

fn distance(position: [i32; 2], clamped: [i32; 2]) -> i32 {
    let dx = position[0].wrapping_sub(clamped[0]) >> 6;
    let dz = position[1].wrapping_sub(clamped[1]) >> 6;
    dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz))
}

/// Executes opcode `0x205`, dispatched through table entry `0x0007077C`.
///
/// Record links and object `+0x1C` stores retain their actual typed values. Absolute integer
/// pointers produced by self-modifying literals are resolved through the same guest map as native
/// handles, while cycle termination compares their 32-bit guest representations. A repeated
/// non-initial record is a malformed cycle and returns a typed error; 65,536 distinct rectangles
/// is the explicit diagnostic bound for otherwise non-terminating input.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let popped_sp = old_sp.wrapping_sub(1);
    store_sp(world, actor, site, observer, 0x0003_FDA4, popped_sp)?;
    let operand =
        world.guest_word(world.load(Ptr::Heap(stack_offset(world, actor, popped_sp)?))?)?;
    let initial_threshold = (operand.wrapping_mul(operand) as i32) >> 12;
    let initial_record = object_value(world, actor, 0x1C)?;
    let initial_guest = world.guest_word(initial_record)?;
    let original_position = [
        object_word(world, actor, 0x34)? as i32,
        object_word(world, actor, 0x3C)? as i32,
    ];
    let mut best_record = Value::ZERO;
    let mut best_position = original_position;
    let mut threshold = initial_threshold;
    let mut rectangles_read = 0u32;
    let mut visited = BTreeSet::new();

    loop {
        if rectangles_read == MAX_RECORDS {
            return Err(ActorError::Unsupported {
                what: format!(
                    "startup rectangle exceeded {MAX_RECORDS} distinct records without returning to {initial_guest:#010x}"
                ),
                site: Some(site),
            });
        }
        let current_value = object_value(world, actor, 0x1C)?;
        let current_guest = world.guest_word(current_value)?;
        if !visited.insert(current_guest) {
            return Err(ActorError::Unsupported {
                what: format!(
                    "startup rectangle malformed cycle returned to non-initial record {current_guest:#010x}"
                ),
                site: Some(site),
            });
        }
        let current = record_pointer(world, current_value, 0x0003_FDD4)?;
        let mut next_value = record_word(world, current, 0)?;
        if world.guest_word(next_value)? == 0 {
            next_value = object_value(world, actor, 0x14)?;
        }
        let x1 = world.guest_word(record_word(world, current, 0x10)?)? as i32;
        let z1 = world.guest_word(record_word(world, current, 0x18)?)? as i32;
        let next = record_pointer(world, next_value, 0x0003_FDF8)?;
        let x2 = world.guest_word(record_word(world, next, 0x10)?)? as i32;
        let z2 = world.guest_word(record_word(world, next, 0x18)?)? as i32;
        rectangles_read = rectangles_read
            .checked_add(1)
            .ok_or_else(|| ActorError::Range("startup rectangle iteration count".into()))?;

        let bounds = [x1.min(x2), x1.max(x2), z1.min(z2), z1.max(z2)];
        let inside = original_position[0] >= bounds[0]
            && original_position[0] <= bounds[1]
            && original_position[1] >= bounds[2]
            && original_position[1] <= bounds[3];
        if inside {
            let final_sp = push_result(
                world,
                actor,
                site,
                observer,
                0x0003_FF30,
                0x0003_FF44,
                0x1000,
            )?;
            return Ok(Report {
                old_sp,
                final_sp,
                operand,
                initial_record,
                outcome: Outcome::Inside,
                rectangles_read,
                best_record: initial_record,
                position: original_position,
                threshold,
                result: 0x1000,
            });
        }

        let clamped = [
            clamp(original_position[0], bounds[0], bounds[1]),
            clamp(original_position[1], bounds[2], bounds[3]),
        ];
        let candidate = distance(original_position, clamped);
        if candidate < threshold {
            best_position = clamped;
            threshold = candidate;
            best_record = object_value(world, actor, 0x1C)?;
        }

        let mut following = record_word(world, next, 0)?;
        if world.guest_word(following)? == 0 {
            following = object_value(world, actor, 0x14)?;
        }
        store_object(world, actor, site, observer, 0x0003_FEE8, 0x1C, following)?;
        let actual = object_value(world, actor, 0x1C)?;
        if world.guest_word(actual)? == initial_guest {
            break;
        }
    }

    if world.guest_word(best_record)? == 0 {
        let final_sp = push_result(world, actor, site, observer, 0x0003_FF3C, 0x0003_FF44, 0)?;
        return Ok(Report {
            old_sp,
            final_sp,
            operand,
            initial_record,
            outcome: Outcome::NotFound,
            rectangles_read,
            best_record,
            position: best_position,
            threshold,
            result: 0,
        });
    }

    let result_sp = world.actor(actor)?.sp;
    store_object(world, actor, site, observer, 0x0003_FF08, 0x1C, best_record)?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        0x0003_FF0C,
        0x34,
        best_position[0],
    )?;
    store_object_word(
        world,
        actor,
        site,
        observer,
        0x0003_FF10,
        0x3C,
        best_position[1],
    )?;
    let final_sp = push_result(
        world,
        actor,
        site,
        observer,
        0x0003_FF14,
        0x0003_FF20,
        0x1000,
    )?;
    debug_assert_eq!(result_sp, final_sp.wrapping_sub(1));
    Ok(Report {
        old_sp,
        final_sp,
        operand,
        initial_record,
        outcome: Outcome::Found,
        rectangles_read,
        best_record,
        position: best_position,
        threshold,
        result: 0x1000,
    })
}
