//! Table6FF60 mode-six entry; this never executes the state-two27E88 tail.
use super::*;
mod frame;
mod graphics;
pub(super) use frame::{frame, mapper};
pub(in crate::native_startup::reload) fn root_graphics(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    frame::root_graphics(&mut Entry { a, assets, level })
}
pub(in crate::native_startup::reload) fn root_begin(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    hp2_potter_actors::startup_frame_begin::execute_10720(&mut Entry { a, assets, level })
}
use hp2_potter_actors::startup_gpu_upload::Rectangle;
use hp2_potter_actors::startup_graphics_device::{ImageSource, Operation};
use hp2_potter_actors::{startup_fade_state as fade, startup_game_over as source};
pub(super) fn entry(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
) -> Result<(), ActorError> {
    source::entry(&mut Entry { a, assets, level })
}
struct Entry<'a> {
    a: &'a mut Attempt,
    assets: &'a Assets,
    level: &'a mut LevelState,
}
impl source::Owner for Entry<'_> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.read_mem(pc, address, width)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.write_mem(pc, address, width, value)
    }
    fn restore_saved(&mut self) -> Result<(), ActorError> {
        self.a
            .history
            .as_mut()
            .ok_or_else(|| error("Game Over current history"))?
            .restore_saved_current(&self.a.session, self.level)
    }
    fn call(&mut self, call: source::Call) -> Result<u32, ActorError> {
        match call {
            source::Call::Reset => self
                .a
                .history
                .as_mut()
                .ok_or_else(|| error("Game Over history"))?
                .begin_retained_scene(&mut self.a.session, self.level, 2000)?,
            source::Call::Image => self.image()?,
            source::Call::Wad => {
                self.a.ensure_loading_callback()?;
                self.a
                    .prepare_wad(self.assets, self.level, [0, 0, 999, 3])?;
                self.a
                    .wad
                    .as_mut()
                    .ok_or_else(|| error("Game Over WAD"))?
                    .run(
                        wad::Context {
                            session: &mut self.a.session,
                            services: &mut self.a.services,
                            table: self
                                .a
                                .table
                                .as_mut()
                                .ok_or_else(|| error("Game Over table"))?,
                            level: self.level,
                            executable: &self.assets.executable,
                            reflection: &self.assets.reflection,
                            font_tables: &self.assets.font_tables,
                            loading_bar: &self.assets.loading_bar,
                        },
                        wad::Input {
                            arguments: [0, 0, 999, 3],
                            language: 0,
                            operations: 2_000_000,
                            copy: hp2_potter_actors::startup_archive_read::CopyBudget::FromLength,
                            io: 128,
                            ordinary: 128,
                            uploads: 4,
                        },
                    )?;
                let wad = self.a.wad.take().ok_or_else(|| error("Game Over WAD"))?;
                let mut handoff = wad
                    .into_handoff()
                    .map_err(|_| error("Game Over WAD incomplete"))?;
                let world = handoff.world();
                self.a.history = Some(handoff.take_retained_history(&self.a.session, self.level)?);
                self.a.game_over_handoff = Some(handoff);
                return Ok(world);
            }
            source::Call::LoaderFade => fade::execute_275d0(self, 2, |_| {})?,
            source::Call::Gate => {
                return hp2_potter_actors::startup_ui_gates::execute_283bc(self, 100, 120);
            }
            source::Call::Text {
                pointer,
                x,
                y,
                color,
            } => self.text(pointer, x, y, color)?,
            source::Call::Background => self.background()?,
            source::Call::FadeActive => return fade::execute_299a8(self),
            source::Call::Fade => fade::execute_select(self, 1, |_| {})?,
            source::Call::SoundSelect(argument) => {
                let session = &self.a.session;
                return self
                    .a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("menu sound table"))?
                    .with_aux_request(|table, request| {
                        session.inspect(|p| {
                            let mut selector = table.language_selector(&p.globals);
                            hp2_potter_actors::startup_sound_select::prepare(
                                request,
                                &mut selector,
                                0,
                                argument,
                                |_| {},
                            )
                        })?
                    });
            }
            source::Call::SoundPlay => {
                let services = &mut self.a.services;
                return self
                    .a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("menu sound table"))?
                    .with_aux_request(|table, request| {
                        services
                            .start(table, 0, request, 0x807FFB00, 128, &mut |_| {})
                            .map(|v| v as u32)
                            .map_err(error)
                    });
            }
        }
        Ok(0)
    }
}
impl Entry<'_> {
    fn image(&mut self) -> Result<(), ActorError> {
        let name = self.assets.executable.c_string_at(0x7D0A0)?;
        self.a.open(&std::ffi::CString::new(name).map_err(error)?)?;
        let call = hp2_potter_fe_image::LoaderCall {
            a1: 0x10000,
            a2: 512,
            a3: 240,
            image_x: 512,
            image_y: 256,
            clut_x: 0,
            clut_y: 0,
            mode: 0,
        };
        let bytes = u32::try_from(call.image_read_len().map_err(error)?).map_err(error)?;
        let base = self.a.allocate(bytes, 0x11A60)?;
        self.a.scratch = Some(Scratch {
            base,
            bytes: vec![None; bytes as usize],
        });
        self.a
            .reader
            .as_mut()
            .ok_or_else(|| error("Game Over image reader"))?
            .read(
                &mut self.a.services,
                self.a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("Game Over image table"))?,
                self.a
                    .scratch
                    .as_mut()
                    .ok_or_else(|| error("Game Over image scratch"))?,
                Read {
                    address: base,
                    bytes,
                    copy_budget: hp2_potter_actors::startup_archive_read::copy_budget(bytes)?,
                    io_budget: 128,
                },
            )?;
        let raw = self
            .a
            .scratch
            .as_ref()
            .ok_or_else(|| error("Game Over image scratch"))?
            .bytes
            .iter()
            .copied()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error("Game Over image incomplete"))?;
        let loaded = call.load(None, &raw).map_err(error)?;
        for transfer in loaded.image {
            let known = vec![true; transfer.words.len()];
            let image = ImageSource::new(base, &transfer.words, &known)?;
            self.a.image_op(Operation::DrawSync(0), image)?;
            self.a.image_op(
                Operation::LoadImage {
                    rectangle: Rectangle::Local([transfer.x, transfer.y, transfer.w, transfer.h]),
                    pixels: base,
                },
                image,
            )?;
            self.a.image_op(Operation::DrawSync(0), image)?;
        }
        self.a.close()?;
        self.a
            .table
            .as_mut()
            .ok_or_else(|| error("Game Over image rollback"))?
            .rollback_scene_address_observed(
                call.free_pointer(base).map_err(error)?,
                0x11D44,
                |e| self.a.allocations.push(e),
            )
            .map_err(error)?;
        self.a.scratch = None;
        Ok(())
    }
}
impl fade::Owner for Entry<'_> {
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read_mem(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(pc, a, w, v)
    }
    fn call(&mut self, call: fade::Call) -> Result<u32, ActorError> {
        match call {
            fade::Call::VSync60EBC { .. } => self
                .a
                .services
                .vsync(
                    self.a
                        .table
                        .as_mut()
                        .ok_or_else(|| error("Game Over fade table"))?,
                    0,
                    128,
                )
                .map_err(error),
            fade::Call::Sound52520 { a0, a1 } => {
                self.a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("Game Over fade table"))?
                    .set_volume_ramp_52520([a0, a1], |_| {})
                    .map_err(error)?;
                Ok(0)
            }
            fade::Call::Draw29768 => {
                hp2_potter_actors::startup_fade_draw::execute_29768(self)?;
                Ok(0)
            }
            fade::Call::Dynamic2B500 {
                target: 0x29EAC | 0x2A298,
            } => {
                let fade::Call::Dynamic2B500 { target } = call else {
                    return Err(error("menu iris"));
                };
                hp2_potter_actors::startup_iris_fade::execute(self, target == 0x2A298)?;
                Ok(0)
            }
            fade::Call::Dynamic2B500 {
                target: 0x2B2D0 | 0x2B338,
            } => {
                let fade::Call::Dynamic2B500 { target } = call else {
                    return Err(error("menu striped fade"));
                };
                hp2_potter_actors::startup_striped_fade::execute(self, target == 0x2B338)?;
                Ok(0)
            }
            other => Err(error(format!("Game Over loader fade {other:?}"))),
        }
    }
}
