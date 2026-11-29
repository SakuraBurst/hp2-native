//! The lights of the map (task 015): the 32-byte light records `[0x000802B8]` (`[0x0007F3DC]` of
//! them), the light grid `[0x0007DFDC]` (two light indices per world cell), the base light and
//! color matrices of the world header, and the actors' light choice `fn_0003C29C` of the post phase.
//!
//! | Data / step | `US.GAM` | Here |
//! |---|---|---|
//! | light records and their count (the `DPSX` walk) | `0x00018B1C..0x00018B48` | [`Lights::records`] |
//! | light grid after the `0x00777666` marker word | `0x000187DC..0x00018818` | [`Lights::grid`] |
//! | base light matrix `[0x0007E354]` = world header `+0x58..+0x77`, base color matrix `[0x0007E334]` = `+0x78..+0x97` (level start, `fn_0001BECC`) | `0x0001BFA8..0x0001C034` | [`Lights::direction_base`], [`Lights::color_base`] |
//! | the two nearest lights of the 3 x 3 grid cells around the actor into `[obj+0x156]`, `[obj+0x157]` | `fn_0003C29C` (`0x0003C29C..0x0003C51C`) | [`choose`] |
//!
//! The light choice is simulation state: it runs in the post phase of every tick in which the actor
//! moved (`0x0003B614..0x0003B694`, [`crate::post`]) and only the actor draw reads its result.

use hp2_potter_static_world::dpsx::DpsxWorld;

use crate::effect_draw::NativeMarkTail;
use crate::natives::distance_squared_4ae7c;
use crate::world::World;
use crate::{ActorError, unsupported};

/// One light record in engine form (the words of `hp2_potter_static_world::dpsx::Light`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct LightRecord {
    /// `+0`, `+4`, `+8`.
    pub position: [i32; 3],
    /// The bytes `+0x10..+0x12`.
    pub color: [u8; 3],
    /// The byte `+0x13`.
    pub kind: u8,
    /// `+0x14`: the distance up to which the light is at full strength.
    pub inner: i32,
    /// `+0x18`: the range word (`((w & 1) + 2) << ((w >> 1) + 8)` is added to `inner`).
    pub range_word: i32,
    /// `+0x1C`: the factor of kind 2.
    pub factor: i32,
}

impl LightRecord {
    /// The distance at which the light reaches zero (`0x00020A90..0x00020AC0`).
    pub fn outer(&self) -> i32 {
        let w = self.range_word;
        ((w & 1) + 2)
            .wrapping_shl(((w >> 1) + 8) as u32 & 31)
            .wrapping_add(self.inner)
    }
}

/// The map's light data.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Lights {
    /// The light records, in table order.
    pub records: Vec<LightRecord>,
    /// The two light indices of every grid cell, row-major (`None` without the grid section).
    pub grid: Option<Vec<[u8; 2]>>,
    /// `[hdr+0x10]`: cells per row.
    pub width: u32,
    /// `[hdr+0x14]`: rows.
    pub height: u32,
    /// The base light (direction) matrix, row-major halfwords (world header `+0x58`).
    pub direction_base: [i16; 9],
    /// The base color matrix, row-major halfwords (world header `+0x78`).
    pub color_base: [i16; 9],
    /// `DPSX` offset of the first record (`[0x000802B8]`).
    pub table: u32,
}

fn halves(bytes: &[u8], at: usize) -> Result<[i16; 9], ActorError> {
    let mut out = [0i16; 9];
    for (k, o) in out.iter_mut().enumerate() {
        let b = bytes
            .get(at + 2 * k..at + 2 * k + 2)
            .ok_or_else(|| ActorError::Range("world header matrix".into()))?;
        *o = i16::from_le_bytes([
            b.first().copied().unwrap_or(0),
            b.get(1).copied().unwrap_or(0),
        ]);
    }
    Ok(out)
}

impl Lights {
    /// The light data of a decoded `DPSX` chunk.
    pub fn new(parsed: &DpsxWorld) -> Result<Self, ActorError> {
        let records = parsed
            .lights
            .iter()
            .map(|l| {
                let [x, y, z] = l.position();
                LightRecord {
                    position: [x, y, z],
                    color: l.color(),
                    kind: l.kind(),
                    inner: l.words[5] as i32,
                    range_word: l.words[6] as i32,
                    factor: l.words[7] as i32,
                }
            })
            .collect();
        let grid = parsed.light_grid.as_ref().map(|g| g.cells.clone());
        let h = &parsed.world_header_bytes;
        let table = parsed
            .lights
            .first()
            .map_or(Ok(0), |l| u32::try_from(l.range.start))
            .map_err(|_| ActorError::Range("light table offset".into()))?;
        Ok(Self {
            records,
            grid,
            width: parsed.grid.width,
            height: parsed.grid.height,
            direction_base: halves(h, 0x58)?,
            color_base: halves(h, 0x78)?,
            table,
        })
    }

    /// Light record `i` (an index outside the table is an error: the guest would read past it).
    pub fn record(&self, i: u8) -> Result<&LightRecord, ActorError> {
        self.records.get(usize::from(i)).ok_or_else(|| {
            ActorError::Range(format!(
                "light index {i} beyond the {} light records",
                self.records.len()
            ))
        })
    }
}

/// The three words `fn_0004AE7C` reads as the position of light `i`: `[0x000802B8] + 32 * i`. For an
/// index past the table (a grid cell's `0xFF`) these are the chunk words after it, as the guest
/// reads them (an error if one of them is a pointer word of the loader's walk).
fn position(
    world: &World,
    lights: &Lights,
    i: u8,
    tail: Option<&NativeMarkTail>,
) -> Result<[i32; 3], ActorError> {
    if let Some(r) = lights.records.get(usize::from(i)) {
        return Ok(r.position);
    }
    // 18B34 publishes the cursor even when18B24 reads a zero count. The grid chooser
    // does not check that count: its unchecked index still addresses subsequent DPSX data.
    // The legacy parsed view has no first record in this case; use the actual loader pointer.
    let table = if lights.records.is_empty() {
        world
            .engine
            .word(0x802B8)?
            .wrapping_sub(world.guest.dpsx_base)
    } else {
        lights.table
    };
    let at = table.wrapping_add(32 * u32::from(i));
    let mut p = [0i32; 3];
    for (k, w) in p.iter_mut().enumerate() {
        let o = at + 4 * k as u32;
        if o as usize + 4 > world.dpsx.len() {
            *w = past_dpsx_word(world, i, o, tail)? as i32;
            continue;
        }
        if world.relocations.contains_key(&o) {
            return unsupported(format!(
                "light {i} past the table reads the pointer word DPSX {o:#x} (fn_0004AE7C)"
            ));
        }
        *w = world.dpsx_u32(o)? as i32;
    }
    Ok(p)
}

/// A word `fn_0004AE7C` reads beyond the whole `DPSX` buffer. The persistent cell-mark
/// grid `[0x00080354]` and the supplied live native 1EC18 lighting-undo view are supported owners.
/// Native tail words require fully known lanes, including after world-light requests.
fn past_dpsx_word(
    world: &World,
    i: u8,
    offset: u32,
    tail: Option<&NativeMarkTail>,
) -> Result<u32, ActorError> {
    let guest = world.guest.dpsx_base.wrapping_add(offset);
    let marks = world.engine.word(0x0008_0354)?;
    let len = u32::try_from(world.static_cell_marks.len())
        .ok()
        .and_then(|n| n.checked_mul(2))
        .ok_or_else(|| ActorError::Range("cell-mark grid size".into()))?;
    let start = guest.wrapping_sub(marks);
    if guest < marks || start.checked_add(4).is_none_or(|end| end > len) || start % 2 != 0 {
        // The native loader's adjacent 1EC18 payload retains known source-written bytes.
        // Native frames commit the reached 1EF2C writes before supplying a later view.
        if let Some(tail) = tail
            && let Some(word) = tail.light_word(guest)?
        {
            return Ok(word);
        }
        return unsupported(format!(
            "light {i} past DPSX reads guest {guest:#x}, outside the cell-mark owner {marks:#x}+{len:#x} (fn_0004AE7C)"
        ));
    }
    let k = (start / 2) as usize;
    let low = world
        .static_cell_marks
        .get(k)
        .copied()
        .ok_or_else(|| ActorError::Range("cell-mark halfword".into()))?;
    let high = world
        .static_cell_marks
        .get(k + 1)
        .copied()
        .ok_or_else(|| ActorError::Range("cell-mark halfword".into()))?;
    Ok(u32::from(low) | (u32::from(high) << 16))
}

// Whether an out-of-DPSX position first fails beyond both supported allocations.
// Positions starting inside DPSX and fully owned tail positions keep the source path.
fn unowned_tail_position(
    world: &World,
    lights: &Lights,
    index: u8,
    tail: Option<&NativeMarkTail>,
) -> Result<bool, ActorError> {
    let table = if lights.records.is_empty() {
        world
            .engine
            .word(0x802B8)?
            .wrapping_sub(world.guest.dpsx_base)
    } else {
        lights.table
    };
    let at = table.wrapping_add(32 * u32::from(index));
    if (at as usize) < world.dpsx.len() {
        return Ok(false);
    }
    for lane in 0..3 {
        let offset = at.wrapping_add(4 * lane);
        if (offset as usize)
            .checked_add(4)
            .is_some_and(|end| end <= world.dpsx.len())
        {
            if world.relocations.contains_key(&offset) {
                return Ok(false);
            }
            continue;
        }
        let guest = world.guest.dpsx_base.wrapping_add(offset);
        let marks = world.engine.word(0x80354)?;
        let len = u32::try_from(world.static_cell_marks.len())
            .ok()
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(|| ActorError::Range("cell-mark grid size".into()))?;
        let start = guest.wrapping_sub(marks);
        if guest < marks || start.checked_add(4).is_none_or(|end| end > len) || start % 2 != 0 {
            if tail.is_some_and(|tail| {
                (0..4).all(|byte| tail.known_byte(guest.wrapping_add(byte)).is_some())
            }) {
                continue;
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// `fn_0004AE7C(light, obj+0x34)` for light `i`.
fn distance(
    world: &World,
    lights: &Lights,
    i: u8,
    pos: [i32; 3],
    tail: Option<&NativeMarkTail>,
) -> Result<i32, ActorError> {
    Ok(distance_squared_4ae7c(
        position(world, lights, i, tail)?,
        pos,
    ))
}

/// `fn_0003C29C` for actor `a`: the current lights' squared distances (`0x186A0000` for an empty
/// slot `0xFF`), then over the cells `x - 1 ..= x + 1`, `z - 1 ..= z + 1` (`x = [obj+0x34] >> 12`,
/// clamped to `0` and to `[hdr+0x10] - 1` / `[hdr+0x14] - 1` as the guest clamps them) the two
/// indices of each cell (`lb`, read back with `lbu`): an index already held is skipped; a nearer one
/// than the first slot moves the first slot to the second when the first was the nearer of the two,
/// a nearer one than the second replaces it (`0x0003C434..0x0003C4C0`). The result is stored back
/// into `[obj+0x156]`, `[obj+0x157]` (`0x0003C4E8`). For an entirely empty neighbourhood, or
/// ADR0041's single-real-light case with an unowned sentinel position, the unobservable
/// sentinel distance is not read; in-DPSX reads retain the source ordering.
pub fn choose(world: &mut World, a: usize) -> Result<(), ActorError> {
    choose_with_tail(world, a, None)
}

/// Source light choice with the native loader's live 1EC18 residual allocation.
/// Only known bytes of the current physical owner are read.
pub fn choose_with_tail(
    world: &mut World,
    a: usize,
    tail: Option<&NativeMarkTail>,
) -> Result<(), ActorError> {
    let lights = std::rc::Rc::clone(&world.lights);
    let Some(grid) = lights.grid.as_ref() else {
        return unsupported("light choice without the light grid (fn_0003C29C)");
    };
    let ac = world.actor(a)?;
    let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
    let x = pos[0] >> 12;
    let z = pos[2] >> 12;
    let held = [ac.obj.u8(0x156)?, ac.obj.u8(0x157)?];
    // The current lights: index (-1 for an empty slot) and squared distance.
    let mut slot = [(-1i32, 0x186A_0000i32); 2];
    for (s, h) in slot.iter_mut().zip(held) {
        if h != 0xFF {
            *s = (i32::from(h), distance(world, &lights, h, pos, tail)?);
        }
    }
    let (w, hgt) = (lights.width as i32, lights.height as i32);
    // 0x0003C360..0x0003C3C4: the bounds (sltu against the counts minus one).
    let x0 = if x > 0 { x - 1 } else { 0 };
    let x1 = if (x as u32) < (w - 1) as u32 {
        x + 1
    } else {
        w - 1
    };
    let z0 = if z > 0 { z - 1 } else { 0 };
    let z1 = if (z as u32) < (hgt - 1) as u32 {
        z + 1
    } else {
        hgt - 1
    };
    let mut candidates = Vec::new();
    for cx in x0..=x1 {
        for cz in z0..=z1 {
            // mult z * width, addu x, sll 1 (0x0003C400..0x0003C41C)
            let cell = cz.wrapping_mul(w).wrapping_add(cx);
            let pair = usize::try_from(cell)
                .ok()
                .and_then(|c| grid.get(c))
                .copied()
                .ok_or_else(|| ActorError::Range(format!("light grid cell {cell}")))?;
            candidates.extend(pair);
        }
    }
    // Empty held slots and an entirely empty neighbourhood keep both sentinel bytes.
    // Mixed neighbourhoods use the source competition except for ADR0041 below.
    if held == [0xFF; 2] && candidates.iter().all(|&index| index == 0xFF) {
        let ac = world.actor_mut(a)?;
        ac.obj.set_u8(0x156, 0xFF)?;
        ac.obj.set_u8(0x157, 0xFF)?;
        return Ok(());
    }
    // ADR0041: with one distinct real light, an unowned sentinel position can only
    // permute {real, FF}. The drawing path places that single light in the same row.
    let real = held
        .iter()
        .chain(&candidates)
        .copied()
        .find(|&index| index != 0xFF);
    let skip_unowned_ff = if let Some(real) = real {
        held.contains(&0xFF)
            && lights.records.get(usize::from(real)).is_some()
            && candidates.contains(&0xFF)
            && held
                .iter()
                .chain(&candidates)
                .all(|&index| index == 0xFF || index == real)
            && distance(world, &lights, real, pos, tail)? < 0x186A_0000
            && unowned_tail_position(world, &lights, 0xFF, tail)?
    } else {
        false
    };
    for idx in candidates {
        if idx == 0xFF && skip_unowned_ff {
            continue;
        }
        let i = i32::from(idx);
        if i == slot[0].0 || i == slot[1].0 {
            continue;
        }
        let d = distance(world, &lights, idx, pos, tail)?;
        if d < slot[0].1 {
            if slot[0].1 < slot[1].1 {
                slot[1] = slot[0];
            }
            slot[0] = (i, d);
        } else if d < slot[1].1 {
            slot[1] = (i, d);
        }
    }
    let ac = world.actor_mut(a)?;
    ac.obj.set_u8(0x156, slot[0].0 as u8)?;
    ac.obj.set_u8(0x157, slot[1].0 as u8)?;
    Ok(())
}

/// `fn_00039C88(obj, i)`: whether the object position lies in light `i`'s cube of half-size
/// [`LightRecord::outer`] (each axis `-r <= p - light <= r`, signed 32-bit comparisons in X, Y, Z
/// order). An index past the table reads the words after it, as [`position`] does; its range word
/// is not modelled and is an error.
fn in_cube_39c88(lights: &Lights, i: u32, pos: [i32; 3]) -> Result<bool, ActorError> {
    let index =
        u8::try_from(i).map_err(|_| ActorError::Range(format!("light index {i} beyond a byte")))?;
    let record = lights
        .records
        .get(usize::from(index))
        .ok_or_else(|| ActorError::Unsupported {
            what: format!(
                "fn_00039C88 light {i} past the {} records",
                lights.records.len()
            ),
            site: None,
        })?;
    let r = record.outer();
    let low = r.wrapping_neg();
    for (p, l) in pos.into_iter().zip(record.position) {
        let d = p.wrapping_sub(l);
        if r < d || d < low {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `0x0003B69C..0x0003B734`, the post phase without the light grid (`[0x0007DFDC] == 0`) or with
/// the position outside it: for slot `j` of `[obj+0x156]`, `[obj+0x157]`, a held light that
/// `in_cube_39c88` still accepts is kept; otherwise the slot becomes `0xFF` and the first index
/// below `[0x0007F3DC]` (reloaded every step) that differs from the other slot's current byte and
/// is accepted replaces it.
pub fn retain_or_search(world: &mut World, a: usize) -> Result<(), ActorError> {
    let lights = std::rc::Rc::clone(&world.lights);
    let ac = world.actor(a)?;
    let pos = [ac.obj.i32(0x34)?, ac.obj.i32(0x38)?, ac.obj.i32(0x3C)?];
    for j in 0..2u32 {
        let held = world.actor(a)?.obj.u8(0x156 + j)?;
        if held != 0xFF && in_cube_39c88(&lights, u32::from(held), pos)? {
            continue;
        }
        world.actor_mut(a)?.obj.set_u8(0x156 + j, 0xFF)?;
        let mut i = 0u32;
        while i < world.engine.word(0x0007_F3DC)? {
            let other = world.actor(a)?.obj.u8(0x156 + (j ^ 1))?;
            if i != u32::from(other) && in_cube_39c88(&lights, i, pos)? {
                world.actor_mut(a)?.obj.set_u8(0x156 + j, i as u8)?;
                break;
            }
            i += 1;
        }
    }
    Ok(())
}
