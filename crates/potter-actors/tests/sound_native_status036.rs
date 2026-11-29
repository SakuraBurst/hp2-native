use hp2_potter_actors::sound_native_status::{self, Error, WholeOwner};
use std::collections::BTreeMap;
use std::fmt;

const DRIVER: u32 = 0x1000;
const RECORD: u32 = 0x2000;
const OTHER: u32 = 0x2100;
const BANK: u32 = 0x3000;
const HEADER: u32 = 0x4000;
const DESCRIPTOR: u32 = 0x5000;
const STREAM: u32 = 0x6000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TestError(String);
impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TestError {}

#[derive(Debug)]
struct Owner {
    context: u32,
    slot: Option<u32>,
    drivers: BTreeMap<(u32, u32), u32>,
    counts: BTreeMap<u32, usize>,
    headers: BTreeMap<(u32, u32), u32>,
    records: BTreeMap<(u32, u32, u8), u32>,
    streams: BTreeMap<(u32, u32), u32>,
    request_words: BTreeMap<u32, u32>,
    request_halves: BTreeMap<u32, u16>,
    writes: Vec<(u32, u32, u8, u32)>,
    fail_pc: Option<u32>,
}
impl Owner {
    fn new() -> Self {
        Self {
            context: 0x8000,
            slot: Some(DRIVER),
            drivers: BTreeMap::new(),
            counts: BTreeMap::from([(DRIVER, 4)]),
            headers: BTreeMap::new(),
            records: BTreeMap::new(),
            streams: BTreeMap::new(),
            request_words: BTreeMap::new(),
            request_halves: BTreeMap::new(),
            writes: Vec::new(),
            fail_pc: None,
        }
    }
    fn selected(&mut self) -> &mut Self {
        self.request_words.insert(0, 0);
        self.request_words.insert(8, BANK);
        self.request_halves.insert(0x0E, 0);
        self.drivers.insert((DRIVER, 0x18), RECORD);
        self.record(RECORD, 0, 4, 0);
        self.record(RECORD, 0x0C, 4, BANK);
        self.record(RECORD, 0x38, 2, 0);
        self.record(BANK, 0x3D, 1, 1);
        self
    }
    fn direct(&mut self, mode: u32) -> &mut Self {
        self.request_words.insert(0, 0x11);
        self.request_words.insert(4, HEADER);
        self.request_words.insert(8, BANK);
        self.request_halves.insert(0x0C, 0);
        self.request_halves.insert(0x0E, 0xAAAA);
        self.drivers.insert((DRIVER, 0x18), RECORD);
        self.drivers.insert((DRIVER, 0x4C), mode);
        self.headers.insert((HEADER, 0), 1);
        self.headers.insert((HEADER, 0x0C), DESCRIPTOR);
        self.record(RECORD, 0, 4, 0);
        self.record(RECORD, 0x0C, 4, BANK);
        self.record(RECORD, 0x44, 4, DESCRIPTOR);
        self.record(RECORD, 0x1C, 4, 8);
        self.record(RECORD, 0x38, 2, 0x8001);
        self.record(RECORD, 0x18, 4, STREAM);
        self.streams.insert((STREAM, 8), 1);
        self.streams.insert((STREAM, 0x10), 0x3000);
        self.streams.insert((STREAM, 0x14), 0x1000);
        self.streams.insert((STREAM, 0x18), 0x5000);
        self.streams.insert((STREAM, 0x4C), 0x100);
        self
    }
    fn record(&mut self, record: u32, offset: u32, width: u8, value: u32) {
        self.records.insert((record, offset, width), value);
    }
    fn missing(pc: u32) -> TestError {
        TestError(format!("missing input required at {pc:05X}"))
    }
    fn foreign(pc: u32, address: u32) -> TestError {
        TestError(format!("foreign pointer {address:05X} at {pc:05X}"))
    }
}
impl WholeOwner for Owner {
    type Error = TestError;

    fn global_context(&mut self, pc: u32) -> Result<u32, Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err(Self::missing(pc));
        }
        Ok(self.context)
    }
    fn driver_slot(&mut self, pc: u32, slot: u32) -> Result<u32, Self::Error> {
        if slot != sound_native_status::DRIVER_SLOTS || self.fail_pc == Some(pc) {
            return Err(Self::foreign(pc, slot));
        }
        self.slot.ok_or_else(|| Self::missing(pc))
    }
    fn driver_word(&mut self, pc: u32, driver: u32, offset: u32) -> Result<u32, Self::Error> {
        if driver != DRIVER || self.fail_pc == Some(pc) {
            return Err(Self::foreign(pc, driver));
        }
        self.drivers
            .get(&(driver, offset))
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn record_count(&mut self, driver: u32) -> Result<usize, Self::Error> {
        self.counts
            .get(&driver)
            .copied()
            .ok_or_else(|| Self::foreign(0x51EB0, driver))
    }
    fn header_word(&mut self, pc: u32, header: u32, offset: u32) -> Result<u32, Self::Error> {
        if header != HEADER || self.fail_pc == Some(pc) {
            return Err(Self::foreign(pc, header));
        }
        self.headers
            .get(&(header, offset))
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn record_bits(
        &mut self,
        pc: u32,
        record: u32,
        offset: u32,
        width: u8,
    ) -> Result<u32, Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err(Self::missing(pc));
        }
        if record != RECORD && record != OTHER && record != BANK {
            return Err(Self::foreign(pc, record));
        }
        self.records
            .get(&(record, offset, width))
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn stream_word(&mut self, pc: u32, stream: u32, offset: u32) -> Result<u32, Self::Error> {
        if stream != STREAM || self.fail_pc == Some(pc) {
            return Err(Self::foreign(pc, stream));
        }
        self.streams
            .get(&(stream, offset))
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn request_word(&mut self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err(Self::missing(pc));
        }
        self.request_words
            .get(&offset)
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn request_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err(Self::missing(pc));
        }
        self.request_halves
            .get(&offset)
            .copied()
            .ok_or_else(|| Self::missing(pc))
    }
    fn request_store(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err(Self::missing(pc));
        }
        match width {
            2 => {
                self.request_halves.insert(offset, value as u16);
            }
            4 => {
                self.request_words.insert(offset, value);
            }
            _ => return Err(Self::foreign(pc, offset)),
        }
        self.writes.push((pc, offset, width, value));
        Ok(())
    }
}

fn source_pc(error: &Error<TestError>) -> u32 {
    match error {
        Error::Source { pc, .. } | Error::ListCycle { pc, .. } => *pc,
    }
}

#[test]
fn wrapper_slot_null_context_and_null_driver_are_source_zero() {
    let mut owner = Owner::new();
    owner.context = 0;
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
    owner.context = 0x8000;
    owner.slot = Some(0);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
    owner.slot = None;
    let error = sound_native_status::query_52dc0(&mut owner, 0).unwrap_err();
    assert_eq!(source_pc(&error), 0x52DD8);
}

#[test]
fn selected_status_uses_exact_28_mask_not_queue_boolean() {
    for (flags, expected) in [(0, 0), (8, 1), (0x20, 0), (0x28, 0), (0xFFFF_FFF7, 0)] {
        let mut owner = Owner::new();
        owner.selected();
        owner.record(RECORD, 0x1C, 4, flags);
        assert_eq!(
            sound_native_status::query_52dc0(&mut owner, 0).unwrap(),
            expected,
            "record flags {flags:#x}"
        );
        assert!(owner.writes.is_empty());
    }
}

#[test]
fn direct_mode0_stores_halfword_then_remaining_and_returns_eight() {
    let mut owner = Owner::new();
    owner.direct(0);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 8);
    assert_eq!(owner.request_halves.get(&0x0E), Some(&0x8001));
    assert_eq!(owner.request_words.get(&0x28), Some(&5));
    assert_eq!(
        owner.writes,
        [(0x5201C, 0x0E, 2, 0x8001), (0x52028, 0x28, 4, 5)]
    );
}

#[test]
fn direct_mode1_without_update_still_executes_slot_store_in_branch_delay() {
    let mut owner = Owner::new();
    owner.direct(1);
    owner.request_words.insert(0, 1);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 8);
    assert_eq!(owner.request_halves.get(&0x0E), Some(&0x8001));
    assert_eq!(owner.writes, [(0x5201C, 0x0E, 2, 0x8001)]);
    owner.records.remove(&(RECORD, 0x38, 2));
    assert_eq!(
        source_pc(&sound_native_status::query_52dc0(&mut owner, 0).unwrap_err()),
        0x52010
    );
}

#[test]
fn selected_update_preserves_selector_and_writes_actual_remaining() {
    let mut owner = Owner::new();
    owner.selected();
    owner.request_words.insert(0, 0x10);
    owner.record(RECORD, 0x1C, 4, 8);
    owner.record(RECORD, 0x18, 4, STREAM);
    owner.streams.insert((STREAM, 8), 0);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 1);
    assert_eq!(owner.request_halves.get(&0x0E), Some(&0));
    assert_eq!(owner.request_words.get(&0x28), Some(&0));
    assert_eq!(owner.writes, [(0x52078, 0x28, 4, 0)]);
}

#[test]
fn stream_helper_preserves_store_prefix_and_both_initial_read_failures() {
    let mut owner = Owner::new();
    owner.direct(0);
    owner.records.remove(&(RECORD, 0x18, 4));
    let error = sound_native_status::query_52dc0(&mut owner, 0).unwrap_err();
    assert_eq!(source_pc(&error), 0x510C4);
    assert_eq!(owner.writes, [(0x5201C, 0x0E, 2, 0x8001)]);

    let mut owner = Owner::new();
    owner.direct(0);
    owner.fail_pc = Some(0x52028);
    assert_eq!(
        source_pc(&sound_native_status::query_52dc0(&mut owner, 0).unwrap_err()),
        0x52028
    );
    assert_eq!(owner.request_halves.get(&0x0E), Some(&0x8001));
    assert_eq!(owner.request_words.get(&0x28), None);
}

#[test]
fn remaining_signed_range_and_wrapping_rules_match_510c0() {
    for (current, start, end, scale, expected) in [
        (0x3000, 0x1000, 0x5000, 0x100, 5),
        (0x1000, 0x3000, 0x5000, 0, 0),
        (0x1000, 0x1000, 0x5000, 0x3000, 0),
        (0xFFFF_F000, 0x1000, 0x5000, 0x800, 0),
    ] {
        let mut owner = Owner::new();
        owner.direct(0);
        owner.streams.insert((STREAM, 0x10), current);
        owner.streams.insert((STREAM, 0x14), start);
        owner.streams.insert((STREAM, 0x18), end);
        owner.streams.insert((STREAM, 0x4C), scale);
        assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 8);
        assert_eq!(owner.request_words.get(&0x28), Some(&expected));
    }
}

#[test]
fn descriptor_gates_use_signed_lh_and_unsigned_count() {
    for selector in [-1, 1] {
        let mut owner = Owner::new();
        owner.direct(0);
        owner.request_halves.insert(0x0C, selector as u16);
        assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
        assert!(owner.writes.is_empty());
    }
    let mut owner = Owner::new();
    owner.direct(0);
    owner.request_words.insert(4, 0);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
}

#[test]
fn find_51eb0_counts_same_bank_descriptor_mismatch_before_group_exit() {
    let mut owner = Owner::new();
    owner.direct(0);
    owner.record(RECORD, 0x44, 4, DESCRIPTOR + 20);
    owner.record(RECORD, 0x3D, 1, 1);
    owner.record(RECORD, 0, 4, OTHER);
    owner.record(OTHER, 0x0C, 4, BANK);
    owner.record(OTHER, 0x44, 4, DESCRIPTOR);
    owner.record(OTHER, 0x1C, 4, 8);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
}

#[test]
fn find_51eb0_requires_active_record_and_can_return_zero() {
    let mut owner = Owner::new();
    owner.direct(0);
    owner.record(RECORD, 0x1C, 4, 0);
    owner.record(RECORD, 0x3D, 1, 1);
    assert_eq!(sound_native_status::query_52dc0(&mut owner, 0).unwrap(), 0);
    assert!(owner.writes.is_empty());
}

#[test]
fn foreign_links_and_cycles_are_typed_instead_of_read_as_ram() {
    let mut owner = Owner::new();
    owner.direct(0);
    owner.record(RECORD, 0x44, 4, DESCRIPTOR + 20);
    owner.record(RECORD, 0x3D, 1, 2);
    owner.record(RECORD, 0, 4, 0xDEAD_0000);
    let error = sound_native_status::query_52dc0(&mut owner, 0).unwrap_err();
    assert_eq!(source_pc(&error), 0x51EC0);

    let mut owner = Owner::new();
    owner.direct(0);
    owner.record(RECORD, 0x44, 4, DESCRIPTOR + 20);
    owner.record(RECORD, 0x3D, 1, 0);
    owner.record(RECORD, 0, 4, RECORD);
    owner.counts.insert(DRIVER, 1);
    assert!(matches!(
        sound_native_status::query_52dc0(&mut owner, 0),
        Err(Error::ListCycle {
            pc: 0x51F0C,
            records: 1,
            ..
        })
    ));
}

#[test]
fn missing_inputs_keep_their_actual_source_anchors() {
    for (pc, setup) in [(0x51F54, 0), (0x51F68, 1), (0x51F98, 2), (0x52038, 3)] {
        let mut owner = Owner::new();
        match setup {
            0 => {}
            1 => {
                owner.request_words.insert(0, 1);
            }
            2 => {
                owner.request_words.insert(0, 1);
                owner.drivers.insert((DRIVER, 0x4C), 0);
                owner.request_words.insert(4, HEADER);
                owner.request_halves.insert(0x0C, 0);
            }
            _ => {
                owner.request_words.insert(0, 0);
            }
        }
        let error = sound_native_status::query_52dc0(&mut owner, 0).unwrap_err();
        assert_eq!(source_pc(&error), pc, "setup {setup}");
    }
}
