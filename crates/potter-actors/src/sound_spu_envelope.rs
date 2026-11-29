//! Bounded logical ADSR envelope for one SPU voice.
//!
//! The component has no clock, voice index, SPU RAM, or device ownership. Its owner decides when
//! [`crate::sound_spu_envelope::Envelope::step`] executes. Register writes affect subsequent steps without resetting the live
//! level or rate fraction. Behavior is derived from the pinned PCSX-Redux ADSR model at commit
//! `176ab98188e2f7d7ed86f4f0963a2448ae264779`, rather than copied from its implementation.

use core::fmt;

/// Identifies one of the two 16-bit ADSR registers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdsrRegister {
    /// Attack, decay, and sustain-level register.
    Low,
    /// Sustain and release register.
    High,
}

/// Explicit written/unknown inputs for the two ADSR registers.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub struct AdsrConfig {
    low: Option<u16>,
    high: Option<u16>,
}

impl AdsrConfig {
    /// Constructs configuration whose two register values have not been established.
    #[must_use]
    pub const fn unknown() -> Self {
        Self {
            low: None,
            high: None,
        }
    }

    /// Constructs configuration from the exact written 16-bit register values.
    #[must_use]
    pub const fn from_registers(low: u16, high: u16) -> Self {
        Self {
            low: Some(low),
            high: Some(high),
        }
    }

    /// Returns the exact low register, or `None` when its writer is unknown.
    #[must_use]
    pub const fn low(self) -> Option<u16> {
        self.low
    }

    /// Returns the exact high register, or `None` when its writer is unknown.
    #[must_use]
    pub const fn high(self) -> Option<u16> {
        self.high
    }
}

/// Current phase of the logical envelope.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub enum Phase {
    /// Rising from zero after key-on.
    Attack,
    /// Exponential fall toward the configured sustain threshold.
    Decay,
    /// Configured linear or exponential rise/fall after decay.
    Sustain,
    /// Fall after the first key-off of the current key-on epoch.
    Release,
    /// No active envelope, or release completed below zero.
    Stopped,
}

/// A step cannot be evaluated because a required register writer is unknown.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvelopeError {
    /// The named register is required by the current phase but is not known.
    UnknownRegister(AdsrRegister),
}

impl fmt::Display for EnvelopeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownRegister(AdsrRegister::Low) => {
                formatter.write_str("ADSR low register is unknown")
            }
            Self::UnknownRegister(AdsrRegister::High) => {
                formatter.write_str("ADSR high register is unknown")
            }
        }
    }
}

impl std::error::Error for EnvelopeError {}

/// ADSR state for one logical voice, advanced only by explicit calls to [`Envelope::step`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub struct Envelope {
    config: AdsrConfig,
    phase: Phase,
    level: u16,
    fraction: u32,
    stop_requested: bool,
}

impl Envelope {
    /// Creates a stopped, zero-level envelope with explicit configuration inputs.
    #[must_use]
    pub const fn new(config: AdsrConfig) -> Self {
        Self {
            config,
            phase: Phase::Stopped,
            level: 0,
            fraction: 0,
            stop_requested: false,
        }
    }

    /// Creates a stopped envelope from exact low/high register writes.
    #[must_use]
    pub const fn from_registers(low: u16, high: u16) -> Self {
        Self::new(AdsrConfig::from_registers(low, high))
    }

    /// Starts a new key-on epoch at Attack with zero level and zero rate fraction.
    ///
    /// This also clears an earlier key-off request. No envelope sample is executed by this call.
    pub fn key_on(&mut self) {
        self.phase = Phase::Attack;
        self.level = 0;
        self.fraction = 0;
        self.stop_requested = false;
    }

    /// Records key-off; the next explicit step is the first Release step.
    ///
    /// The visible phase does not change until that step. Repeated key-off calls have no extra
    /// effect. If an owner is processing a sample that precedes the key-off event, it must call
    /// [`Envelope::step`] before `key_off`; for a key-off at that sample's boundary, call
    /// `key_off` first so the same step executes Release.
    pub fn key_off(&mut self) {
        if self.phase != Phase::Stopped {
            self.stop_requested = true;
        }
    }

    /// Replaces the exact low register while preserving phase, level, and rate fraction.
    pub fn set_low(&mut self, value: u16) {
        self.config.low = Some(value);
    }

    /// Replaces the exact high register while preserving phase, level, and rate fraction.
    pub fn set_high(&mut self, value: u16) {
        self.config.high = Some(value);
    }

    /// Returns the current raw register inputs.
    #[must_use]
    pub const fn config(&self) -> AdsrConfig {
        self.config
    }

    /// Returns the current phase without advancing it.
    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// Returns the full unsigned 15-bit envelope level, not a 10-bit mirror or Boolean status.
    #[must_use]
    pub const fn level(&self) -> u16 {
        self.level
    }

    /// Returns the fractional rate accumulator used by the current phase.
    #[must_use]
    pub const fn fraction(&self) -> u32 {
        self.fraction
    }

    /// Returns whether key-off has been recorded in the current key-on epoch.
    #[must_use]
    pub const fn stop_requested(&self) -> bool {
        self.stop_requested
    }

    /// Clears the actual level when a non-repeating ADPCM end turns off the voice.
    ///
    /// This is the source's paired `exEnvelopeVol = 0` and `exVolume = 0` write, represented here
    /// by the single full-precision level. Phase, rate fraction, configuration, and pending key-off
    /// state are preserved exactly. The owner calls this only after reaching that ADPCM stop, before
    /// the same-sample silent readout; it is not a general reset or error cleanup operation.
    pub fn clear_level_at_adpcm_end(&mut self) {
        self.level = 0;
    }

    /// Executes exactly one envelope sample and returns its full 15-bit level.
    ///
    /// A pending key-off selects Release before this sample is evaluated. Unknown configuration
    /// produces a typed error without changing phase, level, fraction, or the pending key-off.
    /// Stopped envelopes return zero without requiring register configuration.
    pub fn step(&mut self) -> Result<u16, EnvelopeError> {
        let mut next_phase = if self.stop_requested {
            Phase::Release
        } else {
            self.phase
        };
        if next_phase == Phase::Stopped {
            return Ok(0);
        }

        let mut level = i64::from(self.level);
        let mut fraction = self.fraction;
        match next_phase {
            Phase::Attack => {
                let low = self.require_low()?;
                let mut rate = attack_rate(low);
                if rate != 0x7F {
                    if low & 0x8000 != 0 && level >= 0x6000 {
                        rate = rate.saturating_add(8).min(0x7F);
                    }
                    advance_fraction(&mut fraction, rate);
                    if fraction == 0 {
                        level = level.wrapping_add(i64::from(numerator_increase(rate)));
                    }
                    if level >= 0x7FFF {
                        level = 0x7FFF;
                        next_phase = Phase::Decay;
                    }
                }
            }
            Phase::Decay => {
                let low = self.require_low()?;
                let rate = decay_rate(low).wrapping_mul(4);
                advance_fraction(&mut fraction, rate);
                if fraction == 0 {
                    level = level.wrapping_add(exponential_delta(rate, level));
                    level = level.max(0);
                    if ((level >> 11) & 0xF) <= i64::from(low & 0xF) {
                        next_phase = Phase::Sustain;
                    }
                }
            }
            Phase::Sustain => {
                let high = self.require_high()?;
                let mut rate = sustain_rate(high);
                if rate != 0x7F {
                    let increase = high & 0x4000 == 0;
                    let exponential = high & 0x8000 != 0;
                    if increase && exponential && level >= 0x6000 {
                        rate = rate.saturating_add(8).min(0x7F);
                    }
                    advance_fraction(&mut fraction, rate);
                    if fraction == 0 {
                        level = level.wrapping_add(if increase {
                            i64::from(numerator_increase(rate))
                        } else if exponential {
                            exponential_delta(rate, level)
                        } else {
                            i64::from(numerator_decrease(rate))
                        });
                    }
                    level = level.clamp(0, 0x7FFF);
                }
            }
            Phase::Release => {
                let high = self.require_high()?;
                let coarse_rate = release_rate(high);
                if coarse_rate != 0x1F {
                    let rate = coarse_rate.wrapping_mul(4);
                    advance_fraction(&mut fraction, rate);
                    if fraction == 0 {
                        level = level.wrapping_add(if high & 0x20 != 0 {
                            exponential_delta(rate, level)
                        } else {
                            i64::from(numerator_decrease(rate))
                        });
                    }
                    if level < 0 {
                        level = 0;
                        next_phase = Phase::Stopped;
                    }
                }
            }
            Phase::Stopped => return Ok(0),
        }

        self.phase = next_phase;
        self.level = level.clamp(0, 0x7FFF) as u16;
        self.fraction = fraction;
        Ok(self.level)
    }

    fn require_low(&self) -> Result<u16, EnvelopeError> {
        self.config
            .low
            .ok_or(EnvelopeError::UnknownRegister(AdsrRegister::Low))
    }

    fn require_high(&self) -> Result<u16, EnvelopeError> {
        self.config
            .high
            .ok_or(EnvelopeError::UnknownRegister(AdsrRegister::High))
    }
}

const fn attack_rate(low: u16) -> u8 {
    ((low & 0x7F00) >> 8) as u8
}

const fn decay_rate(low: u16) -> u8 {
    ((low & 0x00F0) >> 4) as u8
}

const fn sustain_rate(high: u16) -> u8 {
    ((high & 0x1FC0) >> 6) as u8
}

const fn release_rate(high: u16) -> u8 {
    (high & 0x001F) as u8
}

fn denominator(rate: u8) -> u32 {
    if rate < 48 {
        1
    } else {
        let shift = u32::from(rate >> 2).min(26);
        1_u32 << (shift.saturating_sub(11))
    }
}

fn numerator_increase(rate: u8) -> i32 {
    let step = 7i32.wrapping_sub(i32::from(rate & 3));
    if rate < 48 {
        step << (11u32.saturating_sub(u32::from(rate >> 2)))
    } else {
        step
    }
}

fn numerator_decrease(rate: u8) -> i32 {
    let step = (-8i32).wrapping_add(i32::from(rate & 3));
    if rate < 48 {
        step << (11u32.saturating_sub(u32::from(rate >> 2)))
    } else {
        step
    }
}

fn exponential_delta(rate: u8, level: i64) -> i64 {
    i64::from(numerator_decrease(rate)).wrapping_mul(level) >> 15
}

fn advance_fraction(fraction: &mut u32, rate: u8) {
    *fraction = fraction.wrapping_add(1);
    if *fraction >= denominator(rate) {
        *fraction = 0;
    }
}

#[cfg(test)]
mod audible_comparison {
    #![allow(clippy::unwrap_used)]
    use super::Envelope;
    #[test]
    fn audible_envelope_matches_guest_logical_levels() {
        for (low, high) in [
            (0x000f, 0x1fc0),
            (0x8f1f, 0x9fc5),
            (0x2a83, 0x47ef),
            (0x7f00, 0xffff),
            (0xc521, 0xa008),
        ] {
            let mut guest = Envelope::from_registers(low, high);
            let mut audible = hp2_psx_spu::Envelope::default();
            guest.key_on();
            audible.key_on();
            for sample in 0..20_000 {
                if sample == 10_000 {
                    guest.key_off();
                    audible.key_off();
                }
                assert_eq!(
                    guest.step().unwrap(),
                    audible.step(low, high),
                    "ADSR {low:04x}/{high:04x}, sample {sample}"
                );
            }
        }
    }
}
