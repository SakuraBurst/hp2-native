//! Bounded ADPCM header and pitch cursor for one logical SPU voice.
//!
//! This component tracks block termination and repetition for audible and silent readout walks.
//! It does not decode PCM, mix audio, own SPU RAM, choose an interpolation mode, or track key-on
//! timing. Behavior follows the pinned PCSX-Redux source at commit
//! `176ab98188e2f7d7ed86f4f0963a2448ae264779`.

use core::fmt;

/// Size of the original SPU RAM address window in bytes.
pub const SPU_RAM_SIZE: u32 = 0x80000;
/// Number of decoded samples represented by one ADPCM block.
pub const SAMPLES_PER_BLOCK: u8 = 28;
const PITCH_UNIT: u32 = 0x10000;
const BLOCK_SIZE: u32 = 16;

/// A validated, 16-byte-aligned byte address in the original SPU RAM window.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub struct RamAddress(u32);

impl RamAddress {
    /// Validates an actual byte address already converted from its register by the owner.
    pub const fn new(byte_address: u32) -> Result<Self, AddressError> {
        if byte_address >= SPU_RAM_SIZE {
            return Err(AddressError::OutOfRange { byte_address });
        }
        if !byte_address.is_multiple_of(BLOCK_SIZE) {
            return Err(AddressError::Unaligned { byte_address });
        }
        Ok(Self(byte_address))
    }

    /// Returns the actual byte address of the block start.
    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// An actual SPU byte address is outside the supported block grid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressError {
    /// The address is not below the 512 KiB RAM window size.
    OutOfRange {
        /// Rejected byte address.
        byte_address: u32,
    },
    /// The address is not aligned to a 16-byte ADPCM block.
    Unaligned {
        /// Rejected byte address.
        byte_address: u32,
    },
}

impl fmt::Display for AddressError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange { byte_address } => {
                write!(
                    formatter,
                    "SPU RAM address {byte_address:#x} is out of range"
                )
            }
            Self::Unaligned { byte_address } => {
                write!(
                    formatter,
                    "SPU RAM address {byte_address:#x} is not block-aligned"
                )
            }
        }
    }
}

impl std::error::Error for AddressError {}

/// Explicit initial number of decoded samples owed by the pitch counter at key-on.
///
/// The owner selects `Three` for oracle interpolation modes at least two and `One` otherwise.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub enum InitialOwedSamples {
    /// Seed the 16.16 pitch counter with `0x10000`.
    One,
    /// Seed the 16.16 pitch counter with `0x30000`.
    Three,
}

/// Current ADPCM block cursor, including the distinct stopped sentinel.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub enum CursorPosition {
    /// The next block whose flag byte will be fetched when the buffer is exhausted.
    Block(RamAddress),
    /// An end block without exact repeat has been selected; its 28 samples may still be pending.
    Stopped,
}

/// Result of consuming all samples owed before one audible or silent output step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WalkStatus {
    /// Samples were consumed; the owner performs any audible ADSR step and then accumulates pitch.
    Active,
    /// An audible walk must terminate ENVX, or a silent walk without repeat cannot advance.
    ReachedStop,
}

/// Borrowed access to established SPU header bytes.
///
/// Implementations return only the flag byte at `block.get() + 1`. `None` means that byte is not
/// established; implementations must not substitute zero or expose PCM through this interface.
pub trait HeaderSource {
    /// Returns the established flag byte for `block`, or `None` when it is unknown.
    fn flag_byte(&self, block: RamAddress) -> Option<u8>;
}

/// A cursor step cannot preserve source semantics with the available inputs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorError {
    /// A required block flag byte has no established source value.
    MissingHeader {
        /// Start of the block whose flag byte is unknown.
        block: RamAddress,
    },
    /// The bounded pitch counter could not represent its next value.
    PitchCounterOverflow,
    /// The internal decoded-sample counter was inconsistent with the walk invariant.
    SampleCounterUnderflow,
    /// The internal pitch counter was inconsistent with the walk invariant.
    PitchCounterUnderflow,
}

impl fmt::Display for CursorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingHeader { block } => {
                write!(
                    formatter,
                    "ADPCM flag byte at block {:#x} is unknown",
                    block.get()
                )
            }
            Self::PitchCounterOverflow => formatter.write_str("ADPCM pitch counter overflow"),
            Self::SampleCounterUnderflow => {
                formatter.write_str("ADPCM decoded-sample counter underflow")
            }
            Self::PitchCounterUnderflow => formatter.write_str("ADPCM pitch counter underflow"),
        }
    }
}

impl std::error::Error for CursorError {}

/// Header/pitch state for one actual voice, advanced only by explicit owner calls.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub struct Cursor {
    position: CursorPosition,
    loop_address: Option<RamAddress>,
    ignore_loop: bool,
    remaining_samples: u8,
    pitch_counter: u32,
    pitch_step: u32,
}

impl Cursor {
    /// Creates key-on cursor state from actual byte addresses and explicit oracle seed inputs.
    #[must_use]
    pub const fn new(
        start: RamAddress,
        loop_address: Option<RamAddress>,
        initial_owed_samples: InitialOwedSamples,
        pitch: u16,
    ) -> Self {
        let pitch_counter = match initial_owed_samples {
            InitialOwedSamples::One => PITCH_UNIT,
            InitialOwedSamples::Three => 3 * PITCH_UNIT,
        };
        Self {
            position: CursorPosition::Block(start),
            loop_address,
            ignore_loop: false,
            remaining_samples: 0,
            pitch_counter,
            pitch_step: pitch_step(pitch),
        }
    }

    /// Returns the current block cursor or stopped sentinel.
    #[must_use]
    pub const fn position(self) -> CursorPosition {
        self.position
    }

    /// Returns the known repeat address; address zero remains distinct from no repeat address.
    #[must_use]
    pub const fn loop_address(self) -> Option<RamAddress> {
        self.loop_address
    }

    /// Returns whether header loop-start flags are currently ignored.
    #[must_use]
    pub const fn ignore_loop(self) -> bool {
        self.ignore_loop
    }

    /// Returns decoded samples left in the current block.
    #[must_use]
    pub const fn remaining_samples(self) -> u8 {
        self.remaining_samples
    }

    /// Returns the current 16.16 pitch counter.
    #[must_use]
    pub const fn pitch_counter(self) -> u32 {
        self.pitch_counter
    }

    /// Returns the current per-envelope-sample pitch increment.
    #[must_use]
    pub const fn pitch_step(self) -> u32 {
        self.pitch_step
    }

    /// Changes pitch for subsequent steps using the exact `0x3fff` clamp and nonzero step rule.
    ///
    /// The owner must first advance to the write with the old pitch; this method performs no timing.
    pub fn set_pitch(&mut self, pitch: u16) {
        self.pitch_step = pitch_step(pitch);
    }

    /// Applies a CPU repeat-address write and the owner's explicit `ignoreLoop` timing decision.
    ///
    /// The ignore flag is sticky, matching the source's read-modify-write behavior. This component
    /// deliberately does not decide whether the third startup header fetch has passed.
    pub fn write_loop(&mut self, address: RamAddress, ignore_loop: bool) {
        self.loop_address = Some(address);
        self.ignore_loop |= ignore_loop;
    }

    /// Consumes every decoded sample owed before one ADSR step.
    ///
    /// Each newly entered block causes exactly one borrowed flag-byte fetch. Successful earlier
    /// samples and blocks remain committed if a later header is missing; the failed sample is not
    /// consumed. On `ReachedStop`, the owner must terminate ENVX and immediately attempt the silent
    /// readout for this same sample.
    pub fn advance_before_envelope<S: HeaderSource + ?Sized>(
        &mut self,
        source: &S,
    ) -> Result<WalkStatus, CursorError> {
        self.advance_observed(source, false, |_, _, _| {})
    }

    /// Advances the one cursor in either audible or silent mode, observing each successful fetch
    /// with the repeat address captured before the current header can latch a new one.
    pub(crate) fn advance_observed<S, F>(
        &mut self,
        source: &S,
        silent: bool,
        mut on_fetch: F,
    ) -> Result<WalkStatus, CursorError>
    where
        S: HeaderSource + ?Sized,
        F: FnMut(RamAddress, u8, Option<RamAddress>),
    {
        while self.pitch_counter >= PITCH_UNIT {
            if self.remaining_samples == 0 {
                let block = match self.position {
                    CursorPosition::Stopped => {
                        if !silent {
                            return Ok(WalkStatus::ReachedStop);
                        }
                        let Some(address) = self.loop_address else {
                            return Ok(WalkStatus::ReachedStop);
                        };
                        address
                    }
                    CursorPosition::Block(block) => block,
                };
                let flags = source
                    .flag_byte(block)
                    .ok_or(CursorError::MissingHeader { block })?;
                on_fetch(block, flags, self.loop_address);
                let mut next = block
                    .get()
                    .checked_add(BLOCK_SIZE)
                    .ok_or(CursorError::PitchCounterOverflow)?;
                if flags & 4 != 0 && !self.ignore_loop {
                    self.loop_address = Some(block);
                }
                if flags & 1 != 0 {
                    self.position = if flags == 3 {
                        match self.loop_address {
                            Some(address) => CursorPosition::Block(address),
                            None => CursorPosition::Stopped,
                        }
                    } else {
                        CursorPosition::Stopped
                    };
                } else {
                    if next >= SPU_RAM_SIZE {
                        next = next
                            .checked_sub(SPU_RAM_SIZE)
                            .ok_or(CursorError::PitchCounterUnderflow)?;
                    }
                    self.position = CursorPosition::Block(RamAddress(next));
                }
                self.remaining_samples = SAMPLES_PER_BLOCK;
            }
            self.remaining_samples = self
                .remaining_samples
                .checked_sub(1)
                .ok_or(CursorError::SampleCounterUnderflow)?;
            self.pitch_counter = self
                .pitch_counter
                .checked_sub(PITCH_UNIT)
                .ok_or(CursorError::PitchCounterUnderflow)?;
        }
        Ok(WalkStatus::Active)
    }

    /// Adds pitch after an audible ADSR step or a successful silent readout step.
    ///
    /// Keeping this separate preserves the source order: owed ADPCM samples precede ADSR, while
    /// the pitch increment follows ADSR or discarded silent samples. Do not call this after
    /// `ReachedStop` or a failed walk. The legacy method name preserves the bounded public API.
    pub fn accumulate_pitch_after_envelope(&mut self) -> Result<(), CursorError> {
        self.pitch_counter = self
            .pitch_counter
            .checked_add(self.pitch_step)
            .ok_or(CursorError::PitchCounterOverflow)?;
        Ok(())
    }
}

const fn pitch_step(pitch: u16) -> u32 {
    let clamped = if pitch > 0x3fff { 0x3fff } else { pitch };
    let step = (clamped as u32) << 4;
    if step == 0 { 1 } else { step }
}
