//!10328 and the following state-two loader on the actual10160 survivors.
use super::*;
use hp2_potter_actors::{
    effect_nodes::Store,
    initial_execution::ReloadOwners,
    sound_init::SoundAllocatorEvent,
    startup_native_archive::{Destination, Read, Reader, ResidentDestination},
    startup_outer_reload::{self as outer, Arguments, Call, Owner},
};
mod game_over;
mod main_menu;
mod root;
mod state_entry;
pub use root::Root;
#[derive(hp2_checkpoint::Snapshot)]
pub(super) struct Assets {
    pub executable: Executable,
    pub font_tables: hp2_potter_language_frame::text::FontTables,
    pub loading_bar: Vec<u8>,
    pub reflection: hp2_potter_actors::startup_reflection_image::ReflectionImage,
}
// Reuses the existing omitted reload field: its empty checkpoint encoding remains one byte.
#[derive(Default)]
pub(super) struct Transient {
    attempt: Option<Box<Attempt>>,
    transition_frame_ready: bool,
    pictures: std::collections::VecDeque<(std::rc::Rc<Vec<u16>>, u32)>,
    current_picture: Option<std::rc::Rc<Vec<u16>>>,
    loading_mapper: Option<hp2_potter_actors::input::MapperOutput>,
    // Observation of the source branch that actually produced the current UI-only present.
    // The retained frontend picture is transient, like loading pictures, not a checkpoint boundary.
    pub(super) analysis_ui_presented: bool,
}
impl hp2_checkpoint::Empty for Transient {
    fn is_empty(&self) -> bool {
        self.attempt.is_none()
            && !self.transition_frame_ready
            && self.pictures.is_empty()
            && self.current_picture.is_none()
            && self.loading_mapper.is_none()
            && !self.analysis_ui_presented
    }
}
impl std::ops::Deref for Transient {
    type Target = Option<Box<Attempt>>;
    fn deref(&self) -> &Self::Target {
        &self.attempt
    }
}
impl std::ops::DerefMut for Transient {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.attempt
    }
}
pub(super) struct Attempt {
    table: Option<LiveTable>,
    services: SoundServices,
    session: Session<GraphicsDevice>,
    resources: Option<hp2_potter_actors::initial_resource_owner::InitialResourceOwner>,
    history: Option<hp2_potter_actors::startup_preconstructor::History>,
    reconstruction: Option<Box<hp2_potter_actors::sound_native_startup::ReconstructionFailure>>,
    wad: Option<wad::Construction>,
    loaded: Option<loaded::Construction>,
    game_over_handoff: Option<wad::Handoff>,
    reader: Option<Reader>,
    scratch: Option<Scratch>,
    allocations: Vec<SoundAllocatorEvent>,
    stores: Vec<Store>,
    terminal: bool,
    menu_buttons: u16,
    menu_left: bool,
    menu_frames: u64,
    loading_callback_installed: bool,
    menu_packet_spans: Vec<(u32, u32)>,
    gte_controls: Vec<(u32, u8, u32)>,
    next_arguments: Option<[u32; 4]>,
    wad_data_offset: Option<u32>,
    transition_frame_ready: bool,
}
struct Scratch {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl Destination for Scratch {
    fn write_byte(&mut self, _: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        if let Some(offset) = address.checked_sub(self.base)
            && let Some(byte) = self.bytes.get_mut(offset as usize)
        {
            *byte = Some(value);
            return Ok(true);
        }
        Ok(false)
    }
}
impl Attempt {
    fn new(o: ReloadOwners) -> Self {
        Self {
            table: Some(o.table),
            services: o.services,
            session: o.session,
            resources: Some(o.resources),
            history: Some(o.history),
            reconstruction: None,
            wad: None,
            loaded: None,
            game_over_handoff: None,
            reader: None,
            scratch: None,
            allocations: Vec::new(),
            stores: Vec::new(),
            terminal: false,
            menu_buttons: 0xFFFF,
            menu_left: false,
            menu_frames: 0,
            loading_callback_installed: false,
            menu_packet_spans: Vec::new(),
            gte_controls: Vec::new(),
            next_arguments: None,
            wad_data_offset: None,
            transition_frame_ready: false,
        }
    }
    fn table(&mut self) -> Result<&mut LiveTable, ActorError> {
        self.table
            .as_mut()
            .ok_or_else(|| error("reload sound owner moved"))
    }
    fn read(
        &mut self,
        level: &mut LevelState,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, ActorError> {
        if address == 0x7FBF4 && width == 4 {
            return self
                .services
                .game_counter(self.table.as_mut().ok_or_else(|| error("reload table"))?)
                .map_err(error);
        }
        self.history
            .as_mut()
            .ok_or_else(|| error("reload history moved"))?
            .read_retained(&mut self.session, level, pc, address, width)
    }
    fn write(&mut self, level: &mut LevelState, store: Store) -> Result<(), ActorError> {
        self.history
            .as_mut()
            .ok_or_else(|| error("reload history moved"))?
            .write_retained(&mut self.session, level, store)?;
        self.stores.push(store);
        Ok(())
    }
    fn allocate(&mut self, bytes: u32, pc: u32) -> Result<u32, ActorError> {
        let table = self
            .table
            .as_mut()
            .ok_or_else(|| error("reload table moved"))?;
        if table.is_retired() {
            table
                .allocate_retired_scene(bytes, pc, |e| self.allocations.push(e))
                .map_err(error)
        } else {
            table
                .allocate_scene_observed(bytes, pc, |e| self.allocations.push(e))
                .map_err(error)
        }
    }
    fn open(&mut self, name: &std::ffi::CStr) -> Result<(), ActorError> {
        self.reader = Some(Reader::new());
        self.reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .open_name(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                &mut self.session,
                name,
                128,
            )?;
        Ok(())
    }
    fn word(&mut self) -> Result<u32, ActorError> {
        self.reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .read_local_word(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                &mut [None; 4],
                hp2_potter_actors::startup_archive_read::copy_budget(4)?,
                128,
            )
    }
    fn close(&mut self) -> Result<(), ActorError> {
        self.reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .close(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                128,
            )?;
        Ok(())
    }
    fn reload_language(
        &mut self,
        assets: &Assets,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        let selected = self.read(level, 0x190F8, 0x802D0, 4)?;
        let mut record = 0x7CD80u32.wrapping_add(selected.wrapping_mul(20));
        if self.read(level, 0x19120, 0x7DBB8, 4)? == 8 {
            record = 0x7CD80;
            self.write(
                level,
                Store {
                    pc: 0x19138,
                    address: 0x7E510,
                    width: 1,
                    value: 2,
                },
            )?;
        }
        match self.read(level, 0x19140, 0x7E510, 1)? {
            1 => {
                let bytes = self.read(level, 0x1916C, 0x7E508, 4)?;
                let base = self.allocate(bytes, 0x19170)?;
                let expected = self.session.inspect(|p| p.language.read_word(0x8034C))??;
                if base != expected {
                    return Err(error("language reallocation moved its retained payload"));
                }
            }
            2 => {
                self.write(
                    level,
                    Store {
                        pc: 0x19184,
                        address: 0x7E510,
                        width: 1,
                        value: 1,
                    },
                )?;
                self.write(
                    level,
                    Store {
                        pc: 0x1918C,
                        address: 0x7E508,
                        width: 4,
                        value: 0,
                    },
                )?;
                let table = self.allocate(0x53C, 0x19190)?;
                self.write(
                    level,
                    Store {
                        pc: 0x191A4,
                        address: 0x8034C,
                        width: 4,
                        value: table,
                    },
                )?;
                let bytes = self.read(level, 0x1919C, 0x7E508, 4)?.wrapping_add(0x53C);
                self.write(
                    level,
                    Store {
                        pc: 0x191B0,
                        address: 0x7E508,
                        width: 4,
                        value: bytes,
                    },
                )?;
                let name = std::ffi::CString::new(assets.executable.c_string_at(record)?)
                    .map_err(error)?;
                self.open(&name)?;
                let bytes = self.word()?;
                let buffer = self.allocate(bytes, 0x191CC)?;
                let total = self.read(level, 0x191E0, 0x7E508, 4)?.wrapping_add(bytes);
                self.write(
                    level,
                    Store {
                        pc: 0x191F0,
                        address: 0x7E508,
                        width: 4,
                        value: total,
                    },
                )?;
                self.scratch = Some(Scratch {
                    base: buffer,
                    bytes: vec![None; bytes as usize],
                });
                self.reader
                    .as_mut()
                    .ok_or_else(|| error("language reader"))?
                    .read(
                        &mut self.services,
                        self.table
                            .as_mut()
                            .ok_or_else(|| error("language allocator"))?,
                        self.scratch
                            .as_mut()
                            .ok_or_else(|| error("language buffer"))?,
                        Read {
                            address: buffer,
                            bytes,
                            copy_budget: hp2_potter_actors::startup_archive_read::copy_budget(
                                bytes,
                            )?,
                            io_budget: 128,
                        },
                    )?;
                let raw = self
                    .scratch
                    .as_ref()
                    .ok_or_else(|| error("language payload"))?
                    .bytes
                    .iter()
                    .copied()
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| error("incomplete language read"))?;
                let language =
                    hp2_potter_actors::startup_language_text::LanguageText::from_loaded_payload(
                        &raw, table, buffer,
                    )?;
                //1921C relocates all335 pointers. The parsed table is the sole owner after replacement.
                for i in 0..335 {
                    let address = table + i * 4;
                    let value = language.read_word(address)?;
                    self.stores.push(Store {
                        pc: 0x1921C,
                        address,
                        width: 4,
                        value,
                    });
                }
                self.close()?;
                self.session.update(|p| {
                    p.language = language;
                    Ok(())
                })?;
                self.scratch = None;
            }
            //190F0 has no work for the other byte values.
            _ => {}
        }
        Ok(())
    }
    fn resident(&mut self, name: &std::ffi::CStr) -> Result<(), ActorError> {
        self.open(name)?;
        let bytes = self.word()?;
        let table = self.table.as_mut().ok_or_else(|| error("reload table"))?;
        let base = table.begin_resident_read(bytes, |_| {}).map_err(error)?;
        self.reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .read(
                &mut self.services,
                table,
                &mut ResidentDestination,
                Read {
                    address: base,
                    bytes,
                    copy_budget: hp2_potter_actors::startup_archive_read::copy_budget(bytes)?,
                    io_budget: 128,
                },
            )?;
        self.close()?;
        self.services
            .finish_resident_read(
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                128,
                |_| {},
            )
            .map_err(error)?;
        Ok(())
    }
    fn master(&mut self, name: &std::ffi::CStr) -> Result<(), ActorError> {
        self.open(name)?;
        let _file_bytes = self.word()?; //53660, independent from the following descriptor size
        let bytes = self.word()?;
        let base = self.allocate(bytes, 0x53678)?;
        self.scratch = Some(Scratch {
            base,
            bytes: vec![None; bytes as usize],
        });
        self.reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .read(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                self.scratch
                    .as_mut()
                    .ok_or_else(|| error("reload scratch"))?,
                Read {
                    address: base,
                    bytes,
                    copy_budget: hp2_potter_actors::startup_archive_read::copy_budget(bytes)?,
                    io_budget: 128,
                },
            )?;
        let position = self
            .reader
            .as_mut()
            .ok_or_else(|| error("reload reader"))?
            .position(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
            )?;
        self.close()?;
        let raw = self
            .scratch
            .as_ref()
            .ok_or_else(|| error("reload scratch"))?
            .bytes
            .iter()
            .copied()
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| error("master incomplete read"))?;
        let descriptors =
            hp2_potter_actors::sound_stream_resources::Mode1DescriptorTable::from_auxiliary_window(
                &raw, 0, base,
            )
            .map_err(error)?;
        self.table()?
            .install_master_mode1(descriptors, position, |_| {})
            .map_err(error)?;
        self.scratch = None; //sole mutable descriptor payload moved to the table
        Ok(())
    }
    fn run(&mut self, assets: &Assets, level: &mut LevelState) -> Result<(), ActorError> {
        if self.terminal {
            return Err(error("terminal reload retry"));
        }
        let result = (|| {
            outer::reload(&mut Adapter {
                attempt: self,
                level,
                assets,
            })?;
            self.state_entry(assets, level)?;
            if self.game_over_handoff.is_some() {
                let (_, spans) = self
                    .game_over_handoff
                    .as_mut()
                    .ok_or_else(|| error("Game Over WAD"))?
                    .initialize_menu_graphics(loaded::Context {
                        session: &mut self.session,
                        services: &mut self.services,
                        table: self
                            .table
                            .as_mut()
                            .ok_or_else(|| error("Game Over table"))?,
                        level,
                        executable: &assets.executable,
                    })?;
                self.game_over_handoff
                    .as_mut()
                    .ok_or_else(|| error("Game Over WAD"))?
                    .release_menu_packets(&mut self.session, level, &spans)?;
                self.menu_packet_spans = spans;
                return Ok(());
            }
            let arguments = self
                .next_arguments
                .ok_or_else(|| error("reload arguments missing"))?;
            construct_parts(
                wad::Context {
                    session: &mut self.session,
                    services: &mut self.services,
                    table: self.table.as_mut().ok_or_else(|| error("reload table"))?,
                    level,
                    executable: &assets.executable,
                    reflection: &assets.reflection,
                    font_tables: &assets.font_tables,
                    loading_bar: &assets.loading_bar,
                },
                arguments,
                &mut self.wad,
                &mut self.loaded,
            )
        })();
        self.terminal |= result.is_err();
        result
    }
}
struct Adapter<'a> {
    attempt: &'a mut Attempt,
    level: &'a mut LevelState,
    assets: &'a Assets,
}
impl Owner for Adapter<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.attempt.read(self.level, pc, address, width)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.attempt.write(
            self.level,
            Store {
                pc,
                address,
                width,
                value,
            },
        )
    }
    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        match (call.pc, call.target, call.arguments) {
            (0x10170, 0x60B44, Arguments::One(0)) | (0x10178, 0x60DDC, Arguments::One(0)) => {
                self.attempt
                    .services
                    .cd_call(
                        self.attempt
                            .table
                            .as_mut()
                            .ok_or_else(|| error("menu leave table"))?,
                        if call.target == 0x60B44 {
                            hp2_potter_actors::sound_native_machine::CdCall::CompletionCallback(0)
                        } else {
                            hp2_potter_actors::sound_native_machine::CdCall::SectorCallback(0)
                        },
                        128,
                    )
                    .map_err(error)?;
            }
            (0x10180, 0x52414, Arguments::None) => {
                self.attempt
                    .services
                    .retire_table_52414(
                        self.attempt
                            .table
                            .as_mut()
                            .ok_or_else(|| error("menu leave table"))?,
                        128,
                        |_| {},
                    )
                    .map_err(error)?;
            }
            (0x10188, 0x60C7C, Arguments::One(3)) => {
                self.attempt
                    .services
                    .sdk_mode(
                        self.attempt
                            .table
                            .as_mut()
                            .ok_or_else(|| error("menu leave table"))?,
                        3,
                        |_| {},
                    )
                    .map_err(error)?;
            }
            (0x10348, 0x10844, Arguments::One(pointer)) => {
                let a = &mut self.attempt;
                a.table
                    .as_mut()
                    .ok_or_else(|| error("reload table"))?
                    .rollback_retired_scene(pointer, call.pc, |e| a.allocations.push(e))
                    .map_err(error)?;
            }
            (0x10350, 0x190F0, Arguments::None) => {
                self.attempt.reload_language(self.assets, self.level)?;
            }
            (0x10358, 0x4C30C, Arguments::None) => {
                for (pc, store, address) in
                    [(0x4C314, 0x4C320, 0x7F3F4), (0x4C324, 0x4C334, 0x7F3F8)]
                {
                    let base = self.attempt.allocate(0x1D40, pc)?;
                    self.write(store, address, 4, base)?;
                }
            }
            (0x10374, 0x52324, Arguments::None) => {
                let retired = self
                    .attempt
                    .table
                    .take()
                    .ok_or_else(|| error("reload table"))?;
                match self.attempt.services.reconstruct_retired(retired, |_| {}) {
                    Ok(table) => self.attempt.table = Some(table),
                    Err(failed) => {
                        let e = error(&failed.error);
                        self.attempt.reconstruction = Some(failed);
                        return Err(e);
                    }
                }
            }
            (0x103A4 | 0x103B8, 0x53580, Arguments::One(pointer))
            | (0x103C4, 0x53644, Arguments::One(pointer)) => {
                let raw = self
                    .assets
                    .executable
                    .bytes_at(pointer, 16)
                    .map_err(error)?;
                let name = std::ffi::CStr::from_bytes_until_nul(raw).map_err(error)?;
                if call.target == 0x53580 {
                    self.attempt.resident(name)?;
                } else {
                    self.attempt.master(name)?;
                }
            }
            (0x103DC | 0x103EC | 0x103FC, 0x5254C, Arguments::Three(driver, volume, scale)) => {
                self.attempt
                    .table()?
                    .set_driver_volume_5254c([driver, volume, scale], 128, |_| {})
                    .map_err(error)?;
            }
            (0x10408, 0x525EC, Arguments::One(mode)) => {
                self.attempt
                    .table()?
                    .set_output_mode_525ec(mode, |_| {})
                    .map_err(error)?;
            }
            (0x10430, 0x13B74, Arguments::One(value)) => {
                let projection = (value & 0xFFFF).wrapping_mul(3) >> 1;
                self.attempt.gte_controls.push((0x13B84, 26, projection));
                self.write(0x13B8C, 0x80230, 4, projection)?;
            }
            (0x10464, 0x111E0, Arguments::One(pointer)) => {
                self.write(0x111F0, 0x7DE64, 1, 1)?;
                self.write(0x111F4, 0x7DE08, 1, 1)?;
                for (pc, off, dest) in [
                    (0x11198, 0, 0x7DE09),
                    (0x111A4, 1, 0x7DE0A),
                    (0x111B0, 2, 0x7DE0B),
                    (0x111BC, 0, 0x7DE65),
                    (0x111C8, 1, 0x7DE66),
                    (0x111D4, 2, 0x7DE67),
                ] {
                    let v = self.read(pc - 8, pointer + off, 1)?;
                    self.write(pc, dest, 1, v)?;
                }
            }
            other => return Err(error(format!("unported outer reload call {other:?}"))),
        }
        Ok(0) //10328 discards all nested returns
    }
}
impl NativeScene {
    /// Exact already-executed source loading presents awaiting host display.
    pub fn has_loading_pictures(&self) -> bool {
        !self.reload_attempt.pictures.is_empty()
    }
    /// Carries the last real pad mapper across loading, which reads no gameplay input.
    pub fn set_loading_mapper(&mut self, mapper: hp2_potter_actors::input::MapperOutput) {
        self.reload_attempt.loading_mapper = Some(mapper);
    }
    /// Advances one actual loading present; it does not execute or advance the simulation.
    pub fn next_loading_picture(
        &mut self,
    ) -> Result<Option<hp2_potter_actors::input::MapperOutput>, ActorError> {
        self.reload_attempt.current_picture = None;
        let Some((pixels, count)) = self.reload_attempt.pictures.front_mut() else {
            self.reload_attempt.loading_mapper = None;
            return Ok(None);
        };
        let pixels = pixels.clone();
        *count = count
            .checked_sub(1)
            .ok_or_else(|| error("loading picture count"))?;
        if *count == 0 {
            self.reload_attempt.pictures.pop_front();
        }
        self.reload_attempt.current_picture = Some(pixels);
        self.reload_attempt
            .loading_mapper
            .ok_or_else(|| error("loading mapper missing"))
            .map(Some)
    }
    /// Read-only picture of the actual completed loading present currently on screen.
    pub fn loading_pixels(&self) -> Option<&[u16]> {
        self.reload_attempt
            .current_picture
            .as_deref()
            .map(Vec::as_slice)
    }
    /// Diagnostic readback of the original shown rectangle, including a failed reload prefix.
    pub fn transition_buffer_pixels(&self) -> Result<Vec<Option<u16>>, ActorError> {
        if let Some(a) = self.reload_attempt.as_ref() {
            a.session.inspect(|p| {
                let g = &p.globals;
                let rect = hp2_psx_gpu_subset::Rect {
                    x: g.read(0x5F130, 0x74AEC, 2)? as u16,
                    y: g.read(0x5F130, 0x74AEE, 2)? as u16,
                    w: g.read(0x5F130, 0x74AF0, 2)? as u16,
                    h: g.read(0x5F130, 0x74AF2, 2)? as u16,
                };
                p.graphics.store_image(rect)
            })?
        } else {
            let g = &self.parts.world.engine.words;
            let rect = hp2_psx_gpu_subset::Rect {
                x: g.read(0x5F130, 0x74AEC, 2)? as u16,
                y: g.read(0x5F130, 0x74AEE, 2)? as u16,
                w: g.read(0x5F130, 0x74AF0, 2)? as u16,
                h: g.read(0x5F130, 0x74AF2, 2)? as u16,
            };
            self.parts
                .vm
                .graphics_for_world(&self.parts.world)?
                .store_image(rect)
        }
    }
    /// Installs the pure CPU picture for the original buffer that the next present will show.
    /// Only the explicit book branch can request this transient VRAM bridge (ADR0040).
    pub fn import_transition_frame(
        &mut self,
        rectangle: hp2_psx_gpu_subset::Rect,
        pixels: &[u16],
    ) -> Result<(), ActorError> {
        if self.parts.world.engine.words.read(0x27EA4, 0x7F3C0, 1)? == 0
            || self.reload_attempt.transition_frame_ready
        {
            return Err(error("transition frame outside its single book request"));
        }
        self.parts
            .vm
            .import_transition_frame(&self.parts.world, rectangle, pixels)?;
        self.reload_attempt.transition_frame_ready = true;
        Ok(())
    }
    /// The continuous journal, including the loading prefix after its ownership leaves the World.
    pub fn journal(&self) -> &hp2_potter_actors::startup_events::StartupJournal {
        if let Some(attempt) = self.reload_attempt.as_ref()
            && let Some(history) = &attempt.history
        {
            return history.journal();
        }
        self.parts.initial.startup_journal()
    }
    /// Execute the source reload using the completed leave's actual survivors. Any failure retains
    /// the attempted loader and makes retry terminal; reset remains an explicit application action.
    pub fn reload(&mut self) -> Result<(), ActorError> {
        let p = &mut self.parts;
        if let Some(attempt) = self.reload_attempt.as_mut() {
            if !attempt.menu_left || attempt.terminal {
                return Err(error("reload already attempted"));
            }
            let resources = attempt
                .game_over_handoff
                .take()
                .ok_or_else(|| error("menu reload WAD"))?
                .into_menu_reload_resources(&mut attempt.session, &p.level)?;
            attempt.resources = Some(resources);
            attempt
                .history
                .as_mut()
                .ok_or_else(|| error("menu reload history"))?
                .next_menu_reload(&attempt.session, &p.level)?;
            attempt.menu_left = false;
        } else {
            let owners =
                p.vm.take_reload_owners(&mut p.initial, &mut p.world, &mut p.level)?;
            let mut attempt = Attempt::new(owners);
            attempt.transition_frame_ready =
                std::mem::take(&mut self.reload_attempt.transition_frame_ready);
            self.reload_attempt.attempt = Some(Box::new(attempt));
        }
        let assets = self
            .reload_assets
            .as_ref()
            .ok_or_else(|| error("reload assets missing"))?;
        self.reload_attempt
            .as_mut()
            .ok_or_else(|| error("reload attempt"))?
            .run(assets, &mut p.level)?;
        if self
            .reload_attempt
            .as_ref()
            .is_some_and(|a| a.game_over_handoff.is_some())
        {
            self.scene_arguments = [0, 0, 999, 3];
            self.reload_count = self
                .reload_count
                .checked_add(1)
                .ok_or_else(|| error("reload generation overflow"))?;
            return Ok(());
        }
        let attempt = self
            .reload_attempt
            .as_mut()
            .ok_or_else(|| error("reload attempt"))?;
        let loaded = attempt
            .loaded
            .take()
            .ok_or_else(|| error("reload constructed scene"))?;
        let owners = match loaded.into_world_owners() {
            Ok(owners) => owners,
            Err(prefix) => {
                attempt.loaded = Some(*prefix);
                return Err(error("reload materialization incomplete"));
            }
        };
        // Binding keeps this exact LevelState. Only the retired scene-bound World/VM/pools change.
        let attempt = self
            .reload_attempt
            .take()
            .ok_or_else(|| error("reload attempt"))?;
        let arguments = attempt
            .next_arguments
            .ok_or_else(|| error("reload arguments"))?;
        let wad_offset = attempt
            .wad_data_offset
            .ok_or_else(|| error("reload catalog offset"))?;
        let Attempt {
            table, services, ..
        } = *attempt;
        let mut bound = frame::bind_owners(
            owners,
            &p.level,
            table.ok_or_else(|| error("reload table"))?,
            services,
        )?;
        // ADR 0054's BIOS halfword is outside the descriptor storage reset by 539D0.
        // Transfer its existing value along with the surviving machine state.
        if let (Some(previous), Some(next)) = (&p.world.effects, &mut bound.world.effects) {
            next.nodes.null_refs = previous.nodes.null_refs;
        }
        p.initial = bound.initial;
        p.world = bound.world;
        p.vm = bound.vm;
        self.reload_attempt.pictures =
            p.vm.take_loading_pictures(&p.world)?
                .into_iter()
                .map(|(presents, count)| (std::rc::Rc::new(presents), count))
                .collect();
        p.driver = hp2_potter_actors::startup_driver::StartupDriver::new();
        self.script_image = bound.script_image;
        self.object_layout = bound.object_layout;
        self._remaining_physical = bound.remaining_physical;
        self._loading_stores = bound.loading_stores;
        self.presentation = bound.presentation;
        self.scene_arguments = arguments;
        self.wad_data_offset = wad_offset;
        self.reload_count = self
            .reload_count
            .checked_add(1)
            .ok_or_else(|| error("reload generation overflow"))?;
        Ok(())
    }
}

impl NativeScene {
    /// Whether the actual282B4 menu resource is retained instead of an actor scene.
    pub fn game_over_active(&self) -> bool {
        self.reload_attempt
            .as_ref()
            .is_some_and(|a| a.game_over_handoff.is_some())
    }
    /// Drop mode-six observations in bounded mode; keep all device and current-byte authority.
    pub(crate) fn compact_game_over_diagnostics(&mut self) -> Result<(), ActorError> {
        if let Some(a) = self
            .reload_attempt
            .as_mut()
            .filter(|a| a.game_over_handoff.is_some())
        {
            a.stores.clear();
            a.gte_controls.clear();
            a.services.discard_diagnostics();
            a.session.update(|p| {
                p.stores.clear();
                p.graphics.discard_diagnostics();
                Ok(())
            })?;
        }
        Ok(())
    }
    /// Actual mode, selected menu item and completed27220 calls, for read-only route diagnostics.
    pub fn game_over_state(&self) -> Result<Option<(u32, u32, u64)>, ActorError> {
        let Some(a) = self
            .reload_attempt
            .as_ref()
            .filter(|a| a.game_over_handoff.is_some())
        else {
            return Ok(None);
        };
        a.session.inspect(|p| {
            Ok(Some((
                p.globals.read(0, 0x7DBB8, 4)?,
                p.globals.read(0, 0x7DC96, 1)?,
                a.menu_frames,
            )))
        })?
    }
    /// One real mode-six frame. A true result means27220 selected10160 and the next state loader.
    /// No gameplay tick, actor callback, camera pass or LCG tail runs in this dispatch mode.
    pub fn game_over_frame(
        &mut self,
        buttons: u16,
        vsyncs: u32,
    ) -> Result<
        (
            hp2_potter_actors::input::MapperOutput,
            bool,
            hp2_potter_actors::sound_native_machine::AudioBatch,
        ),
        ActorError,
    > {
        let a = self
            .reload_attempt
            .as_mut()
            .filter(|a| a.game_over_handoff.is_some())
            .ok_or_else(|| error("Game Over frame without menu"))?;
        if a.terminal {
            return Err(error("terminal Game Over frame"));
        }
        let assets = self
            .reload_assets
            .as_ref()
            .ok_or_else(|| error("Game Over assets"))?;
        let result = (|| {
            let left = game_over::frame(a, assets, &mut self.parts.level, buttons, vsyncs)?;
            a.menu_frames = a
                .menu_frames
                .checked_add(1)
                .ok_or_else(|| error("menu frame overflow"))?;
            let mapper = game_over::mapper(a)?;
            if left {
                outer::leave_frame(&mut Adapter {
                    attempt: a,
                    assets,
                    level: &mut self.parts.level,
                })?;
                a.menu_left = true;
            }
            let audio = a
                .services
                .take_audio()
                .ok_or_else(|| error("menu audio owner"))?;
            Ok((mapper, left, audio))
        })();
        a.terminal |= result.is_err();
        result
    }
    /// Pure display readback of the existing GP0/VRAM receiver. All menu drawing was performed
    /// by the original packet/font/frame calls; capture does not redraw or advance any owner.
    pub fn game_over_pixels(&self) -> Result<Option<Vec<u16>>, ActorError> {
        let Some(a) = self
            .reload_attempt
            .as_ref()
            .filter(|a| a.game_over_handoff.is_some())
        else {
            return Ok(None);
        };
        a.session.inspect(|p| {
            let toggle = p.globals.read(0, 0x7CB94, 4)?;
            let env = 0x7DDB0 + toggle * 20;
            let x = p.globals.read(0, env, 2)? as u16;
            let y = p.globals.read(0, env + 2, 2)? as u16;
            let stream = p
                .graphics
                .gpu()
                .stream()
                .ok_or_else(|| error("menu GP0 receiver"))?;
            stream
                .gpu()
                .vram()
                .read_rect(hp2_psx_gpu_subset::Rect {
                    x,
                    y,
                    w: 512,
                    h: 240,
                })
                .map(Some)
                .map_err(error)
        })?
    }
}
