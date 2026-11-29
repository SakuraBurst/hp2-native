#![allow(clippy::unwrap_used)]

use hp2_potter_actors::{ActorError, startup_plain_text, startup_text_layout::Service};

#[derive(Default)]
struct Glyphs {
    calls: Vec<(u16, i32, i32)>,
    space_width: u32,
    a_width: u32,
}

impl Service for Glyphs {
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError> {
        Ok(match code {
            0x41 => self.a_width,
            0x20 => self.space_width,
            _ => 1,
        })
    }
    fn parse_number(&mut self, _: &[u16]) -> Result<u32, ActorError> {
        Err(ActorError::Range(
            "centered source never calls the parser".into(),
        ))
    }
    fn draw_char(&mut self, code: u16, x: i32, y: i32, _: u32) -> Result<u32, ActorError> {
        self.calls.push((code, x, y));
        self.glyph_width(code)
    }
    fn draw_box(
        &mut self,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
        _: u32,
        _: bool,
    ) -> Result<(), ActorError> {
        Err(ActorError::Range(
            "centered source never draws a box".into(),
        ))
    }
}

#[test]
fn threshold_resets_width_in_beq_delay_even_without_previous_space() {
    // 19C68 BEQ last_space,-1; 19C6C MOVE s3,zero executes on BOTH branch outcomes.
    let mut glyphs = Glyphs {
        a_width: 500,
        space_width: 1,
        ..Default::default()
    };
    let result =
        startup_plain_text::draw_centered(&[0x41, 0x20, 0x42, 0], 200, [128; 3], 512, &mut glyphs)
            .unwrap();
    assert_eq!(result.drawn, 3);
    assert_eq!(
        glyphs.calls,
        [(0x41, 5, 200), (0x20, 505, 200), (0x42, 506, 200)]
    );
}

#[test]
fn line_selection_is_set_to_one_and_cannot_wrap_after_65536_thresholds() {
    // 19C70 ADDIU s7,zero,1: the line selector is a flag, never an incrementing count.
    let mut text = vec![0x20; 65536];
    text.push(0);
    let mut glyphs = Glyphs {
        space_width: 451,
        ..Default::default()
    };
    let result = startup_plain_text::draw_centered(&text, 200, [128; 3], 512, &mut glyphs).unwrap();
    assert_eq!(result.y, 216);
    assert_eq!(result.drawn, 65535);
}
