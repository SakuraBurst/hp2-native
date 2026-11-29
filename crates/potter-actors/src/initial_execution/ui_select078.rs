//! Source3BB58/3B9C4 and3BC1C. Borrowed actor records and actual UI-context save slots.
use super::SceneUiService;
use crate::{
    ActorError, actor::Block, effect_nodes::Store, startup_ui_owner::State, world::ObjectEntry,
};
fn err(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("Select actors: {e}"))
}
impl SceneUiService<'_> {
    pub(super) fn select_sound(
        &mut self,
        state: &mut State<'_>,
        f: u32,
        args: [u32; 2],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.sound.select_operation(
            (self.world, &self.vm),
            state.engine,
            f,
            args,
            observe,
            &mut |event| (self.observe.borrow_mut())(super::UiEvent::Sound(event)),
        )
    }
    fn block(&self, index: usize) -> Result<&Block, ActorError> {
        match self.objects.get(index) {
            Some(ObjectEntry::Ported(a)) => self
                .actors
                .get(*a)
                .map(|a| &a.obj)
                .ok_or_else(|| err("foreign actor")),
            Some(ObjectEntry::Static(b)) => Ok(b),
            _ => Err(err("unlinked actor")),
        }
    }
    fn actor_store(
        &mut self,
        index: usize,
        pc: u32,
        off: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        let b = match self.objects.get_mut(index) {
            Some(ObjectEntry::Ported(a)) => {
                &mut self
                    .actors
                    .get_mut(*a)
                    .ok_or_else(|| err("foreign actor"))?
                    .obj
            }
            Some(ObjectEntry::Static(b)) => b,
            _ => return Err(err("unlinked actor")),
        };
        match width {
            1 => b.set_u8(off, value as u8)?,
            4 => b.set_u32(off, value)?,
            _ => return Err(err("actor store width")),
        };
        let address = self
            .guest
            .objects
            .get(index)
            .ok_or_else(|| err("actor address"))?
            .wrapping_add(off);
        observe(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
    pub(super) fn select_actor_sounds(
        &mut self,
        state: &mut State<'_>,
        save: bool,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        if save {
            for i in 0..2 {
                state.write(0x3BB84, 0x7F1AC + i * 16, 4, 0, &mut *observe)?;
            }
            let mut count = 0u32;
            for n in 0..self.actor_order.len() {
                let index = *self.actor_order.get(n).ok_or_else(|| err("actor order"))?;
                if matches!(self.objects.get(index), Some(ObjectEntry::Removed)) {
                    continue;
                }
                let bank = self.block(index)?.u32(0xBC)?;
                if bank == 0 {
                    continue;
                }
                let driver = u32::from(self.block(index)?.u8(0xAF)?);
                if driver == 0 {
                    continue;
                }
                let mask = self.block(index)?.u32(0xB8)?;
                if mask == 0 {
                    continue;
                }
                let slot = mask.trailing_zeros();
                if count < 2 {
                    state.write(0x3BA64, 0x7F7B8, 4, 0x39, &mut *observe)?;
                    state.write(0x3BA6C, 0x7F7BC, 4, 0, &mut *observe)?;
                    self.select_sound(state, 0x52C14, [4, 0], observe)?;
                    state.write(0x3BA80, 0x7F7C6, 2, slot, &mut *observe)?;
                    state.write(0x3BA88, 0x7F7C0, 4, bank, &mut *observe)?;
                    if self.select_sound(state, 0x52D58, [driver, 0], observe)? != 0
                        && state.read(0x3BAA4, 0x7F7E8, 4)? != 1
                    {
                        let p = 0x7F1A0 + count * 16;
                        let address = *self
                            .guest
                            .objects
                            .get(index)
                            .ok_or_else(|| err("saved actor address"))?;
                        state.write(0x3BAC4, p + 12, 4, address, &mut *observe)?;
                        let volume = state.read(0x3BAD0, 0x7F7C8, 4)?;
                        state.write(0x3BADC, p + 4, 4, volume, &mut *observe)?;
                        let resource = state.read(0x3BAE8, 0x7F7C4, 2)? as i16 as i32 as u32;
                        state.write(0x3BAF4, p, 4, resource, &mut *observe)?;
                        let position = state.read(0x3BB00, 0x7F7E0, 4)?;
                        state.write(0x3BB0C, p + 8, 4, position, &mut *observe)?;
                        count = count.wrapping_add(1);
                    }
                }
                self.select_sound(state, 0x52CF0, [driver, bank], observe)?;
                self.actor_store(index, 0x3BB30, 0xBC, 4, 0, observe)?;
                self.actor_store(index, 0x3BB34, 0xB8, 4, 0, observe)?;
            }
            //3BC00 ticks once after both source lists.
            self.select_tick(state, observe)?;
        } else {
            for i in 0..2 {
                let p = 0x7F1A0 + i * 16;
                let address = state.read(0x3BC48, p + 12, 4)?;
                if address != 0 {
                    let index = self
                        .guest
                        .objects
                        .iter()
                        .position(|v| *v == address)
                        .ok_or_else(|| err("stale saved actor"))?;
                    let driver = u32::from(self.block(index)?.u8(0xAF)?);
                    let volume = state.read(0x3BC5C, p + 4, 4)?;
                    let resource = state.read(0x3BC68, p, 4)?;
                    if self.restore_prepare(state, index, driver, resource, volume, observe)? {
                        let flags = state.read(0x3BC80, 0x7F7B8, 4)?;
                        state.write(0x3BC90, 0x7F7B8, 4, flags | 0x10, &mut *observe)?;
                        let position = state.read(0x3BC94, p + 8, 4)?;
                        state.write(0x3BC9C, 0x7F7E0, 4, position, &mut *observe)?;
                        let result = self.select_sound(state, 0x52B80, [driver, 0], observe)?;
                        if result != u32::MAX {
                            let mask = self.block(index)?.u32(0xB8)?;
                            self.actor_store(
                                index,
                                0x3BCD0,
                                0xB8,
                                4,
                                mask | 1u32.wrapping_shl(result),
                                observe,
                            )?;
                        }
                    }
                }
                state.write(0x3BCE0, p + 12, 4, 0, &mut *observe)?;
            }
        }
        Ok(())
    }
    fn select_tick(
        &mut self,
        state: &mut State<'_>,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        let _ = (state, observe);
        self.sound.tick_paused_ui(&mut |event| {
            if let crate::sound_native_table::TickEvent::Payload(s) = event {
                (self.observe.borrow_mut())(super::UiEvent::Sound(
                    crate::startup_native_sound::Event::Group(s),
                ));
            }
        })
    }
    fn restore_prepare(
        &mut self,
        state: &mut State<'_>,
        index: usize,
        driver: u32,
        resource: u32,
        volume: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<bool, ActorError> {
        let object = self.block(index)?;
        let volume = volume.wrapping_mul(u32::from(object.u8(0xC0)?)) >> 7;
        let pitch = (i32::from(object.u8(0xC1)? as i8) << 6).clamp(-0xA000, 0xA000);
        let position = [object.i32(0x34)?, object.i32(0x38)?, object.i32(0x3C)?];
        let distance = crate::startup_sound_spatial::distance(
            self.tables,
            position,
            state.engine.camera_eye,
            state.engine.camera_angles[1] as i16,
            true,
            false,
        )?
        .distance
        .ok_or_else(|| err("distance output"))?;
        let flags = if (distance as u32) < object.u32(0xB4)? {
            0
        } else {
            0x80000000
        };
        let bank = object.u32(0xBC)?;
        state.write(
            if flags == 0 { 0x3DC14 } else { 0x3DC24 },
            0x7F7B8,
            4,
            flags,
            &mut *observe,
        )?;
        if bank == 0 {
            self.actor_store(index, 0x3DC44, 0xAF, 1, driver, observe)?;
            let bank = self.select_sound(state, 0x52CB0, [driver, 1], observe)?;
            self.actor_store(index, 0x3DC4C, 0xBC, 4, bank, observe)?;
            if bank == 0 {
                return Ok(false);
            }
            state.write(0x3DC54, 0x7F7C0, 4, bank, &mut *observe)?;
            state.write(0x3DC5C, 0x7F7C6, 2, 0, &mut *observe)?;
        } else {
            state.write(0x3DC6C, 0x7F7C0, 4, bank, &mut *observe)?;
            state.write(0x3DC78, 0x7F7C6, 2, u32::MAX, &mut *observe)?;
        }
        if self.select_sound(state, 0x52C14, [4, resource], observe)? == 0 {
            return Ok(false);
        }
        let flags = state.read(0x3DC98, 0x7F7B8, 4)?;
        state.write(0x3DCA0, 0x7F7E4, 4, 4, &mut *observe)?;
        state.write(0x3DCA8, 0x7F7C8, 4, volume, &mut *observe)?;
        state.write(0x3DCB4, 0x7F7B8, 4, flags | 13, &mut *observe)?;
        state.write(
            0x3DCC4,
            0x7F7D4,
            4,
            crate::startup_sound_spatial::pitch_scale(pitch)? as u32,
            observe,
        )?;
        Ok(true)
    }
}
