//! The script VM (`fn_0003C1BC`) for the opcodes the scenario executes.
//!
//! Per call: clear the yield bit (`[obj+0x9C] &= !2`, `0x0003C1C8..0x0003C1E8`); a non-zero wait
//! counter `[obj+0xAC]` (halfword) is decremented and ends the call; flag `0x10` ends it; otherwise
//! fetch `w = [pc]`, `pc += 4`, `op = w & 0xFFFF`, `arg = (w as i32) >> 16`, dispatch (ops below
//! `0x45` through the table at `0x000707B4` with the argument, the others through `0x0007007C` without)
//! and repeat until `[obj+0x9C] & 0x12` (`0x0003C270..0x0003C27C`).
//!
//! The value stack, locals, VM globals and the script position are ported as [`Value`] slots and
//! `DPSX` offsets. Every opcode below names its handler; an opcode outside the list stops with
//! [`ActorError::Unsupported`] carrying the script position.

use crate::math::fixmul;
use crate::natives;
use crate::props;
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, Site};

/// Instruction limit of one VM call (the scenario's longest call is a few hundred instructions).
pub const MAX_STEPS: usize = 20_000;

/// `[obj+0x9C]` bits the loop tests.
const FLAG_YIELD: u32 = 0x2;
const FLAG_STOP: u32 = 0x10;

/// Receives every fetched instruction (for comparisons with the reference trace).
pub trait Observer {
    /// Called before the instruction executes: actor, script position (`DPSX` offset), word and the
    /// four topmost stack slots (top first).
    fn fetch(&mut self, world: &World, actor: usize, pc: u32, word: u32, top: [Value; 4]);

    /// Called when an initial-execution bridge handler completes. Existing observers may ignore it.
    fn native(
        &mut self,
        _world: &World,
        _actor: usize,
        _native: &crate::initial_execution::InitialNative,
    ) {
    }

    /// Called immediately after an initial-execution or descriptor-native store completes.
    fn store(&mut self, _actor: usize, _script: Site, _store: crate::effect_nodes::Store) {}

    /// Called at a completed sound producer; partial raw validity is retained in its typed payload.
    fn startup_sound(&mut self, _script: Site, _event: crate::startup_native_sound::Event) {}

    /// Called when ADR 0039 proves no broadcast delivery without reading unknown A4.
    fn broadcast_mask_skip(
        &mut self,
        _script: Site,
        _event: crate::startup_event_signal::MaskSkip,
    ) {
    }

    /// Called when ADR 0045 keeps the reader's coordinate before the owner's first C5.
    fn bone_before_c5(&mut self, _event: crate::props::BoneBeforeC5) {}

    /// Called after a caller-phase store, outside any bytecode instruction.
    fn caller_store(
        &mut self,
        _object: crate::actor_bootstrap::ObjectId,
        _store: crate::effect_nodes::Store,
    ) {
    }

    /// Called at a constructor/allocator stage reached during an ordinary script callback.
    fn startup_stage(&mut self, _stage: crate::initial_objects::InitialStageEvent) {}
}

/// An observer that ignores everything.
pub struct Silent;

impl Observer for Silent {
    fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
}

fn pop_int(w: &mut World, a: usize, what: &str) -> Result<i32, ActorError> {
    let v = w.pop(a)?;
    v.int(what)
}

// The reached property-store and compound-OR handlers write SP before reading each popped word. Keep that
// failure prefix observable even when the subsequent typed heap read fails.
fn pop_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    observer: &mut dyn Observer,
    operation: &str,
) -> Result<Value, ActorError> {
    let ac = world.actor(actor)?;
    let sp = ac
        .sp
        .checked_sub(1)
        .ok_or_else(|| ActorError::Range("value stack underflow".into()))?;
    let address = world
        .guest
        .objects
        .get(ac.object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{operation} requires an object compatibility address"),
            site: Some(site),
        })?;
    let value = world
        .guest
        .heap_base
        .wrapping_add(ac.frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc,
            address: address.wrapping_add(4),
            width: 4,
            value,
        },
    );
    world.local(actor, sp as i32)
}

// Source039 wrappers commit the raw wrapping SP store even when the following heap read fails.
pub(crate) fn pop_wrapping_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    observer: &mut dyn Observer,
) -> Result<Value, ActorError> {
    let ac = world.actor(actor)?;
    let sp = ac.sp.wrapping_sub(1);
    let slot = ac.frame.wrapping_add(sp.wrapping_mul(4));
    let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
    let value = world.guest.heap_base.wrapping_add(slot);
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc,
            address,
            width: 4,
            value,
        },
    );
    world.heap.value(slot)
}

pub(crate) fn set_sp_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    sp: u32,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
    let value = world
        .guest
        .heap_base
        .wrapping_add(world.actor(actor)?.frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}

pub(crate) fn set_local_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    slot: u32,
    value: Value,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let address = world.guest_address(world.local_ptr(actor, slot as i32)?)?;
    let bits = world.guest_word(value)?;
    world.set_local(actor, slot as i32, value)?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc,
            address,
            width: 4,
            value: bits,
        },
    );
    Ok(())
}

fn set_script_observed(
    world: &mut World,
    actor: usize,
    site: Site,
    pc: u32,
    cursor: u32,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let address = world.guest_address(Ptr::Field { actor, offset: 0 })?;
    let value = world.guest_address(Ptr::Dpsx(cursor))?;
    world
        .actor_mut(actor)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(cursor)))?;
    observer.store(
        actor,
        site,
        crate::effect_nodes::Store {
            pc,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}

fn binary(
    w: &mut World,
    a: usize,
    what: &str,
    f: impl Fn(i32, i32) -> i32,
) -> Result<(), ActorError> {
    // second = deeper operand, top = last pushed; the result replaces the second.
    let top = pop_int(w, a, what)?;
    let second = pop_int(w, a, what)?;
    w.push(a, Value::Int(f(second, top)))
}

/// Equality on words: integers compare as integers, handles as handles; a continuation integer
/// compared with a handle is classified through the guest map first.
fn words_equal(w: &World, x: Value, y: Value) -> Result<bool, ActorError> {
    Ok(match (x, y) {
        (Value::Int(p), Value::Int(q)) => p == q,
        (Value::Ptr(p), Value::Ptr(q)) => p == q,
        (Value::Int(0), Value::Ptr(_)) | (Value::Ptr(_), Value::Int(0)) => false,
        (Value::Int(i), Value::Ptr(p)) | (Value::Ptr(p), Value::Int(i)) => {
            // 5B5D4 compares raw words. Every port pointer denotes a mapped word,
            // so a raw word outside all mapped regions cannot equal it.
            w.classify(i as u32)?.is_some_and(|q| q == p)
        }
    })
}

fn truthy(v: Value) -> bool {
    !v.is_zero()
}

/// One VM call for `actor` (`fn_0003C1BC`) using the continuation's legacy level fields.
pub fn run(world: &mut World, actor: usize, obs: &mut dyn Observer) -> Result<(), ActorError> {
    run_inner(world, None, actor, obs)
}

/// One ordinary VM call with the same native level owner used by the bootstrap prefix.
///
/// The owner is passed by mutable reference through properties and native handlers; it is neither
/// copied into the continuation fields nor reset between calls.
pub fn run_with_level(
    world: &mut World,
    level: &mut crate::level_state::LevelState,
    actor: usize,
    obs: &mut dyn Observer,
) -> Result<(), ActorError> {
    run_inner(world, Some(level), actor, obs)
}

/// Runs one VM call but returns the listed opcodes to the initial bridge after the fetch and
/// ordinary script-PC advance, before any native handler operands or memory effects.
pub fn run_with_level_and_defer(
    world: &mut World,
    level: &mut crate::level_state::LevelState,
    actor: usize,
    obs: &mut dyn Observer,
    deferred_opcodes: &[u32],
) -> Result<(), ActorError> {
    run_inner_defer(world, Some(level), actor, obs, deferred_opcodes)
}

fn run_inner(
    world: &mut World,
    level: Option<&mut crate::level_state::LevelState>,
    actor: usize,
    obs: &mut dyn Observer,
) -> Result<(), ActorError> {
    run_inner_defer(world, level, actor, obs, &[])
}

fn run_inner_defer(
    world: &mut World,
    mut level: Option<&mut crate::level_state::LevelState>,
    actor: usize,
    obs: &mut dyn Observer,
    deferred_opcodes: &[u32],
) -> Result<(), ActorError> {
    world.check_history_owner(level.as_deref())?;
    {
        let ac = world.actor_mut(actor)?;
        let f = ac.obj.u32(0x9C)?;
        ac.obj.set_u32(0x9C, f & !FLAG_YIELD)?;
        let wait = ac.obj.u16(0xAC)?;
        if wait != 0 {
            ac.obj.set_u16(0xAC, wait - 1)?;
            return Ok(());
        }
        if f & FLAG_STOP != 0 {
            return Ok(());
        }
    }
    for _ in 0..MAX_STEPS {
        let pc = match world.actor(actor)?.obj.value(0)? {
            Value::Ptr(Ptr::Dpsx(o)) => o,
            other => {
                let p = world.as_ptr(other, "script position")?;
                match p {
                    Ptr::Dpsx(o) => o,
                    _ => return Err(ActorError::Kind(format!("script position {p:?}"))),
                }
            }
        };
        let word = world.dpsx_u32(pc)?;
        let site = Site { actor, pc, word };
        {
            let top = [
                world.peek(actor, 0).unwrap_or(Value::ZERO),
                world.peek(actor, 1).unwrap_or(Value::ZERO),
                world.peek(actor, 2).unwrap_or(Value::ZERO),
                world.peek(actor, 3).unwrap_or(Value::ZERO),
            ];
            obs.fetch(world, actor, pc, word, top);
        }
        world
            .actor_mut(actor)?
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(pc + 4)))?;
        let op = word & 0xFFFF;
        if deferred_opcodes.contains(&op) {
            return Err(ActorError::Unsupported {
                what: format!("opcode {op:#x}"),
                site: Some(site),
            });
        }
        exec(world, actor, site, level.as_deref_mut(), obs).map_err(|e| with_site(e, site))?;
        if world.actor(actor)?.obj.u32(0x9C)? & (FLAG_YIELD | FLAG_STOP) != 0 {
            return Ok(());
        }
    }
    let ac = world.actor(actor)?;
    let pc = match ac.obj.value(0)? {
        Value::Ptr(Ptr::Dpsx(o)) => o,
        _ => 0,
    };
    Err(ActorError::StepLimit(Site { actor, pc, word: 0 }))
}

fn with_site(e: ActorError, site: Site) -> ActorError {
    match e {
        ActorError::Unsupported { what, site: None } => ActorError::Unsupported {
            what,
            site: Some(site),
        },
        other => other,
    }
}

fn jump(world: &mut World, actor: usize, pc: u32, arg: i32) -> Result<(), ActorError> {
    // The handlers add `arg * 4` to the already advanced position.
    let target = (pc as i64) + 4 + i64::from(arg) * 4;
    let t =
        u32::try_from(target).map_err(|_| ActorError::Range(format!("jump target {target}")))?;
    world
        .actor_mut(actor)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(t)))
}

fn set_flag9c(world: &mut World, actor: usize, f: impl Fn(u32) -> u32) -> Result<(), ActorError> {
    let ac = world.actor_mut(actor)?;
    let v = ac.obj.u32(0x9C)?;
    ac.obj.set_u32(0x9C, f(v))
}

fn next_word(world: &mut World, actor: usize, pc: u32) -> Result<u32, ActorError> {
    let w = world.dpsx_u32(pc + 4)?;
    world
        .actor_mut(actor)?
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(pc + 8)))?;
    Ok(w)
}

fn store_with_level_at(
    world: &mut World,
    level: Option<&mut crate::level_state::LevelState>,
    actor: usize,
    pointer: Ptr,
    value: Value,
    pc: u32,
    op: u32,
) -> Result<(), ActorError> {
    let actual = matches!(pointer, Ptr::Initial(_))
        && world
            .progress_history
            .as_ref()
            .is_some_and(|history| history.actual_reset_complete());
    if !actual {
        return world.store_with_level(pointer, value, level);
    }
    let Ptr::Initial(address) = pointer else {
        return world.store_with_level(pointer, value, level);
    };
    let native_pc = match op {
        0x47 => 0x43F14,
        0x40 => 0x43FE4,
        0x37 => 0x43410,
        0x38 => 0x43148,
        0x39 => 0x432A8,
        0x3A => 0x431F8,
        0x3C => 0x434C0,
        0x3F => 0x43F9C,
        0xCC => 0x4024C,
        0xBE => 0x401B8,
        0x1C3 => 0x468C0,
        0x1C4 => 0x468F8,
        0x1C5 => 0x46944,
        0x1C7 => 0x469E8,
        0x1C8 => 0x46A20,
        0x1DB => 0x46A58,
        0x1DC => 0x46A90,
        _ => {
            return Err(ActorError::Unsupported {
                what: format!(
                    "typed current store {op:#x} at {pc:#x} has no proven native store PC"
                ),
                site: None,
            });
        }
    };
    let object = world.actor(actor)?.object;
    let binding = world
        .actual_history_binding(actor)?
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("actual actor {object} is absent from constructor bindings"),
            site: None,
        })?;
    let level = level.ok_or_else(|| ActorError::Unsupported {
        what: "actual current store requires the shared level owner".into(),
        site: None,
    })?;
    let memory = level
        .initial_memory_mut()
        .ok_or_else(|| ActorError::Unsupported {
            what: "actual current store requires initial memory".into(),
            site: None,
        })?;
    let value = value.int("initial-global store")? as u32;
    let history = world
        .progress_history
        .as_mut()
        .ok_or_else(|| ActorError::Range("actual history owner missing".into()))?;
    history
        .write_actual_current(
            crate::progress_history::CurrentWrite {
                binding,
                site: crate::progress_history::ActualSite {
                    script_pc: pc,
                    script_word: op,
                    native_pc,
                },
                address,
                width: crate::progress_history::CurrentAccessWidth::Word,
                value,
                writer_condition: true,
            },
            memory,
        )
        .map_err(|error| ActorError::Unsupported {
            what: error.to_string(),
            site: None,
        })
}

fn exec(
    world: &mut World,
    a: usize,
    site: Site,
    level: Option<&mut crate::level_state::LevelState>,
    observer: &mut dyn Observer,
) -> Result<(), ActorError> {
    let pc = site.pc;
    let op = site.word & 0xFFFF;
    let arg = (site.word as i32) >> 16;
    match op {
        //467E4 ->13B74: source SRA12, low-halfword normalization, then CTC2 H and SW.
        0x1C0 => {
            let value = pop_wrapping_observed(world, a, site, 0x467F8, observer)?;
            let value = ((world.guest_word(value)? as i32 >> 12) as u32) & 0xFFFF;
            let projection = value.wrapping_mul(3) >> 1;
            world.engine.static_screen.h = projection as u16;
            world.engine.words.write(0x13B8C, 0x80230, 4, projection)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x13B8C,
                    address: 0x80230,
                    width: 4,
                    value: projection,
                },
            );
            Ok(())
        }
        //441E0 drops one stack slot without reading its contents, including the JR delay store.
        0x1E4 => set_sp_observed(
            world,
            a,
            site,
            0x441F0,
            world.actor(a)?.sp.wrapping_sub(1),
            observer,
        ),
        //3D994 drops two stack slots; it never reads their contents.
        0x97 => set_sp_observed(
            world,
            a,
            site,
            0x3D9A4,
            world.actor(a)?.sp.wrapping_sub(2),
            observer,
        ),
        0x20B => {
            let blue = pop_wrapping_observed(world, a, site, 0x4659C, observer)?;
            let blue = world.guest_word(blue)? >> 12;
            let green = pop_wrapping_observed(world, a, site, 0x465A8, observer)?;
            let green = world.guest_word(green)? >> 12;
            let red = pop_wrapping_observed(world, a, site, 0x465B4, observer)?;
            let red = world.guest_word(red)? >> 12;
            for (offset, pc, value) in [(8, 0x465E0, red), (9, 0x46600, green), (10, 0x46620, blue)]
            {
                let store = world.engine.text_parameters.store(
                    pc,
                    crate::startup_text::PARAMETERS_BASE + offset,
                    1,
                    value.min(255),
                )?;
                observer.store(a, site, store);
            }
            Ok(())
        }
        0x1B5 => natives::options::execute(world, a, site, observer),
        // 0x01 (fn_000409F4): set (arg != 0) or clear bit 0x01000000 of [obj+0x9C].
        0x01 => set_flag9c(world, a, |v| {
            if arg != 0 {
                v | 0x0100_0000
            } else {
                v & 0xFEFF_FFFF
            }
        }),
        // 89 /3E84C: clear pause/contact bits, with the only store in the JR delay slot.
        0x89 => {
            let value = world.actor(a)?.obj.u32(0x9C)? & 0xFBFF_FFBF;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0x9C,
            })?;
            world.actor_mut(a)?.obj.set_u32(0x9C, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3E868,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 03 /43DB4: inline count counts instructions; 45 and E2 each carry another word.
        0x03 => {
            let count = world.dpsx_u32(pc.wrapping_add(4))?;
            let mut cursor = pc.wrapping_add(8);
            set_script_observed(world, a, site, 0x43DC8, cursor, observer)?;
            for _ in 0..count {
                let instruction = world.dpsx_u32(cursor)? & 0xFFFF;
                cursor = cursor.wrapping_add(4);
                set_script_observed(world, a, site, 0x43DF8, cursor, observer)?;
                if matches!(instruction, 0x45 | 0xE2) {
                    cursor = cursor.wrapping_add(4);
                    set_script_observed(world, a, site, 0x43E28, cursor, observer)?;
                }
            }
            let value = world
                .engine
                .words
                .read(0x43E40, 0x7F42C, 4)?
                .wrapping_add(12);
            world.engine.words.write(0x43E50, 0x7F42C, 4, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x43E50,
                    address: 0x7F42C,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x04 (fn_00043C6C): push local[arg].
        0x04 => {
            let v = world.local(a, arg)?;
            world.push(a, v)
        }
        // 0x05 (fn_00043D70): push the inline word at script_pc + arg * 4.
        0x05 => {
            let at = pc
                .wrapping_add(4)
                .wrapping_add((arg as u32).wrapping_mul(4));
            let value = world.dpsx_u32(at)?;
            world.push(a, Value::Int(value as i32))
        }
        // 0x06 (fn_00043BF8): push VM global[arg].
        0x06 => {
            let v = world.global(arg as u32)?;
            world.push(a, v)
        }
        // 0x07 (fn_00042FD8 -> fn_00041C34(self)): push property arg of self.
        0x07 => props::push_property_observed(
            world,
            a,
            props::Subject::Actor(a),
            arg,
            level,
            site,
            observer,
        ),
        // 0x08 (fn_00043C4C): push the address of local[arg].
        0x08 => {
            let p = world.local_ptr(a, arg)?;
            world.push(a, Value::Ptr(p))
        }
        // 18 /43CD8 and19 /43D04: the parent's frame, not the caller's frame.
        0x18 | 0x19 => {
            let link = world.actor(a)?.obj.value(0xD8)?;
            let Ptr::Object(object) = world.as_ptr(link, "parent local")? else {
                return Err(ActorError::Kind("parent local requires an object".into()));
            };
            let parent = world
                .actor_of(object)
                .ok_or_else(|| ActorError::Unsupported {
                    what: format!("parent object {object} is not a ported actor"),
                    site: Some(site),
                })?;
            let value = if op == 0x18 {
                world.local(parent, arg)?
            } else {
                Value::Ptr(world.local_ptr(parent, arg)?)
            };
            world.push(a, value)
        }
        // 0x09 (fn_00043D50): push the address [obj+0] + 4*arg of a script word. The script
        // position is already advanced past this opcode, as in 0x42's store.
        0x09 => {
            let target = i64::from(pc) + 4 + i64::from(arg) * 4;
            let target = u32::try_from(target)
                .map_err(|_| ActorError::Range(format!("0x09 script word address {target}")))?;
            world.push(a, Value::Ptr(Ptr::Dpsx(target)))
        }
        // 0x0A (fn_00043BD4): push the address of VM global[arg].
        0x0A => world.push(a, Value::Ptr(Ptr::Global(arg as u32))),
        // 0x0B (fn_00042FFC -> fn_00041898): push the address of property arg.
        0x0B => {
            let p = props::property_address_observed(world, a, arg, site, observer)?;
            world.push(a, Value::Ptr(p))
        }
        // 0x11 (fn_000442A4): push the position (return address), jump.
        0x11 => {
            let ret = Value::Ptr(Ptr::Dpsx(pc + 4));
            world.push(a, ret)?;
            jump(world, a, pc, arg)
        }
        // 0x12 (fn_00044384): pop; jump if zero; yield.
        0x12 => {
            let v = world.pop(a)?;
            if !truthy(v) {
                jump(world, a, pc, arg)?;
            }
            set_flag9c(world, a, |f| f | FLAG_YIELD)
        }
        // 0x14 (fn_000443C8): pop; jump if zero.
        // 0x13 /44438: complementary yielded branch, with SP committed before operand read.
        0x13 => {
            let v = pop_wrapping_observed(world, a, site, 0x44444, observer)?;
            if truthy(v) {
                jump(world, a, pc, arg)?;
            }
            set_flag9c(world, a, |f| f | FLAG_YIELD)
        }
        0x14 => {
            let v = world.pop(a)?;
            if !truthy(v) {
                jump(world, a, pc, arg)?;
            }
            Ok(())
        }
        // 0x15 (fn_00044400): pop; jump if non-zero.
        0x15 => {
            let v = world.pop(a)?;
            if truthy(v) {
                jump(world, a, pc, arg)?;
            }
            Ok(())
        }
        // 0x16 (fn_00044304): jump.
        0x16 => jump(world, a, pc, arg),
        // 0x17 (fn_000411A8): switch: [pc+4+4*arg] = count, then count cases of (value, target);
        // a value word with opcode 0x44 is its own immediate, otherwise the next word is the value.
        0x17 => {
            let v = world.pop(a)?;
            // 0x000411A8..0x000411D0: count at pc + 8 + 4*arg, the cases follow it.
            let count_at = (pc + 8).wrapping_add((arg as u32).wrapping_mul(4));
            let count = world.dpsx_u32(count_at)?;
            let mut p = count_at + 4;
            for _ in 0..count {
                let vw = world.dpsx_u32(p)?;
                p += 4;
                let case = if vw & 0xFFFF == 0x44 {
                    (vw as i32) >> 16
                } else {
                    let x = world.dpsx_u32(p)? as i32;
                    p += 4;
                    x
                };
                let target = world.dpsx_u32(p)?;
                p += 4;
                if v.int("switch value")? == case {
                    let t = (pc + 4).wrapping_add(target.wrapping_mul(4));
                    return world
                        .actor_mut(a)?
                        .obj
                        .set_value(0, Value::Ptr(Ptr::Dpsx(t)));
                }
            }
            Ok(())
        }
        // 0x1C (fn_00043424): push property arg of the player [0x0007DCA0].
        0x1C => {
            let player = world.player;
            props::push_property_observed(
                world,
                a,
                props::Subject::Object(player),
                arg,
                level,
                site,
                observer,
            )
        }
        // 0x1A/4303C, 0x22/434D4 and 0x24/4320C pass the selected D8/E0/DC link to the common
        // getter41C34. None of the wrappers changes the operand stack before that getter executes.
        0x1A | 0x22 | 0x24 => {
            let (offset, label) = match op {
                0x1A => (0xD8, "object [obj+0xD8]"),
                0x22 => (0xE0, "object [obj+0xE0]"),
                _ => (0xDC, "object [obj+0xDC]"),
            };
            let o = world.actor(a)?.obj.value(offset)?;
            match world.as_ptr(o, label)? {
                Ptr::Object(i) => props::push_property_observed(
                    world,
                    a,
                    props::Subject::Object(i),
                    arg,
                    level,
                    site,
                    observer,
                ),
                other => Err(ActorError::Kind(format!("{label} is {other:?}"))),
            }
        }
        // 1B /43C94, 1D /43450, 25 /43234 and29 /4339C: subject address on caller's stack.
        0x1B | 0x1D | 0x25 | 0x29 => {
            let link = match op {
                0x1B => world.actor(a)?.obj.value(0xD8)?,
                0x1D => Value::Ptr(Ptr::Object(world.player)), // 4345C..43460: [7DCA0].
                0x25 => world.actor(a)?.obj.value(0xDC)?,
                _ => world
                    .engine
                    .object_7dcb0
                    .map_or(Value::ZERO, |object| Value::Ptr(Ptr::Object(object))),
            };
            let target = match world.as_ptr(link, "property address subject")? {
                Ptr::Object(object) => {
                    world
                        .retained_actor_of(object)
                        .ok_or_else(|| ActorError::Unsupported {
                            what: format!(
                                "property address subject object {object} has no native actor"
                            ),
                            site: Some(site),
                        })?
                }
                other => {
                    return Err(ActorError::Kind(format!(
                        "property address subject is {other:?}"
                    )));
                }
            };
            let pointer = props::property_address_observed(world, target, arg, site, observer)?;
            if let Some(source_pc) = match arg {
                26 => Some(0x41944),
                133 => Some(0x41AC0),
                134 => Some(0x41AD4),
                _ => None,
            } {
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc: source_pc,
                        address: 0x7E530,
                        width: 4,
                        value: 1,
                    },
                );
            }
            let sp = world.actor(a)?.sp;
            let destination = world.local_ptr(a, sp as i32)?;
            let address = world.guest_address(destination)?;
            let value = world.guest_address(pointer)?;
            world.store(destination, Value::Ptr(pointer))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: match op {
                        0x1B => 0x43CBC,
                        0x1D => 0x43478,
                        0x25 => 0x4325C,
                        _ => 0x433C4,
                    },
                    address,
                    width: 4,
                    value,
                },
            );
            let next = sp.wrapping_add(1);
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 4,
            })?;
            let value = world.guest_address(world.local_ptr(a, next as i32)?)?;
            world.actor_mut(a)?.set_stack_pointer(next)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: match op {
                        0x1B => 0x43CC4,
                        0x1D => 0x43480,
                        0x25 => 0x43264,
                        _ => 0x433CC,
                    },
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 28 / 43370: getter subject is the actual nullable global7DCB0; caller owns SP.
        0x28 => {
            let object = world
                .engine
                .object_7dcb0
                .ok_or_else(|| ActorError::Unsupported {
                    what: "property subject global 0x0007DCB0 is null at 0x00043378".into(),
                    site: Some(site),
                })?;
            props::push_property_observed(
                world,
                a,
                props::Subject::Object(object),
                arg,
                level,
                site,
                observer,
            )
        }
        // 0x2B (fn_00044318): jump and yield.
        0x2B => {
            jump(world, a, pc, arg)?;
            set_flag9c(world, a, |f| f | FLAG_YIELD)
        }
        // 0x2F (fn_000402F8): set (arg != 0) or clear bit 0x10000 of [obj+0xA0].
        0x2F => {
            let ac = world.actor_mut(a)?;
            let v = ac.obj.u32(0xA0)?;
            ac.obj.set_u32(
                0xA0,
                if arg != 0 {
                    v | 0x1_0000
                } else {
                    v & 0xFFFE_FFFF
                },
            )
        }
        // 0x1E (fn_0004315C): read property arg from the actual camera object.
        0x1E => {
            let camera = world.camera;
            props::push_property_observed(
                world,
                a,
                props::Subject::Object(camera),
                arg,
                level,
                site,
                observer,
            )
        }
        // 0x1F (fn_00043188): push the address of property arg of the camera [0x0007DCAC].
        0x1F => {
            let camera = world.camera;
            let camera_address = world.guest.objects.get(camera).copied().ok_or_else(|| {
                ActorError::Unsupported {
                    what: format!("camera object {camera} has no compatibility address"),
                    site: None,
                }
            })?;
            if camera_address == 0 {
                return Err(ActorError::Unsupported {
                    what: "camera global 0x0007DCAC is null; property target is missing".into(),
                    site: None,
                });
            }
            let camera_actor = world
                .actor_of(camera)
                .ok_or_else(|| ActorError::Unsupported {
                    what: format!("camera object {camera} is not a ported actor"),
                    site: None,
                })?;
            let p = props::property_address_observed(world, camera_actor, arg, site, observer)?;
            if let Some(pair_pc) = match arg {
                26 => Some(0x41944),
                133 => Some(0x41AC0),
                134 => Some(0x41AD4),
                _ => None,
            } {
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc: pair_pc,
                        address: 0x7E530,
                        width: 4,
                        value: 1,
                    },
                );
            }
            let sp = world.actor(a)?.sp;
            let destination = world.local_ptr(a, sp as i32)?;
            let destination_address = world.guest_address(destination)?;
            let pointer_address = world.guest_address(p)?;
            let sp_address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 4,
            })?;
            world.store(destination, Value::Ptr(p))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x431B0,
                    address: destination_address,
                    width: 4,
                    value: pointer_address,
                },
            );
            let next = sp
                .checked_add(1)
                .ok_or_else(|| ActorError::Range("camera property address SP overflow".into()))?;
            let next_address = world.guest_address(world.local_ptr(a, next as i32)?)?;
            world.actor_mut(a)?.set_stack_pointer(next)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x431B8,
                    address: sp_address,
                    width: 4,
                    value: next_address,
                },
            );
            Ok(())
        }
        // 3E/43F44: commit SP, read the D8 object's frame, then read the popped slot.
        // The frame can alias the caller's heap; preserve the value's typed handle.
        0x3E => {
            let ac = world.actor(a)?;
            let sp = ac.sp.wrapping_sub(1);
            let slot = ac.frame.wrapping_add(sp.wrapping_mul(4));
            set_sp_observed(world, a, site, 0x43F50, sp, observer)?;
            let link = world.actor(a)?.obj.value(0xD8)?;
            let Ptr::Object(object) = world.as_ptr(link, "parent local store")? else {
                return Err(ActorError::Kind(
                    "parent local store requires an object".into(),
                ));
            };
            let base = props::object_word(world, object, 8)?;
            let Ptr::Heap(base) = world.as_ptr(base, "parent local frame")? else {
                return Err(ActorError::Kind(
                    "parent local frame requires a heap pointer".into(),
                ));
            };
            let value = world.heap.value(slot)?;
            let pointer = Ptr::Heap(base.wrapping_add((arg as u32).wrapping_mul(4)));
            let address = world.guest_address(pointer)?;
            let bits = world.guest_word(value)?;
            world.store(pointer, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x43F6C,
                    address,
                    width: 4,
                    value: bits,
                },
            );
            Ok(())
        }
        // 3C/43494 and 3F/43F70 capture E0/D8 before the SP store, then call41898.
        0x3C | 0x3F => {
            let (link, pop_pc, store_pc, name) = if op == 0x3C {
                (0xE0, 0x434B0, 0x434C0, "E0 property subject")
            } else {
                (0xD8, 0x43F8C, 0x43F9C, "D8 property subject")
            };
            let subject = world.actor(a)?.obj.value(link)?;
            let value = pop_wrapping_observed(world, a, site, pop_pc, observer)?;
            let Ptr::Object(object) = world.as_ptr(subject, name)? else {
                return Err(ActorError::Kind(format!("{name} is not an object")));
            };
            let target = world
                .retained_actor_of(object)
                .ok_or_else(|| ActorError::Range(format!("{name} has no retained actor")))?;
            let pointer = props::property_address_observed(world, target, arg, site, observer)?;
            let address = world.guest_address(pointer)?;
            let bits = world.guest_word(value)?;
            store_with_level_at(world, level, a, pointer, value, pc, op)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: store_pc,
                    address,
                    width: 4,
                    value: bits,
                },
            );
            Ok(())
        }
        // Capture the selected global or DC link before popping the caller's operand.
        0x37..=0x3B => {
            let (target, global, pop_pc, store_pc, name) = match op {
                0x37 => (Some(world.player), 0x7DCA0u32, 0x43400, 0x43410, "player"),
                0x38 => (Some(world.camera), 0x7DCACu32, 0x43138, 0x43148, "camera"),
                // 43278 captures [7DCB4] before the caller SP store at43298.
                0x39 => (
                    world.engine.object_7dcb4,
                    0x7DCB4,
                    0x43298,
                    0x432A8,
                    "7DCB4",
                ),
                0x3A => {
                    let link = world.actor(a)?.obj.value(0xDC)?;
                    let Ptr::Object(object) = world.as_ptr(link, "linked property store")? else {
                        return Err(ActorError::Kind(
                            "linked property store requires an object".into(),
                        ));
                    };
                    (Some(object), 0, 0x431E8, 0x431F8, "linked")
                }
                _ => (
                    world.engine.object_7dcb0,
                    0x7DCB0u32,
                    0x4334C,
                    0x4335C,
                    "selected",
                ),
            };
            let target_address = target.and_then(|target| world.guest.objects.get(target).copied());
            let v = pop_observed(
                world,
                a,
                site,
                pop_pc,
                observer,
                "selected object property pop",
            )?;
            let target = target.ok_or_else(|| ActorError::Unsupported {
                what: format!("{name} global {global:#010X} is null; property target is missing"),
                site: Some(site),
            })?;
            let target_address = target_address.ok_or_else(|| ActorError::Unsupported {
                what: format!("{name} object {target} has no compatibility address"),
                site: None,
            })?;
            if target_address == 0 {
                return Err(ActorError::Unsupported {
                    what: format!(
                        "{name} global {global:#010X} is null; property target is missing"
                    ),
                    site: None,
                });
            }
            let p = match world.objects.get(target) {
                Some(ObjectEntry::Ported(target_actor)) => {
                    let target_actor = *target_actor;
                    props::property_address_observed(world, target_actor, arg, site, observer)?
                }
                // An unlinked record keeps its pool slot (startup removal only unlinks it), so
                // 41898's pure `subject + offset` cases address its retained words; e.g. the
                // Herbology slug stores property 129 (41A98, +DC) into a retired mandrake.
                Some(ObjectEntry::Static(_)) => {
                    let offset = props::subject_field_offset(arg).ok_or_else(|| {
                        ActorError::Unsupported {
                            what: format!(
                                "{name} object {target} is not a ported actor; property address {arg} needs its live state"
                            ),
                            site: None,
                        }
                    })?;
                    let actor = world.retained_actor_of(target).ok_or_else(|| {
                        ActorError::Unsupported {
                            what: format!(
                                "{name} object {target} is not a ported actor and has no retained record"
                            ),
                            site: None,
                        }
                    })?;
                    Ptr::Field { actor, offset }
                }
                _ => {
                    return Err(ActorError::Unsupported {
                        what: format!("{name} object {target} is not a ported actor"),
                        site: None,
                    });
                }
            };
            if let Some(pair_pc) = match arg {
                26 => Some(0x41944),
                133 => Some(0x41AC0),
                134 => Some(0x41AD4),
                _ => None,
            } {
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc: pair_pc,
                        address: 0x7E530,
                        width: 4,
                        value: 1,
                    },
                );
            }
            let address = world.guest_address(p)?;
            let value = world.guest_word(v)?;
            store_with_level_at(world, level, a, p, v, pc, op)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: store_pc,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x40 (fn_00043FB0): pop into property arg.
        0x40 => {
            let p = props::property_address_observed(world, a, arg, site, observer)?;
            if matches!(arg, 34 | 52 | 61 | 118 | 131 | 134 | 163 | 167 | 170 | 176) {
                // The address helper completes this store before the wrapper pops SP.
                if arg == 134 {
                    observer.store(
                        a,
                        site,
                        crate::effect_nodes::Store {
                            pc: 0x41AD4,
                            address: 0x7E530,
                            width: 4,
                            value: 1,
                        },
                    );
                }
                let v = pop_observed(world, a, site, 0x43FD8, observer, "observed pop")?;
                let address = world.guest_address(p)?;
                let value = world.guest_word(v)?;
                store_with_level_at(world, level, a, p, v, pc, op)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc: 0x43FE4,
                        address,
                        width: 4,
                        value,
                    },
                );
                Ok(())
            } else {
                let v = world.pop(a)?;
                store_with_level_at(world, level, a, p, v, pc, op)
            }
        }
        // 0x41 (fn_00043FF8): pop into local[arg].
        0x41 => {
            let v = world.pop(a)?;
            world.set_local(a, arg, v)
        }
        // 0x42 (fn_0004401C): pop into the script word [obj+0] + 4*arg. The script position is
        // already advanced past this opcode; the value is the word the SP store at 44028 exposed.
        0x42 => {
            let v = world.pop(a)?;
            let target = i64::from(pc) + 4 + i64::from(arg) * 4;
            let target = u32::try_from(target)
                .map_err(|_| ActorError::Range(format!("0x42 script word target {target}")))?;
            world.store(Ptr::Dpsx(target), v)
        }
        // 0x43 (fn_00044040): pop into VM global[arg].
        0x43 => {
            let v = world.pop(a)?;
            world.set_global(arg as u32, v)
        }
        // 0x44 (fn_00043B4C): push the immediate.
        0x44 => world.push(a, Value::Int(arg)),
        // 0x45 (fn_00043B28): push the next word. A word the guest relocated with 0xB1 is never
        // seen here: the resource still holds 0xB1 at those positions (see 0xB1).
        0x45 => {
            let v = next_word(world, a, pc)?;
            world.push(a, Value::Int(v as i32))
        }
        // 0x47 / 0x48 (fn_00043EEC / fn_00043F18): *pop += 0x1000 / -= 0x1000.
        0x47 | 0x48 => {
            let p = world.pop(a)?;
            let p = world.as_ptr(p, "increment target")?;
            let v = world
                .load_with_level(p, level.as_deref())?
                .int("increment")?;
            let d = if op == 0x47 { 0x1000 } else { -0x1000 };
            store_with_level_at(world, level, a, p, Value::Int(v.wrapping_add(d)), pc, op)
        }
        // 0x49 add, 0x4A sub (fn_0005B564 / fn_0005B58C).
        0x49 => binary(world, a, "add", |x, y| x.wrapping_add(y)),
        0x4A => binary(world, a, "sub", |x, y| x.wrapping_sub(y)),
        // 0x4B (fn_0005B624): fixed multiply.
        0x4B => binary(world, a, "fixmul", fixmul),
        // 0x4C (fn_00043540): ((second << 8) / top) << 4; division by zero is the guest's `break 7`.
        0x4C => {
            let top = pop_int(world, a, "fixdiv")?;
            let second = pop_int(world, a, "fixdiv")?;
            let q = (second.wrapping_shl(8))
                .checked_div(top)
                .ok_or_else(|| ActorError::Range("fixed division by zero or overflow".into()))?;
            world.push(a, Value::Int(q.wrapping_shl(4)))
        }
        // 0x4E eq (fn_0005B5D4), 0xBA ne (fn_0005B5FC): 1/0, on words.
        0x4E | 0xBA => {
            let top = world.peek(a, 0)?;
            let second = world.peek(a, 1)?;
            let eq = words_equal(world, second, top)?;
            world.pop(a)?;
            world.pop(a)?;
            let r = if op == 0x4E { eq } else { !eq };
            world.push(a, Value::Int(i32::from(r)))
        }
        // 0x4F second < top, 0x53 second > top, 0xBB second >= top, 0xBC second <= top.
        0x4F => binary(world, a, "lt", |x, y| i32::from(x < y)),
        0x53 => binary(world, a, "gt", |x, y| i32::from(x > y)),
        0xBB => binary(world, a, "ge", |x, y| i32::from(x >= y)),
        0xBC => binary(world, a, "le", |x, y| i32::from(x <= y)),
        // 0x50 / 0x51 (fn_00040B70 / fn_00040BA4): second << (top >> 12) / second >> (top >> 12).
        0x50 => binary(world, a, "shl", |x, y| {
            x.wrapping_shl(((y as u32) >> 12) & 31)
        }),
        0x51 => binary(world, a, "sar", |x, y| {
            x.wrapping_shr(((y as u32) >> 12) & 31)
        }),
        //3CDD4/3CE1C: secondary flash selection and its four fixed-point parameters.
        0x150 => {
            let cursor = world.actor(a)?.obj.value(0)?.ptr("flash inline cursor")?;
            let Ptr::Dpsx(cursor) = cursor else {
                return Err(ActorError::Kind("flash cursor outside DPSX".into()));
            };
            let inline = world.dpsx_u32(cursor)?;
            let next = cursor.wrapping_add(4);
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0,
            })?;
            let bits = world.guest_address(Ptr::Dpsx(next))?;
            world
                .actor_mut(a)?
                .obj
                .set_value(0, Value::Ptr(Ptr::Dpsx(next)))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3CDF0,
                    address,
                    width: 4,
                    value: bits,
                },
            );
            let stores: &[(u32, u32, u32)] = if inline != 0 {
                &[
                    (0x2B794, 0x7DB5C, 1),
                    (0x2B798, 0x7D160, 0),
                    (0x2B79C, 0x7D15C, 0),
                    (0x2B7A0, 0x7D158, 0),
                    (0x2B7A4, 0x7D164, 0),
                ]
            } else {
                &[(0x2B7B4, 0x7DB5C, 0)]
            };
            for &(pc, address, value) in stores {
                world.engine.words.write(pc, address, 4, value)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc,
                        address,
                        width: 4,
                        value,
                    },
                );
            }
            Ok(())
        }
        0x151 => {
            let mut popped = [0u32; 4];
            for (slot, pc) in popped.iter_mut().zip([0x3CE30, 0x3CE3C, 0x3CE48, 0x3CE54]) {
                let value = pop_wrapping_observed(world, a, site, pc, observer)?;
                *slot = world.guest_word(value)? >> 12;
            }
            let [alpha, blue, green, red] = popped;
            for (pc, address, value) in [
                (0x2B7D0, 0x7D164, alpha),
                (0x2B7D4, 0x7D158, red),
                (0x2B7D8, 0x7D15C, green),
                (0x2B7DC, 0x7D160, blue),
            ] {
                world.engine.words.write(pc, address, 4, value)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc,
                        address,
                        width: 4,
                        value,
                    },
                );
            }
            Ok(())
        }
        // 0x1D1 (fn_00046DC8): clear the secondary block's first word and [obj+0x9C] bit 0x4000.
        0x1D1 => {
            let sec = crate::initial_secondary::ensure(world, a, site, observer)?;
            world.heap.set_u32(sec, 0)?;
            let ac = world.actor_mut(a)?;
            let f = ac.obj.u32(0x9C)?;
            ac.obj.set_u32(0x9C, f & !0x4000)
        }
        // 0x1D5 (fn_00046FF4): start the secondary animation with the popped record.
        0x1D5 => {
            let v = world.pop(a)?;
            if v.is_zero() {
                return Ok(());
            }
            let sec = crate::initial_secondary::ensure(world, a, site, observer)?;
            let rec = natives::dpsx_record(world, v)?;
            world
                .heap
                .set_value(sec + 0x10, Value::Ptr(Ptr::Dpsx(rec)))?;
            world.heap.set_u32(sec + 0x14, 0)?;
            world.heap.set_u16(sec + 0x1A, 0)?;
            world.heap.set_u16(sec + 0x18, 0x1000)?;
            let ac = world.actor_mut(a)?;
            let f = ac.obj.u32(0x9C)?;
            ac.obj.set_u32(0x9C, f | 0x1_0000)?;
            if world.dpsx_u32(rec + 0x10)? != 0 {
                return crate::unsupported("secondary animation callback fn_000235F8 (0x00047084)");
            }
            Ok(())
        }
        // 0x1D6 (fn_000470A4): step the secondary frame forward (wrapping) to (top >> 12).
        0x1D6 => {
            let target = (world.pop(a)?.int("frame")? as u32) >> 12;
            let sec = crate::initial_secondary::ensure(world, a, site, observer)?;
            let rv = world.heap.value(sec + 0x10)?;
            if rv.is_zero() {
                return Ok(());
            }
            let rec = natives::dpsx_record(world, rv)?;
            let frames = world.dpsx_u32(rec + 8)?;
            let last = frames.wrapping_sub(1);
            let target = if (last as i32) < (target as i32) {
                last
            } else {
                target
            };
            let mut guard = 0u32;
            while world.heap.u32(sec + 0x14)? != target {
                let mut f = world.heap.u32(sec + 0x14)?.wrapping_add(1);
                if f == frames {
                    f = 0;
                }
                world.heap.set_u32(sec + 0x14, f)?;
                if world.dpsx_u32(rec + 0x10)? != 0 {
                    return crate::unsupported(
                        "secondary animation callback fn_000235F8 (0x0004717C)",
                    );
                }
                guard += 1;
                if guard > frames.max(1) {
                    return Err(ActorError::Range("op 0x1D6 frame loop".into()));
                }
            }
            Ok(())
        }
        // 0x1D8 (fn_000471C8): stop the secondary animation.
        0x1D8 => {
            let sec = crate::initial_secondary::ensure(world, a, site, observer)?;
            world.heap.set_u32(sec + 0x10, 0)?;
            let ac = world.actor_mut(a)?;
            let f = ac.obj.u32(0x9C)?;
            ac.obj.set_u32(0x9C, f & 0xFFFE_FFFF)
        }
        // 0x1ED (fn_000472F0): move the running animation into the secondary block (weight 0x1000) and
        // start the popped record as the primary one.
        0x1ED => {
            let v = world.pop(a)?;
            if v.is_zero() {
                return Ok(());
            }
            let sec = crate::initial_secondary::ensure(world, a, site, observer)?;
            let rec = natives::dpsx_record(world, v)?;
            let ac = world.actor(a)?;
            let (cur, frame, speed, frac) = (
                ac.obj.value(0x138)?,
                ac.obj.u32(0x13C)?,
                ac.obj.u16(0x140)?,
                ac.obj.u16(0x142)?,
            );
            world.heap.set_value(sec + 0x10, cur)?;
            world.heap.set_u32(sec + 0x14, frame)?;
            world.heap.set_u16(sec + 0x18, speed)?;
            world.heap.set_u16(sec + 0x1A, frac)?;
            world.heap.set_u32(sec + 0x1C, 0x1000)?;
            let ac = world.actor_mut(a)?;
            ac.obj.set_value(0x138, Value::Ptr(Ptr::Dpsx(rec)))?;
            ac.obj.set_u32(0x13C, 0)?;
            ac.obj.set_u16(0x142, 0)?;
            ac.obj.set_u16(0x140, 0x1000)?;
            let f = ac.obj.u32(0x9C)?;
            ac.obj.set_u32(0x9C, f | 0x3_0008)?;
            if world.dpsx_u32(rec + 0x10)? != 0 {
                return crate::unsupported("animation callback fn_000235F8 (0x000473B0)");
            }
            Ok(())
        }
        0x1F2 => crate::initial_secondary::mark_repeat(world, a, site, observer),
        // 0x72 (fn_0003EE3C): [obj+0x1C] = [obj+0x14].
        0x72 => {
            let v = world.actor(a)?.obj.value(0x14)?;
            world.actor_mut(a)?.obj.set_value(0x1C, v)
        }
        //3F97C: the alternate creation-record list becomes the current cursor.
        0x73 => {
            let value = world.actor(a)?.obj.value(0x18)?;
            let bits = world.guest_word(value)?;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0x1C,
            })?;
            world.actor_mut(a)?.obj.set_value(0x1C, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3F984,
                    address,
                    width: 4,
                    value: bits,
                },
            );
            Ok(())
        }
        //78 /3FF54: choose the nearest first-path point using unsigned 3D squares.
        0x78 => {
            let mut cursor = world.actor(a)?.obj.value(0x14)?;
            let mut best = u32::MAX;
            let mut visited = std::collections::BTreeSet::new();
            while !cursor.is_zero() {
                let Ptr::Dpsx(offset) = world.as_ptr(cursor, "nearest path")? else {
                    return crate::unsupported("78 path has no DPSX owner");
                };
                if !visited.insert(offset) {
                    return crate::unsupported("78 cyclic first path");
                }
                let point = [
                    world.dpsx_u32(offset + 0x10)? as i32,
                    world.dpsx_u32(offset + 0x14)? as i32,
                    world.dpsx_u32(offset + 0x18)? as i32,
                ];
                let obj = &world.actor(a)?.obj;
                let position = [obj.i32(0x34)?, obj.i32(0x38)?, obj.i32(0x3C)?];
                let distance = natives::distance_squared_4ae7c(point, position) as u32;
                if distance < best {
                    best = distance;
                    world.actor_mut(a)?.obj.set_value(0x1C, cursor)?;
                    observer.store(
                        a,
                        site,
                        crate::effect_nodes::Store {
                            pc: 0x3FF9C,
                            address: world.guest_address(Ptr::Field {
                                actor: a,
                                offset: 0x1C,
                            })?,
                            width: 4,
                            value: world.guest_word(cursor)?,
                        },
                    );
                }
                cursor = world.load(Ptr::Dpsx(offset))?;
            }
            Ok(())
        }
        // 6C /3EEC0: explicit point, then the same pitch-turn arithmetic as 7A.
        0x6C => {
            let step = pop_wrapping_observed(world, a, site, 0x3EEE0, observer)?;
            let step = world.guest_word(step)? as i32;
            let z = pop_wrapping_observed(world, a, site, 0x3EEEC, observer)?;
            let z = world.guest_word(z)? as i32;
            let y = pop_wrapping_observed(world, a, site, 0x3EF08, observer)?;
            let y = world.guest_word(y)? as i32;
            let x = pop_wrapping_observed(world, a, site, 0x3EF24, observer)?;
            let x = world.guest_word(x)? as i32;
            let obj = &world.actor(a)?.obj;
            let position = [obj.i32(0x34)?, obj.i32(0x38)?, obj.i32(0x3C)?];
            let target =
                0x1000000i32.wrapping_sub(natives::pitch_4affc(world, [x, y, z], position)?);
            let value = natives::turn_toward(obj.i32(0x24)?, target, step) as u32;
            world.actor_mut(a)?.obj.set_u32(0x24, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3EFB0,
                    address: world.guest_address(Ptr::Field {
                        actor: a,
                        offset: 0x24,
                    })?,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        0xBE => {
            if world.engine.word(0x7DBB8)? == 2 {
                let pointer = Ptr::Initial(0x84A7C);
                let value = world
                    .load_with_level(pointer, level.as_deref())?
                    .int("401A4 current word")? as u32;
                if value != 0 {
                    store_with_level_at(
                        world,
                        level,
                        a,
                        pointer,
                        Value::Int(value.wrapping_sub(0x1000) as i32),
                        pc,
                        op,
                    )?;
                } else {
                    world.engine.words.write(0x401C4, 0x7E160, 4, 1)?;
                    observer.store(
                        a,
                        site,
                        crate::effect_nodes::Store {
                            pc: 0x401C4,
                            address: 0x7E160,
                            width: 4,
                            value: 1,
                        },
                    );
                }
            }
            Ok(())
        }
        0xCC => {
            let pointer = Ptr::Initial(0x84A7C);
            let value = world
                .load_with_level(pointer, level.as_deref())?
                .int("40238 current word")? as u32;
            if value <= 0x7FFF {
                store_with_level_at(
                    world,
                    level,
                    a,
                    pointer,
                    Value::Int(value.wrapping_add(0x1000) as i32),
                    pc,
                    op,
                )?;
            }
            Ok(())
        }
        //7A /3F3A8: turn pitch toward the current path point, retaining the source unsigned limit.
        0x7A => {
            let path = world.actor(a)?.obj.value(0x1C)?;
            let step = pop_wrapping_observed(world, a, site, 0x3F3CC, observer)?;
            let step = world.guest_word(step)? as i32;
            let Ptr::Dpsx(offset) = world.as_ptr(path, "path pitch record")? else {
                return crate::unsupported("7A path has no DPSX owner");
            };
            let point = [
                world.dpsx_u32(offset + 0x10)? as i32,
                world.dpsx_u32(offset + 0x14)? as i32,
                world.dpsx_u32(offset + 0x18)? as i32,
            ];
            let obj = &world.actor(a)?.obj;
            let position = [obj.i32(0x34)?, obj.i32(0x38)?, obj.i32(0x3C)?];
            let target = 0x1000000i32.wrapping_sub(natives::pitch_4affc(world, point, position)?);
            let pitch = world.actor(a)?.obj.i32(0x24)?;
            let value = natives::turn_toward(pitch, target, step) as u32;
            world.actor_mut(a)?.obj.set_u32(0x24, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3F454,
                    address: world.guest_address(Ptr::Field {
                        actor: a,
                        offset: 0x24,
                    })?,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x74 (fn_0003F988): [obj+0x1C] = [[obj+0x1C]]; when zero, [obj+0x14].
        // 0x75 (fn_00040134): [obj+0x1C] = [[obj+0x1C] + 4]; when zero, [obj+0x18].
        0x74 | 0x75 => {
            let (link, first) = if op == 0x74 { (0, 0x14) } else { (4, 0x18) };
            let cur = world.actor(a)?.obj.value(0x1C)?;
            let p = world.as_ptr(cur, "record cursor [obj+0x1C]")?;
            let Ptr::Dpsx(rec) = p else {
                return Err(ActorError::Kind(format!("record cursor {p:?}")));
            };
            let next = world.load(Ptr::Dpsx(rec + link))?;
            let next = match next {
                Value::Int(0) => world.actor(a)?.obj.value(first)?,
                Value::Ptr(p) => Value::Ptr(p),
                Value::Int(x) => {
                    return Err(ActorError::Kind(format!(
                        "record link {x:#x} is not a relocated pointer"
                    )));
                }
            };
            world.actor_mut(a)?.obj.set_value(0x1C, next)
        }
        // 0x10E (444A4): select the extra track piece at this object's cell.
        0x10E => crate::trackpiece::replace(world, a, site, observer),
        // 0x10F (44628): restore the original piece and exchange the same colors.
        0x10F => crate::trackpiece::restore(world, a, site, observer),
        // 0x7D (fn_000412B4): pop an animation record into [obj+0x138] and restart it.
        0x7D => natives::set_animation(world, a),
        // E9 /3D8D0: load four parent lanes before each four-store group.
        0xE9 => natives::copy_parent_transform_observed(world, a, site, observer),
        // E6 /3D410: signed magnitude limit, including wrapping negation of MIN.
        0xE6 => {
            let b =
                pop_wrapping_observed(world, a, site, 0x3D41C, observer)?.int("magnitude limit")?;
            let x =
                pop_wrapping_observed(world, a, site, 0x3D428, observer)?.int("limited value")?;
            let magnitude = if x < 0 { x.wrapping_neg() } else { x };
            let limited = magnitude.min(b);
            let result = if x < 0 {
                limited.wrapping_neg()
            } else {
                limited
            };
            let sp = world.actor(a)?.sp;
            let pointer = world.local_ptr(a, sp as i32)?;
            let address = world.guest_address(pointer)?;
            world.store(pointer, Value::Int(result))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3D45C,
                    address,
                    width: 4,
                    value: result as u32,
                },
            );
            let next = sp.wrapping_add(1);
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 4,
            })?;
            let value = world.guest_address(world.local_ptr(a, next as i32)?)?;
            world.actor_mut(a)?.set_stack_pointer(next)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3D464,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x7E (fn_000403F0): clear bit 8 of [obj+0x9C].
        0x7E => set_flag9c(world, a, |v| v & !0x8),
        // 0xA4 / 0xA5 (fn_00040D8C / fn_00040DC4): [obj+0x9C] |= next word / &= !next word.
        0xA4 | 0xA5 => {
            let m = next_word(world, a, pc)?;
            set_flag9c(world, a, |v| if op == 0xA4 { v | m } else { v & !m })
        }
        // 0xA7, 0x121: sound requests (see natives::sound_*).
        0xA7 => natives::sound_start(world, a),
        0x121 => natives::sound_status(world, a),
        // 0x1A4 (fn_000553D0): a graphics record (see effects::op_1a4).
        0x1A4 => crate::effects::op_1a4(world, a),
        // 0x1A3 (fn_0005539C) / 0x1A7 (fn_0005558C): a graphics record at the actor's position from a
        // descriptor node / the template (task 019, effects::op_1a3 / op_1a7).
        0x1A3 => crate::effects::op_1a3(world, a),
        0x1A7 => crate::effects::op_1a7(world, a),
        // 555D0: each SP store precedes its operand load. Defaults538E8 follow all three.
        0x1A8 => {
            let z = pop_wrapping_observed(world, a, site, 0x555F0, observer)?;
            let y = pop_wrapping_observed(world, a, site, 0x5560C, observer)?;
            let x = pop_wrapping_observed(world, a, site, 0x5562C, observer)?;
            crate::effects::op_1a8_observed(world, a, [x, y, z], site, observer)
        }
        // 0x18D, 0x18F, 0x191, 0x192, 0x196, 0x199, 0x1A0: descriptor ops (task 019,
        // effects::descriptor_op). The two initial-callback setters also report each actual store.
        0x196 | 0x1A0 => crate::effects::descriptor_op_observed(world, a, op, site, observer),
        0x18D | 0x18F | 0x191 | 0x192 | 0x199 => crate::effects::descriptor_op(world, a, op),
        // 0xAC / 0xAD (fn_0003EB88 / fn_0003EBC0): sin/cos table at (v >> 12).
        0xAC => {
            let v = pop_int(world, a, "sin")?;
            let r = world.tables.sin((v >> 12) & 0xFFF);
            // fn_0003EB88 indexes with (v >> 11) & 0x1FFE, i.e. the same entry.
            world.push(a, Value::Int(r))
        }
        0xAD => {
            let v = pop_int(world, a, "cos")?;
            let r = world.tables.cos(v >> 12);
            world.push(a, Value::Int(r))
        }
        // 0xAB (fn_0005B67C): the top word's fraction cleared (`& 0xFFFFF000`).
        0xAB => {
            let v = pop_int(world, a, "integer part")?;
            world.push(a, Value::Int(v & !0xFFF))
        }
        // 0xAE (fn_0005B660): logical not.
        0xAE => {
            let v = world.pop(a)?;
            world.push(a, Value::Int(i32::from(!truthy(v))))
        }
        // 0xB1 (fn_00043B88): relocate the next word by the DPSX buffer base and push it (the guest
        // rewrites the instruction to 0x45 and the word to the absolute address).
        0xB1 => {
            let v = next_word(world, a, pc)?;
            world.push(a, Value::Ptr(Ptr::Dpsx(v)))
        }
        // 0xB2 (fn_00043D98): pop the script position (return).
        0xB2 => {
            let v = world.pop(a)?;
            let p = world.as_ptr(v, "return address")?;
            match p {
                Ptr::Dpsx(_) => world.actor_mut(a)?.obj.set_value(0, Value::Ptr(p)),
                other => Err(ActorError::Kind(format!("return address {other:?}"))),
            }
        }
        // 0xB3 (fn_00043B14): [obj+0x9C] |= 6.
        0xB3 => set_flag9c(world, a, |v| v | 6),
        // 0xB5 (fn_0005B6C4): logical and (top != 0 && second != 0).
        0xB5 => {
            let top = world.pop(a)?;
            let second = world.pop(a)?;
            world.push(a, Value::Int(i32::from(truthy(top) && truthy(second))))
        }
        // 0xB6 bitwise or, 0xB7 bitwise and (fn_0005B69C / fn_0005B6F4).
        0xB6 | 0xB7 => {
            let sp = world.actor(a)?.sp;
            let top = world.local(a, sp.wrapping_sub(1) as i32)?;
            let second = world.local(a, sp.wrapping_sub(2) as i32)?;
            if matches!((second, top), (Value::Int(_), Value::Int(_))) {
                return binary(
                    world,
                    a,
                    "bitwise",
                    |x, y| if op == 0xB6 { x | y } else { x & y },
                );
            }
            // Camera script8A890 merges nullable global10 with masked global9 at8ADE0.
            // Preserve an existing handle only for the zero identity; later masks use guest bits.
            let value = match (op, second, top) {
                (0xB6, Value::Int(0), x) | (0xB6, x, Value::Int(0)) => x,
                _ => {
                    let x = world.guest_word(second)?;
                    let y = world.guest_word(top)?;
                    Value::Int(if op == 0xB6 { x | y } else { x & y } as i32)
                }
            };
            let pc = if op == 0xB6 { 0x5B6B4 } else { 0x5B70C };
            set_local_observed(world, a, site, pc, sp.wrapping_sub(2), value, observer)?;
            set_sp_observed(world, a, site, pc + 12, sp.wrapping_sub(1), observer)
        }
        // 0xD4 (fn_00041794): abs.
        0xD4 => {
            let v = pop_int(world, a, "abs")?;
            world.push(a, Value::Int(v.wrapping_abs()))
        }
        // 0xD8 /5B71C: signed fixed-point sign, replacing the top without popping it.
        // The zero branch has a separate store and JR delay-slot SP write.
        0xD8 => {
            let sp = world.actor(a)?.sp;
            let slot = sp.wrapping_sub(1);
            let value = world.local(a, slot as i32)?.int("sign")?;
            let result = value.signum() * 0x1000;
            let (store_pc, sp_pc) = if value == 0 {
                (0x5B750, 0x5B758)
            } else {
                (0x5B73C, 0x5B744)
            };
            set_local_observed(world, a, site, store_pc, slot, Value::Int(result), observer)?;
            set_sp_observed(world, a, site, sp_pc, sp, observer)
        }
        // 0xD6 min, 0xD7 max (fn_0003D3C8 / fn_0003D380).
        0xD6 => binary(world, a, "min", |x, y| if y < x { y } else { x }),
        0xD7 => binary(world, a, "max", |x, y| if x < y { y } else { x }),
        // 0xDF/0xE0 (3EE24/3EE30): save/restore the raw record cursor.
        // Each SW is in the JR delay slot; no stack operand is consumed.
        0xDF | 0xE0 => {
            let (source, destination, store_pc) = if op == 0xDF {
                (0x1C, 0x148, 0x3EE2C)
            } else {
                (0x148, 0x1C, 0x3EE38)
            };
            let value = world.actor(a)?.obj.value(source)?;
            let bits = world.guest_word(value)?;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: destination,
            })?;
            world
                .actor_mut(a)?
                .obj
                .set_value(u32::from(destination), value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: store_pc,
                    address,
                    width: 4,
                    value: bits,
                },
            );
            Ok(())
        }
        //81 /40DEC: select the raw motion mode and request pair rebuilding on the default path.
        0x81 => {
            let mode = pop_wrapping_observed(world, a, site, 0x40DFC, observer)?;
            let mode = world.guest_word(mode)?;
            let flags = world.actor(a)?.obj.u32(0xA0)? & !0x42C;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0xA0,
            })?;
            world.actor_mut(a)?.obj.set_u32(0xA0, flags)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x40E14,
                    address,
                    width: 4,
                    value: flags,
                },
            );
            let (pc, value) = match mode {
                1 => (0x40E54, flags | 8),
                2 => (0x40E60, flags | 0x400),
                3 => (0x40E6C, flags | 0x20),
                4 => return Ok(()),
                _ => {
                    world.engine.pair_request = 1;
                    observer.store(
                        a,
                        site,
                        crate::effect_nodes::Store {
                            pc: 0x40E7C,
                            address: 0x7E530,
                            width: 4,
                            value: 1,
                        },
                    );
                    (0x40E84, world.actor(a)?.obj.u32(0xA0)? | 4)
                }
            };
            world.actor_mut(a)?.obj.set_u32(0xA0, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // C4 /3E9D8: update or append a byte-keyed halfword in the constructor's extra frame.
        0xC4 => {
            let table = world.actor(a)?.obj.value(0x118)?;
            let value = pop_wrapping_observed(world, a, site, 0x3E9E8, observer)?;
            let value = world.guest_word(value)? as u16;
            let key = pop_wrapping_observed(world, a, site, 0x3E9F4, observer)?;
            let key = world.guest_word(key)? >> 12;
            let count = world.actor(a)?.obj.u16(0x116)?;
            let Ptr::Heap(base) = world.as_ptr(table, "C4 extra frame")? else {
                return crate::unsupported("C4 extra frame has no established heap owner");
            };
            let mut index = 0u32;
            while index < u32::from(count) {
                let offset = base.wrapping_add(index.wrapping_mul(4));
                if u32::from(world.heap.u8(offset)?) == key {
                    world.store_heap_half(offset + 2, value)?;
                    observer.store(
                        a,
                        site,
                        crate::effect_nodes::Store {
                            pc: 0x3EA20,
                            address: world.guest_address(Ptr::Heap(offset + 2))?,
                            width: 2,
                            value: u32::from(value),
                        },
                    );
                    return Ok(());
                }
                index = index.wrapping_add(1);
            }
            let offset = base.wrapping_add(index.wrapping_mul(4));
            world.heap.set_u8(offset, key as u8)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3EA38,
                    address: world.guest_address(Ptr::Heap(offset))?,
                    width: 1,
                    value: key & 255,
                },
            );
            world.store_heap_half(offset + 2, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3EA3C,
                    address: world.guest_address(Ptr::Heap(offset + 2))?,
                    width: 2,
                    value: u32::from(value),
                },
            );
            let count = world.actor(a)?.obj.u16(0x116)?.wrapping_add(1);
            world.actor_mut(a)?.obj.set_u16(0x116, count)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3EA50,
                    address: world.guest_address(Ptr::Field {
                        actor: a,
                        offset: 0x116,
                    })?,
                    width: 2,
                    value: u32::from(count),
                },
            );
            Ok(())
        }
        // 136 /3EA54: remove the matching collision segment, preserving whole records.
        0x136 => {
            let value = pop_wrapping_observed(world, a, site, 0x3EA60, observer)?;
            let count = u32::from(world.actor(a)?.obj.u16(0x116)?);
            let key = world.guest_word(value)? >> 12;
            let mut index = 0u32;
            if count != 0 {
                let table = world.actor(a)?.obj.value(0x118)?;
                let Ptr::Heap(base) = world.as_ptr(table, "136 extra frame")? else {
                    return crate::unsupported("136 extra frame has no established heap owner");
                };
                while index < count {
                    if u32::from(world.heap.u8(base.wrapping_add(index.wrapping_mul(4)))?)
                        == key & 0xFFFF
                    {
                        break;
                    }
                    index = index.wrapping_add(1);
                }
            }
            if index == u32::from(world.actor(a)?.obj.u16(0x116)?) {
                return Ok(());
            }
            while (index as i32) < i32::from(world.actor(a)?.obj.u16(0x116)?) - 1 {
                let table = world.actor(a)?.obj.value(0x118)?;
                let Ptr::Heap(base) = world.as_ptr(table, "136 extra frame")? else {
                    return crate::unsupported("136 extra frame has no established heap owner");
                };
                let offset = base.wrapping_add(index.wrapping_mul(4));
                let address = world.guest_address(Ptr::Heap(offset))?;
                if !address.is_multiple_of(4) {
                    return Err(ActorError::Range(format!(
                        "136 unaligned segment copy at3EAD4: {address:#x}"
                    )));
                }
                // LWL/LWR reads all four lanes, including the byte C4 never writes. An
                // unestablished lane remains a typed read error, never an invented padding byte.
                let next = world.heap.value(offset.wrapping_add(4))?;
                let value = world.guest_word(next)?;
                world.heap.set_value(offset, next)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc: 0x3EAD4,
                        address,
                        width: 4,
                        value,
                    },
                );
                index = index.wrapping_add(1);
            }
            let count = world.actor(a)?.obj.u16(0x116)?.wrapping_sub(1);
            world.actor_mut(a)?.obj.set_u16(0x116, count)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3EB00,
                    address: world.guest_address(Ptr::Field {
                        actor: a,
                        offset: 0x116,
                    })?,
                    width: 2,
                    value: u32::from(count),
                },
            );
            Ok(())
        }
        // 0xF5 (fn_0003D594): copy the player's words +0x24..+0x40 into self.
        0xF5 => {
            let player = world.player;
            for off in (0x24..=0x40).step_by(4) {
                let v = props::object_word(world, player, off)?;
                world.actor_mut(a)?.obj.set_value(off, v)?;
            }
            Ok(())
        }
        // FE/3C7D0: the dispatch target is just JR RA / NOP; no operand or object access.
        0xFE => Ok(()),
        // 8B/40D78: stop and yield this script, retaining every other flag bit.
        0x8B => {
            let value = world.actor(a)?.obj.u32(0x9C)? | 0x12;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0x9C,
            })?;
            world.actor_mut(a)?.obj.set_u32(0x9C, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x40D88,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 166/4513C: pop first, then select a frame of the existing DPSX animation.
        0x166 => {
            let v = pop_wrapping_observed(world, a, site, 0x45148, observer)?;
            let animation = world.actor(a)?.obj.value(0x138)?;
            if animation.is_zero() {
                return Ok(());
            }
            let Ptr::Dpsx(record) = world.as_ptr(animation, "45150 animation")? else {
                return Err(ActorError::Kind(
                    "45150 animation is not a DPSX record".into(),
                ));
            };
            let count_at = record.checked_add(8).ok_or_else(|| {
                ActorError::Range("4516C animation frame-count offset overflow".into())
            })?;
            let frame = world.guest_word(v)? >> 12;
            let frame = if frame < world.dpsx_u32(count_at)? {
                frame
            } else {
                0
            };
            let flags = world.actor(a)?.obj.u32(0x9C)?;
            for (pc, offset, width, value) in [
                (0x45188, 0x13C, 4, frame),
                (0x4518C, 0x140, 2, 0),
                (0x45194, 0x9C, 4, flags | 8),
            ] {
                let address = world.guest_address(Ptr::Field { actor: a, offset })?;
                if width == 2 {
                    world
                        .actor_mut(a)?
                        .obj
                        .set_u16(u32::from(offset), value as u16)?;
                } else {
                    world.actor_mut(a)?.obj.set_u32(u32::from(offset), value)?;
                }
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc,
                        address,
                        width,
                        value,
                    },
                );
            }
            Ok(())
        }
        // 0xFF (fn_0003CC64): pop the animation speed halfword into [obj+0x140].
        0xFF => {
            let v = pop_int(world, a, "animation speed")?;
            world.actor_mut(a)?.obj.set_u16(0x140, v as u16)
        }
        // 0x117 (fn_00040BD8): bitwise not.
        0x117 => {
            let v = pop_int(world, a, "not")?;
            world.push(a, Value::Int(!v))
        }
        // 0x118 / 0x119 (fn_0003CECC / fn_0003CEEC): [0x0007DC64] += 1 / -= 1 when non-zero.
        0x118 => {
            world.engine.word_7dc64 = world.engine.word_7dc64.wrapping_add(1);
            Ok(())
        }
        0x119 => {
            if world.engine.word_7dc64 != 0 {
                world.engine.word_7dc64 -= 1;
            }
            Ok(())
        }
        // 0x138 (fn_0004041C): ratan2(second, top) & 0xFFF, as 20.12.
        0x138 => {
            let top = pop_int(world, a, "ratan2")?;
            let second = pop_int(world, a, "ratan2")?;
            let r = world.tables.ratan2(second, top)? & 0xFFF;
            world.push(a, Value::Int(r << 12))
        }
        // 0x14D (fn_00044C48 -> fn_0003CF10): wrapped angle difference second - top.
        0x14D => binary(world, a, "angle difference", natives::angle_difference),
        // 0x157 (fn_00044CA4): second + fixmul(third - second, top), into third.
        0x157 => {
            let t = pop_int(world, a, "lerp")?;
            let b = pop_int(world, a, "lerp")?;
            let c = pop_int(world, a, "lerp")?;
            world.push(a, Value::Int(b.wrapping_add(fixmul(c.wrapping_sub(b), t))))
        }
        // 0x158 (fn_00044D84): lower clamp: value < min -> (min < max ? min : max).
        0x158 => {
            let max = pop_int(world, a, "clamp")?;
            let min = pop_int(world, a, "clamp")?;
            let v = pop_int(world, a, "clamp")?;
            let r = if v < min {
                if min < max { min } else { max }
            } else {
                v
            };
            world.push(a, Value::Int(r))
        }
        // 0x15B (fn_00044DE8): move value toward target by step without overshoot.
        0x15B => {
            let step = pop_int(world, a, "approach")?;
            let target = pop_int(world, a, "approach")?;
            let v = pop_int(world, a, "approach")?;
            let r = if v < target {
                let n = v.wrapping_add(step);
                if n < target { n } else { target }
            } else if target < v {
                let n = v.wrapping_sub(step);
                if target < n { n } else { target }
            } else {
                v
            };
            world.push(a, Value::Int(r))
        }
        // 0x15C (fn_00044E64): fixmul(b - d, b - d) + fixmul(a - c, a - c) of the four topmost
        // (a = top).
        0x15C => {
            let t = pop_int(world, a, "distance")?;
            let s = pop_int(world, a, "distance")?;
            let r = pop_int(world, a, "distance")?;
            let q = pop_int(world, a, "distance")?;
            let dx = s.wrapping_sub(q);
            let dz = t.wrapping_sub(r);
            world.push(a, Value::Int(fixmul(dx, dx).wrapping_add(fixmul(dz, dz))))
        }
        0x153 => natives::turn_object_45070(world, a, site, observer),
        0x161 => natives::path_contains_3fb20(world, a, site, observer),
        // 0x15D (fn_0003F81C): turn the heading [obj+0x28] toward second by at most top.
        0x15D => {
            let step = pop_int(world, a, "turn")?;
            let target = pop_int(world, a, "turn")?;
            let ac = world.actor_mut(a)?;
            let h = ac.obj.i32(0x28)?;
            ac.obj
                .set_u32(0x28, natives::turn_toward(h, target, step) as u32)
        }
        0x15F => crate::startup_bounds::execute(world, a, site, observer),
        0x160 => crate::startup_path_step::execute(world, a, site, observer),
        // 177/401D0: raw helper633E8, with the pop committed before the operand read.
        0x177 => {
            let ac = world.actor(a)?;
            let sp = ac.sp.wrapping_sub(1);
            let frame = ac.frame;
            let object = world.guest_address(Ptr::Object(ac.object))?;
            let slot = world
                .guest
                .heap_base
                .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
            world.actor_mut(a)?.set_stack_pointer(sp)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x401EC,
                    address: object.wrapping_add(4),
                    width: 4,
                    value: slot,
                },
            );
            let operand =
                world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? as i32;
            let result = world.tables.sqrt(operand)?;
            world.set_local(a, sp as i32, Value::Int(result))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x40204,
                    address: slot,
                    width: 4,
                    value: result as u32,
                },
            );
            world.actor_mut(a)?.set_stack_pointer(sp.wrapping_add(1))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x4020C,
                    address: object.wrapping_add(4),
                    width: 4,
                    value: slot.wrapping_add(4),
                },
            );
            Ok(())
        }
        0x11D => crate::startup_actor_color::execute(world, a, site, observer),
        0x11E => {
            let object = world.guest_address(Ptr::Object(world.actor(a)?.object))?;
            world.actor_mut(a)?.obj.set_u8(0x15B, 0)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x40FD8,
                    address: object.wrapping_add(0x15B),
                    width: 1,
                    value: 0,
                },
            );
            Ok(())
        }
        0x1B4 => crate::startup_screen_offset::execute(world, a, site, observer),
        0x202 => crate::startup_project_text::execute(world, a, site, observer),
        0x20C => crate::startup_text::execute_style(world, a, site, observer),
        // 13A / 403AC: consume the inline flag before reading object+A0. Both PC and
        // flag stores are source delay slots; a missing flag word retains the PC write.
        0x13A => {
            let object = world
                .guest
                .objects
                .get(world.actor(a)?.object)
                .copied()
                .ok_or_else(|| ActorError::Range("13A object address".into()))?;
            let set = next_word(world, a, pc)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x403C0,
                    address: object,
                    width: 4,
                    value: world.guest.dpsx_base.wrapping_add(pc.wrapping_add(8)),
                },
            );
            let flags = world.actor(a)?.obj.u32(0xA0)?;
            let value = if set != 0 {
                flags | 0x4000_0000
            } else {
                flags & !0x4000_0000
            };
            world.actor_mut(a)?.obj.set_u32(0xA0, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: if set != 0 { 0x403D4 } else { 0x403EC },
                    address: object.wrapping_add(0xA0),
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x15E (fn_00040328): consume one inline word; set or clear [obj+0xA0] bit 0x80.
        0x15E => {
            let set = next_word(world, a, pc)?;
            let ac = world.actor_mut(a)?;
            let flags = ac.obj.u32(0xA0)?;
            ac.obj.set_u32(
                0xA0,
                if set != 0 {
                    flags | 0x80
                } else {
                    flags & !0x80
                },
            )
        }
        // 1C1 / 46820: clear bits10000/80 on the popped object, preserving all other flags.
        0x1C1 => {
            let operand = pop_observed(world, a, site, 0x4682C, observer, "clear object flags")?;
            let pointer = world.as_ptr(operand, "clear object flags")?;
            let Ptr::Object(object) = pointer else {
                return Err(ActorError::Kind(format!(
                    "clear object flags pointer {pointer:?}"
                )));
            };
            let value =
                props::object_word(world, object, 0xA0)?.int("object flags")? as u32 & 0xFFFE_FF7F;
            let address = world.guest_address(pointer)?.wrapping_add(0xA0);
            match world.objects.get_mut(object) {
                Some(crate::world::ObjectEntry::Ported(actor)) => {
                    let actor = *actor;
                    world.actor_mut(actor)?.obj.set_u32(0xA0, value)?;
                }
                Some(crate::world::ObjectEntry::Static(block)) => block.set_u32(0xA0, value)?,
                _ => {
                    return Err(ActorError::Range(format!(
                        "clear object flags object {object}"
                    )));
                }
            }
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x46848,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        //33/3D4B0: signed immediate is a zero/nonzero gate, not a popped operand.
        0x33 => {
            let old = world.actor(a)?.obj.u32(0xA0)?;
            let value = if arg == 0 { old & !0x100 } else { old | 0x100 };
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0xA0,
            })?;
            world.actor_mut(a)?.obj.set_u32(0xA0, value)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: if arg == 0 { 0x3D4DC } else { 0x3D4C8 },
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        0x5D..=0x62 => natives::move_step_observed(world, a, site, observer),
        // 7C/3F258 and 6B/3F604 turn yaw/inverted pitch toward the path point/player.
        // Both call4B078 and use the same unsigned limit and wrapped shortest turn.
        0x7C | 0x6B => {
            let path = if op == 0x7C {
                Some(world.actor(a)?.obj.value(0x1C)?)
            } else {
                None
            };
            // 3F62C captures the designated player before the SP store at3F634.
            let player = world.player;
            let step = pop_wrapping_observed(
                world,
                a,
                site,
                if op == 0x7C { 0x3F284 } else { 0x3F634 },
                observer,
            )?;
            let step = world.guest_word(step)? as i32;
            let record = if let Some(path) = path {
                let Ptr::Dpsx(record) = world.as_ptr(path, "path turn point")? else {
                    return Err(ActorError::Kind("path turn point requires DPSX".into()));
                };
                Some(record)
            } else {
                None
            };
            let mut delta = [0i32; 3];
            for (lane, d) in delta.iter_mut().enumerate() {
                let offset = lane as u32 * 4;
                let target = if let Some(record) = record {
                    world.dpsx_u32(record.wrapping_add(0x10).wrapping_add(offset))? as i32
                } else {
                    world.guest_word(props::object_word(world, player, 0x34 + offset)?)? as i32
                };
                *d = target.wrapping_sub(world.actor(a)?.obj.i32(0x34 + offset)?);
            }
            let square = natives::square12(delta);
            let horizontal = world.tables.sqrt(square[0].wrapping_add(square[2]))?;
            let yaw = (world.tables.ratan2(delta[0], delta[2])? & 0xFFF) << 12;
            let pitch = (world.tables.ratan2(delta[1], horizontal)? & 0xFFF) << 12;
            for (pc, offset, target) in [
                (if op == 0x7C { 0x3F30C } else { 0x3F6BC }, 0x28, yaw),
                (
                    if op == 0x7C { 0x3F390 } else { 0x3F740 },
                    0x24,
                    0x0100_0000i32.wrapping_sub(pitch),
                ),
            ] {
                let old = world.actor(a)?.obj.i32(offset)?;
                let value = natives::turn_toward(old, target, step) as u32;
                let address = world.guest_address(Ptr::Field {
                    actor: a,
                    offset: offset as u16,
                })?;
                world.actor_mut(a)?.obj.set_u32(offset, value)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc,
                        address,
                        width: 4,
                        value,
                    },
                );
            }
            Ok(())
        }
        0x1CE => crate::overlay_animation::start(world, a, site, observer),
        //46DB4..46DC4: stop channel advancement without clearing its record.
        0x1D0 => {
            let flags = world.actor(a)?.obj.u32(0x9C)? & !0x4000;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 0x9C,
            })?;
            world.actor_mut(a)?.obj.set_u32(0x9C, flags)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x46DC4,
                    address,
                    width: 4,
                    value: flags,
                },
            );
            Ok(())
        }
        0x1D2 => crate::overlay_animation::speed(world, a, site, observer),
        // 1BC/467C8: all three scratch-position loads precede the first position store.
        0x1BC => {
            let object = world.guest_address(Ptr::Object(world.actor(a)?.object))?;
            let obj = &world.actor(a)?.obj;
            let values = [obj.value(0x124)?, obj.value(0x128)?, obj.value(0x12C)?];
            for ((pc, offset), value) in [(0x467D4, 0x34), (0x467D8, 0x38), (0x467E0, 0x3C)]
                .into_iter()
                .zip(values)
            {
                let word = world.guest_word(value)?;
                world.actor_mut(a)?.obj.set_value(offset, value)?;
                observer.store(
                    a,
                    site,
                    crate::effect_nodes::Store {
                        pc,
                        address: object.wrapping_add(offset),
                        width: 4,
                        value: word,
                    },
                );
            }
            Ok(())
        }
        // 0x1C2 (fn_0004684C): next word non-zero: [obj+0xA0] |= 0x10, else &= !0x10.
        0x1C2 => {
            let m = next_word(world, a, pc)?;
            let ac = world.actor_mut(a)?;
            let v = ac.obj.u32(0xA0)?;
            ac.obj
                .set_u32(0xA0, if m != 0 { v | 0x10 } else { v & !0x10 })
        }
        // Compound assignments: each SP store precedes the corresponding operand read;
        // the destination SW executes in the JR delay slot. 1C5 uses signed MULT and
        // the low32 bits of the full64-bit product shifted right12, not truncated MULTLO.
        0x1C3 | 0x1C4 | 0x1C5 | 0x1C7 | 0x1C8 | 0x1DB | 0x1DC => {
            let (pop_value_pc, pop_pointer_pc, store_pc) = match op {
                0x1C3 => (0x46898, 0x468A4, 0x468C0),
                0x1C4 => (0x468D0, 0x468DC, 0x468F8),
                0x1C5 => (0x46908, 0x46914, 0x46944),
                0x1C7 => (0x469C0, 0x469CC, 0x469E8),
                0x1C8 => (0x469F8, 0x46A04, 0x46A20),
                0x1DB => (0x46A30, 0x46A3C, 0x46A58),
                _ => (0x46A68, 0x46A74, 0x46A90),
            };
            let operation = if op == 0x1DB {
                "compound OR"
            } else {
                "compound assignment"
            };
            let v = pop_observed(world, a, site, pop_value_pc, observer, operation)?
                .int("compound assignment")?;
            let p = pop_observed(world, a, site, pop_pointer_pc, observer, operation)?;
            let p = world.as_ptr(p, "compound assignment target")?;
            let old = world
                .load_with_level(p, level.as_deref())?
                .int("compound assignment")?;
            let new = match op {
                0x1C3 => old.wrapping_add(v),
                0x1C4 => old.wrapping_sub(v),
                0x1C5 => fixmul(old, v),
                0x1C7 => old.wrapping_shl((v as u32) >> 12),
                0x1C8 => old.wrapping_shr((v as u32) >> 12),
                0x1DB => old | v,
                _ => old & v,
            };
            let address = world.guest_address(p)?;
            store_with_level_at(world, level, a, p, Value::Int(new), pc, op)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: store_pc,
                    address,
                    width: 4,
                    value: new as u32,
                },
            );
            Ok(())
        }
        // 1E3 / 3FCA4 loads the designated player's X/Z before walking the caller's path.
        0x1E3 => {
            let x = world.guest_word(props::object_word(world, world.player, 0x34)?)? as i32;
            let z = world.guest_word(props::object_word(world, world.player, 0x3C)?)? as i32;
            let found = natives::path_segment_observed(world, a, x, z, site, observer)?;
            let sp = world.actor(a)?.sp;
            let destination = world.local_ptr(a, sp as i32)?;
            let address = world.guest_address(destination)?;
            let value = if found { 0x1000 } else { 0 };
            world.store(destination, Value::Int(value))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: if found { 0x3FAD8 } else { 0x3FB10 },
                    address,
                    width: 4,
                    value: value as u32,
                },
            );
            let next = sp
                .checked_add(1)
                .ok_or_else(|| ActorError::Range("path result SP overflow".into()))?;
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 4,
            })?;
            let value = world.guest_address(world.local_ptr(a, next as i32)?)?;
            world.actor_mut(a)?.set_stack_pointer(next)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x3FB1C,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        0x1F7 => crate::startup_event_signal::contact(world, a, site, observer),
        0x1F9 => crate::startup_event_signal::query(world, a, site, observer),
        // 1F6 / 479D4: signed remainder of raw words, with both SP stores before DIV.
        // BREAK7 and BREAK6 retain those pops and do not publish a result or restore SP.
        0x1F6 => {
            let divisor = pop_observed(world, a, site, 0x479E0, observer, "remainder divisor")?
                .int("remainder divisor")?;
            let dividend = pop_observed(world, a, site, 0x479EC, observer, "remainder dividend")?
                .int("remainder dividend")?;
            let result = dividend
                .checked_rem(divisor)
                .ok_or_else(|| ActorError::Unsupported {
                    what: if divisor == 0 {
                        "signed remainder BREAK7 at 0x47A04"
                    } else {
                        "signed remainder BREAK6 at 0x47A1C"
                    }
                    .into(),
                    site: Some(site),
                })?;
            let sp = world.actor(a)?.sp;
            let destination = world.local_ptr(a, sp as i32)?;
            let address = world.guest_address(destination)?;
            world.store(destination, Value::Int(result))?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x47A28,
                    address,
                    width: 4,
                    value: result as u32,
                },
            );
            let next = sp.wrapping_add(1);
            let address = world.guest_address(Ptr::Field {
                actor: a,
                offset: 4,
            })?;
            let value = world.guest_address(world.local_ptr(a, next as i32)?)?;
            world.actor_mut(a)?.set_stack_pointer(next)?;
            observer.store(
                a,
                site,
                crate::effect_nodes::Store {
                    pc: 0x47A30,
                    address,
                    width: 4,
                    value,
                },
            );
            Ok(())
        }
        // 0x1CA (fn_00046A94): 0x1000 when third <= second <= top, else 0.
        0x1CA => {
            let top = pop_int(world, a, "range")?;
            let second = pop_int(world, a, "range")?;
            let third = pop_int(world, a, "range")?;
            let r = if !(second < third) && !(top < second) {
                0x1000
            } else {
                0
            };
            world.push(a, Value::Int(r))
        }
        // 0x1BF (fn_00044D00): second + (angle_difference(third, second) >> 12) * top.
        0x1BF => {
            let s2 = pop_int(world, a, "angle step")?;
            let s1 = pop_int(world, a, "angle step")?;
            let a0 = pop_int(world, a, "angle step")?;
            let d = natives::angle_difference(a0, s1) >> 12;
            world.push(a, Value::Int(s1.wrapping_add(d.wrapping_mul(s2))))
        }
        _ => natives::dispatch_with_level(world, a, pc, op, arg, level),
    }
}
