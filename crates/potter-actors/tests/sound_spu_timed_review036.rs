//! Independent source-boundary and failure-path review for the timed LogicalSpu component.

use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_pio::BusyDevice;
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;
use hp2_potter_actors::sound_spu_cursor::{CursorError, InitialOwedSamples, RamAddress};
use hp2_potter_actors::sound_spu_device::{Error, LogicalSpu, SampleReport};
use hp2_potter_actors::sound_spu_voice::VoiceError;

fn program(spu: &mut LogicalSpu) {
    spu.write_half(0x6E18C, 0x1AA, 0).unwrap();
    let gam = hp2_test_data::us_gam().unwrap();
    let mut sdk = SdkTransfer::from_us_gam(&gam).unwrap();
    assert_eq!(sdk.set_address(0x1000, |_| {}).unwrap(), 0);
    spu.write_half(0x6E3E8, 0x1A6, 0x200).unwrap();
    for pair in gam[0x7A4DC - 0xF800..0x7A4EC - 0xF800].chunks_exact(2) {
        spu.write_half(0x6E424, 0x1A8, u16::from_le_bytes(pair.try_into().unwrap()))
            .unwrap();
    }
    for voice in 0..24 {
        for (pc, offset, value) in [
            (0x6E2E4, 0, 0),
            (0x6E2E8, 2, 0),
            (0x6E2EC, 4, 0x3FFF),
            (0x6E2F0, 6, 0x200),
            (0x6E2F4, 8, 0),
            (0x6E2F8, 10, 0),
        ] {
            spu.write_half(pc, voice * 16 + offset, value).unwrap();
        }
    }
}

fn delays(spu: &mut LogicalSpu) {
    for pc in [0x6E320, 0x6E328, 0x6E330, 0x6E338] {
        spu.busy_6eac4(pc).unwrap();
    }
}

fn key_on(spu: &mut LogicalSpu, voice: u32) {
    if voice < 16 {
        spu.write_half(0x6E31C, 0x188, 1 << voice).unwrap();
    } else {
        spu.write_half(0x6E324, 0x18A, 1 << (voice - 16)).unwrap();
    }
}

fn key_off(spu: &mut LogicalSpu, voice: u32) {
    if voice < 16 {
        spu.write_half(0x6E34C, 0x18C, 1 << voice).unwrap();
    } else {
        spu.write_half(0x6E354, 0x18E, 1 << (voice - 16)).unwrap();
    }
}

fn begin_spu(control: u16, irq_register: Option<u16>) -> LogicalSpu {
    let mut spu = LogicalSpu::unknown();
    program(&mut spu);
    spu.store_ram(0x6E424, 0x1000, &[0, 5]).unwrap();
    spu.write_half(0x6E31C, 0x188, 0xFFFF).unwrap();
    spu.write_half(0x6E324, 0x18A, 0xFF).unwrap();
    delays(&mut spu);
    spu.write_half(0x6E34C, 0x18C, 0xFFFF).unwrap();
    spu.write_half(0x6E354, 0x18E, 0xFF).unwrap();
    delays(&mut spu);
    if let Some(irq) = irq_register {
        spu.write_half(0x668AC, 0x1A4, irq).unwrap();
    }
    spu.write_half(0x65FCC, 0x1AA, control).unwrap();
    spu.begin_timing(InitialOwedSamples::One).unwrap();
    spu
}

fn keyed_voice(spu: &mut LogicalSpu, voice: u32, start: u16, repeat: u16, pitch: u16) {
    let base = voice * 16;
    spu.write_half(0x6E2F0, base + 6, start).unwrap();
    spu.write_half(0x66C84, base + 14, repeat).unwrap();
    spu.write_half(0x6E2EC, base + 4, pitch).unwrap();
    key_on(spu, voice);
}

fn migrate_unused(spu: &mut LogicalSpu, first: u32) {
    for voice in first..24 {
        keyed_voice(spu, voice, 0x600, 0x600, 0);
    }
    header(spu, 0x3000, 0);
}

fn header(spu: &mut LogicalSpu, block: u32, flags: u8) {
    spu.store_ram(0x6E424, block, &[0, flags]).unwrap();
}

fn steps(spu: &mut LogicalSpu, count: usize) -> Vec<SampleReport> {
    (0..count).map(|_| spu.step_sample().unwrap()).collect()
}

#[test]
fn pcm_only_overwrite_preserves_settled_reset_proof() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.store_ram(0x6E424, 0x1002, &[0x55; 14]).unwrap();
    assert_eq!(spu.ram_bytes(0x1000, 2).unwrap(), [0, 5]);
    assert_eq!(
        spu.step_sample(),
        Ok(SampleReport {
            epoch: 1,
            newly_latched_irq: false,
        })
    );
    assert_eq!(spu.current_epoch(), Some(1));
}

#[test]
fn special_irq_interval_handles_zero_and_top_ram_addresses() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (repeat, irq, expected) in [
        (0, 0, true),
        (0, 1, false),
        (0xFFFE, 0xFFFE, true),
        (0xFFFE, 0xFFFC, false),
    ] {
        let mut spu = begin_spu(0, None);
        migrate_unused(&mut spu, 1);
        keyed_voice(&mut spu, 0, 0x200, repeat, 0x1000);
        header(&mut spu, 0x1000, 1);
        spu.write_half(0x668AC, 0x1A4, irq).unwrap();
        spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
        assert_eq!(steps(&mut spu, 6).len(), 6);
        assert_eq!(spu.read_half(0x66C84, 14), Ok(repeat));
        let report = spu.step_sample().unwrap();
        assert_eq!(
            report.newly_latched_irq, expected,
            "repeat={repeat:#x} irq={irq:#x}"
        );
        assert_eq!(spu.irq_flag(), Some(expected));
    }
}

#[test]
fn ordinary_top_ram_interval_and_stream_wrap_use_source_boundaries() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut included = begin_spu(0, None);
    keyed_voice(&mut included, 0, 0xFFFE, 0xFFFE, 0x1000);
    header(&mut included, 0x7FFF0, 0);
    header(&mut included, 0, 0);
    included.write_half(0x668AC, 0x1A4, 0xFFFF).unwrap();
    included.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(steps(&mut included, 7).last().unwrap().newly_latched_irq);
    included.write_half(0x65FCC, 0x1AA, 0).unwrap();
    included.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(
        steps(&mut included, 28).last(),
        Some(&SampleReport {
            epoch: 35,
            newly_latched_irq: false,
        })
    );

    let mut excluded = begin_spu(0, None);
    keyed_voice(&mut excluded, 0, 0xFFFE, 0xFFFE, 0x1000);
    header(&mut excluded, 0x7FFF0, 0);
    excluded.write_half(0x668AC, 0x1A4, 0xFFFE).unwrap();
    excluded.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(!steps(&mut excluded, 7).last().unwrap().newly_latched_irq);
    assert_eq!(excluded.irq_flag(), Some(false));
}

#[test]
fn repeat_read_uses_actual_startup_latch_and_does_not_advance_time() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    migrate_unused(&mut spu, 1);
    keyed_voice(&mut spu, 0, 0x200, 0x400, 0x1000);
    header(&mut spu, 0x1000, 4);
    assert_eq!(spu.read_half(0x66C84, 14), Ok(0x400));
    assert_eq!(steps(&mut spu, 3).len(), 3);
    assert_eq!(spu.current_epoch(), Some(3));
    assert_eq!(spu.read_half(0x66C84, 14), Ok(0x200));
    assert_eq!(spu.current_epoch(), Some(3));
}

#[test]
fn key_on_high_register_ignores_bits_above_voice_23() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.write_half(0x6E324, 0x18A, 0x100).unwrap();
    assert_eq!(spu.read_half(1, 0x18A), Ok(0x100));
    assert_eq!(steps(&mut spu, 7).len(), 7);
    assert_eq!(spu.read_half(0x66C68, 16 * 16 + 12), Ok(0));
    assert_eq!(spu.current_epoch(), Some(7));
}

#[test]
fn released_voice_latches_later_decode_irq_during_silent_walk() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    migrate_unused(&mut spu, 1);
    keyed_voice(&mut spu, 0, 0x200, 0x200, 0x1000);
    header(&mut spu, 0x1000, 0);
    header(&mut spu, 0x1010, 0);
    spu.write_half(0x668AC, 0x1A4, 0x204).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(!steps(&mut spu, 7).last().unwrap().newly_latched_irq);
    key_off(&mut spu, 0);
    assert_eq!(steps(&mut spu, 2).len(), 2);
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
    assert_eq!(
        steps(&mut spu, 26).last(),
        Some(&SampleReport {
            epoch: 35,
            newly_latched_irq: true,
        })
    );
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
}

#[test]
fn nonrepeat_end_restarts_silent_readout_on_the_same_sample() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    migrate_unused(&mut spu, 1);
    keyed_voice(&mut spu, 0, 0x200, 0x400, 0x1000);
    header(&mut spu, 0x1000, 1);
    header(&mut spu, 0x2000, 0);
    spu.write_half(0x668AC, 0x1A4, 0x400).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(steps(&mut spu, 6).len(), 6);
    assert_eq!(spu.read_half(0x66C84, 14), Ok(0x400));
    assert!(spu.step_sample().unwrap().newly_latched_irq);
    spu.write_half(0x65FCC, 0x1AA, 0).unwrap();
    spu.write_half(0x668AC, 0x1A4, 0x402).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(
        steps(&mut spu, 28).last(),
        Some(&SampleReport {
            epoch: 35,
            newly_latched_irq: true,
        })
    );
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
}

#[test]
fn disabled_match_is_not_retroactively_latched_on_enable() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    migrate_unused(&mut spu, 1);
    keyed_voice(&mut spu, 0, 0x200, 0x200, 0x1000);
    header(&mut spu, 0x1000, 0);
    header(&mut spu, 0x1010, 0);
    spu.write_half(0x668AC, 0x1A4, 0x204).unwrap();
    assert!(!steps(&mut spu, 7).last().unwrap().newly_latched_irq);
    assert_eq!(spu.irq_flag(), Some(false));
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(spu.current_epoch(), Some(7));
    assert_eq!(spu.irq_flag(), Some(false));
    assert_eq!(
        steps(&mut spu, 28).last(),
        Some(&SampleReport {
            epoch: 35,
            newly_latched_irq: true,
        })
    );
}

#[test]
fn terminal_prefix_survives_repairs_and_later_register_writes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    migrate_unused(&mut spu, 1);
    keyed_voice(&mut spu, 0, 0x200, 0x200, 0x1000);
    header(&mut spu, 0x1000, 4);
    spu.write_half(0x668AC, 0x1A4, 0x202).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(steps(&mut spu, 4).len(), 4);
    keyed_voice(&mut spu, 1, 0x400, 0x400, 0x1000);
    assert_eq!(steps(&mut spu, 2).len(), 2);
    assert_eq!(
        spu.step_sample(),
        Err(Error::TimedVoice {
            pc: 0,
            epoch: 7,
            voice: 1,
            error: VoiceError::Cursor(CursorError::MissingHeader {
                block: RamAddress::new(0x2000).unwrap(),
            }),
        })
    );
    assert_eq!(spu.current_epoch(), Some(6));
    assert_eq!(spu.irq_flag(), Some(true));
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0x3800));

    header(&mut spu, 0x2000, 0);
    spu.write_half(0x6E2EC, 16 + 4, 0x2000).unwrap();
    assert_eq!(spu.read_half(1, 16 + 4), Ok(0x2000));
    assert_eq!(
        spu.step_sample(),
        Err(Error::Terminal {
            epoch: 6,
            sample: 7,
        })
    );
    assert_eq!(spu.current_epoch(), Some(6));
    assert_eq!(spu.irq_flag(), Some(true));
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0x3800));
}

#[test]
fn silent_repeat_unknown_headers_keep_zero_without_inventing_ram_or_phase() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0x40, Some(0x2242));
    for (voice, repeat) in [(20, 0x202), (21, 0x1A02)] {
        spu.write_half(0x66C84, voice * 16 + 14, repeat).unwrap();
        spu.write_half(0x66C84, voice * 16 + 4, 0x800).unwrap();
        spu.write_half(0x66C84, voice * 16 + 8, 0x1F1F).unwrap();
    }
    assert!(spu.ram_bytes(0x1010, 2).is_err());
    assert!(spu.ram_bytes(0xD010, 2).is_err());
    assert_eq!(steps(&mut spu, 745).len(), 745);
    assert_eq!(spu.current_epoch(), Some(745));
    assert_eq!(spu.read_half(0, 20 * 16 + 12), Ok(0));
    assert_eq!(spu.read_half(0, 21 * 16 + 12), Ok(0));
    assert_eq!(spu.irq_flag(), Some(false));
    assert!(spu.ram_bytes(0x1010, 2).is_err());
    assert!(matches!(
        spu.read_half(0, 0x19C),
        Err(Error::Unsupported { .. })
    ));
    // The first overlapping member of the superset must stop, never choose a false IRQ result.
    for _ in 745..7385 {
        spu.step_sample().unwrap();
    }
    assert!(matches!(
        spu.step_sample(),
        Err(Error::Unsettled { offset: 0x15E, .. })
    ));
    assert_eq!(spu.current_epoch(), Some(7385));
}

#[test]
fn silent_repeat_range_includes_ordinary_endpoints_and_wrap() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (repeat, irq, safe) in [(0x400, 0x406, 14), (0xFFFE, 1, 7), (0x400, 0x400, 0)] {
        let mut spu = begin_spu(0x40, Some(irq));
        spu.write_half(0x66C84, 14, repeat).unwrap();
        for _ in 0..safe {
            spu.step_sample().unwrap();
        }
        assert!(
            matches!(spu.step_sample(), Err(Error::Unsettled { offset: 14, .. })),
            "repeat={repeat:X} irq={irq:X}"
        );
        assert_eq!(spu.current_epoch(), Some(safe));
    }
}

#[test]
fn silent_second_repeat_and_old_header_overwrite_cannot_resurrect_reset_proof() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for restore_old in [false, true] {
        let mut spu = begin_spu(0, None);
        spu.write_half(0x66C84, 14, 0x400).unwrap();
        spu.step_sample().unwrap();
        // Repeating the same CPU value retains the already accumulated reachability range.
        spu.write_half(0x66C84, 14, 0x400).unwrap();
        spu.step_sample().unwrap();
        spu.write_half(0x66C84, 14, if restore_old { 0x200 } else { 0x600 })
            .unwrap();
        assert!(matches!(
            spu.step_sample(),
            Err(Error::Unsettled { offset: 14, .. })
        ));
        assert_eq!(spu.current_epoch(), Some(2));
    }
    let mut spu = begin_spu(0, None);
    spu.write_half(0x66C84, 14, 0x400).unwrap();
    spu.step_sample().unwrap();
    header(&mut spu, 0x1000, 5);
    spu.write_half(0x66C84, 14, 0x200).unwrap();
    assert!(matches!(spu.step_sample(), Err(Error::Unsettled { .. })));
}

#[test]
fn silent_proof_does_not_fill_unknown_headers_for_later_key_on() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.write_half(0x66C84, 14, 0x400).unwrap();
    steps(&mut spu, 10);
    spu.write_half(0, 6, 0x400).unwrap();
    key_on(&mut spu, 0);
    let failure = (0..10).find_map(|_| spu.step_sample().err()).unwrap();
    assert!(
        matches!(failure, Error::TimedVoice { voice: 0, .. }),
        "{failure:?}"
    );
    assert!(spu.ram_bytes(0x2000, 2).is_err());
}
