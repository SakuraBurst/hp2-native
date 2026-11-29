//! Source-ordered text measurement, wrapping and drawing layout from `US.GAM`.
//!
//! This is the bounded component formed by helpers `0x1972C`, `0x1A4E0` and `0x1A574`.
//! Glyph metrics, the external `0x58478` number parser and primitive emission remain explicit
//! caller-owned services. In particular, this module has no font, glyph cache or GPU state.

use crate::ActorError;
use crate::startup_text::{TEMPLATE_BASE, TextParameters};

const SPACE: u16 = 0x20;
const NUMBER_TAG: u16 = 0x23;
const COLOR_TAG: u16 = 0x24;
const RIGHT_EDGE: i32 = 489;
const LINE_HEIGHT: i32 = 17;
const TAG_COLOR: u32 = 0x0080_8000;

/// External operations used by the text layout helpers.
pub trait Service {
    /// Returns the established glyph width for one UTF-16 code unit.
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError>;

    /// Runs the external parser and returns its actual counter written at `0x58498`.
    ///
    /// The return value is neither the parsed number nor a count of units consumed by this crate.
    fn parse_number(&mut self, units: &[u16]) -> Result<u32, ActorError>;

    /// Emits one character and returns the horizontal advance of that primitive.
    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError>;

    /// Emits the style-2/style-3 background rectangle.
    fn draw_box(
        &mut self,
        x: i32,
        y: i32,
        color: u32,
        width: u32,
        height: u32,
        semi_transparent: bool,
    ) -> Result<(), ActorError>;
}

/// Scalar caller inputs to `0x1A574`; the wrapper-owned parameter record is not duplicated here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Input {
    /// Initial and line-reset horizontal coordinate.
    pub x: i32,
    /// Initial vertical coordinate.
    pub y: i32,
    /// Original text color in red, green, blue byte order.
    pub rgb: [u8; 3],
    /// Caller tag gate; zero enables the initial-four-unit `$` skip.
    pub skip_tag: u8,
}

/// Final layout coordinates after the completed drawing pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Final horizontal coordinate.
    pub x: i32,
    /// Final vertical coordinate.
    pub y: i32,
}

fn unit(text: &[u16], index: usize) -> Result<u16, ActorError> {
    text.get(index).copied().ok_or_else(|| {
        ActorError::Range(format!(
            "text layout reached unit {index} without a zero terminator"
        ))
    })
}

fn suffix(text: &[u16], index: usize) -> Result<&[u16], ActorError> {
    text.get(index..).ok_or_else(|| {
        ActorError::Range(format!(
            "text layout suffix {index} is outside the supplied units"
        ))
    })
}

fn advance(index: usize, units: u32) -> Result<usize, ActorError> {
    let units = usize::try_from(units).map_err(|_| {
        ActorError::Range(format!(
            "text parser counter {units} does not fit the host cursor"
        ))
    })?;
    index.checked_add(units).ok_or_else(|| {
        ActorError::Range(format!(
            "text layout cursor {index} plus {units} units overflows the host cursor"
        ))
    })
}

fn color(rgb: [u8; 3]) -> u32 {
    u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16)
}

/// Measures text with helper `0x1972C`, including its actual parser-counter cursor rule.
///
/// The accumulator wraps as a guest `addu`. The input is scanned only as execution reaches it;
/// an absent terminator therefore preserves all earlier service effects.
pub fn measure(text: &[u16], service: &mut dyn Service) -> Result<u32, ActorError> {
    let mut cursor = 0usize;
    let mut width = 0u32;
    loop {
        let code = unit(text, cursor)?;
        if code == 0 {
            return Ok(width);
        }
        if code == NUMBER_TAG {
            let parser_cursor = advance(cursor, 1)?;
            let count = service.parse_number(suffix(text, parser_cursor)?)?;
            cursor = advance(cursor, count)?;
        } else {
            width = width.wrapping_add(service.glyph_width(code)?);
        }
        cursor = advance(cursor, 1)?;
    }
}

/// Applies helper `0x1A4E0` to the current character (`s1 - 2` after the increment).
fn wraps_next_word(
    text: &[u16],
    mut cursor: usize,
    mut x: i32,
    service: &mut dyn Service,
) -> Result<bool, ActorError> {
    if unit(text, cursor)? != SPACE {
        return Ok(false);
    }
    cursor = advance(cursor, 1)?;
    if unit(text, cursor)? == 0 {
        return Ok(false);
    }
    loop {
        let code = unit(text, cursor)?;
        if code == SPACE {
            return Ok(false);
        }
        let width = service.glyph_width(code)?;
        cursor = advance(cursor, 1)?;
        x = x.wrapping_add(width as i32);
        if x >= RIGHT_EDGE {
            return Ok(true);
        }
        if unit(text, cursor)? == 0 {
            return Ok(false);
        }
    }
}

struct Loop<'a> {
    text: &'a [u16],
    cursor: usize,
    x: i32,
    y: i32,
    reset_x: i32,
    original_color: u32,
    shadow_color: u32,
    current_color: u32,
    double_draw: bool,
    wrap: bool,
}

impl Loop<'_> {
    fn run(&mut self, service: &mut dyn Service) -> Result<(), ActorError> {
        loop {
            let current_cursor = self.cursor;
            let code = unit(self.text, self.cursor)?;
            if code == 0 {
                return Ok(());
            }

            // Every style's branch delay slot performs this pre-increment, including SPACE.
            self.cursor = advance(self.cursor, 1)?;
            if code == SPACE {
                self.current_color = self.original_color;
            }
            if code == COLOR_TAG {
                self.current_color = TAG_COLOR;
                continue;
            }
            if code == NUMBER_TAG {
                let parser_cursor = advance(self.cursor, 1)?;
                let count = service.parse_number(suffix(self.text, parser_cursor)?)?;
                self.cursor = advance(self.cursor, count)?;
                continue;
            }
            if self.wrap && wraps_next_word(self.text, current_cursor, self.x, service)? {
                self.x = self.reset_x;
                self.y = self.y.wrapping_add(LINE_HEIGHT);
            }

            let first = service.draw_char(code, self.x, self.y, self.current_color)?;
            let advance_by = if self.double_draw {
                service.draw_char(
                    code,
                    self.x.wrapping_add(1),
                    self.y.wrapping_add(1),
                    self.shadow_color,
                )?
            } else {
                first
            };
            self.x = self.x.wrapping_add(advance_by as i32);
        }
    }
}

/// Executes text drawing layout `0x1A574` in source order.
///
/// Template bytes are read in exact order 1, 0, 2 before measurement, then byte 3 after the
/// initial right-edge decision. No whole-text validation is performed before service effects.
pub fn draw(
    text: &[u16],
    parameters: &TextParameters,
    input: Input,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let shadow_green = parameters.read_byte(TEMPLATE_BASE.wrapping_add(1))?;
    let shadow_red = parameters.read_byte(TEMPLATE_BASE)?;
    let shadow_blue = parameters.read_byte(TEMPLATE_BASE.wrapping_add(2))?;
    draw_after_shadow(
        text,
        [shadow_red, shadow_green, shadow_blue],
        || parameters.read_byte(TEMPLATE_BASE.wrapping_add(3)),
        input,
        service,
    )
}

/// Executes `0x1A574` with a caller-local four-byte template (shadow RGB, style), as `2C97C`
/// builds on its stack. The bytes have no global owner and reads of them have no effects.
pub fn draw_local_template(
    text: &[u16],
    template: [u8; 4],
    input: Input,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let [red, green, blue, style] = template;
    draw_after_shadow(text, [red, green, blue], || Ok(style), input, service)
}

fn draw_after_shadow(
    text: &[u16],
    shadow: [u8; 3],
    style: impl FnOnce() -> Result<u8, ActorError>,
    input: Input,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let shadow_color = color(shadow);
    let original_color = color(input.rgb);

    let mut cursor = 0usize;
    if input.skip_tag == 0 && unit(text, 0)? == COLOR_TAG {
        cursor = advance(cursor, 4)?;
    }
    let measured = measure(suffix(text, cursor)?, service)?;
    let mut x = input.x;
    let mut reset_x = input.x;
    if x.wrapping_add(measured as i32) >= RIGHT_EDGE {
        reset_x = 24;
        x = 24;
    }
    let style = style()?;
    let mut state = Loop {
        text,
        cursor,
        x,
        y: input.y,
        reset_x,
        original_color,
        shadow_color,
        current_color: original_color,
        double_draw: style == 1,
        wrap: matches!(style, 0 | 1) || style > 3,
    };

    if style == 2 || style == 3 {
        let line_start = x;
        state.wrap = false;
        state.run(service)?;
        service.draw_box(
            line_start.wrapping_sub(4),
            state.y.wrapping_add(1),
            shadow_color,
            state.x.wrapping_sub(line_start).wrapping_add(9) as u32,
            15,
            style == 3,
        )?;
    } else {
        state.run(service)?;
    }

    Ok(Report {
        x: state.x,
        y: state.y,
    })
}
