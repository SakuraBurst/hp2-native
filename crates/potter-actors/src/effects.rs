//! The record lists behind op `0x1A4` (task 017): a pool of 0x44-byte records with an active and a
//! free list, the constructor that fills a record from a descriptor node, the per-tick update that
//! moves, fades and recycles the records, and the owner unlink of an actor's removal.
//!
//! What the records are for is established only as far as the code shows it: the frame draw's
//! consumer `fn_00055D10` (called at `0x00028DE4`) walks the active list (`0x00055F48`) and copies
//! `+0x31..+0x33` into GPU packets (`0x00056398..0x000563C4`) linked into the ordering table
//! (`0x00056488..0x0005649C`), so they are graphics records. The consumer writes no record (task 017
//! store census) and is not ported here. Earlier tasks called this path a sound module
//! (`SoundRequest::Position`); nothing in the code supports that.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | op `0x1A4`: pop four words; the deepest is a descriptor node, its `+0x10` the descriptor; the other three the position | `fn_000553D0` (table word `0x000705F8`) | [`op_1a4`] |
//! | velocity from the descriptor, random parts when its flag `0x40000000` is set | `fn_00054070` | [`Effects::request`] |
//! | constructor: one `rand()`, take the free head, fill the record, link it at the active head | `fn_00053B4C` | [`Effects::create`] |
//! | update after the post phase of every tick: recycle at life 0, owner group filter, motion, fades, cycles | `fn_0005588C` (`0x00028BF0`) | [`Effects::update`] |
//! | op `0x164`: recycle every active record of the actor's object | `fn_000557F8` (table word `0x000704F8`) | [`Effects::recycle_owner_observed`] |
//! | owner unlink at an actor's removal (the callee `fn_00053A5C` is an empty function) | `fn_00053A64` (`0x0003A114`) | [`Effects::unlink_owner`] |
//! | pool: `[0x0007DFF0]` records of 0x44 bytes (base `[0x0007DA38]`), all on the free list (level load; not reached from the continuation, checked synthetically) | `fn_00053948` | [`Pool::new`] |
//!
//! Lists: active head `[0x0007DA3C]`, free head `[0x0007DA40]`; a record's `+0x00` is the next and
//! `+0x04` the previous record of its list. Here they are record indices; the guest addresses exist
//! only in [`Pool::from_guest`] / [`Pool::to_guest`] (continuation input, comparisons).
//!
//! Descriptor nodes: 0x30 nodes of 0x54 bytes at `0x00070938` (`fn_000539D0`), taken by
//! `fn_00053AB0` from a 0x44-byte template at `0x0007DA44` and changed by the descriptor ops of the
//! group before a script uses them. They, their two lists, the template and the descriptor ops that
//! object `0x0019FC24` runs are [`crate::effect_nodes`] (task 019); the allocation `fn_00053AB0` is not
//! ported. The owner-relative request `fn_000543B8` of ops `0x1A3`/`0x1A7` is
//! [`crate::effect_relative`] (task 019), the VM glue of those ops [`op_1a3`], [`op_1a7`] and
//! [`descriptor_op`].
//!
//! Covered are the variants the movement window of task 017 reaches (its reference trace counts
//! both directions of every branch); within them a direction the
//! window does not take but that only clamps or ends a record (a channel sum of `0xFF` or more,
//! `+0x38` at or below `-step`) is ported from the instructions and checked synthetically. Not
//! covered (an error names the instruction): the owner's
//! heading of flag `0x8000` (`0x00053D98`) and random hold of `+0x35` (`0x00053F68`);
//! in the update the owner group filter of
//! `[0x000803E4] != 0` (`0x00055910`). Task048 supplies the live owner-position callback for
//! record flag `0x40000` (`0x00055978`); standalone updates without that owner still reject it.
//! The explicit shared-LCG update also covers nonzero spread
//! (`55A50/55A90`), with X committed before the second call. Task036 adds signed-byte acceleration
//! with wrapping halfword velocity and the original hold countdown before fading.
//! ADR 0049 covers an exhausted pool (`53BA4`: one `rand()`, no record) and the last free
//! allocation (`5402C`: the unobserved zero store to guest address 4 is dropped).

use crate::math::{Lcg, Logged};
use crate::value::Value;
use crate::world::World;
use crate::{ActorError, unsupported};

/// Bytes of one record (`fn_00053948`: `count * 0x44`, step `0x000539BC`).
pub const RECORD_BYTES: usize = 0x44;
/// Guest address of the first descriptor node (`fn_000539D0`).
pub const NODE_BASE: u32 = 0x0007_0938;
/// Bytes of one descriptor node.
pub const NODE_BYTES: u32 = 0x54;
/// Number of descriptor nodes (`0x00053A18`).
pub const NODE_COUNT: u32 = 0x30;
/// Bytes of a descriptor: the node from `+0x10` (what `fn_00053B4C` reads, `+0x00..+0x43`).
pub const DESCRIPTOR_BYTES: usize = 0x44;

/// Flag of `fn_00054070`: random parts of the velocity (`0x0005409C`).
pub const FLAG_RANDOM_VELOCITY: u32 = 0x4000_0000;
/// Descriptor flag: random channel bytes (`0x00053C94`).
pub const FLAG_RANDOM_CHANNELS: u32 = 0x2000_0000;
/// Record flag set by the constructor when the record moves (`0x00053C34`), read by the update.
pub const FLAG_MOVES: u32 = 0x1000_0000;
/// Record flag: the velocity changes by `+0x2E..+0x30` each tick (`0x000559E8`).
pub const FLAG_ACCELERATES: u32 = 0x0800_0000;
/// Record flag: the channel bytes change by `+0x34..+0x36` each tick (`0x00055B6C`).
pub const FLAG_FADES: u32 = 0x0400_0000;
/// Record flag: the position follows the owner (`0x00055960`).
pub const FLAG_FOLLOWS_OWNER: u32 = 0x0004_0000;
/// Record flag: the velocity is added once at creation (`0x00053C44`).
pub const FLAG_OFFSET_ONCE: u32 = 0x0002_0000;
/// Descriptor flag: skip automatically setting MOVES (`0x00053C04`); an existing MOVES remains.
pub const FLAG_STILL: u32 = 0x0000_0800;
/// Descriptor flag: the record takes the owner's halfword `+0x28` as `+0x3C` (`0x00053D8C`).
pub const FLAG_OWNER_HEADING: u32 = 0x0000_8000;
/// Descriptor flag: no random start of the cycle (`0x00053EB8`).
pub const FLAG_NO_CYCLE_START: u32 = 0x0000_2000;

/// The 0x44 descriptor bytes the constructor reads (`node + 0x10`), as the guest holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Descriptor(pub [u8; DESCRIPTOR_BYTES]);

impl Descriptor {
    /// The descriptor of a node's 0x54 bytes.
    pub fn of_node(node: &[u8]) -> Result<Self, ActorError> {
        let b = node
            .get(0x10..0x10 + DESCRIPTOR_BYTES)
            .ok_or_else(|| ActorError::Range(format!("descriptor node of {} bytes", node.len())))?;
        let mut d = [0u8; DESCRIPTOR_BYTES];
        d.copy_from_slice(b);
        Ok(Descriptor(d))
    }

    /// The byte at descriptor offset `o` (0 beyond the descriptor).
    pub fn u8(&self, o: usize) -> u8 {
        self.0.get(o).copied().unwrap_or(0)
    }

    /// The little-endian halfword at descriptor offset `o`.
    pub fn u16(&self, o: usize) -> u16 {
        u16::from_le_bytes([self.u8(o), self.u8(o + 1)])
    }

    /// The little-endian word at descriptor offset `o`.
    pub fn u32(&self, o: usize) -> u32 {
        u32::from_le_bytes([self.u8(o), self.u8(o + 1), self.u8(o + 2), self.u8(o + 3)])
    }

    /// `+0x40`: the flags word the record starts with.
    pub fn flags(&self) -> u32 {
        self.u32(0x40)
    }
}

/// The owner word `+0x08` of a record.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Owner {
    /// No owner (0).
    #[default]
    None,
    /// An object of the object table (index).
    Object(usize),
    /// A word of a free record that is no object of the list: memory content from before the record
    /// was first used, or the owner of a record recycled before its owner left the list. Nothing reads
    /// it; the constructor overwrites it. An active record with such a word is an error.
    Stale(u32),
}

/// One record. Field names follow what the ported code does with them; the consumer's use of the
/// fields is not established.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Record {
    /// `+0x00`: the next record of its list.
    pub next: Option<u16>,
    /// `+0x04`: the previous record of its list.
    pub prev: Option<u16>,
    /// `+0x08`: the object that created it, cleared by the owner unlink.
    pub owner: Owner,
    /// `+0x0C..+0x13`: descriptor `+0x00..+0x07`, copied.
    pub source: [u32; 2],
    /// `+0x14`: descriptor `+0x40` and the flags the constructor adds.
    pub flags: u32,
    /// `+0x18..+0x23`: the position (the three popped words of op `0x1A4`).
    pub position: [i32; 3],
    /// `+0x24`: descriptor halfword `+0x3E` (the amplitude of the random spread of `x` and `z`).
    pub spread: u32,
    /// `+0x28..+0x2D`: added to the position each tick when [`FLAG_MOVES`] is set.
    pub velocity: [i16; 3],
    /// `+0x2E..+0x30`: added to the velocity each tick when [`FLAG_ACCELERATES`] is set.
    pub acceleration: [i8; 3],
    /// `+0x31..+0x33`: the bytes the consumer copies into its packets.
    pub channels: [u8; 3],
    /// `+0x34..+0x36`: added to the channels each tick when [`FLAG_FADES`] is set.
    pub channel_steps: [i8; 3],
    /// `+0x37`: ticks left; 0 recycles the record at the next update, `0xFF` never counts down.
    pub life: u8,
    /// `+0x38`.
    pub h38: u16,
    /// `+0x3A`: added to `+0x38` each tick; the record dies when `+0x38` falls to `-step` or below.
    pub h38_step: i16,
    /// `+0x3C`.
    pub h3c: u16,
    /// `+0x3E`: added to `+0x3C` each tick (12 bits kept).
    pub h3c_step: i16,
    /// `+0x40`: ticks before the channel steps start.
    pub hold: u8,
    /// `+0x41`: a counter that runs from 0 to `(flags & 7) - 1`.
    pub cycle: u8,
    /// `+0x42..+0x43`: never written by the ported functions (kept from the continuation).
    pub tail: [u8; 2],
}

mod reset;

/// The record pool and its two lists.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Pool {
    /// The records in pool order (guest address `base + 0x44 * index`).
    pub records: Vec<Record>,
    /// `[0x0007DA3C]`: the first active record.
    pub active: Option<u16>,
    /// `[0x0007DA40]`: the first free record.
    pub free: Option<u16>,
    // None is the explicit fully known synthetic/continuation input. Native reset tracks bytes.
    known: Option<Vec<u128>>,
}

/// A request to the record lists that the frame recorded instead of executing, because the world
/// has no record pool ([`World::effects`] is `None`: the continuation does not hold the pool).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum RecordRequest {
    /// Op `0x1A4` (`fn_000553D0`): the four popped words, deepest first (descriptor node word, then
    /// the position).
    Create {
        /// Actor index.
        actor: usize,
        /// The popped words, deepest first.
        args: [Value; 4],
    },
    /// `fn_00053A64` from the removal of an actor (`0x0003A114`): its records lose their owner.
    UnlinkOwner {
        /// Actor index.
        actor: usize,
    },
}

/// Where a record write came from (for the frame report).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum EffectEvent {
    /// A record was created (pool index) for an owner.
    Created {
        /// Pool index.
        record: u16,
        /// Owner (object-table index).
        owner: Option<usize>,
    },
    /// A record went back to the free list.
    Recycled {
        /// Pool index.
        record: u16,
    },
}

impl Pool {
    /// `fn_00053948`: `count` records, all on the free list; the free head is the last record and each
    /// record's next is the one before it (`0x0005398C..0x000539BC`). The bytes the guest leaves
    /// unwritten (everything but the links) are explicit synthetic zero inputs here. Native reset
    /// instead marks those bytes unknown, including the never-written tail at +42/+43.
    pub fn new(count: u16) -> Self {
        let mut records = vec![Record::default(); usize::from(count)];
        let mut free: Option<u16> = None;
        for i in 0..count {
            if let Some(h) = free
                && let Some(r) = records.get_mut(usize::from(h))
            {
                r.prev = Some(i);
            }
            if let Some(r) = records.get_mut(usize::from(i)) {
                r.prev = None;
                r.next = free;
            }
            free = Some(i);
        }
        Pool {
            records,
            active: None,
            free,
            known: None,
        }
    }

    fn mark_known(&mut self, id: u16, mask: u128) {
        if let Some(known) = self.known.as_mut().and_then(|m| m.get_mut(usize::from(id))) {
            *known |= mask;
        }
    }

    fn rec(&self, i: u16) -> Result<&Record, ActorError> {
        self.records
            .get(usize::from(i))
            .ok_or_else(|| ActorError::Range(format!("record {i}")))
    }

    fn rec_mut(&mut self, i: u16) -> Result<&mut Record, ActorError> {
        self.records
            .get_mut(usize::from(i))
            .ok_or_else(|| ActorError::Range(format!("record {i}")))
    }

    /// The indices of a list from its head (an error for a cycle or a link outside the pool).
    pub fn list(&self, head: Option<u16>) -> Result<Vec<u16>, ActorError> {
        let mut out = Vec::new();
        let mut cur = head;
        while let Some(i) = cur {
            if out.len() > self.records.len() {
                return Err(ActorError::Range("record list without an end".into()));
            }
            out.push(i);
            cur = self.rec(i)?.next;
        }
        Ok(out)
    }

    /// A pool from its guest bytes: `count * 0x44` bytes at `base`, the two heads, and the owner word
    /// mapped to an object-table index by `owner` (0 is no owner; a word `owner` cannot map is kept
    /// as [`Owner::Stale`], which only a free record may hold). Links must be record starts of this
    /// pool, and every record must be on exactly one of the two lists.
    pub fn from_guest(
        bytes: &[u8],
        base: u32,
        active: u32,
        free: u32,
        owner: impl Fn(u32) -> Result<usize, ActorError>,
    ) -> Result<Self, ActorError> {
        if !bytes.len().is_multiple_of(RECORD_BYTES) {
            return Err(ActorError::Range(format!("pool of {} bytes", bytes.len())));
        }
        let count = bytes.len() / RECORD_BYTES;
        let link = |a: u32| -> Result<Option<u16>, ActorError> {
            if a == 0 {
                return Ok(None);
            }
            let off = (a & 0x1FFF_FFFF).wrapping_sub(base & 0x1FFF_FFFF) as usize;
            if !off.is_multiple_of(RECORD_BYTES) || off / RECORD_BYTES >= count {
                return Err(ActorError::Range(format!(
                    "record link {a:#x} is not a record of the pool at {base:#x}"
                )));
            }
            u16::try_from(off / RECORD_BYTES)
                .map(Some)
                .map_err(|_| ActorError::Range("record index".into()))
        };
        let mut records = Vec::with_capacity(count);
        for k in 0..count {
            let r = bytes
                .get(k * RECORD_BYTES..(k + 1) * RECORD_BYTES)
                .ok_or_else(|| ActorError::Range("pool bytes".into()))?;
            let b = |o: usize| r.get(o).copied().unwrap_or(0);
            let h = |o: usize| u16::from_le_bytes([b(o), b(o + 1)]);
            let w = |o: usize| u32::from_le_bytes([b(o), b(o + 1), b(o + 2), b(o + 3)]);
            let o = w(8);
            records.push(Record {
                next: link(w(0))?,
                prev: link(w(4))?,
                owner: match o {
                    0 => Owner::None,
                    o => owner(o).map_or(Owner::Stale(o), Owner::Object),
                },
                source: [w(0xC), w(0x10)],
                flags: w(0x14),
                position: [w(0x18) as i32, w(0x1C) as i32, w(0x20) as i32],
                spread: w(0x24),
                velocity: [h(0x28) as i16, h(0x2A) as i16, h(0x2C) as i16],
                acceleration: [b(0x2E) as i8, b(0x2F) as i8, b(0x30) as i8],
                channels: [b(0x31), b(0x32), b(0x33)],
                channel_steps: [b(0x34) as i8, b(0x35) as i8, b(0x36) as i8],
                life: b(0x37),
                h38: h(0x38),
                h38_step: h(0x3A) as i16,
                h3c: h(0x3C),
                h3c_step: h(0x3E) as i16,
                hold: b(0x40),
                cycle: b(0x41),
                tail: [b(0x42), b(0x43)],
            });
        }
        let pool = Pool {
            records,
            active: link(active)?,
            free: link(free)?,
            known: None,
        };
        let on_active = pool.list(pool.active)?;
        let on_free = pool.list(pool.free)?;
        let mut seen = vec![false; pool.records.len()];
        for &i in on_active.iter().chain(&on_free) {
            match seen.get_mut(usize::from(i)) {
                Some(s) if !*s => *s = true,
                _ => return Err(ActorError::Range(format!("record {i} on two lists"))),
            }
        }
        if seen.iter().any(|s| !s) {
            return Err(ActorError::Range("a record on neither list".into()));
        }
        for &i in &on_active {
            if let Owner::Stale(w) = pool.rec(i)?.owner {
                return Err(ActorError::Range(format!(
                    "active record {i} with owner word {w:#x}, no object of the list"
                )));
            }
        }
        Ok(pool)
    }

    /// The guest bytes of the pool at `base` (owner words through `owner`), for comparisons.
    pub fn to_guest(
        &self,
        base: u32,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<Vec<u8>, ActorError> {
        if self.known.as_ref().is_some_and(|known| {
            known
                .iter()
                .any(|&bits| bits != (1u128 << RECORD_BYTES) - 1)
        }) {
            return Err(ActorError::Range(
                "graphics pool contains unwritten payload bytes".into(),
            ));
        }
        self.encode_guest(base, owner)
    }

    /// Guest bytes with validity retained; reset only establishes links and a successful
    /// constructor establishes +08..+41. The original never writes the +42/+43 tail here.
    pub fn guest_snapshot(
        &self,
        base: u32,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<Vec<Option<u8>>, ActorError> {
        let bytes = self.encode_guest(base, owner)?;
        Ok(bytes
            .into_iter()
            .enumerate()
            .map(|(offset, byte)| {
                let valid = self.known.as_ref().is_none_or(|known| {
                    known
                        .get(offset / RECORD_BYTES)
                        .is_some_and(|bits| bits & (1u128 << (offset % RECORD_BYTES)) != 0)
                });
                valid.then_some(byte)
            })
            .collect())
    }

    fn encode_guest(
        &self,
        base: u32,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<Vec<u8>, ActorError> {
        let addr =
            |i: Option<u16>| i.map_or(0, |i| base.wrapping_add(RECORD_BYTES as u32 * u32::from(i)));
        let mut out = Vec::with_capacity(self.records.len() * RECORD_BYTES);
        for r in &self.records {
            let mut b = [0u8; RECORD_BYTES];
            let mut put = |o: usize, v: &[u8]| {
                if let Some(d) = b.get_mut(o..o + v.len()) {
                    d.copy_from_slice(v);
                }
            };
            put(0, &addr(r.next).to_le_bytes());
            put(4, &addr(r.prev).to_le_bytes());
            let o = match r.owner {
                Owner::None => 0,
                Owner::Object(i) => owner(i)?,
                Owner::Stale(w) => w,
            };
            put(8, &o.to_le_bytes());
            put(0xC, &r.source[0].to_le_bytes());
            put(0x10, &r.source[1].to_le_bytes());
            put(0x14, &r.flags.to_le_bytes());
            for (k, p) in r.position.iter().enumerate() {
                put(0x18 + 4 * k, &p.to_le_bytes());
            }
            put(0x24, &r.spread.to_le_bytes());
            for (k, v) in r.velocity.iter().enumerate() {
                put(0x28 + 2 * k, &v.to_le_bytes());
            }
            for k in 0..3 {
                put(
                    0x2E + k,
                    &[r.acceleration.get(k).copied().unwrap_or(0) as u8],
                );
                put(0x31 + k, &[r.channels.get(k).copied().unwrap_or(0)]);
                put(
                    0x34 + k,
                    &[r.channel_steps.get(k).copied().unwrap_or(0) as u8],
                );
            }
            put(0x37, &[r.life]);
            put(0x38, &r.h38.to_le_bytes());
            put(0x3A, &r.h38_step.to_le_bytes());
            put(0x3C, &r.h3c.to_le_bytes());
            put(0x3E, &r.h3c_step.to_le_bytes());
            put(0x40, &[r.hold, r.cycle]);
            put(0x42, &r.tail);
            out.extend_from_slice(&b);
        }
        Ok(out)
    }
}

/// The service state: the pool and the descriptor nodes the scripts refer to.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Effects {
    /// The record pool.
    pub pool: Pool,
    /// The descriptor nodes, their lists and the template (task 019, [`crate::effect_nodes`]).
    pub nodes: crate::effect_nodes::Nodes,
    /// What the current frame's ticks did (taken by the frame report).
    pub events: Vec<EffectEvent>,
    /// The guest address produced by pool reset, or an explicit continuation input.
    pub guest_base: u32,
}

/// The descriptor node index of a guest address popped by op `0x1A4`.
pub fn node_index(address: u32) -> Result<usize, ActorError> {
    let a = address & 0x1FFF_FFFF;
    let off = a.wrapping_sub(NODE_BASE);
    if a < NODE_BASE || !off.is_multiple_of(NODE_BYTES) || off / NODE_BYTES >= NODE_COUNT {
        return unsupported(format!(
            "op 0x1A4 with descriptor word {address:#x}, not a descriptor node start"
        ));
    }
    Ok((off / NODE_BYTES) as usize)
}

impl Effects {
    /// Creates the source `53948/539D0` host pools using the checked loader's `18658` count.
    /// General-allocator guest addresses are separate compatibility inputs; no continuation is read.
    pub fn from_dpsx_reset(
        parsed: &hp2_potter_static_world::dpsx::DpsxWorld,
    ) -> Result<Self, ActorError> {
        let count = u16::try_from(parsed.graphics_record_count).map_err(|_| {
            ActorError::Range("graphics record count exceeds native pool index width".into())
        })?;
        let mut pool = Pool::new(count);
        pool.known = Some(vec![0xFF; usize::from(count)]);
        Ok(Self::new(pool, crate::effect_nodes::Nodes::fresh()))
    }
    /// The service state of a pool and the descriptor nodes.
    pub fn new(pool: Pool, nodes: crate::effect_nodes::Nodes) -> Self {
        Effects {
            pool,
            nodes,
            events: Vec::new(),
            guest_base: 0,
        }
    }

    /// The descriptor of node `index` (as the guest, also of a free node:
    /// [`crate::effect_nodes::Nodes::descriptor`]).
    pub fn descriptor(&self, index: usize) -> Result<Descriptor, ActorError> {
        self.nodes.descriptor(index)
    }

    /// `fn_00054070(owner, desc, position)`: the velocity is the descriptor's halfwords
    /// `+0x14/+0x16/+0x18`; with [`FLAG_RANDOM_VELOCITY`] each gets `rand() % range` added for a
    /// non-zero range halfword `+0x1A/+0x1C/+0x1E` (one `rand()` per non-zero range, in order;
    /// `divu`). Then [`Effects::create`].
    pub fn request(
        &mut self,
        rand: &mut dyn Lcg,
        owner: Option<usize>,
        desc: &Descriptor,
        position: [i32; 3],
    ) -> Result<Option<u16>, ActorError> {
        // the return addresses of the three rand() calls (0x000540BC, 0x000540FC, 0x0005413C)
        const RA: [u32; 3] = [0x0005_40C4, 0x0005_4104, 0x0005_4144];
        let mut v = [0i16; 3];
        let random = desc.flags() & FLAG_RANDOM_VELOCITY != 0;
        for (k, out) in v.iter_mut().enumerate() {
            let base = desc.u16(0x14 + 2 * k);
            let range = desc.u16(0x1A + 2 * k);
            *out = if random && range != 0 {
                let r = rand.rand_at(RA.get(k).copied().unwrap_or(0));
                (base as i16 as i32).wrapping_add((r % u32::from(range)) as i32) as i16
            } else {
                base as i16
            };
        }
        self.create(rand, owner, desc, position, v)
    }

    /// `fn_00053B4C(owner, desc, position, vx, vy, vz)`: this Rust API returns the created
    /// record (the new active head) for diagnostics. The original volatile V0 retains the
    /// new free head from54020; callers in the reached wrappers discard that CPU register.
    pub fn create(
        &mut self,
        rand: &mut dyn Lcg,
        owner: Option<usize>,
        desc: &Descriptor,
        position: [i32; 3],
        velocity: [i16; 3],
    ) -> Result<Option<u16>, ActorError> {
        // 0x00053B8C: rand() before the free head is read
        let r = rand.rand_at(0x0005_3B94);
        self.create_after_rand(rand, r, owner, desc, position, velocity)
    }

    /// `1A6` calls `53B4C` directly: its initial RNG call and free-list test precede every
    /// descriptor dereference, including an invalid node address. Velocity is explicit here;
    /// the random-velocity wrapper `54070` is not invoked.
    pub fn create_from_node(
        &mut self,
        rand: &mut dyn Lcg,
        owner: Option<usize>,
        node_word: u32,
        position: [i32; 3],
        velocity: [i16; 3],
    ) -> Result<Option<u16>, ActorError> {
        let r = rand.rand_at(0x0005_3B94);
        if self.pool.free.is_none() {
            return Ok(None);
        }
        let id = self
            .pool
            .free
            .ok_or_else(|| ActorError::Range("free graphics record".into()))?;
        self.pool.rec_mut(id)?.owner = owner.map_or(Owner::None, Owner::Object);
        self.pool.mark_known(id, 0xF00);
        let node = crate::effect_nodes::node_index(node_word, 0x1A6)?;
        let desc = self.descriptor(node)?;
        self.create_after_rand(rand, r, owner, &desc, position, velocity)
    }

    fn create_after_rand(
        &mut self,
        rand: &mut dyn Lcg,
        mut r: u32,
        owner: Option<usize>,
        desc: &Descriptor,
        position: [i32; 3],
        velocity: [i16; 3],
    ) -> Result<Option<u16>, ActorError> {
        let Some(id) = self.pool.free else {
            return Ok(None);
        };
        let flags = desc.flags();
        let mut rec = *self.pool.rec(id)?;
        rec.owner = owner.map_or(Owner::None, Owner::Object);
        rec.source = [desc.u32(0), desc.u32(4)];
        rec.flags = flags;
        rec.position = position;
        rec.spread = u32::from(desc.u16(0x3E));
        *self.pool.rec_mut(id)? = rec;
        self.pool.mark_known(id, ((1u128 << 0x28) - 1) & !0xFF);
        // Preserve every preceding source field if an unported branch rejects the call.
        if flags & FLAG_STILL == 0 && (flags & FLAG_ACCELERATES != 0 || velocity != [0; 3]) {
            rec.flags |= FLAG_MOVES;
            *self.pool.rec_mut(id)? = rec;
        }
        if flags & FLAG_OFFSET_ONCE != 0 {
            // 53C60/53C7C/53C8C add the original signed velocity once, including when
            // STILL skipped automatic MOVES. This does not clear velocity or the flag.
            for (position, velocity) in rec.position.iter_mut().zip(velocity) {
                *position = position.wrapping_add(i32::from(velocity));
            }
            *self.pool.rec_mut(id)? = rec;
        }
        // 53D5C shifts the saved random word only on the random-channel branch.
        // The plain-copy branch leaves it intact for life/cycle below.
        if flags & FLAG_RANDOM_CHANNELS != 0 {
            for k in 0..3 {
                let range = desc.u8(0x26 + k);
                let add = if range != 0 {
                    (r % u32::from(range)) as u8
                } else {
                    0
                };
                if let Some(c) = rec.channels.get_mut(k) {
                    *c = desc.u8(0x23 + k).wrapping_add(add);
                }
            }
            r >>= 8;
        } else {
            rec.channels = [desc.u8(0x23), desc.u8(0x24), desc.u8(0x25)];
        }
        *self.pool.rec_mut(id)? = rec;
        self.pool.mark_known(id, 7u128 << 0x31);
        // 0x00053D84..0x00053E0C: +0x3C
        if flags & FLAG_OWNER_HEADING != 0 {
            return unsupported(
                "descriptor flag 0x8000: the owner's halfword +0x28 (0x00053D98; not reached in task 017)",
            );
        }
        rec.h3c = desc
            .u16(0x36)
            .wrapping_add(random_part(rand, 0x0005_3DC4, desc.u16(0x38)));
        // 0x00053E10..0x00053E70: +0x38
        rec.h38 = desc
            .u16(0x2E)
            .wrapping_add(random_part(rand, 0x0005_3E28, desc.u16(0x30)));
        *self.pool.rec_mut(id)? = rec;
        self.pool.mark_known(id, (3u128 << 0x38) | (3u128 << 0x3C));
        // 0x00053E74..0x00053EAC: life (divu of the first rand(), shifted after random channels)
        let life_range = desc.u8(0x2D);
        let life_delta = if life_range == 0 {
            0
        } else {
            (r % u32::from(life_range)) as u8
        };
        rec.life = desc.u8(0x2C).wrapping_add(life_delta);
        // 0x00053EB0..0x00053EEC: start of the cycle
        rec.cycle = if flags & FLAG_NO_CYCLE_START != 0 || flags & 7 < 2 {
            0
        } else {
            ((r >> 8) & ((flags & 7) - 1)) as u8
        };
        // 0x00053EF0..0x00053F54
        rec.velocity = velocity;
        rec.acceleration = [
            desc.u8(0x20) as i8,
            desc.u8(0x21) as i8,
            desc.u8(0x22) as i8,
        ];
        rec.channel_steps = [
            desc.u8(0x29) as i8,
            desc.u8(0x2A) as i8,
            desc.u8(0x2B) as i8,
        ];
        rec.h38_step = desc.u16(0x32) as i16;
        *self.pool.rec_mut(id)? = rec;
        self.pool
            .mark_known(id, (((1u128 << 0x3E) - 1) & !0xFF) | (1u128 << 0x41));
        // 0x00053F58..0x00053FB8: hold
        if desc.u8(0x35) != 0 {
            return unsupported(
                "random hold of descriptor byte +0x35 (0x00053F68; not reached in task 017)",
            );
        }
        rec.hold = desc.u8(0x34);
        // 0x00053FBC..0x0005401C: +0x3E
        rec.h3c_step =
            desc.u16(0x3A)
                .wrapping_add(random_part(rand, 0x0005_3FD4, desc.u16(0x3C))) as i16;
        *self.pool.rec_mut(id)? = rec;
        self.pool.mark_known(id, (1u128 << 0x42) - 1);
        // 54028 changes the free head before the following store through next+4.
        let next_free = rec.next;
        self.pool.free = next_free;
        if let Some(nf) = next_free {
            self.pool.rec_mut(nf)?.prev = None;
        }
        // ADR 0049: 5402C stores zero to guest address 4 (kernel area, never read); the port drops it.
        rec.next = self.pool.active;
        if let Some(h) = self.pool.active {
            self.pool.rec_mut(h)?.prev = Some(id);
        }
        *self.pool.rec_mut(id)? = rec;
        self.pool.active = Some(id);
        self.events.push(EffectEvent::Created { record: id, owner });
        Ok(Some(id))
    }

    /// `fn_0005588C`, once per tick after the post phase (`0x00028BF0`). `filter` is `[0x000803E4]`.
    /// A nonzero spread requires the explicit shared generator in `update_with_rng`.
    pub fn update(&mut self, filter: u32) -> Result<(), ActorError> {
        self.update_inner(filter, None, None)
    }
    /// Same source update with the world's shared LCG for55A50/55A90 spread calls.
    pub fn update_with_rng(&mut self, filter: u32, rand: &mut dyn Lcg) -> Result<(), ActorError> {
        self.update_inner(filter, Some(rand), None)
    }
    fn update_inner(
        &mut self,
        filter: u32,
        mut rand: Option<&mut dyn Lcg>,
        mut owner_position: Option<&mut dyn FnMut(Owner) -> Result<[u32; 4], ActorError>>,
    ) -> Result<(), ActorError> {
        let mut cur = self.pool.active;
        let mut steps = 0usize;
        while let Some(id) = cur {
            steps += 1;
            if steps > self.pool.records.len() + 1 {
                return Err(ActorError::Range(
                    "active record list without an end".into(),
                ));
            }
            let rec = *self.pool.rec(id)?;
            // 0x000558B0..0x000558FC: life 0 -> unlink, push on the free list (its old head's +4 kept)
            if rec.life == 0 {
                if let Some(n) = rec.next {
                    self.pool.rec_mut(n)?.prev = rec.prev;
                }
                match rec.prev {
                    Some(p) => self.pool.rec_mut(p)?.next = rec.next,
                    None => self.pool.active = rec.next,
                }
                let free = self.pool.free;
                let r = self.pool.rec_mut(id)?;
                r.prev = None;
                r.next = free;
                self.pool.free = Some(id);
                self.events.push(EffectEvent::Recycled { record: id });
                cur = rec.next;
                continue;
            }
            // 0x00055900..0x0005593C: owner group filter
            if rec.owner != Owner::None && filter != 0 {
                return unsupported(
                    "record owner group filter [0x000803E4] != 0 (0x00055910; not reached in task 017)",
                );
            }
            let mut rec = rec;
            // 0x00055940..0x00055950
            if rec.life != 0xFF {
                rec.life -= 1;
            }
            if rec.owner != Owner::None && rec.flags & FLAG_FOLLOWS_OWNER != 0 {
                *self.pool.rec_mut(id)? = rec;
                let position =
                    owner_position
                        .as_deref_mut()
                        .ok_or_else(|| ActorError::Unsupported {
                            what: "0x00055978 requires the live owner position".into(),
                            site: None,
                        })?(rec.owner)?;
                rec.position = [position[0] as i32, position[1] as i32, position[2] as i32];
                rec.spread = position[3];
            } else {
                // 0x000559A0..0x000559E0
                if rec.flags & FLAG_MOVES != 0 {
                    for (p, v) in rec.position.iter_mut().zip(rec.velocity) {
                        *p = p.wrapping_add(i32::from(v));
                    }
                }
                // 0x000559E4..0x00055A3C
                if rec.flags & FLAG_ACCELERATES != 0 {
                    for (velocity, acceleration) in rec.velocity.iter_mut().zip(rec.acceleration) {
                        *velocity = velocity.wrapping_add(i16::from(acceleration));
                    }
                }
                // 0x00055A40..0x00055AD0
                if rec.spread != 0 {
                    *self.pool.rec_mut(id)? = rec;
                    let rand = rand.as_deref_mut().ok_or_else(|| ActorError::Unsupported {
                        what: "record spread at0x00055A50 requires the shared LCG".into(),
                        site: None,
                    })?;
                    let divisor = rec.spread.wrapping_shl(1) as i32;
                    for (axis, ra) in [(0, 0x55A58), (2, 0x55A98)] {
                        let r = rand.rand_at(ra) as i32;
                        let delta = r
                            .checked_rem(divisor)
                            .ok_or_else(|| {
                                ActorError::Range(format!(
                                    "record spread division at {ra:#x}: {r}/{divisor}"
                                ))
                            })?
                            .wrapping_sub(rec.spread as i32);
                        let position = rec
                            .position
                            .get_mut(axis)
                            .ok_or_else(|| ActorError::Range("spread axis".into()))?;
                        *position = position.wrapping_add(delta);
                        //55A94 commits X before the second rand;55AD0 commits Z afterwards.
                        *self.pool.rec_mut(id)? = rec;
                    }
                }
            }
            // 0x00055AD4..0x00055B0C: +0x38 by its step; death at or below -step
            if rec.h38_step != 0 {
                rec.h38 = rec.h38.wrapping_add(rec.h38_step as u16);
                if -i32::from(rec.h38_step) >= i32::from(rec.h38) {
                    rec.life = 0;
                }
            }
            // 0x00055B10..0x00055B4C
            rec.h3c = rec.h3c.wrapping_add(rec.h3c_step as u16) & 0xFFF;
            rec.cycle = rec.cycle.wrapping_add(1);
            if u32::from(rec.cycle) >= rec.flags & 7 {
                rec.cycle = 0;
            }
            // 0x00055B50..0x00055C8C: hold, then the channel steps with clamping; death when no
            // channel is above its negated step
            if rec.hold != 0 {
                // 55B64 is the jump delay store; even old hold=1 skips fading this tick.
                rec.hold = rec.hold.wrapping_sub(1);
            } else if rec.flags & FLAG_FADES != 0 {
                let sums: [i32; 3] = std::array::from_fn(|k| {
                    i32::from(rec.channels.get(k).copied().unwrap_or(0))
                        + i32::from(rec.channel_steps.get(k).copied().unwrap_or(0))
                });
                for (c, s) in rec.channels.iter_mut().zip(sums) {
                    let v = i32::from(s as i16);
                    *c = if v <= 0 {
                        0
                    } else if v < 0xFF {
                        s as u8
                    } else {
                        0xFF
                    };
                }
                let dead = sums
                    .iter()
                    .zip(rec.channel_steps)
                    .all(|(s, st)| -i32::from(st) >= i32::from(*s as i16));
                if dead {
                    rec.life = 0;
                }
            }
            *self.pool.rec_mut(id)? = rec;
            cur = rec.next;
        }
        Ok(())
    }

    /// Observed op `0x164` (`fn_000557F8`): recycle every active record owned by `owner`.
    /// The saved active `next` is loaded before relinking; each completed store is reported in
    /// original order, and a later bad link preserves that prefix. A guest pool base is required
    /// only when a matching record actually stores through guest addresses.
    pub fn recycle_owner_observed(
        &mut self,
        owner: usize,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<(), ActorError> {
        const ACTIVE_HEAD: u32 = 0x0007_DA3C;
        const FREE_HEAD: u32 = 0x0007_DA40;

        let mut current = self.pool.active;
        let mut steps = 0usize;
        while let Some(index) = current {
            if steps >= self.pool.records.len() {
                return Err(ActorError::Range("record list without an end".into()));
            }
            steps += 1;
            let record = *self.pool.rec(index)?;
            if record.owner != Owner::Object(owner) {
                current = record.next;
                continue;
            }
            if self.guest_base == 0 {
                return Err(ActorError::Unsupported {
                    what: "owner recycle requires a guest pool base".into(),
                    site: None,
                });
            }
            let base = self.guest_base;
            let address =
                |i: u16| base.wrapping_add(u32::from(i).wrapping_mul(RECORD_BYTES as u32));
            let link = |i: Option<u16>| i.map_or(0, address);
            let mut store = |pc, address, value| {
                observe(crate::effect_nodes::Store {
                    pc,
                    address,
                    width: 4,
                    value,
                });
            };

            // 0x00055818..0x00055850: saved next in $a2, then unlink from active.
            let next = record.next;
            let prev = record.prev;
            match prev {
                None => {
                    self.pool.active = next;
                    store(0x0005_5828, ACTIVE_HEAD, link(next));
                }
                Some(prev) => {
                    self.pool.rec_mut(prev)?.next = next;
                    store(0x0005_5834, address(prev), link(next));
                }
            }
            if let Some(next) = next {
                self.pool.rec_mut(next)?.prev = prev;
                store(0x0005_5850, address(next).wrapping_add(4), link(prev));
            }

            // 0x00055854..0x00055868: push on free. 55860 is the null-branch delay slot.
            let free = self.pool.free;
            self.pool.rec_mut(index)?.prev = None;
            store(0x0005_5858, address(index).wrapping_add(4), 0);
            self.pool.rec_mut(index)?.next = free;
            store(0x0005_5860, address(index), link(free));
            if let Some(free) = free {
                self.pool.rec_mut(free)?.prev = Some(index);
                store(0x0005_5864, address(free).wrapping_add(4), address(index));
            }
            self.pool.free = Some(index);
            store(0x0005_5868, FREE_HEAD, address(index));
            self.events.push(EffectEvent::Recycled { record: index });
            current = next;
        }
        Ok(())
    }

    /// `fn_00053A64(owner)`: every active record of `owner` loses its owner (`+0x08 = 0`); the callee
    /// `fn_00053A5C` returns at once.
    pub fn unlink_owner(&mut self, owner: usize) -> Result<(), ActorError> {
        self.unlink_owner_inner(owner, None)
    }

    /// Observed `fn_00053A64`: traverse active links in order and emit `53A84` for each matching clear.
    /// A nonempty match requires a real guest pool base; an empty or nonmatching traversal does not.
    pub fn unlink_owner_observed(
        &mut self,
        owner: usize,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<(), ActorError> {
        self.unlink_owner_inner(owner, Some(&mut observe))
    }

    fn unlink_owner_inner(
        &mut self,
        owner: usize,
        mut observe: Option<&mut dyn FnMut(crate::effect_nodes::Store)>,
    ) -> Result<(), ActorError> {
        let mut current = self.pool.active;
        let mut steps = 0usize;
        while let Some(index) = current {
            if steps >= self.pool.records.len() {
                return Err(ActorError::Range("record list without an end".into()));
            }
            let record = self
                .pool
                .records
                .get(usize::from(index))
                .ok_or_else(|| ActorError::Range(format!("record {index}")))?;
            if record.owner == Owner::Object(owner) {
                if observe.is_some() && self.guest_base == 0 {
                    return Err(ActorError::Unsupported {
                        what: "owner unlink requires a guest pool base".into(),
                        site: None,
                    });
                }
                let address = self
                    .guest_base
                    .wrapping_add(u32::from(index).wrapping_mul(0x44))
                    .wrapping_add(8);
                self.pool.rec_mut(index)?.owner = Owner::None;
                if let Some(observer) = observe.as_mut() {
                    observer(crate::effect_nodes::Store {
                        pc: 0x0005_3A84,
                        address,
                        width: 4,
                        value: 0,
                    });
                }
            }
            steps += 1;
            current = self.pool.rec(index)?.next;
        }
        Ok(())
    }
}

/// Op `0x1A4` (`fn_000553D0`): pops the position `z`, `y`, `x` and the descriptor node word, then
/// `fn_00054070(obj, node + 0x10, &[x, y, z])` with the actor as the owner. Without a record pool the
/// request is recorded ([`RecordRequest::Create`]). In a verification run (`World::rng_input`) the LCG
/// state at the op's entry is an input like at the random ops: the generator is shared with
/// unported code.
pub fn op_1a4(world: &mut World, a: usize) -> Result<(), ActorError> {
    let t = world.pop(a)?;
    let s = world.pop(a)?;
    let r = world.pop(a)?;
    let q = world.pop(a)?;
    if world.effects.is_none() {
        world.record_requests.push(RecordRequest::Create {
            actor: a,
            args: [q, r, s, t],
        });
        return Ok(());
    }
    crate::natives::take_rng_input(world)?;
    let node = node_index(q.int("descriptor node")? as u32)?;
    let position = [r.int("x")?, s.int("y")?, t.int("z")?];
    let owner = world.actor(a)?.object;
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let mut rand = Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let fx = effects
        .as_mut()
        .ok_or_else(|| ActorError::Range("record pool".into()))?;
    let desc = fx.descriptor(node)?;
    fx.request(&mut rand, Some(owner), &desc, position)?;
    Ok(())
}

fn record_pool(effects: &mut Option<Effects>, op: u32) -> Result<&mut Effects, ActorError> {
    effects.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: format!("op {op:#x} without the record lists (the world holds no record state)"),
        site: None,
    })
}

/// Op `0x1A3` (`fn_0005539C`): pops a descriptor node word and requests a record from the node's
/// descriptor at the actor's position ([`crate::effect_relative::request`], `fn_000543B8`). As at op
/// `0x1A4`, a verification run's LCG state at the op's entry is an input
/// (`World::rng_input`).
pub fn op_1a3(world: &mut World, a: usize) -> Result<(), ActorError> {
    let word = world.pop(a)?.int("descriptor node")? as u32;
    crate::natives::take_rng_input(world)?;
    let node = crate::effect_nodes::node_index(word, 0x1A3)?;
    let ac = world.actor(a)?;
    let (owner, input) = (
        ac.object,
        crate::effect_relative::OwnerInput::of_block(&ac.obj)?,
    );
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let mut rand = Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let fx = record_pool(effects, 0x1A3)?;
    let desc = fx.nodes.descriptor(node)?;
    crate::effect_relative::request(fx, &mut rand, owner, input, &desc)?;
    Ok(())
}

/// Op `0x1A7` (`fn_0005558C`): the flag defaults `fn_000538E8` on the template in place, then a record
/// from the template at the actor's position (`fn_000543B8`); no stack word.
pub fn op_1a7(world: &mut World, a: usize) -> Result<(), ActorError> {
    crate::natives::take_rng_input(world)?;
    let ac = world.actor(a)?;
    let (owner, input) = (
        ac.object,
        crate::effect_relative::OwnerInput::of_block(&ac.obj)?,
    );
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let mut rand = Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    let fx = record_pool(effects, 0x1A7)?;
    let template = fx.nodes.template_mut()?;
    crate::effect_relative::default_flags(template)?;
    let desc = *template;
    crate::effect_relative::request(fx, &mut rand, owner, input, &desc)?;
    Ok(())
}

/// `555D0` (op1A8), after the VM has completed Z/Y/X pops: normalize the persistent
/// template via538E8, then call54070 at the explicit position. Relative offsets and their
/// RNG branch543B8 are not invoked. Template writes precede a typed coordinate failure.
pub fn op_1a8_observed(
    world: &mut World,
    actor: usize,
    position: [Value; 3],
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    let owner = world.actor(actor)?.object;
    let desc = {
        let fx = record_pool(&mut world.effects, 0x1A8)?;
        fx.nodes
            .normalize_template_flags_observed(&mut |store| observer.store(actor, site, store))?;
        fx.nodes.template()?
    };
    let [x, y, z] = position;
    let position = [x.int("op1A8 x")?, y.int("op1A8 y")?, z.int("op1A8 z")?];
    crate::natives::take_rng_input(world)?;
    let World {
        effects,
        rand,
        rng_log,
        rng_actor,
        ..
    } = world;
    let mut rand = Logged {
        rand,
        log: rng_log.as_mut(),
        actor: *rng_actor,
    };
    record_pool(effects, 0x1A8)?.request(&mut rand, Some(owner), &desc, position)?;
    Ok(())
}

/// The descriptor ops of [`crate::effect_nodes`] (`0x18D`, `0x18F`, `0x191`, `0x192`, `0x196`, `0x199`,
/// `0x1A0`): pops the handler's words ([`crate::effect_nodes::Nodes::arity`], deepest first) and
/// applies the op for the actor's object.
pub fn descriptor_op(world: &mut World, a: usize, op: u32) -> Result<(), ActorError> {
    descriptor_op_inner(world, a, op, None)
}

/// Applies a descriptor op and forwards its actual stores to the VM observer.
pub fn descriptor_op_observed(
    world: &mut World,
    a: usize,
    op: u32,
    script: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    descriptor_op_inner(world, a, op, Some((script, observer)))
}

fn descriptor_op_inner(
    world: &mut World,
    a: usize,
    op: u32,
    observer: Option<(crate::Site, &mut dyn crate::vm::Observer)>,
) -> Result<(), ActorError> {
    let n = crate::effect_nodes::Nodes::arity(op)?;
    let mut args = vec![0i32; n];
    for k in (0..n).rev() {
        let v = world.pop(a)?.int("descriptor op word")?;
        if let Some(x) = args.get_mut(k) {
            *x = v;
        }
    }
    let caller = world.actor(a)?.object;
    let nodes = &mut record_pool(&mut world.effects, op)?.nodes;
    if let Some((script, observer)) = observer {
        nodes.apply_observed(op, caller, &args, &mut |store| {
            observer.store(a, script, store);
        })
    } else {
        nodes.apply(op, caller, &args)
    }
}

/// The record update of a tick (`fn_0005588C` at `0x00028BF0`, after the post phase), when the world
/// has a record pool.
pub fn tick(world: &mut World) -> Result<(), ActorError> {
    if world.effects.is_none() {
        return Ok(());
    }
    let filter = world.engine.word(0x0008_03E4)?;
    match world.effects.as_mut() {
        Some(fx) => fx.update_inner(
            filter,
            Some(&mut Logged {
                rand: &mut world.rand,
                log: world.rng_log.as_mut(),
                actor: world.rng_actor,
            }),
            Some(&mut |owner| {
                let Owner::Object(object) = owner else {
                    return Err(ActorError::Range(format!("55978 invalid owner {owner:?}")));
                };
                let block = match world.objects.get(object) {
                    Some(crate::world::ObjectEntry::Ported(a)) => {
                        &world
                            .actors
                            .get(*a)
                            .ok_or_else(|| ActorError::Range("55978 actor index".into()))?
                            .obj
                    }
                    Some(crate::world::ObjectEntry::Static(b)) => b,
                    _ => return Err(ActorError::Range(format!("55978 absent owner {object}"))),
                };
                Ok([
                    block.u32(0x34)?,
                    block.u32(0x38)?,
                    block.u32(0x3C)?,
                    block.u32(0x40)?,
                ])
            }),
        ),
        None => Ok(()),
    }
}

/// The owner unlink of an actor's removal (`fn_00053A64` at `0x0003A114`), or its record without a
/// pool.
pub fn remove_owner(world: &mut World, a: usize) -> Result<(), ActorError> {
    let owner = world.actor(a)?.object;
    match world.effects.as_mut() {
        Some(fx) => fx.unlink_owner(owner),
        None => {
            world
                .record_requests
                .push(RecordRequest::UnlinkOwner { actor: a });
            Ok(())
        }
    }
}

/// Strict observed op-`0x164` owner recycle; missing record lists are an explicit error.
pub fn recycle_owner_observed(
    world: &mut World,
    a: usize,
    observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    let owner = world.actor(a)?.object;
    match world.effects.as_mut() {
        Some(fx) => fx.recycle_owner_observed(owner, observe),
        None => Err(ActorError::Unsupported {
            what: "owner recycle requires the record lists".into(),
            site: None,
        }),
    }
}

/// Strict observed owner unlink for startup removal; missing record lists are an explicit error.
pub fn remove_owner_observed(
    world: &mut World,
    a: usize,
    observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<(), ActorError> {
    let owner = world.actor(a)?.object;
    match world.effects.as_mut() {
        Some(fx) => fx.unlink_owner_observed(owner, observe),
        None => Err(ActorError::Unsupported {
            what: "owner unlink requires the record lists".into(),
            site: None,
        }),
    }
}

/// `rand() % range` (`div`; the result of `rand()` is below `0x8000`, so signed and unsigned agree)
/// for a non-zero range, else 0 without a call.
fn random_part(rand: &mut dyn Lcg, ra: u32, range: u16) -> u16 {
    if range == 0 {
        0
    } else {
        (rand.rand_at(ra) % u32::from(range)) as u16
    }
}
