//!10720, mode-six29590/27220 and5A66C on retained menu owners; no game tick or RNG tail.
use super::*;
use hp2_potter_actors::{
    input, startup_frame_begin as begin, startup_frame_end as end,
    startup_frame_packets as packets, startup_outer_leaves as leaves, startup_ui_gates as gates,
};

pub(super) fn root_graphics(e: &mut Entry<'_>) -> Result<(), ActorError> {
    packets::execute_141b8(e)?;
    packets::execute_11474(e)?;
    let toggle = e.read_mem(0x142B4, 0x7DB50, 4)?;
    e.packet_op(Operation::DrawOt(
        0x861C4u32.wrapping_add(toggle << 12).wrapping_sub(4),
    ))
}
pub(in crate::native_startup::reload) fn mapper(
    a: &Attempt,
) -> Result<input::MapperOutput, ActorError> {
    a.session.inspect(|p| {
        let r = |x, w| p.globals.read(0, x, w);
        Ok(input::MapperOutput {
            pad: r(0x7DF14, 4)?,
            actions: r(0x7DF94, 4)?,
            angle: r(0x7DF5C, 2)? as u16,
            magnitude: r(0x7DF34, 4)?,
            camera_yaw: r(0x7DF10, 2)? as u16,
            stick_x: r(0x7DF78, 4)?,
            stick_y: r(0x7DF74, 4)?,
            mode: r(0x7DF68, 4)?,
        })
    })?
}
pub(in crate::native_startup::reload) fn frame(
    a: &mut Attempt,
    assets: &Assets,
    level: &mut LevelState,
    buttons: u16,
    vsyncs: u32,
) -> Result<bool, ActorError> {
    let mut e = Entry { a, assets, level };
    e.a.menu_buttons = buttons;
    begin::execute_10720(&mut e)?;
    leaves::execute_13af4(&mut e, |_| {})?;
    //295A8 ->13B20. Use exactly the same scalar equations; no28B80 tick runs in mode6.
    let previous = e.read_mem(0x13B20, 0x7DF98, 4)?;
    let actions = e.read_mem(0x13B24, 0x7DF94, 4)?;
    let ticks = e.read_mem(0x13B2C, 0x7E534, 4)?;
    for (pc, a, v) in [
        (0x13B38, 0x7DF8C, !previous & actions),
        (0x13B44, 0x7DF88, previous & !actions),
        (0x13B48, 0x7DF98, actions),
    ] {
        e.write_mem(pc, a, 4, v)?;
    }
    if ticks == 0 {
        let previous = e.read_mem(0x13B54, 0x7DFA8, 4)?;
        let current = e.read_mem(0x13B58, 0x7DFAC, 4)?;
        e.write_mem(0x13B64, 0x7DF64, 4, !previous & current)?;
        e.write_mem(0x13B68, 0x7DFA8, 4, current)?;
    }
    if source::post(&mut e)? != 0 {
        return Ok(true);
    }
    // The ordinary unpaused23FDC caller follows the post dispatch even in mode6.
    if e.read_mem(0x10128, 0x7DBD0, 4)? == 0 {
        hp2_potter_actors::startup_tpsx_frame_table::run_no_work(
            &e.a.session.inspect(|p| p.globals.clone())?,
            |_| {},
        )?;
    }
    let previous = e.read_mem(0, 0x7F278, 4)?;
    while e
        .a
        .services
        .game_counter(
            e.a.table
                .as_mut()
                .ok_or_else(|| error("menu counter table"))?,
        )
        .map_err(error)?
        .wrapping_sub(previous)
        < vsyncs
    {
        e.vsync()?;
    }
    end::execute_owner(&mut e)?;
    Ok(false)
}
impl Entry<'_> {
    pub(super) fn read_mem(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        if a == 0x8034C
            || matches!(
                pc,
                0x27278 | 0x272B4 | 0x272E8 | 0x27318 | 0x27348 | 0x283FC | 0x2841C | 0x28434
            )
        {
            return self.a.session.inspect(|p| p.language.read_word(a))?;
        }
        if pc == 0x13880
            && let Some(h) = &mut self.a.game_over_handoff
        {
            h.retain_menu_player_heading(&mut self.a.session, self.level, a)?;
        }
        if let Some(h) = &self.a.game_over_handoff {
            let physical = h.physical();
            if a >= physical.base() {
                // Physical packet arrays have already moved to the shared scalar/packet owner.
                if self
                    .a
                    .menu_packet_spans
                    .iter()
                    .any(|&(base, n)| a >= base && a < base + n)
                {
                    return self.a.session.inspect(|p| p.globals.read(pc, a, w))?;
                }
                return physical.read(pc, a, u32::from(w));
            }
        }
        self.a.read(self.level, pc, a, w)
    }
    pub(super) fn write_mem(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if (0x7E484..0x7E4A4).contains(&a) {
            self.a
                .table
                .as_mut()
                .ok_or_else(|| error("menu auxiliary request"))?
                .with_aux_request(|_, r| match w {
                    2 => r.write_half(pc, a - 0x7E484, v as u16, &mut |_| {}),
                    4 => r.write_word(pc, a - 0x7E484, v, &mut |_| {}),
                    _ => Err(error("menu auxiliary width")),
                })?;
            return Ok(());
        }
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
    fn vsync(&mut self) -> Result<u32, ActorError> {
        self.a
            .services
            .vsync(
                self.a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("menu VSync table"))?,
                0,
                128,
            )
            .map_err(error)
    }
    fn packet_op(&mut self, op: Operation) -> Result<(), ActorError> {
        let session = &mut self.a.session;
        self.a
            .services
            .with_graphics_clock(
                self.a
                    .table
                    .as_mut()
                    .ok_or_else(|| error("menu graphics table"))?,
                |clock| {
                    session
                        .update(|p| p.graphics.execute(&mut p.globals, clock, op))
                        .map_err(|e| {
                            hp2_potter_actors::sound_native_machine::Error::Loading(Box::new(e))
                        })
                },
            )
            .map(|_| ())
            .map_err(error)
    }
    pub(super) fn text(
        &mut self,
        pointer: u32,
        mut x: u32,
        y: u32,
        color: u32,
    ) -> Result<(), ActorError> {
        let units = self.a.session.inspect(|p| p.language.text(pointer))??;
        self.a.session.update(|p| {
            let font = p.text.loaded_mut()?;
            for code in units {
                x = x.wrapping_add(font.draw_loading_glyph_physical(
                    &mut p.globals,
                    [u32::from(code), x, y, color.wrapping_mul(0x010101)],
                    &mut |_| {},
                )?);
            }
            Ok(())
        })
    }
}
impl begin::Owner for Entry<'_> {
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, call: begin::Call) -> Result<(), ActorError> {
        match call {
            begin::Call::Clear141B8 => packets::execute_141b8(self),
            begin::Call::Input13208 { a0: 0 } => {
                let tables = hp2_potter_actors::math::Tables::new(&self.assets.executable)?;
                let thresholds = input::Thresholds::from_executable(&self.assets.executable)?;
                let camera = self.read_mem(0, 0x7DB0E, 2)? as u16;
                let previous = self.read_mem(0, 0x7DF68, 4)?;
                let buttons = self.a.menu_buttons;
                let mapped = input::map_digital_with_heading(
                    &tables,
                    buttons,
                    input::PadKind::Digital,
                    thresholds,
                    camera,
                    || {
                        let player = self.read_mem(0x13860, 0x7DCA0, 4)?;
                        if player == 0 {
                            Ok(None)
                        } else {
                            self.read_mem(0x13880, player.wrapping_add(0x28), 4)
                                .map(|v| Some(v as i32))
                        }
                    },
                    previous,
                )?;
                // The established digital mapper returns typed output rather than per-store
                // history. Materialize those same aliases for the generic menu memory view.
                self.a.session.update(|p| {
                    for (a, w, v) in [
                        (0x7DF14, 4, mapped.pad),
                        (0x7DF94, 4, mapped.actions),
                        (0x7DF5C, 2, u32::from(mapped.angle)),
                        (0x7DF34, 4, mapped.magnitude),
                        (0x7DF10, 2, u32::from(mapped.camera_yaw)),
                        (0x7DF78, 4, mapped.stick_x),
                        (0x7DF74, 4, mapped.stick_y),
                        (0x7DF68, 4, mapped.mode),
                    ] {
                        p.globals.write(0, a, w, v)?;
                    }
                    Ok(())
                })?;
                Ok(())
            }
            begin::Call::Fade2B4D4 => fade::execute_draw(self, |_| {}),
            begin::Call::Sound52658 => {
                let zone = self.read_mem(0x52660, 0x7F280, 4)?;
                self.a
                    .services
                    .update_zone(
                        self.a
                            .table
                            .as_mut()
                            .ok_or_else(|| error("menu zone table"))?,
                        hp2_potter_actors::sound_native_table::ZoneUpdate {
                            requested_mask: 1u32.wrapping_shl(zone),
                            parameter_address: 0x807FFB00,
                            budget: 128,
                        },
                        |_| {},
                    )
                    .map_err(error)
            }
            c => Err(error(format!("menu entry call {c:?}"))),
        }
    }
}
impl packets::GenericOwner for Entry<'_> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read_mem(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read_mem(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read_mem(p, a, 4)
    }
    fn read_masked_word(&mut self, p: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.a
            .session
            .inspect(|s| s.globals.read_masked_word(p, a, m))?
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, c: packets::Call) -> Result<(), ActorError> {
        match c {
            packets::Call::ClearOt5EA00 { ot, length } => {
                self.packet_op(Operation::ClearOt { ot, length })
            }
            packets::Call::DisplayEnv5EC38 { display, .. } => {
                self.packet_op(Operation::DisplayEnv(display))
            }
            packets::Call::DrawOt5EB08 { ot } => self.packet_op(Operation::DrawOt(ot)),
            packets::Call::VSync60EBC { .. } => self.vsync().map(|_| ()),
            packets::Call::Call5E760 {
                record,
                red,
                green,
                blue,
            } => self.packet_op(Operation::ClearImage {
                rectangle: Rectangle::Memory(record),
                color: [u32::from(red), u32::from(green), u32::from(blue)],
                high_bit: false,
            }),
            packets::Call::FontEnd5B354 => {
                let session = &mut self.a.session;
                self.a
                    .services
                    .with_graphics_clock(
                        self.a
                            .table
                            .as_mut()
                            .ok_or_else(|| error("menu font table"))?,
                        |clock| {
                            session
                                .update(|p| {
                                    p.graphics.finish_loading_font(
                                        &mut p.globals,
                                        p.text.loaded_mut()?,
                                        clock,
                                    )
                                })
                                .map_err(|e| {
                                    hp2_potter_actors::sound_native_machine::Error::Loading(
                                        Box::new(e),
                                    )
                                })
                        },
                    )
                    .map_err(error)
            }
        }
    }
}
impl end::Owner for Entry<'_> {
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read_mem(p, a, w)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, c: end::Call) -> Result<(), ActorError> {
        match c {
            end::Call::DrawSync0 => self.packet_op(Operation::DrawSync(0)),
            end::Call::SoundTick52684 => self
                .a
                .services
                .tick(
                    self.a
                        .table
                        .as_mut()
                        .ok_or_else(|| error("menu tick table"))?,
                    hp2_potter_actors::sound_native_tick::Limits {
                        nodes: 64,
                        callbacks_per_node: 64,
                        dispatch: 1024,
                    },
                    128,
                    |_| {},
                )
                .map_err(error),
            end::Call::VSync0 => self.vsync().map(|_| ()),
            end::Call::SdkMode3 | end::Call::SdkMode0 => self
                .a
                .services
                .sdk_mode(
                    self.a
                        .table
                        .as_mut()
                        .ok_or_else(|| error("menu SDK table"))?,
                    if c == end::Call::SdkMode3 { 3 } else { 0 },
                    |_| {},
                )
                .map(|_| ())
                .map_err(error),
            end::Call::Present11474 => packets::execute_11474(self),
            end::Call::DrawUpload1429C => packets::execute_1429c(self),
        }
    }
}
impl leaves::Engine for Entry<'_> {
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read_mem(p, a, 4)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read_mem(p, a, 2).map(|v| v as u16)
    }
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read_mem(p, a, 1).map(|v| v as u8)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, c: leaves::Call) -> Result<(), ActorError> {
        Err(error(format!("menu edge callee {c:?}")))
    }
}
impl gates::Engine for Entry<'_> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read_mem(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read_mem(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read_mem(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write_mem(p, a, w, v)
    }
    fn call(&mut self, c: gates::Call) -> Result<u32, ActorError> {
        match c {
            gates::Call::Call1A340 { text, y, .. } => {
                let mut units = self.a.session.inspect(|p| p.language.text(text))??;
                units.push(0);
                self.a
                    .session
                    .update(|p| {
                        p.text.loaded_mut()?.draw_loading_centered_physical(
                            &mut p.globals,
                            &units,
                            y as i32,
                            [128; 3],
                            512,
                            &mut |_| {},
                        )
                    })
                    .map(|_| 0)
            }
            other => Err(error(format!("menu gate callee {other:?}"))),
        }
    }
}
