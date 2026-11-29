//! Source-ordered native `4D5C0..4D78C` voice/context initialization.
//!
//! The same borrowed context performs context stores; this module owns only voice nodes and the
//! second 64-block command pool. Hardware operations are explicit fallible calls, not audio output.

use std::fmt;
use std::rc::Rc;

use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};

/// Bytes in one original voice node.
pub const VOICE_BYTES: u32 = 0x54;
/// Words in one original voice node.
pub const VOICE_WORDS: usize = VOICE_BYTES as usize / 4;
/// Bytes in one second-pool command block.
pub const COMMAND_BYTES: u32 = 0x1C;
/// Words in one second-pool command block.
pub const COMMAND_WORDS: usize = COMMAND_BYTES as usize / 4;
/// Number of second-pool command blocks.
pub const COMMAND_COUNT: usize = 64;
/// Byte request for the second command pool.
pub const COMMAND_STORAGE_BYTES: u32 = 0x700;
/// SPU allocator descriptor passed to external `4C738`.
pub const SPU_DESCRIPTOR_ADDRESS: u32 = 0x0007_D918;
/// Hardware callback passed to external `666CC`.
pub const HARDWARE_CALLBACK: u32 = 0x0004_CA2C;

/// Opaque lifetime identity of a native sound context, independent of guest coordinates.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub(crate) struct SoundContextIdentity(Rc<()>);
impl SoundContextIdentity {
    pub(crate) fn new() -> Self {
        Self(Rc::new(()))
    }
    /// Tests native ownership, including contexts allocated at identical guest addresses.
    pub(crate) fn same_owner(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
impl PartialEq for SoundContextIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.same_owner(other)
    }
}
impl Eq for SoundContextIdentity {}

/// Borrowed access to the one integrating context owner.
pub trait ContextAccess {
    /// Actual native constructor state, absent for standalone component providers.
    fn native_state(&mut self) -> Option<&mut crate::sound_context_init::ContextInitState> {
        None
    }

    /// Context access failure.
    type Error;

    /// Nonnull diagnostic guest base of the allocated context.
    fn context_base(&self) -> u32;

    /// Reads an aligned context word; `None` means its bytes are unknown.
    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error>;

    /// Completes one source store and reports it only after mutation.
    fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(VoiceInitEvent),
    ) -> Result<(), Self::Error>;
}

/// Typed destination of a completed store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum VoiceInitStoreTarget {
    /// Borrowed context field.
    Context {
        /// Byte offset in the context.
        offset: u32,
    },
    /// Owned voice-node field.
    Voice {
        /// Native voice index.
        index: usize,
        /// Byte offset in the node.
        offset: u32,
    },
    /// Owned second-pool command field.
    Command {
        /// Native command index.
        index: usize,
        /// Byte offset in the block.
        offset: u32,
    },
}

/// One completed source store, including delay-slot stores.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct VoiceInitStore {
    /// Original storing instruction PC.
    pub pc: u32,
    /// Typed destination.
    pub target: VoiceInitStoreTarget,
    /// Wrapping diagnostic guest address.
    pub address: u32,
    /// Width in bytes: two or four in this helper.
    pub width: u8,
    /// Previous full word, or `None` for previously unknown bytes.
    pub previous: Option<u32>,
    /// Stored value in the low `width` bytes.
    pub value: u32,
}

/// Borrowed native payload at an SDK boundary. `6696C` reads hardware and writes voice fields;
/// callers must report those writes through this checked view, preserving partial validity.
pub struct VoiceServicePayload<'a> {
    voices: &'a mut [VoiceNode],
    commands: &'a [VoiceCommand],
    observe: &'a mut dyn FnMut(VoiceInitEvent),
    context_store: Option<&'a mut ContextStoreFn<'a>>,
    context_base: Option<u32>,
}
type ContextStoreFn<'a> = dyn FnMut(u32, u32, u8, u32, &mut dyn FnMut(VoiceInitEvent)) -> Result<(), VoiceAccessError>
    + 'a;
impl VoiceServicePayload<'_> {
    /// Diagnostic address of the same borrowed context, absent for standalone voice views.
    pub const fn context_base(&self) -> Option<u32> {
        self.context_base
    }

    /// Completes a nested SDK write in the same context borrowed by the constructor.
    /// Standalone voice-only views have no context-write capability.
    pub fn store_context(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), VoiceAccessError> {
        self.context_store
            .as_mut()
            .ok_or(VoiceAccessError::ContextUnavailable)?(
            pc, offset, width, value, self.observe
        )
    }

    /// Current voice bytes, including the completed service prefix.
    pub fn voices(&self) -> &[VoiceNode] {
        self.voices
    }
    /// Current second-pool command storage.
    pub const fn commands(&self) -> &[VoiceCommand] {
        self.commands
    }
    /// Completes a bounded service write and emits it immediately after mutation.
    pub fn store_voice(
        &mut self,
        index: usize,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), VoiceAccessError> {
        let voice = self
            .voices
            .get_mut(index)
            .ok_or(VoiceAccessError::InvalidIndex { index })?;
        if !voice
            .guest_base
            .wrapping_add(offset)
            .is_multiple_of(u32::from(width.max(1)))
        {
            return Err(VoiceAccessError::MisalignedPointer {
                address: voice.guest_base.wrapping_add(offset),
                width,
            });
        }
        let previous = voice
            .bits(offset, width)
            .ok_or(VoiceAccessError::InvalidOffset { offset, width })?;
        voice.write_bits(offset, width, value)?;
        (self.observe)(VoiceInitEvent::Store(VoiceInitStore {
            pc,
            target: VoiceInitStoreTarget::Voice { index, offset },
            address: voice.guest_base.wrapping_add(offset),
            width,
            previous,
            value: mask_value(value, width),
        }));
        Ok(())
    }
}
/// Checked access to the native voice payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceAccessError {
    /// This view was constructed without an actual context owner.
    ContextUnavailable,
    /// The integrating context rejected a write; its original error is retained by the caller.
    ContextWriteRejected {
        /// Source instruction at the failed access.
        pc: u32,
    },
    /// Actual pointer is not aligned for the source width.
    MisalignedPointer {
        /// Rejected address.
        address: u32,
        /// Source width.
        width: u8,
    },
    /// Index is outside this owner's allocated nodes.
    InvalidIndex {
        /// Rejected index.
        index: usize,
    },
    /// Width, alignment or range is invalid for one node.
    InvalidOffset {
        /// Rejected node offset.
        offset: u32,
        /// Requested access width.
        width: u8,
    },
}
impl fmt::Display for VoiceAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sound voice access: {self:?}")
    }
}
impl std::error::Error for VoiceAccessError {}

/// Structured external call and its established arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum VoiceServiceCall {
    /// `664EC(0, 0x00FFFFFF)` at `4D5F0`.
    Reset664EC {
        /// Original `a0`.
        first: u32,
        /// Original `a1`.
        second: u32,
    },
    /// `60EBC(0)` at `4D5F8`.
    Init60EBC {
        /// Original `a0`.
        value: u32,
    },
    /// `6696C(voice+0x14)` at `4D66C`.
    Voice6696C {
        /// Native voice index.
        index: usize,
        /// Original `a0`.
        address: u32,
    },
    /// `6614C(context+0x54)` at `4D6B0`.
    Init6614C {
        /// Original `a0`.
        address: u32,
        /// Typed descriptor fields completed before the call.
        descriptor: VoiceDescriptor,
    },
    /// `65F9C(0, 0)` at `4D714`.
    Reset65F9C {
        /// Original `a0`.
        first: u32,
        /// Original `a1`.
        second: u32,
    },
    /// `667BC(1)` at `4D71C`.
    Set667BC {
        /// Original `a0`.
        value: u32,
    },
    /// `66D5C(1)` at `4D724`.
    Set66D5C {
        /// Original `a0`.
        value: u32,
    },
    /// External descriptor service `4C738(0x7D918, 1)` at `4D734`.
    Descriptor4C738 {
        /// Original `a0`.
        descriptor: u32,
        /// Original `a1`.
        argument: u32,
    },
    /// `65A4C(context+0x7C)` at `4D744`, after the delay store of `0x1F`.
    Mask65A4C {
        /// Original `a0`.
        address: u32,
        /// Value already stored through `a0`.
        value: u32,
    },
    /// `666CC(0x4CA2C)` at `4D754`, after the delay clear of context `+0x7C`.
    Callback666CC {
        /// Original `a0`.
        callback: u32,
    },
}

/// Fallible hardware boundary; there is no default-success implementation.
pub trait VoiceInitService {
    /// Optional native physical wait while voices are under construction.
    fn context_wait(
        &mut self,
        _: &mut crate::sound_context_init::ContextInitState,
        _: u32,
    ) -> Option<Result<(), Self::Error>> {
        None
    }

    /// Service-specific terminal error.
    type Error;

    /// Executes one call against the same bounded native payload owner.
    fn call(
        &mut self,
        call: VoiceServiceCall,
        payload: VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error>;
}

/// Ordered constructor diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum VoiceInitEvent {
    /// Actual shared allocator event.
    Allocator(SoundAllocatorEvent),
    /// Completed context, voice or command store.
    Store(VoiceInitStore),
    /// Hardware call offered to the explicit service, including a call that then fails.
    Service(VoiceServiceCall),
}

/// Partial voice node; untouched bytes remain unknown.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct VoiceNode {
    guest_base: u32,
    bytes: [Option<u8>; VOICE_BYTES as usize],
}

impl VoiceNode {
    fn unknown(guest_base: u32) -> Self {
        Self {
            guest_base,
            bytes: [None; VOICE_BYTES as usize],
        }
    }

    /// Wrapping diagnostic node address.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// All 21 words; a partially written word remains unknown in this projection.
    pub fn words(&self) -> [Option<u32>; VOICE_WORDS] {
        std::array::from_fn(|index| self.word((index as u32).wrapping_mul(4)).flatten())
    }
    /// Every payload byte with independent validity.
    pub const fn bytes(&self) -> &[Option<u8>; VOICE_BYTES as usize] {
        &self.bytes
    }
    /// Reads one aligned word.
    pub fn word(&self, offset: u32) -> Option<Option<u32>> {
        self.bits(offset, 4)
    }
    /// Reads an aligned byte, halfword or word; outer `None` means invalid access.
    pub fn bits(&self, offset: u32, width: u8) -> Option<Option<u32>> {
        let range = voice_range(offset, width)?;
        let mut result = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(self.bytes.get(range)?) {
            let Some(byte) = byte else { return Some(None) };
            result |= u32::from(*byte) << shift;
        }
        Some(Some(result))
    }
    fn write_bits(&mut self, offset: u32, width: u8, value: u32) -> Result<(), VoiceAccessError> {
        let address = self.guest_base.wrapping_add(offset);
        if !address.is_multiple_of(u32::from(width.max(1))) {
            return Err(VoiceAccessError::MisalignedPointer { address, width });
        }
        let range =
            voice_range(offset, width).ok_or(VoiceAccessError::InvalidOffset { offset, width })?;
        let bytes = self
            .bytes
            .get_mut(range)
            .ok_or(VoiceAccessError::InvalidOffset { offset, width })?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(value);
        }
        Ok(())
    }
}

/// Partial second-pool command block.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct VoiceCommand {
    guest_base: u32,
    words: [Option<u32>; COMMAND_WORDS],
}

impl VoiceCommand {
    fn unknown(guest_base: u32) -> Self {
        Self {
            guest_base,
            words: [None; COMMAND_WORDS],
        }
    }

    /// Wrapping diagnostic block address.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// All seven words with independent validity.
    pub const fn words(&self) -> &[Option<u32>; COMMAND_WORDS] {
        &self.words
    }

    /// Reads one aligned word.
    pub fn word(&self, offset: u32) -> Option<Option<u32>> {
        word_index(offset, COMMAND_BYTES).and_then(|index| self.words.get(index).copied())
    }
}

/// Typed `context+0x54` descriptor passed to `6614C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct VoiceDescriptor {
    /// Word `+0x54`.
    pub word_54: u32,
    /// Halfword `+0x58`.
    pub half_58: u16,
    /// Halfword `+0x5A`.
    pub half_5a: u16,
    /// Word `+0x68`.
    pub word_68: u32,
    /// Word `+0x6C`.
    pub word_6c: u32,
}

/// Move-only owner of voice nodes, available-list order and second-pool commands.
#[derive(Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SoundVoiceInit {
    context_identity: Option<SoundContextIdentity>,
    voices: Vec<VoiceNode>,
    available: Vec<usize>,
    commands: Vec<VoiceCommand>,
}

impl SoundVoiceInit {
    /// Constructs the helper against the integrating context and shared CPU allocator.
    pub fn construct<C, S>(
        context: &mut C,
        voice_count_word: u32,
        allocator: &mut SoundInitAllocator,
        service: &mut S,
    ) -> Result<VoiceInitReport, VoiceInitFailure<C::Error, S::Error>>
    where
        C: ContextAccess,
        S: VoiceInitService,
    {
        Self::construct_observed(context, voice_count_word, allocator, service, |_| {})
    }

    /// Constructs against the same owners and reports events immediately in source order.
    /// The caller owns the terminal/retry policy for the enclosing context constructor.
    pub fn construct_observed<C, S>(
        context: &mut C,
        voice_count_word: u32,
        allocator: &mut SoundInitAllocator,
        service: &mut S,
        mut observe_event: impl FnMut(VoiceInitEvent),
    ) -> Result<VoiceInitReport, VoiceInitFailure<C::Error, S::Error>>
    where
        C: ContextAccess,
        S: VoiceInitService,
    {
        let mut state = Self::default();
        let mut events = Vec::new();
        let result = (|| {
            let mut observe = |event| {
                events.push(event);
                observe_event(event);
            };
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Reset664EC {
                    first: 0,
                    second: 0x00FF_FFFF,
                },
                context,
                &mut observe,
            )?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Init60EBC { value: 0 },
                context,
                &mut observe,
            )?;
            for (pc, offset) in [
                (0x4D604, 0x00),
                (0x4D608, 0x04),
                (0x4D60C, 0x40),
                (0x4D610, 0x0C),
                (0x4D614, 0x08),
                (0x4D618, 0x14),
                (0x4D61C, 0x10),
                (0x4D620, 0x1C),
                (0x4D624, 0x18),
            ] {
                context_store(context, pc, offset, 4, 0, &mut observe)?;
            }

            let voice_base = allocator.allocate_aligned_observed(
                voice_count_word.wrapping_mul(VOICE_BYTES),
                0x4D638,
                &mut |event| observe(VoiceInitEvent::Allocator(event)),
            );
            let voice_count = voice_count_word as i32;
            if voice_count > 0 {
                if voice_base == 0 {
                    return Err(VoiceInitError::NullVoiceAllocation);
                }
                let count =
                    usize::try_from(voice_count).map_err(|_| VoiceInitError::HostAllocation {
                        what: "voice count",
                    })?;
                state
                    .voices
                    .try_reserve_exact(count)
                    .map_err(|_| VoiceInitError::HostAllocation { what: "voices" })?;
                state
                    .available
                    .try_reserve_exact(count)
                    .map_err(|_| VoiceInitError::HostAllocation { what: "voice list" })?;
                for index in 0..count {
                    let index_u32 =
                        u32::try_from(index).map_err(|_| VoiceInitError::HostAllocation {
                            what: "voice index",
                        })?;
                    let base = voice_base.wrapping_add(index_u32.wrapping_mul(VOICE_BYTES));
                    state.voices.push(VoiceNode::unknown(base));
                    voice_store(&mut state, index, 0x4D660, 8, 0, &mut observe)?;
                    voice_store(&mut state, index, 0x4D664, 0x0C, index_u32, &mut observe)?;
                    voice_store(
                        &mut state,
                        index,
                        0x4D668,
                        0x14,
                        1u32.wrapping_shl(index_u32 & 31),
                        &mut observe,
                    )?;
                    voice_store(&mut state, index, 0x4D670, 0x18, 0x0003_FFFF, &mut observe)?;
                    call_service(
                        service,
                        &mut state,
                        VoiceServiceCall::Voice6696C {
                            index,
                            address: base.wrapping_add(0x14),
                        },
                        context,
                        &mut observe,
                    )?;
                    voice_store(&mut state, index, 0x4D680, 0x18, 0, &mut observe)?;

                    let old_head = context
                        .read_word(8)
                        .map_err(VoiceInitError::<C::Error, S::Error>::Context)?
                        .ok_or(VoiceInitError::UnknownContextWord { offset: 8 })?;
                    voice_store(
                        &mut state,
                        index,
                        0x4D284,
                        4,
                        context.context_base().wrapping_add(8),
                        &mut observe,
                    )?;
                    voice_store(&mut state, index, 0x4D288, 0, old_head, &mut observe)?;
                    if old_head != 0 {
                        let old_index = state
                            .voices
                            .iter()
                            .position(|voice| voice.guest_base == old_head)
                            .ok_or(VoiceInitError::VoiceListHeadMismatch {
                                expected: state.available.first().copied(),
                                actual: old_head,
                            })?;
                        voice_store(&mut state, old_index, 0x4D29C, 4, base, &mut observe)?;
                    }
                    context_store(context, 0x4D2A4, 8, 4, base, &mut observe)?;
                    state.available.insert(0, index);
                }
            }

            context_store(context, 0x4D69C, 0x54, 4, 0x303, &mut observe)?;
            context_store(context, 0x4D6A4, 0x5A, 2, 0x3FFF, &mut observe)?;
            context_store(context, 0x4D6A8, 0x58, 2, 0x3FFF, &mut observe)?;
            context_store(context, 0x4D6AC, 0x6C, 4, 0, &mut observe)?;
            context_store(context, 0x4D6B4, 0x68, 4, 0, &mut observe)?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Init6614C {
                    address: context.context_base().wrapping_add(0x54),
                    descriptor: VoiceDescriptor {
                        word_54: 0x303,
                        half_58: 0x3FFF,
                        half_5a: 0x3FFF,
                        word_68: 0,
                        word_6c: 0,
                    },
                },
                context,
                &mut observe,
            )?;

            let command_base =
                allocator.allocate_aligned_observed(COMMAND_STORAGE_BYTES, 0x4D6B8, &mut |event| {
                    observe(VoiceInitEvent::Allocator(event))
                });
            if command_base != 0 {
                state
                    .commands
                    .try_reserve_exact(COMMAND_COUNT)
                    .map_err(|_| VoiceInitError::HostAllocation { what: "commands" })?;
                for index in 0..COMMAND_COUNT {
                    let offset = u32::try_from(index)
                        .ok()
                        .and_then(|index| index.checked_mul(COMMAND_BYTES))
                        .ok_or(VoiceInitError::HostAllocation {
                            what: "command index",
                        })?;
                    state
                        .commands
                        .push(VoiceCommand::unknown(command_base.wrapping_add(offset)));
                }
            }
            context_store(context, 0x4D6D4, 0x38, 4, command_base, &mut observe)?;
            context_store(context, 0x4D6D8, 0x3C, 4, command_base, &mut observe)?;
            context_store(context, 0x4D6DC, 0x34, 4, 0, &mut observe)?;
            context_store(context, 0x4D6E0, 0x30, 4, 0, &mut observe)?;
            if command_base == 0 {
                return Err(VoiceInitError::NullCommandAllocation);
            }
            for index in 0..COMMAND_COUNT {
                let next = if index + 1 == COMMAND_COUNT {
                    command_base
                } else {
                    state
                        .commands
                        .get(index + 1)
                        .map(VoiceCommand::guest_base)
                        .ok_or(VoiceInitError::HostAllocation {
                            what: "command link",
                        })?
                };
                command_store(&mut state, index, 0x4D6E8, 0x18, 0, &mut observe)?;
                command_store(&mut state, index, 0x4D6F0, 4, 0, &mut observe)?;
                command_store(&mut state, index, 0x4D6F8, 0, next, &mut observe)?;
            }

            call_service(
                service,
                &mut state,
                VoiceServiceCall::Reset65F9C {
                    first: 0,
                    second: 0,
                },
                context,
                &mut observe,
            )?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Set667BC { value: 1 },
                context,
                &mut observe,
            )?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Set66D5C { value: 1 },
                context,
                &mut observe,
            )?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Descriptor4C738 {
                    descriptor: SPU_DESCRIPTOR_ADDRESS,
                    argument: 1,
                },
                context,
                &mut observe,
            )?;
            context_store(context, 0x4D748, 0x7C, 4, 0x1F, &mut observe)?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Mask65A4C {
                    address: context.context_base().wrapping_add(0x7C),
                    value: 0x1F,
                },
                context,
                &mut observe,
            )?;
            context_store(context, 0x4D758, 0x7C, 4, 0, &mut observe)?;
            call_service(
                service,
                &mut state,
                VoiceServiceCall::Callback666CC {
                    callback: HARDWARE_CALLBACK,
                },
                context,
                &mut observe,
            )?;
            for (pc, offset) in [
                (0x4D75C, 0x20),
                (0x4D760, 0x24),
                (0x4D764, 0x28),
                (0x4D768, 0x2C),
            ] {
                context_store(context, pc, offset, 4, 0, &mut observe)?;
            }
            Ok((voice_base, command_base))
        })();
        match result {
            Ok((voice_base, command_base)) => Ok(VoiceInitReport {
                state,
                voice_base,
                command_base,
                events,
            }),
            Err(error) => Err(VoiceInitFailure {
                error,
                state: Box::new(state),
                prefix: VoiceInitPrefix { events },
            }),
        }
    }

    /// Owned voice nodes in allocation order.
    pub fn voices(&self) -> &[VoiceNode] {
        &self.voices
    }

    /// Available-list order; index zero is the context `+8` head.
    pub fn available(&self) -> &[usize] {
        &self.available
    }

    /// Resolves a nonnull source pointer only within these allocated voice nodes.
    pub fn voice_index(&self, address: u32) -> Option<usize> {
        if address == 0 {
            return None;
        }
        self.voices
            .iter()
            .position(|voice| voice.guest_base == address)
    }
    /// Writes one bounded voice field in the actual owner and emits its completed store.
    pub fn store_voice_bits(
        &mut self,
        index: usize,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(VoiceInitEvent),
    ) -> Result<(), VoiceAccessError> {
        VoiceServicePayload {
            voices: &mut self.voices,
            commands: &self.commands,
            observe,
            context_store: None,
            context_base: None,
        }
        .store_voice(index, pc, offset, width, value)
    }
    pub(crate) fn remove_available(&mut self, index: usize) {
        self.available.retain(|entry| *entry != index);
    }

    pub(crate) fn bind_context(&mut self, identity: SoundContextIdentity) {
        self.context_identity = Some(identity);
    }

    /// Whether this payload was actually constructed through the supplied native context.
    pub(crate) fn belongs_to(&self, identity: &SoundContextIdentity) -> bool {
        self.context_identity
            .as_ref()
            .is_some_and(|own| own.same_owner(identity))
    }

    /// Resolves a source command pointer only in this actual second pool.
    pub fn command_index(&self, address: u32) -> Option<usize> {
        if address == 0 {
            return None;
        }
        self.commands
            .iter()
            .position(|command| command.guest_base == address)
    }

    /// Completes a source word store in the actual second-pool command owner.
    pub fn store_command_word(
        &mut self,
        index: usize,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(VoiceInitEvent),
    ) -> Result<(), VoiceAccessError> {
        let word = word_index(offset, COMMAND_BYTES)
            .ok_or(VoiceAccessError::InvalidOffset { offset, width: 4 })?;
        let command = self
            .commands
            .get_mut(index)
            .ok_or(VoiceAccessError::InvalidIndex { index })?;
        let address = command.guest_base.wrapping_add(offset);
        if address & 3 != 0 {
            return Err(VoiceAccessError::MisalignedPointer { address, width: 4 });
        }
        let slot = command
            .words
            .get_mut(word)
            .ok_or(VoiceAccessError::InvalidOffset { offset, width: 4 })?;
        let previous = *slot;
        *slot = Some(value);
        observe(VoiceInitEvent::Store(VoiceInitStore {
            pc,
            target: VoiceInitStoreTarget::Command { index, offset },
            address,
            width: 4,
            previous,
            value,
        }));
        Ok(())
    }

    /// Owned second-pool commands in allocation order.
    pub fn commands(&self) -> &[VoiceCommand] {
        &self.commands
    }
}

/// Successful construction and its exact ordered diagnostics.
#[derive(Debug, PartialEq, Eq)]
pub struct VoiceInitReport {
    /// Sole native voice/command owner.
    pub state: SoundVoiceInit,
    /// Returned voice allocation, retained even when the signed count skips the loop.
    pub voice_base: u32,
    /// Returned second-pool allocation.
    pub command_base: u32,
    /// Actual stores, allocator calls and offered hardware calls.
    pub events: Vec<VoiceInitEvent>,
}

/// Events completed or offered before terminal failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VoiceInitPrefix {
    /// No store is emitted before its typed mutation completes.
    pub events: Vec<VoiceInitEvent>,
}

/// Terminal helper failure with its move-only partial native owner.
#[derive(Debug, PartialEq, Eq)]
pub struct VoiceInitFailure<C, S> {
    /// First unrepresentable or failed source operation.
    pub error: VoiceInitError<C, S>,
    /// Partial voice/command state, never a fake successful null owner.
    pub state: Box<SoundVoiceInit>,
    /// Exact diagnostic prefix.
    pub prefix: VoiceInitPrefix,
}

/// Checked helper failure at the first unsupported source effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceInitError<C, S> {
    /// A source store cannot address its actual allocation at the required alignment.
    MisalignedStore {
        /// Original instruction.
        pc: u32,
        /// Attempted address.
        address: u32,
    },
    /// Borrowed context access failed.
    Context(C),
    /// Explicit hardware service failed.
    Service {
        /// Offered call.
        call: VoiceServiceCall,
        /// Service-specific failure.
        source: S,
    },
    /// Null voice result stops before the first voice dereference.
    NullVoiceAllocation,
    /// Null command result retains four context pointer/head stores and stops before block writes.
    NullCommandAllocation,
    /// Required context head bytes are unknown.
    UnknownContextWord {
        /// Missing word offset.
        offset: u32,
    },
    /// Bounded list storage cannot identify the nonnull old head read from context.
    VoiceListHeadMismatch {
        /// Expected native head, if any.
        expected: Option<usize>,
        /// Actual guest head.
        actual: u32,
    },
    /// Host storage could not represent the already requested original allocation.
    HostAllocation {
        /// Storage being represented.
        what: &'static str,
    },
    /// Internal bounded offset did not describe a native word.
    InvalidOffset {
        /// Rejected offset.
        offset: u32,
    },
}

impl<C: fmt::Display, S: fmt::Display> fmt::Display for VoiceInitError<C, S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MisalignedStore { pc, address } => {
                write!(f, "misaligned voice store at {pc:#x} to {address:#x}")
            }
            Self::Context(error) => write!(f, "sound voice context access failed: {error}"),
            Self::Service { call, source } => {
                write!(f, "sound voice service {call:?} failed: {source}")
            }
            Self::NullVoiceAllocation => f.write_str("null sound voice allocation"),
            Self::NullCommandAllocation => f.write_str("null second sound command allocation"),
            Self::UnknownContextWord { offset } => {
                write!(f, "unknown sound context word {offset:#x}")
            }
            Self::VoiceListHeadMismatch { expected, actual } => write!(
                f,
                "sound voice head {actual:#x} does not match native head {expected:?}"
            ),
            Self::HostAllocation { what } => write!(f, "host allocation failed: {what}"),
            Self::InvalidOffset { offset } => write!(f, "invalid native word offset {offset:#x}"),
        }
    }
}

fn call_service<C, S>(
    service: &mut S,
    state: &mut SoundVoiceInit,
    call: VoiceServiceCall,
    context: &mut C,
    observe: &mut dyn FnMut(VoiceInitEvent),
) -> Result<(), VoiceInitError<C::Error, S::Error>>
where
    C: ContextAccess,
    S: VoiceInitService,
{
    observe(VoiceInitEvent::Service(call));
    if let VoiceServiceCall::Init60EBC { value } = call
        && let Some(native) = context.native_state()
        && let Some(result) = service.context_wait(native, value)
    {
        return result.map_err(|source| VoiceInitError::Service { call, source });
    }
    let context_base = context.context_base();
    let mut context_error = None;
    let mut write = |pc, offset, width, value, observer: &mut dyn FnMut(VoiceInitEvent)| {
        if context_error.is_some() {
            return Err(VoiceAccessError::ContextWriteRejected { pc });
        }
        context
            .store(pc, offset, width, value, observer)
            .map_err(|error| {
                context_error = Some(error);
                VoiceAccessError::ContextWriteRejected { pc }
            })
    };
    let result = service.call(
        call,
        VoiceServicePayload {
            voices: &mut state.voices,
            commands: &state.commands,
            observe,
            context_store: Some(&mut write),
            context_base: Some(context_base),
        },
    );
    if let Some(error) = context_error {
        return Err(VoiceInitError::Context(error));
    }
    result.map_err(|source| VoiceInitError::Service { call, source })
}

fn context_store<C, S>(
    context: &mut C,
    pc: u32,
    offset: u32,
    width: u8,
    value: u32,
    observe: &mut dyn FnMut(VoiceInitEvent),
) -> Result<(), VoiceInitError<C::Error, S>>
where
    C: ContextAccess,
{
    context
        .store(pc, offset, width, value, observe)
        .map_err(VoiceInitError::Context)
}

fn voice_store<C, S>(
    state: &mut SoundVoiceInit,
    index: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(VoiceInitEvent),
) -> Result<(), VoiceInitError<C, S>> {
    let voice = state
        .voices
        .get_mut(index)
        .ok_or(VoiceInitError::HostAllocation {
            what: "voice index",
        })?;
    if voice.guest_base.wrapping_add(offset) & 3 != 0 {
        return Err(VoiceInitError::MisalignedStore {
            pc,
            address: voice.guest_base.wrapping_add(offset),
        });
    }
    let previous = voice
        .word(offset)
        .ok_or(VoiceInitError::InvalidOffset { offset })?;
    voice
        .write_bits(offset, 4, value)
        .map_err(|_| VoiceInitError::InvalidOffset { offset })?;
    let address = voice.guest_base.wrapping_add(offset);
    observe(VoiceInitEvent::Store(VoiceInitStore {
        pc,
        target: VoiceInitStoreTarget::Voice { index, offset },
        address,
        width: 4,
        previous,
        value,
    }));
    Ok(())
}

fn command_store<C, S>(
    state: &mut SoundVoiceInit,
    index: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(VoiceInitEvent),
) -> Result<(), VoiceInitError<C, S>> {
    let word = word_index(offset, COMMAND_BYTES).ok_or(VoiceInitError::InvalidOffset { offset })?;
    let command = state
        .commands
        .get_mut(index)
        .ok_or(VoiceInitError::HostAllocation {
            what: "command index",
        })?;
    if command.guest_base.wrapping_add(offset) & 3 != 0 {
        return Err(VoiceInitError::MisalignedStore {
            pc,
            address: command.guest_base.wrapping_add(offset),
        });
    }
    let slot = command
        .words
        .get_mut(word)
        .ok_or(VoiceInitError::InvalidOffset { offset })?;
    let previous = *slot;
    *slot = Some(value);
    let address = command.guest_base.wrapping_add(offset);
    observe(VoiceInitEvent::Store(VoiceInitStore {
        pc,
        target: VoiceInitStoreTarget::Command { index, offset },
        address,
        width: 4,
        previous,
        value,
    }));
    Ok(())
}

fn word_index(offset: u32, bytes: u32) -> Option<usize> {
    if offset & 3 != 0 || offset >= bytes {
        return None;
    }
    usize::try_from(offset / 4).ok()
}

fn voice_range(offset: u32, width: u8) -> Option<std::ops::Range<usize>> {
    if !matches!(width, 1 | 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return None;
    }
    let end = offset.checked_add(u32::from(width))?;
    if end > VOICE_BYTES {
        return None;
    }
    Some(usize::try_from(offset).ok()?..usize::try_from(end).ok()?)
}
fn mask_value(value: u32, width: u8) -> u32 {
    match width {
        1 => value & 0xFF,
        2 => value & 0xFFFF,
        _ => value,
    }
}
