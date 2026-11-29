//! Native object and level context for the reached actor-initialization prefix.
//!
//! The floor adapter executes the existing `fn_00048804` port on the shared [`World`]. It does not
//! accept a prepared floor result or a second geometry representation. Property 47 dereferences the
//! constructor-established parameter block, and property 89 is derived from the same progress input
//! that initializes the single [`LevelState`] owner.

use std::fmt;

use hp2_potter_static_world::Executable;

use crate::actor_init::{DIRECT_FLOOR_QUERY_PC, FloorOutcome, HOME_FLOOR_QUERY_PC, ObjectState};
use crate::level_state::{LevelInputs, LevelState, LevelStateError, ProgressTable};
use crate::value::{Ptr, Value};
use crate::world::World;
use crate::{ActorError, physics};

/// Original halfword read by property 89.
pub const PROGRESS_ADDRESS: u32 = 0x0008_44C4;
/// `lhu` of property 89 in `fn_00041C34`.
pub const PROPERTY_89_READ_PC: u32 = 0x0004_252C;
/// Delay-slot shift of property 89.
pub const PROPERTY_89_SHIFT_PC: u32 = 0x0004_2538;
/// `lw [obj+0xE4]` of property 47.
pub const PROPERTY_47_READ_PC: u32 = 0x0004_2058;
/// `lw [[obj+0xE4]]` of property 47.
pub const PROPERTY_47_DEREF_PC: u32 = 0x0004_2060;
/// Object field holding the parameter-block pointer.
pub const PARAMETER_POINTER_OFFSET: u32 = 0xE4;
/// First object field of the constructor-established parameter block.
pub const PARAMETER_BLOCK_OFFSET: u32 = 0xE8;
/// Native return site of the direct script floor call.
pub const FLOOR_RETURN_PC: u32 = 0x0003_ED3C;

/// One owner of the original progress halfword and the level state initialized from it.
///
/// Legacy components keep the explicit halfword beside `LevelState`. Integrated construction reads
/// it from the same current-global word used by the VM, so later writes cannot diverge. There is
/// deliberately no separate progress writer in this bounded component.
#[derive(Debug)]
pub struct ProgressContext {
    level: LevelState,
    progress: u16,
}

impl ProgressContext {
    /// Consumes one original input set and initializes both views from its progress halfword.
    pub fn from_executable(
        executable: &Executable,
        inputs: LevelInputs,
    ) -> Result<Self, InitContextError> {
        let progress = inputs.progress;
        let level =
            LevelState::from_executable(executable, inputs).map_err(InitContextError::Level)?;
        Ok(Self { level, progress })
    }

    /// Consumes integrated current/saved storage without a second property-89 owner.
    pub fn from_executable_with_memory(
        executable: &Executable,
        inputs: LevelInputs,
        memory: crate::level_state::InitialMemory,
    ) -> Result<Self, InitContextError> {
        let level = LevelState::from_executable_with_memory(executable, inputs, memory)
            .map_err(InitContextError::Level)?;
        Ok(Self { level, progress: 0 })
    }

    /// Builds the same single-source context from a checked synthetic or original table.
    pub fn from_table(table: ProgressTable, inputs: LevelInputs) -> Result<Self, InitContextError> {
        let progress = inputs.progress;
        let level = LevelState::from_table(table, inputs).map_err(InitContextError::Level)?;
        Ok(Self { level, progress })
    }

    /// Shared counter/base/progress-flag owner.
    pub fn level(&self) -> &LevelState {
        &self.level
    }

    /// Mutable counter/base/progress-flag owner; the progress halfword itself has no writer here.
    pub fn level_mut(&mut self) -> &mut LevelState {
        &mut self.level
    }

    /// Current reaching value of `[0x000844C4]`.
    pub fn progress(&self) -> u16 {
        self.level
            .initial_memory()
            .and_then(|memory| memory.read_current_u16(PROGRESS_ADDRESS).ok())
            .unwrap_or(self.progress)
    }

    /// Property 89: zero-extend the halfword and return `(progress << 12)`, not a boolean.
    pub fn property_89(&self) -> i32 {
        (self.progress() as i32) << 12
    }

    /// Predicate used by the reached script branches.
    pub fn property_89_nonzero(&self) -> bool {
        self.progress() != 0
    }
}

/// Which original `op0xC0` site invoked the same native floor wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorQuerySite {
    /// Home/path branch at `DPSX+0x69938`.
    HomePath,
    /// Direct branch at `DPSX+0x69944`.
    Direct,
}

impl FloorQuerySite {
    /// DPSX byte offset of the script instruction.
    pub const fn pc(self) -> u32 {
        match self {
            Self::HomePath => HOME_FLOOR_QUERY_PC,
            Self::Direct => DIRECT_FLOOR_QUERY_PC,
        }
    }
}

/// Shared-world adapter for the reached initialization object.
#[derive(Debug)]
pub struct InitContext<'a> {
    world: &'a mut World,
    actor: usize,
}

impl<'a> InitContext<'a> {
    /// Borrows the actual object and collision resource of a shared world.
    pub fn new(world: &'a mut World, actor: usize) -> Self {
        Self { world, actor }
    }

    /// Native actor index used by the existing physics API.
    pub const fn actor(&self) -> usize {
        self.actor
    }

    /// Immutable access to the same world used by floor and property reads.
    pub fn world(&self) -> &World {
        self.world
    }

    /// Mutable access to the same world between native calls.
    pub fn world_mut(&mut self) -> &mut World {
        self.world
    }

    /// Executes `fn_0003ECE0 -> fn_00048804` on current object state and resource geometry.
    ///
    /// The wrapper clears `obj+0x9C` bit `0x40000` before the query and OR-restores it only after a
    /// successful return. On a typed query frontier, earlier writes and the cleared bit remain as
    /// effects; no result rollback or fabricated floor is performed.
    pub fn floor_query(&mut self, site: FloorQuerySite) -> Result<FloorOutcome, InitContextError> {
        let pc = site.pc();
        let before = self
            .world
            .actor(self.actor)
            .and_then(|actor| actor.obj.u32(0x9C))
            .map_err(|source| InitContextError::FloorQuery { pc, source })?;
        let kept = before & 0x0004_0000;
        self.world
            .actor_mut(self.actor)
            .and_then(|actor| actor.obj.set_u32(0x9C, before & 0xFFFB_FFFF))
            .map_err(|source| InitContextError::FloorQuery { pc, source })?;
        physics::floor_query(self.world, self.actor)
            .map_err(|source| InitContextError::FloorQuery { pc, source })?;
        let after = self
            .world
            .actor(self.actor)
            .and_then(|actor| actor.obj.u32(0x9C))
            .map_err(|source| InitContextError::FloorQuery { pc, source })?;
        self.world
            .actor_mut(self.actor)
            .and_then(|actor| actor.obj.set_u32(0x9C, after | kept))
            .map_err(|source| InitContextError::FloorQuery { pc, source })?;
        let object = &self
            .world
            .actor(self.actor)
            .map_err(|source| InitContextError::FloorQuery { pc, source })?
            .obj;
        let word = |offset| {
            object
                .i32(offset)
                .map_err(|source| InitContextError::FloorQuery { pc, source })
        };
        Ok(FloorOutcome {
            position: [word(0x34)?, word(0x38)?, word(0x3C)?],
            word_40: word(0x40)?,
            flags_9c: object
                .u32(0x9C)
                .map_err(|source| InitContextError::FloorQuery { pc, source })?,
            flags_a0: object
                .u32(0xA0)
                .map_err(|source| InitContextError::FloorQuery { pc, source })?,
        })
    }

    /// Reads property 47 through `obj+0xE4`, requiring the constructor mapping `E4 = obj+E8`.
    pub fn property_47(&self) -> Result<i32, InitContextError> {
        let pointer = self
            .world
            .actor(self.actor)
            .and_then(|actor| actor.obj.value(PARAMETER_POINTER_OFFSET))
            .map_err(|source| InitContextError::ObjectRead {
                pc: PROPERTY_47_READ_PC,
                offset: PARAMETER_POINTER_OFFSET,
                source,
            })?;
        match pointer {
            Value::Int(0) => Err(InitContextError::MissingParameterBlock {
                pc: PROPERTY_47_DEREF_PC,
            }),
            Value::Ptr(Ptr::Field {
                actor,
                offset: 0xE8,
            }) if actor == self.actor => self
                .world
                .actor(self.actor)
                .and_then(|actor| actor.obj.i32(PARAMETER_BLOCK_OFFSET))
                .map_err(|source| InitContextError::ObjectRead {
                    pc: PROPERTY_47_DEREF_PC,
                    offset: PARAMETER_BLOCK_OFFSET,
                    source,
                }),
            actual => Err(InitContextError::UnsupportedParameterBlock {
                pc: PROPERTY_47_DEREF_PC,
                actual,
            }),
        }
    }
}

/// Native services used by the linked actor-init prefix without prepared floor/property inputs.
pub trait NativeContext {
    /// Commits current prefix object fields before a native call reads them. Constructor state is
    /// insufficient after script writes to positions, flags, model or property 52.
    fn prepare_object(&mut self, pc: u32, object: &ObjectState) -> Result<(), InitContextError>;

    /// Executes the direct floor wrapper. Home-path execution needs its preceding path writes in
    /// the same World and remains a typed boundary until that writeback is supplied.
    fn floor_query(&mut self, pc: u32) -> Result<FloorOutcome, InitContextError>;

    /// Reads the current floor-height word through the object's own parameter block.
    fn property_47(&self) -> Result<i32, InitContextError>;
}

impl NativeContext for InitContext<'_> {
    fn prepare_object(&mut self, pc: u32, object: &ObjectState) -> Result<(), InitContextError> {
        if pc != DIRECT_FLOOR_QUERY_PC {
            return Err(InitContextError::UnsupportedFloorQuerySite { pc });
        }
        write_prefix_object(self.world, self.actor, object)
            .map_err(|source| InitContextError::FloorQuery { pc, source })
    }

    fn floor_query(&mut self, pc: u32) -> Result<FloorOutcome, InitContextError> {
        if pc != DIRECT_FLOOR_QUERY_PC {
            return Err(InitContextError::UnsupportedFloorQuerySite { pc });
        }
        InitContext::floor_query(self, FloorQuerySite::Direct)
    }

    fn property_47(&self) -> Result<i32, InitContextError> {
        InitContext::property_47(self)
    }
}

/// Writes only the tracked object fields; residual parameter words and native floor effects such
/// as E8/F4/F6 remain owned by World. Event slots and frame storage are written by the handoff.
pub(crate) fn write_prefix_object(
    world: &mut World,
    actor: usize,
    object: &ObjectState,
) -> Result<(), ActorError> {
    let ac = world.actor_mut(actor)?;
    ac.obj.set_u32(0x9C, object.flags_9c)?;
    ac.obj.set_u32(0xA0, object.flags_a0)?;
    for (offset, value) in [
        (0x14, object.first_path),
        (0x1C, object.current_path),
        (0xCC, object.model),
    ] {
        ac.obj.set_value(
            offset,
            value.map_or(Value::ZERO, |value| Value::Ptr(Ptr::Dpsx(value.0))),
        )?;
    }
    for (offset, value) in [
        (0x34, object.position[0]),
        (0x38, object.position[1]),
        (0x3C, object.position[2]),
        (0x40, object.word_40),
        (0x90, object.home[0]),
        (0x94, object.home[1]),
        (0x98, object.home[2]),
        (0x24, object.angles[0]),
        (0x28, object.angles[1]),
        (0x2C, object.angles[2]),
        (0x84, object.home_angles[0]),
        (0x88, object.home_angles[1]),
        (0x8C, object.home_angles[2]),
        (0x14C, object.word_14c),
        (0xF8, object.property_52),
    ] {
        ac.obj.set_u32(offset, value as u32)?;
    }
    for (offset, value) in [
        (0x152, object.owned_byte_id),
        (0xC2, object.owned_flag_id),
        (0x11C, object.half_11c),
        (0x11E, object.half_11e),
        (0x120, object.half_120),
        (0x122, object.half_122),
    ] {
        ac.obj.set_u16(offset, value)?;
    }
    if let Some(value) = object.half_150 {
        ac.obj.set_u16(0x150, value)?;
    }
    Ok(())
}

/// Exact native context, resource or original-read boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InitContextError {
    /// Construction of the single level owner failed.
    Level(LevelStateError),
    /// Linked actor init left the proved direct site, including the not-yet-written home path.
    UnsupportedFloorQuerySite {
        /// Unrecognized DPSX offset.
        pc: u32,
    },
    /// The script floor wrapper or its native query stopped at a typed frontier.
    FloorQuery {
        /// DPSX offset of the invoking `op0xC0`.
        pc: u32,
        /// Existing physics/object error with its original read or branch.
        source: ActorError,
    },
    /// A property getter could not read the required object field.
    ObjectRead {
        /// Original getter instruction.
        pc: u32,
        /// Object byte offset being read.
        offset: u32,
        /// Native object error.
        source: ActorError,
    },
    /// Property 47 reached a null parameter-block pointer.
    MissingParameterBlock {
        /// Original dereference instruction.
        pc: u32,
    },
    /// The native adapter supports only the constructor's own `obj+E8` parameter block.
    UnsupportedParameterBlock {
        /// Original dereference instruction.
        pc: u32,
        /// Actual typed value at `obj+0xE4`.
        actual: Value,
    },
}

impl fmt::Display for InitContextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Level(error) => write!(f, "initialization level context: {error}"),
            Self::UnsupportedFloorQuerySite { pc } => {
                write!(f, "unsupported actor-init floor site DPSX+{pc:#x}")
            }
            Self::FloorQuery { pc, source } => {
                write!(f, "floor query at DPSX+{pc:#x}: {source}")
            }
            Self::ObjectRead { pc, offset, source } => {
                write!(f, "object read +{offset:#x} at {pc:#010x}: {source}")
            }
            Self::MissingParameterBlock { pc } => {
                write!(f, "null parameter block dereference at {pc:#010x}")
            }
            Self::UnsupportedParameterBlock { pc, actual } => write!(
                f,
                "unsupported parameter block {actual:?} at {pc:#010x}; expected the object's own +0xE8"
            ),
        }
    }
}

impl std::error::Error for InitContextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Level(error) => Some(error),
            Self::FloorQuery { source, .. } | Self::ObjectRead { source, .. } => Some(source),
            Self::UnsupportedFloorQuerySite { .. }
            | Self::MissingParameterBlock { .. }
            | Self::UnsupportedParameterBlock { .. } => None,
        }
    }
}
