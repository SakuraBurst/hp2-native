//! Native `4FB60` ADPCM marker upload using one retained local buffer and actual transfer calls.
//!
//! Host stepping bounds work at a completed chunk; it does not advance game time or complete DMA.
//! A false source poll retains the same owners and buffer until a real completion is delivered.
use crate::sound_context_init::ContextInitState;
use crate::sound_transfer::{self as transfer, Chunks};
use crate::sound_voice_init::SoundVoiceInit;

/// Completed local byte/word store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original instruction.
    pub pc: u32,
    /// Actual local address.
    pub address: u32,
    /// Original store width.
    pub width: u8,
    /// Value truncated to its store width.
    pub value: u32,
}
/// Ordered source effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Local buffer mutation.
    Store(Store),
    /// Offered `4C948` invocation; its return bits are ignored by `4FB60`.
    Enqueue {
        /// Original caller instruction.
        pc: u32,
        /// Original arguments.
        input: transfer::Input,
    },
    /// Offered `4C914` invocation.
    Poll {
        /// Original caller instruction.
        pc: u32,
    },
    /// Nested actual transfer-helper event.
    Transfer(transfer::Event),
}
/// Actual local 64-byte buffer; unwritten bytes remain unknown.
#[derive(Debug, PartialEq, Eq)]
pub struct Block {
    address: u32,
    bytes: [Option<u8>; 64],
}
impl Block {
    /// Diagnostic CPU address supplied by the native caller's local-storage owner.
    pub const fn address(&self) -> u32 {
        self.address
    }
    /// Current payload and independent byte validity.
    pub const fn bytes(&self) -> &[Option<u8>; 64] {
        &self.bytes
    }
    fn store<E>(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<E>> {
        let address = self.address.wrapping_add(offset);
        if address == 0 || !address.is_multiple_of(u32::from(width)) {
            return Err(Error::LocalAccess { pc, address, width });
        }
        let start = offset as usize;
        let end = start.saturating_add(usize::from(width));
        let bytes =
            self.bytes
                .get_mut(start..end)
                .ok_or(Error::LocalAccess { pc, address, width })?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = Some(value);
        }
        observe(Event::Store(Store {
            pc,
            address,
            width,
            value: if width == 1 { value & 0xFF } else { value },
        }));
        Ok(())
    }
}
/// Required transfer operations with access to the actual local CPU source bytes.
pub trait Transfers {
    /// Service-specific failure retaining its completed prefix.
    type Error;
    /// Executes `4C948`; the return is not interpreted as success/failure by this caller.
    fn enqueue(
        &mut self,
        input: transfer::Input,
        block: &Block,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error>;
    /// Executes one actual `4C914` poll.
    fn poll(&mut self, block: &Block, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error>;
}
/// Required backend with the actual caller-local bytes, rather than an unresolved CPU pointer.
pub trait Backend<C: Chunks> {
    /// Required backend failure.
    type Error;
    /// Executes the SDK operation and may deliver an actual IRQ against these same owners.
    fn call(
        &mut self,
        call: transfer::Call,
        block: &Block,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        chunks: &mut C,
        observe: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Self::Error>;
}
struct Adapter<'a, B> {
    block: &'a Block,
    backend: &'a mut B,
}
impl<C: Chunks, B: Backend<C>> transfer::Backend<C> for Adapter<'_, B> {
    type Error = B::Error;
    fn call(
        &mut self,
        call: transfer::Call,
        context: &mut ContextInitState,
        voices: &mut SoundVoiceInit,
        chunks: &mut C,
        observe: &mut dyn FnMut(transfer::Event),
    ) -> Result<(), Self::Error> {
        self.backend
            .call(call, self.block, context, voices, chunks, observe)
    }
}
/// Same context, second command pool and descriptor/backend owners for the entire fill call.
pub struct NativeTransfers<'a, C, B> {
    context: &'a mut ContextInitState,
    voices: &'a mut SoundVoiceInit,
    chunks: &'a mut C,
    backend: &'a mut B,
}
impl<'a, C, B> NativeTransfers<'a, C, B> {
    /// Borrows actual native owners; transfer helpers enforce their private context binding.
    pub const fn new(
        context: &'a mut ContextInitState,
        voices: &'a mut SoundVoiceInit,
        chunks: &'a mut C,
        backend: &'a mut B,
    ) -> Self {
        Self {
            context,
            voices,
            chunks,
            backend,
        }
    }
}
impl<C: Chunks, B: Backend<C>> Transfers for NativeTransfers<'_, C, B> {
    type Error = transfer::Error<C::Error, B::Error>;
    fn enqueue(
        &mut self,
        input: transfer::Input,
        block: &Block,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        transfer::enqueue(
            self.context,
            self.voices,
            self.chunks,
            &mut Adapter {
                block,
                backend: self.backend,
            },
            input,
            |event| observe(Event::Transfer(event)),
        )
    }
    fn poll(&mut self, block: &Block, observe: &mut dyn FnMut(Event)) -> Result<u32, Self::Error> {
        transfer::poll(
            self.context,
            self.voices,
            self.chunks,
            &mut Adapter {
                block,
                backend: self.backend,
            },
            |event| observe(Event::Transfer(event)),
        )
    }
}
/// Execution status; `Continue` is a host work boundary, not a game wait or scheduler yield.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// One chunk completed; the next source segment is ready to execute.
    Continue,
    /// The original busy loop will poll again without changing its buffer.
    Waiting {
        /// Source `jal 4C914` instruction.
        pc: u32,
    },
    /// Actual nonzero final poll return bits.
    Returned(u32),
}
/// Terminal failure preserving the local and nested helper prefix.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// This call has already returned or failed.
    Terminal,
    /// Local source store could not complete.
    LocalAccess {
        /// Original store instruction.
        pc: u32,
        /// Failed target address.
        address: u32,
        /// Original width.
        width: u8,
    },
    /// Required transfer operation failed.
    Transfer(E),
}
/// Result of delivering an IRQ through the actual descriptor and backend owners.
pub type IrqResult<C, B> =
    Result<u32, Error<transfer::Error<<C as Chunks>::Error, <B as Backend<C>>::Error>>>;
#[derive(Clone, Copy)]
enum Stage {
    Entry,
    FirstWait,
    Middle(u32),
    MiddleWait(u32),
    Last,
    LastWait,
    Terminal,
}
/// One move-only fill invocation retaining its actual source payload and service owners.
pub struct Fill<T> {
    transfers: T,
    block: Block,
    address: u32,
    bytes: u32,
    stage: Stage,
}
impl<T: Transfers> Fill<T> {
    /// Takes original `a0/a1` and the caller-local buffer address (`sp+18` after allocation).
    pub const fn new(transfers: T, address: u32, bytes: u32, local_address: u32) -> Self {
        Self {
            transfers,
            block: Block {
                address: local_address,
                bytes: [None; 64],
            },
            address,
            bytes,
            stage: Stage::Entry,
        }
    }
    /// Actual local payload, including completed bytes after a failure.
    pub const fn block(&self) -> &Block {
        &self.block
    }
    /// Executes at most one completed upload, retaining false polls without synthesizing IRQs.
    pub fn step(&mut self, mut observe: impl FnMut(Event)) -> Result<Progress, Error<T::Error>> {
        let stage = std::mem::replace(&mut self.stage, Stage::Terminal);
        let wait = match stage {
            Stage::Terminal => return Err(Error::Terminal),
            Stage::Entry => {
                // 657BC's null branch skips the clear, then the caller's first word store faults.
                if self.block.address != 0 {
                    for offset in 0..64 {
                        self.block.store(0x657D4, offset, 1, 0, &mut observe)?;
                    }
                }
                for (pc, offset, value) in [
                    (0x4FBA4, 0, 0x60C),
                    (0x4FBAC, 0x10, 0x20C),
                    (0x4FBB0, 0x20, 0x20C),
                    (0x4FBB4, 0x30, 0x20C),
                ] {
                    self.block.store(pc, offset, 4, value, &mut observe)?;
                }
                self.enqueue(0x4FBBC, self.address, &mut observe)?;
                Stage::FirstWait
            }
            Stage::Middle(position) => {
                self.enqueue(0x4FBFC, self.address.wrapping_add(position), &mut observe)?;
                Stage::MiddleWait(position)
            }
            Stage::Last => {
                self.block.store(0x4FC3C, 0x30, 4, 0x30C, &mut observe)?;
                self.enqueue(
                    0x4FC44,
                    self.address.wrapping_add(self.bytes).wrapping_sub(0x40),
                    &mut observe,
                )?;
                Stage::LastWait
            }
            wait => wait,
        };
        let pc = match wait {
            Stage::FirstWait => 0x4FBC8,
            Stage::MiddleWait(_) => 0x4FC08,
            Stage::LastWait => 0x4FC50,
            _ => return Err(Error::Terminal),
        };
        observe(Event::Poll { pc });
        let result = self
            .transfers
            .poll(&self.block, &mut observe)
            .map_err(Error::Transfer)?;
        if result == 0 {
            self.stage = wait;
            return Ok(Progress::Waiting { pc });
        }
        let position = match wait {
            Stage::FirstWait => {
                self.block.store(0x4FBD8, 0, 4, 0x20C, &mut observe)?;
                0x40
            }
            Stage::MiddleWait(position) => position.wrapping_add(0x40),
            Stage::LastWait => return Ok(Progress::Returned(result)),
            _ => return Err(Error::Terminal),
        };
        self.stage = if position < self.bytes {
            Stage::Middle(position)
        } else {
            Stage::Last
        };
        Ok(Progress::Continue)
    }
    fn enqueue(
        &mut self,
        pc: u32,
        destination: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error<T::Error>> {
        let input = transfer::Input {
            chunk: 0,
            source: self.block.address,
            destination,
            bytes: 0x40,
        };
        observe(Event::Enqueue { pc, input });
        self.transfers
            .enqueue(input, &self.block, observe)
            .map_err(Error::Transfer)?;
        Ok(())
    }
}
impl<C: Chunks, B: Backend<C>> Fill<NativeTransfers<'_, C, B>> {
    /// Delivers an actual external IRQ while this call retains its command and local storage.
    pub fn complete_irq(&mut self, mut observe: impl FnMut(Event)) -> IrqResult<C, B> {
        if matches!(self.stage, Stage::Terminal) {
            return Err(Error::Terminal);
        }
        let t = &mut self.transfers;
        let result = transfer::complete_irq(
            t.context,
            t.voices,
            t.chunks,
            &mut Adapter {
                block: &self.block,
                backend: t.backend,
            },
            |event| observe(Event::Transfer(event)),
        )
        .map_err(Error::Transfer);
        if result.is_err() {
            self.stage = Stage::Terminal;
        }
        result
    }
}
