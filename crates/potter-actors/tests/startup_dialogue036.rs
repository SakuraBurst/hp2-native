#![allow(clippy::indexing_slicing, clippy::unwrap_used)]
use hp2_potter_actors::{
    ActorError,
    startup_dialogue::{self as source, Call, Owner},
    ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT, UiContexts},
};
use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
struct Memory {
    bytes: BTreeMap<u32, u8>,
    stores: Vec<(u32, u32, u8, u32)>,
    reads: Vec<(u32, u32, u8)>,
    calls: Vec<(u32, Call)>,
    returns: VecDeque<Result<u32, ActorError>>,
    counts: Vec<(u32, u32)>,
    glyphs: Vec<[u32; 4]>,
    prompts: Vec<u32>,
    choices: Vec<[u32; 6]>,
}
impl Memory {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for i in 0..width {
            self.bytes
                .insert(address + u32::from(i), (value >> (8 * i)) as u8);
        }
    }
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.reads.push((pc, address, width));
        let mut value = 0;
        for i in 0..width {
            value |= u32::from(
                *self
                    .bytes
                    .get(&address.wrapping_add(u32::from(i)))
                    .ok_or_else(|| {
                        ActorError::Range(format!("missing {pc:x}/{address:x}/{width}"))
                    })?,
            ) << (8 * i);
        }
        Ok(value)
    }
    fn value(&mut self, offset: u32, width: u8) -> u32 {
        self.read(0, SECOND_CONTEXT + offset, width).unwrap()
    }
    fn text(&mut self, row: u32) -> Vec<u16> {
        let mut out = Vec::new();
        loop {
            let value = self
                .read(0, SECOND_CONTEXT + 4 + row * 0xA0 + out.len() as u32 * 2, 2)
                .unwrap() as u16;
            if value == 0 {
                return out;
            }
            out.push(value);
        }
    }
}
impl Owner for Memory {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.read(pc, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, a: u32) -> Result<u16, ActorError> {
        self.read(pc, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if ![FIRST_CONTEXT, SECOND_CONTEXT]
            .into_iter()
            .any(|base| a.wrapping_sub(base) + u32::from(width) <= 0x5F4)
            && !(0x7F7B8..0x7F7E8).contains(&a)
            && !(0x7E484..0x7E4B4).contains(&a)
            && a != 0x7F274
        {
            return Err(ActorError::Range(format!(
                "outside context at {pc:x}/{a:x}"
            )));
        }
        self.put(a, width, value);
        self.stores.push((
            pc,
            a,
            width,
            value
                & match width {
                    1 => 255,
                    2 => 65535,
                    _ => u32::MAX,
                },
        ));
        Ok(())
    }
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError> {
        self.calls.push((pc, call));
        self.returns.pop_front().expect("unexpected sound call")
    }
    fn parser_count(&mut self, pc: u32, count: u32) {
        self.counts.push((pc, count));
    }
}
fn fixture(units: &[u16], width: u8) -> Memory {
    let mut m = Memory::default();
    UiContexts::unknown()
        .reset_observed(|s| m.put(s.address, s.width, s.value))
        .unwrap();
    m.put(0x7DFEC, 4, 0x500000);
    m.put(0x500000, 4, 0x500100);
    for (i, v) in units.iter().enumerate() {
        m.put(0x500100 + i as u32 * 2, 2, u32::from(*v));
    }
    m.put(0x7DB70, 4, 0x510000);
    for code in 0x20..128 {
        m.put(0x510000 + code * 8, 1, u32::from(width));
    }
    for code in 0..256 {
        m.put(
            0x75525 + code,
            1,
            if (0x30..=0x39).contains(&code) || (0x41..=0x46).contains(&code) {
                0x44
            } else {
                0
            },
        );
    }
    m.put(0x802D0, 4, 0);
    m.put(SECOND_CONTEXT + 0x5C8, 2, 0);
    m.put(FIRST_CONTEXT + 0x5C8, 2, 0);
    m.put(0x7DF94, 2, 0xD123);
    m.put(0x7DC64, 4, 0);
    m
}
fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}
fn begin(m: &mut Memory) -> Result<(), ActorError> {
    source::begin_587e4(m, SECOND_CONTEXT, 0x19ABCD, 0)
}

#[test]
fn short_line_uses_actual_context_fields_and_delay_slot_duration() {
    let mut m = fixture(&units("AB"), 10);
    begin(&mut m).unwrap();
    assert_eq!(m.text(0), [65, 66]);
    assert_eq!(
        (m.value(0, 1), m.value(1, 1), m.value(2, 1), m.value(3, 1)),
        (1, 1, 0, 1)
    );
    assert_eq!(
        (m.value(0x5A4, 2), m.value(0x5A6, 2), m.value(0x5CA, 2)),
        (246, 190, 36)
    );
    assert_eq!(
        (m.value(0x5AC, 2), m.value(0x5D0, 4), m.value(0x5CD, 1)),
        (0xD000, 0x19ABCD, 20)
    );
    assert_eq!(
        m.stores[..9],
        (0..9u32)
            .rev()
            .map(|r| (0x58834, SECOND_CONTEXT + 4 + r * 0xA0, 2, 0))
            .collect::<Vec<_>>()
    );
    assert!(
        !m.bytes.contains_key(&(SECOND_CONTEXT + 0x5CE)),
        "unwritten neighboring bytes stay unknown"
    );
    assert!(m.calls.is_empty());
    assert!(
        !m.reads.iter().any(|r| r.1 == 0x7DC64),
        "second context short-circuits global read"
    );
    assert_eq!(
        m.stores
            .iter()
            .filter(|s| s.0 == 0x58BF0)
            .map(|s| s.3)
            .collect::<Vec<_>>(),
        [36]
    );
}

#[test]
fn space_wrap_and_hard_wrap_preserve_every_nonseparator_unit() {
    let mut m = fixture(&units(&format!("{} {}", "A".repeat(40), "B".repeat(8))), 10);
    begin(&mut m).unwrap();
    assert_eq!(m.text(0), vec![65; 40]);
    assert_eq!(m.text(1), vec![66; 8]);
    assert_eq!(
        (m.value(1, 1), m.value(3, 1), m.value(0x5CA, 2)),
        (2, 2, 174)
    );
    for (count, width, first) in [(82, 1, 79), (46, 10, 45)] {
        let mut m = fixture(&units(&"A".repeat(count)), width);
        begin(&mut m).unwrap();
        assert_eq!(m.text(0), vec![65; first]);
        assert_eq!(m.text(1), vec![65; count - first]);
    }
}

#[test]
fn third_row_has_narrower_threshold_and_visible_duration_is_limited() {
    let mut m = fixture(&units(&format!("A\nB\n{}\nD", "C".repeat(44))), 10);
    begin(&mut m).unwrap();
    assert_eq!(m.text(0), [65]);
    assert_eq!(m.text(1), [66]);
    assert_eq!(m.text(2), vec![67; 43]);
    assert_eq!(m.text(3), [67]);
    assert_eq!(m.text(4), [68]);
    assert_eq!(
        (m.value(1, 1), m.value(3, 1), m.value(0x5CA, 2)),
        (5, 3, 165)
    );
}

#[test]
fn numeric_tags_use_signed_halfwords_and_null_voice_keeps_pending_retry() {
    let mut text = units("#1A#$123AB");
    let mut m = fixture(&text, 10);
    m.returns.extend([Ok(0x720000), Ok(0)]);
    begin(&mut m).unwrap();
    assert_eq!(
        m.calls,
        [
            (0x58688, Call::Group),
            (
                0x586B4,
                Call::Prepare {
                    selector: 4,
                    number: 26
                }
            )
        ]
    );
    assert_eq!(
        m.counts,
        [(0x58480, 1), (0x58498, 2), (0x58498, 3), (0x58498, 4)]
    );
    assert_eq!(m.value(0x5BC, 4), 26);
    assert_eq!(m.value(0x5B8, 4), 8);
    assert_eq!(m.read(0, 0x7F274, 4).unwrap(), 123 << 12);
    assert_eq!(m.text(0), [65, 66]);
    text = vec![0x24, 0xFFFF, 0x30, 0x31, 0x41, 0];
    let mut m = fixture(&text, 10);
    begin(&mut m).unwrap();
    assert_eq!(m.read(0, 0x7F274, 4).unwrap(), (-4899i32 as u32) << 12);
}

#[test]
fn start_and_stop_errors_preserve_only_completed_prefixes() {
    let error = ActorError::Range("sound failure".into());
    let mut m = fixture(&units("#2#AB"), 10);
    m.put(SECOND_CONTEXT + 0x5B4, 4, 0x1234);
    m.put(SECOND_CONTEXT + 0x5B0, 4, 0x720000);
    m.returns.push_back(Err(error.clone()));
    assert_eq!(begin(&mut m), Err(error.clone()));
    assert_eq!(m.calls, [(0x5866C, Call::Stop)]);
    assert_eq!(m.value(0x5B4, 4), 0x1234);
    assert_eq!(
        &m.stores[9..],
        &[
            (0x58654, 0x7F7C0, 4, 0x720000),
            (0x58668, 0x7F7C6, 2, 0x1234)
        ]
    );
    let mut m = fixture(&units("#2#AB"), 10);
    m.put(0x7FA60, 4, 0);
    m.returns.extend([Ok(0x720000), Ok(1), Err(error.clone())]);
    assert_eq!(begin(&mut m), Err(error));
    assert_eq!(m.read(0, 0x7F7B8, 4).unwrap(), 45);
    assert_eq!(m.value(0x5B4, 4), u32::MAX);
    assert_eq!(m.stores.last(), Some(&(0x58708, 0x7F7D4, 4, 0x1000)));
    assert!(!m.stores.iter().any(|s| s.0 == 0x588AC));
}

#[test]
fn table_read_precedes_clears_but_missing_text_and_signed_glyph_keep_the_clears() {
    let mut m = fixture(&units("AB"), 10);
    m.bytes.remove(&0x500000);
    assert!(begin(&mut m).is_err());
    assert!(m.stores.is_empty());
    let mut m = fixture(&[], 10);
    assert!(begin(&mut m).is_err());
    assert_eq!(m.stores.len(), 9);
    let mut m = fixture(&[0xFFFF, 0], 10);
    assert!(begin(&mut m).is_err());
    assert_eq!(m.reads.last(), Some(&(0x589DC, 0x50FFF8, 1)));
    assert_eq!(m.stores.len(), 9);
}

#[test]
fn star_exit_is_first_context_only_and_leaves_unknown_fields_unread() {
    let mut m = fixture(&units("*"), 10);
    source::begin_587e4(&mut m, FIRST_CONTEXT, 0x19ABCD, 0).unwrap();
    assert_eq!(m.stores.len(), 10);
    assert_eq!(m.stores.last(), Some(&(0x58944, FIRST_CONTEXT, 1, 0)));
    let mut m = fixture(&units("*"), 10);
    begin(&mut m).unwrap();
    assert_eq!(m.text(0), [42]);
}

#[test]
fn raw_source_anchors_cover_dispatch_signed_loads_and_store_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x706E8, 0x58D78),
        (0x58D90, 0xACA20004),
        (0x58D94, 0x8C66FFFC),
        (0x58DA4, 0x00063303),
        (0x58DC4, 0x24C6FFFF),
        (0x58834, 0xA4600004),
        (0x5898C, 0x84430000),
        (0x589DC, 0x90620000),
        (0x58A2C, 0x02008821),
        (0x58ADC, 0x26D60001),
        (0x58B70, 0x00021042),
        (0x58BBC, 0xA66205CA),
        (0x58BF0, 0xA66205CA),
        (0x283B8, 0x2C420001),
    ] {
        assert_eq!(
            u32::from_le_bytes(bytes[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:x}"
        );
    }
}

impl source::UpdateOwner for Memory {
    fn choice(&mut self, args: [u32; 6]) -> Result<(), ActorError> {
        self.choices.push(args);
        Ok(())
    }
    fn glyph(&mut self, args: [u32; 4]) -> Result<u32, ActorError> {
        self.glyphs.push(args);
        Ok(10)
    }
    fn prompt(&mut self, ascii: u32) -> Result<(), ActorError> {
        self.prompts.push(ascii);
        Ok(())
    }
}
fn active(text: &str) -> Memory {
    let mut m = fixture(&units(text), 10);
    begin(&mut m).unwrap();
    m.put(0x7DC68, 4, 32);
    m.put(SECOND_CONTEXT + 0x5C4, 4, 0x1000);
    m.put(0x7E534, 2, 1);
    m.stores.clear();
    m.reads.clear();
    m
}
#[test]
fn active_service_draws_centered_rows_and_decrements_actual_timer() {
    let mut m = active("AB");
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(
        m.glyphs,
        [[65, 246, 205, 0x808080], [66, 256, 205, 0x808080]]
    );
    assert_eq!(m.value(0x5CD, 1), 19);
    assert_eq!(m.value(0x5CA, 2), 35);
    assert_eq!(
        m.stores.last(),
        Some(&(0x59480, SECOND_CONTEXT + 0x5CA, 2, 35))
    );
    assert!(m.calls.is_empty());
}
#[test]
fn page_advance_uses_single_character_duration_and_exit_is_delayed_one_service() {
    let mut m = active("A\nB\nC\nD");
    m.put(SECOND_CONTEXT + 0x5CA, 2, 0);
    m.put(0x7E534, 2, 2);
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(
        (m.value(2, 1), m.value(3, 1), m.value(0x5CA, 2)),
        (3, 1, 29)
    );
    assert_eq!(m.glyphs, [[68, 30, 205, 0x808080]]);
    m.put(SECOND_CONTEXT + 0x5CA, 2, 0);
    m.glyphs.clear();
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(m.value(0x5A8, 2), 0x1000);
    assert_eq!(m.value(0, 1), 1);
    assert!(m.glyphs.is_empty());
    m.stores.clear();
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(m.stores, [(0x5909C, SECOND_CONTEXT, 1, 0)]);
}
#[test]
fn pending_voice_loads_arguments_before_decrement_and_low_gate_skips_status() {
    let mut m = active("A");
    m.put(SECOND_CONTEXT + 0x5B8, 4, 2);
    m.put(SECOND_CONTEXT + 0x5BC, 4, 17);
    assert!(source::service_59060(&mut m, SECOND_CONTEXT).is_err());
    assert!(m.stores.is_empty());
    assert_eq!(m.value(0x5B8, 4), 2);
    m.put(SECOND_CONTEXT + 0x5C0, 4, 4);
    m.put(SECOND_CONTEXT + 0x5B0, 4, 0x720000);
    m.put(0x7DC68, 4, 31);
    m.returns.push_back(Ok(0));
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(m.stores[0], (0x590C0, SECOND_CONTEXT + 0x5B8, 4, 1));
    assert_eq!(
        m.calls,
        [(
            0x586B4,
            Call::Prepare {
                selector: 4,
                number: 17
            }
        )]
    );
    assert_eq!(
        &m.stores[m.stores.len() - 2..],
        &[(0x59104, 0x7F174, 2, 0), (0x5910C, 0x7F176, 2, 0)]
    );
    assert!(m.glyphs.is_empty());
}
#[test]
fn status_clears_only_completed_handle_and_query_failure_preserves_request_prefix() {
    for result in [Ok(0), Ok(7), Err(ActorError::Range("query".into()))] {
        let mut m = active("A");
        m.put(SECOND_CONTEXT + 0x5B4, 4, 3);
        m.put(SECOND_CONTEXT + 0x5B0, 4, 0x720000);
        m.returns.push_back(result.clone());
        let actual = source::status_58734(&mut m, SECOND_CONTEXT);
        match result {
            Ok(0) => {
                assert_eq!(actual, Ok(0));
                assert_eq!(m.value(0x5B4, 4), u32::MAX);
            }
            Ok(_) => {
                assert_eq!(actual, Ok(1));
                assert_eq!(m.value(0x5B4, 4), 3);
            }
            Err(e) => {
                assert_eq!(actual, Err(e));
                assert_eq!(m.value(0x5B4, 4), 3);
            }
        }
        assert_eq!(
            m.stores[..3],
            [
                (0x58768, 0x7F7B8, 4, 0),
                (0x58774, 0x7F7C0, 4, 0x720000),
                (0x58788, 0x7F7C6, 2, 3)
            ]
        );
    }
}
#[test]
fn active_voice_zeroes_timer_but_keeps_page_until_query_reports_completion() {
    let mut m = active("A");
    m.put(SECOND_CONTEXT + 0x5B4, 4, 3);
    m.put(SECOND_CONTEXT + 0x5B0, 4, 0x720000);
    m.returns.extend([Ok(1), Ok(0)]);
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(m.calls, [(0x5878C, Call::Query), (0x59168, Call::Adjust)]);
    assert_eq!(m.value(0x5CA, 2), 0);
    assert_eq!(m.value(0x5A8, 2), 0);
    assert_eq!(m.glyphs.len(), 1);
}
#[test]
fn text_color_tag_and_number_skip_follow_preincrement_pointer() {
    let mut m = fixture(&units("A$B C#x12#D"), 10);
    source::draw_1a414(&mut m, 0x500100, 20, 30).unwrap();
    assert_eq!(
        m.glyphs,
        [
            [65, 20, 30, 0x808080],
            [66, 30, 30, 0x808000],
            [32, 40, 30, 0x808080],
            [67, 50, 30, 0x808080],
            [68, 60, 30, 0x808080]
        ]
    );
    // Parser starts at '1' after both '#' and 'x'; count4 advances from 'x' past the delimiter to D.
    assert_eq!(
        m.counts,
        [(0x58480, 1), (0x58498, 2), (0x58498, 3), (0x58498, 4)]
    );
}

#[test]
fn choice_footer_draws_both_labels_arms_on_release_and_confirms_each_result() {
    for (current, buttons, expected) in [(0, 0, 0), (0, 0x80, 1), (1, 0x20, 0), (1, 0x80, 1)] {
        let mut m = active("A");
        m.put(SECOND_CONTEXT + 0x5C8, 2, 1);
        m.put(SECOND_CONTEXT + 0x5CC, 1, current);
        m.put(0x8034C, 4, 0x520000);
        m.put(0x520530, 4, 0x530000);
        m.put(0x520230, 4, 0x540000);
        m.put(0x7DF94, 4, buttons);
        if current != expected {
            m.returns.extend([Ok(1), Ok(1)]);
        }
        source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
        assert_eq!(
            m.choices,
            [
                [0x530000, 224, 1, current, 5, 224],
                [0x540000, 224, 0, current, 4, 288]
            ]
        );
        assert_eq!(m.value(0x5CC, 1), expected);
        assert_eq!(m.value(0x5C8, 2), 2);
        if current != expected {
            assert_eq!(m.calls.len(), 2);
        }
        m.put(0x7DF94, 4, 0x4000);
        source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
        assert_eq!(
            m.value(0x5A8, 2),
            if expected == 0 { 0x1000 } else { 0x2000 }
        );
    }
    let mut m = active("A");
    m.put(SECOND_CONTEXT + 0x5C8, 2, 1);
    m.put(SECOND_CONTEXT + 0x5CC, 1, 0);
    m.put(0x8034C, 4, 0x520000);
    m.put(0x520530, 4, 0x530000);
    m.put(0x520230, 4, 0x540000);
    m.put(0x7DF94, 4, 0x4000);
    source::service_59060(&mut m, SECOND_CONTEXT).unwrap();
    assert_eq!(m.value(0x5A8, 2), 0); // Held CROSS cannot confirm before the original release arm.
}
