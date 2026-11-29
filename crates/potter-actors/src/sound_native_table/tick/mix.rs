//! Command 8/9 borrow the live driver/current, record, resource, context and voice owners.
use super::*;
use crate::sound_native_command_mix as mix;
use crate::sound_native_voice_stop::WholeOwner as StopOwner;

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> mix::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        if address == mix::GLOBAL_CONTEXT && width == 4 {
            return Ok(self.table.context.core().global_context());
        }
        for attempt in &self.table.attempts {
            let Construction::Complete(driver) = attempt else {
                continue;
            };
            if address.wrapping_sub(driver.address()) < 0x64 {
                driver
                    .check_context(self.table.context.core())
                    .map_err(TickAccessError::Driver)?;
                let current = driver.address().wrapping_add(0x3C);
                if address.wrapping_sub(current) < 0x10 {
                    return read_resource(driver.current().bytes(), pc, current, address, width)
                        .map_err(TickAccessError::Payload);
                }
                return driver
                    .read_payload_bits(pc, address, width)
                    .map_err(TickAccessError::Payload);
            }
        }
        // These are the actual acquired stream slots, not a semantic streaming mirror.
        let streams = self.table.context.streams();
        let relative = address.wrapping_sub(streams.array_base());
        let stride = crate::sound_mode1::STREAM_SLOT_STRIDE;
        if relative / stride < streams.count() {
            let base = address.wrapping_sub(relative % stride);
            return crate::sound_native_stream_tick::Owner::stream_bits(
                self,
                pc,
                base,
                relative % stride,
                width,
            );
        }
        for table in [self.table.mode1.as_ref(), self.table.master_mode1.as_ref()]
            .into_iter()
            .flatten()
        {
            let relative = address.wrapping_sub(table.descriptor_guest_base());
            if relative / 16 < table.count() {
                let index = i16::try_from(relative / 16).map_err(|_| {
                    TickAccessError::Payload(CommandStorageError::ForeignAddress { pc, address })
                })?;
                let descriptor = table.select(index).map_err(TickAccessError::Resource)?;
                let bytes = descriptor.bytes().map(Some);
                return read_resource(&bytes, pc, descriptor.guest_address(), address, width)
                    .map_err(TickAccessError::Payload);
            }
        }
        if let Some(zone) = &self.table.zone
            && zone.contains_descriptor_address(address)
        {
            return zone
                .descriptor_bits(pc, address, width)
                .map_err(TickAccessError::LanguageResource);
        }
        for bank in self.table.ordinary.iter().flatten() {
            let descriptors = bank.descriptors();
            let offset = address.wrapping_sub(descriptors.address()) as usize;
            if offset < descriptors.bytes().len() {
                if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
                    return Err(TickAccessError::Payload(
                        CommandStorageError::UnalignedAddress { pc, address, width },
                    ));
                }
                let bytes = descriptors
                    .bytes()
                    .get(offset..offset.saturating_add(usize::from(width)))
                    .ok_or(TickAccessError::Payload(
                        CommandStorageError::ForeignAddress { pc, address },
                    ))?;
                let mut value = 0u32;
                for (byte, shift) in bytes.iter().zip((0..32).step_by(8)) {
                    value |= u32::from(*byte) << shift;
                }
                return Ok(value);
            }
        }
        if self
            .mode1
            .record()
            .is_some_and(|r| address.wrapping_sub(r.address()) < 0x4C)
        {
            return self
                .mode1
                .special_record_bits(pc, address, width)
                .map_err(TickAccessError::Payload);
        }
        if let Some(world) = self.world.as_deref() {
            if address
                .checked_sub(world.guest.dpsx_base)
                .is_some_and(|r| (r as usize) < world.dpsx.len())
            {
                let source = super::super::DpsxMapping {
                    base: world.guest.dpsx_base,
                    source: &world.dpsx,
                    writes: &world.dpsx_state,
                };
                return source.bits(address, width).ok_or(TickAccessError::Payload(
                    CommandStorageError::ForeignAddress { pc, address },
                ));
            }
            if (0x7D950..0x7D9E4).contains(&address) && width == 4 {
                let raw = world
                    .exe
                    .bytes_at(address, 4)
                    .map_err(crate::ActorError::from)
                    .map_err(TickAccessError::World)?;
                let bytes = raw.try_into().map_err(|_| {
                    TickAccessError::Payload(CommandStorageError::ForeignAddress { pc, address })
                })?;
                return Ok(u32::from_le_bytes(bytes));
            }
        }
        StopOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if let Some(base) = self
            .table
            .attempts
            .iter()
            .find_map(|attempt| match attempt {
                Construction::Complete(driver) if address.wrapping_sub(driver.address()) < 0x64 => {
                    Some(driver.address())
                }
                _ => None,
            })
        {
            let current = base.wrapping_add(0x3C);
            if address.wrapping_sub(current) < 0x10 {
                return crate::sound_native_stream_tick::Owner::store_current(
                    self,
                    pc,
                    base,
                    current,
                    address.wrapping_sub(current),
                    width,
                    value,
                );
            }
            let (driver, context) = self.driver(pc, base)?;
            return driver
                .payload_access(context)
                .map_err(TickAccessError::Driver)?
                .store(pc, address, width, value)
                .map_err(TickAccessError::Payload);
        }
        let streams = self.table.context.streams();
        let relative = address.wrapping_sub(streams.array_base());
        let stride = crate::sound_mode1::STREAM_SLOT_STRIDE;
        if relative / stride < streams.count() {
            let base = address.wrapping_sub(relative % stride);
            return crate::sound_native_stream_tick::Owner::store_stream(
                self,
                pc,
                base,
                relative % stride,
                width,
                value,
            );
        }
        if self
            .mode1
            .record()
            .is_some_and(|r| address.wrapping_sub(r.address()) < 0x4C)
        {
            return self
                .mode1
                .store_special_record_bits(pc, address, width, value)
                .map_err(TickAccessError::Payload);
        }
        StopOwner::store_bits(self, pc, address, width, value)
    }
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> Owner<'_, '_, O, F> {
    pub(super) fn command_mix(
        &mut self,
        address: u32,
        driver: u32,
        command: u32,
    ) -> Result<(), TickAccessError> {
        let observe = self.observe;
        let mut stores = |store| (observe.borrow_mut())(TickEvent::Payload(store));
        let result = match address {
            0x4E354 => mix::command8_4e354(self, driver, command, &mut stores),
            0x4E5AC => crate::sound_native_command_balance::command10_4e5ac(
                self,
                driver,
                command,
                &mut stores,
            ),
            0x4E85C => mix::command6_4e85c(self, driver, command, &mut stores),
            0x4E928 => mix::command7_4e928(self, driver, command, &mut stores),
            _ => mix::command9_4e3f8(self, driver, command, &mut stores),
        };
        result.map_err(|error| TickAccessError::CommandMix(Box::new(error)))
    }
}
