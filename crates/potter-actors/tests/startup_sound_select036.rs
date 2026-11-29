#![allow(clippy::unwrap_used)]

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_sound_request::Scratch;
use hp2_potter_actors::startup_sound_select::{Resources, prepare};

struct Input {
    address: u32,
    count: Result<u32, ActorError>,
    mask: Option<u32>,
    language: u32,
    byte: u8,
    calls: Vec<(u8, u32)>,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            address: 0xA707C,
            count: Ok(55),
            mask: Some(1),
            language: 0,
            byte: 0xFF,
            calls: Vec::new(),
        }
    }
}

impl Resources for Input {
    fn slot_address(&mut self, slot: u32) -> Result<u32, ActorError> {
        self.calls.push((0, slot));
        Ok(self.address)
    }
    fn slot_count(&mut self, slot: u32) -> Result<u32, ActorError> {
        self.calls.push((1, slot));
        self.count.clone()
    }
    fn language_mask(&mut self) -> Result<Option<u32>, ActorError> {
        self.calls.push((2, 0));
        Ok(self.mask)
    }
    fn language(&mut self) -> Result<u32, ActorError> {
        self.calls.push((3, 0));
        Ok(self.language)
    }
    fn mapped_selector(&mut self, offset: u32, _selector: u16) -> Result<u8, ActorError> {
        self.calls.push((4, offset));
        Ok(self.byte)
    }
}

#[test]
fn null_resource_still_executes_selector_delay_store_with_unknown_neighbor() {
    let mut request = Scratch::unknown();
    let mut input = Input {
        address: 0,
        ..Default::default()
    };
    let mut stores = Vec::new();
    assert_eq!(
        prepare(&mut request, &mut input, 4, 38, |s| stores.push(s)),
        Ok(0)
    );
    assert_eq!(input.calls, [(0, 4)]);
    assert_eq!(request.word(4), Ok(0));
    assert_eq!(request.half(0xC), Ok(38));
    assert!(request.half(0xE).is_err());
    assert_eq!(
        stores.iter().map(|s| (s.pc, s.width)).collect::<Vec<_>>(),
        [(0x52C98, 4), (0x52CA0, 2)]
    );
}

#[test]
fn count_failure_retains_both_stores_and_existing_slot_half() {
    let mut request = Scratch::unknown();
    request.write_half(0x3DC78, 0xE, 0xFFFF, |_| {}).unwrap();
    let mut input = Input {
        count: Err(ActorError::Range("missing resource count".into())),
        ..Default::default()
    };
    let mut stores = Vec::new();
    assert!(prepare(&mut request, &mut input, 4, 38, |s| stores.push(s)).is_err());
    assert_eq!(request.word(0xC), Ok(0xFFFF_0026));
    assert_eq!(request.word(4), Ok(0xA707C));
    assert_eq!(stores.len(), 2);
    assert_eq!(input.calls, [(0, 4), (1, 4)]);
}

#[test]
fn high_argument_gates_and_unsigned_mapping_byte_follow_source() {
    for (mask, language, calls) in [
        (None, 0, vec![(0, 4), (2, 0)]),
        (Some(u32::MAX), 0, vec![(0, 4), (2, 0)]),
        (Some(0), 0, vec![(0, 4), (2, 0), (3, 0)]),
    ] {
        let mut input = Input {
            mask,
            language,
            ..Default::default()
        };
        let mut request = Scratch::unknown();
        let before = request.clone();
        assert_eq!(prepare(&mut request, &mut input, 4, 0x10026, |_| {}), Ok(0));
        assert_eq!(request, before);
        assert_eq!(input.calls, calls);
    }
    let mut input = Input {
        language: 32,
        ..Default::default()
    };
    let mut request = Scratch::unknown();
    assert_eq!(
        prepare(&mut request, &mut input, 4, 0x10026, |_| {}),
        Ok(55)
    );
    assert_eq!(request.half(0xC), Ok(255));
    assert_eq!(input.calls, [(0, 4), (2, 0), (3, 0), (4, 0x280), (1, 4)]);
}

#[test]
fn source_delay_slot_lbu_and_masked_shift_are_independently_anchored() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let exe =
        hp2_potter_static_world::Executable::parse(&hp2_test_data::us_gam().unwrap()).unwrap();
    for (pc, word) in [
        (0x52C2C, 0x8C840000u32),
        (0x52C64, 0x01021004),
        (0x52C88, 0x90650000),
        (0x52C90, 0x10A9FFF8),
        (0x52C98, 0xACC40004),
        (0x52C9C, 0x10800002),
        (0x52CA0, 0xA4C5000C),
        (0x52CA4, 0x8C8A0000),
    ] {
        assert_eq!(exe.bytes_at(pc, 4).unwrap(), word.to_le_bytes());
    }
}
