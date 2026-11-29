//! Typed outer sound-context constructor `50104..50234`.
//!
//! The context, command blocks and stream slots have one move-only owner. Guest addresses are
//! diagnostic compatibility values; unwritten payload words remain unknown. External `62A7C` and
//! `4D5C0` services are explicit fallible boundaries, not natural startup or audible output.

use std::cell::RefCell;
use std::fmt;

use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError, SpuAllocatorStore};
use crate::sound_stream_init::{
    SoundInitStreamService, SoundInitStreamServiceError, StreamInitFailure, StreamInitReport,
    StreamInitState, StreamSlot, StreamSpuAllocator, StreamStore,
};

/// Size of the partial context payload.
pub const CONTEXT_BYTES: u32 = 0x170;
/// Number of word slots in the partial context payload.
pub const CONTEXT_WORDS: usize = CONTEXT_BYTES as usize / 4;
/// Size of one context command block.
pub const COMMAND_BLOCK_BYTES: u32 = 0x1C;
/// Number of word slots in one command block.
pub const COMMAND_BLOCK_WORDS: usize = COMMAND_BLOCK_BYTES as usize / 4;
/// Number of context command blocks.
pub const COMMAND_BLOCK_COUNT: usize = 64;
/// Byte request for all context command blocks.
pub const COMMAND_STORAGE_BYTES: u32 = 0x700;
/// Global context pointer address `gp(0x7C918) + 0xFFC`.
pub const CONTEXT_GLOBAL_ADDRESS: u32 = 0x0007_D914;
/// SPU allocator descriptor initialized at `501F8`.
pub const SPU_DESCRIPTOR_ADDRESS: u32 = 0x0007_D918;

/// Explicit original input words and the nullable entry global.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextInitInput {
    /// Value read from `gp+0xFFC` at `50104`; nonzero skips the whole constructor.
    pub existing_context: u32,
    /// Original input word `+0`, consumed by the external `4D5C0` boundary.
    pub word_00: u32,
    /// Original input word `+4`, stored at context `+0x9C`.
    pub word_04: u32,
    /// Original input word `+8`, stored at context `+0xA0`.
    pub word_08: u32,
    /// Original input word `+0xC`, stored at context `+0x94` and passed to `4FFD4`.
    pub word_0c: u32,
}

/// Bounded partial context payload with independent byte validity.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ContextPayload {
    bytes: [Option<u8>; CONTEXT_BYTES as usize],
}

impl ContextPayload {
    /// Creates a payload whose bytes are all initially unknown.
    pub const fn unknown() -> Self {
        Self {
            bytes: [None; CONTEXT_BYTES as usize],
        }
    }

    /// Copies a word snapshot; a partially known word remains `None`.
    pub fn words(&self) -> [Option<u32>; CONTEXT_WORDS] {
        std::array::from_fn(|index| {
            let offset = u32::try_from(index).ok()?.checked_mul(4)?;
            self.bits(offset, 4).ok().flatten()
        })
    }

    /// Returns byte validity without filling untouched neighbors.
    pub const fn bytes(&self) -> &[Option<u8>; CONTEXT_BYTES as usize] {
        &self.bytes
    }

    /// Reads one aligned word inside the partial context.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, ContextInitAccessError> {
        self.bits(offset, 4)
    }

    /// Reads one aligned 1-, 2- or 4-byte value only when all requested bytes are known.
    pub fn bits(&self, offset: u32, width: u8) -> Result<Option<u32>, ContextInitAccessError> {
        let range = context_range(offset, width)?;
        let bytes = self
            .bytes
            .get(range)
            .ok_or(ContextInitAccessError::InvalidContextOffset { offset })?;
        let mut value = 0u32;
        for (byte, shift) in bytes.iter().zip([0u32, 8, 16, 24]) {
            let Some(byte) = byte else { return Ok(None) };
            value |= u32::from(*byte) << shift;
        }
        Ok(Some(value))
    }
}

/// One partially known `0x1C`-byte context command block.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ContextCommandBlock {
    guest_base: u32,
    words: [Option<u32>; COMMAND_BLOCK_WORDS],
}

impl ContextCommandBlock {
    fn unknown(guest_base: u32) -> Self {
        Self {
            guest_base,
            words: [None; COMMAND_BLOCK_WORDS],
        }
    }

    /// Wrapping diagnostic address of this block.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Returns all seven words, including the four unknown words.
    pub const fn words(&self) -> &[Option<u32>; COMMAND_BLOCK_WORDS] {
        &self.words
    }

    /// Reads one aligned word inside this command block.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, ContextInitAccessError> {
        aligned(self.guest_base.wrapping_add(offset), 4)?;
        let index = word_index(offset, COMMAND_BLOCK_BYTES)
            .ok_or(ContextInitAccessError::InvalidCommandOffset { offset })?;
        self.words
            .get(index)
            .copied()
            .ok_or(ContextInitAccessError::InvalidCommandOffset { offset })
    }
}

/// Typed destination of an outer context-constructor store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ContextStoreTarget {
    /// Word in the allocated context payload.
    Context {
        /// Byte offset inside the `0x170`-byte context.
        offset: u32,
    },
    /// Global context pointer at `0x7D914`.
    GlobalContext,
    /// Word in one native context command block.
    Command {
        /// Zero-based native block index.
        index: usize,
        /// Byte offset inside the `0x1C`-byte block.
        offset: u32,
    },
}

/// One completed outer source store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ContextStore {
    /// Original storing instruction, including delay slots.
    pub pc: u32,
    /// Typed bounded destination.
    pub target: ContextStoreTarget,
    /// Wrapping diagnostic guest address, not a host pointer.
    pub address: u32,
    /// Store width in bytes; nested context services may write subwords.
    pub width: u8,
    /// Previous word, or `None` when its bytes were unknown.
    pub previous: Option<u32>,
    /// Completed stored word.
    pub value: u32,
}

/// Ordered diagnostics shared with the borrowed CPU, SPU and stream owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ContextInitEvent {
    /// Outer context, global or command-block store.
    Store(ContextStore),
    /// Actual shared CPU allocator event.
    Allocator(SoundAllocatorEvent),
    /// Actual SPU descriptor store, including nested stream allocations.
    SpuAllocator(SpuAllocatorStore),
    /// Actual nested `4D5C0` event, including voice and second-pool stores.
    Voice(crate::sound_voice_init::VoiceInitEvent),
    /// Actual nested `4FFD4` store.
    Stream(StreamStore),
}

/// Bounded access failure; no general guest-RAM interface is exposed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextInitAccessError {
    /// Source50260 retired this context; later writes require a newly constructed owner.
    Retired,
    /// This range has moved into the attached buffer or stream owner.
    TransferredRange {
        /// Requested context offset.
        offset: u32,
    },

    /// Actual guest pointer is not aligned for the source access.
    MisalignedPointer {
        /// Rejected address.
        address: u32,
        /// Source width.
        width: u8,
    },
    /// No nonnull allocated context exists.
    MissingContext,
    /// Context `+0x98` is owned by the nested stream state; an external write is not ported.
    StreamOwnedContextWord {
        /// Rejected byte offset.
        offset: u32,
    },
    /// Offset is unaligned or outside the partial context.
    InvalidContextOffset {
        /// Rejected byte offset.
        offset: u32,
    },
    /// Offset is unaligned or outside one command block.
    InvalidCommandOffset {
        /// Rejected byte offset.
        offset: u32,
    },
    /// Source command pointer does not address this owner's nonnull command storage.
    ForeignCommandPointer {
        /// Rejected diagnostic address.
        address: u32,
    },
    /// Native command index is outside the allocated 64-block storage.
    InvalidCommandIndex {
        /// Rejected native index.
        index: usize,
    },
}

impl fmt::Display for ContextInitAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Retired => f.write_str("sound context was retired by50260"),
            Self::TransferredRange { offset } => {
                write!(f, "context range {offset:#x} moved to its runtime owner")
            }
            Self::MisalignedPointer { address, width } => {
                write!(f, "misaligned sound pointer {address:#x} width {width}")
            }
            Self::MissingContext => f.write_str("sound context is not allocated"),
            Self::StreamOwnedContextWord { offset } => {
                write!(
                    f,
                    "sound context word {offset:#x} is stream-owned; external write is not ported"
                )
            }
            Self::InvalidContextOffset { offset } => {
                write!(f, "invalid sound context word offset {offset:#x}")
            }
            Self::InvalidCommandOffset { offset } => {
                write!(f, "invalid sound command word offset {offset:#x}")
            }
            Self::ForeignCommandPointer { address } => {
                write!(f, "foreign context command pointer {address:#x}")
            }
            Self::InvalidCommandIndex { index } => {
                write!(f, "invalid sound command block index {index}")
            }
        }
    }
}

impl std::error::Error for ContextInitAccessError {}

/// External calls left to the integrating sound implementation.
pub trait ContextInitService {
    /// Service-specific terminal failure.
    type Error;

    /// Executes the explicit `62A7C` call at `5011C` with the original input still in `a0`.
    fn service_62a7c(&mut self, input: &ContextInitInput) -> Result<(), Self::Error>;

    /// Executes `4D5C0` at `50204` with `a0 = context` and `a1 = original input`.
    ///
    /// The callback borrows the same context, CPU allocator and SPU owner. It can report real
    /// source stores through `observe`; no default hardware behavior is implied.
    fn service_4d5c0(
        &mut self,
        context: &mut ContextInitState,
        input: &ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error>;
}

/// Explicit service that always rejects a required external call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MissingContextInitService;

/// Typed error produced instead of silently skipping an external service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingContextInitServiceError {
    /// Original call site whose service is absent.
    pub pc: u32,
}

impl fmt::Display for MissingContextInitServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "missing sound context service at {pc:#010x}",
            pc = self.pc
        )
    }
}

impl std::error::Error for MissingContextInitServiceError {}

impl ContextInitService for MissingContextInitService {
    type Error = MissingContextInitServiceError;

    fn service_62a7c(&mut self, _input: &ContextInitInput) -> Result<(), Self::Error> {
        Err(MissingContextInitServiceError { pc: 0x5011C })
    }

    fn service_4d5c0(
        &mut self,
        _context: &mut ContextInitState,
        _input: &ContextInitInput,
        _allocator: &mut SoundInitAllocator,
        _spu: &mut SpuAllocator,
        _observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error> {
        Err(MissingContextInitServiceError { pc: 0x50204 })
    }
}

/// Normal terminal branch of the outer constructor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContextInitOutcome {
    /// Nonnull entry global skipped everything before `62A7C`.
    SkippedExisting {
        /// Existing context value; it is not adopted as a second mutable owner.
        existing_context: u32,
    },
    /// Construction and the nested stream call returned, including normal stream early-null.
    Constructed,
}

/// Successful execution and its exact ordered diagnostics.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextInitReport {
    /// Normal terminal branch.
    pub outcome: ContextInitOutcome,
    /// Nested stream result, absent when the entry global skipped construction.
    pub stream: Option<StreamInitReport>,
    /// Ordered completed stores and allocator events.
    pub events: Vec<ContextInitEvent>,
}

/// Ordered prefix retained on terminal failure.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContextInitPrefix {
    /// Events completed before the failure; attempted later stores are absent.
    pub events: Vec<ContextInitEvent>,
}

/// Terminal outer-constructor failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContextInitError<E> {
    /// This one-shot owner already executed or failed; retry performs no new stores.
    AlreadyStarted,
    /// Explicit `62A7C` service failed before the context allocation.
    Service62A7C(E),
    /// `50124` returned zero; source has no null check before the invalid `50130` store.
    NullContextAllocation,
    /// Host command storage could not be reserved after the original allocation.
    HostAllocation {
        /// Storage being reserved.
        what: &'static str,
    },
    /// `50180` returned zero; execution stops before the invalid `501C4` command store.
    NullCommandAllocation,
    /// Typed SPU owner rejected the `4C6A0` initialization.
    SpuInitialize(SpuAllocatorError),
    /// Explicit `4D5C0` service failed after the SPU initialization prefix.
    Service4D5C0(E),
    /// Nested stream constructor failed; its own completed prefix is retained.
    Stream(StreamInitFailure<SoundInitStreamServiceError<SpuAllocatorError>>),
    /// A bounded typed payload access was invalid.
    Access(ContextInitAccessError),
}

impl<E> From<ContextInitAccessError> for ContextInitError<E> {
    fn from(error: ContextInitAccessError) -> Self {
        Self::Access(error)
    }
}

/// Failure with all diagnostics completed before it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextInitFailure<E> {
    /// Terminal error.
    pub error: ContextInitError<E>,
    /// Exact ordered prefix retained by the caller-owned state.
    pub prefix: ContextInitPrefix,
}

impl<E> ContextInitFailure<E> {
    fn new(error: ContextInitError<E>, events: Vec<ContextInitEvent>) -> Self {
        Self {
            error,
            prefix: ContextInitPrefix { events },
        }
    }
}

impl<E> fmt::Display for ContextInitFailure<E>
where
    E: fmt::Display,
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.error {
            ContextInitError::AlreadyStarted => {
                f.write_str("sound context construction already started")
            }
            ContextInitError::Service62A7C(error) => {
                write!(f, "sound context service 62A7C failed: {error}")
            }
            ContextInitError::NullContextAllocation => {
                f.write_str("null sound context allocation before 50130")
            }
            ContextInitError::HostAllocation { what } => {
                write!(f, "sound context host allocation failed: {what}")
            }
            ContextInitError::NullCommandAllocation => {
                f.write_str("null sound command allocation before 501C4")
            }
            ContextInitError::SpuInitialize(error) => {
                write!(f, "sound SPU initialization failed: {error}")
            }
            ContextInitError::Service4D5C0(error) => {
                write!(f, "sound context service 4D5C0 failed: {error}")
            }
            ContextInitError::Stream(error) => {
                write!(f, "nested sound stream construction failed: {error:?}")
            }
            ContextInitError::Access(error) => error.fmt(f),
        }
    }
}

impl<E> std::error::Error for ContextInitFailure<E> where E: std::error::Error + 'static {}

/// Fields moved out for later buffer/stream owners without a second mutable payload mirror.
#[derive(Debug, PartialEq, Eq)]
pub struct ContextInitParts {
    /// Final global context pointer word.
    pub global_context: u32,
    /// Allocated context base, including a retained zero allocation result on failure.
    pub context_base: Option<u32>,
    /// Partial `0x170`-byte context payload.
    pub context: ContextPayload,
    /// Owned 64-block command payload, empty before nonnull command allocation.
    pub commands: Vec<ContextCommandBlock>,
    /// Context `+0x98` moved out of the nested stream owner.
    pub stream_array: Option<u32>,
    /// Owned partial stream slots moved out of the nested stream owner.
    pub stream_slots: Vec<StreamSlot>,
}

/// Single move-only owner of the outer context, command storage and nested stream state.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ContextInitState {
    identity: crate::sound_voice_init::SoundContextIdentity,
    global_context: u32,
    context_base: Option<u32>,
    context: ContextPayload,
    commands: Vec<ContextCommandBlock>,
    stream: StreamInitState,
    started: bool,
    completed: bool,
    transferred: bool,
    retired: bool,
}

impl Default for ContextInitState {
    fn default() -> Self {
        Self::new()
    }
}

impl ContextInitState {
    /// Creates an unstarted owner with unknown allocated payload and a zero entry global.
    pub fn new() -> Self {
        Self {
            identity: crate::sound_voice_init::SoundContextIdentity::new(),
            global_context: 0,
            context_base: None,
            context: ContextPayload::unknown(),
            commands: Vec::new(),
            stream: StreamInitState::new(),
            started: false,
            completed: false,
            transferred: false,
            retired: false,
        }
    }

    /// Opaque context lifetime, retained when mutable subowners move out.
    pub(crate) const fn identity(&self) -> &crate::sound_voice_init::SoundContextIdentity {
        &self.identity
    }

    /// Whether this one-shot component already ran, skipped or failed.
    pub const fn started(&self) -> bool {
        self.started
    }

    /// Whether the outer constructor returned normally after creating its payload.
    pub const fn completed(&self) -> bool {
        self.completed
    }

    pub(crate) const fn is_retired(&self) -> bool {
        self.retired
    }

    /// Whether mutable buffer/stream ranges have moved to the runtime owner.
    pub const fn transferred(&self) -> bool {
        self.transferred
    }

    pub(crate) fn transfer_ranges(&mut self) {
        for (start, end) in [(0x94, 0xA0), (0xC4, 0xC8), (0xDC, 0x148)] {
            if let Some(bytes) = self.context.bytes.get_mut(start..end) {
                bytes.fill(None);
            }
        }
        self.stream = StreamInitState::new();
        self.transferred = true;
    }

    /// Current global context pointer word.
    pub const fn global_context(&self) -> u32 {
        self.global_context
    }

    pub(crate) fn finish_shutdown_50260(&mut self, observe: &mut dyn FnMut(ContextInitEvent)) {
        let previous = self.global_context;
        self.global_context = 0;
        self.retired = true;
        observe(ContextInitEvent::Store(ContextStore {
            pc: 0x50260,
            target: ContextStoreTarget::GlobalContext,
            address: CONTEXT_GLOBAL_ADDRESS,
            width: 4,
            previous: Some(previous),
            value: 0,
        }));
    }

    /// Allocated context base after `50124`, or `None` before allocation/skip.
    pub const fn context_base(&self) -> Option<u32> {
        self.context_base
    }

    /// Partial raw context payload; its `+0x98` slot remains unknown because the stream owns it.
    /// Use [`Self::context_word`] for the merged view that includes the stream-owned value.
    pub const fn context(&self) -> &ContextPayload {
        &self.context
    }

    /// Allocated command blocks.
    pub fn commands(&self) -> &[ContextCommandBlock] {
        &self.commands
    }

    /// Nested stream owner, retained here as the only mutable slot payload and owner of `+0x98`.
    pub const fn stream(&self) -> &StreamInitState {
        &self.stream
    }

    /// Reads one bounded context word, delegating `+0x98` to its single stream owner.
    pub fn context_word(&self, offset: u32) -> Result<Option<u32>, ContextInitAccessError> {
        if self.transferred && transferred_range(offset, 4) {
            return Err(ContextInitAccessError::TransferredRange { offset });
        }
        if let Some(base) = self.context_base {
            aligned(base.wrapping_add(offset), 4)?;
        }
        if offset == 0x98 {
            return Ok(self.stream.context_98());
        }
        self.context.word(offset)
    }

    /// Performs a typed source store for the integrating `4D5C0` implementation.
    ///
    /// Direct writes to stream-owned `+0x98` are rejected rather than creating a second writer.
    pub fn store_context_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), ContextInitAccessError> {
        self.store_context_bits(pc, offset, 4, value, observe)
    }

    /// Completes a source subword store, retaining validity of every untouched byte.
    /// Stream-owned bytes `+0x98..+0x9B` cannot be written through this view.
    pub fn store_context_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), ContextInitAccessError> {
        if self.retired {
            return Err(ContextInitAccessError::Retired);
        }
        let range = context_range(offset, width)?;
        if self.transferred && transferred_range(offset, width) {
            return Err(ContextInitAccessError::TransferredRange { offset });
        }
        if range.start < 0x9C && range.end > 0x98 {
            return Err(ContextInitAccessError::StreamOwnedContextWord { offset });
        }
        let base = self
            .context_base
            .filter(|base| *base != 0)
            .ok_or(ContextInitAccessError::MissingContext)?;
        aligned(base.wrapping_add(offset), width)?;
        let previous = self.context.bits(offset, width)?;
        let target = self
            .context
            .bytes
            .get_mut(range)
            .ok_or(ContextInitAccessError::InvalidContextOffset { offset })?;
        for (byte, bits) in target.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(bits);
        }
        let value = match width {
            1 => value & 0xFF,
            2 => value & 0xFFFF,
            _ => value,
        };
        observe(ContextInitEvent::Store(ContextStore {
            pc,
            target: ContextStoreTarget::Context { offset },
            address: base.wrapping_add(offset),
            width,
            previous,
            value,
        }));
        Ok(())
    }

    /// Moves all fields needed by later buffer and stream owners.
    ///
    /// The raw context excludes `+0x98`; `stream_array` moves that word out of its sole owner.
    pub fn into_parts(self) -> ContextInitParts {
        let Self {
            identity: _,
            global_context,
            context_base,
            context,
            commands,
            stream,
            started: _,
            completed: _,
            transferred: _,
            retired: _,
        } = self;
        let (stream_array, stream_slots) = stream.into_parts();
        ContextInitParts {
            global_context,
            context_base,
            context,
            commands,
            stream_array,
            stream_slots,
        }
    }

    /// Runs with explicit missing services, which produce a typed error when reached.
    pub fn construct(
        &mut self,
        input: ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
    ) -> Result<ContextInitReport, ContextInitFailure<MissingContextInitServiceError>> {
        self.construct_with_service(input, allocator, spu, &mut MissingContextInitService)
    }

    /// Runs with explicit missing services and a diagnostic observer.
    pub fn construct_observed(
        &mut self,
        input: ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        observe: impl FnMut(ContextInitEvent),
    ) -> Result<ContextInitReport, ContextInitFailure<MissingContextInitServiceError>> {
        self.construct_with_service_observed(
            input,
            allocator,
            spu,
            &mut MissingContextInitService,
            observe,
        )
    }

    /// Runs with explicit external services and no diagnostic observer.
    pub fn construct_with_service<S>(
        &mut self,
        input: ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        service: &mut S,
    ) -> Result<ContextInitReport, ContextInitFailure<S::Error>>
    where
        S: ContextInitService,
    {
        self.construct_with_service_observed(input, allocator, spu, service, |_| {})
    }

    /// Executes the outer source sequence against the same typed owners.
    pub fn construct_with_service_observed<S>(
        &mut self,
        input: ContextInitInput,
        allocator: &mut SoundInitAllocator,
        spu: &mut SpuAllocator,
        service: &mut S,
        mut observe: impl FnMut(ContextInitEvent),
    ) -> Result<ContextInitReport, ContextInitFailure<S::Error>>
    where
        S: ContextInitService,
    {
        if self.started {
            return Err(ContextInitFailure::new(
                ContextInitError::AlreadyStarted,
                Vec::new(),
            ));
        }
        if input.existing_context == 0 {
            spu.bind_context(&self.identity).map_err(|error| {
                ContextInitFailure::new(ContextInitError::SpuInitialize(error), Vec::new())
            })?;
        }
        self.started = true;
        self.global_context = input.existing_context;
        if input.existing_context != 0 {
            return Ok(ContextInitReport {
                outcome: ContextInitOutcome::SkippedExisting {
                    existing_context: input.existing_context,
                },
                stream: None,
                events: Vec::new(),
            });
        }

        let journal = RefCell::new(Journal {
            events: Vec::new(),
            observe: &mut observe,
        });
        let result = (|| {
            service
                .service_62a7c(&input)
                .map_err(ContextInitError::Service62A7C)?;

            let context_base =
                allocator.allocate_aligned_observed(CONTEXT_BYTES, 0x50124, &mut |event| {
                    journal
                        .borrow_mut()
                        .emit(ContextInitEvent::Allocator(event));
                });
            self.context_base = Some(context_base);
            if context_base == 0 {
                return Err(ContextInitError::NullContextAllocation);
            }

            self.outer_store(&journal, 0x50130, 0xC0, 0x1000)?;
            self.outer_store(&journal, 0x50134, 0xB8, 0x1000)?;
            self.outer_store(&journal, 0x50138, 0xBC, 0)?;
            self.outer_store(&journal, 0x5013C, 0x90, 0)?;
            self.outer_store(&journal, 0x50148, 0xA0, input.word_08)?;
            self.outer_store(&journal, 0x50154, 0x9C, input.word_04)?;
            self.store_global(&journal, 0x50160, context_base);
            self.outer_store(&journal, 0x50164, 0xB4, 0)?;
            self.outer_store(&journal, 0x50168, 0x94, input.word_0c)?;
            self.outer_store(&journal, 0x5016C, 0xE0, 0)?;
            self.outer_store(&journal, 0x5016C, 0x104, 0)?;
            self.outer_store(&journal, 0x5016C, 0x128, 0)?;

            let command_base =
                allocator.allocate_aligned_observed(COMMAND_STORAGE_BYTES, 0x50180, &mut |event| {
                    journal
                        .borrow_mut()
                        .emit(ContextInitEvent::Allocator(event));
                });
            if command_base != 0 {
                self.commands
                    .try_reserve_exact(COMMAND_BLOCK_COUNT)
                    .map_err(|_| ContextInitError::HostAllocation {
                        what: "context command blocks",
                    })?;
                for index in 0..COMMAND_BLOCK_COUNT {
                    let offset = u32::try_from(index)
                        .ok()
                        .and_then(|index| index.checked_mul(COMMAND_BLOCK_BYTES))
                        .ok_or(ContextInitAccessError::InvalidCommandIndex { index })?;
                    self.commands.push(ContextCommandBlock::unknown(
                        command_base.wrapping_add(offset),
                    ));
                }
            }

            self.outer_store(&journal, 0x501A4, 0x168, command_base)?;
            self.outer_store(&journal, 0x501A8, 0x16C, command_base)?;
            self.outer_store(&journal, 0x501AC, 0xCC, 0)?;
            self.outer_store(&journal, 0x501B0, 0xC8, 0)?;
            self.outer_store(&journal, 0x501B4, 0xD4, 0)?;
            self.outer_store(&journal, 0x501B8, 0xD8, 0)?;
            self.outer_store(&journal, 0x501BC, 0xC4, 1)?;
            if command_base == 0 {
                return Err(ContextInitError::NullCommandAllocation);
            }

            for index in 0..COMMAND_BLOCK_COUNT {
                let next = if index + 1 == COMMAND_BLOCK_COUNT {
                    command_base
                } else {
                    self.commands
                        .get(index + 1)
                        .map(ContextCommandBlock::guest_base)
                        .ok_or(ContextInitAccessError::InvalidCommandIndex { index: index + 1 })?
                };
                self.command_store(&journal, 0x501C4, index, 0x18, 0)?;
                self.command_store(&journal, 0x501CC, index, 0x04, 0)?;
                self.command_store(&journal, 0x501D4, index, 0x00, next)?;
            }

            spu.initialize_4c6a0_observed(SPU_DESCRIPTOR_ADDRESS, 0x1010, 0x8_0000, |store| {
                journal
                    .borrow_mut()
                    .emit(ContextInitEvent::SpuAllocator(store));
            })
            .map_err(ContextInitError::SpuInitialize)?;

            service
                .service_4d5c0(self, &input, allocator, spu, &mut |event| {
                    journal.borrow_mut().emit(event)
                })
                .map_err(ContextInitError::Service4D5C0)?;

            let stream = {
                let mut observed_spu = ObservedSpuAdapter {
                    spu,
                    journal: &journal,
                };
                let mut allocate_observer = |event| {
                    journal
                        .borrow_mut()
                        .emit(ContextInitEvent::Allocator(event));
                };
                let mut stream_service = SoundInitStreamService::new_observed(
                    allocator,
                    &mut observed_spu,
                    &mut allocate_observer,
                );
                self.stream.construct_observed(
                    context_base,
                    input.word_0c,
                    &mut stream_service,
                    |store| {
                        journal.borrow_mut().emit(ContextInitEvent::Stream(store));
                    },
                )
            }
            .map_err(ContextInitError::Stream)?;

            self.outer_store(&journal, 0x50220, 0xAC, 60)?;
            self.outer_store(&journal, 0x50224, 0xA8, 0)?;
            Ok((ContextInitOutcome::Constructed, Some(stream)))
        })();

        let events = journal.into_inner().events;
        match result {
            Ok((outcome, stream)) => {
                self.completed = true;
                Ok(ContextInitReport {
                    outcome,
                    stream,
                    events,
                })
            }
            Err(error) => Err(ContextInitFailure::new(error, events)),
        }
    }

    fn outer_store(
        &mut self,
        journal: &RefCell<Journal<'_>>,
        pc: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), ContextInitAccessError> {
        self.store_context_word(pc, offset, value, &mut |event| {
            journal.borrow_mut().emit(event);
        })
    }

    fn store_global(&mut self, journal: &RefCell<Journal<'_>>, pc: u32, value: u32) {
        let previous = self.global_context;
        self.global_context = value;
        journal
            .borrow_mut()
            .emit(ContextInitEvent::Store(ContextStore {
                pc,
                target: ContextStoreTarget::GlobalContext,
                address: CONTEXT_GLOBAL_ADDRESS,
                width: 4,
                previous: Some(previous),
                value,
            }));
    }

    fn command_store(
        &mut self,
        journal: &RefCell<Journal<'_>>,
        pc: u32,
        index: usize,
        offset: u32,
        value: u32,
    ) -> Result<(), ContextInitAccessError> {
        self.store_command_word(pc, index, offset, value, &mut |event| {
            journal.borrow_mut().emit(event)
        })
    }

    /// Resolves a source command link exclusively within this context's constructed pool.
    pub fn command_index(&self, address: u32) -> Result<usize, ContextInitAccessError> {
        if address != 0
            && let Some(index) = self
                .commands
                .iter()
                .position(|block| block.guest_base == address)
        {
            return Ok(index);
        }
        Err(ContextInitAccessError::ForeignCommandPointer { address })
    }

    /// Reads an aligned word in this owner's command pool.
    pub fn command_word(
        &self,
        index: usize,
        offset: u32,
    ) -> Result<Option<u32>, ContextInitAccessError> {
        self.commands
            .get(index)
            .ok_or(ContextInitAccessError::InvalidCommandIndex { index })?
            .word(offset)
    }

    /// Completes a source store in this owner's command pool and reports it immediately.
    pub fn store_command_word(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), ContextInitAccessError> {
        let word_offset = word_index(offset, COMMAND_BLOCK_BYTES)
            .ok_or(ContextInitAccessError::InvalidCommandOffset { offset })?;
        let block = self
            .commands
            .get_mut(index)
            .ok_or(ContextInitAccessError::InvalidCommandIndex { index })?;
        aligned(block.guest_base.wrapping_add(offset), 4)?;
        let word = block
            .words
            .get_mut(word_offset)
            .ok_or(ContextInitAccessError::InvalidCommandOffset { offset })?;
        let previous = *word;
        *word = Some(value);
        let address = block.guest_base.wrapping_add(offset);
        observe(ContextInitEvent::Store(ContextStore {
            pc,
            target: ContextStoreTarget::Command { index, offset },
            address,
            width: 4,
            previous,
            value,
        }));
        Ok(())
    }
}

struct Journal<'o> {
    events: Vec<ContextInitEvent>,
    observe: &'o mut dyn FnMut(ContextInitEvent),
}

impl Journal<'_> {
    fn emit(&mut self, event: ContextInitEvent) {
        self.events.push(event);
        (self.observe)(event);
    }
}

struct ObservedSpuAdapter<'a, 'j, 'o> {
    spu: &'a mut SpuAllocator,
    journal: &'j RefCell<Journal<'o>>,
}

impl StreamSpuAllocator for ObservedSpuAdapter<'_, '_, '_> {
    type Error = SpuAllocatorError;

    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
        self.spu
            .allocate_4c6bc_observed(descriptor, bytes, |store| {
                self.journal
                    .borrow_mut()
                    .emit(ContextInitEvent::SpuAllocator(store));
            })
    }
}

fn word_index(offset: u32, bytes: u32) -> Option<usize> {
    if offset & 3 != 0 || offset >= bytes {
        return None;
    }
    usize::try_from(offset / 4).ok()
}

fn context_range(offset: u32, width: u8) -> Result<std::ops::Range<usize>, ContextInitAccessError> {
    let invalid = || ContextInitAccessError::InvalidContextOffset { offset };
    if !matches!(width, 1 | 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return Err(invalid());
    }
    let end = offset
        .checked_add(u32::from(width))
        .filter(|end| *end <= CONTEXT_BYTES)
        .ok_or_else(invalid)?;
    Ok(usize::try_from(offset).map_err(|_| invalid())?
        ..usize::try_from(end).map_err(|_| invalid())?)
}

impl crate::sound_voice_init::ContextAccess for ContextInitState {
    fn native_state(&mut self) -> Option<&mut Self> {
        Some(self)
    }

    type Error = ContextInitAccessError;

    fn context_base(&self) -> u32 {
        // Before allocation there is no typed context. The first store will reject that state.
        self.context_base.unwrap_or(0)
    }

    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error> {
        self.context_word(offset)
    }

    fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(crate::sound_voice_init::VoiceInitEvent),
    ) -> Result<(), Self::Error> {
        use crate::sound_voice_init::{VoiceInitEvent, VoiceInitStore, VoiceInitStoreTarget};
        self.store_context_bits(pc, offset, width, value, &mut |event| {
            if let ContextInitEvent::Store(store) = event {
                observe(VoiceInitEvent::Store(VoiceInitStore {
                    pc: store.pc,
                    target: VoiceInitStoreTarget::Context { offset },
                    address: store.address,
                    width: store.width,
                    previous: store.previous,
                    value: store.value,
                }));
            }
        })
    }
}

fn aligned(address: u32, width: u8) -> Result<(), ContextInitAccessError> {
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(ContextInitAccessError::MisalignedPointer { address, width });
    }
    Ok(())
}

fn transferred_range(offset: u32, width: u8) -> bool {
    let end = offset.saturating_add(u32::from(width));
    [(0x94, 0xA0), (0xC4, 0xC8), (0xDC, 0x148)]
        .into_iter()
        .any(|(start, stop)| offset < stop && end > start)
}
