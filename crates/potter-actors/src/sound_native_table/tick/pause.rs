//! Source 50B0C/50BE4 and 52488/524D4 on the same live voices, records, pending payload and queues.
use super::*;
use crate::sound_native_command_mix::{self as mix, WholeOwner};

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> Owner<'_, '_, O, F> {
    fn pause_driver(&mut self, driver: u32, pause: bool) -> Result<(), TickAccessError> {
        let delta = if pause { 0 } else { 0xD8 };
        let context = self.read_bits(0x50B0C + delta, mix::GLOBAL_CONTEXT, 4)?;
        if context == 0 || driver == 0 {
            return Ok(());
        }
        let shared = self.read_bits(0x50B30 + delta, driver.wrapping_add(8), 4)?;
        let special_record = self.read_bits(0x50B38 + delta, shared.wrapping_add(0x40), 4)?;
        if special_record != 0 {
            let flags = self.read_bits(0x50B48 + delta, special_record.wrapping_add(0x1C), 4)?;
            if (flags & 2 != 0) != pause {
                let node = self.read_bits(0x50B5C + delta, special_record.wrapping_add(0x10), 4)?;
                let observer = self.observe;
                mix::set_pitch_4dcb4(self, node, if pause { 0 } else { 0x2B11 }, &mut |s| {
                    (observer.borrow_mut())(TickEvent::Payload(s))
                })
                .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?;
                let flags =
                    self.read_bits(0x50B68 + delta, special_record.wrapping_add(0x1C), 4)?;
                self.pause_store(
                    0x50B74 + delta,
                    special_record.wrapping_add(0x1C),
                    if pause { flags | 2 } else { flags & !2 },
                )?;
            }
        }
        let context = self.read_bits(0x50B78 + delta, mix::GLOBAL_CONTEXT, 4)?;
        let flags = self.read_bits(0x50B80 + delta, context.wrapping_add(0x90), 4)?;
        self.pause_store(
            0x50B8C + delta,
            context.wrapping_add(0x90),
            if pause { flags | 2 } else { flags & !2 },
        )?;
        let store = self
            .table
            .pending
            .store(0x50B94 + delta, 0, 2, if pause { 6 } else { 7 })
            .map_err(TickAccessError::Payload)?;
        (self.observe.borrow_mut())(TickEvent::Payload(store));
        let mut record = self.read_bits(0x50B98 + delta, driver.wrapping_add(0x18), 4)?;
        let mut visited = std::collections::BTreeSet::new();
        while record != 0 {
            if !visited.insert(record) {
                return Err(TickAccessError::PauseCycle {
                    pc: 0x50BBC + delta,
                    address: record,
                });
            }
            let store = self
                .table
                .pending
                .store(0x50BB0 + delta, 12, 4, record)
                .map_err(TickAccessError::Payload)?;
            (self.observe.borrow_mut())(TickEvent::Payload(store));
            let index = self.driver_index(0x50BB4 + delta, driver)?;
            let Some(Construction::Complete(driver)) = self.table.attempts.get_mut(index) else {
                return Err(TickAccessError::Payload(
                    CommandStorageError::ForeignAddress {
                        pc: 0x50BB4 + delta,
                        address: driver,
                    },
                ));
            };
            let observer = self.observe;
            driver
                .insert_pending(
                    self.table.context.core(),
                    &self.table.pending,
                    0,
                    record,
                    &mut |s| (observer.borrow_mut())(TickEvent::Payload(s)),
                )
                .map_err(TickAccessError::Driver)?;
            record = self.read_bits(0x50BBC + delta, record, 4)?;
        }
        Ok(())
    }
    fn pause_store(&mut self, pc: u32, address: u32, value: u32) -> Result<(), TickAccessError> {
        let s = self.store_bits(pc, address, 4, value)?;
        (self.observe.borrow_mut())(TickEvent::Payload(s));
        Ok(())
    }
}
impl LiveTable {
    pub(crate) fn pause_drivers<O: FnMut(sdk::Event)>(
        &mut self,
        hardware: TickHardware<'_, O>,
        pause: bool,
        mut observe: impl FnMut(TickEvent),
    ) -> Result<(), TickAccessError> {
        self.check_hardware_owners(hardware.platform, hardware.voices)
            .map_err(|e| TickAccessError::Hardware(Box::new(e)))?;
        let observer = RefCell::new(&mut observe);
        let mut owner = Owner {
            table: self,
            world: hardware.world,
            platform: hardware.platform,
            voices: hardware.voices,
            reservation: hardware.reservation,
            handlers: hardware.handlers,
            mode1: hardware.mode1,
            limits: source::Limits::default(),
            io_budget: 0,
            observe: &observer,
        };
        let result = (|| {
            for index in 0..3 {
                let pc = if pause { 0x524A4 } else { 0x524F0 };
                let driver = owner
                    .table
                    .resource_word(pc, 0x7D9F4 + index * 4)
                    .map_err(|e| TickAccessError::ResourceTable(Box::new(e)))?;
                owner.pause_driver(driver, pause)?;
            }
            Ok(())
        })();
        owner.table.ordinary_terminal |= result.is_err();
        result
    }
}

impl LiveTable {
    pub(crate) fn select_special<O: FnMut(sdk::Event)>(
        &mut self,
        hardware: TickHardware<'_, O>,
        selector: u32,
        resume: bool,
        mut observe: impl FnMut(TickEvent),
    ) -> Result<(), TickAccessError> {
        self.check_hardware_owners(hardware.platform, hardware.voices)
            .map_err(|e| TickAccessError::Hardware(Box::new(e)))?;
        let observer = RefCell::new(&mut observe);
        let mut owner = Owner {
            table: self,
            world: hardware.world,
            platform: hardware.platform,
            voices: hardware.voices,
            reservation: hardware.reservation,
            handlers: hardware.handlers,
            mode1: hardware.mode1,
            limits: source::Limits::default(),
            io_budget: 0,
            observe: &observer,
        };
        let driver = owner
            .table
            .resource_word(0x52B64, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
            .map_err(|e| TickAccessError::ResourceTable(Box::new(e)))?;
        if owner.read_bits(0x50A58, mix::GLOBAL_CONTEXT, 4)? == 0 || driver == 0 {
            return Ok(());
        }
        let shared = owner.read_bits(0x50A74, driver + 8, 4)?;
        let record = owner.read_bits(0x50A7C, shared + 0x40, 4)?;
        if record == 0 {
            return Ok(());
        }
        let pc = if resume { 0x50A90 } else { 0x50AC8 };
        let flags = owner.read_bits(pc, record + 0x1C, 4)?;
        if (flags & 2 != 0) == resume {
            let node = owner.read_bits(if resume { 0x50AA4 } else { 0x50ADC }, record + 0x10, 4)?;
            mix::set_pitch_4dcb4(
                &mut owner,
                node,
                if resume { 0x2B11 } else { 0 },
                &mut |s| (observer.borrow_mut())(TickEvent::Payload(s)),
            )
            .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?;
            let flags =
                owner.read_bits(if resume { 0x50AB0 } else { 0x50AE8 }, record + 0x1C, 4)?;
            owner.pause_store(
                0x50AF4,
                record + 0x1C,
                if resume { flags & !2 } else { flags | 2 },
            )?;
        }
        Ok(())
    }
}
