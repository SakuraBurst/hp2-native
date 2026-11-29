#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_text::{TEMPLATE_BASE, TextParameters};
use hp2_potter_actors::startup_text_layout::{Input, Report, Service, draw, measure};

const A: u16 = 0x41;
const B: u16 = 0x42;
const SPACE: u16 = 0x20;
const NUMBER: u16 = 0x23;
const DOLLAR: u16 = 0x24;
const ORIGINAL: u32 = 0x0003_0201;
const SHADOW: u32 = 0x0033_2211;
const TAG_COLOR: u32 = 0x0080_8000;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Width(u16),
    Number(Vec<u16>),
    Char(u16, i32, i32, u32),
    Box(i32, i32, u32, u32, u32, bool),
}

struct SyntheticService {
    widths: BTreeMap<u16, u32>,
    default_width: u32,
    parse_count: u32,
    advances: Vec<u32>,
    char_calls: usize,
    calls: Vec<Call>,
    fail_at: Option<usize>,
}

impl Default for SyntheticService {
    fn default() -> Self {
        Self {
            widths: BTreeMap::new(),
            default_width: 1,
            parse_count: 0,
            advances: Vec::new(),
            char_calls: 0,
            calls: Vec::new(),
            fail_at: None,
        }
    }
}

impl SyntheticService {
    fn width(mut self, code: u16, width: u32) -> Self {
        self.widths.insert(code, width);
        self
    }

    fn advances(mut self, advances: &[u32]) -> Self {
        self.advances = advances.to_vec();
        self
    }

    fn fails_at(mut self, call: usize) -> Self {
        self.fail_at = Some(call);
        self
    }

    fn check(&self) -> Result<(), ActorError> {
        if self.fail_at == Some(self.calls.len()) {
            Err(ActorError::Range(format!(
                "injected service failure at call {}",
                self.calls.len()
            )))
        } else {
            Ok(())
        }
    }
}

impl Service for SyntheticService {
    fn glyph_width(&mut self, code: u16) -> Result<u32, ActorError> {
        self.calls.push(Call::Width(code));
        self.check()?;
        Ok(self
            .widths
            .get(&code)
            .copied()
            .unwrap_or(self.default_width))
    }

    fn parse_number(&mut self, units: &[u16]) -> Result<u32, ActorError> {
        self.calls.push(Call::Number(units.to_vec()));
        self.check()?;
        Ok(self.parse_count)
    }

    fn draw_char(&mut self, code: u16, x: i32, y: i32, color: u32) -> Result<u32, ActorError> {
        self.calls.push(Call::Char(code, x, y, color));
        self.check()?;
        let result = self.advances.get(self.char_calls).copied().unwrap_or(1);
        self.char_calls += 1;
        Ok(result)
    }

    fn draw_box(
        &mut self,
        x: i32,
        y: i32,
        color: u32,
        width: u32,
        height: u32,
        semi_transparent: bool,
    ) -> Result<(), ActorError> {
        self.calls
            .push(Call::Box(x, y, color, width, height, semi_transparent));
        self.check()
    }
}

fn parameters(style: u8) -> TextParameters {
    let mut parameters = TextParameters::unknown();
    for (offset, value) in [(0, 0x11), (1, 0x22), (2, 0x33), (3, u32::from(style))] {
        parameters
            .store(0x1000 + offset, TEMPLATE_BASE + offset, 1, value)
            .unwrap();
    }
    parameters
}

fn input(x: i32, y: i32) -> Input {
    Input {
        x,
        y,
        rgb: [1, 2, 3],
        skip_tag: 1,
    }
}

fn source_word(pc: u32) -> u32 {
    let bytes = hp2_test_data::us_gam().unwrap();
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_source_anchors_cover_delay_slots_counter_and_signed_thresholds() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (pc, expected) in [
        (0x19760, 0x0C01_611E),
        (0x19770, 0x0002_1040),
        (0x19774, 0x0800_65E3),
        (0x19778, 0x0202_8021),
        (0x1978C, 0x2610_0002),
        (0x1A530, 0x0C00_65C3),
        (0x1A538, 0x0222_8821),
        (0x1A53C, 0x2A22_01E9),
        (0x1A5D0, 0x9203_0001),
        (0x1A5D4, 0x9204_0000),
        (0x1A5D8, 0x9202_0002),
        (0x1A614, 0x0242_1021),
        (0x1A618, 0x2842_01E9),
        (0x1A624, 0x2415_0018),
        (0x1A62C, 0x9203_0003),
        (0x1A680, 0x1602_0002),
        (0x1A684, 0x2631_0002),
        (0x1A698, 0x3C13_0080),
        (0x1A6A0, 0x3673_8000),
        (0x1A6AC, 0x2624_0002),
        (0x1A6C8, 0x0222_8821),
        (0x1A6E0, 0x2694_0011),
        (0x1A700, 0x2645_0001),
        (0x1A710, 0x0242_9021),
        (0x1A7C0, 0x0255_3823),
        (0x1A7C4, 0x24E7_0009),
        (0x1A898, 0x9630_0000),
        (0x1A8A4, 0x2631_0002),
        (0x1A918, 0x9622_0000),
    ] {
        assert_eq!(source_word(pc), expected, "source word at {pc:#010x}");
    }
}

#[test]
fn empty_measure_and_default_draw_have_no_service_effects() {
    let mut service = SyntheticService::default();
    assert_eq!(measure(&[0], &mut service), Ok(0));
    assert_eq!(
        draw(&[0], &parameters(0), input(10, 20), &mut service),
        Ok(Report { x: 10, y: 20 })
    );
    assert!(service.calls.is_empty());
}

#[test]
fn missing_terminator_is_found_only_after_the_actual_width_prefix() {
    let mut service = SyntheticService::default();
    assert!(measure(&[A], &mut service).is_err());
    assert_eq!(service.calls, [Call::Width(A)]);

    let mut service = SyntheticService::default();
    assert!(draw(&[A], &parameters(0), input(0, 0), &mut service).is_err());
    assert_eq!(service.calls, [Call::Width(A)]);
}

#[test]
fn measure_number_uses_actual_counter_then_one_unconditional_unit() {
    let text = [NUMBER, 0x31, 0x32, A, 0];
    let mut service = SyntheticService {
        parse_count: 2,
        ..SyntheticService::default()
    }
    .width(A, 5);
    assert_eq!(measure(&text, &mut service), Ok(5));
    assert_eq!(
        service.calls,
        [Call::Number(vec![0x31, 0x32, A, 0]), Call::Width(A),]
    );
}

#[test]
fn draw_number_reparses_after_preincrement_without_common_increment() {
    let text = [NUMBER, 0x31, 0x32, A, 0];
    let mut service = SyntheticService {
        parse_count: 2,
        ..SyntheticService::default()
    }
    .width(A, 5)
    .advances(&[7]);
    assert_eq!(
        draw(&text, &parameters(0), input(10, 20), &mut service),
        Ok(Report { x: 17, y: 20 })
    );
    assert_eq!(
        service.calls,
        [
            Call::Number(vec![0x31, 0x32, A, 0]),
            Call::Width(A),
            Call::Number(vec![0x32, A, 0]),
            Call::Char(A, 10, 20, ORIGINAL),
        ]
    );
}

#[test]
fn dollar_changes_color_and_space_restores_it_before_drawing() {
    let text = [DOLLAR, B, SPACE, A, 0];
    let mut service = SyntheticService::default();
    assert_eq!(
        draw(&text, &parameters(0), input(10, 20), &mut service),
        Ok(Report { x: 13, y: 20 })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(DOLLAR),
            Call::Width(B),
            Call::Width(SPACE),
            Call::Width(A),
            Call::Char(B, 10, 20, TAG_COLOR),
            Call::Width(A),
            Call::Char(SPACE, 11, 20, ORIGINAL),
            Call::Char(A, 12, 20, ORIGINAL),
        ]
    );
}

#[test]
fn initial_dollar_skip_is_exactly_four_units_and_only_for_gate_zero() {
    let text = [DOLLAR, 11, 12, 13, A, 0];
    let mut skipped = SyntheticService::default();
    let mut gated_input = input(0, 0);
    gated_input.skip_tag = 0;
    assert_eq!(
        draw(&text, &parameters(0), gated_input, &mut skipped),
        Ok(Report { x: 1, y: 0 })
    );
    assert_eq!(
        skipped.calls,
        [Call::Width(A), Call::Char(A, 0, 0, ORIGINAL)]
    );

    let mut not_skipped = SyntheticService::default();
    assert_eq!(
        draw(&text, &parameters(0), input(0, 0), &mut not_skipped),
        Ok(Report { x: 4, y: 0 })
    );
    assert_eq!(
        not_skipped.calls,
        [
            Call::Width(DOLLAR),
            Call::Width(11),
            Call::Width(12),
            Call::Width(13),
            Call::Width(A),
            Call::Char(11, 0, 0, TAG_COLOR),
            Call::Char(12, 1, 0, TAG_COLOR),
            Call::Char(13, 2, 0, TAG_COLOR),
            Call::Char(A, 3, 0, TAG_COLOR),
        ]
    );
}

#[test]
fn style_one_draws_base_then_shadow_and_advances_by_second_return() {
    let mut service = SyntheticService::default().advances(&[100, 7]);
    assert_eq!(
        draw(&[A, 0], &parameters(1), input(5, 6), &mut service),
        Ok(Report { x: 12, y: 6 })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Char(A, 5, 6, ORIGINAL),
            Call::Char(A, 6, 7, SHADOW),
        ]
    );
}

#[test]
fn styles_two_and_three_emit_one_char_per_unit_then_the_source_box() {
    for (style, semi_transparent) in [(2, false), (3, true)] {
        let mut service = SyntheticService::default().advances(&[4, 5]);
        assert_eq!(
            draw(&[A, B, 0], &parameters(style), input(10, 7), &mut service),
            Ok(Report { x: 19, y: 7 })
        );
        assert_eq!(
            service.calls,
            [
                Call::Width(A),
                Call::Width(B),
                Call::Char(A, 10, 7, ORIGINAL),
                Call::Char(B, 14, 7, ORIGINAL),
                Call::Box(6, 8, SHADOW, 18, 15, semi_transparent),
            ]
        );
    }

    let mut empty = SyntheticService::default();
    assert_eq!(
        draw(&[0], &parameters(2), input(10, 7), &mut empty),
        Ok(Report { x: 10, y: 7 })
    );
    assert_eq!(empty.calls, [Call::Box(6, 8, SHADOW, 9, 15, false)]);
}

#[test]
fn unknown_style_uses_default_single_character_loop_not_a_noop() {
    let mut service = SyntheticService::default().advances(&[6]);
    assert_eq!(
        draw(&[A, 0], &parameters(9), input(5, 6), &mut service),
        Ok(Report { x: 11, y: 6 })
    );
    assert_eq!(
        service.calls,
        [Call::Width(A), Call::Char(A, 5, 6, ORIGINAL)]
    );
}

#[test]
fn measure_accumulator_uses_low32_guest_addition() {
    let mut service = SyntheticService::default().width(A, u32::MAX).width(B, 2);
    assert_eq!(measure(&[A, B, 0], &mut service), Ok(1));
    assert_eq!(service.calls, [Call::Width(A), Call::Width(B)]);
}

#[test]
fn lookahead_returns_without_widths_for_another_space_or_terminator() {
    for text in [vec![A, SPACE, 0], vec![A, SPACE, SPACE, 0]] {
        let mut service = SyntheticService::default().width(SPACE, 0);
        let report = draw(&text, &parameters(0), input(0, 0), &mut service).unwrap();
        assert_eq!(report.y, 0);
        let mut expected = vec![Call::Width(A), Call::Width(SPACE)];
        if text.len() == 4 {
            expected.push(Call::Width(SPACE));
        }
        expected.push(Call::Char(A, 0, 0, ORIGINAL));
        expected.push(Call::Char(SPACE, 1, 0, ORIGINAL));
        if text.len() == 4 {
            expected.push(Call::Char(SPACE, 2, 0, ORIGINAL));
        }
        assert_eq!(service.calls, expected);
    }
}

#[test]
fn initial_right_edge_is_signed_inclusive_and_resets_only_x() {
    let mut at_edge = SyntheticService::default();
    assert_eq!(
        draw(&[A, 0], &parameters(0), input(488, 20), &mut at_edge),
        Ok(Report { x: 25, y: 20 })
    );
    assert_eq!(
        at_edge.calls,
        [Call::Width(A), Call::Char(A, 24, 20, ORIGINAL)]
    );

    let mut below_edge = SyntheticService::default();
    assert_eq!(
        draw(&[A, 0], &parameters(0), input(487, 20), &mut below_edge),
        Ok(Report { x: 488, y: 20 })
    );
    assert_eq!(
        below_edge.calls,
        [Call::Width(A), Call::Char(A, 487, 20, ORIGINAL)]
    );
}

#[test]
fn next_word_wrap_is_signed_inclusive_and_uses_current_space_only() {
    let text = [A, SPACE, SPACE, B, 0];
    let mut at_edge = SyntheticService::default()
        .width(SPACE, 0)
        .width(B, 8)
        .advances(&[480, 1, 1, 1]);
    assert_eq!(
        draw(&text, &parameters(0), input(0, 0), &mut at_edge),
        Ok(Report { x: 2, y: 17 })
    );
    assert_eq!(
        at_edge.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 0, 0, ORIGINAL),
            Call::Char(SPACE, 480, 0, ORIGINAL),
            Call::Width(B),
            Call::Char(SPACE, 0, 17, ORIGINAL),
            Call::Char(B, 1, 17, ORIGINAL),
        ]
    );

    let mut below_edge = SyntheticService::default()
        .width(SPACE, 0)
        .width(B, 7)
        .advances(&[480, 1, 1, 1]);
    assert_eq!(
        draw(&text, &parameters(0), input(0, 0), &mut below_edge),
        Ok(Report { x: 483, y: 0 })
    );
    assert_eq!(
        below_edge.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 0, 0, ORIGINAL),
            Call::Char(SPACE, 480, 0, ORIGINAL),
            Call::Width(B),
            Call::Char(SPACE, 481, 0, ORIGINAL),
            Call::Char(B, 482, 0, ORIGINAL),
        ]
    );
}

#[test]
fn signed_addition_overflow_wraps_instead_of_triggering_right_edge() {
    let text = [A, SPACE, SPACE, B, 0];
    let mut service =
        SyntheticService::default()
            .width(SPACE, 0)
            .advances(&[i32::MAX as u32, 1, 1, 1]);
    assert_eq!(
        draw(&text, &parameters(0), input(0, 0), &mut service),
        Ok(Report {
            x: i32::MIN + 2,
            y: 0,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 0, 0, ORIGINAL),
            Call::Char(SPACE, i32::MAX, 0, ORIGINAL),
            Call::Width(B),
            Call::Char(SPACE, i32::MIN, 0, ORIGINAL),
            Call::Char(B, i32::MIN + 1, 0, ORIGINAL),
        ]
    );

    let mut initial = SyntheticService::default();
    assert_eq!(
        draw(&[A, 0], &parameters(0), input(i32::MAX, 0), &mut initial),
        Ok(Report { x: i32::MIN, y: 0 })
    );
    assert_eq!(
        initial.calls,
        [Call::Width(A), Call::Char(A, i32::MAX, 0, ORIGINAL),]
    );
}

#[test]
fn missing_style_byte_preserves_measure_but_missing_shadow_byte_precedes_it() {
    let mut missing_style = TextParameters::unknown();
    for (offset, value) in [(0, 0x11), (1, 0x22), (2, 0x33)] {
        missing_style
            .store(0x1000 + offset, TEMPLATE_BASE + offset, 1, value)
            .unwrap();
    }
    let mut service = SyntheticService::default();
    assert!(draw(&[A, 0], &missing_style, input(0, 0), &mut service).is_err());
    assert_eq!(service.calls, [Call::Width(A)]);

    let mut missing_shadow = TextParameters::unknown();
    for (offset, value) in [(0, 0x11), (1, 0x22), (3, 0)] {
        missing_shadow
            .store(0x1000 + offset, TEMPLATE_BASE + offset, 1, value)
            .unwrap();
    }
    let mut service = SyntheticService::default();
    assert!(draw(&[A, 0], &missing_shadow, input(0, 0), &mut service).is_err());
    assert!(service.calls.is_empty());
}

#[test]
fn style_one_failure_at_call_n_preserves_exact_attempt_prefix() {
    for fail_at in [2, 3] {
        let mut service = SyntheticService::default().fails_at(fail_at);
        assert!(draw(&[A, 0], &parameters(1), input(5, 6), &mut service).is_err());
        let expected = [
            Call::Width(A),
            Call::Char(A, 5, 6, ORIGINAL),
            Call::Char(A, 6, 7, SHADOW),
        ];
        assert_eq!(service.calls, expected[..fail_at]);
    }
}

#[test]
fn width_and_box_failures_do_not_continue_into_later_primitives() {
    let mut width = SyntheticService::default().fails_at(2);
    assert!(draw(&[A, B, 0], &parameters(0), input(0, 0), &mut width).is_err());
    assert_eq!(width.calls, [Call::Width(A), Call::Width(B)]);

    let mut background = SyntheticService::default().fails_at(3);
    assert!(draw(&[A, 0], &parameters(3), input(0, 0), &mut background).is_err());
    assert_eq!(
        background.calls,
        [
            Call::Width(A),
            Call::Char(A, 0, 0, ORIGINAL),
            Call::Box(-4, 1, SHADOW, 10, 15, true),
        ]
    );
}
