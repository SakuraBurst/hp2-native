#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_plain_text::{Report, draw_centered, draw_plain};
use hp2_potter_actors::startup_text_layout::Service;

const A: u16 = 0x41;
const B: u16 = 0x42;
const SPACE: u16 = 0x20;
const NUMBER: u16 = 0x23;
const LINE: u16 = 0x5C;
const PLAIN_COLOR: u32 = 0x0080_8080;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Width(u16),
    Number(Vec<u16>),
    Char(u16, i32, i32, u32),
    Box,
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

    fn default_width(mut self, width: u32) -> Self {
        self.default_width = width;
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
        if self
            .fail_at
            .is_some_and(|fail_at| fail_at + 1 == self.calls.len())
        {
            Err(ActorError::Range(format!(
                "injected service failure at call {}",
                self.calls.len() - 1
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
        _x: i32,
        _y: i32,
        _color: u32,
        _width: u32,
        _height: u32,
        _semi_transparent: bool,
    ) -> Result<(), ActorError> {
        self.calls.push(Call::Box);
        self.check()
    }
}

fn source_word(pc: u32) -> u32 {
    let bytes = hp2_test_data::us_gam().unwrap();
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn threshold_service() -> SyntheticService {
    SyntheticService::default()
        .width(A, 450)
        .width(SPACE, 0)
        .width(B, 1)
        .advances(&[2, 3, 4])
}

#[test]
fn raw_source_anchors_cover_both_functions_and_required_callers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (pc, expected) in [
        (0x19BF4, 0x2403_005C),
        (0x19C00, 0x1443_0003),
        (0x19C04, 0x2631_0002),
        (0x19C3C, 0x9624_0000),
        (0x19C40, 0x0C00_65C3),
        (0x19C54, 0x0262_9821),
        (0x19C5C, 0x2A62_01C3),
        (0x19C6C, 0x0000_9821),
        (0x19C70, 0x2417_0001),
        (0x19C74, 0x0280_B021),
        (0x19C8C, 0x32E2_FFFF),
        (0x19C9C, 0x32C2_FFFF),
        (0x19CB8, 0x0C00_65C3),
        (0x19CD4, 0x0012_1842),
        (0x19CDC, 0x0008_1042),
        (0x19CE0, 0x0043_9023),
        (0x19D24, 0x0C00_65EF),
        (0x19D40, 0x27DE_0010),
        (0x19D48, 0x0002_1040),
        (0x19D50, 0x02A2_8821),
        (0x19D94, 0x0012_1042),
        (0x19DA8, 0x0082_9023),
        (0x19DDC, 0x0C00_65EF),
        (0x19E74, 0x0C00_65EF),
        (0x1A3A8, 0x1492_0009),
        (0x1A3AC, 0x2610_0002),
        (0x1A3B0, 0x2604_0002),
        (0x1A3B4, 0x0C01_611E),
        (0x1A3BC, 0x8FA2_0010),
        (0x1A3C4, 0x0002_1040),
        (0x1A3CC, 0x0202_8021),
        (0x1A3D4, 0x3C07_0080),
        (0x1A3D8, 0x34E7_8080),
        (0x1A3DC, 0x0C00_65EF),
        (0x1A3E4, 0x0222_8821),
        (0x5A550, 0x2405_00C8),
        (0x5A554, 0x2406_0080),
        (0x5A564, 0xAFA6_0010),
        (0x5A568, 0x2402_0200),
        (0x5A56C, 0xAFA2_0014),
        (0x5A574, 0x0C00_66E5),
        (0x5A578, 0x00C0_3821),
        (0x5A57C, 0x2405_00C9),
        (0x5A580, 0x0000_3021),
        (0x5A58C, 0x2402_0202),
        (0x5A590, 0xAFA0_0010),
        (0x5A594, 0xAFA2_0014),
        (0x5A59C, 0x0C00_66E5),
        (0x5A5A0, 0x00C0_3821),
        (0x2C954, 0x0200_2021),
        (0x2C958, 0x0220_2821),
        (0x2C95C, 0x0C00_68DB),
        (0x2C960, 0x0240_3021),
    ] {
        assert_eq!(source_word(pc), expected, "source word at {pc:#010x}");
    }
}

#[test]
fn centered_empty_has_no_service_effects_and_scan_exhaustion_precedes_measurement() {
    let mut empty = SyntheticService::default();
    assert_eq!(
        draw_centered(&[0], 7, [1, 2, 3], 512, &mut empty),
        Ok(Report {
            x: 256,
            y: 7,
            drawn: 0,
        })
    );
    assert!(empty.calls.is_empty());

    for text in [&[][..], &[A][..], &[LINE][..]] {
        let mut service = SyntheticService::default();
        assert!(draw_centered(text, 0, [0, 0, 0], 512, &mut service).is_err());
        assert!(service.calls.is_empty());
    }
}

#[test]
fn centered_number_is_an_ordinary_glyph_not_a_parser_tag() {
    let text = [NUMBER, 0x31, A, 0];
    let mut service = SyntheticService::default()
        .width(NUMBER, 3)
        .width(0x31, 5)
        .width(A, 7)
        .advances(&[2, 3, 4]);
    assert_eq!(
        draw_centered(&text, 20, [1, 2, 3], 512, &mut service),
        Ok(Report {
            x: 258,
            y: 20,
            drawn: 3,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(NUMBER),
            Call::Width(0x31),
            Call::Width(A),
            Call::Width(NUMBER),
            Call::Width(0x31),
            Call::Width(A),
            Call::Char(NUMBER, 249, 20, 0x0003_0201),
            Call::Char(0x31, 251, 20, 0x0003_0201),
            Call::Char(A, 254, 20, 0x0003_0201),
        ]
    );
}

#[test]
fn centered_threshold_451_selects_the_space_but_450_stays_one_line() {
    let text = [A, SPACE, B, 0];
    let mut at_threshold = threshold_service();
    assert_eq!(
        draw_centered(&text, 20, [0, 0, 0], 512, &mut at_threshold),
        Ok(Report {
            x: 259,
            y: 36,
            drawn: 2,
        })
    );
    assert_eq!(
        at_threshold.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Width(A),
            Call::Char(A, 31, 20, 0),
            Call::Width(B),
            Call::Char(B, 256, 36, 0),
        ]
    );

    let mut below_threshold = threshold_service().width(B, 0);
    assert_eq!(
        draw_centered(&text, 20, [0, 0, 0], 512, &mut below_threshold),
        Ok(Report {
            x: 40,
            y: 20,
            drawn: 3,
        })
    );
    assert_eq!(
        below_threshold.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 31, 20, 0),
            Call::Char(SPACE, 33, 20, 0),
            Call::Char(B, 36, 20, 0),
        ]
    );
}

#[test]
fn centered_threshold_delay_slot_resets_width_without_a_previous_space() {
    let mut service = SyntheticService::default()
        .width(A, 500)
        .width(SPACE, 1)
        .width(B, 1)
        .advances(&[500, 1, 1]);
    assert_eq!(
        draw_centered(&[A, SPACE, B, 0], 200, [128; 3], 512, &mut service),
        Ok(Report {
            x: 507,
            y: 200,
            drawn: 3,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 5, 200, 0x0080_8080),
            Call::Char(SPACE, 505, 200, 0x0080_8080),
            Call::Char(B, 506, 200, 0x0080_8080),
        ]
    );
}

#[test]
fn centered_repeated_thresholds_set_the_second_line_flag_without_wrapping_it() {
    let mut text = vec![SPACE; 65_536];
    text.push(0);
    let mut service = SyntheticService::default().width(SPACE, 451);
    assert_eq!(
        draw_centered(&text, 200, [128; 3], 512, &mut service),
        Ok(Report {
            x: 256,
            y: 216,
            drawn: 65_535,
        })
    );
}

#[test]
fn centered_repeated_backslashes_choose_the_last_and_draw_the_earlier_one() {
    let text = [A, LINE, B, LINE, 0x43, 0];
    let mut service = SyntheticService::default()
        .width(A, 2)
        .width(LINE, 4)
        .width(B, 6)
        .width(0x43, 8);
    assert_eq!(
        draw_centered(&text, 10, [4, 5, 6], 100, &mut service),
        Ok(Report {
            x: 47,
            y: 26,
            drawn: 4,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(LINE),
            Call::Width(B),
            Call::Width(LINE),
            Call::Width(0x43),
            Call::Width(A),
            Call::Width(LINE),
            Call::Width(B),
            Call::Char(A, 44, 10, 0x0006_0504),
            Call::Char(LINE, 45, 10, 0x0006_0504),
            Call::Char(B, 46, 10, 0x0006_0504),
            Call::Width(0x43),
            Call::Char(0x43, 46, 26, 0x0006_0504),
        ]
    );
}

#[test]
fn centered_trailing_backslash_produces_an_empty_centered_second_line() {
    let mut service = SyntheticService::default().width(A, 10).width(LINE, 20);
    assert_eq!(
        draw_centered(&[A, LINE, 0], 5, [0, 0, 0], 100, &mut service),
        Ok(Report {
            x: 50,
            y: 21,
            drawn: 1,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(LINE),
            Call::Width(A),
            Call::Char(A, 45, 5, 0),
        ]
    );
}

#[test]
fn centered_width_wraps_before_the_signed_threshold_decision() {
    let text = [A, SPACE, B, 0];
    let mut service = SyntheticService::default()
        .width(A, u32::MAX)
        .width(SPACE, 2)
        .width(B, 0)
        .advances(&[0, 0, 0]);
    assert_eq!(
        draw_centered(&text, 0, [0, 0, 0], 512, &mut service),
        Ok(Report {
            x: 256,
            y: 0,
            drawn: 3,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Width(A),
            Call::Width(SPACE),
            Call::Width(B),
            Call::Char(A, 256, 0, 0),
            Call::Char(SPACE, 256, 0, 0),
            Call::Char(B, 256, 0, 0),
        ]
    );
}

#[test]
fn centered_halves_are_unsigned_and_primitive_advance_wraps() {
    let mut service = SyntheticService::default()
        .width(A, u32::MAX)
        .advances(&[1]);
    assert_eq!(
        draw_centered(&[A, 0], 0, [0, 0, 0], 512, &mut service),
        Ok(Report {
            x: -2_147_483_390,
            y: 0,
            drawn: 1,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Width(A),
            Call::Width(A),
            Call::Char(A, -2_147_483_391, 0, 0),
        ]
    );
}

#[test]
fn centered_failures_preserve_every_exact_service_prefix() {
    let text = [A, SPACE, B, 0];
    let mut successful = threshold_service();
    draw_centered(&text, 20, [0, 0, 0], 512, &mut successful).unwrap();
    for fail_at in 0..successful.calls.len() {
        let mut service = threshold_service().fails_at(fail_at);
        assert!(draw_centered(&text, 20, [0, 0, 0], 512, &mut service).is_err());
        assert_eq!(service.calls, successful.calls[..=fail_at]);
    }
}

#[test]
fn plain_empty_and_missing_terminator_have_their_distinct_prefixes() {
    let mut empty = SyntheticService::default();
    assert_eq!(
        draw_plain(&[0], 10, 20, &mut empty),
        Ok(Report {
            x: 10,
            y: 20,
            drawn: 0,
        })
    );
    assert!(empty.calls.is_empty());

    let mut missing = SyntheticService::default();
    assert!(draw_plain(&[A], 10, 20, &mut missing).is_err());
    assert_eq!(missing.calls, [Call::Char(A, 10, 20, PLAIN_COLOR)]);
}

#[test]
fn plain_parser_receives_tag_plus_two_and_uses_actual_counter() {
    let text = [NUMBER, 0x31, 0x32, A, 0];
    let mut service = SyntheticService {
        parse_count: 2,
        ..SyntheticService::default()
    }
    .advances(&[7]);
    assert_eq!(
        draw_plain(&text, 10, -38, &mut service),
        Ok(Report {
            x: 17,
            y: -38,
            drawn: 1,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Number(vec![0x32, A, 0]),
            Call::Char(A, 10, -38, PLAIN_COLOR),
        ]
    );
}

#[test]
fn plain_zero_counter_leaves_the_preincremented_cursor_on_the_first_digit() {
    let mut service = SyntheticService::default().advances(&[4]);
    assert_eq!(
        draw_plain(&[NUMBER, 0x31, 0], 10, 20, &mut service),
        Ok(Report {
            x: 14,
            y: 20,
            drawn: 1,
        })
    );
    assert_eq!(
        service.calls,
        [Call::Number(vec![0]), Call::Char(0x31, 10, 20, PLAIN_COLOR),]
    );
}

#[test]
fn plain_color_is_fixed_and_horizontal_addition_wraps() {
    let mut service = SyntheticService::default().advances(&[1, 1]);
    assert_eq!(
        draw_plain(&[A, B, 0], i32::MAX, 20, &mut service),
        Ok(Report {
            x: i32::MIN + 1,
            y: 20,
            drawn: 2,
        })
    );
    assert_eq!(
        service.calls,
        [
            Call::Char(A, i32::MAX, 20, PLAIN_COLOR),
            Call::Char(B, i32::MIN, 20, PLAIN_COLOR),
        ]
    );
}

#[test]
fn plain_oversized_parser_counter_stops_after_the_parser_effect() {
    let mut service = SyntheticService {
        parse_count: u32::MAX,
        ..SyntheticService::default()
    };
    assert!(draw_plain(&[NUMBER, 0x31, A, 0], 0, 0, &mut service).is_err());
    assert_eq!(service.calls, [Call::Number(vec![A, 0])]);
}

#[test]
fn plain_failures_preserve_parser_and_draw_attempt_prefixes() {
    let text = [NUMBER, 0x31, 0x32, A, B, 0];
    let mut successful = SyntheticService {
        parse_count: 2,
        ..SyntheticService::default()
    };
    draw_plain(&text, 0, 0, &mut successful).unwrap();
    for fail_at in 0..successful.calls.len() {
        let mut service = SyntheticService {
            parse_count: 2,
            ..SyntheticService::default()
        }
        .fails_at(fail_at);
        assert!(draw_plain(&text, 0, 0, &mut service).is_err());
        assert_eq!(service.calls, successful.calls[..=fail_at]);
    }
}

#[test]
fn loading_source_calls_draw_the_ten_resource_units_twice() {
    let text = [51, 65, 76, 80, 89, 51, 75, 65, 46, 46, 0];
    for (y, rgb, screen_width, expected_x) in [
        (200, [0x80, 0x80, 0x80], 512, 281),
        (201, [0, 0, 0], 514, 282),
    ] {
        let mut service = SyntheticService::default()
            .default_width(3)
            .advances(&[4; 10]);
        assert_eq!(
            draw_centered(&text, y, rgb, screen_width, &mut service),
            Ok(Report {
                x: expected_x,
                y,
                drawn: 10,
            })
        );
        let color = u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16);
        let expected_start = expected_x - 40;
        let chars: Vec<_> = service
            .calls
            .iter()
            .filter_map(|call| match call {
                Call::Char(code, x, y, actual_color) => {
                    assert_eq!(*actual_color, color);
                    Some((*code, *x, *y))
                }
                _ => None,
            })
            .collect();
        assert_eq!(chars.len(), 10);
        for (index, (code, x, actual_y)) in chars.into_iter().enumerate() {
            assert_eq!(code, text[index]);
            assert_eq!(x, expected_start + index as i32 * 4);
            assert_eq!(actual_y, y);
        }
        assert!(!service.calls.contains(&Call::Box));
    }
}

#[test]
fn hud_wrapper_can_emit_its_two_zero_glyphs_with_fixed_color() {
    for x in [96, 228] {
        let mut service = SyntheticService::default().advances(&[8]);
        assert_eq!(
            draw_plain(&[0x30, 0], x, -38, &mut service),
            Ok(Report {
                x: x + 8,
                y: -38,
                drawn: 1,
            })
        );
        assert_eq!(service.calls, [Call::Char(0x30, x, -38, PLAIN_COLOR)]);
    }
}
