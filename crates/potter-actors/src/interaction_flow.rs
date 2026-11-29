//! The reached `op0xD9` construction prefix and its small post-construction script suffix.
//!
//! `fn_0004368C` pops a script record, reads five inline words through `fn_000435A8`, and calls the
//! object-construction subsystem `fn_00039618`. This module preserves that prefix as a typed
//! [`D9Request`]. [`crate::object_factory`] executes the reached native variant with explicit
//! allocator history; older explicit component completion remains available for comparison. Only a
//! completed result permits [`InteractionFlow::run_reached_suffix`] to execute the reached
//! `op0x109`, property-137 store, `op0x15E`, and `op0xB2` sequence.
//!
//! All script positions and record handles are byte offsets in `DPSX`, not guest pointers. No
//! interaction byte, reference RAM, or preconstructed object is an implicit input of this module.

use std::fmt;

/// The original handler of `op0xD9`.
pub const D9_HANDLER: u32 = 0x0004_368C;
/// The object-construction call made by that handler.
pub const D9_CONSTRUCTOR: u32 = 0x0003_9618;
/// Number of inline words consumed by `fn_000435A8` after the opcode.
pub const D9_INLINE_WORDS: usize = 5;
/// Number of stack words consumed by D9 and its constructor, including the record.
pub const D9_STACK_WORDS: usize = 3;
/// The property written by the reached suffix (`[0x0007F274]`).
pub const PROPERTY_137: i32 = 137;
/// The bit of the caller's `[obj+0xA0]` controlled by `op0x15E`.
pub const OBJECT_A0_BIT_80: u32 = 0x80;

/// A native object-table index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectId(usize);

impl ObjectId {
    /// Creates a handle; its validity is checked against the flow's explicit object count.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the object-table index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A native byte offset in the `DPSX` chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DpsxOffset(u32);

impl DpsxOffset {
    /// Creates an offset handle.
    pub const fn new(offset: u32) -> Self {
        Self(offset)
    }

    /// Returns the byte offset.
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A VM stack word with the pointer types needed by this flow kept distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackValue {
    /// A plain 32-bit word.
    Word(i32),
    /// A record passed to the object constructor.
    Record(DpsxOffset),
    /// A script return address consumed by `op0xB2`.
    Return(DpsxOffset),
}

/// The five raw words that `fn_000435A8` copies out of the script.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D9Inline {
    /// Inline words in their original order.
    pub words: [u32; D9_INLINE_WORDS],
}

/// Defined fields of the temporary structure passed to `fn_00039618`.
///
/// `fn_000435A8` writes the caller handle first, places inline word zero at `+4`, returns inline
/// word one separately through an output pointer, and places words two through four at `+8..+0x10`.
/// The D9 handler supplies the halfword at `+0x14` separately as [`D9Request::variant`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D9Temporary {
    /// Native caller handle at offset zero.
    pub caller: ObjectId,
    /// Raw inline word zero at offset four.
    pub word_04: u32,
    /// Raw inline words two through four at offsets eight, twelve and sixteen.
    pub words_08_10: [u32; 3],
    /// Original byte at offset `0x16`.
    pub byte_16: u8,
    /// Original byte at offset `0x17`.
    pub byte_17: u8,
    /// Original word at offset `0x18`.
    pub word_18: u32,
}

/// The transform argument source used by D9 (`caller + 0x24`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformSource {
    /// The three rotation words of the calling object.
    CallerRotation,
}

/// The exact decoded input of the `fn_00039618` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct D9Request {
    /// Calling object.
    pub caller: ObjectId,
    /// Record popped first by `fn_0004368C`.
    pub record: DpsxOffset,
    /// Five words consumed by `fn_000435A8`.
    pub inline: D9Inline,
    /// Decoded temporary fields; these are not five verbatim inline words.
    pub temporary: D9Temporary,
    /// Inline word one returned by the decoder and passed to the constructor in `a3`.
    pub constructor_argument_a3: u32,
    /// The two remaining constructor operands peeked in their original pop order (top first).
    /// They stay on the stack until the external constructor completes.
    pub constructor_operands: [i32; 2],
    /// Original `a1` source passed to the constructor.
    pub transform: TransformSource,
    /// Constructor variant selected by D9 (temporary halfword `+0x14 = 1`).
    pub variant: u16,
    /// Original caller stack argument (`[sp+0x10] = 1`, separate from the temporary structure).
    pub constructor_stack_argument: u32,
    /// Script position after the opcode and its five inline words.
    pub next_pc: DpsxOffset,
}

/// Maps the decoded D9 boundary to the native reached constructor without changing stack phase.
/// The caller still supplies the factory's reaching pool/frame history separately.
pub fn native_construction_request(
    request: &D9Request,
    globals: crate::object_factory::ConstructorGlobals,
) -> crate::object_factory::ConstructionRequest {
    crate::object_factory::ConstructionRequest {
        caller: crate::object_factory::ObjectId::new(request.caller.index()),
        record: crate::object_factory::RecordId::new(request.record.get()),
        variant: request.variant,
        word_18: request.temporary.word_18,
        operand_count: request.temporary.word_04,
        event_count: request.temporary.words_08_10[0] as u8,
        extra_frame_words: request.temporary.words_08_10[2],
        frame_base_words: request.constructor_argument_a3,
        bytes_16_17: [request.temporary.byte_16, request.temporary.byte_17],
        stack_argument: request.constructor_stack_argument,
        globals,
    }
}

/// Explicit initial state for the standalone component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlowInputs {
    /// Number of valid native object handles.
    pub object_count: usize,
    /// Calling object.
    pub caller: ObjectId,
    /// Initial script position.
    pub script_pc: DpsxOffset,
    /// Initial VM stack, deepest first.
    pub stack: Vec<StackValue>,
    /// Initial property-137 word.
    pub property_137: i32,
    /// Initial caller `[obj+0xA0]` word.
    pub object_a0: u32,
}

/// Result of the reached suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuffixOutcome {
    /// `op0xB2` popped a return address and control returned to it.
    Returned(DpsxOffset),
}

/// A malformed input, missing external state, or unsupported script branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FlowError {
    /// The native object count is zero or the caller is outside it.
    InvalidCaller {
        /// Caller index.
        caller: ObjectId,
        /// Number of valid objects.
        object_count: usize,
    },
    /// An explicitly supplied constructed object is outside the object table.
    InvalidConstructedObject {
        /// Supplied object index.
        object: ObjectId,
        /// Number of valid objects.
        object_count: usize,
    },
    /// A D9 request is already waiting for construction.
    ConstructionPending,
    /// The suffix was requested without the explicit constructor result.
    MissingConstruction,
    /// Native construction returned a different operand consumption from the reached D9 variant.
    UnexpectedConstructorConsumption {
        /// Number returned by the native constructor.
        actual: u32,
    },
    /// The script position is not the one required by the current stage.
    UnexpectedScriptPosition {
        /// Required position.
        expected: DpsxOffset,
        /// Actual position.
        actual: DpsxOffset,
    },
    /// Fewer than three stack words are available for D9 and its constructor.
    MissingD9Operands {
        /// Number of available words.
        available: usize,
    },
    /// A stack word has the wrong type for the original consumer.
    WrongStackType {
        /// Expected stack type.
        expected: &'static str,
    },
    /// Input ends before a required script word.
    TruncatedScript {
        /// Position of the required word.
        pc: DpsxOffset,
        /// Available script length.
        len: usize,
    },
    /// Script position arithmetic overflowed.
    ScriptPositionOverflow,
    /// The next opcode is outside this bounded flow.
    UnsupportedOpcode {
        /// Opcode position.
        pc: DpsxOffset,
        /// Low 16 bits of the script word.
        opcode: u16,
    },
    /// The suffix's property store targets an unported property.
    UnsupportedProperty {
        /// Store position.
        pc: DpsxOffset,
        /// Property number.
        property: i32,
    },
}

impl fmt::Display for FlowError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidCaller {
                caller,
                object_count,
            } => write!(
                f,
                "caller {} is outside the object table of {object_count} entries",
                caller.index()
            ),
            Self::InvalidConstructedObject {
                object,
                object_count,
            } => write!(
                f,
                "constructed object {} is outside the object table of {object_count} entries",
                object.index()
            ),
            Self::ConstructionPending => write!(f, "a D9 construction request is already pending"),
            Self::MissingConstruction => write!(f, "D9 construction has no explicit result"),
            Self::UnexpectedConstructorConsumption { actual } => write!(
                f,
                "native constructor consumed {actual} operands, expected the reached D9 pair"
            ),
            Self::UnexpectedScriptPosition { expected, actual } => write!(
                f,
                "script position is {:#x}, expected {:#x}",
                actual.get(),
                expected.get()
            ),
            Self::MissingD9Operands { available } => write!(
                f,
                "D9 needs three stack words, only {available} are available"
            ),
            Self::WrongStackType { expected } => write!(f, "D9 stack expected {expected}"),
            Self::TruncatedScript { pc, len } => write!(
                f,
                "script word at {:#x} is outside the {len:#x}-byte DPSX input",
                pc.get()
            ),
            Self::ScriptPositionOverflow => write!(f, "script position overflow"),
            Self::UnsupportedOpcode { pc, opcode } => {
                write!(f, "unsupported opcode {opcode:#x} at {:#x}", pc.get())
            }
            Self::UnsupportedProperty { pc, property } => write!(
                f,
                "unsupported property {property} store at {:#x}",
                pc.get()
            ),
        }
    }
}

impl std::error::Error for FlowError {}

fn next_pc(pc: DpsxOffset) -> Result<DpsxOffset, FlowError> {
    pc.get()
        .checked_add(4)
        .map(DpsxOffset::new)
        .ok_or(FlowError::ScriptPositionOverflow)
}

fn word(script: &[u8], pc: DpsxOffset) -> Result<u32, FlowError> {
    let offset = usize::try_from(pc.get()).map_err(|_| FlowError::TruncatedScript {
        pc,
        len: script.len(),
    })?;
    let end = offset.checked_add(4).ok_or(FlowError::TruncatedScript {
        pc,
        len: script.len(),
    })?;
    let bytes = script.get(offset..end).ok_or(FlowError::TruncatedScript {
        pc,
        len: script.len(),
    })?;
    let raw: [u8; 4] = bytes.try_into().map_err(|_| FlowError::TruncatedScript {
        pc,
        len: script.len(),
    })?;
    Ok(u32::from_le_bytes(raw))
}

fn opcode(script: &[u8], pc: DpsxOffset, expected: u16) -> Result<u32, FlowError> {
    let word = word(script, pc)?;
    let opcode = (word & 0xFFFF) as u16;
    if opcode != expected {
        return Err(FlowError::UnsupportedOpcode { pc, opcode });
    }
    Ok(word)
}

/// Standalone state of the reached D9 flow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InteractionFlow {
    object_count: usize,
    caller: ObjectId,
    script_pc: DpsxOffset,
    stack: Vec<StackValue>,
    pending: Option<D9Request>,
    constructed: Option<ObjectId>,
    object_7dcb0: Option<ObjectId>,
    object_7e46c: Option<ObjectId>,
    caller_object_dc: Option<ObjectId>,
    property_137: i32,
    object_a0: u32,
}

impl InteractionFlow {
    /// Creates a flow from explicit state; no reference completion is inferred.
    pub fn new(inputs: FlowInputs) -> Result<Self, FlowError> {
        if inputs.object_count == 0 || inputs.caller.index() >= inputs.object_count {
            return Err(FlowError::InvalidCaller {
                caller: inputs.caller,
                object_count: inputs.object_count,
            });
        }
        Ok(Self {
            object_count: inputs.object_count,
            caller: inputs.caller,
            script_pc: inputs.script_pc,
            stack: inputs.stack,
            pending: None,
            constructed: None,
            object_7dcb0: None,
            object_7e46c: None,
            caller_object_dc: None,
            property_137: inputs.property_137,
            object_a0: inputs.object_a0,
        })
    }

    /// Current script position.
    pub const fn script_pc(&self) -> DpsxOffset {
        self.script_pc
    }

    /// Current VM stack, deepest first.
    pub fn stack(&self) -> &[StackValue] {
        &self.stack
    }

    /// Pending constructor request, if any.
    pub const fn pending(&self) -> Option<&D9Request> {
        self.pending.as_ref()
    }

    /// Explicitly supplied constructor result.
    pub const fn constructed(&self) -> Option<ObjectId> {
        self.constructed
    }

    /// Object written by reached `op0x109` (`[0x0007DCB0]`).
    pub const fn object_7dcb0(&self) -> Option<ObjectId> {
        self.object_7dcb0
    }

    /// Constructor result linked at `[0x0007E46C]` by the completion bridge.
    pub const fn object_7e46c(&self) -> Option<ObjectId> {
        self.object_7e46c
    }

    /// Constructor result linked at caller `[obj+0xDC]` by the completion bridge.
    pub const fn caller_object_dc(&self) -> Option<ObjectId> {
        self.caller_object_dc
    }

    /// Current property-137 word.
    pub const fn property_137(&self) -> i32 {
        self.property_137
    }

    /// Current caller `[obj+0xA0]` word.
    pub const fn object_a0(&self) -> u32 {
        self.object_a0
    }

    /// Executes D9 through the call boundary of `fn_00039618`.
    ///
    /// The record is popped first. Five inline words are read in ascending address order. The two
    /// raw constructor operands are peeked top-first. Their pops occur inside the constructor and
    /// are mirrored only after native or explicit component completion.
    /// No object construction is simulated by this method.
    pub fn begin_d9(&mut self, script: &[u8]) -> Result<D9Request, FlowError> {
        if self.pending.is_some() {
            return Err(FlowError::ConstructionPending);
        }
        let pc = self.script_pc;
        opcode(script, pc, 0xD9)?;
        let inline = D9Inline {
            words: [
                word(script, next_pc(pc)?)?,
                word(script, next_pc(next_pc(pc)?)?)?,
                word(script, next_pc(next_pc(next_pc(pc)?)?)?)?,
                word(script, next_pc(next_pc(next_pc(next_pc(pc)?)?)?)?)?,
                word(script, next_pc(next_pc(next_pc(next_pc(next_pc(pc)?)?)?)?)?)?,
            ],
        };
        if self.stack.len() < D9_STACK_WORDS {
            return Err(FlowError::MissingD9Operands {
                available: self.stack.len(),
            });
        }
        let record_index = self
            .stack
            .len()
            .checked_sub(1)
            .ok_or(FlowError::MissingD9Operands {
                available: self.stack.len(),
            })?;
        let first_index = self
            .stack
            .len()
            .checked_sub(2)
            .ok_or(FlowError::MissingD9Operands {
                available: self.stack.len(),
            })?;
        let second_index = self
            .stack
            .len()
            .checked_sub(3)
            .ok_or(FlowError::MissingD9Operands {
                available: self.stack.len(),
            })?;
        let record = match self.stack.get(record_index) {
            Some(StackValue::Record(record)) => *record,
            _ => {
                return Err(FlowError::WrongStackType {
                    expected: "a DPSX record on top",
                });
            }
        };
        let first = match self.stack.get(first_index) {
            Some(StackValue::Word(value)) => *value,
            _ => {
                return Err(FlowError::WrongStackType {
                    expected: "a raw constructor top word",
                });
            }
        };
        let second = match self.stack.get(second_index) {
            Some(StackValue::Word(value)) => *value,
            _ => {
                return Err(FlowError::WrongStackType {
                    expected: "a raw constructor second word",
                });
            }
        };
        let mut next = pc;
        for _ in 0..=D9_INLINE_WORDS {
            next = next_pc(next)?;
        }
        let [word_04, argument_a3, word_08, word_0c, word_10] = inline.words;
        let request = D9Request {
            caller: self.caller,
            record,
            inline,
            temporary: D9Temporary {
                caller: self.caller,
                word_04,
                words_08_10: [word_08, word_0c, word_10],
                byte_16: 0x7F,
                byte_17: 0,
                word_18: 0,
            },
            constructor_argument_a3: argument_a3,
            constructor_operands: [first, second],
            transform: TransformSource::CallerRotation,
            variant: 1,
            constructor_stack_argument: 1,
            next_pc: next,
        };
        self.stack.pop();
        self.script_pc = next;
        self.pending = Some(request.clone());
        Ok(request)
    }

    /// Supplies the object produced by the external constructor, consumes its two operands and
    /// performs its two observed link
    /// writes: `[0x0007E46C] = object` and caller `[obj+0xDC] = object`.
    ///
    /// This is an explicit component boundary, not a native implementation of `fn_00039618`.
    pub fn complete_construction(&mut self, object: ObjectId) -> Result<(), FlowError> {
        if object.index() >= self.object_count {
            return Err(FlowError::InvalidConstructedObject {
                object,
                object_count: self.object_count,
            });
        }
        let request = self
            .pending
            .as_ref()
            .ok_or(FlowError::MissingConstruction)?;
        let expected = request.next_pc;
        if self.script_pc != expected {
            return Err(FlowError::UnexpectedScriptPosition {
                expected,
                actual: self.script_pc,
            });
        }
        for _ in 0..2 {
            self.stack.pop().ok_or(FlowError::MissingD9Operands {
                available: self.stack.len(),
            })?;
        }
        self.pending = None;
        self.constructed = Some(object);
        self.object_7e46c = Some(object);
        self.caller_object_dc = Some(object);
        Ok(())
    }

    /// Completes the flow from the real native constructor. Its own stack already lost the two
    /// operands; this method only synchronizes the flow's mirrored typed stack and link views.
    pub fn complete_native_construction(
        &mut self,
        created: crate::object_factory::Created,
    ) -> Result<(), FlowError> {
        if created.consumed_operands != 2 {
            return Err(FlowError::UnexpectedConstructorConsumption {
                actual: created.consumed_operands,
            });
        }
        let object = ObjectId::new(created.object.index());
        self.complete_construction(object)
    }

    /// Executes the reached suffix `0x109, 0x44, 0x40(137), 0x15E, 0xB2` after explicit
    /// construction. The `0x15E` inline word selects set versus clear of bit `0x80`; both original
    /// directions are implemented. No yield flag is changed.
    pub fn run_reached_suffix(&mut self, script: &[u8]) -> Result<SuffixOutcome, FlowError> {
        if self.pending.is_some() || self.constructed.is_none() {
            return Err(FlowError::MissingConstruction);
        }
        opcode(script, self.script_pc, 0x109)?;
        self.script_pc = next_pc(self.script_pc)?;
        self.object_7dcb0 = Some(self.caller);

        let immediate_pc = self.script_pc;
        let immediate_word = opcode(script, immediate_pc, 0x44)?;
        self.script_pc = next_pc(immediate_pc)?;
        self.stack
            .push(StackValue::Word((immediate_word as i32) >> 16));

        let store_pc = self.script_pc;
        let store_word = opcode(script, store_pc, 0x40)?;
        let property = (store_word as i32) >> 16;
        if property != PROPERTY_137 {
            return Err(FlowError::UnsupportedProperty {
                pc: store_pc,
                property,
            });
        }
        let value = self.stack.pop().ok_or(FlowError::WrongStackType {
            expected: "an immediate for property 137",
        })?;
        let StackValue::Word(value) = value else {
            return Err(FlowError::WrongStackType {
                expected: "a raw word for property 137",
            });
        };
        self.property_137 = value;
        self.script_pc = next_pc(store_pc)?;

        let flag_pc = self.script_pc;
        opcode(script, flag_pc, 0x15E)?;
        let inline_pc = next_pc(flag_pc)?;
        let set = word(script, inline_pc)? != 0;
        self.object_a0 = if set {
            self.object_a0 | OBJECT_A0_BIT_80
        } else {
            self.object_a0 & !OBJECT_A0_BIT_80
        };
        self.script_pc = next_pc(inline_pc)?;

        let return_pc = self.script_pc;
        opcode(script, return_pc, 0xB2)?;
        let value = self.stack.pop().ok_or(FlowError::WrongStackType {
            expected: "a return address for op0xB2",
        })?;
        let StackValue::Return(target) = value else {
            return Err(FlowError::WrongStackType {
                expected: "a DPSX return address for op0xB2",
            });
        };
        self.script_pc = next_pc(return_pc)?;
        self.script_pc = target;
        Ok(SuffixOutcome::Returned(target))
    }
}
