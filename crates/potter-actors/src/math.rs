//! Library math the scripts and services call: the 4096-step sine table, `ratan2`, the square root
//! and `rand`, with the tables read from `US.GAM`.

use hp2_potter_static_world::Executable;

use crate::ActorError;

/// The sine table: 4096 halfwords at `0x000718F8` (also read by the camera eye `fn_00024C64` and
/// ops `0xAC`/`0xAD`).
pub const SINE_TABLE: u32 = 0x0007_18F8;
/// The separate 1025-entry quarter-wave table used by `fn_000657EC` and `fn_0006588C`.
pub const LIBRARY_SINE_TABLE: u32 = 0x0007_9C8C;
/// The `ratan2` table: halfwords at `0x00074CD4` indexed by `(min << 10) / max` (0..=1024).
pub const ATAN_TABLE: u32 = 0x0007_4CD4;
/// The square-root table: halfwords at `0x00075AEC` indexed by the normalised mantissa − 0x40.
pub const SQRT_TABLE: u32 = 0x0007_5AEC;

/// The tables, copied out of the executable once.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Tables {
    sine: Vec<i16>,
    library_sine: Vec<i16>,
    atan: Vec<i16>,
    sqrt: Vec<i16>,
}

fn halfwords(exe: &Executable, address: u32, count: usize) -> Result<Vec<i16>, ActorError> {
    let bytes = exe.bytes_at(address, count * 2)?;
    Ok(bytes
        .chunks_exact(2)
        .map(|c| {
            i16::from_le_bytes([
                c.first().copied().unwrap_or(0),
                c.get(1).copied().unwrap_or(0),
            ])
        })
        .collect())
}

impl Tables {
    /// Reads the game sine, library quarter-wave, arctangent and square-root tables.
    pub fn new(exe: &Executable) -> Result<Self, ActorError> {
        Ok(Tables {
            sine: halfwords(exe, SINE_TABLE, 4096)?,
            library_sine: halfwords(exe, LIBRARY_SINE_TABLE, 1025)?,
            atan: halfwords(exe, ATAN_TABLE, 1025)?,
            sqrt: halfwords(exe, SQRT_TABLE, 0xC0)?,
        })
    }

    /// `table[i & 0xFFF]`.
    pub fn sin(&self, angle: i32) -> i32 {
        i32::from(
            self.sine
                .get((angle & 0xFFF) as usize)
                .copied()
                .unwrap_or(0),
        )
    }

    /// `table[(i + 0x400) & 0xFFF]`.
    pub fn cos(&self, angle: i32) -> i32 {
        self.sin(angle.wrapping_add(0x400))
    }

    fn library_quarter(&self, index: i32) -> Result<i32, ActorError> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.library_sine.get(index))
            .map(|value| i32::from(*value))
            .ok_or_else(|| ActorError::Range(format!("library sine table index {index}")))
    }

    /// `fn_0006588C`/`fn_000658C8`: signed argument, wrapping negation, mask and table lookup.
    /// This uses the library table at `0x79C8C`, distinct from [`Self::sin`].
    pub fn sin_6588c(&self, angle: i32) -> Result<i32, ActorError> {
        let negative = angle < 0;
        let angle = if negative {
            angle.wrapping_neg()
        } else {
            angle
        } & 0xFFF;
        let value = match angle {
            0..=0x400 => self.library_quarter(angle)?,
            0x401..=0x800 => self.library_quarter(0x800 - angle)?,
            0x801..=0xC00 => -self.library_quarter(angle - 0x800)?,
            _ => -self.library_quarter(0x1000 - angle)?,
        };
        Ok(if negative {
            value.wrapping_neg()
        } else {
            value
        })
    }

    /// `fn_000657EC`: absolute wrapping argument, 12-bit mask and library quarter-wave lookup.
    pub fn cos_657ec(&self, angle: i32) -> Result<i32, ActorError> {
        let angle = if angle < 0 {
            angle.wrapping_neg()
        } else {
            angle
        } & 0xFFF;
        match angle {
            0..=0x400 => self.library_quarter(0x400 - angle),
            0x401..=0x800 => Ok(-self.library_quarter(angle - 0x400)?),
            0x801..=0xC00 => Ok(-self.library_quarter(0xC00 - angle)?),
            _ => self.library_quarter(angle - 0xC00),
        }
    }

    /// `ratan2(x, y)` (`fn_000630C8`, `a0 = x`, `a1 = y`): the 12-bit angle with the quadrant
    /// corrections of `0x00063218..0x00063230`. The large-argument branches (`0x00063114`,
    /// `0x0006319C`: either value with bits above `0x001FFFFF`) are not ported.
    pub fn ratan2(&self, x: i32, y: i32) -> Result<i32, ActorError> {
        let (mut a0, mut a1) = (x, y);
        let neg_y = a1 < 0;
        if neg_y {
            a1 = a1.wrapping_neg();
        }
        let neg_x = a0 < 0;
        if neg_x {
            a0 = a0.wrapping_neg();
        }
        if a1 == 0 && a0 == 0 {
            return Ok(0);
        }
        let mut v1 = if a0 < a1 {
            if a0 & 0x7FE0_0000 != 0 {
                return crate::unsupported("ratan2 with x above 0x1FFFFF (0x00063114)");
            }
            let q = (a0 << 10)
                .checked_div(a1)
                .ok_or_else(|| ActorError::Range("ratan2 division".into()))?;
            self.atan_at(q)?
        } else {
            if a1 & 0x7FE0_0000 != 0 {
                return crate::unsupported("ratan2 with y above 0x1FFFFF (0x0006319C)");
            }
            let q = (a1 << 10)
                .checked_div(a0)
                .ok_or_else(|| ActorError::Range("ratan2 division".into()))?;
            0x400 - self.atan_at(q)?
        };
        if neg_y {
            v1 = 0x800 - v1;
        }
        if neg_x {
            v1 = -v1;
        }
        Ok(v1)
    }

    fn atan_at(&self, q: i32) -> Result<i32, ActorError> {
        usize::try_from(q)
            .ok()
            .and_then(|i| self.atan.get(i))
            .map(|v| i32::from(*v))
            .ok_or_else(|| ActorError::Range(format!("ratan2 table index {q}")))
    }

    /// Source `63D58` (SquareRoot0), including the final logical shift by12.
    /// This differs in scale and truncation from the engine helper `633E8`.
    pub fn square_root0(&self, value: i32) -> Result<i32, ActorError> {
        let zeros = lzcr(value);
        if zeros == 32 {
            return Ok(0);
        }
        let even = zeros & !1;
        let shift = (31 - even) >> 1;
        let mantissa = if even >= 24 {
            value.wrapping_shl((even - 24) as u32)
        } else {
            value >> (24 - even)
        };
        let index = mantissa.wrapping_sub(64);
        let entry = usize::try_from(index)
            .ok()
            .and_then(|i| self.sqrt.get(i))
            .copied()
            .ok_or_else(|| ActorError::Range(format!("63D58 table index {index}")))?;
        Ok(((i32::from(entry).wrapping_shl(shift as u32) as u32) >> 12) as i32)
    }

    /// The source square-root helper `fn_000633E8`: leading-zero count through the
    /// GTE `LZCS`/`LZCR` pair, an even exponent, the table entry of the top mantissa bits and a shift.
    pub fn sqrt(&self, a0: i32) -> Result<i32, ActorError> {
        let lz = lzcr(a0);
        if lz == 32 {
            return Ok(0);
        }
        let t2 = lz & !1;
        let t1 = (0x13 - t2) >> 1;
        let t3 = t2 - 0x18;
        let t4 = if t3 >= 0 {
            a0.wrapping_shl(t3 as u32)
        } else {
            a0 >> (0x18 - t2)
        };
        let idx = t4 - 0x40;
        let t5 = usize::try_from(idx)
            .ok()
            .and_then(|i| self.sqrt.get(i))
            .map(|v| i32::from(*v))
            .ok_or_else(|| ActorError::Range(format!("sqrt table index {idx}")))?;
        Ok(if t1 >= 0 {
            t5.wrapping_shl(t1 as u32)
        } else {
            ((t5 as u32) >> ((-t1) as u32)) as i32
        })
    }
}

/// GTE `LZCR` after a write of `LZCS`: the number of leading bits equal to the sign bit (32 for 0
/// and -1).
pub fn lzcr(v: i32) -> i32 {
    if v >= 0 {
        v.leading_zeros() as i32
    } else {
        (!v).leading_zeros() as i32
    }
}

/// The library LCG `rand` (`fn_00062B7C`): `seed = seed * 0x41C64E6D + 0x3039` at `[0x0008B904]`,
/// result `(seed >> 16) & 0x7FFF`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Rand {
    /// `[0x0008B904]`.
    pub seed: u32,
}

impl Rand {
    /// One call of `rand()` (`fn_00062B7C`).
    pub fn call(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        (self.seed >> 16) & 0x7FFF
    }
}

/// A consumer's view of the library LCG: one `rand()` from the original call site `ra` (the return
/// address of its `jal 0x00062B7C`, e.g. `0x00053B94` for the record constructor). The site does not
/// change the result; a [`Logged`] generator records it for comparisons with the reference.
pub trait Lcg {
    /// One call of `rand()` (`fn_00062B7C`) made by the instruction before `ra - 4`.
    fn rand_at(&mut self, ra: u32) -> u32;
    /// The state `[0x0008B904]` (for diagnostics).
    fn state(&self) -> u32;
}

impl Lcg for Rand {
    fn rand_at(&mut self, _ra: u32) -> u32 {
        self.call()
    }

    fn state(&self) -> u32 {
        self.seed
    }
}

/// One call of the shared LCG as a verification run records it ([`Logged`], `World::rng_log`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct RngCall {
    /// The original return address of the call (`jal 0x00062B7C` at `ra - 8`).
    pub ra: u32,
    /// The state before the call.
    pub seed: u32,
    /// The ported actor whose object-phase call (animation, event slots, script) is in progress, if
    /// any (`World::rng_actor`).
    pub actor: Option<usize>,
}

/// The shared LCG with an optional record of every call (a verification run sets the log; the
/// results are those of [`Rand`]).
pub struct Logged<'a> {
    /// The generator.
    pub rand: &'a mut Rand,
    /// Where the calls go (`None`: not recorded).
    pub log: Option<&'a mut Vec<RngCall>>,
    /// The actor in progress.
    pub actor: Option<usize>,
}

impl Lcg for Logged<'_> {
    fn rand_at(&mut self, ra: u32) -> u32 {
        let seed = self.rand.seed;
        let r = self.rand.call();
        if let Some(log) = self.log.as_deref_mut() {
            log.push(RngCall {
                ra,
                seed,
                actor: self.actor,
            });
        }
        r
    }

    fn state(&self) -> u32 {
        self.rand.seed
    }
}

/// The script VM's fixed-point multiply (op `0x4B`, `0x0005B63C..0x0005B650`): the low word of the
/// 64-bit product shifted right by 12, ORed with the high word shifted left by 20.
pub fn fixmul(a: i32, b: i32) -> i32 {
    let p = i64::from(a) * i64::from(b);
    let lo = p as u32;
    let hi = (p >> 32) as u32;
    ((lo >> 12) | (hi << 20)) as i32
}

#[cfg(test)]
mod square_root_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[test]
    fn square_root0_has_unscaled_library_result() {
        // Mantissa64 uses the first table value4096. Powers of four keep that mantissa;
        //63D58 shifts by(31-even_lz)/2 then logically shifts back by12.
        let tables = Tables {
            sine: Vec::new(),
            library_sine: Vec::new(),
            atan: Vec::new(),
            sqrt: vec![4096],
        };
        for (input, expected) in [
            (0, 0),
            (1, 1),
            (4, 2),
            (256, 16),
            (65536, 256),
            (16777216, 4096),
        ] {
            assert_eq!(tables.square_root0(input).unwrap(), expected);
        }
    }
}
