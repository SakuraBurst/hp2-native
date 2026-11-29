//! Bounded native components for the first script's opcodes `0x1AD`, `0x1B0` and `0x1E2`.
//!
//! The original dispatch table sends `0x1AD` through `0x0007061C` to `0x00045610`: it pops one
//! word, requests `word >> 12` payload words from the existing frame allocator, zero-fills them,
//! and pushes the payload address with the original wrapping `address << 10` conversion. Opcode
//! `0x1B0` goes through `0x00070628` to `0x000456C4`: it pops a value and then a compressed
//! pointer, and stores the complete value word at `pointer >> 10` in the `JR` delay slot.
//!
//! Opcode `0x1E2` goes through `0x000706F0` to `0x00045774`. It pops count, destination and source,
//! decodes both pointers with logical `>> 10`, and calls `0x0006595C` with `(count SRA 12) SLL 2`
//! in the jump delay slot. The callee returns zero without a source access for a null destination,
//! performs no copy for a nonpositive signed byte count, and otherwise copies bytewise forward.
//! Its overlap and already-completed writes on a later failure are preserved.
//!
//! [`FrameBlocks`] is the only allocator and mutable payload owner for constructor and script
//! allocations. [`InitialScriptCalls`] retains only successful-call diagnostics and terminal state.
//! Guest addresses exist only at this checked compatibility boundary; stable typed allocation IDs
//! and ranges remain authoritative. The operand `Vec<u32>` is only a raw stack boundary, not another
//! VM. Typed failures are terminal, so an advanced caller cannot retry after pops, allocation or
//! partial payload effects. Allocation exhaustion is not a typed failure: the original wrapper
//! skips the zero-fill and pushes zero.

use std::fmt;

use crate::actor_bootstrap::FrameId;
use crate::initial_objects::{
    FrameAllocation, FrameBlocks, FrameByteWrite, FrameError, FramePayloadValue,
    SecondaryFrameAddress,
};

/// Dispatch-table entry for opcode `0x1AD`.
pub const OP1AD_TABLE_ENTRY: u32 = 0x0007_061C;
/// Native wrapper for opcode `0x1AD`.
pub const OP1AD_HANDLER_PC: u32 = 0x0004_5610;
/// Allocation and zero-fill callee used by `0x1AD`.
pub const OP1AD_ALLOCATE_PC: u32 = 0x0004_8584;
/// First-fit callee reached by the allocation wrapper.
pub const OP1AD_FIRST_FIT_PC: u32 = 0x0004_83DC;
/// Byte-wise zero-fill callee reached by the allocation wrapper.
pub const OP1AD_MEMSET_PC: u32 = 0x0006_57BC;
/// Dispatch-table entry for opcode `0x1B0`.
pub const OP1B0_TABLE_ENTRY: u32 = 0x0007_0628;
/// Native wrapper for opcode `0x1B0`.
pub const OP1B0_HANDLER_PC: u32 = 0x0004_56C4;
/// Delay-slot store of opcode `0x1B0`.
pub const OP1B0_STORE_PC: u32 = 0x0004_56F0;
/// Dispatch-table entry for opcode `0x1E2`.
pub const OP1E2_TABLE_ENTRY: u32 = 0x0007_06F0;
/// Native wrapper for opcode `0x1E2`.
pub const OP1E2_HANDLER_PC: u32 = 0x0004_5774;
/// Forward byte-copy callee for opcode `0x1E2`.
pub const OP1E2_COPY_PC: u32 = 0x0006_595C;
/// Byte store in the copy loop.
pub const OP1E2_STORE_PC: u32 = 0x0006_5978;

/// A typed failure of a bounded call.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum NextCallError {
    /// The raw operand stack does not contain the words read by the wrapper.
    StackUnderflow {
        /// Opcode being executed.
        op: u32,
        /// Number of words required by the complete wrapper at this pop.
        needed: usize,
        /// Number of words available at entry or after an earlier pop.
        remaining: usize,
    },
    /// The shared frame owner rejected the operation.
    Frame {
        /// Opcode being executed.
        op: u32,
        /// Exact allocator, address or payload failure.
        source: FrameError,
    },
    /// Host size conversion failed before the operation could be represented.
    SizeOverflow {
        /// Opcode being executed.
        op: u32,
    },
    /// A compressed pointer does not name a live or released allocation of the shared owner.
    UnknownPointerOwner {
        /// Complete compressed operand.
        pointer: u32,
        /// Address after the original logical right shift by ten.
        address: u32,
    },
    /// A compressed pointer names an allocation that has since been released.
    PointerNotLive {
        /// Complete compressed operand.
        pointer: u32,
        /// Typed allocation identity.
        frame: FrameId,
    },
    /// A pointer is not aligned to the complete word used by `0x1B0`.
    UnalignedPointer {
        /// Complete compressed operand.
        pointer: u32,
        /// Address after the original logical right shift by ten.
        address: u32,
    },
    /// A complete word at the decoded address escapes the selected allocation.
    PointerOutsideAllocation {
        /// Complete compressed operand.
        pointer: u32,
        /// Typed allocation identity.
        frame: FrameId,
        /// Byte displacement from the allocation payload.
        offset: u32,
    },
    /// A diagnostic read requested payload without a reaching writer or observation.
    UninitializedPayload {
        /// Typed allocation identity.
        frame: FrameId,
        /// Zero-based payload word index.
        word: u32,
    },
    /// A diagnostic scalar read selected a typed non-scalar pointer.
    NonScalarPayload {
        /// Typed allocation identity.
        frame: FrameId,
        /// Zero-based payload word index.
        word: u32,
    },
}

impl fmt::Display for NextCallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StackUnderflow {
                op,
                needed,
                remaining,
            } => write!(
                f,
                "opcode {op:#x} needs {needed} operand words, only {remaining} remain"
            ),
            Self::Frame { op, source } => write!(f, "opcode {op:#x} frame operation: {source}"),
            Self::SizeOverflow { op } => write!(f, "opcode {op:#x} host size overflow"),
            Self::UnknownPointerOwner { pointer, address } => write!(
                f,
                "compressed pointer {pointer:#010x} (address {address:#010x}) has no frame owner"
            ),
            Self::PointerNotLive { pointer, frame } => write!(
                f,
                "compressed pointer {pointer:#010x} names released frame {}",
                frame.0
            ),
            Self::UnalignedPointer { pointer, address } => write!(
                f,
                "compressed pointer {pointer:#010x} decodes to unaligned address {address:#010x}"
            ),
            Self::PointerOutsideAllocation {
                pointer,
                frame,
                offset,
            } => write!(
                f,
                "compressed pointer {pointer:#010x} escapes frame {} at byte {offset:#x}",
                frame.0
            ),
            Self::UninitializedPayload { frame, word } => write!(
                f,
                "frame {} word {word} has no reaching writer or observation",
                frame.0
            ),
            Self::NonScalarPayload { frame, word } => write!(
                f,
                "frame {} word {word} is a typed non-scalar pointer",
                frame.0
            ),
        }
    }
}

impl std::error::Error for NextCallError {}

fn pointer_error(op: u32, pointer: u32, source: FrameError) -> NextCallError {
    match source {
        FrameError::UnknownGuestAddress { address, .. } => {
            NextCallError::UnknownPointerOwner { pointer, address }
        }
        FrameError::ReleasedGuestAddress { frame, .. } => {
            NextCallError::PointerNotLive { pointer, frame }
        }
        FrameError::UnalignedGuestAddress { address, .. } => {
            NextCallError::UnalignedPointer { pointer, address }
        }
        FrameError::GuestAddressOutsideAllocation { frame, offset, .. } => {
            NextCallError::PointerOutsideAllocation {
                pointer,
                frame,
                offset,
            }
        }
        FrameError::UninitializedPayload { frame, offset, .. } => {
            NextCallError::UninitializedPayload {
                frame,
                word: offset / 4,
            }
        }
        FrameError::NonScalarPayload { frame, offset, .. } => NextCallError::NonScalarPayload {
            frame,
            word: offset / 4,
        },
        other => NextCallError::Frame { op, source: other },
    }
}

/// Observable result of opcode `0x1AD`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op1adReport {
    /// Unsigned `word >> 12`, before conversion to a host allocation size.
    pub requested_words: u32,
    /// Allocation returned by the shared owner, or `None` on ordinary exhaustion.
    pub allocation: Option<FrameAllocation>,
    /// Uncompressed payload address, or zero on exhaustion.
    pub address: u32,
    /// Complete pushed word after wrapping `address << 10`.
    pub compressed: u32,
    /// Number of bytes zero-filled by the allocation wrapper.
    pub zeroed_bytes: u32,
}

/// One complete payload store of opcode `0x1B0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op1b0Report {
    /// Original storing instruction, in the `JR` delay slot.
    pub pc: u32,
    /// Typed allocation selected by the compressed pointer.
    pub frame: FrameId,
    /// Zero-based payload word index.
    pub word: u32,
    /// Decoded guest address, retained only as a compatibility diagnostic.
    pub address: u32,
    /// Complete stored word.
    pub value: u32,
}

/// Observable result of opcode `0x1E2`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op1e2Report {
    /// Complete count operand before the arithmetic shift.
    pub count: u32,
    /// Signed byte count after `(count SRA 12) SLL 2`.
    pub signed_bytes: i32,
    /// Decoded source address.
    pub source: u32,
    /// Decoded destination address.
    pub destination: u32,
    /// Number of forward byte-writes completed by the callee.
    pub copied_bytes: usize,
    /// Original callee result: zero for null destination, otherwise its initial value.
    pub return_address: u32,
}

/// Successful events issued by this component.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum NextCallEvent {
    /// Allocation, zero-fill and compressed-pointer push.
    Op1ad(Op1adReport),
    /// Complete payload-word store.
    Op1b0(Op1b0Report),
    /// Complete forward byte copy, including a null or nonpositive-count no-op.
    Op1e2(Op1e2Report),
}

/// Successful-call diagnostics and terminal state; all allocator and payload state stays external.
#[derive(Clone, Debug, Default, hp2_checkpoint::Snapshot)]
pub struct InitialScriptCalls {
    events: Vec<NextCallEvent>,
    terminal: Option<NextCallError>,
}

impl InitialScriptCalls {
    /// Creates an empty component with no implicit allocations or payload history.
    pub const fn new() -> Self {
        Self {
            events: Vec::new(),
            terminal: None,
        }
    }

    /// Successful calls in execution order.
    pub fn events(&self) -> &[NextCallEvent] {
        &self.events
    }

    /// Takes diagnostics without resetting shared allocations, payloads or terminal state.
    pub fn take_events(&mut self) -> Vec<NextCallEvent> {
        std::mem::take(&mut self.events)
    }

    /// First typed failure, retained to reject every later opcode attempt identically.
    pub const fn terminal(&self) -> Option<&NextCallError> {
        self.terminal.as_ref()
    }

    fn check_terminal(&self) -> Result<(), NextCallError> {
        match &self.terminal {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn finish<T>(&mut self, result: Result<T, NextCallError>) -> Result<T, NextCallError> {
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    fn pop(stack: &mut Vec<u32>, op: u32, needed: usize) -> Result<u32, NextCallError> {
        let remaining = stack.len();
        stack.pop().ok_or(NextCallError::StackUnderflow {
            op,
            needed,
            remaining,
        })
    }

    /// Executes the complete `0x45610` wrapper and its established allocation callees.
    pub fn op_1ad(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
    ) -> Result<Op1adReport, NextCallError> {
        self.check_terminal()?;
        let result = self.op_1ad_inner(frames, stack);
        self.finish(result)
    }

    fn op_1ad_inner(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
    ) -> Result<Op1adReport, NextCallError> {
        let word = Self::pop(stack, 0x1AD, 1)?;
        let requested_words = word >> 12;
        let requested = usize::try_from(requested_words)
            .map_err(|_| NextCallError::SizeOverflow { op: 0x1AD })?;
        let allocation = match frames.allocate(requested) {
            Ok(allocation) => allocation,
            Err(FrameError::Exhausted { .. }) => {
                stack.push(0);
                let report = Op1adReport {
                    requested_words,
                    allocation: None,
                    address: 0,
                    compressed: 0,
                    zeroed_bytes: 0,
                };
                self.events.push(NextCallEvent::Op1ad(report));
                return Ok(report);
            }
            Err(source) => return Err(NextCallError::Frame { op: 0x1AD, source }),
        };
        let address = frames
            .guest_address(SecondaryFrameAddress {
                frame: allocation.id,
                word: 0,
            })
            .map_err(|source| NextCallError::Frame { op: 0x1AD, source })?;
        let compressed = address.wrapping_shl(10);
        let zeroed_bytes = requested_words
            .checked_mul(4)
            .ok_or(NextCallError::SizeOverflow { op: 0x1AD })?;
        for word in 0..requested_words {
            let displacement = word
                .checked_mul(4)
                .ok_or(NextCallError::SizeOverflow { op: 0x1AD })?;
            let destination = address
                .checked_add(displacement)
                .ok_or(NextCallError::SizeOverflow { op: 0x1AD })?;
            frames
                .write_word(destination, 0)
                .map_err(|source| pointer_error(0x1AD, compressed, source))?;
        }
        stack.push(compressed);
        let report = Op1adReport {
            requested_words,
            allocation: Some(allocation),
            address,
            compressed,
            zeroed_bytes,
        };
        self.events.push(NextCallEvent::Op1ad(report));
        Ok(report)
    }

    /// Executes `45660 -> 482E0`: pop a compressed payload start, release its
    /// live allocation and preserve every source metadata store and coalescing step.
    pub fn op_1ae(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
        observer: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<(), NextCallError> {
        self.check_terminal()?;
        let result = (|| {
            let pointer = Self::pop(stack, 0x1AE, 1)?;
            let resolved = frames
                .resolve_guest_address(pointer >> 10, 1)
                .map_err(|source| pointer_error(0x1AE, pointer, source))?;
            if resolved.offset != 0 {
                return Err(NextCallError::PointerOutsideAllocation {
                    pointer,
                    frame: resolved.frame,
                    offset: resolved.offset,
                });
            }
            frames
                .free_observed(resolved.frame, observer)
                .map_err(|source| NextCallError::Frame { op: 0x1AE, source })
        })();
        self.finish(result)
    }

    /// Executes `0x456C4`, including the complete word store in its return delay slot.
    pub fn op_1b0(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
    ) -> Result<Op1b0Report, NextCallError> {
        self.check_terminal()?;
        let result = self.op_1b0_inner(frames, stack);
        self.finish(result)
    }

    fn op_1b0_inner(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
    ) -> Result<Op1b0Report, NextCallError> {
        let value = Self::pop(stack, 0x1B0, 2)?;
        let pointer = Self::pop(stack, 0x1B0, 1)?;
        self.store_1b0(frames, pointer, FramePayloadValue::Word(value), value)
    }

    /// Stores an already-popped VM value without erasing a relocated pointer handle.
    /// `value_bits` is used only for the source store diagnostic; the payload retains `value`.
    pub fn op_1b0_value(
        &mut self,
        frames: &mut FrameBlocks,
        pointer: u32,
        value: FramePayloadValue,
        value_bits: u32,
    ) -> Result<Op1b0Report, NextCallError> {
        self.check_terminal()?;
        let result = self.store_1b0(frames, pointer, value, value_bits);
        self.finish(result)
    }

    fn store_1b0(
        &mut self,
        frames: &mut FrameBlocks,
        pointer: u32,
        value: FramePayloadValue,
        value_bits: u32,
    ) -> Result<Op1b0Report, NextCallError> {
        let address = pointer >> 10;
        let resolved = frames
            .write_word_value(address, value)
            .map_err(|source| pointer_error(0x1B0, pointer, source))?;
        let report = Op1b0Report {
            pc: OP1B0_STORE_PC,
            frame: resolved.frame,
            word: resolved.offset / 4,
            address,
            value: value_bits,
        };
        self.events.push(NextCallEvent::Op1b0(report));
        Ok(report)
    }

    /// Executes `0x45774` and `0x6595C` without reporting individual byte-writes.
    pub fn op_1e2(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
    ) -> Result<Op1e2Report, NextCallError> {
        self.op_1e2_observed(frames, stack, |_| {})
    }

    /// Executes the copy and reports each successful store before the next source read.
    pub fn op_1e2_observed(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
        written: impl FnMut(FrameByteWrite),
    ) -> Result<Op1e2Report, NextCallError> {
        self.check_terminal()?;
        let result = self.op_1e2_inner(frames, stack, written);
        self.finish(result)
    }

    fn op_1e2_inner(
        &mut self,
        frames: &mut FrameBlocks,
        stack: &mut Vec<u32>,
        written: impl FnMut(FrameByteWrite),
    ) -> Result<Op1e2Report, NextCallError> {
        let count = Self::pop(stack, 0x1E2, 3)?;
        let destination_pointer = Self::pop(stack, 0x1E2, 2)?;
        let source_pointer = Self::pop(stack, 0x1E2, 1)?;
        let source = source_pointer >> 10;
        let destination = destination_pointer >> 10;
        let signed_bytes = ((count as i32) >> 12).wrapping_shl(2);
        let copied_bytes = if destination == 0 || signed_bytes <= 0 {
            0
        } else {
            let bytes = usize::try_from(signed_bytes)
                .map_err(|_| NextCallError::SizeOverflow { op: 0x1E2 })?;
            frames
                .copy_bytes_observed(source, destination, bytes, written)
                .map_err(|source| NextCallError::Frame { op: 0x1E2, source })?
        };
        let report = Op1e2Report {
            count,
            signed_bytes,
            source,
            destination,
            copied_bytes,
            return_address: if destination == 0 { 0 } else { destination },
        };
        self.events.push(NextCallEvent::Op1e2(report));
        Ok(report)
    }

    /// Reads a defined scalar payload word through the same owner used by every call.
    pub fn payload_word(
        &self,
        frames: &FrameBlocks,
        frame: FrameId,
        word: u32,
    ) -> Result<u32, NextCallError> {
        let address = frames
            .guest_address(SecondaryFrameAddress { frame, word })
            .map_err(|source| pointer_error(0x1B0, 0, source))?;
        match frames
            .read_word(address)
            .map_err(|source| pointer_error(0x1B0, 0, source))?
        {
            FramePayloadValue::Word(value) => Ok(value),
            FramePayloadValue::Unknown => Err(NextCallError::UninitializedPayload { frame, word }),
            FramePayloadValue::Dpsx(_) | FramePayloadValue::Handle(_) => {
                Err(NextCallError::NonScalarPayload { frame, word })
            }
        }
    }
}
