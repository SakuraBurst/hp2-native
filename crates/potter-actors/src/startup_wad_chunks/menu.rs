//! Main initialization after a state loader that only calls17644, without actor constructors.
use super::*;
use crate::startup_graphics_setup::{self as graphics, Owner};
impl Handoff {
    /// Initialize10064..100DC for the actual mode-six WAD result. No27E88 tail or actor
    /// constructor is run: the menu retains its resource and physical owners directly.
    pub fn initialize_menu_graphics<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: crate::startup_loaded_scene::Context<'_, O>,
    ) -> Result<(crate::startup_main_init::Report, Vec<(u32, u32)>), ActorError> {
        if !self.physical.belongs_to(context.session)
            || !self.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign menu graphics owners"));
        }
        if context
            .session
            .inspect(|p| p.globals.read(0x1007C, 0x7DBB8, 4))??
            != 6
        {
            return Err(error("menu graphics require mode6"));
        }
        let mut owner = MenuInit {
            loaded: self,
            context,
            packets: Vec::new(),
        };
        let report = crate::startup_main_init::execute(&mut owner, 100_000)?;
        Ok((report, owner.packets))
    }
    /// Resolve the mode-six mapper's stale selected-player heading through actual retained
    /// actor bytes. New loader writes win, absent old bytes stay unknown. No guest store runs.
    pub fn retain_menu_player_heading(
        &mut self,
        session: &mut Session<GraphicsDevice>,
        level: &LevelState,
        address: u32,
    ) -> Result<(), ActorError> {
        if !self.physical.belongs_to(session) || !self.level.matches(&level.owner_key()) {
            return Err(error("foreign menu heading owners"));
        }
        let player = session.inspect(|p| p.globals.read(0x13860, 0x7DCA0, 4))??;
        if player == 0 || player.wrapping_add(0x28) != address {
            return Err(error("menu heading differs from selected actor"));
        }
        session.update(|p| {
            self.physical
                .adopt_retained_globals(&mut p.globals, address, 4)
        })
    }
    /// Move the source-created packet arrays to the shared GPU scalar owner. Still-known
    /// residual bytes retain their values; unknown lanes stay absent in the receiving owner.
    pub fn release_menu_packets(
        &mut self,
        session: &mut Session<GraphicsDevice>,
        level: &LevelState,
        spans: &[(u32, u32)],
    ) -> Result<(), ActorError> {
        if !self.physical.belongs_to(session) || !self.level.matches(&level.owner_key()) {
            return Err(error("foreign menu packet owners"));
        }
        self.physical.check_release_spans(spans)?;
        for &(base, bytes) in spans {
            let data = self.physical.view(base, bytes)?;
            session.update(|p| {
                for (i, byte) in data.into_iter().enumerate() {
                    if let Some(byte) = byte {
                        p.globals.write(0, base + i as u32, 1, u32::from(byte))?;
                    }
                }
                Ok(())
            })?;
        }
        self.physical.release_spans(spans)
    }
}
struct MenuInit<'a, O> {
    loaded: &'a mut Handoff,
    context: crate::startup_loaded_scene::Context<'a, O>,
    packets: Vec<(u32, u32)>,
}
impl<O: FnMut(sound_sdk_platform::Event)> MenuInit<'_, O> {
    fn read(&mut self, pc: u32, a: u32, width: u8) -> Result<u32, ActorError> {
        if a == 0x7FBF4 {
            return self
                .context
                .services
                .game_counter(self.context.table)
                .map_err(error);
        }
        if a >= self.loaded.physical.base() {
            return self.loaded.physical.read(pc, a, u32::from(width));
        }
        self.context
            .session
            .inspect(|p| p.globals.read(pc, a, width))?
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> Owner for MenuInit<'_, O> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if a >= self.loaded.physical.base() {
            self.loaded.physical.write(pc, a, u32::from(width), value)
        } else {
            self.context
                .session
                .update(|p| p.globals.write(pc, a, width, value))
        }
    }
    fn call(&mut self, call: graphics::Call) -> Result<u32, ActorError> {
        match call {
            graphics::Call::Allocate107EC { pc, bytes } => {
                let address = self
                    .context
                    .table
                    .allocate_scene_observed(bytes, pc, |_| {})
                    .map_err(error)?;
                self.loaded.physical.extend_to(address, bytes)?;
                if matches!(
                    pc,
                    0x13C20 | 0x13C54 | 0x13C70 | 0x13C88 | 0x13C98 | 0x13CAC
                ) {
                    self.packets.push((address, bytes));
                }
                Ok(address)
            }
            other => Err(error(format!("menu main initialization callee {other:?}"))),
        }
    }
}
