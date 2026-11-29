//! Deterministic native video events and the reached free-running Hblank counter.
//!
//! The epoch starts at line zero as a native engine timing boundary, not a recovered BIOS phase.
//! Only explicit advancement creates events. Reads never advance time or execute callbacks.
//! The NTSC non-interlaced profile follows the pinned reference's 263-line period and line-243
//! VBlank edge. This is a logical clock, not cycle-accurate CPU/GPU emulation.
use std::rc::Rc;

const LINES: u16 = 263;
const VBLANK: u16 = 243;

/// Fractional pacing for the explicit native 60-Hz profile, with 44,100 SPU samples per second.
///
/// This holds only a rational remainder, not an independent clock or an absolute sample epoch.
/// The profile assigns 735 samples to 263 raster lines. It is a functional native scheduling
/// policy, not a claim about original subframe CPU cycles or a universal NTSC refresh rate.
#[derive(Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FunctionalSamplePacing {
    remainder: u32,
}

/// A checked projection which has not advanced any device or committed the fractional remainder.
#[derive(Debug, PartialEq, Eq)]
pub struct SampleProjection {
    current: u64,
    target: u64,
    prior_remainder: u32,
    remainder: u32,
}

impl SampleProjection {
    /// Target of the explicitly requested physical advance.
    pub const fn target(&self) -> u64 {
        self.target
    }
    /// Starting epoch supplied by the actual SPU owner.
    pub const fn current(&self) -> u64 {
        self.current
    }
}

impl FunctionalSamplePacing {
    /// Fraction still owed, in units of one 263rd of a sample.
    pub const fn remainder(&self) -> u32 {
        self.remainder
    }

    /// Projects an explicit raster interval from the actual device's completed sample epoch.
    /// A read of this result does not move either clock or any voice.
    pub fn project(&self, current: u64, lines: u16) -> Result<SampleProjection, Error> {
        let numerator = u32::from(lines)
            .checked_mul(735)
            .and_then(|value| value.checked_add(self.remainder))
            .ok_or(Error::Exhausted)?;
        let delta = numerator / u32::from(LINES);
        let target = current
            .checked_add(u64::from(delta))
            .ok_or(Error::Exhausted)?;
        Ok(SampleProjection {
            current,
            target,
            prior_remainder: self.remainder,
            remainder: numerator % u32::from(LINES),
        })
    }

    /// Commits the remainder only after the actual device reports completion at the target.
    /// Failed advancement retains the previous remainder; integrating owners must be terminal
    /// after a partial device failure rather than retrying an already executed sample prefix.
    pub fn commit(&mut self, projection: SampleProjection, completed: u64) -> Result<(), Error> {
        if completed != projection.target || self.remainder != projection.prior_remainder {
            return Err(Error::IncompleteSamples);
        }
        self.remainder = projection.remainder;
        Ok(())
    }
}

/// Unsupported clock state or invalid delivery capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// No GP1 reset or display-mode command has established the requested bits.
    MissingDisplay,
    /// A requested status bit is outside the implemented display-clock subset.
    StatusMask(u32),
    /// The received mode requires a different raster profile.
    UnsupportedDisplay(u8),
    /// No timer-mode write has established the counter.
    MissingTimer,
    /// Timer configuration is outside the reached `0x100` Hblank free-run mode.
    UnsupportedTimer(u16),
    /// A physical edge is still awaiting consumption by the integrating dispatcher.
    PendingEdge,
    /// Delivery came from another clock epoch.
    ForeignEdge,
    /// Edge order or lifecycle does not match the current pending edge.
    StaleEdge,
    /// The native event ordinal cannot advance further.
    Exhausted,
    /// GP1 operation is outside the explicitly supported configuration subset.
    UnsupportedCommand(u32),
    /// The supplied device completion does not match the projected sample target/remainder.
    IncompleteSamples,
}

/// A physical edge produced by this clock, without an inferred kernel callback or IRQ service.
#[derive(Debug)]
pub struct Edge {
    owner: Rc<()>,
    ordinal: u64,
    lines: u16,
}
impl Edge {
    /// Native ordinal; not the game's software VBlank counter.
    pub const fn ordinal(&self) -> u64 {
        self.ordinal
    }
    /// Hblank edges traversed since the previous explicit advancement.
    pub const fn lines(&self) -> u16 {
        self.lines
    }
}

/// Single display-clock owner; software counter `755D4` remains exclusively in KernelState.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Clock {
    identity: Rc<()>,
    line: u16,
    ordinal: u64,
    pending: bool,
    mode: Option<u8>,
    parity: Option<bool>,
    timer_mode: Option<u16>,
    timer: Option<u16>,
}
impl Default for Clock {
    fn default() -> Self {
        Self::native_epoch()
    }
}
impl Clock {
    /// Starts a native epoch at line zero. Device configuration and timer bytes remain unknown.
    pub fn native_epoch() -> Self {
        Self {
            identity: Rc::new(()),
            line: 0,
            ordinal: 0,
            pending: false,
            mode: None,
            parity: None,
            timer_mode: None,
            timer: None,
        }
    }
    /// Actual line in this native timing epoch.
    pub const fn line(&self) -> u16 {
        self.line
    }
    /// Number of physically produced edges, separate from delivered kernel callbacks.
    pub const fn edges(&self) -> u64 {
        self.ordinal
    }
    /// Last received GP1(08h) mode, including a mode outside the supported timing subset.
    pub const fn mode(&self) -> Option<u8> {
        self.mode
    }
    /// Applies only the configuration effects needed by this clock. No GP0/render work is claimed.
    /// Reset establishes GP1 mode zero and the reference reset parity bit, without resetting time.
    pub fn gp1(&mut self, command: u32) -> Result<(), Error> {
        match command >> 24 {
            0 => {
                self.mode = Some(0);
                self.parity = Some(false);
            }
            8 => self.mode = Some(command as u8),
            // These operations do not modify the clock's mode, phase or Hblank timer.
            1..=7 | 16 => {}
            _ => return Err(Error::UnsupportedCommand(command)),
        }
        Ok(())
    }
    /// Applies the actual low-halfword mode write and its hardware counter reset.
    /// An unsupported mode is retained; it fails when progress needs its unported semantics.
    pub fn write_timer_mode(&mut self, value: u16) -> Option<u16> {
        let previous = self.timer_mode.replace(value);
        self.timer = Some(0);
        previous
    }
    /// Pure counter read. Upper bits follow the pinned reference's zero-extended 16-bit read.
    pub fn timer(&self) -> Result<u32, Error> {
        self.timer.map(u32::from).ok_or(Error::MissingTimer)
    }
    /// Pure masked GPU status read; no other renderer/FIFO/status bits are fabricated.
    pub fn gpu_status(&self, mask: u32) -> Result<u32, Error> {
        if mask & !0x8040_0000 != 0 {
            return Err(Error::StatusMask(mask));
        }
        if mask == 0 {
            return Ok(0);
        }
        let mode = self.mode.ok_or(Error::MissingDisplay)?;
        let mut value = if mode & 0x20 != 0 { 0x0040_0000 } else { 0 };
        if mask & 0x8000_0000 != 0 {
            self.profile()?;
            if self.parity.ok_or(Error::MissingDisplay)? {
                value |= 0x8000_0000;
            }
        }
        Ok(value & mask)
    }
    /// Advances the native scheduler to the next physical VBlank edge, without delivering it.
    /// A source wait may request this operation; merely reading its condition never calls it.
    pub fn advance_to_vblank(&mut self) -> Result<Edge, Error> {
        if self.pending {
            return Err(Error::PendingEdge);
        }
        self.profile()?;
        let mode = self.timer_mode.ok_or(Error::MissingTimer)?;
        if mode != 0x100 {
            return Err(Error::UnsupportedTimer(mode));
        }
        let timer = self.timer.ok_or(Error::MissingTimer)?;
        let parity = self.parity.ok_or(Error::MissingDisplay)?;
        let ordinal = self.ordinal.checked_add(1).ok_or(Error::Exhausted)?;
        let lines = if self.line < VBLANK {
            VBLANK.wrapping_sub(self.line)
        } else {
            LINES.wrapping_sub(self.line).wrapping_add(VBLANK)
        };
        self.line = VBLANK;
        self.ordinal = ordinal;
        self.timer = Some(timer.wrapping_add(lines));
        self.parity = Some(!parity);
        self.pending = true;
        Ok(Edge {
            owner: Rc::clone(&self.identity),
            ordinal,
            lines,
        })
    }
    /// Pure distance to the next supported VBlank edge, for device work before that edge.
    pub fn lines_until_vblank(&self) -> Result<u16, Error> {
        if self.pending {
            return Err(Error::PendingEdge);
        }
        self.profile()?;
        let mode = self.timer_mode.ok_or(Error::MissingTimer)?;
        if mode != 0x100 {
            return Err(Error::UnsupportedTimer(mode));
        }
        self.timer.ok_or(Error::MissingTimer)?;
        self.parity.ok_or(Error::MissingDisplay)?;
        self.ordinal.checked_add(1).ok_or(Error::Exhausted)?;
        Ok(if self.line < VBLANK {
            VBLANK.wrapping_sub(self.line)
        } else {
            LINES.wrapping_sub(self.line).wrapping_add(VBLANK)
        })
    }
    /// Consumes exactly one actual physical edge, including an edge masked by the native gate.
    /// The caller separately decides whether to raise/service a kernel interrupt.
    pub fn consume(&mut self, edge: Edge) -> Result<(), Error> {
        if !Rc::ptr_eq(&self.identity, &edge.owner) {
            return Err(Error::ForeignEdge);
        }
        if !self.pending || edge.ordinal != self.ordinal {
            return Err(Error::StaleEdge);
        }
        self.pending = false;
        Ok(())
    }
    fn profile(&self) -> Result<(), Error> {
        let mode = self.mode.ok_or(Error::MissingDisplay)?;
        if mode & 0x28 != 0 {
            return Err(Error::UnsupportedDisplay(mode));
        }
        Ok(())
    }
}
