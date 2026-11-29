//! Native dialogue construction (`587E4`) and voice setup (`5861C`).
//! All guest accesses retain their source widths/order. The owner supplies actual resource,
//! context, font and sound storage; this module creates no RAM image or sound completion state.
use crate::ActorError;
use crate::ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT};

/// Sound operations delegated to the actual native owner by the dialogue helpers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Stop the voice selected by the shared request through `52D8C(1, request)`.
    Stop,
    /// Construct one logical record with `52CB0(1, 1)`.
    Group,
    /// Select a resource with `52C14(selector, number, request)`.
    Prepare {
        /// Six-pointer resource slot (the dialogue caller supplies four).
        selector: u32,
        /// Parsed hexadecimal resource/voice identifier.
        number: u32,
    },
    /// Start the selected request with `52B80(1, request)`.
    Start,
    /// Query the selected request with `52DC0(1, request)`.
    Query,
    /// Apply the shared volume request with `52D24(1, request)`.
    Adjust,
    /// Cursor-change52C14(0,0,7E484) on the auxiliary request.
    CursorPrepare,
    /// Cursor-change52B80(0,7E484) on that same request.
    CursorStart,
    /// One source store in the actual auxiliary UI sound request.
    AuxiliaryStore {
        /// Original store instruction.
        pc: u32,
        /// Byte offset within7E484.
        offset: u32,
        /// Original halfword or word width.
        width: u8,
        /// Source register bits.
        value: u32,
    },
}
/// Source-addressed access to the single live owners. Errors preserve completed prefixes.
pub trait Owner {
    /// Reads an unsigned byte.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Reads an unsigned halfword; signed instructions extend it at the call site.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Reads a word.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Completes one scalar store and records it only after success.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes the actual sound service, preserving nested stores before returning.
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError>;
    /// Observes the parser's CPU-local count (not a guest/global write).
    fn parser_count(&mut self, pc: u32, count: u32);
}
fn half(owner: &mut impl Owner, pc: u32, address: u32) -> Result<u32, ActorError> {
    owner.read16(pc, address).map(|v| v as i16 as i32 as u32)
}

/// Original hexadecimal tag parser. The terminating unit is counted but not accumulated.
pub fn parse_58478(owner: &mut impl Owner, mut text: u32) -> Result<(u32, u32), ActorError> {
    let mut count = 1u32;
    let mut value = 0u32;
    owner.parser_count(0x58480, count);
    loop {
        let code = half(owner, 0x58490, text)?;
        count = count.wrapping_add(1);
        owner.parser_count(0x58498, count);
        let class = owner.read8(0x584A4, 0x75525 + (code & 0xFF))?;
        if class & 0x44 == 0 {
            return Ok((value, count));
        }
        value = value.wrapping_shl(4) | code.wrapping_sub(if code < 0x3A { 0x30 } else { 0x37 });
        text = text.wrapping_add(2);
    }
}

/// Starts/replaces the context's voice; a null resource keeps the original -1/pending behavior.
pub fn voice_5861c(
    owner: &mut impl Owner,
    context: u32,
    number: u32,
    selector: u32,
) -> Result<(), ActorError> {
    if owner.read32(0x5863C, context.wrapping_add(0x5B4))? != u32::MAX {
        let group = owner.read32(0x5864C, context.wrapping_add(0x5B0))?;
        owner.write(0x58654, 0x7F7C0, 4, group)?;
        let slot = owner.read16(0x58658, context.wrapping_add(0x5B4))?;
        owner.write(0x58668, 0x7F7C6, 2, u32::from(slot))?;
        owner.call(0x5866C, Call::Stop)?;
        owner.write(0x58674, context.wrapping_add(0x5B4), 4, u32::MAX)?;
    }
    let mut group = owner.read32(0x58678, context.wrapping_add(0x5B0))?;
    if group == 0 {
        group = owner.call(0x58688, Call::Group)?;
        owner.write(0x58690, context.wrapping_add(0x5B0), 4, group)?;
    }
    owner.write(0x58698, 0x7F7C0, 4, group)?;
    owner.write(0x586A0, 0x7F7C6, 2, 0)?;
    if owner.call(0x586B4, Call::Prepare { selector, number })? != 0 {
        let vm_flag = owner.read32(0x586C8, 0x7FA60)?;
        owner.write(0x586D0, 0x7F7B8, 4, 13)?;
        if vm_flag == 0 {
            owner.write(0x586E4, 0x7F7B8, 4, 45)?;
        }
        owner.write(0x586EC, context.wrapping_add(0x5C0), 4, selector)?;
        owner.write(0x586F4, 0x7F7C8, 4, 127)?;
        owner.write(0x58700, 0x7F7E4, 4, selector)?;
        owner.write(0x58708, 0x7F7D4, 4, 0x1000)?;
        let slot = owner.call(0x5870C, Call::Start)?;
        owner.write(0x58714, context.wrapping_add(0x5B4), 4, slot)?;
    }
    Ok(())
}

/// Counts a zero-terminated sequence of halfwords through the actual context/resource owner.
pub fn length_587b8(owner: &mut impl Owner, mut text: u32) -> Result<u32, ActorError> {
    let mut count = 0u32;
    let mut pc = 0x587B8;
    loop {
        if owner.read16(pc, text)? == 0 {
            return Ok(count);
        }
        count = count.wrapping_add(1);
        text = text.wrapping_add(2);
        pc = 0x587CC;
    }
}

/// Returns pending (-1), inactive (0), or actual active voice (1), preserving status stores.
pub fn status_58734(owner: &mut impl Owner, context: u32) -> Result<u32, ActorError> {
    if owner.read32(0x58744, context.wrapping_add(0x5B8))? != 0 {
        return Ok(u32::MAX);
    }
    if (owner.read32(0x58754, context.wrapping_add(0x5B4))? as i32) < 0 {
        return Ok(0);
    }
    owner.write(0x58768, 0x7F7B8, 4, 0)?;
    let group = owner.read32(0x5876C, context.wrapping_add(0x5B0))?;
    owner.write(0x58774, 0x7F7C0, 4, group)?;
    let slot = owner.read16(0x58778, context.wrapping_add(0x5B4))?;
    owner.write(0x58788, 0x7F7C6, 2, u32::from(slot))?;
    if owner.call(0x5878C, Call::Query)? != 0 {
        return Ok(1);
    }
    owner.write(0x587A0, context.wrapping_add(0x5B4), 4, u32::MAX)?;
    Ok(0)
}

/// Stops a context voice only when its slot is not exactly -1.
pub fn stop_584e8(owner: &mut impl Owner, context: u32) -> Result<(), ActorError> {
    if owner.read32(0x584FC, context.wrapping_add(0x5B4))? == u32::MAX {
        return Ok(());
    }
    let group = owner.read32(0x5850C, context.wrapping_add(0x5B0))?;
    owner.write(0x58514, 0x7F7C0, 4, group)?;
    let slot = owner.read16(0x58518, context.wrapping_add(0x5B4))?;
    owner.write(0x58528, 0x7F7C6, 2, u32::from(slot))?;
    owner.call(0x5852C, Call::Stop)?;
    owner.write(0x58534, context.wrapping_add(0x5B4), 4, u32::MAX)?;
    owner.write(0x58538, context.wrapping_add(0x5B8), 4, 0)
}

/// Drawing operations needed by the active dialogue service on its actual frame packet owner.
pub trait UpdateOwner: Owner {
    /// Executes `197BC` and returns the actual glyph advance.
    fn glyph(&mut self, args: [u32; 4]) -> Result<u32, ActorError>;
    /// Executes `393B4 -> 1A240` for the source ASCII prompt, at x472/y222/style4.
    fn prompt(&mut self, ascii: u32) -> Result<(), ActorError>;
    /// Executes1A240 with text,y,selector,current,style,x on the actual language/font owners.
    fn choice(&mut self, _args: [u32; 6]) -> Result<(), ActorError> {
        Err(ActorError::Unsupported {
            what: "dialogue choice1A240 service".into(),
            site: None,
        })
    }
}

/// Original `1A414` color/tag loop. Its parser starts two units beyond the '#' itself.
pub fn draw_1a414(
    owner: &mut impl UpdateOwner,
    mut text: u32,
    mut x: u32,
    y: u32,
) -> Result<(), ActorError> {
    let mut color = 0x808080;
    if owner.read16(0x1A43C, text)? == 0 {
        return Ok(());
    }
    loop {
        let code = owner.read16(0x1A44C, text)?;
        text = text.wrapping_add(2);
        if code == 0x23 {
            let (_, count) = parse_58478(owner, text.wrapping_add(2))?;
            text = text.wrapping_add(count.wrapping_mul(2));
        } else {
            if code == 0x20 {
                color = 0x808080;
            }
            if code == 0x24 {
                color = 0x808000;
            } else {
                x = x.wrapping_add(owner.glyph([u32::from(code), x, y, color])?);
            }
        }
        if owner.read16(0x1A4B4, text)? == 0 {
            return Ok(());
        }
    }
}

/// Advances a context through its original voice/page/timer gates and draws into this frame.
/// The choice footer retains its two language draws, cursor sound, release arm and CROSS result.
pub fn service_59060(owner: &mut impl UpdateOwner, context: u32) -> Result<(), ActorError> {
    if owner.read8(0x59078, context)? == 0 {
        return Ok(());
    }
    if owner.read16(0x59088, context.wrapping_add(0x5A8))? != 0 {
        return owner.write(0x5909C, context, 1, 0);
    }
    let pending = owner.read32(0x590A0, context.wrapping_add(0x5B8))?;
    if pending != 0 {
        let number = owner.read32(0x590B0, context.wrapping_add(0x5BC))?;
        let selector = owner.read32(0x590B4, context.wrapping_add(0x5C0))?;
        owner.write(
            0x590C0,
            context.wrapping_add(0x5B8),
            4,
            pending.wrapping_sub(1),
        )?;
        voice_5861c(owner, context, number, selector)?;
        if owner.read32(0x590C4, context.wrapping_add(0x5B4))? as i32 >= 0 {
            owner.write(0x590D4, context.wrapping_add(0x5B8), 4, 0)?;
        }
    }
    if (owner.read32(0x590DC, 0x7DC68)? as i32) < 32 && context == SECOND_CONTEXT {
        owner.write(0x59104, 0x7F174, 2, 0)?;
        return owner.write(0x5910C, 0x7F176, 2, 0);
    }
    let status = status_58734(owner, context)?;
    if status as i32 > 0 {
        owner.write(0x59130, 0x7F7B8, 4, 2)?;
        let group = owner.read32(0x59134, context.wrapping_add(0x5B0))?;
        owner.write(0x59144, 0x7F7C0, 4, group)?;
        let slot = owner.read16(0x59148, context.wrapping_add(0x5B4))?;
        owner.write(0x59154, 0x7F7D0, 4, 127)?;
        owner.write(0x5915C, 0x7F7CC, 4, 127)?;
        owner.write(0x59164, 0x7F7C6, 2, u32::from(slot))?;
        owner.call(0x59168, Call::Adjust)?;
        owner.write(0x59170, context.wrapping_add(0x5CA), 2, 0)?;
    }
    if (owner.read32(0x59174, context.wrapping_add(0x5C4))? as i32) < 0 {
        let current = owner.read32(0x59188, 0x7F80C)?;
        let target = owner.read32(0x59190, 0x7F274)?;
        if current == target {
            owner.write(0x591A0, context.wrapping_add(0x5C4), 4, 0x1000)?;
        }
    }
    if owner.read8(0x591A4, context.wrapping_add(0x5CD))? != 0 {
        let delay = owner.read8(0x591B4, context.wrapping_add(0x5CD))?;
        owner.write(0x591B8, context.wrapping_add(0x5AA), 2, 0)?;
        owner.write(
            0x591C4,
            context.wrapping_add(0x5CD),
            1,
            u32::from(delay).wrapping_sub(1),
        )?;
    } else {
        let current = owner.read8(0x591CC, 0x844C2)?;
        let suppress = current == 1 && owner.read16(0x591DC, 0x844C4)? == 9;
        if !suppress
            && context == SECOND_CONTEXT
            && owner.read32(0x59200, 0x7FBF4)? & 0x10 != 0
            && ((owner.read32(0x59218, 0x7F190)? as i32) > 0 || half(owner, 0x5922C, 0x7F194)? != 0)
            && owner.read32(0x59240, 0x7DBB8)? == 2
        {
            let choice = half(owner, 0x59254, 0x7F194)?;
            owner.prompt(if choice != 0 { 0x7DB04 } else { 0x7DB08 })?;
        }
    }
    let mut advance = owner.read16(0x592A0, context.wrapping_add(0x5AA))? != 0
        && (owner.read32(0x592B0, context.wrapping_add(0x5C4))? as i32) > 0;
    let mut footer_lines = None;
    if !advance && half(owner, 0x592C0, context.wrapping_add(0x5CA))? as i32 <= 0 {
        let choice = half(owner, 0x592D0, context.wrapping_add(0x5C8))?;
        if choice != 0 {
            footer_lines = Some(2u32);
        } else if status != 0 {
            footer_lines = Some(3u32);
        } else {
            advance = true;
        }
    }
    if advance {
        let total = owner.read8(0x592E8, context.wrapping_add(1))?;
        let offset = owner.read8(0x592EC, context.wrapping_add(2))?;
        let visible = owner.read8(0x592F0, context.wrapping_add(3))?;
        if i32::from(visible) < i32::from(total) - i32::from(offset) {
            let offset = owner.read8(0x59304, context.wrapping_add(2))?;
            let visible = owner.read8(0x59308, context.wrapping_add(3))?;
            let remaining = half(owner, 0x5930C, context.wrapping_add(0x5CA))? as i32;
            owner.write(0x59310, context.wrapping_add(0x5AA), 2, 0)?;
            let offset = u32::from(offset) + u32::from(visible);
            owner.write(0x5931C, context.wrapping_add(2), 1, offset)?;
            if remaining <= 0 {
                let total = owner.read8(0x59324, context.wrapping_add(1))?;
                let visible = owner.read8(0x59328, context.wrapping_add(3))?;
                let remaining = u32::from(total).wrapping_sub(offset & 0xFF);
                if (remaining as i32) < i32::from(visible) {
                    owner.write(0x5933C, context.wrapping_add(3), 1, remaining)?;
                }
                let mut visible = owner.read8(0x59340, context.wrapping_add(3))?;
                owner.write(0x5934C, context.wrapping_add(0x5CA), 2, 30)?;
                let mut i = 0u32;
                while i < u32::from(visible) {
                    let offset = owner.read8(0x59350, context.wrapping_add(2))?;
                    let length = length_587b8(
                        owner,
                        context
                            .wrapping_add(4)
                            .wrapping_add((i + u32::from(offset)).wrapping_mul(0xA0)),
                    )?;
                    i += 1;
                    let time = owner.read16(0x59378, context.wrapping_add(0x5CA))?;
                    visible = owner.read8(0x5937C, context.wrapping_add(3))?;
                    owner.write(
                        0x5938C,
                        context.wrapping_add(0x5CA),
                        2,
                        u32::from(time).wrapping_add(length),
                    )?;
                }
            }
        } else {
            if status != 0 {
                stop_584e8(owner, context)?;
            }
            let time = half(owner, 0x593A8, context.wrapping_add(0x5CA))? as i32;
            let exit = if time <= 0 {
                0x1000
            } else {
                u32::from(owner.read16(0x593B8, context.wrapping_add(0x5AA))?)
            };
            owner.write(0x593C0, context.wrapping_add(0x5A8), 2, exit)?;
            return owner.write(0x593C8, context.wrapping_add(0x5CA), 2, 0);
        }
    }
    let max_lines = match footer_lines {
        Some(lines) => lines,
        None => {
            if half(owner, 0x593CC, context.wrapping_add(0x5C8))? == 0 {
                3
            } else {
                2
            }
        }
    };
    let visible = owner.read8(
        if max_lines == 2 { 0x593DC } else { 0x593E8 },
        context.wrapping_add(3),
    )?;
    let delta = max_lines.wrapping_sub(u32::from(visible)).wrapping_mul(15);
    let y = owner.read16(0x59404, context.wrapping_add(0x5A6))?;
    let mut y = u32::from(y).wrapping_add(((delta.wrapping_add(delta >> 31) as i32) >> 1) as u32);
    let mut visible = owner.read8(0x59410, context.wrapping_add(3))?;
    let mut i = 0u32;
    while i < u32::from(visible) {
        let offset = owner.read8(0x59428, context.wrapping_add(2))?;
        let x = owner.read16(0x5942C, context.wrapping_add(0x5A4))?;
        draw_1a414(
            owner,
            context
                .wrapping_add(4)
                .wrapping_add((i + u32::from(offset)).wrapping_mul(0xA0)),
            u32::from(x),
            y,
        )?;
        y = y.wrapping_add(15);
        visible = owner.read8(0x5944C, context.wrapping_add(3))?;
        i += 1;
    }
    let time = half(owner, 0x59460, context.wrapping_add(0x5CA))? as i32;
    let bits = owner.read16(0x59464, context.wrapping_add(0x5CA))?;
    if time > 0 {
        let delta = owner.read16(0x59474, 0x7E534)?;
        owner.write(
            0x59480,
            context.wrapping_add(0x5CA),
            2,
            u32::from(bits).wrapping_sub(u32::from(delta)),
        )?;
    }
    if half(owner, 0x594B8, context.wrapping_add(0x5C8))? != 0 {
        choice_footer(owner, context)?;
    }
    Ok(())
}

/// Builds the original persistent context, including tags, wrapping and visible-line duration.
pub fn begin_587e4(
    owner: &mut impl Owner,
    context: u32,
    actor: u32,
    index: u32,
) -> Result<(), ActorError> {
    let table = owner.read32(0x58800, 0x7DFEC)?;
    let mut text = owner.read32(0x58830, table.wrapping_add(index.wrapping_mul(4)))?;
    for row in (0..9u32).rev() {
        owner.write(0x58834, context.wrapping_add(4 + row * 0xA0), 2, 0)?;
    }
    let mut code = half(owner, 0x5885C, text)?;
    if code == 0x23 {
        let (number, count) = parse_58478(owner, text.wrapping_add(2))?;
        text = text.wrapping_add(count.wrapping_mul(2)); // JAL delay slot 58894.
        voice_5861c(owner, context, number, 4)?;
        if owner.read32(0x58898, context.wrapping_add(0x5B4))? == u32::MAX {
            owner.write(0x588A8, context.wrapping_add(0x5BC), 4, number)?;
            owner.write(0x588AC, context.wrapping_add(0x5B8), 4, 8)?;
        }
        code = half(owner, 0x588B0, text)?;
    }
    if code == 0x24 {
        if context == SECOND_CONTEXT {
            let a = half(owner, 0x588D0, text.wrapping_add(2))?.wrapping_sub(0x30);
            let b = half(owner, 0x588D4, text.wrapping_add(4))?.wrapping_sub(0x30);
            let c = half(owner, 0x58904, text.wrapping_add(6))?.wrapping_sub(0x30);
            let value = a
                .wrapping_mul(100)
                .wrapping_add(b.wrapping_mul(10))
                .wrapping_add(c)
                .wrapping_shl(12);
            owner.write(0x58918, 0x7F274, 4, value)?;
        }
        text = text.wrapping_add(8);
        code = half(owner, 0x58920, text)?;
    }
    if code == 0x2A && context == FIRST_CONTEXT {
        return owner.write(0x58944, FIRST_CONTEXT, 1, 0);
    }
    let mut row = 0u32;
    let final_width = loop {
        let mut width = 0u32;
        let mut cursor = 0u32;
        let mut split = 0u32;
        let mut previous_space = 0u32;
        let limit = if row % 3 == 2 { 436 } else { 452 };
        loop {
            let code = half(owner, 0x5898C, text.wrapping_add(cursor.wrapping_mul(2)))?;
            if code == 0x20 {
                let font = owner.read32(0x589A0, 0x7DB70)?;
                previous_space = split;
                let advance = owner.read8(0x589A8, font.wrapping_add(0x100))?;
                split = cursor;
                width = width.wrapping_add(u32::from(advance));
            } else if code == 0 || code == 10 {
                split = cursor;
            } else {
                let font = owner.read32(0x589D0, 0x7DB70)?;
                let advance = owner.read8(0x589DC, font.wrapping_add(code.wrapping_shl(3)))?;
                width = width.wrapping_add(u32::from(advance));
            }
            let code = half(owner, 0x589F0, text.wrapping_add(cursor.wrapping_mul(2)))?;
            if code == 0 || code == 10 || width > limit || (cursor as i32) >= 79 {
                break;
            }
            cursor = cursor.wrapping_add(1);
        }
        let mut hard_break = false;
        if split == 0 {
            hard_break = width > limit || (cursor as i32) >= 79;
            split = cursor;
        }
        // 283A4 returns exactly (word802D0 == 1).
        if owner.read32(0x283A8, 0x802D0)? == 1 {
            for i in 0..5 {
                let next = half(
                    owner,
                    0x58A5C,
                    text.wrapping_add(split.wrapping_mul(2)).wrapping_add(2),
                )?;
                let punctuation = owner.read8(0x58A60, 0x7DAFC + i)?;
                if next == u32::from(punctuation) {
                    split = previous_space;
                }
            }
        }
        let destination = context.wrapping_add(4).wrapping_add(row.wrapping_mul(0xA0));
        for i in 0..split {
            let unit = owner.read16(0x58A94, text.wrapping_add(i.wrapping_mul(2)))?;
            owner.write(
                0x58AA4,
                destination.wrapping_add(i.wrapping_mul(2)),
                2,
                u32::from(unit),
            )?;
        }
        owner.write(
            0x58AC4,
            destination.wrapping_add(split.wrapping_mul(2)),
            2,
            0,
        )?;
        let last = half(owner, 0x58AD0, text.wrapping_add(cursor.wrapping_mul(2)))?;
        row = row.wrapping_add(1); // Taken and non-taken branch delay slot 58ADC.
        if last == 0 {
            break width;
        }
        text = text
            .wrapping_add(split.wrapping_mul(2))
            .wrapping_add(if hard_break { 0 } else { 2 });
    };
    owner.write(0x58B24, context, 1, 1)?;
    owner.write(0x58B28, context.wrapping_add(1), 1, row)?;
    owner.write(0x58B2C, context.wrapping_add(2), 1, 0)?;
    let buttons = owner.read16(0x58B34, 0x7DF94)?;
    owner.write(0x58B3C, context.wrapping_add(0x5A8), 2, 0)?;
    owner.write(0x58B40, context.wrapping_add(0x5AA), 2, 0)?;
    owner.write(0x58B4C, context.wrapping_add(0x5D0), 4, actor)?;
    owner.write(0x58B50, context.wrapping_add(0x5CD), 1, 20)?;
    owner.write(
        0x58B58,
        context.wrapping_add(0x5AC),
        2,
        u32::from(buttons & 0xF000),
    )?;
    let x = if row & 0xFF == 1 {
        512u32.wrapping_sub(final_width) >> 1
    } else {
        30
    };
    owner.write(0x58B78, context.wrapping_add(0x5A4), 2, x)?;
    let lines = if half(owner, 0x58B7C, context.wrapping_add(0x5C8))? == 0 {
        3
    } else {
        2
    };
    owner.write(0x58B90, context.wrapping_add(3), 1, lines)?;
    let actual = owner.read8(0x58B94, context.wrapping_add(1))?;
    let visible = owner.read8(0x58B98, context.wrapping_add(3))?;
    if actual < visible {
        owner.write(0x58BAC, context.wrapping_add(3), 1, u32::from(actual))?;
    }
    let mut visible = owner.read8(0x58BB0, context.wrapping_add(3))?;
    owner.write(0x58BBC, context.wrapping_add(0x5CA), 2, 30)?;
    let mut i = 0u32;
    while i < u32::from(visible) {
        let length = length_587b8(
            owner,
            context.wrapping_add(4).wrapping_add(i.wrapping_mul(0xA0)),
        )?;
        i = i.wrapping_add(1);
        let duration = owner.read16(0x58BDC, context.wrapping_add(0x5CA))?;
        visible = owner.read8(0x58BE0, context.wrapping_add(3))?;
        owner.write(
            0x58BF0,
            context.wrapping_add(0x5CA),
            2,
            u32::from(duration).wrapping_add(length.wrapping_mul(3)),
        )?;
    }
    if context == SECOND_CONTEXT || owner.read32(0x58C08, 0x7DC64)? != 0 {
        owner.read8(0x58C18, context.wrapping_add(3))?;
        owner.write(0x58C20, context.wrapping_add(0x5A6), 2, 190)?;
    } else {
        owner.write(0x58C48, context.wrapping_add(0x5A6), 2, 120)?;
    }
    Ok(())
}

/// Executes594C8..5966C after the normal text/timer pass.
fn choice_footer(owner: &mut impl UpdateOwner, context: u32) -> Result<(), ActorError> {
    let current = u32::from(owner.read8(0x594C8, context.wrapping_add(0x5CC))?);
    let language = owner.read32(0x594D0, 0x8034C)?;
    let text = owner.read32(0x594E4, language.wrapping_add(0x530))?;
    owner.choice([text, 224, 1, current, 5, 224])?;
    let current = u32::from(owner.read8(0x594F4, context.wrapping_add(0x5CC))?);
    let language = owner.read32(0x594FC, 0x8034C)?;
    let text = owner.read32(0x59510, language.wrapping_add(0x230))?;
    owner.choice([text, 224, 0, current, 4, 288])?;
    if owner.read32(0x59520, 0x7DF94)? & 0x80 != 0
        && owner.read8(0x59534, context.wrapping_add(0x5CC))? == 0
    {
        owner.write(0x59554, context.wrapping_add(0x5CC), 1, 1)?;
        cursor_sound(owner, [0x59560, 0x5956C, 0x59578, 0x5957C, 0x59588])?;
    }
    if owner.read32(0x59594, 0x7DF94)? & 0x20 != 0
        && owner.read8(0x595A8, context.wrapping_add(0x5CC))? != 0
    {
        owner.write(0x595C8, context.wrapping_add(0x5CC), 1, 0)?;
        cursor_sound(owner, [0x595D0, 0x595DC, 0x595E8, 0x595EC, 0x595F8])?;
    }
    if owner.read16(0x59600, context.wrapping_add(0x5A8))? != 0 {
        return Ok(());
    }
    if owner.read32(0x59614, 0x7DF94)? & 0x4000 != 0 {
        if half(owner, 0x59628, context.wrapping_add(0x5C8))? != 2 {
            return Ok(());
        }
        if owner.read8(0x59638, context.wrapping_add(0x5CC))? != 0 {
            owner.write(0x5964C, context.wrapping_add(0x5A8), 2, 0x2000)?;
        } else {
            owner.write(0x59654, context.wrapping_add(0x5A8), 2, 0x1000)?;
            stop_584e8(owner, context)?;
        }
    } else {
        owner.write(0x5966C, context.wrapping_add(0x5C8), 2, 2)?;
    }
    Ok(())
}
fn cursor_sound(owner: &mut impl UpdateOwner, pcs: [u32; 5]) -> Result<(), ActorError> {
    for (pc, offset, width, value) in [
        (pcs[0], 0, 4, 9),
        (pcs[1], 14, 2, 0xFFFF),
        (pcs[2], 16, 4, 127),
    ] {
        owner.write(pc, 0x7E484u32.wrapping_add(offset), width, value)?;
    }
    owner.call(pcs[3], Call::CursorPrepare)?;
    owner.call(pcs[4], Call::CursorStart)?;
    Ok(())
}
