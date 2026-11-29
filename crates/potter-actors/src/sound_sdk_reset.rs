//! Source-ordered SDK reset `62A7C -> 6BE90`, with required device and kernel services.
//! No hardware snapshot or implicit successful service is supplied by this component.
use crate::sound_sdk_control::Device;
use crate::sound_sdk_pio::{self as pio, BusyDevice};
use crate::sound_sdk_transfer::{Error as SdkError, SdkTransfer};

const SPU_BASE: u32 = 0x1F80_1C00;
const GLOBALS_BASE: u32 = 0x75A64;
const GLOBALS_BYTES: usize = 0x6C;
const SCRATCH_BASE: u32 = 0x7A90C;
const SCRATCH_BYTES: usize = 0xC;
const BSS_BASE: u32 = 0x8BFF0;
const BSS_BYTES: usize = 0x14;
const SOURCE_ADDRESS: u32 = 0x7A4DC;
const SOURCE_BYTES: usize = 16;

/// Required DMA-control and kernel services used by the original reset sequence.
pub trait ResetDevice: BusyDevice {
    /// Reads the DMA-control word at `6E150`.
    fn read_dma_control(&mut self, pc: u32) -> Result<u32, Self::Error>;
    /// Writes the DMA-control word at `6E15C`.
    fn write_dma_control(&mut self, pc: u32, value: u32) -> Result<(), Self::Error>;
    /// Executes the indirect pre-reset call with the original incoming argument.
    fn call_5dd2c(&mut self, pc: u32, argument: u32) -> Result<(), Self::Error>;
    /// Enters the critical section through `679D8`.
    fn critical_enter_679d8(&mut self, pc: u32) -> Result<(), Self::Error>;
    /// Installs the source handler through `6F51C -> 5DD8C(4, handler)`.
    fn callback_install_6f51c(&mut self, pc: u32, handler: u32) -> Result<(), Self::Error>;
    /// Opens an event through `6F914` and returns the actual backend handle.
    fn open_event_6f914(
        &mut self,
        pc: u32,
        spec: u32,
        size: u32,
        mode: u32,
        flags: u32,
    ) -> Result<u32, Self::Error>;
    /// Enables the previously opened event through `6F924`.
    fn enable_event_6f924(&mut self, pc: u32, handle: u32) -> Result<(), Self::Error>;
    /// Leaves the critical section through `67998`.
    fn critical_exit_67998(&mut self, pc: u32) -> Result<(), Self::Error>;
}

/// One completed RAM, SDK-global or SPU-register store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Original store instruction.
    pub pc: u32,
    /// Actual guest address, including the SPU register base for device stores.
    pub address: u32,
    /// Source width in bytes.
    pub width: u8,
    /// Complete scalar at that width.
    pub value: u32,
}

/// One completed external call boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// DMA-control read returned this word.
    DmaControlRead {
        /// Original read instruction.
        pc: u32,
        /// Returned word.
        value: u32,
    },
    /// DMA-control write completed.
    DmaControlWrite {
        /// Original write instruction.
        pc: u32,
        /// Written word.
        value: u32,
    },
    /// Pre-reset `5DD2C` returned.
    Pre5dd2c {
        /// Original JAL instruction.
        pc: u32,
        /// Original incoming argument.
        argument: u32,
    },
    /// Critical-section entry returned.
    CriticalEnter679d8 {
        /// Original JAL instruction.
        pc: u32,
    },
    /// Handler installation returned.
    CallbackInstall6f51c {
        /// Original JAL instruction.
        pc: u32,
        /// Original handler pointer.
        handler: u32,
    },
    /// Event open returned an actual backend handle.
    OpenEvent6f914 {
        /// Original JAL instruction.
        pc: u32,
        /// Actual handle returned by the backend.
        handle: u32,
    },
    /// Event enable returned.
    EnableEvent6f924 {
        /// Original JAL instruction.
        pc: u32,
        /// Handle supplied by the open operation.
        handle: u32,
    },
    /// Critical-section exit returned.
    CriticalExit67998 {
        /// Original JAL instruction.
        pc: u32,
    },
    /// Actual `6E3B4` programmed transfer returned.
    Pio6e3b4 {
        /// Original JAL instruction.
        pc: u32,
        /// Original source address.
        source: u32,
        /// Original byte count.
        bytes: u32,
    },
    /// One direct `6EAC4` delay returned; nested PIO delays are observed by the device.
    Busy6eac4 {
        /// Caller's JAL instruction.
        pc: u32,
    },
    /// A timeout diagnostic returned and the original path continued.
    Diagnostic {
        /// Original diagnostic call instruction.
        pc: u32,
        /// Original format pointer.
        format: u32,
        /// Original argument pointer.
        argument: u32,
    },
}

/// Reset event emitted only after its store or call completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Completed store.
    Store(Store),
    /// Completed call.
    Call(Call),
}

/// Resource-construction failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResourceError {
    /// A required initialized-data window is unavailable.
    Truncated {
        /// First source address of the window.
        address: u32,
        /// Required byte count.
        bytes: usize,
    },
}

/// Checked ResetState read failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccessError {
    /// Width is unsupported or the address is not aligned to it.
    Unaligned {
        /// Requested address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// No bounded ResetState window contains the complete access.
    OutOfRange {
        /// Requested address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// At least one byte has no reaching writer in this ResetState.
    Unknown {
        /// Requested address.
        address: u32,
        /// Requested width.
        width: u8,
    },
}

/// Reset execution failure with the completed prefix retained.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// A previous stateful reset failed; no stage is silently skipped by a retry.
    Terminal,
    /// Checked ResetState access failed.
    Access(AccessError),
    /// Actual SDK-global access failed.
    Sdk(SdkError),
    /// Actual programmed transfer failed.
    Pio(pio::Error<E>),
    /// Required device or kernel service failed at this source point.
    Device {
        /// Original call/read/write instruction.
        pc: u32,
        /// Backend-specific failure.
        error: E,
    },
}

impl<E> From<AccessError> for Error<E> {
    fn from(error: AccessError) -> Self {
        Self::Access(error)
    }
}

impl<E> From<SdkError> for Error<E> {
    fn from(error: SdkError) -> Self {
        Self::Sdk(error)
    }
}

/// Move-only owner of SDK reset RAM windows and their per-byte validity.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct ResetState {
    globals: [u8; GLOBALS_BYTES],
    globals_valid: [bool; GLOBALS_BYTES],
    scratch: [u8; SCRATCH_BYTES],
    scratch_valid: [bool; SCRATCH_BYTES],
    bss: [u8; BSS_BYTES],
    bss_valid: [bool; BSS_BYTES],
    source: [u8; SOURCE_BYTES],
    control_input: u32,
    terminal: bool,
    context: Option<crate::sound_voice_init::SoundContextIdentity>,
}

#[derive(Clone, Copy)]
enum Window {
    Globals,
    Scratch,
    Bss,
}

impl ResetState {
    /// Loads only source-initialized windows. BSS starts unknown, not zero-filled.
    pub fn from_us_gam(bytes: &[u8]) -> Result<Self, ResourceError> {
        Self::from_reader(|address| bytes.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Loads the same initialized source windows through an executable-specific relocation.
    pub fn from_reader(read: impl Fn(u32) -> Option<u8>) -> Result<Self, ResourceError> {
        let globals = read_resource(&read, GLOBALS_BASE)?;
        let scratch = read_resource(&read, SCRATCH_BASE)?;
        let source = read_resource(&read, SOURCE_ADDRESS)?;
        let control_input = u32::from_le_bytes(read_resource(&read, 0x7A4FC)?);
        Ok(Self {
            globals,
            globals_valid: [true; GLOBALS_BYTES],
            scratch,
            scratch_valid: [true; SCRATCH_BYTES],
            bss: [0; BSS_BYTES],
            bss_valid: [false; BSS_BYTES],
            source,
            control_input,
            terminal: false,
            context: None,
        })
    }

    /// Reads one established little-endian halfword from a bounded SDK window.
    pub fn half(&self, address: u32) -> Result<u16, AccessError> {
        self.read_bits(address, 2).map(|value| value as u16)
    }

    /// Reads one established little-endian word from a bounded SDK window.
    pub fn word(&self, address: u32) -> Result<u32, AccessError> {
        self.read_bits(address, 4)
    }

    /// Reads the source pitch base for a hardware voice index in `0..24`.
    pub fn pitch_base(&self, voice: u32) -> Result<u16, AccessError> {
        let address = 0x75A98u32.wrapping_add(voice.wrapping_mul(2));
        if voice >= 24 {
            return Err(AccessError::OutOfRange { address, width: 2 });
        }
        self.half(address)
    }

    /// Whether a previous stateful reset ended in an error.
    pub const fn is_terminal(&self) -> bool {
        self.terminal
    }

    pub(crate) fn mark_terminal(&mut self) {
        self.terminal = true;
    }

    pub(crate) fn detach_retired(
        &mut self,
        old: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), crate::sound_sdk_transfer::Error> {
        if !old.is_retired() || !self.belongs_to(old.identity()) {
            return Err(crate::sound_sdk_transfer::Error::ForeignContext);
        }
        self.context = None;
        Ok(())
    }
    pub(crate) fn bind_context(
        &mut self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> Result<(), crate::sound_sdk_transfer::Error> {
        if self.context.is_some() {
            return Err(crate::sound_sdk_transfer::Error::ForeignContext);
        }
        self.context = Some(identity.clone());
        Ok(())
    }
    pub(crate) fn belongs_to(
        &self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> bool {
        self.context
            .as_ref()
            .is_some_and(|own| own.same_owner(identity))
    }

    /// Executes `6BE90` and its `6E134` callee on the actual shared SDK transfer owner.
    /// A successful reset may be repeated; a failed stateful run is terminal.
    pub fn reset<D: ResetDevice>(
        &mut self,
        argument: u32,
        sdk: &mut SdkTransfer,
        device: &mut D,
        mut observe: impl FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        if self.terminal {
            return Err(Error::Terminal);
        }
        let result = self.reset_inner(argument, sdk, device, &mut observe);
        if result.is_err() {
            self.terminal = true;
        }
        result
    }

    fn reset_inner<D: ResetDevice>(
        &mut self,
        argument: u32,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        device
            .call_5dd2c(0x6BE9C, argument)
            .map_err(|error| Error::Device { pc: 0x6BE9C, error })?;
        observe(Event::Call(Call::Pre5dd2c {
            pc: 0x6BE9C,
            argument,
        }));
        self.reset_6e134(argument, sdk, device, observe)?;
        if argument == 0 {
            for index in 0u32..24 {
                self.store(
                    0x6BEC0,
                    0x75AC6u32.wrapping_sub(index.wrapping_mul(2)),
                    2,
                    0xC000,
                    observe,
                )?;
            }
        }
        self.reset_6bf78(device, observe)?;
        self.store(0x6BEF0, 0x75A70, 4, 0, observe)?;
        self.store(0x6BEF8, 0x75A74, 4, 0, observe)?;
        self.store(0x6BEFC, 0x75A80, 4, 0, observe)?;
        self.store(0x6BF00, 0x75A84, 2, 0, observe)?;
        self.store(0x6BF04, 0x75A86, 2, 0, observe)?;
        self.store(0x6BF08, 0x75A88, 4, 0, observe)?;
        self.store(0x6BF0C, 0x75A8C, 4, 0, observe)?;
        self.store(0x6BF14, 0x75A78, 4, self.control_input, observe)?;
        write_6e934(device, sdk, 0xD1, self.control_input, 0, &mut *observe)?;
        self.store(0x6BF24, 0x7A90C, 4, 0, observe)?;
        self.store(0x6BF2C, 0x7A910, 4, 0, observe)?;
        self.store(0x6BF34, 0x7A914, 4, 0, observe)?;
        self.store(0x6BF3C, 0x75A6C, 4, 0, observe)?;
        sdk_store(sdk, 0x6BF44, 4, 4, 0, observe)?;
        self.store(0x6BF4C, 0x75A68, 4, 0, observe)?;
        self.store(0x6BF54, 0x75A94, 4, 0, observe)?;
        self.store(0x6BF5C, 0x75A90, 4, 0, observe)?;
        self.store(0x6BF64, 0x75AC8, 4, 0, observe)?;
        Ok(())
    }

    fn reset_6bf78<D: ResetDevice>(
        &mut self,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        if self.word(0x75ACC)? != 0 {
            return Ok(());
        }
        self.store(0x6BF98, 0x75ACC, 4, 1, observe)?;
        device
            .critical_enter_679d8(0x6BF94)
            .map_err(|error| Error::Device { pc: 0x6BF94, error })?;
        observe(Event::Call(Call::CriticalEnter679d8 { pc: 0x6BF94 }));
        device
            .callback_install_6f51c(0x6BFA0, 0x6E574)
            .map_err(|error| Error::Device { pc: 0x6BFA0, error })?;
        observe(Event::Call(Call::CallbackInstall6f51c {
            pc: 0x6BFA0,
            handler: 0x6E574,
        }));
        let handle = device
            .open_event_6f914(0x6BFB8, 0xF000_0009, 0x20, 0x2000, 0)
            .map_err(|error| Error::Device { pc: 0x6BFB8, error })?;
        observe(Event::Call(Call::OpenEvent6f914 {
            pc: 0x6BFB8,
            handle,
        }));
        self.store(0x6BFCC, 0x75A64, 4, handle, observe)?;
        device
            .enable_event_6f924(0x6BFC8, handle)
            .map_err(|error| Error::Device { pc: 0x6BFC8, error })?;
        observe(Event::Call(Call::EnableEvent6f924 {
            pc: 0x6BFC8,
            handle,
        }));
        device
            .critical_exit_67998(0x6BFD0)
            .map_err(|error| Error::Device { pc: 0x6BFD0, error })?;
        observe(Event::Call(Call::CriticalExit67998 { pc: 0x6BFD0 }));
        Ok(())
    }

    fn reset_6e134<D: ResetDevice>(
        &mut self,
        argument: u32,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        let control = device
            .read_dma_control(0x6E150)
            .map_err(|error| Error::Device { pc: 0x6E150, error })?;
        observe(Event::Call(Call::DmaControlRead {
            pc: 0x6E150,
            value: control,
        }));
        let control = control | 0x000B_0000;
        device
            .write_dma_control(0x6E15C, control)
            .map_err(|error| Error::Device { pc: 0x6E15C, error })?;
        observe(Event::Call(Call::DmaControlWrite {
            pc: 0x6E15C,
            value: control,
        }));
        sdk_store(sdk, 0x6E16C, 4, 4, 0, observe)?;
        sdk_store(sdk, 0x6E174, 8, 4, 0, observe)?;
        sdk_store(sdk, 0x6E17C, 0, 2, 0, observe)?;
        device_store(device, 0x6E180, 0x180, 0, observe)?;
        device_store(device, 0x6E184, 0x182, 0, observe)?;
        device_store(device, 0x6E18C, 0x1AA, 0, observe)?;
        busy(device, 0x6E188, observe)?;
        device_store(device, 0x6E19C, 0x180, 0, observe)?;
        device_store(device, 0x6E1A0, 0x182, 0, observe)?;
        self.poll_initial_status(device, observe)?;
        sdk_store(sdk, 0x6E218, 0x0C, 4, 2, observe)?;
        sdk_store(sdk, 0x6E224, 0x10, 4, 3, observe)?;
        sdk_store(sdk, 0x6E230, 0x14, 4, 8, observe)?;
        sdk_store(sdk, 0x6E23C, 0x18, 4, 7, observe)?;
        device_store(device, 0x6E24C, 0x1AC, 4, observe)?;
        device_store(device, 0x6E254, 0x184, 0, observe)?;
        device_store(device, 0x6E258, 0x186, 0, observe)?;
        device_store(device, 0x6E25C, 0x18C, 0xFFFF, observe)?;
        device_store(device, 0x6E260, 0x18E, 0xFFFF, observe)?;
        device_store(device, 0x6E264, 0x198, 0, observe)?;
        device_store(device, 0x6E268, 0x19A, 0, observe)?;
        for index in 0u32..10 {
            self.store(
                0x6E26C,
                BSS_BASE.wrapping_add(index.wrapping_mul(2)),
                2,
                0,
                observe,
            )?;
        }
        if argument != 0 {
            return self.finish_6e134(sdk, device, observe);
        }
        sdk_store(sdk, 0x6E2A0, 0, 2, 0x200, observe)?;
        for (pc, offset) in [
            (0x6E2A4, 0x190),
            (0x6E2A8, 0x192),
            (0x6E2AC, 0x194),
            (0x6E2B0, 0x196),
            (0x6E2B4, 0x1B0),
            (0x6E2B8, 0x1B2),
            (0x6E2BC, 0x1B4),
            (0x6E2C0, 0x1B6),
        ] {
            device_store(device, pc, offset, 0, observe)?;
        }
        pio::write(sdk, device, SOURCE_ADDRESS, &self.source, 16).map_err(Error::Pio)?;
        observe(Event::Call(Call::Pio6e3b4 {
            pc: 0x6E2C4,
            source: SOURCE_ADDRESS,
            bytes: 16,
        }));
        for voice in 0u32..24 {
            let base = voice.wrapping_mul(16);
            device_store(device, 0x6E2E4, base, 0, observe)?;
            device_store(device, 0x6E2E8, base.wrapping_add(2), 0, observe)?;
            device_store(device, 0x6E2EC, base.wrapping_add(4), 0x3FFF, observe)?;
            device_store(device, 0x6E2F0, base.wrapping_add(6), 0x200, observe)?;
            device_store(device, 0x6E2F4, base.wrapping_add(8), 0, observe)?;
            device_store(device, 0x6E2F8, base.wrapping_add(0xA), 0, observe)?;
        }
        device_store(device, 0x6E31C, 0x188, 0xFFFF, observe)?;
        device_store(device, 0x6E324, 0x18A, 0x00FF, observe)?;
        for pc in [0x6E320, 0x6E328, 0x6E330, 0x6E338] {
            busy(device, pc, observe)?;
        }
        device_store(device, 0x6E34C, 0x18C, 0xFFFF, observe)?;
        device_store(device, 0x6E354, 0x18E, 0x00FF, observe)?;
        for pc in [0x6E350, 0x6E358, 0x6E360, 0x6E368] {
            busy(device, pc, observe)?;
        }
        self.finish_6e134(sdk, device, observe)
    }

    fn finish_6e134<D: ResetDevice>(
        &mut self,
        sdk: &mut SdkTransfer,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        sdk_store(sdk, 0x6E384, 0x1C, 4, 1, observe)?;
        device_store(device, 0x6E38C, 0x1AA, 0xC000, observe)?;
        sdk_store(sdk, 0x6E394, 0x20, 4, 0, observe)?;
        sdk_store(sdk, 0x6E39C, 0x24, 4, 0, observe)?;
        Ok(())
    }

    fn poll_initial_status<D: ResetDevice>(
        &mut self,
        device: &mut D,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D::Error>> {
        let mut status = device
            .read_half_masked(0x6E1A4, 0x1AE, 0x7FF)
            .map_err(|error| Error::Device { pc: 0x6E1A4, error })?;
        let mut count = 1u32;
        while status != 0 {
            if count >= 0xF01 {
                device
                    .diagnostic(0x6E1D4, 0x7C8C8, 0x7C8D8)
                    .map_err(|error| Error::Device { pc: 0x6E1D4, error })?;
                observe(Event::Call(Call::Diagnostic {
                    pc: 0x6E1D4,
                    format: 0x7C8C8,
                    argument: 0x7C8D8,
                }));
                return Ok(());
            }
            status = device
                .read_half_masked(0x6E1F0, 0x1AE, 0x7FF)
                .map_err(|error| Error::Device { pc: 0x6E1F0, error })?;
            count = count.wrapping_add(1);
        }
        Ok(())
    }

    pub(crate) fn store(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), AccessError> {
        let (window, index) = window_range(address, width)?;
        let width_usize = usize::from(width);
        let end = index
            .checked_add(width_usize)
            .ok_or(AccessError::OutOfRange { address, width })?;
        let (bytes, valid) = match window {
            Window::Globals => (&mut self.globals[..], &mut self.globals_valid[..]),
            Window::Scratch => (&mut self.scratch[..], &mut self.scratch_valid[..]),
            Window::Bss => (&mut self.bss[..], &mut self.bss_valid[..]),
        };
        let destination = bytes
            .get_mut(index..end)
            .ok_or(AccessError::OutOfRange { address, width })?;
        let established = valid
            .get_mut(index..end)
            .ok_or(AccessError::OutOfRange { address, width })?;
        for (byte, source) in destination.iter_mut().zip(value.to_le_bytes()) {
            *byte = source;
        }
        established.fill(true);
        observe(Event::Store(Store {
            pc,
            address,
            width,
            value: if width == 2 { value & 0xFFFF } else { value },
        }));
        Ok(())
    }

    fn read_bits(&self, address: u32, width: u8) -> Result<u32, AccessError> {
        let (window, index) = window_range(address, width)?;
        let end = index
            .checked_add(usize::from(width))
            .ok_or(AccessError::OutOfRange { address, width })?;
        let (bytes, valid) = match window {
            Window::Globals => (&self.globals[..], &self.globals_valid[..]),
            Window::Scratch => (&self.scratch[..], &self.scratch_valid[..]),
            Window::Bss => (&self.bss[..], &self.bss_valid[..]),
        };
        let valid = valid
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address, width })?;
        if valid.iter().any(|known| !known) {
            return Err(AccessError::Unknown { address, width });
        }
        let bytes = bytes
            .get(index..end)
            .ok_or(AccessError::OutOfRange { address, width })?;
        let mut result = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            result |= u32::from(*byte) << shift;
        }
        Ok(result)
    }
}

fn read_resource<const N: usize>(
    read: &impl Fn(u32) -> Option<u8>,
    address: u32,
) -> Result<[u8; N], ResourceError> {
    let mut bytes = [0; N];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = read(address.wrapping_add(i as u32))
            .ok_or(ResourceError::Truncated { address, bytes: N })?;
    }
    Ok(bytes)
}

fn window_range(address: u32, width: u8) -> Result<(Window, usize), AccessError> {
    if !matches!(width, 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(AccessError::Unaligned { address, width });
    }
    for (window, base, bytes) in [
        (Window::Globals, GLOBALS_BASE, GLOBALS_BYTES),
        (Window::Scratch, SCRATCH_BASE, SCRATCH_BYTES),
        (Window::Bss, BSS_BASE, BSS_BYTES),
    ] {
        let Some(offset) = address.checked_sub(base) else {
            continue;
        };
        let offset =
            usize::try_from(offset).map_err(|_| AccessError::OutOfRange { address, width })?;
        let end = offset
            .checked_add(usize::from(width))
            .ok_or(AccessError::OutOfRange { address, width })?;
        if end <= bytes {
            return Ok((window, offset));
        }
    }
    Err(AccessError::OutOfRange { address, width })
}

/// Executes the direct register write `6E934`; no opaque backend completion is implied.
pub fn write_6e934<D: Device>(
    device: &mut D,
    sdk: &SdkTransfer,
    arg0: u32,
    arg1: u32,
    arg2: u32,
    mut observe: impl FnMut(Event),
) -> Result<(), Error<D::Error>> {
    let offset = arg0.wrapping_shl(1);
    if arg2 == 0 {
        device_store(device, 0x6E950, offset, arg1 as u16, &mut observe)
    } else {
        let shift = sdk.word(0x10)? & 31;
        device_store(
            device,
            0x6E96C,
            offset,
            arg1.wrapping_shr(shift) as u16,
            &mut observe,
        )
    }
}

fn sdk_store(
    sdk: &mut SdkTransfer,
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), SdkError> {
    sdk.store(pc, offset, width, value, &mut |store| {
        observe(Event::Store(Store {
            pc: store.pc,
            address: store.address,
            width: store.width,
            value: store.value,
        }));
    })
}

fn device_store<D: Device>(
    device: &mut D,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D::Error>> {
    device
        .write_half(pc, offset, value)
        .map_err(|error| Error::Device { pc, error })?;
    observe(Event::Store(Store {
        pc,
        address: SPU_BASE.wrapping_add(offset),
        width: 2,
        value: u32::from(value),
    }));
    Ok(())
}

fn busy<D: ResetDevice>(
    device: &mut D,
    pc: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D::Error>> {
    device
        .busy_6eac4(pc)
        .map_err(|error| Error::Device { pc, error })?;
    observe(Event::Call(Call::Busy6eac4 { pc }));
    Ok(())
}
