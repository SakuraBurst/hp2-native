//! Scene selection on the live current/history/sound owners, without a new boundary fixture.
use super::*;
use crate::{startup_scene_select as source, startup_ui_owner::State};
impl InitialVm {
    // 172/3C8F4: copy old argument bytes before any pops, then map, level, team.
    pub(super) fn execute_explicit_scene_select(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        use source::Owner;
        world.check_history_owner(Some(level))?;
        let adapter = &mut Adapter {
            vm: self,
            world,
            level,
            actor,
            site,
            observer,
        };
        let team = adapter.read(0x3C904, 0x844C1, 1)?;
        let level = adapter.read(0x3C908, 0x844C2, 1)?;
        let map = adapter.read(0x3C90C, 0x844C4, 1)?;
        let character = adapter.read(0x3C910, 0x844C3, 1)?;
        for (pc, address, value) in [
            (0x3C914, 0x844C6, team),
            (0x3C918, 0x844C7, level),
            (0x3C91C, 0x844C8, map),
            (0x3C920, 0x844C9, character),
        ] {
            adapter.write(pc, address, 1, value)?;
        }
        for (pop_pc, store_pc, address, width) in [
            (0x3C930, 0x3C940, 0x844C4, 2),
            (0x3C950, 0x3C960, 0x844C2, 1),
        ] {
            let value =
                vm::pop_wrapping_observed(adapter.world, actor, site, pop_pc, adapter.observer)?;
            let value = adapter.world.guest_word(value)? >> 12;
            adapter.write(store_pc, address, width, value)?;
        }
        let value =
            vm::pop_wrapping_observed(adapter.world, actor, site, 0x3C970, adapter.observer)?;
        let team = adapter.world.guest_word(value)? >> 12;
        adapter.write(0x3C97C, 0x844C3, 1, 0)?;
        adapter.write(0x3C984, 0x7E160, 4, 5)?;
        let mode = adapter.read(0x3C98C, 0x7DB58, 4)?;
        adapter.write(0x3C998, 0x844C1, 1, team)?;
        if mode == 0 {
            adapter.call(source::Call::Fade(1))?;
        }
        Ok(())
    }
    pub(super) fn execute_round_restart(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        let ac = world.actor(actor)?;
        let sp = ac.sp.wrapping_sub(1);
        let frame = ac.frame;
        let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
        let value = world
            .guest
            .heap_base
            .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
        world.actor_mut(actor)?.set_stack_pointer(sp)?;
        let restart = site.word & 0xFFFF == 0xF9;
        observer.store(
            actor,
            site,
            Store {
                pc: if restart { 0x3CD30 } else { 0x3CC94 },
                address,
                width: 4,
                value,
            },
        );
        let encoded =
            world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? >> 12;
        let adapter = &mut Adapter {
            vm: self,
            world,
            level,
            actor,
            site,
            observer,
        };
        if restart {
            source::restart(adapter, encoded)
        } else {
            source::resume(adapter, encoded)
        }
    }
    pub(super) fn execute_scene_select(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        world.check_history_owner(Some(level))?;
        let ac = world.actor(actor)?;
        let sp = ac.sp.wrapping_sub(1);
        let frame = ac.frame;
        let address = world.guest_address(Ptr::Field { actor, offset: 4 })?;
        let value = world
            .guest
            .heap_base
            .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4)));
        world.actor_mut(actor)?.set_stack_pointer(sp)?;
        observer.store(
            actor,
            site,
            Store {
                pc: 0x3C9D0,
                address,
                width: 4,
                value,
            },
        );
        let encoded =
            world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? >> 12;
        source::execute(
            &mut Adapter {
                vm: self,
                world,
                level,
                actor,
                site,
                observer,
            },
            encoded,
        )
    }
}
struct Adapter<'a> {
    vm: &'a mut InitialVm,
    world: &'a mut World,
    level: &'a mut LevelState,
    actor: usize,
    site: Site,
    observer: &'a mut dyn vm::Observer,
}
impl Adapter<'_> {
    fn state(&mut self) -> State<'_> {
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
    }
}
impl source::Owner for Adapter<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.state().read(pc, address, width)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let actor = self.actor;
        let site = self.site;
        let observer = &mut self.observer;
        State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .write(pc, address, width, value, |s| {
            observer.store(actor, site, s)
        })
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        match call {
            source::Call::Query19674 => source::query_19674(self),
            source::Call::Query1755C(level, map) => {
                crate::startup_post_state::query_1755c(level, map, |p, a| self.read(p, a, 4))
            }
            source::Call::Fade(selector) => {
                let actor = self.actor;
                let site = self.site;
                let observer = &mut self.observer;
                self.vm
                    .select_scene_fade(self.world, self.level, selector, &mut |event| {
                        if let FadeEvent::Store(s) = event {
                            observer.store(actor, site, s)
                        }
                    })?;
                Ok(0) // Caller discards v0.
            }
            call => Err(ActorError::Unsupported {
                what: format!("scene selector callee {call:?}"),
                site: Some(self.site),
            }),
        }
    }
}
