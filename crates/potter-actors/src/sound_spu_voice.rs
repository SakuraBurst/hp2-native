//! Exact-sample timing for one SPU ENVX voice.
//!
//! The owner supplies sample indices, advances samples explicitly, and handles any physical IRQ
//! latch. This component owns one real [`Envelope`] and [`Cursor`]; it has no PCM, RAM copy, voice
//! array, CPU clock, or audio policy. Behavior follows pinned PCSX-Redux commit
//! `176ab98188e2f7d7ed86f4f0963a2448ae264779`.

use core::fmt;
use std::collections::VecDeque;

use super::sound_spu_cursor::{
    Cursor, CursorError, CursorPosition, HeaderSource, InitialOwedSamples, RamAddress, WalkStatus,
};
use super::sound_spu_device::SilentReach;
use super::sound_spu_envelope::{AdsrConfig, AdsrRegister, Envelope, EnvelopeError};

const KEY_ON_HEADER_FETCHES: u64 = 3;
const KEY_ON_SILENT_SAMPLES: u64 = 4;

/// A successful header fetch, reported without generating an IRQ.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeaderFetch {
    /// Sample whose processing fetched the header.
    pub sample: u64,
    /// Whether this is one of three startup reads or an ordinary block decode.
    pub kind: HeaderFetchKind,
    /// ADPCM block start.
    pub block: RamAddress,
    /// Established flag byte at `block + 1`.
    pub flags: u8,
    /// Repeat address before this header's flag 4 could latch a replacement.
    ///
    /// Startup reads report `None`; only decode fetches participate in the owner's IRQ checks.
    pub repeat_before: Option<RamAddress>,
}

/// Distinguishes direct startup reads from ordinary decode-boundary fetches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HeaderFetchKind {
    /// One of the first three reads of the key-on start block.
    Startup {
        /// Zero-based fetch number in the key-on timeline.
        ordinal: u8,
    },
    /// A fetch performed by the audible or silent pitch/ADPCM walk.
    Decode,
}

/// Observable result of one completed sample.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StepOutcome {
    /// Startup, idle, or post-end silence without an ADSR step.
    Silent,
    /// One ADSR step completed with this full 15-bit level.
    Envelope(u16),
    /// A non-repeating end forced ENVX to zero; silent readout was attempted on this same sample.
    Ended,
}

/// A timing or required-input failure; completed earlier samples remain committed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VoiceError {
    /// The caller moved behind the last completed sample.
    BackwardsEpoch {
        /// Last completed sample.
        current: u64,
        /// Rejected earlier sample.
        requested: u64,
    },
    /// A write did not supply the voice's exact current sample.
    EpochMismatch {
        /// Last completed sample known by the voice.
        current: u64,
        /// Caller-supplied sample.
        supplied: u64,
    },
    /// Per-sample stepping skipped or repeated a sample.
    NonContiguousStep {
        /// Only acceptable next sample.
        expected: u64,
        /// Rejected sample.
        requested: u64,
    },
    /// An exact sample computation exceeded `u64`.
    EpochOverflow,
    /// KEY ON has no established block-aligned start address.
    MissingStart,
    /// KEY ON has no established pitch register.
    MissingPitch,
    /// An ADSR register needed by the current phase is unknown.
    MissingAdsr(AdsrRegister),
    /// A required header or cursor operation failed.
    Cursor(CursorError),
}

impl fmt::Display for VoiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BackwardsEpoch { current, requested } => {
                write!(
                    formatter,
                    "sample epoch moved backwards from {current} to {requested}"
                )
            }
            Self::EpochMismatch { current, supplied } => {
                write!(
                    formatter,
                    "write epoch {supplied} does not equal voice epoch {current}"
                )
            }
            Self::NonContiguousStep {
                expected,
                requested,
            } => {
                write!(
                    formatter,
                    "sample step {requested} does not equal expected {expected}"
                )
            }
            Self::EpochOverflow => formatter.write_str("sample epoch overflow"),
            Self::MissingStart => formatter.write_str("KEY ON start address is unknown"),
            Self::MissingPitch => formatter.write_str("KEY ON pitch is unknown"),
            Self::MissingAdsr(register) => {
                write!(formatter, "ADSR {register:?} register is unknown")
            }
            Self::Cursor(error) => write!(formatter, "ADPCM cursor failed: {error}"),
        }
    }
}

impl std::error::Error for VoiceError {}

impl From<EnvelopeError> for VoiceError {
    fn from(error: EnvelopeError) -> Self {
        match error {
            EnvelopeError::UnknownRegister(register) => Self::MissingAdsr(register),
        }
    }
}

impl From<CursorError> for VoiceError {
    fn from(error: CursorError) -> Self {
        Self::Cursor(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
enum Playback {
    Idle,
    Starting {
        service: u64,
        first_step: u64,
        repeat_lock: u64,
        start: RamAddress,
    },
    Active,
    Ended,
    SilentReach(SilentReach),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
enum EventKind {
    KeyOn {
        start: RamAddress,
        loop_address: Option<RamAddress>,
        pitch: u16,
        playback: Playback,
    },
    KeyOff,
    AdsrLow(u16),
    AdsrHigh(u16),
    Pitch(u16),
    Loop(RamAddress),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
struct Event {
    sample: u64,
    kind: EventKind,
}

/// One explicitly timed SPU voice with source-ordered pending register events.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct SingleVoice {
    now: u64,
    initial_owed_samples: InitialOwedSamples,
    envelope: Envelope,
    cursor: Option<Cursor>,
    // Before the first KEY ON there is no cursor to own the applied repeat register.
    // Ownership transfers to Cursor at KEY ON; this field is never a cursor mirror.
    unkeyed_loop: Option<RamAddress>,
    playback: Playback,
    start: Option<RamAddress>,
    pitch: Option<u16>,
    events: VecDeque<Event>,
}

impl SingleVoice {
    /// Establishes a stopped, zero reset with no inherited envelope or cursor state.
    #[must_use]
    pub fn new(epoch: u64, initial_owed_samples: InitialOwedSamples) -> Self {
        Self {
            now: epoch,
            initial_owed_samples,
            envelope: Envelope::new(AdsrConfig::unknown()),
            cursor: None,
            unkeyed_loop: None,
            playback: Playback::Idle,
            start: None,
            pitch: None,
            events: VecDeque::new(),
        }
    }

    /// Returns the last completed sample. Reads never advance it.
    #[must_use]
    pub const fn current_epoch(&self) -> u64 {
        self.now
    }

    /// Returns current full 15-bit ENVX without advancing time or fetching a header.
    #[must_use]
    pub const fn read_envx(&self) -> u16 {
        if matches!(
            self.playback,
            Playback::Idle | Playback::Ended | Playback::SilentReach(_)
        ) {
            0
        } else {
            self.envelope.level()
        }
    }

    /// Borrows the actual envelope for read-only diagnostics.
    #[must_use]
    pub const fn envelope(&self) -> &Envelope {
        &self.envelope
    }

    /// Borrows the actual key-on cursor, if KEY ON has established one.
    #[must_use]
    pub const fn cursor(&self) -> Option<&Cursor> {
        self.cursor.as_ref()
    }

    /// Schedules an ADSR low write for `epoch + 1`, preserving live phase/level/fraction.
    pub fn write_adsr_low(&mut self, epoch: u64, value: u16) -> Result<(), VoiceError> {
        self.schedule(epoch, EventKind::AdsrLow(value))
    }

    /// Schedules an ADSR high write for `epoch + 1`, preserving live phase/level/fraction.
    pub fn write_adsr_high(&mut self, epoch: u64, value: u16) -> Result<(), VoiceError> {
        self.schedule(epoch, EventKind::AdsrHigh(value))
    }

    /// Establishes the start register for a later KEY ON without restarting the current voice.
    pub fn write_start(&mut self, epoch: u64, address: RamAddress) -> Result<(), VoiceError> {
        self.require_write_epoch(epoch)?;
        self.start = Some(address);
        Ok(())
    }

    /// Schedules a pitch write; the current voice uses the old pitch through `epoch`.
    pub fn write_pitch(&mut self, epoch: u64, value: u16) -> Result<(), VoiceError> {
        self.require_write_epoch(epoch)?;
        let event = self.next_event(epoch, EventKind::Pitch(value))?;
        self.pitch = Some(value);
        self.events.push_back(event);
        Ok(())
    }

    /// Schedules a repeat-address write with source-timed sticky `ignoreLoop` behavior.
    pub fn write_loop(&mut self, epoch: u64, address: RamAddress) -> Result<(), VoiceError> {
        self.schedule(epoch, EventKind::Loop(address))
    }

    /// Starts a new zero ENVX epoch and schedules its mixer key-on for `epoch + 1`.
    pub fn key_on(&mut self, epoch: u64) -> Result<(), VoiceError> {
        self.require_write_epoch(epoch)?;
        let start = self.start.ok_or(VoiceError::MissingStart)?;
        let pitch = self.pitch.ok_or(VoiceError::MissingPitch)?;
        let loop_address = self.loop_address_for_key_on();
        let applied = epoch.checked_add(1).ok_or(VoiceError::EpochOverflow)?;
        let service = applied.checked_add(1).ok_or(VoiceError::EpochOverflow)? | 1;
        let first_step = service
            .checked_add(KEY_ON_SILENT_SAMPLES)
            .ok_or(VoiceError::EpochOverflow)?;
        let repeat_lock = service
            .checked_add(KEY_ON_HEADER_FETCHES)
            .ok_or(VoiceError::EpochOverflow)?;
        let playback = Playback::Starting {
            service,
            first_step,
            repeat_lock,
            start,
        };
        let kind = EventKind::KeyOn {
            start,
            loop_address,
            pitch,
            playback,
        };
        self.events.push_back(Event {
            sample: applied,
            kind,
        });
        self.envelope.key_on();
        self.cursor = Some(Cursor::new(
            start,
            loop_address,
            self.initial_owed_samples,
            pitch,
        ));
        self.unkeyed_loop = None;
        self.playback = playback;
        Ok(())
    }

    /// Schedules key-off for `epoch + 1`; it does not instantly clear ENVX.
    pub fn key_off(&mut self, epoch: u64) -> Result<(), VoiceError> {
        self.schedule(epoch, EventKind::KeyOff)
    }

    /// Advances through `target`, reporting every successful header fetch in exact order.
    ///
    /// Use [`SingleVoice::step`] when the owner must deliver an IRQ callback before the next sample.
    pub fn advance_to<S, F>(
        &mut self,
        target: u64,
        source: &S,
        mut on_fetch: F,
    ) -> Result<(), VoiceError>
    where
        S: HeaderSource + ?Sized,
        F: FnMut(HeaderFetch),
    {
        if target < self.now {
            return Err(VoiceError::BackwardsEpoch {
                current: self.now,
                requested: target,
            });
        }
        while self.now < target {
            let next = self.now.checked_add(1).ok_or(VoiceError::EpochOverflow)?;
            self.step(next, source, &mut on_fetch)?;
        }
        Ok(())
    }

    /// Executes exactly the next sample and no others.
    pub fn step<S, F>(
        &mut self,
        sample: u64,
        source: &S,
        mut on_fetch: F,
    ) -> Result<StepOutcome, VoiceError>
    where
        S: HeaderSource + ?Sized,
        F: FnMut(HeaderFetch),
    {
        let expected = self.now.checked_add(1).ok_or(VoiceError::EpochOverflow)?;
        if sample != expected {
            return Err(if sample < self.now {
                VoiceError::BackwardsEpoch {
                    current: self.now,
                    requested: sample,
                }
            } else {
                VoiceError::NonContiguousStep {
                    expected,
                    requested: sample,
                }
            });
        }
        self.apply_due_events(sample);

        let playback = self.playback;
        if let Playback::Starting {
            service,
            first_step,
            start,
            ..
        } = playback
        {
            if sample < first_step {
                if sample >= service && sample - service < KEY_ON_HEADER_FETCHES {
                    let ordinal = (sample - service) as u8;
                    let flags = source
                        .flag_byte(start)
                        .ok_or(CursorError::MissingHeader { block: start })?;
                    if flags & 4 != 0
                        && let Some(cursor) = self.cursor.as_mut()
                        && !cursor.ignore_loop()
                    {
                        cursor.write_loop(start, false);
                    }
                    on_fetch(HeaderFetch {
                        sample,
                        kind: HeaderFetchKind::Startup { ordinal },
                        block: start,
                        flags,
                        repeat_before: None,
                    });
                }
                self.now = sample;
                return Ok(StepOutcome::Silent);
            }
            self.playback = Playback::Active;
        }

        if self.playback == Playback::Idle {
            self.now = sample;
            return Ok(StepOutcome::Silent);
        }

        if let Playback::SilentReach(reach) = self.playback {
            self.playback = Playback::SilentReach(reach.next());
            self.now = sample;
            return Ok(StepOutcome::Silent);
        }
        let was_ended = self.playback == Playback::Ended;
        let mut observe = |block, flags, repeat_before| {
            on_fetch(HeaderFetch {
                sample,
                kind: HeaderFetchKind::Decode,
                block,
                flags,
                repeat_before,
            });
        };
        let walk = self.walk(source, was_ended, &mut observe)?;
        if was_ended {
            if walk == WalkStatus::Active {
                self.cursor
                    .as_mut()
                    .ok_or(VoiceError::MissingStart)?
                    .accumulate_pitch_after_envelope()?;
            }
            self.now = sample;
            return Ok(StepOutcome::Silent);
        }
        if walk == WalkStatus::ReachedStop {
            self.playback = Playback::Ended;
            self.envelope.clear_level_at_adpcm_end();
            let silent_walk = self.walk(source, true, &mut observe)?;
            if silent_walk == WalkStatus::Active {
                self.cursor
                    .as_mut()
                    .ok_or(VoiceError::MissingStart)?
                    .accumulate_pitch_after_envelope()?;
            }
            self.now = sample;
            return Ok(StepOutcome::Ended);
        }
        let level = self.envelope.step()?;
        if self.envelope.phase() == super::sound_spu_envelope::Phase::Stopped {
            self.playback = Playback::Ended;
        }
        self.cursor
            .as_mut()
            .ok_or(VoiceError::MissingStart)?
            .accumulate_pitch_after_envelope()?;
        self.now = sample;
        Ok(StepOutcome::Envelope(level))
    }

    /// Conservative silent reach, without selecting a decode phase or unknown flags.
    pub(crate) const fn silent_reach(&self) -> Option<SilentReach> {
        match self.playback {
            Playback::SilentReach(reach) => Some(reach),
            _ => None,
        }
    }

    fn walk<S: HeaderSource + ?Sized>(
        &mut self,
        source: &S,
        silent: bool,
        observe: impl FnMut(RamAddress, u8, Option<RamAddress>),
    ) -> Result<WalkStatus, VoiceError> {
        let cursor = self.cursor.as_mut().ok_or(VoiceError::MissingStart)?;
        match cursor.advance_observed(source, silent, observe) {
            Err(CursorError::MissingHeader { block })
                if silent && cursor.ignore_loop() && cursor.loop_address() == Some(block) =>
            {
                // The stopped walk can only return to the CPU-locked repeat or advance
                // sequentially from it. Unknown flags cannot affect ENVX; the owner must
                // reject any reachable IRQ before committing the device sample.
                self.playback = Playback::SilentReach(SilentReach {
                    repeat: block.get(),
                    samples: 0,
                });
                Ok(WalkStatus::ReachedStop)
            }
            result => result.map_err(VoiceError::from),
        }
    }

    fn loop_address_for_key_on(&self) -> Option<RamAddress> {
        self.events
            .iter()
            .rev()
            .find_map(|event| match event.kind {
                EventKind::Loop(address) => Some(address),
                _ => None,
            })
            .or_else(|| self.cursor.as_ref().copied().and_then(Cursor::loop_address))
            .or(self.unkeyed_loop)
    }

    fn require_write_epoch(&self, epoch: u64) -> Result<(), VoiceError> {
        if epoch < self.now {
            return Err(VoiceError::BackwardsEpoch {
                current: self.now,
                requested: epoch,
            });
        }
        if epoch != self.now {
            return Err(VoiceError::EpochMismatch {
                current: self.now,
                supplied: epoch,
            });
        }
        Ok(())
    }

    fn next_event(&self, epoch: u64, kind: EventKind) -> Result<Event, VoiceError> {
        Ok(Event {
            sample: epoch.checked_add(1).ok_or(VoiceError::EpochOverflow)?,
            kind,
        })
    }

    fn schedule(&mut self, epoch: u64, kind: EventKind) -> Result<(), VoiceError> {
        self.require_write_epoch(epoch)?;
        let event = self.next_event(epoch, kind)?;
        self.events.push_back(event);
        Ok(())
    }

    fn apply_due_events(&mut self, sample: u64) {
        let mut keyed_on = false;
        while self
            .events
            .front()
            .is_some_and(|event| event.sample <= sample)
        {
            let Some(event) = self.events.pop_front() else {
                break;
            };
            match event.kind {
                EventKind::KeyOn {
                    start,
                    loop_address,
                    pitch,
                    playback,
                } => {
                    self.envelope.key_on();
                    self.cursor = Some(Cursor::new(
                        start,
                        loop_address,
                        self.initial_owed_samples,
                        pitch,
                    ));
                    self.playback = playback;
                    keyed_on = true;
                }
                EventKind::KeyOff => self.envelope.key_off(),
                EventKind::AdsrLow(value) => self.envelope.set_low(value),
                EventKind::AdsrHigh(value) => self.envelope.set_high(value),
                EventKind::Pitch(value) => {
                    if let Some(cursor) = self.cursor.as_mut() {
                        cursor.set_pitch(value);
                    }
                }
                EventKind::Loop(address) => {
                    if let Some(cursor) = self.cursor.as_mut() {
                        let ignore_loop = match self.playback {
                            Playback::Starting { repeat_lock, .. } => sample >= repeat_lock,
                            _ => true,
                        };
                        cursor.write_loop(address, ignore_loop);
                    } else {
                        self.unkeyed_loop = Some(address);
                    }
                }
            }
        }
        if keyed_on {
            // StartSound runs after all same-sample applyRegister calls and clears Stop.
            self.envelope.key_on();
        }
    }

    /// Returns the next block when one is established, for read-only owner diagnostics.
    #[must_use]
    pub fn next_block(&self) -> Option<RamAddress> {
        match self.cursor.as_ref().copied().map(Cursor::position) {
            Some(CursorPosition::Block(block)) => Some(block),
            _ => None,
        }
    }
}
