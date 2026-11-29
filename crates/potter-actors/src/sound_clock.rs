//! Bounded sound command queues, callback clock and command-4 transitions.
//!
//! The component has no host clock, frame schedule or implicit guest memory. Native indices replace
//! guest node, record and sample pointers. [`CallbackQueue`] ports the reached part of
//! `fn_0004FE68`; [`CommandQueue`] ports the relative-delay list operations at
//! `fn_0004D394`/`fn_0004D418`/`fn_0004D4F8`. [`CommandDriver`] covers only command 4 and the
//! command-4-producing tail reached after the other command-2 effects. The remaining commands,
//! driver initialization and resource selection are explicit frontiers, not no-op implementations.

use std::fmt;

use crate::sound_state::{CompletionInput, CompletionTransition, complete_record};

/// The command opcode dispatched to `fn_0004E2E0`.
pub const COMMAND4: u16 = 4;
/// The default safety bound for callbacks returning zero while their deadline remains due.
pub const DEFAULT_CALLBACK_BUDGET: usize = 1024;
/// The default safety bound for immediate command-dispatch iterations.
pub const DEFAULT_DISPATCH_BUDGET: usize = 1024;

/// A native index of a callback-list node, replacing guest `node` pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(usize);

impl NodeId {
    /// Creates a handle to be checked by the receiving component.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native vector index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A native identifier of a node callback, replacing the guest function pointer at `node+0x0C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CallbackId(usize);

impl CallbackId {
    /// Creates an identifier; its executable mapping is supplied by the caller.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native identifier.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A native index of a sound record, replacing guest record pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RecordId(usize);

impl RecordId {
    /// Creates a handle to be checked by the receiving component.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native vector index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// A native index of a sample descriptor, replacing guest sample pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SampleId(usize);

impl SampleId {
    /// Creates a handle to be checked by the receiving component.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native vector index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Errors of the bounded queue and callback subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundClockError {
    /// A callback-list handle is outside the node storage.
    InvalidNode(NodeId),
    /// The initial callback links contain a cycle.
    CyclicCallbackQueue,
    /// A record handle is outside the record storage.
    InvalidRecord(RecordId),
    /// A sample handle is outside the sample storage.
    InvalidSample(SampleId),
    /// A command outside the implemented command-4 subset reached the driver.
    UnsupportedCommand(u16),
    /// The command driver has no current command at `driver+0x3C`.
    MissingPendingCommand,
    /// A zero minimum delay would reproduce a non-terminating immediate requeue.
    ZeroMinimumDelay,
    /// A callback remained due for the explicit invocation budget.
    CallbackLimit {
        /// The node that did not leave the due state.
        node: NodeId,
        /// The per-node invocation budget.
        budget: usize,
    },
    /// Immediate dispatch did not reach a nonzero pop result within the explicit budget.
    DispatchLimit {
        /// The command still pending at the next handler boundary.
        pending: Command,
        /// The maximum number of handler invocations.
        budget: usize,
    },
    /// Host vector storage could not be reserved.
    Allocation,
}

impl fmt::Display for SoundClockError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNode(node) => write!(f, "invalid callback node {}", node.index()),
            Self::CyclicCallbackQueue => write!(f, "cyclic callback queue"),
            Self::InvalidRecord(record) => write!(f, "invalid sound record {}", record.index()),
            Self::InvalidSample(sample) => write!(f, "invalid sample {}", sample.index()),
            Self::UnsupportedCommand(opcode) => {
                write!(f, "unsupported sound command {opcode}")
            }
            Self::MissingPendingCommand => write!(f, "missing pending sound command"),
            Self::ZeroMinimumDelay => write!(f, "zero command-4 requeue delay"),
            Self::CallbackLimit { node, budget } => {
                write!(
                    f,
                    "callback budget {budget} exhausted at node {}",
                    node.index()
                )
            }
            Self::DispatchLimit { pending, budget } => write!(
                f,
                "sound dispatch budget {budget} exhausted at opcode {} record {}",
                pending.opcode,
                pending.record.index()
            ),
            Self::Allocation => write!(f, "sound queue allocation failed"),
        }
    }
}

impl std::error::Error for SoundClockError {}

/// The clock words at context `+0xA8/+0xAC` used by `fn_0004FE68`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockContext {
    /// Current unsigned 32-bit clock, initially context `+0xA8`.
    pub clock: u32,
    /// Per-invocation increment, initially context `+0xAC`.
    pub increment: u32,
}

/// One callback-list node; native handles replace guest links and callback pointers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackNode {
    callback: CallbackId,
    deadline: u32,
    next: Option<NodeId>,
}

impl CallbackNode {
    /// Creates an unlinked node with explicit callback and `node+0x54` deadline.
    pub const fn new(callback: CallbackId, deadline: u32) -> Self {
        Self {
            callback,
            deadline,
            next: None,
        }
    }

    /// Creates a node with an explicit initial `node+0x00` link.
    pub const fn linked(callback: CallbackId, deadline: u32, next: Option<NodeId>) -> Self {
        Self {
            callback,
            deadline,
            next,
        }
    }

    /// Returns the native callback identifier.
    pub const fn callback(&self) -> CallbackId {
        self.callback
    }

    /// Returns the current deadline.
    pub const fn deadline(&self) -> u32 {
        self.deadline
    }

    /// Returns the next native node handle.
    pub const fn next(&self) -> Option<NodeId> {
        self.next
    }
}

/// One observed `deadline += callback_result` update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallbackTransition {
    /// Native callback identifier passed to the callback adapter.
    pub callback: CallbackId,
    /// Native node handle passed as the original callback's only argument.
    pub node: NodeId,
    /// Deadline immediately before the callback returned.
    pub previous_deadline: u32,
    /// Unsigned 32-bit callback result.
    pub delay: u32,
    /// Deadline after wrapping addition and before the next due check.
    pub deadline: u32,
}

/// The result of one clock invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockTransition {
    /// Clock before adding the context increment.
    pub previous_clock: u32,
    /// Clock used by every deadline comparison in this invocation.
    pub clock: u32,
    /// Callbacks in their original node/requeue order.
    pub callbacks: Vec<CallbackTransition>,
}

/// A standalone callback list and its explicit clock context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallbackQueue {
    context: ClockContext,
    nodes: Vec<CallbackNode>,
    head: Option<NodeId>,
}

impl CallbackQueue {
    /// Starts from explicit context, node and head inputs.
    pub fn new(
        context: ClockContext,
        nodes: Vec<CallbackNode>,
        head: Option<NodeId>,
    ) -> Result<Self, SoundClockError> {
        for node in &nodes {
            if let Some(next) = node.next
                && next.index() >= nodes.len()
            {
                return Err(SoundClockError::InvalidNode(next));
            }
        }
        if let Some(head) = head
            && head.index() >= nodes.len()
        {
            return Err(SoundClockError::InvalidNode(head));
        }
        let queue = Self {
            context,
            nodes,
            head,
        };
        queue.validate_chain()?;
        Ok(queue)
    }

    /// Returns the current context words.
    pub const fn context(&self) -> ClockContext {
        self.context
    }

    /// Returns the callback-list head.
    pub const fn head(&self) -> Option<NodeId> {
        self.head
    }

    /// Returns a node by its checked native handle.
    pub fn node(&self, node: NodeId) -> Result<&CallbackNode, SoundClockError> {
        self.nodes
            .get(node.index())
            .ok_or(SoundClockError::InvalidNode(node))
    }

    /// Inserts a new node at the head, matching `fn_0004D5AC`; deadlines are not sorted.
    pub fn insert_front(
        &mut self,
        callback: CallbackId,
        deadline: u32,
    ) -> Result<NodeId, SoundClockError> {
        self.nodes
            .try_reserve(1)
            .map_err(|_| SoundClockError::Allocation)?;
        let id = NodeId::new(self.nodes.len());
        self.nodes
            .push(CallbackNode::linked(callback, deadline, self.head));
        self.head = Some(id);
        Ok(id)
    }

    /// Advances the clock and runs due callbacks with the default safety budget.
    pub fn advance<F>(&mut self, callback: F) -> Result<ClockTransition, SoundClockError>
    where
        F: FnMut(CallbackId, NodeId) -> Result<u32, SoundClockError>,
    {
        self.advance_with_budget(DEFAULT_CALLBACK_BUDGET, callback)
    }

    /// Advances the clock and runs due callbacks with an explicit per-node safety budget.
    ///
    /// The clock and deadline additions are guest wrapping additions. A callback runs exactly when
    /// `deadline < clock` as an unsigned comparison; equality does not fire. A zero result is not
    /// ignored: the same node is called again until it is not due or the budget is exhausted.
    pub fn advance_with_budget<F>(
        &mut self,
        budget: usize,
        mut callback: F,
    ) -> Result<ClockTransition, SoundClockError>
    where
        F: FnMut(CallbackId, NodeId) -> Result<u32, SoundClockError>,
    {
        let previous_clock = self.context.clock;
        self.context.clock = self.context.clock.wrapping_add(self.context.increment);
        let clock = self.context.clock;
        let mut transitions = Vec::new();
        let mut current = self.head;
        let mut visited = 0usize;
        while let Some(id) = current {
            visited = visited
                .checked_add(1)
                .ok_or(SoundClockError::CyclicCallbackQueue)?;
            if visited > self.nodes.len() {
                return Err(SoundClockError::CyclicCallbackQueue);
            }
            let node = *self.node(id)?;
            let mut calls = 0usize;
            while self.node(id)?.deadline < clock {
                calls = calls
                    .checked_add(1)
                    .ok_or(SoundClockError::CallbackLimit { node: id, budget })?;
                if calls > budget {
                    return Err(SoundClockError::CallbackLimit { node: id, budget });
                }
                let previous_deadline = self.node(id)?.deadline;
                let delay = callback(node.callback, id)?;
                let deadline = previous_deadline.wrapping_add(delay);
                self.nodes
                    .get_mut(id.index())
                    .ok_or(SoundClockError::InvalidNode(id))?
                    .deadline = deadline;
                transitions
                    .try_reserve(1)
                    .map_err(|_| SoundClockError::Allocation)?;
                transitions.push(CallbackTransition {
                    callback: node.callback,
                    node: id,
                    previous_deadline,
                    delay,
                    deadline,
                });
            }
            current = node.next;
        }
        Ok(ClockTransition {
            previous_clock,
            clock,
            callbacks: transitions,
        })
    }

    fn validate_chain(&self) -> Result<(), SoundClockError> {
        let mut current = self.head;
        let mut visited = 0usize;
        while let Some(id) = current {
            visited = visited
                .checked_add(1)
                .ok_or(SoundClockError::CyclicCallbackQueue)?;
            if visited > self.nodes.len() {
                return Err(SoundClockError::CyclicCallbackQueue);
            }
            current = self.node(id)?.next;
        }
        Ok(())
    }
}

/// A command value stored in the active relative-delay queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command {
    /// Original command halfword at command block `+0x00`.
    pub opcode: u16,
    /// Native record handle from command block `+0x0C`.
    pub record: RecordId,
}

/// An active command and its delay relative to the preceding active command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveCommand {
    /// The command payload.
    pub command: Command,
    /// Original signed-compared, wrapping 32-bit relative delay.
    pub relative_delay: u32,
}

/// The active command list; free-pool allocation is deliberately outside this component.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandQueue {
    active: Vec<ActiveCommand>,
}

impl CommandQueue {
    /// Starts with no active commands.
    pub const fn new() -> Self {
        Self { active: Vec::new() }
    }

    /// Starts from explicit active commands in original list order.
    pub fn from_active(active: Vec<ActiveCommand>) -> Self {
        Self { active }
    }

    /// Returns active commands in original list order.
    pub fn active(&self) -> &[ActiveCommand] {
        &self.active
    }

    /// Inserts by signed delay comparison, preserving FIFO order for equal delays.
    ///
    /// Before inserting at position `i`, the old command at `i` loses the inserted delay. Passing
    /// a command subtracts that command's relative delay with guest wrapping. This is the active
    /// list portion of `fn_0004D418`; free-node reuse is not represented.
    pub fn insert(&mut self, command: Command, delay: u32) -> Result<(), SoundClockError> {
        self.active
            .try_reserve(1)
            .map_err(|_| SoundClockError::Allocation)?;
        let mut remaining = delay;
        let mut position = self.active.len();
        for (index, existing) in self.active.iter_mut().enumerate() {
            if (remaining as i32) < (existing.relative_delay as i32) {
                existing.relative_delay = existing.relative_delay.wrapping_sub(remaining);
                position = index;
                break;
            }
            remaining = remaining.wrapping_sub(existing.relative_delay);
        }
        self.active.insert(
            position,
            ActiveCommand {
                command,
                relative_delay: remaining,
            },
        );
        Ok(())
    }

    /// Removes and returns the head and its relative delay, as in `fn_0004D394`.
    pub fn pop(&mut self) -> Option<ActiveCommand> {
        if self.active.is_empty() {
            None
        } else {
            Some(self.active.remove(0))
        }
    }

    /// Removes every command for `record`, adding each removed delay to its successor.
    ///
    /// This is the active-list transition of `fn_0004D4F8`; moving removed nodes to a free pool is
    /// outside the component. The return value is the number of removed commands.
    pub fn remove_record(&mut self, record: RecordId) -> Result<usize, SoundClockError> {
        let mut removed = 0usize;
        let mut index = 0usize;
        while index < self.active.len() {
            let current = *self
                .active
                .get(index)
                .ok_or(SoundClockError::InvalidRecord(record))?;
            if current.command.record != record {
                index = index
                    .checked_add(1)
                    .ok_or(SoundClockError::InvalidRecord(record))?;
                continue;
            }
            if let Some(next_index) = index.checked_add(1)
                && let Some(next) = self.active.get_mut(next_index)
            {
                next.relative_delay = next.relative_delay.wrapping_add(current.relative_delay);
            }
            self.active.remove(index);
            removed = removed
                .checked_add(1)
                .ok_or(SoundClockError::InvalidRecord(record))?;
        }
        Ok(removed)
    }
}

/// The descriptor fields used by the reached mode-0 sample initialization.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleData {
    /// Descriptor word `+0x00`: numerator of the command-4 duration calculation.
    pub sample_count: u32,
    /// Descriptor word `+0x04`; its low signed halfword is the 4.12 pitch value.
    pub pitch_flags: u32,
    /// Descriptor halfword `+0x0A`; zero enables command-4 scheduling in the reached mode-0 path.
    pub loop_halfword: u16,
}

/// Record fields that control command-4 creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordTiming {
    /// Record word `+0x24`, the unsigned divisor.
    pub rate_divisor: u32,
    /// Record halfword `+0x40`; zero suppresses command-4 creation.
    pub schedule_mode: u16,
}

impl RecordTiming {
    /// Derives reached mode-0 timing fields from a sample descriptor.
    ///
    /// `fn_000511A0` computes `((sample+4 as i16) * 44100) >> 12` with 32-bit guest arithmetic and
    /// stores whether `sample+0x0A` is zero. Other driver modes are outside this constructor.
    pub fn from_mode0_sample(sample: SampleData) -> Self {
        let pitch = (sample.pitch_flags & 0xFFFF) as u16 as i16 as i32;
        let rate_divisor = (pitch.wrapping_mul(44_100) >> 12) as u32;
        Self {
            rate_divisor,
            schedule_mode: u16::from(sample.loop_halfword == 0),
        }
    }
}

/// Inputs of the command-4 duration calculation at `0x0004E22C..0x0004E2A0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Command4TimingInput {
    /// Sample descriptor word `+0x00`.
    pub sample_count: u32,
    /// Record word `+0x24`; zero selects the minimum without division.
    pub rate_divisor: u32,
    /// Record halfword `+0x40`; zero suppresses command creation.
    pub schedule_mode: u16,
    /// Driver word `+0x58`, used as the minimum and as the zero-divisor fallback.
    pub minimum_delay: u32,
}

/// Computes a command-4 delay, returning `None` when record mode suppresses the command.
///
/// The original numerator is a wrapping 32-bit `sample_count * 1000`, followed by unsigned
/// division and an unsigned minimum comparison. These units are the same millisecond-scaled units
/// as the context clock; no host-duration conversion is performed.
pub fn command4_delay(input: Command4TimingInput) -> Option<u32> {
    if input.schedule_mode == 0 {
        return None;
    }
    if input.rate_divisor == 0 {
        return Some(input.minimum_delay);
    }
    let numerator = input.sample_count.wrapping_mul(1000);
    Some((numerator / input.rate_divisor).max(input.minimum_delay))
}

/// The record state read and changed by command 4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordState {
    /// Record word `+0x1C`.
    pub flags: u32,
    /// Record byte `+0x3A`.
    pub state: u8,
    /// Whether both `record+0x10` and its target's `+0x10` word are nonzero.
    pub stream_linked: bool,
    /// Command-4 creation fields.
    pub timing: RecordTiming,
    /// Native sample handle from record `+0x44`, if present.
    pub sample: Option<SampleId>,
}

/// One command-4 handler result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command4Transition {
    /// A linked stream reinserted the same command with driver `+0x58` as its delay.
    Requeued {
        /// The command's record.
        record: RecordId,
        /// The requeue delay.
        delay: u32,
    },
    /// An unlinked, unsuppressed record completed through `fn_0004DF84`'s record transition.
    Completed {
        /// The command's record.
        record: RecordId,
        /// Flags/state before and after completion.
        transition: CompletionTransition,
    },
    /// Record flag `0x10` suppressed both requeue and completion.
    Suppressed {
        /// The command's record.
        record: RecordId,
    },
}

/// The result of the supported portion of `fn_0004F22C`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DispatchTransition {
    /// The first nonzero delay returned to `fn_0004FE68`.
    pub delay: u32,
    /// Commands executed before that return, in original order.
    pub commands: Vec<Command4Transition>,
}

/// One command-4 driver with explicit pending, queue, record and sample inputs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandDriver {
    minimum_delay: u32,
    pending: Command,
    queue: CommandQueue,
    records: Vec<RecordState>,
    samples: Vec<SampleData>,
    last_delay: u32,
}

impl CommandDriver {
    /// Starts a command-4-only driver from explicit initial fields.
    pub fn new(
        minimum_delay: u32,
        pending: Command,
        queue: CommandQueue,
        records: Vec<RecordState>,
        samples: Vec<SampleData>,
        last_delay: u32,
    ) -> Result<Self, SoundClockError> {
        if minimum_delay == 0 {
            return Err(SoundClockError::ZeroMinimumDelay);
        }
        let driver = Self {
            minimum_delay,
            pending,
            queue,
            records,
            samples,
            last_delay,
        };
        driver.validate_command(pending)?;
        for active in driver.queue.active() {
            driver.validate_command(active.command)?;
        }
        for record in &driver.records {
            if let Some(sample) = record.sample
                && sample.index() >= driver.samples.len()
            {
                return Err(SoundClockError::InvalidSample(sample));
            }
        }
        Ok(driver)
    }

    /// Returns the current command corresponding to driver `+0x3C`.
    pub const fn pending(&self) -> Command {
        self.pending
    }

    /// Returns the active relative-delay queue.
    pub const fn queue(&self) -> &CommandQueue {
        &self.queue
    }

    /// Returns driver `+0x58`.
    pub const fn minimum_delay(&self) -> u32 {
        self.minimum_delay
    }

    /// Returns the last pop result stored at driver `+0x60`, including zero during immediate dispatch.
    pub const fn last_delay(&self) -> u32 {
        self.last_delay
    }

    /// Returns a record by checked native handle.
    pub fn record(&self, record: RecordId) -> Result<&RecordState, SoundClockError> {
        self.records
            .get(record.index())
            .ok_or(SoundClockError::InvalidRecord(record))
    }

    /// Replaces external stream/record state after checking its sample handle.
    pub fn set_record(
        &mut self,
        record: RecordId,
        state: RecordState,
    ) -> Result<(), SoundClockError> {
        if let Some(sample) = state.sample
            && sample.index() >= self.samples.len()
        {
            return Err(SoundClockError::InvalidSample(sample));
        }
        let target = self
            .records
            .get_mut(record.index())
            .ok_or(SoundClockError::InvalidRecord(record))?;
        *target = state;
        Ok(())
    }

    /// Creates and inserts command 4 after the reached command-2/start tail.
    ///
    /// The caller must perform the preceding original start/command-2 effects. This method models
    /// only the tail at `0x0004E214..0x0004E2B0`; a missing sample or zero mode emits nothing.
    pub fn schedule_command4(&mut self, record: RecordId) -> Result<Option<u32>, SoundClockError> {
        let record_state = *self.record(record)?;
        let Some(sample_id) = record_state.sample else {
            return Ok(None);
        };
        let sample = *self
            .samples
            .get(sample_id.index())
            .ok_or(SoundClockError::InvalidSample(sample_id))?;
        let delay = command4_delay(Command4TimingInput {
            sample_count: sample.sample_count,
            rate_divisor: record_state.timing.rate_divisor,
            schedule_mode: record_state.timing.schedule_mode,
            minimum_delay: self.minimum_delay,
        });
        if let Some(delay) = delay {
            self.queue.insert(
                Command {
                    opcode: COMMAND4,
                    record,
                },
                delay,
            )?;
        }
        Ok(delay)
    }

    /// Dispatches command 4 until the first nonzero pop result, using the default safety budget.
    ///
    /// Empty removal leaves the just-executed command pending: `fn_0004D394` returns zero and
    /// `0x0004F28C` branches back to its handler. It does not return successfully to the clock.
    pub fn dispatch(&mut self) -> Result<DispatchTransition, SoundClockError> {
        self.dispatch_with_budget(DEFAULT_DISPATCH_BUDGET)
    }

    /// Dispatches with an explicit maximum number of immediate handler invocations.
    ///
    /// Every pop result, including zero, is stored at driver `+0x60` in the branch delay slot
    /// `0x0004F290`. A completion first removes this record's queued commands through
    /// `fn_0004DF84 -> fn_0004D4F8`. A budget error preserves pending, queue and record transitions
    /// already performed; other command opcodes remain typed unsupported errors.
    pub fn dispatch_with_budget(
        &mut self,
        budget: usize,
    ) -> Result<DispatchTransition, SoundClockError> {
        let mut commands = Vec::new();
        loop {
            if commands.len() >= budget {
                return Err(SoundClockError::DispatchLimit {
                    pending: self.pending,
                    budget,
                });
            }
            let current = self.pending;
            self.validate_command(current)?;
            let record_state = *self.record(current.record)?;
            if record_state.stream_linked {
                self.queue.insert(current, self.minimum_delay)?;
                commands
                    .try_reserve(1)
                    .map_err(|_| SoundClockError::Allocation)?;
                commands.push(Command4Transition::Requeued {
                    record: current.record,
                    delay: self.minimum_delay,
                });
            } else {
                let transition = complete_record(CompletionInput {
                    flags: record_state.flags,
                    state: record_state.state,
                    stream_linked: false,
                });
                commands
                    .try_reserve(1)
                    .map_err(|_| SoundClockError::Allocation)?;
                if let Some(transition) = transition {
                    self.queue.remove_record(current.record)?;
                    let record = self
                        .records
                        .get_mut(current.record.index())
                        .ok_or(SoundClockError::InvalidRecord(current.record))?;
                    record.flags = transition.flags;
                    record.state = transition.state;
                    commands.push(Command4Transition::Completed {
                        record: current.record,
                        transition,
                    });
                } else {
                    commands.push(Command4Transition::Suppressed {
                        record: current.record,
                    });
                }
            }

            let delay = if let Some(next) = self.queue.pop() {
                self.pending = next.command;
                next.relative_delay
            } else {
                0
            };
            self.last_delay = delay;
            if delay != 0 {
                return Ok(DispatchTransition { delay, commands });
            }
        }
    }

    fn validate_command(&self, command: Command) -> Result<(), SoundClockError> {
        if command.opcode != COMMAND4 {
            return Err(SoundClockError::UnsupportedCommand(command.opcode));
        }
        self.record(command.record)?;
        Ok(())
    }
}
