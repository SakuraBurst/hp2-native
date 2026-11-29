//! Raw start/request path borrowing all actual table owners.
use super::{Construction, Error, LiveTable};
use crate::sound_command_storage::{CommandStorageError, Store};
use crate::sound_context_init::{ContextInitAccessError, ContextInitEvent};
use crate::sound_loader_read::{BufferFailure, BufferPlatform};
use crate::sound_mode1::{self, ConstructError};
use crate::sound_native_group;
use crate::sound_native_record::NativeConstructInput;
use crate::sound_stream_resources::Mode1DescriptorTable;
use crate::startup_sound_request::Request;
use std::convert::Infallible;

mod group_status;

/// Completed effects of the actual request, record, pending and queue owners.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StartEvent {
    /// Byte-valid raw payload mutation, including unknown queue-copy bytes.
    Payload(Store),
    /// Request scratch mutation.
    Request(crate::effect_nodes::Store),
    /// Stream/record/buffer constructor or release mutation.
    Stream(sound_mode1::Store),
    /// Actual shared core mutation.
    Context(ContextInitEvent),
}
/// Terminal source failure retaining all completed writes in the same table.
#[derive(Debug)]
pub enum StartError<E> {
    /// Required native constructor platform rejected its live owners or storage.
    Native(E),
    /// Table/header owner access failed.
    Table(Error<Infallible>),
    /// Request source read/write lacked valid bytes.
    Request {
        /// Exact source read.
        pc: u32,
        /// Original request error.
        error: crate::ActorError,
    },
    /// Driver/list lifetime or raw source access failed.
    Group(sound_native_group::Error),
    /// Raw source access failed.
    Payload(CommandStorageError),
    /// Source language-table bytes were unavailable.
    Language(crate::sound_language_resources::Error),
    /// Queue insertion or driver identity failed.
    Driver(crate::sound_native_driver::Error<Infallible>),
    /// Native stream construction failed after its actual prefix.
    Constructor(ConstructError<BufferFailure<E>>),
    /// Actual core access failed.
    Context(ContextInitAccessError),
    /// Stream pointer/lifetime failed.
    Stream(sound_mode1::StreamError),
    /// Actual release helper failed.
    Buffer(crate::sound_buffer::BufferError),
    /// A reached branch has not yet been integrated into this raw caller.
    Unsupported {
        /// First unported source instruction.
        pc: u32,
    },
}
impl<E: std::fmt::Debug> std::fmt::Display for StartError<E> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "native sound start: {self:?}")
    }
}
impl<E: std::fmt::Debug> std::error::Error for StartError<E> {}

pub(crate) struct ConstructorOwners<'a> {
    pub(crate) driver: &'a mut crate::sound_native_driver::Driver,
    pub(crate) context: &'a mut crate::sound_context_owner::SoundContextOwner,
    pub(crate) loader: Option<&'a mut crate::sound_loader_storage::LoaderStorage>,
}
pub(crate) trait RecordConstructor {
    type Error;
    fn source_bits(
        &self,
        _pc: u32,
        _address: u32,
        _width: u8,
    ) -> Result<Option<u32>, StartError<Self::Error>> {
        Ok(None)
    }
    fn construct(
        &mut self,
        owners: ConstructorOwners<'_>,
        input: NativeConstructInput<'_>,
        budget: usize,
        observe: &mut dyn FnMut(sound_mode1::Store),
    ) -> Result<sound_mode1::ConstructOutcome, StartError<Self::Error>>;
}
struct Component<'a, P>(&'a mut P);
impl<P: BufferPlatform> RecordConstructor for Component<'_, P> {
    type Error = P::Error;
    fn construct(
        &mut self,
        owners: ConstructorOwners<'_>,
        input: NativeConstructInput<'_>,
        budget: usize,
        observe: &mut dyn FnMut(sound_mode1::Store),
    ) -> Result<sound_mode1::ConstructOutcome, StartError<P::Error>> {
        let _ = owners.loader; // This explicit component supplies its own CD platform.
        crate::sound_native_record::construct_native_511a0(
            owners.driver,
            owners.context,
            input,
            self.0,
            budget,
            observe,
        )
        .map_err(StartError::Constructor)
    }
}
impl LiveTable {
    pub(crate) fn start_zone_with_constructor<P: RecordConstructor>(
        &mut self,
        request: &mut dyn Request,
        platform: &mut P,
        loop_budget: usize,
        observe: &mut dyn FnMut(StartEvent),
    ) -> Result<i32, StartError<P::Error>> {
        self.require_complete().map_err(StartError::Table)?;
        let result = (|| {
            let address = self
                .resource_word(0x533DC, 0x7D9F4)
                .map_err(StartError::Table)?;
            let mut start = Start {
                table: self,
                request,
                platform,
                loop_budget,
                observe,
            };
            let index = start.index(0x533DC, address)?;
            match index {
                Some(index) => start.start(index).map(|v| v as i32),
                None => Ok(0),
            }
        })();
        self.ordinary_terminal |= result.is_err();
        result
    }

    /// Executes `52B80` and the reached ordinary/stream single-record request paths on actual owners.
    /// CD readiness/critical calls are supplied by the platform; no queue or record mirror is used.
    pub fn start_52b80<P: BufferPlatform>(
        &mut self,
        selector: u32,
        request: &mut dyn Request,
        platform: &mut P,
        loop_budget: usize,
        observe: &mut dyn FnMut(StartEvent),
    ) -> Result<i32, StartError<P::Error>> {
        self.start_with_constructor(
            selector,
            request,
            &mut Component(platform),
            loop_budget,
            observe,
        )
    }
    pub(crate) fn adjust_with_constructor<P: RecordConstructor>(
        &mut self,
        selector: u32,
        request: &mut dyn Request,
        platform: &mut P,
        loop_budget: usize,
        observe: &mut dyn FnMut(StartEvent),
    ) -> Result<u32, StartError<P::Error>> {
        self.require_complete().map_err(StartError::Table)?;
        let result = Start {
            table: self,
            request,
            platform,
            loop_budget,
            observe,
        }
        .adjust(selector);
        self.ordinary_terminal |= result.is_err();
        result
    }
    pub(crate) fn start_with_constructor<P: RecordConstructor>(
        &mut self,
        selector: u32,
        request: &mut dyn Request,
        platform: &mut P,
        loop_budget: usize,
        observe: &mut dyn FnMut(StartEvent),
    ) -> Result<i32, StartError<P::Error>> {
        self.require_complete().map_err(StartError::Table)?;
        let result = Start {
            table: self,
            request,
            platform,
            loop_budget,
            observe,
        }
        .run(selector);
        self.ordinary_terminal |= result.is_err();
        result
    }
}
struct Start<'a, P> {
    table: &'a mut LiveTable,
    request: &'a mut dyn Request,
    platform: &'a mut P,
    loop_budget: usize,
    observe: &'a mut dyn FnMut(StartEvent),
}
impl<P: RecordConstructor> Start<'_, P> {
    fn word(&self, pc: u32, offset: u32) -> Result<u32, StartError<P::Error>> {
        self.request
            .word(offset)
            .map_err(|error| StartError::Request { pc, error })
    }
    fn half(&self, pc: u32, offset: u32) -> Result<i16, StartError<P::Error>> {
        self.request
            .half(offset)
            .map(|v| v as i16)
            .map_err(|error| StartError::Request { pc, error })
    }
    fn index(&self, pc: u32, address: u32) -> Result<Option<usize>, StartError<P::Error>> {
        if address == 0 {
            return Ok(None);
        }
        self.table
            .attempts
            .iter()
            .position(|a| matches!(a, Construction::Complete(d) if d.address() == address))
            .map(Some)
            .ok_or(StartError::Table(Error::ForeignPointer { pc, address }))
    }
    fn driver(
        &mut self,
        index: usize,
    ) -> Result<&mut crate::sound_native_driver::Driver, StartError<P::Error>> {
        match self.table.attempts.get_mut(index) {
            Some(Construction::Complete(d)) => Ok(d),
            _ => Err(StartError::Table(Error::NotComplete)),
        }
    }
    fn read(
        &mut self,
        index: usize,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, StartError<P::Error>> {
        let core = self.table.context.core();
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StartError::Table(Error::NotComplete));
        };
        driver
            .payload_access(core)
            .map_err(StartError::Driver)?
            .read(pc, address, width)
            .map_err(StartError::Payload)
    }
    fn store(
        &mut self,
        index: usize,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), StartError<P::Error>> {
        let core = self.table.context.core();
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StartError::Table(Error::NotComplete));
        };
        let store = driver
            .payload_access(core)
            .map_err(StartError::Driver)?
            .store(pc, address, width, value)
            .map_err(StartError::Payload)?;
        (self.observe)(StartEvent::Payload(store));
        Ok(())
    }
    fn pending(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), StartError<P::Error>> {
        let store = self
            .table
            .pending
            .store(pc, offset, width, value)
            .map_err(StartError::Payload)?;
        (self.observe)(StartEvent::Payload(store));
        Ok(())
    }
    fn queue(&mut self, index: usize, entry_v0: u32) -> Result<(), StartError<P::Error>> {
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StartError::Table(Error::NotComplete));
        };
        driver
            .insert_pending(
                self.table.context.core(),
                &self.table.pending,
                0,
                entry_v0,
                &mut |s| (self.observe)(StartEvent::Payload(s)),
            )
            .map_err(StartError::Driver)?;
        Ok(())
    }
    fn select(&mut self, index: usize, bank: u32, slot: i16) -> Result<u32, StartError<P::Error>> {
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StartError::Table(Error::NotComplete));
        };
        sound_native_group::select_51030(self.table.context.core(), Some(driver), bank, slot)
            .map_err(StartError::Group)
    }
    fn adjust(&mut self, selector: u32) -> Result<u32, StartError<P::Error>> {
        let address = self
            .table
            .resource_word(0x52D3C, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
            .map_err(StartError::Table)?;
        if self.table.context.core().global_context() == 0 {
            return Ok(0);
        }
        let Some(index) = self.index(0x52D3C, address)? else {
            return Ok(0);
        };
        self.status(index)
    }
    fn run(&mut self, selector: u32) -> Result<i32, StartError<P::Error>> {
        if self.half(0x52B98, 0x0E)? == -1 {
            let address = self
                .table
                .resource_word(0x52BB8, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
                .map_err(StartError::Table)?;
            let bank = self.word(0x52BBC, 8)?;
            let index = self.index(0x52BB8, address)?;
            let driver = index
                .and_then(|i| self.table.attempts.get_mut(i))
                .and_then(|a| match a {
                    Construction::Complete(d) => Some(d),
                    _ => None,
                });
            let slot = sound_native_group::allocate_50ea4(
                self.table.context.core(),
                driver,
                bank,
                &mut |s| (self.observe)(StartEvent::Payload(s)),
            )
            .map_err(StartError::Group)?;
            self.request
                .write_half(0x52BC8, 0x0E, slot as u16, &mut |s| {
                    (self.observe)(StartEvent::Request(s))
                })
                .map_err(|error| StartError::Request { pc: 0x52BC8, error })?;
        }
        let address = self
            .table
            .resource_word(0x52BDC, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
            .map_err(StartError::Table)?;
        let Some(index) = self.index(0x52BDC, address)? else {
            return Ok(-1);
        };
        if self.start(index)? == 0 {
            Ok(-1)
        } else {
            self.half(0x52BF0, 0x0E).map(i32::from)
        }
    }
    fn start(&mut self, index: usize) -> Result<u32, StartError<P::Error>> {
        if self.table.context.core().global_context() == 0 {
            return Ok(0);
        }
        let bank = self.word(0x51CFC, 8)?;
        let slot = self.half(0x51D00, 0x0E)?;
        let record = self.select(index, bank, slot)?;
        if record == 0 {
            return Ok(0);
        }
        let command = if self.half(0x51D18, 0x0E)? == -1 {
            13
        } else {
            2
        };
        if self.word(0x51D2C, 0)? != 0 {
            if self.status(index)? == 0 {
                return Ok(0);
            }
            if self.word(0x51D54, 0)? & 0x20 != 0 {
                let flags = self.read(index, 0x51D68, record.wrapping_add(0x1C), 4)?;
                self.store(index, 0x51D74, record.wrapping_add(0x1C), 4, flags | 0x80)?;
                let core = self.table.context.core();
                let flags = core
                    .context_word(0x90)
                    .map_err(StartError::Context)?
                    .ok_or(StartError::Payload(CommandStorageError::MissingBytes {
                        pc: 0x51D78,
                        address: core.global_context().wrapping_add(0x90),
                        width: 4,
                        bytes: core
                            .context()
                            .bytes()
                            .get(0x90..0x94)
                            .and_then(|b| b.try_into().ok())
                            .ok_or(StartError::Context(
                                ContextInitAccessError::InvalidContextOffset { offset: 0x90 },
                            ))?,
                    }))?;
                self.table
                    .context
                    .store_core_word(0x51D84, 0x90, flags | 4, &mut |s| {
                        (self.observe)(StartEvent::Context(s))
                    })
                    .map_err(StartError::Context)?;
            }
            for (read_pc, flag, record_pc, store_pc) in [
                (0x51D88, 0x40000000, 0x51D9C, 0x51DA8),
                (0x51DAC, 0x20000000, 0x51DC0, 0x51DCC),
            ] {
                if self.word(read_pc, 0)? & flag != 0 {
                    let value = self.read(index, record_pc, record.wrapping_add(0x1C), 4)?;
                    self.store(index, store_pc, record.wrapping_add(0x1C), 4, value | flag)?;
                }
            }
        }
        let flags = self.read(index, 0x51DDC, record.wrapping_add(0x1C), 4)? | 8;
        self.store(index, 0x51DE8, record.wrapping_add(0x1C), 4, flags)?;
        self.pending(0x51DEC, 0, 2, command)?;
        self.pending(0x51DF0, 0x0C, 4, record)?;
        self.queue(index, flags)?;
        Ok(record)
    }
    // Both 514D8 and51914 call511A0 on these same live owners. In particular a null
    // descriptor must reach the constructor and retain its prefix before a typed failure.
    fn construct_record(
        &mut self,
        index: usize,
        record: u32,
        descriptor_address: u32,
        argument_2c: u32,
    ) -> Result<(), StartError<P::Error>> {
        let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
            return Err(StartError::Table(Error::NotComplete));
        };
        // A missing payload remains an empty read window: 511A0 still performs its
        // initial sample store before the first source descriptor read fails.
        let descriptor = descriptor_bytes(
            [self.table.mode1.as_ref(), self.table.master_mode1.as_ref()],
            self.table.zone.as_ref(),
            &self.table.ordinary,
            descriptor_address,
        )
        .unwrap_or(&[]);
        self.platform.construct(
            ConstructorOwners {
                driver,
                context: &mut self.table.context,
                loader: self.table.loader.as_mut(),
            },
            NativeConstructInput {
                record_address: record,
                descriptor_address,
                descriptor,
                argument_2c,
            },
            self.loop_budget,
            &mut |s| (self.observe)(StartEvent::Stream(s)),
        )?;
        Ok(())
    }

    fn source_bits(&self, pc: u32, address: u32, width: u8) -> Result<u32, StartError<P::Error>> {
        if let Some(h) = self.table.headers.iter().find(|h| {
            address
                .checked_sub(h.base)
                .is_some_and(|offset| offset < 16)
        }) {
            return super::read_resource(&h.bytes, pc, h.base, address, width)
                .map_err(StartError::Payload);
        }
        if let Some(value) = self.platform.source_bits(pc, address, width)? {
            return Ok(value);
        }
        if let Some(zone) = self.table.zone.as_ref() {
            let mut value = 0u32;
            for i in 0..u32::from(width) {
                let byte = zone
                    .mapping_byte(pc, address.wrapping_add(i))
                    .map_err(StartError::Language)?;
                value |= u32::from(byte) << (8 * i);
            }
            return Ok(value);
        }
        Err(StartError::Table(Error::ForeignPointer { pc, address }))
    }

    fn choose_descriptor(
        &self,
        header: u32,
        selector: i16,
        mode: u32,
    ) -> Result<Option<u32>, StartError<P::Error>> {
        let (count_pc, pointer_pc, stride) = if mode == 0 {
            (0x5185C, 0x51878, 20)
        } else {
            (0x51888, 0x5189C, 16)
        };
        let h = self
            .table
            .headers
            .iter()
            .find(|h| h.base == header)
            .ok_or(StartError::Table(Error::ForeignPointer {
                pc: count_pc,
                address: header,
            }))?;
        let count = super::read_resource(&h.bytes, count_pc, header, header, 4)
            .map_err(StartError::Payload)?;
        let selector = i32::from(selector) as u32;
        if selector >= count {
            return Ok(None);
        }
        let pointer =
            super::read_resource(&h.bytes, pointer_pc, header, header.wrapping_add(12), 4)
                .map_err(StartError::Payload)?
                .wrapping_add(selector.wrapping_mul(stride));
        Ok((pointer != 0).then_some(pointer))
    }
    fn status(&mut self, index: usize) -> Result<u32, StartError<P::Error>> {
        let slot = self.half(0x517C0, 0x0E)?;
        if slot == -1 {
            return self.group_status(index);
        }
        let bank = self.word(0x517E0, 8)?;
        let record = self.select(index, bank, slot)?;
        if record == 0 {
            return Ok(0);
        }
        let flags = self.word(0x517F8, 0)?;
        let driver_address = self.driver(index)?.address();
        let descriptor_address;
        if flags & 1 == 0 {
            if self.read(index, 0x5180C, record.wrapping_add(0x44), 4)? == 0 {
                return Ok(0);
            }
            descriptor_address = self.read(index, 0x518BC, record.wrapping_add(0x44), 4)?;
        } else {
            let header = self.word(0x51824, 4)?;
            if header == 0 {
                return Ok(0);
            }
            let mode = self.read(index, 0x51834, driver_address.wrapping_add(0x4C), 4)?;
            if mode > 1 {
                return Ok(0);
            }
            let selector = self.half(if mode == 0 { 0x51858 } else { 0x51884 }, 0x0C)?;
            let Some(address) = self.choose_descriptor(header, selector, mode)? else {
                return Ok(0);
            };
            descriptor_address = address;
            let (pc, offset) = if flags & 0x10 != 0 {
                (0x518D8, self.word(0x518D0, 0x28)?)
            } else {
                (0x518DC, 0)
            };
            self.store(index, pc, record.wrapping_add(0x48), 4, offset)?;
            if self.read(index, 0x518E0, record.wrapping_add(0x1C), 4)? & 8 != 0 {
                if self.read(index, 0x518F4, driver_address.wrapping_add(0x4C), 4)? == 1 {
                    return Ok(0);
                }
            } else {
                let argument_2c = self.word(0x51914, 0x2C)?;
                self.construct_record(index, record, descriptor_address, argument_2c)?;
            }
            if self.read(index, 0x51920, record.wrapping_add(0x44), 4)? == 0 {
                return Ok(0);
            }
        }
        if self.read(index, 0x51930, record.wrapping_add(0x1C), 4)? & 8 == 0
            && (self.word(0x51944, 0)? as i32) < 0
            && self.read(index, 0x51954, record.wrapping_add(0x40), 2)? == 1
        {
            if self.read(index, 0x51964, driver_address.wrapping_add(0x4C), 4)? != 1 {
                return Ok(0);
            }
            let address = self.read(index, 0x51974, record.wrapping_add(0x18), 4)?;
            if address == 0 {
                return Ok(0);
            }
            let (_, buffers, streams) = self.table.context.parts_mut();
            let id = streams.current_id(address).map_err(StartError::Stream)?;
            let snapshot = streams.slot(id).map_err(StartError::Stream)?;
            let pointer =
                snapshot
                    .word(0)
                    .map_err(StartError::Stream)?
                    .ok_or(StartError::Payload(CommandStorageError::MissingBytes {
                        pc: 0x51984,
                        address,
                        width: 4,
                        bytes: snapshot
                            .bytes
                            .get(..4)
                            .and_then(|b| b.try_into().ok())
                            .ok_or(StartError::Stream(
                                sound_mode1::StreamError::ForeignAddress { address },
                            ))?,
                    }))?;
            let buffer = if pointer == 0 {
                None
            } else {
                Some(
                    snapshot
                        .buffer
                        .filter(|b| b.guest_address() == pointer)
                        .ok_or(StartError::Table(Error::ForeignPointer {
                            pc: 0x51984,
                            address: pointer,
                        }))?,
                )
            };
            buffers
                .release_4cd80(buffer, |s| {
                    (self.observe)(StartEvent::Stream(sound_mode1::Store {
                        pc: s.pc,
                        address: s.address,
                        width: s.width,
                        value: sound_mode1::StoreValue::Bits(s.value),
                    }))
                })
                .map_err(StartError::Buffer)?;
            streams
                .release_5198c(id, |s| (self.observe)(StartEvent::Stream(s)))
                .map_err(StartError::Stream)?;
            self.store(index, 0x5199C, record.wrapping_add(0x18), 4, 0)?;
            return Ok(0);
        }
        self.pending(0x519A0, 12, 4, record)?;
        if flags & 8 != 0 {
            self.pending(0x519B0, 0, 2, 9)?;
            let volume = self.word(0x519B4, 0x10)?;
            self.pending(0x519CC, 4, 4, volume.min(0x80))?;
            self.queue(index, u32::from(volume <= 0x80))?;
        }
        if flags & 2 != 0 {
            self.pending(0x519F4, 0, 2, 10)?;
            let left = self.word(0x519F8, 0x14)? as i32;
            self.pending(0x51A1C, 4, 4, left.clamp(-128, 127) as u32)?;
            let right = self.word(0x51A20, 0x18)? as i32;
            self.pending(0x51A44, 8, 4, right.clamp(-128, 127) as u32)?;
            self.queue(index, u32::from(right < 128))?;
        }
        if flags & 4 != 0 {
            let raw = descriptor_bytes(
                [self.table.mode1.as_ref(), self.table.master_mode1.as_ref()],
                self.table.zone.as_ref(),
                &self.table.ordinary,
                descriptor_address,
            )
            .and_then(|bytes| bytes.get(4..6))
            .and_then(|b| b.try_into().ok())
            .ok_or(StartError::Table(Error::ForeignPointer {
                pc: 0x51A68,
                address: descriptor_address.wrapping_add(4),
            }))?;
            let pitch = i32::from(i16::from_le_bytes(raw)) as u32;
            let rate = pitch.wrapping_mul(44_100) >> 12;
            let scale = self.word(0x51A94, 0x1C)?;
            self.pending(0x51AAC, 0, 2, 8)?;
            self.pending(0x51AB8, 4, 4, scale.wrapping_mul(rate) >> 12)?;
            self.queue(index, 8)?;
        }
        let current = self.read(index, 0x51AC8, record.wrapping_add(0x1C), 4)?;
        if (current ^ flags) & 0x80000000 != 0 {
            self.store(
                index,
                0x51AE8,
                record.wrapping_add(0x1C),
                4,
                current & 0x7FFFFFFF,
            )?;
            if flags & 0x80000000 != 0 {
                self.store(
                    index,
                    0x51AF0,
                    record.wrapping_add(0x1C),
                    4,
                    current | 0x80000000,
                )?;
            }
            if self.read(index, 0x51AF4, record.wrapping_add(0x40), 2)? == 0 {
                self.pending(0x51B04, 0, 2, 12)?;
                self.queue(index, 12)?;
            }
        }
        Ok(1u32.wrapping_shl(self.read(index, 0x51B1C, record.wrapping_add(0x38), 2)?))
    }
}

// Short immutable borrow of the retained payload. No replacement resource state is created.
fn descriptor_bytes<'a>(
    mode1: [Option<&'a Mode1DescriptorTable>; 2],
    zone: Option<&'a crate::sound_language_resources::LanguageResources>,
    ordinary: &'a [Option<super::OrdinaryBank>],
    address: u32,
) -> Option<&'a [u8]> {
    if let Some(bytes) = mode1
        .into_iter()
        .flatten()
        .find_map(|table| table.descriptor_bytes_at(address))
    {
        return Some(bytes);
    }
    if let Some(bytes) = zone.and_then(|zone| zone.descriptor_bytes_at(address)) {
        return Some(bytes);
    }
    ordinary.iter().flatten().find_map(|bank| {
        let descriptors = bank.descriptors();
        let offset = address.checked_sub(descriptors.address())?;
        if offset % 20 != 0 {
            return None;
        }
        let start = usize::try_from(offset).ok()?;
        descriptors.bytes().get(start..start.checked_add(20)?)
    })
}
