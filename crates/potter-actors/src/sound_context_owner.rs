//! Ownership transition from `50104` into the live read/buffer/stream components.
//!
//! The constructor is consumed. Transferred ranges are erased and guarded in the remaining core;
//! merged reads delegate to the actual mutable owners. No reference payload or default values enter
//! this transition, and unknown bytes remain unknown.
use crate::sound_buffer::{
    self, BufferContext, BufferContextInput, BufferError, BufferId, BufferRecordInput,
};
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_mode1::{StreamContext, StreamContextInput, StreamError, StreamSlotInput};

/// Failure while validating the ownership transition; no source writes are performed.
#[derive(Debug, PartialEq, Eq)]
pub enum TransferError {
    /// The constructor has not completed, or its ranges were already transferred.
    IncompleteOrTransferred,
    /// A required constructor field lacks reaching bytes.
    Missing {
        /// Context field offset.
        offset: u32,
    },
    /// Core access failed.
    Core(ContextInitAccessError),
    /// Buffer-owner validation failed.
    Buffer(BufferError),
    /// Stream-owner validation failed.
    Stream(StreamError),
    /// Native payload storage could not be reserved.
    HostAllocation,
    /// Actual CPU stream-buffer ownership could not be established.
    Cpu(crate::sound_cd_storage::Error),
}
/// Failed transition retaining the complete original constructor owner.
#[derive(Debug)]
pub struct TransferFailure {
    /// Exact validation failure.
    pub error: TransferError,
    /// Original, unmodified payload owner.
    pub state: ContextInitState,
}
/// The core, buffer and stream payloads of one constructed context.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct SoundContextOwner {
    core: ContextInitState,
    buffers: BufferContext,
    streams: StreamContext,
    cpu: crate::sound_cd_storage::CpuBuffers,
}
impl SoundContextOwner {
    /// Consumes a completed constructor and transfers its live subowners atomically.
    pub fn from_constructor(mut state: ContextInitState) -> Result<Self, Box<TransferFailure>> {
        match prepare(&state) {
            Ok((buffers, streams, cpu)) => {
                state.transfer_ranges();
                Ok(Self {
                    core: state,
                    buffers,
                    streams,
                    cpu,
                })
            }
            Err(error) => Err(Box::new(TransferFailure { error, state })),
        }
    }
    /// Remaining core. Access to transferred ranges returns a typed error.
    pub const fn core(&self) -> &ContextInitState {
        &self.core
    }
    /// Actual mutable buffer owner, exposed read-only for inspection.
    pub const fn buffers(&self) -> &BufferContext {
        &self.buffers
    }
    /// Actual mutable stream owner, exposed read-only for inspection.
    pub const fn streams(&self) -> &StreamContext {
        &self.streams
    }
    /// Actual CPU stream allocations, initially unknown until device writes complete.
    pub const fn cpu_buffers(&self) -> &crate::sound_cd_storage::CpuBuffers {
        &self.cpu
    }
    pub(crate) fn completion_parts_mut(
        &mut self,
    ) -> (
        &mut ContextInitState,
        &mut BufferContext,
        &mut StreamContext,
        &mut crate::sound_cd_storage::CpuBuffers,
    ) {
        (
            &mut self.core,
            &mut self.buffers,
            &mut self.streams,
            &mut self.cpu,
        )
    }
    /// Diagnostic merged read from the sole owner of each context word.
    pub fn context_word(&self, offset: u32) -> Result<Option<u32>, ContextInitAccessError> {
        if offset & 3 != 0 || offset >= 0x170 {
            return Err(ContextInitAccessError::InvalidContextOffset { offset });
        }
        match offset {
            0x94 => Ok(Some(self.streams.count())),
            0x98 => Ok(Some(self.streams.array_base())),
            0x9C => Ok(Some(self.buffers.mode())),
            0xC4 => Ok(Some(self.buffers.serial_counter())),
            0xDC..0x148 => {
                let relative = offset.wrapping_sub(0xDC);
                let slot = usize::try_from(relative / 0x24)
                    .map_err(|_| ContextInitAccessError::InvalidContextOffset { offset })?;
                let word = usize::try_from((relative % 0x24) / 4)
                    .map_err(|_| ContextInitAccessError::InvalidContextOffset { offset })?;
                let words = self
                    .buffers
                    .record_words(slot)
                    .map_err(|_| ContextInitAccessError::InvalidContextOffset { offset })?;
                words
                    .get(word)
                    .copied()
                    .ok_or(ContextInitAccessError::InvalidContextOffset { offset })
            }
            _ => self.core.context_word(offset),
        }
    }
    /// Performs a core store; transferred buffer/stream ranges cannot be written here.
    pub fn store_core_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), ContextInitAccessError> {
        self.core.store_context_word(pc, offset, value, observe)
    }
    /// Executes the real buffer helper against the transferred constructor payload.
    pub fn request_buffer<E>(
        &mut self,
        a1: u32,
        a2: u32,
        loop_budget: usize,
        read: &mut impl FnMut() -> u32,
        critical: &mut impl FnMut(u32, &mut u32, u32) -> Result<u32, E>,
        observe: impl FnMut(sound_buffer::Store),
    ) -> Result<sound_buffer::RequestOutcome, sound_buffer::RequestError<E>> {
        let (_, buffers, _) = self.parts_mut();
        sound_buffer::request_4cc7c(Some(buffers), a1, a2, loop_budget, read, critical, observe)
    }
    /// Executes the real release helper with the same identity and allocation epochs.
    pub fn release_buffer(
        &mut self,
        id: Option<BufferId>,
        observe: impl FnMut(sound_buffer::Store),
    ) -> Result<sound_buffer::ReleaseOutcome, BufferError> {
        self.buffers.release_4cd80(id, observe)
    }
    pub(crate) fn parts_mut(
        &mut self,
    ) -> (
        &mut ContextInitState,
        &mut BufferContext,
        &mut StreamContext,
    ) {
        (&mut self.core, &mut self.buffers, &mut self.streams)
    }
}
fn required(state: &ContextInitState, offset: u32) -> Result<u32, TransferError> {
    state
        .context_word(offset)
        .map_err(TransferError::Core)?
        .ok_or(TransferError::Missing { offset })
}
fn prepare(
    state: &ContextInitState,
) -> Result<
    (
        BufferContext,
        StreamContext,
        crate::sound_cd_storage::CpuBuffers,
    ),
    TransferError,
> {
    if !state.completed() || state.transferred() {
        return Err(TransferError::IncompleteOrTransferred);
    }
    let base = state
        .context_base()
        .filter(|base| *base != 0 && *base == state.global_context())
        .ok_or(TransferError::IncompleteOrTransferred)?;
    let mode = required(state, 0x9C)?;
    let serial = required(state, 0xC4)?;
    let count = required(state, 0x94)?;
    let array_base = required(state, 0x98)?;
    let mut records = [BufferRecordInput::unknown(); 3];
    for (record, start) in records.iter_mut().zip([0xDCusize, 0x100, 0x124]) {
        let bytes = state
            .context()
            .bytes()
            .get(start..start.saturating_add(36))
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or(TransferError::HostAllocation)?;
        *record = BufferRecordInput::from_bytes(bytes);
    }
    let buffers = BufferContext::new(BufferContextInput {
        guest_base: base,
        mode,
        serial,
        records,
    })
    .map_err(TransferError::Buffer)?;
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(state.stream().slots().len())
        .map_err(|_| TransferError::HostAllocation)?;
    for slot in state.stream().slots() {
        let mut input = StreamSlotInput::unknown();
        for (word, offset) in slot.words().iter().zip((0u32..0x68).step_by(4)) {
            if let Some(word) = word {
                input
                    .set_word(offset, *word)
                    .map_err(TransferError::Stream)?;
            }
        }
        slots.push(input);
    }
    let streams = StreamContext::new(StreamContextInput {
        guest_base: base,
        array_base,
        count,
        slots,
    })
    .map_err(TransferError::Stream)?;
    let cpu =
        crate::sound_cd_storage::CpuBuffers::from_constructor(state).map_err(TransferError::Cpu)?;
    Ok((buffers, streams, cpu))
}
