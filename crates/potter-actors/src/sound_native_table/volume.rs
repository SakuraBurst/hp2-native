//! Configuration volume uses the original global pending payload and actual driver queues.
use super::*;
use crate::sound_native_driver_volume as source;

/// A lifecycle rejection or the exact source failure after its completed effects.
#[derive(Debug)]
pub enum DriverVolumeError {
    /// The table is incomplete or already terminal, before any configuration effect.
    Guard(Error<Infallible>),
    /// Source read, store, arithmetic or queue failure with the completed prefix retained.
    Source(Box<source::Error<Error<Infallible>>>),
}
impl fmt::Display for DriverVolumeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native driver volume: {self:?}")
    }
}
impl std::error::Error for DriverVolumeError {}
impl<C: TableContext> Table<C> {
    /// Executes525A8 on this table without advancing its drivers or creating a volume mirror.
    pub fn driver_volume_525a8(
        &mut self,
        index: u32,
        scale: u32,
    ) -> Result<u32, DriverVolumeError> {
        self.require_complete().map_err(DriverVolumeError::Guard)?;
        source::driver_volume_525a8(&mut VolumeOwner(self), index, scale)
            .map_err(|e| DriverVolumeError::Source(Box::new(e)))
    }
    /// Executes `5254C` on this table, including pending-command stores and inserts for all
    /// source-selected active records. The budget is only a traversal cap, never a sound delay.
    pub fn set_driver_volume_5254c(
        &mut self,
        arguments: [u32; 3],
        budget: usize,
        mut observe: impl FnMut(Store),
    ) -> Result<u32, DriverVolumeError> {
        self.require_complete().map_err(DriverVolumeError::Guard)?;
        let result = source::driver_volume_5254c(
            &mut VolumeOwner(self),
            arguments[0],
            arguments[1],
            arguments[2],
            budget,
            &mut observe,
        )
        .map_err(|e| DriverVolumeError::Source(Box::new(e)));
        self.ordinary_terminal |= result.is_err();
        result
    }
}
struct VolumeOwner<'a, C: TableContext>(&'a mut Table<C>);
impl<C: TableContext> source::WholeOwner for VolumeOwner<'_, C> {
    type Error = Error<Infallible>;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        if address == CONTEXT_GLOBAL && width == 4 {
            return Ok(self.0.context.core().global_context());
        }
        if (RESOURCE_BASE..RESOURCE_END).contains(&address) && width == 4 {
            return self.0.resource_word(pc, address);
        }
        let core = self.0.context.core();
        let driver = self
            .0
            .attempts
            .iter()
            .find_map(|a| match a {
                Construction::Complete(d)
                    if address.wrapping_sub(d.address()) < 0x64
                        || d.records()
                            .iter()
                            .any(|r| address.wrapping_sub(r.address()) < 0x4C) =>
                {
                    Some(d)
                }
                _ => None,
            })
            .ok_or(Error::ForeignPointer { pc, address })?;
        driver
            .check_context(core)
            .map_err(|e| Error::Driver(Box::new(e)))?;
        driver
            .read_payload_bits(pc, address, width)
            .map_err(Error::ResourceStorage)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if address.wrapping_sub(crate::sound_pending::ADDRESS) < 16 {
            return self
                .0
                .pending
                .store(
                    pc,
                    address.wrapping_sub(crate::sound_pending::ADDRESS),
                    width,
                    value,
                )
                .map_err(Error::ResourceStorage);
        }
        // Validate the context before taking a short exclusive driver borrow.
        let core = self.0.context.core();
        let driver = self
            .0
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d) if address.wrapping_sub(d.address()) < 0x64 => Some(d),
                _ => None,
            })
            .ok_or(Error::ForeignPointer { pc, address })?;
        driver
            .payload_access(core)
            .map_err(|e| Error::Driver(Box::new(e)))?
            .store(pc, address, width, value)
            .map_err(Error::ResourceStorage)
    }
    fn call(
        &mut self,
        pc: u32,
        call: source::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        let source::Call::Insert4D418 {
            queue,
            pending,
            delay,
            entry_v0,
        } = call;
        if pending != crate::sound_pending::ADDRESS {
            return Err(Error::ForeignPointer {
                pc,
                address: pending,
            });
        }
        let address = queue.wrapping_sub(0x20);
        // Resolve the exact header; an interior pointer must not select a nearby driver.
        let table = &mut self.0;
        let driver = table
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d) if d.address() == address => Some(d),
                _ => None,
            })
            .ok_or(Error::ForeignPointer { pc, address: queue })?;
        driver
            .insert_pending(
                table.context.core(),
                &table.pending,
                delay,
                entry_v0,
                observe,
            )
            .map(|_| ())
            .map_err(|e| Error::Driver(Box::new(e)))
    }
}
