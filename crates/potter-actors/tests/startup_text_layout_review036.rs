#![allow(clippy::indexing_slicing, clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    startup_text::{TEMPLATE_BASE, TextParameters},
    startup_text_layout::{self, Input, Service},
};
#[derive(Default)]
struct Glyphs {
    calls: Vec<(u16, i32, i32, u32)>,
}
impl Service for Glyphs {
    fn glyph_width(&mut self, _: u16) -> Result<u32, ActorError> {
        Ok(10)
    }
    fn parse_number(&mut self, _: &[u16]) -> Result<u32, ActorError> {
        panic!("unexpected number")
    }
    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError> {
        self.calls.push((code, x, y, color));
        Ok(10)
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
        panic!("unexpected box")
    }
}
#[test]
fn wrap_helper_receives_current_character_pointer_before_the_preincrement() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let exe = hp2_test_data::us_gam().unwrap();
    for pc in [0x1A6A8usize, 0x1A8C8] {
        assert_eq!(
            u32::from_le_bytes(exe[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            0x2624FFFE
        );
    }
    for style in [0, 1] {
        let mut parameters = TextParameters::unknown();
        parameters.reset_observed(|_| {}).unwrap();
        parameters.store(0, TEMPLATE_BASE + 3, 1, style).unwrap();
        let mut text = vec![0x41u16; 44];
        text.extend([0x20, 0x42, 0x42, 0x42, 0x42, 0]);
        let mut service = Glyphs::default();
        startup_text_layout::draw(
            &text,
            &parameters,
            Input {
                x: 470,
                y: 0,
                rgb: [1, 2, 3],
                skip_tag: 1,
            },
            &mut service,
        )
        .unwrap();
        let main = service
            .calls
            .iter()
            .filter(|call| call.3 == 0x030201)
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(
            main[43],
            (0x41, 454, 0, 0x030201),
            "style {style}: last letter must precede the space wrap"
        );
        assert_eq!(
            main[44],
            (0x20, 24, 17, 0x030201),
            "style {style}: wrap occurs while drawing SPACE"
        );
        assert_eq!(main[45], (0x42, 34, 17, 0x030201));
    }
}
