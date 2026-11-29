//! Native `4FC7C` mode-1 driver setup using the actual context, voice and allocator owners.
//!
//! The transfer/SDK calls remain required fallible services. Every partial payload is retained;
//! a helper error cannot be retried on the same driver. No reference state is loaded here.
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError, SpuAllocatorStore};
use crate::sound_voice_init::{SoundVoiceInit, VoiceAccessError, VoiceInitEvent};
use std::fmt;

/// Actual driver prefix access at the constructor's nested `509CC` call.
pub trait DriverAccess {
    /// Driver access failure.
    type Error;
    /// Diagnostic address of the actual allocated driver.
    fn address(&self) -> u32;
    /// Reaching driver word `+8`.
    fn context_address(&self) -> Option<u32>;
    /// Completes the actual driver `+4` pointer store at `4FDCC`.
    fn store_private(&mut self, value: u32) -> Result<Option<u32>, Self::Error>;
}
/// Required external operations in their original order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum PlatformCall {
    /// `4FB60` SPU data fill through the sound transfer service.
    Fill {
        /// Original `a0`.
        address: u32,
        /// Original `a1`.
        bytes: u32,
    },
    /// `668AC` at `4FD94`.
    IrqAddress(u32),
    /// `6610C` at `4FDA0`.
    IrqCallback(u32),
    /// `65FCC` at `4FDA8`.
    IrqEnable(u32),
}
/// Explicit platform/transfer boundary borrowing the same context and constructed voice pool.
pub trait Platform {
    /// Service-specific failure.
    type Error;
    /// Executes a source call and reports all context effects immediately.
    fn call(
        &mut self,
        call: PlatformCall,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}
/// Completed bounded payload mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Original store instruction.
    pub pc: u32,
    /// Diagnostic guest address.
    pub address: u32,
    /// Source width.
    pub width: u8,
    /// Previously known scalar at this width.
    pub previous: Option<u32>,
    /// Completed scalar.
    pub value: u32,
}
/// Source ordered nested effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Actual context mutation.
    Context(ContextInitEvent),
    /// Actual voice mutation.
    Voice(VoiceInitEvent),
    /// Actual CPU allocator action.
    Cpu(SoundAllocatorEvent),
    /// Actual SPU allocator action.
    Spu(SpuAllocatorStore),
    /// Private block or special-record mutation.
    Payload(Store),
    /// Actual caller-owned driver mutation.
    Driver(Store),
    /// Completed nested local/transfer effect from the actual `4FB60` invocation.
    Fill(crate::sound_spu_fill::Event),
    /// Offered platform call, including one which then fails.
    Platform(PlatformCall),
}
/// Checked native partial allocation; bytes not written by source stay unknown.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Payload {
    address: u32,
    bytes: Vec<Option<u8>>,
}
impl Payload {
    fn new(address: u32, size: usize) -> Self {
        Self {
            address,
            bytes: vec![None; size],
        }
    }
    /// Diagnostic allocation address.
    pub const fn address(&self) -> u32 {
        self.address
    }
    /// Current bytes with independent validity.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    /// Aligned read; outer `None` means invalid access, inner `None` unknown bytes.
    pub fn bits(&self, offset: u32, width: u8) -> Option<Option<u32>> {
        let range = range(offset, width, self.bytes.len())?;
        let mut result = 0;
        for (shift, byte) in (0..32).step_by(8).zip(self.bytes.get(range)?) {
            let Some(byte) = byte else { return Some(None) };
            result |= u32::from(*byte) << shift;
        }
        Some(Some(result))
    }
    fn store<D, P>(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<D, P>> {
        if self.address == 0 {
            return Err(Error::NullPayload { pc });
        }
        let address = self.address.wrapping_add(offset);
        if !address.is_multiple_of(u32::from(width.max(1))) {
            return Err(Error::MisalignedPayload { pc, address, width });
        }
        let previous =
            self.bits(offset, width)
                .ok_or(Error::PayloadAccess { pc, offset, width })?;
        let range = range(offset, width, self.bytes.len()).ok_or(Error::PayloadAccess {
            pc,
            offset,
            width,
        })?;
        let bytes = self
            .bytes
            .get_mut(range)
            .ok_or(Error::PayloadAccess { pc, offset, width })?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(value);
        }
        observe(Event::Payload(Store {
            pc,
            address: self.address.wrapping_add(offset),
            width,
            previous,
            value: match width {
                1 => value & 0xFF,
                2 => value & 0xFFFF,
                _ => value,
            },
        }));
        Ok(())
    }
}
/// Retained state for a single driver attempt.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct DriverSetup {
    driver: u32,
    private: Payload,
}
impl DriverSetup {
    /// Actual caller driver's diagnostic address.
    pub const fn driver(&self) -> u32 {
        self.driver
    }
    /// Partially or completely written `0x28` private block.
    pub const fn private(&self) -> &Payload {
        &self.private
    }
}
/// Shared mode-1 setup history; the special record is allocated only by the first source branch.
#[derive(Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Mode1Setup {
    attempts: Vec<DriverSetup>,
    records: Vec<Payload>,
}
impl Mode1Setup {
    /// Creates empty history without fabricating context/voice fields.
    pub const fn new() -> Self {
        Self {
            attempts: Vec::new(),
            records: Vec::new(),
        }
    }
    /// Every actual helper attempt, including terminal failure or null return.
    pub fn attempts(&self) -> &[DriverSetup] {
        &self.attempts
    }
    /// Shared special record created by the first mode-1 helper.
    pub fn record(&self) -> Option<&Payload> {
        self.records.last()
    }
    /// All special-record allocations, including previous reset epochs and failed allocations.
    pub fn records(&self) -> &[Payload] {
        &self.records
    }
    pub(crate) fn special_record_bits(
        &self,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, crate::sound_command_storage::CommandStorageError> {
        use crate::sound_command_storage::{self as storage, CommandStorageError as Error};
        let record = self.record().ok_or(Error::ForeignAddress { pc, address })?;
        let offset = address
            .checked_sub(record.address)
            .filter(|v| *v < 0x4C)
            .ok_or(Error::ForeignAddress { pc, address })?;
        let bytes = record
            .bytes
            .as_slice()
            .try_into()
            .map_err(|_| Error::ForeignAddress { pc, address })?;
        storage::read_bytes::<0x4C>(bytes, pc, address, offset, width)
    }
    pub(crate) fn store_special_record_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<
        crate::sound_command_storage::Store,
        crate::sound_command_storage::CommandStorageError,
    > {
        use crate::sound_command_storage::{self as storage, CommandStorageError as Error};
        let record = self
            .records
            .last_mut()
            .ok_or(Error::ForeignAddress { pc, address })?;
        let offset = address
            .checked_sub(record.address)
            .filter(|v| *v < 0x4C)
            .ok_or(Error::ForeignAddress { pc, address })?;
        let bytes = record
            .bytes
            .as_mut_slice()
            .try_into()
            .map_err(|_| Error::ForeignAddress { pc, address })?;
        storage::write_bytes::<0x4C>(bytes, pc, address, offset, width, value)
    }
    pub(crate) fn private_bits(
        &self,
        driver: u32,
        pointer: u32,
        pc: u32,
        offset: u32,
    ) -> Result<u32, crate::sound_command_storage::CommandStorageError> {
        let payload = &self
            .attempts
            .iter()
            .find(|a| a.driver == driver && a.private.address == pointer)
            .ok_or(
                crate::sound_command_storage::CommandStorageError::ForeignAddress {
                    pc,
                    address: pointer,
                },
            )?
            .private;
        crate::sound_command_storage::read_bytes::<0x28>(
            payload.bytes().try_into().map_err(|_| {
                crate::sound_command_storage::CommandStorageError::ForeignAddress {
                    pc,
                    address: pointer,
                }
            })?,
            pc,
            pointer.wrapping_add(offset),
            offset,
            4,
        )
    }
    pub(crate) fn store_private_bits(
        &mut self,
        driver: u32,
        pointer: u32,
        pc: u32,
        offset: u32,
        value: u32,
    ) -> Result<
        crate::sound_command_storage::Store,
        crate::sound_command_storage::CommandStorageError,
    > {
        let payload = &mut self
            .attempts
            .iter_mut()
            .find(|a| a.driver == driver && a.private.address == pointer)
            .ok_or(
                crate::sound_command_storage::CommandStorageError::ForeignAddress {
                    pc,
                    address: pointer,
                },
            )?
            .private;
        crate::sound_command_storage::write_bytes::<0x28>(
            payload.bytes.as_mut_slice().try_into().map_err(|_| {
                crate::sound_command_storage::CommandStorageError::ForeignAddress {
                    pc,
                    address: pointer,
                }
            })?,
            pc,
            pointer.wrapping_add(offset),
            offset,
            4,
            value,
        )
    }
    /// Executes the helper once for this actual driver, preserving every completed effect.
    pub fn prepare<D: DriverAccess, P: Platform>(
        &mut self,
        driver: &mut D,
        owners: Owners<'_>,
        platform: &mut P,
        mut observe: impl FnMut(Event),
    ) -> Result<u32, Error<D::Error, P::Error>> {
        let Owners {
            context,
            voices,
            cpu,
            spu,
        } = owners;
        if !voices.belongs_to(context.identity()) {
            return Err(Error::ContextMismatch);
        }
        let address = driver.address();
        if self
            .attempts
            .iter()
            .any(|attempt| attempt.driver == address)
        {
            return Err(Error::AlreadyAttempted { driver: address });
        }
        let context_pointer = driver.context_address().ok_or(Error::Missing {
            pc: 0x4FC94,
            offset: 8,
        })?;
        if context_pointer != context.global_context() || context_pointer == 0 {
            return Err(Error::ContextMismatch);
        }
        let private_address =
            cpu.allocate_aligned_observed(0x28, 0x4FC98, &mut |event| observe(Event::Cpu(event)));
        self.attempts.push(DriverSetup {
            driver: address,
            private: Payload::new(private_address, 0x28),
        });
        if private_address == 0 {
            return Ok(0);
        }
        let flags = cword(context, 4, 0x4FCAC)?;
        if flags & 1 == 0 {
            for (pc, offset, value) in [
                (0x4FCCC, 0x44, 0x200),
                (0x4FCD4, 0x48, 0),
                (0x4FCDC, 0x4C, 0x800),
            ] {
                cstore(context, pc, offset, value, &mut observe)?;
            }
            let allocation = spu
                .allocate_4c6bc_observed(0x7D918, 0x800, |store| observe(Event::Spu(store)))
                .map_err(Error::Spu)?;
            cstore(context, 0x4FCE4, 0x50, allocation, &mut observe)?;
            if allocation == 0 {
                return Ok(0);
            }
            let bytes = cword(context, 0x4C, 0x4FCF0)?;
            call(
                platform,
                context,
                voices,
                PlatformCall::Fill {
                    address: allocation,
                    bytes,
                },
                &mut observe,
            )?;
            let record_address = cpu
                .allocate_aligned_observed(0x4C, 0x4FCFC, &mut |event| observe(Event::Cpu(event)));
            self.records.push(Payload::new(record_address, 0x4C));
            cstore(context, 0x4FD0C, 0x40, record_address, &mut observe)?;
            let record = self.records.last_mut().ok_or(Error::MissingRecord)?;
            record.store(0x4FD10, 0x1C, 4, 0, &mut observe)?;
            allocate_voice(context, voices, record, &mut observe)?;
            let node = record.bits(0x10, 4).flatten().ok_or(Error::Missing {
                pc: 0x4FD30,
                offset: 0x10,
            })?;
            let sample = cword(context, 0x50, 0x4FD2C)?;
            set_voice_word(
                voices,
                node,
                0x30,
                sample,
                [0x4DD04, 0x4DD14, 0x4DD18, 0x4DD20],
                0x80,
                &mut observe,
            )?;
            let sample = cword(context, 0x50, 0x4FD40)?;
            set_voice_word(
                voices,
                node,
                0x34,
                sample,
                [0x4DD34, 0x4DD44, 0x4DD48, 0x4DD50],
                0x10000,
                &mut observe,
            )?;
            set_pitch(voices, node, 0x2B11, &mut observe)?;
            set_volume(voices, node, &mut observe)?;
            key_on(context, voices, node, &mut observe)?;
            let irq = cword(context, 0x50, 0x4FD8C)?.wrapping_add(cword(context, 0x44, 0x4FD90)?);
            call(
                platform,
                context,
                voices,
                PlatformCall::IrqAddress(irq),
                &mut observe,
            )?;
            call(
                platform,
                context,
                voices,
                PlatformCall::IrqCallback(0x4D840),
                &mut observe,
            )?;
            call(
                platform,
                context,
                voices,
                PlatformCall::IrqEnable(3),
                &mut observe,
            )?;
            let flags = cword(context, 4, 0x4FDB0)?;
            cstore(context, 0x4FDBC, 4, flags | 1, &mut observe)?;
        }
        let value = cword(context, 0x48, 0x4FDC0)?;
        self.attempts
            .last_mut()
            .ok_or(Error::MissingRecord)?
            .private
            .store(0x4FDC8, 0xC, 4, value, &mut observe)?;
        let previous = driver
            .store_private(private_address)
            .map_err(Error::Driver)?;
        observe(Event::Driver(Store {
            pc: 0x4FDCC,
            address: address.wrapping_add(4),
            width: 4,
            previous,
            value: private_address,
        }));
        Ok(1)
    }
}
/// Actual owners borrowed by the nested constructor helper.
pub struct Owners<'a> {
    /// Same context created by `50104`.
    pub context: &'a mut ContextInitState,
    /// Same voices created by `4D5C0` and filled by SDK reads.
    pub voices: &'a mut SoundVoiceInit,
    /// Same CPU allocator as the outer driver constructor.
    pub cpu: &'a mut SoundInitAllocator,
    /// Same SPU descriptor allocator as the context and SPSX loaders.
    pub spu: &'a mut SpuAllocator,
}
/// Borrows the existing mode-1 owners for the raw native driver's nested constructor call.
/// The outer driver supplies its actual context and CPU allocator; neither is copied here.
pub struct ConstructorService<'a, P> {
    setup: &'a mut Mode1Setup,
    voices: &'a mut SoundVoiceInit,
    spu: &'a mut SpuAllocator,
    platform: &'a mut P,
}
impl<'a, P> ConstructorService<'a, P> {
    /// Connects the actual setup, voice pool, SPU allocator and required platform services.
    pub const fn new(
        setup: &'a mut Mode1Setup,
        voices: &'a mut SoundVoiceInit,
        spu: &'a mut SpuAllocator,
        platform: &'a mut P,
    ) -> Self {
        Self {
            setup,
            voices,
            spu,
            platform,
        }
    }
}
impl<P: Platform> crate::sound_native_driver::Mode1Service for ConstructorService<'_, P> {
    type Error = Error<crate::sound_command_storage::CommandStorageError, P::Error>;
    fn mode1(
        &mut self,
        driver: &mut crate::sound_native_driver::Driver,
        context: &mut ContextInitState,
        cpu: &mut SoundInitAllocator,
        observe: &mut dyn FnMut(crate::sound_native_driver::Event),
    ) -> Result<u32, Self::Error> {
        self.setup.prepare(
            driver,
            Owners {
                context,
                voices: self.voices,
                cpu,
                spu: self.spu,
            },
            self.platform,
            |event| observe(crate::sound_native_driver::Event::Mode1Effect(event)),
        )
    }
}

/// Failure at the first missing source operation; completed state stays in its owner.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<D, P> {
    /// A terminal driver attempt cannot be replayed.
    AlreadyAttempted {
        /// Rejected driver.
        driver: u32,
    },
    /// Driver/context binding is inconsistent.
    ContextMismatch,
    /// Required field lacks reaching bytes.
    Missing {
        /// Source read.
        pc: u32,
        /// Source field offset.
        offset: u32,
    },
    /// Source dereferenced a null allocation.
    NullPayload {
        /// Source store.
        pc: u32,
    },
    /// Source access used an unaligned guest pointer.
    MisalignedPayload {
        /// Source store.
        pc: u32,
        /// Actual target address.
        address: u32,
        /// Access width.
        width: u8,
    },
    /// Bounded payload access was invalid.
    PayloadAccess {
        /// Source store.
        pc: u32,
        /// Payload offset.
        offset: u32,
        /// Source width.
        width: u8,
    },
    /// Internal record owner is absent.
    MissingRecord,
    /// Source list pointer is not in these actual voice/context owners.
    ForeignVoice {
        /// Source access.
        pc: u32,
        /// Rejected pointer.
        address: u32,
    },
    /// Context mutation/read failed.
    Context(ContextInitAccessError),
    /// Voice mutation/read failed.
    Voice(VoiceAccessError),
    /// SPU allocator failed.
    Spu(SpuAllocatorError),
    /// Actual driver mutation failed.
    Driver(D),
    /// Required platform service failed.
    Platform(P),
}
impl<D: fmt::Debug, P: fmt::Debug> fmt::Display for Error<D, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "mode-1 constructor: {self:?}")
    }
}
impl<D: fmt::Debug, P: fmt::Debug> std::error::Error for Error<D, P> {}
fn range(offset: u32, width: u8, length: usize) -> Option<std::ops::Range<usize>> {
    if !matches!(width, 1 | 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return None;
    }
    let start = usize::try_from(offset).ok()?;
    let end = start.checked_add(usize::from(width))?;
    if end > length {
        return None;
    }
    Some(start..end)
}
fn cword<D, P>(context: &ContextInitState, offset: u32, pc: u32) -> Result<u32, Error<D, P>> {
    context
        .context_word(offset)
        .map_err(Error::Context)?
        .ok_or(Error::Missing { pc, offset })
}
fn cstore<D, P>(
    context: &mut ContextInitState,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    context
        .store_context_word(pc, offset, value, &mut |event| {
            observe(Event::Context(event))
        })
        .map_err(Error::Context)
}
fn call<D, P: Platform>(
    platform: &mut P,
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    value: PlatformCall,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P::Error>> {
    observe(Event::Platform(value));
    platform
        .call(value, context, voices, observe)
        .map_err(Error::Platform)
}
fn index<D, P>(voices: &SoundVoiceInit, address: u32, pc: u32) -> Result<usize, Error<D, P>> {
    voices
        .voice_index(address)
        .ok_or(Error::ForeignVoice { pc, address })
}
fn vword<D, P>(
    voices: &SoundVoiceInit,
    address: u32,
    offset: u32,
    width: u8,
    pc: u32,
) -> Result<u32, Error<D, P>> {
    let index = index(voices, address, pc)?;
    voices
        .voices()
        .get(index)
        .and_then(|voice| voice.bits(offset, width))
        .flatten()
        .ok_or(Error::Missing { pc, offset })
}
fn vstore<D, P>(
    voices: &mut SoundVoiceInit,
    address: u32,
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    let index = index(voices, address, pc)?;
    voices
        .store_voice_bits(index, pc, offset, width, value, &mut |event| {
            observe(Event::Voice(event))
        })
        .map_err(Error::Voice)
}
fn link_store<D, P>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    address: u32,
    pc: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    for offset in [8, 0x10, 0x18] {
        if address == context.global_context().wrapping_add(offset) {
            return cstore(context, pc, offset, value, observe);
        }
    }
    vstore(voices, address, pc, 0, 4, value, observe)
}
fn allocate_voice<D, P>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    record: &mut Payload,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    for (pc, offset, width, value) in [
        (0x4DA88, 0x3C, 1, 0xFF),
        (0x4DA8C, 0x3A, 1, 0),
        (0x4DA90, 0x10, 4, 0),
    ] {
        record.store(pc, offset, width, value, observe)?;
    }
    let mut node = cword(context, 8, 0x4DA94)?;
    if node == 0 {
        node = cword(context, 0x10, 0x4DAA4)?;
    }
    if node == 0 {
        return Ok(());
    }
    let next = vword(voices, node, 0, 4, 0x4D2A8)?;
    if next != 0 {
        let previous = vword(voices, node, 4, 4, 0x4D2B8)?;
        vstore(voices, next, 0x4D2C0, 4, 4, previous, observe)?;
    }
    let previous = vword(voices, node, 4, 4, 0x4D2C4)?;
    if previous != 0 {
        let next = vword(voices, node, 0, 4, 0x4D2D4)?;
        link_store(context, voices, previous, 0x4D2DC, next, observe)?;
    }
    // The source helper leaves node next/previous until the following insertion overwrites them.
    let selected = index(voices, node, 0x4D280)?;
    voices.remove_available(selected);
    let old = cword(context, 0x18, 0x4D280)?;
    vstore(
        voices,
        node,
        0x4D284,
        4,
        4,
        context.global_context().wrapping_add(0x18),
        observe,
    )?;
    vstore(voices, node, 0x4D288, 0, 4, old, observe)?;
    let old = cword(context, 0x18, 0x4D28C)?;
    if old != 0 {
        vstore(voices, old, 0x4D29C, 4, 4, node, observe)?;
    }
    cstore(context, 0x4D2A4, 0x18, node, observe)?;
    vstore(voices, node, 0x4DAD8, 8, 4, record.address, observe)?;
    record.store(0x4DADC, 0x10, 4, node, observe)?;
    vstore(voices, node, 0x4DAE4, 0x10, 4, u32::MAX, observe)?;
    let mask = cword(context, 0x20, 0x4DAE8)? | vword(voices, node, 0x14, 4, 0x4DAEC)?;
    cstore(context, 0x4DAF8, 0x20, mask, observe)
}
fn set_voice_word<D, P>(
    voices: &mut SoundVoiceInit,
    node: u32,
    offset: u32,
    value: u32,
    pcs: [u32; 4],
    flag: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    if node == 0 {
        return Ok(());
    }
    let [read, flags_read, store, flags_store] = pcs;
    if vword(voices, node, offset, 4, read)? != value {
        let flags = vword(voices, node, 0x18, 4, flags_read)?;
        vstore(voices, node, store, offset, 4, value, observe)?;
        vstore(voices, node, flags_store, 0x18, 4, flags | flag, observe)?;
    }
    Ok(())
}
fn set_pitch<D, P>(
    voices: &mut SoundVoiceInit,
    node: u32,
    pitch: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    if node == 0 {
        return Ok(());
    }
    let product = u64::from(pitch.wrapping_shl(12)) * u64::from(0xBE37C63Bu32);
    let value = ((product >> 32) as u32) >> 15;
    let old = vword(voices, node, 0x28, 2, 0x4DCC8)?;
    if old != ((value as i16) as i32 as u32) {
        let flags = vword(voices, node, 0x18, 4, 0x4DCE4)?;
        vstore(voices, node, 0x4DCE8, 0x28, 2, value, observe)?;
        vstore(voices, node, 0x4DCF0, 0x18, 4, flags | 0x10, observe)?;
    }
    Ok(())
}
fn set_volume<D, P>(
    voices: &mut SoundVoiceInit,
    node: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    if node == 0 {
        return Ok(());
    }
    for (offset, read, flags_read, store, flags_store, flag) in [
        (0x1C, 0x4DC64, 0x4DC78, 0x4DC7C, 0x4DC84, 1),
        (0x1E, 0x4DC88, 0x4DC9C, 0x4DCA0, 0x4DCA8, 2),
    ] {
        if vword(voices, node, offset, 2, read)? != 0 {
            let flags = vword(voices, node, 0x18, 4, flags_read)?;
            vstore(voices, node, store, offset, 2, 0, observe)?;
            vstore(voices, node, flags_store, 0x18, 4, flags | flag, observe)?;
        }
    }
    Ok(())
}
fn key_on<D, P>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    node: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<D, P>> {
    if node == 0 {
        return Ok(());
    }
    vstore(voices, node, 0x4DBC8, 0x10, 4, 1, observe)?;
    let bit = vword(voices, node, 0x14, 4, 0x4DBCC)?;
    let off = cword(context, 0x28, 0x4DBD0)?;
    if off & bit != 0 {
        cstore(context, 0x4DBE8, 0x28, off & !bit, observe)?;
    }
    let on = cword(context, 0x24, 0x4DBEC)?;
    cstore(context, 0x4DBF8, 0x24, on | bit, observe)
}

impl DriverAccess for crate::sound_init::DriverConstructionPrefix {
    type Error = std::convert::Infallible;
    fn address(&self) -> u32 {
        self.driver_address
    }
    fn context_address(&self) -> Option<u32> {
        self.driver.context_08
    }
    fn store_private(&mut self, value: u32) -> Result<Option<u32>, Self::Error> {
        Ok(self.driver.word_04.replace(value))
    }
}
