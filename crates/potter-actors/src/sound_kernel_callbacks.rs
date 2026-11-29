//! Owned native kernel callback initialization, registration and VBlank dispatch.
//! Game addresses are diagnostic dispatcher keys, never instructions for a CPU interpreter.
use std::rc::Rc;

const KERNEL_BASE: u32 = 0x73988;
const KERNEL_BYTES: usize = 0x1068;
const DISPATCH_BASE: u32 = 0x749F0;
const DISPATCH_BYTES: usize = 0x20;
const VSYNC_BASE: u32 = 0x755B4;
const VSYNC_BYTES: usize = 0x24;
const DMA_BASE: u32 = 0x755E4;
const DMA_BYTES: usize = 0x24;
const I_STAT: u32 = 0x1F80_1070;
const I_MASK: u32 = 0x1F80_1074;
const DPCR: u32 = 0x1F80_10F0;
const DICR: u32 = 0x1F80_10F4;
const TIMER1_MODE: u32 = 0x1F80_1114;

/// Required native services for exact source operations.
pub trait Backend {
    /// Backend-specific failure.
    type Error;
    /// Reads a hardware halfword.
    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Writes a hardware halfword and returns the previous value when it is known.
    fn write_half(&mut self, pc: u32, address: u32, value: u16)
    -> Result<Option<u16>, Self::Error>;
    /// Reads a hardware word.
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Writes a hardware word and returns the previous value when it is known.
    fn write_word(&mut self, pc: u32, address: u32, value: u32)
    -> Result<Option<u32>, Self::Error>;
    /// Enters the critical section.
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Leaves the critical section.
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Installs the custom exception continuation, retaining its native identity.
    fn custom_exit_from_exception_675a8(
        &mut self,
        pc: u32,
        continuation: &NativeContinuation,
    ) -> Result<(), Self::Error>;
    /// Executes CdRemove.
    fn cd_remove_67980(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Executes ChangeClearPAD with the actual argument.
    fn change_clear_pad_679b8(&mut self, pc: u32, value: u32) -> Result<(), Self::Error>;
    /// Executes ChangeClearRCnt with the actual two argument words.
    fn change_clear_rcnt_679c8(
        &mut self,
        pc: u32,
        first: u32,
        second: u32,
    ) -> Result<(), Self::Error>;
    /// Invokes a native callback registered under a diagnostic game-address key.
    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), Self::Error>;
}

/// Additional BIOS exception-lifecycle service needed by StopCallback.
pub trait StopBackend: Backend {
    /// Removes the actual entry interrupt continuation; no guest CPU register state is created.
    fn reset_entry_int_679e8(
        &mut self,
        pc: u32,
        continuation: &NativeContinuation,
    ) -> Result<(), Self::Error>;
}

/// Opaque Rc-backed native continuation identity; no fabricated guest register values are stored.
/// Cloning the token preserves identity for a backend that binds the actual lifecycle instance.
#[derive(Debug, Clone, hp2_checkpoint::Snapshot)]
pub struct NativeContinuation(Rc<()>);

impl NativeContinuation {
    /// Returns true when both handles own the same native continuation instance.
    pub fn same_identity(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// State or hardware store target.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StoreTarget {
    /// Main kernel window.
    Kernel,
    /// Dispatch table.
    Dispatch,
    /// VSync counter and callbacks.
    Vsync,
    /// DMA pointer and callbacks.
    Dma,
    /// Backend-owned hardware register.
    Hardware,
}

/// One completed store with independent validity before and after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original instruction.
    pub pc: u32,
    /// Store target.
    pub target: StoreTarget,
    /// Guest or hardware address.
    pub address: u32,
    /// Width in bytes.
    pub width: u8,
    /// Independent validity and content of the previous four bytes.
    pub before: [Option<u8>; 4],
    /// Independent validity and content of the new four bytes.
    pub after: [Option<u8>; 4],
}

/// Completed external call type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum CallKind {
    /// Critical enter.
    CriticalEnter,
    /// Critical exit.
    CriticalExit,
    /// Custom exception hook.
    CustomExit,
    /// CdRemove.
    CdRemove,
    /// ChangeClearPAD with actual argument.
    ChangeClearPad(u32),
    /// ChangeClearRCnt with actual two argument words.
    ChangeClearRcnt(u32, u32),
    /// Native callback under a diagnostic address key.
    Callback(u32),
}

/// Ordered initialization or dispatch event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Completed store.
    Store(Store),
    /// Opaque continuation save; address is known, contents are not.
    OpaqueSave {
        /// Original save instruction.
        pc: u32,
        /// Original context slot.
        address: u32,
    },
    /// Completed external call.
    Call {
        /// Original call instruction.
        pc: u32,
        /// Actual call type.
        kind: CallKind,
    },
}

/// Resource validation failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// A required initialized window is truncated.
    Truncated,
    /// An immutable source pointer has an unexpected value.
    Pointer {
        /// Pointer location in US.GAM.
        address: u32,
        /// Required value.
        expected: u32,
        /// Actual value.
        actual: u32,
    },
}

/// Checked state access error.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    /// Access is not aligned to a word.
    Unaligned {
        /// Rejected address.
        address: u32,
    },
    /// Address is outside owned windows.
    OutOfRange {
        /// Rejected address.
        address: u32,
    },
    /// Bytes have no known value.
    Unknown {
        /// Rejected address.
        address: u32,
    },
    /// Callback table index is invalid at the first table load.
    Index {
        /// Rejected index.
        index: u32,
    },
}

/// Initialization or dispatch failure with the completed prefix retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Stateful reset already failed; no stages are skipped by retry.
    ResetTerminal,
    /// VBlank dispatch already failed; no further delivery is attempted.
    DeliveryTerminal,
    /// Checked state access failed.
    Access(AccessError),
    /// Required backend operation failed at its source PC.
    Backend {
        /// Original instruction.
        pc: u32,
        /// Backend-specific error.
        error: E,
    },
    /// Current dispatch slot no longer has its source-required implementation.
    UnexpectedDispatch {
        /// Dispatch byte offset.
        offset: u32,
        /// Required implementation key.
        expected: u32,
        /// Actual implementation key.
        actual: u32,
    },
    /// Producer guard found an unexpected callback key.
    UnexpectedCallback {
        /// Callback table index.
        index: u32,
        /// Actual callback key.
        address: u32,
    },
}

impl<E> From<AccessError> for Error<E> {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

#[derive(Clone, Copy)]
enum Window {
    Kernel,
    Dispatch,
    Vsync,
    Dma,
}

/// Move-only owned kernel state and per-byte validity.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct KernelState {
    immutable_pointers: std::collections::BTreeMap<u32, u32>,
    kernel: [u8; KERNEL_BYTES],
    kernel_valid: [bool; KERNEL_BYTES],
    dispatch: [u8; DISPATCH_BYTES],
    dispatch_valid: [bool; DISPATCH_BYTES],
    vsync: [u8; VSYNC_BYTES],
    vsync_valid: [bool; VSYNC_BYTES],
    dma: [u8; DMA_BYTES],
    dma_valid: [bool; DMA_BYTES],
    continuation: Option<NativeContinuation>,
    reset_terminal: bool,
    delivery_terminal: bool,
}

impl KernelState {
    /// Loads only bounded initialized resource windows and validates immutable pointers.
    pub fn from_us_gam(bytes: &[u8]) -> Result<Self, ResourceError> {
        Self::from_reader(|address| bytes.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Loads the same SDK windows through an executable-specific address/pointer view.
    /// The reader returns canonical SDK dispatcher keys, never copied US.GAM state.
    pub fn from_reader(read: impl Fn(u32) -> Option<u8>) -> Result<Self, ResourceError> {
        let kernel = resource_array(&read, KERNEL_BASE)?;
        let dispatch = resource_array(&read, DISPATCH_BASE)?;
        let vsync = resource_array(&read, VSYNC_BASE)?;
        let dma = resource_array(&read, DMA_BASE)?;
        let mut immutable_pointers = std::collections::BTreeMap::new();
        for (address, expected) in [
            (0x74A10, DISPATCH_BASE),
            (0x74A14, I_STAT),
            (0x74A18, I_MASK),
            (0x74A1C, DPCR),
            (0x74A0C, KERNEL_BASE),
            (0x749F8, 0x5E0F0),
            (0x749FC, 0x5DE48),
            (0x755D8, TIMER1_MODE),
            (0x755E4, DICR),
        ] {
            let actual = resource_word(&read, address)?;
            if actual != expected {
                return Err(ResourceError::Pointer {
                    address,
                    expected,
                    actual,
                });
            }
            immutable_pointers.insert(address, actual);
        }
        Ok(Self {
            immutable_pointers,
            kernel,
            kernel_valid: [true; KERNEL_BYTES],
            dispatch,
            dispatch_valid: [true; DISPATCH_BYTES],
            vsync,
            vsync_valid: [true; VSYNC_BYTES],
            dma,
            dma_valid: [true; DMA_BYTES],
            continuation: None,
            reset_terminal: false,
            delivery_terminal: false,
        })
    }

    /// Reads one known little-endian word from actual owned state.
    pub fn word(&self, address: u32) -> Result<u32, AccessError> {
        if window_range(address, 4).is_err()
            && let Some(value) = self.immutable_pointers.get(&address)
        {
            return Ok(*value);
        }
        if !address.is_multiple_of(4) {
            return Err(AccessError::Unaligned { address });
        }
        let (window, index) = window_range(address, 4)?;
        let end = index
            .checked_add(4)
            .ok_or(AccessError::OutOfRange { address })?;
        let (bytes, valid) = match window {
            Window::Kernel => (&self.kernel[..], &self.kernel_valid[..]),
            Window::Dispatch => (&self.dispatch[..], &self.dispatch_valid[..]),
            Window::Vsync => (&self.vsync[..], &self.vsync_valid[..]),
            Window::Dma => (&self.dma[..], &self.dma_valid[..]),
        };
        if valid
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address })?
            .iter()
            .any(|known| !known)
        {
            return Err(AccessError::Unknown { address });
        }
        let bytes = bytes
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address })?;
        let mut result = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            result |= u32::from(*byte) << shift;
        }
        Ok(result)
    }

    /// Reads one known little-endian halfword with independent two-byte validity.
    pub fn half(&self, address: u32) -> Result<u16, AccessError> {
        if !address.is_multiple_of(2) {
            return Err(AccessError::Unaligned { address });
        }
        let (window, index) = window_range(address, 2)?;
        let end = index
            .checked_add(2)
            .ok_or(AccessError::OutOfRange { address })?;
        let (bytes, valid) = match window {
            Window::Kernel => (&self.kernel[..], &self.kernel_valid[..]),
            Window::Dispatch => (&self.dispatch[..], &self.dispatch_valid[..]),
            Window::Vsync => (&self.vsync[..], &self.vsync_valid[..]),
            Window::Dma => (&self.dma[..], &self.dma_valid[..]),
        };
        if valid
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address })?
            .iter()
            .any(|known| !known)
        {
            return Err(AccessError::Unknown { address });
        }
        let bytes = bytes
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address })?;
        let mut result = 0u16;
        for (shift, byte) in (0..16).step_by(8).zip(bytes) {
            result |= u16::from(*byte) << shift;
        }
        Ok(result)
    }

    /// Reports whether all four bytes at an aligned address have known values.
    pub fn is_known(&self, address: u32) -> bool {
        self.word(address).is_ok()
    }

    /// Returns the opaque continuation owned by this exact KernelState, when initialized.
    pub fn continuation(&self) -> Option<&NativeContinuation> {
        self.continuation.as_ref()
    }

    /// Returns the current callback from actual `5E0F0` table words.
    pub fn callback_5e0f0(&self, index: u32) -> Result<u32, AccessError> {
        if index >= 11 {
            return Err(AccessError::Index { index });
        }
        self.word(0x7398C_u32.wrapping_add(index.wrapping_mul(4)))
    }

    /// Returns the current callback from actual `678A4` table words.
    pub fn callback_678a4(&self, index: u32) -> Result<u32, AccessError> {
        if index >= 7 {
            return Err(AccessError::Index { index });
        }
        self.word(0x755E8_u32.wrapping_add(index.wrapping_mul(4)))
    }

    /// Returns a callback from the independent VSync slot array.
    pub fn callback_vsync(&self, index: u32) -> Result<u32, AccessError> {
        if index >= 8 {
            return Err(AccessError::Index { index });
        }
        self.word(VSYNC_BASE.wrapping_add(index.wrapping_mul(4)))
    }

    /// Executes `6767C`, replacing a VSync slot and returning its previous callback.
    pub fn register_6767c(
        &mut self,
        index: u32,
        callback: u32,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, AccessError> {
        let old = self.callback_vsync(index)?;
        if old != callback {
            self.store(
                0x6769C,
                VSYNC_BASE.wrapping_add(index.wrapping_mul(4)),
                4,
                callback,
                &mut observe,
            )?;
        }
        Ok(old)
    }

    fn validate_dispatch<E>(&self, offset: u32, expected: u32) -> Result<(), Error<E>> {
        let actual = self.word(DISPATCH_BASE.wrapping_add(offset))?;
        if actual != expected {
            return Err(Error::UnexpectedDispatch {
                offset,
                expected,
                actual,
            });
        }
        Ok(())
    }

    /// Executes `5DD2C -> 5DE48` and the nested initial registration.
    /// The initial save call returns `73988`; an already initialized call returns zero.
    pub fn reset_5dd2c<B: Backend>(
        &mut self,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        if self.reset_terminal {
            return Err(Error::ResetTerminal);
        }
        let result = (|| {
            self.validate_dispatch(0x0C, 0x5DE48)?;
            if self.half(0x73988)? != 0 {
                return Ok(0);
            }
            hardware_half(backend, 0x5DE80, I_MASK, 0, &mut observe)?;
            let mask = backend
                .read_half(0x5DE84, I_MASK)
                .map_err(|error| Error::Backend { pc: 0x5DE84, error })?;
            hardware_half(backend, 0x5DE8C, I_STAT, mask, &mut observe)?;
            hardware_word(backend, 0x5DE9C, DPCR, 0x3333_3333, &mut observe)?;
            for index in 0u32..1050 {
                self.store(
                    0x5E35C,
                    KERNEL_BASE.wrapping_add(index.wrapping_mul(4)),
                    4,
                    0,
                    &mut observe,
                )?;
            }
            for (pc, address) in [
                (0x6756C, 0x739C0),
                (0x67570, 0x739EC),
                (0x67574, 0x739C4),
                (0x67578, 0x739C8),
                (0x6757C, 0x739CC),
                (0x67580, 0x739D0),
                (0x67584, 0x739D4),
                (0x67588, 0x739D8),
                (0x6758C, 0x739DC),
                (0x67590, 0x739E0),
                (0x67594, 0x739E4),
                (0x67598, 0x739E8),
            ] {
                self.opaque_save(pc, address, &mut observe)?;
            }
            self.continuation = Some(NativeContinuation(Rc::new(())));
            self.store(0x5DED4, 0x739C4, 4, 0x749A0, &mut observe)?;
            let continuation = self
                .continuation
                .as_ref()
                .ok_or(Error::Access(AccessError::Unknown { address: 0x739C0 }))?;
            backend
                .custom_exit_from_exception_675a8(0x5DED0, continuation)
                .map_err(|error| Error::Backend { pc: 0x5DED0, error })?;
            observe(Event::Call {
                pc: 0x5DED0,
                kind: CallKind::CustomExit,
            });
            self.store(0x5DEE0, 0x73988, 2, 1, &mut observe)?;
            self.reset_675b8(backend, &mut observe)?;
            self.store(0x5DEF0, 0x74A04, 4, 0x6767C, &mut observe)?;
            self.reset_676d8(backend, &mut observe)?;
            self.store(0x5DF00, 0x749F4, 4, 0x678A4, &mut observe)?;
            backend
                .cd_remove_67980(0x5DEFC)
                .map_err(|error| Error::Backend { pc: 0x5DEFC, error })?;
            observe(Event::Call {
                pc: 0x5DEFC,
                kind: CallKind::CdRemove,
            });
            backend
                .critical_exit_67998(0x5DF04)
                .map_err(|error| Error::Backend { pc: 0x5DF04, error })?;
            observe(Event::Call {
                pc: 0x5DF04,
                kind: CallKind::CriticalExit,
            });
            Ok(0x73988)
        })();
        if result.is_err() {
            self.reset_terminal = true;
        }
        result
    }

    /// Executes StopCallback5E238 (SLUS102970), retaining mask/DPCR and its completed prefix.
    pub fn stop_5e238<B: StopBackend>(
        &mut self,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        if self.reset_terminal {
            return Err(Error::ResetTerminal);
        }
        let result = (|| {
            self.validate_dispatch(0x10, 0x5E238)?;
            if self.half(0x73988)? == 0 {
                return Ok(0);
            }
            backend
                .critical_enter_679d8(0x5E25C)
                .map_err(|error| Error::Backend { pc: 0x5E25C, error })?;
            observe(Event::Call {
                pc: 0x5E25C,
                kind: CallKind::CriticalEnter,
            });
            let mask = backend
                .read_half(0x5E274, I_MASK)
                .map_err(|error| Error::Backend { pc: 0x5E274, error })?;
            self.store(0x5E27C, 0x739BA, 2, u32::from(mask), &mut observe)?;
            let dpcr = backend
                .read_word(0x5E280, DPCR)
                .map_err(|error| Error::Backend { pc: 0x5E280, error })?;
            self.store(0x5E28C, 0x739BC, 4, dpcr, &mut observe)?;
            hardware_half(backend, 0x5E290, I_MASK, 0, &mut observe)?;
            let mask = backend
                .read_half(0x5E294, I_MASK)
                .map_err(|error| Error::Backend { pc: 0x5E294, error })?;
            hardware_half(backend, 0x5E29C, I_STAT, mask, &mut observe)?;
            let dpcr = backend
                .read_word(0x5E2AC, DPCR)
                .map_err(|error| Error::Backend { pc: 0x5E2AC, error })?;
            hardware_word(backend, 0x5E2BC, DPCR, dpcr & 0x77777777, &mut observe)?;
            let continuation = self
                .continuation
                .as_ref()
                .ok_or(Error::Access(AccessError::Unknown { address: 0x739C0 }))?;
            backend
                .reset_entry_int_679e8(0x5E2B8, continuation)
                .map_err(|error| Error::Backend { pc: 0x5E2B8, error })?;
            self.store(0x5E2C4, 0x73988, 2, 0, &mut observe)?;
            Ok(0x73988)
        })();
        self.reset_terminal |= result.is_err();
        result
    }

    fn reset_675b8<B: Backend>(
        &mut self,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.validate_dispatch(0x08, 0x5E0F0)?;
        hardware_word(backend, 0x675D4, TIMER1_MODE, 0x100, observe)?;
        self.store(0x675DC, 0x755D4, 4, 0, observe)?;
        for index in 0u32..8 {
            self.store(
                0x676B4,
                VSYNC_BASE.wrapping_add(index.wrapping_mul(4)),
                4,
                0,
                observe,
            )?;
        }
        self.register_5e0f0(0, 0x67610, backend, observe)?;
        Ok(0x6767C)
    }

    fn reset_676d8<B: Backend>(
        &mut self,
        backend: &mut B,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        for index in 0u32..8 {
            self.store(
                0x6795C,
                0x755E8_u32.wrapping_add(index.wrapping_mul(4)),
                4,
                0,
                observe,
            )?;
        }
        hardware_word(backend, 0x67708, DICR, 0, observe)?;
        self.register_5e0f0(3, 0x67724, backend, observe)?;
        Ok(0x678A4)
    }

    /// Executes registration `5E0F0`, returning the previous callback.
    pub fn register_5e0f0<B: Backend>(
        &mut self,
        index: u32,
        callback: u32,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        if self.reset_terminal {
            return Err(Error::ResetTerminal);
        }
        let result = (|| {
            let old = self.callback_5e0f0(index)?;
            if old == callback {
                return Ok(old);
            }
            if self.half(0x73988)? == 0 {
                return Ok(old);
            }
            let saved = backend
                .read_half(0x5E150, I_MASK)
                .map_err(|error| Error::Backend { pc: 0x5E150, error })?;
            hardware_half(backend, 0x5E154, I_MASK, 0, &mut observe)?;
            let bit = 1u16.wrapping_shl(index);
            if callback != 0 {
                self.store(
                    0x5E168,
                    0x7398C_u32.wrapping_add(index.wrapping_mul(4)),
                    4,
                    callback,
                    &mut observe,
                )?;
                let mask = self.half(0x739B8)? | bit;
                self.store(0x5E17C, 0x739B8, 2, u32::from(mask), &mut observe)?;
            } else {
                self.store(
                    0x5E18C,
                    0x7398C_u32.wrapping_add(index.wrapping_mul(4)),
                    4,
                    0,
                    &mut observe,
                )?;
                let mask = self.half(0x739B8)? & !bit;
                self.store(0x5E19C, 0x739B8, 2, u32::from(mask), &mut observe)?;
            }
            let clear = u32::from(callback == 0);
            match index {
                0 => {
                    backend
                        .change_clear_pad_679b8(0x5E1AC, clear)
                        .map_err(|error| Error::Backend { pc: 0x5E1AC, error })?;
                    observe(Event::Call {
                        pc: 0x5E1AC,
                        kind: CallKind::ChangeClearPad(clear),
                    });
                    backend
                        .change_clear_rcnt_679c8(0x5E1B8, 3, clear)
                        .map_err(|error| Error::Backend { pc: 0x5E1B8, error })?;
                    observe(Event::Call {
                        pc: 0x5E1B8,
                        kind: CallKind::ChangeClearRcnt(3, clear),
                    });
                }
                4..=6 => {
                    let pc = match index {
                        4 => 0x5E1D0,
                        5 => 0x5E1E8,
                        _ => 0x5E1FC,
                    };
                    backend
                        .change_clear_rcnt_679c8(pc, index - 4, clear)
                        .map_err(|error| Error::Backend { pc, error })?;
                    observe(Event::Call {
                        pc,
                        kind: CallKind::ChangeClearRcnt(index - 4, clear),
                    });
                }
                _ => {}
            }
            let updated = if callback != 0 {
                saved | bit
            } else {
                saved & !bit
            };
            hardware_half(backend, 0x5E210, I_MASK, updated, &mut observe)?;
            Ok(old)
        })();
        if result.is_err() {
            self.reset_terminal = true;
        }
        result
    }

    /// Executes registration `678A4`, returning the previous callback.
    pub fn register_678a4<B: Backend>(
        &mut self,
        index: u32,
        callback: u32,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        if self.reset_terminal {
            return Err(Error::ResetTerminal);
        }
        let result = (|| {
            let old = self.callback_678a4(index)?;
            if old == callback {
                return Ok(old);
            }
            let bit = 1u32.wrapping_shl(index.wrapping_add(0x10) & 31);
            if callback != 0 {
                self.store(
                    0x678DC,
                    0x755E8_u32.wrapping_add(index.wrapping_mul(4)),
                    4,
                    callback,
                    &mut observe,
                )?;
                let current = backend
                    .read_word(0x678E0, DICR)
                    .map_err(|error| Error::Backend { pc: 0x678E0, error })?;
                let value = (current & 0x00FF_FFFF) | 0x0080_0000 | bit;
                hardware_word(backend, 0x67900, DICR, value, &mut observe)?;
            } else {
                self.store(
                    0x67918,
                    0x755E8_u32.wrapping_add(index.wrapping_mul(4)),
                    4,
                    0,
                    &mut observe,
                )?;
                let current = backend
                    .read_word(0x6791C, DICR)
                    .map_err(|error| Error::Backend { pc: 0x6791C, error })?;
                let value = ((current & 0x00FF_FFFF) | 0x0080_0000) & !bit;
                hardware_word(backend, 0x67940, DICR, value, &mut observe)?;
            }
            Ok(old)
        })();
        if result.is_err() {
            self.reset_terminal = true;
        }
        result
    }

    /// Executes `5DD8C` after validating current dispatch `+4 = 678A4`.
    pub fn register_5dd8c<B: Backend>(
        &mut self,
        index: u32,
        callback: u32,
        backend: &mut B,
        observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.validate_dispatch(0x04, 0x678A4)?;
        self.register_678a4(index, callback, backend, observe)
    }

    /// Executes `5DD5C` through its current dispatch slot before registering an IRQ callback.
    pub fn register_5dd5c<B: Backend>(
        &mut self,
        index: u32,
        callback: u32,
        backend: &mut B,
        observe: impl FnMut(Event),
    ) -> Result<u32, Error<B::Error>> {
        self.validate_dispatch(0x08, 0x5E0F0)?;
        self.register_5e0f0(index, callback, backend, observe)
    }

    /// Delivers one VBlank only when source registration and I_MASK permit it.
    /// The increment precedes callbacks; each later callback slot is re-read after earlier effects.
    pub fn deliver_vblank<B: Backend>(
        &mut self,
        backend: &mut B,
        mut observe: impl FnMut(Event),
    ) -> Result<bool, Error<B::Error>> {
        if self.delivery_terminal {
            return Err(Error::DeliveryTerminal);
        }
        let result = (|| {
            let callback = self.callback_5e0f0(0)?;
            if callback == 0 {
                return Ok(false);
            }
            if callback != 0x67610 {
                return Err(Error::UnexpectedCallback {
                    index: 0,
                    address: callback,
                });
            }
            if self.half(0x73988)? == 0 {
                return Ok(false);
            }
            let mask = backend
                .read_half(0, I_MASK)
                .map_err(|error| Error::Backend { pc: 0, error })?;
            if mask & 1 == 0 {
                return Ok(false);
            }
            let counter = self.word(0x755D4)?.wrapping_add(1);
            self.store(0x6763C, 0x755D4, 4, counter, &mut observe)?;
            for index in 0u32..8 {
                let callback = self.callback_vsync(index)?;
                if callback != 0 {
                    backend
                        .invoke_callback(0x67650, callback, self)
                        .map_err(|error| Error::Backend { pc: 0x67650, error })?;
                    observe(Event::Call {
                        pc: 0x67650,
                        kind: CallKind::Callback(callback),
                    });
                }
            }
            Ok(true)
        })();
        if result.is_err() {
            self.delivery_terminal = true;
        }
        result
    }

    pub(crate) fn store_interrupt_active(
        &mut self,
        pc: u32,
        value: u16,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), AccessError> {
        self.store(pc, 0x7398A, 2, u32::from(value), observe)
    }

    fn store(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), AccessError> {
        let (window, index) = window_range(address, width)?;
        let end = index
            .checked_add(usize::from(width))
            .ok_or(AccessError::OutOfRange { address })?;
        let before = self.valid_bytes(address, width);
        let (bytes, valid) = match window {
            Window::Kernel => (&mut self.kernel[..], &mut self.kernel_valid[..]),
            Window::Dispatch => (&mut self.dispatch[..], &mut self.dispatch_valid[..]),
            Window::Vsync => (&mut self.vsync[..], &mut self.vsync_valid[..]),
            Window::Dma => (&mut self.dma[..], &mut self.dma_valid[..]),
        };
        let destination = bytes
            .get_mut(index..end)
            .ok_or(AccessError::OutOfRange { address })?;
        for (byte, value) in destination.iter_mut().zip(value.to_le_bytes()) {
            *byte = value;
        }
        valid
            .get_mut(index..end)
            .ok_or(AccessError::OutOfRange { address })?
            .fill(true);
        observe(Event::Store(Store {
            pc,
            target: match window {
                Window::Kernel => StoreTarget::Kernel,
                Window::Dispatch => StoreTarget::Dispatch,
                Window::Vsync => StoreTarget::Vsync,
                Window::Dma => StoreTarget::Dma,
            },
            address,
            width,
            before,
            after: known_bytes(value, width),
        }));
        Ok(())
    }

    fn opaque_save(
        &mut self,
        pc: u32,
        address: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), AccessError> {
        let (window, index) = window_range(address, 4)?;
        let end = index
            .checked_add(4)
            .ok_or(AccessError::OutOfRange { address })?;
        let valid = match window {
            Window::Kernel => &mut self.kernel_valid[..],
            Window::Dispatch => &mut self.dispatch_valid[..],
            Window::Vsync => &mut self.vsync_valid[..],
            Window::Dma => &mut self.dma_valid[..],
        };
        valid
            .get_mut(index..end)
            .ok_or(AccessError::OutOfRange { address })?
            .fill(false);
        observe(Event::OpaqueSave { pc, address });
        Ok(())
    }

    fn valid_bytes(&self, address: u32, width: u8) -> [Option<u8>; 4] {
        let Ok((window, index)) = window_range(address, width) else {
            return [None; 4];
        };
        let Ok(end) = index.checked_add(usize::from(width)).ok_or(()) else {
            return [None; 4];
        };
        let (bytes, valid) = match window {
            Window::Kernel => (&self.kernel[..], &self.kernel_valid[..]),
            Window::Dispatch => (&self.dispatch[..], &self.dispatch_valid[..]),
            Window::Vsync => (&self.vsync[..], &self.vsync_valid[..]),
            Window::Dma => (&self.dma[..], &self.dma_valid[..]),
        };
        let mut result = [None; 4];
        let Some(source) = bytes.get(index..end) else {
            return result;
        };
        let Some(validity) = valid.get(index..end) else {
            return result;
        };
        for (out, (byte, known)) in result.iter_mut().zip(source.iter().zip(validity)) {
            *out = known.then_some(*byte);
        }
        result
    }
}

fn known_bytes(value: u32, width: u8) -> [Option<u8>; 4] {
    let mut result = [None; 4];
    for (out, byte) in result
        .iter_mut()
        .zip(value.to_le_bytes().into_iter().take(usize::from(width)))
    {
        *out = Some(byte);
    }
    result
}

fn optional_bytes(value: Option<u32>, width: u8) -> [Option<u8>; 4] {
    match value {
        Some(value) => known_bytes(value, width),
        None => [None; 4],
    }
}

fn hardware_half<B: Backend>(
    backend: &mut B,
    pc: u32,
    address: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<B::Error>> {
    let before = backend
        .write_half(pc, address, value)
        .map_err(|error| Error::Backend { pc, error })?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::Hardware,
        address,
        width: 2,
        before: optional_bytes(before.map(u32::from), 2),
        after: known_bytes(u32::from(value), 2),
    }));
    Ok(())
}

fn hardware_word<B: Backend>(
    backend: &mut B,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<B::Error>> {
    let before = backend
        .write_word(pc, address, value)
        .map_err(|error| Error::Backend { pc, error })?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::Hardware,
        address,
        width: 4,
        before: optional_bytes(before, 4),
        after: known_bytes(value, 4),
    }));
    Ok(())
}

fn resource_array<const N: usize>(
    read: &impl Fn(u32) -> Option<u8>,
    address: u32,
) -> Result<[u8; N], ResourceError> {
    let mut out = [0; N];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = read(
            address
                .checked_add(u32::try_from(i).map_err(|_| ResourceError::Truncated)?)
                .ok_or(ResourceError::Truncated)?,
        )
        .ok_or(ResourceError::Truncated)?;
    }
    Ok(out)
}
fn resource_word(read: &impl Fn(u32) -> Option<u8>, address: u32) -> Result<u32, ResourceError> {
    Ok(u32::from_le_bytes(resource_array(read, address)?))
}

fn window_range(address: u32, width: u8) -> Result<(Window, usize), AccessError> {
    if !matches!(width, 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(AccessError::Unaligned { address });
    }
    for (window, base, bytes) in [
        (Window::Kernel, KERNEL_BASE, KERNEL_BYTES),
        (Window::Dispatch, DISPATCH_BASE, DISPATCH_BYTES),
        (Window::Vsync, VSYNC_BASE, VSYNC_BYTES),
        (Window::Dma, DMA_BASE, DMA_BYTES),
    ] {
        let Some(offset) = address.checked_sub(base) else {
            continue;
        };
        let offset = usize::try_from(offset).map_err(|_| AccessError::OutOfRange { address })?;
        let end = offset
            .checked_add(usize::from(width))
            .ok_or(AccessError::OutOfRange { address })?;
        if end <= bytes {
            return Ok((window, offset));
        }
    }
    Err(AccessError::OutOfRange { address })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod validity_tests {
    use super::*;

    #[test]
    fn halfword_validity_does_not_depend_on_adjacent_bytes() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let bytes = hp2_test_data::us_gam().unwrap();
        let mut state = KernelState::from_us_gam(&bytes).unwrap();
        state.kernel_valid[2..4].fill(false);
        state.kernel_valid[0x32..0x34].fill(false);
        assert_eq!(state.half(0x73988), Ok(0));
        assert_eq!(
            state.word(0x73988),
            Err(AccessError::Unknown { address: 0x73988 })
        );
        assert_eq!(state.half(0x739B8), Ok(0));
        assert_eq!(
            state.word(0x739B8),
            Err(AccessError::Unknown { address: 0x739B8 })
        );
        let mut events = Vec::new();
        state
            .store(0x5E17C, 0x739B8, 2, 0x201, &mut |event| events.push(event))
            .unwrap();
        assert_eq!(state.half(0x739B8), Ok(0x201));
        assert_eq!(
            state.word(0x739B8),
            Err(AccessError::Unknown { address: 0x739B8 })
        );
        assert_eq!(
            events,
            [Event::Store(Store {
                pc: 0x5E17C,
                target: StoreTarget::Kernel,
                address: 0x739B8,
                width: 2,
                before: [Some(0), Some(0), None, None],
                after: [Some(1), Some(2), None, None]
            })]
        );
    }
}
