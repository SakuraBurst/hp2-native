//! Object properties: the getter switch `fn_00041C34` (182 cases, table `0x0007B8A0`) behind ops
//! `0x07`/`0x1C`/`0x24`, and the address switch `fn_00041898` (178 cases for `prop - 1`, table
//! `0x0007B5D8`) behind ops `0x0B` and `0x40`. Only the cases the scenario uses are ported; the
//! instruction ranges are in the match arms.

use crate::natives;
use crate::value::{EngineWord, Ptr, Value};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, unsupported};

/// The object a property is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Subject {
    /// A ported actor (by actor index).
    Actor(usize),
    /// An entry of the object table (ported or static).
    Object(usize),
}

/// ADR 0045: a bone position read before its owner's first C5 keeps the reader in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct BoneBeforeC5 {
    /// Actual bytecode instruction requesting the property.
    pub script: crate::Site,
    /// Object executing that instruction, independently of the property subject.
    pub reader: usize,
    /// Object whose bone word has never been written.
    pub owner: usize,
    /// Bone axis property, restricted to 81 through 83.
    pub prop: i32,
}

fn bone_position(
    world: &World,
    actor: usize,
    subject: Subject,
    prop: i32,
) -> Result<(Value, Option<usize>), ActorError> {
    let axis = (prop - 81) as u32;
    let offset = 0x124 + axis * 4;
    let owner = subject_object(world, subject)?;
    match object_word(world, owner, offset) {
        Ok(value) => Ok((value, None)),
        Err(error) => {
            let block = match world.objects.get(owner) {
                Some(ObjectEntry::Ported(a)) => &world.actor(*a)?.obj,
                Some(ObjectEntry::Static(block)) => block,
                _ => return Err(error),
            };
            if !block
                .known_bytes()
                .and_then(|known| known.get((offset / 4) as usize))
                .is_some_and(|bits| bits & 0xF == 0)
            {
                return Err(error);
            }
            // No owner store: only an entirely unwritten inline bone word qualifies.
            // A missing reader coordinate remains its original typed error.
            Ok((world.actor(actor)?.obj.value(0x34 + axis * 4)?, Some(owner)))
        }
    }
}

/// A word of an object-table entry (ported actor record or static checkpoint words).
pub fn object_word(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.value(offset),
        Some(ObjectEntry::Static(b)) => b.value(offset),
        Some(ObjectEntry::Removed) => {
            Err(ActorError::Range(format!("object {object} was removed")))
        }
        None => Err(ActorError::Range(format!("object {object}"))),
    }
}

fn subject_object(world: &World, s: Subject) -> Result<usize, ActorError> {
    match s {
        Subject::Object(o) => Ok(o),
        Subject::Actor(a) => Ok(world.actor(a)?.object),
    }
}

fn word(world: &World, s: Subject, offset: u32) -> Result<Value, ActorError> {
    let o = subject_object(world, s)?;
    object_word(world, o, offset)
}

fn int(world: &World, s: Subject, offset: u32) -> Result<i32, ActorError> {
    word(world, s, offset)?.int("property word")
}

fn ported(world: &World, s: Subject) -> Result<usize, ActorError> {
    let o = subject_object(world, s)?;
    world.actor_of(o).ok_or_else(|| ActorError::Unsupported {
        what: format!("property of the unported object {o} that needs its live state"),
        site: None,
    })
}

// Shared with4199C/419A8/419B4: use the subject's actual E4 owner, including aliases.
fn parameter_pointer(world: &World, subject: Subject, extra: u16) -> Result<Ptr, ActorError> {
    let pointer = world.as_ptr(word(world, subject, 0xE4)?, "property parameter block")?;
    match pointer {
        Ptr::Field { actor, offset } => offset
            .checked_add(extra)
            .map(|offset| Ptr::Field { actor, offset })
            .ok_or_else(|| ActorError::Range("property parameter field offset".into())),
        Ptr::Heap(offset) => offset
            .checked_add(u32::from(extra))
            .map(Ptr::Heap)
            .ok_or_else(|| ActorError::Range("property parameter heap offset".into())),
        Ptr::Dpsx(offset) => offset
            .checked_add(u32::from(extra))
            .map(Ptr::Dpsx)
            .ok_or_else(|| ActorError::Range("property parameter resource offset".into())),
        other => unsupported(format!("property parameter owner {other:?}")),
    }
}

/// `0x00048994`/`0x000489B8`: the wide floor pass stores this "no surface" ceiling to
/// `[[obj+E4]+0x20]` before it selects a ceiling polygon (`48A08`/`48A50`).
const NO_SURFACE_CEILING: i32 = 0x003E_8000;

fn all_four_unknown(world: &World, actor: usize, offset: usize) -> bool {
    world.field_block(actor).is_ok_and(|block| {
        block
            .known_bytes()
            .and_then(|known| known.get(offset / 4))
            .is_some_and(|bits| bits & 0xF == 0)
    })
}

fn both_unknown(world: &World, actor: usize, offset: usize) -> bool {
    world.field_block(actor).is_ok_and(|block| {
        block
            .known_bytes()
            .and_then(|known| known.get(offset / 4))
            .is_some_and(|bits| bits & (3 << (offset % 4)) == 0)
    })
}

/// Property 108 (`42754/42760`): signed `+0x132` << 12. ADR 0048: contact writers
/// 4B508/4B52C/4B58C/4B5E8 set it only together with a positive depth `+0x130`;
/// every script read multiplies sin/cos of it by property 107.
fn property_108(world: &World, s: Subject) -> Result<Value, ActorError> {
    match half(world, s, 0x132) {
        Ok(v) => Ok(Value::Int(i32::from(v).wrapping_shl(12))),
        Err(error) => match world.objects.get(subject_object(world, s)?) {
            Some(ObjectEntry::Ported(a))
                if both_unknown(world, *a, 0x132) && world.actor(*a)?.obj.i16(0x130) == Ok(0) =>
            {
                Ok(Value::Int(0))
            }
            _ => Err(error),
        },
    }
}

/// Property 47 (`42058..42068`): `[[obj+E4]+0]`, the wide floor pass's floor word.
///
/// ADR 0046: `48804` writes this word only after a surface is found; physics `3B084..3B0A8`
/// skips the pass without `9C & 0x8000`. An entirely unwritten inline `+E8` then reads zero
/// without establishing the field. In the barrier script `50004`, this operand becomes
/// particle `50084`'s local3, overwritten at `500A8..500B4` before its read at `502A8`.
fn property_47(world: &World, subject: Subject) -> Result<Value, ActorError> {
    let pointer = parameter_pointer(world, subject, 0)?;
    match world.load(pointer) {
        Ok(value) => Ok(value),
        Err(error) => match pointer {
            Ptr::Field {
                actor,
                offset: 0xE8,
            } if all_four_unknown(world, actor, 0xE8)
                && world.actor(actor)?.obj.u32(0x9C)? & 0x8000 == 0 =>
            {
                Ok(Value::Int(0))
            }
            _ => Err(error),
        },
    }
}

/// Property 49 (`42088..42098`): `[[obj+E4]+0x20]`, the ceiling word of the wide floor pass.
///
/// ADR 0043: on the first script run after a reload, a primary pool record's `+0x108` may never
/// have been written in this lifecycle. The original then reads residue of the previous map
/// (for `T1L9M001` the `T1L8M007` GPU packet buffer at `0x19BA20`), and the floor pass `489B8`
/// writes `0x3E8000` to the same word later in that frame. Only when all four bytes of an
/// object field at `+0x108` are unwritten does that writer value stand in; a partially known
/// word, another offset or a heap/resource owner keeps the original error.
fn property_49(world: &World, subject: Subject) -> Result<Value, ActorError> {
    let pointer = parameter_pointer(world, subject, 0x20)?;
    match world.load(pointer) {
        Ok(value) => Ok(value),
        Err(error) => match pointer {
            Ptr::Field {
                actor,
                offset: 0x108,
            } if all_four_unknown(world, actor, 0x108) => Ok(Value::Int(NO_SURFACE_CEILING)),
            _ => Err(error),
        },
    }
}

fn parameter_half(world: &World, subject: usize, relative: u16) -> Result<u16, ActorError> {
    let pointer = object_word(world, subject, 0xE4)?;
    let pointer = world.as_ptr(pointer, "property parameter block")?;
    let invalid = || ActorError::Unsupported {
        what: format!("property parameter halfword {pointer:?}+{relative:#x}"),
        site: None,
    };
    match pointer {
        Ptr::Field { actor, offset } => {
            let offset = offset.checked_add(relative).ok_or_else(invalid)?;
            world.actor(actor)?.obj.u16(u32::from(offset))
        }
        Ptr::Heap(offset) => {
            let offset = offset
                .checked_add(u32::from(relative))
                .ok_or_else(invalid)?;
            world.heap.u16(offset)
        }
        Ptr::Dpsx(offset) => {
            let offset = offset
                .checked_add(u32::from(relative))
                .ok_or_else(invalid)?;
            Ok(world.dpsx_i16(offset)? as u16)
        }
        Ptr::Object(object) => match world.objects.get(object) {
            Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.u16(u32::from(relative)),
            Some(ObjectEntry::Static(block)) => block.u16(u32::from(relative)),
            _ => Err(invalid()),
        },
        Ptr::Global(_) | Ptr::Initial(_) | Ptr::Engine(_) | Ptr::Light(_) => Err(invalid()),
    }
}

fn property_98_dpsx_pointer(world: &World, offset: u32) -> Result<u32, ActorError> {
    match world.dpsx_ptr(offset)? {
        Some(Ptr::Dpsx(target)) => Ok(target),
        other => unsupported(format!(
            "property-98 resource pointer at DPSX+{offset:#x} is {other:?}"
        )),
    }
}

fn property_98_color(world: &World, record: u32, offset: u32) -> Result<i32, ActorError> {
    let byte = record
        .checked_add(offset)
        .ok_or_else(|| ActorError::Range("property-98 color record".into()))?;
    let value = i32::from(world.dpsx_u8(byte)?) << 24;
    Ok((value >> 19).wrapping_add(value >> 26))
}

fn property_98_amplitude(world: &World, value: i32) -> i32 {
    // fn_0004BA08: an inverse lookup in the same signed 12-bit sine table.
    if value >= 0 {
        if value < 0xFFF {
            for angle in 0..0x400 {
                if value < world.tables.sin(angle) {
                    return 0x1400_i32.wrapping_sub(angle) & 0xFFF;
                }
            }
        }
    } else {
        for angle in 0x800..0xC00 {
            if world.tables.sin(angle) < value {
                return 0x1400_i32.wrapping_sub(angle) & 0xFFF;
            }
        }
    }
    0
}

fn property_98_first_variant(world: &mut World, subject: usize) -> Result<(), ActorError> {
    let parameter_index = parameter_half(world, subject, 0xC)? as i16 as i32;
    let color_index = u32::from(parameter_half(world, subject, 0xE)?);
    let header = world.world_header.ok_or_else(|| ActorError::Unsupported {
        what: "property-98 world header is unavailable at 0x0004B75C".into(),
        site: None,
    })?;
    let mesh_table = property_98_dpsx_pointer(world, header.wrapping_add(0x4C))?;
    let mesh_index =
        world.dpsx_u32(mesh_table.wrapping_add((parameter_index as u32).wrapping_mul(4)))?;
    let mesh_index = usize::try_from(mesh_index)
        .map_err(|_| ActorError::Range("property-98 mesh index".into()))?;
    let mesh = world
        .static_world
        .meshes
        .get(mesh_index)
        .ok_or_else(|| ActorError::Range(format!("property-98 mesh {mesh_index}")))?;
    let polygon_block = u32::try_from(mesh.polygon_block_range.start)
        .map_err(|_| ActorError::Range("property-98 polygon block".into()))?;
    let color_record = polygon_block
        .checked_add(color_index.wrapping_shl(5))
        .ok_or_else(|| ActorError::Range("property-98 color index".into()))?;
    let s18 = property_98_color(world, color_record, 2)?;
    let s20 = property_98_color(world, color_record, 3)?;
    let s19 = property_98_color(world, color_record, 4)?;
    let elements = property_98_dpsx_pointer(world, header.wrapping_add(0x3C))?;
    let element = elements
        .wrapping_add((parameter_index as u32).wrapping_mul(24))
        .wrapping_add(2);
    let source_angle = i32::from(world.dpsx_i16(element)?);
    property_98_results(world, subject, source_angle, [s18, s20, s19])
}

fn indexed_primary_object(world: &World, index: u32) -> Result<usize, ActorError> {
    let base = world.engine.word(0x7E0AC)?;
    let target = world.resolve(base.wrapping_add(index.wrapping_mul(0x16C)))?;
    let Ptr::Object(object) = target else {
        return unsupported(format!("indexed primary object target {target:?}"));
    };
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(_) | ObjectEntry::Static(_)) => Ok(object),
        _ => Err(ActorError::Range(format!(
            "indexed primary object {object} is not live"
        ))),
    }
}

// 4B7FC..4B8C4: the dynamic primary object selected by unsigned parameter+8 owns the model.
// It is resolved into this World's typed object identity before any target access.
fn property_98_model_variant(world: &mut World, subject: usize) -> Result<(), ActorError> {
    let index = u32::from(parameter_half(world, subject, 8)?);
    let target = indexed_primary_object(world, index)?;
    let flags = object_word(world, target, 0xA0)?.int("property-98 model flags")? as u32;
    if flags & 0x20 == 0 {
        return property_98_results(world, subject, 0, [0; 3]);
    }
    let model = object_word(world, target, 0xCC)?;
    if model.is_zero() {
        return property_98_results(world, subject, 0, [0; 3]);
    }
    let Ptr::Dpsx(model) = world.as_ptr(model, "property-98 model")? else {
        return unsupported("property-98 model must name current DPSX");
    };
    let color_index = u32::from(parameter_half(world, subject, 0xA)?);
    let polygon_block = property_98_dpsx_pointer(world, model.wrapping_add(0x64))?;
    let record = polygon_block.wrapping_add(color_index.wrapping_shl(5));
    let s18 = property_98_color(world, record, 2)?;
    let s20 = property_98_color(world, record, 3)?;
    let s19 = property_98_color(world, record, 4)?;
    let header = world
        .world_header
        .ok_or_else(|| ActorError::Range("property-98 model world header at4B894".into()))?;
    let elements = property_98_dpsx_pointer(world, header.wrapping_add(0x3C))?;
    let angle = world.dpsx_i16(
        elements
            .wrapping_add(index.wrapping_mul(24))
            .wrapping_add(2),
    )? as u16;
    let source_angle = (u32::from(angle).wrapping_add(0x800) & 0xFFF) as i32;
    property_98_results(world, subject, source_angle, [s18, s20, s19])
}

fn property_98_results(
    world: &mut World,
    subject: usize,
    source_angle: i32,
    components: [i32; 3],
) -> Result<(), ActorError> {
    let [s18, s20, s19] = components;
    let object_yaw = object_word(world, subject, 0x28)?.int("property-98 yaw")? >> 12;
    let delta = source_angle.wrapping_sub(object_yaw);
    let cos = world.tables.cos_657ec(delta)?;
    let sin = world.tables.sin_6588c(delta)?;

    // 4B8D8 calls 657EC (cosine); 4B8EC calls 6588C (sine).
    let first = s19.wrapping_mul(cos).wrapping_sub(s18.wrapping_mul(sin)) >> 12;
    world.property_98.word_7f3c8 = Some(first as u32);
    // 4B928 calls sine first and 4B93C calls cosine; 4B964..4B968 wrap and negate the sum.
    let second = s19.wrapping_mul(sin).wrapping_add(s18.wrapping_mul(cos));
    world.property_98.word_7e118 = Some((second.wrapping_neg() >> 12) as u32);
    let direction = world.tables.ratan2(s18, s19)?;
    world.property_98.word_7e53c = Some(source_angle.wrapping_add(direction) as u32 & 0xFFF);
    world.property_98.result_7f788 = Some(property_98_amplitude(world, s20) as u32);
    world.property_98.word_7e514 = Some(s18 as u32);
    world.property_98.word_7e518 = Some(s19 as u32);
    Ok(())
}

/// Property 98 (`0x00042600..0x0004262C`) and the reached variants of `fn_0004B6F8`.
///
/// A changed subject first updates the cache. The early branch and the first full variant write all
/// six result words. The alternate path consumes the selected primary object's actual model.
pub fn property_98(world: &mut World, subject: usize) -> Result<i32, ActorError> {
    update_property_contact(world, subject)?;
    let result = world
        .property_98
        .result_7f788
        .ok_or_else(|| ActorError::Unsupported {
            what: "property-98 result 0x0007F788 has no reaching writer at 0x00042620".into(),
            site: None,
        })?;
    // 4262C is a 32-bit SLL in the jump delay slot, not a sign- or 20.12-width-preserving operation.
    Ok((result << 12) as i32)
}

fn update_property_contact(world: &mut World, subject: usize) -> Result<(), ActorError> {
    if world.objects.get(subject).is_none() {
        return Err(ActorError::Range(format!("property-98 subject {subject}")));
    }
    if world.property_98.cached_subject != crate::world::CachedSubject::Object(subject) {
        // 4B724 precedes every helper branch, including a later typed failure.
        world.property_98.cached_subject = crate::world::CachedSubject::Object(subject);
        let flags = object_word(world, subject, 0xA0)?.int("property-98 object flags")? as u32;
        if flags & 2 == 0 {
            world.property_98.write_early_exit();
        } else {
            match parameter_half(world, subject, 6)? & 3 {
                0 => world.property_98.write_early_exit(),
                // 4B74C tests bit 0, so both 1 and 3 take the world-mesh path.
                1 | 3 => property_98_first_variant(world, subject)?,
                _ => property_98_model_variant(world, subject)?,
            }
        }
    }
    Ok(())
}

/// Op `0x07`/`0x1C`/`0x24`: push property `prop` of `subject` on the stack of `actor`.
pub fn push_property(
    world: &mut World,
    actor: usize,
    subject: Subject,
    prop: i32,
) -> Result<(), ActorError> {
    push_property_with_level(world, actor, subject, prop, None)
}

/// Property read with the native level owner used by constructor/init and subsequent VM calls.
pub fn push_property_with_level(
    world: &mut World,
    actor: usize,
    subject: Subject,
    prop: i32,
    level: Option<&mut crate::level_state::LevelState>,
) -> Result<(), ActorError> {
    if prop == 101 {
        return push_property_observed(
            world,
            actor,
            subject,
            prop,
            level,
            crate::Site {
                actor,
                pc: 0,
                word: 0,
            },
            &mut crate::vm::Silent,
        );
    }
    if matches!(prop, 32 | 33) {
        return push_record_link_null(world, actor, subject, prop, None);
    }
    let v = get(world, actor, subject, prop, level, None)?;
    world.push(actor, v)
}

/// Property read with its actual script site for causal owned-ID allocation.
pub fn push_property_at_with_level(
    world: &mut World,
    actor: usize,
    subject: Subject,
    prop: i32,
    level: Option<&mut crate::level_state::LevelState>,
    script_pc: u32,
    script_word: u32,
) -> Result<(), ActorError> {
    if prop == 101 {
        return push_property_observed(
            world,
            actor,
            subject,
            prop,
            level,
            crate::Site {
                actor,
                pc: script_pc,
                word: script_word,
            },
            &mut crate::vm::Silent,
        );
    }
    if matches!(prop, 32 | 33) {
        return push_record_link_null(world, actor, subject, prop, None);
    }
    let v = get(
        world,
        actor,
        subject,
        prop,
        level,
        Some((script_pc, script_word)),
    )?;
    world.push(actor, v)
}

/// Property read with the reached link-null handler's completed SP/payload stores.
pub fn push_property_observed(
    world: &mut World,
    actor: usize,
    subject: Subject,
    prop: i32,
    level: Option<&mut crate::level_state::LevelState>,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    if matches!(prop, 81..=83) {
        let (value, owner) = bone_position(world, actor, subject, prop)?;
        if let Some(owner) = owner {
            observer.bone_before_c5(BoneBeforeC5 {
                script: site,
                reader: world.actor(actor)?.object,
                owner,
                prop,
            });
        }
        return world.push(actor, value);
    }
    if matches!(prop, 140 | 145 | 146) {
        let target = ported(world, subject)?;
        crate::initial_secondary::ensure_subject(world, target, site, observer)?;
    }
    if prop == 101 {
        //42698..426BC: advance the caller SP in the JAL delay slot, then query299A8.
        // A missing source active word must keep that SP store without writing the payload.
        let sp = world.actor(actor)?.sp;
        let pointer = world.local_ptr(actor, sp as i32)?;
        let next = sp.wrapping_add(1);
        let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
        let value = world.guest_address(world.local_ptr(actor, next as i32)?)?;
        world.actor_mut(actor)?.set_stack_pointer(next)?;
        observer.store(
            actor,
            site,
            crate::effect_nodes::Store {
                pc: 0x426AC,
                address,
                width: 4,
                value,
            },
        );
        let value = u32::from(world.engine.word(0x7D148)? == 0) << 12;
        let address = world.guest_address(pointer)?;
        world.store(pointer, Value::Int(value as i32))?;
        observer.store(
            actor,
            site,
            crate::effect_nodes::Store {
                pc: 0x426BC,
                address,
                width: 4,
                value,
            },
        );
        return Ok(());
    }
    if matches!(
        prop,
        15 | 28
            | 43
            | 44
            | 45
            | 47
            | 49
            | 52
            | 56
            | 58
            | 61
            | 67
            | 76
            | 99
            | 102
            | 103
            | 109
            | 110
            | 135
            | 159
            | 160
            | 163
            | 167
            | 171
            | 177
            | 178
            | 181
    ) {
        // These handlers write the result before committing the caller's stack pointer.
        let sp = world.actor(actor)?.sp;
        let value = if prop == 28 {
            word(world, subject, 0x15C)?
        } else if matches!(
            prop,
            15 | 43 | 44 | 45 | 67 | 76 | 109 | 110 | 135 | 159 | 160 | 171 | 177 | 178 | 181
        ) {
            get(
                world,
                actor,
                subject,
                prop,
                level,
                Some((site.pc, site.word)),
            )?
        } else if prop == 47 {
            property_47(world, subject)?
        } else if prop == 49 {
            property_49(world, subject)?
        } else if matches!(prop, 52 | 56 | 58 | 61) {
            let extra = match prop {
                52 => 0x10,
                56 => 0x14,
                58 => 0x18,
                _ => 0x28,
            };
            world.load(parameter_pointer(world, subject, extra)?)?
        } else if prop == 99 {
            Value::Int(world.engine.word(0x7DBD8)?.wrapping_shl(12) as i32)
        } else if prop == 163 {
            world.load_with_level(Ptr::Initial(0x84860), level.as_deref())?
        } else if prop == 167 {
            Value::Int(world.engine.word(0x0007_E460)? as i32)
        } else {
            Value::Int(i32::from(context_exit_flag(world, prop)?))
        };
        let bits = world.guest_word(value)?;
        let pointer = world.local_ptr(actor, sp as i32)?;
        let address = world.guest_address(pointer)?;
        world.store(pointer, value)?;
        observer.store(
            actor,
            site,
            crate::effect_nodes::Store {
                pc: match prop {
                    15 => 0x42F70,
                    159 => 0x42D6C,
                    160 => 0x42D8C,
                    28 => 0x41E80,
                    43 => 0x42000,
                    44 => 0x4201C,
                    45 => 0x42038,
                    181 => 0x42FB8,
                    47 => 0x42068,
                    49 => 0x42098,
                    52 => 0x420E0,
                    56 => 0x42120,
                    58 => 0x42150,
                    61 => 0x4219C,
                    67 => {
                        let v = world.engine.mapper.stick_y as i32;
                        if v > 0 {
                            if v < 0xB01 {
                                0x42304
                            } else if v < 0x1FA5 {
                                0x42330
                            } else {
                                0x42F70
                            }
                        } else if v >= -0xB00 {
                            0x422C4
                        } else if v < -0x1FA4 {
                            0x42F70
                        } else {
                            0x422F0
                        }
                    }
                    76 => 0x42428,
                    99 | 110 => 0x42FB8,
                    102 => 0x426D0,
                    109 => 0x4277C,
                    135 => 0x42994,
                    177 => 0x42F5C,
                    178 => 0x42F70,
                    167 => 0x42E18,
                    171 => 0x42E68,
                    163 => 0x42DC8,
                    _ => 0x426E4,
                },
                address,
                width: 4,
                value: bits,
            },
        );
        let next = sp.wrapping_add(1);
        let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
        let value = world.guest_address(world.local_ptr(actor, next as i32)?)?;
        world.actor_mut(actor)?.set_stack_pointer(next)?;
        observer.store(
            actor,
            site,
            crate::effect_nodes::Store {
                pc: match prop {
                    159 => 0x42D78,
                    43 | 44 | 45 | 47 | 49 | 52 | 56 | 58 | 61 | 76 | 99 | 109 | 110 | 181 => {
                        0x42FC0
                    }
                    _ => 0x42F7C,
                },
                address,
                width: 4,
                value,
            },
        );
        return Ok(());
    }
    if matches!(prop, 32 | 33) {
        return push_record_link_null(world, actor, subject, prop, Some((site, observer)));
    }
    push_property_at_with_level(world, actor, subject, prop, level, site.pc, site.word)
}

fn push_record_link_null(
    world: &mut World,
    actor: usize,
    subject: Subject,
    prop: i32,
    mut observed: Option<(crate::Site, &mut dyn crate::vm::Observer)>,
) -> Result<(), ActorError> {
    // 41ED8/41EF8 load the old SP; the subject cursor LW precedes the SP store. The link
    // dereference comes afterwards, so a missing/null cursor retains the advanced SP.
    let old_sp = world.actor(actor)?.sp;
    let record = word(world, subject, 0x1C)?;
    let new_sp = old_sp
        .checked_add(1)
        .ok_or_else(|| ActorError::Range("property link SP overflow".into()))?;
    let sp_store = if observed.is_some() {
        Some((
            world.guest_address(Ptr::Field { actor, offset: 4 })?,
            world.guest_address(world.local_ptr(actor, new_sp as i32)?)?,
        ))
    } else {
        None
    };
    world.actor_mut(actor)?.set_stack_pointer(new_sp)?;
    if let (Some((site, observer)), Some((address, value))) = (observed.as_mut(), sp_store) {
        observer.store(
            actor,
            *site,
            crate::effect_nodes::Store {
                pc: if prop == 32 { 0x41EE8 } else { 0x41F08 },
                address,
                width: 4,
                value,
            },
        );
    }
    let pointer = world.as_ptr(record, "record link null property")?;
    let Ptr::Dpsx(record) = pointer else {
        return Err(ActorError::Kind(format!("record link pointer {pointer:?}")));
    };
    let offset = if prop == 32 { 4 } else { 0 };
    let value = Value::Int(i32::from(
        world
            .load(Ptr::Dpsx(record.wrapping_add(offset)))?
            .is_zero(),
    ));
    let destination = world.local_ptr(actor, old_sp as i32)?;
    let bits = world.guest_word(value)?;
    let address = if observed.is_some() {
        Some(world.guest_address(destination)?)
    } else {
        None
    };
    world.store(destination, value)?;
    if let (Some((site, observer)), Some(address)) = (observed.as_mut(), address) {
        observer.store(
            actor,
            *site,
            crate::effect_nodes::Store {
                pc: 0x41F1C,
                address,
                width: 4,
                value: bits,
            },
        );
    }
    Ok(())
}

fn get(
    world: &mut World,
    actor: usize,
    s: Subject,
    prop: i32,
    level: Option<&mut crate::level_state::LevelState>,
    site: Option<(u32, u32)>,
) -> Result<Value, ActorError> {
    let sin = |w: &World, a: i32| w.tables.sin(a);
    Ok(match prop {
        // 0x00041C80 / 0x00041C90 / 0x00041CA0: position words.
        1 => word(world, s, 0x34)?,
        2 => word(world, s, 0x38)?,
        3 => word(world, s, 0x3C)?,
        // 0x00041CB0 / 0x00041CC8 / 0x00041CE0: angles & 0xFFFFFF.
        4 => Value::Int(int(world, s, 0x24)? & 0x00FF_FFFF),
        5 => Value::Int(int(world, s, 0x28)? & 0x00FF_FFFF),
        6 => Value::Int(int(world, s, 0x2C)? & 0x00FF_FFFF),
        // 0x00041CF8 / 0x00041D18: the previous position x / z.
        7 => word(world, s, 0x54)?,
        9 => word(world, s, 0x5C)?,
        //41D40..41D54: previous yaw, masked to the original unsigned24-bit angle.
        11 => Value::Int(int(world, s, 0x48)? & 0x00FF_FFFF),
        // 0x00041D70: [0x9C] & 8 (animation running).
        13 => Value::Int(int(world, s, 0x9C)? & 0x8),
        // 0x00041D80: [0xA0] & 2.
        14 => Value::Int(int(world, s, 0xA0)? & 0x2),
        // 0x00041D90: the raw 0x400000 bit of [0x9C].
        15 => Value::Int(int(world, s, 0x9C)? & 0x0040_0000),
        // 0x00041DA4: [0x9C] & 0x800000.
        16 => Value::Int(int(world, s, 0x9C)? & 0x0080_0000),
        // 0x00041E38: ([0xA0] & 0x8800) == 0, as 1/0.
        25 => Value::Int(i32::from(int(world, s, 0xA0)? & 0x8800 == 0)),
        // 0x00041E54: [0xA4] (group mask).
        26 => word(world, s, 0xA4)?,
        // 0x00041E64: subject word +0x160, also addressed by property 27.
        27 => word(world, s, 0x160)?,
        // 41E74..41E80: the full linked word, shared with property28 address41958.
        28 => word(world, s, 0x15C)?,
        // 0x00041DB8: [0x134].
        18 => word(world, s, 0x134)?,
        // 0x00041E84: frame index << 12 + frame fraction.
        29 => {
            let f = int(world, s, 0x13C)?;
            let o = subject_object(world, s)?;
            let frac = match world.objects.get(o) {
                Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.u16(0x142)?,
                _ => return unsupported("property 29 of an unported object"),
            };
            Value::Int(f.wrapping_shl(12).wrapping_add(i32::from(frac)))
        }
        // 0x00041E9C: the animation record pointer [0x138].
        30 => word(world, s, 0x138)?,
        // 0x00041EAC: frame count of the animation record << 12, 0 without one.
        31 => match word(world, s, 0x138)? {
            Value::Int(0) => Value::Int(0),
            v => {
                let p = world.as_ptr(v, "animation record")?;
                let Ptr::Dpsx(rec) = p else {
                    return Err(ActorError::Kind(format!("animation record {p:?}")));
                };
                Value::Int((world.dpsx_u32(rec + 8)? as i32).wrapping_shl(12))
            }
        },
        // 0x00041F20 / 0x00041F34 / 0x00041F48 / 0x00041F5C / 0x00041F70.
        34..=38 => {
            let rec = record_at(world, s, 0x1C)?;
            match prop {
                34 => Value::Int(world.dpsx_u32(rec + 0x20)? as i32),
                35 => Value::Int(world.dpsx_u32(rec.wrapping_add(0x1C))? as i32),
                36 => Value::Int(world.dpsx_u32(rec + 0x10)? as i32),
                37 => Value::Int(world.dpsx_u32(rec + 0x14)? as i32),
                _ => Value::Int(world.dpsx_u32(rec + 0x18)? as i32),
            }
        }
        // 41F84/41F9C/41FB4: signed creation angles, shifted to 20.12.
        39..=41 => {
            let rec = record_at(world, s, 0x1C)?;
            let offset = match prop {
                39 => 8,
                40 => 0xA,
                _ => 0xC,
            };
            Value::Int(i32::from(world.dpsx_i16(rec.wrapping_add(offset))?).wrapping_shl(12))
        }
        // 0x00041FCC / 0x0004203C: distances between the record point [[actor+0x1C]+0x10] and the
        // subject's position (fn_0004AFAC / fn_0004AF54).
        42 | 43 | 45 | 46 => {
            let rec = record_at(world, Subject::Actor(actor), 0x1C)?;
            let point = [
                world.dpsx_u32(rec + 0x10)? as i32,
                world.dpsx_u32(rec + 0x14)? as i32,
                world.dpsx_u32(rec + 0x18)? as i32,
            ];
            let pos = [
                int(world, s, 0x34)?,
                int(world, s, 0x38)?,
                int(world, s, 0x3C)?,
            ];
            Value::Int(if prop == 42 {
                natives::heading_4afac(world, point, pos)?
            } else if prop == 43 {
                world
                    .tables
                    .sqrt(natives::distance_squared_4ae7c(pos, point))?
            } else if prop == 45 {
                natives::distance_squared_4ae7c(pos, point)
            } else {
                natives::flat_distance_squared_4af54(pos, point)
            })
        }
        //42004..4201C: horizontal distance from the subject to the CALLER's current
        // path point. 4AEF4 reads X/Z only; an unrelated Y lane is not a dependency.
        44 => {
            let rec = record_at(world, Subject::Actor(actor), 0x1C)?;
            let pos = [int(world, s, 0x34)?, 0, int(world, s, 0x3C)?];
            let point = [
                world.dpsx_u32(rec.wrapping_add(0x10))? as i32,
                0,
                world.dpsx_u32(rec.wrapping_add(0x18))? as i32,
            ];
            Value::Int(natives::flat_distance_4aef4(world, pos, point)?)
        }
        // 0x00042058 / 0x0004206C / 0x0004209C / 0x000420B8: the parameter block [0xE4] (the
        // object's own words from +0xE8).
        47 => property_47(world, s)?,
        49 => property_49(world, s)?,
        52 | 56 | 58 | 61 => {
            //42058/420D0/4218C dereference the actual E4 pointer, not fixed inline offsets.
            let extra = match prop {
                52 => 0x10,
                56 => 0x14,
                58 => 0x18,
                _ => 0x28,
            };
            world.load(parameter_pointer(world, s, extra)?)?
        }
        48 => {
            let a = ported(world, s)?;
            Value::Int(i32::from(world.actor(a)?.obj.u8(0xEC)? & 0xF) << 12)
        }
        // 0x00042170: ([[0xE4] + 0x1E] & 0xF) << 12, the parameter block byte at +0x106 (the wall
        // material the wall pass stores, 0x00049CC4/0x00049EB8).
        60 => {
            let a = ported(world, s)?;
            Value::Int(i32::from(world.actor(a)?.obj.u8(0x106)? & 0xF) << 12)
        }
        50 => {
            let a = ported(world, s)?;
            Value::Int(i32::from(world.actor(a)?.obj.u8(0xED)? & 0xF) << 12)
        }
        51 => {
            let a = ported(world, s)?;
            Value::Int(i32::from(world.actor(a)?.obj.i16(0x10C)?) << 12)
        }
        // 0x000423FC: full distance (4ADFC).
        // 0x000423E4 / 0x0004242C / 0x00042444 / 0x00042D1C: heading (fn_0004AFAC), squared distance
        // (fn_0004AE7C), squared horizontal distance (fn_0004AF54) and pitch (fn_0004AFFC) from the
        // running actor to the subject.
        76 => {
            let me = world.actor(actor)?;
            let from = [me.obj.i32(0x34)?, 0, me.obj.i32(0x3C)?];
            let to = [int(world, s, 0x34)?, 0, int(world, s, 0x3C)?];
            Value::Int(natives::flat_distance_4aef4(world, to, from)?)
        }
        // 42F60..42F70: the raw lesson meter value that the HUD reads.
        178 => Value::Int(world.engine.word(0x7F710)? as i32),
        // 42E58..42E68: signed page angle, in raw angle units.
        171 => Value::Int(world.engine.words.read(0x42E60, 0x7E14C, 2)? as i16 as i32),
        // 0x00042D34: resolve the primary slot named by unsigned [subject+0xE4]+8.
        159 => {
            let subject = subject_object(world, s)?;
            let index = u32::from(parameter_half(world, subject, 8)?);
            Value::Ptr(Ptr::Object(indexed_primary_object(world, index)?))
        }
        74 | 75 | 77 | 78 | 158 => {
            let me = world.actor(actor)?;
            let from = [me.obj.i32(0x34)?, me.obj.i32(0x38)?, me.obj.i32(0x3C)?];
            let to = [
                int(world, s, 0x34)?,
                int(world, s, 0x38)?,
                int(world, s, 0x3C)?,
            ];
            Value::Int(match prop {
                74 => natives::heading_4afac(world, to, from)?,
                75 => world
                    .tables
                    .sqrt(natives::distance_squared_4ae7c(to, from))?,
                77 => natives::distance_squared_4ae7c(to, from),
                78 => natives::flat_distance_squared_4af54(to, from),
                _ => natives::pitch_4affc(world, to, from)?,
            })
        }
        // 0x000421B4 / 0x000421C8: the action word and its pressed edges.
        63 => Value::Int(world.engine.mapper.actions as i32),
        //421DC returns the released edge word without fixed-point conversion.
        64 => Value::Int(world.engine.edges.released as i32),
        65 => Value::Int(world.engine.edges.pressed as i32),
        // 0x00042334: stick magnitude as 0 / (m - 0x20) * 40 / 0x1000.
        68 => {
            let m = world.engine.mapper.magnitude;
            Value::Int(if m < 0x2D {
                0
            } else if m < 0x7E {
                ((m - 0x20) * 40) as i32
            } else {
                0x1000
            })
        }
        // 0x00042398: (camera yaw + stick angle) & 0xFFF as 20.12.
        70 => {
            let yaw = i32::from(world.engine.mapper.camera_yaw as i16);
            let ang = i32::from(world.engine.mapper.angle as i16);
            Value::Int((yaw.wrapping_add(ang) & 0xFFF) << 12)
        }
        // 0x0004248C / 0x0004249C / 0x000424AC: [0x124..0x12C].
        81..=83 => bone_position(world, actor, s, prop)?.0,
        // 424BC..424CC /42CCC..42CDC: live player pointer, independent of subject.
        84 | 154 => {
            if world.player == usize::MAX {
                Value::ZERO
            } else {
                Value::Ptr(Ptr::Object(world.player))
            }
        }
        // 42CE0..42CF0: current designated camera, independent of the queried subject.
        155 => {
            if world.camera == usize::MAX {
                Value::ZERO
            } else {
                Value::Ptr(Ptr::Object(world.camera))
            }
        }
        // 0x000424D0: [0x0007E45C].
        85 => world.engine.word_7e45c,
        // 42888..42898: the enclosing frame counter, shifted with original low-word wrapping.
        121 => Value::Int(world.engine.tick_counter.wrapping_shl(12) as i32),
        // 0x00042744: (s16)[0x130].
        107 => {
            let a = ported(world, s)?;
            Value::Int(i32::from(world.actor(a)?.obj.i16(0x130)?))
        }
        // 42754/42760: signed subject halfword +132, scaled in the jump delay slot.
        108 => property_108(world, s)?,
        // 42764..4277C: the path belongs to the running actor; the position to the subject.
        109 => {
            let path = world.actor(actor)?.obj.value(0x1C)?;
            let Ptr::Dpsx(offset) = world.as_ptr(path, "property-109 path")? else {
                return unsupported("property 109 path has no DPSX owner at 0x42764");
            };
            let point = [
                world.dpsx_u32(offset.wrapping_add(0x10))? as i32,
                world.dpsx_u32(offset.wrapping_add(0x14))? as i32,
                world.dpsx_u32(offset.wrapping_add(0x18))? as i32,
            ];
            let position = [
                int(world, s, 0x34)?,
                int(world, s, 0x38)?,
                int(world, s, 0x3C)?,
            ];
            Value::Int(natives::pitch_4affc(world, position, point)?)
        }
        // 42780..427C0: the zone byte under the subject, shifted in the J delay slot (42FB8 stores).
        110 => {
            let object = subject_object(world, s)?;
            let zone = crate::pairs::object_zone(world, object, "property 110", 0x0004_27B4)?;
            Value::Int(i32::from(zone) << 12)
        }
        //42660..42678: initialized data word, with the original low-word SLL.
        99 => Value::Int(world.engine.word(0x7DBD8)?.wrapping_shl(12) as i32),
        // 427CC reads the same current array used by native startup, without a snapshot alias.
        111 => {
            let value =
                if let Some(memory) = level.as_ref().and_then(|level| level.initial_memory()) {
                    memory.read_current_u32(0x0008_4A7C).map_err(|error| {
                        ActorError::Unsupported {
                            what: error.to_string(),
                            site: None,
                        }
                    })?
                } else {
                    world.engine.word(0x0008_4A7C)?
                };
            Value::Int(value as i32)
        }
        // 427EC/42800: full current-memory words, shared with419F8/41A04 and the HUD.
        113 => world.load_with_level(Ptr::Initial(0x84854), level.as_deref())?,
        114 => world.load_with_level(Ptr::Initial(0x84850), level.as_deref())?,
        // 42F4C..42F5C: unsigned current byte, without fixed-point conversion.
        177 => {
            let value = if let Some(memory) = level.as_ref().and_then(|l| l.initial_memory()) {
                memory
                    .read_current_u8(0x84A90)
                    .map_err(|e| ActorError::Range(e.to_string()))?
            } else {
                world.engine.words.read(0x42F54, 0x84A90, 1)? as u8
            };
            Value::Int(i32::from(value))
        }
        // 42984: the same source-owned word addressed by property135.
        135 => Value::Int(world.engine.word(0x7E548)? as i32),
        // 4289C/428B0/428C4: the full words 7E100/7E104/7E108 (written by 24C1C and scripts).
        122 => Value::Int(world.engine.word(0x7E100)? as i32),
        123 => Value::Int(world.engine.word(0x7E104)? as i32),
        124 => Value::Int(world.engine.word(0x7E108)? as i32),
        // 42A44: source-owned engine word.
        137 => Value::Int(world.engine.word(0x0007_F274)? as i32),
        // 42868/42870: the subject's actual current-record pointer, without a dereference.
        119 => word(world, s, 0x1C)?,
        // 42940..42950: the actual object retained by opcode109, nullable independently of subject.
        131 => world
            .engine
            .object_7dcb0
            .map_or(Value::Int(0), |object| Value::Ptr(Ptr::Object(object))),
        // 0x00042874: the tick counter [0x0007FBF8].
        120 => Value::Int(world.engine.tick_counter as i32),
        // fn_00016C50 / fn_00016C68: wrapping IDs from the one native level owner.
        126 | 127 => {
            let Some(level) = level else {
                return unsupported(format!("property {prop} (getter fn_00041C34)"));
            };
            let actual = world
                .progress_history
                .as_ref()
                .is_some_and(|history| history.actual_reset_complete());
            let id = if actual {
                let (script_pc, script_word) = site.ok_or_else(|| ActorError::Unsupported {
                    what: format!("actual property {prop} allocation requires its script site"),
                    site: None,
                })?;
                let object = world.actor(actor)?.object;
                world.check_history_owner(Some(level))?;
                let binding = world.actual_history_binding(actor)?.ok_or_else(|| {
                    ActorError::Unsupported {
                        what: format!("actual actor {object} is absent from constructor bindings"),
                        site: None,
                    }
                })?;
                let history = world
                    .progress_history
                    .as_mut()
                    .ok_or_else(|| ActorError::Range("actual history owner missing".into()))?;
                let site = crate::progress_history::ActualSite {
                    script_pc,
                    script_word,
                    native_pc: if prop == 126 { 0x16C50 } else { 0x16C68 },
                };
                if prop == 126 {
                    history.allocate_actual_byte(binding, site, level)
                } else {
                    history.allocate_actual_flag(binding, site, level)
                }
                .map_err(|error| ActorError::Unsupported {
                    what: error.to_string(),
                    site: None,
                })?
            } else if prop == 126 {
                level.allocate_owned_byte_id().0
            } else {
                level.allocate_owned_flag_id().0
            };
            Value::Int(i32::from(id) << 12)
        }
        // 0x00042914: 0.
        128 => Value::Int(0),
        // 0x00042920: [0xDC] (object pointer).
        129 => word(world, s, 0xDC)?,
        // 0x00042204..0x00042298: the stored stick x [0x0007DF78] as a signed word: zero inside
        // -0xB00..=0xB00, +-0x1000 beyond 0x1FA4/-0x1FA4, otherwise (v -+ 0x800) >> 1 plus >> 3.
        // 67/4229C uses the identical arithmetic on the stored Y word7DF74.
        66 | 67 => {
            let v = if prop == 66 {
                world.engine.mapper.stick_x
            } else {
                world.engine.mapper.stick_y
            } as i32;
            Value::Int(if v > 0 {
                if v < 0xB01 {
                    0
                } else if v < 0x1FA5 {
                    let v = v.wrapping_sub(0x800);
                    (v >> 1).wrapping_add(v >> 3)
                } else {
                    0x1000
                }
            } else if v >= -0xB00 {
                0
            } else if v < -0x1FA4 {
                -0x1000
            } else {
                let v = v.wrapping_add(0x800);
                (v >> 1).wrapping_add(v >> 3)
            })
        }
        // 0x00042930: the subject's raw word [0xD8].
        130 => word(world, s, 0xD8)?,
        // 0x00042954: [0xE0] (the object of the last contact of the pair test, cleared after the
        // script at 0x0003AD90).
        132 => word(world, s, 0xE0)?,
        // 0x00042964: [0x164] (a second group mask of the pair-list rebuild fn_00039E14).
        133 => word(world, s, 0x164)?,
        // 0x00042A58: [0x9C] & 0x4000.
        138 => Value::Int(int(world, s, 0x9C)? & 0x4000),
        // 0x00042A8C / 0x00042B24 / 0x00042B4C: the secondary animation block (fn_00039410 first).
        140 | 145 | 146 => {
            let a = ported(world, s)?;
            let sec = crate::initial_secondary::ensure_subject(
                world,
                a,
                crate::Site {
                    actor,
                    pc: site.map_or(0, |s| s.0),
                    word: site.map_or(0, |s| s.1),
                },
                &mut crate::vm::Silent,
            )?;
            match prop {
                140 => world.heap.value(sec)?,
                146 => world.heap.value(sec + 0x1C)?,
                _ => {
                    let rec = world.heap.value(sec + 0x10)?;
                    let p = world.as_ptr(rec, "secondary animation record")?;
                    let Ptr::Dpsx(r) = p else {
                        return Err(ActorError::Kind(format!("secondary record {p:?}")));
                    };
                    Value::Int((world.dpsx_u32(r + 8)? as i32).wrapping_shl(12))
                }
            }
        }
        // 0x00042B68 / 0x00042B90: sign-extended 24-bit angles +0x24 / +0x2C.
        147 | 149 => {
            let off = if prop == 147 { 0x24 } else { 0x2C };
            let v = int(world, s, off)?;
            Value::Int((v & 0x00FF_FFFF).wrapping_sub((v & 0x0080_0000) << 1))
        }
        // 0x00042BC4 / 0x00042C18 / 0x00042C44: the direction vector of yaw +0x28, pitch +0x24.
        150..=152 => {
            let yaw = int(world, s, 0x28)? >> 12;
            let pitch = int(world, s, 0x24)?.wrapping_neg() >> 12;
            match prop {
                150 => Value::Int(sin(world, yaw).wrapping_mul(sin(world, pitch + 0x400)) >> 12),
                151 => Value::Int(sin(world, pitch)),
                _ => Value::Int(
                    sin(world, yaw + 0x400).wrapping_mul(sin(world, pitch + 0x400)) >> 12,
                ),
            }
        }
        // 0x00042CA0: number of path records, including the final null-link load, in 20.12 units.
        153 => {
            let mut next = word(world, s, 0x14)?;
            let mut length = 0i32;
            let mut steps = 0usize;
            while !next.is_zero() {
                let pointer = world.as_ptr(next, "property-153 path record")?;
                let Ptr::Dpsx(record) = pointer else {
                    return Err(ActorError::Kind(format!(
                        "property-153 path record {pointer:?}"
                    )));
                };
                next = match world.dpsx_ptr(record)? {
                    Some(pointer) => Value::Ptr(pointer),
                    None => Value::ZERO,
                };
                // 42CBC is the BNE delay slot, including the final null link.
                length = length.wrapping_add(0x1000);
                steps = steps
                    .checked_add(1)
                    .ok_or_else(|| ActorError::Range("property-153 path length".into()))?;
                if steps > world.dpsx.len() / 4 {
                    return unsupported("property-153 path cycle");
                }
            }
            Value::Int(length)
        }
        // 426C0/426D4: unsigned, unscaled exit halfword of the first/second context.
        102 | 103 => Value::Int(i32::from(context_exit_flag(world, prop)?)),
        // 42998..42A40: prioritized context activity and its conditional logical status helper.
        136 => Value::Int(context_status(world)?),
        // 0x00042EB0: [0x0007DC64] != 0 || (s8)[0x0007EBCC] != 0.
        174 => Value::Int(i32::from(
            world.engine.word_7dc64 != 0 || world.engine.ui_status_byte()? as i8 != 0,
        )),
        // 42E08..42E18: unscaled full global word, including the store in the jump delay slot.
        167 => Value::Int(world.engine.word(0x0007_E460)? as i32),
        // 42DB8..42DC8: shared current-memory HUD counter, not an Engine mirror.
        163 => world.load_with_level(Ptr::Initial(0x84860), level.as_deref())?,
        // 42D7C..42D8C: the same raw HUD fill word addressed by property 160.
        160 => Value::Int(world.engine.word(0x7E378)? as i32),
        // 0x00041DD8: (s16)[0xD2] (the third scale halfword).
        19 => Value::Int(i32::from(half(world, s, 0xD2)?)),
        //42630..4265C: shared contact cache, then its7E53C result with wrapping SLL12.
        97 => {
            let subject = subject_object(world, s)?;
            update_property_contact(world, subject)?;
            let word = world
                .property_98
                .word_7e53c
                .ok_or_else(|| ActorError::Unsupported {
                    what: "property-97 result 0x7E53C has no reaching writer at 0x42650".into(),
                    site: None,
                })?;
            Value::Int(word.wrapping_shl(12) as i32)
        }
        // 0x00042600: the shared helper's cached result at 0x0007F788, shifted by 4262C.
        98 => {
            let subject = subject_object(world, s)?;
            Value::Int(property_98(world, subject)?)
        }
        // 0x00042674: ([0x14] != 0) << 12 of the running actor (`$17`, not the subject).
        100 => Value::Int(i32::from(!world.actor(actor)?.obj.value(0x14)?.is_zero()) << 12),
        //42F38..42F48: unscaled current-memory car state, not a separate Engine mirror.
        176 => world.load_with_level(Ptr::Initial(0x84A8C), level.as_deref())?,
        //42FA8: one draw from the common LCG, retaining bit12 only.
        181 => {
            natives::take_rng_input(world)?;
            Value::Int((world.rand_at(0x42FB0) & 0x1000) as i32)
        }
        _ => return unsupported(format!("property {prop} (getter fn_00041C34)")),
    })
}

/// A signed halfword of the subject's record (ported or static).
fn half(world: &World, s: Subject, offset: u32) -> Result<i16, ActorError> {
    let o = subject_object(world, s)?;
    match world.objects.get(o) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.i16(offset),
        Some(ObjectEntry::Static(b)) => b.i16(offset),
        Some(ObjectEntry::Removed) => Err(ActorError::Range(format!("object {o} was removed"))),
        None => Err(ActorError::Range(format!("object {o}"))),
    }
}

fn record_at(world: &World, s: Subject, offset: u32) -> Result<u32, ActorError> {
    let v = word(world, s, offset)?;
    match world.as_ptr(v, "record pointer")? {
        Ptr::Dpsx(r) => Ok(r),
        p => Err(ActorError::Kind(format!("record pointer {p:?}"))),
    }
}

// 42998..42A40: the second context has priority; inactive contexts skip their slot reads.
fn context_exit_flag(world: &World, prop: i32) -> Result<u16, ActorError> {
    world
        .engine
        .ui_contexts
        .as_ref()
        .ok_or_else(|| ActorError::Range("dialogue contexts missing".into()))?
        .read_half(if prop == 102 { 0x7EB00 } else { 0x7F174 })
}

fn context_status(world: &World) -> Result<i32, ActorError> {
    use crate::ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT};
    for base in [SECOND_CONTEXT, FIRST_CONTEXT] {
        let active = match &world.engine.ui_contexts {
            Some(contexts) => contexts.read_byte(base)?,
            None => world.engine.word(base)? as u8,
        };
        if active == 0 {
            continue;
        }
        let slot = match &world.engine.ui_contexts {
            Some(contexts) => contexts.read_word(base.wrapping_add(0x5B4))?,
            None => world.engine.word(base.wrapping_add(0x5B4))?,
        };
        if (slot as i32) < 0 {
            return Ok(0x1000);
        }
        return unsupported(format!(
            "property136 context {base:#x} requires fn_00058734"
        ));
    }
    Ok(0)
}

/// The `fn_00041898` cases whose address is only `subject + offset`: they neither read the
/// subject nor write a global (`418D4..41930` props 1..12, `41934` 18, `41950` 27, `41958` 28,
/// `41A50` 119, `41A98` 129, `41AA0` 130). Such an address is valid for any retained object
/// record, including one whose actor was unlinked (`ObjectEntry::Static`); the ported-actor
/// switch below returns the same fields for the cases it supports.
pub fn subject_field_offset(prop: i32) -> Option<u16> {
    Some(match prop {
        1 => 0x34,
        2 => 0x38,
        3 => 0x3C,
        4 => 0x24,
        5 => 0x28,
        6 => 0x2C,
        7 => 0x54,
        8 => 0x58,
        9 => 0x5C,
        10 => 0x44,
        11 => 0x48,
        12 => 0x4C,
        18 => 0x134,
        27 => 0x160,
        28 => 0x15C,
        119 => 0x1C,
        129 => 0xDC,
        130 => 0xD8,
        _ => return None,
    })
}

/// Ops `0x0B` and `0x40`: the address of property `prop` of `actor` (`fn_00041898`).
pub fn property_address(world: &mut World, actor: usize, prop: i32) -> Result<Ptr, ActorError> {
    property_address_observed(
        world,
        actor,
        prop,
        crate::Site {
            actor,
            pc: 0,
            word: 0,
        },
        &mut crate::vm::Silent,
    )
}

/// Property address with the actual caller site and observed secondary-block allocation.
pub fn property_address_observed(
    world: &mut World,
    actor: usize,
    prop: i32,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<Ptr, ActorError> {
    let field = |offset: u16| Ok(Ptr::Field { actor, offset });
    match prop {
        // 0x000418D4..0x00041900.
        1 => field(0x34),
        2 => field(0x38),
        3 => field(0x3C),
        4 => field(0x24),
        5 => field(0x28),
        6 => field(0x2C),
        // 0x00041934.
        18 => field(0x134),
        // 41A50/41A54: address of the subject's current-record pointer.
        119 => field(0x1C),
        //41A40..41A4C: address of the sky rotation consumed by4BD50.
        118 => Ok(Ptr::Engine(EngineWord::W803F8)),
        // 0x0004193C..0x0004194C: the group mask [0xA4]; the store requests the pair-list rebuild
        // ([0x0007E530] = 1, read by the physics phase at 0x0003AF40).
        26 => {
            world.engine.pair_request = 1;
            field(0xA4)
        }
        // 0x00041950/41954: full-word field, without the pair-request side effect.
        27 => field(0x160),
        // 0x00041958.
        28 => field(0x15C),
        // 41960..41998: mutable fields in the current creation record; the +20 addition is
        // performed in the 41968 jump delay slot, just like the following coordinate cases.
        34..=38 => {
            let record = record_at(world, Subject::Actor(actor), 0x1C)?;
            let offset = match prop {
                34 => 0x20,
                35 => 0x1C,
                36 => 0x10,
                37 => 0x14,
                _ => 0x18,
            };
            Ok(Ptr::Dpsx(record.wrapping_add(offset)))
        }
        // 0x00041AB8..0x00041AC8: the second group mask [0x164], also with the rebuild request.
        133 => {
            world.engine.pair_request = 1;
            field(0x164)
        }
        // 0x00041ACC..0x00041ADC: third group mask, with the same rebuild request.
        134 => {
            world.engine.pair_request = 1;
            field(0x168)
        }
        // 4199C/419A8/419B4: address relative to the actual parameter-block owner.
        47 | 52 | 61 => {
            let extra = match prop {
                47 => 0,
                52 => 0x10,
                56 => 0x14,
                _ => 0x28,
            };
            parameter_pointer(world, Subject::Actor(actor), extra)
        }
        // 0x000419D0: the engine word [0x0007E45C].
        85 => Ok(Ptr::Engine(EngineWord::W7E45C)),
        // 0x00041AF0..0x00041AFC: the mutable engine word [0x0007F274].
        137 => Ok(Ptr::Engine(EngineWord::W7F274)),
        // 0x00041B3C..0x00041B44: the global word [0x0007E378].
        160 => Ok(Ptr::Engine(EngineWord::W7E378)),
        // 41C10..41C1C: address of the same word read by 42F68.
        178 => Ok(Ptr::Engine(EngineWord::W7F710)),
        // 41AE0..41AEC: the same word read by42984.
        135 => Ok(Ptr::Engine(EngineWord::W7E548)),
        // 41A58/41A68/41A78: subject-independent addresses of 7E100/7E104/7E108.
        122 => Ok(Ptr::Engine(EngineWord::W7E100)),
        123 => Ok(Ptr::Engine(EngineWord::W7E104)),
        124 => Ok(Ptr::Engine(EngineWord::W7E108)),
        // 41B90..41B9C: subject-independent global address; no constructor/read is performed.
        167 => Ok(Ptr::Engine(EngineWord::W7E460)),
        // 41BA0..41BA8: address in the retained current-memory owner.
        163 => Ok(Ptr::Initial(0x84860)),
        // 41C04: full flight-option word shared with getter176/42F38.
        176 => Ok(Ptr::Initial(0x84A8C)),
        // 419F8/41A04: full current-memory words, independent of the subject.
        113 => Ok(Ptr::Initial(0x84854)),
        114 => Ok(Ptr::Initial(0x84850)),
        // 419E0: the [84A7C] counter. Op 0xCC (40230) adds 0x1000 while it is at most 0x7FFF;
        // op 0xBE (4018C) subtracts 0x1000 from a nonzero value.
        111 => Ok(Ptr::Initial(0x84A7C)),
        // 41BBC..41BC8 returns the second UI context's actual +5C4 word.
        170 => Ok(Ptr::Engine(EngineWord::DialogueControl)),
        // 41AA8..41AB4: address of the same nullable object used by opcode109/getter131.
        131 => Ok(Ptr::Engine(EngineWord::Object7DCB0)),
        // 0x00041A98 /41AA0: current subject link and parent link.
        129 => field(0xDC),
        130 => field(0xD8),
        // 0x00041B00: fn_00039410, then [obj+0x144] + 0x1C.
        146 => {
            let sec = crate::initial_secondary::ensure_subject(world, actor, site, observer)?;
            Ok(Ptr::Heap(sec + 0x1C))
        }
        _ => unsupported(format!("property address {prop} (fn_00041898)")),
    }
}
