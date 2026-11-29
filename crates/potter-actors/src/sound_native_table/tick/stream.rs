//! Actual raw owners used by the stateless mode-1 heartbeat and release helpers.
use super::*;
use crate::sound_native_stream_tick as flow;
impl<O, F> Owner<'_, '_, O, F> {
    pub(super) fn record_driver(
        &mut self,
        pc: u32,
        record: u32,
    ) -> Result<(&mut Driver, &ContextInitState), TickAccessError> {
        let d = self
            .table
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d) if d.records().iter().any(|r| r.address() == record) => {
                    Some(d)
                }
                _ => None,
            })
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: record,
                },
            ))?;
        Ok((d, self.table.context.core()))
    }
}
fn before(
    bytes: &[Option<u8>],
    pc: u32,
    base: u32,
    offset: u32,
    width: u8,
) -> Result<[Option<u8>; 4], TickAccessError> {
    let address = base.wrapping_add(offset);
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(TickAccessError::Payload(
            CommandStorageError::InvalidOffset { pc, address, width },
        ));
    }
    let bytes = bytes
        .get(offset as usize..(offset as usize).saturating_add(usize::from(width)))
        .ok_or(TickAccessError::Payload(
            CommandStorageError::InvalidOffset { pc, address, width },
        ))?;
    let mut result = [None; 4];
    for (out, input) in result.iter_mut().zip(bytes) {
        *out = *input;
    }
    Ok(result)
}
fn after(value: u32, width: u8) -> [Option<u8>; 4] {
    let mut result = [None; 4];
    for (out, input) in result
        .iter_mut()
        .take(usize::from(width))
        .zip(value.to_le_bytes())
    {
        *out = Some(input);
    }
    result
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> flow::Owner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn record_count(&self, driver: u32) -> usize {
        self.table
            .attempts
            .iter()
            .find_map(|a| match a {
                Construction::Complete(d) if d.address() == driver => Some(d.records().len()),
                _ => None,
            })
            .unwrap_or(0)
    }
    fn global_context(&mut self, _: u32) -> Result<u32, Self::Error> {
        Ok(self.table.context.core().global_context())
    }
    fn driver_bits(
        &mut self,
        pc: u32,
        driver: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        let (d, core) = self.driver(pc, driver)?;
        d.check_context(core).map_err(TickAccessError::Driver)?;
        d.read_payload_bits(pc, driver.wrapping_add(offset), width)
            .map_err(TickAccessError::Payload)
    }
    fn record_bits(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        let (d, core) = self.record_driver(pc, record)?;
        d.check_context(core).map_err(TickAccessError::Driver)?;
        d.read_payload_bits(pc, record.wrapping_add(offset), width)
            .map_err(TickAccessError::Payload)
    }
    fn current_bits(
        &mut self,
        pc: u32,
        driver: u32,
        command: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        if command != driver.wrapping_add(0x3C) {
            return Err(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: command,
                },
            ));
        }
        let (d, core) = self.driver(pc, driver)?;
        d.check_context(core).map_err(TickAccessError::Driver)?;
        read_resource(
            d.current().bytes(),
            pc,
            command,
            command.wrapping_add(offset),
            width,
        )
        .map_err(TickAccessError::Payload)
    }
    fn context_bits(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        if width != 4 {
            return Err(TickAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: context.wrapping_add(offset),
                    width,
                },
            ));
        }
        source::Owner::context_word(self, pc, context, offset)
    }
    fn private_bits(
        &mut self,
        pc: u32,
        driver: u32,
        private: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        if width != 4 {
            return Err(TickAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: private.wrapping_add(offset),
                    width,
                },
            ));
        }
        self.mode1
            .private_bits(driver, private, pc, offset)
            .map_err(TickAccessError::Payload)
    }
    fn voice_bits(
        &mut self,
        pc: u32,
        voice: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        let node = self
            .voices
            .voices()
            .iter()
            .find(|v| v.guest_base() == voice)
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address: voice },
            ))?;
        read_resource(node.bytes(), pc, voice, voice.wrapping_add(offset), width)
            .map_err(TickAccessError::Payload)
    }
    fn stream_bits(
        &mut self,
        pc: u32,
        stream: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        let owner = self.table.context.streams();
        let id = owner.current_id(stream).map_err(TickAccessError::Stream)?;
        let slot = owner.slot(id).map_err(TickAccessError::Stream)?;
        read_resource(&slot.bytes, pc, stream, stream.wrapping_add(offset), width)
            .map_err(TickAccessError::Payload)
    }
    fn store_current(
        &mut self,
        pc: u32,
        driver: u32,
        command: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if command != driver.wrapping_add(0x3C) {
            return Err(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: command,
                },
            ));
        }
        let (d, core) = self.driver(pc, driver)?;
        d.store_current_bits(core, pc, offset, width, value)
            .map_err(TickAccessError::Driver)
    }
    fn store_record(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        let (d, core) = self.record_driver(pc, record)?;
        d.payload_access(core)
            .map_err(TickAccessError::Driver)?
            .store(pc, record.wrapping_add(offset), width, value)
            .map_err(TickAccessError::Payload)
    }
    fn store_context(
        &mut self,
        pc: u32,
        context: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        self.check_context(pc, context)?;
        if width != 4 {
            return Err(TickAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: context.wrapping_add(offset),
                    width,
                },
            ));
        }
        let previous = before(
            self.table.context.core().context().bytes(),
            pc,
            context,
            offset,
            width,
        )?;
        self.table
            .context
            .store_core_word(pc, offset, value, &mut |_| {})
            .map_err(TickAccessError::Context)?;
        Ok(Store {
            pc,
            address: context.wrapping_add(offset),
            width,
            before: previous,
            after: after(value, width),
        })
    }
    fn store_private(
        &mut self,
        pc: u32,
        driver: u32,
        private: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if width != 4 {
            return Err(TickAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: private.wrapping_add(offset),
                    width,
                },
            ));
        }
        self.mode1
            .store_private_bits(driver, private, pc, offset, value)
            .map_err(TickAccessError::Payload)
    }
    fn store_stream(
        &mut self,
        pc: u32,
        stream: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if width != 4 {
            return Err(TickAccessError::Payload(
                CommandStorageError::InvalidOffset {
                    pc,
                    address: stream.wrapping_add(offset),
                    width,
                },
            ));
        }
        let owner = self.table.context.parts_mut().2;
        let id = owner.current_id(stream).map_err(TickAccessError::Stream)?;
        let slot = owner.slot(id).map_err(TickAccessError::Stream)?;
        let previous = before(&slot.bytes, pc, stream, offset, width)?;
        owner
            .store_at_address(stream, offset, value)
            .map_err(TickAccessError::Stream)?;
        if offset == 8 && value == 0 {
            owner.retire_cleared(id).map_err(TickAccessError::Stream)?;
        }
        Ok(Store {
            pc,
            address: stream.wrapping_add(offset),
            width,
            before: previous,
            after: after(value, width),
        })
    }
    fn requeue_current_value(
        &mut self,
        pc: u32,
        call: flow::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        let flow::Call::Requeue4D418 {
            driver,
            command,
            delay,
            entry_v0,
        } = call
        else {
            return Err(TickAccessError::Unsupported {
                pc,
                address: 0x4D418,
            });
        };
        if command != driver.wrapping_add(0x3C) {
            return Err(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: command,
                },
            ));
        }
        let (d, core) = self.driver(pc, driver)?;
        d.requeue_current(core, delay, entry_v0, observe)
            .map(|outcome| match outcome {
                crate::sound_command_storage::InsertOutcome::Inserted { old_insertion_link } => {
                    old_insertion_link
                }
                crate::sound_command_storage::InsertOutcome::Full { inherited_v0 } => inherited_v0,
            })
            .map_err(TickAccessError::Driver)
    }
    fn call(
        &mut self,
        pc: u32,
        call: flow::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        let address = match call {
            flow::Call::Remove4D4F8 { queue, record } => {
                let (d, core) = self.driver(pc, queue.wrapping_sub(0x20))?;
                return d
                    .remove_commands(core, record, observe)
                    .map_err(TickAccessError::Driver);
            }
            flow::Call::Voice4DC04 { context, voice } => {
                return crate::sound_native_voice_stop::stop_voice_4dc04(
                    self, context, voice, observe,
                )
                .map_err(|e| TickAccessError::VoiceStop(Box::new(e)));
            }
            flow::Call::Recycle4DB1C { context, record } => {
                return crate::sound_native_voice_stop::recycle_record_4db1c(
                    self, context, record, observe,
                )
                .map_err(|e| TickAccessError::VoiceStop(Box::new(e)));
            }
            flow::Call::Requeue4D418 { .. } => 0x4D418,
            flow::Call::Release4CD80 { .. } => 0x4CD80,
        };
        Err(TickAccessError::Unsupported { pc, address })
    }
    fn release_buffer(
        &mut self,
        pc: u32,
        call: flow::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        let flow::Call::Release4CD80 { stream, buffer } = call else {
            return Err(TickAccessError::Unsupported {
                pc,
                address: 0x4CD80,
            });
        };
        let id = if buffer == 0 || self.table.context.buffers().mode() != 1 {
            None
        } else {
            let owner = self.table.context.streams();
            let slot = owner
                .slot(owner.current_id(stream).map_err(TickAccessError::Stream)?)
                .map_err(TickAccessError::Stream)?;
            Some(
                slot.buffer
                    .filter(|id| id.guest_address() == buffer)
                    .ok_or(TickAccessError::Payload(
                        CommandStorageError::ForeignAddress {
                            pc,
                            address: buffer,
                        },
                    ))?,
            )
        };
        let old = if let Some(id) = id {
            [
                self.table
                    .context
                    .buffers()
                    .word_at_address(id.guest_address(), 4)
                    .map_err(TickAccessError::Buffer)?,
                self.table
                    .context
                    .buffers()
                    .word_at_address(id.guest_address(), 0x20)
                    .map_err(TickAccessError::Buffer)?,
            ]
        } else {
            [None; 2]
        };
        self.table
            .context
            .release_buffer(id, |s| {
                let index = usize::from(s.pc == 0x4CDA4);
                let previous = old
                    .get(index)
                    .copied()
                    .flatten()
                    .map(|v| v.to_le_bytes().map(Some))
                    .unwrap_or([None; 4]);
                observe(Store {
                    pc: s.pc,
                    address: s.address,
                    width: s.width,
                    before: previous,
                    after: after(s.value, s.width),
                });
            })
            .map(|_| ())
            .map_err(TickAccessError::Buffer)
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> crate::sound_native_voice_stop::WholeOwner
    for Owner<'_, '_, O, F>
{
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        let context = self.table.context.core().global_context();
        let offset = address.wrapping_sub(context);
        if offset < 0x170 {
            return flow::Owner::context_bits(self, pc, context, offset, width);
        }
        if let Some(node) = self
            .voices
            .voices()
            .iter()
            .find(|v| address.wrapping_sub(v.guest_base()) < 0x54)
        {
            return read_resource(node.bytes(), pc, node.guest_base(), address, width)
                .map_err(TickAccessError::Payload);
        }
        let d = self
            .table
            .attempts
            .iter()
            .find_map(|a| match a {
                Construction::Complete(d)
                    if d.records()
                        .iter()
                        .any(|r| address.wrapping_sub(r.address()) < 0x4C) =>
                {
                    Some(d)
                }
                _ => None,
            })
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ))?;
        d.check_context(self.table.context.core())
            .map_err(TickAccessError::Driver)?;
        d.read_payload_bits(pc, address, width)
            .map_err(TickAccessError::Payload)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        let context = self.table.context.core().global_context();
        let offset = address.wrapping_sub(context);
        if offset < 0x170 {
            return flow::Owner::store_context(self, pc, context, offset, width, value);
        }
        if let Some((index, node)) = self
            .voices
            .voices()
            .iter()
            .enumerate()
            .find(|(_, v)| address.wrapping_sub(v.guest_base()) < 0x54)
        {
            let base = node.guest_base();
            let offset = address.wrapping_sub(base);
            let previous = before(node.bytes(), pc, base, offset, width)?;
            self.voices
                .store_voice_bits(index, pc, offset, width, value, &mut |_| {})
                .map_err(TickAccessError::Voice)?;
            return Ok(Store {
                pc,
                address,
                width,
                before: previous,
                after: after(value, width),
            });
        }
        let d = self
            .table
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d)
                    if d.records()
                        .iter()
                        .any(|r| address.wrapping_sub(r.address()) < 0x4C) =>
                {
                    Some(d)
                }
                _ => None,
            })
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress { pc, address },
            ))?;
        d.payload_access(self.table.context.core())
            .map_err(TickAccessError::Driver)?
            .store(pc, address, width, value)
            .map_err(TickAccessError::Payload)
    }
    fn call(
        &mut self,
        _pc: u32,
        call: crate::sound_native_voice_stop::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        use crate::sound_native_voice_stop::Call;
        let mut owner = StopList {
            owner: self,
            observe,
        };
        match call {
            Call::Unlink4D2A8 { voice } => crate::sound_native_list::remove(&mut owner, voice),
            Call::Insert4D280 { voice, tail } => {
                crate::sound_native_list::insert(&mut owner, voice, tail)
            }
        }
    }
}
struct StopList<'a, O> {
    owner: &'a mut O,
    observe: &'a mut dyn FnMut(Store),
}
impl<O: crate::sound_native_voice_stop::WholeOwner> crate::sound_native_list::Owner
    for StopList<'_, O>
{
    type Error = O::Error;
    fn read(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.owner.read_bits(pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error> {
        let store = self.owner.store_bits(pc, address, 4, value)?;
        (self.observe)(store);
        Ok(())
    }
}
