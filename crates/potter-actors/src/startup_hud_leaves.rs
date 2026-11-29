//! Native HUD leaves `2C420..2C51C`, `2CC7C..2CE04` and `2CE08..2D174`.
//!
//! All scalar storage and nested operations use one [`GenericOwner`]. The packet/sprite implementation
//! at `2C358` and the external text/draw helpers remain typed calls. Internal `2C420` calls execute
//! natively; this component does not substitute `2C5C8`, captured packets or successful no-ops.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const CURRENT: u32 = 0x0007_DBD0;
const FLAGS: u32 = 0x0007_DC6C;
const HEALTH: u32 = 0x0008_4A7C;
const RESOURCE: u32 = 0x0008_034C;
const TEXT_BASE: u32 = 0x0008_2F40;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// External operations required by the three HUD leaves. Argument arrays start at source `a0`.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Actual sprite builder called by `2C358`.
    Call2BC68 {
        /// Source `jal` PC.
        pc: u32,
        /// Source descriptor, ordering-table index, overlay selector and flag.
        args: [u32; 4],
    },
    /// Sprite/packet helper `2C358`; its source `v0` is not consumed by `2C420`.
    Call2C358 {
        /// Source `jal` PC, normally `2C508`.
        pc: u32,
        /// Constant descriptor `7D224`, source `a1`, `a2` and unchanged opacity `a3`.
        args: [u32; 4],
    },
    /// Text placement helper `1A340`.
    Call1A340 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a1`.
        args: [u32; 2],
    },
    /// Numeric text helper `2CAC4`.
    Call2CAC4 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
    /// Color helper `2BC40`.
    Call2BC40 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a2`.
        args: [u32; 3],
    },
    /// Draw-state helper `2BC5C`.
    Call2BC5C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Bar helper `2BBC4`.
    Call2BBC4 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0..a3`.
        args: [u32; 4],
    },
    /// Draw-state helper `2BBE4`.
    Call2BBE4 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Draw-state helper `2BC34`.
    Call2BC34 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// Draw-state helper `2BC14`.
    Call2BC14 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0` after its arithmetic shift.
        a0: u32,
    },
    /// Texture-record width helper `2C520`; its `v0` is consumed by `2D860`.
    Call2C520 {
        /// Source `jal` PC.
        pc: u32,
        /// Source relative texture index.
        a0: u32,
    },
    /// Texture-record height helper `2C574`; its `v0` is consumed by `2D860`.
    Call2C574 {
        /// Source `jal` PC.
        pc: u32,
        /// Source relative texture index.
        a0: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call2BC68 { pc, .. }
            | Self::Call2C358 { pc, .. }
            | Self::Call1A340 { pc, .. }
            | Self::Call2CAC4 { pc, .. }
            | Self::Call2BC40 { pc, .. }
            | Self::Call2BC5C { pc }
            | Self::Call2BBC4 { pc, .. }
            | Self::Call2BBE4 { pc }
            | Self::Call2BC34 { pc }
            | Self::Call2BC14 { pc, .. }
            | Self::Call2C520 { pc, .. }
            | Self::Call2C574 { pc, .. } => pc,
        }
    }
}

/// Actual owner of scalar guest storage and external HUD operations.
///
/// `call` returns the nested source `v0`. Every assigned caller leaves that value unconsumed, so these
/// functions return unit rather than inventing a scalar result for their own early and normal exits.
pub trait GenericOwner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes one nested call on this same owner and returns its source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn lh(owner: &mut impl GenericOwner, pc: u32, address: u32) -> Result<i32, ActorError> {
    Ok(i32::from(owner.read16(pc, address)? as i16))
}

/// Executes `2C358..2C41C` on the caller's descriptor and current packet cursor.
/// Source `a2/a3` are unused. The second sprite pass reloads the cursor and toggle after
/// each nested builder; zero descriptor opacity still completes the initial cursor store.
pub fn execute_2c358(owner: &mut impl GenericOwner, args: [u32; 4]) -> Result<(), ActorError> {
    let [descriptor, index, _, _] = args;
    let toggle = owner.read32(0x2C35C, 0x7DB50)?;
    let cursor = owner.read32(0x2C384, 0x7F77Cu32.wrapping_add(toggle.wrapping_shl(2)))?;
    owner.write(0x2C38C, gp(0x904), 4, cursor)?;
    if owner.read16(0x2C390, descriptor)? == 0 {
        return Ok(());
    }
    let index = index >> 1;
    owner.call(Call::Call2BC68 {
        pc: 0x2C3AC,
        args: [descriptor, index, 0, args[1] & 1],
    })?;
    let toggle = owner.read32(0x2C3B8, 0x7DB50)?;
    let cursor = owner.read32(0x2C3BC, gp(0x904))?;
    owner.write(
        0x2C3C8,
        0x7F77Cu32.wrapping_add(toggle.wrapping_shl(2)),
        4,
        cursor,
    )?;
    if owner.read8(0x2C3CC, descriptor.wrapping_add(8))? == 0 {
        return Ok(());
    }
    owner.write(0x2C3E4, gp(0x904), 4, cursor)?;
    owner.call(Call::Call2BC68 {
        pc: 0x2C3E8,
        args: [descriptor, index, 1, 1],
    })?;
    let toggle = owner.read32(0x2C3F4, 0x7DB50)?;
    let cursor = owner.read32(0x2C3F8, gp(0x904))?;
    owner.write(
        0x2C404,
        0x7F77Cu32.wrapping_add(toggle.wrapping_shl(2)),
        4,
        cursor,
    )
}

/// Executes complete HUD sprite setup `2C420..2C51C`.
///
/// `args` contains `a0..a3`, then caller stack words `+10..+1C`. This is not a wrapper around `2C5C8`:
/// after the source stores it calls `2C358(7D224, stack+14, a2, a3)`. Zero `a3` skips every store
/// and the nested call. The original callers do not consume `v0`, including the zero-`a3` path.
pub fn execute_2c420(owner: &mut impl GenericOwner, args: [u32; 8]) -> Result<(), ActorError> {
    let [x, y, sprite, opacity, stack10, stack14, flags, _stack1c] = args;
    if opacity == 0 {
        return Ok(());
    }
    owner.write(0x0002_C43C, gp(0x90C), 2, opacity)?;
    owner.write(0x0002_C440, gp(0x914), 1, stack10)?;
    if flags & 1 != 0 {
        owner.write(0x0002_C44C, gp(0x93A), 1, 1)?;
    } else {
        owner.write(0x0002_C458, gp(0x93A), 1, 0)?;
    }
    if flags & 2 != 0 {
        owner.write(0x0002_C468, gp(0x93B), 1, 1)?;
    } else {
        owner.write(0x0002_C474, gp(0x93B), 1, 0)?;
    }
    if stack10 == 0 {
        owner.write(0x0002_C484, gp(0x90C), 2, 0xFF)?;
        owner.write(0x0002_C48C, gp(0x929), 1, 1)?;
        owner.write(0x0002_C490, gp(0x934), 4, opacity)?;
        owner.write(0x0002_C494, gp(0x930), 4, opacity)?;
        owner.write(0x0002_C498, gp(0x92C), 4, opacity)?;
    } else {
        owner.write(0x0002_C4A4, gp(0x929), 1, 0)?;
        owner.write(0x0002_C4A8, gp(0x934), 4, 0)?;
        owner.write(0x0002_C4AC, gp(0x930), 4, 0)?;
        owner.write(0x0002_C4B0, gp(0x92C), 4, 0)?;
    }
    if flags & 4 != 0 {
        owner.write(0x0002_C4BC, gp(0x934), 4, 0xFF)?;
        owner.write(0x0002_C4C0, gp(0x930), 4, 0xFF)?;
        owner.write(0x0002_C4C4, gp(0x92C), 4, 0xFF)?;
    }
    if owner.read32(0x0002_C4C8, gp(0xB30))? != 0 {
        let red = owner.read32(0x0002_C4D8, gp(0xB34))?;
        let green = owner.read32(0x0002_C4DC, gp(0xB38))?;
        let blue = owner.read32(0x0002_C4E0, gp(0xB3C))?;
        owner.write(0x0002_C4E4, gp(0x92C), 4, red)?;
        owner.write(0x0002_C4E8, gp(0x930), 4, green)?;
        owner.write(0x0002_C4EC, gp(0x934), 4, blue)?;
    }
    owner.write(0x0002_C4F0, gp(0x924), 4, y)?;
    owner.write(0x0002_C500, gp(0x918), 4, sprite)?;
    owner.write(0x0002_C504, gp(0x920), 4, x)?;
    owner.call(Call::Call2C358 {
        pc: 0x0002_C508,
        args: [0x0007_D224, stack14, sprite, opacity],
    })?;
    Ok(())
}

fn language_word(
    owner: &mut impl GenericOwner,
    half_pc: u32,
    word_pc: u32,
) -> Result<i32, ActorError> {
    let language = u32::from(owner.read16(half_pc, TEXT_BASE.wrapping_add(0x1584))?);
    let selector = u32::from(owner.read8(
        half_pc.wrapping_add(0x10),
        0x0007_CE54u32.wrapping_add(language),
    )?);
    let address = TEXT_BASE
        .wrapping_add(selector.wrapping_shl(2))
        .wrapping_add(0x1B24);
    Ok(owner.read32(word_pc, address)? as i32)
}

fn draw_cac4(
    owner: &mut impl GenericOwner,
    pc: u32,
    x: u32,
    y: u32,
    value: i32,
) -> Result<(), ActorError> {
    owner.call(Call::Call2CAC4 {
        pc,
        args: [x, y, value as u32],
    })?;
    Ok(())
}

/// Executes the complete conditional numeric HUD `2CC7C..2CE04` in source order.
pub fn execute_2cc7c(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    if owner.read32(0x0002_CC80, CURRENT)? != 0 || owner.read32(0x0002_CC98, FLAGS)? & 0x800 == 0 {
        return Ok(());
    }

    if owner.read8(0x0002_CCAC, gp(0xB65))? != 0 {
        let raw = owner.read32(0x0002_CCC0, 0x0007_DC68)? as i32;
        let value = if raw < 16 { 16 } else { raw };
        let resource = owner.read32(0x0002_CCDC, RESOURCE)?;
        let text = owner.read32(0x0002_CCE4, resource.wrapping_add(0x88))?;
        owner.call(Call::Call1A340 {
            pc: 0x0002_CCE8,
            args: [text, value.wrapping_add(0x12) as u32],
        })?;
        let number = owner.read32(0x0002_CCF8, 0x0007_FA40)? as i32;
        draw_cac4(
            owner,
            0x0002_CD00,
            0xE0,
            value.wrapping_add(0x14) as u32,
            number >> 12,
        )?;
    }

    let remaining = owner.read8(0x0002_CD08, gp(0xB64))?;
    if remaining != 0 {
        let resource = owner.read32(0x0002_CD1C, RESOURCE)?;
        let text = owner.read32(0x0002_CD24, resource.wrapping_add(0x38))?;
        owner.write(0x0002_CD2C, gp(0xB64), 1, u32::from(remaining) - 1)?;
        owner.call(Call::Call1A340 {
            pc: 0x0002_CD30,
            args: [text, 0xC6],
        })?;
        let remaining = owner.read8(0x0002_CD38, gp(0xB64))?;
        if remaining & 8 != 0 {
            let number = language_word(owner, 0x0002_CD50, 0x0002_CD70)?;
            draw_cac4(owner, 0x0002_CD78, 0xE0, 0xC8, number >> 12)?;
        }
    }

    let remaining = owner.read8(0x0002_CD80, gp(0xB66))?;
    if remaining != 0 {
        let resource = owner.read32(0x0002_CD94, RESOURCE)?;
        let text = owner.read32(0x0002_CD9C, resource.wrapping_add(0x3E0))?;
        owner.write(0x0002_CDA4, gp(0xB66), 1, u32::from(remaining) - 1)?;
        owner.call(Call::Call1A340 {
            pc: 0x0002_CDA8,
            args: [text, 0xC6],
        })?;
        let remaining = owner.read8(0x0002_CDB0, gp(0xB66))?;
        if remaining & 8 != 0 {
            let number = language_word(owner, 0x0002_CDC8, 0x0002_CDE8)?;
            draw_cac4(owner, 0x0002_CDF0, 0xE0, 0xC8, number >> 12)?;
        }
    }
    Ok(())
}

fn health_target(health: u32, alternate: bool) -> i32 {
    let health = (health as i32).clamp(0, 0x8000);
    let difference = 0x8000i32.wrapping_sub(health);
    let product = if alternate {
        difference.wrapping_mul(59)
    } else {
        difference.wrapping_mul(52)
    };
    let adjusted = if product < 0 {
        product.wrapping_add(0x7FFF)
    } else {
        product
    };
    (adjusted >> 15).wrapping_add(if alternate { 3 } else { 1 })
}

fn color_call(owner: &mut impl GenericOwner, pc: u32, args: [u32; 3]) -> Result<(), ActorError> {
    owner.call(Call::Call2BC40 { pc, args })?;
    Ok(())
}

fn optional_flash(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    if owner.read32(0x0002_CF08, 0x0007_FA44)? != 0 {
        let phase = owner.read32(0x0002_CF1C, 0x0007_DC70)? & 0xF;
        let amplitude = u32::from(owner.read8(0x0002_CF30, 0x0007_D4E8u32.wrapping_add(phase))?);
        let doubled = amplitude.wrapping_shl(1);
        return color_call(
            owner,
            0x0002_CF44,
            [
                0x80u32.wrapping_sub(doubled),
                amplitude.wrapping_add(0x80),
                doubled.wrapping_add(0x80),
            ],
        );
    }

    let health = owner.read32(0x0002_CF58, HEALTH)?;
    if health >> 12 < 2 {
        let phase = owner.read32(0x0002_CF74, 0x0007_DC70)?;
        if phase & 4 != 0 {
            return color_call(owner, 0x0002_CFCC, [0xFF; 3]);
        }
    }
    let gate = owner.read32(0x0002_CF8C, 0x0007_F940)?;
    if gate & 0x2000 != 0 && 0x8000i32 < gate as i32 {
        return color_call(owner, 0x0002_CFCC, [0xFF; 3]);
    }
    let mode = u32::from(owner.read16(0x0002_CFAC, gp(0xB60))?);
    if mode & 2 != 0 && mode >= 9 {
        color_call(owner, 0x0002_CFCC, [0xFF; 3])?;
    }
    Ok(())
}

fn finish_ce08(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    owner.call(Call::Call2BC5C { pc: 0x0002_D160 })?;
    Ok(())
}

/// Executes the complete health HUD leaf `2CE08..2D174`, including native internal `2C420` calls.
///
/// Health and vertical inputs use signed source comparisons. The two health conversions use wrapping
/// multiplication by 52 or 59 and the original signed correction before an arithmetic shift. Opacity
/// is reloaded after its decrement, and all globals are reloaded after nested calls in source order.
pub fn execute_2ce08(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let flags = owner.read32(0x0002_CE0C, FLAGS)?;
    if flags & 0x1000 == 0 || lh(owner, 0x0002_CE24, gp(0xB68))? >= 0x50 {
        return Ok(());
    }
    let health = owner.read32(0x0002_CE38, HEALTH)?;
    let target = health_target(health, flags & 0x1_0000 != 0);
    let old = i32::from(owner.read8(0x0002_CEC0, gp(0xB40))?);
    let mut current = old;
    if target < old {
        owner.write(0x0002_CED4, gp(0xB40), 1, old.wrapping_sub(1) as u32)?;
        current = i32::from(owner.read8(0x0002_CED8, gp(0xB40))?);
    }
    if current < target {
        owner.write(0x0002_CEEC, gp(0xB40), 1, current.wrapping_add(1) as u32)?;
    }

    if owner.read32(0x0002_CEF4, CURRENT)? != 0 {
        owner.call(Call::Call2BC5C { pc: 0x0002_CFDC })?;
    } else {
        optional_flash(owner)?;
    }

    let flags = owner.read32(0x0002_CFE8, FLAGS)?;
    if flags & 0x1_0000 == 0 {
        let y = lh(owner, 0x0002_D004, gp(0xB68))?;
        execute_2c420(
            owner,
            [0x20, 16i32.wrapping_sub(y) as u32, 0, 0x7F, 0, 0, 0, 0],
        )?;
        let opacity = u32::from(owner.read8(0x0002_D028, gp(0xB40))?);
        owner.call(Call::Call2BBC4 {
            pc: 0x0002_D02C,
            args: [0, opacity, 0, 0],
        })?;
        let y = lh(owner, 0x0002_D03C, gp(0xB68))?;
        execute_2c420(
            owner,
            [0x20, 16i32.wrapping_sub(y) as u32, 1, 0x7F, 0, 0, 0, 0],
        )?;
        owner.call(Call::Call2BBE4 { pc: 0x0002_D058 })?;
        return finish_ce08(owner);
    }

    let sprite = owner.read32(0x0002_D06C, gp(0x9F4))?;
    let y = lh(owner, 0x0002_D070, gp(0xB68))?;
    execute_2c420(
        owner,
        [0x20, 16i32.wrapping_sub(y) as u32, sprite, 0x7F, 0, 0, 0, 0],
    )?;
    let opacity = u32::from(owner.read8(0x0002_D098, gp(0xB40))?);
    owner.call(Call::Call2BBC4 {
        pc: 0x0002_D0A0,
        args: [0, 0, 0x40u32.wrapping_sub(opacity), 0],
    })?;
    let sprite = owner.read32(0x0002_D0AC, gp(0x9F0))?;
    let y = lh(owner, 0x0002_D0B0, gp(0xB68))?;
    execute_2c420(
        owner,
        [0x20, 16i32.wrapping_sub(y) as u32, sprite, 0x7F, 0, 0, 0, 0],
    )?;
    owner.call(Call::Call2BBE4 { pc: 0x0002_D0CC })?;
    owner.call(Call::Call2BC5C { pc: 0x0002_D0D4 })?;
    if u32::from(owner.read16(0x0002_D0DC, gp(0xB62))?) & 4 != 0 {
        color_call(owner, 0x0002_D0F8, [0xFF, 0x40, 0x40])?;
    }
    let value = owner.read32(0x0002_D104, 0x0007_FB38)? as i32;
    owner.call(Call::Call2BC14 {
        pc: 0x0002_D108,
        a0: (value >> 12) as u32,
    })?;
    let sprite = owner.read32(0x0002_D114, gp(0x9FC))?;
    let y = lh(owner, 0x0002_D118, gp(0xB68))?;
    execute_2c420(
        owner,
        [
            0x190,
            16i32.wrapping_sub(y) as u32,
            sprite,
            0x7F,
            0,
            0,
            0,
            0,
        ],
    )?;
    owner.call(Call::Call2BC34 { pc: 0x0002_D134 })?;
    let sprite = owner.read32(0x0002_D140, gp(0xA00))?;
    let y = lh(owner, 0x0002_D144, gp(0xB68))?;
    execute_2c420(
        owner,
        [
            0x190,
            16i32.wrapping_sub(y) as u32,
            sprite,
            0x7F,
            0,
            0,
            0,
            0,
        ],
    )?;
    finish_ce08(owner)
}

/// Executes HUD bar `2D860(x, y, width, fill, flags)` in source order (task 038 attic timer).
///
/// Flag `0x10` selects the `97C/978` texture pair, otherwise `990/98C`; flag `4` is forwarded to
/// every `2C420`; flag `8` omits the partial fill; flag `1` right-aligns a thin fill. A fill texture
/// at least `0x20` high takes the `2BBC4/2BBE4` clip path, which uses that height (the source
/// overwrites the width register); thinner ones use `2BBF0/2BC08` with `2C520` widths. Every
/// texture global is reloaded where the source reloads it.
pub fn execute_2d860(owner: &mut impl GenericOwner, args: [u32; 5]) -> Result<(), ActorError> {
    let [x, y, width, fill, flags] = args;
    let small = flags & 4;
    let (fill_texture, back_texture) = if flags & 0x10 != 0 {
        (
            owner.read32(0x2D8AC, gp(0x97C))?,
            owner.read32(0x2D8B0, gp(0x978))?,
        )
    } else {
        (
            owner.read32(0x2D8BC, gp(0x990))?,
            owner.read32(0x2D8C0, gp(0x98C))?,
        )
    };
    let draw = |owner: &mut _, left: u32, texture: u32| {
        execute_2c420(owner, [left, y, texture, 0x7F, 0, 0, small, 0])
    };
    let height = owner.call(Call::Call2C574 {
        pc: 0x2D8C4,
        a0: fill_texture,
    })?;
    if height >= 0x20 {
        let span = owner.call(Call::Call2C574 {
            pc: 0x2D8D8,
            a0: fill_texture,
        })?;
        let left_cap = owner.read32(0x2D8E0, gp(0x994))?;
        let left_extent = owner.call(Call::Call2C574 {
            pc: 0x2D8E4,
            a0: left_cap,
        })?;
        let left_cap = owner.read32(0x2D8F8, gp(0x994))?;
        draw(owner, x.wrapping_sub(left_extent >> 1), left_cap)?;
        let right_cap = owner.read32(0x2D910, gp(0x998))?;
        let right_extent = owner.call(Call::Call2C574 {
            pc: 0x2D914,
            a0: right_cap,
        })?;
        let right_cap = owner.read32(0x2D92C, gp(0x998))?;
        draw(
            owner,
            x.wrapping_add(span).wrapping_sub(right_extent >> 1),
            right_cap,
        )?;
        if flags & 8 == 0 {
            let clipped = 0x1000u32.wrapping_sub(fill).wrapping_mul(span) >> 12;
            owner.call(Call::Call2BBC4 {
                pc: 0x2D96C,
                args: [0, 0, clipped, 0],
            })?;
            draw(owner, x, fill_texture)?;
            owner.call(Call::Call2BBE4 { pc: 0x2D994 })?;
        }
        return draw(owner, x, back_texture);
    }
    let right = x.wrapping_add(width);
    let left_cap = owner.read32(0x2D9C4, gp(0x994))?;
    let left_extent = owner.call(Call::Call2C574 {
        pc: 0x2D9C8,
        a0: left_cap,
    })?;
    let left_cap = owner.read32(0x2D9DC, gp(0x994))?;
    draw(owner, x.wrapping_sub(left_extent >> 1), left_cap)?;
    let right_cap = owner.read32(0x2D9F4, gp(0x998))?;
    let right_extent = owner.call(Call::Call2C574 {
        pc: 0x2D9F8,
        a0: right_cap,
    })?;
    let right_cap = owner.read32(0x2DA0C, gp(0x998))?;
    draw(owner, right.wrapping_sub(right_extent >> 1), right_cap)?;
    if flags & 8 == 0 {
        let texture_width = owner.call(Call::Call2C520 {
            pc: 0x2DA30,
            a0: fill_texture,
        })?;
        let filled = fill.wrapping_mul(width) >> 12;
        store_2bbf0(owner, filled, texture_width)?;
        let left = if flags & 1 != 0 {
            right.wrapping_sub(filled)
        } else {
            x
        };
        draw(owner, left, fill_texture)?;
    }
    let texture_width = owner.call(Call::Call2C520 {
        pc: 0x2DA7C,
        a0: back_texture,
    })?;
    store_2bbf0(owner, width, texture_width)?;
    draw(owner, x, back_texture)?;
    // 2BC08: the clip-width flag is cleared.
    owner.write(0x2BC08, gp(0xB1C), 4, 0)
}

/// Leaf `2BBF0(a0, a1)`: both words, then the enabling flag.
pub(crate) fn store_2bbf0(
    owner: &mut impl GenericOwner,
    a0: u32,
    a1: u32,
) -> Result<(), ActorError> {
    owner.write(0x2BBF4, gp(0xB20), 4, a0)?;
    owner.write(0x2BBF8, gp(0xB24), 4, a1)?;
    owner.write(0x2BBFC, gp(0xB1C), 4, 1)
}
