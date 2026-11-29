//! Focused source-backed tests for `65A9C`; all owners and failures are explicit inputs.
#![allow(dead_code)]
#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used
)]

use std::collections::BTreeMap;

use hp2_potter_actors::sound_sdk_control::Device;

use hp2_potter_actors::{sound_sdk_reverb, sound_sdk_reverb_apply};

use sound_sdk_reverb::{Clear, Error as ReverbError, Event, Globals, MissingClear, Store};
use sound_sdk_reverb_apply::{Attr, Error, apply_65a9c};

const US_GAM_SHA256: &str = "958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f";

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn tables() -> sound_sdk_reverb::ResourceReverbTables {
    sound_sdk_reverb::ResourceReverbTables::from_us_gam(&source()).unwrap()
}

#[derive(Default)]
struct Raw {
    bytes: BTreeMap<u32, u8>,
    fail: Option<u32>,
}
impl Raw {
    fn new(mask: u32, kind: u32) -> Self {
        let mut raw = Self::default();
        raw.set(0, mask);
        raw.set(4, kind);
        raw.set(8, 0x1234);
        raw.set(0xA, 0xABCD);
        raw.set(0xC, 1);
        raw.set(0x10, 1);
        raw
    }
    fn set(&mut self, offset: u32, value: u32) {
        for (index, byte) in value.to_le_bytes().into_iter().enumerate() {
            self.bytes.insert(offset + index as u32, byte);
        }
    }
    fn get(&self, pc: u32, offset: u32, width: u32) -> Result<u32, &'static str> {
        if self.fail == Some(pc) {
            return Err("attr failure");
        }
        let mut value = 0;
        for index in 0..width {
            value |=
                u32::from(*self.bytes.get(&(offset + index)).ok_or("missing attr")?) << (index * 8);
        }
        Ok(value)
    }
}
impl Attr for Raw {
    type Error = &'static str;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.get(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        self.get(pc, offset, 4)
    }
}

struct State {
    bytes: BTreeMap<u32, u8>,
    fail: Option<u32>,
    table_hit: bool,
}
impl Default for State {
    fn default() -> Self {
        let mut state = Self {
            bytes: BTreeMap::new(),
            fail: None,
            table_hit: false,
        };
        for address in [
            0x75A78, 0x75A80, 0x75A84, 0x75A86, 0x75A88, 0x75A8C, 0x7A4C4, 0x7A914,
        ] {
            state.set(address, 4, 0);
        }
        state.set(0x75A80, 4, 7);
        state
    }
}
impl State {
    fn set(&mut self, address: u32, width: u32, value: u32) {
        for (index, byte) in value
            .to_le_bytes()
            .into_iter()
            .take(width as usize)
            .enumerate()
        {
            self.bytes.insert(address + index as u32, byte);
        }
    }
    fn get(&self, address: u32, width: u32) -> Result<u32, &'static str> {
        let mut value = 0;
        for index in 0..width {
            value |= u32::from(*self.bytes.get(&(address + index)).ok_or("missing global")?)
                << (index * 8);
        }
        Ok(value)
    }
}
impl Globals for State {
    type Error = &'static str;
    fn half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        if self.fail == Some(pc) {
            return Err("global failure");
        }
        self.get(address, 2).map(|v| v as u16)
    }
    fn word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        if self.fail == Some(pc) {
            return Err("global failure");
        }
        self.get(address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("global failure");
        }
        self.get(address, u32::from(width))?;
        self.set(address, u32::from(width), value);
        Ok(())
    }
    fn table_bytes(&self, base: u32) -> Option<u32> {
        (self.table_hit && base == 0xB000).then_some(16)
    }
}

#[derive(Default)]
struct Registers {
    words: BTreeMap<u32, u16>,
    fail_read: Option<u32>,
    fail_write: Option<u32>,
}
impl Device for Registers {
    type Error = &'static str;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        if self.fail_read == Some(pc) {
            return Err("device read failure");
        }
        Ok(self.words.get(&offset).copied().unwrap_or(0))
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        if self.fail_write == Some(pc) {
            return Err("device write failure");
        }
        self.words.insert(offset, value);
        Ok(())
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("unexpected diagnostic")
    }
}

#[derive(Default)]
struct TestClear {
    calls: Vec<(u32, u32)>,
    fail: bool,
}
impl Clear for TestClear {
    type Error = &'static str;
    fn clear(&mut self, pc: u32, index: u32) -> Result<(), Self::Error> {
        self.calls.push((pc, index));
        if self.fail {
            Err("clear failure")
        } else {
            Ok(())
        }
    }
}

fn run(
    raw: &Raw,
    state: &mut State,
    device: &mut Registers,
    clear: &mut TestClear,
) -> Result<u32, Error<&'static str, &'static str, &'static str, &'static str>> {
    let mut events = Vec::new();
    apply_65a9c(raw, state, device, clear, &tables(), &mut |event| {
        events.push(event)
    })
}
fn events(
    raw: &Raw,
    state: &mut State,
    device: &mut Registers,
    clear: &mut TestClear,
) -> Vec<Event> {
    let mut events = Vec::new();
    assert_eq!(
        apply_65a9c(raw, state, device, clear, &tables(), &mut |event| events
            .push(event)),
        Ok(0)
    );
    events
}
fn device_event(pc: u32, offset: u32, value: u16) -> Event {
    Event::Device(Store {
        pc,
        address: offset,
        width: 2,
        value: u32::from(value),
    })
}

#[test]
fn every_mask_path_and_types_7_8_preserve_original_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for mask in [0, 1, 2, 4, 8, 0x10] {
        let raw = Raw::new(mask, 7);
        let mut state = State::default();
        let events = events(
            &raw,
            &mut state,
            &mut Registers::default(),
            &mut TestClear::default(),
        );
        if mask != 2 && mask != 4 {
            let first_descriptor_pc = match mask {
                8 => 0x6ED50,
                0x10 => 0x6ECE4,
                _ => 0x6EBE8,
            };
            assert!(events.iter().any(|event| matches!(event, Event::Device(Store { pc, .. }) if *pc == first_descriptor_pc)), "mask {mask:X}");
        }
        if mask == 0 || mask == 1 {
            assert!(events.contains(&device_event(0x65EA8, 0x184, 0)));
            assert!(events.contains(&device_event(0x65EAC, 0x186, 0)));
            assert!(events.contains(&device_event(0x6E950, 0x1A2, 0xCFF8)));
        }
        if mask == 2 {
            assert!(events.contains(&device_event(0x65E58, 0x184, 0x1234)));
        }
        if mask == 4 {
            assert!(events.contains(&device_event(0x65E88, 0x186, 0xABCD)));
        }
        if mask == 2 || mask == 4 {
            assert!(
                !events
                    .iter()
                    .any(|event| matches!(event, Event::Device(Store { pc: 0x6EBE8, .. })))
            );
        }
        if mask == 8 {
            assert_eq!(state.get(0x75A88, 4), Ok(1));
        }
        if mask == 0x10 {
            assert_eq!(state.get(0x75A8C, 4), Ok(1));
        }
    }
    for (kind, delay, feedback) in [(7, 0x7F, 0x7F), (8, 0x7F, 0)] {
        let raw = Raw::new(1, kind);
        let mut state = State::default();
        let events = events(
            &raw,
            &mut state,
            &mut Registers::default(),
            &mut TestClear::default(),
        );
        assert_eq!(state.get(0x75A80, 4), Ok(kind));
        assert_eq!(state.get(0x75A88, 4), Ok(delay));
        assert_eq!(state.get(0x75A8C, 4), Ok(feedback));
        assert!(events.iter().any(|event| matches!(
            event,
            Event::Global(Store {
                pc: 0x65B5C,
                width: 4,
                ..
            })
        )));
    }
}

#[test]
fn delay_feedback_signed_multiply_wrapping_and_halfword_truncation_are_exact() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut raw = Raw::new(8, 7);
    raw.set(0xC, 0x1234_5678);
    let delay_events = events(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut TestClear::default(),
    );
    let expected = [
        (0x18, 0xC58B),
        (0x1A, 0xE6CC),
        (0x24, 0xE6D2),
        (0x1C, 0xE6D2),
        (0x3A, 0xE6CF),
        (0x38, 0xE6D1),
    ];
    for (offset, value) in expected {
        let register = 0x1C0 + (offset as u32 - 4);
        assert!(
            delay_events.contains(&device_event(
                delay_events
                    .iter()
                    .find_map(|event| match event {
                        Event::Device(Store { pc, address, .. }) if *address == register =>
                            Some(*pc),
                        _ => None,
                    })
                    .unwrap(),
                register,
                value
            )),
            "descriptor {offset:X}"
        );
    }
    let mut raw = Raw::new(0x10, 7);
    raw.set(0x10, 0xFFFF_FFFF);
    let feedback_events = events(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut TestClear::default(),
    );
    assert!(feedback_events.contains(&device_event(0x6ECE4, 0x1CE, 0xFEFC)));
    let raw = Raw::new(0x10, 7);
    let feedback_events = events(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut TestClear::default(),
    );
    assert!(feedback_events.contains(&device_event(0x6ECE4, 0x1CE, 0x0104)));
}

#[test]
fn invalid_type_and_address_check_return_minus_one_without_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for kind in [10, 0xFFFF_FFFF, 0x100 | 10] {
        let raw = Raw::new(1, kind);
        let mut state = State::default();
        let mut clear = TestClear::default();
        assert_eq!(
            run(&raw, &mut state, &mut Registers::default(), &mut clear),
            Ok(u32::MAX)
        );
        assert!(clear.calls.is_empty());
        assert_eq!(state.get(0x75A80, 4), Ok(7));
    }
    let mut state = State {
        table_hit: true,
        ..State::default()
    };
    state.set(0x7A914, 4, 0xB000);
    state.set(0xB000, 4, 0x0FFF_FFFF);
    state.set(0xB004, 4, 0);
    state.set(0xB008, 4, 0x4000_0000);
    assert_eq!(
        run(
            &Raw::new(1, 7),
            &mut state,
            &mut Registers::default(),
            &mut TestClear::default()
        ),
        Ok(u32::MAX)
    );
    assert_eq!(state.get(0x75A80, 4), Ok(7));
}

#[test]
fn clear_and_control_restoration_keep_source_order_and_failure_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let raw = Raw::new(1, 0x107);
    let mut device = Registers::default();
    device.words.insert(0x1AA, 0x80);
    let mut clear = TestClear::default();
    let events = events(&raw, &mut State::default(), &mut device, &mut clear);
    assert_eq!(clear.calls, [(0x65EF8, 7)]);
    assert!(events.contains(&device_event(0x65E34, 0x1AA, 0)));
    assert!(events.contains(&device_event(0x65F38, 0x1AA, 0x80)));
    let clear_index = events
        .iter()
        .position(|event| matches!(event, Event::Clear { .. }))
        .unwrap();
    let reserve_index = events
        .iter()
        .position(|event| *event == device_event(0x6E950, 0x1A2, 0xCFF8))
        .unwrap();
    assert!(clear_index < reserve_index);

    let mut clear = TestClear {
        calls: Vec::new(),
        fail: true,
    };
    let mut events = Vec::new();
    let error = apply_65a9c(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut clear,
        &tables(),
        &mut |event| events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Reverb(ReverbError::Clear {
            pc: 0x65EF8,
            source: "clear failure"
        })
    ));
    assert!(
        error
            .to_string()
            .starts_with("reverb apply: reverb clear at 0x65ef8")
    );
    assert!(!events.contains(&device_event(0x6E950, 0x1A2, 0xCFF8)));

    let mut missing = MissingClear;
    let error = apply_65a9c(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut missing,
        &tables(),
        &mut |_| {},
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Reverb(ReverbError::Clear { pc: 0x65EF8, .. })
    ));
}

#[test]
fn attr_global_and_device_failures_retain_only_completed_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut raw = Raw::new(1, 7);
    raw.fail = Some(0x65AFC);
    let error = run(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut TestClear::default(),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Attr {
            pc: 0x65AFC,
            offset: 4,
            ..
        }
    ));
    assert!(
        error
            .to_string()
            .starts_with("reverb apply attr 0x4 at 0x65afc")
    );

    let mut state = State {
        fail: Some(0x65B94),
        ..State::default()
    };
    let mut events = Vec::new();
    let error = apply_65a9c(
        &Raw::new(1, 7),
        &mut state,
        &mut Registers::default(),
        &mut TestClear::default(),
        &tables(),
        &mut |event| events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Reverb(ReverbError::Globals {
            pc: 0x65B94,
            address: 0x75A78,
            ..
        })
    ));
    assert_eq!(events.len(), 1);
    assert!(matches!(
        events[0],
        Event::Global(Store {
            pc: 0x65B5C,
            width: 4,
            value: 7,
            ..
        })
    ));

    let mut device = Registers {
        words: BTreeMap::new(),
        fail_read: None,
        fail_write: Some(0x65EAC),
    };
    let mut events = Vec::new();
    let error = apply_65a9c(
        &Raw::new(1, 7),
        &mut State::default(),
        &mut device,
        &mut TestClear::default(),
        &tables(),
        &mut |event| events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Reverb(ReverbError::Device {
            pc: 0x65EAC,
            offset: 0x186,
            ..
        })
    ));
    assert!(events.contains(&device_event(0x65EA8, 0x184, 0)));
    assert!(!events.contains(&device_event(0x65EAC, 0x186, 0)));
}

#[test]
fn full_source_hash_and_independent_instruction_anchors_cover_apply_and_caller() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert_eq!(hex(&sha256(&source())), US_GAM_SHA256);
    let source = source();
    for (pc, word) in [
        (0x65A9C, 0x27BDFF78),
        (0x65ADC, 0x8E530000),
        (0x65B38, 0x0C01BACB),
        (0x65B9C, 0x24630001),
        (0x65BA8, 0x14A7FFFB),
        (0x65C9C, 0x00640018),
        (0x65CAC, 0x00A40018),
        (0x65CB4, 0xAC225A88),
        (0x65CD4, 0xA7A20028),
        (0x65DD4, 0x00440018),
        (0x65DDC, 0xAC235A8C),
        (0x65DF4, 0xA7A30022),
        (0x65E34, 0xA46201AA),
        (0x65E58, 0xA4430184),
        (0x65E64, 0xA4225A84),
        (0x65E88, 0xA4430186),
        (0x65E98, 0xA4225A86),
        (0x65ED8, 0x0C01BAEF),
        (0x65EF8, 0x0C01BC23),
        (0x65F10, 0x0C01BA4D),
        (0x65F38, 0xA46201AA),
        (0x65F68, 0x03E00008),
        (0x65F6C, 0x27BD0088),
        (0x65F7C, 0x27BDFFE8),
        (0x6E950, 0xA4450000),
        (0x4D988, 0x0C0131CE),
        (0x4D998, 0x0C0196A7),
        (0x4D9A0, 0xAE40007C),
    ] {
        let start = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(source[start..start + 4].try_into().unwrap()),
            word,
            "anchor {pc:X}"
        );
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
fn sha256(bytes: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4,
        0xAB1C5ED5, 0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE,
        0x9BDC06A7, 0xC19BF174, 0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F,
        0x4A7484AA, 0x5CB0A9DC, 0x76F988DA, 0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7,
        0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967, 0x27B70A85, 0x2E1B2138, 0x4D2C6DFC,
        0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85, 0xA2BFE8A1, 0xA81A664B,
        0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070, 0x19A4C116,
        0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
        0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7,
        0xC67178F2,
    ];
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&(bytes.len() as u64).wrapping_mul(8).to_be_bytes());
    let mut hash: [u32; 8] = [
        0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB,
        0x5BE0CD19,
    ];
    for chunk in data.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes(word.try_into().unwrap());
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add((e & f) ^ (!e & g))
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (state, value) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(value);
        }
    }
    let mut out = [0u8; 32];
    for (chunk, word) in out.chunks_exact_mut(4).zip(hash) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    out
}

#[test]
fn feedback_only_replaces_descriptor_mask_and_new_type_reread_can_fail() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let raw = Raw::new(0x10, 7);
    let emitted = events(
        &raw,
        &mut State::default(),
        &mut Registers::default(),
        &mut TestClear::default(),
    );
    let writes: Vec<_> = emitted
        .iter()
        .filter_map(|e| {
            if let Event::Device(s) = e {
                Some(*s)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        writes,
        [Store {
            pc: 0x6ECE4,
            address: 0x1CE,
            width: 2,
            value: 0x0104
        }]
    );
    let raw = Raw::new(1, 7);
    let mut state = State {
        fail: Some(0x65BB8),
        ..State::default()
    };
    let mut device = Registers::default();
    assert!(run(&raw, &mut state, &mut device, &mut TestClear::default()).is_err());
    assert_eq!(state.get(0x75A80, 4), Ok(7));
    assert_eq!(state.get(0x75A78, 4), Ok(0xCFF8));
    assert!(device.words.is_empty());
}
