//! Reached decimal specializations of `610CC`, called by HUD wrappers `2C918` and `2CBBC`.
//!
//! Only the checked format at `7D4C8` with the resource defaults and decimal dispatch is supported.
//! The ASCII result is a caller-local value, not a guest stack address or a general printf service.
use crate::ActorError;

/// Checked immutable format/default inputs of the original HUD number wrapper.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct DecimalFormat {
    _checked: (),
}
fn span(source: &[u8], address: usize, length: usize) -> Result<&[u8], ActorError> {
    let start = address
        .checked_sub(0xF800)
        .ok_or_else(|| ActorError::Range("HUD format address".into()))?;
    source
        .get(start..start.saturating_add(length))
        .ok_or_else(|| ActorError::Range("HUD format source span".into()))
}
impl DecimalFormat {
    /// Checks the actual `%d` string, zero defaults at `74C14` and dispatch target `613D0`.
    pub fn from_us_gam(source: &[u8]) -> Result<Self, ActorError> {
        if span(source, 0x7D4C8, 3)? != b"%d\0"
            || span(source, 0x7D4DC, 10)? != b"%02d:%02d\0"
            || span(source, 0x7D514, 6)? != b"%d/%d\0"
            || span(source, 0x7D568, 5)? != b"%02d\0"
            || span(source, 0x7D6C0, 9)? != b"99'59'59\0"
            || span(source, 0x7D6CC, 6)? != b"0%ld'\0"
            || span(source, 0x7D6D4, 5)? != b"%ld'\0"
            || span(source, 0x7D6DC, 5)? != b"0%ld\0"
            || span(source, 0x7D6E4, 4)? != b"%ld\0"
            || span(source, 0x7D6E8, 5)? != b"%d%%\0"
            || span(source, 0x74C14, 12)? != [0; 12]
            || span(source, 0x7BEA0, 4)? != 0x613D0u32.to_le_bytes()
        {
            return Err(ActorError::Unsupported {
                what: "HUD decimal format/default/dispatch variant".into(),
                site: None,
            });
        }
        Ok(Self { _checked: () })
    }
    /// Source3906C..390AC signed fixed-point completion percentage.
    pub fn format_card_percentage(&self, progress: u32) -> String {
        format!("{}%", ((progress as i32 >> 12).wrapping_mul(100)) / 65)
    }
    /// Source38B14..38C84, using30-Hz play ticks and the original99-hour cap.
    pub fn format_card_time(&self, ticks: u32) -> String {
        fn padded(v: i32) -> String {
            if v < 10 {
                format!("0{v}")
            } else {
                v.to_string()
            }
        }
        let ticks = ticks as i32;
        if ticks > 0xA4CB7F {
            return "99'59'59".into();
        }
        let hours = ticks / 108000;
        let remainder = ticks.wrapping_sub(hours.wrapping_mul(108000));
        let minutes = remainder / 1800;
        let seconds = remainder.wrapping_sub(minutes.wrapping_mul(1800)) / 30;
        format!("{}'{}'{}", padded(hours), padded(minutes), padded(seconds))
    }
    /// Executes the reached signed-magnitude/base-ten conversion including its trailing NUL.
    /// `61408` uses wrapping negation, followed by unsigned division in `614C0..614F0`.
    /// Precision defaults to one, so zero emits one digit; no width padding or sign flag is set.
    pub fn format(&self, value: u32) -> Vec<u8> {
        let negative = (value as i32) < 0;
        let mut magnitude = if negative {
            value.wrapping_neg()
        } else {
            value
        };
        let mut ascii = Vec::with_capacity(12);
        loop {
            let quotient = magnitude / 10;
            let remainder = magnitude.wrapping_sub(quotient.wrapping_mul(10));
            ascii.push((remainder as u8).wrapping_add(b'0'));
            magnitude = quotient;
            if magnitude == 0 {
                break;
            }
        }
        if negative {
            ascii.push(b'-');
        }
        ascii.reverse();
        ascii.push(0);
        ascii
    }

    /// Executes `2CBBC`'s wrapping shifts, unsigned reciprocal products and `99:59` clamp.
    /// The original `7D4DC` format emits two zero-padded decimal fields and a terminator.
    pub fn format_minute_second(&self, value: u32) -> Vec<u8> {
        let scaled = value.wrapping_shl(4).wrapping_sub(value).wrapping_shl(13);
        let mut minutes = ((u64::from(scaled) * 0x91A2_B3C5) >> 54) as u32;
        let remainder = scaled.wrapping_sub(minutes.wrapping_mul(225).wrapping_shl(15));
        let mut seconds = ((u64::from(remainder) * 0x8888_8889) >> 48) as u32;
        if (minutes as i32) >= 100 {
            minutes = 99;
            seconds = 59;
        }
        format!("{minutes:02}:{seconds:02}\0").into_bytes()
    }

    /// Formats the signed `%02d` value used by `2F890` in its private CPU frame.
    pub fn format_width_two(&self, value: u32) -> Vec<u8> {
        format!("{:02}\0", value as i32).into_bytes()
    }
}

/// Draws the reached digit-only branch of `2CA10`, reading the live sprite table twice per digit.
/// Earlier packets remain committed if a later character or texture is unsupported.
pub fn draw_digits(
    owner: &mut impl crate::startup_hud_frame::GenericOwner,
    bytes: &[u8],
    [mut x, y]: [u32; 2],
) -> Result<u32, ActorError> {
    use crate::startup_hud_frame::Call;
    for &byte in bytes {
        if byte == 0 {
            return Ok(0);
        }
        if !byte.is_ascii_digit() {
            return Err(ActorError::Range(format!(
                "2CA10 unsupported ASCII digit {byte:#x}"
            )));
        }
        let address = 0x7E03C + 4 * u32::from(byte - b'0');
        let texture = owner.read32(0x2CA6C, address)?;
        owner.call(Call::Call2C420 {
            pc: 0x2CA70,
            args: [x, y, texture, 0x7F, 0, 0, 0, 0],
        })?;
        let texture = owner.read32(0x2CA8C, address)?;
        let width = owner.call(Call::Call2C574 {
            pc: 0x2CA90,
            a0: texture,
        })?;
        x = x.wrapping_add(width);
    }
    Err(ActorError::Range(
        "2CA10 unterminated private ASCII buffer".into(),
    ))
}
