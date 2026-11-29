//! UI composition on the VM's retained text cache and the actual scene scalar owners.
use super::*;
#[path = "ui_image077.rs"]
mod image;
#[path = "ui_select078.rs"]
mod select_actors;
#[path = "ui_image078.rs"]
mod select_image;
use crate::startup_ui_owner::{self, Adapter, Call, Service, State};

fn create_tail_byte(
    memory: &crate::level_state::InitialMemory,
    address: u32,
) -> Result<u8, ActorError> {
    let byte = if address < crate::level_state::INITIAL_SAVED_ADDRESS {
        memory.read_current_u8(address)
    } else {
        memory.read_saved_u8(address)
    };
    match byte {
        Ok(b) => Ok(b),
        Err(crate::level_state::InitialMemoryError::MissingBytes { .. }) => Ok(0),
        Err(e) => Err(ActorError::Range(e.to_string())),
    }
}

pub(super) struct SceneUiService<'a> {
    select_wait: Option<SelectRead>,
    actor_order: Vec<usize>,
    objects: &'a mut [crate::world::ObjectEntry],
    actors: &'a mut [crate::world::Actor],
    guest: &'a crate::world::GuestMap,
    tables: &'a crate::math::Tables,
    raw_buttons: u16,
    raw_axes: Option<[u8; 4]>,
    player_heading: Result<Option<i32>, ActorError>,
    resources: crate::startup_ui_resources::UiResourceView<'a>,
    sound: &'a mut crate::startup_native_sound::NativeSound,
    graphics: Option<&'a mut crate::startup_graphics_device::runtime::Retained>,
    random: crate::math::Logged<'a>,
    script_frames: Option<&'a crate::initial_objects::FrameBlocks>,
    script_rows: Result<u32, ActorError>,
    script_resources: Option<&'a crate::initial_resource_owner::InitialResourceOwner>,
    source: crate::sound_native_table::DpsxMapping<'a>,
    world: &'a crate::startup_lifecycle::WorldOwner,
    vm: crate::startup_lifecycle::OwnerKey,
    observe: &'a std::cell::RefCell<&'a mut dyn FnMut(UiEvent)>,
}
/// Completed native UI effects in their original interleaving, including partial sound payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    /// A completed scalar, UI or packet store.
    Store(crate::effect_nodes::Store),
    /// A completed nested sound mutation.
    Sound(crate::startup_native_sound::Event),
}
impl Service for SceneUiService<'_> {
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError> {
        self.sound
            .services()
            .platform()
            .backend()
            .game_counter()
            .ok_or_else(|| ActorError::Range(format!("native UI game counter missing at {pc:#x}")))
    }
    fn resource_read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if pc == 0x29424 && address == 0x7FBC0 && width == 4 {
            return self.script_rows.clone();
        }
        if pc == 0x5979C && width == 4 {
            if let Some(bits) = self.source.bits(address, width) {
                return Ok(bits);
            }
            return self
                .script_frames
                .ok_or_else(|| ActorError::Range("59750 frame owner absent".into()))?
                .read_word(address)
                .map_err(|e| ActorError::Range(e.to_string()))
                .and_then(|v| match v {
                    crate::initial_objects::FramePayloadValue::Word(v) => Ok(v),
                    _ => Err(ActorError::Range("59750 text ID is not an integer".into())),
                });
        }
        if matches!(
            pc,
            0x5989C | 0x598B0 | 0x598C4 | 0x5998C | 0x599B8 | 0x58490
        ) {
            let owner = self
                .script_resources
                .ok_or_else(|| ActorError::Range("59750 resource owner absent".into()))?;
            if pc == 0x5989C && address == 0x7DFEC && width == 4 {
                return Ok(owner.current_global_pointer());
            }
            let table = owner
                .table()
                .map_err(|e| ActorError::Range(e.to_string()))?;
            if pc == 0x598B0 && width == 4 {
                let offset = address
                    .checked_sub(table.base())
                    .filter(|v| v % 4 == 0)
                    .ok_or_else(|| ActorError::Range("59750 table address".into()))?;
                return table
                    .entries()
                    .get((offset / 4) as usize)
                    .map(|e| e.record_pointer)
                    .ok_or_else(|| ActorError::Range("59750 table index".into()));
            }
            if width == 2 {
                for entry in table.entries() {
                    if entry.record_pointer == 0 {
                        continue;
                    }
                    let Some(offset) = address
                        .checked_sub(entry.record_pointer)
                        .filter(|n| n % 2 == 0)
                    else {
                        continue;
                    };
                    if offset == 0 {
                        return Ok(u32::from(entry.record.tag));
                    }
                    if let Some(value) = entry.record.halfwords.get((offset / 2 - 1) as usize) {
                        return Ok(u32::from(*value));
                    }
                }
            }
            return Err(ActorError::Range(format!(
                "59750 resource read {pc:x} at {address:x}/{width}"
            )));
        }
        self.resources.read(pc, address, width)
    }
    fn call(&mut self, _state: &mut State<'_>, call: Call) -> Result<u32, ActorError> {
        self.call_observed(_state, call, &mut |_| {})
    }
    fn call_observed(
        &mut self,
        state: &mut State<'_>,
        call: Call,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        match call {
            Call::Menu(crate::startup_main_menu::Call::OwnedCardImage(number)) => {
                self.owned_card_image(state, number, observe).map(|_| 0)
            }
            Call::Menu(crate::startup_main_menu::Call::SelectActorSounds(save)) => {
                self.select_actor_sounds(state, save, observe).map(|_| 0)
            }
            Call::Menu(crate::startup_main_menu::Call::SelectSound(0x52684, _)) => {
                self.sound.tick_paused_ui(&mut |event| {
                    if let crate::sound_native_table::TickEvent::Payload(s) = event {
                        (self.observe.borrow_mut())(UiEvent::Sound(
                            crate::startup_native_sound::Event::Group(s),
                        ));
                    }
                })?;
                self.sound.ui_sdk_poll(self.world, &self.vm)?;
                self.sound.ui_zone_from_words(&state.engine.words)?;
                self.call_observed(
                    state,
                    Call::Gate(crate::startup_ui_gates::Call::PollInput),
                    observe,
                )
            }
            Call::Menu(crate::startup_main_menu::Call::SelectSound(function, args)) => {
                self.select_sound(state, function, args, observe)
            }
            Call::Menu(crate::startup_main_menu::Call::StatusImage) => {
                self.status_image(state, observe).map(|_| 0)
            }
            Call::Menu(crate::startup_main_menu::Call::TinyImage) => {
                self.tiny_image(state, None, observe).map(u32::from)
            }
            Call::Gate(crate::startup_ui_gates::Call::SettleInput) => {
                for _ in 0..4 {
                    self.sound.ui_sdk_poll(self.world, &self.vm)?;
                    self.call_observed(
                        state,
                        Call::Gate(crate::startup_ui_gates::Call::PollInput),
                        observe,
                    )?;
                }
                Ok(0)
            }
            Call::Gate(crate::startup_ui_gates::Call::TickSound) => {
                self.sound.tick_paused_ui(&mut |event| {
                    if let crate::sound_native_table::TickEvent::Payload(s) = event {
                        (self.observe.borrow_mut())(UiEvent::Sound(
                            crate::startup_native_sound::Event::Group(s),
                        ));
                    }
                })?;
                Ok(0)
            }
            Call::Gate(crate::startup_ui_gates::Call::PollInput) => {
                let engine = &mut state.engine;
                engine.mapper = crate::input::map_digital_with_heading(
                    self.tables,
                    self.raw_buttons,
                    crate::input::host_pad_kind(&engine.words, self.raw_axes)?,
                    engine.thresholds,
                    engine.camera_angles[1],
                    || self.player_heading.clone(),
                    engine.mapper.mode,
                )?;
                Ok(0)
            }
            Call::Menu(crate::startup_main_menu::Call::SaveImage) => {
                self.save_image(state, observe)?;
                Ok(0)
            }
            Call::Menu(crate::startup_main_menu::Call::Random(ra)) => {
                use crate::math::Lcg;
                Ok(self.random.rand_at(ra))
            }
            Call::Menu(crate::startup_main_menu::Call::CardSync(mode)) => {
                let mut stores = Vec::new();
                let result = self.sound.card_sync(mode, &mut stores);
                for s in stores {
                    state.write(s.pc, s.address, s.width, s.value, &mut *observe)?;
                }
                result
            }
            Call::Menu(crate::startup_main_menu::Call::Card(request)) => {
                use crate::memcard::Request;
                let pointer = match request {
                    Request::Open { name, .. }
                    | Request::Create { name, .. }
                    | Request::Allocate { name, .. } => Some(name),
                    _ => None,
                };
                let mut name = Vec::new();
                if let Some(base) = pointer {
                    for i in 0..20 {
                        let b = if (0x7F484..0x7F6DC).contains(&base) {
                            state.read(0x63488, base + i, 1)?
                        } else {
                            self.resources.read(0x65400, base + i, 1)?
                        } as u8;
                        if b == 0 {
                            break;
                        }
                        name.push(b);
                    }
                }
                let name = String::from_utf8(name).map_err(|e| ActorError::Range(e.to_string()))?;
                let data = match request {
                    Request::Create { buffer, len, .. }
                    | Request::Transfer {
                        buffer,
                        len,
                        write: true,
                        ..
                    } => {
                        let mut data = Vec::with_capacity(len as usize);
                        for i in 0..len {
                            let address = buffer
                                .checked_add(i)
                                .ok_or_else(|| ActorError::Range("card buffer overflow".into()))?;
                            // ADR 0051 permits only unknown tail bytes, not arbitrary read failures.
                            let b = if matches!(request, Request::Create { .. }) && i >= 0x1580 {
                                let memory = state.level.initial_memory().ok_or_else(|| {
                                    ActorError::Range("card progress owner missing".into())
                                })?;
                                create_tail_byte(memory, address)?
                            } else {
                                state.read(0x6D28C, address, 1)? as u8
                            };
                            data.push(b);
                        }
                        Some(data)
                    }
                    _ => None,
                };
                let mut stores = Vec::new();
                let result = self.sound.card_operation(request, &name, data, &mut stores);
                for s in stores {
                    state.write(s.pc, s.address, s.width, s.value, &mut *observe)?;
                }
                result
            }
            Call::Menu(
                call @ (crate::startup_main_menu::Call::PauseSound
                | crate::startup_main_menu::Call::ResumeSound),
            ) => self.sound.ui_pause_drivers(
                (self.world, &self.vm),
                call == crate::startup_main_menu::Call::PauseSound,
                &mut |e| (self.observe.borrow_mut())(UiEvent::Sound(e)),
            ),
            Call::Menu(call) => {
                self.sound
                    .menu_operation((self.world, &self.vm), state.engine, call, observe)
            }
            Call::Dialogue { call, .. } => self.sound.dialogue_operation(
                (self.world, &self.vm),
                state.engine,
                self.source,
                call,
                observe,
                &mut |e| (self.observe.borrow_mut())(UiEvent::Sound(e)),
            ),
            Call::Gate(
                call @ (crate::startup_ui_gates::Call::Call52488
                | crate::startup_ui_gates::Call::Call524D4),
            ) => self.sound.ui_pause_drivers(
                (self.world, &self.vm),
                call == crate::startup_ui_gates::Call::Call52488,
                &mut |e| (self.observe.borrow_mut())(UiEvent::Sound(e)),
            ),
            Call::Gate(crate::startup_ui_gates::Call::Call52B2C) => self
                .sound
                .table()
                .ui_status_52b2c()
                .map_err(|e| ActorError::Range(e.to_string())),
            _ => Err(ActorError::Unsupported {
                what: format!("native UI service boundary {call:?}"),
                site: None,
            }),
        }
    }
}

struct NativeUiService<'a, S> {
    private_ascii: Option<(u32, Vec<u8>)>,
    text: &'a mut crate::startup_native_text::NativeText,
    world: &'a crate::startup_lifecycle::WorldOwner,
    vm: crate::startup_lifecycle::OwnerKey,
    format: &'a crate::startup_hud_number::DecimalFormat,
    language: Option<&'a crate::startup_language_text::LanguageText>,
    external: &'a mut S,
}
impl<S: Service> Service for NativeUiService<'_, S> {
    fn private_ascii(&self, address: u32) -> Result<&[u8], ActorError> {
        self.private_ascii
            .as_ref()
            .filter(|(base, _)| *base == address)
            .map(|(_, bytes)| bytes.as_slice())
            .ok_or_else(|| {
                ActorError::Range(format!("UI private ASCII frame missing at {address:#x}"))
            })
    }
    fn ascii_unit(&mut self, state: &mut State<'_>, byte: u8) -> Result<u16, ActorError> {
        self.text
            .map_bound_ascii((self.world, &self.vm), &state.engine.words, byte)
    }
    fn plain_units(
        &mut self,
        state: &mut State<'_>,
        text: &[u16],
        position: [u32; 2],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.text.draw_bound_plain_physical(
            (self.world, &self.vm),
            &mut state.engine.words,
            text,
            (position, false),
            observe,
        )
    }
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError> {
        self.external.game_counter(pc)
    }
    fn resource_read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.external.resource_read(pc, address, width)
    }
    fn call(&mut self, state: &mut State<'_>, call: Call) -> Result<u32, ActorError> {
        self.call_observed(state, call, &mut |_| {})
    }
    fn call_observed(
        &mut self,
        state: &mut State<'_>,
        call: Call,
        observe: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        if let Call::Hud(crate::startup_hud_frame::Call::Call610CC {
            pc: 0x2F890,
            args: [destination, 0x7D568, value],
        }) = call
        {
            let bytes = self.format.format_width_two(value);
            let length = u32::try_from(bytes.len() - 1)
                .map_err(|_| ActorError::Range("2F890 private ASCII length".into()))?;
            self.private_ascii = Some((destination, bytes));
            return Ok(length);
        }
        if let Call::Hud(crate::startup_hud_frame::Call::Call6577C { buffer, .. }) = call {
            return u32::try_from(self.private_ascii(buffer)?.len() - 1)
                .map_err(|_| ActorError::Range("6577C private ASCII length".into()));
        }
        if let Call::DialogueGlyph(args) = call {
            return self.text.draw_bound_glyph_physical(
                (self.world, &self.vm),
                &mut state.engine.words,
                args,
                observe,
            );
        }
        if let Call::Menu(crate::startup_main_menu::Call::CardSlotText(
            [progress, ticks, color, anchor],
        )) = call
        {
            for (ascii, y, x) in [
                (self.format.format_card_percentage(progress), 175, anchor),
                (
                    self.format.format_card_time(ticks),
                    195,
                    anchor.wrapping_sub(18),
                ),
            ] {
                let mut units = Vec::new();
                for b in ascii.bytes() {
                    units.push(self.text.map_bound_ascii(
                        (self.world, &self.vm),
                        &state.engine.words,
                        b,
                    )?);
                }
                let mut width = 0u32;
                for &code in &units {
                    width = width.wrapping_add(u32::from(
                        self.text
                            .cache()
                            .glyph_width(code)
                            .map_err(|e| ActorError::Range(e.to_string()))?,
                    ));
                }
                let mut x = x.wrapping_sub(width >> 1);
                for code in units {
                    x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                        (self.world, &self.vm),
                        &mut state.engine.words,
                        [u32::from(code), x, y, (color & 255) * 0x10101],
                        &mut *observe,
                    )?);
                }
            }
            return Ok(0);
        }
        if let Call::Menu(crate::startup_main_menu::Call::CardText([pointer, y, color, anchor])) =
            call
        {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("card text language".into()))?;
            let units = language.text(pointer)?;
            let mut width = 0u32;
            for &code in &units {
                width = width.wrapping_add(u32::from(
                    self.text
                        .cache()
                        .glyph_width(code)
                        .map_err(|e| ActorError::Range(e.to_string()))?,
                ));
            }
            let mut x = anchor.wrapping_sub(width >> 1);
            let color = (color & 255) * 0x10101;
            for code in units {
                x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                    (self.world, &self.vm),
                    &mut state.engine.words,
                    [u32::from(code), x, y, color],
                    &mut *observe,
                )?);
            }
            return Ok(0);
        }
        if let Call::Menu(crate::startup_main_menu::Call::StatusText(
            [pointer, mut x, mut y, mut color],
        )) = call
        {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("status language".into()))?;
            let units = language.text(pointer)?;
            let width = units.iter().try_fold(0u32, |sum, &code| {
                self.text
                    .cache()
                    .glyph_width(code)
                    .map(|w| sum.wrapping_add(u32::from(w)))
                    .map_err(|e| ActorError::Range(e.to_string()))
            })?;
            if (x.wrapping_add(width) as i32) >= 489 {
                x = 24;
            }
            let origin = x;
            let initial_color = color;
            let mut i = usize::from(units.first() == Some(&0x24)) * 4;
            while let Some(&code) = units.get(i) {
                i += 1;
                if code == 0x20 {
                    color = initial_color;
                }
                if code == 0x24 {
                    color = 0x808000;
                    continue;
                }
                if code == 0x23 {
                    //58478 starts two units beyond the tag marker; its terminating unit is counted.
                    i = i
                        .checked_add(1)
                        .ok_or_else(|| ActorError::Range("status tag".into()))?;
                    loop {
                        let c = *units
                            .get(i)
                            .ok_or_else(|| ActorError::Range("unterminated status tag".into()))?;
                        i += 1;
                        if !matches!(c, 0x30..=0x39 | 0x41..=0x46 | 0x61..=0x66) {
                            break;
                        }
                    }
                    continue;
                }
                if code == 0x20 {
                    let mut end = x;
                    for &next in units
                        .get(i..)
                        .ok_or_else(|| ActorError::Range("status word".into()))?
                    {
                        if next == 0x20 {
                            break;
                        }
                        end = end.wrapping_add(u32::from(
                            self.text
                                .cache()
                                .glyph_width(next)
                                .map_err(|e| ActorError::Range(e.to_string()))?,
                        ));
                        if (end as i32) >= 489 {
                            x = origin;
                            y = y.wrapping_add(17);
                            break;
                        }
                    }
                }
                x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                    (self.world, &self.vm),
                    &mut state.engine.words,
                    [u32::from(code), x, y, color],
                    &mut *observe,
                )?);
            }
            return Ok(0);
        }
        if let Call::Menu(crate::startup_main_menu::Call::Glyph(args)) = call {
            return self.text.draw_bound_glyph_physical(
                (self.world, &self.vm),
                &mut state.engine.words,
                args,
                observe,
            );
        }
        if let Call::Menu(crate::startup_main_menu::Call::GlyphWidth(code)) = call {
            return self
                .text
                .cache()
                .glyph_width(code)
                .map(u32::from)
                .map_err(|e| ActorError::Range(e.to_string()));
        }
        if let Call::Menu(crate::startup_main_menu::Call::TextWidth(pointer)) = call {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("options language owner missing".into()))?;
            let mut width = 0u32;
            for code in language.text(pointer)? {
                width = width.wrapping_add(u32::from(
                    self.text
                        .cache()
                        .glyph_width(code)
                        .map_err(|e| ActorError::Range(e.to_string()))?,
                ));
            }
            return Ok(width);
        }
        if let Call::Menu(crate::startup_main_menu::Call::RawChoice(args)) = call {
            return self.call_observed(state, Call::DialogueChoice(args), observe);
        }
        if let Call::Menu(crate::startup_main_menu::Call::Choice {
            pointer,
            y,
            index,
            current,
        }) = call
        {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("menu language owner missing".into()))?;
            let units = language.text(pointer)?;
            let mut width = 0u32;
            for &code in &units {
                width = width.wrapping_add(u32::from(
                    self.text
                        .cache()
                        .glyph_width(code)
                        .map_err(|e| ActorError::Range(format!("menu1970C: {e}")))?,
                ));
            }
            let mut x = 160u32.wrapping_sub(width >> 1);
            let color = if index == current { 0x808080 } else { 0x404040 };
            for code in units {
                x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                    (self.world, &self.vm),
                    &mut state.engine.words,
                    [u32::from(code), x, y, color],
                    observe,
                )?);
            }
            return Ok(0);
        }
        if let Call::DialogueChoice([pointer, y, selector, current, style, anchor]) = call {
            if !matches!(style, 0 | 1 | 4 | 5) {
                return Err(ActorError::Unsupported {
                    what: format!("1A240 choice style{style:#x}"),
                    site: None,
                });
            }
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("choice language owner missing".into()))?;
            let units = language.text(pointer)?;
            let mut x = anchor;
            if style & 1 != 0 {
                let mut width = 0u32;
                for &code in &units {
                    width = width.wrapping_add(u32::from(
                        self.text
                            .cache()
                            .glyph_width(code)
                            .map_err(|e| ActorError::Range(format!("choice1970C: {e}")))?,
                    ));
                }
                x = x.wrapping_sub(width);
            }
            let level = if selector != current {
                0x40
            } else if style & 4 != 0 {
                0x80
            } else {
                if state.read(0x1A260, 0x7CDE0, 4)? != 0 {
                    if state.read(0x1A270, 0x7CDDC, 4)? == 0 {
                        let value = state.read(0x1A280, 0x7CDE4, 4)?.wrapping_sub(3);
                        state.write(0x1A28C, 0x7CDE4, 4, value, &mut *observe)?;
                        if value < 0x60 {
                            state.write(0x1A29C, 0x7CDE4, 4, 0x60, &mut *observe)?;
                            state.write(0x1A2A4, 0x7CDDC, 4, 1, &mut *observe)?;
                        }
                    } else {
                        let value = state.read(0x1A2B0, 0x7CDE4, 4)?.wrapping_add(3);
                        state.write(0x1A2BC, 0x7CDE4, 4, value, &mut *observe)?;
                        if value >= 0x91 {
                            state.write(0x1A2CC, 0x7CDE4, 4, 0x90, &mut *observe)?;
                            state.write(0x1A2D0, 0x7CDDC, 4, 0, &mut *observe)?;
                        }
                    }
                    state.write(0x1A2D4, 0x7CDE0, 4, 0, &mut *observe)?;
                }
                state.read(0x1A2E4, 0x7CDE4, 1)?
            };
            let color = level | (level << 8) | (level << 16);
            for code in units {
                x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                    (self.world, &self.vm),
                    &mut state.engine.words,
                    [u32::from(code), x, y, color],
                    observe,
                )?);
            }
            return Ok(0);
        }
        if let Call::DialoguePrompt(mut address) = call {
            // 393B4 converts into its private 0x100-byte CPU frame before 1A240 is called.
            let mut units = Vec::new();
            let mut byte = self.external.resource_read(0x393C8, address, 1)? as u8;
            while byte != 0 {
                if units.len() >= 127 {
                    return Err(ActorError::Range(
                        "dialogue prompt CPU buffer overflow".into(),
                    ));
                }
                byte = self.external.resource_read(0x393D8, address, 1)? as u8;
                let code =
                    self.text
                        .map_bound_ascii((self.world, &self.vm), &state.engine.words, byte)?;
                units.push(code);
                address = address.wrapping_add(1);
                byte = self.external.resource_read(0x393E8, address, 1)? as u8;
            }
            // 1A240 equal selectors + style bit4 bypasses modulation; 1A094 receives align0,
            // x472, y222, RGB128. It draws every unit without tag parsing or width prepass.
            let mut x = 472u32;
            for code in units {
                if code == 0 {
                    break;
                }
                x = x.wrapping_add(self.text.draw_bound_glyph_physical(
                    (self.world, &self.vm),
                    &mut state.engine.words,
                    [u32::from(code), x, 222, 0x808080],
                    observe,
                )?);
            }
            return Ok(0);
        }
        if let Call::HudHidden(crate::startup_hud_hidden::Call::Call1A954 {
            args: [pointer, x, y],
            ..
        }) = call
        {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("native UI language owner missing".into()))?;
            let mut units = language.text(pointer)?;
            units.push(0);
            return self.text.draw_bound_plain_physical(
                (self.world, &self.vm),
                &mut state.engine.words,
                &units,
                ([x, y], true),
                observe,
            );
        }
        let centered = match call {
            Call::Menu(crate::startup_main_menu::Call::Centered { pointer, y }) => {
                Some([pointer, y])
            }
            Call::Gate(crate::startup_ui_gates::Call::Call1A340 { text, y, .. }) => Some([text, y]),
            Call::Hud(crate::startup_hud_frame::Call::Call1A340 { args, .. })
            | Call::HudLeaf(crate::startup_hud_leaves::Call::Call1A340 { args, .. }) => Some(args),
            _ => None,
        };
        if let Some([pointer, y]) = centered {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("native UI language owner missing".into()))?;
            let mut units = language.text(pointer)?;
            units.push(0); // The checked resource view excludes the validated terminating unit.
            self.text.draw_bound_centered_physical(
                (self.world, &self.vm),
                &mut state.engine.words,
                &units,
                y,
                observe,
            )?;
            return Ok(0); // These callers discard 1A340's source return register.
        }
        let time = match call {
            Call::Hud(crate::startup_hud_frame::Call::Call2CBBC { args, .. })
            | Call::HudHidden(crate::startup_hud_hidden::Call::Call2CBBC { args, .. }) => {
                Some(args)
            }
            _ => None,
        };
        if let Some([x, y, value]) = time {
            let mut units = Vec::new();
            for byte in self.format.format_minute_second(value) {
                units.push(self.text.map_bound_ascii(
                    (self.world, &self.vm),
                    &state.engine.words,
                    byte,
                )?);
            }
            return self.plain_units(state, &units, [x, y], observe);
        }
        if let Call::Menu(crate::startup_main_menu::Call::ScrollText(
            [pointer, x, y, r, g, b, span, offset],
        )) = call
        {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("pause tip language owner".into()))?;
            let mut units = language.text(pointer)?;
            units.push(0);
            return self.text.draw_bound_scrolled_physical(
                (self.world, &self.vm),
                &mut state.engine.words,
                &units,
                [x, y, r, g, b, span, offset],
                observe,
            );
        }
        if let Call::Menu(crate::startup_main_menu::Call::PlainText([pointer, x, y])) = call {
            let language = self
                .language
                .ok_or_else(|| ActorError::Range("Select language owner".into()))?;
            let mut units = language.text(pointer)?;
            units.push(0);
            return self.plain_units(state, &units, [x, y], observe);
        }
        if let Call::Menu(crate::startup_main_menu::Call::HudPair(args)) = call {
            return self.call_observed(
                state,
                Call::Hud(crate::startup_hud_frame::Call::Call2D178 { pc: 0x3379C, args }),
                observe,
            );
        }
        if let Call::Hud(crate::startup_hud_frame::Call::Call2D178 {
            args: [first, second, x, y],
            ..
        }) = call
        {
            //2D194..2D1D8: signed halfword arguments, private610CC ASCII,
            //393B4 conversion, then1A36C at the caller's signed halfword coordinates.
            let mut units = Vec::new();
            for byte in format!("{}/{}", first as i16, second as i16).bytes() {
                units.push(self.text.map_bound_ascii(
                    (self.world, &self.vm),
                    &state.engine.words,
                    byte,
                )?);
            }
            units.push(0);
            return self.plain_units(
                state,
                &units,
                [x as i16 as i32 as u32, y as i16 as i32 as u32],
                observe,
            );
        }
        if let Call::Hud(crate::startup_hud_frame::Call::Call2C97C { args, .. }) = call {
            if !self.text.uses_physical_packets() {
                return Err(ActorError::Unsupported {
                    what: "2C97C shadowed HUD number without physical packets".into(),
                    site: None,
                });
            }
            return self.text.draw_hud_number_shadowed_physical_for_owner(
                (self.world, &self.vm),
                &mut state.engine.words,
                self.format,
                [args[0], args[1], args[2]],
                observe,
            );
        }
        let number = match call {
            Call::Hud(crate::startup_hud_frame::Call::Call2C918 { args, .. }) => {
                Some([args[0], args[1], args[2]])
            }
            Call::HudHidden(crate::startup_hud_hidden::Call::Call2C918 { args, .. }) => Some(args),
            _ => None,
        };
        match number {
            Some(args) => {
                if self.text.uses_physical_packets() {
                    return self.text.draw_hud_number_physical_for_owner(
                        (self.world, &self.vm),
                        &mut state.engine.words,
                        self.format,
                        [args[0], args[1], args[2]],
                        observe,
                    );
                }
                self.text.draw_hud_number_for_owner(
                    self.world,
                    &self.vm,
                    self.format,
                    [args[0], args[1], args[2]],
                )
            }
            None => self.external.call_observed(state, call, observe),
        }
    }
}

impl InitialVm {
    /// Executes the UI prefix with the retained sound clock, language, font and World resources.
    /// No external service supplies return values. Unported selected calls remain terminal errors.
    pub fn execute_native_ui_prefix(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        mut observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_prefix_observed(world, level, format, |event| {
            if let UiEvent::Store(store) = event {
                observe(store);
            }
        })
    }
    /// Executes the same UI prefix while retaining nested sound effects in event order.
    pub fn execute_native_ui_prefix_observed(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(world, level, format, 0, &mut observe)
    }
    /// Execute28F8C's prefix or26024 using the same bound font, clock, sound and scalar owners.
    pub fn execute_main_menu_operation(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        post: bool,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(
            world,
            level,
            format,
            if post { 2 } else { 1 },
            &mut observe,
        )
    }
    /// Executes source26784 using the ordinary UI, sound and current-memory owners.
    pub(crate) fn execute_demo_post(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(world, level, format, 10, &mut observe)
    }
    /// Executes mode4 options UI or269D8 on the same physical text/sound/scalar owners.
    pub(crate) fn execute_chapter_operation(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        post: bool,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(
            world,
            level,
            format,
            if post { 16 } else { 15 },
            &mut observe,
        )
    }
    pub(crate) fn execute_options_operation(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        post: bool,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(
            world,
            level,
            format,
            if post { 12 } else { 11 },
            &mut observe,
        )
    }
    /// Executes mode8's28E44 or25DF4 on this World's retained native UI owners.
    pub fn execute_language_operation(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        post: bool,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(
            world,
            level,
            format,
            if post { 6 } else { 5 },
            &mut observe,
        )
    }
    ///29538's12654 after the early292C0 branch, then27060, on the same UI owners.
    pub(crate) fn execute_analysis_world_post(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        mut observe: impl FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(world, level, format, 9, &mut observe)?;
        self.execute_native_ui_operation(world, level, format, 8, &mut observe)
    }
    fn execute_native_ui_operation(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        operation: u8,
        observe: &mut dyn FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        world.check_history_owner(Some(level))?;
        self.check_sound_operation(world)?;
        let vm = self.owner.key();
        let language = match &self.language_owner {
            Some((key, language)) if key.matches(&world.lifecycle.key()) => Some(language),
            Some(_) => {
                return Err(ActorError::Range(
                    "native UI language owner belongs to another World".into(),
                ));
            }
            None => None,
        };
        let mut actor_order = world.object_order.clone();
        actor_order.extend_from_slice(&self.control.secondary_order);
        let text = self
            .text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?;
        text.check_binding(world, &vm)?;
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native sound owner missing".into()))?;
        // This peek has no effects. Its failure is consumed only by a texture resource read;
        // the sprite still performs its original scalar pointer load in source order first.
        let table = world.engine.words.read(0x2BC9C, 0x80358, 4);
        let observe: &mut dyn FnMut(UiEvent) = observe;
        let observer = std::cell::RefCell::new(observe);
        let player_heading = if world.player == usize::MAX {
            Ok(None)
        } else {
            crate::props::object_word(world, world.player, 0x28)
                .and_then(|v| v.int("UI mapper player heading"))
                .map(Some)
        };
        let script_rows = world.global(245).and_then(|v| world.guest_word(v));
        let mut external = SceneUiService {
            select_wait: None,
            actor_order,
            objects: &mut world.objects,
            actors: &mut world.actors,
            guest: &world.guest,
            tables: &world.tables,
            raw_buttons: self.control.raw_buttons,
            raw_axes: self.control.raw_axes,
            player_heading,
            random: crate::math::Logged {
                rand: &mut world.rand,
                log: world.rng_log.as_mut(),
                actor: world.rng_actor,
            },
            script_frames: world.heap.frame_blocks(),
            script_rows,
            script_resources: self.resource_owner.as_ref(),
            source: crate::sound_native_table::DpsxMapping {
                base: world.guest.dpsx_base,
                source: &world.dpsx,
                writes: &world.dpsx_state,
            },
            resources: crate::startup_ui_resources::UiResourceView::with_deferred_table(
                &world.exe,
                &world.materials,
                language,
                table,
            ),
            sound,
            graphics: self.graphics_owner.as_mut().map(|(_, g)| g),
            world: &world.lifecycle,
            vm: vm.clone(),
            observe: &observer,
        };
        self.effected = true;
        let mut service = NativeUiService {
            private_ascii: None,
            text,
            world: &world.lifecycle,
            vm,
            format,
            language,
            external: &mut external,
        };
        let mut adapter = Adapter {
            state: State {
                engine: &mut world.engine,
                level,
                vm_globals: &mut world.vmg,
                history: world.progress_history.as_mut(),
            },
            service: &mut service,
            observe: |s| (observer.borrow_mut())(UiEvent::Store(s)),
        };
        let mut pending_wait = None;
        let result = match operation {
            15 => crate::startup_chapter::frame(&mut adapter).map(|_| 0),
            16 => crate::startup_chapter::post(&mut adapter),
            11 => crate::startup_options::frame(&mut adapter).map(|_| 0),
            12 => crate::startup_options::post(&mut adapter),
            10 => crate::startup_main_menu::demo_post(&mut adapter),
            0 => startup_ui_owner::execute_prefix_step(&mut adapter).map(|(gate, wait, _)| {
                pending_wait = wait;
                gate
            }),
            14 => {
                let phase = self
                    .control
                    .select
                    .ok_or_else(|| ActorError::Range("Select CD continuation missing".into()))?;
                let result = adapter.service.external.tiny_image(
                    &mut adapter.state,
                    Some(phase),
                    &mut adapter.observe,
                )?;
                if result {
                    crate::startup_options::select_after_images(&mut adapter)?;
                    startup_ui_owner::resume_after_select(&mut adapter)?;
                }
                Ok(1)
            }
            13 => {
                let wait = self
                    .control
                    .wait
                    .ok_or_else(|| ActorError::Range("UI wait continuation missing".into()))?;
                pending_wait = crate::startup_ui_gates::resume_start_exit(&mut adapter, wait)?;
                if pending_wait.is_none() {
                    crate::startup_outer_leaves::execute_59684(&mut adapter)?;
                }
                Ok(wait.gate_result)
            }
            1 => crate::startup_main_menu::frame(&mut adapter).map(|_| 0),
            2 => crate::startup_main_menu::post(&mut adapter),
            3 => crate::startup_memory_menu::frame(&mut adapter).map(|_| 0),
            4 => crate::startup_memory_menu::post(&mut adapter),
            5 => crate::startup_language_menu::frame(&mut adapter).map(|_| 0),
            6 => crate::startup_language_menu::post(&mut adapter),
            7 => crate::startup_card_analysis::frame(&mut adapter).map(|_| 0),
            8 => crate::startup_card_analysis::post(&mut adapter),
            9 => crate::startup_main_menu::Owner::call(
                &mut adapter,
                crate::startup_main_menu::Call::Background,
            )
            .map(|_| 0),
            _ => Err(ActorError::Range("unknown native UI operation".into())),
        };
        let select_wait = external.select_wait;
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        } else if operation == 0 {
            self.control.select = select_wait;
            self.control.wait = pending_wait;
        } else if operation == 14 {
            self.control.select = select_wait;
        } else if operation == 13 {
            self.control.wait = pending_wait;
        }
        result
    }
    /// Moves the loader's actual language payload/table into this VM before scene execution.
    /// The original allocation coordinates stay attached to the same payload; no table is rebuilt.
    pub fn install_language_owner(
        &mut self,
        world: &World,
        language: crate::startup_language_text::LanguageText,
    ) -> Result<(), ActorError> {
        if self.effected || self.control.failure.is_some() || self.language_owner.is_some() {
            return Err(ActorError::Range(
                "language owner must be installed once before execution".into(),
            ));
        }
        self.language_owner = Some((world.lifecycle.key(), language));
        Ok(())
    }

    /// Borrows the retained language table only for its bound World, without advancing text state.
    pub fn language_owner(
        &self,
        world: &World,
    ) -> Result<&crate::startup_language_text::LanguageText, ActorError> {
        let (key, language) = self
            .language_owner
            .as_ref()
            .ok_or_else(|| ActorError::Range("native language owner missing".into()))?;
        if !key.matches(&world.lifecycle.key()) {
            return Err(ActorError::Range(
                "native language owner belongs to another World".into(),
            ));
        }
        Ok(language)
    }

    /// Executes `292C0..2930C` using this VM's font and the actual mutable scene scalar owners.
    /// Required nonnumeric drawing, sound and machine/resource calls remain explicit services.
    /// A foreign World is rejected before effects. Any source failure preserves its prefix and
    /// makes this VM terminal, so a retry cannot repeat HUD stores or glyph-cache touches.
    pub fn execute_ui_prefix(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        service: &mut impl Service,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        world.check_history_owner(Some(level))?;
        if let Some(error) = &self.control.failure {
            return Err(error.clone());
        }
        let vm = self.owner.key();
        let language = match &self.language_owner {
            Some((key, language)) if key.matches(&world.lifecycle.key()) => Some(language),
            Some(_) => {
                return Err(ActorError::Range(
                    "native UI language owner belongs to another World".into(),
                ));
            }
            None => None,
        };
        let text = self
            .text_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("native text owner missing".into()))?;
        text.check_binding(world, &vm)?;
        self.effected = true;
        let mut service = NativeUiService {
            private_ascii: None,
            text,
            world: &world.lifecycle,
            vm,
            format,
            language,
            external: service,
        };
        let result = startup_ui_owner::execute_prefix(&mut Adapter {
            state: State {
                engine: &mut world.engine,
                level,
                vm_globals: &mut world.vmg,
                history: world.progress_history.as_mut(),
            },
            service: &mut service,
            observe,
        });
        if let Err(error) = &result {
            self.control.failure = Some(error.clone());
        }
        result
    }
}

impl InitialVm {
    /// One mode-five10720/29500/27000/5A66C frame on the retained owners.
    /// There is no actor update, camera pass or shared-LCG frame tail in this mode.
    pub fn execute_memory_menu_frame(
        &mut self,
        initial: &mut crate::initial_objects::InitialState,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        input: crate::startup_driver::FrameInput,
    ) -> Result<(crate::input::MapperOutput, bool), ActorError> {
        use crate::initial_execution::{FadeEvent, FrameBeginEvent};
        self.check_runtime_owners(world)?;
        initial.check_installed_world(world)?;
        self.execute_frame_begin(world, level, input.buttons, &input.zone, &mut |event| {
            if let FrameBeginEvent::Store(store) | FrameBeginEvent::Fade(FadeEvent::Store(store)) =
                event
            {
                initial.record_outer_current_store(store);
            }
        })?;
        self.execute_frontend_after_begin(initial, world, level, format, input, &[3, 4])
    }
    pub(crate) fn execute_analysis_after_begin(
        &mut self,
        initial: &mut crate::initial_objects::InitialState,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        input: crate::startup_driver::FrameInput,
    ) -> Result<(crate::input::MapperOutput, bool), ActorError> {
        self.execute_frontend_after_begin(initial, world, level, format, input, &[7, 8])
    }
    fn execute_frontend_after_begin(
        &mut self,
        initial: &mut crate::initial_objects::InitialState,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        input: crate::startup_driver::FrameInput,
        operations: &[u8],
    ) -> Result<(crate::input::MapperOutput, bool), ActorError> {
        use crate::initial_execution::OuterLeaveEvent;
        for (index, &operation) in operations.iter().enumerate() {
            let result =
                self.execute_native_ui_operation(world, level, format, operation, &mut |event| {
                    if let UiEvent::Store(store) = event {
                        initial.record_outer_current_store(store);
                    }
                })?;
            if index == 1 && result != 0 {
                self.execute_outer_leave(world, level, &mut |event| {
                    if let OuterLeaveEvent::Store(store) = event {
                        initial.record_outer_current_store(store);
                    }
                })?;
                return Ok((world.engine.mapper, true));
            }
        }
        crate::startup_driver::frontend_texture(world)?;
        if let Some(vsyncs) = input.host_vsyncs {
            let previous = world
                .engine
                .word(crate::startup_frame_end::PREVIOUS_COUNTER_ADDRESS)?;
            let mut complete = false;
            for _ in 0..=vsyncs {
                let now = self
                    .sound_owner()
                    .and_then(|s| s.services().platform().backend().game_counter())
                    .ok_or_else(|| ActorError::Range("memory menu clock missing".into()))?;
                if now.wrapping_sub(previous) >= vsyncs {
                    complete = true;
                    break;
                }
                self.sound_vsync(world, 0)?;
            }
            if !complete {
                return Err(ActorError::Range("memory menu VBlank budget".into()));
            }
        }
        self.execute_frame_end(world, input.sound, &mut |_| {})?;
        Ok((world.engine.mapper, false))
    }
}

#[cfg(test)]
mod card_tail_tests {
    use super::*;
    #[test]
    #[allow(clippy::unwrap_used)]
    fn unknown_tail_is_zero_but_invalid_address_is_an_error() {
        let mut m = crate::level_state::InitialMemory::unknown();
        assert_eq!(create_tail_byte(&m, 0x844D7).unwrap(), 0);
        assert_eq!(create_tail_byte(&m, 0x84B40).unwrap(), 0);
        m.write_current_u8(0x844D7, 127).unwrap();
        assert_eq!(create_tail_byte(&m, 0x844D7).unwrap(), 127);
        m.write_saved_u32(0x84B40, 0x12345678).unwrap();
        assert_eq!(create_tail_byte(&m, 0x84B42).unwrap(), 0x34);
        assert!(create_tail_byte(&m, 0x851C0).is_err());
        assert!(create_tail_byte(&m, 0x844BF).is_err());
    }
}

#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
pub(super) struct SelectRead {
    border: bool,
    polling: bool,
}
// One tagged control slot replaces the former Option<ActorError>. The ordinary ready/failure
// encoding is preserved; tag2 carries a genuine suspended source stack, including in checkpoints.
#[derive(Debug)]
pub(super) struct Control {
    // Host transport for repeated polls within this call; the next step supplies fresh input.
    pub(super) raw_buttons: u16,
    pub(super) raw_axes: Option<[u8; 4]>,
    secondary_order: Vec<usize>,
    pub(super) failure: Option<ActorError>,
    wait: Option<crate::startup_ui_gates::PauseWait>,
    select: Option<SelectRead>,
}
impl Default for Control {
    fn default() -> Self {
        Self {
            raw_axes: None,
            secondary_order: Vec::new(),
            raw_buttons: u16::MAX,
            failure: None,
            wait: None,
            select: None,
        }
    }
}
impl hp2_checkpoint::Snapshot for Control {
    fn encode(&self, e: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        match (&self.failure, self.wait, self.select) {
            (None, None, None) => 0u8.encode(e),
            (Some(failure), None, None) => {
                1u8.encode(e)?;
                failure.encode(e)
            }
            (None, Some(wait), None) => {
                2u8.encode(e)?;
                wait.encode(e)
            }
            (None, None, Some(phase)) => {
                3u8.encode(e)?;
                phase.encode(e)
            }
            _ => Err(hp2_checkpoint::Error::new(
                "failed UI wait cannot be checkpointed",
            )),
        }
    }
    fn decode(d: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        match u8::decode(d)? {
            0 => Ok(Self::default()),
            1 => Ok(Self {
                failure: Some(ActorError::decode(d)?),
                ..Self::default()
            }),
            2 => Ok(Self {
                wait: Some(crate::startup_ui_gates::PauseWait::decode(d)?),
                ..Self::default()
            }),
            3 => Ok(Self {
                select: Some(SelectRead::decode(d)?),
                ..Self::default()
            }),
            _ => Err(hp2_checkpoint::Error::new("invalid VM control tag")),
        }
    }
}
impl InitialVm {
    pub(crate) fn borrow_ui_lists(
        &mut self,
        initial: &crate::initial_objects::InitialState,
    ) -> Result<(), ActorError> {
        self.control.secondary_order = initial
            .secondary()
            .active()
            .iter()
            .map(|v| initial.world_object_index(*v))
            .collect::<Result<_, _>>()?;
        Ok(())
    }
    /// Supplies optional host DualShock axes for the next physical pad polls.
    /// External transport is not part of guest snapshots.
    pub fn set_pad_axes(&mut self, axes: Option<[u8; 4]>) {
        self.control.raw_axes = axes;
    }
    /// Whether28674 is still on the source CPU stack, waiting for a held CROSS.
    pub fn ui_input_waiting(&self) -> bool {
        self.control.wait.is_some()
    }
    /// Whether the source Select frame is still inside32D18 CD polling.
    pub fn ui_select_waiting(&self) -> bool {
        self.control.select.is_some()
    }
    pub(crate) fn poll_select_wait(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        observe: &mut dyn FnMut(UiEvent),
    ) -> Result<(), ActorError> {
        self.execute_native_ui_operation(world, level, format, 14, observe)
            .map(|_| ())
    }
    /// Polls one28694..286C4 iteration without restarting10720 or the paused UI.
    pub(crate) fn poll_ui_release(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        buttons: u16,
    ) -> Result<bool, ActorError> {
        self.poll_native_input(world, level, buttons)?;
        let sound = self
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("UI release sound clock".into()))?;
        sound.sdk_mode(world, 3, |_| {})?;
        sound.vsync(world, 0)?;
        sound.sdk_mode(world, 0, |_| {})?;
        let wait = self
            .control
            .wait
            .ok_or_else(|| ActorError::Range("missing input-release continuation".into()))?;
        Ok(world.engine.mapper.pad & if wait.select { 0x5000 } else { 0x4000 } == 0)
    }
    pub(crate) fn resume_ui_release(
        &mut self,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        observe: &mut dyn FnMut(UiEvent),
    ) -> Result<u32, ActorError> {
        self.execute_native_ui_operation(world, level, format, 13, observe)
    }
}

impl InitialVm {
    pub(crate) fn finish_select_entry(
        &mut self,
        initial: &mut crate::initial_objects::InitialState,
        world: &mut World,
        level: &mut LevelState,
        format: &crate::startup_hud_number::DecimalFormat,
        input: crate::startup_driver::FrameInput,
    ) -> Result<(), ActorError> {
        let result = self.execute_post_state(world, level, input.sound, &mut |event| {
            if let super::PostStateEvent::Store(store) = event {
                initial.record_outer_current_store(store);
            }
        })?;
        if result != 0 {
            return crate::unsupported("Select entry requested an outer transition");
        }
        self.execute_frontend_after_begin(initial, world, level, format, input, &[])
            .map(|_| ())
    }
}
