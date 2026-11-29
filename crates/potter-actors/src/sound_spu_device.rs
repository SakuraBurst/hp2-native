//! Bounded logical SPU storage, proven SDK-reset transitions, and explicit timed voices.
//!
//! Registers start unknown. The reset writes, uploaded ADPCM header, key-on/off and original
//! busy loops establish the values read by `6696C`. Busy loops contribute only a lower time bound
//! before timing is enabled. There is no CPU, audio mixer, kernel interrupt delivery, or hidden clock.
use crate::sound_sdk_control::Device;
use crate::sound_sdk_pio::BusyDevice;
use crate::sound_spu_cursor::{HeaderSource, InitialOwedSamples, RamAddress};
use crate::sound_spu_voice::{HeaderFetchKind, SingleVoice, VoiceError};

const RAM_BYTES: usize = 0x80000;
const HALFWORDS: usize = 0x130;
const LOOP_BOUND: u32 = 5 * 768;
const FIRST_STEP_BOUND: u32 = 7 * 768;
const RELEASE_BOUND: u32 = 2 * 768;
const BUSY_MINIMUM: u32 = 972 * 2;

/// A missing or unsupported logical device dependency, never a successful zero read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Invalid bounded register or RAM access.
    Access {
        /// Original instruction or caller.
        pc: u32,
        /// Rejected byte offset/address.
        address: u32,
    },
    /// No operation established the requested register bits or RAM bytes.
    Missing {
        /// Original consuming instruction.
        pc: u32,
        /// Requested address relative to the SPU register base, or SPU RAM for a RAM read.
        address: u32,
    },
    /// A time-dependent value has no phase-independent proof at this point.
    Unsettled {
        /// Original consuming instruction.
        pc: u32,
        /// SPU register offset.
        offset: u32,
    },
    /// A volume sweep or another device variant is outside the established subset.
    Unsupported {
        /// Original consuming instruction.
        pc: u32,
        /// SPU register offset.
        offset: u32,
    },
    /// The source selected a diagnostic; no external diagnostic service is installed here.
    Diagnostic {
        /// Original call instruction.
        pc: u32,
        /// Original format pointer.
        format: u32,
        /// Original argument pointer.
        argument: u32,
    },
    /// A sample was requested before the reset proof established native epoch zero.
    TimingNotEnabled,
    /// Native epoch zero was already established and cannot be rebased.
    TimingAlreadyEnabled {
        /// Current committed native epoch.
        epoch: u64,
    },
    /// The next exact native sample cannot be represented.
    EpochOverflow {
        /// Last committed native epoch.
        epoch: u64,
    },
    /// A previous sample failed after an earlier voice had already advanced.
    Terminal {
        /// Last sample completed by all 24 voices.
        epoch: u64,
        /// Rejected partially executed sample.
        sample: u64,
    },
    /// One actual timed voice failed at a specific register write or sample.
    TimedVoice {
        /// Original register-write instruction, or zero for a sample step.
        pc: u32,
        /// Native sample being written or executed.
        epoch: u64,
        /// Zero-based SPU voice index.
        voice: u8,
        /// Exact voice-component failure.
        error: VoiceError,
    },
}

/// Result of one sample completed by every voice in index order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SampleReport {
    /// New committed native epoch.
    pub epoch: u64,
    /// Whether this sample changed the established IRQ latch from clear to set.
    pub newly_latched_irq: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Phase {
    Unknown,
    Keyed { minimum: u32 },
    Releasing { minimum: u32 },
    Zero,
}
#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
struct Voice {
    phase: Phase,
    start: Option<u32>,
    loop_address: Option<u16>,
    loop_locked: bool,
    zero_adsr: bool,
    proof_header: Option<[u8; 2]>,
    silent_reach: Option<SilentReach>,
}
impl Voice {
    const UNKNOWN: Self = Self {
        phase: Phase::Unknown,
        start: None,
        loop_address: None,
        loop_locked: false,
        zero_adsr: false,
        proof_header: None,
        silent_reach: None,
    };
}

/// Conservative decode-address set after one CPU repeat change on a settled silent voice.
/// No phase or RAM flag is chosen. A clamped pitch owes at most four samples per output, fewer
/// than one 28-sample ADPCM block. After `n` outputs at most `ceil(4*n/28)` new blocks can
/// have been decoded, even if the old buffer was empty at the repeat write.
/// IgnoreLoop is locked by the CPU write; every possible end flag returns to `repeat`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, hp2_checkpoint::Snapshot)]
pub(crate) struct SilentReach {
    pub(crate) repeat: u32,
    pub(crate) samples: u32,
}

impl SilentReach {
    pub(crate) fn next(self) -> Self {
        Self {
            repeat: self.repeat,
            samples: self.samples.saturating_add(4).min(0x8000 * 28),
        }
    }

    fn irq_possible(self, start: u32, irq: u32) -> bool {
        if legacy_irq_possible(start, self.repeat, irq) {
            return true;
        }
        // Ordinary decode interval is (block, block+16], including the top RAM endpoint.
        // It never includes address zero, even when the sequential block cursor wraps there.
        irq.checked_sub(1).is_some_and(|last| {
            let block = last & !15;
            let distance = block.wrapping_sub(self.repeat) & 0x7FFFF;
            distance / 16 < self.samples.div_ceil(28)
        })
    }
}

#[derive(Debug, hp2_checkpoint::Snapshot)]
enum VoiceOwner {
    ResetProof(Voice),
    Timed(SingleVoice),
}

/// Move-only actual SPU register/RAM owner for the reached logical subset.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct LogicalSpu {
    registers: [Option<u16>; HALFWORDS],
    ram: Vec<Option<u8>>,
    voices: [VoiceOwner; 24],
    transfer_address: Option<u32>,
    irq: Option<bool>,
    epoch: Option<u64>,
    initial_owed_samples: Option<InitialOwedSamples>,
    terminal_sample: Option<u64>,
}
impl Default for LogicalSpu {
    fn default() -> Self {
        Self::unknown()
    }
}
impl LogicalSpu {
    /// Creates unknown device storage. This does not seed a post-reset snapshot.
    pub fn unknown() -> Self {
        Self {
            registers: [None; HALFWORDS],
            ram: vec![None; RAM_BYTES],
            voices: std::array::from_fn(|_| VoiceOwner::ResetProof(Voice::UNKNOWN)),
            transfer_address: None,
            irq: None,
            epoch: None,
            initial_owed_samples: None,
            terminal_sample: None,
        }
    }
    /// Reads actual written RAM bytes. No implicit zero filling is performed.
    pub fn ram_bytes(&self, address: u32, bytes: usize) -> Result<Vec<u8>, Error> {
        let start = usize::try_from(address).map_err(|_| Error::Access { pc: 0, address })?;
        let end = start
            .checked_add(bytes)
            .ok_or(Error::Access { pc: 0, address })?;
        self.ram
            .get(start..end)
            .ok_or(Error::Access { pc: 0, address })?
            .iter()
            .copied()
            .collect::<Option<Vec<_>>>()
            .ok_or(Error::Missing { pc: 0, address })
    }
    /// Copies an actual completed transfer into bounded SPU RAM. A caller handles physical wrapping.
    pub fn store_ram(&mut self, pc: u32, address: u32, bytes: &[u8]) -> Result<(), Error> {
        let start = usize::try_from(address).map_err(|_| Error::Access { pc, address })?;
        let end = start
            .checked_add(bytes.len())
            .ok_or(Error::Access { pc, address })?;
        let target = self
            .ram
            .get_mut(start..end)
            .ok_or(Error::Access { pc, address })?;
        for (target, byte) in target.iter_mut().zip(bytes) {
            *target = Some(*byte);
        }
        // Reset-proof voices depend on the two header bytes, not the PCM payload. They have no
        // exact phase with which to infer a changed header latch. Timed voices
        // instead observe these actual bytes on their next fetch; completed decodes are not rewritten.
        for owner in &mut self.voices {
            let VoiceOwner::ResetProof(voice) = owner else {
                continue;
            };
            if let Some(base) = voice.start
                && usize::try_from(base)
                    .is_ok_and(|base| base < end && base.saturating_add(2) > start)
            {
                if matches!(voice.phase, Phase::Keyed { .. }) {
                    voice.phase = Phase::Unknown;
                }
                voice.loop_address = None;
                voice.proof_header = None;
            }
        }
        Ok(())
    }
    pub(crate) const fn transfer_address(&self) -> Option<u32> {
        self.transfer_address
    }
    pub(crate) fn dma_write(&mut self, bytes: &[u8]) -> Result<u32, Error> {
        let destination = self.transfer_address.ok_or(Error::Missing {
            pc: 0,
            address: 0x1A6,
        })?;
        let length = u32::try_from(bytes.len()).map_err(|_| Error::Access {
            pc: 0,
            address: destination,
        })?;
        if length % 2 != 0 || bytes.len() > RAM_BYTES {
            return Err(Error::Access {
                pc: 0,
                address: length,
            });
        }
        let first_length = bytes.len().min(RAM_BYTES.saturating_sub(
            usize::try_from(destination).map_err(|_| Error::Access {
                pc: 0,
                address: destination,
            })?,
        ));
        let first = bytes.get(..first_length).ok_or(Error::Access {
            pc: 0,
            address: destination,
        })?;
        let second = bytes.get(first_length..).ok_or(Error::Access {
            pc: 0,
            address: destination,
        })?;
        self.store_ram(0, destination, first)?;
        if !second.is_empty() {
            self.store_ram(0, 0, second)?;
        }
        let next = destination.wrapping_add(length) & 0x7FFFF;
        self.transfer_address = Some(next);
        Ok(next)
    }
    fn raw(&self, pc: u32, offset: u32) -> Result<u16, Error> {
        self.registers
            .get(index(pc, offset)?)
            .copied()
            .flatten()
            .ok_or(Error::Missing {
                pc,
                address: offset,
            })
    }
    /// Returns the last sample completed by all voices, or `None` before the settled reset origin.
    #[must_use]
    pub const fn current_epoch(&self) -> Option<u64> {
        self.epoch
    }

    /// Returns the established SPUSTAT IRQ latch without advancing time.
    #[must_use]
    pub const fn irq_flag(&self) -> Option<bool> {
        self.irq
    }

    /// Establishes native epoch zero from all 24 settled self-loop proofs.
    ///
    /// Zero ENVX alone is insufficient: every legacy voice must retain its actual old start and
    /// repeat, both established header bytes, and an end plus loop-start at that same block. Both
    /// flag bytes `5` and `7` mute at the end under the decoder's exact-`3` repeat gate and keep
    /// silent readout within that same block. An enabled
    /// IRQ must be outside both possible decoded intervals. No exact cursor phase is invented.
    pub fn begin_timing(&mut self, initial_owed_samples: InitialOwedSamples) -> Result<(), Error> {
        if let Some(epoch) = self.epoch {
            return Err(Error::TimingAlreadyEnabled { epoch });
        }
        let control = self.raw(0, 0x1AA)?;
        let irq_address = if control & 0x40 != 0 {
            Some(u32::from(self.raw(0, 0x1A4)?) << 3)
        } else {
            None
        };
        self.irq.ok_or(Error::Unsettled {
            pc: 0,
            offset: 0x1AE,
        })?;
        let mut headers = [None; 24];
        for (index, owner) in self.voices.iter().enumerate() {
            let VoiceOwner::ResetProof(voice) = owner else {
                return Err(Error::Unsettled {
                    pc: 0,
                    offset: voice_offset(index, 6),
                });
            };
            let start = voice.start.ok_or(Error::Unsettled {
                pc: 0,
                offset: voice_offset(index, 6),
            })?;
            let repeat = voice.loop_address.ok_or(Error::Unsettled {
                pc: 0,
                offset: voice_offset(index, 14),
            })?;
            if voice.phase != Phase::Zero || (u32::from(repeat) << 3) != start {
                return Err(Error::Unsettled {
                    pc: 0,
                    offset: voice_offset(index, 14),
                });
            }
            let header = ram_header(&self.ram, start).ok_or(Error::Missing {
                pc: 0,
                address: start,
            })?;
            if header[1] & 5 != 5 {
                return Err(Error::Unsettled {
                    pc: 0,
                    offset: voice_offset(index, 14),
                });
            }
            if irq_address.is_some_and(|irq| legacy_irq_possible(start, start, irq)) {
                return Err(Error::Unsettled {
                    pc: 0,
                    offset: voice_offset(index, 14),
                });
            }
            let slot = headers.get_mut(index).ok_or(Error::Access {
                pc: 0,
                address: start,
            })?;
            *slot = Some(header);
        }
        for (index, header) in headers.into_iter().enumerate() {
            let owner = self.voices.get_mut(index).ok_or(Error::Access {
                pc: 0,
                address: voice_offset(index, 6),
            })?;
            let VoiceOwner::ResetProof(voice) = owner else {
                return Err(Error::Unsettled {
                    pc: 0,
                    offset: voice_offset(index, 6),
                });
            };
            voice.proof_header = header;
        }
        self.initial_owed_samples = Some(initial_owed_samples);
        self.epoch = Some(0);
        Ok(())
    }

    /// Returns the conservative repeat/sample reach of a timed silent voice, if active.
    #[must_use]
    pub fn timed_silent_reach(&self, index: usize) -> Option<(u32, u32)> {
        match self.voices.get(index)? {
            VoiceOwner::Timed(voice) => voice.silent_reach().map(|r| (r.repeat, r.samples)),
            _ => None,
        }
    }

    /// Executes voices 0 through 23 for exactly the next sample.
    ///
    /// Only successful decode fetches can latch IRQ. Earlier voice mutations and an IRQ latch remain
    /// committed if a later voice fails; the device then rejects further samples at the old epoch.
    pub fn step_sample(&mut self) -> Result<SampleReport, Error> {
        let epoch = self.epoch.ok_or(Error::TimingNotEnabled)?;
        if let Some(sample) = self.terminal_sample {
            return Err(Error::Terminal { epoch, sample });
        }
        let sample = epoch.checked_add(1).ok_or(Error::EpochOverflow { epoch })?;
        let control = self.raw(0, 0x1AA)?;
        let irq_address = if control & 0x40 != 0 {
            Some(u32::from(self.raw(0, 0x1A4)?) << 3)
        } else {
            None
        };
        let mut irq = self.irq.ok_or(Error::Unsettled {
            pc: 0,
            offset: 0x1AE,
        })?;
        let mut newly_latched_irq = false;
        let source = RamHeaderSource(&self.ram);
        for index in 0..24 {
            let owner = self.voices.get_mut(index).ok_or(Error::Access {
                pc: 0,
                address: voice_offset(index, 6),
            })?;
            match owner {
                VoiceOwner::ResetProof(voice) => {
                    let next_reach = voice.silent_reach.map(SilentReach::next);
                    let valid = if let Some(reach) = next_reach {
                        reset_header_valid(voice, &self.ram)
                            && voice.loop_locked
                            && voice.loop_address.map(|r| u32::from(r) << 3) == Some(reach.repeat)
                    } else {
                        reset_proof_valid(voice, &self.ram)
                    };
                    let possible = match (irq_address, voice.start, voice.loop_address) {
                        (Some(irq), Some(start), Some(repeat)) => next_reach.map_or_else(
                            || legacy_irq_possible(start, u32::from(repeat) << 3, irq),
                            |reach| reach.irq_possible(start, irq),
                        ),
                        _ => false,
                    };
                    if !valid || possible {
                        self.irq = Some(irq);
                        self.terminal_sample = Some(sample);
                        return Err(Error::Unsettled {
                            pc: 0,
                            offset: voice_offset(index, 14),
                        });
                    }
                    voice.silent_reach = next_reach;
                }
                VoiceOwner::Timed(voice) => {
                    let result = voice.step(sample, &source, |fetch| {
                        if fetch.kind == HeaderFetchKind::Decode
                            && irq_address.is_some_and(|irq| fetch_irq_matches(fetch, irq))
                            && !irq
                        {
                            irq = true;
                            newly_latched_irq = true;
                        }
                    });
                    if voice.silent_reach().is_some_and(|reach| {
                        irq_address.is_some_and(|irq| reach.irq_possible(reach.repeat, irq))
                    }) {
                        self.irq = Some(irq);
                        self.terminal_sample = Some(sample);
                        return Err(Error::Unsettled {
                            pc: 0,
                            offset: voice_offset(index, 14),
                        });
                    }
                    if let Err(error) = result {
                        self.irq = Some(irq);
                        self.terminal_sample = Some(sample);
                        return Err(Error::TimedVoice {
                            pc: 0,
                            epoch: sample,
                            voice: index as u8,
                            error,
                        });
                    }
                }
            }
        }
        self.irq = Some(irq);
        self.epoch = Some(sample);
        Ok(SampleReport {
            epoch: sample,
            newly_latched_irq,
        })
    }

    fn key_on(&mut self, pc: u32, mask: u32) -> Result<(), Error> {
        for index in 0..24 {
            let bit = u32::try_from(index).map_or(0, |index| 1u32.wrapping_shl(index));
            if mask & bit == 0 {
                continue;
            }
            if let Some(epoch) = self.epoch {
                if matches!(self.voices.get(index), Some(VoiceOwner::Timed(_))) {
                    let voice = self.voices.get_mut(index).ok_or(Error::Access {
                        pc,
                        address: voice_offset(index, 6),
                    })?;
                    let VoiceOwner::Timed(voice) = voice else {
                        continue;
                    };
                    voice.key_on(epoch).map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                    continue;
                }
                let base = index.saturating_mul(8);
                let raw = |offset: usize| {
                    self.registers
                        .get(base.saturating_add(offset))
                        .copied()
                        .flatten()
                };
                let start = raw(3).ok_or(Error::TimedVoice {
                    pc,
                    epoch,
                    voice: index as u8,
                    error: VoiceError::MissingStart,
                })?;
                let pitch = raw(2).ok_or(Error::TimedVoice {
                    pc,
                    epoch,
                    voice: index as u8,
                    error: VoiceError::MissingPitch,
                })?;
                let low = raw(4).ok_or(Error::TimedVoice {
                    pc,
                    epoch,
                    voice: index as u8,
                    error: VoiceError::MissingAdsr(crate::sound_spu_envelope::AdsrRegister::Low),
                })?;
                let high = raw(5).ok_or(Error::TimedVoice {
                    pc,
                    epoch,
                    voice: index as u8,
                    error: VoiceError::MissingAdsr(crate::sound_spu_envelope::AdsrRegister::High),
                })?;
                let loop_address = match self.voices.get(index) {
                    Some(VoiceOwner::ResetProof(voice)) => voice.loop_address,
                    _ => None,
                };
                let initial = self.initial_owed_samples.ok_or(Error::TimingNotEnabled)?;
                let mut timed = SingleVoice::new(epoch, initial);
                timed
                    .write_start(epoch, register_address(pc, start)?)
                    .map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                timed
                    .write_pitch(epoch, pitch)
                    .map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                timed
                    .write_adsr_low(epoch, low)
                    .map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                timed
                    .write_adsr_high(epoch, high)
                    .map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                if let Some(loop_address) = loop_address {
                    timed
                        .write_loop(epoch, register_address(pc, loop_address)?)
                        .map_err(|error| Error::TimedVoice {
                            pc,
                            epoch,
                            voice: index as u8,
                            error,
                        })?;
                }
                timed.key_on(epoch).map_err(|error| Error::TimedVoice {
                    pc,
                    epoch,
                    voice: index as u8,
                    error,
                })?;
                let owner = self.voices.get_mut(index).ok_or(Error::Access {
                    pc,
                    address: voice_offset(index, 6),
                })?;
                *owner = VoiceOwner::Timed(timed);
            } else {
                let base = index.saturating_mul(8);
                let raw = |offset: usize| {
                    self.registers
                        .get(base.saturating_add(offset))
                        .copied()
                        .flatten()
                };
                let owner = self.voices.get_mut(index).ok_or(Error::Access {
                    pc,
                    address: voice_offset(index, 6),
                })?;
                let VoiceOwner::ResetProof(voice) = owner else {
                    continue;
                };
                voice.start = raw(3).map(|value| (u32::from(value) << 3) & !0xF);
                voice.zero_adsr = raw(4) == Some(0) && raw(5) == Some(0);
                voice.phase = Phase::Keyed { minimum: 0 };
                // The old loop cannot stand in for the new header's not-yet-executed latch.
                voice.loop_address = None;
                voice.loop_locked = false;
                voice.proof_header = None;
            }
        }
        Ok(())
    }

    fn key_off(&mut self, pc: u32, mask: u32) -> Result<(), Error> {
        for index in 0..24 {
            let bit = u32::try_from(index).map_or(0, |index| 1u32.wrapping_shl(index));
            if mask & bit == 0 {
                continue;
            }
            let owner = self.voices.get_mut(index).ok_or(Error::Access {
                pc,
                address: voice_offset(index, 12),
            })?;
            match owner {
                VoiceOwner::ResetProof(voice) => {
                    voice.phase = match voice.phase {
                        Phase::Keyed { minimum }
                            if minimum >= FIRST_STEP_BOUND && voice.zero_adsr =>
                        {
                            Phase::Releasing { minimum: 0 }
                        }
                        Phase::Zero => Phase::Zero,
                        Phase::Releasing { minimum } => Phase::Releasing { minimum },
                        _ => Phase::Unknown,
                    };
                }
                VoiceOwner::Timed(voice) => {
                    let epoch = self.epoch.ok_or(Error::TimingNotEnabled)?;
                    voice.key_off(epoch).map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: index as u8,
                        error,
                    })?;
                }
            }
        }
        Ok(())
    }
    fn status(&self, pc: u32, mask: u16) -> Result<u16, Error> {
        // The pinned oracle initializes non-mode/non-IRQ/non-capture status bits to zero and
        // has no writer for them in live operation. CBIndex requires the real sample phase.
        if mask & 0xF800 != 0 {
            return Err(Error::Unsettled { pc, offset: 0x1AE });
        }
        let control = if mask & 0x3F == 0 {
            0
        } else {
            self.raw(pc, 0x1AA)?
        };
        let irq = if mask & 0x40 == 0 {
            false
        } else {
            self.irq.ok_or(Error::Unsettled { pc, offset: 0x1AE })?
        };
        Ok(((control & 0x3F) | if irq { 0x40 } else { 0 }) & mask)
    }
}
impl Device for LogicalSpu {
    type Error = Error;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Error> {
        index(pc, offset)?;
        if offset == 0x1AE {
            return self.status(pc, u16::MAX);
        }
        if offset < 0x180 {
            let owner = self
                .voices
                .get(usize::try_from(offset / 16).map_err(|_| Error::Access {
                    pc,
                    address: offset,
                })?)
                .ok_or(Error::Access {
                    pc,
                    address: offset,
                })?;
            match (owner, offset & 15) {
                (VoiceOwner::ResetProof(voice), 12) => {
                    return if voice.phase == Phase::Zero {
                        Ok(0)
                    } else {
                        Err(Error::Unsettled { pc, offset })
                    };
                }
                (VoiceOwner::ResetProof(voice), 14) => {
                    return voice.loop_address.ok_or(Error::Unsettled { pc, offset });
                }
                (VoiceOwner::Timed(voice), 12) => return Ok(voice.read_envx()),
                (VoiceOwner::Timed(voice), 14) => {
                    let repeat = voice
                        .cursor()
                        .and_then(|cursor| cursor.loop_address())
                        .ok_or(Error::Unsettled { pc, offset })?;
                    return Ok((repeat.get() >> 3) as u16);
                }
                _ => {}
            }
        }
        if (0x200..0x260).contains(&offset) {
            let raw_offset = ((offset - 0x200) / 4).wrapping_mul(16) | (offset & 2);
            let raw = self.raw(pc, raw_offset)?;
            return if raw & 0x8000 == 0 {
                Ok(raw.wrapping_shl(1))
            } else {
                Err(Error::Unsupported { pc, offset })
            };
        }
        if offset == 0x1A6 {
            return self
                .transfer_address
                .map(|value| (value >> 3) as u16)
                .ok_or(Error::Missing {
                    pc,
                    address: offset,
                });
        }
        if matches!(offset, 0x19C | 0x19E | 0x1A8) {
            return Err(Error::Unsupported { pc, offset });
        }
        self.raw(pc, offset)
    }
    fn read_half_masked(&mut self, pc: u32, offset: u32, mask: u16) -> Result<u16, Error> {
        if offset == 0x1AE {
            self.status(pc, mask)
        } else {
            self.read_half(pc, offset).map(|value| value & mask)
        }
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Error> {
        let index = index(pc, offset)?;
        if offset == 0x1AE {
            return Ok(());
        } // Read-only in the source device.
        if offset == 0x1A8 {
            let address = self
                .transfer_address
                .ok_or(Error::Missing { pc, address: 0x1A6 })?;
            self.store_ram(pc, address, &value.to_le_bytes())?;
            self.transfer_address = Some(address.wrapping_add(2) & 0x7FFFF);
            return Ok(());
        }
        *self.registers.get_mut(index).ok_or(Error::Access {
            pc,
            address: offset,
        })? = Some(value);
        match offset {
            0x188 => self.key_on(pc, u32::from(value))?,
            0x18A => self.key_on(pc, u32::from(value & 0xFF) << 16)?,
            0x18C => self.key_off(pc, u32::from(value))?,
            0x18E => self.key_off(pc, u32::from(value & 0xFF) << 16)?,
            0x1A6 => self.transfer_address = Some(u32::from(value) << 3),
            0x1AA if value & 0x40 == 0 => self.irq = Some(false),
            _ => {}
        }
        if offset < 0x180 {
            let voice_index = usize::try_from(offset / 16).map_err(|_| Error::Access {
                pc,
                address: offset,
            })?;
            let owner = self.voices.get_mut(voice_index).ok_or(Error::Access {
                pc,
                address: offset,
            })?;
            match owner {
                VoiceOwner::ResetProof(voice) => {
                    if self.epoch.is_none() {
                        match offset & 15 {
                            4 | 6 | 8 | 10 => {
                                if !matches!(voice.phase, Phase::Unknown) {
                                    voice.phase = Phase::Unknown;
                                }
                            }
                            14 => {
                                if matches!(voice.phase,Phase::Keyed{minimum} if minimum<LOOP_BOUND)
                                {
                                    // The lower bound does not tell whether the third fetch passed.
                                    voice.phase = Phase::Unknown;
                                    voice.loop_address = None;
                                } else {
                                    voice.loop_address = Some(value & !1);
                                    voice.loop_locked = true;
                                }
                            }
                            _ => {}
                        }
                    } else if offset & 15 == 14 {
                        let repeat = value & !1;
                        if voice.loop_address != Some(repeat) {
                            if voice.silent_reach.is_none() && reset_proof_valid(voice, &self.ram) {
                                voice.silent_reach = Some(SilentReach {
                                    repeat: u32::from(repeat) << 3,
                                    samples: 0,
                                });
                            } else {
                                // A second distinct repeat would require preserving a union of
                                // older reachable ranges. Do not discard them or resurrect a proof.
                                voice.proof_header = None;
                                voice.silent_reach = None;
                            }
                        }
                        // Start/ADSR/pitch writes leave zero ENVX and the old latched start intact.
                        voice.loop_address = Some(value & !1);
                        voice.loop_locked = true;
                    }
                }
                VoiceOwner::Timed(voice) => {
                    let epoch = self.epoch.ok_or(Error::TimingNotEnabled)?;
                    if offset & 15 == 14
                        && voice
                            .silent_reach()
                            .is_some_and(|reach| reach.repeat != (u32::from(value & !1) << 3))
                    {
                        return Err(Error::Unsettled { pc, offset });
                    }
                    let result = match offset & 15 {
                        4 => voice.write_pitch(epoch, value),
                        6 => voice.write_start(epoch, register_address(pc, value)?),
                        8 => voice.write_adsr_low(epoch, value),
                        10 => voice.write_adsr_high(epoch, value),
                        14 => voice.write_loop(epoch, register_address(pc, value)?),
                        _ => Ok(()),
                    };
                    result.map_err(|error| Error::TimedVoice {
                        pc,
                        epoch,
                        voice: voice_index as u8,
                        error,
                    })?;
                }
            }
        }
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Error> {
        Err(Error::Diagnostic {
            pc,
            format,
            argument,
        })
    }
}
impl BusyDevice for LogicalSpu {
    fn busy_6eac4(&mut self, _pc: u32) -> Result<(), Error> {
        if self.epoch.is_some() {
            return Ok(());
        }
        for owner in &mut self.voices {
            let VoiceOwner::ResetProof(voice) = owner else {
                continue;
            };
            match voice.phase {
                Phase::Keyed { minimum } => {
                    let minimum = minimum.saturating_add(BUSY_MINIMUM);
                    voice.phase = Phase::Keyed { minimum };
                    if minimum >= LOOP_BOUND
                        && !voice.loop_locked
                        && let Some(start) = voice.start
                        && let Ok(flag) = usize::try_from(start.wrapping_add(1))
                        && let Some(Some(flag)) = self.ram.get(flag)
                        // A non-repeating end in this same first block keeps a later block
                        // from changing the loop after the lower-bound interval has elapsed.
                        && flag & 5 == 5
                    {
                        voice.loop_address = Some((start >> 3) as u16);
                    }
                }
                Phase::Releasing { minimum } => {
                    let minimum = minimum.saturating_add(BUSY_MINIMUM);
                    voice.phase = if minimum >= RELEASE_BOUND {
                        Phase::Zero
                    } else {
                        Phase::Releasing { minimum }
                    };
                }
                _ => {}
            }
        }
        if self.raw(0, 0x1AA).is_ok_and(|control| control & 0x40 != 0) {
            self.irq = None;
        }
        Ok(())
    }
}

struct RamHeaderSource<'a>(&'a [Option<u8>]);

impl HeaderSource for RamHeaderSource<'_> {
    fn flag_byte(&self, block: RamAddress) -> Option<u8> {
        ram_header(self.0, block.get()).map(|header| header[1])
    }
}

fn ram_header(ram: &[Option<u8>], start: u32) -> Option<[u8; 2]> {
    let start = usize::try_from(start).ok()?;
    let first = ram.get(start).copied().flatten()?;
    let second = ram.get(start.checked_add(1)?).copied().flatten()?;
    Some([first, second])
}

fn reset_proof_valid(voice: &Voice, ram: &[Option<u8>]) -> bool {
    reset_header_valid(voice, ram)
        && voice.start == voice.loop_address.map(|repeat| u32::from(repeat) << 3)
}

fn reset_header_valid(voice: &Voice, ram: &[Option<u8>]) -> bool {
    if voice.phase != Phase::Zero {
        return false;
    }
    let Some(start) = voice.start else {
        return false;
    };
    let Some(expected) = voice.proof_header else {
        return false;
    };
    ram_header(ram, start) == Some(expected)
}

fn legacy_irq_possible(start: u32, repeat: u32, irq: u32) -> bool {
    let ordinary = irq > start && irq <= start.saturating_add(16);
    let special = irq <= repeat && irq.saturating_add(16) > repeat;
    ordinary || special
}

fn fetch_irq_matches(fetch: crate::sound_spu_voice::HeaderFetch, irq: u32) -> bool {
    let block = fetch.block.get();
    let ordinary = irq > block && irq <= block.saturating_add(16);
    let special = fetch.flags & 1 != 0
        && fetch.repeat_before.is_some_and(|repeat| {
            let repeat = repeat.get();
            irq <= repeat && irq.saturating_add(16) > repeat
        });
    ordinary || special
}

fn register_address(pc: u32, value: u16) -> Result<RamAddress, Error> {
    let address = (u32::from(value) << 3) & !0xF;
    RamAddress::new(address).map_err(|_| Error::Access { pc, address })
}

fn voice_offset(index: usize, offset: u32) -> u32 {
    (index as u32).saturating_mul(16).saturating_add(offset)
}

fn index(pc: u32, offset: u32) -> Result<usize, Error> {
    if !offset.is_multiple_of(2) {
        return Err(Error::Access {
            pc,
            address: offset,
        });
    }
    let index = usize::try_from(offset / 2).map_err(|_| Error::Access {
        pc,
        address: offset,
    })?;
    if index >= HALFWORDS {
        return Err(Error::Access {
            pc,
            address: offset,
        });
    }
    Ok(index)
}

// Audible synthesis is deliberately independent of guest-visible register read side effects.
impl hp2_psx_spu::Bus for LogicalSpu {
    fn reg(&self, offset: u32) -> u16 {
        if offset & 1 != 0 {
            return 0;
        }
        self.registers
            .get((offset / 2) as usize)
            .copied()
            .flatten()
            .unwrap_or(0)
    }
    fn ram(&self, address: u32) -> u8 {
        self.ram
            .get((address & 0x7ffff) as usize)
            .copied()
            .flatten()
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod silent_reach_review {
    #![allow(clippy::unwrap_used, clippy::panic, clippy::arithmetic_side_effects)]
    use super::*;
    use crate::sound_spu_cursor::Cursor;

    struct Flags(u8);
    impl HeaderSource for Flags {
        fn flag_byte(&self, block: RamAddress) -> Option<u8> {
            Some(if block.get() == 0x1000 { 7 } else { self.0 })
        }
    }

    #[test]
    fn silent_superset_contains_concrete_fetches_across_old_buffer_phases() {
        let start = RamAddress::new(0x1000).unwrap();
        let repeat = RamAddress::new(0x7FFF0).unwrap();
        let mut fetches = 0;
        for seed in [InitialOwedSamples::One, InitialOwedSamples::Three] {
            for pitch in [0, 1, 0x800, 0x1000, 0x3FFF, 0xFFFF] {
                for phase_steps in 0..56 {
                    for flags in [0, 1, 3, 4, 5, 7, 255] {
                        let source = Flags(flags);
                        let mut cursor = Cursor::new(start, Some(start), seed, pitch);
                        for _ in 0..phase_steps {
                            cursor
                                .advance_observed(&source, true, |_, _, _| {})
                                .unwrap();
                            cursor.accumulate_pitch_after_envelope().unwrap();
                        }
                        cursor.write_loop(repeat, true);
                        let mut reach = SilentReach {
                            repeat: repeat.get(),
                            samples: 0,
                        };
                        for _ in 0..128 {
                            reach = reach.next();
                            cursor
                                .advance_observed(&source, true, |block, _, _| {
                                    fetches += 1;
                                    let distance = block.get().wrapping_sub(repeat.get()) & 0x7FFFF;
                                    assert!(
                                        block == start
                                            || distance / 16 < reach.samples.div_ceil(28)
                                    );
                                })
                                .unwrap();
                            cursor.accumulate_pitch_after_envelope().unwrap();
                        }
                    }
                }
            }
        }
        assert!(fetches > 10000);
    }

    #[test]
    fn silent_range_predicate_matches_independent_interval_enumeration() {
        for repeat in [0, 0x10, 0xD010, 0x7FFE0, 0x7FFF0] {
            for samples in [4u32, 28, 32, 56, 60, 140] {
                let reach = SilentReach { repeat, samples };
                for irq_register in 0..=u16::MAX {
                    let irq = u32::from(irq_register) * 8;
                    let expected = (irq > 0x1000 && irq <= 0x1010)
                        || (irq <= repeat && irq + 16 > repeat)
                        || (0..samples.div_ceil(28)).any(|block| {
                            let start = (repeat + block * 16) % 0x80000;
                            irq > start && irq <= start + 16
                        });
                    assert_eq!(reach.irq_possible(0x1000, irq), expected);
                }
            }
        }
    }
}
