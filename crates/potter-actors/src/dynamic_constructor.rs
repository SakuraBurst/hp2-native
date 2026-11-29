//! Source-ordered primary `fn_00039618` kernel over a borrowed constructor owner.
//!
//! The owner supplies every object, frame, list, global and matrix effect. This module has no
//! object/frame storage, journal, record parser or stack copy. Secondary selection and nonzero
//! descriptor `+0x18` are explicit pre-allocation boundaries in this milestone.

use std::fmt;

use crate::object_factory::{
    ConstructionRequest, EngineAddress, FrameAddress, FrameId, ObjectAddress, ObjectId, ObjectValue,
};

/// Borrowed mutable owners required by the primary constructor.
pub trait ConstructorOwner {
    /// Adapter error, including every typed kernel boundary.
    type Error: From<ConstructorError>;

    /// Reads a scalar global at its original instruction, including conditional color bytes.
    /// The dynamic kernel uses this owner rather than the standalone request's global snapshot.
    fn read_global(&mut self, address: u32, width: u32, pc: u32) -> Result<u32, Self::Error>;

    /// Reads an object field at the instruction that performs the original load.
    fn read_object(
        &mut self,
        object: ObjectId,
        offset: u32,
        width: u32,
        pc: u32,
    ) -> Result<ObjectValue, Self::Error>;

    /// Writes an object field at the instruction that performs the original store.
    fn write_object(
        &mut self,
        object: ObjectId,
        offset: u32,
        width: u32,
        value: ObjectValue,
        pc: u32,
    ) -> Result<(), Self::Error>;

    /// Allocates a primary object, preserving the adapter's count/free-head order and journal.
    fn allocate_primary(&mut self) -> Result<Option<ObjectId>, Self::Error>;

    /// Allocates and zero-fills a frame in the actual shared frame owner.
    fn allocate_frame(&mut self, words: u32) -> Result<Option<FrameId>, Self::Error>;

    /// Reads a frame word at the original load site.
    fn read_frame(&mut self, address: FrameAddress, pc: u32) -> Result<ObjectValue, Self::Error>;

    /// Writes a frame word at the original store site.
    fn write_frame(
        &mut self,
        address: FrameAddress,
        value: ObjectValue,
        pc: u32,
    ) -> Result<(), Self::Error>;

    /// Rebuilds the matrix through the actual native `fn_00039490` implementation.
    fn rebuild_matrix(&mut self, object: ObjectId) -> Result<(), Self::Error>;

    /// Reads the primary list head.
    fn primary_head(&mut self) -> Result<Option<ObjectId>, Self::Error>;

    /// Writes the primary list head.
    fn set_primary_head(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error>;

    /// Reads the mutable saved-next global before the tail-path comparison.
    fn saved_next(&mut self) -> Result<Option<ObjectId>, Self::Error>;

    /// Writes the mutable saved-next global.
    fn set_saved_next(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error>;
}

/// Typed unsupported input or address/value shape at its exact source PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConstructorError {
    /// This milestone does not implement the selected pool/descriptor variant.
    UnsupportedVariant {
        /// Descriptor halfword `+0x14`.
        variant: u16,
        /// Descriptor word `+0x18`.
        word_18: u32,
        /// First unsupported predicate/read.
        pc: u32,
    },
    /// An original address or scalar load had an unrepresented typed value.
    UnexpectedValue {
        /// Instruction requiring another shape.
        pc: u32,
        /// Required shape or operation.
        expected: &'static str,
        /// Actual typed value.
        actual: ObjectValue,
    },
}

impl fmt::Display for ConstructorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVariant {
                variant,
                word_18,
                pc,
            } => write!(
                f,
                "dynamic constructor variant {variant:#x}, word18 {word_18:#x} is unsupported at {pc:#010x}"
            ),
            Self::UnexpectedValue {
                pc,
                expected,
                actual,
            } => write!(
                f,
                "dynamic constructor expected {expected} at {pc:#010x}, got {actual:?}"
            ),
        }
    }
}

impl std::error::Error for ConstructorError {}

/// Successful construction and list insertion, including an original null frame allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Created {
    /// New primary object returned by the owner.
    pub object: ObjectId,
    /// New frame, or `None` after the original null allocation path.
    pub frame: Option<FrameId>,
    /// Operands consumed by the constructor's own loop.
    pub consumed_operands: u32,
}

/// Original object-return outcomes of the supported primary kernel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Construction {
    /// Nonzero object return after the selected list branch.
    Created(Created),
    /// Zero return after pool exhaustion and operand-only SP updates.
    Exhausted {
        /// Operands consumed by `fn_000395D4`.
        consumed_operands: u32,
    },
}

fn unexpected(pc: u32, expected: &'static str, actual: ObjectValue) -> ConstructorError {
    ConstructorError::UnexpectedValue {
        pc,
        expected,
        actual,
    }
}

fn raw_word(value: ObjectValue, pc: u32) -> Result<u32, ConstructorError> {
    match value {
        ObjectValue::Word(word) => Ok(word),
        other => Err(unexpected(pc, "raw word", other)),
    }
}

fn object_link(value: ObjectValue, pc: u32) -> Result<Option<ObjectId>, ConstructorError> {
    match value {
        ObjectValue::Word(0) => Ok(None),
        ObjectValue::Object(object) => Ok(Some(object)),
        other => Err(unexpected(pc, "null or object link", other)),
    }
}

fn decrement_sp(value: ObjectValue, pc: u32) -> Result<ObjectValue, ConstructorError> {
    match value {
        ObjectValue::Frame(mut address) => {
            address.word = address.word.wrapping_sub(1);
            Ok(ObjectValue::Frame(address))
        }
        ObjectValue::Word(word) => Ok(ObjectValue::Word(word.wrapping_sub(4))),
        other => Err(unexpected(pc, "frame stack pointer or raw address", other)),
    }
}

fn add_frame_words(
    value: ObjectValue,
    words: u32,
    pc: u32,
) -> Result<ObjectValue, ConstructorError> {
    match value {
        ObjectValue::Frame(mut address) => {
            address.word = address.word.wrapping_add(words);
            Ok(ObjectValue::Frame(address))
        }
        ObjectValue::Word(word) => Ok(ObjectValue::Word(word.wrapping_add(words.wrapping_mul(4)))),
        other => Err(unexpected(pc, "frame address or raw null address", other)),
    }
}

fn require_frame(value: ObjectValue, pc: u32) -> Result<FrameAddress, ConstructorError> {
    match value {
        ObjectValue::Frame(address) => Ok(address),
        other => Err(unexpected(pc, "frame address", other)),
    }
}

fn consume_exhausted<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
) -> Result<(), O::Error> {
    let mut index = 0u32;
    while index < request.operand_count {
        let sp = owner.read_object(request.caller, 4, 4, 0x0003_95EC)?;
        let sp = decrement_sp(sp, 0x0003_95F4).map_err(O::Error::from)?;
        owner.write_object(request.caller, 4, 4, sp, 0x0003_95F8)?;
        index = index.wrapping_add(1);
    }
    Ok(())
}

fn write_primary_preface<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
    object: ObjectId,
) -> Result<(), O::Error> {
    let caller_flags = owner.read_object(request.caller, 0xA0, 4, 0x0003_9774)?;
    if raw_word(caller_flags, 0x0003_9774).map_err(O::Error::from)? & 0x0002_0000 == 0 {
        owner.write_object(
            request.caller,
            0xDC,
            4,
            ObjectValue::Object(object),
            0x0003_9788,
        )?;
    }
    owner.write_object(
        object,
        0,
        4,
        ObjectValue::Record(request.record),
        0x0003_9798,
    )?;
    owner.write_object(
        object,
        0x20,
        4,
        ObjectValue::Engine(EngineAddress::new(0x0007_DCC8)),
        0x0003_97A0,
    )?;
    owner.write_object(
        object,
        0xE4,
        4,
        ObjectValue::ObjectAddress(ObjectAddress {
            object,
            offset: 0xE8,
        }),
        0x0003_97B8,
    )?;
    for (offset, width, value, pc) in [(0xEE, 2, 0, 0x0003_97C4), (0xF4, 2, 0xFFFE, 0x0003_97C8)] {
        owner.write_object(object, offset, width, ObjectValue::Word(value), pc)?;
    }
    for (read_pc, offset, width, value, write_pc) in [
        (0x0003_97CC, 0x10, 4, 0x1000, 0x0003_97D4),
        (0x0003_97D8, 0x26, 2, 0, 0x0003_97E0),
        (0x0003_97E4, 0x28, 4, 0x400, 0x0003_97EC),
        (0x0003_97F0, 0x1E, 1, 0, 0x0003_97F8),
    ] {
        let pointer = owner.read_object(object, 0xE4, 4, read_pc)?;
        let base = match pointer {
            ObjectValue::ObjectAddress(address) => address,
            other => {
                return Err(O::Error::from(unexpected(
                    read_pc,
                    "embedded parameter pointer",
                    other,
                )));
            }
        };
        owner.write_object(
            base.object,
            base.offset.wrapping_add(offset),
            width,
            ObjectValue::Word(value),
            write_pc,
        )?;
    }
    for (offset, width, value, pc) in [
        (0x120, 2, 0, 0x0003_97FC),
        (0x11E, 2, 0, 0x0003_9800),
        (0x11C, 2, 0, 0x0003_9804),
        (0x122, 2, 0x400, 0x0003_9808),
        (0x15C, 4, 0, 0x0003_980C),
        (0x14C, 4, 0x1000, 0x0003_9810),
        (0x9C, 4, 0, 0x0003_9814),
        (0xA0, 4, 0, 0x0003_9818),
        (0xE0, 4, 0, 0x0003_981C),
        (0xDC, 4, 0, 0x0003_9820),
        (0xA4, 4, 0, 0x0003_9824),
        (0x160, 4, 0, 0x0003_9828),
        (0x164, 4, 0, 0x0003_982C),
        (0x168, 4, 0, 0x0003_9830),
        (0x152, 2, 0, 0x0003_9834),
        (0x116, 2, 0, 0x0003_983C),
    ] {
        owner.write_object(object, offset, width, ObjectValue::Word(value), pc)?;
    }

    let (d8, d8_pc) = if request.stack_argument == 0 {
        (ObjectValue::Word(0), 0x0003_984C)
    } else {
        (ObjectValue::Object(request.caller), 0x0003_9848)
    };
    owner.write_object(object, 0xD8, 4, d8, d8_pc)?;
    let current_path = owner.read_object(request.caller, 0x1C, 4, 0x0003_9858)?;
    for (offset, width, value, pc) in [
        (0x157, 1, 0xFF, 0x0003_9860),
        (0x156, 1, 0xFF, 0x0003_9864),
        (0x154, 1, 0, 0x0003_9868),
    ] {
        owner.write_object(object, offset, width, ObjectValue::Word(value), pc)?;
    }
    let colors_enabled = owner.read_global(0x803EC, 4, 0x39870)? != 0;
    for (offset, width, value, pc) in [
        (0x134, 4, 0x1000, 0x0003_9878),
        (0xD4, 2, 0x1000, 0x0003_987C),
        (0xD2, 2, 0x1000, 0x0003_9880),
        (0xD0, 2, 0x1000, 0x0003_9884),
        (0xCC, 4, 0, 0x0003_9888),
        (0x138, 4, 0, 0x0003_988C),
        (0x140, 2, 0x1000, 0x0003_9890),
        (0x144, 4, 0, 0x0003_9894),
    ] {
        owner.write_object(object, offset, width, ObjectValue::Word(value), pc)?;
    }
    owner.write_object(object, 0x148, 4, current_path, 0x0003_989C)?;
    if colors_enabled {
        for (address, read_pc, offset, pc) in [
            (0x803E0, 0x398A4, 0x158, 0x0003_98AC),
            (0x803E1, 0x398B4, 0x159, 0x0003_98BC),
        ] {
            let value = owner.read_global(address, 1, read_pc)?;
            owner.write_object(object, offset, 1, ObjectValue::Word(value), pc)?;
        }
        let byte_15a = owner.read_global(0x803E2, 1, 0x398C4)?;
        owner.write_object(object, 0x15B, 1, ObjectValue::Word(1), 0x0003_98CC)?;
        owner.write_object(object, 0x15A, 1, ObjectValue::Word(byte_15a), 0x0003_98D4)?;
    } else {
        owner.write_object(object, 0x15B, 1, ObjectValue::Word(0), 0x0003_98D8)?;
    }
    owner.write_object(object, 0x130, 2, ObjectValue::Word(0), 0x0003_98DC)?;
    Ok(())
}

fn write_common_fields<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
    object: ObjectId,
) -> Result<(), O::Error> {
    let [byte_c0, byte_c1] = request.bytes_16_17;
    owner.write_object(object, 0xC2, 2, ObjectValue::Word(0), 0x0003_9914)?;
    owner.write_object(
        object,
        0xC0,
        1,
        ObjectValue::Word(u32::from(byte_c0)),
        0x0003_9920,
    )?;
    for (offset, value, pc) in [
        (0xB0, 0x1000, 0x0003_992C),
        (0xB4, 0x8000, 0x0003_9934),
        (0xB8, 0, 0x0003_9938),
        (0xBC, 0, 0x0003_993C),
    ] {
        owner.write_object(object, offset, 4, ObjectValue::Word(value), pc)?;
    }
    owner.write_object(
        object,
        0xC1,
        1,
        ObjectValue::Word(u32::from(byte_c1)),
        0x0003_9940,
    )?;
    owner.write_object(
        object,
        0xAE,
        1,
        ObjectValue::Word(u32::from(request.event_count)),
        0x0003_994C,
    )?;
    Ok(())
}

fn write_frame_layout<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
    object: ObjectId,
    frame: Option<FrameId>,
) -> Result<(), O::Error> {
    let base = match frame {
        Some(frame) => ObjectValue::Frame(FrameAddress { frame, word: 0 }),
        None => ObjectValue::Word(0),
    };
    owner.write_object(object, 8, 4, base, 0x0003_99A0)?;

    let event_words = u32::from(request.event_count).wrapping_mul(4);
    let ordinary_words = request
        .frame_base_words
        .wrapping_add(event_words)
        .wrapping_add(20);
    let extra = request.extra_frame_words & 0x3FFF_FFFF;
    if extra != 0 {
        let address = add_frame_words(base, ordinary_words, 0x0003_99B4).map_err(O::Error::from)?;
        owner.write_object(object, 0x118, 4, address, 0x0003_99BC)?;
    } else {
        owner.write_object(object, 0x118, 4, ObjectValue::Word(0), 0x0003_99C0)?;
    }

    let frame_base = owner.read_object(object, 8, 4, 0x0003_99C8)?;
    let stack = add_frame_words(frame_base, request.frame_base_words, 0x0003_99D4)
        .map_err(O::Error::from)?;
    owner.write_object(object, 4, 4, stack, 0x0003_99DC)?;
    let mut event_count = raw_word(
        owner.read_object(object, 0xAE, 1, 0x0003_99E0)?,
        0x0003_99E0,
    )
    .map_err(O::Error::from)? as u8;
    let events = add_frame_words(stack, 20, 0x0003_99E4).map_err(O::Error::from)?;
    owner.write_object(object, 0xA8, 4, events, 0x0003_99EC)?;

    let mut event = 0u32;
    while event < u32::from(event_count) {
        let event_base = owner.read_object(object, 0xA8, 4, 0x0003_99F0)?;
        let destination = add_frame_words(event_base, event.wrapping_mul(4), 0x0003_99F8)
            .and_then(|value| require_frame(value, 0x0003_99FC))
            .map_err(O::Error::from)?;
        owner.write_frame(destination, ObjectValue::Word(0), 0x0003_99FC)?;
        event_count = raw_word(
            owner.read_object(object, 0xAE, 1, 0x0003_9A00)?,
            0x0003_9A00,
        )
        .map_err(O::Error::from)? as u8;
        event = event.wrapping_add(1);
    }

    let mut operand = 0u32;
    while operand < request.operand_count {
        let caller_sp = owner.read_object(request.caller, 4, 4, 0x0003_9A2C)?;
        let frame_base = owner.read_object(object, 8, 4, 0x0003_9A30)?;
        let caller_sp = decrement_sp(caller_sp, 0x0003_9A34).map_err(O::Error::from)?;
        owner.write_object(request.caller, 4, 4, caller_sp, 0x0003_9A38)?;
        let address = require_frame(caller_sp, 0x0003_9A44).map_err(O::Error::from)?;
        let value = owner.read_frame(address, 0x0003_9A44)?;
        let destination_index = request.operand_count.wrapping_sub(operand.wrapping_add(1));
        let destination = add_frame_words(frame_base, destination_index, 0x0003_9A48)
            .and_then(|value| require_frame(value, 0x0003_9A4C))
            .map_err(O::Error::from)?;
        owner.write_frame(destination, value, 0x0003_9A4C)?;
        operand = operand.wrapping_add(1);
    }
    Ok(())
}

fn copy_caller_fields<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
    object: ObjectId,
) -> Result<(), O::Error> {
    for (offset, read_pc, write_pc) in [
        (0x14, 0x0003_9A6C, 0x0003_9A74),
        (0x18, 0x0003_9A80, 0x0003_9A88),
        (0x1C, 0x0003_9A94, 0x0003_9A9C),
    ] {
        let value = owner.read_object(request.caller, offset, 4, read_pc)?;
        owner.write_object(object, offset, 4, value, write_pc)?;
    }

    for (offsets, read_pcs, write_pcs) in [
        (
            [0x24, 0x28, 0x2C, 0x30],
            [0x0003_9AA0, 0x0003_9AA4, 0x0003_9AA8, 0x0003_9AAC],
            [0x0003_9AB0, 0x0003_9AB4, 0x0003_9AB8, 0x0003_9ABC],
        ),
        (
            [0x34, 0x38, 0x3C, 0x40],
            [0x0003_9AC0, 0x0003_9AC4, 0x0003_9AC8, 0x0003_9ACC],
            [0x0003_9AD0, 0x0003_9AD4, 0x0003_9AD8, 0x0003_9ADC],
        ),
    ] {
        let mut values = [ObjectValue::Word(0); 4];
        for (slot, (offset, pc)) in values.iter_mut().zip(offsets.into_iter().zip(read_pcs)) {
            *slot = owner.read_object(request.caller, offset, 4, pc)?;
        }
        for ((offset, pc), value) in offsets.into_iter().zip(write_pcs).zip(values) {
            owner.write_object(object, offset, 4, value, pc)?;
        }
    }

    for (source_offsets, destination_offsets, read_pcs, write_pcs) in [
        (
            [0x24, 0x28, 0x2C, 0x30],
            [0x44, 0x48, 0x4C, 0x50],
            [0x0003_9AE0, 0x0003_9AE4, 0x0003_9AE8, 0x0003_9AEC],
            [0x0003_9AF0, 0x0003_9AF4, 0x0003_9AF8, 0x0003_9AFC],
        ),
        (
            [0x34, 0x38, 0x3C, 0x40],
            [0x54, 0x58, 0x5C, 0x60],
            [0x0003_9B00, 0x0003_9B04, 0x0003_9B08, 0x0003_9B0C],
            [0x0003_9B10, 0x0003_9B14, 0x0003_9B18, 0x0003_9B1C],
        ),
    ] {
        let mut values = [ObjectValue::Word(0); 4];
        for (slot, (offset, pc)) in values
            .iter_mut()
            .zip(source_offsets.into_iter().zip(read_pcs))
        {
            *slot = owner.read_object(object, offset, 4, pc)?;
        }
        for ((offset, pc), value) in destination_offsets.into_iter().zip(write_pcs).zip(values) {
            owner.write_object(object, offset, 4, value, pc)?;
        }
    }
    Ok(())
}

fn copy_home<O: ConstructorOwner>(owner: &mut O, object: ObjectId) -> Result<(), O::Error> {
    let values = [
        owner.read_object(object, 0x34, 4, 0x0004_0970)?,
        owner.read_object(object, 0x38, 4, 0x0004_0974)?,
        owner.read_object(object, 0x3C, 4, 0x0004_0978)?,
        owner.read_object(object, 0x24, 4, 0x0004_097C)?,
        owner.read_object(object, 0x28, 4, 0x0004_0980)?,
        owner.read_object(object, 0x2C, 4, 0x0004_0984)?,
    ];
    for ((offset, pc), value) in [
        (0x90, 0x0004_0988),
        (0x94, 0x0004_098C),
        (0x98, 0x0004_0990),
        (0x84, 0x0004_0994),
        (0x88, 0x0004_0998),
        (0x8C, 0x0004_09A0),
    ]
    .into_iter()
    .zip(values)
    {
        owner.write_object(object, offset, 4, value, pc)?;
    }
    Ok(())
}

fn insert_primary<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
    object: ObjectId,
) -> Result<(), O::Error> {
    let Some(head) = owner.primary_head()? else {
        owner.write_object(object, 0x0C, 4, ObjectValue::Word(0), 0x0003_9B94)?;
        return owner.set_primary_head(object, 0x0003_9C58);
    };

    if request.variant == 1 {
        owner.write_object(
            object,
            0x10,
            4,
            ObjectValue::Object(request.caller),
            0x0003_9BB0,
        )?;
        let old_next = owner.read_object(request.caller, 0x0C, 4, 0x0003_9BBC)?;
        owner.write_object(object, 0x0C, 4, old_next, 0x0003_9BC4)?;
        let old_next = owner.read_object(request.caller, 0x0C, 4, 0x0003_9BD0)?;
        if let Some(next) = object_link(old_next, 0x0003_9BD0).map_err(O::Error::from)? {
            owner.write_object(next, 0x10, 4, ObjectValue::Object(object), 0x0003_9BE0)?;
        }
        owner.set_saved_next(object, 0x0003_9BEC)?;
        owner.write_object(
            request.caller,
            0x0C,
            4,
            ObjectValue::Object(object),
            0x0003_9BF4,
        )?;
        return Ok(());
    }

    if request.variant == 2 || request.stack_argument == 0 {
        let mut tail = head;
        loop {
            let next = owner.read_object(tail, 0x0C, 4, 0x0003_9C18)?;
            if object_link(next, 0x0003_9C18)
                .map_err(O::Error::from)?
                .is_none()
            {
                break;
            }
            let next = owner.read_object(tail, 0x0C, 4, 0x0003_9C10)?;
            tail = object_link(next, 0x0003_9C10)
                .map_err(O::Error::from)?
                .ok_or_else(|| {
                    O::Error::from(unexpected(
                        0x0003_9C10,
                        "nonnull object link after taken branch",
                        next,
                    ))
                })?;
        }
        let old_saved = owner.saved_next()?;
        owner.write_object(tail, 0x0C, 4, ObjectValue::Object(object), 0x0003_9C30)?;
        owner.write_object(object, 0x0C, 4, ObjectValue::Word(0), 0x0003_9C34)?;
        owner.write_object(object, 0x10, 4, ObjectValue::Object(tail), 0x0003_9C3C)?;
        if old_saved.is_none() {
            owner.set_saved_next(object, 0x0003_9C44)?;
        }
        return Ok(());
    }

    owner.write_object(object, 0x0C, 4, ObjectValue::Object(head), 0x0003_9C0C)?;
    owner.write_object(head, 0x10, 4, ObjectValue::Object(object), 0x0003_9C50)?;
    owner.set_primary_head(object, 0x0003_9C58)
}

/// Executes the supported primary constructor in original read/store order.
/// Scalar globals are read through `owner`; the request's standalone global snapshot is unused.
pub fn construct<O: ConstructorOwner>(
    owner: &mut O,
    request: &ConstructionRequest,
) -> Result<Construction, O::Error> {
    if request.variant == 4 {
        return Err(O::Error::from(ConstructorError::UnsupportedVariant {
            variant: request.variant,
            word_18: request.word_18,
            pc: 0x0003_9654,
        }));
    }
    if request.word_18 != 0 {
        return Err(O::Error::from(ConstructorError::UnsupportedVariant {
            variant: request.variant,
            word_18: request.word_18,
            pc: 0x0003_965C,
        }));
    }

    let Some(object) = owner.allocate_primary()? else {
        consume_exhausted(owner, request)?;
        return Ok(Construction::Exhausted {
            consumed_operands: request.operand_count,
        });
    };

    write_primary_preface(owner, request, object)?;
    write_common_fields(owner, request, object)?;
    let event_count = raw_word(
        owner.read_object(object, 0xAE, 1, 0x0003_996C)?,
        0x0003_996C,
    )
    .map_err(O::Error::from)? as u8;
    let event_words = u32::from(event_count).wrapping_mul(4);
    let ordinary_words = request
        .frame_base_words
        .wrapping_add(event_words)
        .wrapping_add(20);
    let frame_words = ordinary_words.wrapping_add(request.extra_frame_words & 0x3FFF_FFFF);
    let frame = owner.allocate_frame(frame_words)?;
    write_frame_layout(owner, request, object, frame)?;
    copy_caller_fields(owner, request, object)?;
    copy_home(owner, object)?;
    owner.write_object(object, 0xAC, 2, ObjectValue::Word(0), 0x0003_9B30)?;
    owner.rebuild_matrix(object)?;
    insert_primary(owner, request, object)?;
    Ok(Construction::Created(Created {
        object,
        frame,
        consumed_operands: request.operand_count,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )]

    use std::collections::BTreeMap;

    use super::*;
    use crate::object_factory::{ConstructorGlobals, RecordId};

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum MockError {
        Kernel(ConstructorError),
        Injected(u32),
        Missing(u32),
    }

    impl From<ConstructorError> for MockError {
        fn from(error: ConstructorError) -> Self {
            Self::Kernel(error)
        }
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Kind {
        ReadGlobal,
        ReadObject,
        WriteObject,
        AllocatePrimary,
        AllocateFrame,
        ReadFrame,
        WriteFrame,
        Matrix,
        PrimaryHead,
        SetPrimaryHead,
        SavedNext,
        SetSavedNext,
    }

    #[derive(Clone, Debug, PartialEq, Eq)]
    struct Operation {
        kind: Kind,
        pc: u32,
        object: Option<ObjectId>,
        offset: Option<u32>,
        width: Option<u32>,
        value: Option<ObjectValue>,
    }

    #[derive(Debug)]
    struct Mock {
        globals: BTreeMap<u32, u32>,
        objects: BTreeMap<(ObjectId, u32), ObjectValue>,
        frames: BTreeMap<(FrameId, u32), ObjectValue>,
        operations: Vec<Operation>,
        object_allocation: Option<ObjectId>,
        frame_allocation: Option<FrameId>,
        frame_request: Option<u32>,
        head: Option<ObjectId>,
        saved: Option<ObjectId>,
        fail_pc: Option<u32>,
        read_overrides: Vec<(u32, ObjectValue)>,
    }

    impl Mock {
        fn new() -> Self {
            let caller = ObjectId::new(147);
            let old_next = ObjectId::new(146);
            let caller_frame = FrameId::new(3);
            let mut mock = Self {
                globals: [(0x803EC, 0)].into_iter().collect(),
                objects: BTreeMap::new(),
                frames: BTreeMap::new(),
                operations: Vec::new(),
                object_allocation: Some(ObjectId::new(94)),
                frame_allocation: Some(FrameId::new(70)),
                frame_request: None,
                head: Some(ObjectId::new(10)),
                saved: Some(old_next),
                fail_pc: None,
                read_overrides: Vec::new(),
            };
            mock.objects.insert((caller, 0xA0), ObjectValue::Word(4));
            mock.objects
                .insert((caller, 0x0C), ObjectValue::Object(old_next));
            mock.objects.insert(
                (caller, 4),
                ObjectValue::Frame(FrameAddress {
                    frame: caller_frame,
                    word: 10,
                }),
            );
            for (index, offset) in [0x14, 0x18, 0x1C].into_iter().enumerate() {
                mock.objects
                    .insert((caller, offset), ObjectValue::Word(0x9000 + index as u32));
            }
            for (index, offset) in [0x24, 0x28, 0x2C, 0x30, 0x34, 0x38, 0x3C, 0x40]
                .into_iter()
                .enumerate()
            {
                mock.objects
                    .insert((caller, offset), ObjectValue::Word(0x1000 + index as u32));
            }
            mock.objects.insert((old_next, 0x0C), ObjectValue::Word(0));
            mock.objects
                .insert((ObjectId::new(10), 0x0C), ObjectValue::Word(0));
            mock
        }

        fn operation(
            &mut self,
            kind: Kind,
            pc: u32,
            object: Option<ObjectId>,
            offset: Option<u32>,
            width: Option<u32>,
            value: Option<ObjectValue>,
        ) -> Result<(), MockError> {
            self.operations.push(Operation {
                kind,
                pc,
                object,
                offset,
                width,
                value,
            });
            if self.fail_pc == Some(pc) {
                Err(MockError::Injected(pc))
            } else {
                Ok(())
            }
        }

        fn value(&self, object: ObjectId, offset: u32) -> Option<ObjectValue> {
            self.objects.get(&(object, offset)).copied()
        }

        fn frame_value(&self, frame: FrameId, word: u32) -> Option<ObjectValue> {
            self.frames.get(&(frame, word)).copied()
        }

        fn pcs(&self, kind: Kind) -> Vec<u32> {
            self.operations
                .iter()
                .filter(|operation| operation.kind == kind)
                .map(|operation| operation.pc)
                .collect()
        }
    }

    impl ConstructorOwner for Mock {
        type Error = MockError;

        fn read_global(&mut self, address: u32, width: u32, pc: u32) -> Result<u32, Self::Error> {
            self.operation(Kind::ReadGlobal, pc, None, Some(address), Some(width), None)?;
            self.globals
                .get(&address)
                .copied()
                .ok_or(MockError::Missing(pc))
        }

        fn read_object(
            &mut self,
            object: ObjectId,
            offset: u32,
            width: u32,
            pc: u32,
        ) -> Result<ObjectValue, Self::Error> {
            self.operation(
                Kind::ReadObject,
                pc,
                Some(object),
                Some(offset),
                Some(width),
                None,
            )?;
            if let Some(position) = self
                .read_overrides
                .iter()
                .position(|(override_pc, _)| *override_pc == pc)
            {
                let (_, value) = self.read_overrides.remove(position);
                return Ok(value);
            }
            self.value(object, offset).ok_or(MockError::Missing(pc))
        }

        fn write_object(
            &mut self,
            object: ObjectId,
            offset: u32,
            width: u32,
            value: ObjectValue,
            pc: u32,
        ) -> Result<(), Self::Error> {
            self.operation(
                Kind::WriteObject,
                pc,
                Some(object),
                Some(offset),
                Some(width),
                Some(value),
            )?;
            self.objects.insert((object, offset), value);
            Ok(())
        }

        fn allocate_primary(&mut self) -> Result<Option<ObjectId>, Self::Error> {
            self.operation(Kind::AllocatePrimary, 0, None, None, None, None)?;
            Ok(self.object_allocation)
        }

        fn allocate_frame(&mut self, words: u32) -> Result<Option<FrameId>, Self::Error> {
            self.operation(Kind::AllocateFrame, 0, None, None, Some(words), None)?;
            self.frame_request = Some(words);
            Ok(self.frame_allocation)
        }

        fn read_frame(
            &mut self,
            address: FrameAddress,
            pc: u32,
        ) -> Result<ObjectValue, Self::Error> {
            self.operation(Kind::ReadFrame, pc, None, Some(address.word), Some(4), None)?;
            self.frame_value(address.frame, address.word)
                .ok_or(MockError::Missing(pc))
        }

        fn write_frame(
            &mut self,
            address: FrameAddress,
            value: ObjectValue,
            pc: u32,
        ) -> Result<(), Self::Error> {
            self.operation(
                Kind::WriteFrame,
                pc,
                None,
                Some(address.word),
                Some(4),
                Some(value),
            )?;
            self.frames.insert((address.frame, address.word), value);
            Ok(())
        }

        fn rebuild_matrix(&mut self, object: ObjectId) -> Result<(), Self::Error> {
            self.operation(Kind::Matrix, 0x0003_9490, Some(object), None, None, None)
        }

        fn primary_head(&mut self) -> Result<Option<ObjectId>, Self::Error> {
            self.operation(Kind::PrimaryHead, 0x0003_9B80, None, None, None, None)?;
            Ok(self.head)
        }

        fn set_primary_head(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error> {
            self.operation(Kind::SetPrimaryHead, pc, Some(object), None, None, None)?;
            self.head = Some(object);
            Ok(())
        }

        fn saved_next(&mut self) -> Result<Option<ObjectId>, Self::Error> {
            self.operation(Kind::SavedNext, 0x0003_9C2C, None, None, None, None)?;
            Ok(self.saved)
        }

        fn set_saved_next(&mut self, object: ObjectId, pc: u32) -> Result<(), Self::Error> {
            self.operation(Kind::SetSavedNext, pc, Some(object), None, None, None)?;
            self.saved = Some(object);
            Ok(())
        }
    }

    fn request() -> ConstructionRequest {
        ConstructionRequest {
            caller: ObjectId::new(147),
            record: RecordId::new(0x77C4C),
            variant: 1,
            word_18: 0,
            operand_count: 0,
            event_count: 0,
            extra_frame_words: 0,
            frame_base_words: 13,
            bytes_16_17: [0x7F, 0],
            stack_argument: 1,
            globals: ConstructorGlobals {
                word_803ec_nonzero: false,
                bytes_803e0: [0x11, 0x22, 0x33],
            },
        }
    }

    fn created(result: Result<Construction, MockError>) -> Created {
        match result.expect("constructor failed") {
            Construction::Created(created) => created,
            Construction::Exhausted { .. } => panic!("unexpected exhaustion"),
        }
    }

    #[test]
    fn live_global_predicate_and_lazy_colors_preserve_exact_failure_prefix() {
        let mut input = request();
        input.globals.word_803ec_nonzero = true;
        let mut zero = Mock::new();
        created(construct(&mut zero, &input));
        assert_eq!(zero.pcs(Kind::ReadGlobal), [0x39870]);
        assert_eq!(
            zero.value(ObjectId::new(94), 0x15B),
            Some(ObjectValue::Word(0))
        );

        input.globals.word_803ec_nonzero = false;
        let mut live = Mock::new();
        live.globals.extend([
            (0x803EC, 0x8000_0000),
            (0x803E0, 0x84),
            (0x803E1, 0x92),
            (0x803E2, 0xFE),
        ]);
        created(construct(&mut live, &input));
        assert_eq!(
            live.pcs(Kind::ReadGlobal),
            [0x39870, 0x398A4, 0x398B4, 0x398C4]
        );
        for (offset, value) in [(0x158, 0x84), (0x159, 0x92), (0x15A, 0xFE), (0x15B, 1)] {
            assert_eq!(
                live.value(ObjectId::new(94), offset),
                Some(ObjectValue::Word(value))
            );
        }
        for (address, pc, last_store) in [
            (0x803EC, 0x39870, 0x39868),
            (0x803E0, 0x398A4, 0x3989C),
            (0x803E1, 0x398B4, 0x398AC),
            (0x803E2, 0x398C4, 0x398BC),
        ] {
            let mut missing = Mock::new();
            missing.globals = live.globals.clone();
            missing.globals.remove(&address);
            assert_eq!(construct(&mut missing, &input), Err(MockError::Missing(pc)));
            assert_eq!(missing.pcs(Kind::WriteObject).last(), Some(&last_store));
            assert_eq!(missing.saved, Some(ObjectId::new(146)));
            assert_eq!(missing.pcs(Kind::AllocatePrimary).len(), 1);
        }
    }

    #[test]
    fn natural_first_d9_has_source_order_and_no_record_read() {
        let mut mock = Mock::new();
        let result = created(construct(&mut mock, &request()));
        let object = ObjectId::new(94);
        let frame = FrameId::new(70);
        assert_eq!(result.object, object);
        assert_eq!(result.frame, Some(frame));
        assert_eq!(result.consumed_operands, 0);
        assert_eq!(mock.frame_request, Some(33));
        assert_eq!(
            mock.value(object, 8),
            Some(ObjectValue::Frame(FrameAddress { frame, word: 0 }))
        );
        assert_eq!(
            mock.value(object, 4),
            Some(ObjectValue::Frame(FrameAddress { frame, word: 13 }))
        );
        assert_eq!(
            mock.value(object, 0xA8),
            Some(ObjectValue::Frame(FrameAddress { frame, word: 33 }))
        );
        assert_eq!(mock.value(object, 0x118), Some(ObjectValue::Word(0)));
        assert_eq!(
            mock.value(object, 0xE4),
            Some(ObjectValue::ObjectAddress(ObjectAddress {
                object,
                offset: 0xE8
            }))
        );
        assert_eq!(
            mock.value(object, 0x20),
            Some(ObjectValue::Engine(EngineAddress::new(0x7DCC8)))
        );
        assert_eq!(mock.saved, Some(object));
        assert_eq!(
            mock.value(ObjectId::new(146), 0x10),
            Some(ObjectValue::Object(object))
        );
        let frame_order: Vec<u32> = mock
            .operations
            .iter()
            .filter(|operation| {
                [0x399A0, 0x399C0, 0x399C8, 0x399DC, 0x399E0, 0x399EC].contains(&operation.pc)
            })
            .map(|operation| operation.pc)
            .collect();
        assert_eq!(
            frame_order,
            [0x399A0, 0x399C0, 0x399C8, 0x399DC, 0x399E0, 0x399EC]
        );

        let list_start = mock
            .operations
            .iter()
            .position(|operation| operation.pc == 0x39BB0)
            .unwrap();
        let list_pcs: Vec<u32> = mock.operations[list_start..]
            .iter()
            .map(|operation| operation.pc)
            .collect();
        assert_eq!(
            list_pcs,
            [
                0x39BB0, 0x39BBC, 0x39BC4, 0x39BD0, 0x39BE0, 0x39BEC, 0x39BF4,
            ]
        );
        let transform_start = mock
            .operations
            .iter()
            .position(|operation| operation.pc == 0x39AA0)
            .unwrap();
        let transform: Vec<u32> = mock.operations[transform_start..transform_start + 8]
            .iter()
            .map(|operation| operation.pc)
            .collect();
        assert_eq!(
            transform,
            [
                0x39AA0, 0x39AA4, 0x39AA8, 0x39AAC, 0x39AB0, 0x39AB4, 0x39AB8, 0x39ABC
            ]
        );
        let ac = mock
            .operations
            .iter()
            .position(|operation| operation.pc == 0x39B30)
            .unwrap();
        assert_eq!(mock.operations[ac + 1].kind, Kind::Matrix);
        assert_eq!(
            mock.operations
                .iter()
                .filter(|operation| operation.value
                    == Some(ObjectValue::Record(RecordId::new(0x77C4C))))
                .count(),
            1
        );
        assert!(
            !mock
                .operations
                .iter()
                .any(|operation| { operation.kind == Kind::ReadFrame && operation.pc == 0x39A44 })
        );
    }

    #[test]
    fn null_frame_still_constructs_and_links_count_zero_event_zero() {
        let mut mock = Mock::new();
        mock.frame_allocation = None;
        let result = created(construct(&mut mock, &request()));
        let object = result.object;
        assert_eq!(result.frame, None);
        assert_eq!(mock.value(object, 8), Some(ObjectValue::Word(0)));
        assert_eq!(mock.value(object, 4), Some(ObjectValue::Word(52)));
        assert_eq!(mock.value(object, 0xA8), Some(ObjectValue::Word(132)));
        assert_eq!(mock.saved, Some(object));
        assert_eq!(mock.operations.last().unwrap().pc, 0x39BF4);
    }

    #[test]
    fn null_frame_event_failure_retains_completed_prefix() {
        let mut mock = Mock::new();
        mock.frame_allocation = None;
        let mut input = request();
        input.event_count = 1;
        let error = construct(&mut mock, &input).unwrap_err();
        assert_eq!(
            error,
            MockError::Kernel(ConstructorError::UnexpectedValue {
                pc: 0x399FC,
                expected: "frame address",
                actual: ObjectValue::Word(0x84),
            })
        );
        let object = ObjectId::new(94);
        assert_eq!(mock.value(object, 8), Some(ObjectValue::Word(0)));
        assert_eq!(mock.value(object, 0xA8), Some(ObjectValue::Word(0x84)));
        assert!(!mock.pcs(Kind::Matrix).contains(&0x39490));
        assert_eq!(mock.saved, Some(ObjectId::new(146)));
    }

    #[test]
    fn object_exhaustion_updates_only_sp_and_never_reads_operands() {
        let mut mock = Mock::new();
        mock.object_allocation = None;
        let mut input = request();
        input.operand_count = 2;
        let result = construct(&mut mock, &input).unwrap();
        assert_eq!(
            result,
            Construction::Exhausted {
                consumed_operands: 2
            }
        );
        assert_eq!(
            mock.value(ObjectId::new(147), 4),
            Some(ObjectValue::Frame(FrameAddress {
                frame: FrameId::new(3),
                word: 8
            }))
        );
        assert_eq!(mock.pcs(Kind::ReadObject), [0x395EC, 0x395EC]);
        assert_eq!(mock.pcs(Kind::WriteObject), [0x395F8, 0x395F8]);
        assert!(mock.pcs(Kind::ReadFrame).is_empty());
        assert!(mock.pcs(Kind::AllocateFrame).is_empty());
    }

    #[test]
    fn missing_caller_read_after_allocation_retains_prefix() {
        let mut mock = Mock::new();
        mock.objects.remove(&(ObjectId::new(147), 0x14));
        let error = construct(&mut mock, &request()).unwrap_err();
        assert_eq!(error, MockError::Missing(0x39A6C));
        assert_eq!(mock.pcs(Kind::AllocatePrimary).len(), 1);
        assert_eq!(mock.pcs(Kind::AllocateFrame).len(), 1);
        assert_eq!(
            mock.value(ObjectId::new(94), 0),
            Some(ObjectValue::Record(RecordId::new(0x77C4C)))
        );
        assert!(mock.pcs(Kind::SetSavedNext).is_empty());
    }

    #[test]
    fn operands_use_live_sp_order_and_failure_keeps_sp_store() {
        let mut mock = Mock::new();
        let caller_frame = FrameId::new(3);
        mock.frames
            .insert((caller_frame, 9), ObjectValue::Word(0x111));
        mock.frames
            .insert((caller_frame, 8), ObjectValue::Word(0x222));
        let mut input = request();
        input.operand_count = 2;
        created(construct(&mut mock, &input));
        let new_frame = FrameId::new(70);
        assert_eq!(
            mock.frame_value(new_frame, 1),
            Some(ObjectValue::Word(0x111))
        );
        assert_eq!(
            mock.frame_value(new_frame, 0),
            Some(ObjectValue::Word(0x222))
        );
        let operand_pcs: Vec<u32> = mock
            .operations
            .iter()
            .filter(|operation| (0x39A2C..=0x39A4C).contains(&operation.pc))
            .map(|operation| operation.pc)
            .collect();
        assert_eq!(
            operand_pcs,
            [
                0x39A2C, 0x39A30, 0x39A38, 0x39A44, 0x39A4C, 0x39A2C, 0x39A30, 0x39A38, 0x39A44,
                0x39A4C
            ]
        );

        let mut failing = Mock::new();
        failing
            .frames
            .insert((caller_frame, 9), ObjectValue::Word(0x111));
        let error = construct(&mut failing, &input).unwrap_err();
        assert_eq!(error, MockError::Missing(0x39A44));
        assert_eq!(
            failing.value(ObjectId::new(147), 4),
            Some(ObjectValue::Frame(FrameAddress {
                frame: caller_frame,
                word: 8
            }))
        );
        assert_eq!(
            failing.frame_value(new_frame, 1),
            Some(ObjectValue::Word(0x111))
        );
        assert_eq!(failing.frame_value(new_frame, 0), None);
    }

    #[test]
    fn operand_read_failures_preserve_only_the_actual_prefix() {
        for failure_pc in [0x39A2C, 0x39A30] {
            let mut mock = Mock::new();
            mock.fail_pc = Some(failure_pc);
            let mut input = request();
            input.operand_count = 1;
            assert_eq!(
                construct(&mut mock, &input).unwrap_err(),
                MockError::Injected(failure_pc)
            );
            let read_pcs = mock.pcs(Kind::ReadObject);
            assert!(read_pcs.contains(&0x39A2C));
            assert_eq!(read_pcs.contains(&0x39A30), failure_pc == 0x39A30);
            for later_pc in [0x39A38, 0x39A44, 0x39A4C, 0x39A6C, 0x39AA0] {
                assert!(
                    !mock
                        .operations
                        .iter()
                        .any(|operation| operation.pc == later_pc)
                );
            }
            assert_eq!(
                mock.value(ObjectId::new(147), 4),
                Some(ObjectValue::Frame(FrameAddress {
                    frame: FrameId::new(3),
                    word: 10,
                }))
            );
            assert!(mock.pcs(Kind::SetSavedNext).is_empty());
        }
    }

    #[test]
    fn insertion_supports_null_old_next_and_empty_primary_head() {
        let mut null_next = Mock::new();
        null_next
            .objects
            .insert((ObjectId::new(147), 0x0C), ObjectValue::Word(0));
        created(construct(&mut null_next, &request()));
        assert!(!null_next.pcs(Kind::WriteObject).contains(&0x39BE0));
        assert_eq!(null_next.saved, Some(ObjectId::new(94)));

        let mut empty = Mock::new();
        empty.head = None;
        created(construct(&mut empty, &request()));
        assert_eq!(
            empty.value(ObjectId::new(94), 0x0C),
            Some(ObjectValue::Word(0))
        );
        assert_eq!(empty.head, Some(ObjectId::new(94)));
        assert_eq!(empty.saved, Some(ObjectId::new(146)));
        assert_eq!(empty.pcs(Kind::SetPrimaryHead), [0x39C58]);
    }

    #[test]
    fn tail_path_preserves_nonzero_saved_and_replaces_zero_after_delay_store() {
        for (old_saved, expect_write) in [(Some(ObjectId::new(77)), false), (None, true)] {
            let mut mock = Mock::new();
            mock.saved = old_saved;
            mock.objects.insert(
                (ObjectId::new(10), 0x0C),
                ObjectValue::Object(ObjectId::new(11)),
            );
            mock.objects
                .insert((ObjectId::new(11), 0x0C), ObjectValue::Word(0));
            let mut input = request();
            input.variant = 2;
            created(construct(&mut mock, &input));
            assert_eq!(
                mock.value(ObjectId::new(11), 0x0C),
                Some(ObjectValue::Object(ObjectId::new(94)))
            );
            assert_eq!(
                mock.value(ObjectId::new(94), 0x0C),
                Some(ObjectValue::Word(0))
            );
            assert_eq!(
                mock.value(ObjectId::new(94), 0x10),
                Some(ObjectValue::Object(ObjectId::new(11)))
            );
            assert_eq!(
                mock.pcs(Kind::SetSavedNext).len(),
                usize::from(expect_write)
            );
            if expect_write {
                assert_eq!(mock.saved, Some(ObjectId::new(94)));
                let previous = mock
                    .operations
                    .iter()
                    .position(|operation| operation.pc == 0x39C3C)
                    .unwrap();
                assert_eq!(mock.operations[previous + 1].pc, 0x39C44);
            } else {
                assert_eq!(mock.saved, old_saved);
            }
        }
    }

    #[test]
    fn tail_second_read_is_live_and_failure_stops_before_saved_next() {
        let mut mock = Mock::new();
        mock.objects.insert(
            (ObjectId::new(10), 0x0C),
            ObjectValue::Object(ObjectId::new(12)),
        );
        mock.objects
            .insert((ObjectId::new(11), 0x0C), ObjectValue::Word(0));
        mock.objects
            .insert((ObjectId::new(12), 0x0C), ObjectValue::Word(0));
        mock.read_overrides
            .push((0x39C10, ObjectValue::Object(ObjectId::new(11))));
        let mut input = request();
        input.variant = 2;
        created(construct(&mut mock, &input));
        assert_eq!(
            mock.value(ObjectId::new(11), 0x0C),
            Some(ObjectValue::Object(ObjectId::new(94)))
        );
        let traversal: Vec<u32> = mock
            .operations
            .iter()
            .filter(|operation| [0x39C10, 0x39C18].contains(&operation.pc))
            .map(|operation| operation.pc)
            .collect();
        assert_eq!(traversal, [0x39C18, 0x39C10, 0x39C18]);

        let mut failing = Mock::new();
        failing.objects.insert(
            (ObjectId::new(10), 0x0C),
            ObjectValue::Object(ObjectId::new(11)),
        );
        failing
            .objects
            .insert((ObjectId::new(11), 0x0C), ObjectValue::Word(0));
        failing.fail_pc = Some(0x39C10);
        assert_eq!(
            construct(&mut failing, &input).unwrap_err(),
            MockError::Injected(0x39C10)
        );
        assert!(failing.pcs(Kind::SavedNext).is_empty());
        for store_pc in [0x39C30, 0x39C34, 0x39C3C, 0x39C44] {
            assert!(
                !failing
                    .operations
                    .iter()
                    .any(|operation| operation.pc == store_pc)
            );
        }
        assert_eq!(failing.pcs(Kind::ReadObject).last(), Some(&0x39C10));
    }

    #[test]
    fn head_variant_and_secondary_boundaries_have_exact_effects() {
        let mut mock = Mock::new();
        let mut input = request();
        input.variant = 0;
        created(construct(&mut mock, &input));
        assert_eq!(
            mock.value(ObjectId::new(94), 0x0C),
            Some(ObjectValue::Object(ObjectId::new(10)))
        );
        assert_eq!(
            mock.value(ObjectId::new(10), 0x10),
            Some(ObjectValue::Object(ObjectId::new(94)))
        );
        assert_eq!(mock.head, Some(ObjectId::new(94)));
        assert!(mock.pcs(Kind::SetSavedNext).is_empty());

        let mut secondary = Mock::new();
        let mut input = request();
        input.variant = 4;
        let error = construct(&mut secondary, &input).unwrap_err();
        assert_eq!(
            error,
            MockError::Kernel(ConstructorError::UnsupportedVariant {
                variant: 4,
                word_18: 0,
                pc: 0x39654,
            })
        );
        assert!(secondary.operations.is_empty());

        let mut nonzero = Mock::new();
        let mut input = request();
        input.word_18 = 1;
        assert!(construct(&mut nonzero, &input).is_err());
        assert!(nonzero.operations.is_empty());
    }
}
