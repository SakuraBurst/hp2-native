//! Full precision envelope, following the pinned Redux adsr.cc rate equations.
use hp2_checkpoint::Snapshot;

/// Independent audible ADSR state. Register inputs may change between samples.
#[derive(Clone, Debug, Default, PartialEq, Eq, Snapshot)]
pub struct Envelope {
    phase: u8,
    level: i32,
    fraction: u32,
    release: bool,
}
impl Envelope {
    /// Restarts attack at zero, including the rate fraction.
    pub fn key_on(&mut self) {
        *self = Self {
            phase: 1,
            ..Self::default()
        };
    }
    /// The next sample executes release, preserving the fraction.
    pub fn key_off(&mut self) {
        self.release = true;
    }
    /// Whether release has completed or no key-on occurred.
    pub fn stopped(&self) -> bool {
        self.phase == 0
    }
    /// Current Q15 level.
    pub fn level(&self) -> u16 {
        self.level as u16
    }
    pub(super) fn stop(&mut self) {
        self.phase = 0;
        self.level = 0;
    }
    /// Advances one sample using the actual two ADSR registers.
    pub fn step(&mut self, low: u16, high: u16) -> u16 {
        if self.phase == 0 {
            return 0;
        }
        if self.release {
            self.phase = 4;
        }
        let (mut rate, rise, exponential, frozen) = match self.phase {
            1 => (
                (low >> 8) & 127,
                true,
                low & 0x8000 != 0,
                (low >> 8) & 127 == 127,
            ),
            2 => (((low >> 4) & 15) * 4, false, true, false),
            3 => (
                (high >> 6) & 127,
                high & 0x4000 == 0,
                high & 0x8000 != 0,
                (high >> 6) & 127 == 127,
            ),
            _ => ((high & 31) * 4, false, high & 32 != 0, high & 31 == 31),
        };
        if frozen {
            return self.level();
        }
        if rise && exponential && self.level >= 0x6000 {
            rate = (rate + 8).min(127);
        }
        let shift = u32::from(rate >> 2);
        let interval = 1u32 << shift.min(26).saturating_sub(11);
        self.fraction += 1;
        if self.fraction >= interval {
            self.fraction = 0;
            let delta = if rise {
                7 - i32::from(rate & 3)
            } else {
                -8 + i32::from(rate & 3)
            } * (1 << 11u32.saturating_sub(shift));
            self.level += if exponential && !rise {
                (delta * self.level) >> 15
            } else {
                delta
            };
            if self.phase == 2 && ((self.level.max(0) >> 11) & 15) <= i32::from(low & 15) {
                self.phase = 3;
            }
        }
        if self.phase == 1 && self.level >= 0x7fff {
            self.phase = 2;
        }
        if self.phase == 4 && self.level < 0 {
            self.phase = 0;
        }
        self.level = self.level.clamp(0, 0x7fff);
        self.level()
    }
}
