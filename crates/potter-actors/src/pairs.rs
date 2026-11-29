//! The object-pair list of the physics phase (task 019): its rebuild `fn_00039E14`, which the physics
//! phase runs when `[0x0007E530]` is set (`0x0003AF40..0x0003AF54`).
//!
//! The request word `[0x0007E530]` ([`crate::world::Engine::pair_request`]) is cleared at the start of
//! every object phase (`0x0003ACA4` in `fn_0003AC34`) and set by the address of property 26 or 133
//! (`0x0004193C`, `0x00041AB8`: ops `0x0B`/`0x40` on the group masks `[obj+0xA4]` / `[obj+0x164]`) and
//! by the removal of an object that is a pair member (`0x0003A0F8`). The list itself is read by
//! [`crate::pair_contact`] (`0x0003B0C0`, after the per-object loop of the physics phase). In the
//! reference window of task 019 its 8 890 pair tests never take the contact branch for a pair with
//! object `0x0019FC24` (no store into that object from `0x0004B32C..0x0004B694`).
//! What the rebuild writes into the objects is the pair membership bit `0x40000000` of `[obj+0x9C]`,
//! which the removal `fn_0003A0C0` reads (`0x0003A0E8`).
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | count `[0x0007E528]` = 0; for every object `A` of the list: clear bit `0x40000000`; skip `A` when its three group words `+0xA4`, `+0x164`, `+0x168` all lie inside the mask `[0x0007DB28]`, without `[A+0xA0] & 4`, or with `[A+0x9C] & 4` | `0x00039E14..0x00039EC0` | [`rebuild`] |
//! | `A`'s zone byte: `zones[(x >> 12) + width * (z >> 12)]`, `width` = `[[0x0007E51C] + 0x10]`, `zones` = `[0x0007E4C8]` | `0x00039EC4..0x00039EF0` | [`rebuild`] (zones of [`crate::visibility::Visibility`]) |
//! | for every object `B` before `A` in the list, with the same three tests: when neither group word `+0xA4` has a bit of `3`, the zone bytes must be equal; a pair when `A+0x164` or `A+0x168` shares a bit with `B+0xA4`, or `B+0x164` or `B+0x168` with `A+0xA4` | `0x00039F00..0x0003A000` | [`rebuild`] |
//! | a pair below the capacity `[0x0007E52C]`: bit `0x40000000` on both, `(A, B)` at the count; the count grows for every pair | `0x0003A008..0x0003A06C` | [`rebuild`] |
//! | the count is cut to the capacity | `0x0003A090..0x0003A0B4` | [`rebuild`] |
//! | the capacity: `2 * n + n / 2` for the halfword `n` at world header `+8` (level init, `0x0003C084..0x0003C0A0`) | `fn_0003BFA0` | [`capacity`] |

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::value::Value;
use crate::world::{ObjectEntry, World};

/// The pair membership bit of `[obj+0x9C]`.
pub const PAIR_MEMBER: u32 = 0x4000_0000;

/// The pair list (`[0x0007E524]`, count `[0x0007E528]`): object-table indices, `(later, earlier)` in
/// list order as the guest stores them.
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Pairs {
    /// Actual allocated pair bytes for native startup; legacy components have no such owner.
    pub native: Option<NativeStorage>,
    /// The group mask `[0x0007DB28]`.
    pub mask: u32,
    /// The capacity `[0x0007E52C]`.
    pub capacity: u32,
    /// The live pair prefix (`None` until the first rebuild). Completed entries remain visible if a
    /// later source read or store fails; entries above the capacity are never added.
    pub list: Option<Vec<(usize, usize)>>,
    /// The live source count `[0x0007E528]` (`None` until the first rebuild). This includes pairs
    /// found above the capacity until the final clamp, and retains the last completed count store on
    /// failure.
    pub count: Option<u32>,
    /// Rebuilds since the world was made.
    pub rebuilds: u32,
}

/// Byte-valid storage moved from the actual3BFA0 allocation, including unused residue.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct NativeStorage {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl NativeStorage {
    pub(crate) fn adopt(base: u32, bytes: Vec<Option<u8>>) -> Result<Self, ActorError> {
        if base == 0 || base & 3 != 0 || !bytes.len().is_multiple_of(8) {
            return Err(ActorError::Range("native pair allocation".into()));
        }
        Ok(Self { base, bytes })
    }
    /// Original allocation coordinates.
    pub const fn base(&self) -> u32 {
        self.base
    }
    /// Every current pair byte; writes preserve the unused suffix and byte validity.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    fn store(&mut self, pc: u32, offset: u32, value: u32) -> Result<Store, ActorError> {
        let dst = self
            .bytes
            .get_mut(offset as usize..offset as usize + 4)
            .ok_or_else(|| ActorError::Range("native pair store outside allocation".into()))?;
        for (d, b) in dst.iter_mut().zip(value.to_le_bytes()) {
            *d = Some(b);
        }
        Ok(Store {
            pc,
            address: self.base.wrapping_add(offset),
            width: 4,
            value,
        })
    }
}

/// `DPSX` offset of the word the level-init script stores into the group mask `[0x0007DB28]`: the
/// literal of the `0x45` at `+0x613EC`, stored by the op `0x40` of property 157 at `+0x613F4` (the
/// address of property 157 is `[0x0007DB28]`, `0x00041B20..0x00041B30`). The original startup trace records every store into `[0x0007DB28]` from the `US.GAM` entry to
/// the continuation point.
pub const MASK_LITERAL: u32 = 0x0006_13F0;

impl Pairs {
    /// The pair state of the level at the continuation point: the mask from [`MASK_LITERAL`], the
    /// capacity from the world header ([`capacity`]); no list or count.
    pub fn of_level(world: &World) -> Result<Self, ActorError> {
        Ok(Pairs {
            native: None,
            mask: world.dpsx_u32(MASK_LITERAL)?,
            capacity: capacity(world)?,
            list: None,
            count: None,
            rebuilds: 0,
        })
    }
}

/// The capacity the level init stores in `[0x0007E52C]` (`0x0003C084..0x0003C0A0`): `2n + n/2` for the
/// halfword `n` at `+8` of the world header.
pub fn capacity(world: &World) -> Result<u32, ActorError> {
    let header = world
        .world_header
        .ok_or_else(|| ActorError::Range("no DPSX world header".into()))?;
    let n = world.dpsx_u32(header + 8)? & 0xFFFF;
    Ok((n << 1).wrapping_add(n >> 1))
}

fn word(world: &World, object: usize, offset: u32) -> Result<u32, ActorError> {
    match crate::props::object_word(world, object, offset)? {
        Value::Int(v) => Ok(v as u32),
        Value::Ptr(p) => Err(ActorError::Kind(format!(
            "pair rebuild: word {offset:#x} of object {object} is a pointer ({p:?})"
        ))),
    }
}

fn set_word(world: &mut World, object: usize, offset: u32, v: u32) -> Result<(), ActorError> {
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Static(b)) => b.set_u32(offset, v),
        Some(ObjectEntry::Ported(a)) => {
            let a = *a;
            world.actor_mut(a)?.obj.set_u32(offset, v)
        }
        _ => Err(ActorError::Range(format!("pair rebuild: object {object}"))),
    }
}

fn object_address(world: &World, object: usize) -> Result<u32, ActorError> {
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| ActorError::Range(format!("pair rebuild: guest address of object {object}")))
}

fn set_observed(
    world: &mut World,
    object: usize,
    pc: u32,
    value: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), ActorError> {
    let address = object_address(world, object)?.wrapping_add(0x9C);
    set_word(world, object, 0x9C, value)?;
    observe(Store {
        pc,
        address,
        width: 4,
        value,
    });
    Ok(())
}

fn set_count(world: &mut World, pc: u32, value: u32, observe: &mut dyn FnMut(Store)) {
    world.pairs.count = Some(value);
    observe(Store {
        pc,
        address: 0x0007_E528,
        width: 4,
        value,
    });
}

/// The three tests `A` and `B` share (`0x00039E58..0x00039EBC`, `0x00039F00..0x00039F5C`): whether the
/// object takes part at all. `A` supplies its group word already read before the membership clear.
fn candidate_with_a4(world: &World, o: usize, mask: u32, a4: u32) -> Result<bool, ActorError> {
    let inside = |w: u32| w & mask == w;
    if inside(a4) && inside(word(world, o, 0x164)?) && inside(word(world, o, 0x168)?) {
        return Ok(false);
    }
    Ok(word(world, o, 0xA0)? & 4 != 0 && word(world, o, 0x9C)? & 4 == 0)
}

fn candidate(world: &World, o: usize, mask: u32) -> Result<bool, ActorError> {
    let a4 = word(world, o, 0xA4)?;
    candidate_with_a4(world, o, mask, a4)
}

/// The zone byte under object `o` (`0x00039EC4..0x00039EF0`). An empty PORT leaves the
/// selector unchanged; its source LBU can alias the current DPSX allocation. Resolve only
/// that proved live owner, never resurrect the previous scene's zone allocation.
fn zone(world: &World, o: usize) -> Result<u8, ActorError> {
    object_zone(world, o, "pair rebuild", 0x0003_9EF0)
}

/// `zones[(x >> 12) + width * (z >> 12)]` of object `o`, `zones` = `[0x0007E4C8]` and `width` =
/// `[[0x0007E51C] + 0x10]`, read by the LBU at `pc`. Shared by the pair rebuild
/// (`0x00039EC4..0x00039EF0`) and the property-110 getter (`0x00042780..0x000427B4`). An index
/// outside the zone map is a typed error, not an alias of the neighbouring allocation.
pub(crate) fn object_zone(world: &World, o: usize, what: &str, pc: u32) -> Result<u8, ActorError> {
    let z = word(world, o, 0x3C)? as i32 >> 12;
    let v = &world.visibility;
    let product = v.width.wrapping_mul(z as u32);
    let x = word(world, o, 0x34)? as i32 >> 12;
    let i = (x as u32).wrapping_add(product);
    if matches!(v.zones, crate::visibility::Zones::Absent) {
        let address = world.engine.word(0x7E4C8)?.wrapping_add(i);
        let offset = address.checked_sub(world.guest.dpsx_base).filter(|offset| {
            (*offset as usize) < world.dpsx.len()
        }).ok_or_else(|| ActorError::Unsupported {
            what: format!("{what}: empty PORT zone read at {address:#010x} for object {o} has no live DPSX owner (0x{pc:08X})"),
            site: None,
        })?;
        return world.dpsx_u8(offset);
    }
    usize::try_from(i)
        .ok()
        .and_then(|i| v.zones.get(i).copied())
        .ok_or_else(|| ActorError::Unsupported {
            what: format!("{what}: zone index {i} of object {o} outside the zone map (0x{pc:08X})"),
            site: None,
        })
}

/// `fn_00039E14`: rebuilds the pair list from the object list and sets the members' bit
/// [`PAIR_MEMBER`]; returns the number of pairs found before the final clamp to the capacity.
pub fn rebuild(world: &mut World) -> Result<u32, ActorError> {
    rebuild_observed(world, |_| {})
}

/// [`rebuild`] with every completed object/global source store in execution order. The guest pair
/// buffer stores at `0x0003A050` and `0x0003A054` use the actual allocation when adopted by
/// native startup. Legacy components without that allocation retain only [`Pairs::list`].
pub fn rebuild_observed(
    world: &mut World,
    mut observe: impl FnMut(Store),
) -> Result<u32, ActorError> {
    let mut a = world.first_object();
    world.pairs.list = Some(Vec::new());
    set_count(world, 0x0003_9E20, 0, &mut observe);
    let (mask, cap) = (world.pairs.mask, world.pairs.capacity);
    let mut count = 0u32;
    while let Some(ai) = a {
        let f = word(world, ai, 0x9C)?;
        let initial_a4 = word(world, ai, 0xA4)?;
        set_observed(world, ai, 0x0003_9E64, f & !PAIR_MEMBER, &mut observe)?;
        if candidate_with_a4(world, ai, mask, initial_a4)? {
            let za = zone(world, ai)?;
            let mut b = world.first_object();
            while let Some(bi) = b {
                if bi == ai {
                    break;
                }
                if candidate(world, bi, mask)? {
                    let (a4, b4) = (word(world, ai, 0xA4)?, word(world, bi, 0xA4)?);
                    let same_zone = (a4 | b4) & 3 != 0 || zone(world, bi)? == za;
                    if same_zone {
                        let pair = (word(world, ai, 0x164)? & b4) != 0
                            || (word(world, ai, 0x168)? & b4) != 0
                            || (word(world, bi, 0x164)? & a4) != 0
                            || (word(world, bi, 0x168)? & a4) != 0;
                        if pair {
                            if count < cap {
                                let fa = word(world, ai, 0x9C)?;
                                set_observed(
                                    world,
                                    ai,
                                    0x0003_A034,
                                    fa | PAIR_MEMBER,
                                    &mut observe,
                                )?;
                                let fb = word(world, bi, 0x9C)?;
                                set_observed(
                                    world,
                                    bi,
                                    0x0003_A044,
                                    fb | PAIR_MEMBER,
                                    &mut observe,
                                )?;
                                if let Some(storage) = &mut world.pairs.native {
                                    for (pc, lane, object) in [(0x3A050, 0, ai), (0x3A054, 4, bi)] {
                                        let address =
                                            world.guest.objects.get(object).copied().ok_or_else(
                                                || {
                                                    ActorError::Range(
                                                        "native pair object address".into(),
                                                    )
                                                },
                                            )?;
                                        observe(storage.store(
                                            pc,
                                            count.wrapping_mul(8).wrapping_add(lane),
                                            address,
                                        )?);
                                    }
                                }
                                let list = world.pairs.list.as_mut().ok_or_else(|| {
                                    ActorError::Range("pair rebuild: live list absent".into())
                                })?;
                                list.push((ai, bi));
                            }
                            count = count.wrapping_add(1);
                            set_count(world, 0x0003_A06C, count, &mut observe);
                        }
                    }
                }
                b = world.next_object(bi);
            }
        }
        a = world.next_object(ai);
    }
    if cap < count {
        set_count(world, 0x0003_A0B4, cap, &mut observe);
    }
    world.pairs.rebuilds = world.pairs.rebuilds.wrapping_add(1);
    Ok(count)
}
