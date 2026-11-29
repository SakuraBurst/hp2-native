//! Native SDK transfer-address/cursor logic at `659EC`, `666FC`, `666CC` and `6E978`.
//!
//! SDK globals are loaded once from US.GAM data and subsequently mutated by their source writers.
//! The actual DMA/PIO operation remains a required service; a cursor update is not DMA completion.

/// Original bounded SDK global window.
pub const GLOBAL_BASE: u32 = 0x7A4B4;
/// Number of bytes in the SDK transfer-global owner.
pub const GLOBAL_BYTES: usize = 0x28;
/// One completed SDK store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original instruction.
    pub pc: u32,
    /// Actual SDK global address.
    pub address: u32,
    /// Source width.
    pub width: u8,
    /// Complete stored scalar at that width.
    pub value: u32,
}
/// The selected branch inside `6E8B0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    /// `6E630(2, destination)`, `(1)`, then `(3, source, bytes)`.
    Dma,
    /// `6E3B4(source, bytes)` using the existing transfer address.
    Pio,
}
/// Required physical transfer request, after source clamping and address conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// Original CPU data pointer, not an implicit RAM lookup.
    pub source: u32,
    /// Address derived from the actual SDK cursor.
    pub destination: u32,
    /// Unsigned request clamped by `666FC`.
    pub bytes: u32,
    /// Actual transfer-mode branch.
    pub operation: Operation,
}
/// Required transfer implementation. An IRQ may call back into the same SDK owner before return.
pub trait Transfer {
    /// Retained terminal backend failure.
    type Error;
    /// Performs the actual selected transfer; no default success or completion is supplied.
    fn transfer(
        &mut self,
        request: Request,
        sdk: &mut SdkTransfer,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error>;
}
/// Resource/access/arithmetic failure at an exact source point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// SDK owner is already bound to a native sound context.
    ForeignContext,
    /// US.GAM does not contain the complete source-addressed global window.
    TruncatedResource,
    /// Invalid word/halfword access in this bounded owner.
    Access,
    /// `6E998` selects its `break 7` division-by-zero path.
    DivideByZero,
}
/// Transfer failure with the source cursor-store prefix preserved.
#[derive(Debug, PartialEq, Eq)]
pub enum WriteError<E> {
    /// SDK access or rounding failed.
    Sdk(Error),
    /// Required transfer failed before `6675C` updates the SDK cursor.
    Transfer(E),
}
/// Single mutable owner of the SDK transfer globals; no reference RAM is imported.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct SdkTransfer {
    context: Option<crate::sound_voice_init::SoundContextIdentity>,
    bytes: [u8; GLOBAL_BYTES],
}
impl SdkTransfer {
    /// Loads the original initialized-data bytes. This is not execution of the SDK reset routine.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, Error> {
        Self::from_reader(|address| source.get(address.checked_sub(0xF800)? as usize).copied())
    }
    /// Loads this same SDK payload from another executable's initialized address layout.
    pub fn from_reader(read: impl Fn(u32) -> Option<u8>) -> Result<Self, Error> {
        let mut bytes = [0; GLOBAL_BYTES];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = read(GLOBAL_BASE.wrapping_add(i as u32)).ok_or(Error::TruncatedResource)?;
        }
        Ok(Self {
            bytes,
            context: None,
        })
    }
    pub(crate) fn detach_retired(
        &mut self,
        old: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), Error> {
        if !old.is_retired() || !self.belongs_to(old.identity()) {
            return Err(Error::ForeignContext);
        }
        self.context = None;
        Ok(())
    }
    pub(crate) fn bind_context(
        &mut self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> Result<(), Error> {
        if self.context.is_some() {
            return Err(Error::ForeignContext);
        }
        self.context = Some(identity.clone());
        Ok(())
    }
    pub(crate) fn belongs_to(
        &self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> bool {
        self.context
            .as_ref()
            .is_some_and(|own| own.same_owner(identity))
    }
    /// Current global bytes including every actual SDK store.
    pub const fn bytes(&self) -> &[u8; GLOBAL_BYTES] {
        &self.bytes
    }
    /// Reads a bounded aligned word from the SDK owner.
    pub fn word(&self, offset: u32) -> Result<u32, Error> {
        self.bits(offset, 4)
    }
    /// Reads a bounded aligned halfword from the SDK owner.
    pub fn half(&self, offset: u32) -> Result<u16, Error> {
        self.bits(offset, 2).map(|value| value as u16)
    }
    /// Runs `659EC`. An out-of-range address returns zero without writing the SDK cursor.
    pub fn set_address(
        &mut self,
        address: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<u32, Error> {
        if address.wrapping_sub(0x1010) > 0x7EFE8 {
            return Ok(0);
        }
        let value = self.address_units(address)?;
        self.store(0x65A18, 0, 2, value, &mut observe)?;
        Ok(u32::from(self.half(0)?).wrapping_shl(self.word(0x10)? & 31))
    }
    /// Runs `666CC`; an unchanged callback performs no store and the old callback is returned.
    pub fn set_callback(
        &mut self,
        callback: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<u32, Error> {
        let old = self.word(0x20)?;
        if old != callback {
            self.store(0x666E4, 0x20, 4, callback, &mut observe)?;
        }
        Ok(old)
    }
    /// Runs `666FC`, preserving recursive callback changes and the exact post-transfer store order.
    pub fn write<T: Transfer>(
        &mut self,
        source: u32,
        bytes: u32,
        transfer: &mut T,
        mut observe: impl FnMut(Store),
    ) -> Result<u32, WriteError<T::Error>> {
        let bytes = bytes.min(0x7EFF0);
        let start = u32::from(self.half(0).map_err(WriteError::Sdk)?)
            .wrapping_shl(self.word(0x10).map_err(WriteError::Sdk)? & 31);
        let operation = if self.word(4).map_err(WriteError::Sdk)? == 0 {
            Operation::Dma
        } else {
            Operation::Pio
        };
        transfer
            .transfer(
                Request {
                    source,
                    destination: start,
                    bytes,
                    operation,
                },
                self,
                &mut observe,
            )
            .map_err(WriteError::Transfer)?;
        let next = self
            .address_units(start.wrapping_add(bytes))
            .map_err(WriteError::Sdk)?;
        // 66754 loads the callback before the 6675C cursor store.
        let callback = self.word(0x20).map_err(WriteError::Sdk)?;
        self.store(0x6675C, 0, 2, next, &mut observe)
            .map_err(WriteError::Sdk)?;
        if callback == 0 {
            self.store(0x6676C, 0x1C, 4, 0, &mut observe)
                .map_err(WriteError::Sdk)?;
        }
        Ok(bytes)
    }
    pub(crate) fn rounded_address(&self, mut address: u32) -> Result<u32, Error> {
        if self.word(0xC)? != 0 {
            let unit = self.word(0x14)?;
            let remainder = address.checked_rem(unit).ok_or(Error::DivideByZero)?;
            if remainder != 0 {
                address = address.wrapping_add(unit) & !self.word(0x18)?;
            }
        }
        Ok(address)
    }
    fn address_units(&self, address: u32) -> Result<u32, Error> {
        Ok(self
            .rounded_address(address)?
            .wrapping_shr(self.word(0x10)? & 31)
            & 0xFFFF)
    }
    fn bits(&self, offset: u32, width: u8) -> Result<u32, Error> {
        let bytes = self.bytes.get(range(offset, width)?).ok_or(Error::Access)?;
        let mut word = 0u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            word |= u32::from(*byte) << shift;
        }
        Ok(word)
    }
    pub(crate) fn store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Error> {
        let bytes = self
            .bytes
            .get_mut(range(offset, width)?)
            .ok_or(Error::Access)?;
        for (byte, value) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *byte = value;
        }
        observe(Store {
            pc,
            address: GLOBAL_BASE.wrapping_add(offset),
            width,
            value: if width == 2 { value & 0xFFFF } else { value },
        });
        Ok(())
    }
}
fn range(offset: u32, width: u8) -> Result<std::ops::Range<usize>, Error> {
    if !matches!(width, 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return Err(Error::Access);
    }
    let start = usize::try_from(offset).map_err(|_| Error::Access)?;
    let end = start.checked_add(usize::from(width)).ok_or(Error::Access)?;
    if end > GLOBAL_BYTES {
        return Err(Error::Access);
    }
    Ok(start..end)
}
