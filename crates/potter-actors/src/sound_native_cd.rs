//! Functional native CD command/FIFO owner for the reached sound loader commands.
//!
//! Progress executes actual commands and checked sector reads. It does not model CPU cycles,
//! seek jitter or elapsed disc latency. SDK readiness must come from this owner's response/data
//! FIFOs; no external ready/result stream or RAM snapshot initializes them.
use crate::sound_sdk_cd::Device;
mod dma;
pub use dma::{
    Completed, DmaCompletion, DmaDestination, DmaError, DmaEvent, DmaFault, DmaProgress,
};

/// Required checked single-track Mode 2 Form 1 sector source (for example potter-disc's reader).
pub trait SectorSource {
    /// Whether reopening this checked medium loses no source state. Stateful component oracles
    /// deliberately default to false and cannot enter a production checkpoint.
    fn checkpoint_compatible(&self) -> bool {
        false
    }
    /// Actual source I/O or sector-validation failure.
    type Error;
    /// Number of raw sectors in the checked medium, excluding the 150-sector lead-in offset.
    fn sector_count(&self) -> u32;
    /// Reads and validates one complete original raw sector, including header/subheaders/EDC.
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error>;
    /// Reads checked Mode2 including XA Form2 when this medium supports it.
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.read_raw_form1_sector(lba)
    }
}
impl<T: SectorSource + ?Sized> SectorSource for Box<T> {
    fn checkpoint_compatible(&self) -> bool {
        (**self).checkpoint_compatible()
    }
    type Error = T::Error;
    fn sector_count(&self) -> u32 {
        (**self).sector_count()
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        (**self).read_raw_form1_sector(lba)
    }
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        (**self).read_raw_mode2_sector(lba)
    }
}

/// Reopened checked medium supplied by the application after verifying asset compatibility.
pub type CheckpointMedium = Box<dyn SectorSource<Error = Box<dyn std::error::Error>>>;

struct CheckpointSource<S>(S);
impl<S: SectorSource> SectorSource for CheckpointSource<S>
where
    S::Error: std::error::Error + 'static,
{
    type Error = Box<dyn std::error::Error>;
    fn checkpoint_compatible(&self) -> bool {
        self.0.checkpoint_compatible()
    }
    fn sector_count(&self) -> u32 {
        self.0.sector_count()
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.0
            .read_raw_form1_sector(lba)
            .map_err(|e| Box::new(e) as Self::Error)
    }
    fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.0
            .read_raw_mode2_sector(lba)
            .map_err(|e| Box::new(e) as Self::Error)
    }
}
/// Erases only the I/O error type, retaining the checked medium's explicit checkpoint policy.
pub fn checkpoint_medium<S: SectorSource + 'static>(source: S) -> CheckpointMedium
where
    S::Error: std::error::Error + 'static,
{
    Box::new(CheckpointSource(source))
}

impl hp2_checkpoint::Snapshot for CheckpointMedium {
    fn encode(&self, encoder: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        if !self.checkpoint_compatible() {
            return Err(hp2_checkpoint::Error::new(
                "stateful/unverified checkpoint medium",
            ));
        }
        hp2_checkpoint::Snapshot::encode(&self.sector_count(), encoder)
    }
    fn decode(decoder: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        let sectors: u32 = hp2_checkpoint::Snapshot::decode(decoder)?;
        let medium = decoder.take::<Self>()?;
        if !medium.checkpoint_compatible() || medium.sector_count() != sectors {
            return Err(hp2_checkpoint::Error::new(
                "checkpoint medium identity/sector count",
            ));
        }
        Ok(medium)
    }
}
/// Native operation failure retaining completed writes and reads.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A previous command/progress operation failed terminally.
    Terminal,
    /// Register outside this reached byte-wide controller.
    Address(u32),
    /// An unported register-bank operation.
    Register {
        /// Current bank.
        bank: u8,
        /// Accessed absolute address.
        address: u32,
        /// Offered byte for writes.
        value: Option<u8>,
    },
    /// A new command arrived before the preceding command was executed.
    CommandBusy,
    /// Parameter FIFO exceeds the supported hardware capacity.
    ParameterFull,
    /// An actual command outside the reached set needs a port.
    UnsupportedCommand(u8),
    /// Only Mode 0/80 and A0 data layouts are established here; audio/filter variants are explicit.
    UnsupportedMode(u8),
    /// Read/seek has no position established by Init or Setloc.
    MissingPosition,
    /// Checked sector source failed; no successful completion or data IRQ is generated.
    Source {
        /// Requested logical sector.
        lba: u32,
        /// Actual reader failure.
        error: E,
    },
    /// Source returned a sector whose raw mode or MSF does not identify the requested LBA.
    SectorIdentity(u32),
    /// Data take exceeded the actual enabled FIFO bytes.
    DataRange {
        /// Requested bytes.
        requested: usize,
        /// Available bytes.
        available: usize,
    },
    /// Native output storage could not be reserved before consuming FIFO data.
    Allocation,
    /// Native sector generation exhausted without wrapping to an old lifetime.
    Generation,
}
impl<E: std::fmt::Debug> std::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "native CD: {self:?}")
    }
}
impl<E: std::fmt::Debug> std::error::Error for Error<E> {}
/// Actual completed device operations; clock duration is intentionally absent.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// One byte register store reached the device.
    Write {
        /// Original SDK source instruction.
        pc: u32,
        /// Absolute device address.
        address: u32,
        /// Stored byte.
        value: u8,
    },
    /// A pending command was executed with its actual parameter FIFO bytes.
    Command {
        /// Low-byte command.
        command: u8,
        /// Consumed parameter bytes.
        parameters: Vec<u8>,
    },
    /// A real command/completion/sector event installed the response FIFO.
    Response {
        /// Hardware numeric interrupt cause, not a bit index.
        cause: u8,
        /// Actual response bytes.
        bytes: Vec<u8>,
    },
    /// A new response or actual mask write asserted the controller interrupt request.
    InterruptAsserted {
        /// Unmasked hardware numeric cause.
        cause: u8,
    },
    /// Acknowledgement clears the cause; unread response bytes stay until replacement.
    Acknowledged {
        /// Previously pending cause.
        cause: u8,
    },
    /// A checked sector was loaded into the actual data buffer.
    Sector {
        /// Logical disc sector.
        lba: u32,
        /// New buffer generation.
        generation: u64,
        /// Actual exposed span size.
        bytes: usize,
    },
    /// Actual FIFO bytes were consumed; repeated BFRD=1 does not reset this cursor.
    Data {
        /// Buffer generation.
        generation: u64,
        /// Previous cursor.
        offset: usize,
        /// Actual byte count.
        bytes: usize,
    },
    /// Completed physical DMA3 source stores, payload or busy-bit effects.
    Dma(DmaEvent),
}
/// Result of one explicit device progress opportunity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// No pending command, completion or sector request exists.
    Idle,
    /// An unacknowledged response still owns the hardware interrupt slot.
    ResponsePending,
    /// One command was executed and its ACK/error response installed.
    Command,
    /// One pending command completion was applied and reported.
    Completion,
    /// An actual pending read/seek moved the head into its seeking phase; no duration is inferred.
    Seeking,
    /// One checked sector was loaded and reported by IRQ1.
    Sector,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum Phase {
    Idle,
    Seeking,
    Reading,
}
#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
enum Completion {
    Init,
    Pause,
    SeekStart,
    SeekFinish,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
enum ReadStep {
    None,
    Start,
    Arrive,
}
#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Response {
    cause: u8,
    bytes: [u8; 8],
    length: usize,
    cursor: usize,
    acked: bool,
}

/// Move-only command/FIFO/position owner. Construction is a fresh powered-off motor boundary;
/// it is not the BIOS-established motor-on state observed at the original US.GAM init.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Drive<S> {
    source: S,
    bank: u8,
    mask: u8,
    parameters: [u8; 16],
    parameter_count: usize,
    pending: Option<u8>,
    completion: Option<Completion>,
    response: Option<Response>,
    phase: Phase,
    read_step: ReadStep,
    motor: bool,
    mode: u8,
    muted: bool,
    position: Option<u32>,
    target: Option<u32>,
    setloc: bool,
    read_since_seek: bool,
    data: [u8; 2340],
    data_length: usize,
    visible: usize,
    cursor: usize,
    data_requested: bool,
    generation: u64,
    terminal: bool,
    events: Vec<Event>,
    dma: dma::Channel,
}
impl<S: SectorSource> Drive<S> {
    /// Starts empty FIFOs with a closed checked medium and an off motor. Actual Init spins it up.
    pub fn new(source: S) -> Self {
        Self {
            source,
            bank: 0,
            mask: 0x1F,
            parameters: [0; 16],
            parameter_count: 0,
            pending: None,
            completion: None,
            response: None,
            phase: Phase::Idle,
            read_step: ReadStep::None,
            motor: false,
            mode: 0,
            muted: false,
            position: None,
            target: None,
            setloc: false,
            read_since_seek: false,
            data: [0; 2340],
            data_length: 0,
            visible: 0,
            cursor: 0,
            data_requested: false,
            generation: 0,
            terminal: false,
            events: Vec::new(),
            dma: dma::Channel::new(),
        }
    }
    /// The same underlying checked medium, for read-only inspection.
    pub fn source(&self) -> &S {
        &self.source
    }
    /// Current mode produced by actual commands.
    pub const fn mode(&self) -> u8 {
        self.mode
    }
    /// Current original-format status byte, derived from actual motor and active phase.
    pub fn status(&self) -> u8 {
        (u8::from(self.motor) * 2)
            | match self.phase {
                Phase::Idle => 0,
                Phase::Seeking => 0x40,
                Phase::Reading => 0x20,
            }
    }
    /// The actual interrupt line: the mask applies to numeric cause bits, not `1 << cause`.
    pub fn irq_pending(&self) -> bool {
        self.response
            .as_ref()
            .is_some_and(|r| !r.acked && r.cause & self.mask != 0)
    }
    /// Enabled bytes remaining in the currently loaded sector.
    pub fn data_available(&self) -> usize {
        self.visible.saturating_sub(self.cursor)
    }
    /// Current loaded-buffer generation, zero before the first actual sector read.
    pub const fn generation(&self) -> u64 {
        self.generation
    }
    /// Takes completed diagnostics without copying or resetting device state.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }
    /// Copies and consumes an exact actual FIFO span. A DMA adapter decides its physical byte count
    /// before calling this method; a failed allocation/range check leaves the cursor unchanged.
    pub fn take_data(&mut self, count: usize) -> Result<Vec<u8>, Error<S::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let available = self.data_available();
        if count > available {
            return Err(Error::DataRange {
                requested: count,
                available,
            });
        }
        let end = self.cursor.checked_add(count).ok_or(Error::DataRange {
            requested: count,
            available,
        })?;
        let source = self.data.get(self.cursor..end).ok_or(Error::DataRange {
            requested: count,
            available,
        })?;
        let mut out = Vec::new();
        out.try_reserve_exact(count)
            .map_err(|_| Error::Allocation)?;
        out.extend_from_slice(source);
        let offset = self.cursor;
        self.cursor = end;
        if self.cursor == self.visible && count != 0 {
            self.data_requested = false;
        }
        self.events.push(Event::Data {
            generation: self.generation,
            offset,
            bytes: count,
        });
        Ok(out)
    }
    /// Executes one pending causal operation. A failed checked read never becomes IRQ1 readiness.
    pub fn progress(&mut self) -> Result<Progress, Error<S::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = self.progress_inner(true);
        self.terminal |= result.is_err();
        result
    }
    /// Completes pending commands/seek phases without delivering another physical sector.
    /// Timed engines use this for source polling, and call `progress` only when a sector is due.
    pub fn progress_control(&mut self) -> Result<Progress, Error<S::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = self.progress_inner(false);
        self.terminal |= result.is_err();
        result
    }
    fn progress_inner(&mut self, allow_sector: bool) -> Result<Progress, Error<S::Error>> {
        if self.response.as_ref().is_some_and(|r| !r.acked) {
            return Ok(Progress::ResponsePending);
        }
        // A second-response operation must finish before a newly synchronized command can execute.
        if let Some(completion) = self.completion.take() {
            match completion {
                Completion::Init | Completion::Pause => {}
                Completion::SeekStart => {
                    self.phase = Phase::Seeking;
                    self.completion = Some(Completion::SeekFinish);
                    return Ok(Progress::Seeking);
                }
                Completion::SeekFinish => {
                    self.phase = Phase::Idle;
                    let position = self.target.ok_or(Error::MissingPosition)?;
                    self.position = Some(position);
                    self.read_since_seek = false;
                    if !self.on_disc(position) {
                        self.respond(5, &[self.status() | 4, 0x10]);
                        return Ok(Progress::Completion);
                    }
                }
            }
            self.respond(2, &[self.status()]);
            return Ok(Progress::Completion);
        }
        if let Some(command) = self.pending.take() {
            let parameters = self
                .parameters
                .get(..self.parameter_count)
                .ok_or(Error::ParameterFull)?
                .to_vec();
            self.parameter_count = 0;
            self.events.push(Event::Command {
                command,
                parameters: parameters.clone(),
            });
            self.execute(command, &parameters)?;
            return Ok(Progress::Command);
        }
        match self.read_step {
            ReadStep::Start => {
                self.position = Some(self.target.ok_or(Error::MissingPosition)?);
                self.read_since_seek = false;
                self.phase = Phase::Seeking;
                self.read_step = ReadStep::Arrive;
                return Ok(Progress::Seeking);
            }
            ReadStep::Arrive => {
                self.phase = Phase::Reading;
                self.read_step = ReadStep::None;
            }
            ReadStep::None => {}
        }
        if self.phase != Phase::Reading || !allow_sector {
            return Ok(Progress::Idle);
        }
        self.load_sector()?;
        Ok(Progress::Sector)
    }
    fn execute(&mut self, command: u8, parameters: &[u8]) -> Result<(), Error<S::Error>> {
        let expected = match command {
            1 | 6 | 9 | 10 | 12 | 21 | 27 => 0,
            2 => 3,
            14 => 1,
            _ => return Err(Error::UnsupportedCommand(command)),
        };
        if parameters.len() != expected {
            self.respond(5, &[self.status() | 1, 0x20]);
            return Ok(());
        }
        match command {
            1 => self.respond(3, &[self.status()]),
            2 => {
                let Some(position) = position(parameters) else {
                    self.respond(5, &[self.status() | 1, 0x10]);
                    return Ok(());
                };
                self.target = Some(position);
                self.setloc = true;
                self.respond(3, &[self.status()]);
            }
            6 | 27 => {
                let setloc = self.setloc;
                self.setloc = false;
                // Pending reads preserve the original in-flight seek, including repeated Setloc.
                if self.read_step == ReadStep::Start
                    || (self.read_step == ReadStep::Arrive && self.target == self.position)
                    || (!setloc && self.phase == Phase::Reading)
                {
                    self.respond(3, &[self.status()]);
                    return Ok(());
                }
                if !setloc && self.read_since_seek {
                    self.target = self.position.map(|p| p.wrapping_sub(2));
                }
                self.target.ok_or(Error::MissingPosition)?;
                self.phase = Phase::Idle;
                self.respond(3, &[self.status()]);
                self.read_step = ReadStep::Start;
            }
            9 => {
                self.respond(3, &[self.status()]);
                self.phase = Phase::Idle;
                self.read_step = ReadStep::None;
                self.completion = Some(Completion::Pause);
            }
            10 => {
                self.motor = true;
                self.respond(3, &[self.status()]);
                self.phase = Phase::Idle;
                self.read_step = ReadStep::None;
                self.position = Some(150);
                self.target = Some(150);
                self.setloc = false;
                self.read_since_seek = false;
                // Init resets physical speed but preserves the mode byte and selected data layout.
                // Speed/elapsed latency is outside this functional completion model.
                self.completion = Some(Completion::Init);
            }
            12 => {
                self.muted = false;
                self.respond(3, &[self.status()]);
            }
            14 => {
                let mode = parameters.first().copied().ok_or(Error::ParameterFull)?;
                if !matches!(mode, 0 | 0x80 | 0xA0 | 0xC0) {
                    return Err(Error::UnsupportedMode(mode));
                }
                self.mode = mode;
                self.respond(3, &[self.status()]);
            }
            21 => {
                self.read_step = ReadStep::None;
                self.setloc = false;
                self.respond(3, &[self.status()]);
                self.completion = Some(Completion::SeekStart);
            }
            _ => return Err(Error::UnsupportedCommand(command)),
        }
        Ok(())
    }
    fn respond(&mut self, cause: u8, payload: &[u8]) {
        let mut bytes = [0; 8];
        for (out, value) in bytes.iter_mut().zip(payload) {
            *out = *value;
        }
        let length = payload.len().min(8);
        self.response = Some(Response {
            cause,
            bytes,
            length,
            cursor: 0,
            acked: false,
        });
        self.events.push(Event::Response {
            cause,
            bytes: payload.to_vec(),
        });
        if cause & self.mask != 0 {
            self.events.push(Event::InterruptAsserted { cause });
        }
    }
    fn on_disc(&self, absolute: u32) -> bool {
        absolute
            .checked_sub(150)
            .is_some_and(|lba| lba < self.source.sector_count())
    }
    fn load_sector(&mut self) -> Result<(), Error<S::Error>> {
        let position = self.position.ok_or(Error::MissingPosition)?;
        if !self.on_disc(position) {
            self.phase = Phase::Idle;
            self.respond(5, &[self.status() | 4, 0x10]);
            return Ok(());
        }
        let lba = position.checked_sub(150).ok_or(Error::MissingPosition)?;
        let raw = self
            .source
            .read_raw_mode2_sector(lba)
            .map_err(|error| Error::Source { lba, error })?;
        if raw.get(15).copied() != Some(2) || position_from_raw(&raw) != Some(position) {
            return Err(Error::SectorIdentity(lba));
        }
        // XA realtime sectors go to the CD audio path rather than the data FIFO/INT1.
        if self.mode & 0x40 != 0 && raw.get(18).is_some_and(|submode| submode & 4 != 0) {
            self.position = Some(position.wrapping_add(1));
            self.read_since_seek = true;
            return Ok(());
        }
        let (offset, count) = if self.mode & 0x20 != 0 {
            (12usize, 2340usize)
        } else {
            (24usize, 2048usize)
        };
        let span = raw
            .get(offset..offset.saturating_add(count))
            .ok_or(Error::SectorIdentity(lba))?;
        self.generation = self.generation.checked_add(1).ok_or(Error::Generation)?;
        let destination = self
            .data
            .get_mut(..count)
            .ok_or(Error::SectorIdentity(lba))?;
        destination.copy_from_slice(span);
        self.cursor = 0;
        self.data_length = count;
        self.visible = if self.data_requested { count } else { 0 };
        self.position = Some(position.wrapping_add(1));
        self.read_since_seek = true;
        self.events.push(Event::Sector {
            lba,
            generation: self.generation,
            bytes: count,
        });
        self.respond(1, &[self.status()]);
        Ok(())
    }
}
impl<S: SectorSource> Device for Drive<S> {
    type Error = Error<S::Error>;
    fn read8(&mut self, _pc: u32, address: u32) -> Result<u8, Self::Error> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        match address {
            0x1F801800 => Ok(self.bank
                | if self.pending.is_some() { 0x80 } else { 0 }
                | if self.data_available() != 0 { 0x40 } else { 0 }
                | if self.response.as_ref().is_some_and(|r| r.cursor < r.length) {
                    0x20
                } else {
                    0
                }
                | if self.parameter_count < 16 { 0x10 } else { 0 }
                | if self.parameter_count == 0 { 8 } else { 0 }),
            0x1F801801 => {
                let Some(response) = self.response.as_mut() else {
                    return Ok(0);
                };
                let value = response
                    .bytes
                    .get(response.cursor)
                    .copied()
                    .filter(|_| response.cursor < response.length)
                    .unwrap_or(0);
                if response.cursor < response.length {
                    response.cursor = response.cursor.saturating_add(1);
                }
                Ok(value)
            }
            0x1F801802 => {
                if self.data_available() == 0 {
                    Ok(0)
                } else {
                    let bytes = self.take_data(1)?;
                    Ok(bytes.first().copied().unwrap_or(0))
                }
            }
            0x1F801803 => Ok(0xE0
                | if self.bank & 1 == 0 {
                    self.mask
                } else {
                    self.response
                        .as_ref()
                        .map_or(0, |r| if r.acked { 0 } else { r.cause })
                }),
            _ => Err(Error::Address(address)),
        }
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Self::Error> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        if !(0x1F801800..=0x1F801803).contains(&address) {
            return Err(Error::Address(address));
        }
        self.events.push(Event::Write { pc, address, value });
        let result = match (address, self.bank) {
            (0x1F801800, _) => {
                self.bank = value & 3;
                Ok(())
            }
            (0x1F801801, 0) => {
                if self.pending.replace(value).is_some() {
                    Err(Error::CommandBusy)
                } else {
                    Ok(())
                }
            }
            (0x1F801802, 0) => {
                if let Some(slot) = self.parameters.get_mut(self.parameter_count) {
                    *slot = value;
                    self.parameter_count = self.parameter_count.saturating_add(1);
                    Ok(())
                } else {
                    Err(Error::ParameterFull)
                }
            }
            (0x1F801802, 1) => {
                self.mask = value;
                if let Some(response) = self.response.as_ref()
                    && !response.acked
                    && response.cause & value != 0
                {
                    self.events.push(Event::InterruptAsserted {
                        cause: response.cause,
                    });
                }
                Ok(())
            }
            (0x1F801803, 0) if value & 0x7F == 0 => {
                self.data_requested = value & 0x80 != 0;
                if self.data_requested {
                    self.visible = self.data_length;
                } else {
                    self.visible = 0;
                    self.cursor = 0;
                }
                Ok(())
            }
            (0x1F801803, 1) if value == 7 || value == 0x1F => {
                if let Some(response) = self.response.as_mut() {
                    let cause = if response.acked { 0 } else { response.cause };
                    response.acked = true;
                    self.events.push(Event::Acknowledged { cause });
                }
                Ok(())
            }
            (0x1F801803, 1) if value == 0x40 => {
                self.parameter_count = 0;
                Ok(())
            }
            _ => Err(Error::Register {
                bank: self.bank,
                address,
                value: Some(value),
            }),
        };
        self.terminal |= result.is_err();
        result
    }
}
fn position(bytes: &[u8]) -> Option<u32> {
    let [minute, second, frame] = *bytes.first_chunk::<3>()?;
    let m = bcd(minute)?;
    let s = bcd(second)?;
    let f = bcd(frame)?;
    if s >= 60 || f >= 75 {
        return None;
    }
    Some(m * 4500 + s * 75 + f)
}
fn position_from_raw(raw: &[u8; 2352]) -> Option<u32> {
    position(raw.get(12..15)?)
}
fn bcd(byte: u8) -> Option<u32> {
    let high = byte >> 4;
    let low = byte & 15;
    if high > 9 || low > 9 {
        None
    } else {
        Some(u32::from(high) * 10 + u32::from(low))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod loader_tests {
    use super::*;
    struct Xa {
        reads: u32,
    }
    impl SectorSource for Xa {
        type Error = &'static str;
        fn sector_count(&self) -> u32 {
            10
        }
        fn read_raw_form1_sector(&mut self, _: u32) -> Result<[u8; 2352], Self::Error> {
            Err("Form2")
        }
        fn read_raw_mode2_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
            self.reads += 1;
            let mut raw = [0; 2352];
            raw.get_mut(12..15)
                .unwrap()
                .copy_from_slice(&crate::sound_cd_dispatch::cd_int_to_pos(lba));
            *raw.get_mut(15).unwrap() = 2;
            *raw.get_mut(18).unwrap() = 4;
            Ok(raw)
        }
    }
    fn ack(cd: &mut Drive<Xa>) {
        cd.write8(0, 0x1F801800, 1).unwrap();
        cd.write8(0, 0x1F801803, 7).unwrap();
    }
    fn command(cd: &mut Drive<Xa>, command: u8, args: &[u8]) {
        cd.write8(0, 0x1F801800, 0).unwrap();
        for value in args {
            cd.write8(0, 0x1F801802, *value).unwrap();
        }
        cd.write8(0, 0x1F801801, command).unwrap();
        assert_eq!(cd.progress_control().unwrap(), Progress::Command);
        assert!(cd.irq_pending());
        ack(cd);
    }
    #[test]
    fn control_polling_never_delivers_a_timed_realtime_sector() {
        let mut cd = Drive::new(Xa { reads: 0 });
        command(&mut cd, 10, &[]);
        assert_eq!(cd.progress_control().unwrap(), Progress::Completion);
        ack(&mut cd);
        command(&mut cd, 14, &[0xC0]);
        command(&mut cd, 2, &[0, 2, 0]);
        command(&mut cd, 27, &[]);
        for _ in 0..8 {
            cd.progress_control().unwrap();
        }
        assert_eq!(cd.source().reads, 0);
        assert_eq!(cd.progress().unwrap(), Progress::Sector);
        assert_eq!(cd.source().reads, 1);
        assert!(!cd.irq_pending());
        assert_eq!(cd.data_available(), 0);
    }
}
