//! Standalone numeric checks for the bounded ADPCM header/pitch cursor.

use hp2_potter_actors::sound_spu_cursor::{
    AddressError, Cursor, CursorError, CursorPosition, HeaderSource, InitialOwedSamples,
    RamAddress, WalkStatus,
};
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Default)]
struct TestRam {
    flags: BTreeMap<u32, u8>,
    reads: RefCell<Vec<u32>>,
    pcm_seed: u8,
}

impl TestRam {
    fn with_flags(flags: &[(u32, u8)]) -> Self {
        Self {
            flags: flags.iter().copied().collect(),
            reads: RefCell::new(Vec::new()),
            pcm_seed: 0,
        }
    }

    fn reads(&self) -> Vec<u32> {
        self.reads.borrow().clone()
    }
}

impl HeaderSource for TestRam {
    fn flag_byte(&self, block: RamAddress) -> Option<u8> {
        let flag_address = block.get() + 1;
        self.reads.borrow_mut().push(flag_address);
        self.flags.get(&flag_address).copied()
    }
}

fn address(byte_address: u32) -> RamAddress {
    RamAddress::new(byte_address).unwrap()
}

fn cursor(start: u32, loop_address: Option<u32>, seed: InitialOwedSamples, pitch: u16) -> Cursor {
    Cursor::new(address(start), loop_address.map(address), seed, pitch)
}

fn active_step(cursor: &mut Cursor, ram: &TestRam) {
    assert_eq!(cursor.advance_before_envelope(ram), Ok(WalkStatus::Active));
    cursor.accumulate_pitch_after_envelope().unwrap();
}

#[test]
fn actual_addresses_validate_grid_and_preserve_zero() {
    assert_eq!(RamAddress::new(0), Ok(address(0)));
    assert_eq!(RamAddress::new(0x7fff0), Ok(address(0x7fff0)));
    assert_eq!(
        RamAddress::new(0x80000),
        Err(AddressError::OutOfRange {
            byte_address: 0x80000
        })
    );
    assert_eq!(
        RamAddress::new(0x123),
        Err(AddressError::Unaligned {
            byte_address: 0x123
        })
    );
}

#[test]
fn header_flags_zero_one_three_five_seven_match_source() {
    let cases = [
        (0_u8, CursorPosition::Block(address(0x110)), Some(0x40)),
        (1, CursorPosition::Stopped, Some(0x40)),
        (3, CursorPosition::Block(address(0x40)), Some(0x40)),
        (5, CursorPosition::Stopped, Some(0x100)),
        (7, CursorPosition::Stopped, Some(0x100)),
    ];
    for (flags, expected_position, expected_loop) in cases {
        let ram = TestRam::with_flags(&[(0x101, flags)]);
        let mut cursor = cursor(0x100, Some(0x40), InitialOwedSamples::One, 0x1000);
        assert_eq!(
            cursor.advance_before_envelope(&ram),
            Ok(WalkStatus::Active),
            "flags {flags}"
        );
        assert_eq!(cursor.position(), expected_position, "flags {flags}");
        assert_eq!(
            cursor.loop_address().map(RamAddress::get),
            expected_loop,
            "flags {flags}"
        );
        assert_eq!(cursor.remaining_samples(), 27, "flags {flags}");
        assert_eq!(cursor.pitch_counter(), 0, "flags {flags}");
        assert_eq!(ram.reads(), [0x101], "flags {flags}");
    }
}

#[test]
fn exact_repeat_distinguishes_known_none_and_zero_loop() {
    let known = TestRam::with_flags(&[(0x101, 3)]);
    let mut known_cursor = cursor(0x100, Some(0x40), InitialOwedSamples::One, 0x1000);
    known_cursor.advance_before_envelope(&known).unwrap();
    assert_eq!(
        known_cursor.position(),
        CursorPosition::Block(address(0x40))
    );

    let none = TestRam::with_flags(&[(0x101, 3)]);
    let mut none_cursor = cursor(0x100, None, InitialOwedSamples::One, 0x1000);
    none_cursor.advance_before_envelope(&none).unwrap();
    assert_eq!(none_cursor.position(), CursorPosition::Stopped);
    assert_eq!(none_cursor.loop_address(), None);

    let zero = TestRam::with_flags(&[(0x101, 3)]);
    let mut zero_cursor = cursor(0x100, Some(0), InitialOwedSamples::One, 0x1000);
    zero_cursor.advance_before_envelope(&zero).unwrap();
    assert_eq!(zero_cursor.position(), CursorPosition::Block(address(0)));
    assert_eq!(zero_cursor.loop_address(), Some(address(0)));
}

#[test]
fn sequential_ram_address_wraps_once_at_512_kib() {
    let ram = TestRam::with_flags(&[(0x7fff1, 0)]);
    let mut cursor = cursor(0x7fff0, None, InitialOwedSamples::One, 0x1000);
    assert_eq!(cursor.advance_before_envelope(&ram), Ok(WalkStatus::Active));
    assert_eq!(cursor.position(), CursorPosition::Block(address(0)));
    assert_eq!(cursor.remaining_samples(), 27);
    assert_eq!(ram.reads(), [0x7fff1]);
}

#[test]
fn one_and_three_seed_independent_numeric_sample_counts() {
    let ram = TestRam::with_flags(&[(1, 0)]);
    let mut one = cursor(0, None, InitialOwedSamples::One, 0x1000);
    assert_eq!(one.pitch_counter(), 0x10000);
    one.advance_before_envelope(&ram).unwrap();
    assert_eq!(one.remaining_samples(), 27);
    assert_eq!(one.pitch_counter(), 0);

    let mut three = cursor(0, None, InitialOwedSamples::Three, 0x1000);
    assert_eq!(three.pitch_counter(), 0x30000);
    three.advance_before_envelope(&ram).unwrap();
    assert_eq!(three.remaining_samples(), 25);
    assert_eq!(three.pitch_counter(), 0);
    assert_eq!(ram.reads(), [1, 1]);
}

#[test]
fn pitch_zero_max_and_large_register_clamp_have_exact_steps() {
    let mut cursor = cursor(0, None, InitialOwedSamples::One, 0);
    assert_eq!(cursor.pitch_step(), 1);
    cursor.set_pitch(0x3fff);
    assert_eq!(cursor.pitch_step(), 0x3fff0);
    cursor.set_pitch(0x4000);
    assert_eq!(cursor.pitch_step(), 0x3fff0);
    cursor.set_pitch(0xffff);
    assert_eq!(cursor.pitch_step(), 0x3fff0);
    cursor.set_pitch(1);
    assert_eq!(cursor.pitch_step(), 16);
}

#[test]
fn zero_pitch_still_advances_after_65536_post_adsr_increments() {
    let ram = TestRam::with_flags(&[(1, 0)]);
    let mut cursor = cursor(0, None, InitialOwedSamples::One, 0);
    assert_eq!(cursor.advance_before_envelope(&ram), Ok(WalkStatus::Active));
    assert_eq!(cursor.remaining_samples(), 27);
    for _ in 0..65535 {
        active_step(&mut cursor, &ram);
    }
    assert_eq!(cursor.pitch_counter(), 0xffff);
    assert_eq!(cursor.remaining_samples(), 27);
    active_step(&mut cursor, &ram);
    assert_eq!(cursor.pitch_counter(), 0x10000);
    assert_eq!(cursor.remaining_samples(), 27);
    assert_eq!(cursor.advance_before_envelope(&ram), Ok(WalkStatus::Active));
    assert_eq!(cursor.pitch_counter(), 0);
    assert_eq!(cursor.remaining_samples(), 26);
    assert_eq!(ram.reads(), [1]);
}

#[test]
fn end_block_stops_only_when_the_next_sample_is_owed() {
    let ram = TestRam::with_flags(&[(1, 1)]);
    let mut cursor = cursor(0, None, InitialOwedSamples::One, 0x1000);
    assert_eq!(cursor.advance_before_envelope(&ram), Ok(WalkStatus::Active));
    assert_eq!(cursor.position(), CursorPosition::Stopped);
    assert_eq!(cursor.remaining_samples(), 27);
    cursor.accumulate_pitch_after_envelope().unwrap();
    for _ in 0..27 {
        active_step(&mut cursor, &ram);
    }
    assert_eq!(cursor.remaining_samples(), 0);
    assert_eq!(cursor.pitch_counter(), 0x10000);
    let before_stop = cursor;
    assert_eq!(
        cursor.advance_before_envelope(&ram),
        Ok(WalkStatus::ReachedStop)
    );
    assert_eq!(cursor, before_stop);
    assert_eq!(
        cursor.advance_before_envelope(&ram),
        Ok(WalkStatus::ReachedStop)
    );
    assert_eq!(ram.reads(), [1]);
}

#[test]
fn missing_first_header_commits_nothing() {
    let ram = TestRam::default();
    let mut cursor = cursor(0x200, Some(0), InitialOwedSamples::Three, 0x3fff);
    let before = cursor;
    assert_eq!(
        cursor.advance_before_envelope(&ram),
        Err(CursorError::MissingHeader {
            block: address(0x200)
        })
    );
    assert_eq!(cursor, before);
    assert_eq!(ram.reads(), [0x201]);
}

#[test]
fn missing_later_header_retains_completed_prefix_and_failed_sample() {
    let ram = TestRam::with_flags(&[(1, 0)]);
    let mut cursor = cursor(0, None, InitialOwedSamples::Three, 0x3fff);
    let mut successful_envelope_steps = 0;
    loop {
        let before = cursor;
        match cursor.advance_before_envelope(&ram) {
            Ok(WalkStatus::Active) => {
                cursor.accumulate_pitch_after_envelope().unwrap();
                successful_envelope_steps += 1;
            }
            Err(CursorError::MissingHeader { block }) => {
                assert_eq!(block, address(0x10));
                assert_eq!(before.remaining_samples(), 2);
                assert_eq!(before.pitch_counter(), 0x4ff90);
                break;
            }
            other => panic!("unexpected walk result: {other:?}"),
        }
        assert!(successful_envelope_steps < 8);
    }
    assert_eq!(successful_envelope_steps, 7);
    assert_eq!(cursor.position(), CursorPosition::Block(address(0x10)));
    assert_eq!(cursor.remaining_samples(), 0);
    assert_eq!(cursor.pitch_counter(), 0x2ff90);
    assert_eq!(ram.reads(), [1, 0x11]);
}

#[test]
fn cpu_loop_write_uses_explicit_ignore_decision_and_sticky_flag() {
    let flags_allowed = TestRam::with_flags(&[(0x101, 4)]);
    let mut allowed = cursor(0x100, Some(0x40), InitialOwedSamples::One, 0x1000);
    allowed.write_loop(address(0x80), false);
    allowed.advance_before_envelope(&flags_allowed).unwrap();
    assert_eq!(allowed.loop_address(), Some(address(0x100)));
    assert!(!allowed.ignore_loop());

    let flags_ignored = TestRam::with_flags(&[(0x101, 4)]);
    let mut ignored = cursor(0x100, Some(0x40), InitialOwedSamples::One, 0x1000);
    ignored.write_loop(address(0x80), true);
    ignored.advance_before_envelope(&flags_ignored).unwrap();
    assert_eq!(ignored.loop_address(), Some(address(0x80)));
    assert!(ignored.ignore_loop());
    ignored.write_loop(address(0xc0), false);
    assert!(ignored.ignore_loop());
    assert_eq!(ignored.loop_address(), Some(address(0xc0)));
}

#[test]
fn pcm_payload_cannot_affect_header_walk() {
    let flags = [(1, 4), (0x11, 3)];
    let first = TestRam::with_flags(&flags);
    let mut second = TestRam::with_flags(&flags);
    second.pcm_seed = 0xa5;
    assert_ne!(first.pcm_seed, second.pcm_seed);
    let mut first_cursor = cursor(0, None, InitialOwedSamples::Three, 0x2345);
    let mut second_cursor = first_cursor;
    for _ in 0..120 {
        assert_eq!(
            first_cursor.advance_before_envelope(&first),
            second_cursor.advance_before_envelope(&second)
        );
        assert_eq!(first_cursor, second_cursor);
        first_cursor.accumulate_pitch_after_envelope().unwrap();
        second_cursor.accumulate_pitch_after_envelope().unwrap();
    }
    assert_eq!(first_cursor, second_cursor);
    assert_eq!(first.reads(), second.reads());
    assert!(first.reads().len() > 2);
}
