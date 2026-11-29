//! The GTE operations the static world pass uses, as pure functions over the registers they
//! touch: `RTPS` with `sf = 1, lm = 0` (`0x4A180001` in `fn_0005D748`), `MVMVA` with
//! `mx = rotation, v = IR, lm = 0` and `cv = none` (`sf = 0`: `0x4A41E012`; `sf = 1`: `0x4A49E012`)
//! or `cv = TR` (`sf = 1`: `0x4A498012`) in `fn_0001B788`, and `NCLIP` (`0x4B400006` in
//! `fn_0005D87C`).
//!
//! `RTPS` and `MVMVA` without translation are the functions of `hp2_potter_language_frame::gte`
//! (task 010), copied unchanged; `MVMVA` with translation and `NCLIP` are added with the same
//! rules. The arithmetic follows the GTE of the exact emulator build of the oracle
//! (`src/core/gte-instructions.cc` `rtps<sf, lm, v>`, `NCLIP`, `src/core/gte-internal.h`
//! `matrixVectorMultiply`, `int44`, `A1..A3`, `limB*`, `limD`, `limG*`, `limH`, `F`, `gteDivide`
//! with the UNR table): 44-bit wrapping accumulation, `>> 12` for `sf = 1`, the FLAG bits, the
//! reciprocal table division. PGXP is not used. It is not a GTE emulator: there is no command
//! decoder and no other operation.
//!
//! Task 015 adds, with the same rules, the operations of the actor pass of `fn_00020270` and the
//! pose routines it calls: `RTPT` (`0x4A280030`), `MVMVA` with any of the rotation, light and color
//! matrices, vectors `V0..V2`/`IR` and translations `TR`/`BK`/none (`matrixVectorMultiply`; the FC
//! column bug path and the garbage matrix `mx = 3` are not modelled), `NCT` (`0x4AD80420`) and
//! `NCDT` (`0x4AF80416`) with `lightTransform`, `colorMatrix`, `depthCueColor` and `pushColor`,
//! `SQR` (`0x4AA80428`), `GPF` (`0x4B98003D`) and `GPL` (`0x4BA8003E`).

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
    /// V0..V2 (data 0..5).
    pub v: [[i16; 3]; 3],
    /// RGBC (data 6): R, G, B, CODE from the low byte up.
    pub rgbc: u32,
    /// RGB0..RGB2, the color FIFO (data 20..22).
    pub rgb: [u32; 3],
    /// The light matrix LLM, row-major (control 8..12).
    pub llm: [i16; 9],
    /// The background color BK (control 13..15).
    pub bk: [i32; 3],
    /// The color matrix LCM, row-major (control 16..20).
    pub lcm: [i16; 9],
    /// The far color FC (control 21..23).
    pub fc: [i32; 3],
}

/// The matrix of an `MVMVA` (`mx`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MvmvaMatrix {
    /// `mx = 0`: RT.
    Rotation,
    /// `mx = 1`: LLM.
    Light,
    /// `mx = 2`: LCM.
    Color,
}

/// The vector of an `MVMVA` (`v`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MvmvaVector {
    /// `v = 0`: V0.
    V0,
    /// `v = 1`: V1.
    V1,
    /// `v = 2`: V2.
    V2,
    /// `v = 3`: IR1..IR3.
    Ir,
}

/// The translation of an `MVMVA` (`cv`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MvmvaTranslation {
    /// `cv = 0`: TR.
    Tr,
    /// `cv = 1`: BK.
    Bk,
    /// `cv = 3`: none.
    None,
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
const COLOR_R_SAT: u32 = 1 << 21;
const COLOR_G_SAT: u32 = 1 << 20;
const COLOR_B_SAT: u32 = 1 << 19;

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

    /// `MVMVA` with the rotation matrix, the IR vector, the translation TR, `lm = 0`
    /// (`matrixVectorMultiply<sf, lm, 0, 3, 0>`). Clears FLAG, sets MAC1..3 and IR1..3 and returns
    /// MAC1..3.
    pub fn mvmva_rt_ir_tr(&mut self, sf: bool) -> [i32; 3] {
        self.flag = 0;
        let [ir1, ir2, ir3] = self.ir.map(i64::from);
        let r = self.rt.map(i64::from);
        let [trx, try_, trz] = self.tr.map(i64::from);
        let row = |t: i64, a: i64, b: i64, c: i64| {
            Int44::new(t << 12).add(a * ir1).add(b * ir2).add(c * ir3)
        };
        let m1 = row(trx, r[0], r[1], r[2]);
        let m2 = row(try_, r[3], r[4], r[5]);
        let m3 = row(trz, r[6], r[7], r[8]);
        self.mac[0] = self.bounds(m1, sf, MAC1_POS, MAC1_NEG);
        self.mac[1] = self.bounds(m2, sf, MAC2_POS, MAC2_NEG);
        self.mac[2] = self.bounds(m3, sf, MAC3_POS, MAC3_NEG);
        let i1 = self.lim(self.mac[0], 0x7fff, -0x8000, IR1_SAT);
        let i2 = self.lim(self.mac[1], 0x7fff, -0x8000, IR2_SAT);
        let i3 = self.lim(self.mac[2], 0x7fff, -0x8000, IR3_SAT);
        self.ir = [i1 as i16, i2 as i16, i3 as i16];
        self.mac
    }

    /// `NCLIP` over SXY0..SXY2: sets and returns MAC0.
    pub fn nclip(&mut self) -> i32 {
        self.flag = 0;
        let xy = |w: u32| {
            (
                i64::from((w & 0xffff) as u16 as i16),
                i64::from((w >> 16) as u16 as i16),
            )
        };
        let (sx0, sy0) = xy(self.sxy[0]);
        let (sx1, sy1) = xy(self.sxy[1]);
        let (sx2, sy2) = xy(self.sxy[2]);
        let v = self.f(sx0 * sy1 + sx1 * sy2 + sx2 * sy0 - sx0 * sy2 - sx1 * sy0 - sx2 * sy1);
        self.mac0 = v as i32;
        self.mac0
    }

    /// `RTPS` with `sf = 1, lm = 0` for the vertex `(vx, vy, vz)`.
    pub fn rtps(&mut self, v: [i16; 3]) {
        self.flag = 0;
        self.rtps_core(v, true);
    }

    /// `RTPT` with `sf = 1, lm = 0` over V0..V2: FLAG cleared once, `rtps<v>(last)` for each vertex,
    /// MAC0/IR0 only for the last.
    pub fn rtpt(&mut self) {
        self.flag = 0;
        let [v0, v1, v2] = self.v;
        self.rtps_core(v0, false);
        self.rtps_core(v1, false);
        self.rtps_core(v2, true);
    }

    /// `rtps<true, false, v>(last)` of `gte-instructions.cc`.
    fn rtps_core(&mut self, v: [i16; 3], last: bool) {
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
        if !last {
            return;
        }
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

    fn lim_b(&mut self, value: i32, lm: bool, flag: u32) -> i16 {
        self.lim(value, 0x7fff, if lm { 0 } else { -0x8000 }, flag) as i16
    }

    /// `A1..A3<sf>` of three accumulators into MAC1..3, then `limB1..3<lm>` into IR1..3.
    fn set_mac_ir(&mut self, a: [Int44; 3], sf: bool, lm: bool) {
        let [a1, a2, a3] = a;
        self.mac[0] = self.bounds(a1, sf, MAC1_POS, MAC1_NEG);
        self.mac[1] = self.bounds(a2, sf, MAC2_POS, MAC2_NEG);
        self.mac[2] = self.bounds(a3, sf, MAC3_POS, MAC3_NEG);
        let i1 = self.lim_b(self.mac[0], lm, IR1_SAT);
        let i2 = self.lim_b(self.mac[1], lm, IR2_SAT);
        let i3 = self.lim_b(self.mac[2], lm, IR3_SAT);
        self.ir = [i1, i2, i3];
    }

    /// `matrixVectorMultiply<sf, lm, mx, v, cv>` for `mx < 3`, `cv != 2`: per row the 44-bit sum of
    /// `cv << 12` and the three products, in that order.
    fn multiply(
        &mut self,
        sf: bool,
        lm: bool,
        mx: MvmvaMatrix,
        v: MvmvaVector,
        cv: MvmvaTranslation,
    ) {
        let m = match mx {
            MvmvaMatrix::Rotation => self.rt,
            MvmvaMatrix::Light => self.llm,
            MvmvaMatrix::Color => self.lcm,
        }
        .map(i64::from);
        let [x, y, z] = match v {
            MvmvaVector::V0 => self.v[0],
            MvmvaVector::V1 => self.v[1],
            MvmvaVector::V2 => self.v[2],
            MvmvaVector::Ir => self.ir,
        }
        .map(i64::from);
        let t = match cv {
            MvmvaTranslation::Tr => self.tr,
            MvmvaTranslation::Bk => self.bk,
            MvmvaTranslation::None => [0; 3],
        }
        .map(i64::from);
        let row =
            |t: i64, a: i64, b: i64, c: i64| Int44::new(t << 12).add(a * x).add(b * y).add(c * z);
        let a = [
            row(t[0], m[0], m[1], m[2]),
            row(t[1], m[3], m[4], m[5]),
            row(t[2], m[6], m[7], m[8]),
        ];
        self.set_mac_ir(a, sf, lm);
    }

    /// `MVMVA` (FLAG cleared first): MAC1..3 and IR1..3 of `matrixVectorMultiply` (`mx < 3`,
    /// `cv != 2`: per row the 44-bit sum of `cv << 12` and the three products, in that order).
    pub fn mvmva(
        &mut self,
        sf: bool,
        lm: bool,
        mx: MvmvaMatrix,
        v: MvmvaVector,
        cv: MvmvaTranslation,
    ) -> [i32; 3] {
        self.flag = 0;
        self.multiply(sf, lm, mx, v, cv);
        self.mac
    }

    /// `pushColor`: the FIFO moves down, RGB2 = CODE of RGBC and `limC1..3(MAC1..3 >> 4)`.
    fn push_color(&mut self) {
        self.rgb[0] = self.rgb[1];
        self.rgb[1] = self.rgb[2];
        let r = self.lim(self.mac[0] >> 4, 0xff, 0, COLOR_R_SAT) as u32;
        let g = self.lim(self.mac[1] >> 4, 0xff, 0, COLOR_G_SAT) as u32;
        let b = self.lim(self.mac[2] >> 4, 0xff, 0, COLOR_B_SAT) as u32;
        self.rgb[2] = (self.rgbc & 0xFF00_0000) | (b << 16) | (g << 8) | r;
    }

    /// `depthCue<sf, lm>(in)`: per component `MAC = A(in + IR0 * limB<false>(A((FC << 12) - in)))`,
    /// then IR from MAC.
    fn depth_cue(&mut self, sf: bool, lm: bool, input: [i64; 3]) {
        let fc = self.fc.map(i64::from);
        let ir0 = i64::from(self.ir0);
        let flags = [
            (MAC1_POS, MAC1_NEG, IR1_SAT),
            (MAC2_POS, MAC2_NEG, IR2_SAT),
            (MAC3_POS, MAC3_NEG, IR3_SAT),
        ];
        let mut mac = [0i32; 3];
        for (((m, (pos, neg, sat)), i), f) in mac.iter_mut().zip(flags).zip(input).zip(fc) {
            let inner = self.bounds(Int44::new((f << 12) - i), sf, pos, neg);
            let l = self.lim(inner, 0x7fff, -0x8000, sat);
            *m = self.bounds(Int44::new(i + ir0 * i64::from(l)), sf, pos, neg);
        }
        self.mac = mac;
        let i1 = self.lim_b(self.mac[0], lm, IR1_SAT);
        let i2 = self.lim_b(self.mac[1], lm, IR2_SAT);
        let i3 = self.lim_b(self.mac[2], lm, IR3_SAT);
        self.ir = [i1, i2, i3];
    }

    fn light_and_color(&mut self, sf: bool, lm: bool, v: MvmvaVector) {
        // lightTransform<sf, lm, v>, colorMatrix<sf, lm>.
        self.multiply(sf, lm, MvmvaMatrix::Light, v, MvmvaTranslation::None);
        self.multiply(
            sf,
            lm,
            MvmvaMatrix::Color,
            MvmvaVector::Ir,
            MvmvaTranslation::Bk,
        );
    }

    /// `DPCS`: depth-cue RGBC toward FC using IR0, then append the saturated RGB result.
    pub fn dpcs(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        let input = [
            self.rgbc as u8,
            (self.rgbc >> 8) as u8,
            (self.rgbc >> 16) as u8,
        ]
        .map(|c| i64::from(c) << 16);
        self.depth_cue(sf, lm, input);
        self.push_color();
    }

    /// `NCT`: for V0, V1, V2 `ncsCore` (light transform, color matrix, push color).
    pub fn nct(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        for v in [MvmvaVector::V0, MvmvaVector::V1, MvmvaVector::V2] {
            self.light_and_color(sf, lm, v);
            self.push_color();
        }
    }

    /// `NCDT`: for V0, V1, V2 `ncdsCore` (light transform, color matrix, `depthCueColor`, push
    /// color).
    pub fn ncdt(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        for v in [MvmvaVector::V0, MvmvaVector::V1, MvmvaVector::V2] {
            self.light_and_color(sf, lm, v);
            let c = self.rgbc;
            let input = [
                i64::from((c & 0xFF) << 4) * i64::from(self.ir[0]),
                i64::from(((c >> 8) & 0xFF) << 4) * i64::from(self.ir[1]),
                i64::from(((c >> 16) & 0xFF) << 4) * i64::from(self.ir[2]),
            ];
            self.depth_cue(sf, lm, input);
            self.push_color();
        }
    }

    /// `SQR`: MAC = `A(IR * IR)`, IR from MAC.
    pub fn sqr(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        let a = self.ir.map(|i| Int44::new(i64::from(i) * i64::from(i)));
        self.set_mac_ir(a, sf, lm);
    }

    /// `GPF`: MAC = `A(IR0 * IR)`, IR from MAC, push color.
    pub fn gpf(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        let ir0 = i64::from(self.ir0);
        let a = self.ir.map(|i| Int44::new(ir0 * i64::from(i)));
        self.set_mac_ir(a, sf, lm);
        self.push_color();
    }

    /// `GPL`: MAC = `A((MAC << 12 for sf) + IR0 * IR)`, IR from MAC, push color.
    pub fn gpl(&mut self, sf: bool, lm: bool) {
        self.flag = 0;
        let ir0 = i64::from(self.ir0);
        let mut a = [Int44::new(0); 3];
        for ((out, m), i) in a.iter_mut().zip(self.mac).zip(self.ir) {
            let m = i64::from(m);
            let shifted = if sf { m << 12 } else { m };
            *out = Int44::new(shifted + ir0 * i64::from(i));
        }
        self.set_mac_ir(a, sf, lm);
        self.push_color();
    }
}
