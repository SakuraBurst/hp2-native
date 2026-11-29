//! Native hidden-HUD update `2D1F4..2D7E8` from `US.GAM` (`usgam.o` bias `F800`).
//!
//! Scalar storage and nested operations belong to one [`GenericOwner`]. Numeric, sprite and text
//! callees remain typed boundaries. Their argument arrays contain only values consumed by the
//! callee: `2C918` has no unused `a3`, and `2C420` has no unread caller-stack `+1C` value.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const CURRENT: u32 = 0x0007_DBD0;
const UI_VALUE: u32 = 0x0007_DC68;
const FLAGS: u32 = 0x0007_DC6C;
const RESOURCE: u32 = 0x0008_034C;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// Typed nested operations used by the hidden-HUD update.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Conditional numeric HUD `2CC7C`; no argument registers are consumed.
    Call2CC7C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Numeric text wrapper `2C918`; `a2` is the `%d` value consumed by its nested formatter.
    Call2C918 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
    /// Sprite setup `2C420`.
    Call2C420 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a3`, then caller stack `+10`, `+14` and `+18`.
        args: [u32; 7],
    },
    /// Text placement `1A954`.
    Call1A954 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
    /// Numeric text placement `2CBBC`.
    Call2CBBC {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
    /// ASCII-to-UTF16 conversion `393B4`.
    Call393B4 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a1`.
        args: [u32; 2],
    },
    /// UTF16 text placement `1A36C`.
    Call1A36C {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call2CC7C { pc }
            | Self::Call2C918 { pc, .. }
            | Self::Call2C420 { pc, .. }
            | Self::Call1A954 { pc, .. }
            | Self::Call2CBBC { pc, .. }
            | Self::Call393B4 { pc, .. }
            | Self::Call1A36C { pc, .. } => pc,
        }
    }
}

/// Actual owner of guest scalar storage and explicit nested HUD services.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one nested call and returns its source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn lh(owner: &mut impl GenericOwner, pc: u32, address: u32) -> Result<u32, ActorError> {
    Ok(i32::from(owner.read16(pc, address)? as i16) as u32)
}

#[derive(Clone, Copy)]
struct FadeOps {
    step_load: u32,
    step_store: u32,
    unsigned_load: u32,
    value_store: u32,
    clamp_store: u32,
}

#[derive(Clone, Copy)]
struct FadeSites {
    decrease: FadeOps,
    increase: FadeOps,
}

const fn ops(
    step_load: u32,
    step_store: u32,
    unsigned_load: u32,
    value_store: u32,
    clamp_store: u32,
) -> FadeOps {
    FadeOps {
        step_load,
        step_store,
        unsigned_load,
        value_store,
        clamp_store,
    }
}

const fn fade_sites(decrease: FadeOps, increase: FadeOps) -> FadeSites {
    FadeSites { decrease, increase }
}

fn fade(
    owner: &mut impl GenericOwner,
    offset: u32,
    sites: FadeSites,
    decrease: Option<u32>,
) -> Result<(), ActorError> {
    let ops = if decrease.is_some() {
        sites.decrease
    } else {
        sites.increase
    };
    let address = gp(offset);
    let step_address = gp(0xB98).wrapping_add((offset - 0xB68) / 2);
    if let Some(signed) = decrease {
        if signed as i32 >= 56 {
            owner.write(ops.step_store, step_address, 1, 16)?;
        } else {
            let old_step = owner.read8(ops.step_load, step_address)?;
            if old_step >= 3 {
                owner.write(ops.step_store, step_address, 1, u32::from(old_step) - 1)?;
            }
        }
    } else {
        let old_step = owner.read8(ops.step_load, step_address)?;
        if old_step < 16 {
            owner.write(ops.step_store, step_address, 1, u32::from(old_step) + 1)?;
        }
    }
    let step = u32::from(owner.read8(ops.unsigned_load.wrapping_sub(4), step_address)?) >> 1;
    let old = u32::from(owner.read16(ops.unsigned_load, address)?);
    let value = if decrease.is_some() {
        old.wrapping_sub(step)
    } else {
        old.wrapping_add(step)
    };
    owner.write(ops.value_store, address, 2, value)?;
    if decrease.is_some() && (value << 16) as i32 >= 0 {
        return Ok(());
    }
    if decrease.is_none() && (value as u16 as i16) < 81 {
        return Ok(());
    }
    owner.write(
        ops.clamp_store,
        address,
        2,
        if decrease.is_some() { 0 } else { 80 },
    )
}

#[derive(Clone, Copy)]
struct NumberSprite {
    offset: u32,
    resource: u32,
    value_load: u32,
    base_load: u32,
    resource_load: u32,
    number_call: u32,
    sprite_value_load: u32,
    sprite_base_load: u32,
    stack_stores: [u32; 3],
    sprite_call: u32,
    number_x: u32,
    sprite_x: u32,
    sprite: u32,
}

fn draw_sprite(
    owner: &mut impl GenericOwner,
    pc: u32,
    stack: u32,
    stack_stores: [u32; 3],
    args: [u32; 4],
) -> Result<(), ActorError> {
    for (pc, offset) in stack_stores.into_iter().zip([0x10, 0x14, 0x18]) {
        owner.write(pc, stack.wrapping_add(offset), 4, 0)?;
    }
    let [x, y, sprite, opacity] = args;
    owner.call(Call::Call2C420 {
        pc,
        args: [x, y, sprite, opacity, 0, 0, 0],
    })?;
    Ok(())
}

fn finish_number_sprite(
    owner: &mut impl GenericOwner,
    site: NumberSprite,
    stack: u32,
) -> Result<(), ActorError> {
    let value = lh(owner, site.sprite_value_load, gp(site.offset))?;
    let base = owner.read32(site.sprite_base_load, UI_VALUE)?;
    draw_sprite(
        owner,
        site.sprite_call,
        stack,
        site.stack_stores,
        [site.sprite_x, base.wrapping_sub(value), site.sprite, 0x7F],
    )
}

fn draw_number_sprite(
    owner: &mut impl GenericOwner,
    site: NumberSprite,
    stack: u32,
) -> Result<(), ActorError> {
    let value = lh(owner, site.value_load, gp(site.offset))?;
    if value as i32 >= 80 {
        return Ok(());
    }
    let adjusted = value.wrapping_sub(0x12);
    let base = owner.read32(site.base_load, UI_VALUE)?;
    let number = owner.read32(site.resource_load, site.resource)?;
    owner.call(Call::Call2C918 {
        pc: site.number_call,
        args: [
            site.number_x,
            base.wrapping_sub(adjusted),
            (number as i32 >> 12) as u32,
        ],
    })?;
    finish_number_sprite(owner, site, stack)
}

/// Executes the complete hidden-HUD update through its `2D7E8` delay slot.
///
/// `entry_sp` is the caller's stack pointer on entry to `2D1F4`; the source local frame starts at
/// `entry_sp - 0x58`. Native Rust owns call/return control; ABI saved-RA stores are not guest data.
/// Parent `2E050` discards `v0`, so every nested scalar return is discarded too.
pub fn execute(owner: &mut impl GenericOwner, entry_sp: u32) -> Result<(), ActorError> {
    let stack = entry_sp.wrapping_sub(0x58);
    let current = owner.read32(0x0002_D1F8, CURRENT)?;
    if current != 0 {
        return Ok(());
    }

    let flags = owner.read32(0x0002_D20C, FLAGS)?;
    owner.write(
        if flags & 0x200 == 0 { 0x2D220 } else { 0x2D22C },
        gp(0xB54),
        4,
        if flags & 0x200 == 0 { 0 } else { 4 },
    )?;
    let timer = owner.read32(0x0002_D230, gp(0xB54))?;
    let decrease = if timer != 0 {
        let signed = lh(owner, 0x0002_D240, gp(0xB6C))?;
        owner.write(0x0002_D244, gp(0xB54), 4, timer.wrapping_sub(1))?;
        Some(signed)
    } else {
        None
    };
    fade(
        owner,
        0xB6C,
        fade_sites(
            ops(0x2D254, 0x2D268, 0x2D270, 0x2D27C, 0x2D28C),
            ops(0x2D298, 0x2D2AC, 0x2D2B4, 0x2D2C0, 0x2D2D8),
        ),
        decrease,
    )?;

    let decrease = if (owner.read32(0x0002_D2E0, 0x0007_FA54)? as i32 >> 12) != 0 {
        Some(lh(owner, 0x0002_D2F4, gp(0xB7C))?)
    } else {
        None
    };
    fade(
        owner,
        0xB7C,
        fade_sites(
            ops(0x2D308, 0x2D31C, 0x2D324, 0x2D330, 0x2D340),
            ops(0x2D34C, 0x2D360, 0x2D368, 0x2D374, 0x2D38C),
        ),
        decrease,
    )?;

    let decrease = if (owner.read32(0x0002_D394, 0x0007_FA5C)? as i32 >> 12) != 0 {
        Some(lh(owner, 0x0002_D3A8, gp(0xB7A))?)
    } else {
        None
    };
    fade(
        owner,
        0xB7A,
        fade_sites(
            ops(0x2D3BC, 0x2D3D0, 0x2D3D8, 0x2D3E4, 0x2D3F4),
            ops(0x2D400, 0x2D414, 0x2D41C, 0x2D428, 0x2D440),
        ),
        decrease,
    )?;

    let decrease = if (owner.read32(0x0002_D448, 0x0007_FA58)? as i32 >> 12) != 0 {
        Some(lh(owner, 0x0002_D45C, gp(0xB78))?)
    } else {
        None
    };
    fade(
        owner,
        0xB78,
        fade_sites(
            ops(0x2D470, 0x2D484, 0x2D48C, 0x2D498, 0x2D4A8),
            ops(0x2D4B4, 0x2D4C8, 0x2D4D0, 0x2D4DC, 0x2D4F4),
        ),
        decrease,
    )?;

    owner.call(Call::Call2CC7C { pc: 0x2D4F8 })?;

    draw_number_sprite(
        owner,
        NumberSprite {
            offset: 0xB7A,
            resource: 0x0007_FA50,
            value_load: 0x2D500,
            base_load: 0x2D51C,
            resource_load: 0x2D524,
            number_call: 0x2D52C,
            sprite_value_load: 0x2D53C,
            sprite_base_load: 0x2D544,
            stack_stores: [0x2D54C, 0x2D550, 0x2D554],
            sprite_call: 0x2D558,
            number_x: 0x112,
            sprite_x: 0xF2,
            sprite: 0x20,
        },
        stack,
    )?;
    draw_number_sprite(
        owner,
        NumberSprite {
            offset: 0xB78,
            resource: 0x0007_FA4C,
            value_load: 0x2D560,
            base_load: 0x2D57C,
            resource_load: 0x2D584,
            number_call: 0x2D58C,
            sprite_value_load: 0x2D59C,
            sprite_base_load: 0x2D5A4,
            stack_stores: [0x2D5AC, 0x2D5B0, 0x2D5B4],
            sprite_call: 0x2D5B8,
            number_x: 0x112,
            sprite_x: 0xF2,
            sprite: 0x1F,
        },
        stack,
    )?;
    draw_number_sprite(
        owner,
        NumberSprite {
            offset: 0xB7C,
            resource: 0x0007_FA48,
            value_load: 0x2D5C0,
            base_load: 0x2D5DC,
            resource_load: 0x2D5E4,
            number_call: 0x2D5EC,
            sprite_value_load: 0x2D5FC,
            sprite_base_load: 0x2D604,
            stack_stores: [0x2D60C, 0x2D610, 0x2D614],
            sprite_call: 0x2D618,
            number_x: 0x100,
            sprite_x: 0xE0,
            sprite: 0x1E,
        },
        stack,
    )?;

    let value = lh(owner, 0x0002_D620, gp(0xB6C))?;
    if (value as i32) < 80 {
        let resource = owner.read32(0x0002_D634, 0x0008_4850)?;
        let flags = owner.read32(0x0002_D63C, FLAGS)?;
        owner.write(0x0002_D64C, 0x0007_E458, 4, resource)?;
        if flags & 2 == 0 {
            let base = owner.read32(0x0002_D660, UI_VALUE)?;
            owner.call(Call::Call2C918 {
                pc: 0x2D668,
                args: [
                    0x100,
                    base.wrapping_sub(value.wrapping_sub(0x12)),
                    resource >> 12,
                ],
            })?;
            let value = lh(owner, 0x0002_D678, gp(0xB6C))?;
            let base = owner.read32(0x0002_D680, UI_VALUE)?;
            draw_sprite(
                owner,
                0x2D694,
                stack,
                [0x2D688, 0x2D68C, 0x2D690],
                [0xE0, base.wrapping_sub(value), 2, 0x7F],
            )?;
        }
    }

    let flags = owner.read32(0x0002_D6A0, FLAGS)?;
    if flags & 0x20_0000 == 0 || owner.read32(0x0002_D6B8, UI_VALUE)? != 0x20 {
        return Ok(());
    }
    let number = owner.read32(0x0002_D6CC, 0x0007_FA40)? as i32;
    if number > 0 {
        let table = owner.read32(0x0002_D6E0, RESOURCE)?;
        let text = owner.read32(0x0002_D6E8, table.wrapping_add(0x38))?;
        owner.call(Call::Call1A954 {
            pc: 0x2D6EC,
            args: [text, 0x100, 0xBE],
        })?;
        let number = owner.read32(0x0002_D6FC, 0x0007_FA40)?;
        owner.call(Call::Call2CBBC {
            pc: 0x2D704,
            args: [0x110, 0xBE, (number as i32 >> 12) as u32],
        })?;
        let table = owner.read32(0x0002_D710, RESOURCE)?;
        let text = owner.read32(0x0002_D718, table.wrapping_add(0x88))?;
        owner.call(Call::Call1A954 {
            pc: 0x2D71C,
            args: [text, 0x100, 0xCD],
        })?;
        let number = owner.read32(0x0002_D72C, 0x0007_FA90)?;
        owner.call(Call::Call2CBBC {
            pc: 0x2D734,
            args: [0x110, 0xCD, (number as i32 >> 12) as u32],
        })?;
        return Ok(());
    }

    let table = owner.read32(0x0002_D748, RESOURCE)?;
    let text = owner.read32(0x0002_D750, table.wrapping_add(0xD0))?;
    owner.call(Call::Call1A954 {
        pc: 0x2D754,
        args: [text, 0x100, 0xBE],
    })?;
    owner.call(Call::Call393B4 {
        pc: 0x2D764,
        args: [0x0007_D51C, stack.wrapping_add(0x20)],
    })?;
    owner.call(Call::Call1A36C {
        pc: 0x2D774,
        args: [stack.wrapping_add(0x20), 0x110, 0xBE],
    })?;
    let table = owner.read32(0x0002_D780, RESOURCE)?;
    let text = owner.read32(0x0002_D788, table.wrapping_add(0xCC))?;
    owner.call(Call::Call1A954 {
        pc: 0x2D78C,
        args: [text, 0x100, 0xCD],
    })?;
    let number = owner.read32(0x0002_D798, 0x0007_FA90)?;
    owner.write(0x0002_D7A0, stack.wrapping_add(0x41), 1, 0)?;
    let digit = 0x44u32.wrapping_sub((number as i32 >> 12) as u32);
    owner.write(0x0002_D7AC, stack.wrapping_add(0x40), 1, digit)?;
    if digit & 0xFF == 0x44 {
        owner.write(0x0002_D7C0, stack.wrapping_add(0x40), 1, 0x46)?;
    }
    owner.call(Call::Call393B4 {
        pc: 0x2D7C4,
        args: [stack.wrapping_add(0x40), stack.wrapping_add(0x20)],
    })?;
    owner.call(Call::Call1A36C {
        pc: 0x2D7D4,
        args: [stack.wrapping_add(0x20), 0x110, 0xCD],
    })?;
    Ok(())
}
