//! Source mode-one prefix on the retired scene's retained current/history owners.
use super::*;
use hp2_potter_actors::startup_main_menu as source;
pub(super) fn before_level(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    source::before_level(&mut Entry {
        a,
        _assets: assets,
        level,
    })
}
pub(super) fn before_memory_level(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    hp2_potter_actors::startup_memory_menu::before_level(&mut Entry {
        a,
        _assets: assets,
        level,
    })
}
pub(super) fn before_analysis_level(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    hp2_potter_actors::startup_card_analysis::before_level(&mut Entry {
        a,
        _assets: assets,
        level,
    })
}
pub(super) struct Entry<'a> {
    pub(super) a: &'a mut Attempt,
    pub(super) _assets: &'a Assets,
    pub(super) level: &'a mut LevelState,
}
impl source::Owner for Entry<'_> {
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.a.read(self.level, pc, a, w)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.a.write(
            self.level,
            Store {
                pc,
                address: a,
                width: w,
                value: v,
            },
        )
    }
    fn call(&mut self, c: source::Call) -> Result<u32, ActorError> {
        match c {
            source::Call::ResetCurrent(arg) => source::reset_current(self, arg)?,
            source::Call::PauseSound => self
                .a
                .services
                .pause_drivers(
                    self.a
                        .table
                        .as_mut()
                        .ok_or_else(|| error("memory menu sound table"))?,
                    true,
                    |_| {},
                )
                .map_err(error)?,
            _ => return Err(error(format!("menu prefix callee {c:?}"))),
        }
        Ok(0)
    }
}
