//! Native transfer command producer/completion helpers `4C7D4`, `4C83C`, `4C914`, `4C948`, `4CA2C`.
//!
//! They mutate the actual second command pool constructed by `4D5C0`. DMA and source-descriptor
//! accesses remain required fallible services. A call or IRQ is never inferred from elapsed ticks.
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent, ContextInitState};
use crate::sound_voice_init::{SoundVoiceInit, VoiceAccessError, VoiceInitEvent};

/// Required lookup of actual loader/stream descriptors referenced by transfer commands.
pub trait Chunks {
    /// Descriptor lookup/write failure.
    type Error;
    /// Reads a word from an actual descriptor; no guest RAM lookup is implied.
    fn word(&self, address: u32, offset: u32, pc: u32) -> Result<u32, Self::Error>;
    /// Completes a source word store in the same descriptor owner.
    fn store(&mut self, address: u32, offset: u32, pc: u32, value: u32) -> Result<(), Self::Error>;
}
/// Exact external transfer call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Call {
    /// `659EC` with the destination SPU address.
    SetAddress(u32),
    /// `666FC` with CPU source pointer and the source-rounded byte count.
    Write {
        /// Source CPU pointer.
        source: u32,
        /// Rounded byte request.
        bytes: u32,
    },
}
/// Real backend service; it may deliver an actual completion IRQ against these same owners.
pub trait Backend<C: Chunks> {
    /// Backend failure.
    type Error;
    /// Executes the offered call. Return bits are ignored by these source callers.
    fn call(
        &mut self,
        call: Call,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        chunks: &mut C,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error>;
}
/// Completed descriptor store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ChunkStore {
    /// Source instruction.
    pub pc: u32,
    /// Actual target address.
    pub address: u32,
    /// Stored word.
    pub value: u32,
}
/// Source-ordered transfer diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Actual context store.
    Context(ContextInitEvent),
    /// Actual second-pool command store.
    Command(VoiceInitEvent),
    /// Actual descriptor store.
    Chunk(ChunkStore),
    /// Offered backend call before its own effects or failure.
    Call {
        /// Original `jal` instruction.
        pc: u32,
        /// Full call arguments.
        call: Call,
    },
}
/// Failure retaining all preceding completed stores.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<C, B> {
    /// The command pool was not constructed through this native context.
    ForeignOwner,
    /// Required source bytes are unknown.
    Missing {
        /// Source read.
        pc: u32,
        /// Required guest address.
        address: u32,
    },
    /// Pointer does not resolve in the actual second command pool.
    ForeignCommand {
        /// Source read.
        pc: u32,
        /// Rejected pointer.
        address: u32,
    },
    /// Core access failed.
    Context(ContextInitAccessError),
    /// Command access failed.
    Command(VoiceAccessError),
    /// Descriptor access failed.
    Chunk(C),
    /// Required backend call failed.
    Backend(B),
    /// Malformed links did not reach a valid/free command within the owned pool bound.
    LinkLoop,
}
/// Original arguments of `4C948` after the context pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Input {
    /// Optional descriptor pointer (`a1`), zero for direct memory uploads.
    pub chunk: u32,
    /// CPU data pointer (`a2`).
    pub source: u32,
    /// SPU destination address (`a3`).
    pub destination: u32,
    /// Fifth stack argument, rounded to 64 bytes with wrapping source arithmetic.
    pub bytes: u32,
}
/// Executes `4C948`; a busy command is an ordinary return of its nonzero flag bits.
pub fn enqueue<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    input: Input,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<C::Error, B::Error>> {
    guard(context, voices)?;
    let command = cword(context, 0x3C, 0x4C95C)?;
    let busy = vword(voices, command, 4, 0x4C964)?;
    if busy != 0 {
        return Ok(busy);
    }
    let depth = cword(context, 0x30, 0x4C974)?.wrapping_add(1);
    cstore(context, 0x4C980, 0x30, depth, &mut observe)?;
    for (pc, offset, value) in [
        (0x4C984, 0x18, input.chunk),
        (0x4C988, 0xC, input.source),
        (0x4C98C, 0x10, input.destination),
        (0x4C9A0, 8, input.bytes.wrapping_add(0x3F) & 0xFFFFFFC0),
        (0x4C9AC, 4, 1),
    ] {
        vstore(voices, command, pc, offset, value, &mut observe)?;
    }
    let (pc, serial) = if input.chunk == 0 {
        (0x4C9BC, 0)
    } else {
        (
            0x4C9B8,
            chunks
                .word(input.chunk, 0x5C, 0x4C9B0)
                .map_err(Error::Chunk)?,
        )
    };
    vstore(voices, command, pc, 0x14, serial, &mut observe)?;
    let next = vword(voices, command, 0, 0x4C9C0)?;
    let head = cword(context, 0x38, 0x4C9C4)?;
    cstore(context, 0x4C9D0, 0x3C, next, &mut observe)?;
    if head == command {
        start(
            context,
            voices,
            chunks,
            backend,
            command,
            [
                0x4C9D8, 0x4C9E0, 0x4C9E4, 0x4C9E8, 0x4C9EC, 0x4C9F8, 0x4C9FC, 0x4CA00,
            ],
            &mut observe,
        )?;
    }
    let depth = cword(context, 0x30, 0x4CA08)?.wrapping_sub(1);
    cstore(context, 0x4CA14, 0x30, depth, &mut observe)?;
    Ok(depth)
}
/// Executes `4C914`, including one deferred completion processed by `4C83C`.
pub fn poll<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<C::Error, B::Error>> {
    service_deferred(context, voices, chunks, backend, &mut observe)?;
    let head = cword(context, 0x38, 0x4C928)?;
    let tail = cword(context, 0x3C, 0x4C92C)?;
    Ok(u32::from(head == tail))
}
/// Executes `4C83C`, the mandatory deferred-completion prefix also called at `4D8C0`.
pub fn service_deferred<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    mut observe: impl FnMut(Event),
) -> Result<(), Error<C::Error, B::Error>> {
    guard(context, voices)?;
    let pending = cword(context, 0x34, 0x4C850)?;
    if pending != 0 {
        complete(
            context,
            voices,
            chunks,
            backend,
            Some(pending),
            &mut observe,
        )?;
    }
    Ok(())
}
/// Executes a delivered `4CA2C` IRQ. A nonzero critical depth defers it through context `+34`.
pub fn complete_irq<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    mut observe: impl FnMut(Event),
) -> Result<u32, Error<C::Error, B::Error>> {
    guard(context, voices)?;
    if cword(context, 0x30, 0x4CA40)? != 0 {
        let pending = cword(context, 0x34, 0x4CA50)?.wrapping_add(1);
        cstore(context, 0x4CA60, 0x34, pending, &mut observe)?;
    } else {
        complete(context, voices, chunks, backend, None, &mut observe)?;
    }
    Ok(0)
}
fn complete<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    pending: Option<u32>,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<C::Error, B::Error>> {
    let deferred = pending.is_some();
    let head = cword(context, 0x38, if deferred { 0x4C860 } else { 0x4CA64 })?;
    let chunk = vword(voices, head, 0x18, if deferred { 0x4C868 } else { 0x4CA6C })?;
    if let Some(pending) = pending {
        cstore(context, 0x4C86C, 0x34, pending.wrapping_sub(1), observe)?;
    }
    vstore(
        voices,
        head,
        if deferred { 0x4C874 } else { 0x4CA78 },
        4,
        0,
        observe,
    )?;
    if chunk != 0 {
        let serial = chunks
            .word(chunk, 0x5C, if deferred { 0x4C878 } else { 0x4CA7C })
            .map_err(Error::Chunk)?;
        let expected = vword(voices, head, 0x14, if deferred { 0x4C87C } else { 0x4CA80 })?;
        if serial == expected {
            for (offset, read, amount_pc, store) in if deferred {
                [
                    (0x20, 0x4C88C, 0x4C890, 0x4C89C),
                    (0x34, 0x4C8A0, 0x4C8A4, 0x4C8B0),
                ]
            } else {
                [
                    (0x20, 0x4CA90, 0x4CA94, 0x4CAA0),
                    (0x34, 0x4CAA4, 0x4CAA8, 0x4CAB4),
                ]
            } {
                let old = chunks.word(chunk, offset, read).map_err(Error::Chunk)?;
                let amount = vword(voices, head, 8, amount_pc)?;
                let value = old.wrapping_add(amount);
                chunks
                    .store(chunk, offset, store, value)
                    .map_err(Error::Chunk)?;
                observe(Event::Chunk(ChunkStore {
                    pc: store,
                    address: chunk.wrapping_add(offset),
                    value,
                }));
            }
        }
    }
    let next = next_valid::<C, B>(voices, chunks, head, observe)?;
    let tail = cword(context, 0x3C, if deferred { 0x4C8BC } else { 0x4CAC0 })?;
    if next != tail {
        start(
            context,
            voices,
            chunks,
            backend,
            next,
            if deferred {
                [
                    0x4C8D0, 0x4C8D4, 0x4C8D8, 0x4C8DC, 0x4C8E0, 0x4C8EC, 0x4C8F0, 0x4C8F4,
                ]
            } else {
                [
                    0x4CAD4, 0x4CAD8, 0x4CADC, 0x4CAE0, 0x4CAE4, 0x4CAF0, 0x4CAF4, 0x4CAF8,
                ]
            },
            observe,
        )?;
    }
    cstore(
        context,
        if deferred { 0x4C8FC } else { 0x4CB00 },
        0x38,
        next,
        observe,
    )
}
fn next_valid<C: Chunks, B: Backend<C>>(
    voices: &mut SoundVoiceInit,
    chunks: &C,
    mut command: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<u32, Error<C::Error, B::Error>> {
    for _ in 0..voices.commands().len().saturating_add(1) {
        command = vword(voices, command, 0, 0x4C81C)?;
        if vword(voices, command, 4, 0x4C824)? == 0 {
            return Ok(command);
        }
        let chunk = vword(voices, command, 0x18, 0x4C7DC)?;
        if chunk == 0 {
            return Ok(command);
        }
        if chunks.word(chunk, 0, 0x4C7F4).map_err(Error::Chunk)? != 0 {
            let serial = chunks.word(chunk, 0x5C, 0x4C804).map_err(Error::Chunk)?;
            if serial == vword(voices, command, 0x14, 0x4C808)? {
                return Ok(command);
            }
        }
        vstore(voices, command, 0x4C818, 4, 0, observe)?;
    }
    Err(Error::LinkLoop)
}
fn start<C: Chunks, B: Backend<C>>(
    context: &mut ContextInitState,
    voices: &mut SoundVoiceInit,
    chunks: &mut C,
    backend: &mut B,
    command: u32,
    pcs: [u32; 8],
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<C::Error, B::Error>> {
    let [
        read,
        store_flag,
        store_source,
        read_dest,
        set_pc,
        read_size,
        read_source,
        write_pc,
    ] = pcs;
    let source = vword(voices, command, 0xC, read)?;
    vstore(voices, command, store_flag, 4, 2, observe)?;
    cstore(context, store_source, 0xB0, source, observe)?;
    let destination = vword(voices, command, 0x10, read_dest)?;
    let call = Call::SetAddress(destination);
    observe(Event::Call { pc: set_pc, call });
    backend
        .call(call, context, voices, chunks, observe)
        .map_err(Error::Backend)?;
    let bytes = vword(voices, command, 8, read_size)?;
    let source = cword(context, 0xB0, read_source)?;
    let call = Call::Write { source, bytes };
    observe(Event::Call { pc: write_pc, call });
    backend
        .call(call, context, voices, chunks, observe)
        .map_err(Error::Backend)
}
fn guard<C, B>(context: &ContextInitState, voices: &SoundVoiceInit) -> Result<(), Error<C, B>> {
    if voices.belongs_to(context.identity()) {
        Ok(())
    } else {
        Err(Error::ForeignOwner)
    }
}
fn cword<C, B>(context: &ContextInitState, offset: u32, pc: u32) -> Result<u32, Error<C, B>> {
    context
        .context_word(offset)
        .map_err(Error::Context)?
        .ok_or(Error::Missing {
            pc,
            address: context.global_context().wrapping_add(offset),
        })
}
fn cstore<C, B>(
    context: &mut ContextInitState,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<C, B>> {
    context
        .store_context_word(pc, offset, value, &mut |e| observe(Event::Context(e)))
        .map_err(Error::Context)
}
fn vword<C, B>(
    voices: &SoundVoiceInit,
    command: u32,
    offset: u32,
    pc: u32,
) -> Result<u32, Error<C, B>> {
    let index = voices.command_index(command).ok_or(Error::ForeignCommand {
        pc,
        address: command,
    })?;
    voices
        .commands()
        .get(index)
        .and_then(|c| c.word(offset))
        .flatten()
        .ok_or(Error::Missing {
            pc,
            address: command.wrapping_add(offset),
        })
}
fn vstore<C, B>(
    voices: &mut SoundVoiceInit,
    command: u32,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), Error<C, B>> {
    let index = voices.command_index(command).ok_or(Error::ForeignCommand {
        pc,
        address: command,
    })?;
    voices
        .store_command_word(index, pc, offset, value, &mut |e| {
            observe(Event::Command(e))
        })
        .map_err(Error::Command)
}
