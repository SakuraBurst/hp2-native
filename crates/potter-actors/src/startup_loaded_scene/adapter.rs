use super::*;
use crate::{
    progress_history::{CURRENT_BEGIN, CURRENT_END},
    startup_events::StartupEventKind,
    startup_fade_state as fade, startup_hud_init as hud,
};
pub(super) struct Adapter<'a, O> {
    pub(super) construction: &'a mut Construction,
    pub(super) context: Context<'a, O>,
    pub(super) input: Input,
}
impl<O: FnMut(sound_sdk_platform::Event)> Adapter<'_, O> {
    fn physical(&mut self) -> Result<&mut crate::startup_tpsx_construction::Payload, ActorError> {
        if let Some(p) = self.construction.pools.as_mut() {
            return Ok(&mut p.loaded.physical);
        }
        self.construction
            .loaded
            .as_mut()
            .map(|p| &mut p.physical)
            .ok_or_else(|| error("physical owner inside failed pool prefix"))
    }
    pub(super) fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if (0x7DFCC..0x7DFD5).contains(&a) && w == 1 {
            let memory = self
                .context
                .level
                .initial_memory()
                .ok_or_else(|| error("resource name current owner"))?;
            // 17644 selects the sprintf format by its fourth argument b[844C3]
            // (0x7CCF8 + 16·kind: L, B, S, I). Only the level format is derived here.
            let kind = memory.read_current_u8(0x844C3).map_err(error)?;
            if kind != 0 {
                return Err(error(format!("resource name format kind {kind}")));
            }
            let name = hp2_potter_static_world::level_wad_name(
                self.context.executable,
                u32::from(memory.read_current_u8(0x844C1).map_err(error)?),
                u32::from(memory.read_current_u8(0x844C2).map_err(error)?),
                u32::from(memory.read_current_u16(0x844C4).map_err(error)?),
            )?;
            let name = name
                .strip_suffix(".WAD")
                .ok_or_else(|| error("resource name suffix"))?;
            return name
                .as_bytes()
                .iter()
                .copied()
                .chain([0])
                .nth((a - 0x7DFCC) as usize)
                .map(u32::from)
                .ok_or_else(|| error("resource name span"));
        }
        if a == 0x7FBF4 {
            if w != 4 {
                return Err(error("partial main game-counter load"));
            }
            return self
                .context
                .services
                .game_counter(self.context.table)
                .map_err(error);
        }
        if (CURRENT_BEGIN..CURRENT_END).contains(&a) {
            let m = self
                .context
                .level
                .initial_memory()
                .ok_or_else(|| error("missing current owner"))?;
            return match w {
                1 => m.read_current_u8(a).map(u32::from),
                2 => m.read_current_u16(a).map(u32::from),
                4 => m.read_current_u32(a),
                _ => return Err(error("current load width")),
            }
            .map_err(error);
        }
        if (crate::level_state::INITIAL_SAVED_ADDRESS
            ..crate::level_state::INITIAL_SAVED_ADDRESS + crate::level_state::INITIAL_GLOBAL_BYTES)
            .contains(&a)
        {
            let memory = self
                .context
                .level
                .initial_memory()
                .ok_or_else(|| error("saved owner missing"))?;
            let mut value = 0;
            for i in 0..u32::from(w) {
                value |= u32::from(memory.read_saved_u8(a + i).map_err(error)?) << (i * 8);
            }
            return Ok(value);
        }
        if a >= self.physical()?.base() {
            return self.physical()?.read(pc, a, u32::from(w));
        }
        self.context.session.update(|p| p.globals.read(pc, a, w))
    }
    pub(super) fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if a == 0x7FBF4 {
            if w != 4 {
                return Err(error("partial game-counter store"));
            }
            self.context
                .services
                .write_game_counter(self.context.table, pc, v)
                .map_err(error)?;
        } else if a == 0x7DFF8 {
            if w != 4 {
                return Err(error("partial watchdog store"));
            }
            self.context
                .services
                .write_loading_watchdog(pc, v)
                .map_err(error)?;
        } else if (CURRENT_BEGIN..CURRENT_END).contains(&a) {
            let m = self
                .context
                .level
                .initial_memory_mut()
                .ok_or_else(|| error("missing current owner"))?;
            match w {
                1 => m.write_current_u8(a, v as u8),
                2 => m.write_current_u16(a, v as u16),
                4 => m.write_current_u32(a, v),
                _ => return Err(error("current store width")),
            }
            .map_err(error)?;
        } else if (crate::level_state::INITIAL_SAVED_ADDRESS
            ..crate::level_state::INITIAL_SAVED_ADDRESS + crate::level_state::INITIAL_GLOBAL_BYTES)
            .contains(&a)
        {
            let memory = self
                .context
                .level
                .initial_memory_mut()
                .ok_or_else(|| error("saved owner missing"))?;
            match w {
                1 => memory.write_saved_u8(a, v as u8),
                2 => memory.write_saved_u16(a, v as u16),
                4 => memory.write_saved_u32(a, v),
                _ => return Err(error("saved store width")),
            }
            .map_err(error)?;
        } else if a >= self.physical()?.base() {
            self.physical()?.write(pc, a, u32::from(w), v)?;
        } else {
            self.context
                .session
                .update(|p| p.globals.write(pc, a, w, v))?;
        }
        let s = Store {
            pc,
            address: a,
            width: w,
            value: v,
        };
        self.construction.stores.push(s);
        if let Some(pools) = self.construction.pools.as_mut() {
            let mut journal = pools.initial.take_startup_journal();
            journal.record(StartupEventKind::LoaderGlobal(s));
            pools
                .initial
                .resume_startup_journal(journal)
                .map_err(error)?;
            pools
                .history
                .as_mut()
                .ok_or_else(|| error("bound current history missing"))?
                .observe(s)?;
        } else if let Some(h) = self
            .construction
            .loaded
            .as_mut()
            .and_then(|p| p.history.as_mut())
        {
            h.observe(s)?;
        }
        Ok(())
    }
    pub(super) fn allocate(&mut self, pc: u32, bytes: u32) -> Result<u32, ActorError> {
        let events = &mut self.construction.allocations;
        let base = self
            .context
            .table
            .allocate_scene_observed(bytes, pc, |e| events.push(e))
            .map_err(error)?;
        self.physical()?.extend_to(base, bytes)?;
        Ok(base)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> crate::startup_graphics_setup::Owner for Adapter<'_, O> {
    fn load_recording_1312c(&mut self) -> Result<u32, ActorError> {
        self.read_recording()
    }
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(pc, a, w, v)
    }
    fn call(&mut self, call: crate::startup_graphics_setup::Call) -> Result<u32, ActorError> {
        match call {
            crate::startup_graphics_setup::Call::Allocate107EC { pc, bytes } => {
                self.allocate(pc, bytes)
            }
            _ => Err(error(format!(
                "unreached main initialization service {call:?}"
            ))),
        }
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> setup::Owner for Adapter<'_, O> {
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read(pc, a, w)
    }
    fn read_masked_word(&mut self, pc: u32, a: u32, mask: u32) -> Result<u32, ActorError> {
        if (CURRENT_BEGIN..CURRENT_END).contains(&a) || a >= self.physical()?.base() {
            self.read(pc, a, 4).map(|v| v & mask)
        } else {
            self.context
                .session
                .update(|p| p.globals.read_masked_word(pc, a, mask))
        }
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(pc, a, w, v)
    }
    fn call(&mut self, pc: u32, call: setup::Call) -> Result<Option<u32>, ActorError> {
        if let setup::Call::Allocate(bytes) = call {
            return self.allocate(pc, bytes).map(Some);
        }
        let exe = self.context.executable;
        let mut gte = std::mem::take(&mut self.construction.gte);
        let result = setup::execute_matrix_call(self, exe, &mut gte, call);
        self.construction.gte = gte;
        result.map(|()| None)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> hud::GenericOwner for Adapter<'_, O> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(pc, a, w, v)
    }
    fn call(&mut self, c: hud::Call) -> Result<(), ActorError> {
        let (pc, a) = match c {
            hud::Call::Call2BBE4 => (0x2BBE4, 0x7D420),
            hud::Call::Call2BC08 => (0x2BC08, 0x7D434),
            hud::Call::Call2BC34 => (0x2BC34, 0x7D440),
            hud::Call::Call2BC5C => (0x2BC5C, 0x7D448),
        };
        self.write(pc, a, 4, 0)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> fade::Owner for Adapter<'_, O> {
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(pc, a, w, v)
    }
    fn call(&mut self, c: fade::Call) -> Result<u32, ActorError> {
        match c {
            fade::Call::VSync60EBC { .. } => self
                .context
                .services
                .vsync(self.context.table, 0, self.input.io)
                .map_err(error),
            fade::Call::Sound52520 { a0, a1 } => {
                let events = &mut self.construction.sound;
                self.context
                    .table
                    .set_volume_ramp_52520([a0, a1], |e| events.push(e))
                    .map_err(error)?;
                Ok(0) // Actual520B0 return; it is not a substitute for a failed call.
            }
            _ => Err(error(format!("unreached loader fade callee{c:?}"))),
        }
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> tail::GenericOwner for Adapter<'_, O> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(pc, a, w, v)
    }
    fn call(&mut self, c: tail::Call) -> Result<u32, ActorError> {
        match c {
            tail::Call::Call1081C { .. } => return Ok(self.context.table.cpu().state().cursor),
            tail::Call::Call3BFA0 { resource, .. } => {
                let loaded = self
                    .construction
                    .loaded
                    .take()
                    .ok_or_else(|| error("WAD owner moved"))?;
                if loaded.world != resource {
                    self.construction.loaded = Some(loaded);
                    return Err(error("foreign constructor world"));
                }
                self.construction.prefix = Some(pool::Construction::new(loaded));
                self.construction
                    .prefix
                    .as_mut()
                    .ok_or_else(|| error("missing pool prefix"))?
                    .run(
                        pool::Context {
                            session: self.context.session,
                            services: self.context.services,
                            table: self.context.table,
                            level: self.context.level,
                        },
                        self.input.operations,
                    )?;
                let prefix = self
                    .construction
                    .prefix
                    .take()
                    .ok_or_else(|| error("pool prefix moved"))?;
                self.construction.pools = Some(match prefix.into_pools() {
                    Ok(p) => p,
                    Err(p) => {
                        self.construction.prefix = Some(*p);
                        return Err(error("physical pool adoption"));
                    }
                });
                self.construction
                    .pools
                    .as_mut()
                    .ok_or_else(|| error("pool owner moved"))?
                    .construct_all(
                        pool::Context {
                            session: self.context.session,
                            services: self.context.services,
                            table: self.context.table,
                            level: self.context.level,
                        },
                        self.context.executable,
                        self.input.transform_word_0c,
                    )?;
            }
            tail::Call::Call1BECC { args, .. } => {
                setup::execute_1becc(self, args[0], args[1], self.input.operations)?
            }
            tail::Call::Call24C1C { .. } => setup::execute_24c1c(self)?,
            tail::Call::Call38ACC { .. } => setup::execute_38acc(self)?,
            tail::Call::Call12D54 { .. } => setup::execute_12d54(self)?,
            tail::Call::Call2C7C8 { .. } => hud::execute_2c7c8(self)?,
            tail::Call::Call1EC34 { .. } => setup::execute_1ec34(self)?,
            tail::Call::Call275D0 { fade_steps, .. } => {
                fade::execute_275d0(self, fade_steps, |_| {})?
            }
        }
        Ok(0) // These tail call sites discard v0.
    }
}

struct RecordingBytes {
    base: u32,
    bytes: Vec<Option<(u32, u8)>>,
}
impl crate::startup_native_archive::Destination for RecordingBytes {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        if let Some(byte) = address
            .checked_sub(self.base)
            .and_then(|i| self.bytes.get_mut(i as usize))
        {
            *byte = Some((pc, value));
            return Ok(true);
        }
        Ok(false)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> Adapter<'_, O> {
    fn recording_bytes(
        &mut self,
        reader: &mut crate::startup_native_archive::Reader,
        base: u32,
        bytes: u32,
    ) -> Result<(), ActorError> {
        let mut out = RecordingBytes {
            base,
            bytes: vec![None; bytes as usize],
        };
        let result = reader.read(
            self.context.services,
            self.context.table,
            &mut out,
            crate::startup_native_archive::Read {
                address: base,
                bytes,
                copy_budget: crate::startup_archive_read::copy_budget(bytes)?,
                io_budget: self.input.io,
            },
        );
        let complete = out.bytes.iter().all(Option::is_some);
        for (i, b) in out.bytes.into_iter().enumerate() {
            let Some((pc, b)) = b else {
                continue;
            };
            self.write(
                pc,
                base.checked_add(i as u32)
                    .ok_or_else(|| error("recording span"))?,
                1,
                u32::from(b),
            )?;
        }
        result?;
        if !complete {
            return Err(error("recording incomplete"));
        }
        Ok(())
    }
    fn read_recording(&mut self) -> Result<u32, ActorError> {
        let mut name = Vec::new();
        for a in 0x7DFCC..0x7DFD5 {
            let b = self.read(0x63538, a, 1)? as u8;
            if b == 0 {
                break;
            }
            name.push(b);
        }
        name.extend_from_slice(self.context.executable.c_string_at(0x7CC30)?.as_bytes());
        let name = std::ffi::CString::new(name).map_err(error)?;
        let mut reader = crate::startup_native_archive::Reader::new();
        reader.open_name(
            self.context.services,
            self.context.table,
            self.context.session,
            &name,
            self.input.io,
        )?;
        self.recording_bytes(&mut reader, 0x7DF9C, 4)?;
        let count = self.read(0x13160, 0x7DF9C, 4)?;
        let bytes = count.wrapping_shl(3);
        let base = self.allocate(0x13164, bytes)?;
        self.write(0x13174, 0x7DF60, 4, base)?;
        self.recording_bytes(&mut reader, base, bytes)?;
        reader.close(self.context.services, self.context.table, self.input.io)?;
        self.read(0x13188, 0x7DF9C, 4)
    }
}
