//! Bounded native components for the first script's opcodes `0x1FA` and `0x8A`.
//!
//! Dispatch entries `0x00070750` and `0x00070190` select `0x000304B0` and `0x00040B44`.
//! Opcode `0x1FA` stores each decremented operand SP before reading that operand, reads the
//! explicit global word at `0x0007E000`, computes `unsigned((second >> 12) - 1) < 0x147`, and
//! dispatches through `0x0007AEDC`. Only reached selectors `0x63..=0x66` are implemented. Their
//! stores write `first.wrapping_sub(global)` to `0x0007D2A4..0x0007D2B0`. Other in-range selectors
//! are typed unsupported branches; the range-failure callee is not guessed or executed.
//!
//! Opcode `0x8A` stores the decremented SP, reads flags before the operand, stores `flags | 2`,
//! and writes `(popped >> 12) as u16` at `object+0xAC` in the `JR` delay slot. The accepted original
//! capture observes the three stores, entry/return, first-B done and the next VM entry/fetch. Its
//! scheduler observation is reference evidence, not an action performed by this bounded component;
//! continuous native integration remains a coordinator responsibility.
//!
//! [`CallbackExitOwner`] is the single caller-owned object/global boundary. In particular, this
//! component has no mirror of `0x7E000` or the four output words and exposes no generic RAM access.
//! Original final writers `0x180B0`/`0x182C0` produced `0x982`; the integrated caller must still
//! supply its reaching value through the shared owner. `None` is an explicit missing-input failure.
//! Ordered semantic stores and all partial effects are retained. Every typed error is terminal for
//! both opcodes, so a later call cannot retry after an SP store, pop, or output write.

use std::fmt;

/// Dispatch-table entry for opcode `0x1FA`.
pub const OP1FA_TABLE_ENTRY: u32 = 0x0007_0750;
/// Native wrapper for opcode `0x1FA`.
pub const OP1FA_HANDLER_PC: u32 = 0x0003_04B0;
/// Jump-table base used after the unsigned range check.
pub const OP1FA_JUMP_TABLE: u32 = 0x0007_AEDC;
/// Mutable input word whose reaching writer remains an explicit dependency.
pub const OP1FA_GLOBAL_INPUT: u32 = 0x0007_E000;
/// Exclusive unsigned selector bound at `0x000304F0`.
pub const OP1FA_SELECTOR_LIMIT: u32 = 0x147;
/// First source instruction of the unported range-failure path.
pub const OP1FA_RANGE_FAILURE_PC: u32 = 0x0003_07C8;
/// Dispatch-table entry for opcode `0x8A`.
pub const OP8A_TABLE_ENTRY: u32 = 0x0007_0190;
/// Native wrapper for opcode `0x8A`.
pub const OP8A_HANDLER_PC: u32 = 0x0004_0B44;
/// Source `JR ra`; the following halfword store is its delay slot.
pub const OP8A_RETURN_PC: u32 = 0x0004_0B68;
/// Halfword store in the return delay slot.
pub const OP8A_DELAY_STORE_PC: u32 = 0x0004_0B6C;

const OP1FA_FIRST_SP_STORE_PC: u32 = 0x0003_04C8;
const OP1FA_SECOND_SP_STORE_PC: u32 = 0x0003_04D4;
const OP8A_SP_STORE_PC: u32 = 0x0004_0B50;
const OP8A_FLAGS_STORE_PC: u32 = 0x0004_0B64;

/// One of the four reached `0x1FA` jump-table arms.
///
/// Numeric names are deliberate: no artistic meaning is assigned to these global words.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum GlobalStoreSlot {
    /// Selector `0x63`, target `0x30638`, output `0x7D2A4`.
    Selector63,
    /// Selector `0x64`, target `0x30644`, output `0x7D2A8`.
    Selector64,
    /// Selector `0x65`, target `0x30650`, output `0x7D2AC`.
    Selector65,
    /// Selector `0x66`, target `0x3065C`, output `0x7D2B0`.
    Selector66,
    /// Any other arm whose actual US.GAM target is exactly `SW a1, imm(gp)` followed by
    /// `J 0x307D8`, decoded by the World owner from the original jump table (task 038).
    Table {
        /// Zero-based jump-table selector.
        selector: u32,
        /// Actual storing instruction selected by the table.
        target_pc: u32,
        /// `gp + imm` output word.
        address: u32,
    },
}

impl GlobalStoreSlot {
    /// Zero-based slot index for a caller-owned four-word output array.
    /// A decoded table arm has no index in the four-word component array.
    pub const fn index(self) -> usize {
        match self {
            Self::Selector63 => 0,
            Self::Selector64 => 1,
            Self::Selector65 => 2,
            Self::Selector66 => 3,
            Self::Table { .. } => usize::MAX,
        }
    }

    /// Unsigned jump-table selector.
    pub const fn selector(self) -> u32 {
        match self {
            Self::Table { selector, .. } => selector,
            _ => 0x63 + self.index() as u32,
        }
    }

    /// Guest jump-table entry read by the original dispatcher.
    pub const fn table_entry(self) -> u32 {
        OP1FA_JUMP_TABLE + self.selector() * 4
    }

    /// Original storing instruction selected by the table.
    pub const fn target_pc(self) -> u32 {
        match self {
            Self::Selector63 => 0x0003_0638,
            Self::Selector64 => 0x0003_0644,
            Self::Selector65 => 0x0003_0650,
            Self::Selector66 => 0x0003_065C,
            Self::Table { target_pc, .. } => target_pc,
        }
    }

    /// Guest output word written by the selected arm.
    pub const fn address(self) -> u32 {
        match self {
            Self::Table { address, .. } => address,
            _ => 0x0007_D2A4 + self.index() as u32 * 4,
        }
    }

    fn from_selector(selector: u32) -> Option<Self> {
        match selector {
            0x63 => Some(Self::Selector63),
            0x64 => Some(Self::Selector64),
            0x65 => Some(Self::Selector65),
            0x66 => Some(Self::Selector66),
            _ => None,
        }
    }
}

/// Typed failures at the bounded operand, global-input, or dispatch boundary.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum CallbackExitError {
    /// A wrapper stored the decremented SP but its raw stack had no corresponding word.
    StackUnderflow {
        /// Opcode being executed.
        op: u32,
        /// One-based pop at which the stack ended.
        pop: u8,
        /// Complete words available immediately before this pop.
        remaining: usize,
    },
    /// No explicit value was supplied for global `0x7E000` after both `0x1FA` pops.
    MissingGlobal7E000,
    /// The unsigned selector failed the original exclusive `0x147` bound.
    SelectorOutOfRange {
        /// Complete second popped word.
        second_popped: u32,
        /// Wrapping `(second_popped >> 12) - 1` used by unsigned `SLTIU`.
        selector: u32,
    },
    /// The selector passed the range check but its arm is outside the four reached components.
    UnsupportedSelector {
        /// Complete in-range selector.
        selector: u32,
        /// Jump-table entry that the source would read.
        table_entry: u32,
    },
    /// The `0x8A` SP store completed, but the caller had no defined flags word at `object+0x9C`.
    MissingFlags9c,
}

impl fmt::Display for CallbackExitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StackUnderflow { op, pop, remaining } => write!(
                f,
                "opcode {op:#x} pop {pop} has {remaining} operand words after its SP store"
            ),
            Self::MissingGlobal7E000 => write!(
                f,
                "opcode 0x1fa has no explicit global word at 0x7e000 after both pops"
            ),
            Self::SelectorOutOfRange {
                second_popped,
                selector,
            } => write!(
                f,
                "opcode 0x1fa second operand {second_popped:#010x} gives out-of-range selector {selector:#010x}"
            ),
            Self::UnsupportedSelector {
                selector,
                table_entry,
            } => write!(
                f,
                "opcode 0x1fa selector {selector:#x} at {table_entry:#010x} is outside reached arms 0x63..=0x66"
            ),
            Self::MissingFlags9c => write!(
                f,
                "opcode 0x8a has no defined object flags at +0x9c after its SP store"
            ),
        }
    }
}

impl std::error::Error for CallbackExitError {}

/// Caller-owned typed access to the current object, raw operand stack and initial globals.
///
/// `store_operand_sp` occurs before `take_popped_operand`, exactly as in the source. The latter
/// removes the word at the already-decremented SP and must not decrement SP a second time. An
/// integrated adapter can therefore operate directly on the ordinary VM owner without a stack or
/// global mirror. Object/global write methods are typed and infallible after adapter construction;
/// unsupported object layouts must be rejected before executing the component.
pub trait CallbackExitOwner {
    /// Compatibility address of the current object, used in store diagnostics.
    fn object_address(&self) -> u32;
    /// Guest operand SP currently stored at `object+4`.
    fn operand_sp(&self) -> u32;
    /// Number of complete raw operand words currently owned by the VM.
    fn operand_len(&self) -> usize;
    /// Writes `object+4` with wrapping `old_sp - 4`.
    fn store_operand_sp(&mut self, value: u32);
    /// Removes the operand at the already-stored decremented SP without another SP write.
    fn take_popped_operand(&mut self) -> Option<u32>;
    /// Explicit current word at `0x7E000`; no writer or zero default is inferred.
    fn global_7e000(&self) -> Option<u32>;
    /// Writes one reached output in the same global owner used by other consumers.
    fn store_1fa_output(&mut self, slot: GlobalStoreSlot, value: u32);
    /// The actual US.GAM arm for `selector`, when it is a plain `SW a1, imm(gp)` / `J 0x307D8`.
    /// The default is no decoded table, preserving the four-slot component boundary.
    fn op_1fa_table_arm(&self, _selector: u32) -> Option<GlobalStoreSlot> {
        None
    }
    /// Defined current flags at `object+0x9C`, or `None` at an explicit input frontier.
    fn flags_9c(&self) -> Option<u32>;
    /// Writes the complete flags word at `object+0x9C`.
    fn store_flags_9c(&mut self, value: u32);
    /// Writes only the halfword at `object+0xAC`, preserving its neighboring halfword.
    fn store_halfword_ac(&mut self, value: u16);
    /// Observes a semantic store immediately after the corresponding owner mutation.
    fn observe_store(&mut self, _store: CallbackStore) {}
}

/// One semantic guest store in original execution order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CallbackStore {
    /// Original storing instruction.
    pub pc: u32,
    /// Guest compatibility address; native access remains typed through the owner.
    pub address: u32,
    /// Width in bytes: four for SP/flags/global outputs, two for `object+0xAC`.
    pub width: u8,
    /// Stored value, zero-extended for the halfword.
    pub value: u32,
}

/// Successful source-derived execution of one reached `0x1FA` arm.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op1faReport {
    /// Top operand popped first.
    pub first_popped: u32,
    /// Next operand popped second and used for dispatch.
    pub second_popped: u32,
    /// Explicit global input read after both pops.
    pub global_7e000: u32,
    /// Wrapping subtraction result written to the output slot.
    pub value: u32,
    /// Unsigned jump-table selector.
    pub selector: u32,
    /// Selected reached arm.
    pub slot: GlobalStoreSlot,
    /// Final guest operand SP after both stores.
    pub operand_sp: u32,
}

/// Successful source-derived execution of `0x8A` through its return delay slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Op8aReport {
    /// Operand popped after the flags read.
    pub popped: u32,
    /// Final guest operand SP.
    pub operand_sp: u32,
    /// Complete flags word before the OR.
    pub flags_before: u32,
    /// Complete flags word written at `0x40B64`.
    pub flags_after: u32,
    /// Low halfword of logical `popped >> 12`, written in the return delay slot.
    pub halfword_ac: u16,
    /// Source `JR ra`; original return observations are reference evidence outside this report.
    pub return_pc: u32,
    /// Source delay-slot store PC; this report does not perform scheduler or next-object actions.
    pub delay_store_pc: u32,
}

/// Successful component events in execution order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum CallbackExitEvent {
    /// One reached global-store arm.
    Op1fa(Op1faReport),
    /// One source-derived callback-exit wrapper.
    Op8a(Op8aReport),
}

/// Diagnostics and terminal state; all mutable object/global state remains with the caller.
#[derive(Clone, Debug, Default, hp2_checkpoint::Snapshot)]
pub struct InitialCallbackExit {
    events: Vec<CallbackExitEvent>,
    stores: Vec<CallbackStore>,
    terminal: Option<CallbackExitError>,
}

impl InitialCallbackExit {
    /// Creates an empty component without implicit global or object inputs.
    pub const fn new() -> Self {
        Self {
            events: Vec::new(),
            stores: Vec::new(),
            terminal: None,
        }
    }

    /// Successful calls in execution order.
    pub fn events(&self) -> &[CallbackExitEvent] {
        &self.events
    }

    /// Ordered semantic stores, including writes retained by a partial failure.
    pub fn stores(&self) -> &[CallbackStore] {
        &self.stores
    }

    /// Drains diagnostics without resetting owner state, events, or the terminal error.
    pub fn take_stores(&mut self) -> Vec<CallbackStore> {
        std::mem::take(&mut self.stores)
    }

    /// Drains event diagnostics without resetting owner state, stores, or the terminal error.
    pub fn take_events(&mut self) -> Vec<CallbackExitEvent> {
        std::mem::take(&mut self.events)
    }

    /// First typed failure returned identically by every later opcode attempt.
    pub const fn terminal(&self) -> Option<&CallbackExitError> {
        self.terminal.as_ref()
    }

    fn check_terminal(&self) -> Result<(), CallbackExitError> {
        match &self.terminal {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    fn finish<T>(&mut self, result: Result<T, CallbackExitError>) -> Result<T, CallbackExitError> {
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    fn store<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) {
        let store = CallbackStore {
            pc,
            address,
            width,
            value,
        };
        self.stores.push(store);
        owner.observe_store(store);
    }

    fn store_sp<O: CallbackExitOwner + ?Sized>(&mut self, owner: &mut O, pc: u32, value: u32) {
        owner.store_operand_sp(value);
        self.store(owner, pc, owner.object_address().wrapping_add(4), 4, value);
    }

    fn pop<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
        op: u32,
        pop: u8,
        pc: u32,
    ) -> Result<u32, CallbackExitError> {
        let next_sp = owner.operand_sp().wrapping_sub(4);
        self.store_sp(owner, pc, next_sp);
        let remaining = owner.operand_len();
        owner
            .take_popped_operand()
            .ok_or(CallbackExitError::StackUnderflow { op, pop, remaining })
    }

    /// Executes `0x304B0` only for the four source-backed reached selectors.
    pub fn op_1fa<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
    ) -> Result<Op1faReport, CallbackExitError> {
        self.check_terminal()?;
        let result = self.op_1fa_inner(owner);
        self.finish(result)
    }

    fn op_1fa_inner<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
    ) -> Result<Op1faReport, CallbackExitError> {
        let first_popped = self.pop(owner, 0x1FA, 1, OP1FA_FIRST_SP_STORE_PC)?;
        let second_popped = self.pop(owner, 0x1FA, 2, OP1FA_SECOND_SP_STORE_PC)?;
        let global_7e000 = owner
            .global_7e000()
            .ok_or(CallbackExitError::MissingGlobal7E000)?;
        let value = first_popped.wrapping_sub(global_7e000);
        let selector = (second_popped >> 12).wrapping_sub(1);
        if selector >= OP1FA_SELECTOR_LIMIT {
            return Err(CallbackExitError::SelectorOutOfRange {
                second_popped,
                selector,
            });
        }
        let slot = GlobalStoreSlot::from_selector(selector)
            .or_else(|| owner.op_1fa_table_arm(selector))
            .ok_or(CallbackExitError::UnsupportedSelector {
                selector,
                table_entry: OP1FA_JUMP_TABLE.wrapping_add(selector.wrapping_shl(2)),
            })?;
        owner.store_1fa_output(slot, value);
        self.store(owner, slot.target_pc(), slot.address(), 4, value);
        let report = Op1faReport {
            first_popped,
            second_popped,
            global_7e000,
            value,
            selector,
            slot,
            operand_sp: owner.operand_sp(),
        };
        self.events.push(CallbackExitEvent::Op1fa(report));
        Ok(report)
    }

    /// Executes `0x40B44` through the halfword store in its return delay slot.
    ///
    /// Success models only the wrapper. It does not itself yield, advance a scheduler, relink an
    /// object, or select the next object; those original observations belong to the reference
    /// capture and continuous integration remains pending.
    pub fn op_8a<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
    ) -> Result<Op8aReport, CallbackExitError> {
        self.check_terminal()?;
        let result = self.op_8a_inner(owner);
        self.finish(result)
    }

    fn op_8a_inner<O: CallbackExitOwner + ?Sized>(
        &mut self,
        owner: &mut O,
    ) -> Result<Op8aReport, CallbackExitError> {
        let operand_sp = owner.operand_sp().wrapping_sub(4);
        self.store_sp(owner, OP8A_SP_STORE_PC, operand_sp);
        let flags_before = owner.flags_9c().ok_or(CallbackExitError::MissingFlags9c)?;
        let remaining = owner.operand_len();
        let popped = owner
            .take_popped_operand()
            .ok_or(CallbackExitError::StackUnderflow {
                op: 0x8A,
                pop: 1,
                remaining,
            })?;
        let flags_after = flags_before | 2;
        owner.store_flags_9c(flags_after);
        self.store(
            owner,
            OP8A_FLAGS_STORE_PC,
            owner.object_address().wrapping_add(0x9C),
            4,
            flags_after,
        );
        let halfword_ac = (popped >> 12) as u16;
        owner.store_halfword_ac(halfword_ac);
        self.store(
            owner,
            OP8A_DELAY_STORE_PC,
            owner.object_address().wrapping_add(0xAC),
            2,
            u32::from(halfword_ac),
        );
        let report = Op8aReport {
            popped,
            operand_sp,
            flags_before,
            flags_after,
            halfword_ac,
            return_pc: OP8A_RETURN_PC,
            delay_store_pc: OP8A_DELAY_STORE_PC,
        };
        self.events.push(CallbackExitEvent::Op8a(report));
        Ok(report)
    }
}
