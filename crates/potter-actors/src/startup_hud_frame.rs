//! Native HUD frame `2E050..2FA04` from `US.GAM` (`usgam.o` bias `F800`).
//!
//! Scalar guest storage and nested services belong to one [`GenericOwner`]. Formatting, text,
//! geometry and packet callees remain typed operations; this module does not synthesize glyphs or
//! printf results. Every completed call/store retains its source PC and errors preserve the prefix.

use crate::ActorError;

const GP: u32 = 0x0007_C918;
const FLAGS: u32 = 0x0007_DC6C;
const CURRENT: u32 = 0x0007_DBD0;
const COUNTER: u32 = 0x0007_DC70;

const fn gp(offset: u32) -> u32 {
    GP.wrapping_add(offset)
}

/// Typed nested operations used by the HUD frame. `args` contains `a0..a3`, then stack `+10..+1C`.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `2C714(a0)`.
    Call2C714 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0`.
        a0: u32,
    },
    /// `2C7A0`.
    Call2C7A0 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2D1F4`.
    Call2D1F4 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2DAE8`.
    Call2DAE8 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2CE08`.
    Call2CE08 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2CC7C`.
    Call2CC7C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2C918`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call2C918 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 4],
    },
    /// `2C420`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call2C420 {
        /// Source `jal` PC.
        pc: u32,
        /// Register and stack arguments.
        args: [u32; 8],
    },
    /// `2D178`.
    Call2D178 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 4],
    },
    /// `2BBC4`.
    Call2BBC4 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 4],
    },
    /// `2BBE4`.
    Call2BBE4 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2BC5C`.
    Call2BC5C {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2D7EC`.
    Call2D7EC {
        /// Source `jal` PC.
        pc: u32,
        /// Register and stack arguments.
        args: [u32; 8],
    },
    /// `2BC08`.
    Call2BC08 {
        /// Source `jal` PC.
        pc: u32,
    },
    /// `2BBF0`.
    Call2BBF0 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 2],
    },
    /// `2C520`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call2C520 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0`.
        a0: u32,
    },
    /// `2C574`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call2C574 {
        /// Source `jal` PC.
        pc: u32,
        /// Source `a0`.
        a0: u32,
    },
    /// `1A340`.
    Call1A340 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 2],
    },
    /// `2CBBC`.
    Call2CBBC {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 3],
    },
    /// `610CC`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call610CC {
        /// Source `jal` PC.
        pc: u32,
        /// Caller stack destination and source register arguments.
        args: [u32; 3],
    },
    /// `6577C`; its scalar `v0` is returned by [`GenericOwner::call`].
    Call6577C {
        /// Source `jal` PC.
        pc: u32,
        /// Caller stack destination.
        buffer: u32,
    },
    /// `2CA10`.
    Call2CA10 {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 3],
    },
    /// `2C97C`.
    Call2C97C {
        /// Source `jal` PC.
        pc: u32,
        /// Source register arguments.
        args: [u32; 4],
    },
    /// `2D860`.
    Call2D860 {
        /// Source `jal` PC.
        pc: u32,
        /// Register arguments and source stack `+10`.
        args: [u32; 5],
    },
    /// `2DF44`.
    Call2DF44 {
        /// Source `jal` PC.
        pc: u32,
    },
}

impl Call {
    /// Guest PC of the source `jal` instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::Call2C714 { pc, .. }
            | Self::Call2C7A0 { pc }
            | Self::Call2D1F4 { pc }
            | Self::Call2DAE8 { pc }
            | Self::Call2CE08 { pc }
            | Self::Call2CC7C { pc }
            | Self::Call2C918 { pc, .. }
            | Self::Call2C420 { pc, .. }
            | Self::Call2D178 { pc, .. }
            | Self::Call2BBC4 { pc, .. }
            | Self::Call2BBE4 { pc }
            | Self::Call2BC5C { pc }
            | Self::Call2D7EC { pc, .. }
            | Self::Call2BC08 { pc }
            | Self::Call2BBF0 { pc, .. }
            | Self::Call2C520 { pc, .. }
            | Self::Call2C574 { pc, .. }
            | Self::Call1A340 { pc, .. }
            | Self::Call2CBBC { pc, .. }
            | Self::Call610CC { pc, .. }
            | Self::Call6577C { pc, .. }
            | Self::Call2CA10 { pc, .. }
            | Self::Call2C97C { pc, .. }
            | Self::Call2D860 { pc, .. }
            | Self::Call2DF44 { pc } => pc,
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
    /// Executes one nested call and returns the source `v0`, or zero when the source ignores it.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

fn lb(owner: &mut impl GenericOwner, pc: u32, address: u32) -> Result<u32, ActorError> {
    Ok(i32::from(owner.read8(pc, address)? as i8) as u32)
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

const fn fade_sites(decrease: FadeOps, increase: FadeOps) -> FadeSites {
    FadeSites { decrease, increase }
}

fn draw420(owner: &mut impl GenericOwner, pc: u32, args: [u32; 8]) -> Result<u32, ActorError> {
    owner.call(Call::Call2C420 { pc, args })
}

fn finish(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let counter = owner.read32(0x0002_F9D4, COUNTER)?.wrapping_add(1);
    owner.write(0x0002_F9E4, COUNTER, 4, counter)
}

/// Executes the complete native HUD frame in source order through `2FA04`.
pub fn execute_2e050(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    if (owner.read32(0x0002_E054, 0x0007_DC68)? as i32) > 0
        || owner.read32(0x0002_E07C, 0x0007_DC64)? != 0
        || lb(owner, 0x0002_E090, 0x0007_EBCC)? != 0
    {
        if owner.read32(0x0002_E0A0, gp(0xC4C))? == 0 {
            owner.call(Call::Call2C714 {
                pc: 0x0002_E0B0,
                a0: 1,
            })?;
        }
        owner.call(Call::Call2D1F4 { pc: 0x0002_E0B8 })?;
        owner.write(0x0002_E0C4, gp(0xC4C), 4, 1)?;
        return Ok(());
    }
    let current = owner.read32(0x0002_E0D4, CURRENT)?;
    owner.write(0x0002_E0D8, gp(0xC4C), 4, 0)?;
    if current != 0 {
        for (pc, offset, width, value) in [
            (0x2E0EC, 0xB68, 2, 0),
            (0x2E0F0, 0xB98, 1, 0),
            (0x2E0F4, 0xB6A, 2, 0),
            (0x2E0F8, 0xB99, 1, 0),
            (0x2E0FC, 0xB6C, 2, 0),
            (0x2E100, 0xB9A, 1, 0),
            (0x2E104, 0xB6E, 2, 0),
            (0x2E108, 0xB9B, 1, 0),
            (0x2E10C, 0xB70, 2, 0),
            (0x2E110, 0xB9C, 1, 0),
            (0x2E114, 0xB76, 2, 0x50),
        ] {
            owner.write(pc, gp(offset), width, value)?;
        }
        let a0 = owner.read32(0x0002_E118, 0x0008_4860)?;
        let a1 = owner.read32(0x0002_E11C, 0x0008_4850)?;
        let signed = lb(owner, 0x0002_E120, 0x0008_4500)?.wrapping_shl(12);
        for (pc, offset, width, value) in [
            (0x2E128, 0xB9F, 1, 0x10),
            (0x2E12C, 0xB72, 2, 0x50),
            (0x2E130, 0xB9D, 1, 0x10),
            (0x2E134, 0xB74, 2, 0x50),
            (0x2E138, 0xB9E, 1, 0x10),
            (0x2E13C, 0xB5C, 2, 0),
            (0x2E140, 0xB5E, 2, 0),
            (0x2E144, 0xB60, 2, 0),
            (0x2E148, 0xB62, 2, 0),
        ] {
            owner.write(pc, gp(offset), width, value)?;
        }
        owner.write(0x0002_E150, gp(0xB48), 4, a0)?;
        owner.write(0x0002_E158, 0x0007_E458, 4, a1)?;
        owner.write(0x0002_E15C, gp(0xB4C), 4, signed)?;
    } else {
        let same = ops(0x2E17C, 0x2E190, 0x2E198, 0x2E1A4, 0x2E1B4);
        let signed = lh(owner, 0x0002_E168, gp(0xB68))?;
        fade(owner, 0xB68, fade_sites(same, same), Some(signed))?;
        let old = owner.read32(0x0002_E1BC, gp(0xB48))?;
        let current = owner.read32(0x0002_E1C0, 0x0008_4860)?;
        let timer = if old != current {
            owner.call(Call::Call2C7A0 { pc: 0x0002_E1D0 })?;
            let timer = owner.read32(0x0002_E1D8, gp(0xB50))?;
            if timer == 0 {
                let old = owner.read32(0x0002_E1E8, gp(0xB48))?;
                owner.write(0x0002_E1F0, 0x0008_4860, 4, old)?;
                owner.read32(0x0002_E1F4, gp(0xB50))?
            } else {
                timer
            }
        } else {
            owner.read32(0x0002_E1F4, gp(0xB50))?
        };
        let decrease = if timer != 0 {
            let signed = lh(owner, 0x0002_E204, gp(0xB6A))?;
            owner.write(0x0002_E210, gp(0xB50), 4, timer.wrapping_sub(1))?;
            Some(signed)
        } else {
            None
        };
        fade(
            owner,
            0xB6A,
            fade_sites(
                ops(0x2E21C, 0x2E230, 0x2E238, 0x2E244, 0x2E254),
                ops(0x2E260, 0x2E274, 0x2E27C, 0x2E288, 0x2E2A0),
            ),
            decrease,
        )?;
        let flags = owner.read32(0x0002_E2A8, FLAGS)?;
        if flags & 0x200 == 0 {
            owner.write(0x0002_E2BC, gp(0xB54), 4, 0)?;
        } else {
            owner.write(0x0002_E2C8, gp(0xB54), 4, 4)?;
        }
        let timer = owner.read32(0x0002_E2CC, gp(0xB54))?;
        let decrease = if timer != 0 {
            let signed = lh(owner, 0x0002_E2DC, gp(0xB6C))?;
            owner.write(0x0002_E2E0, gp(0xB54), 4, timer.wrapping_sub(1))?;
            Some(signed)
        } else {
            None
        };
        fade(
            owner,
            0xB6C,
            fade_sites(
                ops(0x2E2F0, 0x2E304, 0x2E30C, 0x2E318, 0x2E328),
                ops(0x2E334, 0x2E348, 0x2E350, 0x2E35C, 0x2E378),
            ),
            decrease,
        )?;
        let signed = lb(owner, 0x0002_E380, 0x0008_4500)?.wrapping_shl(12);
        if owner.read32(0x0002_E384, gp(0xB4C))? != signed {
            owner.write(0x0002_E394, gp(0xB58), 4, 0x40)?;
        }
        let timer = owner.read32(0x0002_E398, gp(0xB58))?;
        let decrease = if timer != 0 {
            let signed = lh(owner, 0x0002_E3A8, gp(0xB6E))?;
            owner.write(0x0002_E3AC, gp(0xB58), 4, timer.wrapping_sub(1))?;
            Some(signed)
        } else {
            None
        };
        fade(
            owner,
            0xB6E,
            fade_sites(
                ops(0x2E3BC, 0x2E3D0, 0x2E3D8, 0x2E3E4, 0x2E3F4),
                ops(0x2E400, 0x2E414, 0x2E41C, 0x2E428, 0x2E440),
            ),
            decrease,
        )?;
        let same = ops(0x2E458, 0x2E46C, 0x2E474, 0x2E480, 0x2E490);
        let signed = lh(owner, 0x0002_E444, gp(0xB70))?;
        fade(owner, 0xB70, fade_sites(same, same), Some(signed))?;
        let decrease = if owner.read32(0x0002_E498, FLAGS)? & 1 != 0 {
            Some(lh(owner, 0x0002_E4AC, gp(0xB72))?)
        } else {
            None
        };
        fade(
            owner,
            0xB72,
            fade_sites(
                ops(0x2E4C0, 0x2E4D4, 0x2E4DC, 0x2E4E8, 0x2E4F8),
                ops(0x2E504, 0x2E518, 0x2E520, 0x2E52C, 0x2E544),
            ),
            decrease,
        )?;
        let decrease = if lh(owner, 0x0002_E548, gp(0xB42))? != 0 {
            Some(lh(owner, 0x0002_E558, gp(0xB74))?)
        } else {
            None
        };
        fade(
            owner,
            0xB74,
            fade_sites(
                ops(0x2E56C, 0x2E580, 0x2E588, 0x2E594, 0x2E5A4),
                ops(0x2E5B0, 0x2E5C4, 0x2E5CC, 0x2E5D8, 0x2E5F0),
            ),
            decrease,
        )?;
        let decrease = if owner.read32(0x0002_E5F8, FLAGS)? & 0x82 != 0 {
            Some(lh(owner, 0x0002_E60C, gp(0xB76))?)
        } else {
            None
        };
        fade(
            owner,
            0xB76,
            fade_sites(
                ops(0x2E620, 0x2E634, 0x2E63C, 0x2E648, 0x2E658),
                ops(0x2E664, 0x2E678, 0x2E680, 0x2E68C, 0x2E6A4),
            ),
            decrease,
        )?;
        for (load_pc, store_pc, offset) in [
            (0x2E6A8, 0x2E6B8, 0xB5C),
            (0x2E6BC, 0x2E6CC, 0xB5E),
            (0x2E6D0, 0x2E6E0, 0xB60),
            (0x2E6E4, 0x2E6F4, 0xB62),
        ] {
            let value = owner.read16(load_pc, gp(offset))?;
            if value != 0 {
                owner.write(store_pc, gp(offset), 2, u32::from(value) - 1)?;
            }
        }
    }
    if owner.read32(0x0002_E6FC, FLAGS)? & 0x2000 != 0 && owner.read32(0x0002_E714, CURRENT)? == 0 {
        owner.call(Call::Call2DAE8 { pc: 0x0002_E724 })?;
        return Ok(());
    }

    if owner.read8(0x0002_E738, 0x0007_E480)? != 1 {
        let flags = owner.read32(0x0002_E74C, FLAGS)?;
        if flags & 0x82 == 0 {
            owner.call(Call::Call2CE08 { pc: 0x0002_E8F0 })?;
        } else if flags & 2 == 0 {
            if owner.read32(0x0002_E84C, CURRENT)? != 0 {
                owner.call(Call::Call2CE08 { pc: 0x0002_E8F0 })?;
            } else {
                let y = lh(owner, 0x0002_E864, gp(0xB76))?;
                draw420(
                    owner,
                    0x2E878,
                    [0x20, 0x10u32.wrapping_sub(y), 0x1E, 0x7F, 0, 0, 0, 0],
                )?;
                let value = owner.read32(0x0002_E88C, 0x0007_F9F8)?;
                let width = ((value.wrapping_mul(3) << 4) as i32 >> 12) as u32;
                owner.call(Call::Call2BBC4 {
                    pc: 0x2E8A8,
                    args: [0, 0x30u32.wrapping_sub(width), 0, 0],
                })?;
                let icon = owner.read32(0x0002_E8B0, gp(0x970))?;
                if icon != 0 {
                    let y = lh(owner, 0x0002_E8C4, gp(0xB76))?;
                    draw420(
                        owner,
                        0x2E8D8,
                        [0x28, 0x14u32.wrapping_sub(y), icon, 0x7F, 0, 0, 0, 0],
                    )?;
                }
                owner.call(Call::Call2BBE4 { pc: 0x2E8E0 })?;
            }
        } else if flags & 0x40 == 0 {
            if owner.read32(0x0002_E830, CURRENT)? != 0 {
                owner.call(Call::Call2CE08 { pc: 0x0002_E8F0 })?;
            }
        } else if owner.read32(0x0002_E774, CURRENT)? == 0 {
            let index = (owner.read32(0x0002_E788, 0x0007_F9E8)? as i32 >> 12) as u32;
            if index < 8 {
                let target = owner.read32(0x0002_E7AC, 0x0007_AE1Cu32.wrapping_add(index << 2))?;
                let digit = match target {
                    0x2E7BC => 0x1E,
                    0x2E7C4 => 0x1F,
                    0x2E7CC => 0x20,
                    0x2E7D4 => 0x21,
                    0x2E7DC => 0x22,
                    0x2E7E4 => 0x23,
                    0x2E7EC => 0x24,
                    0x2E7F4 => 0x25,
                    _ => {
                        return Err(ActorError::Unsupported {
                            what: format!("HUD jump-table target {target:08X}"),
                            site: None,
                        });
                    }
                };
                let x = (owner.read32(0x0002_E7FC, 0x0007_F9EC)? as i32 >> 12) as u32;
                let y = (owner.read32(0x0002_E804, 0x0007_F9F0)? as i32 >> 12) as u32;
                draw420(owner, 0x2E81C, [x, y, digit, 0x7F, 0, 0, 0, 0])?;
            }
        } else {
            owner.call(Call::Call2CE08 { pc: 0x0002_E8F0 })?;
        }
    }

    if lh(owner, 0x0002_E8F8, gp(0xB6A))? as i32 >= 80 {
        owner.call(Call::Call2CC7C { pc: 0x2EA5C })?;
    } else {
        let current = owner.read32(0x0002_E910, CURRENT)?;
        if current == 0 {
            let progress = owner.read32(0x0002_E920, 0x0008_4860)?;
            let old = owner.read32(0x0002_E924, gp(0xB48))?;
            let mut next = old;
            if progress < old {
                next = old.wrapping_sub(0x1000);
                owner.write(0x2E938, gp(0xB48), 4, next)?;
                next = owner.read32(0x0002_E93C, gp(0xB48))?;
            }
            if next < progress {
                owner.write(0x2E960, gp(0xB48), 4, next.wrapping_add(0x1000))?;
            }
        } else {
            let progress = owner.read32(0x0002_E958, 0x0008_4860)?;
            owner.write(0x2E960, gp(0xB48), 4, progress)?;
        }
        let flags = owner.read32(0x0002_E96C, FLAGS)?;
        if flags & 0x20082 == 0 || owner.read32(0x0002_E984, CURRENT)? != 0 {
            let mode = owner.read8(0x0002_E998, 0x0007_E480)?;
            let (pc, x, base, value, progress): (u32, u32, u32, u32, u32) = if mode == 1 {
                let value = lh(owner, 0x0002_E9B4, gp(0xB6A))?;
                let progress = owner.read32(0x0002_E9B8, 0x0008_4860)?;
                (0x2E9C0, 0x132, 0x2A, value, progress)
            } else if flags & 0x10000 == 0 {
                let value = lh(owner, 0x0002_E9F4, gp(0xB6A))?;
                let progress = owner.read32(0x0002_E9F8, 0x0008_4860)?;
                (0x2EA00, 0x60, 0x22, value, progress)
            } else {
                let value = lh(owner, 0x0002_EA18, gp(0xB6A))?;
                let progress = owner.read32(0x0002_EA1C, 0x0008_4860)?;
                (0x2EA24, 0x88, 0x22, value, progress)
            };
            owner.call(Call::Call2C918 {
                pc,
                args: [
                    x,
                    base.wrapping_sub(value),
                    (progress as i32 >> 12) as u32,
                    0,
                ],
            })?;
            let value = lh(
                owner,
                if mode == 1 { 0x0002_E9D4 } else { 0x0002_EA38 },
                gp(0xB6A),
            )?;
            let (x, y): (u32, u32) = if mode == 1 {
                (0x112, 0x18)
            } else if flags & 0x10000 == 0 {
                (0x40, 0x10)
            } else {
                (0x68, 0x10)
            };
            draw420(
                owner,
                0x2EA4C,
                [x, y.wrapping_sub(value), 3, 0x7F, 0, 0, 0, 0],
            )?;
            owner.call(Call::Call2BC5C { pc: 0x2EA54 })?;
        }
        owner.call(Call::Call2CC7C { pc: 0x2EA5C })?;
    }
    execute_tail(owner)
}

fn execute_tail(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    let value = lh(owner, 0x0002_EA64, gp(0xB6C))?;
    if value as i32 >= 80 {
        // No resource draw at this opacity.
    } else {
        let resource = owner.read32(0x0002_EA78, 0x0008_4850)?;
        let mode = owner.read8(0x0002_EA80, 0x0007_E480)?;
        owner.write(0x0002_EA8C, 0x0007_E458, 4, resource)?;
        if mode == 1 {
            owner.call(Call::Call2C918 {
                pc: 0x2EAA4,
                args: [0x1D2, 0x2Au32.wrapping_sub(value), resource >> 12, 0],
            })?;
            let value = lh(owner, 0x0002_EAB8, gp(0xB6C))?;
            draw420(
                owner,
                0x2EB20,
                [0x1AE, 0x18u32.wrapping_sub(value), 2, 0x7F, 0, 0, 0, 0],
            )?;
        } else {
            let flags = owner.read32(0x0002_EAC8, FLAGS)?;
            let masked = flags & 0x20802;
            if masked != 0 && owner.read32(0x0002_EAE0, CURRENT)? == 0 {
                // The source skips both resource primitives.
            } else {
                owner.call(Call::Call2C918 {
                    pc: 0x2EAF8,
                    args: [0x13C, 0x22u32.wrapping_sub(value), resource >> 12, 0],
                })?;
                let value = lh(owner, 0x0002_EB0C, gp(0xB6C))?;
                draw420(
                    owner,
                    0x2EB20,
                    [0x118, 0x10u32.wrapping_sub(value), 2, 0x7F, 0, 0, 0, 0],
                )?;
            }
        }
    }

    let signed = lh(owner, 0x0002_EB28, gp(0xB6E))?;
    let unsigned = u32::from(owner.read16(0x0002_EB2C, gp(0xB6E))?);
    let mut skip_current_reload = false;
    if signed as i32 >= 80 {
        // No secondary resource draw.
    } else if owner.read8(0x0002_EB40, 0x0007_E480)? == 1 {
        let x = (owner.read32(0x0002_EB64, gp(0xB4C))? << 4) as i32 >> 16;
        let y = ((0x2Au32.wrapping_sub(unsigned) << 16) as i32 >> 16) as u32;
        owner.call(Call::Call2D178 {
            pc: 0x2EB70,
            args: [x as u32, 0x18, 0x17A, y],
        })?;
        let value = lh(owner, 0x0002_EB84, gp(0xB6E))?;
        draw420(
            owner,
            0x2EC38,
            [0x156, 0x18u32.wrapping_sub(value), 0x1B, 0x7F, 0, 0, 0, 0],
        )?;
    } else {
        let progress = lb(owner, 0x0002_EB98, 0x0008_4500)?.wrapping_shl(12);
        let masked = owner.read32(0x0002_EBA0, FLAGS)? & 0x20802;
        owner.write(0x0002_EBAC, gp(0xB4C), 4, progress)?;
        if masked == 0 {
            if owner.read32(0x0002_EBBC, CURRENT)? == 0 {
                owner.call(Call::Call2C918 {
                    pc: 0x2EBD8,
                    args: [0xE4, 0x22u32.wrapping_sub(signed), progress >> 12, 0],
                })?;
                let value = lh(owner, 0x0002_EC24, gp(0xB6E))?;
                draw420(
                    owner,
                    0x2EC38,
                    [0xC0, 0x10u32.wrapping_sub(value), 0x1B, 0x7F, 0, 0, 0, 0],
                )?;
            } else {
                let y = ((0x22u32.wrapping_sub(unsigned) << 16) as i32 >> 16) as u32;
                owner.call(Call::Call2D178 {
                    pc: 0x2EC10,
                    args: [(progress as i32 >> 12) as u32, 0x18, 0xE4, y],
                })?;
                let value = lh(owner, 0x0002_EC24, gp(0xB6E))?;
                draw420(
                    owner,
                    0x2EC38,
                    [0xC0, 0x10u32.wrapping_sub(value), 0x1B, 0x7F, 0, 0, 0, 0],
                )?;
            }
        } else if owner.read32(0x0002_EBEC, CURRENT)? == 0 {
            skip_current_reload = true;
        } else {
            let y = ((0x22u32.wrapping_sub(unsigned) << 16) as i32 >> 16) as u32;
            owner.call(Call::Call2D178 {
                pc: 0x2EC10,
                args: [(progress as i32 >> 12) as u32, 0x18, 0xE4, y],
            })?;
            let value = lh(owner, 0x0002_EC24, gp(0xB6E))?;
            draw420(
                owner,
                0x2EC38,
                [0xC0, 0x10u32.wrapping_sub(value), 0x1B, 0x7F, 0, 0, 0, 0],
            )?;
        }
    }

    if !skip_current_reload && owner.read32(0x0002_EC44, CURRENT)? != 0 {
        owner.write(0x0002_F7D4, gp(0xB42), 2, 0)?;
        owner.write(0x0002_F7D8, gp(0xB44), 1, 0x10)?;
    } else {
        let y = lh(owner, 0x0002_EC54, gp(0xB74))?
            .wrapping_add(0xC8)
            .wrapping_shl(12);
        let active = owner.read32(0x0002_EC5C, 0x0007_F794)?;
        owner.write(0x0002_EC6C, 0x0007_FBD4, 4, y)?;
        if active != 0 {
            owner.write(0x0002_EC7C, 0x0007_E378, 4, active)?;
        }
        let flags = owner.read32(0x0002_EC84, FLAGS)?;
        let base_x = if flags & 2 != 0 {
            0
        } else if flags & 1 == 0 {
            0x60
        } else {
            0x20
        };
        let timer = u32::from(owner.read16(0x0002_ECA4, gp(0xB5C))?);
        let mut color = 0u32;
        if timer & 2 != 0 && timer >= 9 {
            color = u32::from(owner.read32(0x0002_ECC8, CURRENT)? == 0) << 2;
        }
        if owner.read32(0x0002_ECDC, FLAGS)? & 2 != 0 {
            let value = lh(owner, 0x0002_ECF8, gp(0xB76))?;
            draw420(
                owner,
                0x2ED0C,
                [0x190, 0x10u32.wrapping_sub(value), 0x14, 0x7F, 0, 0, 0, 0],
            )?;
            let resource = owner.read32(0x0002_ED20, 0x0007_E378)?;
            let width = (resource.wrapping_mul(3) << 4) >> 12;
            owner.call(Call::Call2BBC4 {
                pc: 0x2ED3C,
                args: [0, 0x30u32.wrapping_sub(width), 0, 0],
            })?;
            let value = lh(owner, 0x0002_ED50, gp(0xB76))?;
            draw420(
                owner,
                0x2ED64,
                [0x194, 0x14u32.wrapping_sub(value), 0x15, 0x7F, 0, 0, 0, 0],
            )?;
            owner.call(Call::Call2BBE4 { pc: 0x2ED6C })?;
            let icon = owner.read32(0x0002_ED74, gp(0x96C))?;
            if icon != 0 {
                let value = lh(owner, 0x0002_ED84, gp(0xB76))?;
                draw420(
                    owner,
                    0x2ED98,
                    [0x1C0, 0x14u32.wrapping_sub(value), icon, 0x7F, 0, 0, 0, 0],
                )?;
            }
        }
        let active = owner.read32(0x0002_EDA4, 0x0007_E378)?;
        owner.write(
            if active == 0 { 0x2EDC0 } else { 0x2EDB4 },
            gp(0xB42),
            2,
            if active == 0 { 0 } else { 0x100 },
        )?;
        if lh(owner, 0x0002_EDC4, gp(0xB42))? != 0 {
            let flags = owner.read32(0x0002_EDD8, FLAGS)?;
            if flags & 2 == 0 {
                execute_lower_hud(owner, base_x, color, flags)?;
            }
        }
    }

    if lh(owner, 0x0002_F7DC, gp(0xB72))? as i32 >= 80 {
        // No primary counter draw.
    } else {
        let layout = owner.read8(0x0002_F7F0, gp(0xB67))?;
        let (x, width, mut y) = if layout == 0 {
            let width = measure520(owner, 0x2F804, 0x95C)?;
            (
                0x70,
                width,
                lh(owner, 0x0002_F80C, gp(0xB72))?.wrapping_add(0xE0),
            )
        } else if layout == 1 {
            let width = measure520(owner, 0x2F824, 0x95C)?;
            (
                0x190,
                width,
                lh(owner, 0x0002_F82C, gp(0xB72))?.wrapping_add(0xE0),
            )
        } else {
            let total = measure574(owner, 0x2F83C, 0x95C)?;
            let x = (0x200u32.wrapping_sub(total) >> 1).wrapping_add(0x10);
            let width = measure520(owner, 0x2F854, 0x95C)?;
            (
                x,
                width,
                lh(owner, 0x0002_F85C, gp(0xB72))?.wrapping_add(0xD8),
            )
        };
        y = y.wrapping_sub(width);
        let flags = owner.read32(0x0002_F870, FLAGS)?;
        if flags & 0x100000 != 0 {
            let byte = lb(owner, 0x0002_F888, 0x0008_44FB)?;
            owner.call(Call::Call610CC {
                pc: 0x2F890,
                args: [0x20, 0x0007_D568, byte],
            })?;
            let length = owner.call(Call::Call6577C {
                pc: 0x2F898,
                buffer: 0x20,
            })?;
            owner.call(Call::Call2CA10 {
                pc: 0x2F8AC,
                args: [0x20, x.wrapping_sub(length << 4), y],
            })?;
        } else if flags & 0x20 == 0 {
            let text = owner.read32(0x0002_F8C8, gp(0x95C))?;
            let width = owner.call(Call::Call2C520 {
                pc: 0x2F8CC,
                a0: text,
            })?;
            let byte = lb(owner, 0x0002_F8E0, 0x0008_44FB)?;
            owner.call(Call::Call2C97C {
                pc: 0x2F8E4,
                args: [
                    x.wrapping_add(0x30),
                    y.wrapping_add(width).wrapping_sub(6),
                    byte,
                    0,
                ],
            })?;
        }
        let timer = u32::from(owner.read16(0x0002_F8EC, gp(0xB5E))?);
        let mut color = 0u32;
        if timer & 2 != 0 && timer >= 9 {
            color = u32::from(owner.read32(0x0002_F910, CURRENT)? == 0) << 2;
        }
        let text = owner.read32(0x0002_F928, gp(0x95C))?;
        draw420(owner, 0x2F938, [x, y, text, 0x7F, 0, 0, color, 0])?;
    }

    let flags = owner.read32(0x0002_F944, FLAGS)?;
    let mut skip_current_reload = false;
    if flags & 0x20000 != 0 {
        if owner.read32(0x0002_F95C, CURRENT)? == 0 {
            owner.call(Call::Call2DF44 { pc: 0x2F96C })?;
        } else {
            skip_current_reload = true;
        }
    }
    if skip_current_reload || owner.read32(0x0002_F978, CURRENT)? != 0 {
        for (pc, offset, width, value) in [
            (0x2F98C, 0xB76, 2, 0x50),
            (0x2F990, 0xB9F, 1, 0x10),
            (0x2F994, 0xB6A, 2, 0x50),
            (0x2F998, 0xB99, 1, 0x10),
            (0x2F99C, 0xB50, 4, 0),
            (0x2F9A0, 0xB6C, 2, 0x50),
            (0x2F9A4, 0xB9A, 1, 0x10),
            (0x2F9A8, 0xB54, 4, 0),
            (0x2F9AC, 0xB6E, 2, 0x50),
            (0x2F9B0, 0xB9B, 1, 0x10),
            (0x2F9B4, 0xB58, 4, 0),
            (0x2F9B8, 0xB70, 2, 0x50),
            (0x2F9BC, 0xB9C, 1, 0x10),
            (0x2F9C0, 0xB72, 2, 0x50),
            (0x2F9C4, 0xB9D, 1, 0x10),
            (0x2F9C8, 0xB74, 2, 0x50),
            (0x2F9CC, 0xB9E, 1, 0x10),
        ] {
            owner.write(pc, gp(offset), width, value)?;
        }
    }
    finish(owner)
}

fn measure520(owner: &mut impl GenericOwner, pc: u32, offset: u32) -> Result<u32, ActorError> {
    let text = owner.read32(pc.wrapping_sub(4), gp(offset))?;
    owner.call(Call::Call2C520 { pc, a0: text })
}

fn measure574(owner: &mut impl GenericOwner, pc: u32, offset: u32) -> Result<u32, ActorError> {
    let text = owner.read32(pc.wrapping_sub(4), gp(offset))?;
    owner.call(Call::Call2C574 { pc, a0: text })
}

fn scaled_248(value: u32) -> u32 {
    value.wrapping_mul(31).wrapping_shl(3) >> 12
}

#[derive(Clone, Copy)]
enum LowerCommonPath {
    Icon960,
    Icon964,
}

fn draw_lower_common(
    owner: &mut impl GenericOwner,
    base_x: u32,
    color: u32,
    center: u32,
    path: LowerCommonPath,
) -> Result<(), ActorError> {
    match path {
        LowerCommonPath::Icon960 => {
            let y = lh(owner, 0x0002_F098, gp(0xB74))?;
            draw420(
                owner,
                0x2F0AC,
                [
                    base_x | 0x11A,
                    y.wrapping_add(0xC8),
                    0x16,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
            let y = lh(owner, 0x0002_F0C0, gp(0xB74))?;
            draw420(
                owner,
                0x2F0D4,
                [
                    base_x.wrapping_add(0x22),
                    y.wrapping_add(0xC8),
                    0x16,
                    0x7F,
                    0,
                    0,
                    color | 1,
                    0,
                ],
            )?;
            owner.call(Call::Call2BBF0 {
                pc: 0x2F0E0,
                args: [center, 0x18],
            })?;
            let center = base_x.wrapping_add(0x28);
            let y = lh(owner, 0x0002_F0F4, gp(0xB74))?;
            draw420(
                owner,
                0x2F108,
                [center, y.wrapping_add(0xC8), 0x14, 0x7F, 0, 0, color, 0],
            )?;
            owner.call(Call::Call2BBF0 {
                pc: 0x2F114,
                args: [0xF8, 0x18],
            })?;
        }
        LowerCommonPath::Icon964 => {
            let y = lh(owner, 0x0002_F1A4, gp(0xB74))?;
            draw420(
                owner,
                0x2F1B8,
                [
                    base_x | 0x11A,
                    y.wrapping_add(0xC8),
                    0x16,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
            let y = lh(owner, 0x0002_F1CC, gp(0xB74))?;
            draw420(
                owner,
                0x2F1E0,
                [
                    base_x.wrapping_add(0x22),
                    y.wrapping_add(0xC8),
                    0x16,
                    0x7F,
                    0,
                    0,
                    color | 1,
                    0,
                ],
            )?;
            let text = owner.read32(0x0002_F1E8, gp(0x960))?;
            if text != 0 {
                let width = owner.call(Call::Call2C520 {
                    pc: 0x2F1F8,
                    a0: text,
                })?;
                let text = owner.read32(0x0002_F200, gp(0x960))?;
                let value = lh(owner, 0x0002_F204, gp(0xB74))?;
                draw420(
                    owner,
                    0x2F224,
                    [
                        base_x.wrapping_add(value).wrapping_add(0x114),
                        value.wrapping_add(0xE0).wrapping_sub(width),
                        text,
                        0x7F,
                        0,
                        0,
                        color,
                        0,
                    ],
                )?;
            }
            owner.call(Call::Call2BBF0 {
                pc: 0x2F230,
                args: [center, 0x18],
            })?;
            let right = base_x.wrapping_sub(center.wrapping_sub(0x120));
            let y = lh(owner, 0x0002_F244, gp(0xB74))?;
            draw420(
                owner,
                0x2F258,
                [right, y.wrapping_add(0xC8), 0x14, 0x7F, 0, 0, color, 0],
            )?;
            owner.call(Call::Call2BBF0 {
                pc: 0x2F264,
                args: [0xF8, 0x18],
            })?;
        }
    }
    let y = lh(owner, 0x0002_F274, gp(0xB74))?;
    draw420(
        owner,
        0x2F288,
        [
            base_x.wrapping_add(0x28),
            y.wrapping_add(0xC8),
            0x15,
            0x7F,
            0,
            0,
            color,
            0,
        ],
    )?;
    owner.call(Call::Call2BC08 { pc: 0x2F290 })?;
    Ok(())
}

fn execute_lower_hud(
    owner: &mut impl GenericOwner,
    base_x: u32,
    color: u32,
    flags: u32,
) -> Result<(), ActorError> {
    let mut common_done = false;
    if flags & 0x400 != 0 {
        let active = owner.read32(0x0002_EDF8, 0x0007_E378)?;
        let center = scaled_248(active);
        owner.call(Call::Call2BC08 { pc: 0x2EE0C })?;
        if (center as i32) < 0x52 {
            owner.call(Call::Call2D7EC {
                pc: 0x2EE3C,
                args: [0x40, 0x40, 0xFF, 0, 0, 0x80, base_x.wrapping_add(0x28), 0],
            })?;
        }
        if (center as i32) < 0xA4 {
            owner.call(Call::Call2D7EC {
                pc: 0x2EE80,
                args: [
                    0xFF,
                    0,
                    0,
                    if (center as i32) < 0x53 { 0xFF } else { 0x80 },
                    0,
                    0,
                    base_x.wrapping_add(0x7A),
                    0,
                ],
            })?;
        }
        if (center as i32) < 0xF6 {
            let (a3, stack0) = if (center as i32) < 0xA5 {
                (0xFF, 0x80)
            } else {
                (0x80, 0x40)
            };
            owner.call(Call::Call2D7EC {
                pc: 0x2EECC,
                args: [0xFF, 0x80, 0, a3, stack0, 0, base_x.wrapping_add(0xCC), 0],
            })?;
        }
        let y = lh(owner, 0x0002_EEDC, gp(0xB74))?;
        draw420(
            owner,
            0x2EEF0,
            [
                base_x.wrapping_add(0x24),
                y.wrapping_add(0xC8),
                0x21,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
        let y = lh(owner, 0x0002_EF00, gp(0xB74))?;
        draw420(
            owner,
            0x2EF14,
            [
                base_x | 0x112,
                y.wrapping_add(0xC8),
                0x20,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
        owner.call(Call::Call2BBF0 {
            pc: 0x2EF20,
            args: [center, 0x18],
        })?;
        let center = base_x.wrapping_add(0x28);
        let y = lh(owner, 0x0002_EF34, gp(0xB74))?;
        draw420(
            owner,
            0x2EF48,
            [center, y.wrapping_add(0xC8), 0x14, 0x7F, 0, 0, color, 0],
        )?;
        owner.call(Call::Call2BBF0 {
            pc: 0x2EF54,
            args: [0x52, 0x18],
        })?;
        let y = lh(owner, 0x0002_EF64, gp(0xB74))?;
        draw420(
            owner,
            0x2EF78,
            [center, y.wrapping_add(0xC8), 0x1E, 0x7F, 0, 0, color, 0],
        )?;
        let y = lh(owner, 0x0002_EF88, gp(0xB74))?;
        draw420(
            owner,
            0x2EF9C,
            [
                base_x.wrapping_add(0x7A),
                y.wrapping_add(0xC8),
                0x1F,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
        let y = lh(owner, 0x0002_F274, gp(0xB74))?;
        draw420(
            owner,
            0x2F288,
            [
                base_x.wrapping_add(0xCC),
                y.wrapping_add(0xC8),
                0x18,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
        owner.call(Call::Call2BC08 { pc: 0x2F290 })?;
        common_done = true;
    } else if owner.read32(0x0002_EFB0, gp(0x960))? != 0 && flags & 8 != 0 {
        let active = owner.read32(0x0002_EFCC, 0x0007_E378)?;
        let initial_text = owner.read32(0x0002_EFD0, gp(0x958))?;
        let center = scaled_248(active);
        if initial_text != 0 {
            let width = owner.call(Call::Call2C520 {
                pc: 0x2EFE8,
                a0: initial_text,
            })?;
            let text = owner.read32(0x0002_EFF4, gp(0x958))?;
            let value = lh(owner, 0x0002_EFF8, gp(0xB74))?;
            draw420(
                owner,
                0x2F010,
                [
                    base_x,
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
        let initial_text = owner.read32(0x0002_F018, gp(0x960))?;
        if initial_text != 0 && owner.read32(0x0002_F02C, FLAGS)? & 8 != 0 {
            let width = owner.call(Call::Call2C520 {
                pc: 0x2F040,
                a0: initial_text,
            })?;
            let bar = lh(owner, 0x0002_F048, gp(0xB42))? as i32;
            let scale = owner.read32(0x0002_F050, 0x0007_F95C)? as i32;
            let text = owner.read32(0x0002_F05C, gp(0x960))?;
            let value = lh(owner, 0x0002_F060, gp(0xB74))?;
            let x = (scale.wrapping_mul(bar) >> 12) as u32;
            draw420(
                owner,
                0x2F088,
                [
                    base_x.wrapping_add(x).wrapping_add(value),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
        draw_lower_common(owner, base_x, color, center, LowerCommonPath::Icon960)?;
        common_done = true;
    } else {
        let initial_text = owner.read32(0x0002_F124, gp(0x964))?;
        if initial_text != 0 && owner.read32(0x0002_F138, FLAGS)? & 0x80000 != 0 {
            let active = owner.read32(0x0002_F150, 0x0007_E378)?;
            let center = scaled_248(active);
            let width = owner.call(Call::Call2C520 {
                pc: 0x2F164,
                a0: initial_text,
            })?;
            let text = owner.read32(0x0002_F174, gp(0x964))?;
            let value = lh(owner, 0x0002_F178, gp(0xB74))?;
            draw420(
                owner,
                0x2F194,
                [
                    base_x
                        .wrapping_add(0xF8)
                        .wrapping_sub(center)
                        .wrapping_add(value),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
            draw_lower_common(owner, base_x, color, center, LowerCommonPath::Icon964)?;
            common_done = true;
        }
    }
    if common_done {
        return Ok(());
    }

    let flags = owner.read32(0x0002_F2A4, FLAGS)?;
    if flags & 0x4000 != 0 {
        for (offset, extra, load_pc, total_pc, width_pc, text_pc, y_pc, draw_pc) in [
            (
                0x9D0, 0x105, 0x2F2B8, 0x2F2C8, 0x2F2DC, 0x2F2E8, 0x2F2EC, 0x2F304,
            ),
            (
                0x9D4, 0x9E, 0x2F30C, 0x2F31C, 0x2F330, 0x2F33C, 0x2F340, 0x2F358,
            ),
            (
                0x9D8, 0x3C, 0x2F360, 0x2F370, 0x2F384, 0x2F390, 0x2F394, 0x2F3AC,
            ),
        ] {
            let initial_text = owner.read32(load_pc, gp(offset))?;
            if initial_text == 0 {
                continue;
            }
            let total = owner.call(Call::Call2C574 {
                pc: total_pc,
                a0: initial_text,
            })?;
            let width = measure520(owner, width_pc, offset)?;
            let x = base_x
                .wrapping_add(extra)
                .wrapping_sub(total >> 1)
                .wrapping_sub(if offset == 0x9D0 { 6 } else { 0 });
            let text = owner.read32(text_pc, gp(offset))?;
            let y = lh(owner, y_pc, gp(0xB74))?;
            draw420(
                owner,
                draw_pc,
                [
                    x,
                    y.wrapping_add(0xD4).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
    }
    if owner.read32(0x0002_F3B8, FLAGS)? & 0x40000 != 0 {
        let initial_text = owner.read32(0x0002_F3CC, gp(0x960))?;
        if initial_text != 0 {
            let total = owner.call(Call::Call2C574 {
                pc: 0x2F3DC,
                a0: initial_text,
            })?;
            let width = measure520(owner, 0x2F3EC, 0x960)?;
            let text = owner.read32(0x0002_F3F8, gp(0x960))?;
            let value = lh(owner, 0x0002_F3FC, gp(0xB74))?;
            draw420(
                owner,
                0x2F414,
                [
                    base_x.wrapping_add(0xF8).wrapping_add(total >> 1),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
    }
    if owner.read32(0x0002_F420, FLAGS)? & 0x8000 != 0 {
        let active = owner.read32(0x0002_F438, 0x0007_E378)?;
        let center = scaled_248(active);
        let initial_text = owner.read32(0x0002_F43C, gp(0x9E0))?;
        if initial_text != 0 {
            let total = owner.call(Call::Call2C574 {
                pc: 0x2F454,
                a0: initial_text,
            })?;
            let width = measure520(owner, 0x2F464, 0x9E0)?;
            let text = owner.read32(0x0002_F470, gp(0x9E0))?;
            let value = lh(owner, 0x0002_F474, gp(0xB74))?;
            draw420(
                owner,
                0x2F48C,
                [
                    base_x.wrapping_add(center).wrapping_add(total >> 1),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
        let initial_text = owner.read32(0x0002_F494, gp(0x9E4))?;
        if initial_text != 0 {
            let total = owner.call(Call::Call2C574 {
                pc: 0x2F4A4,
                a0: initial_text,
            })?;
            let width = measure520(owner, 0x2F4B4, 0x9E4)?;
            let text = owner.read32(0x0002_F4C0, gp(0x9E4))?;
            let value = lh(owner, 0x0002_F4C4, gp(0xB74))?;
            draw420(
                owner,
                0x2F4DC,
                [
                    base_x.wrapping_add(total >> 1),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
    }
    if owner.read32(0x0002_F4E8, FLAGS)? & 0x10000 != 0 {
        let active = owner.read32(0x0002_F500, 0x0007_E378)?;
        let center = scaled_248(active);
        let initial_text = owner.read32(0x0002_F504, gp(0x9E8))?;
        if initial_text != 0 {
            let total = owner.call(Call::Call2C574 {
                pc: 0x2F51C,
                a0: initial_text,
            })?;
            let width = measure520(owner, 0x2F52C, 0x9E8)?;
            let text = owner.read32(0x0002_F538, gp(0x9E8))?;
            let value = lh(owner, 0x0002_F53C, gp(0xB74))?;
            draw420(
                owner,
                0x2F554,
                [
                    base_x.wrapping_add(center).wrapping_add(total >> 1),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
        let initial_text = owner.read32(0x0002_F55C, gp(0x9EC))?;
        if initial_text != 0 {
            let total = owner.call(Call::Call2C574 {
                pc: 0x2F56C,
                a0: initial_text,
            })?;
            let width = measure520(owner, 0x2F57C, 0x9EC)?;
            let text = owner.read32(0x0002_F588, gp(0x9EC))?;
            let value = lh(owner, 0x0002_F58C, gp(0xB74))?;
            draw420(
                owner,
                0x2F5A4,
                [
                    base_x.wrapping_add(total >> 1),
                    value.wrapping_add(0xE0).wrapping_sub(width),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
        }
    }
    let value = owner.read32(0x0002_F5B0, 0x0007_F710)?;
    if value != 0 {
        let product = i64::from(value as i32) * 0xF8000;
        let center = (((product >> 12) as u32) as i32 >> 12) as u32;
        let total = owner.call(Call::Call2C574 {
            pc: 0x2F5E4,
            a0: 0x1C,
        })?;
        let value = lh(owner, 0x0002_F600, gp(0xB74))?;
        draw420(
            owner,
            0x2F614,
            [
                base_x
                    .wrapping_add(center)
                    .wrapping_add(0x28)
                    .wrapping_sub(total >> 1),
                value.wrapping_add(0xD8),
                0x1C,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
        if owner.read32(0x0002_F620, 0x0007_FA40)? != 0 {
            let table = owner.read32(0x0002_F634, 0x0008_034C)?;
            let first = owner.read32(0x0002_F63C, table.wrapping_add(0x38))?;
            owner.call(Call::Call1A340 {
                pc: 0x2F640,
                args: [first, 0x30],
            })?;
            let value = owner.read32(0x0002_F650, 0x0007_FA40)?;
            owner.call(Call::Call2CBBC {
                pc: 0x2F658,
                args: [0xE8, 0x44, (value as i32 >> 12) as u32],
            })?;
            let table = owner.read32(0x0002_F664, 0x0008_034C)?;
            let second = owner.read32(0x0002_F66C, table.wrapping_add(0x88))?;
            owner.call(Call::Call1A340 {
                pc: 0x2F670,
                args: [second, 0x54],
            })?;
            let value = owner.read32(0x0002_F680, 0x0007_FA90)?;
            owner.call(Call::Call2CBBC {
                pc: 0x2F688,
                args: [0xE8, 0x68, (value as i32 >> 12) as u32],
            })?;
        }
    }
    let initial_text = owner.read32(0x0002_F690, gp(0x958))?;
    if initial_text != 0 {
        let width = owner.call(Call::Call2C520 {
            pc: 0x2F6A0,
            a0: initial_text,
        })?;
        let text = owner.read32(0x0002_F6AC, gp(0x958))?;
        let value = lh(owner, 0x0002_F6B0, gp(0xB74))?;
        draw420(
            owner,
            0x2F6C8,
            [
                base_x,
                value.wrapping_add(0xE0).wrapping_sub(width),
                text,
                0x7F,
                0,
                0,
                color,
                0,
            ],
        )?;
    }
    if owner.read32(0x0002_F6D4, FLAGS)? & 0x10000 != 0 {
        let text = owner.read32(0x0002_F6E8, gp(0x9F8))?;
        let total = owner.call(Call::Call2C574 {
            pc: 0x2F6EC,
            a0: text,
        })?;
        let counter = owner.read32(0x0002_F6F8, COUNTER)?;
        if total == 0 {
            return Err(ActorError::Range(
                "HUD scrolling text division by zero at 2F70C".into(),
            ));
        }
        let mut x = 0u32.wrapping_sub(counter % total);
        loop {
            if (x as i32) >= 0xF8 {
                break;
            }
            let next = x.wrapping_add(total);
            if (x as i32) < 0 {
                owner.call(Call::Call2BBC4 {
                    pc: 0x2F73C,
                    args: [0u32.wrapping_sub(x), 0, 0, 0],
                })?;
            }
            if (next as i32) >= 0xF9 {
                owner.call(Call::Call2BBC4 {
                    pc: 0x2F760,
                    args: [0, 0, next.wrapping_sub(0xF8), 0],
                })?;
            }
            let text = owner.read32(0x0002_F774, gp(0x9F8))?;
            let y = lh(owner, 0x0002_F778, gp(0xB74))?;
            draw420(
                owner,
                0x2F78C,
                [
                    base_x.wrapping_add(x).wrapping_add(0x28),
                    y.wrapping_add(0xC8),
                    text,
                    0x7F,
                    0,
                    0,
                    color,
                    0,
                ],
            )?;
            owner.call(Call::Call2BBE4 { pc: 0x2F794 })?;
            x = next;
        }
    } else {
        let active = owner.read32(0x0002_F7B4, 0x0007_E378)?;
        let y = lh(owner, 0x0002_F7B8, gp(0xB74))?;
        owner.call(Call::Call2D860 {
            pc: 0x2F7C4,
            args: [
                base_x.wrapping_add(0x26),
                y.wrapping_add(0xC8),
                0xF8,
                active,
                color,
            ],
        })?;
    }
    Ok(())
}
/// Executes the duel HUD2DAE8..2DF40 using the same scalar and packet callees as the main HUD.
pub fn execute_2dae8(owner: &mut impl GenericOwner) -> Result<(), ActorError> {
    if owner.read32(0x2DAEC, 0x7DC64)? != 0 {
        return Ok(());
    }
    let blink = owner.read32(0x2DB00, gp(0xC08))? ^ 1;
    let flags = owner.read32(0x2DB08, 0x7FA84)?;
    owner.write(0x2DB14, gp(0xC08), 4, blink)?;
    if flags & 0x1000 != 0 {
        owner.call(Call::Call2CE08 { pc: 0x2DB20 })?;
        let texture = owner.read32(0x2DB28, gp(0x958))?;
        if texture != 0 {
            let extent = owner.call(Call::Call2C520 {
                pc: 0x2DB38,
                a0: texture,
            })?;
            let texture = owner.read32(0x2DB44, gp(0x958))?;
            let y = lh(owner, 0x2DB48, gp(0xB74))?;
            draw420(
                owner,
                0x2DB60,
                [
                    0x60,
                    y.wrapping_add(0xE0).wrapping_sub(extent),
                    texture,
                    0x7F,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        let fill = owner.read32(0x2DB6C, 0x7E378)?;
        owner.write(0x2DB74, gp(0xB42), 2, 0x100)?;
        if fill != 0 {
            let y = lh(owner, 0x2DB80, gp(0xB74))?;
            owner.call(Call::Call2D860 {
                pc: 0x2DDF0,
                args: [0x86, y.wrapping_add(0xC8), 0xF8, fill, 0],
            })?;
        }
    } else {
        let texture = owner.read32(0x2DB94, gp(0x974))?;
        if texture != 0 {
            draw420(owner, 0x2DBB4, [0x20, 0x10, texture, 0x7F, 0, 0, 0, 0])?;
        }
        let texture = owner.read32(0x2DBBC, gp(0x9CC))?;
        if texture != 0 {
            let extent = owner.call(Call::Call2C574 {
                pc: 0x2DBCC,
                a0: texture,
            })?;
            let texture = owner.read32(0x2DBE0, gp(0x9CC))?;
            draw420(
                owner,
                0x2DBF0,
                [
                    0x1E0u32.wrapping_sub(extent),
                    0x10,
                    texture,
                    0x7F,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        // Each source branch reloads the duel flags before selecting one of the three icons.
        for (flag_pc, first, second, loads, extent_pc, draw_pc, shift) in [
            (
                0x2DBFC,
                4,
                8,
                [0x2DC10, 0x2DC24, 0x2DC30],
                0x2DC34,
                0x2DC60,
                0u32.wrapping_sub(0x24),
            ),
            (
                0x2DC6C,
                0x10,
                0x20,
                [0x2DC80, 0x2DC94, 0x2DCA0],
                0x2DCA4,
                0x2DCCC,
                0,
            ),
            (
                0x2DCD8,
                0x40,
                0x80,
                [0x2DCEC, 0x2DD00, 0x2DD0C],
                0x2DD10,
                0x2DD3C,
                0x24,
            ),
        ] {
            let flags = owner.read32(flag_pc, 0x7FA84)?;
            let (load_pc, offset) = if flags & first != 0 {
                (loads[0], 0x984)
            } else if flags & second != 0 {
                (loads[1], 0x988)
            } else {
                (loads[2], 0x980)
            };
            let texture = owner.read32(load_pc, gp(offset))?;
            let extent = owner.call(Call::Call2C574 {
                pc: extent_pc,
                a0: texture,
            })?;
            let x = (0x200u32.wrapping_sub(extent) >> 1).wrapping_add(shift);
            draw420(owner, draw_pc, [x, 0x28, texture, 0x7F, 0, 0, 0, 0])?;
        }
        let flags = owner.read32(0x2DD48, 0x7FA84)?;
        let mode = if flags & 1 != 0 && owner.read32(0x2DD5C, gp(0xC08))? != 0 {
            9
        } else {
            1
        };
        let fill = owner.read32(if mode == 9 { 0x2DD74 } else { 0x2DD8C }, 0x7FAD8)?;
        owner.call(Call::Call2D860 {
            pc: 0x2DD94,
            args: [0x60, 0x10, 0x80, fill, mode],
        })?;
        let flags = owner.read32(0x2DDA0, 0x7FA84)?;
        let mode = if flags & 2 != 0 && owner.read32(0x2DDB4, gp(0xC08))? != 0 {
            0x18
        } else {
            0x10
        };
        let fill = owner.read32(if mode == 0x18 { 0x2DDCC } else { 0x2DDE4 }, 0x7FADC)?;
        owner.call(Call::Call2D860 {
            pc: 0x2DDF0,
            args: [0x120, 0x10, 0x80, fill, mode],
        })?;
    }
    let value = owner.read32(0x2DDFC, 0x7FA98)?;
    if value == 0 {
        return Ok(());
    }
    let (load_pc, offset) = match value {
        0x2000 => (0x2DE80, 0x9AC),
        0x3000 => (0x2DE8C, 0x9C4),
        0x4000 => (0x2DE98, 0x9A0),
        0x5000 => (0x2DEA4, 0x9B4),
        0x6000 => (0x2DEB0, 0x9A8),
        0x7000 => (0x2DEBC, 0x9C0),
        0x8000 => (0x2DEC8, 0x99C),
        _ => (0x2DE74, 0x9B8),
    };
    let texture = owner.read32(load_pc, gp(offset))?;
    draw420(owner, 0x2DEE0, [0x60, 0x28, texture, 0x7F, 0, 0, 0, 0])?;
    if owner.read32(0x2DEEC, 0x7FBF4)? & 0x10 != 0 && owner.read32(0x2DF04, 0x7FA84)? & 0x800 == 0 {
        let texture = owner.read32(0x2DF1C, gp(0x9A4))?;
        draw420(owner, 0x2DF2C, [0x94, 0x30, texture, 0x7F, 0, 0, 0, 0])?;
    }
    Ok(())
}
