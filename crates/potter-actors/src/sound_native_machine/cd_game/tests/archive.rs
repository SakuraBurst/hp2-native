//! Explicit archive entry scalars; sectors, DMA and both callbacks execute on retained hardware.
use super::*;

#[test]
fn archive_sectors_reach_the_same_ring_through_actual_cd_and_dma_callbacks() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader) = setup(false);
    let source = hp2_test_data::us_gam().unwrap();
    {
        let (_, machine) = platform.live_parts_mut().unwrap();
        machine
            .install_archive(crate::startup_archive_state::State::from_us_gam(&source).unwrap())
            .unwrap();
        for address in [0x7DD78, 0x7DD7C, 0x7DD88, 0x7DD8C, 0x7DD90] {
            machine.archive_write(0, address, 4, 0).unwrap();
        }
        assert!(
            machine
                .archive()
                .unwrap()
                .buffer(0)
                .unwrap()
                .iter()
                .all(Option::is_none)
        );
    }
    platform
        .with_graphics_clock(|clock| clock.register_dma_callback(3, 0x10968))
        .unwrap();
    platform
        .cd_call(
            &mut context,
            &mut loader,
            CdCall::SectorCallback(0x108C4),
            64,
        )
        .unwrap();
    platform
        .cd_call(
            &mut context,
            &mut loader,
            CdCall::Complete {
                command: 0xE,
                parameters: Some(sdk::Parameters::Known {
                    address: 0x1FF000,
                    bytes: &[0x80],
                }),
            },
            64,
        )
        .unwrap();
    let msf = crate::sound_cd_dispatch::cd_int_to_pos(5);
    // Explicit pre-window byte+3; 625AC only writes the three MSF bytes.
    let position = [msf[0], msf[1], msf[2], 0];
    {
        let (_, machine) = platform.live_parts_mut().unwrap();
        for (offset, byte) in position.into_iter().enumerate() {
            machine
                .archive_write(0, 0x7DD20 + offset as u32, 1, u32::from(byte))
                .unwrap();
        }
    }
    platform
        .cd_call(&mut context, &mut loader, CdCall::ArchiveReadStart, 64)
        .unwrap();
    for _ in 0..8 {
        platform.progress_cd(&mut context, &mut loader, 64).unwrap();
    }
    let (_, machine) = platform.live_parts_mut().unwrap();
    let archive = machine.archive().unwrap();
    let issued = archive.read(0, 0x7DD88, 4).unwrap();
    let completed = archive.read(0, 0x7DD78, 4).unwrap();
    assert!(completed > 0);
    assert!(archive.read(0, 0x7DD58, 4).is_ok());
    assert!(archive.read(0, 0x7DD5C, 4).is_ok());
    assert_eq!(issued, completed);
    assert_eq!(archive.read(0, 0x7DD90, 4).unwrap(), completed & 15);
    assert_eq!(
        archive.buffer(0).unwrap(),
        raw_sector(5)[24..2072]
            .iter()
            .copied()
            .map(Some)
            .collect::<Vec<_>>()
    );
    let stores: Vec<_> = archive
        .events()
        .iter()
        .filter_map(|event| match event {
            crate::startup_archive_state::Event::Store(store) if store.pc != 0 => Some(store.pc),
            _ => None,
        })
        .collect();
    assert_eq!(stores.chunks_exact(3).len(), completed as usize);
    assert!(
        stores
            .chunks_exact(3)
            .all(|row| row == [0x10954, 0x10988, 0x109B0])
    );
    assert!(
        machine
            .events
            .borrow()
            .iter()
            .any(|e| matches!(e, Event::Dma3Latched { .. }))
    );
    // No sound request was needed to obtain these sectors, and its descriptor remains unknown.
    assert!(loader.buffer().iter().all(Option::is_none));
}

#[test]
fn archive_dma_rejects_a_sound_buffer_alias_before_either_payload_changes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (_, mut context, mut loader) = setup(false);
    let mut source = hp2_test_data::us_gam().unwrap();
    let (_, base, _) = loader.parts_mut().unwrap();
    source[0x7CADC - 0xF800..0x7CAE0 - 0xF800].copy_from_slice(&base.to_le_bytes());
    let mut archive = crate::startup_archive_state::State::from_us_gam(&source).unwrap();
    storage::with_native_storage(&mut context, &mut loader, |_, storage| {
        let error = Sink {
            sound: storage,
            archive: Some(&mut archive),
        }
        .write_cd_bytes(base, &[1, 2, 3, 4])
        .unwrap_err();
        assert!(error.to_string().contains("aliases sound CPU storage"));
    })
    .unwrap();
    assert!(archive.buffer(0).unwrap().iter().all(Option::is_none));
    assert!(archive.events().is_empty());
    assert!(loader.buffer().iter().all(Option::is_none));
}

#[test]
fn archive_failed_start_restores_the_same_response_bytes_after_missing_consumed_input() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader) = setup(false);
    let source = hp2_test_data::us_gam().unwrap();
    {
        let (_, machine) = platform.live_parts_mut().unwrap();
        machine
            .install_archive(crate::startup_archive_state::State::from_us_gam(&source).unwrap())
            .unwrap();
        for (offset, byte) in crate::sound_cd_dispatch::cd_int_to_pos(5)
            .into_iter()
            .enumerate()
        {
            if offset == 1 {
                continue;
            }
            machine
                .archive_write(0, 0x7DD20 + offset as u32, 1, u32::from(byte))
                .unwrap();
        }
        machine.archive_write(0, 0x7DD58, 4, 0xDEADBEEF).unwrap();
        machine.archive_write(0, 0x7DD5C, 4, 0xCAFEBABE).unwrap();
    }
    let error = platform
        .cd_call(&mut context, &mut loader, CdCall::ArchiveReadStart, 64)
        .unwrap_err();
    assert!(matches!(error, Error::CdWrapper(_)), "{error:?}");
    let machine = platform.backend();
    assert_eq!(machine.archive_read(0, 0x7DD58, 4).unwrap(), 0xDEADBEEF);
    assert_eq!(machine.archive_read(0, 0x7DD5C, 4).unwrap(), 0xCAFEBABE);
    assert!(machine.archive_read(0, 0x7DD23, 1).is_err());
    assert!(
        machine
            .archive()
            .unwrap()
            .buffer(0)
            .unwrap()
            .iter()
            .all(Option::is_none)
    );
}
