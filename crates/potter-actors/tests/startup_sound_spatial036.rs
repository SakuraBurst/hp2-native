#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::ActorError;
use hp2_potter_actors::math::Tables;
use hp2_potter_actors::startup_sound_spatial::{DistanceReport, distance, pitch_scale};
use hp2_potter_static_world::Executable;

fn executable_bytes() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn tables() -> Tables {
    Tables::new(&Executable::parse(&executable_bytes()).unwrap()).unwrap()
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn check_raw_words(bytes: &[u8], anchors: &[(u32, u32)]) {
    for &(pc, expected) in anchors {
        assert_eq!(raw_word(bytes, pc), expected, "PC {pc:08X}");
    }
}

#[test]
fn distance_raw_source_anchors_and_delay_slots_match() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    check_raw_words(
        &executable_bytes(),
        &[
            (0x52DF4, 0x27BDFFC0),
            (0x52E1C, 0x00431023),
            (0x52E20, 0x00021183),
            (0x52E38, 0x00431023),
            (0x52E3C, 0x00021143),
            (0x52E54, 0x00431023),
            (0x52E58, 0x00021183),
            (0x52E5C, 0x0C019667),
            (0x52E60, 0xAFA20018),
            (0x52E70, 0x00431021),
            (0x52E74, 0x12000004),
            (0x52E78, 0x00442021),
            (0x52E7C, 0x0C018CFA),
            (0x52E84, 0xAE020000),
            (0x52E88, 0x1220000B),
            (0x52E90, 0x8FA40010),
            (0x52E94, 0x8FA50018),
            (0x52E98, 0x0C018C32),
            (0x52EA4, 0x8463DB0E),
            (0x52EAC, 0x00431023),
            (0x52EB0, 0x30420FFF),
            (0x52EC4, 0x03E00008),
            (0x52EC8, 0x27BD0040),
        ],
    );
}

#[test]
fn pitch_raw_source_anchors_and_division_guards_match() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    check_raw_words(
        &executable_bytes(),
        &[
            (0x53744, 0x10800066),
            (0x53748, 0x24021000),
            (0x5374C, 0x1C80003A),
            (0x53750, 0x00802821),
            (0x53754, 0x00042023),
            (0x53758, 0x00802821),
            (0x53760, 0x00A40018),
            (0x53764, 0x00002812),
            (0x53768, 0x00003810),
            (0x5376C, 0x00052B02),
            (0x53770, 0x00073D00),
            (0x53774, 0x00A72825),
            (0x5377C, 0x00C50018),
            (0x5379C, 0x00680018),
            (0x537C0, 0x00480018),
            (0x537E8, 0x00680018),
            (0x53804, 0x00A2001A),
            (0x53808, 0x14400002),
            (0x53810, 0x0007000D),
            (0x53814, 0x2401FFFF),
            (0x53818, 0x14410004),
            (0x53820, 0x14A10002),
            (0x53828, 0x0006000D),
            (0x5382C, 0x00002812),
            (0x53830, 0x03E00008),
            (0x53834, 0x00051100),
            (0x53838, 0x00003821),
            (0x5383C, 0x00A40018),
            (0x53858, 0x00C50018),
            (0x53878, 0x00480018),
            (0x53898, 0x00680018),
            (0x538C0, 0x00680018),
            (0x538D8, 0x03E00008),
            (0x538DC, 0x00431021),
            (0x538E0, 0x03E00008),
            (0x538E4, 0x00000000),
        ],
    );
}

#[test]
fn zero_displacement_skips_unrequested_outputs_but_still_sums_squares() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert_eq!(
        distance(&tables(), [7, -9, 11], [7, -9, 11], -57, false, false).unwrap(),
        DistanceReport {
            delta: [0, 0, 0],
            squares: [0, 0, 0],
            square_sum: 0,
            distance: None,
            direction: None,
        }
    );
}

#[test]
fn distance_uses_xz_y_scaling_ratan2_order_and_signed_yaw() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let tables = tables();
    assert_eq!(
        distance(&tables, [128, -96, -192], [64, 32, 64], -1, true, true).unwrap(),
        DistanceReport {
            delta: [1, -4, -4],
            squares: [1, 16, 16],
            square_sum: 33,
            distance: Some(367),
            direction: Some(1889),
        }
    );
    assert_eq!(
        distance(&tables, [128, -96, -192], [64, 32, 64], -1, true, false).unwrap(),
        DistanceReport {
            delta: [1, -4, -4],
            squares: [1, 16, 16],
            square_sum: 33,
            distance: Some(367),
            direction: None,
        }
    );
    assert_eq!(
        distance(&tables, [128, -96, -192], [64, 32, 64], -1, false, true).unwrap(),
        DistanceReport {
            delta: [1, -4, -4],
            squares: [1, 16, 16],
            square_sum: 33,
            distance: None,
            direction: Some(1889),
        }
    );
}

#[test]
fn unrequested_direction_does_not_call_ratan2_with_large_arguments() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let report = distance(&tables(), [0x0800_0000, 0, 0], [0, 0, 0], 0, true, false).unwrap();
    assert_eq!(report.delta, [0x20_0000, 0, 0]);
    assert_eq!(report.squares, [0, 0, 0]);
    assert_eq!(report.square_sum, 0);
    assert_eq!(report.distance, Some(0));
    assert_eq!(report.direction, None);
}

#[test]
fn signed_ir_truncation_wraps_sqrt_input_and_can_skip_sqrt() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let tables = tables();
    let report = distance(
        &tables,
        [0x20_0000, 0, 0x20_0000],
        [0, 0, 0],
        -1,
        false,
        true,
    )
    .unwrap();
    assert_eq!(report.delta, [32_768, 0, 32_768]);
    assert_eq!(report.squares, [1_073_741_824, 0, 1_073_741_824]);
    assert_eq!(report.square_sum, i32::MIN);
    assert_eq!(report.distance, None);
    assert_eq!(report.direction, Some(513));
    assert_eq!(
        distance(
            &tables,
            [0x20_0000, 0, 0x20_0000],
            [0, 0, 0],
            -1,
            true,
            true,
        ),
        Err(ActorError::Range("sqrt table index -192".into()))
    );
}

#[test]
fn pitch_zero_and_small_values_keep_source_fixed_point_rounding() {
    for (adjustment, expected) in [
        (0, 0x1000),
        (1, 0x1000),
        (-1, 0x1000),
        (0x1000, 8146),
        (-0x1000, 2048),
    ] {
        assert_eq!(pitch_scale(adjustment).unwrap(), expected, "{adjustment}");
    }
}

#[test]
fn pitch_caller_bounds_and_immediately_outside_values_match_both_paths() {
    for (adjustment, expected) in [
        (0xA000, 357_886),
        (-0xA000, 32),
        (0xA001, 357_906),
        (-0xA001, 32),
    ] {
        assert_eq!(pitch_scale(adjustment).unwrap(), expected, "{adjustment}");
    }
}

#[test]
fn pitch_uses_full_64_bit_products_and_wrapping_negation_outside_caller_bounds() {
    for (adjustment, expected) in [
        (0x10_0000, 65_218_304),
        (-0x10_0000, 0),
        (i32::MAX, 1_488_205_837),
        (i32::MIN, 0),
    ] {
        assert_eq!(pitch_scale(adjustment).unwrap(), expected, "{adjustment}");
    }
}
