//! Source store/branch tests using the real outer context command pool.
use hp2_potter_actors::sound_context_init::{
    ContextInitEvent, ContextInitInput, ContextInitService, ContextInitState,
};
use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_read_request::{
    self, ReadDescriptor, ReadDispatch, ReadError, ReadInput,
};
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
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
    state
}
struct Descriptor {
    base: u32,
    buffer: u32,
    serial: Option<u32>,
}
impl ReadDescriptor for Descriptor {
    type Error = &'static str;
    fn guest_base(&self) -> u32 {
        self.base
    }
    fn word(&self, offset: u32, pc: u32) -> Result<Option<u32>, Self::Error> {
        match (offset, pc) {
            (0, 0x4D1D0) => Ok(Some(self.buffer)),
            (0x5C, 0x4D22C) => Ok(self.serial),
            _ => panic!("unexpected descriptor read"),
        }
    }
}
#[derive(Default)]
struct Dispatch {
    calls: Vec<usize>,
    fail: bool,
}
impl ReadDispatch for Dispatch {
    type Error = &'static str;
    fn dispatch(
        &mut self,
        context: &mut ContextInitState,
        command: usize,
        _: &mut dyn FnMut(ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        assert_eq!(context.command_word(command, 4).unwrap(), Some(2));
        self.calls.push(command);
        if self.fail {
            Err("dispatch failure")
        } else {
            Ok(0x80001234)
        }
    }
}
fn descriptor() -> Descriptor {
    Descriptor {
        base: 0x9000,
        buffer: 0x8800,
        serial: Some(71),
    }
}
fn input() -> ReadInput {
    ReadInput {
        file_position: 0xFFFFFFFF,
        offset: 3,
        bytes: 0xFFFFFFF0,
    }
}
fn pcs(events: &[ContextInitEvent]) -> Vec<u32> {
    events
        .iter()
        .map(|e| match e {
            ContextInitEvent::Store(s) => s.pc,
            _ => panic!("unexpected event"),
        })
        .collect()
}

#[test]
fn immediate_dispatch_retains_full_return_and_next_call_queues_without_dispatch() {
    let mut context = context();
    let mut dispatch = Dispatch::default();
    let mut events = Vec::new();
    assert_eq!(
        sound_read_request::request(&mut context, &descriptor(), input(), &mut dispatch, |e| {
            events.push(e)
        })
        .unwrap(),
        0x80001234
    );
    assert_eq!(
        pcs(&events),
        [
            0x4D204, 0x4D214, 0x4D21C, 0x4D220, 0x4D228, 0x4D234, 0x4D250, 0x4D258
        ]
    );
    assert_eq!(context.command_word(0, 0xC).unwrap(), Some(0x1FFFFF));
    assert_eq!(context.command_word(0, 8).unwrap(), Some(0));
    assert_eq!(context.command_word(0, 0x18).unwrap(), Some(0x9000));
    assert_eq!(context.command_word(0, 0x14).unwrap(), Some(71));
    assert_eq!(context.command_word(0, 0x10).unwrap(), Some(3));
    assert_eq!(context.context_word(0x16C).unwrap(), Some(0x118C));
    assert_eq!(dispatch.calls, [0]);
    events.clear();
    assert_eq!(
        sound_read_request::request(
            &mut context,
            &descriptor(),
            ReadInput {
                bytes: 1,
                ..input()
            },
            &mut dispatch,
            |e| events.push(e)
        )
        .unwrap(),
        0
    );
    assert_eq!(
        pcs(&events),
        [
            0x4D204, 0x4D214, 0x4D21C, 0x4D220, 0x4D228, 0x4D234, 0x4D250
        ]
    );
    assert_eq!(context.command_word(1, 4).unwrap(), Some(1));
    assert_eq!(context.command_word(1, 8).unwrap(), Some(0x800));
    assert_eq!(dispatch.calls, [0]);
}
#[test]
fn null_buffer_and_busy_command_return_zero_before_mutation() {
    let mut context = ContextInitState::new();
    let mut dispatch = Dispatch::default();
    assert_eq!(
        sound_read_request::request(
            &mut context,
            &Descriptor {
                buffer: 0,
                ..descriptor()
            },
            input(),
            &mut dispatch,
            |_| panic!("null buffer store")
        )
        .unwrap(),
        0
    );
    assert!(matches!(
        sound_read_request::request(
            &mut context,
            &Descriptor {
                base: 0,
                ..descriptor()
            },
            input(),
            &mut dispatch,
            |_| panic!("null descriptor store")
        ),
        Err(ReadError::NullDescriptor)
    ));
    let mut context = crate::context();
    context
        .store_command_word(0, 0, 4, 99, &mut |_| {})
        .unwrap();
    assert_eq!(
        sound_read_request::request(
            &mut context,
            &descriptor(),
            input(),
            &mut dispatch,
            |_| panic!("busy store")
        )
        .unwrap(),
        0
    );
    assert!(dispatch.calls.is_empty());
}
#[test]
fn missing_serial_stops_after_five_completed_stores() {
    let mut context = context();
    let mut events = Vec::new();
    let error = sound_read_request::request(
        &mut context,
        &Descriptor {
            serial: None,
            ..descriptor()
        },
        input(),
        &mut Dispatch::default(),
        |e| events.push(e),
    )
    .unwrap_err();
    assert!(matches!(
        error,
        ReadError::MissingDescriptor {
            pc: 0x4D22C,
            offset: 0x5C
        }
    ));
    assert_eq!(pcs(&events), [0x4D204, 0x4D214, 0x4D21C, 0x4D220, 0x4D228]);
    assert_eq!(context.context_word(0x16C).unwrap(), Some(0x1170));
    assert_eq!(context.command_word(0, 4).unwrap(), Some(1));
    assert_eq!(context.command_word(0, 0x14).unwrap(), None);
}
#[test]
fn dispatch_failure_retains_eight_stores_and_advanced_next_pointer() {
    let mut context = context();
    let mut events = Vec::new();
    let mut dispatch = Dispatch {
        fail: true,
        ..Default::default()
    };
    assert!(matches!(
        sound_read_request::request(&mut context, &descriptor(), input(), &mut dispatch, |e| {
            events.push(e)
        }),
        Err(ReadError::Dispatch("dispatch failure"))
    ));
    assert_eq!(events.len(), 8);
    assert_eq!(context.context_word(0x16C).unwrap(), Some(0x118C));
    assert_eq!(context.command_word(0, 4).unwrap(), Some(2));
}
#[test]
fn foreign_command_pointer_is_rejected_before_any_store() {
    let mut context = context();
    context
        .store_context_word(0, 0x16C, 0xDEAD, &mut |_| {})
        .unwrap();
    assert!(matches!(
        sound_read_request::request(
            &mut context,
            &descriptor(),
            input(),
            &mut Dispatch::default(),
            |_| panic!("foreign command store")
        ),
        Err(ReadError::Context { pc: 0x4D1F0, .. })
    ));
}

#[test]
fn raw_source_words_cover_full_4d1c8_window() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4D1C8usize, 0x27BDFFE8u32),
        (0x4D1CCusize, 0xAFBF0010u32),
        (0x4D1D0usize, 0x8C820000u32),
        (0x4D1D4usize, 0x00000000u32),
        (0x4D1D8usize, 0x10400025u32),
        (0x4D1DCusize, 0x00001021u32),
        (0x4D1E0usize, 0x8F820FFCu32),
        (0x4D1E4usize, 0x00000000u32),
        (0x4D1E8usize, 0x8C48016Cu32),
        (0x4D1ECusize, 0x00000000u32),
        (0x4D1F0usize, 0x8D020004u32),
        (0x4D1F4usize, 0x00000000u32),
        (0x4D1F8usize, 0x1440001Du32),
        (0x4D1FCusize, 0x00001021u32),
        (0x4D200usize, 0x000512C2u32),
        (0x4D204usize, 0xAD02000Cu32),
        (0x4D208usize, 0x24E207FFu32),
        (0x4D20Cusize, 0x2403F800u32),
        (0x4D210usize, 0x00431024u32),
        (0x4D214usize, 0xAD020008u32),
        (0x4D218usize, 0x24020001u32),
        (0x4D21Cusize, 0xAD040018u32),
        (0x4D220usize, 0xAD060010u32),
        (0x4D224usize, 0x10800004u32),
        (0x4D228usize, 0xAD020004u32),
        (0x4D22Cusize, 0x8C82005Cu32),
        (0x4D230usize, 0x0801348Fu32),
        (0x4D234usize, 0xAD020014u32),
        (0x4D238usize, 0xAD000014u32),
        (0x4D23Cusize, 0x8F820FFCu32),
        (0x4D240usize, 0x8D030000u32),
        (0x4D244usize, 0x8C440168u32),
        (0x4D248usize, 0x00000000u32),
        (0x4D24Cusize, 0x14880007u32),
        (0x4D250usize, 0xAC43016Cu32),
        (0x4D254usize, 0x24020002u32),
        (0x4D258usize, 0xAD020004u32),
        (0x4D25Cusize, 0x0C0133A3u32),
        (0x4D260usize, 0x01002021u32),
        (0x4D264usize, 0x0801349Cu32),
        (0x4D268usize, 0x00000000u32),
        (0x4D26Cusize, 0x00001021u32),
        (0x4D270usize, 0x8FBF0010u32),
        (0x4D274usize, 0x00000000u32),
        (0x4D278usize, 0x03E00008u32),
        (0x4D27Cusize, 0x27BD0018u32),
    ];
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in expected {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "source {pc:X}"
        );
    }
    eprintln!("HP2_READ_REQUEST_RAW anchors={}", expected.len());
}
