//! Focused CD completion tests using the actual first context command pool.
use std::collections::BTreeMap;

use hp2_potter_actors::sound_context_init::{
    ContextInitAccessError, ContextInitEvent, ContextInitInput, ContextInitService,
    ContextInitState, ContextStoreTarget,
};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};

use hp2_potter_actors::sound_cd_complete;

use sound_cd_complete::{
    CdCall, CdDevice, DescriptorStorage, Error, Event, Store, add_wrapping_bytes, callback_4cdb0,
    callback_4ce14, cd_pos_to_int, complete_4cf80, complete_current_4cf80,
};

const DESCRIPTOR: u32 = 0x9000;
const BUFFER: u32 = 0x8800;
const CPU: u32 = 0x10000;

struct OuterService;
impl ContextInitService for OuterService {
    type Error = &'static str;
    fn service_62a7c(&mut self, _: &ContextInitInput) -> Result<(), Self::Error> {
        Ok(())
    }
    fn service_4d5c0(
        &mut self,
        _: &mut ContextInitState,
        _: &ContextInitInput,
        _: &mut SoundInitAllocator,
        _: &mut SpuAllocator,
        _: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn context() -> ContextInitState {
    let mut state = ContextInitState::new();
    state
        .construct_with_service(
            ContextInitInput {
                existing_context: 0,
                word_00: 0,
                word_04: 1,
                word_08: 0,
                word_0c: 0,
            },
            &mut SoundInitAllocator::new(SoundAllocatorState {
                min: 0,
                max: 0x200000,
                cursor: 0x1000,
            }),
            &mut SpuAllocator::new(SpuAllocatorInput {
                guest_base: 0x7D918,
                snapshot: SpuAllocatorSnapshot {
                    min: 0,
                    max: 0,
                    cursor: 0,
                    limit: 0,
                },
            }),
            &mut OuterService,
        )
        .unwrap();
    for (offset, value) in [
        (0x18, DESCRIPTOR),
        (0x14, 7),
        (0xC, 0),
        (0x10, 0),
        (8, 0x800),
        (4, 2),
    ] {
        state
            .store_command_word(0, 0, offset, value, &mut |_| {})
            .unwrap();
    }
    let next = state.commands()[1].guest_base();
    state
        .store_context_word(0, 0x16C, next, &mut |_| {})
        .unwrap();
    state
}

fn reference_add(input: [Option<u8>; 4], delta: [u8; 4]) -> [Option<u8>; 4] {
    let unknown = input.iter().filter(|byte| byte.is_none()).count();
    assert!(unknown <= 2);
    let combinations = 1usize << (unknown * 8);
    let delta = u32::from_le_bytes(delta);
    let mut seen = [[false; 256]; 4];
    for assignment in 0..combinations {
        let mut input_word = [0u8; 4];
        let mut unknown_index = 0usize;
        for (index, byte) in input.into_iter().enumerate() {
            input_word[index] = byte.unwrap_or_else(|| {
                let value = ((assignment >> (unknown_index * 8)) & 0xFF) as u8;
                unknown_index += 1;
                value
            });
        }
        let sum = u32::from_le_bytes(input_word).wrapping_add(delta);
        for (index, byte) in sum.to_le_bytes().into_iter().enumerate() {
            seen[index][usize::from(byte)] = true;
        }
    }
    std::array::from_fn(|index| {
        let mut result = None;
        for (value, present) in seen[index].into_iter().enumerate() {
            if !present {
                continue;
            }
            if result.is_some() {
                return None;
            }
            result = Some(value as u8);
        }
        result
    })
}

#[derive(Debug)]
struct Storage {
    descriptors: BTreeMap<(u32, u32), Option<u32>>,
    buffers: BTreeMap<(u32, u32), Option<u32>>,
    cpu: BTreeMap<u32, u8>,
    fail_write_pc: Option<u32>,
}
impl Storage {
    fn new() -> Self {
        let mut storage = Self {
            descriptors: BTreeMap::new(),
            buffers: BTreeMap::new(),
            cpu: BTreeMap::new(),
            fail_write_pc: None,
        };
        for (offset, value) in [
            (0, BUFFER),
            (4, 0),
            (8, 0),
            (0xC, 0),
            (0x18, 0x4000),
            (0x24, 0x1000),
            (0x5C, 7),
            (0x60, 0x2000),
        ] {
            storage.set_descriptor(DESCRIPTOR, offset, Some(value));
        }
        for (offset, value) in [(4, 1), (0x18, 0x4000), (0x1C, CPU), (0x20, 7)] {
            storage.set_buffer(BUFFER, offset, Some(value));
        }
        storage
    }
    fn set_descriptor(&mut self, base: u32, offset: u32, value: Option<u32>) {
        self.descriptors.insert((base, offset), value);
    }
    fn set_buffer(&mut self, base: u32, offset: u32, value: Option<u32>) {
        self.buffers.insert((base, offset), value);
    }
}
impl DescriptorStorage for Storage {
    type Error = &'static str;
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        _: u32,
    ) -> Result<Option<u32>, Self::Error> {
        if descriptor != DESCRIPTOR {
            return Err("foreign descriptor");
        }
        if !matches!(offset, 0 | 4 | 8 | 0xC | 0x18 | 0x24 | 0x5C | 0x60) {
            return Err("descriptor offset out of bounds");
        }
        self.descriptors
            .get(&(descriptor, offset))
            .copied()
            .ok_or("missing actual descriptor storage")
    }
    fn store_descriptor_word(
        &mut self,
        descriptor: u32,
        offset: u32,
        pc: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        if self.fail_write_pc == Some(pc) {
            return Err("injected descriptor write failure");
        }
        if descriptor != DESCRIPTOR || !matches!(offset, 0x24 | 0x60) {
            return Err("descriptor write out of bounds");
        }
        self.set_descriptor(descriptor, offset, Some(value));
        Ok(())
    }
    fn read_descriptor_bytes(
        &self,
        descriptor: u32,
        offset: u32,
        _: u32,
    ) -> Result<[Option<u8>; 4], Self::Error> {
        if descriptor != DESCRIPTOR || offset != 0x60 {
            return Err("raw descriptor read out of bounds");
        }
        let value = self
            .descriptors
            .get(&(descriptor, offset))
            .copied()
            .ok_or("missing actual descriptor storage")?;
        Ok(match value {
            Some(value) => value.to_le_bytes().map(Some),
            None => [None; 4],
        })
    }
    fn store_descriptor_bytes(
        &mut self,
        descriptor: u32,
        offset: u32,
        pc: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), Self::Error> {
        if self.fail_write_pc == Some(pc) {
            return Err("injected descriptor write failure");
        }
        if descriptor != DESCRIPTOR || offset != 0x60 {
            return Err("raw descriptor write out of bounds");
        }
        if bytes.iter().all(Option::is_some) {
            let mut value = 0u32;
            for (index, byte) in bytes.into_iter().enumerate() {
                value |= u32::from(byte.expect("known raw byte")) << (index * 8);
            }
            self.set_descriptor(descriptor, offset, Some(value));
        } else if bytes.iter().all(Option::is_none) {
            self.set_descriptor(descriptor, offset, None);
        } else {
            return Err("partial raw descriptor is not representable");
        }
        Ok(())
    }
    fn buffer_word(&self, buffer: u32, offset: u32, _: u32) -> Result<Option<u32>, Self::Error> {
        if buffer != BUFFER {
            return Err("foreign buffer");
        }
        if !matches!(offset, 4 | 0x18 | 0x1C | 0x20) {
            return Err("buffer offset out of bounds");
        }
        self.buffers
            .get(&(buffer, offset))
            .copied()
            .ok_or("missing actual buffer storage")
    }
    fn read_cpu(&self, address: u32, _: u32, output: &mut [u8]) -> Result<bool, Self::Error> {
        let end = address
            .checked_add(u32::try_from(output.len()).map_err(|_| "CPU span too large")?)
            .ok_or("CPU span overflow")?;
        if address < CPU || end > CPU + 0x4000 {
            return Err("CPU read out of bounds");
        }
        for (index, output) in output.iter_mut().enumerate() {
            let address = address
                .checked_add(u32::try_from(index).map_err(|_| "CPU index too large")?)
                .ok_or("CPU address overflow")?;
            let Some(value) = self.cpu.get(&address) else {
                return Ok(false);
            };
            *output = *value;
        }
        Ok(true)
    }
    fn write_cpu(&mut self, address: u32, pc: u32, input: &[u8]) -> Result<(), Self::Error> {
        if self.fail_write_pc == Some(pc) {
            return Err("injected CPU write failure");
        }
        let end = address
            .checked_add(u32::try_from(input.len()).map_err(|_| "CPU span too large")?)
            .ok_or("CPU span overflow")?;
        if address < CPU || end > CPU + 0x4000 {
            return Err("CPU write out of bounds");
        }
        for (index, value) in input.iter().enumerate() {
            let address = address
                .checked_add(u32::try_from(index).map_err(|_| "CPU index too large")?)
                .ok_or("CPU address overflow")?;
            self.cpu.insert(address, *value);
        }
        Ok(())
    }
}

#[derive(Debug)]
struct Device {
    header: [u8; 3],
    header_bytes: usize,
    fail_at: Option<u32>,
    offset_after_sector: Option<u32>,
    calls: Vec<(u32, CdCall)>,
}
impl CdDevice<Storage> for Device {
    type Error = &'static str;
    fn call(
        &mut self,
        pc: u32,
        call: CdCall,
        context: &mut ContextInitState,
        storage: &mut Storage,
        _: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        self.calls.push((pc, call));
        if self.fail_at == Some(pc) {
            return Err("injected device failure");
        }
        if let CdCall::Call61A4C { destination, words } = call {
            match words {
                3 => storage.write_cpu(destination, pc, &self.header[..self.header_bytes])?,
                0x200 => storage.write_cpu(destination, pc, &[0x5A; 0x800])?,
                _ => return Err("unexpected sector word count"),
            }
        }
        if pc == 0x4D048
            && let Some(offset) = self.offset_after_sector
        {
            context
                .store_command_word(0, 0, 0x10, offset, &mut |_| {})
                .unwrap();
        }
        Ok(())
    }
}

struct Fixture {
    context: ContextInitState,
    storage: Storage,
    device: Device,
    events: Vec<Event>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            context: context(),
            storage: Storage::new(),
            device: Device {
                header: [0, 2, 0],
                header_bytes: 3,
                fail_at: None,
                offset_after_sector: None,
                calls: Vec::new(),
            },
            events: Vec::new(),
        }
    }
    fn complete(&mut self) -> Result<(), Error<&'static str, &'static str>> {
        let mut events = std::mem::take(&mut self.events);
        let result = complete_4cf80(
            &mut self.context,
            0,
            &mut self.storage,
            &mut self.device,
            &mut |event| events.push(event),
        );
        self.events = events;
        result
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Device(u32, CdCall),
    Context(u32, u32, u32),
    Command(usize, u32, u32, u32),
    Descriptor(Store),
    Cpu(Store),
}
fn rows(events: &[Event]) -> Vec<Row> {
    events
        .iter()
        .map(|event| match event {
            Event::Device { pc, call } => Row::Device(*pc, *call),
            Event::Descriptor(store) => Row::Descriptor(*store),
            Event::Cpu(store) => Row::Cpu(*store),
            Event::Context(ContextInitEvent::Store(store)) => match store.target {
                ContextStoreTarget::Context { offset } => {
                    Row::Context(store.pc, offset, store.value)
                }
                ContextStoreTarget::Command { index, offset } => {
                    Row::Command(index, store.pc, offset, store.value)
                }
                ContextStoreTarget::GlobalContext => panic!("unexpected global store"),
            },
            _ => panic!("unexpected context event"),
        })
        .collect()
}
fn read(destination: u32, words: u32) -> Row {
    Row::Device(
        if words == 3 { 0x4CFF0 } else { 0x4D048 },
        CdCall::Call61A4C { destination, words },
    )
}
fn descriptor(pc: u32, offset: u32, value: u32) -> Row {
    Row::Descriptor(Store {
        pc,
        address: DESCRIPTOR + offset,
        width: 4,
        value,
    })
}
fn cpu(address: u32, pc: u32, value: u8) -> Row {
    Row::Cpu(Store {
        pc,
        address,
        width: 1,
        value: u32::from(value),
    })
}

#[test]
fn matching_sector_uses_actual_cpu_storage_and_empty_tail_prefix() {
    let mut f = Fixture::new();
    f.complete().unwrap();
    let next = f.context.commands()[1].guest_base();
    assert_eq!(
        rows(&f.events),
        [
            read(CPU, 3),
            read(CPU, 0x200),
            Row::Command(0, 0x4D058, 0xC, 1),
            Row::Command(0, 0x4D060, 0x10, 0x800),
            Row::Command(0, 0x4D088, 8, 0),
            descriptor(0x4D098, 0x24, 0x1800),
            descriptor(0x4D0AC, 0x60, 0x2800),
            Row::Command(0, 0x4D154, 4, 0),
            Row::Context(0x4D168, 0x168, next),
            Row::Device(0x4D164, CdCall::Call60Ddc { callback: 0 }),
            Row::Context(0x4D180, 0xD4, 0),
            Row::Device(0x4D194, CdCall::Call627F8 { command: 9 }),
            Row::Context(0x4D1A4, 0xCC, 0),
        ]
    );
    assert_eq!(f.storage.cpu.get(&CPU), Some(&0x5A));
    assert_eq!(f.storage.cpu.get(&(CPU + 0x7FF)), Some(&0x5A));
    assert_eq!(f.context.command_word(0, 0xC).unwrap(), Some(1));
    assert_eq!(f.context.command_word(0, 0x10).unwrap(), Some(0x800));
    assert_eq!(f.context.command_word(0, 4).unwrap(), Some(0));
    assert_eq!(f.context.context_word(0x168).unwrap(), Some(next));
}

#[test]
fn addition_matches_independent_enumeration_and_carry_proof() {
    let delta = [0, 8, 0, 0];
    for word in [0x1234_5678u32, 0xFFFF_F8FF] {
        let input = word.to_le_bytes().map(Some);
        assert_eq!(
            add_wrapping_bytes(input, delta),
            reference_add(input, delta)
        );
        assert!(add_wrapping_bytes(input, delta).iter().all(Option::is_some));
    }
    for unknown_index in 0..4 {
        let mut input = 0x12FF_34F8u32.to_le_bytes().map(Some);
        input[unknown_index] = None;
        assert_eq!(
            add_wrapping_bytes(input, delta),
            reference_add(input, delta)
        );
    }
    for unknown_indices in [[0, 1], [1, 2], [2, 3], [0, 3]] {
        let mut input = 0x12FF_34F8u32.to_le_bytes().map(Some);
        for index in unknown_indices {
            input[index] = None;
        }
        assert_eq!(
            add_wrapping_bytes(input, delta),
            reference_add(input, delta)
        );
    }
    assert_eq!(add_wrapping_bytes([None; 4], delta), [None; 4]);

    let carry = [None, Some(0xF8), Some(0xFF), Some(0xFF)];
    assert_eq!(
        add_wrapping_bytes(carry, delta),
        [None, Some(0), Some(0), Some(0)]
    );
    assert_eq!(
        add_wrapping_bytes(carry, delta),
        reference_add(carry, delta)
    );
    let no_carry = [None, Some(0), Some(0), Some(0)];
    assert_eq!(
        add_wrapping_bytes(no_carry, [1, 0, 0, 0]),
        [None, None, Some(0), Some(0)]
    );
}

#[test]
fn opaque_counter_additions_repeat_without_a_numeric_value() {
    let mut f = Fixture::new();
    f.storage.set_descriptor(DESCRIPTOR, 0x60, None);
    for _ in 0..2 {
        f.context
            .store_command_word(0, 0, 0x0C, 0, &mut |_| {})
            .unwrap();
        f.context
            .store_command_word(0, 0, 8, 0x800, &mut |_| {})
            .unwrap();
        f.context
            .store_command_word(0, 0, 0x10, 0, &mut |_| {})
            .unwrap();
        f.complete().unwrap();
    }
    let counters: Vec<_> = f
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Counter(store) => Some(*store),
            _ => None,
        })
        .collect();
    assert_eq!(counters.len(), 2);
    for store in counters {
        assert_eq!(store.read_pc, 0x4D09C);
        assert_eq!(store.store_pc, 0x4D0AC);
        assert_eq!(store.address, DESCRIPTOR + 0x60);
        assert_eq!(store.width, 4);
        assert_eq!(store.delta, 0x800);
        assert_eq!(store.before, [None; 4]);
        assert_eq!(store.after, [None; 4]);
    }
    assert_eq!(
        f.storage
            .read_descriptor_bytes(DESCRIPTOR, 0x60, 0)
            .unwrap(),
        [None; 4]
    );
}

#[test]
fn known_counter_wrap_preserves_legacy_descriptor_event() {
    let mut f = Fixture::new();
    f.storage
        .set_descriptor(DESCRIPTOR, 0x60, Some(0xFFFF_F800));
    f.complete().unwrap();
    assert!(rows(&f.events).contains(&descriptor(0x4D0AC, 0x60, 0)));
    assert!(
        !f.events
            .iter()
            .any(|event| matches!(event, Event::Counter(_)))
    );
    assert_eq!(
        f.storage
            .read_descriptor_bytes(DESCRIPTOR, 0x60, 0)
            .unwrap(),
        [Some(0), Some(0), Some(0), Some(0)]
    );
}

#[test]
fn numeric_control_still_fails_after_completed_opaque_addition() {
    let mut f = Fixture::new();
    f.storage.set_descriptor(DESCRIPTOR, 0x60, None);
    f.storage.set_descriptor(DESCRIPTOR, 8, Some(1));
    f.storage.set_descriptor(DESCRIPTOR, 0xC, Some(1));
    f.storage.set_buffer(BUFFER, 0x18, Some(0x800));
    let error = f.complete().unwrap_err();
    assert!(matches!(
        error,
        Error::MissingDescriptor {
            pc: 0x4D0EC,
            offset: 0x60,
            ..
        }
    ));
    assert_eq!(f.context.command_word(0, 0x10).unwrap(), Some(0));
    assert_eq!(
        f.events
            .iter()
            .filter(|event| matches!(event, Event::Counter(_)))
            .count(),
        1
    );
    assert!(
        !f.events
            .iter()
            .any(|event| { matches!(event, Event::Cpu(store) if store.pc == 0x4D118) })
    );
}

#[test]
fn circular_wrap_and_two_channels_write_exact_flag_addresses() {
    let mut f = Fixture::new();
    f.storage.set_buffer(BUFFER, 0x18, Some(0x800));
    f.storage.set_descriptor(DESCRIPTOR, 8, Some(1));
    f.storage.set_descriptor(DESCRIPTOR, 0xC, Some(2));
    f.storage.set_descriptor(DESCRIPTOR, 0x18, Some(0x2800));
    f.context
        .store_command_word(0, 0, 8, 0x1000, &mut |_| {})
        .unwrap();
    f.complete().unwrap();
    let event_rows = rows(&f.events);
    assert!(event_rows.contains(&Row::Command(0, 0x4D078, 0x10, 0)));
    assert!(event_rows.contains(&cpu(CPU + 1, 0x4D0D8, 6)));
    assert!(event_rows.contains(&cpu(CPU + 0x401, 0x4D0D8, 6)));
    assert!(event_rows.contains(&cpu(CPU + 0x7F1, 0x4D118, 3)));
    assert!(event_rows.contains(&cpu(CPU + 0x3F1, 0x4D118, 3)));
    assert_eq!(f.storage.cpu.get(&(CPU + 1)), Some(&6));
    assert_eq!(f.storage.cpu.get(&(CPU + 0x401)), Some(&6));
    assert_eq!(f.storage.cpu.get(&(CPU + 0x7F1)), Some(&3));
    assert_eq!(f.storage.cpu.get(&(CPU + 0x3F1)), Some(&3));
    assert_eq!(f.context.command_word(0, 8).unwrap(), Some(0x800));
    assert_eq!(f.context.context_word(0xCC).unwrap(), Some(0));
    assert!(!event_rows.iter().any(|row| matches!(
        row,
        Row::Device(_, CdCall::Call60Ddc { .. } | CdCall::Call627F8 { .. })
    )));
}

#[test]
fn wrap_flag_three_respects_limit_and_second_descriptor_flag() {
    for (limit, flags, expect_store) in [(0x2801, 1, true), (0x2800, 3, false)] {
        let mut f = Fixture::new();
        f.storage.set_buffer(BUFFER, 0x18, Some(0x800));
        f.storage.set_descriptor(DESCRIPTOR, 8, Some(flags));
        f.storage.set_descriptor(DESCRIPTOR, 0xC, Some(1));
        f.storage.set_descriptor(DESCRIPTOR, 0x18, Some(limit));
        f.complete().unwrap();
        assert_eq!(
            rows(&f.events).contains(&cpu(CPU + 0x7F1, 0x4D118, 3)),
            expect_store
        );
    }
}

#[test]
fn mismatch_first_three_keep_state_and_fourth_resets_after_increment() {
    for old in [0, 1, 2, 3, u32::MAX] {
        let mut f = Fixture::new();
        f.device.header = [0, 2, 1];
        f.context
            .store_context_word(0, 0xCC, old, &mut |_| {})
            .unwrap();
        f.complete().unwrap();
        let next = old.wrapping_add(1);
        let mut expected = vec![read(CPU, 3), Row::Context(0x4D028, 0xCC, next)];
        if old < 3 {
            assert_eq!(f.context.context_word(0xCC).unwrap(), Some(next));
            assert_eq!(f.context.context_word(0xC8).unwrap(), Some(0));
        } else {
            expected.extend([
                Row::Device(0x4D02C, CdCall::Call60Ddc { callback: 0 }),
                Row::Context(0x4D03C, 0xCC, 0),
                Row::Context(0x4D044, 0xC8, 2),
            ]);
            assert_eq!(f.context.context_word(0xC8).unwrap(), Some(2));
            assert_eq!(f.context.context_word(0xCC).unwrap(), Some(0));
        }
        assert_eq!(rows(&f.events), expected);
        assert_eq!(f.device.calls.len(), if old < 3 { 1 } else { 2 });
    }
}

#[test]
fn null_buffer_inactive_and_stale_skip_without_sector_read() {
    for branch in 0..3 {
        let mut f = Fixture::new();
        match branch {
            0 => f.storage.set_descriptor(DESCRIPTOR, 0, Some(0)),
            1 => f.storage.set_buffer(BUFFER, 4, Some(0)),
            _ => f.storage.set_descriptor(DESCRIPTOR, 0x5C, Some(8)),
        }
        f.complete().unwrap();
        assert!(
            !f.device
                .calls
                .iter()
                .any(|(_, call)| matches!(call, CdCall::Call61A4C { .. }))
        );
        assert_eq!(f.context.command_word(0, 8).unwrap(), Some(0));
        assert_eq!(f.context.command_word(0, 4).unwrap(), Some(0));
        assert_eq!(rows(&f.events)[0], Row::Command(0, 0x4D13C, 8, 0));
    }
}

#[test]
fn skip_helper_clears_stale_busy_link_in_actual_circular_first_pool() {
    let mut f = Fixture::new();
    let second = DESCRIPTOR;
    f.context
        .store_command_word(0, 1, 4, 2, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x18, second, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x14, 8, &mut |_| {})
        .unwrap();
    let third = f.context.commands()[2].guest_base();
    f.context
        .store_context_word(0, 0x16C, third, &mut |_| {})
        .unwrap();
    f.complete().unwrap();
    assert_eq!(f.context.command_word(1, 4).unwrap(), Some(0));
    assert_eq!(f.context.context_word(0x168).unwrap(), Some(third));
    assert!(rows(&f.events).contains(&Row::Command(1, 0x4C818, 4, 0)));
}

#[test]
fn skip_helper_accepts_busy_null_descriptor_without_clearing_it() {
    let mut f = Fixture::new();
    f.context
        .store_command_word(0, 1, 4, 2, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x18, 0, &mut |_| {})
        .unwrap();
    f.context
        .store_context_word(0, 0x16C, 0, &mut |_| {})
        .unwrap();
    f.complete().unwrap();
    assert_eq!(f.context.command_word(1, 4).unwrap(), Some(2));
    assert_eq!(f.context.context_word(0xC8).unwrap(), Some(6));
    assert!(!rows(&f.events).contains(&Row::Command(1, 0x4C818, 4, 0)));
}

#[test]
fn remaining_bytes_and_valid_busy_next_avoid_empty_tail_call() {
    let mut f = Fixture::new();
    f.context
        .store_command_word(0, 0, 8, 0x1000, &mut |_| {})
        .unwrap();
    f.complete().unwrap();
    assert!(
        !f.device
            .calls
            .iter()
            .any(|(_, call)| matches!(call, CdCall::Call60Ddc { .. } | CdCall::Call627F8 { .. }))
    );
    assert_eq!(f.context.context_word(0xCC).unwrap(), Some(0));

    let mut next = Fixture::new();
    next.context
        .store_command_word(0, 1, 4, 2, &mut |_| {})
        .unwrap();
    next.context
        .store_command_word(0, 1, 0x18, DESCRIPTOR, &mut |_| {})
        .unwrap();
    next.context
        .store_command_word(0, 1, 0x14, 7, &mut |_| {})
        .unwrap();
    next.context
        .store_context_word(0, 0x16C, 0, &mut |_| {})
        .unwrap();
    next.complete().unwrap();
    assert_eq!(next.context.command_word(1, 4).unwrap(), Some(2));
    assert_eq!(next.context.context_word(0xC8).unwrap(), Some(6));
    assert!(
        !next
            .device
            .calls
            .iter()
            .any(|(_, call)| matches!(call, CdCall::Call627F8 { .. }))
    );
}

#[test]
fn unknown_misaligned_and_foreign_storage_are_not_fabricated_zero() {
    let mut missing = Fixture::new();
    missing.storage.set_descriptor(DESCRIPTOR, 0x5C, None);
    assert!(matches!(
        missing.complete(),
        Err(Error::MissingDescriptor {
            pc: 0x4CFCC,
            offset: 0x5C,
            ..
        })
    ));
    assert!(missing.events.is_empty());

    let mut missing_buffer = Fixture::new();
    missing_buffer.storage.set_buffer(BUFFER, 0x1C, None);
    assert!(matches!(
        missing_buffer.complete(),
        Err(Error::MissingBuffer {
            pc: 0x4CFE0,
            offset: 0x1C,
            ..
        })
    ));
    assert!(missing_buffer.events.is_empty());

    let mut unknown_cpu = Fixture::new();
    unknown_cpu.device.header_bytes = 2;
    assert!(matches!(
        unknown_cpu.complete(),
        Err(Error::MissingCpu { pc: 0x62580, address, width: 1 }) if address == CPU + 2
    ));
    assert_eq!(unknown_cpu.device.calls.len(), 1);

    let mut misaligned = Fixture::new();
    misaligned
        .context
        .store_command_word(0, 0, 0x18, DESCRIPTOR + 1, &mut |_| {})
        .unwrap();
    assert!(matches!(
        misaligned.complete(),
        Err(Error::Misaligned { pc: 0x4CFA8, address, width: 4 }) if address == DESCRIPTOR + 1
    ));

    let mut foreign = Fixture::new();
    foreign
        .context
        .store_command_word(0, 0, 0x18, 0xA000, &mut |_| {})
        .unwrap();
    assert!(matches!(
        foreign.complete(),
        Err(Error::Storage {
            pc: 0x4CFA8,
            source: "foreign descriptor"
        })
    ));

    let mut null = Fixture::new();
    null.context
        .store_command_word(0, 0, 0x18, 0, &mut |_| {})
        .unwrap();
    assert!(matches!(
        null.complete(),
        Err(Error::NullDescriptor { pc: 0x4CFA8 })
    ));
}

#[test]
fn first_pool_owner_is_checked_for_direct_and_current_entry() {
    let mut direct = Fixture::new();
    let error = complete_4cf80(
        &mut direct.context,
        64,
        &mut direct.storage,
        &mut direct.device,
        &mut |event| direct.events.push(event),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        Error::Command {
            pc: 0x4CFA0,
            source: ContextInitAccessError::InvalidCommandIndex { index: 64 },
        }
    ));
    assert!(direct.events.is_empty());

    let mut current = Fixture::new();
    current
        .context
        .store_context_word(0, 0x168, 0xDEAD, &mut |_| {})
        .unwrap();
    let error = complete_current_4cf80(
        &mut current.context,
        &mut current.storage,
        &mut current.device,
        &mut |event| current.events.push(event),
    )
    .unwrap_err();
    assert!(matches!(error, Error::Command { pc: 0x4CDD0, .. }));
    assert!(current.events.is_empty());
}

#[test]
fn device_failures_preserve_matching_mismatch_and_delay_slot_prefixes() {
    let mut sector = Fixture::new();
    sector.device.fail_at = Some(0x4D048);
    assert!(matches!(
        sector.complete(),
        Err(Error::Device { pc: 0x4D048, .. })
    ));
    assert_eq!(rows(&sector.events), [read(CPU, 3), read(CPU, 0x200)]);
    assert_eq!(sector.context.command_word(0, 0xC).unwrap(), Some(0));

    let mut mismatch = Fixture::new();
    mismatch.device.header = [0, 2, 1];
    mismatch.device.fail_at = Some(0x4D02C);
    mismatch
        .context
        .store_context_word(0, 0xCC, 3, &mut |_| {})
        .unwrap();
    assert!(matches!(
        mismatch.complete(),
        Err(Error::Device { pc: 0x4D02C, .. })
    ));
    assert_eq!(mismatch.context.context_word(0xCC).unwrap(), Some(4));
    assert_eq!(mismatch.context.context_word(0xC8).unwrap(), Some(0));

    let mut reset = Fixture::new();
    reset.device.fail_at = Some(0x4D164);
    assert!(matches!(
        reset.complete(),
        Err(Error::Device { pc: 0x4D164, .. })
    ));
    let next = reset.context.commands()[1].guest_base();
    assert_eq!(reset.context.context_word(0x168).unwrap(), Some(next));
    assert_eq!(reset.context.command_word(0, 4).unwrap(), Some(0));
    assert_eq!(reset.context.context_word(0xCC).unwrap(), Some(0));
}

#[test]
fn descriptor_and_cpu_failures_preserve_completed_store_order() {
    let mut descriptor_failure = Fixture::new();
    descriptor_failure
        .storage
        .set_descriptor(DESCRIPTOR, 0x60, None);
    descriptor_failure.storage.fail_write_pc = Some(0x4D0AC);
    assert!(matches!(
        descriptor_failure.complete(),
        Err(Error::Storage { pc: 0x4D0AC, .. })
    ));
    assert_eq!(
        descriptor_failure
            .storage
            .descriptor_word(DESCRIPTOR, 0x24, 0)
            .unwrap(),
        Some(0x1800)
    );
    assert_eq!(
        descriptor_failure
            .storage
            .read_descriptor_bytes(DESCRIPTOR, 0x60, 0)
            .unwrap(),
        [None; 4]
    );
    assert!(
        !descriptor_failure
            .events
            .iter()
            .any(|event| matches!(event, Event::Counter(_)))
    );

    let mut cpu_failure = Fixture::new();
    cpu_failure.storage.set_buffer(BUFFER, 0x18, Some(0x800));
    cpu_failure.storage.set_descriptor(DESCRIPTOR, 8, Some(1));
    cpu_failure.storage.set_descriptor(DESCRIPTOR, 0xC, Some(1));
    cpu_failure
        .storage
        .set_descriptor(DESCRIPTOR, 0x18, Some(0x2800));
    cpu_failure.storage.fail_write_pc = Some(0x4D118);
    assert!(matches!(
        cpu_failure.complete(),
        Err(Error::Storage { pc: 0x4D118, .. })
    ));
    assert_eq!(cpu_failure.storage.cpu.get(&(CPU + 1)), Some(&6));
    assert_eq!(cpu_failure.storage.cpu.get(&(CPU + 0x7F1)), Some(&0x5A));
}

#[test]
fn entry_callbacks_cover_status_branches_and_current_command_owner() {
    let mut ignored = Fixture::new();
    callback_4cdb0(
        &mut ignored.context,
        0x100,
        &mut ignored.storage,
        &mut ignored.device,
        &mut |event| ignored.events.push(event),
    )
    .unwrap();
    callback_4ce14(
        &mut ignored.context,
        0x100,
        &mut ignored.storage,
        &mut ignored.device,
        &mut |event| ignored.events.push(event),
    )
    .unwrap();
    assert!(ignored.events.is_empty());

    let mut five = Fixture::new();
    callback_4cdb0(
        &mut five.context,
        5,
        &mut five.storage,
        &mut five.device,
        &mut |event| five.events.push(event),
    )
    .unwrap();
    assert_eq!(
        rows(&five.events),
        [
            Row::Device(0x4CDF0, CdCall::Call60Ddc { callback: 0 }),
            Row::Context(0x4CE00, 0xC8, 1),
        ]
    );

    let mut two = Fixture::new();
    callback_4ce14(
        &mut two.context,
        2,
        &mut two.storage,
        &mut two.device,
        &mut |event| two.events.push(event),
    )
    .unwrap();
    assert_eq!(
        rows(&two.events),
        [
            Row::Context(0x4CE38, 0xD4, 0x20),
            Row::Device(0x4CE34, CdCall::Call60B44 { callback: 0 }),
            Row::Device(0x4CE40, CdCall::Call60Ddc { callback: 0x4CDB0 }),
            Row::Device(0x4CE4C, CdCall::Call627F8 { command: 6 }),
        ]
    );

    let mut ce14_five = Fixture::new();
    callback_4ce14(
        &mut ce14_five.context,
        5,
        &mut ce14_five.storage,
        &mut ce14_five.device,
        &mut |event| ce14_five.events.push(event),
    )
    .unwrap();
    assert_eq!(
        rows(&ce14_five.events),
        [
            Row::Device(0x4CE68, CdCall::Call60B44 { callback: 0 }),
            Row::Context(0x4CE78, 0xC8, 1),
        ]
    );

    let mut current = Fixture::new();
    callback_4cdb0(
        &mut current.context,
        1,
        &mut current.storage,
        &mut current.device,
        &mut |event| current.events.push(event),
    )
    .unwrap();
    assert_eq!(current.context.command_word(0, 0xC).unwrap(), Some(1));
}

#[test]
fn pure_position_parser_preserves_wrapping_source_arithmetic() {
    assert_eq!(cd_pos_to_int([0, 2, 0]), 0);
    assert_eq!(cd_pos_to_int([0, 0, 0]), 0u32.wrapping_sub(150));
    assert_eq!(cd_pos_to_int([1, 0, 0]), 4350);
    let expected = 165u32
        .wrapping_mul(60)
        .wrapping_add(165)
        .wrapping_mul(75)
        .wrapping_add(165)
        .wrapping_sub(150);
    assert_eq!(cd_pos_to_int([0xFF; 3]), expected);
}

#[test]
fn full_sector_return_rereads_actual_command_offset_at_4d050() {
    let mut f = Fixture::new();
    f.device.offset_after_sector = Some(0x800);
    f.complete().unwrap();
    assert_eq!(f.context.command_word(0, 0x10).unwrap(), Some(0x1000));
    assert!(f.device.calls.contains(&(
        0x4D048,
        CdCall::Call61A4C {
            destination: CPU,
            words: 0x200,
        }
    )));
}

#[test]
fn raw_source_words_cover_completion_conversion_skip_and_callback_windows() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4CF80usize, 0x27BDFFD8u32),
        (0x4CF84, 0xAFB10014),
        (0x4CF88, 0x00808821),
        (0x4CF8C, 0xAFBF0024),
        (0x4CF90, 0xAFB40020),
        (0x4CF94, 0xAFB3001C),
        (0x4CF98, 0xAFB20018),
        (0x4CF9C, 0xAFB00010),
        (0x4CFA0, 0x8E300018),
        (0x4CFA4, 0x00000000),
        (0x4CFA8, 0x8E130000),
        (0x4CFAC, 0x8E32000C),
        (0x4CFB0, 0x12600062),
        (0x4CFB4, 0x00000000),
        (0x4CFB8, 0x8E620004),
        (0x4CFBC, 0x00000000),
        (0x4CFC0, 0x30420001),
        (0x4CFC4, 0x1040005D),
        (0x4CFC8, 0x00000000),
        (0x4CFCC, 0x8E03005C),
        (0x4CFD0, 0x8E220014),
        (0x4CFD4, 0x00000000),
        (0x4CFD8, 0x14620058),
        (0x4CFDC, 0x24050003),
        (0x4CFE0, 0x8E63001C),
        (0x4CFE4, 0x8E220010),
        (0x4CFE8, 0x00000000),
        (0x4CFEC, 0x0062A021),
        (0x4CFF0, 0x0C018693),
        (0x4CFF4, 0x02802021),
        (0x4CFF8, 0x0C01894B),
        (0x4CFFC, 0x02802021),
        (0x4D000, 0x10520011),
        (0x4D004, 0x02802021),
        (0x4D008, 0x8F820FFC),
        (0x4D00C, 0x00000000),
        (0x4D010, 0x8C4300CC),
        (0x4D014, 0x00000000),
        (0x4D018, 0x00602021),
        (0x4D01C, 0x24630001),
        (0x4D020, 0x2C840003),
        (0x4D024, 0x14800060),
        (0x4D028, 0xAC4300CC),
        (0x4D02C, 0x0C018377),
        (0x4D030, 0x00002021),
        (0x4D034, 0x8F830FFC),
        (0x4D038, 0x24020002),
        (0x4D03C, 0xAC6000CC),
        (0x4D040, 0x0801346A),
        (0x4D044, 0xAC6200C8),
        (0x4D048, 0x0C018693),
        (0x4D04C, 0x24050200),
        (0x4D050, 0x8E270010),
        (0x4D054, 0x26520001),
        (0x4D058, 0xAE32000C),
        (0x4D05C, 0x24E20800),
        (0x4D060, 0xAE220010),
        (0x4D064, 0x8E630018),
        (0x4D068, 0x00000000),
        (0x4D06C, 0x0043102B),
        (0x4D070, 0x14400002),
        (0x4D074, 0x00000000),
        (0x4D078, 0xAE200010),
        (0x4D07C, 0x8E220008),
        (0x4D080, 0x00000000),
        (0x4D084, 0x2442F800),
        (0x4D088, 0xAE220008),
        (0x4D08C, 0x8E020024),
        (0x4D090, 0x8E030008),
        (0x4D094, 0x24420800),
        (0x4D098, 0xAE020024),
        (0x4D09C, 0x8E020060),
        (0x4D0A0, 0x30630001),
        (0x4D0A4, 0x24420800),
        (0x4D0A8, 0x10600025),
        (0x4D0AC, 0xAE020060),
        (0x4D0B0, 0x8E02000C),
        (0x4D0B4, 0x00000000),
        (0x4D0B8, 0x10400021),
        (0x4D0BC, 0x00009021),
        (0x4D0C0, 0x24080006),
        (0x4D0C4, 0x24060003),
        (0x4D0C8, 0x26850800),
        (0x4D0CC, 0x02802021),
        (0x4D0D0, 0x14E00002),
        (0x4D0D4, 0x00000000),
        (0x4D0D8, 0xA0880001),
        (0x4D0DC, 0x8E220010),
        (0x4D0E0, 0x00000000),
        (0x4D0E4, 0x1440000D),
        (0x4D0E8, 0x00000000),
        (0x4D0EC, 0x8E020060),
        (0x4D0F0, 0x8E030018),
        (0x4D0F4, 0x00000000),
        (0x4D0F8, 0x0043102B),
        (0x4D0FC, 0x14400006),
        (0x4D100, 0x00000000),
        (0x4D104, 0x8E020008),
        (0x4D108, 0x00000000),
        (0x4D10C, 0x30420002),
        (0x4D110, 0x14400002),
        (0x4D114, 0x00000000),
        (0x4D118, 0xA0A6FFF1),
        (0x4D11C, 0x24A5FC00),
        (0x4D120, 0x8E02000C),
        (0x4D124, 0x26520001),
        (0x4D128, 0x0242102B),
        (0x4D12C, 0x1440FFE8),
        (0x4D130, 0x24840400),
        (0x4D134, 0x08013450),
        (0x4D138, 0x00000000),
        (0x4D13C, 0xAE200008),
        (0x4D140, 0x8E220008),
        (0x4D144, 0x00000000),
        (0x4D148, 0x14400014),
        (0x4D14C, 0x02202021),
        (0x4D150, 0x0C0131F5),
        (0x4D154, 0xAC800004),
        (0x4D158, 0x00408821),
        (0x4D15C, 0x8F820FFC),
        (0x4D160, 0x00002021),
        (0x4D164, 0x0C018377),
        (0x4D168, 0xAC510168),
        (0x4D16C, 0x8F830FFC),
        (0x4D170, 0x00000000),
        (0x4D174, 0x8C62016C),
        (0x4D178, 0x00000000),
        (0x4D17C, 0x12220004),
        (0x4D180, 0xAC6000D4),
        (0x4D184, 0x24020006),
        (0x4D188, 0x08013467),
        (0x4D18C, 0xAC6200C8),
        (0x4D190, 0x24040009),
        (0x4D194, 0x0C0189FE),
        (0x4D198, 0x00002821),
        (0x4D19C, 0x8F820FFC),
        (0x4D1A0, 0x00000000),
        (0x4D1A4, 0xAC4000CC),
        (0x4D1A8, 0x8FBF0024),
        (0x4D1AC, 0x8FB40020),
        (0x4D1B0, 0x8FB3001C),
        (0x4D1B4, 0x8FB20018),
        (0x4D1B8, 0x8FB10014),
        (0x4D1BC, 0x8FB00010),
        (0x4D1C0, 0x03E00008),
        (0x4D1C4, 0x27BD0028),
        (0x6252C, 0x90830000),
        (0x62530, 0x90860001),
        (0x62534, 0x00032902),
        (0x62538, 0x00051080),
        (0x6253C, 0x00451021),
        (0x62540, 0x00021040),
        (0x62544, 0x3063000F),
        (0x62548, 0x00431021),
        (0x6254C, 0x00022900),
        (0x62550, 0x00A22823),
        (0x62554, 0x00052880),
        (0x62558, 0x00061902),
        (0x6255C, 0x00031080),
        (0x62560, 0x00431021),
        (0x62564, 0x00021040),
        (0x62568, 0x30C6000F),
        (0x6256C, 0x00461021),
        (0x62570, 0x00A22821),
        (0x62574, 0x00051880),
        (0x62578, 0x00651821),
        (0x6257C, 0x00031100),
        (0x62580, 0x90850002),
        (0x62584, 0x00431023),
        (0x62588, 0x00052102),
        (0x6258C, 0x00041880),
        (0x62590, 0x00641821),
        (0x62594, 0x00031840),
        (0x62598, 0x30A5000F),
        (0x6259C, 0x00651821),
        (0x625A0, 0x00431021),
        (0x625A4, 0x03E00008),
        (0x625A8, 0x2442FF6A),
        (0x4C7D4, 0x08013207),
        (0x4C7D8, 0x00000000),
        (0x4C7DC, 0x8C830018),
        (0x4C7E0, 0x00000000),
        (0x4C7E4, 0x14600003),
        (0x4C7E8, 0x00000000),
        (0x4C7EC, 0x03E00008),
        (0x4C7F0, 0x00801021),
        (0x4C7F4, 0x8C620000),
        (0x4C7F8, 0x00000000),
        (0x4C7FC, 0x10400006),
        (0x4C800, 0x00000000),
        (0x4C804, 0x8C63005C),
        (0x4C808, 0x8C820014),
        (0x4C80C, 0x00000000),
        (0x4C810, 0x1062FFF6),
        (0x4C814, 0x00000000),
        (0x4C818, 0xAC800004),
        (0x4C81C, 0x8C840000),
        (0x4C820, 0x00000000),
        (0x4C824, 0x8C820004),
        (0x4C828, 0x00000000),
        (0x4C82C, 0x1440FFEB),
        (0x4C830, 0x00801021),
        (0x4C834, 0x03E00008),
        (0x4C838, 0x00000000),
        (0x4CDB0, 0x27BDFFE8),
        (0x4CDB4, 0x308400FF),
        (0x4CDB8, 0xAFB00010),
        (0x4CDBC, 0x24100001),
        (0x4CDC0, 0x14900008),
        (0x4CDC4, 0xAFBF0014),
        (0x4CDC8, 0x8F820FFC),
        (0x4CDCC, 0x00000000),
        (0x4CDD0, 0x8C440168),
        (0x4CDD4, 0x0C0133E0),
        (0x4CDD8, 0x00000000),
        (0x4CDDC, 0x08013381),
        (0x4CDE0, 0x00000000),
        (0x4CDE4, 0x24020005),
        (0x4CDE8, 0x14820006),
        (0x4CDEC, 0x00000000),
        (0x4CDF0, 0x0C018377),
        (0x4CDF4, 0x00002021),
        (0x4CDF8, 0x8F820FFC),
        (0x4CDFC, 0x00000000),
        (0x4CE00, 0xAC5000C8),
        (0x4CE04, 0x8FBF0014),
        (0x4CE08, 0x8FB00010),
        (0x4CE0C, 0x03E00008),
        (0x4CE10, 0x27BD0018),
        (0x4CE14, 0x27BDFFE8),
        (0x4CE18, 0x308400FF),
        (0x4CE1C, 0x24020002),
        (0x4CE20, 0x1482000E),
        (0x4CE24, 0xAFBF0010),
        (0x4CE28, 0x00002021),
        (0x4CE2C, 0x8F820FFC),
        (0x4CE30, 0x24030020),
        (0x4CE34, 0x0C0182D1),
        (0x4CE38, 0xAC4300D4),
        (0x4CE3C, 0x3C040005),
        (0x4CE40, 0x0C018377),
        (0x4CE44, 0x2484CDB0),
        (0x4CE48, 0x24040006),
        (0x4CE4C, 0x0C0189FE),
        (0x4CE50, 0x00002821),
        (0x4CE54, 0x0801339F),
        (0x4CE58, 0x00000000),
        (0x4CE5C, 0x24020005),
        (0x4CE60, 0x14820006),
        (0x4CE64, 0x00000000),
        (0x4CE68, 0x0C0182D1),
        (0x4CE6C, 0x00002021),
        (0x4CE70, 0x8F830FFC),
        (0x4CE74, 0x24020001),
        (0x4CE78, 0xAC6200C8),
        (0x4CE7C, 0x8FBF0010),
        (0x4CE80, 0x00000000),
        (0x4CE84, 0x03E00008),
        (0x4CE88, 0x27BD0018),
    ];
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in expected {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "source {pc:X}"
        );
    }
    eprintln!("HP2_CD_COMPLETE_RAW anchors=259 primary=146 position=32 skip=26 callbacks=55");
}
