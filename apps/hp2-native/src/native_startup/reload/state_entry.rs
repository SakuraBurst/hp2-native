//! The reached27E88 entry and27AD0 direct-color mode-five loading image.
use super::*;
use hp2_potter_actors::{
    sound_native_machine::Error as MachineError,
    startup_gpu_upload::Rectangle,
    startup_graphics_device::{ImageSource, Operation},
};
impl Attempt {
    pub(super) fn arguments(&mut self, level: &mut LevelState) -> Result<[u32; 4], ActorError> {
        Ok([
            self.read(level, 0x27F88, 0x844C1, 1)?,
            self.read(level, 0x27F8C, 0x844C2, 1)?,
            self.read(level, 0x27F90, 0x844C4, 2)?,
            self.read(level, 0x27F94, 0x844C3, 1)?,
        ])
    }
    pub(super) fn state_entry(
        &mut self,
        assets: &Assets,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        match entry_routine(self.read(level, 0x10034, 0x7DBB8, 4)?)? {
            0x28114 => {
                hp2_potter_actors::startup_chapter::before_level(&mut super::main_menu::Entry {
                    a: self,
                    _assets: assets,
                    level,
                })?
            }
            0x282B4 => return super::game_over::entry(self, assets, level),
            0x27BE4 => {
                self.write(
                    level,
                    Store {
                        pc: 0x27BF0,
                        address: 0x802CC,
                        width: 4,
                        value: 0,
                    },
                )?;
                super::main_menu::before_level(self, assets, level)?;
            }
            0x280D4 => {
                hp2_potter_actors::startup_main_menu::select_world(&mut super::main_menu::Entry {
                    a: self,
                    _assets: assets,
                    level,
                })?;
                self.write(
                    level,
                    Store {
                        pc: 0x280B8,
                        address: 0x7E160,
                        width: 4,
                        value: 0,
                    },
                )?;
            }
            0x280AC => self.write(
                level,
                Store {
                    pc: 0x280B8,
                    address: 0x7E160,
                    width: 4,
                    value: 0,
                },
            )?,
            0x27D54 => super::main_menu::before_level(self, assets, level)?,
            0x28220 => super::main_menu::before_analysis_level(self, assets, level)?,
            0x281B8 => super::main_menu::before_memory_level(self, assets, level)?,
            _ => {}
        }
        self.level_entry(assets, level)
    }
    fn level_entry(&mut self, assets: &Assets, level: &mut LevelState) -> Result<(), ActorError> {
        if transition_requested(
            self.read(level, 0x27EA4, 0x7F3C0, 1)?,
            self.transition_frame_ready,
        )? {
            self.transition_image(assets, level)?;
        }
        self.history
            .as_mut()
            .ok_or_else(|| error("reload history"))?
            .begin_retained_scene(&mut self.session, level, 2000)?;
        let args = self.arguments(level)?;
        let mode = self.read(level, 0x16BA0, 0x7DBB8, 4)?;
        let mut stores = Vec::new();
        level.initialize_selected_observed(mode, args[1] as u8, args[2] as u16, |s| stores.push(s));
        for s in stores {
            self.write(level, s)?;
        }
        if outer::keep_scene(&mut Adapter {
            attempt: self,
            assets,
            level,
        })? {
            return Err(error("27ED4 retained frontend level entry is not ported"));
        }
        if self.read(level, 0x27EE0, 0x7E160, 4)? == 3 {
            return Err(error("unsupported retained-resource27EF0 branch"));
        }
        //27F20..27F7C: menu entry skips27AD0 while gp+1718 is zero.
        if (mode == 2 || mode == 3 || (mode == 1 && self.read(level, 0x27F3C, 0x7E030, 4)? != 0))
            && self.read(level, 0x27F68, 0x7F3C0, 1)? == 0
        {
            self.loading_image(assets, level)?;
        }
        self.ensure_loading_callback()?;
        let args = self.arguments(level)?;
        self.prepare_wad(assets, level, args)?;
        Ok(())
    }
    // 11668..119CC. Both buffers use the actual retired scene allocator; no reference image.
    fn transition_image(
        &mut self,
        assets: &Assets,
        level: &mut LevelState,
    ) -> Result<(), ActorError> {
        let values = [0x74AEC, 0x74AEE, 0x74AF0, 0x74AF2]
            .map(|address| self.read(level, 0x5F130, address, 2));
        let mut rectangle = [0u16; 4];
        for (destination, value) in rectangle.iter_mut().zip(values) {
            *destination = value? as u16;
        }
        if rectangle[2..] != [512, 240] {
            return Err(error("11668 shown rectangle dimensions"));
        }
        let allocation_start = self.allocations.len();
        let table = self.allocate(0x1000, 0x11684)?;
        let pixels = self.allocate(0x3C000, 0x11694)?;
        let rect = hp2_psx_gpu_subset::Rect {
            x: rectangle[0],
            y: rectangle[1],
            w: rectangle[2],
            h: rectangle[3],
        };
        let words = self
            .session
            .inspect(|p| p.graphics.store_image(rect))??
            .into_iter()
            .collect::<Option<Vec<u16>>>()
            .ok_or_else(|| error("11668 shown rectangle has unknown pixels"))?;
        // StoreImage is completed before the source DrawSync and conversion loops.
        self.graphics_sync()?;
        let mut offsets = [[0i8; 2]; 48];
        for (destination, source) in offsets
            .iter_mut()
            .zip(assets.executable.bytes_at(0x7CB98, 96)?.chunks_exact(2))
        {
            *destination = [source[0] as i8, source[1] as i8];
        }
        let image = hp2_potter_actors::startup_transition_image::convert(&words, &offsets)?;
        let image_words = image
            .indices
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>();
        let known = vec![true; image_words.len()];
        self.image_op(
            Operation::DrawSync(0),
            ImageSource::new(pixels, &image_words, &known)?,
        )?;
        self.image_op(
            Operation::LoadImage {
                rectangle: Rectangle::Local([0x300, 0, 0x100, 0xF0]),
                pixels,
            },
            ImageSource::new(pixels, &image_words, &known)?,
        )?;
        self.image_op(
            Operation::DrawSync(0),
            ImageSource::new(pixels, &image_words, &known)?,
        )?;
        self.session.update(|p| {
            p.graphics.load_local_image(
                hp2_psx_gpu_subset::Rect {
                    x: 0x300,
                    y: 0xFF,
                    w: 0x100,
                    h: 1,
                },
                &image.clut,
            )
        })?;
        self.graphics_sync()?;
        for (base, pc) in [(pixels, 0x119A8), (table, 0x119B0)] {
            self.table
                .as_mut()
                .ok_or_else(|| error("11668 allocator"))?
                .rollback_scene_address_observed(base, pc, |event| self.allocations.push(event))
                .map_err(error)?;
        }
        self.history
            .as_mut()
            .ok_or_else(|| error("11668 history"))?
            .record_transition_image(hp2_potter_actors::startup_transition_image::Report {
                rectangle,
                pixels: words,
                indices: image.indices,
                clut: image.clut.to_vec(),
                allocations: self
                    .allocations
                    .get(allocation_start..)
                    .ok_or_else(|| error("11668 allocation history"))?
                    .to_vec(),
            });
        Ok(())
    }
    fn graphics_sync(&mut self) -> Result<(), ActorError> {
        let session = &mut self.session;
        self.services
            .with_graphics_clock(
                self.table.as_mut().ok_or_else(|| error("11668 table"))?,
                |clock| {
                    session
                        .update(|p| {
                            p.graphics
                                .execute(&mut p.globals, clock, Operation::DrawSync(0))
                        })
                        .map_err(|e| MachineError::Loading(Box::new(e)))
                },
            )
            .map(|_| ())
            .map_err(error)
    }
    pub(super) fn ensure_loading_callback(&mut self) -> Result<(), ActorError> {
        if self.loading_callback_installed {
            return self
                .services
                .check_loading_session(&self.session)
                .map_err(error);
        }
        self.services
            .install_loading_service(self.session.callback()?)
            .map_err(error)?;
        self.loading_callback_installed = true;
        Ok(())
    }
    pub(super) fn prepare_wad(
        &mut self,
        assets: &Assets,
        level: &mut LevelState,
        args: [u32; 4],
    ) -> Result<(), ActorError> {
        self.services
            .write_loading_watchdog(0x27F9C, 0)
            .map_err(error)?;
        self.history
            .as_mut()
            .ok_or_else(|| error("reload history"))?
            .finish_retained_scene(&mut self.session, level, args, 2000)?;
        for (pc, offset) in [
            (0x1788C, 0x16D0),
            (0x17890, 0x16AC),
            (0x17894, 0x16E0),
            (0x17898, 0x16DC),
            (0x1789C, 0x16D4),
            (0x178A0, 0x16C0),
            (0x178A4, 0x16B0),
            (0x178A8, 0x16E4),
            (0x178AC, 0x16C4),
        ] {
            let address = 0x7C918 + offset;
            if address == 0x7DFF8 {
                self.services.write_loading_watchdog(pc, 0).map_err(error)?;
            } else {
                self.write(
                    level,
                    Store {
                        pc,
                        address,
                        width: 4,
                        value: 0,
                    },
                )?;
            }
        }
        self.resources
            .as_mut()
            .ok_or_else(|| error("reload resource owner"))?
            .reset_observed(|_| {})
            .map_err(error)?;
        let name = super::super::wad_name(&assets.executable, args)?;
        self.open(&std::ffi::CString::new(name).map_err(error)?)?;
        self.wad_data_offset = self.reader.as_ref().and_then(Reader::selected_offset);
        self.next_arguments = Some(args);
        self.wad = Some(wad::Construction::new(
            self.resources
                .take()
                .ok_or_else(|| error("reload resource owner"))?,
            &self.session,
            level,
        ));
        self.wad
            .as_mut()
            .ok_or_else(|| error("reload WAD"))?
            .attach_history(self.history.take().ok_or_else(|| error("reload history"))?)
            .map_err(|_| error("reload constructor history rejected"))?;
        Ok(())
    }
    fn loading_image(&mut self, assets: &Assets, level: &mut LevelState) -> Result<(), ActorError> {
        let exe_name = |a| -> Result<Vec<u8>, ActorError> {
            let b = assets.executable.bytes_at(a, 16).map_err(error)?;
            Ok(std::ffi::CStr::from_bytes_until_nul(b)
                .map_err(error)?
                .to_bytes()
                .to_vec())
        };
        let mut name = exe_name(0x7D06C)?;
        for i in 0..50 {
            let row = assets
                .executable
                .bytes_at(0x7CF70 + i * 5, 5)
                .map_err(error)?;
            if self.read(level, 0x27B10, 0x844C1, 1)? != u32::from(row[0]) {
                continue;
            }
            if self.read(level, 0x27B24, 0x844C2, 1)? != u32::from(row[1]) {
                continue;
            }
            if self.read(level, 0x27B38, 0x844C4, 2)? != u32::from(row[2]) {
                continue;
            }
            let odd = self.read(level, 0x27B4C, 0x7E028, 4)? & 1 != 0;
            let index = if odd && row[4] != 0 { row[4] } else { row[3] };
            let format = exe_name(0x7D078)?;
            if format != b"LOAD%d.IMG" {
                return Err(error("unsupported loading image name format"));
            }
            name = format!("LOAD{index}.IMG").into_bytes();
        }
        self.write(
            level,
            Store {
                pc: 0x27BA0,
                address: 0x7E034,
                width: 4,
                value: 0,
            },
        )?;
        let counter = self.read(level, 0x27B9C, 0x7E028, 4)?;
        self.write(
            level,
            Store {
                pc: 0x27BBC,
                address: 0x7E028,
                width: 4,
                value: counter.wrapping_add(1),
            },
        )?;
        self.open(&std::ffi::CString::new(name).map_err(error)?)?;
        let bytes = 512 * 240 * 2; //27BC0 direct16 call, signed halfword width/height are positive
        let base = self.allocate(bytes, 0x11A60)?;
        self.scratch = Some(Scratch {
            base,
            bytes: vec![None; bytes as usize],
        });
        self.reader
            .as_mut()
            .ok_or_else(|| error("loading image reader"))?
            .read(
                &mut self.services,
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                self.scratch
                    .as_mut()
                    .ok_or_else(|| error("loading image scratch"))?,
                Read {
                    address: base,
                    bytes,
                    copy_budget: hp2_potter_actors::startup_archive_read::copy_budget(bytes)?,
                    io_budget: 128,
                },
            )?;
        let raw = self
            .scratch
            .as_ref()
            .ok_or_else(|| error("loading image scratch"))?
            .bytes
            .iter()
            .copied()
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| error("loading image incomplete read"))?;
        let words = raw
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>();
        let known = vec![true; words.len()];
        let image = ImageSource::new(base, &words, &known)?;
        let current = self.read(level, 0x11CA0, 0x7CB94, 4)?;
        let x = self.read(
            level,
            0x11CC4,
            0x7DDF0u32.wrapping_add(current.wrapping_mul(92)),
            2,
        )?;
        let y = self.read(
            level,
            0x11CD0,
            0x7DDF2u32.wrapping_add(current.wrapping_mul(92)),
            2,
        )?;
        self.image_op(Operation::DrawSync(0), image)?;
        self.image_op(
            Operation::LoadImage {
                rectangle: Rectangle::Local([x as u16, y as u16, 512, 240]),
                pixels: base,
            },
            image,
        )?;
        self.image_op(Operation::DrawSync(0), image)?;
        let current = self.read(level, 0x11CFC, 0x7CB94, 4)? ^ 1;
        let y = self.read(
            level,
            0x11D20,
            0x7DDF2u32.wrapping_add(current.wrapping_mul(92)),
            2,
        )?;
        self.image_op(
            Operation::LoadImage {
                rectangle: Rectangle::Local([x as u16, y as u16, 512, 240]),
                pixels: base,
            },
            image,
        )?;
        self.image_op(Operation::DrawSync(0), image)?;
        self.close()?;
        let events = &mut self.allocations;
        self.table
            .as_mut()
            .ok_or_else(|| error("reload table"))?
            .rollback_scene_address_observed(
                hp2_potter_fe_image::LoaderCall {
                    a1: 0x10000,
                    a2: 512,
                    a3: 240,
                    image_x: 0,
                    image_y: 0,
                    clut_x: 0,
                    clut_y: 0,
                    mode: 5,
                }
                .free_pointer(base)
                .map_err(error)?,
                0x11D44,
                |e| events.push(e),
            )
            .map_err(error)?;
        self.scratch = None;
        Ok(())
    }
    pub(super) fn image_op(
        &mut self,
        operation: Operation,
        image: ImageSource<'_>,
    ) -> Result<(), ActorError> {
        let session = &mut self.session;
        self.services
            .with_graphics_clock(
                self.table.as_mut().ok_or_else(|| error("reload table"))?,
                |clock| {
                    session
                        .update(|p| {
                            p.graphics
                                .execute_with_image(&mut p.globals, clock, operation, image)
                        })
                        .map_err(|e| MachineError::Loading(Box::new(e)))
                },
            )
            .map(|_| ())
            .map_err(error)
    }
}

// Table6FF60 selects the entry before any loader side effect.
fn entry_routine(mode: u32) -> Result<u32, ActorError> {
    match mode {
        2 => Ok(0x27E88),
        3 => Ok(0x280AC),
        4 => Ok(0x280D4),
        6 => Ok(0x282B4),
        5 => Ok(0x281B8),
        1 => Ok(0x27D54),
        8 => Ok(0x27BE4),
        11 => Ok(0x28220),
        10 => Ok(0x28114),
        mode => Err(error(format!("unported state entry table6FF60 mode{mode}"))),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frontend_selection_uses_original_entry_table() {
        assert_eq!(entry_routine(1), Ok(0x27D54));
        assert_eq!(entry_routine(6), Ok(0x282B4));
        assert_eq!(entry_routine(2), Ok(0x27E88));
        assert!(entry_routine(7).is_err());
    }
}

fn transition_requested(book: u32, ready: bool) -> Result<bool, ActorError> {
    if book == 0 {
        return Ok(false);
    }
    if !ready {
        return Err(error(
            "27EA4 transition frame provider missing or shown state unavailable",
        ));
    }
    Ok(true)
}
#[cfg(test)]
mod transition_provider_tests {
    use super::*;
    #[test]
    fn transition_provider_is_required_only_for_the_book_branch() {
        assert!(matches!(transition_requested(0, false), Ok(false)));
        assert!(matches!(transition_requested(1, true), Ok(true)));
        assert!(
            matches!(transition_requested(1,false),Err(ActorError::Range(message)) if message.contains("27EA4 transition frame provider missing"))
        );
    }
}
