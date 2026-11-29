//! Source-ordered frame-end component `fn_0005A66C` over the existing [`Engine`] owners.
//!
//! The actual game counter `0x0007FBF4` remains in the native machine and is read through
//! [`Service::game_counter`]. The previous counter, accumulator, accumulator byte and pause word use
//! their established engine owners. Calls into drawing, sound and presentation are required service
//! boundaries; this component does not implement a full frame, GPU or clock.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::world::Engine;

/// Saved previous game counter `0x0007F278`.
pub const PREVIOUS_COUNTER_ADDRESS: u32 = 0x0007_F278;
/// Pause word `0x0007DBD0`.
pub const PAUSE_ADDRESS: u32 = 0x0007_DBD0;
/// Tick accumulator word `0x0007F1C8`, owned by [`Engine::accumulator`].
pub const ACCUMULATOR_ADDRESS: u32 = 0x0007_F1C8;
/// Normalized accumulator byte `0x0007E554`, owned by [`Engine::accumulate`].
pub const ACCUMULATE_ADDRESS: u32 = 0x0007_E554;

/// Required calls of `fn_0005A66C`, named by their source operation and call site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `5A674 -> 5E5DC(0)`, the draw-sync wrapper.
    DrawSync0,
    /// `5A67C -> 52684`, the logical sound tick.
    SoundTick52684,
    /// Conditional `5A6A0 -> 60EBC(0)`.
    VSync0,
    /// `5A758 -> 60C7C(3)`.
    SdkMode3,
    /// `5A760 -> 11474`, including that callee's own present/VBlank behavior.
    Present11474,
    /// `5A768 -> 1429C`.
    DrawUpload1429C,
    /// `5A770 -> 60C7C(0)`.
    SdkMode0,
}

impl Call {
    /// Guest PC of the `jal` instruction at this boundary.
    pub const fn pc(self) -> u32 {
        match self {
            Self::DrawSync0 => 0x0005_A674,
            Self::SoundTick52684 => 0x0005_A67C,
            Self::VSync0 => 0x0005_A6A0,
            Self::SdkMode3 => 0x0005_A758,
            Self::Present11474 => 0x0005_A760,
            Self::DrawUpload1429C => 0x0005_A768,
            Self::SdkMode0 => 0x0005_A770,
        }
    }
}

/// External machine and native operations required by the source function.
pub trait Service {
    /// Reads the actual machine game counter `0x0007FBF4` at the source load PC.
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError>;

    /// Executes one required call on the same engine owner.
    fn call(&mut self, engine: &mut Engine, call: Call) -> Result<(), ActorError>;
}

/// Explicit boundary for an integration that has not supplied the required native services.
#[derive(Clone, Copy, Debug, Default)]
pub struct MissingService;

impl Service for MissingService {
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: format!("startup frame end game counter 0x0007FBF4 at {pc:#x}"),
            site: None,
        })
    }

    fn call(&mut self, _engine: &mut Engine, call: Call) -> Result<(), ActorError> {
        Err(ActorError::Unsupported {
            what: format!("startup frame end service {call:?} at {:#x}", call.pc()),
            site: None,
        })
    }
}

/// Scalar results and completed conditional stores of one successful frame end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Actual counter read at `5A688`, after the sound tick.
    pub counter_after_sound: u32,
    /// Whether the previous-counter comparison selected `VSync0` at `5A6A0`.
    pub waited_for_vsync: bool,
    /// Wrapping `(counter - previous) << 7` at `5A6D0/5A6E4`; absent on the paused path.
    pub elapsed: Option<u32>,
    /// Accumulator value stored at `5A700`; absent on the paused path.
    pub accumulator_store: Option<u32>,
    /// Normalized byte stored at `5A714` or `5A724`; absent on the paused path.
    pub accumulate_store: Option<bool>,
    /// `0x200` stored at `5A744` when the unsigned accumulator exceeded `0x200`.
    pub accumulator_cap_store: Option<u32>,
    /// Actual counter read at `5A74C` and stored to `0x0007F278` at `5A754`.
    pub previous_counter_store: u32,
}

/// Short-borrow source access, allowing callers to retain one whole World during nested calls.
pub trait Owner {
    /// Reads the actual scalar or machine counter with its consumed width.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Completes a source store on the actual typed owner.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes the required nested operation before continuing this source function.
    fn call(&mut self, call: Call) -> Result<(), ActorError>;
}

/// Executes the main-loop entry at `100C4..100D8` on the same counter and engine owners.
/// The counter is sampled before either store. This runs once after scene initialization,
/// not once per frame; it is not a clock reset or a substitute for earlier loader history.
pub fn enter_main_loop(owner: &mut impl Owner) -> Result<u32, ActorError> {
    let counter = owner.read(0x100C4, 0x7FBF4, 4)?;
    owner.write(0x100D0, ACCUMULATOR_ADDRESS, 4, 0x800)?;
    owner.write(0x100D8, PREVIOUS_COUNTER_ADDRESS, 4, counter)?;
    Ok(counter)
}

struct EngineOwner<'a, S, O> {
    engine: &'a mut Engine,
    services: &'a mut S,
    observe: O,
}
impl<S: Service, O: FnMut(Store)> Owner for EngineOwner<'_, S, O> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        match (address, width) {
            (0x7FBF4, 4) => self.services.game_counter(pc),
            (ACCUMULATOR_ADDRESS, 4) => Ok(self.engine.accumulator),
            (ACCUMULATE_ADDRESS, 1) => Ok(u32::from(self.engine.accumulate)),
            _ if width == 4 => self.engine.word(address),
            _ => self.engine.words.read(pc, address, width),
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        match (address, width) {
            (ACCUMULATOR_ADDRESS, 4) => self.engine.accumulator = value,
            (ACCUMULATE_ADDRESS, 1) => self.engine.accumulate = value as u8 != 0,
            _ => self.engine.words.write(pc, address, width, value)?,
        }
        (self.observe)(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.services.call(self.engine, call)
    }
}

/// Executes `5A66C..5A774` in source order.
///
/// The component never advances the machine counter and never mirrors it into `Engine.words`.
/// Errors preserve all completed service calls and stores and stop before every future source
/// effect. The caller owns terminal lifecycle: after an error, retrying this function as a fresh
/// frame end is forbidden because a service or guest-store prefix may already have executed.
pub fn execute(
    engine: &mut Engine,
    services: &mut impl Service,
    observe: impl FnMut(Store),
) -> Result<Report, ActorError> {
    execute_owner(&mut EngineOwner {
        engine,
        services,
        observe,
    })
}

/// Executes the same `5A66C` source on a caller that retains its complete native owners.
/// Every scalar read follows the original instruction order; services may mutate later inputs.
pub fn execute_owner(owner: &mut impl Owner) -> Result<Report, ActorError> {
    owner.call(Call::DrawSync0)?;
    owner.call(Call::SoundTick52684)?;

    let counter_after_sound = owner.read(0x0005_A688, 0x7FBF4, 4)?;
    let previous_after_sound = owner.read(0x0005_A690, PREVIOUS_COUNTER_ADDRESS, 4)?;
    let waited_for_vsync = previous_after_sound == counter_after_sound.wrapping_sub(1);
    if waited_for_vsync {
        owner.call(Call::VSync0)?;
    }

    let paused = owner.read(0x0005_A6AC, PAUSE_ADDRESS, 4)? != 0;
    let mut elapsed = None;
    let mut next_accumulator = None;
    let mut next_accumulate = None;
    if !paused {
        let counter = owner.read(0x0005_A6C0, 0x7FBF4, 4)?;
        let previous = owner.read(0x0005_A6C8, PREVIOUS_COUNTER_ADDRESS, 4)?;
        let value = counter.wrapping_sub(previous).wrapping_shl(7);
        let accumulator = if owner.read(0x0005_A6D8, ACCUMULATE_ADDRESS, 1)? != 0 {
            owner
                .read(0x0005_A6EC, ACCUMULATOR_ADDRESS, 4)?
                .wrapping_add(value)
        } else {
            0x100
        };
        owner.write(0x0005_A700, ACCUMULATOR_ADDRESS, 4, accumulator)?;
        let accumulate = (value as i32) > 0x100;
        owner.write(
            if accumulate { 0x0005_A714 } else { 0x0005_A724 },
            ACCUMULATE_ADDRESS,
            1,
            u32::from(accumulate),
        )?;
        elapsed = Some(value);
        next_accumulator = Some(accumulator);
        next_accumulate = Some(accumulate);
    }

    let mut accumulator_cap_store = None;
    if owner.read(0x0005_A72C, ACCUMULATOR_ADDRESS, 4)? > 0x200 {
        owner.write(0x0005_A744, ACCUMULATOR_ADDRESS, 4, 0x200)?;
        accumulator_cap_store = Some(0x200);
    }

    let previous_counter_store = owner.read(0x0005_A74C, 0x7FBF4, 4)?;
    owner.write(
        0x0005_A754,
        PREVIOUS_COUNTER_ADDRESS,
        4,
        previous_counter_store,
    )?;

    owner.call(Call::SdkMode3)?;
    owner.call(Call::Present11474)?;
    owner.call(Call::DrawUpload1429C)?;
    owner.call(Call::SdkMode0)?;

    Ok(Report {
        counter_after_sound,
        waited_for_vsync,
        elapsed,
        accumulator_store: next_accumulator,
        accumulate_store: next_accumulate,
        accumulator_cap_store,
        previous_counter_store,
    })
}
