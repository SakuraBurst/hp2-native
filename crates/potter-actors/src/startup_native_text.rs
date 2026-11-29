//! Persistent resource font/cache and native packet owner bound to one initial World/VM pair.
//!
//! Font loading and preceding text consumers belong to the caller's startup history. Constructing
//! this owner from UNIF executes the font/cache initialization; it does not claim that omitted
//! loading screens or earlier text calls have executed. No RAM snapshot is accepted here.

mod physical;

use hp2_potter_language_frame::ot::OrderingTable;
use hp2_potter_language_frame::text::{Font, FontTables, FontVram, GlyphCache};
use hp2_potter_language_frame::{FrameError, Transfer};

use crate::ActorError;
use crate::initial_resource_call::{
    CharacterClasses, InitialResourceCall, ResourceCallError, ResourceStore,
};
use crate::startup_lifecycle::OwnerKey;
use crate::startup_text::TextParameters;
use crate::startup_text_layout::{self, Input, Report, Service};
use crate::world::World;

fn font_error(error: FrameError) -> ActorError {
    ActorError::Unsupported {
        what: format!("native startup text: {error}"),
        site: None,
    }
}

/// Completed rendering commands of one source frame, detached from mutable cache ownership.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Native ordering table, in the same head-insertion order as the existing frontend renderer.
    pub ordering_table: OrderingTable,
    /// Source font upload and per-word validity; absent when `5B354` found no dirty glyphs.
    pub upload: Option<(Transfer, Vec<bool>)>,
}

/// Move-only font/cache owner. Read-only presentation never advances its glyph or frame state.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct NativeText {
    cache: GlyphCache,
    tables: FontTables,
    ordering_table: Option<OrderingTable>,
    physical_font: Option<u32>,
    binding: Option<(OwnerKey, OwnerKey)>,
    terminal: bool,
}

impl NativeText {
    /// Parses current-WAD UNIF and executes the existing native font/cache initialization.
    /// `vram` must come from the reaching loader branch, not a captured glyph-table snapshot.
    pub fn from_unif(unif: &[u8], tables: FontTables, vram: FontVram) -> Result<Self, ActorError> {
        let font = Font::parse_at(unif, &tables, vram).map_err(font_error)?;
        Ok(Self::from_initialized_cache(GlyphCache::new(font), tables))
    }

    /// Moves the actual cache produced by the loader into the persistent text owner.
    /// This performs no slot/glyph/texture initialization and does not reset its dirty flag.
    /// Loading callbacks and physical packet selection remain subsequent caller operations.
    pub fn from_initialized_cache(cache: GlyphCache, tables: FontTables) -> Self {
        Self {
            cache,
            tables,
            ordering_table: Some(OrderingTable::new(0x400)),
            physical_font: None,
            binding: None,
            terminal: false,
        }
    }

    /// Actual retained glyphs, slots and partially known texture for diagnostics/presentation.
    pub const fn cache(&self) -> &GlyphCache {
        &self.cache
    }

    /// Pending native primitives; borrowing them performs no cache touch, draw or upload.
    pub const fn ordering_table(&self) -> Option<&OrderingTable> {
        self.ordering_table.as_ref()
    }

    pub(crate) fn bind(&mut self, world: &World, vm: OwnerKey) -> Result<(), ActorError> {
        if self.binding.is_some() || self.terminal {
            return Err(ActorError::Range(
                "native text owner already bound or terminal".into(),
            ));
        }
        self.binding = Some((world.lifecycle.key(), vm));
        Ok(())
    }

    pub(crate) fn check_binding(&self, world: &World, vm: &OwnerKey) -> Result<(), ActorError> {
        self.check_binding_key(&world.lifecycle.key(), vm)
    }

    fn check_binding_key(&self, world: &OwnerKey, vm: &OwnerKey) -> Result<(), ActorError> {
        if self.terminal {
            return Err(ActorError::Range("native text owner is terminal".into()));
        }
        if !self
            .binding
            .as_ref()
            .is_some_and(|(bound_world, bound_vm)| {
                bound_world.matches(world) && bound_vm.matches(vm)
            })
        {
            return Err(ActorError::Range(
                "native text owner belongs to another World/VM".into(),
            ));
        }
        Ok(())
    }

    pub(crate) fn measure(
        &mut self,
        text: &[u16],
        parser: &mut Parser<'_>,
    ) -> Result<u32, ActorError> {
        let result = startup_text_layout::measure(
            text,
            &mut TextService {
                owner: self,
                parser: Some(parser),
            },
        );
        self.terminal |= result.is_err();
        result
    }

    pub(crate) fn draw(
        &mut self,
        text: &[u16],
        parameters: &TextParameters,
        input: Input,
        parser: &mut Parser<'_>,
    ) -> Result<Report, ActorError> {
        let result = startup_text_layout::draw(
            text,
            parameters,
            input,
            &mut TextService {
                owner: self,
                parser: Some(parser),
            },
        );
        self.terminal |= result.is_err();
        result
    }

    pub(crate) fn return_to_loading(
        &mut self,
        world: &World,
        vm: &OwnerKey,
    ) -> Result<(), ActorError> {
        self.check_binding(world, vm)?;
        self.binding = None;
        Ok(())
    }
    fn check_loading(&self) -> Result<(), ActorError> {
        if self.terminal || self.binding.is_some() {
            return Err(ActorError::Range(
                "native text loading phase ended or terminal".into(),
            ));
        }
        Ok(())
    }

    /// Executes `19B94` during actual loader callbacks before this owner is bound to a scene.
    /// The centered helper uses glyph widths directly and has no numeric-parser side effects.
    pub fn draw_loading_centered(
        &mut self,
        text: &[u16],
        y: i32,
        rgb: [u8; 3],
        screen_width: u32,
    ) -> Result<crate::startup_plain_text::Report, ActorError> {
        self.check_loading()?;
        let result = crate::startup_plain_text::draw_centered(
            text,
            y,
            rgb,
            screen_width,
            &mut TextService {
                owner: self,
                parser: None,
            },
        );
        self.terminal |= result.is_err();
        result
    }

    /// Executes the actual font-upload/cache-aging call of a loader frame.
    /// Frame scheduling and its preceding drawing operations remain the caller's responsibility.
    pub fn finish_loading_frame(&mut self) -> Result<Frame, ActorError> {
        self.check_loading()?;
        self.finish_frame_inner()
    }

    /// Executes the loader's ordering-table clear before its next drawing pass.
    pub fn clear_loading_frame(&mut self) -> Result<(), ActorError> {
        self.check_loading()?;
        if self.ordering_table.is_none() {
            return Err(ActorError::Range(
                "physical packets require actual clear-OT service".into(),
            ));
        }
        self.ordering_table = Some(OrderingTable::new(0x400));
        Ok(())
    }

    pub(crate) fn finish_frame(
        &mut self,
        world: &World,
        vm: &OwnerKey,
    ) -> Result<Frame, ActorError> {
        self.check_binding(world, vm)?;
        self.finish_frame_inner()
    }

    fn finish_frame_inner(&mut self) -> Result<Frame, ActorError> {
        let ordering_table = self
            .ordering_table
            .as_ref()
            .ok_or_else(|| {
                ActorError::Range("physical packets require actual draw-OT service".into())
            })?
            .clone();
        let result = self
            .cache
            .end_frame_with_tables(&self.tables)
            .map_err(font_error);
        self.terminal |= result.is_err();
        let upload = result?;
        Ok(Frame {
            ordering_table,
            upload,
        })
    }

    pub(crate) fn clear_frame(&mut self, world: &World, vm: &OwnerKey) -> Result<(), ActorError> {
        self.check_binding(world, vm)?;
        if self.ordering_table.is_none() {
            return Err(ActorError::Range(
                "physical packets require actual clear-OT service".into(),
            ));
        }
        self.ordering_table = Some(OrderingTable::new(0x400));
        Ok(())
    }

    pub(crate) fn draw_hud_number(
        &mut self,
        world: &World,
        vm: &OwnerKey,
        format: &crate::startup_hud_number::DecimalFormat,
        x: u32,
        y: u32,
        value: u32,
    ) -> Result<u32, ActorError> {
        self.draw_hud_number_for_owner(&world.lifecycle, vm, format, [x, y, value])
    }

    pub(crate) fn draw_hud_number_for_owner(
        &mut self,
        world: &crate::startup_lifecycle::WorldOwner,
        vm: &OwnerKey,
        format: &crate::startup_hud_number::DecimalFormat,
        [x, y, value]: [u32; 3],
    ) -> Result<u32, ActorError> {
        self.check_binding_key(&world.key(), vm)?;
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
                &mut TextService {
                    owner: self,
                    parser: None,
                },
            )?;
            // Final LHU at 1A3E8 reads the terminator into v0; 2C918 preserves that return.
            Ok(0)
        })();
        self.terminal |= result.is_err();
        result
    }
}

pub(crate) struct Parser<'a> {
    pub(crate) owner: &'a mut InitialResourceCall,
    pub(crate) index: u32,
    pub(crate) classes: &'a CharacterClasses,
    pub(crate) observe: &'a mut dyn FnMut(ResourceStore) -> Result<(), ResourceCallError>,
}

struct TextService<'a, 'parser> {
    owner: &'a mut NativeText,
    parser: Option<&'a mut Parser<'parser>>,
}

impl Service for TextService<'_, '_> {
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError> {
        self.owner
            .cache
            .glyph_width(code)
            .map(u32::from)
            .map_err(font_error)
    }
    fn parse_number(&mut self, units: &[u16]) -> Result<u32, ActorError> {
        let parser = self
            .parser
            .as_mut()
            .ok_or_else(|| ActorError::Unsupported {
                what: "native loading text unexpectedly requires the numeric parser".into(),
                site: None,
            })?;
        parser
            .owner
            .parse_number_observed(parser.index, units, parser.classes, &mut parser.observe)
            .map(|(_, count)| count)
            .map_err(|error| ActorError::Range(format!("native text parser: {error}")))
    }
    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError> {
        self.owner
            .cache
            .draw_char(
                self.owner.ordering_table.as_mut().ok_or_else(|| {
                    ActorError::Range("physical text requires the shared packet owner".into())
                })?,
                &self.owner.tables,
                code,
                x,
                y,
                color,
            )
            .map(|advance| advance as u32)
            .map_err(font_error)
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
        let xy = u32::from(x as u16)
            | (u32::from(y.wrapping_sub(i32::from(self.owner.cache.font().baseline())) as u16)
                << 16);
        let commands = hp2_psx_gpu_subset::decode_all(&[
            0xE1000208,
            (if semi { 0x62000000 } else { 0x60000000 }) | (color & 0xFFFFFF),
            xy,
            (width & 0xFFFF) | (height << 16),
        ])
        .map_err(|e| ActorError::Range(format!("19A50: {e}")))?;
        self.owner
            .ordering_table
            .as_mut()
            .ok_or_else(|| ActorError::Range("19A50 needs packet owner".into()))?
            .add_prim(
                0,
                hp2_potter_language_frame::ot::Element::HintGlyph,
                commands,
            )
            .map_err(font_error)
    }
}
