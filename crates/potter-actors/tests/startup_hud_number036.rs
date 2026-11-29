use hp2_potter_actors::startup_hud_number::DecimalFormat;
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
#[test]
fn decimal_sign_extremes_zero_and_boundaries_match_the_reached_algorithm() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = source();
    let format = DecimalFormat::from_us_gam(&source).unwrap();
    for (value, expected) in [
        (0, "0"),
        (1, "1"),
        (9, "9"),
        (10, "10"),
        (99, "99"),
        (100, "100"),
        (-1, "-1"),
        (-10, "-10"),
        (i32::MIN, "-2147483648"),
        (i32::MAX, "2147483647"),
    ] {
        assert_eq!(
            format.format(value as u32),
            [expected.as_bytes(), &[0]].concat()
        );
    }
    for (pc, instruction) in [
        (0x61408, 0x00042023u32),
        (0x614C0, 0x00850019),
        (0x614D0, 0x000818C2),
        (0x614F0, 0xA2220000),
        (0x6191C, 0xA0400000),
        (0x17B50, 0xAC23DB60),
        (0x393A8, 0x94820000),
        (0x1A3E8, 0x96020000),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            instruction
        );
    }
}
#[test]
fn unknown_formats_defaults_and_dispatch_do_not_take_decimal_fast_path() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = source();
    for address in [
        0x7D4C8, 0x7D4C9, 0x7D4CA, 0x7D4DC, 0x7D4E5, 0x74C14, 0x74C18, 0x74C1C, 0x7BEA0,
    ] {
        let mut changed = source.clone();
        changed[address - 0xF800] ^= 1;
        assert!(DecimalFormat::from_us_gam(&changed).is_err());
    }
    assert!(DecimalFormat::from_us_gam(&[]).is_err());
}

#[test]
fn minute_second_rollover_clamp_and_source_wrapping() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let format = DecimalFormat::from_us_gam(&source()).unwrap();
    for (value, expected) in [
        (0, "00:00\0"),
        (59, "00:59\0"),
        (60, "01:00\0"),
        (5999, "99:59\0"),
        (6000, "99:59\0"),
        (u32::MAX, "99:59\0"),
        (1 << 19, "00:00\0"),
    ] {
        assert_eq!(format.format_minute_second(value), expected.as_bytes());
    }
}

#[test]
fn digit_sprites_reload_the_table_and_retain_packets_before_bad_input() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::{
        ActorError,
        startup_hud_frame::{Call, GenericOwner},
    };
    #[derive(Default)]
    struct Digits {
        calls: Vec<Call>,
        reads: Vec<u32>,
    }
    impl GenericOwner for Digits {
        fn read8(&mut self, _: u32, _: u32) -> Result<u8, ActorError> {
            unreachable!()
        }
        fn read16(&mut self, _: u32, _: u32) -> Result<u16, ActorError> {
            unreachable!()
        }
        fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
            assert!(matches!(pc, 0x2CA6C | 0x2CA8C));
            self.reads.push(address);
            Ok((address - 0x7E03C) / 4 + 100)
        }
        fn write(&mut self, _: u32, _: u32, _: u8, _: u32) -> Result<(), ActorError> {
            unreachable!()
        }
        fn call(&mut self, call: Call) -> Result<u32, ActorError> {
            self.calls.push(call);
            Ok(16)
        }
    }
    let mut owner = Digits::default();
    hp2_potter_actors::startup_hud_number::draw_digits(&mut owner, b"09\0", [100, 50]).unwrap();
    assert_eq!(owner.reads, [0x7E03C, 0x7E03C, 0x7E060, 0x7E060]);
    assert!(matches!(
        owner.calls.as_slice(),
        [
            Call::Call2C420 {
                pc: 0x2CA70,
                args: [100, 50, 100, 127, 0, 0, 0, 0]
            },
            Call::Call2C574 {
                pc: 0x2CA90,
                a0: 100
            },
            Call::Call2C420 {
                pc: 0x2CA70,
                args: [116, 50, 109, 127, 0, 0, 0, 0]
            },
            Call::Call2C574 {
                pc: 0x2CA90,
                a0: 109
            },
        ]
    ));
    for input in [b"0x\0".as_slice(), b"0".as_slice()] {
        let mut owner = Digits::default();
        assert!(
            hp2_potter_actors::startup_hud_number::draw_digits(&mut owner, input, [0, 0]).is_err()
        );
        assert_eq!(owner.calls.len(), 2);
    }
    let format = DecimalFormat::from_us_gam(&source()).unwrap();
    assert_eq!(format.format_width_two(0), b"00\0");
    assert_eq!(format.format_width_two(127), b"127\0");
    assert_eq!(format.format_width_two((-1i32) as u32), b"-1\0");
}

#[test]
fn card_percentage_and_thirty_hz_time_use_source_formats_and_cap() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let f = DecimalFormat::from_us_gam(&source()).unwrap();
    assert_eq!(f.format_card_percentage(65 << 12), "100%");
    assert_eq!(f.format_card_percentage(1 << 12), "1%");
    assert_eq!(f.format_card_time(108000 + 2 * 1800 + 3 * 30), "01'02'03");
    assert_eq!(f.format_card_time(0xA4CB80), "99'59'59");
}
