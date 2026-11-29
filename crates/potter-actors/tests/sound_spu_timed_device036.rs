//! Explicit native-sample LogicalSpu checks built from actual reset writes, not phase snapshots.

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

fn on(spu: &mut LogicalSpu) {
    spu.write_half(0x6E31C, 0x188, 0xFFFF).unwrap();
    spu.write_half(0x6E324, 0x18A, 0xFF).unwrap();
}

fn delays(spu: &mut LogicalSpu) {
    for pc in [0x6E320, 0x6E328, 0x6E330, 0x6E338] {
        spu.busy_6eac4(pc).unwrap();
    }
}

fn off(spu: &mut LogicalSpu) {
    spu.write_half(0x6E34C, 0x18C, 0xFFFF).unwrap();
    spu.write_half(0x6E354, 0x18E, 0xFF).unwrap();
}

fn settled_spu() -> LogicalSpu {
    let mut spu = LogicalSpu::unknown();
    program(&mut spu);
    spu.store_ram(0x6E424, 0x1000, &[0, 5]).unwrap();
    on(&mut spu);
    delays(&mut spu);
    off(&mut spu);
    delays(&mut spu);
    spu
}

fn begin_spu(control: u16, irq_register: Option<u16>) -> LogicalSpu {
    let mut spu = settled_spu();
    if let Some(irq) = irq_register {
        spu.write_half(0x668AC, 0x1A4, irq).unwrap();
    }
    spu.write_half(0x65FCC, 0x1AA, control).unwrap();
    spu.begin_timing(InitialOwedSamples::One).unwrap();
    spu
}

fn timed_all() -> LogicalSpu {
    let mut spu = begin_spu(0, None);
    for voice in 0..24 {
        spu.write_half(0x6E2EC, voice * 16 + 4, 0x1000).unwrap();
    }
    on(&mut spu);
    spu
}

fn write_header(spu: &mut LogicalSpu, block: u32, flags: u8) {
    spu.store_ram(0x6E424, block, &[0, flags]).unwrap();
}

fn steps(spu: &mut LogicalSpu, count: usize) -> Vec<SampleReport> {
    (0..count).map(|_| spu.step_sample().unwrap()).collect()
}

#[test]
fn timing_requires_settled_proof_and_explicit_origin() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = LogicalSpu::unknown();
    spu.write_half(1, 0x1AA, 0).unwrap();
    assert_eq!(spu.current_epoch(), None);
    assert_eq!(spu.step_sample(), Err(Error::TimingNotEnabled));
    assert!(matches!(
        spu.begin_timing(InitialOwedSamples::One),
        Err(Error::Unsettled { .. })
    ));
    assert_eq!(spu.current_epoch(), None);

    let mut spu = settled_spu();
    spu.begin_timing(InitialOwedSamples::One).unwrap();
    assert_eq!(spu.current_epoch(), Some(0));
    assert_eq!(
        spu.begin_timing(InitialOwedSamples::Three),
        Err(Error::TimingAlreadyEnabled { epoch: 0 })
    );
}

#[test]
fn enabled_irq_far_outside_reset_intervals_is_phase_independent() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0x40, Some(0));
    assert_eq!(
        spu.step_sample(),
        Ok(SampleReport {
            epoch: 1,
            newly_latched_irq: false,
        })
    );
    assert_eq!(spu.irq_flag(), Some(false));
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
    assert_eq!(spu.read_half(0x66C84, 14), Ok(0x200));
}

#[test]
fn potential_legacy_irq_and_changed_repeat_irq_are_unsettled() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut potential = settled_spu();
    potential.write_half(0x668AC, 0x1A4, 0x200).unwrap();
    potential.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(matches!(
        potential.begin_timing(InitialOwedSamples::One),
        Err(Error::Unsettled { .. })
    ));
    assert_eq!(potential.current_epoch(), None);

    let mut changed = begin_spu(0, None);
    changed.write_half(0x66C84, 14, 0x400).unwrap();
    changed.write_half(0x668AC, 0x1A4, 0x400).unwrap();
    changed.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(changed.read_half(0x66C68, 12), Ok(0));
    assert!(matches!(
        changed.step_sample(),
        Err(Error::Unsettled { .. })
    ));
    assert_eq!(changed.current_epoch(), Some(0));
}

#[test]
fn key_on_migrates_to_timed_voice_and_reads_never_advance() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.write_half(0x6E31C, 0x188, 1).unwrap();
    assert_eq!(spu.current_epoch(), Some(0));
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
    assert_eq!(
        steps(&mut spu, 6).last(),
        Some(&SampleReport {
            epoch: 6,
            newly_latched_irq: false,
        })
    );
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0));
    assert_eq!(spu.step_sample().unwrap().epoch, 7);
    assert_eq!(spu.read_half(0x66C68, 12), Ok(0x3800));
    assert_eq!(spu.read_half(0x66C84, 14), Ok(0x200));
    assert_eq!(spu.read_half_masked(0x6696C, 0x1AE, 0x40), Ok(0));
    assert_eq!(spu.ram_bytes(0x1000, 2).unwrap(), [0, 5]);
    assert_eq!(spu.current_epoch(), Some(7));
    spu.busy_6eac4(0x6EAC4).unwrap();
    assert_eq!(spu.current_epoch(), Some(7));
}

#[test]
fn startup_fetches_never_latch_irq() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_all();
    write_header(&mut spu, 0x1000, 4);
    spu.write_half(0x668AC, 0x1A4, 0x202).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    let reports = steps(&mut spu, 6);
    assert!(reports.iter().all(|report| !report.newly_latched_irq));
    assert_eq!(spu.irq_flag(), Some(false));
    assert_eq!(
        spu.step_sample(),
        Ok(SampleReport {
            epoch: 7,
            newly_latched_irq: true,
        })
    );
}

#[test]
fn ordinary_irq_interval_excludes_start_and_includes_block_end() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut excluded = timed_all();
    write_header(&mut excluded, 0x1000, 4);
    excluded.write_half(0x668AC, 0x1A4, 0x200).unwrap();
    excluded.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(
        steps(&mut excluded, 7)
            .iter()
            .all(|report| !report.newly_latched_irq)
    );
    assert_eq!(excluded.irq_flag(), Some(false));

    let mut included = timed_all();
    write_header(&mut included, 0x1000, 4);
    included.write_half(0x668AC, 0x1A4, 0x202).unwrap();
    included.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(
        steps(&mut included, 7).last(),
        Some(&SampleReport {
            epoch: 7,
            newly_latched_irq: true,
        })
    );
}

#[test]
fn special_loop_irq_uses_pre_latch_repeat_interval() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_all();
    write_header(&mut spu, 0x1000, 0);
    write_header(&mut spu, 0x1010, 5);
    spu.write_half(0x668AC, 0x1A4, 0x200).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(
        steps(&mut spu, 34)
            .iter()
            .all(|report| !report.newly_latched_irq)
    );
    assert_eq!(spu.irq_flag(), Some(false));
    assert_eq!(
        spu.step_sample(),
        Ok(SampleReport {
            epoch: 35,
            newly_latched_irq: true,
        })
    );
}

#[test]
fn irq_latch_coalesces_and_control_clear_rearms() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_all();
    write_header(&mut spu, 0x1000, 3);
    spu.write_half(0x668AC, 0x1A4, 0x200).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert!(steps(&mut spu, 7).last().unwrap().newly_latched_irq);
    assert_eq!(spu.irq_flag(), Some(true));
    assert_eq!(
        steps(&mut spu, 28).last().unwrap(),
        &SampleReport {
            epoch: 35,
            newly_latched_irq: false,
        }
    );
    assert_eq!(spu.irq_flag(), Some(true));
    spu.write_half(0x65FCC, 0x1AA, 0).unwrap();
    assert_eq!(spu.irq_flag(), Some(false));
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(spu.current_epoch(), Some(35));
    assert_eq!(
        steps(&mut spu, 28).last().unwrap(),
        &SampleReport {
            epoch: 63,
            newly_latched_irq: true,
        }
    );
}

#[test]
fn later_voice_failure_preserves_epoch_and_rejects_retry() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.write_half(0x6E2E4, 16 + 6, 0x400).unwrap();
    assert_eq!(spu.read_half(0x66C68, 16 + 12), Ok(0));
    assert_eq!(spu.read_half(0x66C84, 16 + 14), Ok(0x200));
    spu.write_half(0x6E31C, 0x188, 0xFFFD).unwrap();
    spu.write_half(0x6E324, 0x18A, 0xFF).unwrap();
    assert_eq!(steps(&mut spu, 4).len(), 4);
    spu.write_half(0x6E31C, 0x188, 2).unwrap();
    write_header(&mut spu, 0x1000, 4);
    spu.write_half(0x668AC, 0x1A4, 0x202).unwrap();
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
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
    assert_eq!(
        spu.step_sample(),
        Err(Error::Terminal {
            epoch: 6,
            sample: 7,
        })
    );
}

#[test]
fn pio_header_write_is_seen_by_future_timed_fetch() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_all();
    spu.write_half(0x6E3E8, 0x1A6, 0x200).unwrap();
    spu.write_half(0x6E424, 0x1A8, 0).unwrap();
    assert_eq!(spu.ram_bytes(0x1000, 2).unwrap(), [0, 0]);
    assert_eq!(spu.current_epoch(), Some(0));
    assert_eq!(steps(&mut spu, 34).len(), 34);
    assert_eq!(
        spu.step_sample(),
        Err(Error::TimedVoice {
            pc: 0,
            epoch: 35,
            voice: 0,
            error: VoiceError::Cursor(CursorError::MissingHeader {
                block: RamAddress::new(0x1010).unwrap(),
            }),
        })
    );
    assert_eq!(spu.current_epoch(), Some(34));
}

#[test]
fn missing_irq_address_is_typed_before_any_voice_advances() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = begin_spu(0, None);
    spu.write_half(0x65FCC, 0x1AA, 0x40).unwrap();
    assert_eq!(
        spu.step_sample(),
        Err(Error::Missing {
            pc: 0,
            address: 0x1A4,
        })
    );
    assert_eq!(spu.current_epoch(), Some(0));
    spu.write_half(0x668AC, 0x1A4, 0).unwrap();
    assert_eq!(spu.step_sample().unwrap().epoch, 1);
    assert_eq!(spu.irq_flag(), Some(false));
}

fn timed_silent_repeat() -> LogicalSpu {
    let mut spu = timed_all();
    steps(&mut spu, 40);
    assert_eq!(spu.read_half(0, 12), Ok(0));
    spu.write_half(0x6EA10, 14, 0x400).unwrap();
    steps(&mut spu, 40);
    assert!(spu.timed_silent_reach(0).is_some());
    spu
}

#[test]
fn timed_silent_unknown_repeat_preserves_zero_without_headers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_silent_repeat();
    spu.write_half(0, 0x1A4, 0x3000).unwrap();
    spu.write_half(0, 0x1AA, 0x40).unwrap();
    spu.write_half(0, 6, 0x500).unwrap();
    spu.write_half(0, 4, 0x3FFF).unwrap();
    spu.write_half(0, 8, 0xFFFF).unwrap();
    spu.write_half(0, 10, 0xFFFF).unwrap();
    spu.write_half(0, 0x18C, 1).unwrap();
    steps(&mut spu, 1000);
    assert_eq!(spu.read_half(0, 12), Ok(0));
    assert_eq!(spu.read_half(0, 14), Ok(0x400));
    assert_eq!(spu.irq_flag(), Some(false));
}

#[test]
fn timed_silent_reachable_irq_is_unsettled() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_silent_repeat();
    spu.write_half(0, 0x1A4, 0x404).unwrap();
    spu.write_half(0, 0x1AA, 0x40).unwrap();
    assert_eq!(
        spu.step_sample(),
        Err(Error::Unsettled { pc: 0, offset: 14 })
    );
}

#[test]
fn timed_silent_second_distinct_repeat_is_unsettled() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_silent_repeat();
    spu.write_half(0, 14, 0x400).unwrap();
    steps(&mut spu, 1);
    assert_eq!(
        spu.write_half(0x6EA10, 14, 0x600),
        Err(Error::Unsettled {
            pc: 0x6EA10,
            offset: 14
        })
    );
}

#[test]
fn timed_silent_key_on_uses_regular_start_header_fetches() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut spu = timed_silent_repeat();
    spu.write_half(0, 6, 0x600).unwrap();
    spu.write_half(0, 0x188, 1).unwrap();
    steps(&mut spu, 2);
    assert!(matches!(spu.step_sample(), Err(Error::TimedVoice {
        voice: 0,
        error: VoiceError::Cursor(CursorError::MissingHeader { block }), ..
    }) if block.get() == 0x3000));
}
