//! Startup event signalling from `474D8` / `4757C` (opcodes `1E5` / `1E6`).

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::{ObjectEntry, World};
use crate::{ActorError, Site};

/// ADR 0047: BIOS reserved word between the exception vector (0x80) and A-function
/// vector (0xA0); zero in the original RAM dumps (task-010/011). The game never writes it.
const BIOS_WORD_0X9C: u32 = 0;

/// Bounded scalar results of one completed event-signal call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Actor stack pointer before the two source pops.
    pub old_sp: u32,
    /// Actor stack pointer after the two source pops.
    pub final_sp: u32,
    /// Object-table identity, or `None` for a null target (ADR 0047).
    pub target: Option<usize>,
    /// Number of event records examined.
    pub records_scanned: u32,
    /// Number of matching type-8 records incremented.
    pub increments: u32,
}

fn object_value(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.value(offset),
        Some(ObjectEntry::Static(block)) => block.value(offset),
        _ => Err(ActorError::Range(format!(
            "startup event signal object {object}"
        ))),
    }
}

fn object_u32(world: &World, object: usize, offset: u32, pc: u32) -> Result<u32, ActorError> {
    let value = object_value(world, object, offset).map_err(|e| match e {
        ActorError::Range(detail) => ActorError::Range(format!(
            "event read at {pc:#x}, object{object}+{offset:#x}: {detail}"
        )),
        other => other,
    })?;
    world.guest_word(value)
}

fn object_u8(world: &World, object: usize, offset: u32, pc: u32) -> Result<u8, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.u8(offset),
        Some(ObjectEntry::Static(block)) => block.u8(offset),
        _ => Err(ActorError::Range(format!(
            "startup event signal byte of object {object} at {pc:#010x}"
        ))),
    }
}

fn pop_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<Value, ActorError> {
    let current = world.actor(actor)?;
    let old_sp = current.sp;
    let sp = old_sp.wrapping_sub(1);
    let object_address = world
        .guest
        .objects
        .get(current.object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| {
            ActorError::Range("startup event signal object compatibility address".into())
        })?;
    let stack_address = world
        .guest
        .heap_base
        .wrapping_add(current.frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc,
            address: object_address.wrapping_add(4),
            width: 4,
            value: stack_address,
        },
    );
    let frame = world.actor(actor)?.frame;
    world.load(Ptr::Heap(frame.wrapping_add(sp.wrapping_mul(4))))
}

fn event_pointer(base: Ptr, index: i32, pc: u32) -> Result<Ptr, ActorError> {
    let Ptr::Heap(offset) = base else {
        return Err(ActorError::Kind(format!(
            "startup event signal event base at {pc:#010x} is {base:?}, not a heap pointer"
        )));
    };
    let relative = (index as u32).wrapping_shl(4);
    Ok(Ptr::Heap(offset.wrapping_add(relative)))
}

fn record_word(world: &World, record: Ptr, offset: u32, _pc: u32) -> Result<u32, ActorError> {
    let Ptr::Heap(record) = record else {
        return Err(ActorError::Range(
            "startup event signal internal record pointer".into(),
        ));
    };
    world.guest_word(world.load(Ptr::Heap(record.wrapping_add(offset)))?)
}

/// Source1F7/47BF4: notify the popped target of contact with the caller.
/// The flags load precedes both target stores; SP is committed before the operand load.
pub fn contact(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let target = pop_observed(world, actor, site, 0x47C00, observer)?;
    let Ptr::Object(target) = world.as_ptr(target, "contact target at47C0C")? else {
        return Err(ActorError::Kind("contact target is not an object".into()));
    };
    let flags = object_u32(world, target, 0x9C, 0x47C0C)?;
    let subject = world
        .retained_actor_of(target)
        .ok_or_else(|| ActorError::Range("contact target has no retained record".into()))?;
    let caller = world.actor(actor)?.object;
    for (pc, offset, value) in [
        (0x47C14, 0xE0, Value::Ptr(Ptr::Object(caller))),
        (0x47C20, 0x9C, Value::Int((flags | 0x04000000) as i32)),
    ] {
        let pointer = Ptr::Field {
            actor: subject,
            offset,
        };
        let address = world.guest_address(pointer)?;
        let bits = world.guest_word(value)?;
        world.store(pointer, value)?;
        observer.store(
            actor,
            site,
            Store {
                pc,
                address,
                width: 4,
                value: bits,
            },
        );
    }
    Ok(())
}

/// Executes `1F9/47920`: queries whether the popped object has a kind-8 event with the popped ID.
/// Both pops precede target reads; the first matching record returns without touching later slots.
pub fn query(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let event = pop_observed(world, actor, site, 0x4792C, observer)?;
    let target = pop_observed(world, actor, site, 0x47938, observer)?;
    let Ptr::Object(target) = world.as_ptr(target, "event query target at4793C")? else {
        return Err(ActorError::Kind(
            "event query target is not an object".into(),
        ));
    };
    let mut found = false;
    if object_u32(world, target, 0x9C, 0x47944)? & 0x100 != 0
        && object_u8(world, target, 0xAE, 0x47958)? != 0
    {
        let mut index = 0i32;
        loop {
            let base = world.as_ptr(object_value(world, target, 0xA8)?, "event query slots")?;
            let record = event_pointer(base, index, 0x47970)?;
            if record_word(world, record, 0, 0x4797C)? == 8
                && record_word(world, record, 4, 0x4798C)? == world.guest_word(event)?
            {
                found = true;
                break;
            }
            let count = object_u8(world, target, 0xAE, 0x479A8)?;
            index = index.wrapping_add(1);
            if index >= i32::from(count) {
                break;
            }
        }
    }
    let sp = world.actor(actor)?.sp;
    let pointer = world.local_ptr(actor, sp as i32)?;
    let address = world.guest_address(pointer)?;
    let value = if found { 0x1000 } else { 0 };
    world.store(pointer, Value::Int(value))?;
    observer.store(
        actor,
        site,
        Store {
            pc: if found { 0x479A4 } else { 0x479C4 },
            address,
            width: 4,
            value: value as u32,
        },
    );
    let next = sp.wrapping_add(1);
    let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
    let value = world.guest_address(world.local_ptr(actor, next as i32)?)?;
    world.actor_mut(actor)?.set_stack_pointer(next)?;
    observer.store(
        actor,
        site,
        Store {
            pc: 0x479D0,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}

/// Counts from the completed primary-then-secondary broadcast in `4757C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct BroadcastReport {
    /// Stack depth before the event ID and mask pops.
    pub old_sp: u32,
    /// Stack depth after both pops.
    pub final_sp: u32,
    /// Actual linked entries visited, primary then secondary.
    pub objects_scanned: [u32; 2],
    /// Actual event slots read across both lists.
    pub records_scanned: u32,
    /// Completed counter stores, including wrapping increments.
    pub increments: u32,
}

/// Why ADR 0039 proves that an unknown A4 word cannot affect delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum MaskSkipReason {
    /// Known flags or an empty event table make the predicate false.
    PredicateFalse,
    /// No type-8 record has the requested ID, even if the predicate is true.
    EmptyDelivery,
}

/// ADR 0039: a broadcast with no delivery independent of the unknown A4 word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct MaskSkip {
    /// Original A4 load instruction, primary or secondary phase.
    pub pc: u32,
    /// Object-table identity actually visited.
    pub object: usize,
    /// Nonzero broadcast mask.
    pub mask: u32,
    /// Known flags at object+9C.
    pub flags_9c: u32,
    /// Known AE when required for the predicate or empty-delivery proof.
    pub ae: Option<u8>,
    /// Proof used without supplying any value for A4.
    pub reason: MaskSkipReason,
}

fn broadcast_mask_matches(
    world: &World,
    object: usize,
    mask: u32,
    event_id: u32,
    delta: u32,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<bool, ActorError> {
    if mask == 0 {
        return Ok(true);
    }
    let known = match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.known_u32(0xA4)?,
        Some(ObjectEntry::Static(block)) => block.known_u32(0xA4)?,
        _ => {
            return Err(ActorError::Range(format!(
                "startup event signal object {object}"
            )));
        }
    };
    if let Some(value) = known {
        return Ok(value & mask != 0);
    }
    let flags_9c = object_u32(world, object, 0x9C, 0x475CC + delta)?;
    let ae = if flags_9c & 0x100 == 0 {
        None
    } else {
        Some(object_u8(world, object, 0xAE, 0x475E0 + delta)?)
    };
    let reason = if flags_9c & 0x100 == 0 || ae == Some(0) {
        MaskSkipReason::PredicateFalse
    } else {
        // Proposed ADR0039 amendment: inspect only the known type/ID words.
        // A matching record still requires the original A4 read before its counter.
        let base = world.as_ptr(object_value(world, object, 0xA8)?, "event broadcast A8")?;
        let count = ae.ok_or_else(|| ActorError::Range("event broadcast missing AE".into()))?;
        for index in 0..i32::from(count) {
            let record = event_pointer(base, index, 0x475F0 + delta)?;
            if record_word(world, record, 0, 0x475FC + delta)? == 8
                && record_word(world, record, 4, 0x4760C + delta)? == event_id
            {
                return object_u32(world, object, 0xA4, 0x475B0 + delta).map(|v| v & mask != 0);
            }
        }
        MaskSkipReason::EmptyDelivery
    };
    observer.broadcast_mask_skip(
        site,
        MaskSkip {
            pc: 0x475B0 + delta,
            object,
            mask,
            flags_9c,
            ae,
            reason,
        },
    );
    Ok(false)
}

fn broadcast_list(
    world: &mut World,
    caller: (usize, Site),
    mut next: Option<usize>,
    phase: usize,
    operands: (u32, u32),
    report: &mut BroadcastReport,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let (actor, site) = caller;
    let (event_id, mask) = operands;
    let delta = if phase == 0 { 0 } else { 0xD4 };
    let mut seen = std::collections::BTreeSet::new();
    while let Some(object) = next {
        if !seen.insert(object) {
            return Err(ActorError::Range(
                "event broadcast cyclic object list".into(),
            ));
        }
        // ADR 0039 evaluates only predicates proven independent of unknown A4 bytes.
        if broadcast_mask_matches(world, object, mask, event_id, delta, site, observer)?
            && object_u32(world, object, 0x9C, 0x475CC + delta)? & 0x100 != 0
            && object_u8(world, object, 0xAE, 0x475E0 + delta)? != 0
        {
            let mut index = 0i32;
            loop {
                let base =
                    world.as_ptr(object_value(world, object, 0xA8)?, "event broadcast A8")?;
                let record = event_pointer(base, index, 0x475F0 + delta)?;
                if record_word(world, record, 0, 0x475FC + delta)? == 8
                    && record_word(world, record, 4, 0x4760C + delta)? == event_id
                {
                    let count = record_word(world, record, 12, 0x4761C + delta)?;
                    // Zero enters the store directly; it must not require A0 validity.
                    if count == 0
                        || object_u32(world, object, 0xA0, 0x4762C + delta)? & 0x18000 != 0x18000
                    {
                        let Ptr::Heap(offset) = record else {
                            return Err(ActorError::Kind("event broadcast non-heap record".into()));
                        };
                        let counter = Ptr::Heap(offset.wrapping_add(12));
                        let address = world.guest_address(counter)?;
                        let value = count.wrapping_add(1);
                        world.store(counter, Value::Int(value as i32))?;
                        observer.store(
                            actor,
                            site,
                            Store {
                                pc: 0x47640 + delta,
                                address,
                                width: 4,
                                value,
                            },
                        );
                        report.increments = report.increments.wrapping_add(1);
                    }
                }
                // The source reloads both A8 and AE on each iteration, including after aliases.
                let count = object_u8(world, object, 0xAE, 0x47644 + delta)?;
                report.records_scanned = report.records_scanned.wrapping_add(1);
                index = index.wrapping_add(1);
                if index >= i32::from(count) {
                    break;
                }
            }
        }
        let count = report
            .objects_scanned
            .get_mut(phase)
            .ok_or_else(|| ActorError::Range("event broadcast phase".into()))?;
        *count = count.wrapping_add(1);
        let link = object_value(world, object, 0x0C)?;
        next = if link == Value::ZERO {
            None
        } else {
            match world.as_ptr(link, "event broadcast next link")? {
                Ptr::Object(next) => Some(next),
                pointer => {
                    return Err(ActorError::Kind(format!(
                        "event broadcast next {pointer:?}"
                    )));
                }
            }
        };
    }
    Ok(())
}

/// Executes `1E6` against the actual primary head and live object links.
///
/// `secondary_head` reads the installed secondary pool head at `4766C`, after the primary pass.
/// Both source stack stores and completed increments survive a later failed read.
pub fn execute_broadcast(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    secondary_head: impl FnOnce() -> Result<Option<usize>, ActorError>,
) -> Result<BroadcastReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let primary = world.first_object(); // 47584 precedes the first pop.
    let event_id = pop_observed(world, actor, site, 0x4758C, observer)?;
    let mask = pop_observed(world, actor, site, 0x47598, observer)?;
    let operands = (world.guest_word(event_id)?, world.guest_word(mask)?);
    let mut report = BroadcastReport {
        old_sp,
        final_sp: world.actor(actor)?.sp,
        objects_scanned: [0; 2],
        records_scanned: 0,
        increments: 0,
    };
    broadcast_list(
        world,
        (actor, site),
        primary,
        0,
        operands,
        &mut report,
        observer,
    )?;
    let secondary = secondary_head()?;
    broadcast_list(
        world,
        (actor, site),
        secondary,
        1,
        operands,
        &mut report,
        observer,
    )?;
    Ok(report)
}

/// Executes primary-only `1F4`, with both A0 gates before AE regardless of the counter value.
pub fn execute_active_broadcast(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<BroadcastReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let mut next = world.first_object(); // 4774C precedes both stack writes.
    let event = pop_observed(world, actor, site, 0x47754, observer)?;
    let mask = pop_observed(world, actor, site, 0x47760, observer)?;
    let event = world.guest_word(event)?;
    let mask = world.guest_word(mask)?;
    let mut report = BroadcastReport {
        old_sp,
        final_sp: world.actor(actor)?.sp,
        objects_scanned: [0; 2],
        records_scanned: 0,
        increments: 0,
    };
    let mut seen = std::collections::BTreeSet::new();
    while let Some(object) = next {
        if !seen.insert(object) {
            return Err(ActorError::Range(
                "active event broadcast cyclic object list".into(),
            ));
        }
        // A4 is read even when mask is zero.
        let flags = object_u32(world, object, 0xA4, 0x47780)?;
        if (flags & mask != 0 || mask == 0)
            && object_u32(world, object, 0x9C, 0x4779C)? & 0x100 != 0
        {
            let flags = object_u32(world, object, 0xA0, 0x477B0)?;
            if flags & 0x18000 != 0x18000
                && flags & 0x880 != 0x880
                && object_u8(world, object, 0xAE, 0x477CC)? != 0
            {
                let mut index = 0i32;
                loop {
                    let base =
                        world.as_ptr(object_value(world, object, 0xA8)?, "active broadcast A8")?;
                    let record = event_pointer(base, index, 0x477DC)?;
                    if record_word(world, record, 0, 0x477E8)? == 8
                        && record_word(world, record, 4, 0x477F8)? == event
                    {
                        let count = record_word(world, record, 12, 0x47808)?;
                        let Ptr::Heap(offset) = record else {
                            return Err(ActorError::Kind(
                                "active broadcast non-heap record".into(),
                            ));
                        };
                        let counter = Ptr::Heap(offset.wrapping_add(12));
                        let address = world.guest_address(counter)?;
                        let value = count.wrapping_add(1);
                        world.store(counter, Value::Int(value as i32))?;
                        observer.store(
                            actor,
                            site,
                            Store {
                                pc: 0x47814,
                                address,
                                width: 4,
                                value,
                            },
                        );
                        report.increments = report.increments.wrapping_add(1);
                    }
                    let count = object_u8(world, object, 0xAE, 0x47818)?;
                    report.records_scanned = report.records_scanned.wrapping_add(1);
                    index = index.wrapping_add(1);
                    if index >= i32::from(count) {
                        break;
                    }
                }
            }
        }
        let [primary_count, _] = &mut report.objects_scanned;
        *primary_count = primary_count.wrapping_add(1);
        let link = object_value(world, object, 0xC)?;
        next = if link == Value::ZERO {
            None
        } else {
            match world.as_ptr(link, "active broadcast next link")? {
                Ptr::Object(next) => Some(next),
                pointer => {
                    return Err(ActorError::Kind(format!(
                        "active broadcast next {pointer:?}"
                    )));
                }
            }
        };
    }
    Ok(report)
}

/// Executes opcode `0x1E5`, dispatched through table entry `0x000706FC`.
///
/// The object PC has already advanced. Both stack-pointer stores precede their respective operand
/// reads. Earlier increments and stack effects remain committed if a later record access fails.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<Report, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let event_id = pop_observed(world, actor, site, 0x0004_74E4, observer)?;
    let target = pop_observed(world, actor, site, 0x0004_74F0, observer)?;
    // 474FC reads 0x9C($0); 47504..47508 skips delivery for the BIOS word.
    if target == Value::ZERO && BIOS_WORD_0X9C & 0x100 == 0 {
        return Ok(Report {
            old_sp,
            final_sp: world.actor(actor)?.sp,
            target: None,
            records_scanned: 0,
            increments: 0,
        });
    }
    let target = match world.as_ptr(target, "startup event signal target at 0x000474F4")? {
        Ptr::Object(object) => object,
        pointer => {
            return Err(ActorError::Kind(format!(
                "startup event signal target at 0x000474F4 is {pointer:?}, not an object pointer"
            )));
        }
    };
    let final_sp = world.actor(actor)?.sp;
    let mut report = Report {
        old_sp,
        final_sp,
        target: Some(target),
        records_scanned: 0,
        increments: 0,
    };
    if object_u32(world, target, 0x9C, 0x0004_74FC)? & 0x100 == 0 {
        return Ok(report);
    }
    if object_u8(world, target, 0xAE, 0x0004_7510)? == 0 {
        return Ok(report);
    }

    let mut index = 0i32;
    loop {
        let base = world.as_ptr(
            object_value(world, target, 0xA8)?,
            "startup event signal event base at 0x00047524",
        )?;
        let record = event_pointer(base, index, 0x0004_7524)?;
        if record_word(world, record, 0, 0x0004_7530)? == 8 {
            let id = world.load(match record {
                Ptr::Heap(offset) => Ptr::Heap(offset.wrapping_add(4)),
                _ => {
                    return Err(ActorError::Range(
                        "startup event signal internal ID pointer".into(),
                    ));
                }
            })?;
            if world.guest_word(id)? == world.guest_word(event_id)? {
                let old_count = record_word(world, record, 0x0C, 0x0004_7550)?;
                let new_count = old_count.wrapping_add(1);
                let Ptr::Heap(record_offset) = record else {
                    return Err(ActorError::Range(
                        "startup event signal internal counter pointer".into(),
                    ));
                };
                let counter = Ptr::Heap(record_offset.wrapping_add(0x0C));
                let counter_address = world.guest_address(counter)?;
                world.store(counter, Value::Int(new_count as i32))?;
                observer.store(
                    actor,
                    site,
                    Store {
                        pc: 0x0004_755C,
                        address: counter_address,
                        width: 4,
                        value: new_count,
                    },
                );
                report.increments = report.increments.wrapping_add(1);
            }
        }
        let count = object_u8(world, target, 0xAE, 0x0004_7560)?;
        report.records_scanned = report.records_scanned.wrapping_add(1);
        index = index.wrapping_add(1);
        if index >= i32::from(count) {
            return Ok(report);
        }
    }
}
