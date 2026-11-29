//! The owner-relative record request `fn_000543B8` of ops `0x1A3`/`0x1A7` and the flag defaults
//! `fn_000538E8` that op `0x1A7` applies to the descriptor template first (task 019, part B).
//!
//! `fn_000543B8(obj, desc)` takes the record position from the requesting object instead of the
//! VM stack (op `0x1A4` pops it, [`crate::effects::op_1a4`]) and then makes the same request
//! `fn_00054070` as op `0x1A4`; that request and its constructor are [`Effects::request`] and are
//! not repeated here. Both ops pass the executing object as `obj` (`a0` of the op handler, unchanged).
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | op `0x1A3`: pop one word (`0x000553A4..0x000553B4`), then `fn_000543B8(obj, word + 0x10)` (`0x000553B8`, delay slot `0x000553BC`); the word is not checked | `fn_0005539C` (table word `0x000705F4`) | the VM glue, then [`request`] |
//! | op `0x1A7`: no stack word; `fn_000538E8(0x0007DA44)` (`0x000555A8`), then `fn_000543B8(obj, 0x0007DA44)` (`0x000555B4`) | `fn_0005558C` (table word `0x00070604`) | [`default_flags`] on the template, then [`request`] |
//! | flag defaults of a descriptor, stored in place (`+0x40`) | `fn_000538E8` | [`default_flags`], [`default_flag_stores`] |
//! | the owner's position words `+0x34/+0x38/+0x3C` (`0x000543D8..0x000543E0`) plus the descriptor's signed halfwords `+0x08/+0x0A/+0x0C` (`lh`, `addu`, `0x000544FC..0x00054534`) | `fn_000543B8` | [`resolve`] |
//! | `fn_00054070(obj, desc, &position)` (`0x00054538..0x00054544`) | `fn_000543B8` | [`request`] → [`Effects::request`] |
//!
//! The owner word `+0x40` is read too (`0x000543E4`) and passed as a fourth word of the position;
//! the constructor copies that word into the record's `+0x24` (`0x00053BE0`, `0x00053BF0`) and
//! overwrites it with the descriptor halfword `+0x3E` at once (`0x00053BFC`), so it changes nothing
//! and is no input here ([`OwnerInput`]). `fn_00054070` and the constructor read nothing else of the
//! position block; of the owner the constructor reads only `+0x28`, under descriptor flag `0x8000`,
//! which [`Effects::create`] does not cover.
//!
//! Tasks017/019 reach flag `0x80000000` clear (115 requests of object `0x0019FC24`). Task041
//! additionally reaches the random-offset branch: signed offsets plus unsigned `rand() % range`
//! for each nonzero unsigned range halfword `+0x0E/+0x10/+0x12`. Zero ranges consume no RNG.
//! All directions of `fn_000538E8` only set
//! or clear flag bits; the window takes the one without a store, the others are ported from the
//! instructions and checked synthetically.

use crate::ActorError;
use crate::actor::Block;
use crate::effects::{DESCRIPTOR_BYTES, Descriptor, Effects};
use crate::math::Lcg;

/// Descriptor flag of `fn_000543B8`: a random part for each offset (`0x00054400`).
pub const FLAG_RANDOM_OFFSETS: u32 = 0x8000_0000;

/// The words of the requesting object that change the result of `fn_000543B8`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnerInput {
    /// `+0x34/+0x38/+0x3C`: the position words (script properties 1..3), read at
    /// `0x000543D8..0x000543E0`.
    pub position: [i32; 3],
}

impl OwnerInput {
    /// The words from an object's guest bytes (starting at the object's `+0x00`).
    pub fn from_guest(object: &[u8]) -> Result<Self, ActorError> {
        let w = |o: usize| -> Result<i32, ActorError> {
            let b = object.get(o..o + 4).ok_or_else(|| {
                ActorError::Range(format!(
                    "owner word {o:#x} of a {}-byte object",
                    object.len()
                ))
            })?;
            let mut x = [0u8; 4];
            x.copy_from_slice(b);
            Ok(i32::from_le_bytes(x))
        };
        Ok(OwnerInput {
            position: [w(0x34)?, w(0x38)?, w(0x3C)?],
        })
    }

    /// The words from a ported object block (an error for a pointer word there).
    pub fn of_block(object: &Block) -> Result<Self, ActorError> {
        Ok(OwnerInput {
            position: [object.i32(0x34)?, object.i32(0x38)?, object.i32(0x3C)?],
        })
    }
}

/// One store of `fn_000538E8` to the descriptor's flags word `+0x40`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagStore {
    /// The `sw` instruction.
    pub pc: u32,
    /// The stored word.
    pub value: u32,
}

/// The stores `fn_000538E8` makes for a flags word, in order (none, one, two or three): flag
/// `0x4000` when none of `0x00020007` is set (`0x00053904`), then flag `0x00200000` when none of
/// `0x01700000` is set (`0x00053920`), then flag `0x1000` cleared when `0x00010000` is set
/// (`0x0005393C`, stored even if `0x1000` was clear). Each test reads the word as the previous
/// store left it (reload at `0x00053908`/`0x00053924`).
pub fn default_flag_stores(flags: u32) -> Vec<FlagStore> {
    let mut out = Vec::new();
    let mut f = flags;
    // 0x000538E8..0x00053904
    if f & 0x0002_0007 == 0 {
        f |= 0x4000;
        out.push(FlagStore {
            pc: 0x0005_3904,
            value: f,
        });
    }
    // 0x00053910..0x00053920
    if f & 0x0170_0000 == 0 {
        f |= 0x0020_0000;
        out.push(FlagStore {
            pc: 0x0005_3920,
            value: f,
        });
    }
    // 0x00053924..0x0005393C (`addiu $2, $zero, -0x1001`: the mask 0xFFFFEFFF)
    if f & 0x0001_0000 != 0 {
        f &= !0x1000;
        out.push(FlagStore {
            pc: 0x0005_393C,
            value: f,
        });
    }
    out
}

/// `fn_000538E8(desc)`: the flag defaults of [`default_flag_stores`], stored in the descriptor's
/// `+0x40` in place (op `0x1A7` applies it to the template at `0x0007DA44`, so a change persists).
pub fn default_flags(desc: &mut Descriptor) -> Result<(), ActorError> {
    let Some(last) = default_flag_stores(desc.flags()).last().copied() else {
        return Ok(());
    };
    desc.0
        .get_mut(0x40..DESCRIPTOR_BYTES)
        .ok_or_else(|| ActorError::Range("descriptor flags word".into()))?
        .copy_from_slice(&last.value.to_le_bytes());
    Ok(())
}

/// The part of `fn_000543B8` before `fn_00054070`: the position `owner + offset` per axis, the
/// offset the signed descriptor halfword `+0x08/+0x0A/+0x0C` (`lh`), the sum a 32-bit `addu`
/// (wrapping). With [`FLAG_RANDOM_OFFSETS`], each nonzero unsigned range consumes one shared
/// RNG call in X/Y/Z order before adding its unsigned remainder. The no-random branch and zero
/// ranges consume none; this happens before the downstream allocation can fail.
pub fn resolve(
    rand: &mut dyn Lcg,
    owner: OwnerInput,
    desc: &Descriptor,
) -> Result<[i32; 3], ActorError> {
    let mut position = owner.position;
    for (k, p) in position.iter_mut().enumerate() {
        let mut offset = i32::from(desc.u16(0x08 + 2 * k) as i16);
        if desc.flags() & FLAG_RANDOM_OFFSETS != 0 {
            let range = u32::from(desc.u16(0x0E + 2 * k));
            if range != 0 {
                let site = match k {
                    0 => 0x54424,
                    1 => 0x54474,
                    _ => 0x544C4,
                };
                offset = offset.wrapping_add((rand.rand_at(site) % range) as i32);
            }
        }
        *p = p.wrapping_add(offset);
    }
    Ok(position)
}

/// `fn_000543B8(obj, desc)`: [`resolve`], then the request `fn_00054070` ([`Effects::request`])
/// with `owner` (object-table index of `obj`) as the record's owner. Returns what
/// [`Effects::request`] returns.
pub fn request(
    fx: &mut Effects,
    rand: &mut dyn Lcg,
    owner: usize,
    input: OwnerInput,
    desc: &Descriptor,
) -> Result<Option<u16>, ActorError> {
    let position = resolve(rand, input, desc)?;
    // 0x00054538..0x00054544
    fx.request(rand, Some(owner), desc, position)
}
