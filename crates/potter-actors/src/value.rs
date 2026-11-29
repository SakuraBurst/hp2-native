//! VM values: the 32-bit words of the value stack, the locals and the VM globals.
//!
//! In the guest every slot is a plain word, and some words are addresses: the address of a local
//! (op `0x08`), of a VM global (op `0x0A`), of an object field (op `0x0B`), a relocated script literal
//! pointing into the `DPSX` buffer (op `0xB1`) or an object pointer read from a property. The port keeps
//! integers as integers and turns every such address into a [`Ptr`] handle at the point where the
//! guest creates it; an operation that would treat a handle as a number (or the reverse) is an error
//! unless a handler documents the exact semantics.

use crate::ActorError;

/// An address the guest keeps in a VM slot, as a handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub enum Ptr {
    /// A byte offset in the `DPSX` chunk (the guest adds the chunk buffer base, `[0x0007E0FC]`).
    Dpsx(u32),
    /// A byte offset in the script heap: the region after the `PORT` chunk where the game allocates
    /// script frames (locals and value stacks), animation blocks and script arrays (see
    /// [`crate::world::World::heap`]).
    Heap(u32),
    /// VM global `index` (`0x0007F7EC + 4*index`).
    Global(u32),
    /// Original current-global guest address owned by the integrated `LevelState`.
    Initial(u32),
    /// The field at byte `offset` of actor `actor`.
    Field {
        /// Actor index in the world.
        actor: usize,
        /// Byte offset in the object.
        offset: u16,
    },
    /// An object of the object list (index in the world's object table).
    Object(usize),
    /// An engine word outside the objects.
    Engine(EngineWord),
    /// A DPSX byte offset of a light record returned by447BC; consumed by4491C.
    Light(u32),
}

/// Engine words a script can address.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub enum EngineWord {
    /// Constructor sentinel at `0x0007DCC8`, replaced by op `0xCF` at actual script entry.
    ConstructorSentinel,
    /// `[0x0007E45C]` (property 85, `0x000419D0`).
    W7E45C,
    /// Mutable engine word `[0x0007F274]` (property 137, address case `0x00041AF0`).
    W7F274,
    /// Mutable engine word `[0x0007E378]` (property-address case 160, `0x00041B3C`).
    W7E378,
    /// Mutable global word at `0x0007E460` (property167, source41B90/42E08).
    W7E460,
    /// Nullable interaction object at `0x0007DCB0` (property 131 and opcode `0x109`).
    Object7DCB0,
    /// Second dialogue context control at `7F190` (`7EBCC+5C4`), property 170.
    DialogueControl,
    /// Mutable word at `7E548` (property135, source41AE0/42984).
    W7E548,
    /// Mutable sky rotation word at `803F8` (property118 address, source41A40).
    W803F8,
    /// Mutable lesson meter at `7F710` (property 178, source `41C10`/`42F60`).
    W7F710,
    /// Script word at `7E100` (property 122: address `41A58`, getter `4289C`); `24C1C` stores 0.
    W7E100,
    /// Script word at `7E104` (property 123: address `41A68`, getter `428B0`); `24C1C` stores
    /// `0x1000`.
    W7E104,
    /// Script word at `7E108` (property 124: address `41A78`, getter `428C4`); `24C1C` stores 0.
    W7E108,
}

impl EngineWord {
    /// The guest address.
    pub fn address(self) -> u32 {
        match self {
            EngineWord::ConstructorSentinel => 0x0007_DCC8,
            EngineWord::W7E45C => 0x0007_E45C,
            EngineWord::W7F274 => 0x0007_F274,
            EngineWord::W7E378 => 0x0007_E378,
            EngineWord::W7E460 => 0x0007_E460,
            EngineWord::Object7DCB0 => 0x0007_DCB0,
            EngineWord::DialogueControl => 0x0007_F190,
            EngineWord::W7E548 => 0x7E548,
            EngineWord::W803F8 => 0x803F8,
            EngineWord::W7F710 => 0x7F710,
            EngineWord::W7E100 => 0x7E100,
            EngineWord::W7E104 => 0x7E104,
            EngineWord::W7E108 => 0x7E108,
        }
    }
}

/// One VM slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub enum Value {
    /// A plain 32-bit word (signed view).
    Int(i32),
    /// An address handle.
    Ptr(Ptr),
}

impl Value {
    /// The zero word (also the guest's null pointer).
    pub const ZERO: Value = Value::Int(0);

    /// The integer, or an error naming `what` for a handle.
    pub fn int(self, what: &str) -> Result<i32, ActorError> {
        match self {
            Value::Int(v) => Ok(v),
            Value::Ptr(p) => Err(ActorError::Kind(format!(
                "{what}: expected an integer, got {p:?}"
            ))),
        }
    }

    /// The handle, or an error naming `what` for an integer.
    pub fn ptr(self, what: &str) -> Result<Ptr, ActorError> {
        match self {
            Value::Ptr(p) => Ok(p),
            Value::Int(v) => Err(ActorError::Kind(format!(
                "{what}: expected a pointer, got {v:#x}"
            ))),
        }
    }

    /// Whether the guest word would be zero (a handle never is).
    pub fn is_zero(self) -> bool {
        self == Value::ZERO
    }
}
