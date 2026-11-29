//! Temporary face texture swaps of the shared actor models (task 016): op `0x1FC` (`fn_00047D0C`)
//! writes texture records into the pool at the end of the texture table and points faces of the
//! running object's model at them; `fn_00039DC8` restores the faces at the start of every object
//! phase (`0x0003AC88`). The model is the one every object with the same `[obj+0xCC]` draws: in the
//! Burrow the hidden object `0x0019F674` swaps faces of model 7, which the player draws.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | the pool: the last 16 of the `n` records of the `TPSX` table, `[0x0007F27C] = n - 16` | `0x000180D4..0x000180EC` | [`Materials::new`] |
//! | op `0x1FC`: pop the record index (top, an integer) and the face (second, 20.12); the face's texture index and record are the reference | `0x00047D34..0x00047DA0` | [`swap`] |
//! | faces from that one to the model's last (`[model+0x54]`, the array `[model+0x58]` of 20-byte faces, texture index `+0x10`): those with the reference index, or whose record has the reference's texture page and CLUT and its second UV equal to one of the reference's four (`fn_00047C8C`) | `0x00047DA4..0x00047DE4`, `0x00047C8C..0x00047D08`, `0x00047FB4..0x00047FCC` | [`model_faces`], [`shares_corner`], [`swap_faces`] |
//! | per such face while `[0x0007E474] < 16`: the pool record `[0x0007F27C] + count` gets the new record's CLUT, its texture page (minus `0x20` when bit `0x40` is set), its U pairs `u0/u1`, `u2/u3` exchanged unless the face's own record has `u3 < u0`, its V pairs `v0/v1`, `v2/v3` exchanged unless `v3 < v2`; the undo entry `0x0007EB4C + 8 * count` = (the face's texture halfword, its index); count + 1; the face's index = the pool record | `0x00047DE8..0x00047FB0` | [`pool_record`], [`swap_faces`] |
//! | the undo: the entries from the last to the first write their index back, count = 0 | `fn_00039DC8` (`0x00039DC8..0x00039E10`) | [`Materials::undo`], [`undo`] |
//!
//! Engine form: a face is named by the `DPSX` offset of its texture halfword (the guest's undo
//! entry holds its address), the pool by record indices; nothing here holds a guest pointer. The
//! guest skips a face silently when the pool is full (`0x00047DF8 -> 0x00047FB4`); so does the
//! port. Indices outside the table or face array still stop with a typed error.

use std::collections::BTreeMap;
use std::rc::Rc;

use hp2_potter_static_world::tpsx::TextureRecord;

use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, unsupported};

/// Records in the pool (`0x00047DF4`: `sltiu 0x10`; the loader keeps 16 records for it).
pub const POOL_RECORDS: u32 = 16;

/// Bytes of a model face (`0x00047D60..0x00047D6C`: `face * 20`).
pub const FACE_BYTES: u32 = 20;

/// One undo entry (`0x0007EB4C + 8 * k`): the face's texture halfword and the index it held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Undo {
    /// `DPSX` offset of the face's texture halfword (`face + 0x10`).
    pub face: u32,
    /// The index it held before the swap.
    pub index: u16,
}

/// One face write of op `0x1FC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FaceWrite {
    /// `DPSX` offset of the face's texture halfword.
    pub face: u32,
    /// The index it held.
    pub old: u16,
    /// The pool record it points at now.
    pub new: u16,
    /// The record written into the pool.
    pub record: TextureRecord,
}

/// What the face swaps did, in order (for the frame report and comparisons with the reference).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum MaterialEvent {
    /// Op `0x1FC` of an actor.
    Swap {
        /// The actor.
        actor: usize,
        /// The model's `DPSX` header offset.
        model: u32,
        /// The popped face word (20.12).
        face: u32,
        /// The popped record index.
        record: u32,
        /// `[0x0007E474]` at the call.
        count: u32,
        /// The faces it changed.
        writes: Vec<FaceWrite>,
    },
    /// `fn_00039DC8` with a non-zero count: the entries it restored, in restore order.
    Undo {
        /// The undo entries, last first.
        restored: Vec<Undo>,
    },
}

/// The texture table as the face swaps see it and the swap state.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Materials {
    /// The `TPSX` records (`[0x00080358]`), pool records as read from the chunk.
    records: Rc<Vec<TextureRecord>>,
    /// `[0x0007F27C]`: the first pool record.
    pool_base: u32,
    /// The pool records written since the continuation (none: not written yet; the continuation
    /// point has no swap in effect, `[0x0007E474] == 0`, so no face refers to one).
    pool: Vec<Option<TextureRecord>>,
    /// Face texture halfwords that hold another index than the chunk (offset -> index).
    faces: BTreeMap<u32, u16>,
    /// The undo entries; their number is `[0x0007E474]`.
    undo: Vec<Undo>,
    /// The events since the last [`Materials::take_events`].
    events: Vec<MaterialEvent>,
    /// The adopted TPSX animation table (task 038), with its actual guest base.
    animation: Option<AnimationTable>,
}

/// The TPSX animation table bytes after `23D5C`, owned with the texture records they update.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct AnimationTable {
    /// Actual guest address of the first entry (`[0x0007CE30]`).
    pub base: u32,
    /// All table bytes, including the initialized frame-list pointers.
    pub bytes: Vec<u8>,
}

impl Materials {
    /// Pure snapshot of the source texture table, including completed pool and animation writes.
    /// Untouched pool cells retain their original resource bytes; a live face selecting an
    /// uninitialized pool cell must still be validated through`record` by its draw consumer.
    pub fn snapshot_records(&self) -> Vec<TextureRecord> {
        let mut records = (*self.records).clone();
        for (index, record) in self.pool.iter().enumerate() {
            if let Some(record) = record
                && let Some(cell) = records.get_mut(self.pool_base as usize + index)
            {
                *cell = *record;
            }
        }
        records
    }
    /// The table of `records` (the whole `TPSX` table, pool included) with no swap in effect.
    pub fn new(records: Rc<Vec<TextureRecord>>) -> Result<Self, ActorError> {
        let n = u32::try_from(records.len())
            .map_err(|_| ActorError::Range("texture record count".into()))?;
        let pool_base = n.checked_sub(POOL_RECORDS).ok_or_else(|| {
            ActorError::Range(format!(
                "{n} texture records: fewer than the {POOL_RECORDS} pool records (0x000180E4)"
            ))
        })?;
        Ok(Self {
            records,
            pool_base,
            pool: vec![None; POOL_RECORDS as usize],
            faces: BTreeMap::new(),
            undo: Vec::new(),
            events: Vec::new(),
            animation: None,
        })
    }

    /// Adopts the loader's initialized animation table once.
    pub fn adopt_animation(&mut self, base: u32, bytes: Vec<u8>) -> Result<(), ActorError> {
        if self.animation.is_some() {
            return Err(ActorError::Range(
                "texture animation table adopted twice".into(),
            ));
        }
        self.animation = Some(AnimationTable { base, bytes });
        Ok(())
    }

    /// The adopted animation table, if the level has one.
    pub fn animation(&self) -> Option<&AnimationTable> {
        self.animation.as_ref()
    }

    /// Reads `width` bytes at `address` of the adopted table, if it holds the whole access.
    pub fn animation_read(&self, address: u32, width: u8) -> Option<u32> {
        let table = self.animation.as_ref()?;
        let start = usize::try_from(address.checked_sub(table.base)?).ok()?;
        let bytes = table
            .bytes
            .get(start..start.checked_add(usize::from(width))?)?;
        Some(bytes.iter().rev().fold(0, |v, b| (v << 8) | u32::from(*b)))
    }

    /// Writes `width` bytes at `address` of the adopted table; `false` outside it.
    pub fn animation_write(&mut self, address: u32, width: u8, value: u32) -> bool {
        let Some(table) = self.animation.as_mut() else {
            return false;
        };
        let Some(start) = address
            .checked_sub(table.base)
            .and_then(|s| usize::try_from(s).ok())
        else {
            return false;
        };
        let Some(bytes) = start
            .checked_add(usize::from(width))
            .and_then(|end| table.bytes.get_mut(start..end))
        else {
            return false;
        };
        for (k, byte) in bytes.iter_mut().enumerate() {
            *byte = (value >> (8 * k)) as u8;
        }
        true
    }

    /// Reads `width` bytes at `offset` of non-pool texture record `index` as the table holds it.
    pub fn record_bytes(&self, index: u32, offset: u32, width: u8) -> Result<u32, ActorError> {
        let record = self.record(index)?;
        let mut value = 0u32;
        for k in 0..u32::from(width) {
            let at = offset + k;
            let word = record
                .words
                .get((at / 4) as usize)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("texture record byte {at}")))?;
            value |= ((word >> (8 * (at % 4))) & 0xFF) << (8 * k);
        }
        Ok(value)
    }

    /// Writes `width` bytes at `offset` of non-pool texture record `index` (texture animation).
    pub fn write_record_bytes(
        &mut self,
        index: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), ActorError> {
        if index
            .checked_sub(self.pool_base)
            .is_some_and(|k| k < POOL_RECORDS)
        {
            return Err(ActorError::Unsupported {
                what: format!("texture animation write into swap-pool record {index}"),
                site: None,
            });
        }
        let records = Rc::make_mut(&mut self.records);
        let record = records
            .get_mut(index as usize)
            .ok_or_else(|| ActorError::Range(format!("texture record {index} beyond the table")))?;
        for k in 0..u32::from(width) {
            let at = offset + k;
            let word = record
                .words
                .get_mut((at / 4) as usize)
                .ok_or_else(|| ActorError::Range(format!("texture record byte {at}")))?;
            let shift = 8 * (at % 4);
            *word = (*word & !(0xFF << shift)) | (((value >> (8 * k)) & 0xFF) << shift);
        }
        Ok(())
    }

    /// `[0x0007F27C]`.
    pub fn pool_base(&self) -> u32 {
        self.pool_base
    }

    /// `[0x0007E474]`.
    pub fn count(&self) -> u32 {
        self.undo.len() as u32
    }

    /// The undo entries in swap order.
    pub fn undo_entries(&self) -> &[Undo] {
        &self.undo
    }

    /// The faces whose texture index differs from the chunk (offset of the halfword -> index).
    pub fn swapped(&self) -> &BTreeMap<u32, u16> {
        &self.faces
    }

    /// The pool records written since the continuation.
    pub fn pool(&self) -> &[Option<TextureRecord>] {
        &self.pool
    }

    /// Number of records of the table.
    pub fn len(&self) -> usize {
        self.records.len()
    }

    /// Whether the table has no records (never: [`Materials::new`] needs the pool).
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Texture record `index` as the table holds it now.
    pub fn record(&self, index: u32) -> Result<TextureRecord, ActorError> {
        if let Some(k) = index.checked_sub(self.pool_base)
            && k < POOL_RECORDS
        {
            return self.pool.get(k as usize).copied().flatten().ok_or_else(|| {
                ActorError::Range(format!(
                    "pool texture record {index} read before a swap wrote it"
                ))
            });
        }
        self.records.get(index as usize).copied().ok_or_else(|| {
            ActorError::Range(format!(
                "texture record {index} beyond the {} records",
                self.records.len()
            ))
        })
    }

    /// The texture index of the face whose halfword is at `face` and holds `chunk` in the chunk.
    pub fn face_texture(&self, face: u32, chunk: u16) -> u16 {
        self.faces.get(&face).copied().unwrap_or(chunk)
    }

    /// The events since the last [`Materials::take_events`] (the frame takes them at its start
    /// and end).
    pub fn events(&self) -> &[MaterialEvent] {
        &self.events
    }

    /// The events since the last call.
    pub fn take_events(&mut self) -> Vec<MaterialEvent> {
        std::mem::take(&mut self.events)
    }

    /// Sets the face at `face` (chunk index `chunk`) to `index`.
    fn set_face(&mut self, face: u32, chunk: u16, index: u16) {
        if index == chunk {
            self.faces.remove(&face);
        } else {
            self.faces.insert(face, index);
        }
    }

    /// Declared verification input (component tests only): puts `record` into pool slot `index`
    /// and points the face at `face` (chunk index `chunk`) at it, as a swap of unported code would.
    pub fn set_external(
        &mut self,
        face: u32,
        chunk: u16,
        index: u16,
        record: TextureRecord,
    ) -> Result<(), ActorError> {
        let k = u32::from(index)
            .checked_sub(self.pool_base)
            .filter(|k| *k < POOL_RECORDS)
            .ok_or_else(|| ActorError::Range(format!("{index} is not a pool record")))?;
        if let Some(p) = self.pool.get_mut(k as usize) {
            *p = Some(record);
        }
        self.set_face(face, chunk, index);
        Ok(())
    }
}

/// One face as op `0x1FC` reads it: the `DPSX` offset of its texture halfword and the index the
/// chunk holds there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FaceSlot {
    /// `DPSX` offset of `face + 0x10`.
    pub at: u32,
    /// The chunk's index.
    pub chunk: u16,
}

/// The faces of the model whose header is at `DPSX` offset `header`: `[model+0x54]` faces of
/// [`FACE_BYTES`] at `[model+0x58]` (a pointer the loader relocates).
pub fn model_faces(world: &World, header: u32) -> Result<Vec<FaceSlot>, ActorError> {
    let count = world.dpsx_u32(header + 0x54)?;
    let Some(Ptr::Dpsx(faces)) = world.dpsx_ptr(header + 0x58)? else {
        return Err(ActorError::Range(format!(
            "model {header:#x}: no face array at +0x58"
        )));
    };
    let end = u64::from(faces) + u64::from(count) * u64::from(FACE_BYTES);
    if end > world.dpsx.len() as u64 {
        return Err(ActorError::Range(format!(
            "model {header:#x}: {count} faces beyond the chunk"
        )));
    }
    (0..count)
        .map(|f| {
            let at = faces + FACE_BYTES * f + 0x10;
            Ok(FaceSlot {
                at,
                chunk: world.dpsx_i16(at)? as u16,
            })
        })
        .collect()
}

/// `fn_00047C8C(a, b)`: whether record `a` has the texture page and CLUT of `b` and its second
/// UV equals one of `b`'s four.
pub fn shares_corner(a: &TextureRecord, b: &TextureRecord) -> bool {
    if a.tpage() != b.tpage() || a.clut() != b.clut() {
        return false;
    }
    let x = a.uv1();
    x == b.uv1() || x == b.uv0() || x == b.uv3() || x == b.uv2()
}

fn byte(r: &TextureRecord, k: usize) -> u8 {
    let w = r.words.get(k / 4).copied().unwrap_or(0);
    (w >> (8 * (k % 4))) as u8
}

fn set_byte(r: &mut TextureRecord, k: usize, v: u8) {
    if let Some(w) = r.words.get_mut(k / 4) {
        let sh = 8 * (k % 4);
        *w = (*w & !(0xFF << sh)) | (u32::from(v) << sh);
    }
}

/// The pool record of `new` for a face whose own record is `own` (`0x00047E00..0x00047F38`).
pub fn pool_record(new: &TextureRecord, own: &TextureRecord) -> TextureRecord {
    // 0x00047E28: the CLUT halfword; 0x00047E2C..0x00047E48: the texture page, its
    // semi-transparency bits lowered by 0x20 when bit 0x40 is set.
    let tpage = new.tpage();
    let tpage = if tpage & 0x40 != 0 {
        tpage.wrapping_sub(0x20)
    } else {
        tpage
    };
    let mut out = TextureRecord {
        words: [u32::from(new.clut()) << 16, u32::from(tpage) << 16, 0],
    };
    // 0x00047E4C..0x00047EC0: U of corners 0..3 (bytes 0, 4, 8, 10), kept when the face's own
    // record has u3 < u0, else the pairs exchanged.
    let u = if byte(own, 10) < byte(own, 0) {
        [0, 4, 8, 10]
    } else {
        [4, 0, 10, 8]
    };
    // 0x00047EC4..0x00047F38: V (bytes 1, 5, 9, 11), kept when v3 < v2.
    let v = if byte(own, 11) < byte(own, 9) {
        [1, 5, 9, 11]
    } else {
        [5, 1, 11, 9]
    };
    for (to, from) in [0usize, 4, 8, 10].into_iter().zip(u) {
        set_byte(&mut out, to, byte(new, from));
    }
    for (to, from) in [1usize, 5, 9, 11].into_iter().zip(v) {
        set_byte(&mut out, to, byte(new, from));
    }
    out
}

/// The loop of `fn_00047D0C` over `faces` from `first` with the new record `record`: the core of
/// op `0x1FC`. Returns the faces it changed.
pub fn swap_faces(
    m: &mut Materials,
    faces: &[FaceSlot],
    first: u32,
    record: u32,
) -> Result<Vec<FaceWrite>, ActorError> {
    let Some(target) = faces.get(first as usize) else {
        return Err(ActorError::Range(format!(
            "op 0x1FC: face {first} of a model with {} faces (the guest reads beyond the array, \
             0x00047D74)",
            faces.len()
        )));
    };
    // The guest reads the new record through its pointer at every write (0x00047E08..0x00047F38):
    // a pool record as the new one would change under the loop.
    if record
        .checked_sub(m.pool_base)
        .is_some_and(|k| k < POOL_RECORDS)
    {
        return unsupported(format!(
            "op 0x1FC with the pool record {record} as the new record (0x00047D8C)"
        ));
    }
    let new = m.record(record)?;
    let reference_index = m.face_texture(target.at, target.chunk);
    let reference = m.record(u32::from(reference_index))?;
    let mut writes = Vec::new();
    for slot in faces.iter().skip(first as usize) {
        let cur = m.face_texture(slot.at, slot.chunk);
        let own = m.record(u32::from(cur))?;
        if cur != reference_index && !shares_corner(&own, &reference) {
            continue;
        }
        let k = m.count();
        if k >= POOL_RECORDS {
            continue;
        }
        let index = u16::try_from(m.pool_base + k)
            .map_err(|_| ActorError::Range(format!("pool record {}", m.pool_base + k)))?;
        let rec = pool_record(&new, &own);
        if let Some(p) = m.pool.get_mut(k as usize) {
            *p = Some(rec);
        }
        m.undo.push(Undo {
            face: slot.at,
            index: cur,
        });
        m.set_face(slot.at, slot.chunk, index);
        writes.push(FaceWrite {
            face: slot.at,
            old: cur,
            new: index,
            record: rec,
        });
    }
    Ok(writes)
}

/// `fn_00047D0C` for actor `actor` with the model at `model` and the two popped words.
pub fn swap_model(
    world: &mut World,
    actor: usize,
    model: u32,
    face: u32,
    record: u32,
) -> Result<(), ActorError> {
    let faces = model_faces(world, model)?;
    let count = world.materials.count();
    let writes = swap_faces(&mut world.materials, &faces, face >> 12, record)?;
    world.materials.events.push(MaterialEvent::Swap {
        actor,
        model,
        face,
        record,
        count,
        writes,
    });
    Ok(())
}

/// Op `0x1FC` (`fn_00047D0C`) for actor `a`: pops the record index (top) and the face (second),
/// then swaps on the model `[obj+0xCC]`.
pub fn swap(world: &mut World, a: usize) -> Result<(), ActorError> {
    let record = world.pop(a)?.int("face swap record")? as u32;
    let face = world.pop(a)?.int("face swap face")? as u32;
    let model = match world.actor(a)?.obj.value(0xCC)? {
        Value::Int(0) => return unsupported("op 0x1FC without a model [obj+0xCC] (0x00047D38)"),
        v => match world.as_ptr(v, "model")? {
            Ptr::Dpsx(h) => h,
            p => return Err(ActorError::Kind(format!("model {p:?}"))),
        },
    };
    swap_model(world, a, model, face, record)
}

impl Materials {
    /// The core of `fn_00039DC8`: every entry from the last to the first writes its index back,
    /// count = 0. Returns the entries in restore order.
    pub fn undo(
        &mut self,
        chunk: &dyn Fn(u32) -> Result<u16, ActorError>,
    ) -> Result<Vec<Undo>, ActorError> {
        self.undo_observed(chunk, &mut |_| {})
    }

    /// Restores each face in reverse order and observes only completed halfword writes.
    /// On a failed chunk access, earlier face writes remain and the original count is retained:
    /// `0x00039E08` clears it only after the complete loop.
    pub fn undo_observed(
        &mut self,
        chunk: &dyn Fn(u32) -> Result<u16, ActorError>,
        observer: &mut dyn FnMut(Undo),
    ) -> Result<Vec<Undo>, ActorError> {
        let mut restored = Vec::with_capacity(self.undo.len());
        for index in (0..self.undo.len()).rev() {
            let entry = self
                .undo
                .get(index)
                .copied()
                .ok_or_else(|| ActorError::Range("material undo entry disappeared".into()))?;
            self.set_face(entry.face, chunk(entry.face)?, entry.index);
            observer(entry);
            restored.push(entry);
        }
        self.undo.clear();
        Ok(restored)
    }
}

/// `fn_00039DC8` at the start of the object phase (`0x0003AC88`).
pub fn undo(world: &mut World) -> Result<(), ActorError> {
    undo_observed(world, &mut |_| {})
}

/// The same undo, including the unconditional count clear, with actual guest stores.
pub fn undo_observed(
    world: &mut World,
    observer: &mut dyn FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    let dpsx = &world.dpsx;
    let chunk = |at: u32| -> Result<u16, ActorError> {
        let o = at as usize;
        match (dpsx.get(o), dpsx.get(o + 1)) {
            (Some(&lo), Some(&hi)) => Ok(u16::from_le_bytes([lo, hi])),
            _ => Err(ActorError::Range(format!(
                "face halfword {at:#x} beyond the chunk"
            ))),
        }
    };
    let dpsx_base = world.guest.dpsx_base;
    let restored = world.materials.undo_observed(&chunk, &mut |entry| {
        observer(crate::effect_nodes::Store {
            pc: 0x0003_9E00,
            address: dpsx_base.wrapping_add(entry.face),
            width: 2,
            value: u32::from(entry.index),
        });
    })?;
    observer(crate::effect_nodes::Store {
        pc: 0x0003_9E08,
        address: 0x0007_E474,
        width: 4,
        value: 0,
    });
    if !restored.is_empty() {
        world
            .materials
            .events
            .push(MaterialEvent::Undo { restored });
    }
    Ok(())
}
