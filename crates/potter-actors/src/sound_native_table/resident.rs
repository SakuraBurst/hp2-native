//! 535A0 allocation, resident-bank preparation/upload and 53618..53638 tail.
//! File-open/read services preceding this component are an explicit checked-resource boundary.
use super::*;
use crate::ActorError;
use crate::sound_native_machine::DmaOwners;
use crate::sound_ordinary_resources::{self, Descriptors};
use ordinary::Hardware;

/// Actual bytes read from the resident sound resource, following its four-byte size prefix.
/// The declared read can exceed the provided known prefix; missing bytes retain unknown validity.
/// Every reached descriptor and DMA byte must nevertheless be known at its actual consumption.
pub struct ResidentInput<'a> {
    /// Original word read at 53594 and passed to allocation at 535A0.
    pub allocation_bytes: u32,
    /// Checked original resource bytes available after the size prefix, without zero padding.
    pub body: &'a [u8],
}
/// Actual resident allocation, retaining unknown tail and erased bytes moved to the bank owner.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct ResidentAllocation {
    base: u32,
    requested: u32,
    bytes: Vec<Option<u8>>,
    transferred: bool,
}
impl ResidentAllocation {
    /// Actual CPU allocation result, including null on a failing prefix.
    pub const fn address(&self) -> u32 {
        self.base
    }
    /// Original requested allocation/read size.
    pub const fn requested(&self) -> u32 {
        self.requested
    }
    /// Remaining raw allocation bytes; moved descriptor/sample bytes have been erased here.
    pub fn bytes(&self) -> &[Option<u8>] {
        &self.bytes
    }
    /// Whether descriptors and immutable sample data moved into the same table's bank zero.
    pub const fn transferred(&self) -> bool {
        self.transferred
    }
    fn word(&self, pc: u32, offset: u32, width: u8) -> Result<u32, OrdinaryError> {
        if self.base == 0 {
            return Err(OrdinaryError::Header(Error::ResourceStorage(
                CommandStorageError::NullAddress {
                    pc,
                    address: self.base,
                },
            )));
        }
        read_resource(
            &self.bytes,
            pc,
            self.base,
            self.base.wrapping_add(offset),
            width,
        )
        .map_err(|e| OrdinaryError::Header(Error::ResourceStorage(e)))
    }
    fn prepare(
        &mut self,
        observe: &mut impl FnMut(OrdinaryEvent),
    ) -> Result<OrdinaryBank, OrdinaryError> {
        let mut total = 0u32;
        for index in 0..3u32 {
            let offset = index.wrapping_mul(20);
            let size = self.word(0x535D8, offset.wrapping_add(16), 4)?;
            let flags = self.word(0x535DC, offset.wrapping_add(8), 2)?;
            total = total.wrapping_add(size & 0xFFFFF);
            let value = (flags & 0xFFFE) | 8;
            let store = write_bytes(
                &mut self.bytes,
                0x535F0,
                self.base,
                self.base.wrapping_add(offset).wrapping_add(8),
                2,
                value,
            )
            .map_err(|e| OrdinaryError::Header(Error::ResourceStorage(e)))?;
            observe(OrdinaryEvent::Resident(store));
        }
        let raw = self.bytes.get(..60).ok_or(OrdinaryError::Input(
            sound_ordinary_resources::Error::Layout,
        ))?;
        let mut records = [0u8; 60];
        for (byte, value) in records.iter_mut().zip(raw) {
            *byte = value.ok_or(OrdinaryError::Input(
                sound_ordinary_resources::Error::Layout,
            ))?;
        }
        let descriptors =
            Descriptors::from_records(self.base, 3, &records).map_err(OrdinaryError::Input)?;
        let rounded = usize::try_from(total.wrapping_add(63) & !63)
            .map_err(|_| OrdinaryError::Input(sound_ordinary_resources::Error::Layout))?;
        let end = 60usize
            .checked_add(rounded)
            .ok_or(OrdinaryError::Input(
                sound_ordinary_resources::Error::Layout,
            ))?
            .min(self.bytes.len());
        let bytes = self.bytes.get(60..end).ok_or(OrdinaryError::Input(
            sound_ordinary_resources::Error::Layout,
        ))?;
        let mut data = Vec::new();
        data.try_reserve_exact(bytes.len())
            .map_err(|_| OrdinaryError::Input(sound_ordinary_resources::Error::Allocation))?;
        data.extend_from_slice(bytes);
        let bank = OrdinaryBank {
            descriptors,
            source: self.base.wrapping_add(60),
            data,
            requested: total,
        };
        self.bytes
            .get_mut(..end)
            .ok_or(OrdinaryError::Input(
                sound_ordinary_resources::Error::Layout,
            ))?
            .fill(None);
        self.transferred = true;
        Ok(bank)
    }
}
impl<C: TableContext> Table<C> {
    /// Actual resident allocation/prefix, including retained bytes after a failed source access.
    pub const fn resident_allocation(&self) -> Option<&ResidentAllocation> {
        self.resident.as_ref()
    }
}
impl LiveTable {
    pub(crate) fn load_resident(
        &mut self,
        hardware: Hardware<'_>,
        input: ResidentInput<'_>,
        budget: usize,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<u32, OrdinaryError> {
        // The split read API must preserve the original component's foreign-owner
        // preflight: no535A0 allocation or copied resource prefix is authorized yet.
        hardware
            .machine
            .check_dma_owners(&DmaOwners {
                sdk: hardware.sdk,
                context: self.context.parts_mut().0,
                voices: hardware.voices,
            })
            .map_err(OrdinaryError::Machine)?;
        self.begin_resident_read(input.allocation_bytes, &mut observe)?;
        let allocation = self.resident.as_mut().ok_or(OrdinaryError::Lifecycle)?;
        if input.body.len() > allocation.bytes.len() {
            self.ordinary_terminal = true;
            return Err(OrdinaryError::Input(
                sound_ordinary_resources::Error::Layout,
            ));
        }
        for (byte, value) in allocation.bytes.iter_mut().zip(input.body) {
            *byte = Some(*value);
        }
        self.finish_resident_read(hardware, budget, observe)
    }
    /// Execute535A0 before its physical archive read; the pending allocation remains table-owned.
    pub fn begin_resident_read(
        &mut self,
        bytes: u32,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<u32, OrdinaryError> {
        if !self.completed
            || self.ordinary_terminal
            || self.resident.is_some()
            || self.ordinary_bank(0).is_some()
        {
            return Err(OrdinaryError::Lifecycle);
        }
        let base = self
            .cpu
            .allocate_aligned_observed(bytes, 0x535A0, &mut |e| {
                observe(OrdinaryEvent::Allocator(e))
            });
        self.resident = Some(ResidentAllocation {
            base,
            requested: bytes,
            bytes: Vec::new(),
            transferred: false,
        });
        let result = (|| {
            self.validate_span(0x535B0, base, bytes, HEADER_COUNT)
                .map_err(OrdinaryError::Header)?;
            let allocation = self.resident.as_mut().ok_or(OrdinaryError::Lifecycle)?;
            let count = usize::try_from(bytes)
                .map_err(|_| OrdinaryError::Input(sound_ordinary_resources::Error::Layout))?;
            allocation
                .bytes
                .try_reserve_exact(count)
                .map_err(|_| OrdinaryError::Input(sound_ordinary_resources::Error::Allocation))?;
            allocation.bytes.resize(count, None);
            Ok(base)
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }
    /// Store a completed10E94 byte into the same pending535A0 allocation.
    pub(crate) fn resident_read_byte(
        &mut self,
        pc: u32,
        address: u32,
        value: u8,
    ) -> Result<bool, ActorError> {
        let allocation = self
            .resident
            .as_mut()
            .filter(|a| !a.transferred)
            .ok_or_else(|| ActorError::Range("resident read without pending allocation".into()))?;
        if let Some(offset) = address.checked_sub(allocation.base)
            && let Some(byte) = allocation.bytes.get_mut(offset as usize)
        {
            *byte = Some(value);
            return Ok(true);
        }
        Err(ActorError::Range(format!(
            "resident read outside allocation at{pc:X}: {address:X}"
        )))
    }
    pub(crate) fn finish_resident_read(
        &mut self,
        hardware: Hardware<'_>,
        budget: usize,
        mut observe: impl FnMut(OrdinaryEvent),
    ) -> Result<u32, OrdinaryError> {
        self.require_complete().map_err(OrdinaryError::Header)?;
        let base = self
            .resident
            .as_ref()
            .filter(|a| !a.transferred)
            .ok_or(OrdinaryError::Lifecycle)?
            .base;
        hardware
            .machine
            .check_dma_owners(&DmaOwners {
                sdk: hardware.sdk,
                context: self.context.parts_mut().0,
                voices: hardware.voices,
            })
            .map_err(OrdinaryError::Machine)?;
        let result = (|| {
            let bank = self
                .resident
                .as_mut()
                .ok_or(OrdinaryError::Lifecycle)?
                .prepare(&mut observe)?;
            // Missing/foreign pointers retain the uploaded resource prefix instead of replaying it.
            self.load_prepared(hardware, bank, 0, budget, &mut observe)?;
            self.cpu
                .rollback_address_observed(base.wrapping_add(60), 0x53618, &mut |e| {
                    observe(OrdinaryEvent::Allocator(e))
                });
            let group = self
                .construct_group_52cb0(0, 2, &mut |e| observe(OrdinaryEvent::Group(e)))
                .map_err(OrdinaryError::Header)?;
            let store = write_bytes(&mut self.aux, 0x53638, AUX_BASE, 0x7E48C, 4, group.returned)
                .map_err(|e| OrdinaryError::Header(Error::ResourceStorage(e)))?;
            observe(OrdinaryEvent::Resident(store));
            Ok(group.returned)
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }
}
