//! Focused background CD service tests on the actual first command pool.
use std::collections::{BTreeMap, VecDeque};

use hp2_potter_actors::sound_cd_complete::DescriptorStorage;
use hp2_potter_actors::sound_context_init::{
    ContextInitEvent, ContextInitInput, ContextInitService, ContextInitState, ContextStoreTarget,
};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_read_request::ReadDispatch;
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};

use hp2_potter_actors::sound_cd_service;

use sound_cd_service::{Event, NativeCdService, ServiceBackend, ServiceCall, ServiceError};

const DESCRIPTOR: u32 = 0x9000;
const BUFFER: u32 = 0x8800;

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
    state.store_command_word(0, 0, 4, 2, &mut |_| {}).unwrap();
    state
}

#[derive(Default)]
struct Storage {
    descriptors: BTreeMap<(u32, u32), Option<u32>>,
    fail_read_pc: Option<u32>,
}
impl DescriptorStorage for Storage {
    type Error = &'static str;
    fn descriptor_word(
        &self,
        descriptor: u32,
        offset: u32,
        pc: u32,
    ) -> Result<Option<u32>, Self::Error> {
        if self.fail_read_pc == Some(pc) {
            return Err("injected storage failure");
        }
        if descriptor != DESCRIPTOR || !matches!(offset, 0 | 0x5C) {
            return Err("foreign descriptor or out-of-bounds offset");
        }
        self.descriptors
            .get(&(descriptor, offset))
            .copied()
            .ok_or("missing actual descriptor storage")
    }
    fn store_descriptor_word(&mut self, _: u32, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("service does not store descriptors")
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
        _: u32,
        bytes: [Option<u8>; 4],
    ) -> Result<(), Self::Error> {
        if descriptor != DESCRIPTOR || offset != 0x60 {
            return Err("raw descriptor write out of bounds");
        }
        if bytes.iter().all(Option::is_some) {
            let mut value = 0u32;
            for (index, byte) in bytes.into_iter().enumerate() {
                value |= u32::from(byte.expect("known raw byte")) << (index * 8);
            }
            self.descriptors.insert((descriptor, offset), Some(value));
        } else if bytes.iter().all(Option::is_none) {
            self.descriptors.insert((descriptor, offset), None);
        } else {
            return Err("partial raw descriptor is not representable");
        }
        Ok(())
    }
    fn buffer_word(&self, buffer: u32, _: u32, _: u32) -> Result<Option<u32>, Self::Error> {
        if buffer != BUFFER {
            return Err("foreign buffer");
        }
        Ok(Some(1))
    }
    fn read_cpu(&self, _: u32, _: u32, _: &mut [u8]) -> Result<bool, Self::Error> {
        Ok(false)
    }
    fn write_cpu(&mut self, _: u32, _: u32, _: &[u8]) -> Result<(), Self::Error> {
        Err("service does not write CPU spans")
    }
}

#[derive(Default)]
struct Dispatch {
    results: VecDeque<u32>,
    calls: Vec<usize>,
    fail_call: Option<usize>,
    nested_store: bool,
}
impl ReadDispatch for Dispatch {
    type Error = &'static str;
    fn dispatch(
        &mut self,
        context: &mut ContextInitState,
        command: usize,
        observe: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        let call = self.calls.len();
        self.calls.push(command);
        if self.nested_store {
            context
                .store_context_word(0x4CF24, 0xD4, 0x40, observe)
                .unwrap();
        }
        if self.fail_call == Some(call) {
            return Err("injected dispatch failure");
        }
        Ok(self.results.pop_front().unwrap_or(0))
    }
}

#[derive(Default)]
struct Backend {
    statuses: VecDeque<u32>,
    calls: Vec<(u32, ServiceCall)>,
    fail_at: Option<u32>,
}
impl ServiceBackend for Backend {
    type Error = &'static str;
    fn call(
        &mut self,
        pc: u32,
        call: ServiceCall,
        _: &mut ContextInitState,
        _: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        self.calls.push((pc, call));
        if self.fail_at == Some(pc) {
            return Err("injected backend failure");
        }
        Ok(if call == ServiceCall::Call659Cc {
            self.statuses.pop_front().unwrap_or(0)
        } else {
            0xA5A5_1234
        })
    }
}

type TestResult = Result<(), ServiceError<&'static str, &'static str, &'static str>>;
type TestRun = (TestResult, NativeCdService<Dispatch, Backend>);

struct Fixture {
    context: ContextInitState,
    storage: Storage,
    dispatch: Dispatch,
    backend: Backend,
    events: Vec<Event>,
}
impl Fixture {
    fn new() -> Self {
        Self {
            context: context(),
            storage: Storage::default(),
            dispatch: Dispatch::default(),
            backend: Backend::default(),
            events: Vec::new(),
        }
    }
    fn run(&mut self) -> TestRun {
        let mut service = NativeCdService::new(
            std::mem::take(&mut self.dispatch),
            std::mem::take(&mut self.backend),
        );
        let mut events = std::mem::take(&mut self.events);
        let result = service.service_4cb1c(&mut self.context, &self.storage, &mut |event| {
            events.push(event)
        });
        self.events = events;
        (result, service)
    }
    fn set_status(&mut self, value: u32) {
        self.context
            .store_context_word(0, 0xC8, value, &mut |_| {})
            .unwrap();
    }
    fn set_readiness(&mut self, value: u32) {
        self.context
            .store_context_word(0, 0x90, value, &mut |_| {})
            .unwrap();
    }
    fn set_tail(&mut self, index: usize) {
        let tail = self.context.commands()[index].guest_base();
        self.context
            .store_context_word(0, 0x16C, tail, &mut |_| {})
            .unwrap();
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Row {
    Backend(u32, ServiceCall),
    Dispatch(u32, usize),
    Context(u32, u32, u32),
    Command(usize, u32, u32, u32),
}
fn rows(events: &[Event]) -> Vec<Row> {
    events
        .iter()
        .map(|event| match event {
            Event::Backend { pc, call } => Row::Backend(*pc, *call),
            Event::Dispatch { pc, command } => Row::Dispatch(*pc, *command),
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
fn command_626bc(pc: u32, command: u32) -> Row {
    Row::Backend(
        pc,
        ServiceCall::Call626Bc {
            command,
            argument_1: 0,
            argument_2: 0,
        },
    )
}

#[test]
fn zero_status_and_readiness_tail_cover_all_gates() {
    let mut disabled = Fixture::new();
    let (result, service) = disabled.run();
    result.unwrap();
    assert!(disabled.events.is_empty());
    assert!(service.dispatch().calls.is_empty());

    let mut nonempty = Fixture::new();
    nonempty.set_readiness(2);
    nonempty.set_tail(1);
    let (result, service) = nonempty.run();
    result.unwrap();
    assert!(nonempty.events.is_empty());
    assert!(service.backend().calls.is_empty());

    for (status, expect_nine) in [(0, true), (2, false)] {
        let mut ready = Fixture::new();
        ready.set_readiness(2);
        ready.backend.statuses.push_back(status);
        let (result, _) = ready.run();
        result.unwrap();
        let mut expected = vec![
            command_626bc(0x4CC2C, 1),
            Row::Backend(0x4CC34, ServiceCall::Call659Cc),
        ];
        if expect_nine {
            expected.push(command_626bc(0x4CC4C, 9));
        }
        assert_eq!(rows(&ready.events), expected);
    }
}

#[test]
fn critical_one_bit10_writes_d4_and_restores_c8_without_readiness() {
    let mut f = Fixture::new();
    f.set_status(1);
    f.set_readiness(2);
    f.backend.statuses.push_back(0x10);
    let (result, service) = f.run();
    result.unwrap();
    assert_eq!(
        rows(&f.events),
        [
            command_626bc(0x4CB58, 1),
            Row::Backend(0x4CB60, ServiceCall::Call659Cc),
            Row::Context(0x4CB7C, 0xD4, 0x10),
            Row::Context(0x4CB84, 0xC8, 1),
        ]
    );
    assert!(service.dispatch().calls.is_empty());
    let (_, backend) = service.into_parts();
    assert_eq!(backend.calls.len(), 2);
    assert_eq!(f.context.context_word(0xD4).unwrap(), Some(0x10));
    assert_eq!(f.context.context_word(0xC8).unwrap(), Some(1));
}

#[test]
fn dispatch_zero_keeps_c8_delay_and_nested_mutation_order() {
    for status in [1, 2] {
        let mut f = Fixture::new();
        f.set_status(status);
        f.dispatch.results.push_back(0);
        f.dispatch.nested_store = true;
        let (result, service) = f.run();
        result.unwrap();
        let mut expected = Vec::new();
        if status == 1 {
            expected.extend([
                command_626bc(0x4CB58, 1),
                Row::Backend(0x4CB60, ServiceCall::Call659Cc),
            ]);
        }
        expected.extend([
            Row::Context(0x4CB94, 0xC8, 0),
            Row::Dispatch(0x4CB90, 0),
            Row::Context(0x4CF24, 0xD4, 0x40),
        ]);
        assert_eq!(rows(&f.events), expected);
        assert_eq!(service.dispatch().calls, [0]);
        assert_eq!(f.context.context_word(0xC8).unwrap(), Some(0));
        assert_eq!(f.context.context_word(0xD4).unwrap(), Some(0x40));
    }
}

#[test]
fn nonzero_first_dispatch_publishes_next_even_when_it_is_tail() {
    let mut f = Fixture::new();
    f.set_status(2);
    f.dispatch.results.push_back(u32::MAX);
    f.set_tail(1);
    let (result, service) = f.run();
    result.unwrap();
    let next = f.context.commands()[1].guest_base();
    assert_eq!(
        rows(&f.events),
        [
            Row::Context(0x4CB94, 0xC8, 0),
            Row::Dispatch(0x4CB90, 0),
            Row::Command(0, 0x4CBA4, 4, 0),
            Row::Context(0x4CBBC, 0x168, next),
        ]
    );
    assert_eq!(f.context.context_word(0x168).unwrap(), Some(next));
    assert_eq!(f.context.command_word(1, 4).unwrap(), Some(0));
    assert_eq!(service.dispatch().calls, [0]);
}

#[test]
fn pending_loop_dispatches_each_new_busy_command_until_zero_return() {
    let mut f = Fixture::new();
    f.set_status(2);
    f.dispatch.results = VecDeque::from([u32::MAX, u32::MAX, 0]);
    f.set_tail(3);
    let (result, service) = f.run();
    result.unwrap();
    let one = f.context.commands()[1].guest_base();
    let two = f.context.commands()[2].guest_base();
    assert_eq!(
        rows(&f.events),
        [
            Row::Context(0x4CB94, 0xC8, 0),
            Row::Dispatch(0x4CB90, 0),
            Row::Command(0, 0x4CBA4, 4, 0),
            Row::Context(0x4CBBC, 0x168, one),
            Row::Command(1, 0x4CBC4, 4, 2),
            Row::Dispatch(0x4CBC8, 1),
            Row::Command(1, 0x4CBDC, 4, 0),
            Row::Context(0x4CBF4, 0x168, two),
            Row::Command(2, 0x4CBC4, 4, 2),
            Row::Dispatch(0x4CBC8, 2),
        ]
    );
    assert_eq!(service.dispatch().calls, [0, 1, 2]);
    assert_eq!(f.context.command_word(2, 4).unwrap(), Some(2));
    assert_eq!(f.context.context_word(0x168).unwrap(), Some(two));
}

#[test]
fn skip_helper_clears_stale_busy_link_before_publishing_tail() {
    let mut f = Fixture::new();
    f.set_status(2);
    f.dispatch.results.push_back(u32::MAX);
    f.set_tail(2);
    f.context
        .store_command_word(0, 1, 4, 2, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x18, DESCRIPTOR, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x14, 8, &mut |_| {})
        .unwrap();
    f.storage.descriptors.insert((DESCRIPTOR, 0), Some(BUFFER));
    f.storage.descriptors.insert((DESCRIPTOR, 0x5C), Some(7));
    let (result, _) = f.run();
    result.unwrap();
    assert_eq!(f.context.command_word(1, 4).unwrap(), Some(0));
    assert!(rows(&f.events).contains(&Row::Command(1, 0x4C818, 4, 0)));
    let two = f.context.commands()[2].guest_base();
    assert_eq!(f.context.context_word(0x168).unwrap(), Some(two));
}

#[test]
fn dispatch_failure_retains_c8_delay_and_nested_prefix() {
    let mut f = Fixture::new();
    f.set_status(2);
    f.dispatch.fail_call = Some(0);
    f.dispatch.nested_store = true;
    let (result, service) = f.run();
    assert!(matches!(
        result,
        Err(ServiceError::Dispatch { pc: 0x4CB90, .. })
    ));
    assert_eq!(
        rows(&f.events),
        [
            Row::Context(0x4CB94, 0xC8, 0),
            Row::Dispatch(0x4CB90, 0),
            Row::Context(0x4CF24, 0xD4, 0x40),
        ]
    );
    assert_eq!(f.context.context_word(0xC8).unwrap(), Some(0));
    assert_eq!(f.context.context_word(0xD4).unwrap(), Some(0x40));
    assert_eq!(service.dispatch().calls, [0]);
}

#[test]
fn critical_and_readiness_backend_failures_stop_at_exact_call() {
    let mut critical = Fixture::new();
    critical.set_status(1);
    critical.backend.fail_at = Some(0x4CB60);
    let (result, _) = critical.run();
    assert!(matches!(
        result,
        Err(ServiceError::Backend { pc: 0x4CB60, .. })
    ));
    assert_eq!(
        rows(&critical.events),
        [
            command_626bc(0x4CB58, 1),
            Row::Backend(0x4CB60, ServiceCall::Call659Cc),
        ]
    );
    assert_eq!(critical.context.context_word(0xD4).unwrap(), Some(0));

    let mut ready = Fixture::new();
    ready.set_status(2);
    ready.dispatch.results.push_back(u32::MAX);
    ready.set_tail(1);
    ready.set_readiness(2);
    ready.backend.fail_at = Some(0x4CC34);
    let (result, _) = ready.run();
    assert!(matches!(
        result,
        Err(ServiceError::Backend { pc: 0x4CC34, .. })
    ));
    assert!(rows(&ready.events).contains(&command_626bc(0x4CC2C, 1)));
    assert!(!ready.backend.calls.iter().any(|(pc, _)| *pc == 0x4CC4C));
}

#[test]
fn storage_failure_happens_after_current_clear_and_before_head_publish() {
    let mut f = Fixture::new();
    f.set_status(2);
    f.dispatch.results.push_back(u32::MAX);
    f.set_tail(2);
    f.context
        .store_command_word(0, 1, 4, 2, &mut |_| {})
        .unwrap();
    f.context
        .store_command_word(0, 1, 0x18, DESCRIPTOR, &mut |_| {})
        .unwrap();
    f.storage.descriptors.insert((DESCRIPTOR, 0), Some(BUFFER));
    f.storage.descriptors.insert((DESCRIPTOR, 0x5C), None);
    let old_head = f.context.context_word(0x168).unwrap();
    let (result, _) = f.run();
    assert!(matches!(
        result,
        Err(ServiceError::MissingDescriptor {
            pc: 0x4C804,
            offset: 0x5C,
            ..
        })
    ));
    assert_eq!(f.context.command_word(0, 4).unwrap(), Some(0));
    assert_eq!(f.context.context_word(0x168).unwrap(), old_head);
}

#[test]
fn null_context_and_foreign_head_are_typed_errors_with_exact_prefix() {
    let mut null = Fixture::new();
    null.context = ContextInitState::new();
    let (result, service) = null.run();
    assert!(matches!(result, Err(ServiceError::NullContext)));
    assert!(null.events.is_empty());
    assert!(service.dispatch().calls.is_empty());

    let mut foreign = Fixture::new();
    foreign.set_status(2);
    foreign
        .context
        .store_context_word(0, 0x168, 0xDEAD, &mut |_| {})
        .unwrap();
    let (result, _) = foreign.run();
    assert!(matches!(
        result,
        Err(ServiceError::Command { pc: 0x4CB90, .. })
    ));
    assert_eq!(foreign.context.context_word(0xC8).unwrap(), Some(0));
    assert_eq!(rows(&foreign.events), [Row::Context(0x4CB94, 0xC8, 0)]);
}

#[test]
fn raw_source_words_cover_full_service_and_first_pool_skip() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4CB1Cusize, 0x8F820FFCu32),
        (0x4CB20, 0x27BDFFE0),
        (0x4CB24, 0xAFBF0018),
        (0x4CB28, 0xAFB10014),
        (0x4CB2C, 0xAFB00010),
        (0x4CB30, 0x8C4300C8),
        (0x4CB34, 0x00000000),
        (0x4CB38, 0x1060002F),
        (0x4CB3C, 0x00000000),
        (0x4CB40, 0x8C500168),
        (0x4CB44, 0x00608821),
        (0x4CB48, 0x24020001),
        (0x4CB4C, 0x1622000E),
        (0x4CB50, 0x00402021),
        (0x4CB54, 0x00002821),
        (0x4CB58, 0x0C0189AF),
        (0x4CB5C, 0x00A03021),
        (0x4CB60, 0x0C019673),
        (0x4CB64, 0x00000000),
        (0x4CB68, 0x30420010),
        (0x4CB6C, 0x10400006),
        (0x4CB70, 0x24020010),
        (0x4CB74, 0x8F830FFC),
        (0x4CB78, 0x00000000),
        (0x4CB7C, 0xAC6200D4),
        (0x4CB80, 0x08013315),
        (0x4CB84, 0xAC7100C8),
        (0x4CB88, 0x8F820FFC),
        (0x4CB8C, 0x02002021),
        (0x4CB90, 0x0C0133A3),
        (0x4CB94, 0xAC4000C8),
        (0x4CB98, 0x10400017),
        (0x4CB9C, 0x02002021),
        (0x4CBA0, 0x0C0131F5),
        (0x4CBA4, 0xAC800004),
        (0x4CBA8, 0x8F830FFC),
        (0x4CBAC, 0x00000000),
        (0x4CBB0, 0x8C64016C),
        (0x4CBB4, 0x00408021),
        (0x4CBB8, 0x1204000F),
        (0x4CBBC, 0xAC700168),
        (0x4CBC0, 0x24110002),
        (0x4CBC4, 0xAE110004),
        (0x4CBC8, 0x0C0133A3),
        (0x4CBCC, 0x02002021),
        (0x4CBD0, 0x10400009),
        (0x4CBD4, 0x02002021),
        (0x4CBD8, 0x0C0131F5),
        (0x4CBDC, 0xAC800004),
        (0x4CBE0, 0x8F830FFC),
        (0x4CBE4, 0x00000000),
        (0x4CBE8, 0x8C64016C),
        (0x4CBEC, 0x00408021),
        (0x4CBF0, 0x1604FFF4),
        (0x4CBF4, 0xAC700168),
        (0x4CBF8, 0x8F840FFC),
        (0x4CBFC, 0x00000000),
        (0x4CC00, 0x8C820090),
        (0x4CC04, 0x00000000),
        (0x4CC08, 0x30420002),
        (0x4CC0C, 0x10400011),
        (0x4CC10, 0x00000000),
        (0x4CC14, 0x8C830168),
        (0x4CC18, 0x8C82016C),
        (0x4CC1C, 0x00000000),
        (0x4CC20, 0x1462000C),
        (0x4CC24, 0x24040001),
        (0x4CC28, 0x00002821),
        (0x4CC2C, 0x0C0189AF),
        (0x4CC30, 0x00A03021),
        (0x4CC34, 0x0C019673),
        (0x4CC38, 0x00000000),
        (0x4CC3C, 0x30420002),
        (0x4CC40, 0x14400004),
        (0x4CC44, 0x24040009),
        (0x4CC48, 0x00002821),
        (0x4CC4C, 0x0C0189AF),
        (0x4CC50, 0x00A03021),
        (0x4CC54, 0x8FBF0018),
        (0x4CC58, 0x8FB10014),
        (0x4CC5C, 0x8FB00010),
        (0x4CC60, 0x03E00008),
        (0x4CC64, 0x27BD0020),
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
    ];
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in expected {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "source {pc:X}"
        );
    }
    eprintln!("HP2_CD_SERVICE_RAW anchors=109 service=83 skip=26");
}
