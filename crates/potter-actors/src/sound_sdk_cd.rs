//! CD SDK globals and source-ordered `626BC`/`627F8`/`6292C` command wrappers.
//! Command execution and synchronization are required services borrowing this same mutable owner.
use crate::sound_command_storage::{CommandStorageError, Store, read_bytes, write_bytes};
mod irq;
pub use irq::{Device, InterruptServices, IoError};
mod command;
pub use command::{CommandBackend, CommandServices, InitServices};
mod sector;
pub use sector::SectorServices;

/// First mutable CD SDK global, including completion and sector callbacks.
pub const GLOBAL_BASE: u32 = 0x7562C;
/// End of the bounded SDK data window, exclusive.
pub const GLOBAL_END: u32 = 0x75928;
/// First uninitialized SDK response byte; initialized globals do not establish this storage.
pub const WORK_BASE: u32 = 0x8B9A4;
/// End of the three response buffers and timeout workspace, exclusive.
pub const WORK_END: u32 = 0x8B9C8;

/// Immutable source bytes borrowed by an actual command.
#[derive(Clone, Copy, Debug)]
pub enum Parameters<'a> {
    /// A native caller-local payload, with no fabricated guest stack coordinate.
    /// Its presence supplies the source nonnull gate; diagnostic addresses are local offsets.
    Local(&'a [u8]),
    /// A caller-local byte-valid payload; copied padding may remain unobserved.
    LocalPartial(&'a [Option<u8>]),
    /// Fully known bytes from an actual owner or an explicit component input.
    Known {
        /// Actual diagnostic guest address.
        address: u32,
        /// Actual bytes, checked at each source access.
        bytes: &'a [u8],
    },
    /// Byte-valid native payload. Unknown copied bytes stay unknown; FIFO consumers require values.
    Partial {
        /// Actual diagnostic guest address.
        address: u32,
        /// Actual independently valid source bytes.
        bytes: &'a [Option<u8>],
    },
}
impl Parameters<'_> {
    /// Actual base of the borrowed payload.
    pub const fn address(self) -> u32 {
        match self {
            Self::Local(_) | Self::LocalPartial(_) => 0,
            Self::Known { address, .. } | Self::Partial { address, .. } => address,
        }
    }
    /// Returns an in-range source byte with its independent validity.
    pub fn byte(self, index: usize) -> Option<Option<u8>> {
        match self {
            Self::Local(bytes) => bytes.get(index).copied().map(Some),
            Self::LocalPartial(bytes) => bytes.get(index).copied(),
            Self::Known { bytes, .. } => bytes.get(index).copied().map(Some),
            Self::Partial { bytes, .. } => bytes.get(index).copied(),
        }
    }
}
/// Actual mutable response destination; `None` preserves the original null-pointer gate.
pub struct Response<'a> {
    /// Actual diagnostic guest address of the response buffer.
    pub address: u32,
    /// Independently valid destination bytes.
    pub bytes: &'a mut [Option<u8>],
}
/// The exact command invocation supplied to `684D0`.
pub struct Command<'a> {
    /// Full command argument; `684D0` selects its low byte.
    pub command: u32,
    /// Original nullable second argument.
    pub parameters: Option<Parameters<'a>>,
    /// Original nullable third argument.
    pub response: Option<Response<'a>>,
    /// Original fourth argument, one for async wrapper final calls and zero otherwise.
    pub asynchronous: u32,
}
/// Actual command and synchronization services; no readiness/result stream is supplied by default.
pub trait Backend {
    /// Service failure retaining its completed state and SDK writes.
    type Error;
    /// Executes `684D0` with the same SDK owner; zero means its original command success.
    fn command_684d0(
        &mut self,
        sdk: &mut SdkCd,
        call: Command<'_>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
    /// Executes `67F88` with the same SDK owner and optional output destination.
    fn sync_67f88(
        &mut self,
        sdk: &mut SdkCd,
        mode: u32,
        response: Option<Response<'_>>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
}
/// Completed SDK store or service offer before the service's own source prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Actual source-width mutation.
    Store(Store),
    /// Completed byte read from the actual CD device.
    Read {
        /// Original access instruction.
        pc: u32,
        /// Actual MMIO address read through the resource-derived pointer.
        address: u32,
        /// Returned byte.
        value: u8,
    },
    /// Completed byte write to the actual CD device.
    Write {
        /// Original access instruction, including delay slots.
        pc: u32,
        /// Actual MMIO address.
        address: u32,
        /// Stored byte.
        value: u8,
    },
    /// Completed original full-word device store, including CD_DELAY in a delay slot.
    WriteWord {
        /// Original access instruction.
        pc: u32,
        /// Actual MMIO address loaded from initialized SDK data.
        address: u32,
        /// Stored word.
        value: u32,
    },
    /// Completed original full-word device read.
    ReadWord {
        /// Original access instruction.
        pc: u32,
        /// Actual MMIO address loaded from initialized data.
        address: u32,
        /// Actual returned word.
        value: u32,
    },
    /// Completed source `60EBC(-1)` call; progress is a separate required engine operation.
    VBlankRead {
        /// Original call instruction.
        pc: u32,
        /// Actual software counter result.
        value: u32,
    },
    /// Completed source `5DE20` read of the current kernel interrupt depth.
    Depth {
        /// Original call instruction.
        pc: u32,
        /// Actual unsigned halfword returned by `5DE20`.
        value: u16,
    },
    /// Completed source store to the bounded local response array in `67A24`.
    LocalResponse {
        /// Original instruction.
        pc: u32,
        /// Byte index in the eight-byte local array; no guest stack address is invented.
        index: usize,
        /// Stored byte, including the original zero fill.
        value: u8,
    },
    /// Actual indirect callback offer before its own completed effects.
    Callback {
        /// Original `jalr` instruction.
        pc: u32,
        /// Selected function pointer read from this SDK owner.
        target: u32,
        /// Original first argument.
        status: u32,
        /// Actual SDK response-buffer address passed in the delay slot.
        response: u32,
    },
    /// Original diagnostic call whose ignored return has no SDK state effect.
    Diagnostic {
        /// Original call instruction.
        pc: u32,
        /// Original format pointer.
        format: u32,
        /// Scalar arguments; absent slots are not supplied arguments.
        args: [Option<u32>; 4],
    },
    /// Command call at its original `jal`.
    Command {
        /// Original call instruction.
        pc: u32,
        /// Full argument.
        command: u32,
        /// Original fourth argument.
        asynchronous: u32,
    },
    /// Synchronization call at its original `jal`.
    Sync {
        /// Original call instruction.
        pc: u32,
        /// Actual first argument.
        mode: u32,
    },
}
/// Resource, source-access or service failure preserving the completed prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Required initialized data or lookup bytes are absent from US.GAM.
    Resource,
    /// Bounded source read/write failed.
    Storage(CommandStorageError),
    /// Actual nested command/synchronization failed.
    Backend {
        /// Original call instruction.
        pc: u32,
        /// Service error.
        error: E,
    },
}
impl<E: std::fmt::Debug> std::fmt::Display for Error<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "CD SDK: {self:?}")
    }
}
impl<E: std::fmt::Debug> std::error::Error for Error<E> {}

/// Move-only owner of actual CD SDK initialized bytes and the immutable command lookup window.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct SdkCd {
    bytes: [Option<u8>; (GLOBAL_END - GLOBAL_BASE) as usize],
    work: [Option<u8>; (WORK_END - WORK_BASE) as usize],
    sector_pointers: [Option<u8>; 32],
    parameter_flags: [u32; 256],
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wrapper {
    Ack,
    Async,
    Complete,
}
impl Wrapper {
    fn pcs(self) -> [u32; 8] {
        match self {
            Self::Ack => [
                0x626F8, 0x62720, 0x62734, 0x62750, 0x62778, 0x6278C, 0x6279C, 0x627BC,
            ],
            Self::Async => [
                0x62834, 0x62860, 0x62868, 0x62884, 0x628AC, 0x628C0, 0x628D0, 0x628F0,
            ],
            Self::Complete => [
                0x62970, 0x62994, 0x6299C, 0x629B8, 0x629E0, 0x629F4, 0x62A04, 0x62A24,
            ],
        }
    }
}
impl SdkCd {
    /// Loads initialized US.GAM data once. This is not execution of `68AA0` or CD hardware reset.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, Error<std::convert::Infallible>> {
        Self::from_reader(|address| source.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Loads the same initialized SDK windows from another executable's own address layout.
    /// Mutable response storage remains unknown until the original SDK writers execute.
    pub fn from_reader(
        read: impl Fn(u32) -> Option<u8>,
    ) -> Result<Self, Error<std::convert::Infallible>> {
        let mut bytes = [None; (GLOBAL_END - GLOBAL_BASE) as usize];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = Some(read(GLOBAL_BASE + i as u32).ok_or(Error::Resource)?);
        }
        let mut parameter_flags = [0; 256];
        for (i, word) in parameter_flags.iter_mut().enumerate() {
            let mut raw = [0; 4];
            for (j, byte) in raw.iter_mut().enumerate() {
                *byte = read(0x74C44 + i as u32 * 4 + j as u32).ok_or(Error::Resource)?;
            }
            *word = u32::from_le_bytes(raw);
        }
        let mut sector_pointers = [None; 32];
        for (i, byte) in sector_pointers.iter_mut().enumerate() {
            *byte = Some(read(0x759FC + i as u32).ok_or(Error::Resource)?);
        }
        Ok(Self {
            bytes,
            work: [None; (WORK_END - WORK_BASE) as usize],
            sector_pointers,
            parameter_flags,
        })
    }
    /// Current source bytes, including partial validity in diagnostic mutations.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    /// Response/timeout bytes, initially unknown until their original writers execute.
    pub fn work_bytes(&self) -> &[Option<u8>] {
        &self.work
    }
    /// Reads a source byte/halfword/word at its absolute SDK address.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, CommandStorageError> {
        if (0x759FC..0x75A1C).contains(&address) {
            return read_bytes(
                &self.sector_pointers,
                pc,
                address,
                address.wrapping_sub(0x759FC),
                width,
            );
        }
        if (WORK_BASE..WORK_END).contains(&address) {
            return read_bytes(
                &self.work,
                pc,
                address,
                address.wrapping_sub(WORK_BASE),
                width,
            );
        }
        read_bytes(
            &self.bytes,
            pc,
            address,
            address.wrapping_sub(GLOBAL_BASE),
            width,
        )
    }
    /// Completes one actual bounded SDK store and emits it after mutation.
    pub fn store(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), CommandStorageError> {
        let store = if (WORK_BASE..WORK_END).contains(&address) {
            write_bytes(
                &mut self.work,
                pc,
                address,
                address.wrapping_sub(WORK_BASE),
                width,
                value,
            )?
        } else {
            write_bytes(
                &mut self.bytes,
                pc,
                address,
                address.wrapping_sub(GLOBAL_BASE),
                width,
                value,
            )?
        };
        observe(Event::Store(store));
        Ok(())
    }
    fn store_optional_byte(
        &mut self,
        pc: u32,
        address: u32,
        value: Option<u8>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), CommandStorageError> {
        let index = address
            .checked_sub(GLOBAL_BASE)
            .and_then(|n| usize::try_from(n).ok())
            .ok_or(CommandStorageError::InvalidOffset {
                pc,
                address,
                width: 1,
            })?;
        let slot = self
            .bytes
            .get_mut(index)
            .ok_or(CommandStorageError::InvalidOffset {
                pc,
                address,
                width: 1,
            })?;
        let old = *slot;
        *slot = value;
        observe(Event::Store(Store {
            pc,
            address,
            width: 1,
            before: [old, None, None, None],
            after: [value, None, None, None],
        }));
        Ok(())
    }
    /// Original `659CC` status-byte getter, with no event/timing advancement.
    pub fn status_659cc(&self) -> Result<u32, CommandStorageError> {
        self.read(0x659D0, 0x75638, 1)
    }
    /// Original `659DC` mode-byte getter; no fixed ready value is substituted.
    pub fn mode_659dc(&self) -> Result<u32, CommandStorageError> {
        self.read(0x659E0, 0x75648, 1)
    }
    /// Original completion callback swap `60B44`, including its unconditional JR delay-slot store.
    pub fn callback_60b44(
        &mut self,
        callback: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, CommandStorageError> {
        let old = self.read(0x60B48, 0x7562C, 4)?;
        self.store(0x60B54, 0x7562C, 4, callback, observe)?;
        Ok(old)
    }
    /// Original sector callback swap `60DDC`, including its unconditional JR delay-slot store.
    pub fn callback_60ddc(
        &mut self,
        callback: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, CommandStorageError> {
        let old = self.read(0x60DE0, 0x75630, 4)?;
        self.store(0x60DEC, 0x75630, 4, callback, observe)?;
        Ok(old)
    }
    /// Runs `626BC`: waits for the command's ACK, without waiting for its second completion response.
    pub fn command_626bc<B: Backend>(
        &mut self,
        command: u32,
        parameters: Option<Parameters<'_>>,
        response: Option<Response<'_>>,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.request(
            command,
            parameters,
            response,
            Wrapper::Ack,
            backend,
            observe,
        )
    }
    /// Runs asynchronous `627F8`, including all four original attempts and callback restore stores.
    pub fn command_627f8<B: Backend>(
        &mut self,
        command: u32,
        parameters: Option<Parameters<'_>>,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.request(command, parameters, None, Wrapper::Async, backend, observe)
    }
    /// Runs synchronous `6292C`; only a final `67F88` result of two returns one.
    pub fn command_6292c<B: Backend>(
        &mut self,
        command: u32,
        parameters: Option<Parameters<'_>>,
        response: Option<Response<'_>>,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.request(
            command,
            parameters,
            response,
            Wrapper::Complete,
            backend,
            observe,
        )
    }
    fn request<B: Backend>(
        &mut self,
        command: u32,
        parameters: Option<Parameters<'_>>,
        mut response: Option<Response<'_>>,
        wrapper: Wrapper,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        let [
            old_pc,
            clear_pc,
            status_pc,
            getstat_pc,
            setloc_pc,
            restore_pc,
            command_pc,
            exhaust_pc,
        ] = wrapper.pcs();
        let old = self.read(old_pc, 0x7562C, 4).map_err(Error::Storage)?;
        let command = command & 255;
        for _ in 0..4 {
            self.store(clear_pc, 0x7562C, 4, 0, observe)
                .map_err(Error::Storage)?;
            if command != 1 && self.read(status_pc, 0x75638, 1).map_err(Error::Storage)? & 0x10 != 0
            {
                self.call(
                    backend,
                    getstat_pc,
                    Command {
                        command: 1,
                        parameters: None,
                        response: None,
                        asynchronous: 0,
                    },
                    observe,
                )?;
            }
            if parameters.is_some()
                && *self
                    .parameter_flags
                    .get(command as usize)
                    .ok_or(Error::Resource)?
                    != 0
            {
                let returned = self.call(
                    backend,
                    setloc_pc,
                    Command {
                        command: 2,
                        parameters,
                        response: reborrow(&mut response),
                        asynchronous: 0,
                    },
                    observe,
                )?;
                if returned != 0 {
                    continue;
                }
            }
            self.store(restore_pc, 0x7562C, 4, old, observe)
                .map_err(Error::Storage)?;
            let returned = self.call(
                backend,
                command_pc,
                Command {
                    command,
                    parameters,
                    response: reborrow(&mut response),
                    asynchronous: u32::from(wrapper == Wrapper::Async),
                },
                observe,
            )?;
            if returned == 0 {
                if wrapper != Wrapper::Complete {
                    return Ok(1);
                }
                observe(Event::Sync {
                    pc: 0x62A30,
                    mode: 0,
                });
                return backend
                    .sync_67f88(self, 0, reborrow(&mut response), observe)
                    .map(|v| u32::from(v == 2))
                    .map_err(|error| Error::Backend { pc: 0x62A30, error });
            }
        }
        self.store(exhaust_pc, 0x7562C, 4, old, observe)
            .map_err(Error::Storage)?;
        Ok(0)
    }
    fn call<B: Backend>(
        &mut self,
        backend: &mut B,
        pc: u32,
        command: Command<'_>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        observe(Event::Command {
            pc,
            command: command.command,
            asynchronous: command.asynchronous,
        });
        backend
            .command_684d0(self, command, observe)
            .map_err(|error| Error::Backend { pc, error })
    }
}
fn reborrow<'a>(response: &'a mut Option<Response<'_>>) -> Option<Response<'a>> {
    response.as_mut().map(|r| Response {
        address: r.address,
        bytes: r.bytes,
    })
}
