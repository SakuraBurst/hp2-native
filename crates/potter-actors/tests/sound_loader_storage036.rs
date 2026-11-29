use hp2_potter_actors::sound_init::{SoundAllocatorState, SoundInitAllocator};
use hp2_potter_actors::sound_loader_storage::{Error, Event, LoaderStorage};
use hp2_potter_actors::sound_spsx_load::DescriptorError;
use hp2_potter_actors::sound_transfer::Chunks;
fn cpu(cursor: u32) -> SoundInitAllocator {
    SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: u32::MAX,
        cursor,
    })
}
#[test]
fn tail_allocations_publish_actual_pointers_and_keep_buffer_bytes_unknown() {
    let mut state = LoaderStorage::new();
    let mut cpu = cpu(0xAF3A4);
    let mut events = Vec::new();
    state.allocate_tail(&mut cpu, |e| events.push(e)).unwrap();
    assert_eq!(state.chunk_global(), Some(0xAF3A4));
    assert_eq!(state.read_global(), Some(0xAF40C));
    assert_eq!(cpu.state().cursor, 0xB340C);
    assert_eq!(events.len(), 4);
    assert!(matches!(events[0], Event::Cpu(_)));
    assert!(
        matches!(events[1],Event::Store(s) if s.pc==0x523F0&&s.address==0x7D9F0&&s.value==0xAF3A4)
    );
    assert!(matches!(events[2], Event::Cpu(_)));
    assert!(
        matches!(events[3],Event::Store(s) if s.pc==0x52408&&s.address==0x7DA2C&&s.value==0xAF40C)
    );
    assert!(state.chunk().unwrap().bytes().iter().all(Option::is_none));
    assert_eq!(state.buffer().len(), 0x4000);
    assert!(state.buffer().iter().all(Option::is_none));
    assert_eq!(
        state.allocate_tail(&mut cpu, |_| panic!("retry effect")),
        Err(Error::AlreadyStarted)
    );
    state.prepare_language_chunk(|e| events.push(e)).unwrap();
    let chunk = state.chunk().unwrap();
    assert_eq!(chunk.word(0x54), Ok(Some(0xAF40C)));
    assert_eq!(chunk.word(0x4C), Ok(Some(0x4000)));
    assert_eq!(chunk.word(4), Ok(Some(2)));
    assert_eq!(chunk.word(0xC), Ok(Some(1)));
    assert_eq!(chunk.word(0), Ok(None));
    assert_eq!(
        events[4..]
            .iter()
            .map(|e| match e {
                Event::Store(s) => s.pc,
                _ => panic!(),
            })
            .collect::<Vec<_>>(),
        [0x52958, 0x52960, 0x52968, 0x5296C]
    );
}
#[test]
fn null_and_unaligned_allocations_are_published_but_later_dereference_is_rejected() {
    for cursor in [0, 0x1001] {
        let mut state = LoaderStorage::new();
        let mut cpu = cpu(cursor);
        state.allocate_tail(&mut cpu, |_| {}).unwrap();
        assert_eq!(state.chunk_global(), Some(cursor));
        let error = state
            .prepare_language_chunk(|_| panic!("invalid store"))
            .unwrap_err();
        assert_eq!(
            error,
            Error::Descriptor(if cursor == 0 {
                DescriptorError::NullPointer { pc: 0x52958 }
            } else {
                DescriptorError::MisalignedPointer {
                    pc: 0x52958,
                    address: 0x1055,
                }
            })
        );
        assert!(state.chunk().unwrap().bytes().iter().all(Option::is_none));
    }
    let mut state = LoaderStorage::new();
    let mut cpu = cpu(0xFFFFFF98);
    state.allocate_tail(&mut cpu, |_| {}).unwrap();
    assert_eq!(state.chunk_global(), Some(0xFFFFFF98));
    assert_eq!(state.read_global(), Some(0));
    assert!(state.buffer().is_empty());
    state.prepare_language_chunk(|_| {}).unwrap();
    assert_eq!(state.chunk().unwrap().word(0x54), Ok(Some(0)));
}
#[test]
fn transfer_descriptor_adapter_uses_the_same_chunk_and_rejects_foreign_pointer() {
    let mut state = LoaderStorage::new();
    assert_eq!(state.word(0, 0, 0), Err(Error::MissingAllocation));
    state.allocate_tail(&mut cpu(0x2000), |_| {}).unwrap();
    assert_eq!(
        state.word(0x2000, 0x20, 0x4C88C),
        Err(Error::Descriptor(DescriptorError::MissingWord {
            pc: 0x4C88C,
            offset: 0x20
        }))
    );
    state.store(0x2000, 0x20, 0x4C89C, 123).unwrap();
    assert_eq!(state.chunk().unwrap().word(0x20), Ok(Some(123)));
    assert_eq!(
        state.store(0x3000, 0x20, 0x4C89C, 456),
        Err(Error::ForeignChunk {
            pc: 0x4C89C,
            address: 0x3000
        })
    );
    assert_eq!(state.word(0x2000, 0x20, 0), Ok(123));
}
#[test]
fn original_source_anchors_cover_tail_and_language_chunk_writers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let game = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x523E8, 0x0C0041FB),
        (0x523EC, 0x24040068),
        (0x523F0, 0xAF8210D8),
        (0x523F4, 0x0C0041FB),
        (0x523F8, 0x24044000),
        (0x52408, 0xAF821114),
        (0x52958, 0xAC820054),
        (0x52960, 0xAC82004C),
        (0x52968, 0xAC820004),
        (0x5296C, 0xAC87000C),
    ] {
        assert_eq!(
            u32::from_le_bytes(game[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "PC {pc:X}"
        );
    }
}
