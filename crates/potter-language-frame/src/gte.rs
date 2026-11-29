//! The two GTE operations the flag mesh uses, as pure functions over the registers they touch:
//! `RTPS` with `sf = 1, lm = 0` (the `RotTransPers` routine at `0x00063E18`, opcode `0x4A180001`) and
//! `MVMVA` with `mx = rotation, v = IR, cv = none, lm = 0`, `sf = 0` and `sf = 1` (opcodes
//! `0x4A41E012` and `0x4A49E012` inside `fn_00016128`).
//!
//! The arithmetic follows the GTE of the exact emulator build that produced the oracle
//! (`src/core/gte-instructions.cc` `rtps<sf, lm, v>`, `src/core/gte-internal.h` `int44`,
//! `A1..A3`, `limB*`, `limD`, `limG*`, `limH`, `gteDivide` with the UNR table): 44-bit wrapping
//! accumulation, `>> 12` for `sf = 1`, the FLAG bits, the reciprocal table division. It is not a GTE
//! emulator: there is no command decoder and no other operation.

/// The GTE registers the two operations read or write.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Gte {
    /// Rotation matrix RT, row-major (control registers 0..4).
    pub rt: [i16; 9],
    /// Translation TR (control 5..7).
    pub tr: [i32; 3],
    /// OFX (control 24).
    pub ofx: i32,
    /// OFY (control 25).
    pub ofy: i32,
    /// H (control 26, used as an unsigned 16-bit numerator).
    pub h: u16,
    /// DQA (control 27).
    pub dqa: i16,
    /// DQB (control 28).
    pub dqb: i32,
    /// IR1..IR3 (data 9..11).
    pub ir: [i16; 3],
    /// MAC1..MAC3 (data 25..27).
    pub mac: [i32; 3],
    /// MAC0 (data 24).
    pub mac0: i32,
    /// IR0 (data 8).
    pub ir0: i16,
    /// SXY0..SXY2 (data 12..14) as packed words (Y in the high half).
    pub sxy: [u32; 3],
    /// SZ0..SZ3 (data 16..19).
    pub sz: [u16; 4],
    /// FLAG (control 31).
    pub flag: u32,
}

const MAC1_POS: u32 = 0x8000_0000 | (1 << 30);
const MAC1_NEG: u32 = 0x8000_0000 | (1 << 27);
const MAC2_POS: u32 = 0x8000_0000 | (1 << 29);
const MAC2_NEG: u32 = 0x8000_0000 | (1 << 26);
const MAC3_POS: u32 = 0x8000_0000 | (1 << 28);
const MAC3_NEG: u32 = 0x8000_0000 | (1 << 25);
const IR1_SAT: u32 = 0x8000_0000 | (1 << 24);
const IR2_SAT: u32 = 0x8000_0000 | (1 << 23);
const IR3_SAT: u32 = 1 << 22;
const SZ_SAT: u32 = 0x8000_0000 | (1 << 18);
const DIV_OVER: u32 = 0x8000_0000 | (1 << 17);
const MAC0_POS: u32 = 0x8000_0000 | (1 << 16);
const MAC0_NEG: u32 = 0x8000_0000 | (1 << 15);
const SX_SAT: u32 = 0x8000_0000 | (1 << 14);
const SY_SAT: u32 = 0x8000_0000 | (1 << 13);
const IR0_SAT: u32 = 1 << 12;

/// The 44-bit accumulator of `gte-internal.h`: every addition wraps to 44 bits and records whether
/// the sum crossed the signed range; the starting value is kept as given.
#[derive(Clone, Copy, Debug)]
struct Int44 {
    value: i64,
    pos: bool,
    neg: bool,
}

impl Int44 {
    fn new(value: i64) -> Self {
        Self {
            value,
            pos: value > 0x7ff_ffff_ffff,
            neg: value < -0x800_0000_0000,
        }
    }

    fn add(self, rhs: i64) -> Self {
        let result = (self.value.wrapping_add(rhs) << 20) >> 20;
        Self {
            value: result,
            pos: self.pos || (result < 0 && self.value >= 0 && rhs >= 0),
            neg: self.neg || (result >= 0 && self.value < 0 && rhs < 0),
        }
    }
}

/// The UNR reciprocal table: `max(0, ((0x40000 / (i + 0x100)) + 1) / 2 - 0x101)`.
fn unr(i: i32) -> i32 {
    let v = ((0x40000 / (i + 0x100)) + 1) / 2 - 0x101;
    v.clamp(0, 0xff)
}

impl Gte {
    fn bounds(&mut self, a: Int44, sf: bool, pos: u32, neg: u32) -> i32 {
        if a.pos {
            self.flag |= pos;
        }
        if a.neg {
            self.flag |= neg;
        }
        let v = if sf { a.value >> 12 } else { a.value };
        v as i32
    }

    fn lim(&mut self, value: i32, max: i32, min: i32, flag: u32) -> i32 {
        if value > max {
            self.flag |= flag;
            max
        } else if value < min {
            self.flag |= flag;
            min
        } else {
            value
        }
    }

    /// `gteDivide(H, SZ3)`.
    fn divide(&mut self, numerator: u16, denominator: u16) -> u32 {
        if u32::from(numerator) >= u32::from(denominator) * 2 {
            self.flag |= DIV_OVER;
            return 0x1ffff;
        }
        let shift = denominator.leading_zeros();
        let r1 = (i32::from(denominator) << shift) & 0x7fff;
        let r2 = unr((r1 + 0x40) >> 7) + 0x101;
        let r3 = ((0x80 - r2 * (r1 + 0x8000)) >> 8) & 0x1ffff;
        let reciprocal = u64::from(((r2 * r3) + 0x80).cast_unsigned() >> 8);
        let numerator_shifted = u64::from((u32::from(numerator)) << shift);
        let result = (reciprocal * numerator_shifted + 0x8000) >> 16;
        u32::try_from(result.min(0x1ffff)).unwrap_or(0x1ffff)
    }

    /// `MVMVA` with the rotation matrix, the IR vector, no translation, `lm = 0`. Clears FLAG first
    /// (as the instruction does), sets MAC1..3 and IR1..3 and returns MAC1..3.
    pub fn mvmva_rt_ir(&mut self, sf: bool) -> [i32; 3] {
        self.flag = 0;
        let [ir1, ir2, ir3] = self.ir.map(i64::from);
        let r = self.rt.map(i64::from);
        let row = |a: i64, b: i64, c: i64| Int44::new(0).add(a * ir1).add(b * ir2).add(c * ir3);
        let m1 = row(r[0], r[1], r[2]);
        let m2 = row(r[3], r[4], r[5]);
        let m3 = row(r[6], r[7], r[8]);
        self.mac[0] = self.bounds(m1, sf, MAC1_POS, MAC1_NEG);
        self.mac[1] = self.bounds(m2, sf, MAC2_POS, MAC2_NEG);
        self.mac[2] = self.bounds(m3, sf, MAC3_POS, MAC3_NEG);
        let i1 = self.lim(self.mac[0], 0x7fff, -0x8000, IR1_SAT);
        let i2 = self.lim(self.mac[1], 0x7fff, -0x8000, IR2_SAT);
        let i3 = self.lim(self.mac[2], 0x7fff, -0x8000, IR3_SAT);
        self.ir = [i1 as i16, i2 as i16, i3 as i16];
        self.mac
    }

    /// `RTPS` with `sf = 1, lm = 0` for the vertex `(vx, vy, vz)`.
    pub fn rtps(&mut self, v: [i16; 3]) {
        self.flag = 0;
        let [vx, vy, vz] = v.map(i64::from);
        let r = self.rt.map(i64::from);
        let [trx, try_, trz] = self.tr.map(i64::from);
        let acc = |t: i64, a: i64, b: i64, c: i64| {
            Int44::new(t << 12).add(a * vx).add(b * vy).add(c * vz)
        };
        let a1 = acc(trx, r[0], r[1], r[2]);
        let a2 = acc(try_, r[3], r[4], r[5]);
        let a3 = acc(trz, r[6], r[7], r[8]);
        self.mac[0] = self.bounds(a1, true, MAC1_POS, MAC1_NEG);
        self.mac[1] = self.bounds(a2, true, MAC2_POS, MAC2_NEG);
        let raw_mac3 = a3.value;
        self.mac[2] = self.bounds(a3, true, MAC3_POS, MAC3_NEG);
        let ir1 = self.lim(self.mac[0], 0x7fff, -0x8000, IR1_SAT);
        let ir2 = self.lim(self.mac[1], 0x7fff, -0x8000, IR2_SAT);
        // limB3sf<true, false>: value from the raw accumulator >> 12, flag from the same value.
        let value12 = (raw_mac3 >> 12) as i32;
        if !(-0x8000..=0x7fff).contains(&value12) {
            self.flag |= IR3_SAT;
        }
        let ir3 = value12.clamp(-0x8000, 0x7fff);
        self.ir = [ir1 as i16, ir2 as i16, ir3 as i16];
        // pushZ(limD<true>(rawMac3)).
        let sz3 = self.lim((raw_mac3 >> 12) as i32, 0xffff, 0, SZ_SAT);
        self.sz = [self.sz[1], self.sz[2], self.sz[3], sz3 as u16];
        let h_over_sz3 = i64::from(self.divide(self.h, self.sz[3]));
        self.sxy[0] = self.sxy[1];
        self.sxy[1] = self.sxy[2];
        let fx = self.f(i64::from(self.ofx) + i64::from(self.ir[0]) * h_over_sz3);
        let fy = self.f(i64::from(self.ofy) + i64::from(self.ir[1]) * h_over_sz3);
        let sx = self.lim_g(fx >> 16, SX_SAT);
        let sy = self.lim_g(fy >> 16, SY_SAT);
        self.sxy[2] =
            (u32::from((sy as i16).cast_unsigned()) << 16) | u32::from((sx as i16).cast_unsigned());
        let raw_mac0 = self.f(i64::from(self.dqb) + i64::from(self.dqa) * h_over_sz3);
        self.mac0 = raw_mac0 as i32;
        // limH: flag on the 64-bit value >> 12, result from the 32-bit truncation.
        let value_sf = raw_mac0 >> 12;
        if !(0..=0x1000).contains(&value_sf) {
            self.flag |= IR0_SAT;
        }
        self.ir0 = ((raw_mac0 >> 12) as i32).clamp(0, 0x1000) as i16;
    }

    fn f(&mut self, a: i64) -> i64 {
        if a > 0x7fff_ffff {
            self.flag |= MAC0_POS;
        }
        if a < -0x8000_0000 {
            self.flag |= MAC0_NEG;
        }
        a
    }

    fn lim_g(&mut self, a: i64, flag: u32) -> i32 {
        if a > 0x3ff {
            self.flag |= flag;
            0x3ff
        } else if a < -0x400 {
            self.flag |= flag;
            -0x400
        } else {
            a as i32
        }
    }
}
