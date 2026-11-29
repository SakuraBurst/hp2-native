//! Fresh US.GAM main through mode zero, retaining the same services into the language load.
use super::*;
use hp2_potter_actors::{
    engine_globals::Globals,
    initial_resource_owner::InitialResourceOwner,
    level_state::{InitialMemory, LevelInputs},
    startup_fade_state as fade, startup_graphics_setup as graphics, startup_main_menu as menu,
    startup_preconstructor::History,
};

/// Fresh root at the second10328, before any WAD or language allocation.
pub struct Root {
    attempt: Attempt,
    assets: Assets,
    level: LevelState,
    source: Vec<u8>,
}
impl Root {
    #[cfg(all(test, hp2_research_tests))]
    pub(super) fn into_attempt(self) -> Attempt {
        self.attempt
    }

    /// Construct system services and execute the one-iteration mode-zero outer loop.
    pub fn new(cue: &Path) -> Result<Self, ActorError> {
        Self::create(cue)
    }
    pub(in crate::native_startup) fn create(cue: &Path) -> Result<Self, ActorError> {
        let super::super::entry::Common {
            executable,
            source,
            loading_bar,
            reflection,
            font_tables,
            mut table,
            mut services,
            language,
            no_save_transitions,
            ..
        } = super::super::entry::common(cue)?;
        // crt0 bytes of the archive owner; preserve the later109BC index and ISO position.
        for address in (0x7DD20..0x7DD24).chain(0x7DD58..0x7DD98) {
            if !(0x7DD80..0x7DD84).contains(&address) && !(0x7DD94..0x7DD98).contains(&address) {
                services
                    .archive_write(&mut table, 0x60B74, address, 1, 0)
                    .map_err(error)?;
            }
        }
        let mut globals = Globals::new();
        // Initialized image data and crt0/60B74 BSS. Current/saved memory has its own owner.
        for address in (0x6FDC4..0x7DD14).step_by(4) {
            let bytes = executable.bytes_at(address, 4)?;
            globals.write(
                0,
                address,
                4,
                u32::from_le_bytes(bytes.try_into().map_err(error)?),
            )?;
        }
        for address in (0x7DD14..0x8C074).step_by(4) {
            if !(0x844C0..0x851C0).contains(&address) {
                globals.write(0x60B74, address, 4, 0)?;
            }
        }
        // Shared SDK/device owners supersede these image/BSS lanes. Keeping their old
        // bytes in Globals would create a second, stale memory owner. FE2_LBAR is
        // retained as loading_bar; pad transport is separate from the digital mapper.
        for (begin, end) in [
            (0x73988, 0x75AD0),
            (0x7A4B4, 0x7A4F8),
            (0x7D914, 0x7D928),
            (0x7D9F0, 0x7DA30),
            (0x7DD14, 0x7DD98),
            (0x7DE0C, 0x7DE34),
            (0x7DEA8, 0x7DF10),
            (0x7DF18, 0x7DF34),
            (0x7DF38, 0x7DF58),
            (0x7DFCC, 0x7DFF0),
            (0x7E078, 0x7E088),
            (0x7E164, 0x7E2B4),
            (0x7E484, 0x7E4B4),
            (0x7F458, 0x7F45C),
            (0x7FBF4, 0x7FBF8),
            (0x80208, 0x8020C),
            (0x8060C, 0x80610),
            (0x87CB4, 0x8C074),
        ] {
            for address in (begin..end).step_by(4) {
                if address != 0x8B904
                    && address != 0x75614
                    && !(0x74A38..0x74BC4).contains(&address)
                {
                    globals.remove(&address);
                }
            }
        }
        // SDK draw-environment cache belongs to GraphicsDevice; its image poison bytes
        // do not describe the current environment constructed above it.
        for address in (0x74A90..0x74AEC).step_by(4) {
            globals.remove(&address);
        }
        hp2_potter_actors::startup_scene_select::initialize_19464(
            &mut globals,
            &no_save_transitions,
        )?;
        // Game-local scalar outputs of the shared10590/106CC system construction.
        for (pc, address, width, value) in [
            (0x105B4, 0x7F72C, 4, 0x400),
            (0x105C8, 0x7E094, 4, 0x81740),
            (0x105D8, 0x7E090, 4, 0x81F40),
            (0x105E0, 0x7E0E0, 4, 0x82740),
            (0x105E8, 0x8034C, 4, 0),
            (0x105F0, 0x7E510, 1, 0),
            (0x105F8, 0x7E508, 4, 0),
            (0x106E4, 0x7DBC8, 4, 0),
            (0x106EC, 0x7DBC4, 4, 0),
            (0x106FC, 0x7E120, 4, 0x8DC58),
            (0x16F48, 0x7DBEC, 4, 0x200),
            (0x13B8C, 0x80230, 4, 0x120),
            (0x13BE8, 0x7FC00, 4, 0x861C4),
        ] {
            globals.write(pc, address, width, value)?;
        }
        let session = super::super::entry::system_session(
            &mut services,
            &mut table,
            &source,
            globals,
            &language,
            0,
        )?;
        let initial_memory = InitialMemory::new([0; 416], [0; 416]);
        let level = LevelState::from_executable_with_memory(
            &executable,
            LevelInputs {
                state_index: 0,
                level: 0,
                progress: 0,
                previous_state: Some(hp2_potter_actors::level_state::LevelStateSnapshot {
                    next_owned_byte_id: executable.i16_at(0x7CCB4)? as u16,
                    next_owned_flag_id: executable.i16_at(0x7CCB6)? as u16,
                    flags_level_base: executable.i16_at(0x7CCB8)? as u16,
                }),
                progress_flags: Default::default(),
            },
            initial_memory,
        )
        .map_err(error)?;
        let history = History::from_root(&session, &level)?;
        let mut resources = InitialResourceOwner::new();
        resources.reset_observed(|_| {}).map_err(error)?;
        let mut root = Self {
            attempt: Attempt::new(ReloadOwners {
                table,
                services,
                session,
                resources,
                history,
            }),
            assets: Assets {
                executable,
                font_tables,
                loading_bar,
                reflection,
            },
            level,
            source,
        };
        root.stores(&[
            (0x1137C, 0x7DDD0, 2, 0x100),
            (0x11380, 0x7DDBC, 2, 0x100),
            (0x11384, 0x7DDD2, 2, 0x100),
            (0x11388, 0x7DDBE, 2, 0x100),
        ])?;
        root.attempt.loading_callback_installed = true;
        game_over::root_graphics(&mut root.attempt, &root.assets, &mut root.level)?;
        root.options()?;
        root.ui_reset()?;
        //10328 #1: 27A34 is false;190F0 state zero has no work.4C30C and52324
        // are already constructed once by common(), at this first reload's coordinates.
        root.stores(&[
            (0x4C320, 0x7F3F4, 4, 0x8DC58),
            (0x4C334, 0x7F3F8, 4, 0x8F998),
        ])?;
        {
            use outer::Owner;
            let mut a = Adapter {
                attempt: &mut root.attempt,
                level: &mut root.level,
                assets: &root.assets,
            };
            a.call(Call {
                pc: 0x103B8,
                target: 0x53580,
                arguments: Arguments::One(0x7CA68),
            })?;
            a.call(Call {
                pc: 0x103C4,
                target: 0x53644,
                arguments: Arguments::One(0x7CA78),
            })?;
        }
        root.reload_tail()?;
        root.mode_zero()?;
        graphics_init(&mut root)?;
        game_over::root_begin(&mut root.attempt, &root.assets, &mut root.level)?;
        //28F84 is an empty return;25FF4 selects the language reload.
        root.stores(&[
            (0x25FFC, 0x7DBB8, 4, 8),
            (0x26008, 0x7E510, 1, 2),
            (0x26010, 0x802D0, 4, 0),
            (0x26018, 0x7DBBC, 4, 0),
        ])?;
        outer::leave_frame(&mut Adapter {
            attempt: &mut root.attempt,
            level: &mut root.level,
            assets: &root.assets,
        })?;
        Ok(root)
    }
    /// Read-only scalar observations at the second10328 entry.
    pub fn globals(&self) -> Result<Globals, ActorError> {
        self.attempt.session.inspect(|p| p.globals.clone())
    }
    /// Actual current/saved owner, including full-health38900 output.
    pub const fn level(&self) -> &LevelState {
        &self.level
    }
    /// Execute10328 #2,27BE4/27D54 and the first world's constructors.
    pub fn into_scene(mut self) -> Result<NativeScene, ActorError> {
        self.attempt.run(&self.assets, &mut self.level)?;
        let loaded = self
            .attempt
            .loaded
            .take()
            .ok_or_else(|| error("root constructed scene"))?;
        let owners = loaded
            .into_world_owners()
            .map_err(|_| error("root world handoff"))?;
        let mut scene = NativeScene::bind(
            owners,
            self.level,
            self.attempt
                .table
                .take()
                .ok_or_else(|| error("root table"))?,
            self.attempt.services,
            &self.source,
        )?;
        scene.scene_arguments = self
            .attempt
            .next_arguments
            .ok_or_else(|| error("root scene arguments"))?;
        scene.wad_data_offset = self
            .attempt
            .wad_data_offset
            .ok_or_else(|| error("root WAD offset"))?;
        // The reset prelude wrote these scalars before the WAD resource owner loaded
        // its name, counts and table. Those reset values are no longer live aliases.
        for address in (0x7DFCC..0x7DFDC)
            .chain(0x74A90..0x74AEC)
            .step_by(4)
            .chain([0x7DFEC])
        {
            scene.parts.world.engine.words.remove(&address);
        }
        scene.reload_assets = Some(self.assets);
        Ok(scene)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.attempt.write(
            &mut self.level,
            Store {
                pc,
                address,
                width,
                value,
            },
        )
    }
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.attempt.read(&mut self.level, pc, address, width)
    }
    fn stores(&mut self, stores: &[(u32, u32, u8, u32)]) -> Result<(), ActorError> {
        for &(pc, a, w, v) in stores {
            self.write(pc, a, w, v)?;
        }
        Ok(())
    }
    fn options(&mut self) -> Result<(), ActorError> {
        self.stores(&[
            (0x38A5C, 0x844D8, 1, 1),
            (0x38A60, 0x844D6, 1, 127),
            (0x38A64, 0x844D7, 1, 127),
            (0x38A68, 0x844DB, 1, 1),
            (0x38A6C, 0x84A8C, 4, 0),
            (0x38A70, 0x84A90, 1, 0),
            (0x38A78, 0x7CB8C, 4, 0),
            (0x38A7C, 0x844D9, 1, 0),
            (0x38A84, 0x7CB90, 4, 0),
            (0x38A8C, 0x844DA, 1, 0),
        ])?;
        for driver in 0..3 {
            self.attempt
                .table()?
                .set_driver_volume_5254c([driver, 127, 128], 128, |_| {})
                .map_err(error)?;
        }
        self.attempt
            .table()?
            .set_output_mode_525ec(1, |_| {})
            .map(|_| ())
            .map_err(error)
    }
    fn ui_reset(&mut self) -> Result<(), ActorError> {
        let mut contexts = hp2_potter_actors::ui_contexts::UiContexts::unknown();
        let mut stores = Vec::new();
        contexts.reset_observed(|s| stores.push(s))?;
        for s in stores {
            self.attempt.write(&mut self.level, s)?;
        }
        Ok(())
    }
    fn reload_tail(&mut self) -> Result<(), ActorError> {
        // Execute the shared10328 tail through its existing source adapter without repeating construction.
        use outer::Owner;
        let now = self
            .attempt
            .services
            .game_counter(
                self.attempt
                    .table
                    .as_mut()
                    .ok_or_else(|| error("root clock"))?,
            )
            .map_err(error)?;
        self.stores(&[
            (0x1041C, 0x7FBB0, 4, 0),
            (0x10424, 0x7FBF8, 4, 0),
            (0x1042C, 0x803F4, 4, now),
            (0x10450, 0x7DC08, 1, 0),
            (0x10458, 0x8035C, 4, 1),
            (0x10460, 0x7DBC8, 4, now),
            (0x10478, 0x7DBD0, 4, 0),
        ])?;
        let mut adapter = Adapter {
            attempt: &mut self.attempt,
            assets: &self.assets,
            level: &mut self.level,
        };
        adapter.call(Call {
            pc: 0x10430,
            target: 0x13B74,
            arguments: Arguments::One(0xA0),
        })?;
        adapter.call(Call {
            pc: 0x10464,
            target: 0x111E0,
            arguments: Arguments::One(0x7CB88),
        })?;
        Ok(())
    }
    fn mode_zero(&mut self) -> Result<(), ActorError> {
        self.stores(&[
            (0x27C6C, 0x80210, 1, 1),
            (0x27C74, 0x8020C, 1, 1),
            (0x27C8C, 0x7DB54, 1, 0),
            (0x27C94, 0x80220, 1, 0),
            (0x27C9C, 0x80218, 1, 0),
            (0x27CA4, 0x7E4D0, 4, u32::MAX),
            (0x27CAC, 0x7E4C4, 4, u32::MAX),
            (0x27CB4, 0x80350, 4, u32::MAX),
            (0x27CBC, 0x7F480, 4, u32::MAX),
            (0x27CC4, 0x8035C, 4, 1),
        ])?;
        fade::execute_select(self, 0, |_| {})?;
        self.attempt
            .history
            .as_mut()
            .ok_or_else(|| error("root history"))?
            .reset_root_current(&mut self.attempt.session, &mut self.level)?;
        self.options()?;
        hp2_potter_actors::startup_memory_menu::initialize_card_header(self)?;
        self.stores(&[(0x27CF0, 0x7CB8C, 4, 0), (0x27CF8, 0x7CB90, 4, 0)])?;
        hp2_potter_actors::startup_view_offset::execute(
            hp2_potter_actors::startup_view_offset::GAME,
            |p, a, v| {
                if let Some(v) = v {
                    self.write(p, a, 2, v).map(|()| 0)
                } else {
                    self.read(p, a, 2)
                }
            },
        )?;
        self.stores(&[
            (0x27D08, 0x7E028, 4, 1),
            (0x27D0C, 0x7E034, 4, 1),
            (0x27D14, 0x80408, 1, 1),
            (0x27D24, 0x7F288, 4, 0),
            (0x27D28, 0x84A97, 1, 0),
            (0x27D30, 0x7E110, 1, 0),
            (0x27D38, 0x8022C, 1, 0),
            (0x27D3C, 0x7E030, 4, 0),
            (0x27D40, 0x7CECC, 4, 0),
            (0x27D48, 0x7E520, 2, 0),
        ])
    }
}
impl menu::Owner for Root {
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read(p, a, w)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(p, a, w, v)
    }
    fn call(&mut self, c: menu::Call) -> Result<u32, ActorError> {
        Err(error(format!("root menu callee {c:?}")))
    }
}
impl fade::Owner for Root {
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(p, a, w, v)
    }
    fn call(&mut self, c: fade::Call) -> Result<u32, ActorError> {
        Err(error(format!("root fade callee {c:?}")))
    }
}
fn graphics_init(root: &mut Root) -> Result<(), ActorError> {
    hp2_potter_actors::startup_main_init::execute(root, 10000).map(|_| ())
}
impl graphics::Owner for Root {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(p, a, w, v)
    }
    fn call(&mut self, c: graphics::Call) -> Result<u32, ActorError> {
        match c {
            graphics::Call::Allocate107EC { pc, bytes } => self.attempt.allocate(bytes, pc),
            c => Err(error(format!("root graphics callee {c:?}"))),
        }
    }
}
