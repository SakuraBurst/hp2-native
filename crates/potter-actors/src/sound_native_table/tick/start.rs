//! Stream start/refill borrow the same physical context, voices, command and CD storage.
use super::*;
use crate::sound_native_command_mix::WholeOwner as RawOwner;
use crate::sound_native_stream_play as play;
use crate::sound_native_stream_read as refill;
use crate::sound_native_stream_start as start;
use crate::sound_native_stream_tick as flow;
use crate::sound_native_stream_transfer as transfer;
use crate::sound_native_voice_start as voice;
use crate::sound_native_voice_stop as stop;

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> Owner<'_, '_, O, F> {
    pub(super) fn command_stream(
        &mut self,
        target: u32,
        driver: u32,
        command: u32,
    ) -> Result<(), TickAccessError> {
        let observer = self.observe;
        let mut observe = |s| (observer.borrow_mut())(TickEvent::Payload(s));
        match target {
            0x4F8C0 => play::stream_play_4f8c0(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::StreamPlay(Box::new(e))),
            0x4F490 => start::stream_start_4f490(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::StreamStart(Box::new(e))),
            0x4F308 => self.refill(driver, command, &mut observe),
            0x4F2AC => flow::release_4f2ac(self, driver, command, observe)
                .map_err(|e| TickAccessError::StreamTick(Box::new(e))),
            _ => Err(TickAccessError::Unsupported {
                pc: 0x4FE34,
                address: target,
            }),
        }
    }
    fn refill(
        &mut self,
        driver: u32,
        command: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), TickAccessError> {
        refill::refill_4f308(self, driver, command, self.io_budget, observe)
            .map_err(|e| TickAccessError::StreamRead(Box::new(e)))
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> play::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        RawOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        pc: u32,
        call: play::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        match call {
            play::Call::Driver4F6AC { driver, record } => {
                transfer::source_stream_transfer(self, driver, record, self.io_budget, observe)
                    .map_err(|e| TickAccessError::StreamTransfer(Box::new(e)))
            }
            play::Call::VoiceKey4DBC0 { context, voice } => {
                play::voice_key_4dbc0(self, context, voice, observe)
                    .map_err(|e| TickAccessError::StreamPlay(Box::new(e)))
            }
            play::Call::Requeue4D418 {
                queue,
                current,
                delay,
                entry_v0,
            } => flow::Owner::requeue_current(
                self,
                pc,
                flow::Call::Requeue4D418 {
                    driver: queue.wrapping_sub(0x20),
                    command: current,
                    delay,
                    entry_v0,
                },
                observe,
            ),
        }
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> transfer::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        RawOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        pc: u32,
        call: transfer::Call,
        _: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        let transfer::Call::Transfer4C948 {
            context,
            stream,
            source,
            destination,
            stack_10,
        } = call;
        self.check_context(pc, context)?;
        let (owner, loader) = self
            .table
            .cd_parts_mut()
            .ok_or(TickAccessError::Machine(machine::Error::Lifecycle))?;
        // The actual Machine records nested transfer, interrupt, descriptor and hardware events.
        // Reusing its existing queue owner avoids a second stream/DMA state or completion input.
        self.platform
            .io_operation(
                owner,
                loader,
                self.voices,
                self.io_budget,
                machine::IoCall::Transfer {
                    pc,
                    context,
                    input: crate::sound_transfer::Input {
                        chunk: stream,
                        source,
                        destination,
                        bytes: stack_10,
                    },
                },
            )
            .map(|_| ())
            .map_err(TickAccessError::Machine)
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> voice::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        RawOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        pc: u32,
        call: voice::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        let call = match call {
            voice::Call::Unlink4D2A8 { voice } => stop::Call::Unlink4D2A8 { voice },
            voice::Call::Insert4D280 { voice, tail } => stop::Call::Insert4D280 { voice, tail },
            voice::Call::Status664CC { index } => {
                return self
                    .platform
                    .live_voice_status(index)
                    .map(u32::from)
                    .map_err(TickAccessError::Sdk);
            }
        };
        stop::WholeOwner::call(self, pc, call, observe)?;
        // The source caller does not consume either list helper's return register.
        Ok(0)
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> voice::PriorityOwner for Owner<'_, '_, O, F> {
    fn store_priority(
        &mut self,
        pc: u32,
        record: u32,
        priority: Option<u8>,
    ) -> Result<Store, Self::Error> {
        let (driver, core) = self.record_driver(pc, record)?;
        driver
            .payload_access(core)
            .map_err(TickAccessError::Driver)?
            .copy_record_byte(pc, record.wrapping_add(0x3C), priority)
            .map_err(TickAccessError::Payload)
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> start::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn priority_byte(&mut self, pc: u32, record: u32) -> Result<Option<u8>, Self::Error> {
        let (driver, core) = self.record_driver(pc, record)?;
        driver
            .check_context(core)
            .map_err(TickAccessError::Driver)?;
        driver
            .records()
            .iter()
            .find(|r| r.address() == record)
            .and_then(|r| r.bytes().get(0x3C))
            .copied()
            .ok_or(TickAccessError::Payload(
                CommandStorageError::ForeignAddress {
                    pc,
                    address: record.wrapping_add(0x3C),
                },
            ))
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        RawOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        pc: u32,
        call: start::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        match call {
            start::Call::Allocate4DA5C {
                context,
                record,
                channel,
                selector,
            } => {
                return voice::allocate_with_priority_4da5c(
                    self, context, record, channel, selector, observe,
                )
                .map_err(|e| TickAccessError::VoiceStart(Box::new(e)));
            }
            start::Call::Release4F2AC { driver, command } => {
                flow::release_4f2ac(self, driver, command, observe)
                    .map_err(|e| TickAccessError::StreamTick(Box::new(e)))?;
            }
            start::Call::Command5_4F308 { driver, command } => {
                self.refill(driver, command, observe)?
            }
            start::Call::Command9_4E3F8 {
                driver, command, ..
            } => {
                crate::sound_native_command_mix::command9_4e3f8(self, driver, command, observe)
                    .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?;
            }
            start::Call::Command8_4E354 {
                driver, command, ..
            } => {
                crate::sound_native_command_mix::command8_4e354(self, driver, command, observe)
                    .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?;
            }
            start::Call::LoopTarget4DD2C { voice, target } => {
                stop::set_loop_target_4dd2c(self, voice, target, observe)
                    .map_err(|e| TickAccessError::VoiceStop(Box::new(e)))?;
            }
            start::Call::LoopPoint4DCFC { voice, target } => {
                voice::set_sample_data_4dcfc(self, voice, target, observe)
                    .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?;
            }
            start::Call::Voice4DD5C { voice } => {
                voice::set_voice_flags_4dd5c(self, voice, 0x1F1F, 0x1FC8, observe)
                    .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?;
            }
            start::Call::Voice4DDB0 {
                context,
                voice,
                argument,
            } => {
                voice::update_stream_mask_4ddb0(self, context, voice, argument, observe)
                    .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?;
            }
            start::Call::Requeue4D418 {
                queue,
                command,
                delay,
                entry_v0,
            } => {
                flow::Owner::requeue_current(
                    self,
                    pc,
                    flow::Call::Requeue4D418 {
                        driver: queue.wrapping_sub(0x20),
                        command,
                        delay,
                        entry_v0,
                    },
                    observe,
                )?;
            }
        }
        // Only Allocate4DA5C has a consumed return. Other callees completed their real effects.
        Ok(0)
    }
}

impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> refill::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        RawOwner::store_bits(self, pc, address, width, value)
    }
    fn call(
        &mut self,
        pc: u32,
        call: refill::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        match call {
            refill::Call::Requeue4D418 {
                entered_v0,
                driver,
                current,
                delay,
            } => flow::Owner::requeue_current(
                self,
                pc,
                flow::Call::Requeue4D418 {
                    driver,
                    command: current,
                    delay,
                    entry_v0: entered_v0,
                },
                observe,
            ),
            refill::Call::Read4D1C8 {
                stream,
                position,
                ring_offset,
                bytes,
            } => {
                let (owner, loader) = self
                    .table
                    .cd_parts_mut()
                    .ok_or(TickAccessError::Machine(machine::Error::Lifecycle))?;
                self.platform
                    .cd_call(
                        owner,
                        loader,
                        machine::CdCall::Request {
                            descriptor: stream,
                            input: crate::sound_read_request::ReadInput {
                                file_position: position,
                                offset: ring_offset,
                                bytes,
                            },
                        },
                        self.io_budget,
                    )
                    .map(|_| ())
                    .map_err(TickAccessError::Machine)
            }
        }
    }
}
