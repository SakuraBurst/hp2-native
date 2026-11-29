//! Convert actual scalar bytes to the existing runtime fields. Unknown mandatory inputs fail;
//! this conversion neither supplies prior-scene values nor runs any source initializer.
use super::*;
use crate::{
    engine_globals::Globals,
    frame_tail::TailState,
    initial_objects::GuestObjectLayout,
    input::{Edges, MapperOutput, Thresholds},
    value::Value,
    world::{CachedSubject, Engine, Property98State},
};

/// Explicit renderer/legacy boundaries outside the executed loader. They cannot replace any
/// reconstructed current, object, resource, input or scalar byte.
pub struct WorldInputs {
    /// Reached projection registers; the matrix scratch in Construction is not a full CP2 owner.
    pub screen: hp2_potter_static_world::draw::Screen,
    /// Existing static-renderer optional portal limit.
    pub portal_distance_limit: Option<i32>,
    /// Legacy interaction interface only; native calls require the retained LevelState/history.
    pub legacy_interaction: crate::interaction_state::InteractionState,
}

pub(super) struct Scalars {
    pub engine: Engine,
    pub player: Option<usize>,
    pub camera: Option<usize>,
    pub property: Property98State,
    pub random: u32,
    pub tail: TailState,
    pub pair_mask: u32,
}
impl Scalars {
    pub(super) const SPANS: &[(u32, u32)] = &[
        (0x7DF14, 4),
        (0x7DF94, 4),
        (0x7DF5C, 2),
        (0x7DF34, 4),
        (0x7DF10, 2),
        (0x7DF78, 4),
        (0x7DF74, 4),
        (0x7DF68, 4),
        (0x7DF98, 4),
        (0x7DF8C, 4),
        (0x7DF88, 4),
        (0x7DB0C, 4),
        (0x7DB14, 12),
        (0x7FBF8, 4),
        (0x7E45C, 4),
        (0x7DC64, 4),
        (0x7DCA0, 4),
        (0x7DCAC, 12),
        (0x7F1C8, 4),
        (0x7E554, 1),
        (0x7DCD4, 1),
        (0x7DC54, 2),
        (0x7F428, 4),
        (0x7E530, 4),
        (0x7D708, 12),
        (0x7E06C, 8),
        (0x7F7B8, 0x30),
        (0x7DB24, 8),
        (0x7F3C8, 4),
        (0x7E118, 4),
        (0x7E53C, 4),
        (0x7F788, 4),
        (0x7E514, 8),
        (0x8B904, 4),
        (0x7DC0C, 4),
    ];
    pub fn prepare(
        g: &Globals,
        pools: &Pools,
        level: &LevelState,
        exe: &Executable,
        input: &WorldInputs,
    ) -> Result<Self, ActorError> {
        let r = |a, w| g.read(0, a, w);
        let layout = GuestObjectLayout {
            primary_base: pools.report.primary,
            secondary_base: pools.report.secondary,
        };
        let object = |address| -> Result<Option<usize>, ActorError> {
            let raw = r(address, 4)?;
            if raw == 0 {
                return Ok(None);
            }
            let created = pools
                .initial
                .objects()
                .iter()
                .find(|o| layout.address(o.identity()).ok() == Some(raw & 0x1FFF_FFFF))
                .ok_or_else(|| {
                    error(format!(
                        "selector{address:X} points outside constructed objects: {raw:X}"
                    ))
                })?;
            pools
                .initial
                .world_object_index(created.identity())
                .map(Some)
        };
        let optional = |a| -> Result<Option<u32>, ActorError> {
            let bytes = g.bytes(a);
            if bytes == [None; 4] {
                Ok(None)
            } else {
                r(a, 4).map(Some)
            }
        };
        let accumulate = r(0x7E554, 1)?;
        if accumulate > 1 {
            return Err(error("unnormalized accumulator byte"));
        }
        // These are storage validations, never reconstructed native reads or journal entries.
        for (a, w, v) in [
            (0x7CCB6, 2, u32::from(level.next_owned_flag_id())),
            (0x7CCB8, 2, u32::from(level.flags_level_base())),
        ] {
            if g.bytes(a & !3)
                .get((a & 3) as usize)
                .copied()
                .flatten()
                .is_some()
                && r(a, w)? != v
            {
                return Err(error(format!("foreign LevelState scalar alias{a:X}")));
            }
        }
        Ok(Self {
            engine: Engine {
                mapper: MapperOutput {
                    pad: r(0x7DF14, 4)?,
                    actions: r(0x7DF94, 4)?,
                    angle: r(0x7DF5C, 2)? as u16,
                    magnitude: r(0x7DF34, 4)?,
                    camera_yaw: r(0x7DF10, 2)? as u16,
                    stick_x: r(0x7DF78, 4)?,
                    stick_y: r(0x7DF74, 4)?,
                    mode: r(0x7DF68, 4)?,
                },
                edges: Edges {
                    previous: r(0x7DF98, 4)?,
                    pressed: r(0x7DF8C, 4)?,
                    released: r(0x7DF88, 4)?,
                },
                camera_angles: [r(0x7DB0C, 2)? as u16, r(0x7DB0E, 2)? as u16],
                camera_eye: [
                    r(0x7DB14, 4)? as i32,
                    r(0x7DB18, 4)? as i32,
                    r(0x7DB1C, 4)? as i32,
                ],
                camera_view: None,
                tick_counter: r(0x7FBF8, 4)?,
                word_7e45c: Value::Int(r(0x7E45C, 4)? as i32),
                word_7dc64: r(0x7DC64, 4)?,
                ui_contexts: None,
                text_parameters: crate::startup_text::TextParameters::adopt_globals(g)?,
                sound_request: crate::startup_sound_request::Scratch::adopt_globals(g)?,
                object_7dcb0: object(0x7DCB0)?,
                object_7dcb4: object(0x7DCB4)?,
                // Native consumers require LevelState. No second progress-byte image is made.
                flags: Vec::new(),
                flags_level_base: level.flags_level_base(),
                flags_next_id: level.next_owned_flag_id(),
                words: Globals::new(),
                thresholds: Thresholds::from_executable(exe)?,
                accumulator: r(0x7F1C8, 4)?,
                accumulate: accumulate != 0,
                traversal_stamp: r(0x7DCD4, 1)? as u8,
                current_mark: r(0x7DC54, 2)? as u16,
                static_screen: input.screen,
                static_far: r(0x7F428, 4)? as i32,
                static_portal_distance_limit: input.portal_distance_limit,
                pair_request: r(0x7E530, 4)?,
            },
            player: object(0x7DCA0)?,
            camera: object(0x7DCAC)?,
            property: Property98State {
                cached_subject: prepare_cached_subject(r(0x7DB24, 4)?, |raw| {
                    pools
                        .initial
                        .objects()
                        .iter()
                        .find(|o| layout.address(o.identity()).ok() == Some(raw))
                        .map(|o| pools.initial.world_object_index(o.identity()))
                        .transpose()
                })?,
                word_7f3c8: optional(0x7F3C8)?,
                word_7e118: optional(0x7E118)?,
                word_7e53c: optional(0x7E53C)?,
                result_7f788: optional(0x7F788)?,
                word_7e514: optional(0x7E514)?,
                word_7e518: optional(0x7E518)?,
            },
            random: r(0x8B904, 4)?,
            tail: TailState {
                color_set: r(0x7DC0C, 4)?,
            },
            pair_mask: r(0x7DB28, 4)?,
        })
    }
    pub fn install_words(&mut self, mut globals: Globals) {
        for &(a, n) in Self::SPANS {
            globals.retire(a, n);
        }
        // Lists/free heads/counts/saved-next live in InitialState/World links; pair storage
        // lives in World.pairs. Loader scalars at these addresses are obsolete snapshots.
        for (address, bytes) in [
            (0x7DCB8, 16),
            (0x7E46C, 4),
            (0x7F430, 4),
            (0x7F3BC, 4),
            (0x7E524, 12),
        ] {
            globals.retire(address, bytes);
        }
        // Native counter/watchdog, current/progress, and UI already have their own owners.
        globals.retire(0x7FBF4, 4);
        globals.retire(0x7DFF8, 4);
        globals.retire(0x7CCB4, 6);
        globals.retire(crate::level_state::INITIAL_CURRENT_ADDRESS, 0xD00);
        self.engine.words = globals;
    }
}

pub(crate) fn restore_for_loading(
    world: &mut crate::world::World,
    level: &mut LevelState,
) -> Result<Globals, ActorError> {
    let mut globals = world.engine.words.share();
    let fields = [
        (0x7DB28, 4, world.pairs.mask),
        (0x8B904, 4, world.rand.seed),
        (0x7DC0C, 4, world.frame_tail.color_set),
        (
            0x7DCA0,
            4,
            optional_object_address(&world.guest.objects, world.player)?,
        ),
        (
            0x7DCAC,
            4,
            optional_object_address(&world.guest.objects, world.camera)?,
        ),
    ];
    for (address, width, value) in fields {
        globals.write(0, address, width, value)?;
    }
    // These source aliases have a unique typed owner. Retain every partial lane.
    let spans = [
        (0x7DF14, 4),
        (0x7DF94, 4),
        (0x7DF5C, 2),
        (0x7DF34, 4),
        (0x7DF10, 2),
        (0x7DF78, 4),
        (0x7DF74, 4),
        (0x7DF68, 4),
        (0x7DF98, 4),
        (0x7DF8C, 4),
        (0x7DF88, 4),
        (0x7DB0C, 4),
        (0x7DB14, 12),
        (0x7FBF8, 4),
        (0x7E45C, 4),
        (0x7DC64, 4),
        (0x7F1C8, 4),
        (0x7E554, 1),
        (0x7DCD4, 1),
        (0x7DC54, 2),
        (0x7F428, 4),
        (0x7E530, 4),
        (0x7E558, 0x5F4),
        (0x7EBCC, 0x5F4),
    ];
    let state = crate::startup_ui_owner::State {
        engine: &mut world.engine,
        level,
        vm_globals: &mut world.vmg,
        history: world.progress_history.as_mut(),
    };
    for (address, len) in spans {
        for offset in 0..len {
            // Optional byte validity is preserved. All addresses are fixed inside their typed span;
            // an unknown lane is left unknown, never replaced by zero or a previous scene mirror.
            if let Ok(byte) = state.read(0, address + offset, 1) {
                globals.write(0, address + offset, 1, byte)?;
            }
        }
    }
    world.engine.sound_request.restore_globals(&mut globals)?;
    world.engine.text_parameters.restore_globals(&mut globals)?;
    for offset in (0..0x400).step_by(4) {
        if let Ok(value) = world.vmg.value(offset) {
            globals.write(0, 0x7F7EC + offset, 4, world.guest_word(value)?)?;
        } else {
            for lane in 0..4 {
                if let Ok(byte) = world.vmg.u8(offset + lane) {
                    globals.write(0, 0x7F7EC + offset + lane, 1, u32::from(byte))?;
                }
            }
        }
    }
    restore_cached_subject(
        &mut globals,
        world.property_98.cached_subject,
        &world.guest.objects,
    )?;
    for (address, value) in [
        (0x7F3C8, world.property_98.word_7f3c8),
        (0x7E118, world.property_98.word_7e118),
        (0x7E53C, world.property_98.word_7e53c),
        (0x7F788, world.property_98.result_7f788),
        (0x7E514, world.property_98.word_7e514),
        (0x7E518, world.property_98.word_7e518),
    ] {
        if let Some(value) = value {
            globals.write(0, address, 4, value)?;
        }
    }
    Ok(globals)
}

// Ownership transfer after10160: stale handles become their actual guest bits. No source
// store is invented, and a lane absent in the pool must not expose an older scalar mirror.
pub(crate) fn retain_menu_pool_memory(
    world: &crate::world::World,
    globals: &mut Globals,
) -> Result<(), ActorError> {
    for (index, entry) in world.objects.iter().enumerate() {
        let block = match entry {
            crate::world::ObjectEntry::Ported(actor) => &world.actor(*actor)?.obj,
            crate::world::ObjectEntry::Static(block) => block,
            crate::world::ObjectEntry::Removed => continue,
        };
        let base = *world
            .guest
            .objects
            .get(index)
            .filter(|&&a| a != 0)
            .ok_or_else(|| error("retired pool guest coordinate"))?;
        retain_pool_block(globals, base, block, |v| world.guest_word(v))?;
    }
    Ok(())
}
fn retain_pool_block(
    globals: &mut Globals,
    base: u32,
    block: &crate::actor::Block,
    resolve: impl Fn(crate::value::Value) -> Result<u32, ActorError>,
) -> Result<(), ActorError> {
    let bytes = u32::try_from(block.len_bytes()).map_err(|_| error("retired pool size"))?;
    base.checked_add(bytes)
        .filter(|&end| end <= 0x200000)
        .ok_or_else(|| error("retired pool span"))?;
    globals.retire(base, bytes);
    for offset in (0..bytes).step_by(4) {
        if let Ok(value) = block.value(offset) {
            globals.write(0, base + offset, 4, resolve(value)?)?;
        } else {
            for lane in 0..4 {
                if let Ok(byte) = block.u8(offset + lane) {
                    globals.write(0, base + offset + lane, 1, u32::from(byte))?;
                }
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod menu_residue050 {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{
        actor::Block,
        value::{Ptr, Value},
    };
    #[test]
    fn pool_transfer_resolves_handles_and_keeps_unknown_lanes_unknown() {
        let mut block = Block::unknown(8, "retired pool transfer test");
        block.set_value(0, Value::Ptr(Ptr::Dpsx(0x20))).unwrap();
        block.set_u8(6, 0xAB).unwrap();
        let mut globals = Globals::new();
        globals.insert(0x104, 0xFFFFFFFF);
        retain_pool_block(&mut globals, 0x100, &block, |v| match v {
            Value::Ptr(Ptr::Dpsx(offset)) => Ok(0xC0000 + offset),
            _ => Err(error("unexpected test handle")),
        })
        .unwrap();
        assert_eq!(globals.get(&0x100), Some(0xC0020));
        assert_eq!(globals.bytes(0x104), [None, None, Some(0xAB), None]);
    }
}

// Unlike the mandatory player/camera selectors, 7DB24 is only an equality cache. Do not
// normalize KSEG bits: the source readers compare the entire word with the subject address.
fn prepare_cached_subject(
    raw: u32,
    resolve: impl FnOnce(u32) -> Result<Option<usize>, ActorError>,
) -> Result<CachedSubject, ActorError> {
    if raw == 0 {
        return Ok(CachedSubject::Empty);
    }
    Ok(resolve(raw)?.map_or(CachedSubject::Foreign(raw), CachedSubject::Object))
}

fn cached_subject_word(subject: CachedSubject, objects: &[u32]) -> Result<u32, ActorError> {
    match subject {
        CachedSubject::Empty => Ok(0),
        CachedSubject::Object(index) => objects
            .get(index)
            .copied()
            .ok_or_else(|| error("cached subject coordinate")),
        CachedSubject::Foreign(raw) => Ok(raw),
    }
}

fn restore_cached_subject(
    globals: &mut Globals,
    subject: CachedSubject,
    objects: &[u32],
) -> Result<(), ActorError> {
    globals.write(0, 0x7DB24, 4, cached_subject_word(subject, objects)?)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[test]
    fn cached_subject055_prepare_and_global_word_preserve_exact_bits() {
        let objects = [0x185500, 0x18565C];
        for (raw, expected) in [
            (0, CachedSubject::Empty),
            (0x18565C, CachedSubject::Object(1)),
            (0x123456, CachedSubject::Foreign(0x123456)),
            (0x80185500, CachedSubject::Foreign(0x80185500)),
        ] {
            let subject =
                prepare_cached_subject(raw, |v| Ok(objects.iter().position(|&p| p == v))).unwrap();
            assert_eq!(subject, expected);
            let mut globals = Globals::default();
            restore_cached_subject(&mut globals, subject, &objects).unwrap();
            assert_eq!(globals.read(0, 0x7DB24, 4).unwrap(), raw);
        }
        assert!(cached_subject_word(CachedSubject::Object(2), &objects).is_err());
    }
}

// Scalars::prepare represents a source-null selector as None; materialization stores MAX.
// Return that same source null during reload, rather than indexing a nonexistent actor.
fn optional_object_address(objects: &[u32], index: usize) -> Result<u32, ActorError> {
    if index == usize::MAX {
        return Ok(0);
    }
    objects
        .get(index)
        .copied()
        .ok_or_else(|| error("retained object selector outside pool"))
}
#[cfg(test)]
mod frontend_selector_tests {
    use super::*;
    #[test]
    fn absent_selectors_remain_null_and_stale_nonnull_handles_are_errors() {
        assert_eq!(optional_object_address(&[0x90000], usize::MAX), Ok(0));
        assert_eq!(optional_object_address(&[0x90000], 0), Ok(0x90000));
        assert!(matches!(
            optional_object_address(&[0x90000], 1),
            Err(ActorError::Range(_))
        ));
    }
}
