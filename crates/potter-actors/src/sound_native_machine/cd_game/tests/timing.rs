//! Physical samples, source IRQ delivery and native pacing on the retained initialized owners.
use super::*;
use crate::sound_spu_cursor::InitialOwedSamples;

fn key_test_voice(device: &mut Machine, voice: u32, start: u32) {
    for (offset, value) in [
        (4, 0x1000),
        (6, (start >> 3) as u16),
        (8, 0x7F00),
        (10, 0),
        (14, (start >> 3) as u16),
    ] {
        device.write_half(0, voice * 16 + offset, value).unwrap();
    }
    device.write_half(0, 0x188, 1 << voice).unwrap();
}

#[test]
fn decoded_irq_reaches_actual_context_and_rearms_before_the_next_sample() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::One),
        )
        .unwrap();
    // Explicit component context inputs for the real callback, never a claimed game startup state.
    for (offset, value) in [(0x44, 0), (0x48, 0), (0x4C, 0x400), (0x50, 0x2000)] {
        context
            .store_core_word(0, offset, value, &mut |_| {})
            .unwrap();
    }
    let (sdk, device) = platform.live_parts_mut().unwrap();
    device.registers.spu.store_ram(0, 0x2000, &[0, 3]).unwrap();
    key_test_voice(device, 0, 0x2000);
    crate::sound_sdk_control::set_irq_callback(sdk, device, 0x4D840, |_| {}).unwrap();
    crate::sound_sdk_control::set_irq_address(sdk, device, 0x2010).unwrap();
    crate::sound_sdk_control::set_irq_enabled(device, 1).unwrap();
    assert_eq!(device.kernel.callback_5e0f0(9).unwrap(), 0x4D840);
    device.take_events();
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::Samples(7),
        )
        .unwrap();
    assert_eq!(context.context_word(0x44).unwrap(), Some(0x200));
    assert_eq!(context.context_word(0x48).unwrap(), Some(1));
    assert_eq!(platform.backend().spu().irq_flag(), Some(false));
    assert_eq!(
        platform.backend().dma_register(I_STAT).unwrap() & (1 << 9),
        0
    );
    let (_, device) = platform.live_parts_mut().unwrap();
    let events = device.take_events();
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::SpuLatched { .. }))
            .count(),
        1
    );
    let latch = events
        .iter()
        .position(|e| matches!(e, Event::SpuLatched { sample: 7, .. }))
        .unwrap();
    let store = events
        .iter()
        .position(|e| matches!(e, Event::SpuIrqStore(s) if s.pc == 0x4D894))
        .unwrap();
    assert!(latch < store);
    assert_eq!(device.read_half(0, 0x1A4).unwrap(), 0x2200 >> 3);
}

#[test]
fn failed_late_voice_preserves_irq_latch_without_delivering_a_successful_sample() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::One),
        )
        .unwrap();
    let before_count = context.context_word(0x48).unwrap();
    let (sdk, device) = platform.live_parts_mut().unwrap();
    device.registers.spu.store_ram(0, 0x2000, &[0, 3]).unwrap();
    key_test_voice(device, 0, 0x2000);
    crate::sound_sdk_control::set_irq_address(sdk, device, 0x2010).unwrap();
    crate::sound_sdk_control::set_irq_enabled(device, 1).unwrap();
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::Samples(4),
        )
        .unwrap();
    let (_, device) = platform.live_parts_mut().unwrap();
    key_test_voice(device, 1, 0x3000); // Unknown header, first fetch on sample 7.
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::Samples(2),
        )
        .unwrap();
    assert!(
        platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                32,
                IoCall::Samples(1)
            )
            .is_err()
    );
    assert_eq!(platform.backend().spu().current_epoch(), Some(6));
    assert_eq!(platform.backend().spu().irq_flag(), Some(true));
    assert_ne!(
        platform.backend().dma_register(I_STAT).unwrap() & (1 << 9),
        0
    );
    assert_eq!(context.context_word(0x48).unwrap(), before_count);
    let count = platform.backend().events.borrow().len();
    assert!(
        platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                32,
                IoCall::Samples(1)
            )
            .is_err()
    );
    assert_eq!(platform.backend().events.borrow().len(), count);
}

#[test]
fn settled_device_advances_samples_and_raster_without_read_driven_time() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    assert_eq!(
        platform.backend().spu().ram_bytes(0x1000, 16).unwrap(),
        vec![7; 16]
    );
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::Three),
        )
        .unwrap();
    assert_eq!(platform.backend().spu().current_epoch(), Some(0));
    let initial_edges = platform.backend().clock().edges();
    let (_, device) = platform.live_parts_mut().unwrap();
    for _ in 0..4 {
        assert_eq!(device.read_half(0, 12).unwrap(), 0);
    }
    assert_eq!(device.spu().current_epoch(), Some(0));
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::Samples(10),
        )
        .unwrap();
    assert_eq!(platform.backend().spu().current_epoch(), Some(10));
    assert_eq!(platform.backend().clock().edges(), initial_edges);
    let old_counter = platform.backend().game_counter().unwrap();
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 32, IoCall::VBlank)
        .unwrap();
    // Constructor VSyncs already reached line 243; a full next period is 263 lines.
    assert_eq!(platform.backend().spu().current_epoch(), Some(745));
    assert_eq!(platform.backend().game_counter(), Some(old_counter + 1));
    assert_eq!(platform.backend().clock().edges(), initial_edges + 1);
}

#[test]
fn sdk_vsync_waits_on_actual_kernel_and_preserves_read_only_queries() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::Three),
        )
        .unwrap();
    let before = platform.backend().kernel.word(vsync::COUNTER).unwrap();
    let timer = platform.vsync_state().previous_timer();
    let saved = platform.vsync_state().previous_counter();
    assert_eq!(
        platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                32,
                IoCall::VSync(u32::MAX)
            )
            .unwrap(),
        Some(before)
    );
    assert_eq!(platform.backend().spu().current_epoch(), Some(0));
    assert_eq!(platform.vsync_state().previous_timer(), timer);
    assert_eq!(platform.vsync_state().previous_counter(), saved);
    let game = platform.backend().game_counter().unwrap();
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 32, IoCall::VSync(0))
        .unwrap();
    assert_eq!(platform.backend().spu().current_epoch(), Some(735));
    assert_eq!(
        platform.backend().game_counter(),
        Some(game.wrapping_add(1))
    );
    assert_eq!(
        platform.vsync_state().previous_counter(),
        before.wrapping_add(1)
    );
    // Source argument 3 waits through saved+2, then one more actual edge.
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 32, IoCall::VSync(3))
        .unwrap();
    assert_eq!(platform.backend().spu().current_epoch(), Some(2940));
    assert_eq!(
        platform.backend().game_counter(),
        Some(game.wrapping_add(4))
    );
    assert_eq!(
        platform.vsync_state().previous_counter(),
        before.wrapping_add(4)
    );
    let (_, device) = platform.live_parts_mut().unwrap();
    let events = device.take_events();
    let last_edge = events
        .iter()
        .rposition(|e| matches!(e, Event::VBlank { .. }))
        .unwrap();
    let last_save = events
        .iter()
        .rposition(|e| matches!(e, Event::CdVsync(vsync::Event::Store { pc: 0x60FF4, .. })))
        .unwrap();
    assert!(last_edge < last_save);
}

#[test]
fn sdk_vsync_foreign_owner_rejection_does_not_claim_or_advance_the_local_device() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    let (_, mut foreign, _, _, _) = setup_all(false);
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::Three),
        )
        .unwrap();
    let count = platform.backend().events.borrow().len();
    assert!(matches!(
        platform.io_operation(&mut foreign, &mut loader, &mut voices, 32, IoCall::VSync(0)),
        Err(Error::ForeignSoundOwner)
    ));
    assert_eq!(platform.backend().spu().current_epoch(), Some(0));
    assert_eq!(platform.backend().events.borrow().len(), count);
    platform
        .io_operation(&mut context, &mut loader, &mut voices, 32, IoCall::VSync(0))
        .unwrap();
    assert_eq!(platform.backend().spu().current_epoch(), Some(735));
}

#[test]
fn failed_sample_during_sdk_wait_retains_timer_words_and_blocks_the_whole_owner() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut platform, mut context, mut loader, _, mut voices) = setup_all(false);
    platform
        .io_operation(
            &mut context,
            &mut loader,
            &mut voices,
            32,
            IoCall::BeginTiming(InitialOwedSamples::One),
        )
        .unwrap();
    let (_, device) = platform.live_parts_mut().unwrap();
    key_test_voice(device, 0, 0x3000); // The new voice header has no reaching bytes.
    let previous_timer = platform.vsync_state().previous_timer();
    let previous_counter = platform.vsync_state().previous_counter();
    let edges = platform.backend().clock().edges();
    assert!(
        platform
            .io_operation(&mut context, &mut loader, &mut voices, 32, IoCall::VSync(0))
            .is_err()
    );
    assert_eq!(platform.backend().spu().current_epoch(), Some(2));
    assert_eq!(platform.backend().clock().edges(), edges);
    assert_eq!(platform.vsync_state().previous_timer(), previous_timer);
    assert_eq!(platform.vsync_state().previous_counter(), previous_counter);
    let events = platform.backend().events.borrow().len();
    assert!(
        platform
            .io_operation(
                &mut context,
                &mut loader,
                &mut voices,
                32,
                IoCall::VSync(u32::MAX)
            )
            .is_err()
    );
    assert_eq!(platform.backend().events.borrow().len(), events);
}
