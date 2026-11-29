//! Resource-backed writers of the callback input at `0x7E000`.
//!
//! These two loader branches update the existing engine-word owner. Their inputs are checked
//! resource chunks, not relocated RAM snapshots. Allocation, archive read timing and the other
//! effects of the enclosing loader remain separate components.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::world::Engine;

/// Engine word read by the reached `0x1FA` callback handler.
pub const CALLBACK_WORD: u32 = 0x0007_E000;

/// Executes the 256 word stores of `43C24`, called by `3C14C` before `3BE18` constructors.
/// The caller supplies the actual VM-global owner and must keep it through the constructor/World
/// handoff. A short owner retains only the completed store prefix; this is not a RAM snapshot.
pub fn reset_vm_globals_43c24(
    globals: &mut crate::actor::Block,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    for index in 0..0x100u32 {
        let offset = index << 2;
        globals.set_u32(offset, 0)?;
        observe(Store {
            pc: 0x43C30,
            address: 0x7F7EC + offset,
            width: 4,
            value: 0,
        });
    }
    Ok(())
}

/// Executes `3C15C..3C1A0` after the constructors return, using their same VM-global owner.
/// `language` is the explicit selected-language word read at `3C160` from `802D0`; its menu
/// history is outside this component. Other values preserve the last word, as the source does.
pub fn write_vm_language_after_constructors(
    globals: &mut crate::actor::Block,
    language: u32,
    mut observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    let value = language.wrapping_shl(12);
    globals.set_u32(0x284, value)?;
    observe(Store {
        pc: 0x3C170,
        address: 0x7FA70,
        width: 4,
        value,
    });
    let value = match language {
        0 => 0xD000,
        1 => 0x2000,
        2 => 0x5000,
        _ => return Ok(()),
    };
    globals.set_u32(0x3FC, value)?;
    observe(Store {
        pc: 0x3C1A0,
        address: 0x7FBE8,
        width: 4,
        value,
    });
    Ok(())
}

fn word(bytes: &[u8], offset: usize, source: u32) -> Result<u32, ActorError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| ActorError::Range("loader global source offset".into()))?;
    let raw: [u8; 4] = bytes
        .get(offset..end)
        .and_then(|span| span.try_into().ok())
        .ok_or_else(|| {
            ActorError::Range(format!(
                "loader read at {source:#010x}: missing chunk word +{offset:#x}"
            ))
        })?;
    Ok(u32::from_le_bytes(raw))
}

fn store(engine: &mut Engine, pc: u32, value: u32, observer: &mut impl FnMut(Store)) -> Store {
    engine.words.insert(CALLBACK_WORD, value);
    let event = Store {
        pc,
        address: CALLBACK_WORD,
        width: 4,
        value,
    };
    observer(event);
    event
}

/// Applies the conditional TPSX writer `180B0` to the shared engine owner.
///
/// A header with neither bit 2 nor bit 4 performs no write and preserves any earlier value.
/// The branch delay slot advances four bytes; bit 2 selects another 32 bytes, otherwise 64.
pub fn write_tpsx_callback_word(
    engine: &mut Engine,
    chunk: &[u8],
    mut observer: impl FnMut(Store),
) -> Result<Option<Store>, ActorError> {
    let flags = word(chunk, 0, 0x18074)?;
    if flags & 0x14 == 0 {
        return Ok(None);
    }
    let offset = if flags & 4 != 0 { 36 } else { 68 };
    let value = word(chunk, offset, 0x180A4)?;
    Ok(Some(store(engine, 0x180B0, value, &mut observer)))
}

/// Applies the unconditional DPSX writer `182C0` from the second chunk word.
///
/// A failed resource read leaves the existing word and observer untouched.
pub fn write_dpsx_callback_word(
    engine: &mut Engine,
    chunk: &[u8],
    mut observer: impl FnMut(Store),
) -> Result<Store, ActorError> {
    // The preceding first-word read also has to exist before reaching the second read.
    word(chunk, 0, 0x182A8)?;
    let value = word(chunk, 4, 0x182B4)?;
    Ok(store(engine, 0x182C0, value, &mut observer))
}

/// Executes the unconditional fixed-field reset `0x38948..0x3895C` before the three byte clears.
/// The surrounding argument-dependent branches and helper 27904 are separate caller boundaries.
/// These stores use the same current-memory and engine owners as their subsequent consumers.
pub fn write_level_reset_fixed_fields(
    level: &mut crate::level_state::LevelState,
    engine: &mut crate::world::Engine,
    mut observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<(), crate::ActorError> {
    let memory = level
        .initial_memory_mut()
        .ok_or_else(|| crate::ActorError::Unsupported {
            what: "fixed level reset requires the shared current-memory owner".into(),
            site: None,
        })?;
    for (pc, address, width, value) in [
        (0x38948, 0x84A80, 4, 0x8000),
        (0x3894C, 0x84A7C, 4, 0x8000),
        (0x38950, 0x844D4, 2, 0),
        (0x38954, 0x844DC, 1, 0),
    ] {
        match width {
            1 => memory.write_current_u8(address, value as u8),
            2 => memory.write_current_u16(address, value as u16),
            _ => memory.write_current_u32(address, value),
        }
        .map_err(|error| crate::ActorError::Range(error.to_string()))?;
        observe(crate::effect_nodes::Store {
            pc,
            address,
            width,
            value,
        });
    }
    engine.words.insert(0x7E160, 0);
    observe(crate::effect_nodes::Store {
        pc: 0x3895C,
        address: 0x7E160,
        width: 4,
        value: 0,
    });
    Ok(())
}

/// Executes the two scene mask clears at the start of the pool setup (`3BFCC/3BFD4`).
/// Other globals, allocator calls and pool records belong to their concrete owners.
pub fn clear_initial_scene_masks(engine: &mut Engine, mut observe: impl FnMut(Store)) {
    for (pc, address) in [(0x0003_BFCC, 0x0008_03EC), (0x0003_BFD4, 0x0008_03E8)] {
        engine.words.insert(address, 0);
        observe(Store {
            pc,
            address,
            width: 4,
            value: 0,
        });
    }
}

/// Executes the three unconditional scene-counter clears at `35F30/35F38/35F40`.
///
/// The enclosing earlier scene transition is outside this component. Original BIOS-to-startup
/// observation proves these stores are the last writers before the first Burrow sweep; no later
/// reset or callback value is substituted here.
pub fn clear_preloader_scene_counters(engine: &mut Engine, mut observe: impl FnMut(Store)) {
    for (pc, address) in [(0x35F30, 0x7DF90), (0x35F38, 0x7DF80), (0x35F40, 0x7DF7C)] {
        engine.words.insert(address, 0);
        observe(Store {
            pc,
            address,
            width: 4,
            value: 0,
        });
    }
}

/// Completes frame-counter and unpaused reset stores at `10424/10478`, before loader entry.
/// The enclosing SDK/display/input initialization is an explicit earlier boundary.
pub fn clear_preloader_frame_state(engine: &mut Engine, mut observe: impl FnMut(Store)) {
    engine.tick_counter = 0;
    observe(PRELOADER_FRAME_STORES[0]);
    engine.words.insert(0x7DBD0, 0);
    observe(PRELOADER_FRAME_STORES[1]);
}

/// Selected unconditional caller stores before the state loader dispatched at1005C.
pub(crate) const PRELOADER_FRAME_STORES: [Store; 2] = [
    Store {
        pc: 0x10424,
        address: 0x7FBF8,
        width: 4,
        value: 0,
    },
    Store {
        pc: 0x10478,
        address: 0x7DBD0,
        width: 4,
        value: 0,
    },
];

/// Executes the constant accumulator seed at `100D0` after loader/constructor return.
/// This is the original eight-tick initial backlog, before the ordinary frame's loop bookkeeping.
pub fn seed_initial_tick_backlog(engine: &mut Engine, mut observe: impl FnMut(Store)) {
    engine.accumulator = 0x800;
    observe(Store {
        pc: 0x100D0,
        address: 0x7F1C8,
        width: 4,
        value: 0x800,
    });
}

/// Publishes the light-grid address written at `18804` when the checked DPSX walk reached it.
/// Absence performs no write: an earlier explicit reset remains responsible for that case.
pub fn write_dpsx_light_grid(
    engine: &mut Engine,
    parsed: &hp2_potter_static_world::dpsx::DpsxWorld,
    guest_base: u32,
    mut observe: impl FnMut(Store),
) -> Result<Option<Store>, ActorError> {
    let Some(grid) = &parsed.light_grid else {
        return Ok(None);
    };
    let offset = u32::try_from(grid.range.start)
        .map_err(|_| ActorError::Range("DPSX light-grid offset".into()))?;
    let value = guest_base
        .checked_add(offset)
        .ok_or_else(|| ActorError::Range("DPSX light-grid guest address".into()))?;
    let event = Store {
        pc: 0x18804,
        address: 0x7DFDC,
        width: 4,
        value,
    };
    engine.words.insert(event.address, value);
    observe(event);
    Ok(Some(event))
}

struct PreludeOwner<'a> {
    engine: &'a mut Engine,
    level: Option<&'a mut crate::level_state::LevelState>,
}
impl crate::startup_loader_prelude::Owner for PreludeOwner<'_> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        if !matches!(address, 0x7E54C | 0x7F1DC) {
            return Err(ActorError::Range(format!(
                "loader byte owner {address:#x} at {pc:#x}"
            )));
        }
        self.engine
            .words
            .read(pc, address, 1)
            .map(|value| value as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if address != 0x7DBB8 {
            return Err(ActorError::Range(format!(
                "loader word owner {address:#x} at {pc:#x}"
            )));
        }
        self.engine.words.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if pc == 0x17750 {
            let memory = self
                .level
                .as_mut()
                .and_then(|level| level.initial_memory_mut())
                .ok_or_else(|| {
                    ActorError::Range("loader progress requires actual current memory".into())
                })?;
            if width != 1 {
                return Err(ActorError::Range("loader progress source width".into()));
            }
            return memory
                .write_current_u8(address, value as u8)
                .map_err(|error| ActorError::Range(error.to_string()));
        }
        if !matches!(
            address,
            0x7E148
                | 0x7DB68
                | 0x7DB6C
                | 0x7F1DC
                | 0x7F3B8
                | 0x7E14C
                | 0x7E158
                | 0x7E159
                | 0x7E15A
                | 0x7E15C
                | 0x7E54C
                | 0x7DCD8
                | 0x7DCDC
        ) {
            return Err(ActorError::Range(format!(
                "loader scalar owner {address:#x} at {pc:#x}"
            )));
        }
        self.engine.words.write(pc, address, width, value)
    }
}

/// Applies the declared `17644` global prelude on the actual current-memory and engine owners.
/// Mode and four arguments belong to the enclosing scene transition; no mode is inferred here.
/// Progress uses current memory, and byte/halfword stores preserve unknown neighboring globals.
pub fn write_loader_prelude(
    engine: &mut Engine,
    level: &mut crate::level_state::LevelState,
    args: [u32; 4],
    observe: impl FnMut(Store),
) -> Result<(), ActorError> {
    crate::startup_loader_prelude::execute_prelude(
        &mut PreludeOwner {
            engine,
            level: Some(level),
        },
        args,
        observe,
    )
}

/// Selects the source font coordinates from the same mode and loader byte later read by camera/UI.
/// Resource pointer/texture table effects surrounding this selection are separate loader operations.
pub fn write_font_coordinates(
    engine: &mut Engine,
    observe: impl FnMut(Store),
) -> Result<hp2_potter_language_frame::text::FontVram, ActorError> {
    crate::startup_loader_prelude::execute_font_coordinates(
        &mut PreludeOwner {
            engine,
            level: None,
        },
        observe,
    )
}
