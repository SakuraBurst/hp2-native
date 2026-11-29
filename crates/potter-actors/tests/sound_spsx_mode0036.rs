//! MODE0 waits, actual transfer owners and exact failure-prefix checks.
use hp2_potter_actors::sound_spsx_load::OrdinaryResourceTable;
use hp2_potter_actors::sound_spsx_mode0::*;
use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot,
};
use hp2_potter_actors::sound_transfer;
use std::collections::VecDeque;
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
        assert!([0x50324, 0x503E4].contains(&pc));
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
struct Service {
    base: u32,
    polls: VecDeque<Result<u32, &'static str>>,
    requests: Vec<sound_transfer::Input>,
    fail_enqueue: bool,
}
impl Transfers for Service {
    type Error = &'static str;
    fn context_base(&self) -> u32 {
        self.base
    }
    fn poll(&mut self, _: &mut dyn FnMut(Event)) -> Result<u32, Self::Error> {
        self.polls.pop_front().unwrap()
    }
    fn enqueue(
        &mut self,
        input: sound_transfer::Input,
        _: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        self.requests.push(input);
        if self.fail_enqueue {
            Err("enqueue")
        } else {
            Ok(0xFFFF_FFFF)
        }
    }
}
fn service(polls: &[u32]) -> Service {
    Service {
        base: 0x9000,
        polls: polls.iter().copied().map(Ok).collect(),
        ..Service::default()
    }
}
fn spu() -> SpuAllocator {
    SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 0,
            max: 0x80000,
            cursor: 0x1000,
            limit: 0x80000,
        },
    })
}
fn table() -> Table {
    let mut table = Table {
        header: [3, 0x1234, 0xABCD, 0xE000],
        rows: vec![[0; 20]; 3],
        fail_count: false,
    };
    for (index, size) in [(0, 0xAB000031), (1, 0xFFFFF), (2, 0x20)] {
        table.store_descriptor_word(index, 16, size).unwrap();
    }
    // MODE0 must still mutate this row, unlike the MODE1 4000 gate.
    table.store_descriptor_half(1, 8, 0x4000).unwrap();
    table.store_descriptor_half(0, 10, 1).unwrap();
    table.store_descriptor_half(0, 12, 1).unwrap();
    table.store_descriptor_half(0, 14, 1).unwrap();
    table.store_descriptor_half(1, 10, 1).unwrap();
    table.store_descriptor_half(1, 12, 0x2034).unwrap();
    table.store_descriptor_half(2, 12, 0x1357).unwrap();
    table.store_descriptor_half(2, 14, 0x8004).unwrap();
    table
}
#[test]
fn waits_resume_without_reallocating_or_relocating_and_do_not_skip_4000() {
    let mut allocator = spu();
    let mut table = table();
    let mut events = Vec::new();
    let mut load = Load::new(
        service(&[0, 1, 0, 0, 1]),
        &mut allocator,
        Some(&mut table),
        0x101,
        0x123456,
    );
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x502E0 })
    );
    assert_eq!(events, [Event::Poll { pc: 0x502E0 }]);
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x503FC })
    );
    let first = events.clone();
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x503FC })
    );
    assert_eq!(events.len(), first.len() + 1);
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Returned(0xD000))
    );
    assert_eq!(load.step(|e| events.push(e)), Err(Error::Terminal));
    drop(load);
    assert_eq!(allocator.snapshot().cursor, 0x1140);
    assert_eq!(table.header, [3, 0, 0, 0xE000]);
    assert_eq!(
        [table.w(0, 16), table.w(1, 16), table.w(2, 16)],
        [0x1000, 0x1031, 0x101030]
    );
    assert_eq!(
        [table.w(0, 0), table.w(1, 0), table.w(2, 0)],
        [84, 0xFFFF * 28, 56]
    );
    assert_eq!(
        [table.h(0, 8), table.h(1, 8), table.h(2, 8)],
        [0, 0x4000, 0]
    );
    assert_eq!(
        [table.h(0, 12), table.h(1, 12), table.h(2, 12)],
        [0x2001, 0x2034, 0x1357]
    );
    assert_eq!(
        [table.h(0, 14), table.h(1, 14), table.h(2, 14)],
        [5, 4, 0x8004]
    );
    let pcs: Vec<_> = first
        .iter()
        .filter_map(|e| {
            if let Event::Store(s) = e {
                Some(s.pc)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        pcs,
        [
            0x5032C, 0x50334, 0x50358, 0x50378, 0x503A4, 0x503E0, 0x50358, 0x50378, 0x503A4,
            0x50358, 0x50378
        ]
    );
    assert_eq!(
        first
            .iter()
            .filter(|e| matches!(e, Event::Enqueue(_)))
            .count(),
        1
    );
}
#[test]
fn null_context_and_exhausted_allocation_return_without_resource_access() {
    let mut allocator = spu();
    let before = allocator.snapshot();
    let mut load = Load::<_, Table>::new(Service::default(), &mut allocator, None, 0x100, 0x2000);
    assert_eq!(
        load.step(|_| panic!("null context effect")),
        Ok(Progress::Returned(0))
    );
    drop(load);
    assert_eq!(allocator.snapshot(), before);
    let mut events = Vec::new();
    let mut load = Load::<_, Table>::new(service(&[1]), &mut allocator, None, 0x80000, 0x2000);
    assert_eq!(load.step(|e| events.push(e)), Ok(Progress::Returned(0)));
    drop(load);
    assert_eq!(allocator.snapshot(), before);
    assert_eq!(events, [Event::Poll { pc: 0x502E0 }]);
}
#[test]
fn count_read_and_null_resource_fail_after_allocation_and_transfer_before_header_stores() {
    for null in [false, true] {
        let mut allocator = spu();
        let mut table = table();
        table.fail_count = true;
        let mut events = Vec::new();
        let mut load = Load::new(
            service(&[1]),
            &mut allocator,
            (!null).then_some(&mut table),
            0x101,
            0x123456,
        );
        let result = load.step(|e| events.push(e));
        assert_eq!(
            result,
            if null {
                Err(Error::NullResource)
            } else {
                Err(Error::Resource("count"))
            }
        );
        assert_eq!(load.step(|_| panic!("retry")), Err(Error::Terminal));
        drop(load);
        assert_eq!(allocator.snapshot().cursor, 0x1140);
        assert_eq!(table.header, [3, 0x1234, 0xABCD, 0xE000]);
        assert_eq!(events.len(), 3);
        assert!(matches!(events[1], Event::Spu(_)));
        assert_eq!(
            events[2],
            Event::Enqueue(sound_transfer::Input {
                chunk: 0,
                source: 0x123456,
                destination: 0x1000,
                bytes: 0x101
            })
        );
    }
}
#[test]
fn backend_and_final_poll_errors_retain_exact_prefix_and_are_terminal() {
    for fail_enqueue in [false, true] {
        let mut allocator = spu();
        let mut table = table();
        let mut s = service(&[1]);
        s.fail_enqueue = fail_enqueue;
        s.polls.push_back(Err("poll"));
        let mut events = Vec::new();
        let mut load = Load::new(s, &mut allocator, Some(&mut table), 0x101, 0x123456);
        assert_eq!(
            load.step(|e| events.push(e)),
            Err(Error::Transfer(if fail_enqueue {
                "enqueue"
            } else {
                "poll"
            }))
        );
        assert_eq!(load.step(|_| panic!("retry")), Err(Error::Terminal));
        drop(load);
        assert_eq!(allocator.snapshot().cursor, 0x1140);
        assert_eq!(table.header[1], if fail_enqueue { 0x1234 } else { 0 });
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Store(_)))
                .count(),
            if fail_enqueue { 0 } else { 11 }
        );
    }
}
#[test]
fn zero_count_still_clears_both_header_words_and_waits_for_transfer() {
    let mut allocator = spu();
    let mut table = table();
    table.header[0] = 0;
    let before = table.rows.clone();
    let mut events = Vec::new();
    let mut load = Load::new(
        service(&[1, 0, 1]),
        &mut allocator,
        Some(&mut table),
        0,
        0x123456,
    );
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x503FC })
    );
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Returned(0xD000))
    );
    drop(load);
    assert_eq!(table.rows, before);
    assert_eq!(table.header, [0, 0, 0, 0xE000]);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Store(_)))
            .count(),
        2
    );
}

struct Init;
impl hp2_potter_actors::sound_context_services::ContextPlatform for Init {
    fn bind_context(
        &mut self,
        _: &hp2_potter_actors::sound_context_init::ContextInitState,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    type Error = &'static str;
    fn initialize_62a7c(
        &mut self,
        _: &hp2_potter_actors::sound_context_init::ContextInitInput,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
    fn voice_call(
        &mut self,
        _: hp2_potter_actors::sound_voice_init::VoiceServiceCall,
        _: hp2_potter_actors::sound_voice_init::VoiceServicePayload<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}
#[derive(Default)]
struct Dma {
    calls: Vec<sound_transfer::Call>,
}
impl sound_transfer::Backend<hp2_potter_actors::sound_loader_storage::LoaderStorage> for Dma {
    type Error = &'static str;
    fn call(
        &mut self,
        call: sound_transfer::Call,
        _: &mut hp2_potter_actors::sound_context_init::ContextInitState,
        _: &mut hp2_potter_actors::sound_voice_init::SoundVoiceInit,
        _: &mut hp2_potter_actors::sound_loader_storage::LoaderStorage,
        _: &mut dyn FnMut(sound_transfer::Event),
    ) -> Result<(), Self::Error> {
        self.calls.push(call);
        Ok(())
    }
}
#[test]
fn actual_command_pool_stays_busy_until_real_irq_then_same_load_returns() {
    use hp2_potter_actors::sound_context_init::{ContextInitInput, ContextInitState};
    use hp2_potter_actors::sound_context_services::NativeContextServices;
    use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
    let mut context = ContextInitState::new();
    let mut cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    });
    let mut allocator = spu();
    let mut service = NativeContextServices::new(
        Init,
        [
            0, 0x26C0, 0x2328, 0x4840, 0x6FE0, 0xADE0, 0xF6C0, 0x18040, 0x18040, 0x1BA0,
        ],
    );
    context
        .construct_with_service(
            ContextInitInput {
                existing_context: 0,
                word_00: 24,
                word_04: 1,
                word_08: 0x80000000,
                word_0c: 2,
            },
            &mut cpu,
            &mut allocator,
            &mut service,
        )
        .unwrap();
    let (_, voices) = service.into_parts();
    let mut voices = voices.unwrap();
    let mut chunks = hp2_potter_actors::sound_loader_storage::LoaderStorage::new();
    let mut backend = Dma::default();
    let mut table = table();
    let mut events = Vec::new();
    let head = context.context_word(0x38).unwrap().unwrap();
    let index = voices.command_index(head).unwrap();
    let next = voices.commands()[index].word(0).unwrap().unwrap();
    let base = allocator.snapshot().cursor;
    let transfers = NativeTransfers::new(&mut context, &mut voices, &mut chunks, &mut backend);
    let mut load = Load::new(transfers, &mut allocator, Some(&mut table), 0x101, 0xBB000);
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x503FC })
    );
    let prefix = events.len();
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Waiting { pc: 0x503FC })
    );
    assert_eq!(events.len(), prefix + 1);
    assert_eq!(load.complete_irq(|e| events.push(e)), Ok(0));
    assert_eq!(
        load.step(|e| events.push(e)),
        Ok(Progress::Returned(0xD000))
    );
    assert_eq!(
        load.complete_irq(|_| panic!("completed")),
        Err(Error::Terminal)
    );
    assert_eq!(context.context_word(0x38).unwrap(), Some(next));
    assert_eq!(context.context_word(0x3C).unwrap(), Some(next));
    assert_eq!(voices.commands()[index].word(4), Some(Some(0)));
    assert_eq!(voices.commands()[index].word(8), Some(Some(0x140)));
    assert_eq!(
        backend.calls,
        [
            sound_transfer::Call::SetAddress(base),
            sound_transfer::Call::Write {
                source: 0xBB000,
                bytes: 0x140
            }
        ]
    );
    assert_eq!(allocator.snapshot().cursor, base + 0x140);
}
#[test]
fn source_words_cover_poll_transfer_delay_stores_and_unsigned_loop() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x502E0, 0x0C013245u32),
        (0x502F8, 0x0C0131AF),
        (0x50318, 0x0C013252),
        (0x5031C, 0xAFB40010),
        (0x50324, 0x8E420000),
        (0x5032C, 0xAE400008),
        (0x50334, 0xAE400004),
        (0x50358, 0xAC620010),
        (0x50378, 0xAC820000),
        (0x5039C, 0x01054021),
        (0x503A4, 0xA482000E),
        (0x503E0, 0xA462000C),
        (0x503E4, 0x8E420000),
        (0x503EC, 0x00E2102B),
        (0x503F4, 0x24C60014),
        (0x503FC, 0x0C013245),
        (0x50408, 0x02401021),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:08X}"
        );
    }
}
