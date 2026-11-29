//! Stateless native sound clock and command dispatch over the actual table owners.
//!
//! Every source load after a callback reads the live owner again. No callback list, clock context,
//! current command or queue snapshot is retained between operations.

use std::fmt;

/// Mode-0 handler table at `708C8`, selected by `4F248`.
pub const MODE0_HANDLER_TABLE: u32 = 0x708C8;
/// Mode-1 handler table at `7090C`, selected by `4FE04`.
pub const MODE1_HANDLER_TABLE: u32 = 0x7090C;

/// Explicit host-work bounds; zero is valid and fails before the corresponding first operation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Limits {
    /// Maximum callback-list nodes traversed by one clock call.
    pub nodes: usize,
    /// Maximum invocations of one node by one clock call.
    pub callbacks_per_node: usize,
    /// Maximum handler/pop iterations of one dispatcher call.
    pub dispatch: usize,
}

/// Required calls, all executed against the same live owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// `4CB1C(context)`; its return value is ignored by the clock.
    Cd4CB1C {
        /// Live context retained in `s17`.
        context: u32,
    },
    /// Indirect node callback `driver+0C(driver)`.
    Callback {
        /// Callback address freshly read for this iteration.
        address: u32,
        /// Actual driver/callback node.
        driver: u32,
    },
    /// Indirect command handler from the immutable source table.
    Handler {
        /// Handler address read from `708C8` or `7090C`.
        address: u32,
        /// Actual driver whose current payload is at `driver+3C`.
        driver: u32,
        /// Current command payload address passed as `a1`.
        command: u32,
    },
    /// `4D8AC(context)`; its return value is ignored by the clock.
    Hardware4D8AC {
        /// Live context retained in `s17`.
        context: u32,
    },
}

/// Short-borrow access to the actual context, drivers and required callees.
pub trait Owner {
    /// Owner access or required callee failure.
    type Error;

    /// Reads the `gp`-selected context at the indicated source load.
    fn global_context(&mut self, pc: u32) -> Result<u32, Self::Error>;
    /// Reads one actual context word.
    fn context_word(&mut self, pc: u32, context: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Completes one actual context word store.
    fn context_store(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error>;
    /// Reads one actual driver word.
    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Self::Error>;
    /// Completes one actual driver word store.
    fn driver_store(
        &mut self,
        pc: u32,
        driver: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error>;
    /// Executes a required call; callbacks return a delay, source-ignored results may be `None`.
    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, Self::Error>;
}

/// Additional actual-current and immutable-US.GAM operations used only by dispatchers.
pub trait DispatchOwner: Owner {
    /// Reads the actual current command halfword at `driver+3C+offset`.
    fn current_half(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u16, Self::Error>;
    /// Executes original `4D394`; `None` is empty zero, `Some(0)` is an immediate command.
    fn pop_current(&mut self, pc: u32, driver: u32) -> Result<Option<u32>, Self::Error>;
    /// Reads one immutable handler-table word from US.GAM.
    fn handler_word(&mut self, pc: u32, table: u32, opcode: u16) -> Result<u32, Self::Error>;
}

/// First terminal failure; completed owner mutations are deliberately not rolled back.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E> {
    /// Owner access failed at a specific source instruction.
    Access {
        /// Source load/store instruction.
        pc: u32,
        /// Owner failure.
        source: E,
    },
    /// Required callee failed after the completed source prefix.
    Call {
        /// Source `jal`/`jalr` instruction.
        pc: u32,
        /// Exact attempted call.
        call: Call,
        /// Callee failure.
        source: E,
    },
    /// A callback completed without establishing its consumed delay.
    MissingDelay {
        /// Original callback instruction.
        pc: u32,
    },
    /// Callback-list traversal exceeded its explicit node bound.
    NodeLimit {
        /// Node about to be traversed.
        driver: u32,
        /// Configured bound.
        budget: usize,
    },
    /// One callback node remained due for its explicit invocation bound.
    CallbackLimit {
        /// Node that did not leave the due state.
        driver: u32,
        /// Configured per-node bound.
        budget: usize,
    },
    /// Immediate dispatch did not produce a nonzero delay within its explicit bound.
    DispatchLimit {
        /// Actual driver still being dispatched.
        driver: u32,
        /// Configured handler/pop bound.
        budget: usize,
    },
}

impl<E: fmt::Display> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Access { pc, source } => {
                write!(f, "native sound tick access at {pc:#x}: {source}")
            }
            Self::Call { pc, call, source } => {
                write!(f, "native sound tick call {call:?} at {pc:#x}: {source}")
            }
            Self::MissingDelay { pc } => {
                write!(f, "native sound callback missing delay at {pc:#x}")
            }
            Self::NodeLimit { driver, budget } => {
                write!(
                    f,
                    "native sound node budget {budget} exhausted at {driver:#x}"
                )
            }
            Self::CallbackLimit { driver, budget } => {
                write!(
                    f,
                    "native sound callback budget {budget} exhausted at {driver:#x}"
                )
            }
            Self::DispatchLimit { driver, budget } => {
                write!(
                    f,
                    "native sound dispatch budget {budget} exhausted at {driver:#x}"
                )
            }
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for Error<E> {}

/// Executes wrapper `52684`; the original function returns void, not a Boolean status.
pub fn tick_52684<O: Owner>(owner: &mut O, limits: Limits) -> Result<(), Error<O::Error>> {
    tick_4fe68(owner, limits)
}

/// Executes `4FE68..4FF98` directly over actual context and driver state.
pub fn tick_4fe68<O: Owner>(owner: &mut O, limits: Limits) -> Result<(), Error<O::Error>> {
    let context = global(owner, 0x4FE68)?;
    if context == 0 {
        return Ok(());
    }
    let clock = context_word(owner, 0x4FE80, context, 0xA8)?;
    let increment = context_word(owner, 0x4FE84, context, 0xAC)?;
    context_store(owner, 0x4FE90, context, 0xA8, clock.wrapping_add(increment))?;

    let ramp = context_word(owner, 0x4FE94, context, 0xBC)?;
    if ramp != 0 {
        let current = context_word(owner, 0x4FEA4, context, 0xC0)?;
        let sum = current.wrapping_add(ramp) as i32;
        let clamped = sum.clamp(0, 0x1000) as u32;
        let ramp_context = global(owner, 0x4FED0)?;
        context_store(owner, 0x4FED4, context, 0xC0, clamped)?;
        let stored = context_word(owner, 0x4FED8, ramp_context, 0xC0)?;
        let target = context_word(owner, 0x4FEDC, ramp_context, 0xB8)?;
        if stored == target {
            context_store(owner, 0x4FEEC, ramp_context, 0xBC, 0)?;
        }
    }

    if context_word(owner, 0x4FEF8, context, 0)? == 0 {
        return Ok(());
    }
    call(owner, 0x4FF08, Call::Cd4CB1C { context })?;
    let mut driver = context_word(owner, 0x4FF10, context, 0)?;
    let mut nodes = 0usize;
    while driver != 0 {
        if nodes >= limits.nodes {
            return Err(Error::NodeLimit {
                driver,
                budget: limits.nodes,
            });
        }
        nodes = nodes.saturating_add(1);
        let mut callbacks = 0usize;
        let clock_context = global(owner, 0x4FF20)?;
        let deadline = driver_word(owner, 0x4FF24, driver, 0x54)?;
        let clock = context_word(owner, 0x4FF28, clock_context, 0xA8)?;
        let mut due = deadline < clock;
        while due {
            if callbacks >= limits.callbacks_per_node {
                return Err(Error::CallbackLimit {
                    driver,
                    budget: limits.callbacks_per_node,
                });
            }
            callbacks = callbacks.saturating_add(1);
            let address = driver_word(owner, 0x4FF3C, driver, 0x0C)?;
            let delay = call(owner, 0x4FF44, Call::Callback { address, driver })?
                .ok_or(Error::MissingDelay { pc: 0x4FF44 })?;
            let previous = driver_word(owner, 0x4FF4C, driver, 0x54)?;
            let next_context = global(owner, 0x4FF50)?;
            let deadline = previous.wrapping_add(delay);
            driver_store(owner, 0x4FF58, driver, 0x54, deadline)?;
            let clock = context_word(owner, 0x4FF5C, next_context, 0xA8)?;
            due = deadline < clock;
        }
        driver = driver_word(owner, 0x4FF70, driver, 0)?;
    }
    call(owner, 0x4FF80, Call::Hardware4D8AC { context })?;
    Ok(())
}

/// Executes mode-0 dispatcher `4F22C..4F2AC`, returning the first nonzero delay.
pub fn dispatch_4f22c<O: DispatchOwner>(
    owner: &mut O,
    driver: u32,
    budget: usize,
) -> Result<u32, Error<O::Error>> {
    dispatch(owner, driver, budget, 17, MODE0_HANDLER_TABLE, true)
}

/// Executes mode-1 dispatcher `4FDE8..4FE68`, returning the first nonzero delay.
pub fn dispatch_4fde8<O: DispatchOwner>(
    owner: &mut O,
    driver: u32,
    budget: usize,
) -> Result<u32, Error<O::Error>> {
    dispatch(owner, driver, budget, 11, MODE1_HANDLER_TABLE, false)
}

fn dispatch<O: DispatchOwner>(
    owner: &mut O,
    driver: u32,
    budget: usize,
    opcode_limit: u16,
    table: u32,
    mode0: bool,
) -> Result<u32, Error<O::Error>> {
    let mut iterations = 0usize;
    loop {
        if iterations >= budget {
            return Err(Error::DispatchLimit { driver, budget });
        }
        iterations = iterations.saturating_add(1);
        let (current_pc, table_pc, call_pc, pop_pc, store_pc) = if mode0 {
            (0x4F250, 0x4F270, 0x4F278, 0x4F284, 0x4F290)
        } else {
            (0x4FE0C, 0x4FE2C, 0x4FE34, 0x4FE40, 0x4FE4C)
        };
        let opcode = current_half(owner, current_pc, driver, 0)?;
        if opcode < opcode_limit {
            let address = handler_word(owner, table_pc, table, opcode)?;
            call(
                owner,
                call_pc,
                Call::Handler {
                    address,
                    driver,
                    command: driver.wrapping_add(0x3C),
                },
            )?;
        }
        let delay = pop_current(owner, pop_pc, driver)?.unwrap_or(0);
        driver_store(owner, store_pc, driver, 0x60, delay)?;
        if delay != 0 {
            return Ok(delay);
        }
    }
}

fn global<O: Owner>(owner: &mut O, pc: u32) -> Result<u32, Error<O::Error>> {
    owner
        .global_context(pc)
        .map_err(|source| Error::Access { pc, source })
}

fn context_word<O: Owner>(
    owner: &mut O,
    pc: u32,
    context: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .context_word(pc, context, offset)
        .map_err(|source| Error::Access { pc, source })
}

fn context_store<O: Owner>(
    owner: &mut O,
    pc: u32,
    context: u32,
    offset: u32,
    value: u32,
) -> Result<(), Error<O::Error>> {
    owner
        .context_store(pc, context, offset, value)
        .map_err(|source| Error::Access { pc, source })
}

fn driver_word<O: Owner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    offset: u32,
) -> Result<u32, Error<O::Error>> {
    owner
        .driver_word(pc, driver, offset)
        .map_err(|source| Error::Access { pc, source })
}

fn driver_store<O: Owner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    offset: u32,
    value: u32,
) -> Result<(), Error<O::Error>> {
    owner
        .driver_store(pc, driver, offset, value)
        .map_err(|source| Error::Access { pc, source })
}

fn current_half<O: DispatchOwner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
    offset: u32,
) -> Result<u16, Error<O::Error>> {
    owner
        .current_half(pc, driver, offset)
        .map_err(|source| Error::Access { pc, source })
}

fn pop_current<O: DispatchOwner>(
    owner: &mut O,
    pc: u32,
    driver: u32,
) -> Result<Option<u32>, Error<O::Error>> {
    owner
        .pop_current(pc, driver)
        .map_err(|source| Error::Access { pc, source })
}

fn handler_word<O: DispatchOwner>(
    owner: &mut O,
    pc: u32,
    table: u32,
    opcode: u16,
) -> Result<u32, Error<O::Error>> {
    owner
        .handler_word(pc, table, opcode)
        .map_err(|source| Error::Access { pc, source })
}

fn call<O: Owner>(owner: &mut O, pc: u32, call: Call) -> Result<Option<u32>, Error<O::Error>> {
    owner
        .call(pc, call)
        .map_err(|source| Error::Call { pc, call, source })
}

/// Immutable original handler pointers, shared by every dispatch on one native sound owner.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct HandlerTables([u32; 28]);
impl HandlerTables {
    /// Reads both adjacent tables from checked US.GAM bytes; missing bytes reject construction.
    pub fn from_us_gam(source: &[u8]) -> Option<Self> {
        let mut values = [0; 28];
        for (index, value) in values.iter_mut().enumerate() {
            let start = (MODE0_HANDLER_TABLE as usize)
                .checked_sub(0xF800)?
                .checked_add(index.checked_mul(4)?)?;
            *value = u32::from_le_bytes(source.get(start..start.checked_add(4)?)?.try_into().ok()?);
        }
        Some(Self(values))
    }
    /// Resolves an in-range entry of the exact two original tables.
    pub fn word(&self, table: u32, opcode: u16) -> Option<u32> {
        let index = match table {
            MODE0_HANDLER_TABLE if opcode < 17 => usize::from(opcode),
            MODE1_HANDLER_TABLE if opcode < 11 => 17usize.checked_add(usize::from(opcode))?,
            _ => return None,
        };
        self.0.get(index).copied()
    }
}
