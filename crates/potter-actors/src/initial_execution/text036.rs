//! Physical opcode1E1 layout while retaining the actual World at every diagnostic callback.
use super::*;
use crate::{
    startup_native_text::NativeText,
    startup_text_layout::{self as layout, Service},
};
struct Physical<'a> {
    text: &'a mut NativeText,
    resource: &'a mut InitialResourceCall,
    events: &'a mut Vec<InitialNative>,
    world: &'a mut World,
    observer: &'a mut dyn vm::Observer,
    actor: usize,
    site: Site,
    index: u32,
    classes: &'a CharacterClasses,
    vm: &'a OwnerKey,
}
impl Service for Physical<'_> {
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError> {
        self.text
            .cache()
            .glyph_width(code)
            .map(u32::from)
            .map_err(|e| ActorError::Range(format!("native text: {e}")))
    }
    fn parse_number(&mut self, units: &[u16]) -> Result<u32, ActorError> {
        self.resource
            .parse_number_observed(self.index, units, self.classes, |store| {
                if store.target != ResourceStoreTarget::ParserCount {
                    return Err(owner_write(store, "text parser attempted a guest store"));
                }
                let event = InitialNative::ResourceParserCount {
                    pc: self.site.pc,
                    source_pc: store.pc,
                    value: store.value,
                };
                self.events.push(event);
                self.observer.native(self.world, self.actor, &event);
                Ok(())
            })
            .map(|(_, count)| count)
            .map_err(|e| ActorError::Range(format!("native text parser: {e}")))
    }
    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError> {
        self.text.draw_bound_glyph_physical(
            (&self.world.lifecycle, self.vm),
            &mut self.world.engine.words,
            [u32::from(code), x as u32, y as u32, color],
            &mut |store| self.observer.store(self.actor, self.site, store),
        )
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
        self.text.draw_bound_box_physical(
            (&self.world.lifecycle, self.vm),
            &mut self.world.engine.words,
            [x as u32, y as u32, color, width, height],
            semi,
            &mut |s| self.observer.store(self.actor, self.site, s),
        )
    }
}
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    text: &mut NativeText,
    resource: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    context: NativeContext<'_>,
    units: &[u16],
    classes: &CharacterClasses,
    index: u32,
    vm: &OwnerKey,
) -> Result<(u32, layout::Report), ActorError> {
    let result = (|| {
        let mut service = Physical {
            text,
            resource,
            events,
            world,
            observer: context.observer,
            actor: context.actor,
            site: context.site,
            index,
            classes,
            vm,
        };
        //45C54 calls1A574 directly, without the wrapper's centering measurement.
        let width = if matches!(context.site.word & 0xFFFF, 0x1EE | 0x1F0) {
            0
        } else {
            layout::measure(units, &mut service)?
        };
        // Read-only parameter value; physical drawing cannot mutate this owner. World itself
        // remains in place, so numeric-parser observations see all preceding packet writes.
        let parameters = service.world.engine.text_parameters.clone();
        let base = crate::startup_text::PARAMETERS_BASE;
        let green = parameters.read_byte(base.wrapping_add(9))?;
        let blue = parameters.read_byte(base.wrapping_add(10))?;
        let red = parameters.read_byte(base.wrapping_add(8))?;
        let center = parameters.read_word(base)?;
        let offset = alignment_offset(context.site.word & 0xFFFF, width);
        let y = parameters.read_word(base.wrapping_add(4))? as i32;
        let input = layout::Input {
            x: center.wrapping_sub(offset) as i32,
            y,
            rgb: [red, green, blue],
            skip_tag: u8::from(context.site.word & 0xFFFF != 0x20A),
        };
        let report = layout::draw(units, &parameters, input, &mut service)?;
        Ok((width, report))
    })();
    if result.is_err() {
        text.mark_physical_failure();
    }
    result
}

pub(super) fn alignment_offset(opcode: u32, width: u32) -> u32 {
    if matches!(opcode, 0x1EF | 0x1F1) {
        // 45EAC subtracts the full width, so the configured X is the right edge.
        width
    } else {
        ((width.wrapping_add(width >> 31) as i32) >> 1) as u32
    }
}

/// 45CDC formats only the actual EXE %d string, converts bytes through39394, then draws centered.
pub(super) fn number(
    mut text: Option<&mut NativeText>,
    vm: &OwnerKey,
    resource: &mut InitialResourceCall,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    context: NativeContext<'_>,
) -> Result<InitialNative, ActorError> {
    let operand = vm::pop_wrapping_observed(
        world,
        context.actor,
        context.site,
        0x45CFC,
        context.observer,
    )?;
    let value = (world.guest_word(operand)? as i32) >> 12;
    if world.exe.bytes_at(0x7D8A8, 3)? != b"%d\0" {
        return Err(ActorError::Unsupported {
            what: "610CC format at7D8A8 differs from %d".into(),
            site: Some(context.site),
        });
    }
    let native = text.as_mut().ok_or_else(|| ActorError::Unsupported {
        what: "20A requires retained font for39394".into(),
        site: Some(context.site),
    })?;
    native.check_binding(world, vm)?;
    let mut units = Vec::new();
    for byte in value.to_string().bytes() {
        units.push(if native.uses_physical_packets() {
            native.map_bound_ascii((&world.lifecycle, vm), &world.engine.words, byte)?
        } else {
            native
                .cache()
                .font()
                .map_ascii(byte)
                .map_err(|e| ActorError::Range(format!("39394: {e}")))?
        });
    }
    units.push(0);
    let pc = context.site.pc;
    let drawn = if world.engine.accumulator < 0x200 {
        let classes = CharacterClasses::new(world.exe.bytes_at(OP206_CLASS_TABLE, 256)?)
            .map_err(|e| resource_call_error(context.site, e))?;
        Some(draw(
            native,
            resource,
            events,
            world,
            NativeContext {
                actor: context.actor,
                site: context.site,
                observer: context.observer,
            },
            &units,
            &classes,
            0,
            vm,
        )?)
    } else {
        None
    };
    world
        .engine
        .text_parameters
        .reset_observed(|s| context.observer.store(context.actor, context.site, s))?;
    Ok(InitialNative::NumberDraw { pc, value, drawn })
}
