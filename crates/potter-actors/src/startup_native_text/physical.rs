//! Physical packet destination borrowing the caller's actual scalar/payload owner.
use super::*;
use crate::{effect_nodes::Store, engine_globals::Globals, startup_glyph_packet as glyph};

fn invalid(message: &str) -> ActorError {
    ActorError::Range(format!("native physical text: {message}"))
}

impl NativeText {
    pub(crate) fn map_bound_ascii(
        &self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &Globals,
        byte: u8,
    ) -> Result<u16, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        let base = self
            .physical_font
            .ok_or_else(|| invalid("physical font missing"))?;
        let offset = u32::try_from(
            self.cache
                .font()
                .ascii_mapping_offset()
                .map_err(font_error)?,
        )
        .map_err(|_| invalid("ASCII table offset overflow"))?;
        let expected = base
            .checked_add(offset)
            .ok_or_else(|| invalid("ASCII table address overflow"))?;
        if globals.read(0x3939C, 0x7DB60, 4)? != expected {
            return Err(invalid("ASCII table pointer does not belong to this font"));
        }
        self.cache.font().map_ascii(byte).map_err(font_error)
    }
    pub(crate) fn read_bound_font_scalar(
        &mut self,
        world: &mut World,
        vm: &OwnerKey,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<u32, ActorError> {
        self.check_binding(world, vm)?;
        Physical {
            text: self,
            globals: &mut world.engine.words,
            observe: &mut |_| {},
        }
        .read(pc, address, width)
    }
    /// Executes `1A340 -> 1A194 -> 19B94` for an already terminated language string.
    /// The wrappers supply neutral RGB128 and logical screen width512; the actual font/cache,
    /// packet links and partial payload remain owned by this World and its retained text service.
    pub(crate) fn draw_bound_centered_physical(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        text: &[u16],
        y: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let result = crate::startup_plain_text::draw_centered(
            text,
            y as i32,
            [128; 3],
            512,
            &mut Physical {
                text: self,
                globals,
                observe,
            },
        )
        .map(|_| ());
        self.terminal |= result.is_err();
        result
    }
    /// Executes1A954's raw width prepass when requested, then1A36C on the same packets.
    pub(crate) fn draw_bound_plain_physical(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        text: &[u16],
        layout: ([u32; 2], bool),
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let ([mut x, y], right) = layout;
        if right {
            for &unit in text {
                if unit == 0 {
                    break;
                }
                x = x.wrapping_sub(u32::from(self.cache.glyph_width(unit).map_err(font_error)?));
            }
        }
        let result = crate::startup_plain_text::draw_plain(
            text,
            x as i32,
            y as i32,
            &mut Physical {
                text: self,
                globals,
                observe,
            },
        )
        .map(|r| r.x as u32);
        self.terminal |= result.is_err();
        result
    }
    /// Source19EBC measures every unit, draws at x-offset and returns width+span.
    pub(crate) fn draw_bound_scrolled_physical(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        text: &[u16],
        args: [u32; 7],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        let [x, y, r, g, b, span, offset] = args;
        let mut width = 0u32;
        for &code in text.iter().take_while(|&&v| v != 0) {
            width =
                width.wrapping_add(u32::from(self.cache.glyph_width(code).map_err(font_error)?));
        }
        let mut x = x.wrapping_sub(offset);
        for &code in text.iter().take_while(|&&v| v != 0) {
            x = x.wrapping_add(self.draw_bound_glyph_physical(
                owner,
                globals,
                [
                    u32::from(code),
                    x,
                    y,
                    (r & 255) | ((g & 255) << 8) | ((b & 255) << 16),
                ],
                observe,
            )?);
        }
        Ok(width.wrapping_add(span))
    }
    pub(crate) fn draw_bound_glyph_physical(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        args: [u32; 4],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        let result = glyph::execute_197bc(
            &mut Physical {
                text: self,
                globals,
                observe,
            },
            args,
        );
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn draw_bound_box_physical(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        args: [u32; 5],
        semi: bool,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        let result = glyph::execute_19a50(
            &mut Physical {
                text: self,
                globals,
                observe,
            },
            args,
            semi,
        );
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn mark_physical_failure(&mut self) {
        self.terminal = true;
    }

    /// Bound HUD numeric draw into the same scene packet owner, after lifecycle validation.
    pub(crate) fn draw_hud_number_physical_for_owner(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        format: &crate::startup_hud_number::DecimalFormat,
        [x, y, value]: [u32; 3],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let result = (|| {
            let mut units = Vec::new();
            for byte in format.format(value) {
                if byte == 0 {
                    break;
                }
                units.push(self.cache.font().map_ascii(byte).map_err(font_error)?);
            }
            units.push(0);
            crate::startup_plain_text::draw_plain(
                &units,
                x as i32,
                y as i32,
                &mut Physical {
                    text: self,
                    globals,
                    observe,
                },
            )?;
            Ok(0) // LHU 1A3E8 reads the actual terminating unit.
        })();
        self.terminal |= result.is_err();
        result
    }

    /// Executes `2C97C(x, y, value)`: the same `%d` text and `393B4` mapping as `2C918`, then
    /// `1A574` with RGB `FF,FF,FF`, tag gate zero and the caller-local template `0,0,0,1`
    /// (style 1: each glyph, then its black shadow at `+1,+1`).
    pub(crate) fn draw_hud_number_shadowed_physical_for_owner(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        globals: &mut Globals,
        format: &crate::startup_hud_number::DecimalFormat,
        [x, y, value]: [u32; 3],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let result = (|| {
            let mut units = Vec::new();
            for byte in format.format(value) {
                if byte == 0 {
                    break;
                }
                units.push(self.cache.font().map_ascii(byte).map_err(font_error)?);
            }
            units.push(0);
            crate::startup_text_layout::draw_local_template(
                &units,
                [0, 0, 0, 1],
                crate::startup_text_layout::Input {
                    x: x as i32,
                    y: y as i32,
                    rgb: [0xFF; 3],
                    skip_tag: 0,
                },
                &mut Physical {
                    text: self,
                    globals,
                    observe,
                },
            )?;
            Ok(0)
        })();
        self.terminal |= result.is_err();
        result
    }

    /// Selects physical packets before loading draws and drops the empty semantic packet table.
    /// `font_address` is the current UNIF header address produced by the loader. The actual
    /// `7DB6C/7DB70` globals must still be established by that loader; this call writes neither.
    pub fn select_physical_packets(&mut self, font_address: u32) -> Result<(), ActorError> {
        self.check_loading()?;
        if font_address == 0 || font_address & 3 != 0 || self.physical_font.is_some() {
            return Err(invalid("invalid or repeated font binding"));
        }
        if self
            .ordering_table
            .as_ref()
            .is_some_and(|ot| !ot.draw_order().is_empty())
        {
            return Err(invalid("semantic packets are still pending"));
        }
        self.ordering_table = None;
        self.physical_font = Some(font_address);
        Ok(())
    }

    /// Whether drawing uses the caller's actual linked packet storage.
    pub const fn uses_physical_packets(&self) -> bool {
        self.physical_font.is_some()
    }

    /// Executes `19B94` and each `197BC` into the same packets as loading primitives.
    pub fn draw_loading_centered_physical(
        &mut self,
        globals: &mut Globals,
        text: &[u16],
        y: i32,
        rgb: [u8; 3],
        screen_width: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<crate::startup_plain_text::Report, ActorError> {
        self.check_loading()?;
        let result = crate::startup_plain_text::draw_centered(
            text,
            y,
            rgb,
            screen_width,
            &mut Physical {
                text: self,
                globals,
                observe,
            },
        );
        self.terminal |= result.is_err();
        result
    }

    /// Executes a physical `197BC` loading draw on the retained cache and caller's packets.
    pub fn draw_loading_glyph_physical(
        &mut self,
        globals: &mut Globals,
        args: [u32; 4],
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.check_loading()?;
        let result = glyph::execute_197bc(
            &mut Physical {
                text: self,
                globals,
                observe,
            },
            args,
        );
        self.terminal |= result.is_err();
        result
    }

    /// Executes only the physical font-end step; the caller must upload its result and draw
    /// the actual linked ordering table. No semantic ordering table is synthesized.
    pub fn finish_loading_physical_font(
        &mut self,
    ) -> Result<Option<(Transfer, Vec<bool>)>, ActorError> {
        self.check_loading()?;
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let result = self
            .cache
            .end_frame_with_tables(&self.tables)
            .map_err(font_error);
        self.terminal |= result.is_err();
        result
    }
    /// Runs physical `5B354` with the actual sync/upload/sync operation before cache clearing.
    /// Failure is terminal and retains the cache and device effects at their original boundary.
    pub fn finish_loading_physical_font_with_upload(
        &mut self,
        upload: impl FnMut(Transfer, Vec<bool>) -> Result<(), ActorError>,
    ) -> Result<(), ActorError> {
        self.check_loading()?;
        self.finish_physical_font_with_upload(upload)
    }

    pub(crate) fn finish_bound_physical_font_with_upload(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        upload: impl FnMut(Transfer, Vec<bool>) -> Result<(), ActorError>,
    ) -> Result<(), ActorError> {
        self.check_binding_key(&owner.0.key(), owner.1)?;
        self.finish_physical_font_with_upload(upload)
    }

    fn finish_physical_font_with_upload(
        &mut self,
        upload: impl FnMut(Transfer, Vec<bool>) -> Result<(), ActorError>,
    ) -> Result<(), ActorError> {
        if self.physical_font.is_none() {
            return Err(invalid("physical packets not selected"));
        }
        let result = self
            .cache
            .end_frame_with_upload(&self.tables, upload)
            .map_err(|error| match error {
                hp2_potter_language_frame::text::GlyphEndError::Frame(error) => font_error(error),
                hp2_potter_language_frame::text::GlyphEndError::Upload(error) => error,
            });
        self.terminal |= result.is_err();
        result
    }
}

struct Physical<'a> {
    text: &'a mut NativeText,
    globals: &'a mut Globals,
    observe: &'a mut dyn FnMut(Store),
}
impl Physical<'_> {
    fn font_address(&self) -> Result<u32, ActorError> {
        self.text
            .physical_font
            .ok_or_else(|| invalid("physical packets not selected"))
    }
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        let font = self.font_address()?;
        let offset = address.wrapping_sub(font);
        if offset == 1 && width == 1 {
            return Ok(u32::from(self.text.cache.font().baseline()));
        }
        if offset == 4 && width == 2 {
            return u32::try_from(self.text.cache.font().glyph_count())
                .map_err(|_| invalid("glyph count"));
        }
        let glyph_offset = offset.wrapping_sub(0x10);
        let count = self.text.cache.font().glyph_count();
        if (glyph_offset as usize) / 8 < count {
            if width != 1 {
                return Err(invalid("unsupported mutable glyph width"));
            }
            let code = u16::try_from(glyph_offset / 8).map_err(|_| invalid("glyph index"))?;
            return self
                .text
                .cache
                .glyph_entry(code)
                .and_then(|g| g.get((glyph_offset & 7) as usize).copied())
                .map(u32::from)
                .ok_or_else(|| invalid("glyph byte"));
        }
        let value = self.globals.read(pc, address, width)?;
        let expected = match address {
            0x7DB6C => Some(font),
            0x7DB70 => Some(font.wrapping_add(0x10)),
            0x7DCD8 => Some(self.text.cache.font().vram().x as u32),
            0x7DCDC => Some(self.text.cache.font().vram().y as u32),
            _ => None,
        };
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            _ => u32::MAX,
        };
        if expected.is_some_and(|v| value != v & mask) {
            return Err(invalid("font globals belong to a different resource"));
        }
        Ok(value)
    }
}
impl glyph::GenericOwner for Physical<'_> {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn read_masked_word(&mut self, pc: u32, a: u32, mask: u32) -> Result<u32, ActorError> {
        self.globals.read_masked_word(pc, a, mask)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let offset = address.wrapping_sub(self.font_address()?);
        if (offset as usize)
            < self
                .text
                .cache
                .font()
                .glyph_count()
                .saturating_mul(8)
                .saturating_add(0x10)
        {
            return Err(invalid("packet aliases font storage"));
        }
        self.globals.write(pc, address, width, value)?;
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            _ => u32::MAX,
        };
        (self.observe)(Store {
            pc,
            address,
            width,
            value: value & mask,
        });
        Ok(())
    }
    fn call(&mut self, call: glyph::Touch5B1B0) -> Result<(), ActorError> {
        let code = u16::try_from(call.code).map_err(|_| invalid("touch code"))?;
        self.text
            .cache
            .touch(&self.text.tables, code)
            .map_err(font_error)
    }
}
impl Service for Physical<'_> {
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError> {
        self.text
            .cache
            .glyph_width(code)
            .map(u32::from)
            .map_err(font_error)
    }
    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError> {
        glyph::execute_197bc(self, [u32::from(code), x as u32, y as u32, color])
    }
    fn parse_number(&mut self, _: &[u16]) -> Result<u32, ActorError> {
        Err(invalid(
            "numeric parser unavailable in centered loading text",
        ))
    }
    fn draw_box(
        &mut self,
        x: i32,
        y: i32,
        color: u32,
        width: u32,
        height: u32,
        semi: bool,
    ) -> Result<(), ActorError> {
        glyph::execute_19a50(self, [x as u32, y as u32, color, width, height], semi)
    }
}
