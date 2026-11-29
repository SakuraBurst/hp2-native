use hp2_potter_actors::startup_archive_read as reader;
use hp2_potter_actors::{ActorError, engine_globals::Globals};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Pause,
    Position(u32, u32),
    Start(u32, u32),
    Poll(u32),
}
#[derive(Clone)]
struct Owner {
    bytes: Globals,
    events: Vec<Event>,
    fail: Option<usize>,
    ready_on_poll: bool,
}
impl Owner {
    fn new(remaining: u32) -> Self {
        let mut bytes = Globals::new();
        for (address, value) in [
            (0x7DD60, remaining),
            (0x7DD64, 4),
            (0x7DD68, 10),
            (0x7DD6C, 0),
            (0x7DD70, 0),
            (0x7DD74, 0),
            (0x7DD7C, 0),
            (0x7DD8C, 0),
            (0x7DD90, 1),
            (0x7CADC, 0x1000),
        ] {
            bytes.insert(address, value);
        }
        for i in 0..4 {
            bytes.write(0, 0x1800 - remaining + i, 1, i + 1).unwrap();
        }
        Self {
            bytes,
            events: Vec::new(),
            fail: None,
            ready_on_poll: false,
        }
    }
    fn event(&mut self, event: Event) -> Result<(), ActorError> {
        if self.fail == Some(self.events.len()) {
            return Err(ActorError::Range("injected".into()));
        }
        self.events.push(event);
        Ok(())
    }
}
impl reader::Owner for Owner {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.event(Event::Read(pc, a, 1))?;
        self.bytes.read(pc, a, 1).map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, a: u32) -> Result<u32, ActorError> {
        self.event(Event::Read(pc, a, 4))?;
        self.bytes.read(pc, a, 4)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.event(Event::Write(pc, a, w, v))?;
        self.bytes.write(pc, a, w, v)
    }
    fn complete9_null(&mut self) -> Result<u32, ActorError> {
        self.event(Event::Pause)?;
        Ok(1)
    }
    fn int_to_pos(&mut self, s: u32, d: u32) -> Result<(), ActorError> {
        self.event(Event::Position(s, d))
    }
    fn complete6(&mut self, p: u32, r: u32) -> Result<u32, ActorError> {
        self.event(Event::Start(p, r))?;
        self.ready_on_poll = true;
        Ok(1)
    }
    fn wait_poll(&mut self, pc: u32) -> Result<(), ActorError> {
        self.event(Event::Poll(pc))?;
        if self.ready_on_poll {
            self.bytes.insert(0x7DD90, 1);
            self.ready_on_poll = false;
        }
        Ok(())
    }
}

#[test]
fn partial_read_uses_remaining_at_10d1c_and_only_decrements_after_the_copy() {
    let mut owner = Owner::new(4);
    // The buffered path does not consult restart at all.
    owner.bytes.remove(&0x7DD8C);
    reader::execute(&mut owner, 0x2000, 2, 30).unwrap();
    assert_eq!(
        owner.events.first(),
        Some(&Event::Read(0x10D1C, 0x7DD60, 4))
    );
    assert_eq!(owner.bytes.read(0, 0x2000, 2).unwrap(), 0x0201);
    assert_eq!(owner.bytes.read(0, 0x7DD60, 4).unwrap(), 2);
    assert_eq!(
        owner.events.last(),
        Some(&Event::Write(0x10E44, 0x7DD60, 4, 2))
    );
}

#[test]
fn full_read_preserves_both_interleave_thresholds_and_live_reload() {
    for (selector, index, expected) in [(0, 6, 12), (1, 2, 12), (1, 1, 11)] {
        let mut owner = Owner::new(4);
        owner.bytes.insert(0x7DD70, 1);
        owner.bytes.insert(0x7DD74, selector);
        owner.bytes.insert(0x7DD6C, index);
        reader::execute(&mut owner, 0x2000, 4, 30).unwrap();
        assert_eq!(owner.bytes.read(0, 0x2000, 4).unwrap(), 0x04030201);
        assert_eq!(owner.bytes.read(0, 0x7DD68, 4).unwrap(), expected);
        assert_eq!(owner.bytes.read(0, 0x7DD7C, 4).unwrap(), 1);
        assert_eq!(owner.bytes.read(0, 0x7DD60, 4).unwrap(), 0);
        assert_eq!(
            owner
                .events
                .iter()
                .filter(|e| **e == Event::Read(0x10E84, 0x7DD60, 4))
                .count(),
            4
        );
    }
}

#[test]
fn restart_wait_uses_real_calls_and_consumes_only_ready_sector() {
    let mut owner = Owner::new(4);
    owner.bytes.insert(0x7DD60, 0);
    owner.bytes.insert(0x7DD8C, 1);
    owner.bytes.insert(0x7DD90, 0);
    reader::execute(&mut owner, 0x2000, 2, 60).unwrap();
    assert_eq!(
        owner.events.iter().filter(|e| **e == Event::Pause).count(),
        1
    );
    assert!(owner.events.contains(&Event::Position(10, 0x7DD20)));
    assert!(owner.events.contains(&Event::Start(0x7DD20, 0x7DD58)));
    assert_eq!(owner.bytes.read(0, 0x2000, 2).unwrap(), 0x0201);
    assert_eq!(owner.bytes.read(0, 0x7DD64, 4).unwrap(), 0x800);
}

#[test]
fn all_failure_sites_keep_completed_prefix_and_zero_read_needs_nothing() {
    let initial = Owner::new(4);
    let mut success = initial.clone();
    reader::execute(&mut success, 0x2000, 4, 30).unwrap();
    for fail in 0..success.events.len() {
        let mut owner = initial.clone();
        owner.fail = Some(fail);
        assert!(reader::execute(&mut owner, 0x2000, 4, 30).is_err());
        assert_eq!(owner.events, success.events[..fail]);
    }
    let mut empty = Owner {
        bytes: Globals::new(),
        events: Vec::new(),
        fail: None,
        ready_on_poll: false,
    };
    reader::execute(&mut empty, 0, 0, 0).unwrap();
    assert!(empty.events.is_empty());
}

#[test]
fn position_is_the_original_wrapping_addition() {
    let mut owner = Owner::new(4);
    owner.bytes.insert(0x7DD68, u32::MAX);
    assert_eq!(
        reader::position(&mut owner).unwrap(),
        u32::MAX.wrapping_shl(11).wrapping_add(4)
    );
}

#[test]
fn destination_alias_changes_the_full_sector_loop_limit_before_the_next_byte() {
    let mut owner = Owner::new(4);
    let error = reader::execute(&mut owner, 0x7DD60, 4, 2).unwrap_err();
    // First source byte is1, changing live remaining4→1. The source therefore completes this
    // sector after ONE byte, reduces len4→3, then hits the explicit bound at the next outer loop.
    assert!(error.to_string().contains("0x10d1c"));
    assert_eq!(
        owner
            .events
            .iter()
            .filter(|e| matches!(e, Event::Write(0x10E80, _, 1, _)))
            .count(),
        1
    );
    assert_eq!(owner.bytes.read(0, 0x7DD68, 4).unwrap(), 11);
    assert_eq!(owner.bytes.read(0, 0x7DD7C, 4).unwrap(), 1);
    assert_eq!(
        owner.events.last(),
        Some(&Event::Write(0x10EF8, 0x7DD7C, 4, 1))
    );
}

/// A finite file delivered through the source's sixteen-sector ring, without per-byte logs.
struct StreamOwner {
    globals: Globals,
    source: Vec<u8>,
    destination: Vec<u8>,
    cursor: usize,
}
impl StreamOwner {
    fn new(len: usize) -> Self {
        let mut globals = Globals::new();
        for (address, value) in [
            (0x7DD60, 0),
            (0x7DD64, 0x800),
            (0x7DD68, 0),
            (0x7DD6C, 0),
            (0x7DD70, 0),
            (0x7DD74, 0),
            (0x7DD7C, 0),
            (0x7DD8C, 0),
            (0x7DD90, 0),
        ] {
            globals.insert(address, value);
        }
        for index in 0..16 {
            globals.insert(0x7CADC + index * 4, 0x100000 + index * 0x800);
        }
        Self {
            globals,
            source: (0..len).map(|i| ((i * 17) ^ (i >> 8)) as u8).collect(),
            destination: vec![0; len],
            cursor: 0,
        }
    }
}
impl reader::Owner for StreamOwner {
    fn read8(&mut self, _pc: u32, address: u32) -> Result<u8, ActorError> {
        let index = self.globals.read(0, 0x7DD7C, 4)?;
        assert_eq!(
            address,
            0x100000 + index * 0x800 + (self.cursor % 0x800) as u32
        );
        let value = self.source[self.cursor];
        self.cursor += 1;
        Ok(value)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.globals.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if address >= 0x200000 {
            assert_eq!(width, 1);
            self.destination[(address - 0x200000) as usize] = value as u8;
            Ok(())
        } else {
            self.globals.write(pc, address, width, value)
        }
    }
    fn complete9_null(&mut self) -> Result<u32, ActorError> {
        Ok(1)
    }
    fn int_to_pos(&mut self, _: u32, _: u32) -> Result<(), ActorError> {
        Ok(())
    }
    fn complete6(&mut self, _: u32, _: u32) -> Result<u32, ActorError> {
        Ok(1)
    }
    fn wait_poll(&mut self, _: u32) -> Result<(), ActorError> {
        let index = self.globals.read(0, 0x7DD7C, 4)?;
        self.globals.insert(0x7DD90, (index + 1) & 15);
        Ok(())
    }
}
#[test]
fn resource_larger_than_old_900000_byte_guard_copies_through_sector_ring() {
    // T1L5M006 DPSX is 900256 bytes; it is the next Hagrid destination in task064.
    let len = 900_256;
    let mut owner = StreamOwner::new(len);
    reader::execute(
        &mut owner,
        0x200000,
        len as u32,
        reader::CopyBudget::FromLength.for_read(len as u32).unwrap(),
    )
    .unwrap();
    assert_eq!(owner.cursor, len);
    assert_eq!(owner.destination, owner.source);
}
#[test]
fn length_derived_budget_still_rejects_endless_polling() {
    let mut owner = Owner::new(0);
    owner.bytes.insert(0x7DD90, 0); // No sector becomes ready; wait_poll cannot invent one.
    let error = reader::execute(
        &mut owner,
        0x2000,
        1,
        reader::CopyBudget::FromLength.for_read(1).unwrap(),
    )
    .unwrap_err();
    assert!(matches!(error, ActorError::Unsupported { site: None, .. }));
    assert!(
        error
            .to_string()
            .contains("startup archive read host budget exhausted"),
        "{error}"
    );
    assert!(
        owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Poll(_)))
    );
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Write(_, 0x2000, _, _)))
    );
}
