//! Centered loading text `0x19B94` and fixed-color plain text `0x1A36C`.
//!
//! Both components use the caller-owned glyph, number-parser and primitive services. They do not
//! own font data, a glyph cache or an ordering table, and do not assign a return value to the
//! original void functions.

use crate::ActorError;
use crate::startup_text_layout::Service;

const SPACE: u16 = 0x20;
const NUMBER_TAG: u16 = 0x23;
const LINE_TAG: u16 = 0x5C;
const WRAP_WIDTH: i32 = 451;
const SECOND_LINE_OFFSET: i32 = 16;
const PLAIN_COLOR: u32 = 0x0080_8080;

/// Coordinates and primitive count established by a completed layout pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Horizontal coordinate after the last successful primitive advance.
    pub x: i32,
    /// Vertical coordinate after the optional second-line offset.
    pub y: i32,
    /// Number of successful `draw_char` calls; parser and width calls are excluded.
    pub drawn: u32,
}

fn unit(text: &[u16], index: usize) -> Result<u16, ActorError> {
    text.get(index).copied().ok_or_else(|| {
        ActorError::Range(format!(
            "plain text reached unit {index} without a zero terminator"
        ))
    })
}

fn suffix(text: &[u16], index: usize) -> Result<&[u16], ActorError> {
    text.get(index..).ok_or_else(|| {
        ActorError::Range(format!(
            "plain text suffix {index} is outside the supplied units"
        ))
    })
}

fn advance(index: usize, units: u32) -> Result<usize, ActorError> {
    let units = usize::try_from(units).map_err(|_| {
        ActorError::Range(format!(
            "plain text counter {units} does not fit the host cursor"
        ))
    })?;
    index.checked_add(units).ok_or_else(|| {
        ActorError::Range(format!(
            "plain text cursor {index} plus {units} units overflows the host cursor"
        ))
    })
}

fn color(rgb: [u8; 3]) -> u32 {
    u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16)
}

fn centered_x(screen_width: u32, text_width: u32) -> i32 {
    (screen_width >> 1).wrapping_sub(text_width >> 1) as i32
}

fn measure_count(
    text: &[u16],
    start: usize,
    count: usize,
    service: &mut dyn Service,
) -> Result<u32, ActorError> {
    let mut width = 0u32;
    for offset in 0..count {
        let cursor = advance(
            start,
            u32::try_from(offset).map_err(|_| {
                ActorError::Range("centered text line index does not fit the guest counter".into())
            })?,
        )?;
        width = width.wrapping_add(service.glyph_width(unit(text, cursor)?)?);
    }
    Ok(width)
}

fn measure_to_end(
    text: &[u16],
    start: usize,
    service: &mut dyn Service,
) -> Result<u32, ActorError> {
    let mut cursor = start;
    let mut width = 0u32;
    if unit(text, cursor)? == 0 {
        return Ok(0);
    }
    loop {
        width = width.wrapping_add(service.glyph_width(unit(text, cursor)?)?);
        cursor = advance(cursor, 1)?;
        if unit(text, cursor)? == 0 {
            return Ok(width);
        }
    }
}

fn draw_count(
    text: &[u16],
    count: usize,
    mut x: i32,
    y: i32,
    color: u32,
    drawn: &mut u32,
    service: &mut dyn Service,
) -> Result<i32, ActorError> {
    for cursor in 0..count {
        let step = service.draw_char(unit(text, cursor)?, x, y, color)?;
        x = x.wrapping_add(step as i32);
        *drawn = drawn.wrapping_add(1);
    }
    Ok(x)
}

fn draw_to_end(
    text: &[u16],
    start: usize,
    mut x: i32,
    y: i32,
    color: u32,
    drawn: &mut u32,
    service: &mut dyn Service,
) -> Result<i32, ActorError> {
    let mut cursor = start;
    if unit(text, cursor)? == 0 {
        return Ok(x);
    }
    loop {
        let step = service.draw_char(unit(text, cursor)?, x, y, color)?;
        x = x.wrapping_add(step as i32);
        *drawn = drawn.wrapping_add(1);
        cursor = advance(cursor, 1)?;
        if unit(text, cursor)? == 0 {
            return Ok(x);
        }
    }
}

/// Executes the complete centered layout `0x19B94..0x19EB8`.
///
/// Backslash positions are scanned before any width call. The later measurement treats every
/// unit, including `#` and backslash, as an ordinary glyph. A signed inclusive 451 threshold can
/// replace the last backslash choice with the last measured space. Centering uses unsigned
/// logical halves and wrapping guest addition/subtraction.
pub fn draw_centered(
    text: &[u16],
    y: i32,
    rgb: [u8; 3],
    screen_width: u32,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let mut has_second_line = false;
    let mut split = 0u32;
    if unit(text, 0)? != 0 {
        let mut cursor = 0usize;
        let mut index = 0u32;
        loop {
            let code = unit(text, cursor)?;
            cursor = advance(cursor, 1)?;
            if code == LINE_TAG {
                has_second_line = true;
                split = index;
            }
            if unit(text, cursor)? == 0 {
                break;
            }
            index = index.wrapping_add(1);
        }

        let mut cursor = 0usize;
        let mut index = 0u32;
        let mut last_space = -1i32;
        let mut width = 0u32;
        loop {
            let code = unit(text, cursor)?;
            width = width.wrapping_add(service.glyph_width(code)?);
            if code == SPACE {
                last_space = index as i32;
            }
            if width as i32 >= WRAP_WIDTH {
                width = 0;
                if last_space != -1 {
                    has_second_line = true;
                    split = last_space as u32;
                }
            }
            cursor = advance(cursor, 1)?;
            if unit(text, cursor)? == 0 {
                break;
            }
            index = index.wrapping_add(1);
        }
    }

    let color = color(rgb);
    let mut drawn = 0u32;
    if !has_second_line {
        let width = measure_to_end(text, 0, service)?;
        let x = centered_x(screen_width, width);
        let x = draw_to_end(text, 0, x, y, color, &mut drawn, service)?;
        return Ok(Report { x, y, drawn });
    }

    let first_count = usize::from((split & 0xFFFF) as u16);
    let first_width = measure_count(text, 0, first_count, service)?;
    let first_x = centered_x(screen_width, first_width);
    let _ = draw_count(text, first_count, first_x, y, color, &mut drawn, service)?;

    let second_y = y.wrapping_add(SECOND_LINE_OFFSET);
    let second_start = advance(first_count, 1)?;
    let second_width = measure_to_end(text, second_start, service)?;
    let second_x = centered_x(screen_width, second_width);
    let x = draw_to_end(
        text,
        second_start,
        second_x,
        second_y,
        color,
        &mut drawn,
        service,
    )?;
    Ok(Report {
        x,
        y: second_y,
        drawn,
    })
}

/// Executes the complete fixed-color plain layout `0x1A36C..0x1A410`.
///
/// The current-unit pre-increment occurs before the `#` branch. The parser receives the suffix at
/// original `current + 2`; its actual counter then advances the pre-incremented cursor without a
/// glyph draw or horizontal advance for that tag.
pub fn draw_plain(
    text: &[u16],
    x: i32,
    y: i32,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let mut x = x;
    let mut cursor = 0usize;
    let mut drawn = 0u32;
    if unit(text, cursor)? == 0 {
        return Ok(Report { x, y, drawn });
    }
    loop {
        let code = unit(text, cursor)?;
        cursor = advance(cursor, 1)?;
        if code == NUMBER_TAG {
            let parser_cursor = advance(cursor, 1)?;
            let count = service.parse_number(suffix(text, parser_cursor)?)?;
            cursor = advance(cursor, count)?;
        } else {
            let step = service.draw_char(code, x, y, PLAIN_COLOR)?;
            x = x.wrapping_add(step as i32);
            drawn = drawn.wrapping_add(1);
        }
        if unit(text, cursor)? == 0 {
            return Ok(Report { x, y, drawn });
        }
    }
}
