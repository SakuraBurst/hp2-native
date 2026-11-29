//! Native services behind VM opcodes and properties (the ported subset).

pub(crate) mod options;

use crate::interaction_flow::{DpsxOffset, FlowInputs, InteractionFlow, ObjectId, StackValue};
use crate::interaction_state::InteractionError;
use crate::progress_history::{
    ByteRead, ByteWrite, FlagRead, FlagWrite, HistoryBinding, HistoryError,
};
use crate::props;
use crate::value::{Ptr, Value};
use crate::world::{FLAGS_LEVEL, World};
use crate::{ActorError, unsupported};

/// Copies the two four-word parent groups of3D8D0, preserving aliasing and store order.
pub(crate) fn copy_parent_transform_observed(
    world: &mut World,
    actor: usize,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    let link = world.actor(actor)?.obj.value(0xD8)?;
    let Ptr::Object(object) = world.as_ptr(link, "parent transform")? else {
        return Err(ActorError::Kind(
            "parent transform requires an object".into(),
        ));
    };
    let parent = world
        .actor_of(object)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("parent object {object} is not a ported actor"),
            site: Some(site),
        })?;
    for (base, pc) in [(0x24, 0x3D8E8), (0x34, 0x3D908)] {
        let values = [
            world.actor(parent)?.obj.value(base)?,
            world.actor(parent)?.obj.value(base + 4)?,
            world.actor(parent)?.obj.value(base + 8)?,
            world.actor(parent)?.obj.value(base + 12)?,
        ];
        for (lane, value) in values.into_iter().enumerate() {
            let offset = base + lane as u32 * 4;
            let address = world.guest_address(Ptr::Field {
                actor,
                offset: offset as u16,
            })?;
            let bits = world.guest_word(value)?;
            world.actor_mut(actor)?.obj.set_value(offset, value)?;
            observer.store(
                actor,
                site,
                crate::effect_nodes::Store {
                    pc: pc + lane as u32 * 4,
                    address,
                    width: 4,
                    value: bits,
                },
            );
        }
    }
    Ok(())
}

/// Executes45070 with its unsigned step limit; the older path-turn helper compares signed.
pub(crate) fn turn_object_45070(
    world: &mut World,
    actor: usize,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    let step = crate::vm::pop_wrapping_observed(world, actor, site, 0x45090, observer)?
        .int("object turn step")? as u32;
    let object = crate::vm::pop_wrapping_observed(world, actor, site, 0x4509C, observer)?;
    let Value::Ptr(Ptr::Object(object)) = object else {
        return Err(ActorError::Kind(
            "object turn requires an object handle".into(),
        ));
    };
    let position = |object| -> Result<[i32; 3], ActorError> {
        Ok([
            props::object_word(world, object, 0x34)?.int("object turn x")?,
            0, // 4AFBC..4AFD4 reads only X and Z.
            props::object_word(world, object, 0x3C)?.int("object turn z")?,
        ])
    };
    // 450A0 passes the record pointer directly to4AFAC; unlinking the target does not
    // invalidate its retained fields or make it eligible for another actor callback.
    let to = position(object)?;
    let from = position(world.actor(actor)?.object)?;
    let heading = heading_4afac(world, to, from)?;
    let yaw = world.actor(actor)?.obj.i32(0x28)?;
    let mut d = heading.wrapping_sub(yaw);
    if d > 0x7FF000 {
        d = d.wrapping_sub(0x1000000);
    }
    if d < -0x7FF000 {
        d = d.wrapping_add(0x1000000);
    }
    let limit = step.min(d.wrapping_abs() as u32) as i32;
    let value = (if d > 0 {
        yaw.wrapping_add(limit)
    } else {
        yaw.wrapping_sub(limit)
    } as u32)
        & 0xFFFFFF;
    let address = world.guest_address(Ptr::Field {
        actor,
        offset: 0x28,
    })?;
    world.actor_mut(actor)?.obj.set_u32(0x28, value)?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc: 0x45124,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}

/// Executes3FB20, including the source load prefix and repeated SP store in the branch delay slot.
pub(crate) fn path_contains_3fb20(
    world: &mut World,
    actor: usize,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    let c = match world.as_ptr(world.actor(actor)?.obj.value(0x1C)?, "path cursor")? {
        Ptr::Dpsx(r) => r,
        p => return Err(ActorError::Kind(format!("path cursor {p:?}"))),
    };
    let n = path_next(world, actor, c)?;
    let (x1, z1) = path_point(world, c)?;
    let (x2, z2) = path_point(world, n)?;
    let sp = world.actor(actor)?.sp;
    let z =
        crate::vm::pop_wrapping_observed(world, actor, site, 0x3FB84, observer)?.int("path z")?;
    let x =
        crate::vm::pop_wrapping_observed(world, actor, site, 0x3FB90, observer)?.int("path x")?;
    crate::vm::set_sp_observed(world, actor, site, 0x3FBA4, sp.wrapping_sub(1), observer)?;
    let result =
        i32::from(x >= x1.min(x2) && x <= x1.max(x2) && z >= z1.min(z2) && z <= z1.max(z2));
    crate::vm::set_local_observed(
        world,
        actor,
        site,
        0x3FBC4,
        sp.wrapping_sub(2),
        Value::Int(result),
        observer,
    )
}

fn interaction<T>(result: Result<T, InteractionError>) -> Result<T, ActorError> {
    result.map_err(|error| match error {
        InteractionError::MissingByte { .. } => ActorError::Unsupported {
            what: error.to_string(),
            site: None,
        },
        InteractionError::AddressOutOfRange { .. } => ActorError::Range(error.to_string()),
    })
}

fn history_result<T>(result: Result<T, HistoryError>) -> Result<T, ActorError> {
    result.map_err(|error| ActorError::Unsupported {
        what: error.to_string(),
        site: None,
    })
}

fn level_result<T>(
    result: Result<T, crate::level_state::LevelStateError>,
) -> Result<T, ActorError> {
    result.map_err(|error| ActorError::Unsupported {
        what: error.to_string(),
        site: None,
    })
}

fn bound_history(world: &World, actor: usize) -> Result<Option<HistoryBinding>, ActorError> {
    world.check_history_owner(None)?;
    let Some(history) = world.progress_history.as_ref() else {
        return Ok(None);
    };
    let object = world.actor(actor)?.object;
    if history.actual_reset_complete() {
        return world.actual_history_binding(actor);
    }
    let binding = history.binding();
    Ok((binding.actor.0 == object).then_some(binding))
}

fn interaction_d9(world: &mut World, a: usize, pc: u32) -> Result<(), ActorError> {
    let sp = world.actor(a)?.sp;
    let mut stack = Vec::new();
    for depth in (0..sp.min(3)).rev() {
        let value = world.peek(a, depth)?;
        let value = match value {
            Value::Int(word) => StackValue::Word(word),
            Value::Ptr(Ptr::Dpsx(offset)) => StackValue::Record(DpsxOffset::new(offset)),
            Value::Ptr(other) => {
                return Err(ActorError::Kind(format!(
                    "op0xD9 operand must be a raw word or DPSX record, got {other:?}"
                )));
            }
        };
        stack.push(value);
    }
    let inputs = FlowInputs {
        object_count: world.actors.len(),
        caller: ObjectId::new(a),
        script_pc: DpsxOffset::new(pc),
        stack,
        property_137: world.engine.word(0x0007_F274)? as i32,
        object_a0: world.actor(a)?.obj.u32(0xA0)?,
    };
    let mut script = world.dpsx.clone();
    for (&offset, &value) in &world.dpsx_state {
        let offset = usize::try_from(offset)
            .map_err(|_| ActorError::Range("op0xD9 DPSX state offset".into()))?;
        let end = offset
            .checked_add(4)
            .ok_or_else(|| ActorError::Range("op0xD9 DPSX state range".into()))?;
        let destination = script
            .get_mut(offset..end)
            .ok_or_else(|| ActorError::Range("op0xD9 DPSX state range".into()))?;
        destination.copy_from_slice(&value.to_le_bytes());
    }
    let request = InteractionFlow::new(inputs)
        .and_then(|mut flow| flow.begin_d9(&script))
        .map_err(|error| ActorError::Unsupported {
            what: format!("op0xD9: {error}"),
            site: None,
        })?;
    world.actor_mut(a)?.set_stack_pointer(
        sp.checked_sub(1)
            .ok_or_else(|| ActorError::Range("op0xD9 value stack underflow".into()))?,
    )?;
    world
        .actor_mut(a)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(request.next_pc.get())))?;
    unsupported(format!(
        "op0xD9 reached fn_00039618 object construction: {request:?}"
    ))
}

/// Opcodes whose handlers call native services using the continuation's legacy level fields.
pub fn dispatch(world: &mut World, a: usize, pc: u32, op: u32, arg: i32) -> Result<(), ActorError> {
    dispatch_with_level(world, a, pc, op, arg, None)
}

/// Native handlers with the same mutable level owner used by actor init and the ordinary VM.
pub fn dispatch_with_level(
    world: &mut World,
    a: usize,
    pc: u32,
    op: u32,
    arg: i32,
    mut level: Option<&mut crate::level_state::LevelState>,
) -> Result<(), ActorError> {
    match op {
        // 0x20 (fn_000432BC): push property arg of the object [0x0007DCB4].
        0x20 => {
            let o = world.engine.object_7dcb4.ok_or_else(|| {
                ActorError::Kind("[0x0007DCB4] is not an object of the table".into())
            })?;
            props::push_property_at_with_level(
                world,
                a,
                props::Subject::Object(o),
                arg,
                level,
                pc,
                ((arg as u32) << 16) | 0x20,
            )
        }
        // 0x70 (fn_000409A4): position = [0x90..0x98], angles = [0x84..0x8C].
        0x70 => {
            let ac = world.actor_mut(a)?;
            for (to, from) in [
                (0x34, 0x90),
                (0x38, 0x94),
                (0x3C, 0x98),
                (0x24, 0x84),
                (0x28, 0x88),
                (0x2C, 0x8C),
            ] {
                let v = ac.obj.value(from)?;
                ac.obj.set_value(to, v)?;
            }
            Ok(())
        }
        // 0xFB (fn_000417C4): add the popped raw word to [obj+0x38] with MIPS addu wrapping.
        0xFB => {
            let delta = world.pop(a)?.int("Y displacement")?;
            let object = &mut world.actor_mut(a)?.obj;
            let y = object.i32(0x38)?;
            object.set_u32(0x38, y.wrapping_add(delta) as u32)
        }
        // 0xFC (fn_0004182C): subtract the popped raw word from [obj+0x38] with subu wrapping.
        0xFC => {
            let delta = world.pop(a)?.int("Y displacement")?;
            let object = &mut world.actor_mut(a)?.obj;
            let y = object.i32(0x38)?;
            object.set_u32(0x38, y.wrapping_sub(delta) as u32)
        }
        // 0xBD (fn_00040674): an unsigned random below n.
        0xBD => {
            take_rng_input(world)?;
            let n = world.pop(a)?.int("random bound")? as u32;
            let r = random_below(world, n)?;
            world.push(a, Value::Int(r as i32))
        }
        // 0x16C (fn_00040878): a signed random of magnitude below n.
        0x16C => {
            take_rng_input(world)?;
            let n = world.pop(a)?.int("random bound")?;
            let r = random_signed(world, n)?;
            world.push(a, Value::Int(r))
        }
        // 0x1FC (fn_00047D0C): the face texture swaps on the actor's model (crate::material).
        0x1FC => crate::material::swap(world, a),
        // 0x10A (fn_0004047C): the distance (fn_0004ADFC: SquareRoot0 of the squared distance of
        // `(a - b) >> 6`, fn_0006599C + fn_000633E8) from the actor's position to (third, second, top).
        0x10A => {
            let z = world.pop(a)?.int("distance")?;
            let y = world.pop(a)?.int("distance")?;
            let x = world.pop(a)?.int("distance")?;
            let ac = world.actor(a)?;
            let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let d = world.tables.sqrt(distance_squared_4ae7c(pos, [x, y, z]))?;
            world.push(a, Value::Int(d))
        }
        // 0x1FB (fn_000407A4): an index of `n` other than `cur` (second; both 20.12, taken as unsigned
        // integers): `cur` for `n < 2`, `1 - cur` for `n == 2`, else `(cur + 1 + rand() % (n - 1)) mod n`
        // (`0x000407E0..0x0004085C`, the `rand()` returning to `0x0004081C`).
        0x1FB => {
            take_rng_input(world)?;
            let n = (world.pop(a)?.int("index count")? as u32) >> 12;
            let cur = (world.pop(a)?.int("index")? as u32) >> 12;
            let r = if n < 2 {
                cur
            } else if n < 3 {
                1u32.wrapping_sub(cur)
            } else {
                let s = cur
                    .wrapping_add(1)
                    .wrapping_add(world.rand_at(0x0004_081C) % (n - 1));
                if s >= n { s.wrapping_sub(n) } else { s }
            };
            world.push(a, Value::Int(r.wrapping_shl(12) as i32))
        }
        // 0x12C (fn_00040508): the horizontal distance (fn_0004AEF4) from the actor to (second, -, top).
        0x12C => {
            let z = world.pop(a)?.int("distance")?;
            let x = world.pop(a)?.int("distance")?;
            let ac = world.actor(a)?;
            let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let d = flat_distance_4aef4(world, pos, [x, 0, z])?;
            world.push(a, Value::Int(d))
        }
        // 0x15A (fn_00040604): the squared horizontal distance from the actor to (second, -, top).
        0x15A => {
            let z = world.pop(a)?.int("distance")?;
            let x = world.pop(a)?.int("distance")?;
            let ac = world.actor(a)?;
            let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let d = flat_distance_squared_4af54(pos, [x, 0, z]);
            world.push(a, Value::Int(d))
        }
        // 0x173 (fn_0003D160): signed interaction byte (top >> 12) << 12 (fn_00016DA0).
        0x173 => {
            let index = world.pop(a)?.int("interaction byte index")?;
            let value = if let Some(binding) = bound_history(world, a)? {
                let level = level.as_deref().ok_or_else(|| ActorError::Unsupported {
                    what: "actual byte history requires the shared level owner".into(),
                    site: None,
                })?;
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("bound history owner missing".into()))?;
                if history.actual_reset_complete() {
                    history_result(history.read_actual_byte(
                        ByteRead {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            index: index >> 12,
                        },
                        level,
                    ))?
                } else {
                    history_result(history.read_byte(
                        ByteRead {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            index: index >> 12,
                        },
                        &world.interaction,
                    ))?
                }
            } else if let Some(level) = level.as_deref() {
                if level.initial_memory().is_some() {
                    level_result(level.read_interaction_fixed(index))?
                } else {
                    interaction(world.interaction.read_fixed(index))?
                }
            } else {
                interaction(world.interaction.read_fixed(index))?
            };
            world.push(a, Value::Int(value))
        }
        // 0x175 (fn_0003D0D8): write an indexed interaction byte (fn_00016C80).
        0x175 => {
            let value = world.pop(a)?.int("interaction byte value")?;
            let index = world.pop(a)?.int("interaction byte index")?;
            if let Some(binding) = bound_history(world, a)? {
                let level = level
                    .as_deref_mut()
                    .ok_or_else(|| ActorError::Unsupported {
                        what: "actual byte history requires the shared level owner".into(),
                        site: None,
                    })?;
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("bound history owner missing".into()))?;
                if history.actual_reset_complete() {
                    history_result(history.write_actual_byte(
                        ByteWrite {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            index: index >> 12,
                            value: (value >> 12) as u8,
                            writer_condition: true,
                        },
                        level,
                    ))?;
                } else {
                    history_result(history.write_byte(
                        ByteWrite {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            index: index >> 12,
                            value: (value >> 12) as u8,
                            writer_condition: true,
                        },
                        &mut world.interaction,
                    ))?;
                }
                Ok(())
            } else if let Some(level) = level.as_deref_mut() {
                if level.initial_memory().is_some() {
                    level_result(level.write_interaction_fixed(index, value))
                } else {
                    interaction(world.interaction.write_fixed(index, value))
                }
            } else {
                interaction(world.interaction.write_fixed(index, value))
            }
        }
        // 0x176 (fn_0003D120): set a progress flag (fn_00016C94).
        0x176 => {
            let value = world.pop(a)?.int("flag value")?;
            let id = world.pop(a)?.int("flag")? >> 12;
            if world
                .progress_history
                .as_ref()
                .is_some_and(|history| history.actual_reset_complete())
            {
                let binding = bound_history(world, a)?.ok_or_else(|| {
                    ActorError::Range("actual flag history binding missing".into())
                })?;
                let level = level
                    .as_deref_mut()
                    .ok_or_else(|| ActorError::Unsupported {
                        what: "actual flag history requires the shared level owner".into(),
                        site: None,
                    })?;
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("bound history owner missing".into()))?;
                history_result(history.write_actual_flag(
                    FlagWrite {
                        binding,
                        script_pc: pc,
                        script_word: op,
                        id: crate::level_state::ProgressFlagId(id),
                        value: value != 0,
                        writer_condition: true,
                    },
                    level,
                ))
            } else {
                set_flag_with_level(world, level, id, value != 0)
            }
        }
        // 0x174 (fn_0003D1B0): push progress flag (top >> 12) << 12 (fn_00016DB8).
        0x174 => {
            let n = world.pop(a)?.int("flag")? >> 12;
            let f = if let Some(binding) = bound_history(world, a)? {
                let level = level.as_deref().ok_or_else(|| ActorError::Unsupported {
                    what: "progress history requires the shared level owner".into(),
                    site: None,
                })?;
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("bound history owner missing".into()))?;
                if history.actual_reset_complete() {
                    u8::from(history_result(history.read_actual_flag(
                        FlagRead {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            id: crate::level_state::ProgressFlagId(n),
                        },
                        level,
                    ))?)
                } else {
                    u8::from(history_result(history.read_flag(
                        FlagRead {
                            binding,
                            script_pc: pc,
                            script_word: op,
                            id: crate::level_state::ProgressFlagId(n),
                        },
                        level,
                    ))?)
                }
            } else {
                flag_with_level(world, level.as_deref(), n)?
            };
            world.push(a, Value::Int(i32::from(f) << 12))
        }
        // 0x1BA (fn_0003D264): set the actor's own flag (id [obj+0xC2], allocated by fn_00016C68 when
        // zero) to the popped value (fn_00016C94).
        0x1BA => {
            let v = world.pop(a)?.int("flag value")?;
            let mut id = world.actor(a)?.obj.u16(0xC2)?;
            if world
                .progress_history
                .as_ref()
                .is_some_and(|history| history.actual_reset_complete())
            {
                let binding = bound_history(world, a)?.ok_or_else(|| {
                    ActorError::Range("actual own-flag history binding missing".into())
                })?;
                let level = level
                    .as_deref_mut()
                    .ok_or_else(|| ActorError::Unsupported {
                        what: "actual own-flag history requires the shared level owner".into(),
                        site: None,
                    })?;
                if id == 0 {
                    id = {
                        let history = world.progress_history.as_mut().ok_or_else(|| {
                            ActorError::Range("bound history owner missing".into())
                        })?;
                        history_result(history.allocate_actual_flag(
                            binding,
                            crate::progress_history::ActualSite {
                                script_pc: pc,
                                script_word: op,
                                native_pc: 0x16C68,
                            },
                            level,
                        ))?
                    };
                    world.actor_mut(a)?.obj.set_u16(0xC2, id)?;
                }
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("bound history owner missing".into()))?;
                history_result(history.write_actual_flag(
                    FlagWrite {
                        binding,
                        script_pc: pc,
                        script_word: op,
                        id: crate::level_state::ProgressFlagId(i32::from(id)),
                        value: v != 0,
                        writer_condition: true,
                    },
                    level,
                ))
            } else {
                if id == 0 {
                    id = if let Some(level) = level.as_deref_mut() {
                        level.allocate_owned_flag_id().0
                    } else {
                        let id = world.engine.flags_next_id;
                        world.engine.flags_next_id = id.wrapping_add(1);
                        id
                    };
                    world.actor_mut(a)?.obj.set_u16(0xC2, id)?;
                }
                set_flag_with_level(world, level, i32::from(id), v != 0)
            }
        }
        // 0x189 / 0x18A / 0x1E9 / 0x1EA (fn_000454C4 / fn_000454F0 / fn_00045540 / fn_0004556C): start or
        // continue the object search of [obj+0xDC] (fn_000453F8, mode 0 or 1).
        0x189 | 0x1E9 => {
            let first = world.first_object();
            world.actor_mut(a)?.obj.set_value(
                0xDC,
                first.map_or(Value::ZERO, |o| Value::Ptr(Ptr::Object(o))),
            )?;
            search_objects(world, a, op == 0x1E9)
        }
        0x18A | 0x1EA => match world.actor(a)?.obj.value(0xDC)? {
            Value::Int(0) => world.push(a, Value::ZERO),
            v => {
                let Ptr::Object(i) = world.as_ptr(v, "search cursor")? else {
                    return Err(ActorError::Kind("search cursor is not an object".into()));
                };
                let next = world
                    .next_object(i)
                    .map_or(Value::ZERO, |n| Value::Ptr(Ptr::Object(n)));
                world.actor_mut(a)?.obj.set_value(0xDC, next)?;
                search_objects(world, a, op == 0x1EA)
            }
        },
        // 0x1AF (fn_00045694): push the word at (top >> 10).
        0x1AF => {
            let v = world.pop(a)?.int("array handle")? as u32;
            let address = v >> 10;
            // The flying-car train interpolates index63 with index64 of a64-word array.
            // 456B0 then reads the next live allocator header, not another payload word.
            let metadata = world
                .heap
                .frame_blocks()
                .map(|frames| frames.metadata_word(address))
                .transpose()
                .map_err(|e| ActorError::Range(e.to_string()))?
                .flatten();
            let w = match metadata {
                Some(word) => Value::Int(word as i32),
                None => world.load(world.resolve(address)?)?,
            };
            world.push(a, w)
        }
        // 0x1E2 (fn_00045774): copy (top >> 12) words from (third >> 10) to (second >> 10) (fn_0006595C).
        0x1E2 => {
            let n = world.pop(a)?.int("copy count")? >> 12;
            let dst = world.pop(a)?.int("copy destination")? as u32;
            let src = world.pop(a)?.int("copy source")? as u32;
            let (Ptr::Heap(d), Ptr::Heap(s)) =
                (world.resolve(dst >> 10)?, world.resolve(src >> 10)?)
            else {
                return unsupported("op 0x1E2 outside the script heap");
            };
            for k in 0..u32::try_from(n).map_err(|_| ActorError::Range("copy count".into()))? {
                let v = world.heap.value(s + 4 * k)?;
                world.heap.set_value(d + 4 * k, v)?;
            }
            Ok(())
        }
        // 0x1C9 (fn_000456F4): the 1-based index (20.12) of second in the table at (top >> 10), 0 if absent.
        0x1C9 => {
            let t = world.pop(a)?.int("table handle")? as u32;
            let v = world.pop(a)?;
            let Ptr::Heap(base) = world.resolve(t >> 10)? else {
                return unsupported("op 0x1C9 table outside the script heap");
            };
            let count = world.heap.u32(base)?;
            let mut k = 0x1000u32;
            let mut found = 0u32;
            while count >= k {
                let e = world.heap.value(base + 4 * (k >> 12))?;
                if words_equal(world, v, e)? {
                    found = k;
                    break;
                }
                k += 0x1000;
            }
            world.push(a, Value::Int(found as i32))
        }
        // 0xC5 (fn_0003E880): the position of bone (top >> 12) of the current animation frame, rotated by
        // the object matrix and moved to the object position, into [obj+0x124..0x12C].
        0xC5 => {
            let bone = (world.pop(a)?.int("bone")? as u32) >> 12;
            let rec = dpsx_record(world, world.actor(a)?.obj.value(0x138)?)?;
            let frame = world.actor(a)?.obj.u32(0x13C)?;
            let per_frame = match world.dpsx_ptr(rec + 0x1C)? {
                Some(Ptr::Dpsx(t)) => world.dpsx_ptr(t + 4 * frame)?,
                _ => None,
            };
            let v = if world.dpsx_u32(rec + 0x20)? != 0 && per_frame.is_none() {
                bone_keyframed(world, a, bone)?
            } else {
                let Some(Ptr::Dpsx(e)) = per_frame else {
                    return unsupported("op 0xC5 without a per-frame bone table");
                };
                let at = e + 24 * bone;
                [
                    i32::from(world.dpsx_i16(at + 0x12)?),
                    i32::from(world.dpsx_i16(at + 0x14)?),
                    i32::from(world.dpsx_i16(at + 0x16)?),
                ]
            };
            update_matrix_39490(world, a)?;
            let m = object_matrix(world, a)?;
            let out = apply_matrix_lv(&m, v);
            let ac = world.actor_mut(a)?;
            for k in 0..3u32 {
                let base = ac.obj.i32(0x78 + 4 * k)?;
                let o = out.get(k as usize).copied().unwrap_or(0);
                ac.obj.set_u32(0x124 + 4 * k, base.wrapping_add(o) as u32)?;
            }
            Ok(())
        }
        // 0x0C (fn_00040C00): initialize one event slot from its inline record.
        0x0C => event_init(world, a, pc),
        // 0x0D (fn_0003D080): the kind word of event slot `arg` ([[obj+0xA8] + 16 * arg]) = 0.
        0x0D => {
            let base = slot_base(world, a)?;
            let s = u32::try_from(arg)
                .ok()
                .and_then(|k| k.checked_mul(16))
                .and_then(|o| o.checked_add(base))
                .ok_or_else(|| ActorError::Range(format!("event slot {arg}")))?;
            world.heap.set_u32(s, 0)
        }
        // 0x88 (fn_0003E86C): [obj+0x9C] |= 0x40 (the event slots stop running, 0x0003A854).
        0x88 => set_9c(world, a, 0x40),
        // 0x8A (fn_00040B44): pop v; [obj+0x9C] |= 2 (yield), the wait halfword [obj+0xAC] = v >> 12.
        0x8A => {
            let v = world.pop(a)?.int("wait")?;
            set_9c(world, a, 0x2)?;
            world
                .actor_mut(a)?
                .obj
                .set_u16(0xAC, ((v as u32) >> 12) as u16)
        }
        // 0x8D (fn_00043B00): [obj+0x9C] |= 6 (yield and the removal bit the object phase tests).
        0x8D => set_9c(world, a, 0x6),
        // 0xD2 (fn_00043B64): push the next word (as op 0x45).
        0xD2 => {
            let ac = world.actor(a)?;
            let next = match ac.obj.value(0)? {
                Value::Ptr(Ptr::Dpsx(o)) => o,
                other => {
                    return Err(ActorError::Kind(format!("script position {other:?}")));
                }
            };
            let v = world.dpsx_u32(next)?;
            world
                .actor_mut(a)?
                .obj
                .set_value(0, Value::Ptr(Ptr::Dpsx(next + 4)))?;
            world.push(a, Value::Int(v as i32))
        }
        // 0xDB (fn_000414DC): pop a step; [obj+0x34] += fixmul(step, sin(h)), [obj+0x3C] +=
        // fixmul(step, cos(h)) for the heading h = [obj+0x28] >> 12 (table 0x000718F8).
        0xDB => {
            let step = world.pop(a)?.int("step")?;
            let h = world.actor(a)?.obj.i32(0x28)? >> 12;
            let dx = crate::math::fixmul(step, world.tables.sin(h));
            let dz = crate::math::fixmul(step, world.tables.cos(h));
            let ac = world.actor_mut(a)?;
            let x = ac.obj.i32(0x34)?.wrapping_add(dx);
            ac.obj.set_u32(0x34, x as u32)?;
            let z = ac.obj.i32(0x3C)?.wrapping_add(dz);
            ac.obj.set_u32(0x3C, z as u32)
        }
        // 0x11B (fn_0003DA50): pop into [obj+0xB4], then pop into [obj+0xB0].
        0x11B => {
            let b4 = world.pop(a)?;
            world.actor_mut(a)?.obj.set_value(0xB4, b4)?;
            let b0 = world.pop(a)?;
            world.actor_mut(a)?.obj.set_value(0xB0, b0)
        }
        // 0x109 (fn_00041268): store this object at [0x0007DCB0].
        0x109 => {
            let object = world.actor(a)?.object;
            world.engine.object_7dcb0 = Some(object);
            Ok(())
        }
        // 0xEC (fn_00043920): unlink this object and insert it immediately after the player.
        0xEC => {
            let object = world.actor(a)?.object;
            let player = world.player;
            world.move_object_after(object, player)
        }
        // 0xD9 (fn_0004368C): decode the object-construction request, then stop before fn_00039618.
        0xD9 => interaction_d9(world, a, pc),
        // 0xDD (fn_0003DF40): a sound of the object, recorded (see sound_play).
        0xDD => sound_play(world, a),
        // 0x152 (fn_00047B80): a dynamic light of the frame draw, recorded (see light_request).
        0x152 => light_request(world, a),
        // 0x7B (fn_0003F46C): turn toward the current path point by at most the popped step.
        0x7B => {
            let step = world.pop(a)?.int("path turn")?;
            let path = world.actor(a)?.obj.value(0x1C)?;
            let path = world.as_ptr(path, "path turn record")?;
            let Ptr::Dpsx(record) = path else {
                return Err(ActorError::Kind(format!("path turn record {path:?}")));
            };
            let ac = world.actor(a)?;
            let position = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let point = [
                world.dpsx_u32(record + 0x10)? as i32,
                world.dpsx_u32(record + 0x14)? as i32,
                world.dpsx_u32(record + 0x18)? as i32,
            ];
            let target = heading_4afac(world, point, position)?;
            let heading = world.actor(a)?.obj.i32(0x28)?;
            world
                .actor_mut(a)?
                .obj
                .set_u32(0x28, turn_toward(heading, target, step) as u32)
        }
        // 0x71 (fn_00040970): [0x90..0x98] = position, [0x84..0x8C] = angles (the reverse of 0x70).
        0x71 => {
            let ac = world.actor_mut(a)?;
            for (from, to) in [
                (0x34, 0x90),
                (0x38, 0x94),
                (0x3C, 0x98),
                (0x24, 0x84),
                (0x28, 0x88),
                (0x2C, 0x8C),
            ] {
                let v = ac.obj.value(from)?;
                ac.obj.set_value(to, v)?;
            }
            Ok(())
        }
        // 0x63 (fn_000441F4) / 0x64 (fn_00044220): [obj+0x28] = ([obj+0x28] - pop) & 0xFFFFFF /
        // ([obj+0x28] + pop) & 0xFFFFFF.
        0x63 | 0x64 => {
            let d = world.pop(a)?.int("heading step")?;
            let ac = world.actor_mut(a)?;
            let h = ac.obj.i32(0x28)?;
            let h = if op == 0x63 {
                h.wrapping_sub(d)
            } else {
                h.wrapping_add(d)
            };
            ac.obj.set_u32(0x28, (h as u32) & 0x00FF_FFFF)
        }
        // 5D/417EC, 5E/41854 (Y), 5F/413AC, 60/413EC (Z), 61/41584 and 62/415C4 (X) share
        // 41328; the even opcodes negate the popped word before rotation.
        0x5D..=0x62 => move_step_observed(
            world,
            a,
            crate::Site {
                actor: a,
                pc,
                word: op,
            },
            &mut crate::vm::Silent,
        ),
        // 0x6D (fn_0003EFC8): pop step, z, y, x; the heading [obj+0x28] turns toward the heading
        // fn_0004AFAC((x, y, z), position) by at most step (the turn of op 0x15D,
        // 0x0003F040..0x0003F0B4).
        0x6D => {
            let step = world.pop(a)?.int("turn")?;
            let z = world.pop(a)?.int("turn")?;
            let y = world.pop(a)?.int("turn")?;
            let x = world.pop(a)?.int("turn")?;
            let ac = world.actor(a)?;
            let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
            let h = ac.obj.i32(0x28)?;
            let target = heading_4afac(world, [x, y, z], pos)?;
            world
                .actor_mut(a)?
                .obj
                .set_u32(0x28, turn_toward(h, target, step) as u32)
        }
        // 0x1F5 (fn_0003FBC8 -> fn_0003FA50): pop z, x; the path segment holding (x, z) (see
        // path_segment).
        0x1F5 => {
            let z = world.pop(a)?.int("path point")?;
            let x = world.pop(a)?.int("path point")?;
            let found = path_segment(world, a, x, z)?;
            world.push(a, Value::Int(if found { 0x1000 } else { 0 }))
        }
        // 0x16F (fn_0003FCD4): the position x / z clamped into the box (bounds included) of the
        // points of the path cursor [obj+0x1C] and its next record (0x0003FD28..0x0003FD88).
        0x16F => {
            let c = match world.as_ptr(world.actor(a)?.obj.value(0x1C)?, "path cursor")? {
                Ptr::Dpsx(r) => r,
                p => return Err(ActorError::Kind(format!("path cursor {p:?}"))),
            };
            let n = path_next(world, a, c)?;
            let (x1, z1) = path_point(world, c)?;
            let (x2, z2) = path_point(world, n)?;
            let (min_x, max_x) = if x2 < x1 { (x2, x1) } else { (x1, x2) };
            let (min_z, max_z) = if z1 < z2 { (z1, z2) } else { (z2, z1) };
            let ac = world.actor_mut(a)?;
            let mut x = ac.obj.i32(0x34)?;
            if x < min_x {
                x = min_x;
            }
            if max_x < x {
                x = max_x;
            }
            ac.obj.set_u32(0x34, x as u32)?;
            let mut z = ac.obj.i32(0x3C)?;
            if z < min_z {
                z = min_z;
            }
            if max_z < z {
                z = max_z;
            }
            ac.obj.set_u32(0x3C, z as u32)
        }
        // 0x1B6 (fn_0003ED70): the wall query fn_00049B98 on the same geometry as the phase.
        0x1B6 => crate::physics::wall_query(world, a),
        // 0xC0 (fn_0003ECE0): the floor query fn_00048804(obj, [0x0007F1D0], [0x0007E51C])
        // (crate::physics::floor_query) on the scratchpad stack (fn_0006564C switches to
        // 0x1F8003F4 and back; the saved stack pointer goes to [0x0007F270], which only this pair
        // reads), with bit 0x40000 of [obj+0x9C] cleared during the query and restored after it
        // (0x0003ED00..0x0003ED0C, 0x0003ED4C..0x0003ED58).
        0xC0 => {
            let f = world.actor(a)?.obj.u32(0x9C)?;
            let kept = f & 0x4_0000;
            world.actor_mut(a)?.obj.set_u32(0x9C, f & 0xFFFB_FFFF)?;
            crate::physics::floor_query(world, a)?;
            let ac = world.actor_mut(a)?;
            let f = ac.obj.u32(0x9C)?;
            ac.obj.set_u32(0x9C, f | kept)
        }
        // 0x54 (fn_00044130): the model (see set_model).
        0x54 => set_model(world, a),
        // 0x65 (fn_0003EDCC) / 0x66 (fn_0003EDF8): [obj+0x2C] = ([obj+0x2C] - pop) & 0xFFFFFF /
        // ([obj+0x2C] + pop) & 0xFFFFFF. 0x68 (fn_00044278) subtracts on [obj+0x24]. The SP store
        // precedes the load. 0x67 (4424C) stays with the observed initial bridge (task 036).
        0x65 | 0x66 | 0x68 => {
            let d = world.pop(a)?.int("angle step")?;
            let (offset, add) = match op {
                0x65 => (0x2C, false),
                0x66 => (0x2C, true),
                _ => (0x24, false),
            };
            let ac = world.actor_mut(a)?;
            let v = ac.obj.i32(offset)?;
            let v = if add {
                v.wrapping_add(d)
            } else {
                v.wrapping_sub(d)
            };
            ac.obj.set_u32(offset, (v as u32) & 0x00FF_FFFF)
        }
        // Direct component callers share the same source implementation as the observed VM.
        0x1B5 => options::execute(
            world,
            a,
            crate::Site {
                actor: a,
                pc,
                word: op,
            },
            &mut crate::vm::Silent,
        ),
        // 0x154 (fn_00045058): push the executing object's own pointer (SW a0 then SP += 4).
        0x154 => {
            let object = world.actor(a)?.object;
            world.push(a, Value::Ptr(Ptr::Object(object)))
        }
        _ => unsupported(format!("opcode {op:#x}")),
    }
}

fn set_9c(world: &mut World, a: usize, bits: u32) -> Result<(), ActorError> {
    let ac = world.actor_mut(a)?;
    let v = ac.obj.u32(0x9C)?;
    ac.obj.set_u32(0x9C, v | bits)
}

/// The heap offset of actor `a`'s event slots `[obj+0xA8]`.
fn slot_base(world: &World, a: usize) -> Result<u32, ActorError> {
    match world.as_ptr(world.actor(a)?.obj.value(0xA8)?, "event slots")? {
        Ptr::Heap(o) => Ok(o),
        p => Err(ActorError::Kind(format!("event slots {p:?}"))),
    }
}

fn event_init(world: &mut World, a: usize, pc: u32) -> Result<(), ActorError> {
    let count = world.dpsx_u32(pc.wrapping_add(4))?;
    let slot = world.dpsx_u32(pc.wrapping_add(8))?;
    let next = pc
        .checked_add(12)
        .ok_or_else(|| ActorError::Range("event-init script position".into()))?;
    world
        .actor_mut(a)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(next)))?;
    let slot_count = u32::from(world.actor(a)?.obj.u8(0xAE)?);
    if slot >= slot_count {
        return Err(ActorError::Range(format!(
            "event-init slot {slot} above count {slot_count}"
        )));
    }
    let base = slot_base(world, a)?
        .checked_add(
            slot.checked_mul(16)
                .ok_or_else(|| ActorError::Range("event-init slot byte offset".into()))?,
        )
        .ok_or_else(|| ActorError::Range("event-init slot pointer".into()))?;
    let record = pc.wrapping_add(8).wrapping_add(count.wrapping_mul(4));
    let kind = world.dpsx_u32(record)? as i32;
    let value = world.dpsx_u32(record.wrapping_add(4))? as i32;
    let handler = world.dpsx_u32(record.wrapping_add(8))?;
    let handler_pc = next.wrapping_add(handler.wrapping_mul(4)).wrapping_sub(4);
    world.heap.set_value(base, Value::Int(kind))?;
    world.heap.set_value(base + 4, Value::Int(value))?;
    world
        .heap
        .set_value(base + 8, Value::Ptr(Ptr::Dpsx(handler_pc)))?;
    // 40C94 copies the original value before the kind-0x40 counter conversion.
    world.heap.set_value(base + 0xC, Value::Int(value))?;
    if kind == 0x40 {
        let counter = (value.wrapping_sub(1) as u32 >> 12) as i32;
        world.heap.set_value(base + 4, Value::Int(counter))?;
    }
    if kind == 0x10 {
        let random = world.rand_at(0x0004_0CE8);
        world
            .heap
            .set_value(base + 4, Value::Int((random % 90 + 2) as i32))?;
    }
    if kind == 8 {
        world.heap.set_value(base + 0xC, Value::ZERO)?;
        set_9c(world, a, 0x100)?;
    }
    Ok(())
}

/// The rotation matrix halfwords of `[obj+0x64..0x76]`.
pub fn object_matrix(world: &World, a: usize) -> Result<[i16; 9], ActorError> {
    let ac = world.actor(a)?;
    let mut m = [0i16; 9];
    for (k, e) in m.iter_mut().enumerate() {
        *e = ac.obj.i16(0x64 + 2 * k as u32)?;
    }
    Ok(m)
}

/// `fn_00013ED4(obj+0x24, obj+0x64)` (the accepted port `draw::rotation_matrix`).
pub fn update_matrix(world: &mut World, a: usize) -> Result<(), ActorError> {
    let ac = world.actor(a)?;
    let angles = [ac.obj.i32(0x24)?, ac.obj.i32(0x28)?, ac.obj.i32(0x2C)?];
    let m = hp2_potter_static_world::draw::rotation_matrix(&world.exe, angles)?;
    let ac = world.actor_mut(a)?;
    for (k, e) in m.iter().enumerate() {
        ac.obj.set_u16(0x64 + 2 * k as u32, *e as u16)?;
    }
    Ok(())
}

/// `fn_00039490`: the object matrix from its angles, scaled by `[obj+0xD0..0xD4]` ([`scale_matrix`])
/// unless all three halfwords OR to `0x1000` (`0x000394DC..0x000394FC`), then `[obj+0x78..0x80]` =
/// position.
pub fn update_matrix_39490(world: &mut World, a: usize) -> Result<(), ActorError> {
    update_matrix(world, a)?;
    scale_matrix(world, a)?;
    let ac = world.actor_mut(a)?;
    for k in 0..3u32 {
        let v = ac.obj.value(0x34 + 4 * k)?;
        ac.obj.set_value(0x78 + 4 * k, v)?;
    }
    Ok(())
}

/// The scaling of the object matrix `[obj+0x64..0x76]` by `[obj+0xD0]`, `[obj+0xD2]`, `[obj+0xD4]` that
/// `fn_00039490` (`0x000394DC..0x000395A4`) and the post phase `fn_0003B44C` (`0x0003B4FC..0x0003B5C4`)
/// run inline with the same instructions: nothing when the three halfwords OR to `0x1000`; otherwise
/// three `MVMVA`s (`sf = 1`, `lm = 0`, rotation matrix times the `IR` vector `(s, 0, 0)`, `(0, s, 0)`,
/// `(0, 0, s)`) whose `IR1..IR3` become the three columns (each element `R[i][j] * s_j >> 12`,
/// saturated to 16 bits). The words the guest stores with `swc2` leave the upper half of a 32-bit `IR`
/// behind: all but the last are overwritten by the next column's halfword stores, the last
/// (`swc2 IR3` to `+0x10`) leaves the sign of `m22` in the halfword `[obj+0x76]`.
pub fn scale_matrix(world: &mut World, a: usize) -> Result<(), ActorError> {
    let ac = world.actor(a)?;
    let scale = [ac.obj.u16(0xD0)?, ac.obj.u16(0xD2)?, ac.obj.u16(0xD4)?];
    if scale[0] | scale[1] | scale[2] == 0x1000 {
        return Ok(());
    }
    let m = object_matrix(world, a)?;
    let mut out = m;
    let mut last = 0i16;
    for (j, s) in scale.iter().enumerate() {
        let mut ir = [0i32; 3];
        if let Some(x) = ir.get_mut(j) {
            *x = i32::from(*s as i16);
        }
        let col = mvmva(&m, ir, true);
        for (i, v) in col.iter().enumerate() {
            let sat = (*v).clamp(-0x8000, 0x7FFF) as i16;
            if let Some(e) = out.get_mut(3 * i + j) {
                *e = sat;
            }
            if j == 2 && i == 2 {
                last = sat;
            }
        }
    }
    let ac = world.actor_mut(a)?;
    for (k, e) in out.iter().enumerate() {
        ac.obj.set_u16(0x64 + 2 * k as u32, *e as u16)?;
    }
    ac.obj.set_u16(0x76, if last < 0 { 0xFFFF } else { 0 })
}

fn mvmva(m: &[i16; 9], ir: [i32; 3], sf: bool) -> [i32; 3] {
    let ir = ir.map(|x| i64::from(x as i16));
    let row = |r: usize| -> i32 {
        let g = |c: usize| i64::from(m.get(3 * r + c).copied().unwrap_or(0));
        let sum = g(0) * ir[0] + g(1) * ir[1] + g(2) * ir[2];
        (if sf { sum >> 12 } else { sum }) as i32
    };
    [row(0), row(1), row(2)]
}

/// `ApplyMatrixLV` (`fn_00063618`): `v` split into `v >> 15` and `v & 0x7FFF` (sign-symmetric), two
/// `MVMVA`s (`sf = 0` and `sf = 1`), result `low + (high << 3)`.
pub fn apply_matrix_lv(m: &[i16; 9], v: [i32; 3]) -> [i32; 3] {
    let split = |x: i32| -> (i32, i32) {
        if x < 0 {
            let p = x.wrapping_neg();
            (-(p >> 15), -(p & 0x7FFF))
        } else {
            (x >> 15, x & 0x7FFF)
        }
    };
    let parts = v.map(split);
    let h = mvmva(m, parts.map(|p| p.0), false);
    let l = mvmva(m, parts.map(|p| p.1), true);
    [
        l[0].wrapping_add(h[0].wrapping_mul(8)),
        l[1].wrapping_add(h[1].wrapping_mul(8)),
        l[2].wrapping_add(h[2].wrapping_mul(8)),
    ]
}

/// `fn_00059C50(frame, rec)`: the keys around `frame` in the key table `[rec+0x24]` (`[rec+0x20]`
/// keys, each `+0xE` its frame): the last key with key frame <= frame, the key after it (none for the
/// last) and the 12-bit factor (`fn_00059AC8`), 0 for an exact key or without a next key.
fn keys_around(world: &World, rec: u32, frame: u32) -> Result<(u32, Option<u32>, i16), ActorError> {
    let count = world.dpsx_u32(rec + 0x20)?;
    let Some(Ptr::Dpsx(table)) = world.dpsx_ptr(rec + 0x24)? else {
        return Err(ActorError::Range(
            "keyframed record without a key table".into(),
        ));
    };
    let mut k0: Option<u32> = None;
    let mut k1: Option<u32>;
    let mut t0 = count.wrapping_sub(1) as i32;
    let mut kf;
    loop {
        k1 = k0;
        let idx = u32::try_from(t0).map_err(|_| ActorError::Range("key index below 0".into()))?;
        let Some(Ptr::Dpsx(key)) = world.dpsx_ptr(table + 4 * idx)? else {
            return Err(ActorError::Range("null key".into()));
        };
        k0 = Some(key);
        kf = (world.dpsx_u32(key + 0xC)? >> 16) & 0xFFFF;
        t0 -= 1;
        if frame >= kf {
            break;
        }
    }
    let k0 = k0.ok_or_else(|| ActorError::Range("no key".into()))?;
    if kf == frame {
        return Ok((k0, k1, 0));
    }
    let Some(k1v) = k1 else {
        return Ok((k0, None, 0));
    };
    let f1 = (world.dpsx_u32(k1v + 0xC)? >> 16) & 0xFFFF;
    let num = (frame.wrapping_sub(kf) as i32).wrapping_shl(12);
    let den = f1.wrapping_sub(kf) as i32;
    let q = num
        .checked_div(den)
        .ok_or_else(|| ActorError::Range("key factor".into()))?;
    Ok((k0, k1, q as i16))
}

/// `fn_00059B18(k0, k1, t)`: the halfwords `+8, +0xA, +0xC` of `k0` moved toward `k1` by `t / 4096`.
fn lerp_key(world: &World, k0: u32, k1: Option<u32>, t: i16) -> Result<[i16; 3], ActorError> {
    let mut out = [0i16; 3];
    for (i, o) in out.iter_mut().enumerate() {
        let off = 8 + 2 * i as u32;
        let a = world.dpsx_i16(k0 + off)?;
        let b = match k1 {
            Some(k) => world.dpsx_i16(k + off)?,
            None => return Err(ActorError::Range("interpolation without a next key".into())),
        };
        let d = (i32::from(b) - i32::from(a)).wrapping_mul(i32::from(t)) >> 12;
        *o = (a as u16).wrapping_add(d as u16) as i16;
    }
    Ok(out)
}

fn lerp3(x: [i16; 3], y: [i16; 3], t: i16) -> [i16; 3] {
    let mut out = [0i16; 3];
    for i in 0..3 {
        let a = x.get(i).copied().unwrap_or(0);
        let b = y.get(i).copied().unwrap_or(0);
        let d = (i32::from(b) - i32::from(a)).wrapping_mul(i32::from(t)) >> 12;
        if let Some(o) = out.get_mut(i) {
            *o = (a as u16).wrapping_add(d as u16) as i16;
        }
    }
    out
}

/// `fn_00059CE4(obj, bone)`: the keyframed bone vector, blended with the secondary animation by its
/// weight `[sec+0x1C]` when `0 < weight < 0x1000` (the secondary keys are read at bone 0, as the
/// original does: `0x00059FF0` does not add the bone offset).
fn bone_keyframed(world: &World, a: usize, bone: u32) -> Result<[i32; 3], ActorError> {
    let ac = world.actor(a)?;
    let rec = dpsx_record(world, ac.obj.value(0x138)?)?;
    let frame = ac.obj.u32(0x13C)?;
    let (k0, k1, t) = keys_around(world, rec, frame)?;
    let sec = world.secondary(a)?;
    if let Some(s) = sec
        && !world.heap.value(s)?.is_zero()
        && world.heap.u32(s + 0xC)? & 1u32.wrapping_shl(bone) != 0
    {
        // 59D68/59D94 deliberately use MAIN ROOT ZERO, unlike pose's obj+155 anchor.
        let main_root = key_translation(world, k0, k1, t)?;
        let overlay = dpsx_record(world, world.heap.value(s)?)?;
        let (s0, s1, st) = keys_around(world, overlay, world.heap.u32(s + 4)?)?;
        let overlay_root = key_translation(world, s0, s1, st)?;
        let offset = bone.wrapping_mul(16);
        let overlay_bone = key_translation(
            world,
            s0.wrapping_add(offset),
            s1.map(|k| k.wrapping_add(offset)),
            st,
        )?;
        // SW results stay full signed words; there is no intermediate SH truncation here.
        let mut result = main_root.map(i32::from);
        for ((out, root), bone) in result.iter_mut().zip(overlay_root).zip(overlay_bone) {
            *out = out
                .wrapping_sub(i32::from(root))
                .wrapping_add(i32::from(bone));
        }
        return Ok(result);
    }
    let k0 = k0 + 16 * bone;
    let k1 = k1.map(|k| k + 16 * bone);
    let sec_rec = match sec {
        Some(s) => match world.heap.value(s + 0x10)? {
            Value::Int(0) => None,
            v => Some((s, dpsx_record(world, v)?)),
        },
        None => None,
    };
    if t == 0 && sec_rec.is_none() {
        return Ok([
            i32::from(world.dpsx_i16(k0 + 8)?),
            i32::from(world.dpsx_i16(k0 + 0xA)?),
            i32::from(world.dpsx_i16(k0 + 0xC)?),
        ]);
    }
    if let Some((s, srec)) = sec_rec {
        let w = world.heap.u32(s + 0x1C)?;
        if w != 0 && w < 0x1000 {
            let sframe = world.heap.u32(s + 0x14)?;
            let (s0, s1, st) = keys_around(world, srec, sframe)?;
            let v1 = if t == 0 {
                lerp_key(world, k0, Some(k0), 0)?
            } else {
                lerp_key(world, k0, k1, t)?
            };
            let v2 = if st == 0 {
                lerp_key(world, s0, Some(s0), 0)?
            } else {
                lerp_key(world, s0, s1, st)?
            };
            let out = lerp3(v1, v2, w as i16);
            return Ok(out.map(i32::from));
        }
    }
    let out = if t == 0 {
        lerp_key(world, k0, Some(k0), 0)?
    } else {
        lerp_key(world, k0, k1, t)?
    };
    Ok(out.map(i32::from))
}

fn key_translation(
    world: &World,
    k0: u32,
    k1: Option<u32>,
    t: i16,
) -> Result<[i16; 3], ActorError> {
    if t == 0 {
        Ok([
            world.dpsx_i16(k0.wrapping_add(8))?,
            world.dpsx_i16(k0.wrapping_add(10))?,
            world.dpsx_i16(k0.wrapping_add(12))?,
        ])
    } else {
        lerp_key(world, k0, k1, t)
    }
}

/// Applies the next recorded LCG state of a verification run (see `World::rng_input`).
pub(crate) fn take_rng_input(world: &mut World) -> Result<(), ActorError> {
    if let Some(q) = world.rng_input.as_mut() {
        let seed = q.pop_front().ok_or_else(|| {
            ActorError::Range(
                "verification run without a recorded LCG state for a random op".into(),
            )
        })?;
        world.rand.seed = seed;
    }
    Ok(())
}

pub(crate) fn dpsx_record(world: &World, v: Value) -> Result<u32, ActorError> {
    match world.as_ptr(v, "animation record")? {
        Ptr::Dpsx(r) => Ok(r),
        p => Err(ActorError::Kind(format!("animation record {p:?}"))),
    }
}

fn words_equal(world: &World, x: Value, y: Value) -> Result<bool, ActorError> {
    Ok(match (x, y) {
        (Value::Int(p), Value::Int(q)) => p == q,
        (Value::Ptr(p), Value::Ptr(q)) => p == q,
        (Value::Int(0), Value::Ptr(_)) | (Value::Ptr(_), Value::Int(0)) => false,
        (Value::Int(i), Value::Ptr(p)) | (Value::Ptr(p), Value::Int(i)) => {
            world.resolve(i as u32)? == p
        }
    })
}

/// `fn_00040674`'s random: `rand() % n` (`n <= 0xFFFF`) or `(rand() + (rand() << 16)) % n`, masks for
/// powers of two; 0 for `n == 0`. The calls carry their original return addresses: `0x000406D8`
/// (`rand() % n`), `0x000406FC`/`0x00040704` (the wide remainder), `0x0004074C` (`rand() & (n - 1)`),
/// `0x00040764`/`0x0004076C` (the wide mask).
fn random_below(world: &mut World, n: u32) -> Result<u32, ActorError> {
    if n == 0 {
        return Ok(0);
    }
    let wide = |w: &mut World, ra: [u32; 2]| {
        let lo = w.rand_at(ra[0]);
        let hi = w.rand_at(ra[1]);
        lo.wrapping_add(hi << 16)
    };
    if n & n.wrapping_sub(1) != 0 {
        let r = if n <= 0xFFFF {
            world.rand_at(0x0004_06D8)
        } else {
            wide(world, [0x0004_06FC, 0x0004_0704])
        };
        Ok(r % n)
    } else {
        let r = if n <= 0xFFFF {
            world.rand_at(0x0004_074C)
        } else {
            wide(world, [0x0004_0764, 0x0004_076C])
        };
        Ok(r & n.wrapping_sub(1))
    }
}

/// `fn_00040878`'s random: `(rand() - rand()) % n` (signed remainder) or the 32-bit pair version. The
/// calls carry their original return addresses: `0x000408D4`/`0x000408DC` (`n <= 0xFFFF`), else
/// `0x000408EC`/`0x000408F4` (the first pair) and `0x00040900`/`0x00040908` (the second).
fn random_signed(world: &mut World, n: i32) -> Result<i32, ActorError> {
    if n == 0 {
        return Ok(0);
    }
    let d = if n <= 0xFFFF {
        let a = world.rand_at(0x0004_08D4) as i32;
        let b = world.rand_at(0x0004_08DC) as i32;
        a.wrapping_sub(b)
    } else {
        let a0 = world.rand_at(0x0004_08EC);
        let a1 = world.rand_at(0x0004_08F4);
        let a = a0.wrapping_add(a1 << 16) as i32;
        let b0 = world.rand_at(0x0004_0900);
        let b1 = world.rand_at(0x0004_0908);
        let b = b0.wrapping_add(b1 << 16) as i32;
        a.wrapping_sub(b)
    };
    d.checked_rem(n)
        .ok_or_else(|| ActorError::Range("random remainder".into()))
}

fn flag_byte(world: &World, n: i32) -> Result<(usize, u32), ActorError> {
    // fn_00016DB8: indices 0xC8..0xFF are level flags at +0x1930 + n - 0xC8 + [gp+0x3A0].
    let (base, idx) = if (n.wrapping_sub(0xC8) as u32) < 0x38 {
        (
            FLAGS_LEVEL,
            n - 0xC8 + i32::from(world.engine.flags_level_base),
        )
    } else {
        (0, n)
    };
    let byte = if idx < 0 { (idx + 7) >> 3 } else { idx >> 3 };
    let at = usize::try_from(i64::from(byte) + base as i64)
        .map_err(|_| ActorError::Range(format!("flag {n}")))?;
    if at >= world.engine.flags.len() {
        return unsupported(format!("progress flag {n} outside the kept flag bytes"));
    }
    Ok((at, (idx & 7) as u32))
}

/// `fn_00016DB8(obj, n)`.
pub fn flag(world: &World, n: i32) -> Result<u8, ActorError> {
    let (at, bit) = flag_byte(world, n)?;
    let b = world.engine.flags.get(at).copied().unwrap_or(0);
    Ok((b >> bit) & 1)
}

fn flag_with_level(
    world: &World,
    level: Option<&crate::level_state::LevelState>,
    n: i32,
) -> Result<u8, ActorError> {
    match level {
        Some(level) => level
            .progress_flag(crate::level_state::ProgressFlagId(n))
            .map(u8::from)
            .map_err(|error| ActorError::Unsupported {
                what: error.to_string(),
                site: None,
            }),
        None => flag(world, n),
    }
}

fn set_flag_with_level(
    world: &mut World,
    level: Option<&mut crate::level_state::LevelState>,
    n: i32,
    value: bool,
) -> Result<(), ActorError> {
    match level {
        Some(level) => level
            .set_progress_flag(crate::level_state::ProgressFlagId(n), value)
            .map_err(|error| ActorError::Unsupported {
                what: error.to_string(),
                site: None,
            }),
        None => set_flag(world, n, value),
    }
}

/// `fn_00016C94(obj, n, value)`.
pub fn set_flag(world: &mut World, n: i32, value: bool) -> Result<(), ActorError> {
    let (at, bit) = flag_byte(world, n)?;
    let b = world
        .engine
        .flags
        .get_mut(at)
        .ok_or_else(|| ActorError::Range("flag byte".into()))?;
    if value {
        *b |= 1 << bit;
    } else {
        *b &= !(1 << bit);
    }
    Ok(())
}

/// `fn_000453F8(obj, mode)`: pops a group mask and moves the cursor `[obj+0xDC]` to the first object
/// from it on whose `[+0xA4]` matches (any object for mask 0), that is not the actor itself, not
/// hidden (mode 1: `[+0xA0]` neither `0x18000` nor `0x880` fully set) and not removed (`[+0x9C] & 4`);
/// pushes `0x1000` when found, else 0 (cursor left null).
fn search_objects(world: &mut World, a: usize, check_visibility: bool) -> Result<(), ActorError> {
    let mask = world.pop(a)?.int("search mask")? as u32;
    let me = world.actor(a)?.object;
    loop {
        let Value::Ptr(Ptr::Object(i)) = world.actor(a)?.obj.value(0xDC)? else {
            return world.push(a, Value::ZERO);
        };
        let a4 = props::object_word(world, i, 0xA4)?.int("[obj+0xA4]")? as u32;
        let candidate = a4 & mask != 0 || mask == 0;
        if candidate && i != me {
            let a0 = props::object_word(world, i, 0xA0)?.int("[obj+0xA0]")? as u32;
            let hidden = check_visibility && (a0 & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880);
            let f9c = props::object_word(world, i, 0x9C)?.int("[obj+0x9C]")? as u32;
            if !hidden && f9c & 4 == 0 {
                return world.push(a, Value::Int(0x1000));
            }
        }
        let next = world
            .next_object(i)
            .map_or(Value::ZERO, |n| Value::Ptr(Ptr::Object(n)));
        world.actor_mut(a)?.obj.set_value(0xDC, next)?;
    }
}

/// `fn_0003CF10(a, b)`: `(a - b) & 0xFFFFFF`, moved below zero when above `0x7FF000` (a 20.12
/// angle difference wrapped to −2048..2047 degrees·4096/360 units).
pub fn angle_difference(a: i32, b: i32) -> i32 {
    let d = (a.wrapping_sub(b) as u32) & 0x00FF_FFFF;
    let d = d as i32;
    if 0x007F_F000 < d {
        d.wrapping_add(0xFF00_0000u32 as i32)
    } else {
        d
    }
}

/// Op `0x15D` (`fn_0003F81C`): the heading `h` turned toward `target` by at most `step`
/// (unsigned compare at `0x0003F880`), masked to 24 bits.
pub fn turn_toward(h: i32, target: i32, step: i32) -> i32 {
    let mut v1 = target.wrapping_sub(h);
    if 0x007F_F000 < v1 {
        v1 = v1.wrapping_add(0xFF00_0000u32 as i32);
    }
    if v1 < (0xFF80_1000u32 as i32) {
        v1 = v1.wrapping_add(0x0100_0000);
    }
    let mut mag = v1.wrapping_abs();
    if (step as u32) < (mag as u32) {
        mag = step;
    }
    let r = if v1 > 0 {
        h.wrapping_add(mag)
    } else {
        h.wrapping_sub(mag)
    };
    r & 0x00FF_FFFF
}

/// Op `0x7D` (`fn_000412B4`): pop an animation record into `[obj+0x138]`; when non-null restart it
/// (speed `0x1000` at `+0x140`, frame 0 at `+0x13C`, fraction 0 at `+0x142`, flag 8 in `[obj+0x9C]`).
/// A record with a callback word `[rec+0x10]` calls `fn_000235F8`, which is not ported.
pub fn set_animation(world: &mut World, a: usize) -> Result<(), ActorError> {
    let v = world.pop(a)?;
    let rec = match v {
        Value::Int(0) => None,
        v => match world.as_ptr(v, "animation record")? {
            Ptr::Dpsx(r) => Some(r),
            p => return Err(ActorError::Kind(format!("animation record {p:?}"))),
        },
    };
    let ac = world.actor_mut(a)?;
    ac.obj
        .set_value(0x138, rec.map_or(Value::ZERO, |r| Value::Ptr(Ptr::Dpsx(r))))?;
    let Some(rec) = rec else {
        return Ok(());
    };
    ac.obj.set_u16(0x140, 0x1000)?;
    ac.obj.set_u32(0x13C, 0)?;
    ac.obj.set_u16(0x142, 0)?;
    let f = ac.obj.u32(0x9C)?;
    ac.obj.set_u32(0x9C, f | 0x8)?;
    if world.dpsx_u32(rec + 0x10)? != 0 {
        return unsupported("animation record with a callback word (fn_000235F8)");
    }
    Ok(())
}

/// `fn_0004AFAC(point, pos)`: `ratan2(point.x - pos.x, point.z - pos.z) & 0xFFF`, as 20.12.
pub fn heading_4afac(world: &World, point: [i32; 3], pos: [i32; 3]) -> Result<i32, ActorError> {
    let x = point[0].wrapping_sub(pos[0]);
    let z = point[2].wrapping_sub(pos[2]);
    Ok((world.tables.ratan2(x, z)? & 0xFFF) << 12)
}

/// `Square0` (`fn_0006599C`): the GTE `SQR` (`sf = 0`) of three words loaded into `IR1..IR3`
/// (16-bit sign-extended), results from `MAC1..MAC3`.
pub fn square0(v: [i32; 3]) -> [i32; 3] {
    v.map(|x| {
        let ir = i32::from(x as i16);
        ir.wrapping_mul(ir)
    })
}

/// `Square12` (`fn_0006565C`): `SQR` with `sf = 1` of three words loaded into `IR1..IR3`.
pub fn square12(v: [i32; 3]) -> [i32; 3] {
    v.map(|x| {
        let ir = i32::from(x as i16);
        ir.wrapping_mul(ir) >> 12
    })
}

/// `fn_0004AFFC(a, b)`: `ratan2(d.y, sqrt(sq.x + sq.z)) & 0xFFF` as 20.12, `d = a - b`,
/// `sq = Square12(d)`.
pub fn pitch_4affc(world: &World, a: [i32; 3], b: [i32; 3]) -> Result<i32, ActorError> {
    let d = [
        a[0].wrapping_sub(b[0]),
        a[1].wrapping_sub(b[1]),
        a[2].wrapping_sub(b[2]),
    ];
    let sq = square12(d);
    let r = world.tables.sqrt(sq[0].wrapping_add(sq[2]))?;
    Ok((world.tables.ratan2(d[1], r)? & 0xFFF) << 12)
}

/// `fn_0004AF54(a, b)`: the squared horizontal distance of `(a - b) >> 6` (`y = 0`).
pub fn flat_distance_squared_4af54(a: [i32; 3], b: [i32; 3]) -> i32 {
    let d = [
        a[0].wrapping_sub(b[0]) >> 6,
        0,
        a[2].wrapping_sub(b[2]) >> 6,
    ];
    let s = square0(d);
    s[0].wrapping_add(s[2])
}

/// `fn_0004AEF4(a, b)`: the horizontal distance `SquareRoot0` of the same squares.
pub fn flat_distance_4aef4(world: &World, a: [i32; 3], b: [i32; 3]) -> Result<i32, ActorError> {
    world.tables.sqrt(flat_distance_squared_4af54(a, b))
}

/// `fn_0004AE7C(a, b)`: the squared distance of `(a - b) >> 6` in three dimensions.
pub fn distance_squared_4ae7c(a: [i32; 3], b: [i32; 3]) -> i32 {
    let d = [
        a[0].wrapping_sub(b[0]) >> 6,
        a[1].wrapping_sub(b[1]) >> 6,
        a[2].wrapping_sub(b[2]) >> 6,
    ];
    let s = square0(d);
    s[0].wrapping_add(s[1]).wrapping_add(s[2])
}

/// A request of ops `0xA7`/`0x121` to the sound module, recorded instead of played. (Op `0x1A4` and the
/// owner unlink `fn_00053A64` of an actor's removal, which earlier tasks recorded here as
/// `Position`/`StopAll`, belong to the graphics records of [`crate::effects`].)
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum SoundRequest {
    /// Op `0xA7` (`fn_0003E0DC`): start sound with the popped `(third, second, top)` words.
    Start {
        /// Actor index.
        actor: usize,
        /// The three popped words, deepest first.
        args: [i32; 3],
    },
    /// Op `0x121` (`fn_0003E1C8`) when its gate passes: a voice status query.
    Status {
        /// Actor index.
        actor: usize,
        /// The popped argument.
        arg: i32,
    },
    /// The removal `fn_0003A0C0` of an object with a sound handle `[obj+0xBC]` (`0x0003A180..0x0003A194`):
    /// `fn_00052CF0([obj+0xAF], [obj+0xBC])`, which passes the module's word `[0x0007D9F4 + 4 * slot]` to
    /// `fn_00050CBC`.
    Release {
        /// Actor index.
        actor: usize,
        /// The byte `[obj+0xAF]`.
        slot: u8,
        /// The sound handle `[obj+0xBC]`, saved before final removal clears that word.
        handle: u32,
    },
    /// Op `0xDD` (`fn_0003DF40`) outside update mode 5: a sound of the object.
    Play {
        /// Actor index.
        actor: usize,
        /// The two popped words, deepest first (the sound, then the word whose `>> 12` is passed on).
        args: [i32; 2],
    },
}

/// Op `0x152` (`fn_00047B80` → `fn_0001ECA4`): an entry of the dynamic light table `[0x0007F28C]` (8
/// entries of 0x24 bytes) for the object, which the frame draw's light pass `fn_0001EF2C` (called at
/// `0x0001EBC0`, after the portal traversal) applies to the world and `fn_0001EC78` (`0x0001EBC8`)
/// clears again. The request is recorded here; [`crate::world_light`] implements the reached
/// `channel_count = 3` table/apply/undo subset, and the host renderer consumes its color writes.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct LightRequest {
    /// Actor index.
    pub actor: usize,
    /// `fn_0001ECA4`'s `a1..a3`: the deepest popped word `>> 12`, the second as is, the top `>> 12`.
    pub args: [i32; 3],
    /// The object's position `+0x34/+0x38/+0x3C`, which `fn_0001ECA4` copies into the entry.
    pub position: [i32; 3],
}

/// Historical continuation implementation of `0xDD`; native startup defers to its sound owner.
/// Pops the top and the second word; in update mode 5 (`[0x0007DBB8]`, `0x0003DF80`)
/// nothing else happens, otherwise the sound module is asked to play (`fn_0003DB68`, then a voice from
/// `fn_00052B80` whose bit goes into `[obj+0xB8]`, `0x0003DFE4`). The module is not ported (as for op
/// `0xA7`), so the request is recorded and no voice bit is set.
pub fn sound_play(world: &mut World, a: usize) -> Result<(), ActorError> {
    let top = world.pop(a)?.int("sound")?;
    let second = world.pop(a)?.int("sound")?;
    if world.engine.word(0x0007_DBB8)? != 5 {
        world.sound.push(SoundRequest::Play {
            actor: a,
            args: [second, top],
        });
    }
    Ok(())
}

/// Op `0x152`: pops three words (`0x00047B88..0x00047BC0`) and records [`LightRequest`].
pub fn light_request(world: &mut World, a: usize) -> Result<(), ActorError> {
    let top = world.pop(a)?.int("light")?;
    let second = world.pop(a)?.int("light")?;
    let deepest = world.pop(a)?.int("light")?;
    let ac = world.actor(a)?;
    let position = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
    world.world_light_requested = true;
    world.light_requests.push(LightRequest {
        actor: a,
        args: [
            ((deepest as u32) >> 12) as i32,
            second,
            ((top as u32) >> 12) as i32,
        ],
        position,
    });
    Ok(())
}

/// Historical continuation implementation of `0xA7`; native startup defers to its sound owner.
/// Recorded only: the sound module (`fn_0003DB68` writes its request block
/// `0x0007F7B8..0x0007F7E4`, `fn_00052B80` allocates a voice) is not ported, so no voice bit is set in
/// `[obj+0xB8]` (read only by the sound ops `0xA7`/`0x121` and the module's per-frame cleanup
/// `fn_0003B7B0`).
pub fn sound_start(world: &mut World, a: usize) -> Result<(), ActorError> {
    let t1 = world.pop(a)?.int("sound")?;
    let a0 = world.pop(a)?.int("sound")?;
    let a3 = world.pop(a)?.int("sound")?;
    world.sound.push(SoundRequest::Start {
        actor: a,
        args: [a3, a0, t1],
    });
    Ok(())
}

/// Op `0x121`: the gate of `fn_0003E1C8` (`[obj+0xBC]`, `[obj+0xB8]`, argument `-1`) is ported; when it
/// passes, the module's answer (`fn_00052C14`/`fn_00052DC0`) is the documented model "no voice of
/// this object is active", i.e. `-1`, the value the reference returned on every call of the scenario.
pub fn sound_status(world: &mut World, a: usize) -> Result<(), ActorError> {
    let arg = world.pop(a)?.int("sound status")?;
    let ac = world.actor(a)?;
    let gate = !ac.obj.value(0xBC)?.is_zero() && ac.obj.u32(0xB8)? != 0 && arg != -1;
    if gate {
        world.sound.push(SoundRequest::Status { actor: a, arg });
    }
    world.push(a, Value::Int(-1))
}

/// Op `0x54` (`fn_00044130`): pops a model header (a `DPSX` record) into `[obj+0xCC]`; bit `0x20` of
/// `[obj+0xA0]` is set when the model's word `+0x5C` is non-null, else cleared
/// (`0x00044148..0x00044178`); bit `0x80` of `[obj+0x9C]` is set when the model's `+0x54` is 1 and
/// the halfword `+0x12` of the record `[model+0x58]` holds `0x100`, else cleared
/// (`0x0004417C..0x000441DC`).
pub fn set_model(world: &mut World, a: usize) -> Result<(), ActorError> {
    let v = world.pop(a)?;
    let model = match v {
        Value::Int(0) => None,
        v => match world.as_ptr(v, "model")? {
            Ptr::Dpsx(m) => Some(m),
            p => return Err(ActorError::Kind(format!("model {p:?}"))),
        },
    };
    world.actor_mut(a)?.obj.set_value(
        0xCC,
        model.map_or(Value::ZERO, |m| Value::Ptr(Ptr::Dpsx(m))),
    )?;
    let (bit20, bit80) = match model {
        None => (false, false),
        Some(m) => {
            let bit20 = !world.load(Ptr::Dpsx(m + 0x5C))?.is_zero();
            let bit80 = world.dpsx_u32(m + 0x54)? == 1 && {
                let Some(Ptr::Dpsx(r)) = world.dpsx_ptr(m + 0x58)? else {
                    return Err(ActorError::Range(format!(
                        "model +{m:#x}: record [+0x58] is null"
                    )));
                };
                world.dpsx_u32(r + 0x10)? & 0x0100_0000 != 0
            };
            (bit20, bit80)
        }
    };
    let ac = world.actor_mut(a)?;
    let a0 = ac.obj.u32(0xA0)?;
    ac.obj
        .set_u32(0xA0, if bit20 { a0 | 0x20 } else { a0 & !0x20 })?;
    let f = ac.obj.u32(0x9C)?;
    ac.obj
        .set_u32(0x9C, if bit80 { f | 0x80 } else { f & !0x80 })
}

/// `fn_00041328(obj, v)`: the position `+0x34..+0x3C` plus `ApplyMatrixLV(R, v)` for the rotation `R`
/// of the angles `+0x24..+0x2C` (`fn_00013ED4` into a frame matrix; `[obj+0x64]` is not written).
pub(crate) fn move_step_observed(
    world: &mut World,
    a: usize,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    // Wrapper SP-store PC, vector lane (sp+0x10/0x14/0x18) and NEGU of the popped word.
    let (sp_pc, lane, negate) = match site.word & 0xFFFF {
        0x5D => (0x41808, 1, false),
        0x5E => (0x41870, 1, true),
        0x5F => (0x413C8, 2, false),
        0x60 => (0x41408, 2, true),
        0x61 => (0x415A0, 0, false),
        0x62 => (0x415E0, 0, true),
        op => {
            return Err(ActorError::Kind(format!(
                "41328 local movement wrapper for opcode {op:#x}"
            )));
        }
    };
    let ac = world.actor(a)?;
    let object = world.guest_address(Ptr::Object(ac.object))?;
    let sp = ac.sp.wrapping_sub(1);
    let offset = ac.frame.wrapping_add(sp.wrapping_mul(4));
    world.actor_mut(a)?.set_stack_pointer(sp)?;
    observer.store(
        a,
        site,
        crate::effect_nodes::Store {
            pc: sp_pc,
            address: object.wrapping_add(4),
            width: 4,
            value: world.guest.heap_base.wrapping_add(offset),
        },
    );
    let d = world.heap.value(offset)?.int("local movement step")?;
    let d = if negate { d.wrapping_neg() } else { d };
    let mut v = [0, 0, 0];
    if let Some(slot) = v.get_mut(lane) {
        *slot = d;
    }
    let ac = world.actor(a)?;
    let angles = [ac.obj.i32(0x24)?, ac.obj.i32(0x28)?, ac.obj.i32(0x2C)?];
    let m = hp2_potter_static_world::draw::rotation_matrix(&world.exe, angles)?;
    let d = apply_matrix_lv(&m, v);
    for ((pc, off), dk) in [(0x4136C, 0x34), (0x41380, 0x38), (0x41394, 0x3C)]
        .into_iter()
        .zip(d)
    {
        let value = world.actor(a)?.obj.i32(off)?.wrapping_add(dk) as u32;
        world.actor_mut(a)?.obj.set_u32(off, value)?;
        observer.store(
            a,
            site,
            crate::effect_nodes::Store {
                pc,
                address: object.wrapping_add(off),
                width: 4,
                value,
            },
        );
    }
    Ok(())
}

/// The point `(+0x10, +0x18)` (x, z) of a path record.
fn path_point(world: &World, rec: u32) -> Result<(i32, i32), ActorError> {
    let field = |offset: u32| {
        rec.checked_add(offset).ok_or_else(|| {
            ActorError::Range(format!("path point field offset {rec:#x}+{offset:#x}"))
        })
    };
    Ok((
        world.dpsx_u32(field(0x10)?)? as i32,
        world.dpsx_u32(field(0x18)?)? as i32,
    ))
}

/// A path record's link `+0` (a `DPSX` record), the object's first record `[obj+0x14]` when null.
fn path_next(world: &World, a: usize, rec: u32) -> Result<u32, ActorError> {
    let next = match world.dpsx_ptr(rec)? {
        Some(p) => Value::Ptr(p),
        None => world.actor(a)?.obj.value(0x14)?,
    };
    match world.as_ptr(next, "path record")? {
        Ptr::Dpsx(r) => Ok(r),
        p => Err(ActorError::Kind(format!("path record {p:?}"))),
    }
}

/// `fn_0003FA50(obj, x, z)`: from the cursor `c = [obj+0x1C]`, whether `(x, z)` lies in the box
/// (bounds included) of the points of `c` and of its next record `n`; if so the cursor stays and the
/// result is true. Otherwise the cursor becomes the record after `n` (`[n]`, the first record when
/// null: `0x0003FADC..0x0003FAF4` reads the link of `n`, not of `c`) and the test repeats until the
/// cursor is back at its start (false, the cursor at the start).
fn path_segment(world: &mut World, a: usize, x: i32, z: i32) -> Result<bool, ActorError> {
    path_segment_inner(world, a, x, z, None)
}

pub(crate) fn path_segment_observed(
    world: &mut World,
    a: usize,
    x: i32,
    z: i32,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<bool, ActorError> {
    path_segment_inner(world, a, x, z, Some((site, observer)))
}

fn path_segment_inner(
    world: &mut World,
    a: usize,
    x: i32,
    z: i32,
    mut observed: Option<(crate::Site, &mut dyn crate::vm::Observer)>,
) -> Result<bool, ActorError> {
    let cursor = |w: &World| -> Result<u32, ActorError> {
        match w.as_ptr(w.actor(a)?.obj.value(0x1C)?, "path cursor [obj+0x1C]")? {
            Ptr::Dpsx(r) => Ok(r),
            p => Err(ActorError::Kind(format!("path cursor {p:?}"))),
        }
    };
    let start = cursor(world)?;
    // the records form a ring; a walk longer than the chunk's records cannot return
    for _ in 0..0x1_0000 {
        let c = cursor(world)?;
        let n = path_next(world, a, c)?;
        let (x1, z1) = path_point(world, c)?;
        let (x2, z2) = path_point(world, n)?;
        let (min_x, max_x) = if x2 < x1 { (x2, x1) } else { (x1, x2) };
        let (min_z, max_z) = if z1 < z2 { (z1, z2) } else { (z2, z1) };
        if !(x < min_x || max_x < x || z < min_z || max_z < z) {
            return Ok(true);
        }
        let after = path_next(world, a, n)?;
        let address = if observed.is_some() {
            Some(world.guest_address(Ptr::Field {
                actor: a,
                offset: 0x1C,
            })?)
        } else {
            None
        };
        world
            .actor_mut(a)?
            .obj
            .set_value(0x1C, Value::Ptr(Ptr::Dpsx(after)))?;
        if let (Some((site, observer)), Some(address)) = (observed.as_mut(), address) {
            observer.store(
                a,
                *site,
                crate::effect_nodes::Store {
                    pc: 0x3FAF4,
                    address,
                    width: 4,
                    value: world.guest_address(Ptr::Dpsx(after))?,
                },
            );
        }
        if after == start {
            return Ok(false);
        }
    }
    Err(ActorError::Range(
        "path walk of fn_0003FA50 does not return to its start".into(),
    ))
}
