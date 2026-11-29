use hp2_potter_actors::sound_spu_envelope::{
    AdsrConfig, AdsrRegister, Envelope, EnvelopeError, Phase,
};

fn enter_sustain(sustain_level: u16) -> Envelope {
    let mut envelope = Envelope::from_registers(0x00C0 | (sustain_level & 0xF), 0);
    envelope.key_on();
    assert_eq!(envelope.step(), Ok(14_336));
    assert_eq!(envelope.step(), Ok(28_672));
    assert_eq!(envelope.step(), Ok(32_767));
    for _ in 0..4_096 {
        envelope.step().unwrap();
        if envelope.phase() == Phase::Sustain {
            return envelope;
        }
    }
    panic!("decay did not reach sustain");
}

#[test]
fn zero_adsr_has_independent_attack_and_release_values() {
    let mut envelope = Envelope::from_registers(0, 0);
    assert_eq!(envelope.step(), Ok(0));
    envelope.key_on();
    assert_eq!(envelope.level(), 0);
    assert_eq!(envelope.fraction(), 0);
    assert_eq!(envelope.step(), Ok(14_336));
    assert_eq!(envelope.step(), Ok(28_672));
    assert_eq!(envelope.step(), Ok(32_767));
    assert_eq!(envelope.phase(), Phase::Decay);

    envelope.key_off();
    assert_eq!(envelope.phase(), Phase::Decay);
    envelope.key_off();
    assert_eq!(envelope.step(), Ok(16_383));
    assert_eq!(envelope.phase(), Phase::Release);
    assert_eq!(envelope.step(), Ok(0));
    assert_eq!(envelope.phase(), Phase::Stopped);
    assert_ne!(envelope.level(), 1);
}

#[test]
fn attack_rate_steps_shifts_and_fraction_boundaries() {
    let cases = [
        (0_u16, 14_336_u16),
        (1, 12_288),
        (2, 10_240),
        (3, 8_192),
        (4, 7_168),
        (44, 7),
        (47, 4),
    ];
    for (rate, expected) in cases {
        let mut envelope = Envelope::from_registers(rate << 8, 0);
        envelope.key_on();
        assert_eq!(envelope.step(), Ok(expected), "rate {rate}");
        assert_eq!(envelope.fraction(), 0, "rate {rate}");
    }

    let mut slow = Envelope::from_registers(48 << 8, 0);
    slow.key_on();
    assert_eq!(slow.step(), Ok(0));
    assert_eq!(slow.fraction(), 1);
    assert_eq!(slow.step(), Ok(7));
    assert_eq!(slow.fraction(), 0);

    let mut frozen = Envelope::from_registers(0x7F << 8, 0);
    frozen.key_on();
    assert_eq!(frozen.step(), Ok(0));
    assert_eq!(frozen.fraction(), 0);
    assert_eq!(frozen.phase(), Phase::Attack);
}

#[test]
fn exponential_attack_uses_knee_and_saturates_adjusted_rate() {
    let mut envelope = Envelope::from_registers(0x8000 | (3 << 8), 0);
    envelope.key_on();
    assert_eq!(envelope.step(), Ok(8_192));
    assert_eq!(envelope.step(), Ok(16_384));
    assert_eq!(envelope.step(), Ok(24_576));
    assert_eq!(envelope.step(), Ok(26_624));

    envelope.set_low(0x8000 | (126 << 8));
    assert_eq!(envelope.step(), Ok(26_624));
    assert_eq!(envelope.fraction(), 1);

    envelope.set_low(0x8000 | (127 << 8));
    let fraction = envelope.fraction();
    assert_eq!(envelope.step(), Ok(26_624));
    assert_eq!(envelope.fraction(), fraction);
}

#[test]
fn decay_is_exponential_and_checks_sustain_only_on_rate_steps() {
    let mut fast = Envelope::from_registers(0x000F, 0);
    fast.key_on();
    fast.step().unwrap();
    fast.step().unwrap();
    fast.step().unwrap();
    assert_eq!(fast.phase(), Phase::Decay);
    assert_eq!(fast.step(), Ok(16_383));
    assert_eq!(fast.phase(), Phase::Sustain);

    let mut slow = Envelope::from_registers(0x00CF, 0);
    slow.key_on();
    slow.step().unwrap();
    slow.step().unwrap();
    slow.step().unwrap();
    assert_eq!(slow.step(), Ok(32_767));
    assert_eq!(slow.fraction(), 1);
    assert_eq!(slow.phase(), Phase::Decay);
    assert_eq!(slow.step(), Ok(32_759));
    assert_eq!(slow.fraction(), 0);
    assert_eq!(slow.phase(), Phase::Sustain);
}

#[test]
fn sustain_modes_direction_knee_rates_and_clamps() {
    let mut linear_down = enter_sustain(15);
    assert_eq!(linear_down.level(), 32_759);
    linear_down.set_high(0x4000);
    assert_eq!(linear_down.step(), Ok(16_375));

    let mut exponential_down = enter_sustain(15);
    exponential_down.set_high(0xC000);
    assert_eq!(exponential_down.step(), Ok(16_379));

    let mut linear_up = enter_sustain(15);
    linear_up.set_high(0);
    assert_eq!(linear_up.step(), Ok(32_767));
    assert_eq!(linear_up.step(), Ok(32_767));

    let mut exponential_up = enter_sustain(12);
    assert_eq!(exponential_up.level(), 26_620);
    exponential_up.set_high(0x8000);
    assert_eq!(exponential_up.step(), Ok(30_204));

    let mut fractional = enter_sustain(15);
    fractional.set_high(0x4000 | (48 << 6));
    assert_eq!(fractional.step(), Ok(32_759));
    assert_eq!(fractional.fraction(), 1);
    assert_eq!(fractional.step(), Ok(32_751));
    assert_eq!(fractional.fraction(), 0);

    let mut frozen = enter_sustain(15);
    frozen.set_high(0x7FC0);
    assert_eq!(frozen.step(), Ok(32_759));
    assert_eq!(frozen.fraction(), 0);
}

#[test]
fn release_modes_frozen_coarse_rate_and_fraction_boundaries() {
    let mut exponential = Envelope::from_registers(0, 0x20);
    exponential.key_on();
    exponential.step().unwrap();
    exponential.step().unwrap();
    exponential.step().unwrap();
    exponential.key_off();
    assert_eq!(exponential.step(), Ok(16_383));

    let mut frozen = Envelope::from_registers(0, 0x1F);
    frozen.key_on();
    frozen.step().unwrap();
    frozen.step().unwrap();
    frozen.step().unwrap();
    frozen.key_off();
    assert_eq!(frozen.step(), Ok(32_767));
    assert_eq!(frozen.fraction(), 0);
    assert_eq!(frozen.phase(), Phase::Release);

    let mut fractional = Envelope::from_registers(0, 12);
    fractional.key_on();
    fractional.step().unwrap();
    fractional.step().unwrap();
    fractional.step().unwrap();
    fractional.key_off();
    assert_eq!(fractional.step(), Ok(32_767));
    assert_eq!(fractional.fraction(), 1);
    assert_eq!(fractional.step(), Ok(32_759));
    assert_eq!(fractional.fraction(), 0);
}

#[test]
fn exponential_signed_arithmetic_reaches_zero_without_unsigned_wrap() {
    let mut envelope = Envelope::from_registers(0, 0x20);
    envelope.key_on();
    envelope.step().unwrap();
    envelope.step().unwrap();
    envelope.step().unwrap();
    envelope.key_off();

    let mut previous = envelope.level();
    for _ in 0..20_000 {
        let current = envelope.step().unwrap();
        assert!(current <= previous);
        previous = current;
        if current == 0 {
            break;
        }
    }
    assert_eq!(envelope.level(), 0);
    assert_eq!(envelope.phase(), Phase::Release);
    assert_eq!(envelope.step(), Ok(0));
}

#[test]
fn live_register_writes_preserve_dynamic_state() {
    let mut envelope = Envelope::from_registers(0, 0);
    envelope.key_on();
    assert_eq!(envelope.step(), Ok(14_336));

    envelope.set_low(48 << 8);
    assert_eq!(envelope.level(), 14_336);
    assert_eq!(envelope.fraction(), 0);
    assert_eq!(envelope.phase(), Phase::Attack);
    assert_eq!(envelope.config().low(), Some(48 << 8));
    assert_eq!(envelope.step(), Ok(14_336));
    assert_eq!(envelope.fraction(), 1);

    envelope.set_high(0xBEEF);
    assert_eq!(envelope.level(), 14_336);
    assert_eq!(envelope.fraction(), 1);
    assert_eq!(envelope.phase(), Phase::Attack);
    assert_eq!(envelope.config().high(), Some(0xBEEF));
}

#[test]
fn repeated_key_on_and_key_off_reset_or_preserve_the_correct_epoch() {
    let mut envelope = Envelope::from_registers(0, 0);
    envelope.key_on();
    envelope.step().unwrap();
    envelope.step().unwrap();
    envelope.key_off();
    assert!(envelope.stop_requested());
    assert_eq!(envelope.level(), 28_672);

    envelope.key_on();
    assert!(!envelope.stop_requested());
    assert_eq!(envelope.level(), 0);
    assert_eq!(envelope.fraction(), 0);
    assert_eq!(envelope.phase(), Phase::Attack);
    assert_eq!(envelope.step(), Ok(14_336));

    envelope.key_off();
    envelope.key_off();
    assert_eq!(envelope.step(), Ok(0));
    assert_eq!(envelope.phase(), Phase::Stopped);
    envelope.key_on();
    assert_eq!(envelope.step(), Ok(14_336));
}

#[test]
fn unknown_registers_are_typed_errors_without_partial_steps() {
    let mut envelope = Envelope::new(AdsrConfig::unknown());
    assert_eq!(envelope.step(), Ok(0));
    envelope.key_on();
    let before = envelope;
    assert_eq!(
        envelope.step(),
        Err(EnvelopeError::UnknownRegister(AdsrRegister::Low))
    );
    assert_eq!(envelope, before);

    envelope.set_low(0);
    assert_eq!(envelope.step(), Ok(14_336));
    envelope.key_off();
    let before = envelope;
    assert_eq!(
        envelope.step(),
        Err(EnvelopeError::UnknownRegister(AdsrRegister::High))
    );
    assert_eq!(envelope, before);
    envelope.set_high(0);
    assert_eq!(envelope.step(), Ok(0));
    assert_eq!(envelope.phase(), Phase::Stopped);
}

#[test]
fn all_source_bits_are_retained_and_all_ones_rates_freeze() {
    let mut envelope = Envelope::from_registers(0xFFFF, 0xFFFF);
    assert_eq!(envelope.config().low(), Some(0xFFFF));
    assert_eq!(envelope.config().high(), Some(0xFFFF));
    envelope.key_on();
    assert_eq!(envelope.step(), Ok(0));
    envelope.key_off();
    assert_eq!(envelope.step(), Ok(0));
    assert_eq!(envelope.fraction(), 0);
    assert_eq!(envelope.phase(), Phase::Release);
}

#[test]
fn adpcm_end_clear_zeroes_only_level_and_key_on_starts_fresh() {
    let mut envelope = Envelope::from_registers(60 << 8, 0x1234);
    envelope.key_on();
    for _ in 0..19 {
        envelope.step().unwrap();
    }
    assert_eq!(envelope.level(), 7);
    assert_eq!(envelope.fraction(), 3);
    assert_eq!(envelope.phase(), Phase::Attack);
    envelope.key_off();
    assert!(envelope.stop_requested());
    let config = envelope.config();

    envelope.clear_level_at_adpcm_end();
    assert_eq!(envelope.level(), 0);
    assert_eq!(envelope.fraction(), 3);
    assert_eq!(envelope.phase(), Phase::Attack);
    assert_eq!(envelope.config(), config);
    assert!(envelope.stop_requested());

    envelope.key_on();
    assert_eq!(envelope.level(), 0);
    assert_eq!(envelope.fraction(), 0);
    assert_eq!(envelope.phase(), Phase::Attack);
    assert_eq!(envelope.config(), config);
    assert!(!envelope.stop_requested());
    assert_eq!(envelope.step(), Ok(0));
    assert_eq!(envelope.fraction(), 1);
}
