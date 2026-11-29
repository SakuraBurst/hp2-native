//! Mutable ordinary SPSX descriptors, borrowed together with their actual six-table header.
//! Resource bytes are copied once into their native payload owner. Loader relocation and subsequent
//! consumers share that payload; the header stays in its actual legacy or native constructor owner.
use crate::sound_init::SampleTable;
use crate::sound_service::{SoundDriverTable, SoundServiceError};
use crate::sound_spsx_load::OrdinaryResourceTable;

/// Bounded resource access failure, without substituting missing data.
#[derive(Debug, PartialEq, Eq)]
pub enum Error<H = SoundServiceError> {
    /// Actual driver-table access failed.
    Header(H),
    /// Count, size or resource address arithmetic is invalid.
    Layout,
    /// The source dereferenced a null header.
    NullHeader {
        /// Original read/write instruction, zero for a diagnostic-only query.
        pc: u32,
    },
    /// Absolute source address is not aligned for this width.
    Misaligned {
        /// Original instruction.
        pc: u32,
        /// Actual target.
        address: u32,
        /// Source width.
        width: u8,
    },
    /// The current header pointer does not identify this descriptor payload.
    ForeignDescriptors {
        /// Original access.
        pc: u32,
        /// Current header pointer.
        address: u32,
    },
    /// Selected field is outside the actual descriptor storage.
    Bounds {
        /// Original access.
        pc: u32,
        /// Selected record.
        index: u32,
        /// Field offset.
        offset: u32,
        /// Width.
        width: u8,
    },
    /// Native storage reservation failed.
    Allocation,
}
impl<H: std::fmt::Debug> std::fmt::Display for Error<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ordinary sound resource access: {self:?}")
    }
}
impl<H: std::fmt::Debug> std::error::Error for Error<H> {}
/// Sole mutable owner of the source's 20-byte descriptor records.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Descriptors {
    address: u32,
    count: u32,
    bytes: Vec<u8>,
}
impl Descriptors {
    /// Copies the checked parser's original descriptors into their native owner.
    /// The supplied SPSX resource base is a loader input, not a captured RAM payload.
    pub fn from_sample(table: &SampleTable<'_>, spsx_base: u32) -> Result<Self, Error> {
        let offset = u32::try_from(table.descriptor_range().start).map_err(|_| Error::Layout)?;
        let address = spsx_base.checked_add(offset).ok_or(Error::Layout)?;
        Self::from_records(address, table.count(), table.descriptors())
    }
    pub(crate) fn from_records(address: u32, count: u32, records: &[u8]) -> Result<Self, Error> {
        let expected = usize::try_from(count)
            .ok()
            .and_then(|n| n.checked_mul(20))
            .ok_or(Error::Layout)?;
        if expected != records.len() {
            return Err(Error::Layout);
        }
        address
            .checked_add(u32::try_from(expected).map_err(|_| Error::Layout)?)
            .ok_or(Error::Layout)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(expected)
            .map_err(|_| Error::Allocation)?;
        bytes.extend_from_slice(records);
        Ok(Self {
            address,
            count,
            bytes,
        })
    }
    /// Actual diagnostic address of the first descriptor.
    pub const fn address(&self) -> u32 {
        self.address
    }
    /// Original number of descriptors before any loader header mutation.
    pub const fn count(&self) -> u32 {
        self.count
    }
    /// Current bytes, including actual loader mutations.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
/// Borrowed access to the single mutable six-table header owner.
/// Implementations must resolve the current slot pointer in that same owner at every access.
pub trait Headers {
    /// Actual header-owner failure.
    type Error;
    /// Current six-table pointer, including an original null pointer.
    fn address(&self, slot: usize) -> Result<u32, Self::Error>;
    /// Reads one actual header word after checking its current pointer and payload identity.
    fn word(&self, pc: u32, slot: usize, offset: u8) -> Result<u32, Self::Error>;
    /// Completes one actual source word store in the same payload.
    fn store(&mut self, pc: u32, slot: usize, offset: u8, value: u32) -> Result<(), Self::Error>;
}
impl Headers for SoundDriverTable {
    type Error = SoundServiceError;
    fn address(&self, slot: usize) -> Result<u32, Self::Error> {
        self.resource_address(slot)
    }
    fn word(&self, _pc: u32, slot: usize, offset: u8) -> Result<u32, Self::Error> {
        self.resource_word(slot, offset)
    }
    fn store(&mut self, _pc: u32, slot: usize, offset: u8, value: u32) -> Result<(), Self::Error> {
        self.write_resource_word(slot, offset, value).map(|_| ())
    }
}
impl<C: crate::sound_native_table::TableContext> Headers for crate::sound_native_table::Table<C> {
    type Error = crate::sound_native_table::Error<std::convert::Infallible>;
    fn address(&self, slot: usize) -> Result<u32, Self::Error> {
        self.resource_address(slot)
    }
    fn word(&self, pc: u32, slot: usize, offset: u8) -> Result<u32, Self::Error> {
        self.header_bits(pc, slot, u32::from(offset), 4)
    }
    fn store(&mut self, pc: u32, slot: usize, offset: u8, value: u32) -> Result<(), Self::Error> {
        self.store_header_bits(pc, slot, u32::from(offset), 4, value)
            .map(|_| ())
    }
}
/// Simultaneous exclusive borrow of one header and its descriptor owner.
pub struct Table<'a, H: Headers = SoundDriverTable> {
    headers: &'a mut H,
    address: u32,
    slot: usize,
    descriptors: &'a mut Descriptors,
}
impl<'a, H: Headers> Table<'a, H> {
    /// Borrows the actual header and descriptor owners without copying either mutable payload.
    pub fn new(
        headers: &'a mut H,
        slot: usize,
        descriptors: &'a mut Descriptors,
    ) -> Result<Self, Error<H::Error>> {
        let address = headers.address(slot).map_err(Error::Header)?;
        Ok(Self {
            headers,
            address,
            slot,
            descriptors,
        })
    }
    /// Executes the actual `52AD4..52AE4` suffix. Only a real zero loader return clears registration.
    /// Both source paths return zero; the value is not a Boolean success flag.
    pub fn finish_registration(
        &mut self,
        loader_return: u32,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, Error<H::Error>> {
        if loader_return == 0 {
            for (pc, offset) in [(0x52ADC, 0), (0x52AE0, 12)] {
                self.header_address(offset, pc)?;
                self.store_header_word_at(offset, 0, pc)?;
                observe(crate::effect_nodes::Store {
                    pc,
                    address: self.address.wrapping_add(offset),
                    width: 4,
                    value: 0,
                });
            }
        }
        Ok(0)
    }
    fn header_address(&self, offset: u32, pc: u32) -> Result<u32, Error<H::Error>> {
        let base = self.headers.address(self.slot).map_err(Error::Header)?;
        if base == 0 {
            return Err(Error::NullHeader { pc });
        }
        let address = base.wrapping_add(offset);
        aligned(address, 4, pc)?;
        Ok(address)
    }
    fn range(
        &self,
        index: u32,
        offset: u32,
        width: u8,
        pc: u32,
    ) -> Result<std::ops::Range<usize>, Error<H::Error>> {
        let failure = || Error::Bounds {
            pc,
            index,
            offset,
            width,
        };
        if index >= self.descriptors.count
            || !matches!(width, 2 | 4)
            || offset.saturating_add(u32::from(width)) > 20
        {
            return Err(failure());
        }
        let address = self.descriptor_address(index, pc)?.wrapping_add(offset);
        aligned(address, width, pc)?;
        let start = usize::try_from(index)
            .ok()
            .and_then(|i| i.checked_mul(20))
            .and_then(|base| base.checked_add(usize::try_from(offset).ok()?))
            .ok_or_else(failure)?;
        let end = start.checked_add(usize::from(width)).ok_or_else(failure)?;
        if end > self.descriptors.bytes.len() {
            return Err(failure());
        }
        Ok(start..end)
    }
    fn bits(&self, index: u32, offset: u32, width: u8, pc: u32) -> Result<u32, Error<H::Error>> {
        let range = self.range(index, offset, width, pc)?;
        let bytes = self.descriptors.bytes.get(range).ok_or(Error::Layout)?;
        let mut word = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            word |= u32::from(*byte) << shift;
        }
        Ok(word)
    }
    fn store(
        &mut self,
        index: u32,
        offset: u32,
        width: u8,
        value: u32,
        pc: u32,
    ) -> Result<(), Error<H::Error>> {
        let range = self.range(index, offset, width, pc)?;
        let bytes = self.descriptors.bytes.get_mut(range).ok_or(Error::Layout)?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = value;
        }
        Ok(())
    }
}
impl<H: Headers> OrdinaryResourceTable for Table<'_, H> {
    type Error = Error<H::Error>;
    fn resource_address(&self) -> u32 {
        self.address
    }
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Error<H::Error>> {
        self.header_address(offset, pc)?;
        self.headers
            .word(
                pc,
                self.slot,
                u8::try_from(offset).map_err(|_| Error::Layout)?,
            )
            .map_err(Error::Header)
    }
    fn store_header_word(&mut self, offset: u32, value: u32) -> Result<(), Error<H::Error>> {
        self.store_header_word_at(offset, value, 0)
    }
    fn store_header_word_at(
        &mut self,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), Error<H::Error>> {
        self.header_address(offset, pc)?;
        self.headers
            .store(
                pc,
                self.slot,
                u8::try_from(offset).map_err(|_| Error::Layout)?,
                value,
            )
            .map_err(Error::Header)
    }
    fn store_descriptor_word_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), Error<H::Error>> {
        self.store(index, offset, 4, value, pc)
    }
    fn store_descriptor_half_at(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
        pc: u32,
    ) -> Result<(), Error<H::Error>> {
        self.store(index, offset, 2, u32::from(value), pc)
    }
    fn descriptor_address(&self, index: u32, pc: u32) -> Result<u32, Error<H::Error>> {
        let pointer = self.header_word(12, pc)?;
        if pointer != self.descriptors.address {
            return Err(Error::ForeignDescriptors {
                pc,
                address: pointer,
            });
        }
        if index >= self.descriptors.count {
            return Err(Error::Bounds {
                pc,
                index,
                offset: 0,
                width: 4,
            });
        }
        Ok(pointer.wrapping_add(index.wrapping_mul(20)))
    }
    fn descriptor_word(&self, index: u32, offset: u32, pc: u32) -> Result<u32, Error<H::Error>> {
        self.bits(index, offset, 4, pc)
    }
    fn descriptor_half(&self, index: u32, offset: u32, pc: u32) -> Result<u16, Error<H::Error>> {
        self.bits(index, offset, 2, pc).map(|v| v as u16)
    }
    fn store_descriptor_word(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Error<H::Error>> {
        self.store(index, offset, 4, value, 0)
    }
    fn store_descriptor_half(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
    ) -> Result<(), Error<H::Error>> {
        self.store(index, offset, 2, u32::from(value), 0)
    }
}
fn aligned<H>(address: u32, width: u8, pc: u32) -> Result<(), Error<H>> {
    if !address.is_multiple_of(u32::from(width)) {
        return Err(Error::Misaligned { pc, address, width });
    }
    Ok(())
}
