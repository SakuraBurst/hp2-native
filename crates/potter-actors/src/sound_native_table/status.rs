//! Status query over the same raw records, headers, stream slots and request bytes.
use super::*;
use crate::sound_mode1::StreamError;
use crate::sound_native_status as source;
use crate::startup_sound_request::Request;
/// Actual owner failure at a source-addressed status access.
#[derive(Debug)]
pub enum StatusAccessError {
    /// Table pointer, header or constructor lifetime is unavailable.
    Table(Error<Infallible>),
    /// Driver binding or lifetime failed.
    Driver(crate::sound_native_driver::Error<Infallible>),
    /// Actual raw payload access failed, including partial validity.
    Payload(CommandStorageError),
    /// Actual stream pointer or epoch failed.
    Stream(StreamError),
    /// Original request bits were unavailable or a store failed.
    Request(crate::ActorError),
}
impl fmt::Display for StatusAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "native status access: {self:?}")
    }
}
impl std::error::Error for StatusAccessError {}
/// Terminal query failure; actual request stores remain completed in source order.
pub type StatusError = source::Error<StatusAccessError>;
struct Owner<'a, F> {
    table: &'a mut LiveTable,
    request: &'a mut dyn Request,
    observe: F,
}
impl<F> Owner<'_, F> {
    fn index(&self, pc: u32, address: u32) -> Result<usize, StatusAccessError> {
        self.table
            .attempts
            .iter()
            .position(|a| matches!(a, Construction::Complete(d) if d.address() == address))
            .ok_or(StatusAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ))
    }
    fn driver(
        &mut self,
        pc: u32,
        address: u32,
    ) -> Result<(&mut Driver, &ContextInitState), StatusAccessError> {
        let index = self.index(pc, address)?;
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StatusAccessError::Table(Error::NotComplete));
        };
        Ok((driver, self.table.context.core()))
    }
}
impl<F: FnMut(crate::effect_nodes::Store)> source::WholeOwner for Owner<'_, F> {
    type Error = StatusAccessError;
    fn global_context(&mut self, _: u32) -> Result<u32, Self::Error> {
        Ok(self.table.context.core().global_context())
    }
    fn driver_slot(&mut self, pc: u32, slot: u32) -> Result<u32, Self::Error> {
        self.table
            .resource_word(pc, slot)
            .map_err(StatusAccessError::Table)
    }
    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Self::Error> {
        let (d, core) = self.driver(pc, driver)?;
        d.payload_access(core)
            .map_err(StatusAccessError::Driver)?
            .read(pc, driver.wrapping_add(offset), 4)
            .map_err(StatusAccessError::Payload)
    }
    fn record_count(&mut self, driver: u32) -> Result<usize, Self::Error> {
        let (d, core) = self.driver(0x51EB0, driver)?;
        d.check_context(core).map_err(StatusAccessError::Driver)?;
        Ok(d.records().len())
    }
    fn header_word(&mut self, pc: u32, header: u32, offset: u32) -> Result<u32, Self::Error> {
        let h = self.table.headers.iter().find(|h| h.base == header).ok_or(
            StatusAccessError::Payload(CommandStorageError::ForeignAddress {
                pc,
                address: header,
            }),
        )?;
        read_resource(&h.bytes, pc, header, header.wrapping_add(offset), 4)
            .map_err(StatusAccessError::Payload)
    }
    fn record_bits(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        let driver = self
            .table
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d) if d.records().iter().any(|r| r.address() == record) => {
                    Some(d)
                }
                _ => None,
            })
            .ok_or(StatusAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: record,
                },
            ))?;
        driver
            .payload_access(self.table.context.core())
            .map_err(StatusAccessError::Driver)?
            .read(pc, record.wrapping_add(offset), width)
            .map_err(StatusAccessError::Payload)
    }
    fn stream_word(&mut self, pc: u32, stream: u32, offset: u32) -> Result<u32, Self::Error> {
        let owner = self.table.context.streams();
        let id = owner
            .current_id(stream)
            .map_err(StatusAccessError::Stream)?;
        let slot = owner.slot(id).map_err(StatusAccessError::Stream)?;
        slot.word(offset)
            .map_err(StatusAccessError::Stream)?
            .ok_or(StatusAccessError::Payload(
                CommandStorageError::MissingBytes {
                    pc,
                    address: stream.wrapping_add(offset),
                    width: 4,
                    bytes: slot
                        .bytes
                        .get(offset as usize..(offset as usize).saturating_add(4))
                        .and_then(|b| b.try_into().ok())
                        .ok_or(StatusAccessError::Payload(
                            CommandStorageError::InvalidOffset {
                                pc,
                                address: stream.wrapping_add(offset),
                                width: 4,
                            },
                        ))?,
                },
            ))
    }
    fn request_word(&mut self, _: u32, offset: u32) -> Result<u32, Self::Error> {
        self.request
            .word(offset)
            .map_err(StatusAccessError::Request)
    }
    fn request_half(&mut self, _: u32, offset: u32) -> Result<u16, Self::Error> {
        self.request
            .half(offset)
            .map_err(StatusAccessError::Request)
    }
    fn request_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Self::Error> {
        match width {
            2 => self
                .request
                .write_half(pc, offset, value as u16, &mut self.observe)
                .map_err(StatusAccessError::Request),
            4 => self
                .request
                .write_word(pc, offset, value, &mut self.observe)
                .map_err(StatusAccessError::Request),
            _ => Err(StatusAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: self.request.address().wrapping_add(offset),
                    width,
                },
            )),
        }
    }
}
impl LiveTable {
    /// Executes original 52DC0 against the actual retained request and table payloads.
    pub fn query_52dc0(
        &mut self,
        driver: u32,
        request: &mut dyn Request,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, StatusError> {
        self.require_complete().map_err(|e| source::Error::Source {
            pc: 0x52DC0,
            source: StatusAccessError::Table(e),
        })?;
        let result = source::query_52dc0(
            &mut Owner {
                table: self,
                request,
                observe,
            },
            driver,
        );
        self.ordinary_terminal |= result.is_err();
        result
    }
}
