//! Source-ordered MODE1 and raw MODE3 branches of the ordinary SPSX loader at `50274`.
//!
//! The loader owns a partial 0x68-byte chunk descriptor, borrows the real SPU allocator and
//! buffer service, and mutates an explicit 20-byte ordinary-resource table. Context, table and
//! read-service implementations are bounded typed adapters, not general guest RAM. MODE0 and
//! audible/stream hardware behavior remain outside this component.

use std::fmt;
pub(crate) mod owner;

use crate::sound_buffer::{BufferId, RequestOutcome};
use crate::sound_mode1::BufferService;
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorError, SpuAllocatorStore};

/// Original SPU allocator descriptor used by both allocation and rollback.
pub const SPU_DESCRIPTOR_ADDRESS: u32 = 0x0007_D918;
/// Size of the loader's chunk descriptor.
pub const CHUNK_DESCRIPTOR_BYTES: usize = 0x68;
/// Size of one ordinary-resource descriptor.
pub const ORDINARY_DESCRIPTOR_BYTES: u32 = 20;

/// Bounded access to the integrating sound context.
pub trait ContextAccess {
    /// Adapter-specific terminal failure.
    type Error;

    /// Nonnull diagnostic guest context base.
    fn context_base(&self) -> u32;
    /// Reads one aligned context word; unknown reaching bytes are `None`.
    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error>;
    /// Completes one aligned context word store.
    fn store_word(&mut self, pc: u32, offset: u32, value: u32) -> Result<(), Self::Error>;
}

/// Checked mutable owner of the 0x68-byte descriptor passed as `a0` to `50274`.
///
/// This is not the `context+0x148` buffer context: that address is passed separately to `4CC7C`.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ChunkDescriptor {
    guest_base: u32,
    bytes: [Option<u8>; CHUNK_DESCRIPTOR_BYTES],
    buffer: Option<BufferId>,
}

impl ChunkDescriptor {
    /// Creates a descriptor with explicit identity and no assumed reaching bytes.
    pub const fn new(guest_base: u32) -> Self {
        Self {
            guest_base,
            bytes: [None; CHUNK_DESCRIPTOR_BYTES],
            buffer: None,
        }
    }

    pub(crate) const fn from_owned_bytes(
        guest_base: u32,
        bytes: [Option<u8>; CHUNK_DESCRIPTOR_BYTES],
    ) -> Self {
        Self {
            guest_base,
            bytes,
            buffer: None,
        }
    }
    /// Diagnostic descriptor base.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Supplies one aligned little-endian word without initializing neighboring fields.
    pub fn set_word(&mut self, offset: u32, value: u32) -> Result<(), DescriptorError> {
        let range = byte_range(offset, 4)?;
        if offset == 0 {
            self.buffer = None;
        }
        let bytes = self
            .bytes
            .get_mut(range)
            .ok_or(DescriptorError::InvalidOffset { offset, width: 4 })?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(value);
        }
        Ok(())
    }

    /// Reads one aligned word only when all four bytes are known.
    pub fn word(&self, offset: u32) -> Result<Option<u32>, DescriptorError> {
        read_word(&self.bytes, offset)
    }

    /// Checked buffer identity installed by the actual loader pointer store.
    pub const fn buffer_id(&self) -> Option<BufferId> {
        self.buffer
    }

    /// Attaches the typed buffer returned by the same source pointer store, without another write.
    pub(crate) fn bind_buffer(&mut self, id: BufferId) -> Result<(), DescriptorError> {
        let pointer = self.required_word(0, 0x50488)?;
        if pointer != id.guest_address() {
            return Err(DescriptorError::BufferPointerMismatch {
                pointer,
                buffer: id.guest_address(),
            });
        }
        self.buffer = Some(id);
        Ok(())
    }

    /// Returns every descriptor byte with independent validity.
    pub const fn bytes(&self) -> &[Option<u8>; CHUNK_DESCRIPTOR_BYTES] {
        &self.bytes
    }

    /// Completes a source word store after checking the actual pointer and access width.
    pub fn store_word_at(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), DescriptorError> {
        if self.guest_base == 0 {
            return Err(DescriptorError::NullPointer { pc });
        }
        let address = self.guest_base.wrapping_add(offset);
        if address & 3 != 0 {
            return Err(DescriptorError::MisalignedPointer { pc, address });
        }
        self.set_word(offset, value)
    }

    /// Performs a checked source read without filling missing bytes.
    pub fn read_word_at(&self, pc: u32, offset: u32) -> Result<u32, DescriptorError> {
        self.required_word(offset, pc)
    }

    /// Reads four exact descriptor bytes with independent validity.
    pub fn read_bytes_at(&self, pc: u32, offset: u32) -> Result<[Option<u8>; 4], DescriptorError> {
        self.check_word_access(pc, offset)?;
        let start = usize::try_from(offset)
            .map_err(|_| DescriptorError::InvalidOffset { offset, width: 4 })?;
        let bytes = self
            .bytes
            .get(start..start.saturating_add(4))
            .ok_or(DescriptorError::InvalidOffset { offset, width: 4 })?;
        let mut result = [None; 4];
        for (index, byte) in bytes.iter().enumerate() {
            if let Some(slot) = result.get_mut(index) {
                *slot = *byte;
            }
        }
        Ok(result)
    }

    /// Stores four exact descriptor bytes, preserving independent unknown validity.
    pub fn store_bytes_at(
        &mut self,
        pc: u32,
        offset: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), DescriptorError> {
        self.check_word_access(pc, offset)?;
        if offset == 0 {
            self.buffer = None;
        }
        let start = usize::try_from(offset)
            .map_err(|_| DescriptorError::InvalidOffset { offset, width: 4 })?;
        let target = self
            .bytes
            .get_mut(start..start.saturating_add(4))
            .ok_or(DescriptorError::InvalidOffset { offset, width: 4 })?;
        for (target, value) in target.iter_mut().zip(bytes) {
            *target = value;
        }
        Ok(())
    }

    fn check_word_access(&self, pc: u32, offset: u32) -> Result<(), DescriptorError> {
        if self.guest_base == 0 {
            return Err(DescriptorError::NullPointer { pc });
        }
        let address = self.guest_base.wrapping_add(offset);
        if address & 3 != 0 {
            return Err(DescriptorError::MisalignedPointer { pc, address });
        }
        byte_range(offset, 4)?;
        Ok(())
    }

    fn required_word(&self, offset: u32, pc: u32) -> Result<u32, DescriptorError> {
        if self.guest_base == 0 {
            return Err(DescriptorError::NullPointer { pc });
        }
        let address = self.guest_base.wrapping_add(offset);
        if address & 3 != 0 {
            return Err(DescriptorError::MisalignedPointer { pc, address });
        }
        self.word(offset)?
            .ok_or(DescriptorError::MissingWord { pc, offset })
    }
}

/// Descriptor construction/read failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DescriptorError {
    /// A typed buffer attachment differs from the actual preceding source pointer store.
    BufferPointerMismatch {
        /// Current descriptor word zero.
        pointer: u32,
        /// Address of the returned typed buffer.
        buffer: u32,
    },
    /// Source attempted to dereference a null chunk pointer.
    NullPointer {
        /// Source instruction.
        pc: u32,
    },
    /// Actual source address is not word aligned.
    MisalignedPointer {
        /// Source instruction.
        pc: u32,
        /// Rejected address.
        address: u32,
    },
    /// An access leaves the declared 0x68-byte descriptor or is not aligned.
    InvalidOffset {
        /// Rejected byte offset.
        offset: u32,
        /// Requested width.
        width: u8,
    },
    /// A source read needs bytes not supplied by the reaching history.
    MissingWord {
        /// Original read instruction.
        pc: u32,
        /// Descriptor field offset.
        offset: u32,
    },
}

impl fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BufferPointerMismatch { pointer, buffer } => write!(
                f,
                "chunk buffer pointer {pointer:#x} differs from typed buffer {buffer:#x}"
            ),
            Self::NullPointer { pc } => write!(f, "null chunk descriptor at {pc:#x}"),
            Self::MisalignedPointer { pc, address } => {
                write!(f, "misaligned chunk descriptor {address:#x} at {pc:#x}")
            }
            Self::InvalidOffset { offset, width } => write!(
                f,
                "chunk descriptor access +{offset:X} width {width} is invalid"
            ),
            Self::MissingWord { pc, offset } => write!(
                f,
                "chunk descriptor word +{offset:X} is missing at {pc:08X}"
            ),
        }
    }
}

impl std::error::Error for DescriptorError {}

/// Mutable ordinary-resource table with 20-byte descriptors at `+0x0C`.
///
/// Implementations must check widths, alignment and the declared resource span. The count and
/// address are explicit so an adapter can bind parsed `SpsxSoundResources` metadata without
/// exposing general RAM.
pub trait OrdinaryResourceTable {
    /// Adapter-specific terminal failure.
    type Error;
    /// Original pointer to the separate 16-byte resource header.
    fn resource_address(&self) -> u32;
    /// Reads a header word at its original source point.
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    /// Writes a header word without changing the separate descriptor payload.
    fn store_header_word(&mut self, offset: u32, value: u32) -> Result<(), Self::Error>;
    /// Source-addressed header store; adapters can report the precise failing instruction.
    fn store_header_word_at(
        &mut self,
        offset: u32,
        value: u32,
        _pc: u32,
    ) -> Result<(), Self::Error> {
        self.store_header_word(offset, value)
    }
    /// Resolves a descriptor through this resource header's actual `+0xC` pointer.
    fn descriptor_address(&self, index: u32, pc: u32) -> Result<u32, Self::Error>;
    /// Reads an aligned word in the selected 20-byte descriptor.
    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    /// Reads an aligned halfword in the selected descriptor.
    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Self::Error>;
    /// Completes a word store in the selected descriptor.
    fn store_descriptor_word(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error>;
    /// Completes a halfword store, preserving the neighboring descriptor bytes.
    fn store_descriptor_half(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
    ) -> Result<(), Self::Error>;
    /// Source-addressed descriptor word store, retaining exact failure attribution.
    fn store_descriptor_word_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
        _pc: u32,
    ) -> Result<(), Self::Error> {
        self.store_descriptor_word(index, offset, value)
    }
    /// Source-addressed descriptor halfword store, retaining exact failure attribution.
    fn store_descriptor_half_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
        _pc: u32,
    ) -> Result<(), Self::Error> {
        self.store_descriptor_half(index, offset, value)
    }
}

/// Exact arguments passed to the fallible `4D1C8` service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadCall {
    /// Original call site.
    pub pc: u32,
    /// Current descriptor word `+0x14`, passed as `a1`.
    pub file_position: u32,
    /// Original `a2`, zero in this branch.
    pub offset: u32,
    /// Unsigned minimum of requested bytes and descriptor word `+0x4C`.
    pub length: u32,
}

/// Fallible read boundary; the loader discards a successful return value.
pub trait ReadService<C: ContextAccess, B: BufferService> {
    /// Service-specific terminal failure.
    type Error;
    /// Executes against the same context and buffer owners, reporting nested stores immediately.
    fn read_4d1c8(
        &mut self,
        descriptor: &ChunkDescriptor,
        context: &mut C,
        buffer: &mut B,
        call: ReadCall,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
}

/// Typed destination of a loader-owned store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreTarget {
    /// Integrating context field.
    Context {
        /// Context byte offset.
        offset: u32,
    },
    /// Loader chunk descriptor field.
    Descriptor {
        /// Descriptor byte offset.
        offset: u32,
    },
    /// Ordinary-resource field.
    Resource {
        /// Header byte offset.
        offset: u32,
    },
    /// One field in the separate ordinary-descriptor payload.
    ResourceDescriptor {
        /// Selected descriptor index.
        index: u32,
        /// Byte offset inside the 20-byte descriptor.
        offset: u32,
    },
}

/// One completed context, descriptor or resource store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Original storing instruction, including delay slots.
    pub pc: u32,
    /// Typed destination.
    pub target: StoreTarget,
    /// Wrapping diagnostic guest address.
    pub address: u32,
    /// Width in bytes: two or four.
    pub width: u8,
    /// Complete stored scalar; halfword values occupy the low 16 bits.
    pub value: u32,
}

/// Ordered loader diagnostics, including stores completed inside borrowed helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Loader-owned store.
    Store(Store),
    /// Actual SPU allocator store.
    Spu(SpuAllocatorStore),
    /// Actual buffer-helper store.
    Buffer(crate::sound_buffer::Store),
    /// Actual nested context/read-command event, including a dispatch failure prefix.
    ReadContext(crate::sound_context_init::ContextInitEvent),
    /// Read-service call offered at `504D4`, including one that then fails.
    Read(ReadCall),
}

/// Explicit scalar inputs to `50274`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoadInput {
    /// Original `a1`; modes one and three are implemented.
    pub mode: u32,
    /// Original `a3`, also used as the SPU allocation request.
    pub requested_bytes: u32,
    /// Original fifth stack argument, stored at descriptor `+0x14`.
    pub file_position: u32,
}

/// Terminal failure after preserving every already completed source effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError<C, B, R, T> {
    /// MODE0 and all other unported modes stop before any branch-specific effect.
    UnsupportedMode {
        /// Original mode argument.
        mode: u32,
    },
    /// Context adapter failure.
    Context(C),
    /// Descriptor bytes required at a source read are unavailable or invalid.
    Descriptor(DescriptorError),
    /// Actual SPU allocator failure.
    Allocator(SpuAllocatorError),
    /// `4CC7C` failed; allocation and context prefix remain.
    BufferRequest(B),
    /// `4CC68` failed after descriptor `+8` and `+0` stores.
    BufferSerial(B),
    /// Read-service failure; descriptor/read suffix and resource mutation did not run.
    Read(R),
    /// Ordinary-resource adapter failure at the current source point.
    Resource(T),
    /// Source `504FC` attempted a read from a missing resource header.
    NullResource,
    /// A positive buffer outcome lacked its typed allocation identity.
    MissingBufferIdentity,
}

impl<C: fmt::Display, B: fmt::Display, R: fmt::Display, T: fmt::Display> fmt::Display
    for LoadError<C, B, R, T>
{
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedMode { mode } => write!(f, "SPSX loader mode {mode} is not ported"),
            Self::Context(error) => write!(f, "SPSX context access failed: {error}"),
            Self::Descriptor(error) => error.fmt(f),
            Self::Allocator(error) => write!(f, "SPSX SPU allocation failed: {error}"),
            Self::BufferRequest(error) => write!(f, "SPSX buffer request failed: {error}"),
            Self::BufferSerial(error) => write!(f, "SPSX buffer serial failed: {error}"),
            Self::Read(error) => write!(f, "SPSX read service failed: {error}"),
            Self::Resource(error) => write!(f, "SPSX resource mutation failed: {error}"),
            Self::NullResource => f.write_str("null SPSX resource header at 504FC"),
            Self::MissingBufferIdentity => {
                write!(f, "positive buffer result has no typed identity")
            }
        }
    }
}

impl<C, B, R, T> std::error::Error for LoadError<C, B, R, T>
where
    C: fmt::Debug + fmt::Display,
    B: fmt::Debug + fmt::Display,
    R: fmt::Debug + fmt::Display,
    T: fmt::Debug + fmt::Display,
{
}

/// Borrowed owners needed by one loader call; none are copied or recreated.
pub struct LoadServices<'a, C, B, R, T> {
    /// Source context field owner.
    pub context: &'a mut C,
    /// Actual SPU descriptor allocator.
    pub allocator: &'a mut SpuAllocator,
    /// Actual buffer owner and helper services.
    pub buffer: &'a mut B,
    /// Nullable resource header and its separately owned descriptor payload.
    pub resource: Option<&'a mut T>,
    /// Read-command service borrowing the same context and buffer owner.
    pub read: &'a mut R,
}

/// Result retaining the separate context, buffer, read and resource error types.
pub type LoadResult<C, B, R, T> = Result<
    u32,
    LoadError<
        <C as ContextAccess>::Error,
        <B as BufferService>::Error,
        <R as ReadService<C, B>>::Error,
        <T as OrdinaryResourceTable>::Error,
    >,
>;

/// Executes the reached MODE1 or raw MODE3 loader branch, preserving its failure prefix.
/// A zero allocation or signed-nonpositive buffer return is an ordinary null return.
/// No rollback is invented for these paths.
pub fn load_50274<'a, C, B, R, T>(
    descriptor: &'a mut ChunkDescriptor,
    services: LoadServices<'a, C, B, R, T>,
    input: LoadInput,
    observe: impl FnMut(Event),
) -> LoadResult<C, B, R, T>
where
    C: ContextAccess,
    B: BufferService,
    R: ReadService<C, B>,
    T: OrdinaryResourceTable,
{
    owner::load(
        &mut owner::Component {
            descriptor,
            services,
        },
        input,
        observe,
    )
}

fn context_store<C: ContextAccess, B, R, T>(
    context: &mut C,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Event),
) -> Result<(), LoadError<C::Error, B, R, T>> {
    context
        .store_word(pc, offset, value)
        .map_err(LoadError::Context)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::Context { offset },
        address: context.context_base().wrapping_add(offset),
        width: 4,
        value,
    }));
    Ok(())
}

fn descriptor_store<C, B, R, T>(
    descriptor: &mut ChunkDescriptor,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Event),
) -> Result<(), LoadError<C, B, R, T>> {
    descriptor
        .store_word_at(pc, offset, value)
        .map_err(LoadError::Descriptor)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::Descriptor { offset },
        address: descriptor.guest_base.wrapping_add(offset),
        width: 4,
        value,
    }));
    Ok(())
}

fn resource_store_header<C, B, R, T: OrdinaryResourceTable>(
    resource: &mut T,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Event),
) -> Result<(), LoadError<C, B, R, T::Error>> {
    resource
        .store_header_word_at(offset, value, pc)
        .map_err(LoadError::Resource)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::Resource { offset },
        address: resource.resource_address().wrapping_add(offset),
        width: 4,
        value,
    }));
    Ok(())
}
fn resource_store_word<C, B, R, T: OrdinaryResourceTable>(
    resource: &mut T,
    index: u32,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut impl FnMut(Event),
) -> Result<(), LoadError<C, B, R, T::Error>> {
    let base = resource
        .descriptor_address(index, pc)
        .map_err(LoadError::Resource)?;
    resource
        .store_descriptor_word_at(index, offset, value, pc)
        .map_err(LoadError::Resource)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::ResourceDescriptor { index, offset },
        address: base.wrapping_add(offset),
        width: 4,
        value,
    }));
    Ok(())
}
fn resource_store_half<C, B, R, T: OrdinaryResourceTable>(
    resource: &mut T,
    index: u32,
    pc: u32,
    offset: u32,
    value: u16,
    observe: &mut impl FnMut(Event),
) -> Result<(), LoadError<C, B, R, T::Error>> {
    let base = resource
        .descriptor_address(index, pc)
        .map_err(LoadError::Resource)?;
    resource
        .store_descriptor_half_at(index, offset, value, pc)
        .map_err(LoadError::Resource)?;
    observe(Event::Store(Store {
        pc,
        target: StoreTarget::ResourceDescriptor { index, offset },
        address: base.wrapping_add(offset),
        width: 2,
        value: u32::from(value),
    }));
    Ok(())
}

fn byte_range(offset: u32, width: u8) -> Result<std::ops::Range<usize>, DescriptorError> {
    if !matches!(width, 1 | 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return Err(DescriptorError::InvalidOffset { offset, width });
    }
    let start =
        usize::try_from(offset).map_err(|_| DescriptorError::InvalidOffset { offset, width })?;
    let end = start
        .checked_add(usize::from(width))
        .ok_or(DescriptorError::InvalidOffset { offset, width })?;
    if end > CHUNK_DESCRIPTOR_BYTES {
        return Err(DescriptorError::InvalidOffset { offset, width });
    }
    Ok(start..end)
}

fn read_word(
    bytes: &[Option<u8>; CHUNK_DESCRIPTOR_BYTES],
    offset: u32,
) -> Result<Option<u32>, DescriptorError> {
    let range = byte_range(offset, 4)?;
    let bytes = bytes
        .get(range)
        .ok_or(DescriptorError::InvalidOffset { offset, width: 4 })?;
    let mut result = [0u8; 4];
    for (output, input) in result.iter_mut().zip(bytes) {
        let Some(input) = input else {
            return Ok(None);
        };
        *output = *input;
    }
    Ok(Some(u32::from_le_bytes(result)))
}

impl ContextAccess for crate::sound_context_init::ContextInitState {
    type Error = crate::sound_context_init::ContextInitAccessError;
    fn context_base(&self) -> u32 {
        self.global_context()
    }
    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error> {
        self.context_word(offset)
    }
    fn store_word(&mut self, pc: u32, offset: u32, value: u32) -> Result<(), Self::Error> {
        self.store_context_word(pc, offset, value, &mut |_| {})
    }
}
impl crate::sound_read_request::ReadDescriptor for ChunkDescriptor {
    type Error = DescriptorError;
    fn guest_base(&self) -> u32 {
        self.guest_base
    }
    fn word(&self, offset: u32, _pc: u32) -> Result<Option<u32>, Self::Error> {
        self.word(offset)
    }
}
/// Native loader read service. It borrows the loader's actual context command pool and delegates
/// only the final CD dispatch to the required service; no command or context copy is made.
pub struct NativeReadService<S> {
    dispatch: S,
}
impl<S> NativeReadService<S> {
    /// Takes the explicit CD dispatch service.
    pub const fn new(dispatch: S) -> Self {
        Self { dispatch }
    }
    /// Borrows dispatch results without replacing the command owner.
    pub const fn dispatch(&self) -> &S {
        &self.dispatch
    }
}
impl<B, S> ReadService<crate::sound_context_init::ContextInitState, B> for NativeReadService<S>
where
    B: BufferService,
    S: crate::sound_read_request::ReadDispatch,
{
    type Error = crate::sound_read_request::ReadError<DescriptorError, S::Error>;
    fn read_4d1c8(
        &mut self,
        descriptor: &ChunkDescriptor,
        context: &mut crate::sound_context_init::ContextInitState,
        _buffer: &mut B,
        call: ReadCall,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        crate::sound_read_request::request(
            context,
            descriptor,
            crate::sound_read_request::ReadInput {
                file_position: call.file_position,
                offset: call.offset,
                bytes: call.length,
            },
            &mut self.dispatch,
            |event| observe(Event::ReadContext(event)),
        )
    }
}
