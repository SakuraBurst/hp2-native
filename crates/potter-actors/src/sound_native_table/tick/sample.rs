//! Ordinary sample handlers use the same raw records, voices, context and command queue.
use super::*;
use crate::sound_native_command_mix::{self as mix, WholeOwner as RawOwner};
use crate::sound_native_sample_start as sample;
use crate::sound_native_stream_play as play;
use crate::sound_native_stream_start as stream;
use crate::sound_native_stream_tick as flow;
use crate::sound_native_voice_start as voice;
use crate::sound_native_voice_stop as stop;
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> Owner<'_, '_, O, F> {
    pub(super) fn command_sample(
        &mut self,
        target: u32,
        driver: u32,
        command: u32,
    ) -> Result<(), TickAccessError> {
        let observer = self.observe;
        let mut observe = |s| (observer.borrow_mut())(TickEvent::Payload(s));
        match target {
            0x4EDF0 => sample::group_stop_4edf0(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4F078 => sample::group_start_4f078(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4EEB8 => sample::group_play_4eeb8(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4F148 => sample::group_complete_4f148(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4E06C => sample::sample_start_4e06c(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4E9F4 => sample::sample_toggle_4e9f4(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4E2E0 => sample::sample_complete_4e2e0(self, driver, command, &mut observe)
                .map_err(|e| TickAccessError::SampleStart(Box::new(e))),
            0x4DF84 => flow::stop_4df84(self, driver, command, observe)
                .map_err(|e| TickAccessError::StreamTick(Box::new(e))),
            _ => Err(TickAccessError::Unsupported {
                pc: 0x4F278,
                address: target,
            }),
        }
    }
}
impl<O: FnMut(sdk::Event), F: FnMut(TickEvent)> sample::WholeOwner for Owner<'_, '_, O, F> {
    type Error = TickAccessError;
    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        RawOwner::read_bits(self, pc, address, width)
    }
    fn priority_byte(&mut self, pc: u32, record: u32) -> Result<Option<u8>, Self::Error> {
        stream::WholeOwner::priority_byte(self, pc, record)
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
        call: sample::Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, Self::Error> {
        match call {
            sample::Call::Random62B7C => {
                let world = self
                    .world
                    .as_deref_mut()
                    .ok_or(TickAccessError::Unsupported {
                        pc,
                        address: 0x62B7C,
                    })?;
                return Ok(world.rand_at(pc.wrapping_add(8)));
            }
            sample::Call::Allocate4DA5C {
                context,
                record,
                channel,
                priority,
            } => {
                return voice::allocate_with_priority_4da5c(
                    self, context, record, channel, priority, observe,
                )
                .map_err(|e| TickAccessError::VoiceStart(Box::new(e)));
            }
            sample::Call::Volume4E3F8 {
                driver, command, ..
            } => mix::command9_4e3f8(self, driver, command, observe)
                .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?,
            sample::Call::Pitch4E354 {
                driver, command, ..
            } => mix::command8_4e354(self, driver, command, observe)
                .map_err(|e| TickAccessError::CommandMix(Box::new(e)))?,
            sample::Call::LoopTarget4DD2C { voice, target } => {
                stop::set_loop_target_4dd2c(self, voice, target, observe)
                    .map_err(|e| TickAccessError::VoiceStop(Box::new(e)))?
            }
            sample::Call::LoopPoint4DCFC { voice, sample_data } => {
                voice::set_sample_data_4dcfc(self, voice, sample_data, observe)
                    .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?
            }
            sample::Call::VoiceFlags4DD5C {
                voice,
                flags_4e,
                flags_50,
            } => voice::set_voice_flags_4dd5c(self, voice, flags_4e, flags_50, observe)
                .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?,
            sample::Call::StreamMask4DDB0 {
                context,
                voice,
                enabled,
            } => voice::update_stream_mask_4ddb0(self, context, voice, enabled, observe)
                .map_err(|e| TickAccessError::VoiceStart(Box::new(e)))?,
            sample::Call::VoiceKey4DBC0 { context, voice } => {
                play::voice_key_4dbc0(self, context, voice, observe)
                    .map_err(|e| TickAccessError::StreamPlay(Box::new(e)))?
            }
            sample::Call::StopVoice4DC04 { context, voice } => {
                stop::stop_voice_4dc04(self, context, voice, observe)
                    .map_err(|e| TickAccessError::VoiceStop(Box::new(e)))?
            }
            sample::Call::RecycleRecord4DB1C { context, record } => {
                stop::recycle_record_4db1c(self, context, record, observe)
                    .map_err(|e| TickAccessError::VoiceStop(Box::new(e)))?
            }
            sample::Call::Stop4DF84 { driver, command } => {
                flow::stop_4df84(self, driver, command, observe)
                    .map_err(|e| TickAccessError::StreamTick(Box::new(e)))?
            }
            sample::Call::Remove4D4F8 { queue, record } => {
                flow::Owner::call(self, pc, flow::Call::Remove4D4F8 { queue, record }, observe)?
            }
            sample::Call::RequestStop4DE7C { driver, command } => {
                return flow::request_stop_value_4de7c(self, driver, command, observe)
                    .map_err(|e| TickAccessError::StreamTick(Box::new(e)));
            }
            sample::Call::Requeue4D418 {
                queue,
                command,
                delay,
                entry_v0,
            } => flow::Owner::requeue_current(
                self,
                pc,
                flow::Call::Requeue4D418 {
                    driver: queue.wrapping_sub(0x20),
                    command,
                    delay,
                    entry_v0,
                },
                observe,
            )?,
        }
        // These source call sites ignore v0. Only allocation above has a consumed return.
        Ok(0)
    }
}
