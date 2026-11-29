#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]
//! Explicit descriptor inputs; command/IRQ/DMA/queue effects execute native source paths.
use super::*;
mod archive;
mod timing;
use crate::sound_context_init::ContextInitInput;
use crate::sound_context_services::NativeContextServices;
use crate::sound_init::{SoundAllocatorState, SoundInitAllocator};
use crate::sound_sdk_platform::{self, Platform};
use crate::sound_spu_allocator::{SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot};
const LIMITS: vsync::Limits = vsync::Limits {
    timer_pairs: 2,
    parity_reads: 2,
    counter_reads: 32769,
};
type TestPlatform = Platform<Machine, fn(sound_sdk_platform::Event)>;
struct Source {
    fail: bool,
}
fn raw_sector(lba: u32) -> [u8; 2352] {
    let mut raw = [0u8; 2352];
    for (i, b) in raw.iter_mut().enumerate() {
        *b = (i as u8).wrapping_mul(17).wrapping_add(lba as u8);
    }
    raw[12..15].copy_from_slice(&crate::sound_cd_dispatch::cd_int_to_pos(lba));
    raw[15] = 2;
    raw
}
impl native::SectorSource for Source {
    type Error = std::io::Error;
    fn sector_count(&self) -> u32 {
        100
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        if self.fail {
            Err(std::io::Error::other("injected checked source failure"))
        } else {
            Ok(raw_sector(lba))
        }
    }
}
fn setup(fail: bool) -> (TestPlatform, SoundContextOwner, LoaderStorage) {
    let (platform, context, loader, _) = setup_with_spu(fail);
    (platform, context, loader)
}
fn setup_with_spu(fail: bool) -> (TestPlatform, SoundContextOwner, LoaderStorage, SpuAllocator) {
    let (platform, owner, loader, spu, _) = setup_all(fail);
    (platform, owner, loader, spu)
}
fn setup_all(
    fail: bool,
) -> (
    TestPlatform,
    SoundContextOwner,
    LoaderStorage,
    SpuAllocator,
    crate::sound_voice_init::SoundVoiceInit,
) {
    let source = hp2_test_data::us_gam().unwrap();
    let mut clock = Clock::native_epoch();
    clock.gp1(0).unwrap();
    clock.gp1(0x08000002).unwrap();
    let mut machine = Machine::from_us_gam(&source, clock).unwrap();
    machine.initialize().unwrap();
    let mut platform = Platform::from_us_gam(
        &source,
        machine,
        LIMITS,
        (|_| {}) as fn(sound_sdk_platform::Event),
    )
    .unwrap();
    assert_eq!(platform.initialize_cd(Source { fail }, 32).unwrap(), 0);
    let reservation = std::array::from_fn(|index| {
        u32::from_le_bytes(
            source[0x7D928 - 0xF800 + index * 4..0x7D92C - 0xF800 + index * 4]
                .try_into()
                .unwrap(),
        )
    });
    let mut service = NativeContextServices::new(platform, reservation);
    let mut context = ContextInitState::new();
    let mut cpu = SoundInitAllocator::new(SoundAllocatorState {
        min: 0,
        max: 0x200000,
        cursor: 0x9579C,
    });
    let mut spu = SpuAllocator::new(SpuAllocatorInput {
        guest_base: 0x7D918,
        snapshot: SpuAllocatorSnapshot {
            min: 0,
            max: 0,
            cursor: 0,
            limit: 0,
        },
    });
    context
        .construct_with_service_observed(
            ContextInitInput {
                existing_context: 0,
                word_00: 24,
                word_04: 1,
                word_08: 0x80000000,
                word_0c: 2,
            },
            &mut cpu,
            &mut spu,
            &mut service,
            |_| {},
        )
        .unwrap();
    let (platform, voices) = service.into_parts();
    let voices = voices.unwrap();
    assert_eq!(voices.voices().len(), 24);
    // Explicit component loader allocations; this does not claim full 52324/SPSX loading history.
    let chunk = cpu.allocate_aligned_observed(0x68, 0x523E8, &mut |_| {});
    let buffer = cpu.allocate_aligned_observed(0x4000, 0x523F4, &mut |_| {});
    let loader = LoaderStorage::from_allocated(
        crate::sound_spsx_load::ChunkDescriptor::new(chunk),
        buffer,
        vec![None; 0x4000],
        context.identity(),
    );
    (
        platform,
        SoundContextOwner::from_constructor(context).unwrap(),
        loader,
        spu,
        voices,
    )
}
fn prepare(platform: &mut TestPlatform, owner: &mut SoundContextOwner, loader: &mut LoaderStorage) {
    assert_eq!(
        platform
            .cd_call(
                owner,
                loader,
                CdCall::Complete {
                    command: 14,
                    parameters: Some(sdk::Parameters::Known {
                        address: 0x1FF000,
                        bytes: &[0xA0]
                    })
                },
                32
            )
            .unwrap(),
        Some(1)
    );
    let actual_mode = platform.backend().cd_sdk().mode_659dc().unwrap();
    let request = owner
        .request_buffer(
            loader.read_global().unwrap(),
            0x4000,
            32,
            &mut || actual_mode,
            &mut |_, _, _| Err::<u32, _>("unexpected critical call after actual Setmode"),
            |_| {},
        )
        .unwrap();
    let crate::sound_buffer::RequestOutcome::Allocated(id) = request else {
        panic!()
    };
    let (chunk, _, _) = loader.parts_mut().unwrap();
    // Explicit descriptor component inputs, not evidence-derived payload or queue completion.
    for (offset, value) in [
        (0, id.guest_address()),
        (4, 2),
        (8, 0),
        (0x18, 0x800),
        (0x24, 0),
        (0x5C, id.serial()),
        (0x60, 0),
    ] {
        chunk.set_word(offset, value).unwrap();
    }
}
fn request(platform: &mut TestPlatform, owner: &mut SoundContextOwner, loader: &mut LoaderStorage) {
    let descriptor = loader.chunk_global().unwrap();
    assert_eq!(
        platform
            .cd_call(
                owner,
                loader,
                CdCall::Request {
                    descriptor,
                    input: crate::sound_read_request::ReadInput {
                        file_position: 5 * 2048,
                        offset: 0,
                        bytes: 2048
                    }
                },
                64
            )
            .unwrap(),
        Some(0)
    );
}
#[test]
fn actual_read_queue_dispatch_irq_and_two_dmas_complete_one_sector() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut owner, mut loader) = setup(false);
    prepare(&mut platform, &mut owner, &mut loader);
    request(&mut platform, &mut owner, &mut loader);
    assert_eq!(owner.core().context().bytes()[0xD3], None);
    assert!(platform.backend().cd_sdk().read(0, 0x75647, 1).is_err());
    for _ in 0..16 {
        platform.progress_cd(&mut owner, &mut loader, 64).unwrap();
    }
    assert_eq!(owner.core().command_word(0, 4).unwrap(), Some(0));
    assert_eq!(owner.core().command_word(0, 8).unwrap(), Some(0));
    assert_eq!(owner.core().command_word(0, 0xC).unwrap(), Some(6));
    assert_eq!(owner.context_word(0xD4).unwrap(), Some(0));
    assert_eq!(loader.chunk().unwrap().word(0x24).unwrap(), Some(2048));
    assert_eq!(loader.chunk().unwrap().word(0x60).unwrap(), Some(2048));
    assert_eq!(
        loader.buffer()[..2048],
        raw_sector(5)[24..2072]
            .iter()
            .copied()
            .map(Some)
            .collect::<Vec<_>>()
    );
    assert!(loader.buffer()[2048..].iter().all(Option::is_none));
    let (_, _, _, mut machine, _) = platform.into_parts();
    let events = machine.take_events();
    let copied: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Dma3Latched { transfer, .. } => {
                Some((transfer.sector, transfer.offset, transfer.bytes))
            }
            _ => None,
        })
        .collect();
    assert_eq!(copied, vec![(1, 0, 12), (1, 12, 2048)]);
    let mut payload = false;
    for event in &events {
        match event {
            Event::Cd(native::Event::Dma(native::DmaEvent::Payload { .. })) => payload = true,
            Event::Dma3Latched { .. } => {
                assert!(payload);
                payload = false;
            }
            _ => {}
        }
    }
    let callbacks: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::SdkCd(sdk::Event::Callback { target, .. }) => Some(*target),
            _ => None,
        })
        .collect();
    assert!(callbacks.contains(&0x4CE14));
    assert!(callbacks.contains(&0x4CDB0));
    println!(
        "native CD request: actual queue/dispatch, callbacks 4CE14+4CDB0, DMA3=2, payload=2048, fabricated ready/IRQ/sector results=0; descriptor/allocation component boundary explicit"
    );
}
#[test]
fn checked_source_error_keeps_queued_work_and_has_no_data_or_completion_suffix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut owner, mut loader) = setup(true);
    prepare(&mut platform, &mut owner, &mut loader);
    request(&mut platform, &mut owner, &mut loader);
    let mut error = None;
    for _ in 0..16 {
        if let Err(e) = platform.progress_cd(&mut owner, &mut loader, 64) {
            error = Some(e);
            break;
        }
    }
    assert!(matches!(
        error,
        Some(Error::Cd(native::Error::Source { lba: 5, .. }))
    ));
    assert!(loader.buffer().iter().all(Option::is_none));
    assert_eq!(owner.core().command_word(0, 8).unwrap(), Some(2048));
    assert!(platform.progress_cd(&mut owner, &mut loader, 64).is_err());
    let (_, _, _, mut machine, _) = platform.into_parts();
    assert!(!machine.take_events().iter().any(|e| matches!(
        e,
        Event::Dma3Latched { .. } | Event::Cd(native::Event::Sector { .. })
    )));
}
#[test]
fn equal_coordinates_do_not_allow_foreign_context_or_loader_and_local_work_survives() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut owner, mut loader) = setup(false);
    let (mut foreign, mut other, mut other_loader) = setup(false);
    assert_eq!(owner.core().global_context(), other.core().global_context());
    assert_eq!(loader.chunk_global(), other_loader.chunk_global());
    assert!(matches!(
        platform.cd_call(&mut other, &mut other_loader, CdCall::Status, 32),
        Err(Error::ForeignSoundOwner)
    ));
    assert!(matches!(
        platform.cd_call(&mut owner, &mut other_loader, CdCall::Status, 32),
        Err(Error::ForeignSoundOwner)
    ));
    assert!(matches!(
        foreign.cd_call(&mut owner, &mut loader, CdCall::Status, 32),
        Err(Error::ForeignSoundOwner)
    ));
    assert!(!platform.is_terminal());
    assert!(!foreign.is_terminal());
    assert_eq!(
        platform
            .cd_call(&mut owner, &mut loader, CdCall::Status, 32)
            .unwrap(),
        Some(2)
    );
    assert_eq!(
        foreign
            .cd_call(&mut other, &mut other_loader, CdCall::Status, 32)
            .unwrap(),
        Some(2)
    );
}

mod loader;

#[test]
fn background_service_runs_actual_readiness_ack_and_sector_progress_on_shared_owners() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut owner, mut loader, _, mut voices) = setup_all(false);
    // Explicit readiness-flag component input; native 4CB1C must consume the actual SDK response.
    owner.store_core_word(0, 0x90, 2, &mut |_| {}).unwrap();
    let before = platform.backend().events.borrow().len();
    assert_eq!(
        platform
            .io_operation(&mut owner, &mut loader, &mut voices, 64, IoCall::Background)
            .unwrap(),
        None
    );
    let events = platform.backend().events.borrow();
    assert!(
        events[before..]
            .iter()
            .any(|e| matches!(e, Event::Cd(native::Event::Command { command: 1, .. })))
    );
    assert!(
        !events[before..]
            .iter()
            .any(|e| matches!(e, Event::Cd(native::Event::Command { command: 9, .. })))
    );
    drop(events);
    prepare(&mut platform, &mut owner, &mut loader);
    request(&mut platform, &mut owner, &mut loader);
    for _ in 0..32 {
        platform
            .io_operation(&mut owner, &mut loader, &mut voices, 64, IoCall::Progress)
            .unwrap();
        platform
            .io_operation(&mut owner, &mut loader, &mut voices, 64, IoCall::Background)
            .unwrap();
    }
    assert_eq!(loader.chunk().unwrap().word(0x24).unwrap(), Some(2048));
    assert_eq!(
        owner.context_word(0x168).unwrap(),
        owner.context_word(0x16C).unwrap()
    );
    assert_eq!(
        loader.buffer()[..2048],
        raw_sector(5)[24..2072]
            .iter()
            .copied()
            .map(Some)
            .collect::<Vec<_>>()
    );
    assert_eq!(
        platform
            .backend()
            .events
            .borrow()
            .iter()
            .filter(|e| matches!(e, Event::Dma3Latched { .. }))
            .count(),
        2
    );
}

#[test]
fn background_foreign_voice_and_wait_failure_do_not_turn_into_success() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut owner, mut loader, _, mut voices) = setup_all(false);
    let (_, _, _, _, mut foreign) = setup_all(false);
    let before = platform.backend().events.borrow().len();
    assert!(matches!(
        platform.io_operation(
            &mut owner,
            &mut loader,
            &mut foreign,
            64,
            IoCall::Background
        ),
        Err(Error::ForeignSoundOwner)
    ));
    assert!(!platform.is_terminal());
    assert_eq!(platform.backend().events.borrow().len(), before);
    owner.store_core_word(0, 0x90, 2, &mut |_| {}).unwrap();
    let original = owner.core().context().bytes().to_vec();
    assert!(matches!(
        platform.io_operation(&mut owner, &mut loader, &mut voices, 0, IoCall::Background),
        Err(Error::CdService(_))
    ));
    assert!(platform.is_terminal());
    assert_eq!(owner.core().context().bytes().as_slice(), original);
    let after = platform.backend().events.borrow().len();
    assert!(
        platform
            .io_operation(&mut owner, &mut loader, &mut voices, 64, IoCall::Background)
            .is_err()
    );
    assert_eq!(platform.backend().events.borrow().len(), after);
}
