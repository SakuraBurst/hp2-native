//! Source branch and failure-prefix checks with the actual buffer/SPU helpers.
use hp2_potter_actors::sound_buffer::{
    self, BufferContext, BufferContextInput, BufferId, BufferRecordInput, RequestOutcome,
};
use hp2_potter_actors::sound_mode1::BufferService;
use hp2_potter_actors::sound_spsx_load::*;
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};

struct Context {
    base: u32,
    b4: Option<u32>,
}
impl ContextAccess for Context {
    type Error = &'static str;
    fn context_base(&self) -> u32 {
        self.base
    }
    fn read_word(&self, offset: u32) -> Result<Option<u32>, Self::Error> {
        assert_eq!(offset, 0xB4);
        Ok(self.b4)
    }
    fn store_word(&mut self, pc: u32, offset: u32, value: u32) -> Result<(), Self::Error> {
        assert_eq!(offset, 0xB4);
        assert!([0x50444, 0x50464].contains(&pc));
        self.b4 = Some(value);
        Ok(())
    }
}
struct Buffers {
    context: BufferContext,
    serial_error: bool,
    parts: Vec<u32>,
}
impl BufferService for Buffers {
    type Error = &'static str;
    fn request_4cc7c(
        &mut self,
        part: u32,
        word54: u32,
        word4c: u32,
        observe: &mut dyn FnMut(sound_buffer::Store),
    ) -> Result<RequestOutcome, Self::Error> {
        self.parts.push(part);
        sound_buffer::request_4cc7c(
            Some(&mut self.context),
            word54,
            word4c,
            1,
            &mut || 0xA0,
            &mut |_, _, _| Err("unexpected critical"),
            observe,
        )
        .map_err(|_| "buffer")
    }
    fn serial_4cc68(&mut self, id: BufferId) -> Result<u32, Self::Error> {
        if self.serial_error {
            Err("serial")
        } else {
            self.context
                .serial_4cc68(Some(id))
                .map_err(|_| "serial identity")
        }
    }
}
struct Table {
    header: [u32; 4],
    rows: Vec<[u8; 20]>,
    fail_count: bool,
}
impl Table {
    fn w(&self, index: u32, offset: u32) -> u32 {
        let bytes = &self.rows[index as usize];
        u32::from_le_bytes(
            bytes[offset as usize..offset as usize + 4]
                .try_into()
                .unwrap(),
        )
    }
    fn h(&self, index: u32, offset: u32) -> u16 {
        let bytes = &self.rows[index as usize];
        u16::from_le_bytes(
            bytes[offset as usize..offset as usize + 2]
                .try_into()
                .unwrap(),
        )
    }
}
impl OrdinaryResourceTable for Table {
    type Error = &'static str;
    fn resource_address(&self) -> u32 {
        0xD000
    }
    fn header_word(&self, offset: u32, pc: u32) -> Result<u32, Self::Error> {
        assert_eq!(offset, 0);
        assert!([0x504FC, 0x505E8].contains(&pc));
        if self.fail_count {
            Err("count")
        } else {
            Ok(self.header[0])
        }
    }
    fn store_header_word(&mut self, offset: u32, value: u32) -> Result<(), Self::Error> {
        self.header[offset as usize / 4] = value;
        Ok(())
    }
    fn descriptor_address(&self, index: u32, _pc: u32) -> Result<u32, Self::Error> {
        if index as usize >= self.rows.len() {
            Err("index")
        } else {
            Ok(self.header[3] + index * 20)
        }
    }
    fn descriptor_word(&self, index: u32, offset: u32, _pc: u32) -> Result<u32, Self::Error> {
        Ok(self.w(index, offset))
    }
    fn descriptor_half(&self, index: u32, offset: u32, _pc: u32) -> Result<u16, Self::Error> {
        Ok(self.h(index, offset))
    }
    fn store_descriptor_word(
        &mut self,
        index: u32,
        offset: u32,
        value: u32,
    ) -> Result<(), Self::Error> {
        self.rows[index as usize][offset as usize..offset as usize + 4]
            .copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
    fn store_descriptor_half(
        &mut self,
        index: u32,
        offset: u32,
        value: u16,
    ) -> Result<(), Self::Error> {
        self.rows[index as usize][offset as usize..offset as usize + 2]
            .copy_from_slice(&value.to_le_bytes());
        Ok(())
    }
}
#[derive(Default)]
struct Reader {
    calls: Vec<ReadCall>,
    fail: bool,
}
impl ReadService<Context, Buffers> for Reader {
    type Error = &'static str;
    fn read_4d1c8(
        &mut self,
        descriptor: &ChunkDescriptor,
        context: &mut Context,
        buffers: &mut Buffers,
        call: ReadCall,
        _: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        assert_eq!(context.b4, descriptor.word(0x58).unwrap());
        assert!(descriptor.buffer_id().is_some());
        assert_eq!(buffers.context.serial_counter(), 2);
        self.calls.push(call);
        if self.fail { Err("read") } else { Ok(0) }
    }
}
type FixtureResult = (
    Result<u32, LoadError<&'static str, &'static str, &'static str, &'static str>>,
    Vec<Event>,
);
struct Fixture {
    chunk: ChunkDescriptor,
    ctx: Context,
    spu: SpuAllocator,
    buffers: Buffers,
    table: Table,
    reader: Reader,
}
impl Fixture {
    fn new() -> Self {
        let mut records = [BufferRecordInput::unknown(); 3];
        for record in &mut records {
            record.set_word(4, 0).unwrap();
        }
        let mut chunk = ChunkDescriptor::new(0xC000);
        chunk.set_word(0x54, 0xA000).unwrap();
        chunk.set_word(0x4C, 0x4000).unwrap();
        let mut table = Table {
            header: [3, 0xABCD, 0xDCBA, 0xE000],
            rows: vec![[0; 20]; 3],
            fail_count: false,
        };
        for (index, size) in [(0, 0xAB000031), (1, 0xFFFFF), (2, 0x20)] {
            table.store_descriptor_word(index, 16, size).unwrap();
        }
        table.store_descriptor_half(0, 10, 1).unwrap();
        table.store_descriptor_half(0, 12, 1).unwrap();
        table.store_descriptor_half(0, 14, 1).unwrap();
        table.store_descriptor_half(1, 8, 0x4000).unwrap();
        table.store_descriptor_half(2, 12, 0x1357).unwrap();
        table.store_descriptor_half(2, 14, 4).unwrap();
        Self {
            chunk,
            ctx: Context {
                base: 0x9000,
                b4: Some(0),
            },
            spu: SpuAllocator::new(SpuAllocatorInput {
                guest_base: 0x7D918,
                snapshot: SpuAllocatorSnapshot {
                    min: 0,
                    max: 0x80000,
                    cursor: 0x1000,
                    limit: 0x80000,
                },
            }),
            buffers: Buffers {
                context: BufferContext::new(BufferContextInput {
                    guest_base: 0x9000,
                    mode: 1,
                    serial: 1,
                    records,
                })
                .unwrap(),
                serial_error: false,
                parts: Vec::new(),
            },
            table,
            reader: Reader::default(),
        }
    }
    fn run(&mut self, resource: bool) -> FixtureResult {
        let mut events = Vec::new();
        let result = load_50274(
            &mut self.chunk,
            LoadServices {
                context: &mut self.ctx,
                allocator: &mut self.spu,
                buffer: &mut self.buffers,
                resource: resource.then_some(&mut self.table),
                read: &mut self.reader,
            },
            LoadInput {
                mode: 1,
                requested_bytes: 0x101,
                file_position: 0xFFFFFFF0,
            },
            |e| events.push(e),
        );
        (result, events)
    }
}
fn has(events: &[Event], pc: u32) -> bool {
    events
        .iter()
        .any(|e| matches!(e,Event::Store(s) if s.pc==pc))
}
#[test]
fn native_helpers_and_separate_descriptor_payload_follow_source_order() {
    let mut f = Fixture::new();
    let (result, events) = f.run(true);
    assert_eq!(result, Ok(0xD000));
    assert_eq!(f.buffers.parts, [0x9148]);
    assert_eq!(f.spu.snapshot().cursor, 0x1140);
    assert_eq!(f.ctx.b4, Some(0x1000));
    assert_eq!(f.chunk.word(0x14).unwrap(), Some(0xF1));
    assert_eq!(f.chunk.word(0x10).unwrap(), Some(0));
    assert_eq!(f.chunk.word(0x28).unwrap(), Some(0x101));
    assert_eq!(f.chunk.word(0x5C).unwrap(), Some(1));
    assert!(f.chunk.buffer_id().is_some());
    assert_eq!(f.table.header, [3, 0, 0, 0xE000]);
    assert_eq!(f.table.w(0, 0), 84);
    assert_eq!(f.table.w(0, 16), 0x1000);
    assert_eq!(f.table.h(0, 8), 0x4000);
    assert_eq!(f.table.h(0, 12), 0x2001);
    assert_eq!(f.table.h(0, 14), 5);
    assert_eq!(f.table.w(1, 16), 0xFFFFF);
    assert_eq!(f.table.w(2, 16), 0x1031);
    assert_eq!(f.table.h(2, 12), 0x1357);
    assert!(
        events
            .iter()
            .any(|e| matches!(e,Event::Store(s) if s.pc==0x50540&&s.address==0xE010))
    );
    assert!(!events.iter().any(|e|matches!(e,Event::Store(s) if matches!(s.target,StoreTarget::ResourceDescriptor{index:1,..}))));
    assert_eq!(
        f.reader.calls,
        [ReadCall {
            pc: 0x504D4,
            file_position: 0xFFFFFFF0,
            offset: 0,
            length: 0x101
        }]
    );
    f.chunk.set_word(0, 0).unwrap();
    assert!(f.chunk.buffer_id().is_none());
}
#[test]
fn previous_b4_rolls_back_before_clear_and_new_allocation() {
    let mut f = Fixture::new();
    f.ctx.b4 = Some(0x800);
    let (_, events) = f.run(true);
    assert!(matches!(events[0],Event::Spu(s) if s.pc==0x4C72C&&s.value==0x800));
    assert!(matches!(events[1],Event::Store(s) if s.pc==0x50444&&s.value==0));
    assert!(matches!(events[2],Event::Spu(s) if s.pc==0x4C6E4&&s.value==0x940));
    assert_eq!(f.ctx.b4, Some(0x800));
}
#[test]
fn allocation_zero_stores_b4_and_returns_without_buffer() {
    let mut f = Fixture::new();
    f.spu = SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 0,
            max: 0x100,
            cursor: 0x80,
            limit: 0x100,
        },
    });
    let (result, events) = f.run(true);
    assert_eq!(result, Ok(0));
    assert_eq!(events.len(), 1);
    assert!(has(&events, 0x50464));
    assert_eq!(f.ctx.b4, Some(0));
    assert!(f.buffers.parts.is_empty());
}
#[test]
fn serial_failure_retains_pointer_and_buffer_identity_without_suffix() {
    let mut f = Fixture::new();
    f.buffers.serial_error = true;
    let (result, events) = f.run(true);
    assert!(matches!(result, Err(LoadError::BufferSerial("serial"))));
    assert!(has(&events, 0x50480) && has(&events, 0x50488));
    assert!(!has(&events, 0x50490));
    assert!(f.chunk.buffer_id().is_some());
    assert_eq!(f.buffers.context.serial_counter(), 2);
}
#[test]
fn read_failure_keeps_descriptor_prefix_without_resource_or_suffix() {
    let mut f = Fixture::new();
    f.reader.fail = true;
    let (result, events) = f.run(true);
    assert!(matches!(result, Err(LoadError::Read("read"))));
    assert!(has(&events, 0x504C0));
    assert!(!has(&events, 0x504E8));
    assert_eq!(f.table.header, [3, 0xABCD, 0xDCBA, 0xE000]);
}
#[test]
fn missing_resource_and_count_read_fail_before_header_stores() {
    let mut f = Fixture::new();
    let (result, events) = f.run(false);
    assert!(matches!(result, Err(LoadError::NullResource)));
    assert!(has(&events, 0x504F8));
    assert!(!has(&events, 0x50504));
    let mut f = Fixture::new();
    f.table.fail_count = true;
    let (result, events) = f.run(true);
    assert!(matches!(result, Err(LoadError::Resource("count"))));
    assert!(!has(&events, 0x50504));
    assert_eq!(f.table.header[2], 0xDCBA);
}
#[test]
fn zero_count_clears_header_and_never_accesses_descriptor_payload() {
    let mut f = Fixture::new();
    f.table.header[0] = 0;
    f.table.rows.clear();
    let (result, events) = f.run(true);
    assert_eq!(result, Ok(0xD000));
    assert!(has(&events, 0x50504) && has(&events, 0x5050C));
    assert!(!has(&events, 0x50540));
}

#[test]
fn signed_nonpositive_buffer_result_keeps_spu_prefix_without_chunk_stores() {
    let mut f = Fixture::new();
    let mut records = [BufferRecordInput::unknown(); 3];
    for record in &mut records {
        record.set_word(4, 0).unwrap();
    }
    f.buffers.context = BufferContext::new(BufferContextInput {
        guest_base: 0x80000000,
        mode: 1,
        serial: 1,
        records,
    })
    .unwrap();
    let (result, events) = f.run(true);
    assert_eq!(result, Ok(0));
    assert_eq!(f.ctx.b4, Some(0x1000));
    assert_eq!(f.buffers.context.serial_counter(), 2);
    assert!(!has(&events, 0x50480));
    assert_eq!(f.chunk.word(0).unwrap(), None);
}

#[test]
fn entry_null_gate_and_missing_descriptor_preserve_different_prefixes() {
    let mut f = Fixture::new();
    f.ctx.base = 0;
    let (result, events) = f.run(true);
    assert_eq!(result, Ok(0));
    assert!(events.is_empty());
    let mut f = Fixture::new();
    f.chunk = ChunkDescriptor::new(0xC000);
    let (result, events) = f.run(true);
    assert!(matches!(
        result,
        Err(LoadError::Descriptor(DescriptorError::MissingWord {
            pc: 0x50468,
            offset: 0x54
        }))
    ));
    assert_eq!(f.ctx.b4, Some(0x1000));
    assert!(has(&events, 0x50464));
    assert!(f.buffers.parts.is_empty());
}

#[test]
fn source_instructions_cover_gates_widths_calls_and_delay_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x502A8, 0x108000FF),
        (0x502B4, 0x10A20057),
        (0x5041C, 0x8C4500B4),
        (0x50434, 0x0C0131BC),
        (0x50444, 0xAC4000B4),
        (0x50450, 0x0C0131AF),
        (0x50460, 0x1260006E),
        (0x50464, 0xAC9300B4),
        (0x50470, 0x0C01331F),
        (0x50474, 0x24840148),
        (0x50478, 0x18400068),
        (0x50484, 0x0C01331A),
        (0x50488, 0xAE040000),
        (0x50490, 0xAE140010),
        (0x50498, 0xAE02005C),
        (0x504B8, 0x0071102B),
        (0x504C0, 0xAE00003C),
        (0x504D4, 0x0C013472),
        (0x504E8, 0xAE110028),
        (0x504F4, 0xAE020014),
        (0x504F8, 0xAE030010),
        (0x504FC, 0x8E420000),
        (0x50504, 0xAE400008),
        (0x5050C, 0xAE400004),
        (0x50514, 0x8E42000C),
        (0x50520, 0x94820008),
        (0x5052C, 0x1440002E),
        (0x50540, 0xAC820010),
        (0x50550, 0x00051903),
        (0x50560, 0xAC820000),
        (0x50584, 0x01054021),
        (0x5058C, 0xA482000E),
        (0x5059C, 0x9462000A),
        (0x505C8, 0xA462000C),
        (0x505D8, 0x94620008),
        (0x505E4, 0xA4620008),
        (0x505E8, 0x8E420000),
        (0x505F0, 0x00E2102B),
        (0x505F8, 0x24C60014),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}

struct ContextConstructorService;
impl hp2_potter_actors::sound_context_init::ContextInitService for ContextConstructorService {
    type Error = &'static str;
    fn service_62a7c(
        &mut self,
        _: &hp2_potter_actors::sound_context_init::ContextInitInput,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    fn service_4d5c0(
        &mut self,
        _: &mut hp2_potter_actors::sound_context_init::ContextInitState,
        _: &hp2_potter_actors::sound_context_init::ContextInitInput,
        _: &mut hp2_potter_actors::sound_init::SoundInitAllocator,
        _: &mut SpuAllocator,
        _: &mut dyn FnMut(hp2_potter_actors::sound_context_init::ContextInitEvent),
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
struct Dispatch {
    fail: bool,
    calls: usize,
}
impl hp2_potter_actors::sound_read_request::ReadDispatch for Dispatch {
    type Error = &'static str;
    fn dispatch(
        &mut self,
        context: &mut hp2_potter_actors::sound_context_init::ContextInitState,
        index: usize,
        observe: &mut dyn FnMut(hp2_potter_actors::sound_context_init::ContextInitEvent),
    ) -> Result<u32, Self::Error> {
        self.calls += 1;
        assert_eq!(index, 0);
        assert_eq!(context.command_word(index, 0x18).unwrap(), Some(0xC000));
        assert_eq!(context.command_word(index, 0x14).unwrap(), Some(1));
        // Explicit dispatch test effect, to verify the same owner and immediate nested ordering.
        context
            .store_context_word(0x4CE8C, 0x148, 0x123, observe)
            .unwrap();
        if self.fail {
            Err("CD dispatch")
        } else {
            Ok(0x80001234)
        }
    }
}
#[test]
fn native_read_adapter_uses_same_context_commands_and_keeps_dispatch_failure_prefix() {
    use hp2_potter_actors::sound_context_init::{
        ContextInitEvent, ContextInitInput, ContextInitState,
    };
    use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
    for fail in [false, true] {
        let mut f = Fixture::new();
        let mut context = ContextInitState::new();
        context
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
                    cursor: 0x9000,
                }),
                &mut f.spu,
                &mut ContextConstructorService,
            )
            .unwrap();
        let mut reader = NativeReadService::new(Dispatch { fail, calls: 0 });
        let mut events = Vec::new();
        let result = load_50274(
            &mut f.chunk,
            LoadServices {
                context: &mut context,
                allocator: &mut f.spu,
                buffer: &mut f.buffers,
                resource: Some(&mut f.table),
                read: &mut reader,
            },
            LoadInput {
                mode: 1,
                requested_bytes: 0x101,
                file_position: 0x12345678,
            },
            |e| events.push(e),
        );
        assert_eq!(reader.dispatch().calls, 1);
        assert_eq!(context.context_word(0x148).unwrap(), Some(0x123));
        assert_eq!(context.context_word(0x16C).unwrap(), Some(0x918C));
        let nested: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                Event::ReadContext(ContextInitEvent::Store(s)) => Some(s.pc),
                _ => None,
            })
            .collect();
        assert_eq!(
            nested,
            [
                0x4D204, 0x4D214, 0x4D21C, 0x4D220, 0x4D228, 0x4D234, 0x4D250, 0x4D258, 0x4CE8C
            ]
        );
        if fail {
            assert!(matches!(
                result,
                Err(LoadError::Read(
                    hp2_potter_actors::sound_read_request::ReadError::Dispatch("CD dispatch")
                ))
            ));
            assert!(!has(&events, 0x504E8));
            assert_eq!(f.table.header[1], 0xABCD);
        } else {
            assert_eq!(result.unwrap(), 0xD000);
            let nested = events
                .iter()
                .rposition(|e| matches!(e, Event::ReadContext(_)))
                .unwrap();
            assert!(matches!(events[nested+1],Event::Store(s) if s.pc==0x504E8));
        }
    }
}

#[test]
fn invalid_chunk_pointer_retains_spu_prefix_but_never_requests_buffer() {
    for base in [0, 0xC001] {
        let mut f = Fixture::new();
        f.chunk = ChunkDescriptor::new(base);
        f.chunk.set_word(0x54, 0xA000).unwrap();
        f.chunk.set_word(0x4C, 0x4000).unwrap();
        let (result, events) = f.run(true);
        let error = if base == 0 {
            DescriptorError::NullPointer { pc: 0x50468 }
        } else {
            DescriptorError::MisalignedPointer {
                pc: 0x50468,
                address: base + 0x54,
            }
        };
        assert!(matches!(result, Err(LoadError::Descriptor(e)) if e==error));
        assert_eq!(f.ctx.b4, Some(0x1000));
        assert!(has(&events, 0x50464));
        assert!(f.buffers.parts.is_empty());
    }
}

#[test]
fn raw_mode_three_reads_cpu_destination_without_touching_spu_or_resource_table() {
    let mut f = Fixture::new();
    let old_spu = f.spu.snapshot();
    let header = f.table.header;
    let mut events = Vec::new();
    let result = load_50274(
        &mut f.chunk,
        LoadServices {
            context: &mut f.ctx,
            allocator: &mut f.spu,
            buffer: &mut f.buffers,
            read: &mut f.reader,
            resource: None::<&mut Table>,
        },
        LoadInput {
            mode: 3,
            requested_bytes: 0x2600,
            file_position: 0xFFFFFFF0,
        },
        |e| events.push(e),
    );
    assert_eq!(result, Ok(1));
    assert_eq!(f.spu.snapshot(), old_spu);
    assert_eq!(f.table.header, header);
    assert_eq!(f.chunk.word(0x58).unwrap(), Some(0));
    assert_eq!(f.chunk.word(0x20).unwrap(), Some(0x2600));
    assert_eq!(f.chunk.word(0x10).unwrap(), Some(0));
    assert_eq!(f.chunk.word(0x14).unwrap(), Some(0x25F0));
    assert_eq!(
        f.reader.calls,
        vec![ReadCall {
            pc: 0x50678,
            file_position: 0xFFFFFFF0,
            offset: 0,
            length: 0x2600
        }]
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Spu(_))));
    let mut bad = Fixture::new();
    bad.chunk = ChunkDescriptor::new(0xC000);
    let result = load_50274(
        &mut bad.chunk,
        LoadServices {
            context: &mut bad.ctx,
            allocator: &mut bad.spu,
            buffer: &mut bad.buffers,
            read: &mut bad.reader,
            resource: None::<&mut Table>,
        },
        LoadInput {
            mode: 3,
            requested_bytes: 0x2600,
            file_position: 0,
        },
        |_| {},
    );
    assert!(matches!(result, Err(LoadError::Descriptor(_))));
    assert!(bad.buffers.parts.is_empty());
}
