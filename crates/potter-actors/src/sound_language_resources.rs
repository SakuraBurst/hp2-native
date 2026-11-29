//! Mutable language relocation resources from the reached SPSX chunk.
//!
//! One [`LanguageResources`] owns the complete relocation range: its immutable caller count,
//! mutable 12-byte table header, 16-byte rows, 20-byte descriptors and trailing bytes. The two
//! source passes are bounded to `52758..527E4` and the language part of `526A4..526FC`.
//! The auxiliary pass at `52700`, the `528B4` loader and `506CC` belong to their callers.

use std::convert::Infallible;
use std::fmt;
use std::ops::Range;

use crate::sound_init::{SoundInitError, SpsxSoundResources};

/// Actual language table pointer global at `gp+0x1108`.
pub const LANGUAGE_GLOBAL: u32 = 0x0007_DA20;
/// Actual sound context global read by `5275C` at `gp+0x0FFC`.
pub const CONTEXT_GLOBAL: u32 = 0x0007_D914;
/// First instruction after this component's language relocation pass.
pub const AUXILIARY_RELOCATION_PC: u32 = 0x0005_2700;
/// Original `52758` return instruction.
pub const INITIALIZE_RETURN_PC: u32 = 0x0005_27E0;
/// Delay slot of the original `52758` return.
pub const INITIALIZE_RETURN_DELAY_PC: u32 = 0x0005_27E4;

/// Required access to the actual context and outer globals.
///
/// `store_global_word` must complete the real owner mutation before returning `Ok(())`. Observers
/// are called only after that successful mutation, never as a substitute for it.
pub trait GlobalAccess {
    /// Adapter-specific failure; already completed source writes remain in their owners.
    type Error;

    /// Reads the actual context-global word at `5275C`.
    fn context_word(&self, pc: u32) -> Result<u32, Self::Error>;
    /// Reads an actual outer global with its source PC.
    fn global_word(&self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Completes an actual outer-global word store with its source PC.
    fn store_global_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error>;
}

/// One completed four-byte source store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompletedStore {
    /// Original store instruction.
    pub pc: u32,
    /// Absolute guest compatibility address.
    pub address: u32,
    /// Always four for this component's stores.
    pub width: u8,
    /// Stored value.
    pub value: u32,
}

/// Source-ordered completed writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A successful mutation through [`GlobalAccess`].
    Global(CompletedStore),
    /// A successful mutation of the single owned table/row payload.
    Table(CompletedStore),
}

/// Bounded construction or execution failure.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<E = Infallible> {
    /// The checked SPSX parser rejected the original resource.
    Resource(SoundInitError),
    /// The parsed view and supplied original bytes do not describe the same resource.
    SourceMismatch,
    /// A required source span is not present.
    Truncated {
        /// First required byte.
        offset: usize,
        /// Bytes required at that offset.
        needed: usize,
        /// Actual source length.
        len: usize,
    },
    /// Checked host layout arithmetic or a declared span is invalid.
    Layout(&'static str),
    /// Two available rows claim overlapping descriptor bytes.
    OverlappingDescriptors {
        /// First row bit.
        first_bit: u32,
        /// Second row bit.
        second_bit: u32,
    },
    /// Native vector reservation failed.
    Allocation,
    /// Actual global access failed; the completed prefix is retained.
    Global(E),
    /// The caller count forms a payload base outside this owner's established layout.
    ForeignPayloadBase {
        /// Source addition at `52780`.
        pc: u32,
        /// Rejected payload base.
        address: u32,
    },
    /// The language global does not identify this table.
    ForeignGlobal {
        /// First source dereference that requires this owner.
        pc: u32,
        /// Rejected global pointer.
        address: u32,
    },
    /// Descriptor consumers require a completed nonnull `52758` pass.
    NotInitialized {
        /// Rejected source access.
        pc: u32,
    },
    /// An absolute address is not aligned for its source width.
    Misaligned {
        /// Original access.
        pc: u32,
        /// Rejected address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// A table access leaves the real header/row storage or uses a non-word width.
    TableBounds {
        /// Original access.
        pc: u32,
        /// First rejected address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// An absolute access is outside one established descriptor region.
    DescriptorBounds {
        /// Original access.
        pc: u32,
        /// First rejected address.
        address: u32,
        /// Requested width.
        width: u8,
    },
    /// A mapping-byte read is outside the complete retained relocation range.
    MappingBounds {
        /// Original LBU.
        pc: u32,
        /// Rejected absolute byte address.
        address: u32,
    },
}

impl<E: fmt::Debug> fmt::Display for Error<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "language sound resources: {self:?}")
    }
}

impl<E: fmt::Debug> std::error::Error for Error<E> {}

impl<E> From<SoundInitError> for Error<E> {
    fn from(error: SoundInitError) -> Self {
        Self::Resource(error)
    }
}

#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
struct DescriptorRegion {
    bit: u32,
    row_address: u32,
    address: u32,
    source_offset: usize,
    len: usize,
}

/// Result of the bounded `52758` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Initialization {
    /// The source-null context branches directly to the common return without any writes.
    SkippedNullContext,
    /// The table global, state, available row pointers and final payload-end word were written.
    Initialized {
        /// Wrapping `table + 0x0C + (caller_count << 4)`.
        payload_base: u32,
        /// Wrapping sum of available row counts.
        total_descriptors: u32,
        /// Wrapping `payload_base + total_descriptors * 20` stored at `527DC`.
        descriptor_end: u32,
    },
}

/// Source completion information for `52758`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitializationReport {
    /// Actual null or nonnull path.
    pub outcome: Initialization,
    /// Always the original `JR RA` at `527E0`.
    pub final_pc: u32,
    /// Always the original NOP delay slot at `527E4`.
    pub delay_slot_pc: u32,
}

/// Result of only the language rows in `526A4..526FC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LanguageRelocationReport {
    /// `(end_position + 0x7FF) & 0xFFFFF800`, with wrapping addition.
    pub aligned_delta: u32,
    /// Actual value read from `7DA20`.
    pub global_pointer: u32,
    /// Number of completed `526EC` row stores.
    pub relocated_rows: u32,
    /// The separate auxiliary pass starts here; this component does not execute it.
    pub next_pc: u32,
}

/// Pure state-zero row selection facts needed by the caller of `528B4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSelection {
    /// Requested mask one takes the original early skip before table loading.
    SkipRequestedOne,
    /// No requested and available bit selected a row.
    NoMatchingRow,
    /// A matching row has zero count and takes 5293C without reading its later fields.
    Empty {
        /// Selected availability bit.
        bit: u32,
        /// Actual selected row.
        row_address: u32,
    },
    /// One available row selected in original bit order.
    Selected(SelectedRow),
}

/// Actual fields read from one selected 16-byte row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedRow {
    /// Selected bit in `1..=15`.
    pub bit: u32,
    /// Absolute row address.
    pub row_address: u32,
    /// Row word `+4`.
    pub count: u32,
    /// Relocated row word `+0`.
    pub descriptor_pointer: u32,
    /// Relocated row word `+8`.
    pub file_position: u32,
    /// Row word `+0x0C`.
    pub requested_bytes: u32,
}

/// Sole mutable owner of the complete SPSX language relocation range.
///
/// There is deliberately no `Clone` implementation and no independent descriptor copy. Raw input
/// is borrowed only during checked construction; all subsequent source reads and writes use `bytes`.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct LanguageResources {
    bytes: Vec<u8>,
    source_range: Range<usize>,
    table_address: u32,
    relocation_count: u32,
    table_storage_len: usize,
    payload_base: u32,
    regions: Vec<DescriptorRegion>,
    initialized: bool,
}

impl LanguageResources {
    /// Validates corresponding parsed/original resources and copies the whole real range once.
    pub fn from_spsx(
        parsed: &SpsxSoundResources<'_>,
        original_spsx_bytes: &[u8],
        guest_base: u32,
    ) -> Result<Self, Error> {
        let reparsed = SpsxSoundResources::parse(original_spsx_bytes)?;
        if reparsed != *parsed {
            return Err(Error::SourceMismatch);
        }
        let range = parsed.relocation_range.clone();
        let source = original_spsx_bytes
            .get(range.clone())
            .ok_or(Error::Truncated {
                offset: range.start,
                needed: range.end.saturating_sub(range.start),
                len: original_spsx_bytes.len(),
            })?;
        if source.len() < 16 {
            return Err(Error::Layout("language relocation header is truncated"));
        }
        let relocation_count = source_word(source, 0)?;
        if relocation_count == 0 {
            return Err(Error::Layout("zero language relocation count"));
        }
        let declared_size = usize_from_u32(source_word(source, 4)?, "language declared size")?;
        let expected_len = declared_size
            .checked_add(8)
            .ok_or(Error::Layout("language declared range size"))?;
        if source.len() != expected_len {
            return Err(Error::Layout("language range differs from declared size"));
        }
        let row_bytes = usize_from_u32(relocation_count, "language row count")?
            .checked_mul(16)
            .ok_or(Error::Layout("language row bytes"))?;
        let table_storage_len = row_bytes
            .checked_add(12)
            .ok_or(Error::Layout("language table storage"))?;
        let payload_offset = table_storage_len
            .checked_add(4)
            .ok_or(Error::Layout("language payload offset"))?;
        if payload_offset > source.len() {
            return Err(Error::Layout("language rows exceed relocation range"));
        }
        let table_offset = range
            .start
            .checked_add(4)
            .ok_or(Error::Layout("language table source offset"))?;
        let table_address = guest_address(guest_base, table_offset)?;
        let payload_source_offset = range
            .start
            .checked_add(payload_offset)
            .ok_or(Error::Layout("language payload source offset"))?;
        let payload_base = guest_address(guest_base, payload_source_offset)?;
        let last_offset = range
            .end
            .checked_sub(1)
            .ok_or(Error::Layout("empty language relocation range"))?;
        guest_address(guest_base, last_offset)?;

        let mask = source_word(source, 8)?;
        let mut regions: Vec<DescriptorRegion> = Vec::new();
        regions
            .try_reserve_exact(mask.count_ones() as usize)
            .map_err(|_| Error::Allocation)?;
        let mut row_offset = 16usize;
        let mut total_entries = 0usize;
        for bit in 1..16u32 {
            if mask & (1u32 << bit) == 0 {
                continue;
            }
            let row_end = row_offset
                .checked_add(16)
                .ok_or(Error::Layout("language row span"))?;
            if row_end > payload_offset {
                return Err(Error::Layout("availability mask exceeds row storage"));
            }
            let relative = usize_from_u32(
                source_word(source, row_offset)?,
                "language descriptor relative pointer",
            )?;
            let count = usize_from_u32(
                source_word(source, row_offset + 4)?,
                "language descriptor count",
            )?;
            let len = count
                .checked_mul(20)
                .ok_or(Error::Layout("language descriptor bytes"))?;
            let source_offset = payload_offset
                .checked_add(relative)
                .ok_or(Error::Layout("language descriptor offset"))?;
            let end = source_offset
                .checked_add(len)
                .ok_or(Error::Layout("language descriptor end"))?;
            if source_offset < payload_offset || end > source.len() {
                return Err(Error::Layout(
                    "language descriptors exceed relocation range",
                ));
            }
            for previous in &regions {
                let previous_end = previous.source_offset.checked_add(previous.len);
                if len != 0
                    && previous.len != 0
                    && source_offset < previous_end.unwrap_or(usize::MAX)
                    && previous.source_offset < end
                {
                    return Err(Error::OverlappingDescriptors {
                        first_bit: previous.bit,
                        second_bit: bit,
                    });
                }
            }
            total_entries = total_entries
                .checked_add(count)
                .ok_or(Error::Layout("language total descriptor count"))?;
            let total_bytes = total_entries
                .checked_mul(20)
                .ok_or(Error::Layout("language total descriptor bytes"))?;
            if payload_offset.saturating_add(total_bytes) > source.len() {
                return Err(Error::Layout("language total descriptors exceed range"));
            }
            let source_row_offset = range
                .start
                .checked_add(row_offset)
                .ok_or(Error::Layout("language row source address"))?;
            let source_descriptor_offset = range
                .start
                .checked_add(source_offset)
                .ok_or(Error::Layout("language descriptor source address"))?;
            regions.push(DescriptorRegion {
                bit,
                row_address: guest_address(guest_base, source_row_offset)?,
                address: guest_address(guest_base, source_descriptor_offset)?,
                source_offset,
                len,
            });
            row_offset = row_end;
        }

        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(source.len())
            .map_err(|_| Error::Allocation)?;
        bytes.extend_from_slice(source);
        Ok(Self {
            bytes,
            source_range: range,
            table_address,
            relocation_count,
            table_storage_len,
            payload_base,
            regions,
            initialized: false,
        })
    }

    /// Absolute address of the mutable 12-byte table header.
    pub const fn table_address(&self) -> u32 {
        self.table_address
    }

    /// Immutable resource count word preceding the table; `52758` still takes its caller count.
    pub const fn relocation_count(&self) -> u32 {
        self.relocation_count
    }

    /// Number of owned bytes, including header, rows, descriptors and trailing bytes.
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Original SPSX byte range retained by this owner.
    pub fn source_range(&self) -> Range<usize> {
        self.source_range.clone()
    }

    /// Resource-derived payload base used to validate the caller-count equation.
    pub const fn payload_base(&self) -> u32 {
        self.payload_base
    }

    /// Whether a nonnull `52758` pass completed through `527DC`.
    pub const fn initialized(&self) -> bool {
        self.initialized
    }

    /// Complete current payload, including all actual mutations and unchanged trailing bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Reads one aligned word from the actual table header or row storage.
    pub fn table_word(&self, pc: u32, address: u32) -> Result<u32, Error> {
        self.read_table(pc, address)
    }

    /// Reads one absolute mapping byte from the complete retained relocation range.
    ///
    /// Byte accesses have no alignment restriction. The address is checked after the caller's
    /// original wrapping address arithmetic; a wrapped or foreign address is not clamped.
    pub fn mapping_byte(&self, pc: u32, address: u32) -> Result<u8, Error> {
        if !self.initialized {
            return Err(Error::NotInitialized { pc });
        }
        let base = self.table_address.wrapping_sub(4);
        let relative = address
            .checked_sub(base)
            .ok_or(Error::MappingBounds { pc, address })?;
        let offset = usize::try_from(relative).map_err(|_| Error::MappingBounds { pc, address })?;
        self.bytes
            .get(offset)
            .copied()
            .ok_or(Error::MappingBounds { pc, address })
    }

    /// Completes one aligned word store in the actual table header or row storage.
    pub fn store_table_word(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error> {
        self.write_table(pc, address, value)
    }

    fn read_table<E>(&self, pc: u32, address: u32) -> Result<u32, Error<E>> {
        let offset = self.table_offset(pc, address, 4)?;
        self.word_at(offset)
    }

    fn write_table<E>(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Error<E>> {
        let offset = self.table_offset(pc, address, 4)?;
        self.store_at(offset, 4, value)
    }

    /// Borrows one complete ordinary descriptor from the retained, relocated zone payload.
    pub(crate) fn descriptor_bytes_at(&self, address: u32) -> Option<&[u8]> {
        if !self.initialized {
            return None;
        }
        self.regions.iter().find_map(|region| {
            let relative = usize::try_from(address.checked_sub(region.address)?).ok()?;
            if relative % 20 != 0 || relative.checked_add(20)? > region.len {
                return None;
            }
            let start = region.source_offset.checked_add(relative)?;
            self.bytes.get(start..start.checked_add(20)?)
        })
    }

    pub(crate) fn contains_descriptor_address(&self, address: u32) -> bool {
        self.initialized
            && self.regions.iter().any(|region| {
                address
                    .checked_sub(region.address)
                    .is_some_and(|offset| u64::from(offset) < region.len as u64)
            })
    }

    /// Reads an absolute 1/2/4-byte field from one descriptor region established by `52758`.
    pub fn descriptor_bits(&self, pc: u32, address: u32, width: u8) -> Result<u32, Error> {
        if !self.initialized {
            return Err(Error::NotInitialized { pc });
        }
        let offset = self.descriptor_offset(pc, address, width)?;
        self.word_at_width(offset, width)
    }

    /// Stores an absolute 1/2/4-byte field in the single actual descriptor payload.
    pub fn store_descriptor_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Error> {
        if !self.initialized {
            return Err(Error::NotInitialized { pc });
        }
        let offset = self.descriptor_offset(pc, address, width)?;
        self.store_at(offset, width, value)
    }

    /// Executes `52758` against the actual globals and this single mutable owner.
    pub fn initialize_52758<G: GlobalAccess>(
        &mut self,
        caller_count: u32,
        globals: &mut G,
        mut observe: impl FnMut(Event),
    ) -> Result<InitializationReport, Error<G::Error>> {
        let context = globals.context_word(0x5275C).map_err(Error::Global)?;
        if context == 0 {
            return Ok(InitializationReport {
                outcome: Initialization::SkippedNullContext,
                final_pc: INITIALIZE_RETURN_PC,
                delay_slot_pc: INITIALIZE_RETURN_DELAY_PC,
            });
        }
        self.initialized = false;
        let payload_base = self
            .table_address
            .wrapping_add(caller_count.wrapping_shl(4))
            .wrapping_add(12);
        let mask = self.read_table(0x52770, self.table_address.wrapping_add(4))?;
        globals
            .store_global_word(0x52778, LANGUAGE_GLOBAL, self.table_address)
            .map_err(Error::Global)?;
        observe(Event::Global(CompletedStore {
            pc: 0x52778,
            address: LANGUAGE_GLOBAL,
            width: 4,
            value: self.table_address,
        }));
        self.write_table(0x5277C, self.table_address, 0)?;
        observe(Event::Table(CompletedStore {
            pc: 0x5277C,
            address: self.table_address,
            width: 4,
            value: 0,
        }));
        if payload_base != self.payload_base {
            return Err(Error::ForeignPayloadBase {
                pc: 0x52780,
                address: payload_base,
            });
        }

        let mut total = 0u32;
        let mut row_address = self.table_address.wrapping_add(12);
        for bit in 1..16u32 {
            if mask & (1u32 << bit) == 0 {
                continue;
            }
            let count = self.read_table(0x527A4, row_address.wrapping_add(4))?;
            let pointer = self.read_table(0x527A8, row_address)?;
            total = total.wrapping_add(count);
            let relocated = payload_base.wrapping_add(pointer);
            self.write_table(0x527B4, row_address, relocated)?;
            observe(Event::Table(CompletedStore {
                pc: 0x527B4,
                address: row_address,
                width: 4,
                value: relocated,
            }));
            row_address = row_address.wrapping_add(16);
        }
        let descriptor_end = payload_base.wrapping_add(total.wrapping_mul(20));
        let pointer = globals
            .global_word(0x527D4, LANGUAGE_GLOBAL)
            .map_err(Error::Global)?;
        if pointer != self.table_address {
            return Err(Error::ForeignGlobal {
                pc: 0x527D4,
                address: pointer,
            });
        }
        let final_address = self.table_address.wrapping_add(8);
        self.write_table(0x527DC, final_address, descriptor_end)?;
        observe(Event::Table(CompletedStore {
            pc: 0x527DC,
            address: final_address,
            width: 4,
            value: descriptor_end,
        }));
        self.initialized = true;
        Ok(InitializationReport {
            outcome: Initialization::Initialized {
                payload_base,
                total_descriptors: total,
                descriptor_end,
            },
            final_pc: INITIALIZE_RETURN_PC,
            delay_slot_pc: INITIALIZE_RETURN_DELAY_PC,
        })
    }

    /// Executes only the language-row part of `526A4`; `52700` remains for the auxiliary owner.
    pub fn relocate_language_526a4<G: GlobalAccess>(
        &mut self,
        end_position: u32,
        globals: &mut G,
        mut observe: impl FnMut(Event),
    ) -> Result<LanguageRelocationReport, Error<G::Error>> {
        let aligned_delta = end_position.wrapping_add(0x7FF) & 0xFFFF_F800;
        let pointer = globals
            .global_word(0x526AC, LANGUAGE_GLOBAL)
            .map_err(Error::Global)?;
        if pointer == 0 {
            return Ok(LanguageRelocationReport {
                aligned_delta,
                global_pointer: 0,
                relocated_rows: 0,
                next_pc: AUXILIARY_RELOCATION_PC,
            });
        }
        if pointer != self.table_address {
            return Err(Error::ForeignGlobal {
                pc: 0x526BC,
                address: pointer,
            });
        }
        if !self.initialized {
            return Err(Error::NotInitialized { pc: 0x526BC });
        }
        let mask = self.read_table(0x526BC, self.table_address.wrapping_add(4))?;
        let mut row_address = self.table_address.wrapping_add(12);
        let mut relocated_rows = 0u32;
        for bit in 1..16u32 {
            if mask & (1u32 << bit) == 0 {
                continue;
            }
            let field_address = row_address.wrapping_add(8);
            let old = self.read_table(0x526E0, field_address)?;
            let value = old.wrapping_add(aligned_delta);
            self.write_table(0x526EC, field_address, value)?;
            observe(Event::Table(CompletedStore {
                pc: 0x526EC,
                address: field_address,
                width: 4,
                value,
            }));
            relocated_rows = relocated_rows.wrapping_add(1);
            row_address = row_address.wrapping_add(16);
        }
        Ok(LanguageRelocationReport {
            aligned_delta,
            global_pointer: pointer,
            relocated_rows,
            next_pc: AUXILIARY_RELOCATION_PC,
        })
    }

    /// Selects one row with the exact `528F8..529B4` mask and row-advance order.
    pub fn select_row_528b4(&self, requested_mask: u32) -> Result<RowSelection, Error> {
        if !self.initialized {
            return Err(Error::NotInitialized { pc: 0x528F8 });
        }
        let availability = self.read_table(0x528F8, self.table_address.wrapping_add(4))?;
        if requested_mask == 1 {
            return Ok(RowSelection::SkipRequestedOne);
        }
        let mut row_address = self.table_address.wrapping_add(12);
        for bit in 1..16u32 {
            let bit_mask = 1u32 << bit;
            let available = availability & bit_mask != 0;
            if requested_mask & bit_mask != 0 && available {
                let count = self.read_table(0x52934, row_address.wrapping_add(4))?;
                if count == 0 {
                    return Ok(RowSelection::Empty { bit, row_address });
                }
                let descriptor_pointer = self.read_table(0x52948, row_address)?;
                let region = self
                    .regions
                    .iter()
                    .find(|region| region.row_address == row_address)
                    .ok_or(Error::DescriptorBounds {
                        pc: 0x52948,
                        address: row_address,
                        width: 4,
                    })?;
                if descriptor_pointer != region.address {
                    return Err(Error::DescriptorBounds {
                        pc: 0x52948,
                        address: descriptor_pointer,
                        width: 4,
                    });
                }
                return Ok(RowSelection::Selected(SelectedRow {
                    bit,
                    row_address,
                    count,
                    descriptor_pointer,
                    file_position: self.read_table(0x52970, row_address.wrapping_add(8))?,
                    requested_bytes: self.read_table(0x5297C, row_address.wrapping_add(12))?,
                }));
            }
            if available {
                row_address = row_address.wrapping_add(16);
            }
        }
        Ok(RowSelection::NoMatchingRow)
    }

    fn table_offset<E>(&self, pc: u32, address: u32, width: u8) -> Result<usize, Error<E>> {
        aligned(pc, address, width)?;
        let relative = address
            .checked_sub(self.table_address)
            .ok_or(Error::TableBounds { pc, address, width })?;
        let offset =
            usize::try_from(relative).map_err(|_| Error::TableBounds { pc, address, width })?;
        let end = offset
            .checked_add(usize::from(width))
            .ok_or(Error::TableBounds { pc, address, width })?;
        if end > self.table_storage_len || end > self.bytes.len().saturating_sub(4) {
            return Err(Error::TableBounds { pc, address, width });
        }
        // Range offsets start four bytes before the table header in the owned allocation.
        offset
            .checked_add(4)
            .ok_or(Error::TableBounds { pc, address, width })
    }

    fn descriptor_offset(&self, pc: u32, address: u32, width: u8) -> Result<usize, Error> {
        aligned(pc, address, width)?;
        if !matches!(width, 1 | 2 | 4) {
            return Err(Error::DescriptorBounds { pc, address, width });
        }
        for region in &self.regions {
            let Some(relative) = address.checked_sub(region.address) else {
                continue;
            };
            let Ok(relative) = usize::try_from(relative) else {
                continue;
            };
            let Some(end) = relative.checked_add(usize::from(width)) else {
                continue;
            };
            if end <= region.len {
                return region
                    .source_offset
                    .checked_add(relative)
                    .ok_or(Error::DescriptorBounds { pc, address, width });
            }
        }
        Err(Error::DescriptorBounds { pc, address, width })
    }

    fn word_at<E>(&self, offset: usize) -> Result<u32, Error<E>> {
        self.word_at_width(offset, 4)
    }

    fn word_at_width<E>(&self, offset: usize, width: u8) -> Result<u32, Error<E>> {
        let end = offset
            .checked_add(usize::from(width))
            .ok_or(Error::Layout("owned language read end"))?;
        let bytes = self.bytes.get(offset..end).ok_or(Error::Truncated {
            offset,
            needed: usize::from(width),
            len: self.bytes.len(),
        })?;
        let mut value = 0u32;
        for (index, byte) in bytes.iter().enumerate() {
            value |= u32::from(*byte) << (index * 8);
        }
        Ok(value)
    }

    fn store_at<E>(&mut self, offset: usize, width: u8, value: u32) -> Result<(), Error<E>> {
        let end = offset
            .checked_add(usize::from(width))
            .ok_or(Error::Layout("owned language store end"))?;
        let len = self.bytes.len();
        let bytes = self.bytes.get_mut(offset..end).ok_or(Error::Truncated {
            offset,
            needed: usize::from(width),
            len,
        })?;
        for (byte, source) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = source;
        }
        Ok(())
    }
}

fn aligned<E>(pc: u32, address: u32, width: u8) -> Result<(), Error<E>> {
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(Error::Misaligned { pc, address, width });
    }
    Ok(())
}

fn source_word(bytes: &[u8], offset: usize) -> Result<u32, Error> {
    let end = offset
        .checked_add(4)
        .ok_or(Error::Layout("language source word offset"))?;
    let word = bytes.get(offset..end).ok_or(Error::Truncated {
        offset,
        needed: 4,
        len: bytes.len(),
    })?;
    let raw: [u8; 4] = word
        .try_into()
        .map_err(|_| Error::Layout("language source word conversion"))?;
    Ok(u32::from_le_bytes(raw))
}

fn usize_from_u32(value: u32, what: &'static str) -> Result<usize, Error> {
    usize::try_from(value).map_err(|_| Error::Layout(what))
}

fn guest_address(base: u32, offset: usize) -> Result<u32, Error> {
    let offset = u32::try_from(offset).map_err(|_| Error::Layout("language guest offset"))?;
    base.checked_add(offset)
        .ok_or(Error::Layout("language guest address"))
}
