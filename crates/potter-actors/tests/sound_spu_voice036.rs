use hp2_potter_actors::sound_spu_cursor::{
    CursorError, HeaderSource, InitialOwedSamples, RamAddress,
};
use hp2_potter_actors::sound_spu_envelope::{AdsrRegister, Phase};
use hp2_potter_actors::sound_spu_voice::{
    HeaderFetch, HeaderFetchKind, SingleVoice, StepOutcome, VoiceError,
};
use std::cell::RefCell;
use std::collections::BTreeMap;

#[derive(Default)]
struct TestRam {
    flags: BTreeMap<u32, u8>,
    reads: RefCell<Vec<u32>>,
}

impl TestRam {
    fn with_flags(flags: &[(u32, u8)]) -> Self {
        Self {
            flags: flags.iter().copied().collect(),
            reads: RefCell::new(Vec::new()),
        }
    }

    fn reads(&self) -> Vec<u32> {
        self.reads.borrow().clone()
    }
}

impl HeaderSource for TestRam {
    fn flag_byte(&self, block: RamAddress) -> Option<u8> {
        let address = block.get() + 1;
        self.reads.borrow_mut().push(address);
        self.flags.get(&address).copied()
    }
}

fn address(value: u32) -> RamAddress {
    RamAddress::new(value).unwrap()
}

fn keyed_voice(epoch: u64, flags: u8) -> (SingleVoice, TestRam) {
    let mut voice = SingleVoice::new(epoch, InitialOwedSamples::One);
    voice.write_adsr_low(epoch, 0).unwrap();
    voice.write_adsr_high(epoch, 0).unwrap();
    voice.write_start(epoch, address(0x100)).unwrap();
    voice.write_pitch(epoch, 0x1000).unwrap();
    voice.key_on(epoch).unwrap();
    (voice, TestRam::with_flags(&[(0x101, flags)]))
}

fn keyed_voice_with_loop(flags: &[(u32, u8)], loop_address: u32) -> (SingleVoice, TestRam) {
    let epoch = 10;
    let mut voice = SingleVoice::new(epoch, InitialOwedSamples::One);
    voice.write_adsr_low(epoch, 0).unwrap();
    voice.write_adsr_high(epoch, 0).unwrap();
    voice.write_start(epoch, address(0x100)).unwrap();
    voice.write_pitch(epoch, 0x1000).unwrap();
    voice.write_loop(epoch, address(loop_address)).unwrap();
    voice.key_on(epoch).unwrap();
    (voice, TestRam::with_flags(flags))
}

fn discard_fetch(_: HeaderFetch) {}

#[test]
fn reset_and_reads_do_not_advance_or_invent_minimum_proof() {
    let voice = SingleVoice::new(40, InitialOwedSamples::Three);
    assert_eq!(voice.current_epoch(), 40);
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(voice.envelope().phase(), Phase::Stopped);
    assert!(voice.cursor().is_none());
    assert_eq!(voice.current_epoch(), 40);
}

#[test]
fn key_on_is_zero_until_exact_first_step_then_zero_adsr_values() {
    for (epoch, first_step) in [(10, 17), (11, 17), (12, 19)] {
        let (mut voice, ram) = keyed_voice(epoch, 0);
        assert_eq!(voice.read_envx(), 0);
        voice
            .advance_to(first_step - 1, &ram, discard_fetch)
            .unwrap();
        assert_eq!(voice.current_epoch(), first_step - 1);
        assert_eq!(voice.read_envx(), 0);
        assert_eq!(
            voice.step(first_step, &ram, discard_fetch),
            Ok(StepOutcome::Envelope(0x3800))
        );
        assert_eq!(voice.read_envx(), 0x3800);
        assert_eq!(
            voice.step(first_step + 1, &ram, discard_fetch),
            Ok(StepOutcome::Envelope(0x7000))
        );
        assert_eq!(
            voice.step(first_step + 2, &ram, discard_fetch),
            Ok(StepOutcome::Envelope(0x7fff))
        );
    }
}

#[test]
fn startup_fetches_are_three_distinct_samples_then_decode_on_first_step() {
    let (mut voice, ram) = keyed_voice(10, 0);
    let mut fetches = Vec::new();
    voice
        .advance_to(17, &ram, |fetch| fetches.push(fetch))
        .unwrap();
    let kinds: Vec<_> = fetches.iter().map(|fetch| fetch.kind).collect();
    assert_eq!(
        kinds,
        [
            HeaderFetchKind::Startup { ordinal: 0 },
            HeaderFetchKind::Startup { ordinal: 1 },
            HeaderFetchKind::Startup { ordinal: 2 },
            HeaderFetchKind::Decode,
        ]
    );
    let samples: Vec<_> = fetches.iter().map(|fetch| fetch.sample).collect();
    assert_eq!(samples, [13, 14, 15, 17]);
    assert_eq!(ram.reads(), [0x101, 0x101, 0x101, 0x101]);
}

#[test]
fn key_off_release_is_16383_then_zero_not_instant() {
    let (mut voice, ram) = keyed_voice(10, 0);
    voice.advance_to(19, &ram, discard_fetch).unwrap();
    assert_eq!(voice.read_envx(), 0x7fff);
    voice.key_off(19).unwrap();
    voice.key_off(19).unwrap();
    assert_eq!(voice.read_envx(), 0x7fff);
    assert_eq!(
        voice.step(20, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(16_383))
    );
    assert_eq!(voice.envelope().phase(), Phase::Release);
    assert_eq!(
        voice.step(21, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(0))
    );
    assert_eq!(voice.envelope().phase(), Phase::Stopped);
}

#[test]
fn key_off_during_pending_key_on_uses_start_sound_and_release_order() {
    let (mut same_applied, ram) = keyed_voice(10, 0);
    same_applied.key_off(10).unwrap();
    same_applied.advance_to(17, &ram, discard_fetch).unwrap();
    assert_eq!(same_applied.read_envx(), 0x3800);

    let (mut pending, ram) = keyed_voice(10, 0);
    pending.advance_to(11, &ram, discard_fetch).unwrap();
    pending.key_off(11).unwrap();
    pending.advance_to(16, &ram, discard_fetch).unwrap();
    assert_eq!(pending.read_envx(), 0);
    assert_eq!(
        pending.step(17, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(0))
    );
    assert_eq!(pending.envelope().phase(), Phase::Stopped);
}

#[test]
fn new_key_on_replaces_release_with_a_fresh_zero_epoch() {
    let (mut voice, ram) = keyed_voice(10, 0);
    voice.advance_to(19, &ram, discard_fetch).unwrap();
    voice.key_off(19).unwrap();
    voice.step(20, &ram, discard_fetch).unwrap();
    assert_eq!(voice.read_envx(), 16_383);
    voice.key_on(20).unwrap();
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(voice.envelope().phase(), Phase::Attack);
    voice.advance_to(26, &ram, discard_fetch).unwrap();
    assert_eq!(voice.read_envx(), 0);
    voice.step(27, &ram, discard_fetch).unwrap();
    assert_eq!(voice.read_envx(), 0x3800);
}

#[test]
fn midstream_adsr_pitch_start_and_fifo_writes_apply_at_next_sample() {
    let (mut voice, ram) = keyed_voice(10, 0);
    voice.advance_to(17, &ram, discard_fetch).unwrap();
    let fraction = voice.envelope().fraction();
    voice.write_adsr_low(17, 48 << 8).unwrap();
    voice.write_adsr_low(17, 48 << 8).unwrap();
    voice.write_adsr_high(17, 0x4000).unwrap();
    voice.write_pitch(17, 0x2000).unwrap();
    voice.write_start(17, address(0x200)).unwrap();
    assert_eq!(voice.read_envx(), 0x3800);
    assert_eq!(voice.envelope().fraction(), fraction);
    voice.step(18, &ram, discard_fetch).unwrap();
    assert_eq!(voice.read_envx(), 0x3800);
    assert_eq!(voice.envelope().fraction(), 1);
    assert_eq!(voice.envelope().config().low(), Some(48 << 8));
    assert_eq!(voice.envelope().config().high(), Some(0x4000));
    assert_eq!(voice.cursor().unwrap().pitch_step(), 0x20000);
    assert_eq!(voice.next_block(), Some(address(0x110)));
}

#[test]
fn repeat_write_before_third_startup_fetch_is_overridden_then_latches() {
    let (mut voice, ram) = keyed_voice(10, 4);
    voice.advance_to(11, &ram, discard_fetch).unwrap();
    voice.write_loop(11, address(0x80)).unwrap();
    voice.advance_to(14, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.write_loop(14, address(0x80)).unwrap();
    voice.step(15, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    assert!(!voice.cursor().unwrap().ignore_loop());
    voice.write_loop(15, address(0x80)).unwrap();
    voice.advance_to(17, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x80)));
    assert!(voice.cursor().unwrap().ignore_loop());
}

#[test]
fn non_repeating_end_header_stops_on_the_next_owed_sample() {
    let (mut voice, ram) = keyed_voice(10, 1);
    voice.advance_to(44, &ram, discard_fetch).unwrap();
    assert_ne!(voice.read_envx(), 0);
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 0);
    assert_eq!(voice.step(45, &ram, discard_fetch), Ok(StepOutcome::Ended));
    assert_eq!(voice.current_epoch(), 45);
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(voice.step(46, &ram, discard_fetch), Ok(StepOutcome::Silent));
    assert_eq!(ram.reads().len(), 4);
}

#[test]
fn missing_later_header_retains_completed_prefix_and_failed_sample_epoch() {
    let mut voice = SingleVoice::new(10, InitialOwedSamples::Three);
    voice.write_adsr_low(10, 0).unwrap();
    voice.write_adsr_high(10, 0).unwrap();
    voice.write_start(10, address(0)).unwrap();
    voice.write_pitch(10, 0x3fff).unwrap();
    voice.key_on(10).unwrap();
    let mut ram = TestRam::with_flags(&[(1, 0)]);
    voice.advance_to(23, &ram, discard_fetch).unwrap();
    let completed_epoch = voice.current_epoch();
    let completed_envx = voice.read_envx();
    assert_ne!(completed_envx, 0);
    assert_eq!(
        voice.step(24, &ram, discard_fetch),
        Err(VoiceError::Cursor(CursorError::MissingHeader {
            block: address(0x10)
        }))
    );
    assert_eq!(voice.current_epoch(), completed_epoch);
    assert_eq!(voice.read_envx(), completed_envx);
    ram.flags.insert(0x11, 0);
    assert!(voice.step(24, &ram, discard_fetch).is_ok());
    assert_eq!(voice.current_epoch(), 24);
}

#[test]
fn missing_adsr_is_typed_and_retry_does_not_reconsume_the_walk() {
    let mut voice = SingleVoice::new(10, InitialOwedSamples::One);
    voice.write_start(10, address(0x100)).unwrap();
    voice.write_pitch(10, 0x1000).unwrap();
    voice.key_on(10).unwrap();
    let ram = TestRam::with_flags(&[(0x101, 0)]);
    voice.advance_to(16, &ram, discard_fetch).unwrap();
    assert_eq!(
        voice.step(17, &ram, discard_fetch),
        Err(VoiceError::MissingAdsr(AdsrRegister::Low))
    );
    assert_eq!(voice.current_epoch(), 16);
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 27);
    voice.write_adsr_low(16, 0).unwrap();
    voice.write_adsr_high(16, 0).unwrap();
    assert_eq!(
        voice.step(17, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(0x3800))
    );
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 27);
    assert_eq!(ram.reads(), [0x101, 0x101, 0x101, 0x101]);
}

#[test]
fn backwards_mismatched_and_skipped_epochs_fail_before_effects() {
    let (mut voice, ram) = keyed_voice(10, 0);
    let before = voice.read_envx();
    assert_eq!(
        voice.write_adsr_low(9, 0x1234),
        Err(VoiceError::BackwardsEpoch {
            current: 10,
            requested: 9
        })
    );
    assert_eq!(
        voice.write_pitch(11, 0x2000),
        Err(VoiceError::EpochMismatch {
            current: 10,
            supplied: 11
        })
    );
    assert_eq!(voice.read_envx(), before);
    assert_eq!(voice.envelope().config().low(), None);
    assert_eq!(
        voice.step(12, &ram, discard_fetch),
        Err(VoiceError::NonContiguousStep {
            expected: 11,
            requested: 12
        })
    );
    assert_eq!(voice.current_epoch(), 10);
    assert_eq!(
        voice.advance_to(9, &ram, discard_fetch),
        Err(VoiceError::BackwardsEpoch {
            current: 10,
            requested: 9
        })
    );
}

#[test]
fn key_on_requires_start_and_pitch_only_when_used() {
    let mut voice = SingleVoice::new(0, InitialOwedSamples::One);
    assert_eq!(voice.key_on(0), Err(VoiceError::MissingStart));
    voice.write_start(0, address(0)).unwrap();
    assert_eq!(voice.key_on(0), Err(VoiceError::MissingPitch));
    assert_eq!(voice.read_envx(), 0);
    assert!(voice.cursor().is_none());
    voice.write_pitch(0, 0).unwrap();
    voice.key_on(0).unwrap();
    assert_eq!(voice.cursor().unwrap().pitch_step(), 1);
}

#[test]
fn rekey_uses_the_actual_header_latched_repeat_address() {
    let (mut voice, ram) = keyed_voice(10, 4);
    voice.advance_to(17, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.write_start(17, address(0x200)).unwrap();
    voice.key_on(17).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
}

#[test]
fn cpu_loop_before_same_sample_rekey_is_the_key_on_snapshot() {
    let (mut voice, ram) = keyed_voice(10, 4);
    voice.advance_to(17, &ram, discard_fetch).unwrap();
    voice.write_start(17, address(0x200)).unwrap();
    voice.write_loop(17, address(0x80)).unwrap();
    voice.key_on(17).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x80)));
    voice.step(18, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x80)));
}

#[test]
fn cpu_loop_after_same_sample_key_on_updates_the_new_cursor() {
    let (mut voice, ram) = keyed_voice(10, 4);
    voice.advance_to(17, &ram, discard_fetch).unwrap();
    voice.write_start(17, address(0x200)).unwrap();
    voice.key_on(17).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.write_loop(17, address(0xc0)).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.step(18, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0xc0)));
}

#[test]
fn header_latch_between_early_cpu_loop_and_rekey_replaces_that_write() {
    let (mut voice, ram) = keyed_voice(10, 4);
    voice.advance_to(11, &ram, discard_fetch).unwrap();
    voice.write_loop(11, address(0x80)).unwrap();
    voice.advance_to(15, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.write_start(15, address(0x200)).unwrap();
    voice.key_on(15).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
    voice.step(16, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x100)));
}

#[test]
fn idle_cpu_loop_survives_sample_advance_and_failed_key_on() {
    let mut voice = SingleVoice::new(0, InitialOwedSamples::One);
    let ram = TestRam::with_flags(&[]);
    voice.write_loop(0, address(0x80)).unwrap();
    voice.advance_to(1, &ram, discard_fetch).unwrap();
    assert!(ram.reads().is_empty());
    assert!(voice.cursor().is_none());
    assert_eq!(voice.key_on(1), Err(VoiceError::MissingStart));
    voice.write_start(1, address(0x100)).unwrap();
    assert_eq!(voice.key_on(1), Err(VoiceError::MissingPitch));
    voice.write_pitch(1, 0x1000).unwrap();
    voice.key_on(1).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x80)));
    voice.step(2, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x80)));
}

#[test]
fn known_repeat_restarts_silent_readout_on_the_stop_sample() {
    let (mut voice, ram) = keyed_voice_with_loop(&[(0x101, 1), (0x41, 0)], 0x40);
    voice.advance_to(44, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 0);
    assert_eq!(voice.cursor().unwrap().pitch_counter(), 0x10000);

    let mut fetches = Vec::new();
    assert_eq!(
        voice.step(45, &ram, |fetch| fetches.push(fetch)),
        Ok(StepOutcome::Ended)
    );
    assert_eq!(
        fetches,
        [HeaderFetch {
            sample: 45,
            kind: HeaderFetchKind::Decode,
            block: address(0x40),
            flags: 0,
            repeat_before: Some(address(0x40)),
        }]
    );
    assert_eq!(voice.current_epoch(), 45);
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(voice.envelope().level(), 0);
    assert_eq!(voice.next_block(), Some(address(0x50)));
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 27);
    assert_eq!(voice.cursor().unwrap().pitch_counter(), 0x10000);
    assert_eq!(ram.reads(), [0x101, 0x101, 0x101, 0x101, 0x41]);

    assert_eq!(voice.step(46, &ram, discard_fetch), Ok(StepOutcome::Silent));
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 26);
    assert_eq!(ram.reads().len(), 5);

    let config = voice.envelope().config();
    voice.key_on(46).unwrap();
    assert_eq!(voice.envelope().level(), 0);
    assert_eq!(voice.envelope().phase(), Phase::Attack);
    assert_eq!(voice.envelope().fraction(), 0);
    assert_eq!(voice.envelope().config(), config);
    assert!(!voice.envelope().stop_requested());
    voice.advance_to(52, &ram, discard_fetch).unwrap();
    assert_eq!(
        voice.step(53, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(14_336))
    );
}

#[test]
fn release_zero_switches_to_silent_readout_on_the_next_sample() {
    let (mut voice, mut ram) = keyed_voice(10, 0);
    ram.flags.insert(0x111, 0);
    voice.advance_to(19, &ram, discard_fetch).unwrap();
    voice.key_off(19).unwrap();
    voice.step(20, &ram, discard_fetch).unwrap();
    assert_eq!(
        voice.step(21, &ram, discard_fetch),
        Ok(StepOutcome::Envelope(0))
    );
    assert_eq!(voice.envelope().phase(), Phase::Stopped);
    let released = *voice.envelope();
    voice.advance_to(44, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 0);

    let mut fetches = Vec::new();
    assert_eq!(
        voice.step(45, &ram, |fetch| fetches.push(fetch)),
        Ok(StepOutcome::Silent)
    );
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(*voice.envelope(), released);
    assert_eq!(fetches.len(), 1);
    assert_eq!(fetches[0].sample, 45);
    assert_eq!(fetches[0].kind, HeaderFetchKind::Decode);
    assert_eq!(fetches[0].block, address(0x110));
    assert_eq!(voice.next_block(), Some(address(0x120)));
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 27);
    assert_eq!(voice.cursor().unwrap().pitch_counter(), 0x10000);
}

#[test]
fn decode_fetch_reports_repeat_before_current_flag_four_latch() {
    let (mut voice, ram) = keyed_voice_with_loop(&[(0x101, 0), (0x111, 4)], 0x40);
    voice.advance_to(44, &ram, discard_fetch).unwrap();
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x40)));

    let mut fetches = Vec::new();
    assert!(matches!(
        voice.step(45, &ram, |fetch| fetches.push(fetch)),
        Ok(StepOutcome::Envelope(_))
    ));
    assert_eq!(
        fetches,
        [HeaderFetch {
            sample: 45,
            kind: HeaderFetchKind::Decode,
            block: address(0x110),
            flags: 4,
            repeat_before: Some(address(0x40)),
        }]
    );
    assert_eq!(voice.cursor().unwrap().loop_address(), Some(address(0x110)));
}

#[test]
fn missing_repeat_header_preserves_stop_prefix_and_allows_same_sample_retry() {
    let (mut voice, mut ram) = keyed_voice_with_loop(&[(0x101, 1)], 0x40);
    voice.write_adsr_low(10, 60 << 8).unwrap();
    voice.advance_to(44, &ram, discard_fetch).unwrap();
    let completed_envx = voice.read_envx();
    assert_ne!(completed_envx, 0);
    let phase = voice.envelope().phase();
    let fraction = voice.envelope().fraction();
    let config = voice.envelope().config();
    let stop_requested = voice.envelope().stop_requested();
    assert_ne!(fraction, 0);

    assert_eq!(
        voice.step(45, &ram, discard_fetch),
        Err(VoiceError::Cursor(CursorError::MissingHeader {
            block: address(0x40)
        }))
    );
    assert_eq!(voice.current_epoch(), 44);
    assert_eq!(voice.read_envx(), 0);
    assert_eq!(voice.envelope().level(), 0);
    assert_eq!(voice.envelope().phase(), phase);
    assert_eq!(voice.envelope().fraction(), fraction);
    assert_eq!(voice.envelope().config(), config);
    assert_eq!(voice.envelope().stop_requested(), stop_requested);
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 0);
    assert_eq!(voice.cursor().unwrap().pitch_counter(), 0x10000);
    assert_eq!(voice.next_block(), None);
    assert_eq!(ram.reads(), [0x101, 0x101, 0x101, 0x101, 0x41]);

    ram.flags.insert(0x41, 0);
    let mut fetches = Vec::new();
    assert_eq!(
        voice.step(45, &ram, |fetch| fetches.push(fetch)),
        Ok(StepOutcome::Silent)
    );
    assert_eq!(voice.current_epoch(), 45);
    assert_eq!(voice.envelope().level(), 0);
    assert_eq!(voice.envelope().phase(), phase);
    assert_eq!(voice.envelope().fraction(), fraction);
    assert_eq!(voice.envelope().config(), config);
    assert_eq!(voice.envelope().stop_requested(), stop_requested);
    assert_eq!(fetches.len(), 1);
    assert_eq!(fetches[0].block, address(0x40));
    assert_eq!(voice.next_block(), Some(address(0x50)));
    assert_eq!(voice.cursor().unwrap().remaining_samples(), 27);
}
