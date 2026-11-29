//! Native MODE1 composition on shared owners; scalar resource coordinates remain component inputs.
use super::*;
use crate::sound_ordinary_resources::{self as ordinary, Descriptors, Headers};
use crate::sound_spsx_load::{self as spsx, OrdinaryResourceTable};
struct Header([u32; 4]);
impl Headers for Header {
    type Error = std::convert::Infallible;
    fn address(&self, _: usize) -> Result<u32, Self::Error> {
        Ok(0xD000)
    }
    fn word(&self, _: u32, _: usize, offset: u8) -> Result<u32, Self::Error> {
        Ok(self.0[usize::from(offset) / 4])
    }
    fn store(&mut self, _: u32, _: usize, offset: u8, value: u32) -> Result<(), Self::Error> {
        self.0[usize::from(offset) / 4] = value;
        Ok(())
    }
}
fn descriptors() -> Descriptors {
    let mut bytes = [0u8; 20];
    bytes[16..20].copy_from_slice(&2048u32.to_le_bytes());
    Descriptors::from_records(0xD100, 1, &bytes).unwrap()
}
fn input(budget: usize) -> SpsxInput {
    SpsxInput {
        load: spsx::LoadInput {
            mode: 1,
            file_position: 5 * 2048,
            requested_bytes: 2048,
        },
        parameter_address: 0x1FF000,
        budget,
    }
}
#[test]
fn mode1_sets_actual_cd_mode_enqueues_read_and_relocates_actual_descriptors() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu) = setup_with_spu(false);
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut header = Header([1, 23, 45, 0xD100]);
    let mut rows = descriptors();
    let mut table = ordinary::Table::new(&mut header, 3, &mut rows).unwrap();
    assert_ne!(platform.backend().cd_sdk().mode_659dc().unwrap(), 0xA0);
    let previous_events = platform.backend().events.borrow().len();
    let base = spu.snapshot().cursor;
    let mut events = Vec::new();
    assert_eq!(
        platform
            .load_spsx(
                SpsxOwners {
                    context: &mut context,
                    loader: &mut loader,
                    allocator: &mut spu,
                    resource: Some(&mut table)
                },
                input(64),
                &mut |e| events.push(e)
            )
            .unwrap(),
        0xD000
    );
    assert_eq!(platform.backend().cd_sdk().mode_659dc().unwrap(), 0xA0);
    assert_eq!(spu.snapshot().cursor, base + 2048);
    assert_eq!(context.context_word(0xB4).unwrap(), Some(base));
    assert_eq!(table.header_word(4, 0).unwrap(), 0);
    assert_eq!(table.header_word(8, 0).unwrap(), 0);
    assert_eq!(table.descriptor_word(0, 16, 0).unwrap(), base);
    assert_eq!(table.descriptor_word(0, 0, 0).unwrap(), 3584);
    assert_eq!(table.descriptor_half(0, 8, 0).unwrap(), 0x4000);
    for (offset, value) in [(0x10, 0), (0x14, 6 * 2048), (0x28, 2048), (0x58, base)] {
        assert_eq!(loader.chunk().unwrap().word(offset).unwrap(), Some(value));
    }
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, spsx::Event::Buffer(_)))
            .count(),
        9
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, spsx::Event::Read(_)))
            .count(),
        1
    );
    assert!(loader.chunk().unwrap().buffer_id().is_some());
    for _ in 0..16 {
        platform.progress_cd(&mut context, &mut loader, 64).unwrap();
    }
    assert_eq!(loader.chunk().unwrap().word(0x24).unwrap(), Some(2048));
    assert_eq!(
        loader.buffer()[..2048],
        raw_sector(5)[24..2072]
            .iter()
            .copied()
            .map(Some)
            .collect::<Vec<_>>()
    );
    let (_, _, _, mut machine, _) = platform.into_parts();
    let events = machine.take_events();
    assert!(events[previous_events..].iter().any(|e| matches!(e, Event::Cd(native::Event::Command { command: 14, parameters }) if parameters == &[0xA0])));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Dma3Latched { .. }))
            .count(),
        2
    );
    println!(
        "native MODE1 entry: actual Setmode/ReadN/2 DMA3 callbacks, 9 buffer stores, same mutable descriptor, no external mode/completion results"
    );
}
#[test]
fn null_resource_fails_after_the_real_read_and_post_call_descriptor_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu) = setup_with_spu(false);
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut events = Vec::new();
    let result = platform.load_spsx::<ordinary::Table<'_, Header>>(
        SpsxOwners {
            context: &mut context,
            loader: &mut loader,
            allocator: &mut spu,
            resource: None,
        },
        input(64),
        &mut |e| events.push(e),
    );
    assert!(matches!(result, Err(SpsxLoadError::NullResource)));
    assert!(platform.is_terminal());
    assert_eq!(loader.chunk().unwrap().word(0x10).unwrap(), Some(0));
    assert_eq!(loader.chunk().unwrap().word(0x14).unwrap(), Some(6 * 2048));
    assert!(matches!(
        events.last(),
        Some(spsx::Event::Store(spsx::Store { pc: 0x504F8, .. }))
    ));
    assert_ne!(context.context_word(0xD4).unwrap(), Some(0));
    let count = events.len();
    assert!(
        platform
            .load_spsx::<ordinary::Table<'_, Header>>(
                SpsxOwners {
                    context: &mut context,
                    loader: &mut loader,
                    allocator: &mut spu,
                    resource: None
                },
                input(64),
                &mut |e| events.push(e)
            )
            .is_err()
    );
    assert_eq!(events.len(), count);
}
#[test]
fn foreign_owners_fail_before_spu_or_buffer_prefix_and_do_not_poison_local_work() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu) = setup_with_spu(false);
    let (_, mut foreign, mut foreign_loader, _) = setup_with_spu(false);
    let before = spu.snapshot();
    let mut events = Vec::new();
    assert!(matches!(
        platform.load_spsx::<ordinary::Table<'_, Header>>(
            SpsxOwners {
                context: &mut foreign,
                loader: &mut foreign_loader,
                allocator: &mut spu,
                resource: None
            },
            input(64),
            &mut |e| events.push(e)
        ),
        Err(SpsxLoadError::NativeCd(Error::ForeignSoundOwner))
    ));
    assert!(!platform.is_terminal());
    assert!(matches!(
        platform.load_spsx::<ordinary::Table<'_, Header>>(
            SpsxOwners {
                context: &mut context,
                loader: &mut foreign_loader,
                allocator: &mut spu,
                resource: None
            },
            input(64),
            &mut |e| events.push(e)
        ),
        Err(SpsxLoadError::NativeCd(Error::ForeignSoundOwner))
    ));
    assert!(!platform.is_terminal());
    assert_eq!(spu.snapshot(), before);
    assert!(events.is_empty());
    assert_eq!(
        platform
            .cd_call(&mut context, &mut loader, CdCall::Status, 64)
            .unwrap(),
        Some(2)
    );
}
#[test]
fn buffer_mode_budget_failure_retains_allocation_but_no_chunk_or_read_suffix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu) = setup_with_spu(false);
    loader.prepare_language_chunk(|_| {}).unwrap();
    let before = spu.snapshot().cursor;
    let mut events = Vec::new();
    assert!(matches!(
        platform.load_spsx::<ordinary::Table<'_, Header>>(
            SpsxOwners {
                context: &mut context,
                loader: &mut loader,
                allocator: &mut spu,
                resource: None
            },
            input(0),
            &mut |e| events.push(e)
        ),
        Err(SpsxLoadError::BufferRequest(
            crate::sound_buffer::RequestError::LoopBudgetExhausted { attempts: 0, .. }
        ))
    ));
    assert_eq!(spu.snapshot().cursor, before + 2048);
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, spsx::Event::Buffer(_)))
            .count(),
        9
    );
    assert!(!events.iter().any(|e| matches!(e, spsx::Event::Read(_))));
    assert_eq!(loader.chunk().unwrap().word(0).unwrap(), None);
    assert!(platform.is_terminal());
}

#[test]
fn foreign_spu_allocator_at_equal_descriptor_address_is_rejected_before_every_effect() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, spu) = setup_with_spu(false);
    let (_, _, _, mut other) = setup_with_spu(false);
    let before = spu.snapshot();
    let foreign_before = other.snapshot();
    assert_eq!(before, foreign_before);
    let events = platform.backend().events.borrow().len();
    assert!(matches!(
        platform.load_spsx::<ordinary::Table<'_, Header>>(
            SpsxOwners {
                context: &mut context,
                loader: &mut loader,
                allocator: &mut other,
                resource: None
            },
            input(64),
            &mut |_| panic!("unexpected source effect")
        ),
        Err(SpsxLoadError::NativeCd(Error::ForeignSoundOwner))
    ));
    assert!(!platform.is_terminal());
    assert_eq!(spu.snapshot(), before);
    assert_eq!(other.snapshot(), foreign_before);
    assert_eq!(platform.backend().events.borrow().len(), events);
}
#[test]
fn actual_cd_payload_flows_through_chunk_service_dma4_irq_and_release() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu, mut voices) = setup_all(false);
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut header = Header([1, 23, 45, 0xD100]);
    let mut rows = descriptors();
    let mut table = ordinary::Table::new(&mut header, 3, &mut rows).unwrap();
    let base = spu.snapshot().cursor;
    platform
        .load_spsx(
            SpsxOwners {
                context: &mut context,
                loader: &mut loader,
                allocator: &mut spu,
                resource: Some(&mut table),
            },
            input(64),
            &mut |_| {},
        )
        .unwrap();
    let address = loader.chunk_global().unwrap();
    let mut result = None;
    for _ in 0..64 {
        // advance_samples progresses devices on each of the frame's 735 SPU samples.
        // Service sees the resulting IRQs, including the CD Pause ACK, on that cadence.
        for _ in 0..735 {
            platform
                .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Progress)
                .unwrap();
        }
        platform
            .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Deferred)
            .unwrap();
        let value = platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                64,
                IoCall::Service(address),
            )
            .unwrap();
        if value == Some(0) {
            result = value;
            break;
        }
    }
    assert_eq!(result, Some(0));
    assert_eq!(loader.chunk().unwrap().word(0x20).unwrap(), Some(0));
    assert_eq!(loader.chunk().unwrap().word(0x38).unwrap(), Some(2048));
    assert_eq!(
        platform.backend().spu().ram_bytes(base, 2048).unwrap(),
        raw_sector(5)[24..2072]
    );
    let (_, _, _, mut machine, _) = platform.into_parts();
    let events = machine.take_events();
    assert!(events.iter().any(|e| matches!(e, Event::Transfer(crate::sound_transfer::Event::Chunk(store)) if store.pc == 0x4CAA0)));
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Buffer(_)))
            .count(),
        2
    );
    println!(
        "native chunk: CD payload -> same loader bytes -> DMA4 SPU -> 4CA2C IRQ completion -> 506CC release; no completion inputs"
    );
}

#[test]
fn chunk_multiread_preserves_the_actual_full_last_cd_sector() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, mut spu, mut voices) = setup_all(false);
    loader.prepare_language_chunk(|_| {}).unwrap();
    let mut header = Header([1, 0, 0, 0xD100]);
    let mut raw = [0u8; 20];
    raw[16..20].copy_from_slice(&0xA590u32.to_le_bytes());
    let mut rows = Descriptors::from_records(0xD100, 1, &raw).unwrap();
    let mut table = ordinary::Table::new(&mut header, 3, &mut rows).unwrap();
    let base = spu.snapshot().cursor;
    let mut load = input(64);
    load.load.requested_bytes = 0xA590;
    platform
        .load_spsx(
            SpsxOwners {
                context: &mut context,
                loader: &mut loader,
                allocator: &mut spu,
                resource: Some(&mut table),
            },
            load,
            &mut |_| {},
        )
        .unwrap();
    let address = loader.chunk_global().unwrap();
    let mut returned = false;
    for _ in 0..512 {
        // advance_samples progresses devices on each of the frame's 735 SPU samples.
        // Service sees the resulting IRQs, including the CD Pause ACK, on that cadence.
        for _ in 0..735 {
            platform
                .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Progress)
                .unwrap();
        }
        platform
            .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Deferred)
            .unwrap();
        if platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                64,
                IoCall::Service(address),
            )
            .unwrap()
            == Some(0)
        {
            returned = true;
            break;
        }
    }
    assert!(returned);
    let expected: Vec<_> = (5..26)
        .flat_map(|sector| raw_sector(sector)[24..2072].to_vec())
        .take(0xA590)
        .collect();
    assert_eq!(
        platform.backend().spu().ram_bytes(base, 0xA590).unwrap(),
        expected
    );
    let tail: Vec<_> = loader.buffer()[0x2590..0x25C0]
        .iter()
        .map(|b| b.unwrap())
        .collect();
    assert_eq!(
        platform
            .backend()
            .spu()
            .ram_bytes(base + 0xA590, 48)
            .unwrap(),
        tail
    );
    assert_eq!(loader.chunk().unwrap().word(0x38).unwrap(), Some(0xA800));
    assert_eq!(loader.chunk().unwrap().word(0x10).unwrap(), Some(0));
    let (_, _, _, mut machine, _) = platform.into_parts();
    let events = machine.take_events();
    let reads: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::ChunkService(crate::sound_chunk_service::Event::Call {
                call:
                    crate::sound_chunk_service::Call::Read4D1C8 {
                        position, bytes, ..
                    },
                ..
            }) => Some((*position, *bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(
        reads,
        [(5 * 2048 + 0x4000, 0x4000), (5 * 2048 + 0x8000, 0x2590)]
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Dma3Latched { .. }))
            .count(),
        42
    );
    // 4D094 adds the whole sector to +24; 506CC transfers that actual count.
    // The SPU allocation rounded to A5C0, while the source algorithm uploads all A800 sector bytes.
    let transferred: u32 = events
        .iter()
        .filter_map(|e| match e {
            Event::Dma4(crate::sound_native_dma4::Event::PayloadCopied {
                bytes,
                destination,
                ..
            }) if *destination >= base => Some(*bytes),
            _ => None,
        })
        .sum();
    assert_eq!(transferred, 0xA800);
    assert_eq!(spu.snapshot().cursor, base + 0xA5C0);
    let expected_full: Vec<_> = (5..26)
        .flat_map(|sector| raw_sector(sector)[24..2072].to_vec())
        .collect();
    assert_eq!(
        machine.spu().ram_bytes(base, 0xA800).unwrap(),
        expected_full
    );
    let source = hp2_test_data::us_gam().unwrap();
    assert_eq!(
        u32::from_le_bytes(
            source[0x4D094 - 0xF800..0x4D098 - 0xF800]
                .try_into()
                .unwrap()
        ),
        0x24420800
    );
    println!(
        "native MODE1 multiread: requested=42384, SPU allocation=42432, actual full-sector upload=43008, CD sectors=21/DMA3=42, subsequent reads=2; source 4D094 adds 2048 to chunk24"
    );
}

#[test]
fn a_constructed_spu_owner_cannot_be_claimed_by_a_second_context() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (_, _, _, mut spu) = setup_with_spu(false);
    let mut other = ContextInitState::new();
    let mut cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    });
    let before_cpu = cpu.state();
    let before_spu = spu.snapshot();
    let error = other
        .construct(
            ContextInitInput {
                existing_context: 0,
                word_00: 24,
                word_04: 1,
                word_08: 0x80000000,
                word_0c: 2,
            },
            &mut cpu,
            &mut spu,
        )
        .unwrap_err();
    assert!(matches!(
        error.error,
        crate::sound_context_init::ContextInitError::SpuInitialize(
            crate::sound_spu_allocator::SpuAllocatorError::ForeignContext
        )
    ));
    assert!(error.prefix.events.is_empty());
    assert_eq!(cpu.state(), before_cpu);
    assert_eq!(spu.snapshot(), before_spu);
    assert_eq!(other.global_context(), 0);
}

#[test]
fn deferred_dma_completion_starts_the_next_command_once_after_the_head_store() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use crate::sound_native_dma4::Event as Dma;
    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    let chunk = loader.chunk_global().unwrap();
    let source = {
        let (descriptor, source, bytes) = loader.parts_mut().unwrap();
        for (offset, value) in [(0, 1), (0x20, 0), (0x34, 0), (0x5C, 7)] {
            descriptor.store_word_at(0, offset, value).unwrap();
        }
        bytes.fill(Some(0));
        source
    };
    let first = context.context_word(0x38).unwrap().unwrap();
    let next = voices.commands()[0].word(0).unwrap().unwrap();
    let address = context.core().global_context();
    let amount = 0x400;
    for (offset, destination) in [(0, 0x9010), (amount, 0xD010)] {
        platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                64,
                IoCall::Transfer {
                    pc: 0,
                    context: address,
                    input: crate::sound_transfer::Input {
                        chunk,
                        source: source + offset,
                        destination,
                        bytes: amount,
                    },
                },
            )
            .unwrap();
    }
    assert_eq!(context.context_word(0x38).unwrap(), Some(first));
    // Deliver N's real latched IRQ while the game critical depth is nonzero.
    context.store_core_word(0, 0x30, 1, &mut |_| {}).unwrap();
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Progress)
        .unwrap();
    context.store_core_word(0, 0x30, 0, &mut |_| {}).unwrap();
    assert_eq!(context.context_word(0x34).unwrap(), Some(1));
    let before = platform.backend().event_snapshot().len();
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Deferred)
        .unwrap();
    assert_eq!(context.context_word(0x38).unwrap(), Some(next));
    assert_eq!(context.context_word(0x34).unwrap(), Some(0));
    for offset in [0x20, 0x34] {
        assert_eq!(loader.chunk().unwrap().word(offset).unwrap(), Some(amount));
    }
    let events = platform.backend().event_snapshot();
    let armed: Vec<_> = events[before..]
        .iter()
        .filter_map(|e| match e {
            Event::Dma4(Dma::Armed {
                source,
                destination,
                bytes,
                ..
            }) => Some((*source, *destination, *bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(armed, [(source + amount, 0xD010, amount)]);
    for offset in [0x20, 0x34] {
        assert_eq!(
            events[before..]
                .iter()
                .filter(|e| matches!(e,
            Event::Transfer(crate::sound_transfer::Event::Chunk(s))
                if s.address == chunk + offset && s.value == amount))
                .count(),
            1
        );
    }
    // The next ordinary device step completes N+1 against its now-current head.
    for _ in 0..2 {
        platform
            .io_operation(&mut context, &mut loader, &mut voices, 64, IoCall::Progress)
            .unwrap();
    }
    for offset in [0x20, 0x34] {
        assert_eq!(
            loader.chunk().unwrap().word(offset).unwrap(),
            Some(2 * amount)
        );
    }
    assert_eq!(
        context.context_word(0x38).unwrap(),
        context.context_word(0x3C).unwrap()
    );
    assert_eq!(
        platform
            .backend()
            .event_snapshot()
            .iter()
            .filter(|e| matches!(e, Event::Dma4(Dma::Armed { .. })))
            .count(),
        2
    );
}
