//! Source-derived owner of the LPSX pointer table consumed by opcode `0x206`.
//!
//! The component covers the reached allocation, rollback, header, record-copy and publication
//! sequence of `fn_00017644`/`fn_000192B0`. Resource bytes and the allocator's initial triple are
//! explicit component inputs, not a recovered native boot. A successful load moves one authoritative
//! [`ResourceTable`] into this owner; per-record diagnostics contain no second payload mirror.

use std::fmt;

use crate::effect_nodes::Store;
use crate::initial_resource_call::{ResourceEntry, ResourceRecord, ResourceTable};
use crate::sound_init::{SoundAllocatorEvent, SoundInitAllocator};

/// Guest global containing the current pointer-table base.
pub const RESOURCE_TABLE_GLOBAL: u32 = 0x0007_DFEC;
/// Guest global containing the language-table count.
pub const LANGUAGE_COUNT_GLOBAL: u32 = 0x0007_DFD8;
/// Guest global containing the record count.
pub const RECORD_COUNT_GLOBAL: u32 = 0x0007_DFC8;

const RESET_PC: u32 = 0x0001_789C;
const FIRST_ALLOC_PC: u32 = 0x0001_7DFC;
const SECOND_ALLOC_PC: u32 = 0x0001_7E08;
const ROLLBACK_PC: u32 = 0x0001_7E14;
const LANGUAGE_COUNT_PC: u32 = 0x0001_7E34;
const TEMPORARY_TABLE_PC: u32 = 0x0001_7E40;
const RECORD_COUNT_PC: u32 = 0x0001_7E44;
const OFFSET_READ_PC: u32 = 0x0001_9344;
const RECORD_SOURCE_PC: u32 = 0x0001_9354;
const RECORD_SIZE_PC: u32 = 0x0001_9254;
const RECORD_SCAN_PC: u32 = 0x0001_9268;
const RECORD_ALLOC_PC: u32 = 0x0001_9360;
const RECORD_WRITE_PC: u32 = 0x0001_9294;
const RECORD_ZERO_PC: u32 = 0x0001_92AC;
const TABLE_CELL_PC: u32 = 0x0001_9378;

/// Host epoch of one explicit loader reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, hp2_checkpoint::Snapshot)]
pub struct ResourceEpoch(u64);

impl ResourceEpoch {
    /// Returns the host epoch value. It is not a guest pointer or an original-clock timestamp.
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Failures of the source-derived owner.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ResourceOwnerError {
    /// No complete table has been published in the current epoch.
    MissingResourceTable,
    /// A handle names an epoch invalidated by a later explicit reset.
    StaleResource {
        /// Epoch requested by the caller.
        requested: ResourceEpoch,
        /// Current owner epoch.
        current: ResourceEpoch,
    },
    /// Invalid input, unsupported guest mapping, or a completed partial-failure prefix.
    Invalid {
        /// Original instruction associated with the failure boundary.
        pc: u32,
        /// Exact reason; completed allocations/stores remain available as diagnostics.
        reason: String,
    },
}

impl fmt::Display for ResourceOwnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingResourceTable => write!(f, "no complete LPSX table in the current epoch"),
            Self::StaleResource { requested, current } => write!(
                f,
                "resource epoch {} is stale; current epoch is {}",
                requested.get(),
                current.get()
            ),
            Self::Invalid { pc, reason } => write!(f, "resource loader at {pc:#010x}: {reason}"),
        }
    }
}

impl std::error::Error for ResourceOwnerError {}

/// Actual allocator and owned-store observations in producer order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum ResourceOwnerEvent {
    /// Event from the existing bounded allocator at guest descriptor `0x7DD14`.
    Allocator(SoundAllocatorEvent),
    /// Completed global, table-cell, or record-halfword store.
    Store(Store),
}

/// Source allocation retained for overlap and failure diagnostics, not as a second byte store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceSourceAllocation {
    /// Guest address returned by the second `17E08` allocation.
    pub pointer: u32,
    /// Unaligned source byte count read at `17E20`.
    pub bytes: u32,
}

/// Diagnostics and the sole pending payload of one selected record allocation.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ResourceRecordProgress {
    /// Zero-based record index in the source's record-major offset table.
    pub record: u32,
    /// Effective source offset relative to the record-data base, with bit zero cleared.
    pub source_offset: u32,
    /// Guest address returned by this record's `19360` allocation.
    pub allocation_pointer: u32,
    /// Bytes copied by completed `19294`/`192AC` stores.
    pub bytes_written: u32,
    /// Whether the `19378` table-cell store has completed.
    pub published_cell: bool,
    /// Tag written by the first store; `None` before that store and after moving a completed entry.
    pub tag: Option<u16>,
    /// Post-tag halfwords already written, including a completed terminator.
    pub halfwords: Vec<u16>,
}

/// Move-only owner of the current LPSX epoch and its single authoritative table.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct InitialResourceOwner {
    epoch: ResourceEpoch,
    global: u32,
    language_count: Option<u32>,
    record_count: Option<u32>,
    table: Option<ResourceTable>,
    pending_entries: Vec<ResourceEntry>,
    records: Vec<ResourceRecordProgress>,
    published_cells: usize,
    source: Option<ResourceSourceAllocation>,
    terminal: Option<ResourceOwnerError>,
}

impl Default for InitialResourceOwner {
    fn default() -> Self {
        Self::new()
    }
}

impl InitialResourceOwner {
    /// Creates epoch zero without a reset, resource table, counts, or allocator history.
    pub const fn new() -> Self {
        Self {
            epoch: ResourceEpoch(0),
            global: 0,
            language_count: None,
            record_count: None,
            table: None,
            pending_entries: Vec::new(),
            records: Vec::new(),
            published_cells: 0,
            source: None,
            terminal: None,
        }
    }

    /// Returns the current reset epoch.
    pub const fn epoch(&self) -> ResourceEpoch {
        self.epoch
    }

    /// Returns the current value of guest global `0x7DFEC`, including a partial loader prefix.
    pub const fn current_global_pointer(&self) -> u32 {
        self.global
    }

    /// Returns the owned language count after reset or the `17E34` store.
    pub const fn language_count(&self) -> Option<u32> {
        self.language_count
    }

    /// Returns the owned record count after reset or the `17E44` store.
    pub const fn record_count(&self) -> Option<u32> {
        self.record_count
    }

    /// Returns source-allocation metadata after the second allocation and rollback prefix.
    pub const fn source_allocation(&self) -> Option<ResourceSourceAllocation> {
        self.source
    }

    /// Returns record metadata and only the not-yet-published payload of an incomplete record.
    pub fn record_progress(&self) -> &[ResourceRecordProgress] {
        &self.records
    }

    /// Returns completed entries before they are moved into the final table.
    pub fn completed_entries(&self) -> &[ResourceEntry] {
        &self.pending_entries
    }

    /// Returns the number of completed `19378` cell stores.
    pub const fn published_cells(&self) -> usize {
        self.published_cells
    }

    /// Returns the first terminal failure, if the loader needs an explicit reset.
    pub const fn terminal(&self) -> Option<&ResourceOwnerError> {
        self.terminal.as_ref()
    }

    /// Returns the complete table of the current epoch, or the retained terminal failure.
    pub fn table(&self) -> Result<&ResourceTable, ResourceOwnerError> {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        self.table
            .as_ref()
            .ok_or(ResourceOwnerError::MissingResourceTable)
    }

    /// Returns the complete table only when `epoch` is current.
    pub fn table_for(&self, epoch: ResourceEpoch) -> Result<&ResourceTable, ResourceOwnerError> {
        if epoch != self.epoch {
            return Err(ResourceOwnerError::StaleResource {
                requested: epoch,
                current: self.epoch,
            });
        }
        self.table()
    }

    /// Executes the three owned reset stores in source order, without freeing the allocator.
    pub fn reset_observed(
        &mut self,
        mut observer: impl FnMut(ResourceOwnerEvent),
    ) -> Result<ResourceEpoch, ResourceOwnerError> {
        self.reset_observed_state(|event, _| observer(event))
    }

    /// Executes reset with a read-only owner view after each corresponding store.
    pub fn reset_observed_state(
        &mut self,
        mut observer: impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) -> Result<ResourceEpoch, ResourceOwnerError> {
        let next = self
            .epoch
            .0
            .checked_add(1)
            .ok_or_else(|| ResourceOwnerError::Invalid {
                pc: RESET_PC,
                reason: "host resource epoch exhausted".into(),
            })?;
        self.epoch = ResourceEpoch(next);
        self.global = 0;
        self.table = None;
        self.pending_entries.clear();
        self.records.clear();
        self.published_cells = 0;
        self.source = None;
        self.terminal = None;
        self.emit_reset(
            Store {
                pc: RESET_PC,
                address: RESOURCE_TABLE_GLOBAL,
                width: 4,
                value: 0,
            },
            &mut observer,
        );
        self.language_count = Some(0);
        self.emit_reset(
            Store {
                pc: 0x0001_78A0,
                address: LANGUAGE_COUNT_GLOBAL,
                width: 4,
                value: 0,
            },
            &mut observer,
        );
        self.record_count = Some(0);
        self.emit_reset(
            Store {
                pc: 0x0001_78A4,
                address: RECORD_COUNT_GLOBAL,
                width: 4,
                value: 0,
            },
            &mut observer,
        );
        Ok(self.epoch)
    }

    fn invalid<T>(&mut self, pc: u32, reason: impl Into<String>) -> Result<T, ResourceOwnerError> {
        let error = ResourceOwnerError::Invalid {
            pc,
            reason: reason.into(),
        };
        self.terminal = Some(error.clone());
        Err(error)
    }

    fn finish<T>(
        &mut self,
        result: Result<T, ResourceOwnerError>,
    ) -> Result<T, ResourceOwnerError> {
        if let Err(error) = &result {
            self.terminal = Some(error.clone());
        }
        result
    }

    fn emit_reset(
        &mut self,
        store: Store,
        observer: &mut impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) {
        observer(ResourceOwnerEvent::Store(store), self);
    }

    fn emit(
        &mut self,
        event: ResourceOwnerEvent,
        observer: &mut impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) {
        observer(event, self);
    }

    fn store(
        &mut self,
        observer: &mut impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) {
        self.emit(
            ResourceOwnerEvent::Store(Store {
                pc,
                address,
                width,
                value,
            }),
            observer,
        );
    }

    /// Loads with the original event-only observer signature.
    ///
    /// Oversized offset-table layouts stop at `192F0` before reserve; oversized pointer-table
    /// allocations stop at `19304` after reserve. Both are explicit host representation policies,
    /// not claims about an original CPU exception.
    pub fn load_lpsx_observed(
        &mut self,
        bytes: &[u8],
        language: u32,
        allocator: &mut SoundInitAllocator,
        mut observer: impl FnMut(ResourceOwnerEvent),
    ) -> Result<(), ResourceOwnerError> {
        self.load_lpsx_observed_state(bytes, language, allocator, |event, _| {
            observer(event);
        })
    }

    /// Loads with a read-only owner view after each actual owned mutation.
    pub fn load_lpsx_observed_state(
        &mut self,
        bytes: &[u8],
        language: u32,
        allocator: &mut SoundInitAllocator,
        mut observer: impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) -> Result<(), ResourceOwnerError> {
        let len = match u32::try_from(bytes.len()) {
            Ok(len) => len,
            Err(_) => {
                return self.invalid(
                    FIRST_ALLOC_PC,
                    "LPSX byte count does not fit the guest word",
                );
            }
        };
        self.prepare_lpsx_observed_state(len, allocator, &mut observer)?;
        self.finish_lpsx_observed_state(bytes, language, allocator, observer)
    }

    pub(crate) fn prepare_lpsx_observed_state(
        &mut self,
        len: u32,
        allocator: &mut SoundInitAllocator,
        mut observer: impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) -> Result<ResourceSourceAllocation, ResourceOwnerError> {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        if self.epoch.0 == 0 {
            return self.invalid(FIRST_ALLOC_PC, "reset is required before LPSX loading");
        }
        if self.table.is_some() {
            return self.invalid(FIRST_ALLOC_PC, "reload requires an explicit reset");
        }
        if self.source.is_some() {
            return self.invalid(FIRST_ALLOC_PC, "LPSX source already prepared");
        }
        let checkpoint = allocator.checkpoint();
        let _first = allocator.allocate_aligned_observed(len, FIRST_ALLOC_PC, &mut |event| {
            self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
        });
        let second = allocator.allocate_aligned_observed(len, SECOND_ALLOC_PC, &mut |event| {
            self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
        });
        allocator.rollback_observed(checkpoint, ROLLBACK_PC, &mut |event| {
            self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
        });
        let source = ResourceSourceAllocation {
            pointer: second,
            bytes: len,
        };
        self.source = Some(source);
        Ok(source)
    }

    pub(crate) fn finish_lpsx_observed_state(
        &mut self,
        bytes: &[u8],
        language: u32,
        allocator: &mut SoundInitAllocator,
        mut observer: impl FnMut(ResourceOwnerEvent, &InitialResourceOwner),
    ) -> Result<(), ResourceOwnerError> {
        if let Some(error) = &self.terminal {
            return Err(error.clone());
        }
        if self.table.is_some() {
            return self.invalid(0x17E28, "LPSX body already completed");
        }
        let Some(source) = self.source else {
            return self.invalid(0x17E28, "LPSX body without the actual allocation prefix");
        };
        let second = source.pointer;
        let len = source.bytes;
        if bytes.len() != len as usize {
            return self.invalid(
                0x17E28,
                "physical LPSX read length differs from its allocation",
            );
        }
        if second & 3 != 0 {
            return self.invalid(0x0001_7E28, "source header is not word-aligned");
        }
        let source_physical = match physical_span(second, len, 0x0001_7E28) {
            Ok(span) => span,
            Err(error) => return self.finish(Err(error)),
        };
        let word_zero = match read_u32(bytes, 0, 0x0001_7E28) {
            Ok(value) => value,
            Err(error) => return self.finish(Err(error)),
        };
        let languages = word_zero.wrapping_add(1);
        self.language_count = Some(languages);
        self.store(
            &mut observer,
            LANGUAGE_COUNT_PC,
            LANGUAGE_COUNT_GLOBAL,
            4,
            languages,
        );
        let records = match read_u32(bytes, 4, 0x0001_7E38) {
            Ok(value) => value,
            Err(error) => return self.finish(Err(error)),
        };
        self.global = second.wrapping_add(12);
        self.store(
            &mut observer,
            TEMPORARY_TABLE_PC,
            RESOURCE_TABLE_GLOBAL,
            4,
            self.global,
        );
        self.record_count = Some(records);
        self.store(
            &mut observer,
            RECORD_COUNT_PC,
            RECORD_COUNT_GLOBAL,
            4,
            records,
        );
        let table_bytes = match (languages as usize)
            .checked_mul(records as usize)
            .and_then(|count| count.checked_mul(4))
        {
            Some(value) => value,
            None => return self.invalid(0x0001_92F0, "offset-table size overflows the host"),
        };
        if table_bytes > u32::MAX as usize {
            return self.invalid(0x0001_92F0, "offset-table size exceeds the guest word");
        }
        let data_base = match 12usize.checked_add(table_bytes) {
            Some(value) => value,
            None => return self.invalid(0x0001_92F8, "record-data base overflows the host"),
        };
        let table_allocation_bytes = records.wrapping_shl(2);
        let _reservation = allocator.allocate_aligned_observed(12, 0x0001_92F4, &mut |event| {
            self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
        });
        if records > u32::MAX / 4 {
            return self.invalid(
                0x0001_9304,
                "host policy: pointer-table byte count wraps the guest word",
            );
        }
        let table_base = allocator.allocate_aligned_observed(
            table_allocation_bytes,
            0x0001_9304,
            &mut |event| {
                self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
            },
        );
        self.global = table_base;
        self.store(
            &mut observer,
            0x0001_9314,
            RESOURCE_TABLE_GLOBAL,
            4,
            table_base,
        );
        if records == 0 {
            self.table = Some(ResourceTable::from_loader(
                table_base,
                std::mem::take(&mut self.pending_entries),
            ));
            return Ok(());
        }
        if languages == 0 {
            return self.invalid(
                0x0001_9328,
                "wrapped zero language count leaves an uninitialized table",
            );
        }
        if language >= languages {
            return self.invalid(0x0001_9334, "selected language is outside the source table");
        }
        if table_base & 3 != 0 {
            return self.invalid(TABLE_CELL_PC, "allocated pointer table is not word-aligned");
        }
        let table_physical = match physical_span(table_base, table_allocation_bytes, OFFSET_READ_PC)
        {
            Ok(span) => span,
            Err(error) => return self.finish(Err(error)),
        };
        if spans_overlap(table_physical, source_physical) {
            return self.invalid(
                OFFSET_READ_PC,
                "pointer-table allocation overlaps the source span",
            );
        }
        if data_base > bytes.len() {
            return self.invalid(OFFSET_READ_PC, "truncated record-major offset table");
        }

        for record in 0..records {
            let table_entry = match (record as usize)
                .checked_mul(languages as usize)
                .and_then(|value| value.checked_add(language as usize))
                .and_then(|value| value.checked_mul(4))
                .and_then(|value| value.checked_add(12))
            {
                Some(value) => value,
                None => return self.invalid(OFFSET_READ_PC, "offset entry overflows the host"),
            };
            let raw_offset = match read_u32(bytes, table_entry, OFFSET_READ_PC) {
                Ok(value) => value,
                Err(error) => return self.finish(Err(error)),
            };
            let source_offset = (raw_offset >> 1) << 1;
            let record_start = match data_base.checked_add(source_offset as usize) {
                Some(value) => value,
                None => return self.invalid(RECORD_SOURCE_PC, "record source offset overflows"),
            };
            let (_source_tag, units) = match scan_record(bytes, record_start) {
                Ok(value) => value,
                Err(error) => return self.finish(Err(error)),
            };
            let record_bytes = match u32::try_from(units.len().saturating_mul(2)) {
                Ok(value) => value,
                Err(_) => {
                    return self.invalid(RECORD_SIZE_PC, "record byte count exceeds guest word");
                }
            };
            let allocation =
                allocator.allocate_aligned_observed(record_bytes, RECORD_ALLOC_PC, &mut |event| {
                    self.emit(ResourceOwnerEvent::Allocator(event), &mut observer);
                });
            self.records.push(ResourceRecordProgress {
                record,
                source_offset,
                allocation_pointer: allocation,
                bytes_written: 0,
                published_cell: false,
                tag: None,
                halfwords: Vec::new(),
            });
            if allocation & 1 != 0 {
                return self.invalid(
                    RECORD_WRITE_PC,
                    "record destination is not halfword-aligned",
                );
            }
            let aligned_bytes = record_bytes.wrapping_add(3) & !3;
            let record_physical = match physical_span(allocation, aligned_bytes, RECORD_WRITE_PC) {
                Ok(span) => span,
                Err(error) => return self.finish(Err(error)),
            };
            if spans_overlap(record_physical, source_physical) {
                return self.invalid(RECORD_WRITE_PC, "record allocation overlaps unread source");
            }
            let progress_index = self.records.len() - 1;
            for (index, unit) in units.iter().enumerate() {
                let offset = match index.checked_mul(2) {
                    Some(value) => value,
                    None => {
                        return self.invalid(RECORD_WRITE_PC, "record destination offset overflow");
                    }
                };
                let address = allocation.wrapping_add(offset as u32);
                if let Some(progress) = self.records.get_mut(progress_index) {
                    if progress.tag.is_none() {
                        progress.tag = Some(*unit);
                    } else {
                        progress.halfwords.push(*unit);
                    }
                    progress.bytes_written = (offset + 2) as u32;
                }
                self.store(
                    &mut observer,
                    if *unit == 0 {
                        RECORD_ZERO_PC
                    } else {
                        RECORD_WRITE_PC
                    },
                    address,
                    2,
                    u32::from(*unit),
                );
            }
            let cell_address = table_base.wrapping_add(record.wrapping_shl(2));
            if u64::from(table_base) + u64::from(record) * 4 > u64::from(u32::MAX) {
                return self.invalid(TABLE_CELL_PC, "table-cell address wraps the guest word");
            }
            let (tag, halfwords) = match self.records.get_mut(progress_index) {
                Some(progress) => (progress.tag.take(), std::mem::take(&mut progress.halfwords)),
                None => return self.invalid(TABLE_CELL_PC, "missing pending record"),
            };
            let Some(tag) = tag else {
                return self.invalid(TABLE_CELL_PC, "record has no owned tag");
            };
            self.pending_entries.push(ResourceEntry {
                record_pointer: allocation,
                record: ResourceRecord { tag, halfwords },
            });
            self.published_cells += 1;
            if let Some(progress) = self.records.get_mut(progress_index) {
                progress.published_cell = true;
            }
            self.store(&mut observer, TABLE_CELL_PC, cell_address, 4, allocation);
        }
        self.table = Some(ResourceTable::from_loader(
            table_base,
            std::mem::take(&mut self.pending_entries),
        ));
        Ok(())
    }
}

fn invalid(pc: u32, reason: impl Into<String>) -> ResourceOwnerError {
    ResourceOwnerError::Invalid {
        pc,
        reason: reason.into(),
    }
}

fn read_u32(bytes: &[u8], offset: usize, pc: u32) -> Result<u32, ResourceOwnerError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| invalid(pc, "word offset overflow"))?;
    let raw = bytes
        .get(offset..end)
        .and_then(|span| span.try_into().ok())
        .ok_or_else(|| invalid(pc, format!("missing little-endian word at byte {offset}")))?;
    Ok(u32::from_le_bytes(raw))
}

fn read_u16(bytes: &[u8], offset: usize, pc: u32) -> Result<u16, ResourceOwnerError> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| invalid(pc, "halfword offset overflow"))?;
    let raw = bytes
        .get(offset..end)
        .and_then(|span| span.try_into().ok())
        .ok_or_else(|| {
            invalid(
                pc,
                format!("missing little-endian halfword at byte {offset}"),
            )
        })?;
    Ok(u16::from_le_bytes(raw))
}

fn scan_record(bytes: &[u8], start: usize) -> Result<(u16, Vec<u16>), ResourceOwnerError> {
    let mut units = Vec::new();
    let mut cursor = start;
    loop {
        let pc = if units.is_empty() {
            RECORD_SIZE_PC
        } else {
            RECORD_SCAN_PC
        };
        let unit = read_u16(bytes, cursor, pc)?;
        units.push(unit);
        cursor = cursor
            .checked_add(2)
            .ok_or_else(|| invalid(RECORD_SCAN_PC, "record scan overflow"))?;
        if unit == 0 {
            let tag = units
                .first()
                .copied()
                .ok_or_else(|| invalid(RECORD_SIZE_PC, "empty record"))?;
            return Ok((tag, units));
        }
    }
}

#[derive(Clone, Copy)]
struct PhysicalSpan {
    start: u64,
    end: u64,
}

fn physical_span(address: u32, bytes: u32, pc: u32) -> Result<PhysicalSpan, ResourceOwnerError> {
    let (base, limit) = match address {
        0x0000_0000..=0x7FFF_FFFF => (0, 0x8000_0000),
        0x8000_0000..=0x9FFF_FFFF => (0x8000_0000, 0x2000_0000),
        0xA000_0000..=0xBFFF_FFFF => (0xA000_0000, 0x2000_0000),
        _ => {
            return Err(invalid(
                pc,
                format!("unsupported guest address band {address:#010x}"),
            ));
        }
    };
    let start = u64::from(address - base);
    let end = start + u64::from(bytes);
    if end > limit {
        return Err(invalid(
            pc,
            "physical source/destination span crosses its guest band",
        ));
    }
    Ok(PhysicalSpan { start, end })
}

fn spans_overlap(first: PhysicalSpan, second: PhysicalSpan) -> bool {
    first.start < second.end && second.start < first.end
}
