//! Bounded native resource-record opcodes `0x206`/`0x209`/`0x1B2` and text helper `0x45A84`.
//!
//! Dispatch entry `0x00070780` selects wrapper `0x0003E464`. After the VM has advanced to the
//! inline word, the wrapper reads a full unsigned 32-bit index, advances the script cursor, and
//! selects a pointer with wrapping `(index << 2) + table_base` arithmetic. A record tag other
//! than `0x23` pushes `0xFFFF_FFFF`. Tag `0x23` calls `0x00058478`, which scans signed 16-bit
//! units, classifies their low bytes through the executable table at `0x00075525`, and accumulates
//! a wrapping base-16 result. No allocator, World, original-game callback, or backend is called
//! by this slice.
//!
//! Dispatch entry `0x0007078C` selects wrapper `0x00046034`. Its caller-owned VM bridge pops the
//! operand, computes the wrapping zero-based index `(signed_top >> 12) - 1`, and calls
//! [`InitialResourceCall::decode_record_observed`]. That method performs only selection and record
//! decoding; it does not pop an operand or change script/operand cursors. After the actual pop,
//! the bridge must retain the wrapper's stores: operand cursor at `0x46050`, numeric result/cursor
//! at `0x46098`/`0x460A4`, and non-numeric result/cursor at `0x460A8`/`0x460AC`.
//!
//! The global pointer at `0x0007DFEC`, its writer/lifetime, and all resource bytes are explicit
//! inputs. [`ResourceVmState`] is the caller's temporary cursor/stack boundary, not another VM or
//! persistent mirror. [`InitialResourceCall::execute_observed`] reports every attempted store at
//! its original site and completes diagnostics/state only after the observer accepts it. Semantic
//! stores retain their original order, including partial failures. CPU prologue saves and the
//! parser's guest stack address are deliberately not native state; parser counter stores retain
//! their original PCs through [`ResourceStoreTarget::ParserCount`]. A typed error is terminal, so
//! a caller cannot retry after the script cursor or parser counter has advanced. The separate
//! loader validates the complete 91-record source table; the legacy public constructor remains
//! bounded to the 64 reached component calls.

use std::fmt;

/// Dispatch-table entry for opcode `0x206`.
pub const OP206_TABLE_ENTRY: u32 = 0x0007_0780;
/// Native wrapper for opcode `0x206`.
pub const OP206_HANDLER_PC: u32 = 0x0003_E464;
/// Parser called only for record tag `0x23`.
pub const OP206_PARSER_PC: u32 = 0x0005_8478;
/// Global containing the resource pointer-table base.
pub const OP206_TABLE_GLOBAL: u32 = 0x0007_DFEC;
/// Executable character-class table used by the parser.
pub const OP206_CLASS_TABLE: u32 = 0x0007_5525;
/// Dispatch-table entry for opcode `0x209`.
pub const OP209_TABLE_ENTRY: u32 = 0x0007_078C;
/// Native wrapper for opcode `0x209`.
pub const OP209_HANDLER_PC: u32 = 0x0004_6034;
/// Wrapper store of the operand cursor after its pop.
pub const OP209_POP_OPERAND_CURSOR_PC: u32 = 0x0004_6050;
/// Wrapper store of a parsed result to the popped operand slot.
pub const OP209_PARSED_RESULT_STORE_PC: u32 = 0x0004_6098;
/// Wrapper store of the operand cursor after a parsed result push.
pub const OP209_PARSED_OPERAND_CURSOR_PC: u32 = 0x0004_60A4;
/// Wrapper store of `0xFFFF_FFFF` for a non-numeric tag.
pub const OP209_OTHER_RESULT_STORE_PC: u32 = 0x0004_60A8;
/// Wrapper store of the operand cursor after a non-numeric result push.
pub const OP209_OTHER_OPERAND_CURSOR_PC: u32 = 0x0004_60AC;
/// Maximum entries accepted by this bounded component, covering all 64 reached indices.
pub const MAX_RESOURCE_ENTRIES: usize = 64;
/// Maximum signed units scanned by one bounded parser call.
pub const MAX_SCAN_HALFWORDS: usize = 256;
/// Maximum operand words in the explicit caller stack.
pub const MAX_OPERAND_WORDS: usize = 1024;

const SCRIPT_CURSOR_STORE_PC: u32 = 0x0003_E488;
const PARSER_INITIAL_COUNT_PC: u32 = 0x0005_8480;
const PARSER_COUNT_STORE_PC: u32 = 0x0005_8498;
const PARSED_RESULT_STORE_PC: u32 = 0x0003_E4C0;
const PARSED_OPERAND_CURSOR_PC: u32 = 0x0003_E4CC;
const OTHER_RESULT_STORE_PC: u32 = 0x0003_E4D8;
const OTHER_OPERAND_CURSOR_PC: u32 = 0x0003_E4E0;

/// Typed failures at the resource, bounded-input, or caller-stack boundary.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ResourceCallError {
    /// The writer/lifetime of global `0x7DFEC` has not supplied a table.
    MissingResourceTable,
    /// The script resource does not contain the inline word selected by the cursor.
    MissingInlineWord,
    /// Wrapping table addressing did not select an entry owned by the bounded table.
    ResourceIndexOutOfRange {
        /// Complete inline word, before its wrapping left shift.
        inline: u32,
        /// Guest compatibility address after wrapping `base + (inline << 2)`.
        entry_address: u32,
    },
    /// A selected null pointer cannot be dereferenced as a record tag.
    NullRecordPointer {
        /// Complete inline word.
        inline: u32,
    },
    /// Text selection needs the tag following a parsed number, but the record has no such unit.
    MissingSelectedTag {
        /// Complete table index.
        inline: u32,
        /// Wrapping address at which `0x45AD4` attempts the tag read.
        selected_pointer: u32,
    },
    /// A selected text pointer does not describe a checked span of its current resource record.
    InvalidTextSelection {
        /// Claimed pointer-table entry.
        entry_address: u32,
        /// Claimed original record pointer.
        record_pointer: u32,
        /// Claimed final text pointer.
        selected_pointer: u32,
    },
    /// A resource record exceeds the explicit host scan bound.
    RecordTooLong {
        /// Number of supplied signed units.
        halfwords: usize,
        /// Configured component bound.
        maximum: usize,
    },
    /// The record ended before the parser observed a terminating character class.
    RecordExhausted {
        /// Complete inline word.
        inline: u32,
        /// Units already read and counted before the missing read.
        halfwords_read: usize,
    },
    /// The explicit host scan bound was reached without a terminator.
    ScanLimit {
        /// Complete inline word.
        inline: u32,
        /// Number of non-terminating units already read and counted.
        limit: usize,
    },
    /// The explicit caller stack cannot accept the result word.
    OperandStackExhausted {
        /// Configured component bound.
        maximum: usize,
    },
    /// A resource table exceeds the bounded reached-call inventory.
    TooManyEntries {
        /// Supplied entry count.
        entries: usize,
        /// Configured component bound.
        maximum: usize,
    },
    /// The executable character-class table is not exactly 256 bytes.
    CharacterTableSize {
        /// Supplied byte count.
        bytes: usize,
    },
    /// A character index could not be represented by the host.
    CharacterTableIndex {
        /// Low byte of the signed unit.
        index: u8,
    },
    /// The caller rejected an at-write observation before completing that store.
    OwnerWrite {
        /// Original storing instruction whose effect was rejected.
        pc: u32,
        /// Guest address or separate parser-counter identity; no synthetic address is assigned.
        target: ResourceStoreTarget,
        /// Caller-provided failure detail.
        reason: String,
    },
}

impl fmt::Display for ResourceCallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingResourceTable => write!(f, "resource table global 0x7dfec has no input"),
            Self::MissingInlineWord => write!(f, "missing inline resource index"),
            Self::ResourceIndexOutOfRange {
                inline,
                entry_address,
            } => write!(
                f,
                "inline index {inline:#010x} selects unowned entry address {entry_address:#010x}"
            ),
            Self::NullRecordPointer { inline } => {
                write!(
                    f,
                    "inline index {inline:#010x} selects a null record pointer"
                )
            }
            Self::MissingSelectedTag {
                inline,
                selected_pointer,
            } => write!(
                f,
                "inline index {inline:#010x} has no selected text tag at {selected_pointer:#010x}"
            ),
            Self::InvalidTextSelection {
                entry_address,
                record_pointer,
                selected_pointer,
            } => write!(
                f,
                "text selection {entry_address:#010x}/{record_pointer:#010x}/{selected_pointer:#010x} is outside its current resource record"
            ),
            Self::RecordTooLong { halfwords, maximum } => write!(
                f,
                "resource record has {halfwords} units, above the bound {maximum}"
            ),
            Self::RecordExhausted {
                inline,
                halfwords_read,
            } => write!(
                f,
                "inline index {inline:#010x} record ended after {halfwords_read} units"
            ),
            Self::ScanLimit { inline, limit } => write!(
                f,
                "inline index {inline:#010x} parser reached the {limit}-unit bound"
            ),
            Self::OperandStackExhausted { maximum } => {
                write!(f, "operand stack reached its {maximum}-word bound")
            }
            Self::TooManyEntries { entries, maximum } => write!(
                f,
                "resource table has {entries} entries, above the bound {maximum}"
            ),
            Self::CharacterTableSize { bytes } => {
                write!(f, "character table has {bytes} bytes instead of 256")
            }
            Self::CharacterTableIndex { index } => {
                write!(f, "character index {index:#04x} has no table byte")
            }
            Self::OwnerWrite { pc, target, reason } => {
                write!(
                    f,
                    "owner rejected store at {pc:#010x} to {target:?}: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for ResourceCallError {}

/// Executable-owned 256-byte character classification table.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CharacterClasses([u8; 256]);

impl CharacterClasses {
    /// Copies exactly the table read by `LBU` in the original parser.
    pub fn new(bytes: &[u8]) -> Result<Self, ResourceCallError> {
        if bytes.len() != 256 {
            return Err(ResourceCallError::CharacterTableSize { bytes: bytes.len() });
        }
        let mut table = [0u8; 256];
        for (destination, source) in table.iter_mut().zip(bytes.iter()) {
            *destination = *source;
        }
        Ok(Self(table))
    }

    fn class(&self, index: u8) -> Result<u8, ResourceCallError> {
        self.0
            .get(usize::from(index))
            .copied()
            .ok_or(ResourceCallError::CharacterTableIndex { index })
    }
}

/// Resource record bytes needed by the reached tag check and bounded parser.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceRecord {
    /// Complete unsigned tag read by `LHU`.
    pub tag: u16,
    /// Signed units following the tag; used only when `tag == 0x23`.
    pub halfwords: Vec<u16>,
}

impl ResourceRecord {
    /// Creates a bounded record without interpreting non-`0x23` payloads.
    pub fn new(tag: u16, halfwords: Vec<u16>) -> Result<Self, ResourceCallError> {
        if halfwords.len() > MAX_SCAN_HALFWORDS {
            return Err(ResourceCallError::RecordTooLong {
                halfwords: halfwords.len(),
                maximum: MAX_SCAN_HALFWORDS,
            });
        }
        Ok(Self { tag, halfwords })
    }
}

/// One pointer-table entry and its explicitly supplied record.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceEntry {
    /// Guest pointer loaded from the table, retained as a compatibility diagnostic.
    pub record_pointer: u32,
    /// Resource-derived tag and parser bytes.
    pub record: ResourceRecord,
}

/// Bounded pointer table selected by the explicit global-table input.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceTable {
    base: u32,
    entries: Vec<ResourceEntry>,
}

impl ResourceTable {
    /// Creates a table covering at most the 64 reached inline indices.
    pub fn new(base: u32, entries: Vec<ResourceEntry>) -> Result<Self, ResourceCallError> {
        if entries.len() > MAX_RESOURCE_ENTRIES {
            return Err(ResourceCallError::TooManyEntries {
                entries: entries.len(),
                maximum: MAX_RESOURCE_ENTRIES,
            });
        }
        Ok(Self { base, entries })
    }

    /// Builds the full source table after the loader separately validates its complete 91-record
    /// resource. The legacy bounded component constructor retains its independent 64-entry limit.
    /// This crate-private boundary is consumed by loader integration, not by the bounded component.
    pub(crate) fn from_loader(base: u32, entries: Vec<ResourceEntry>) -> Self {
        Self { base, entries }
    }

    /// Guest base loaded from global `0x7DFEC` by the caller.
    pub const fn base(&self) -> u32 {
        self.base
    }

    /// Entries in original table order.
    pub fn entries(&self) -> &[ResourceEntry] {
        &self.entries
    }

    /// Copies an immutable text view from the actual record selected by `45A84`.
    ///
    /// The leading tag is part of the resource bytes when no header was skipped. This operation
    /// validates addresses, alignment and the record bound, but deliberately does not scan for a
    /// terminator: the text consumer must observe a missing unit at its own source read.
    pub fn selected_units(
        &self,
        selection: &TextSelectionReport,
    ) -> Result<Vec<u16>, ResourceCallError> {
        let invalid = || ResourceCallError::InvalidTextSelection {
            entry_address: selection.entry_address,
            record_pointer: selection.record_pointer,
            selected_pointer: selection.selected_pointer,
        };
        let displacement = selection.entry_address.wrapping_sub(self.base);
        if !displacement.is_multiple_of(4) || !selection.selected_offset.is_multiple_of(2) {
            return Err(invalid());
        }
        let index = usize::try_from(displacement / 4).map_err(|_| invalid())?;
        let entry = self.entries.get(index).ok_or_else(invalid)?;
        if entry.record_pointer == 0
            || entry.record_pointer != selection.record_pointer
            || entry.record_pointer.wrapping_add(selection.selected_offset)
                != selection.selected_pointer
        {
            return Err(invalid());
        }
        let skip = usize::try_from(selection.selected_offset / 2).map_err(|_| invalid())?;
        let mut units = Vec::new();
        if skip == 0 {
            units.push(entry.record.tag);
            units.extend_from_slice(&entry.record.halfwords);
        } else {
            units.extend_from_slice(
                entry
                    .record
                    .halfwords
                    .get(skip.wrapping_sub(1)..)
                    .ok_or_else(invalid)?,
            );
        }
        Ok(units)
    }

    fn select(&self, inline: u32) -> Result<(u32, &ResourceEntry), ResourceCallError> {
        let entry_address = self.base.wrapping_add(inline.wrapping_shl(2));
        let displacement = entry_address.wrapping_sub(self.base);
        let word_index = displacement / 4;
        let host_index = usize::try_from(word_index).map_err(|_| {
            ResourceCallError::ResourceIndexOutOfRange {
                inline,
                entry_address,
            }
        })?;
        let entry =
            self.entries
                .get(host_index)
                .ok_or(ResourceCallError::ResourceIndexOutOfRange {
                    inline,
                    entry_address,
                })?;
        Ok((entry_address, entry))
    }
}

/// Mutable object cursors and complete operand stack supplied by the VM bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceVmState {
    /// Object address used only for compatibility store identities.
    pub object: u32,
    /// Script pointer at entry: the inline word, after the ordinary VM dispatch advance.
    pub script_pc: u32,
    /// Guest operand pointer corresponding to one word beyond `operands`.
    pub operand_sp: u32,
    /// Complete operand words, deepest first.
    pub operands: Vec<u32>,
}

impl ResourceVmState {
    /// Creates the explicit mutable handoff without reading object or guest memory.
    pub fn new(
        object: u32,
        script_pc: u32,
        operand_sp: u32,
        operands: Vec<u32>,
    ) -> Result<Self, ResourceCallError> {
        if operands.len() > MAX_OPERAND_WORDS {
            return Err(ResourceCallError::OperandStackExhausted {
                maximum: MAX_OPERAND_WORDS,
            });
        }
        Ok(Self {
            object,
            script_pc,
            operand_sp,
            operands,
        })
    }
}

/// Address identity of one semantic store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ResourceStoreTarget {
    /// Object, operand-stack, or resource-visible guest address.
    Guest(u32),
    /// Parser counter in the original wrapper's CPU stack; no guest CPU stack is native state.
    ParserCount,
}

/// One original semantic write, journaled when it occurs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceStore {
    /// Original storing instruction.
    pub pc: u32,
    /// Guest address or explicit parser-counter identity.
    pub target: ResourceStoreTarget,
    /// Width in bytes; all stores in this slice are complete words.
    pub width: u8,
    /// Complete stored word.
    pub value: u32,
}

/// Selected wrapper branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ResourceCallOutcome {
    /// A tag other than `0x23` skipped the parser and pushed `-1`.
    NonNumericTag {
        /// Complete tag read by `LHU`.
        tag: u16,
    },
    /// Tag `0x23` completed the bounded parser.
    Parsed {
        /// Number of signed units read, including the terminator.
        halfwords: usize,
    },
}

/// Successful completion of one wrapper call or standalone record decode.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceCallReport {
    /// Complete inline word for `0x206`, or the wrapper-computed zero-based index for `0x209`.
    pub inline: u32,
    /// Wrapping guest table-entry address.
    pub entry_address: u32,
    /// Guest record pointer loaded from the selected entry.
    pub record_pointer: u32,
    /// Selected tag/parser branch.
    pub outcome: ResourceCallOutcome,
    /// Complete result word; the calling wrapper owns any operand-stack effects.
    pub result: u32,
}

/// Pointer selection completed by native helper `0x45A84`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextSelectionReport {
    /// Wrapping guest table-entry address selected by the complete index.
    pub entry_address: u32,
    /// Original record pointer loaded from the selected table entry.
    pub record_pointer: u32,
    /// Final returned pointer, including the conditional eight-byte skip for tag `0x24`.
    pub selected_pointer: u32,
    /// Offset of the actual tag read relative to the original record.
    pub tag_offset: u32,
    /// Final returned-pointer offset relative to the original record.
    pub selected_offset: u32,
    /// Tag read at `record_pointer + tag_offset`, before the conditional skip.
    pub tag: u16,
    /// Final parser counter at `0x45AC4`; absent when the original tag was not `0x23`.
    pub count: Option<u32>,
}

/// Resource selection and fixed-point speaker number returned by `0x45948`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpeakerNumberReport {
    /// Same optional prefix scan as the text selector, before reading the speaker units.
    pub selection: TextSelectionReport,
    /// Wrapping decimal expression shifted left by twelve, or zero without a dollar tag.
    pub result: u32,
}

/// Store/report history and terminal state for the bounded opcode component.
#[derive(Clone, Debug, Default, hp2_checkpoint::Snapshot)]
pub struct InitialResourceCall {
    stores: Vec<ResourceStore>,
    reports: Vec<ResourceCallReport>,
    terminal: Option<ResourceCallError>,
}

impl InitialResourceCall {
    /// Creates an empty component with no implicit resource or VM history.
    pub const fn new() -> Self {
        Self {
            stores: Vec::new(),
            reports: Vec::new(),
            terminal: None,
        }
    }

    /// Ordered semantic stores, including writes retained by a partial failure.
    pub fn stores(&self) -> &[ResourceStore] {
        &self.stores
    }

    /// Successful calls in execution order.
    pub fn reports(&self) -> &[ResourceCallReport] {
        &self.reports
    }

    /// Drains store diagnostics without resetting reports or terminal state.
    pub fn take_stores(&mut self) -> Vec<ResourceStore> {
        std::mem::take(&mut self.stores)
    }

    /// First typed failure, returned identically by every later execution attempt.
    pub const fn terminal(&self) -> Option<&ResourceCallError> {
        self.terminal.as_ref()
    }

    /// Executes the shared `58478` parser on an actual text suffix.
    ///
    /// `inline` identifies the owning resource for failure diagnostics. The result is the numeric
    /// word and the actual final counter (initial one plus every read, including the terminator).
    /// Text helpers use that counter in their own source cursor arithmetic. Parser stores and
    /// terminal failure belong to this same owner used by `206`, `209` and `45A84`.
    pub fn parse_number_observed<F>(
        &mut self,
        inline: u32,
        units: &[u16],
        classes: &CharacterClasses,
        mut observed: F,
    ) -> Result<(u32, u32), ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        let result = self
            .parse_units(inline, units, classes, &mut observed)
            .map(|(value, scanned)| (value, (scanned as u32).wrapping_add(1)));
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    fn store<F>(
        &mut self,
        pc: u32,
        target: ResourceStoreTarget,
        value: u32,
        observed: &mut F,
    ) -> Result<(), ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        let store = ResourceStore {
            pc,
            target,
            width: 4,
            value,
        };
        observed(store)?;
        self.stores.push(store);
        Ok(())
    }

    /// Executes the reached wrapper and, for tag `0x23`, its bounded parser callee.
    pub fn execute(
        &mut self,
        state: &mut ResourceVmState,
        table: Option<&ResourceTable>,
        inline: Option<u32>,
        classes: &CharacterClasses,
    ) -> Result<ResourceCallReport, ResourceCallError> {
        self.execute_observed(state, table, inline, classes, |_| Ok(()))
    }

    /// Executes with an at-write observer. A rejected store is absent from diagnostics and does
    /// not advance the temporary caller state; all earlier completed effects remain terminal input.
    pub fn execute_observed<F>(
        &mut self,
        state: &mut ResourceVmState,
        table: Option<&ResourceTable>,
        inline: Option<u32>,
        classes: &CharacterClasses,
        mut observed: F,
    ) -> Result<ResourceCallReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        let result = self.execute_inner(state, table, inline, classes, &mut observed);
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    /// Decodes the record selected by an already computed zero-based wrapping `0x209` index.
    ///
    /// The calling wrapper retains the actual pop, all operand/result stores, and both cursors.
    /// This method emits only the shared parser-counter stores. A rejected or otherwise failed
    /// decode retains its completed store prefix, appends no report, and makes this owner terminal.
    pub fn decode_record_observed<F>(
        &mut self,
        table: Option<&ResourceTable>,
        index: u32,
        classes: &CharacterClasses,
        mut observed: F,
    ) -> Result<ResourceCallReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        let result = match table {
            Some(table) => self.decode_inner(table, index, classes, &mut observed),
            None => Err(ResourceCallError::MissingResourceTable),
        };
        match result {
            Ok(report) => {
                self.reports.push(report.clone());
                Ok(report)
            }
            Err(error) => {
                self.terminal = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Executes the record selection of native text helper `0x45A84`.
    ///
    /// Tag `0x23` reuses the bounded `0x58478` parser and retains exactly its counter stores. The
    /// following tag is read from the same record at `record + count * 2`; tag `0x24` then advances
    /// the returned pointer by eight bytes without dereferencing that final pointer. Any failure
    /// retains completed parser stores and makes this owner terminal.
    pub fn select_text_observed<F>(
        &mut self,
        table: Option<&ResourceTable>,
        index: u32,
        classes: &CharacterClasses,
        mut observed: F,
    ) -> Result<TextSelectionReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        let result = match table {
            Some(table) => self.select_text_inner(table, index, classes, &mut observed),
            None => Err(ResourceCallError::MissingResourceTable),
        };
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    /// Executes the resource reads of `0x1B2` (`45948..45A3C`). The caller owns the SRL12
    /// index and the pop/result/push stores. Signed units after `$` use the source arithmetic
    /// without digit validation; missing units retain the completed prefix counter stores.
    pub fn speaker_number_observed<F>(
        &mut self,
        table: Option<&ResourceTable>,
        index: u32,
        classes: &CharacterClasses,
        mut observed: F,
    ) -> Result<SpeakerNumberReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        let result: Result<SpeakerNumberReport, ResourceCallError> = (|| {
            let table = table.ok_or(ResourceCallError::MissingResourceTable)?;
            let selection = self.select_text_inner(table, index, classes, &mut observed)?;
            let mut result = 0u32;
            if selection.tag == 0x24 {
                let (_, entry) = table.select(index)?;
                let start = (selection.tag_offset / 2) as usize;
                for (digit, weight) in [100u32, 10, 1].into_iter().enumerate() {
                    let unit = entry.record.halfwords.get(start + digit).copied().ok_or(
                        ResourceCallError::RecordExhausted {
                            inline: index,
                            halfwords_read: start + digit,
                        },
                    )?;
                    result = result.wrapping_add(
                        (i32::from(unit as i16) as u32)
                            .wrapping_sub(0x30)
                            .wrapping_mul(weight),
                    );
                }
                result = result.wrapping_shl(12);
            }
            Ok(SpeakerNumberReport { selection, result })
        })();
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    fn select_text_inner<F>(
        &mut self,
        table: &ResourceTable,
        index: u32,
        classes: &CharacterClasses,
        observed: &mut F,
    ) -> Result<TextSelectionReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        let (entry_address, entry) = table.select(index)?;
        if entry.record_pointer == 0 {
            return Err(ResourceCallError::NullRecordPointer { inline: index });
        }
        let mut count = None;
        let mut tag_offset = 0u32;
        let tag = if entry.record.tag == 0x23 {
            let (_, scanned) = self.parse(index, &entry.record, classes, observed)?;
            let parser_count = u32::try_from(scanned + 1).unwrap_or(u32::MAX);
            count = Some(parser_count);
            tag_offset = parser_count.wrapping_shl(1);
            let selected_pointer = entry.record_pointer.wrapping_add(tag_offset);
            usize::try_from(parser_count.wrapping_sub(1))
                .ok()
                .and_then(|tag_index| entry.record.halfwords.get(tag_index))
                .copied()
                .ok_or(ResourceCallError::MissingSelectedTag {
                    inline: index,
                    selected_pointer,
                })?
        } else {
            entry.record.tag
        };
        let selected_offset = if tag == 0x24 {
            tag_offset.wrapping_add(8)
        } else {
            tag_offset
        };
        Ok(TextSelectionReport {
            entry_address,
            record_pointer: entry.record_pointer,
            selected_pointer: entry.record_pointer.wrapping_add(selected_offset),
            tag_offset,
            selected_offset,
            tag,
            count,
        })
    }

    fn execute_inner<F>(
        &mut self,
        state: &mut ResourceVmState,
        table: Option<&ResourceTable>,
        inline: Option<u32>,
        classes: &CharacterClasses,
        observed: &mut F,
    ) -> Result<ResourceCallReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        let table = table.ok_or(ResourceCallError::MissingResourceTable)?;
        let inline = inline.ok_or(ResourceCallError::MissingInlineWord)?;
        let next_script_pc = state.script_pc.wrapping_add(4);
        self.store(
            SCRIPT_CURSOR_STORE_PC,
            ResourceStoreTarget::Guest(state.object),
            next_script_pc,
            observed,
        )?;
        state.script_pc = next_script_pc;
        let report = self.decode_inner(table, inline, classes, observed)?;
        let parsed = matches!(report.outcome, ResourceCallOutcome::Parsed { .. });
        if state.operands.len() >= MAX_OPERAND_WORDS {
            return Err(ResourceCallError::OperandStackExhausted {
                maximum: MAX_OPERAND_WORDS,
            });
        }
        let result_pc = if parsed {
            PARSED_RESULT_STORE_PC
        } else {
            OTHER_RESULT_STORE_PC
        };
        self.store(
            result_pc,
            ResourceStoreTarget::Guest(state.operand_sp),
            report.result,
            observed,
        )?;
        state.operands.push(report.result);
        let next_operand_sp = state.operand_sp.wrapping_add(4);
        self.store(
            if parsed {
                PARSED_OPERAND_CURSOR_PC
            } else {
                OTHER_OPERAND_CURSOR_PC
            },
            ResourceStoreTarget::Guest(state.object.wrapping_add(4)),
            next_operand_sp,
            observed,
        )?;
        state.operand_sp = next_operand_sp;
        self.reports.push(report.clone());
        Ok(report)
    }

    fn decode_inner<F>(
        &mut self,
        table: &ResourceTable,
        index: u32,
        classes: &CharacterClasses,
        observed: &mut F,
    ) -> Result<ResourceCallReport, ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        let (entry_address, entry) = table.select(index)?;
        if entry.record_pointer == 0 {
            return Err(ResourceCallError::NullRecordPointer { inline: index });
        }
        let (result, outcome) = if entry.record.tag == 0x23 {
            let (value, halfwords) = self.parse(index, &entry.record, classes, observed)?;
            (value, ResourceCallOutcome::Parsed { halfwords })
        } else {
            (
                u32::MAX,
                ResourceCallOutcome::NonNumericTag {
                    tag: entry.record.tag,
                },
            )
        };
        Ok(ResourceCallReport {
            inline: index,
            entry_address,
            record_pointer: entry.record_pointer,
            outcome,
            result,
        })
    }

    fn parse<F>(
        &mut self,
        inline: u32,
        record: &ResourceRecord,
        classes: &CharacterClasses,
        observed: &mut F,
    ) -> Result<(u32, usize), ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        self.parse_units(inline, &record.halfwords, classes, observed)
    }

    fn parse_units<F>(
        &mut self,
        inline: u32,
        units: &[u16],
        classes: &CharacterClasses,
        observed: &mut F,
    ) -> Result<(u32, usize), ResourceCallError>
    where
        F: FnMut(ResourceStore) -> Result<(), ResourceCallError>,
    {
        self.store(
            PARSER_INITIAL_COUNT_PC,
            ResourceStoreTarget::ParserCount,
            1,
            observed,
        )?;
        let mut accumulator = 0u32;
        for index in 0..MAX_SCAN_HALFWORDS {
            let Some(half) = units.get(index).copied() else {
                return Err(ResourceCallError::RecordExhausted {
                    inline,
                    halfwords_read: index,
                });
            };
            let count = u32::try_from(index + 2).unwrap_or(u32::MAX);
            self.store(
                PARSER_COUNT_STORE_PC,
                ResourceStoreTarget::ParserCount,
                count,
                observed,
            )?;
            let signed = (half as i16 as i32) as u32;
            let class_index = (signed & 0xFF) as u8;
            if classes.class(class_index)? & 0x44 == 0 {
                return Ok((accumulator, index + 1));
            }
            accumulator = accumulator.wrapping_shl(4);
            let digit = if signed < 0x3A {
                signed.wrapping_sub(0x30)
            } else {
                signed.wrapping_sub(0x37)
            };
            accumulator |= digit;
        }
        Err(ResourceCallError::ScanLimit {
            inline,
            limit: MAX_SCAN_HALFWORDS,
        })
    }
}
