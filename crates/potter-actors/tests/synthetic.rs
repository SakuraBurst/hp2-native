//! Boundaries of the slice's building blocks on hand-built values: guest words of a block (width,
//! alignment, pointer kind, range), the address map at the continuation boundary, the VM's
//! fixed-point multiply, the library LCG, the action edges and the mapper thresholds; with
//! `US.GAM` present also the mapper's digital directions and the `RotMatrix` port at zero angles.

use hp2_potter_actors::ActorError;
use hp2_potter_actors::actor::Block;
use hp2_potter_actors::camera::rot_matrix;
use hp2_potter_actors::input::{Edges, PadKind, Thresholds, map_digital};
use hp2_potter_actors::math::{Rand, Tables, fixmul};
use hp2_potter_actors::value::{Ptr, Value};
use hp2_potter_actors::world::GuestMap;
use hp2_potter_static_world::Executable;

#[test]
fn block_words_check_width_alignment_kind_and_range() {
    let mut b = Block::from_words(
        vec![Value::Int(0x1122_3344), Value::Ptr(Ptr::Heap(8))],
        "test",
    );
    assert_eq!(b.u16(0).unwrap(), 0x3344);
    assert_eq!(b.u16(2).unwrap(), 0x1122);
    assert_eq!(b.u8(3).unwrap(), 0x11);
    b.set_u16(2, 0xABCD).unwrap();
    b.set_u8(0, 0x99).unwrap();
    assert_eq!(
        b.u32(0).unwrap(),
        0xABCD_3399,
        "narrow stores keep the other bytes"
    );
    assert!(
        matches!(b.u32(2), Err(ActorError::Range(_))),
        "unaligned word"
    );
    assert!(
        matches!(b.u16(1), Err(ActorError::Range(_))),
        "unaligned halfword"
    );
    assert!(
        matches!(b.u32(8), Err(ActorError::Range(_))),
        "beyond the block"
    );
    assert!(
        matches!(b.u32(4), Err(ActorError::Kind(_))),
        "a pointer word read as a number"
    );
    assert!(
        matches!(b.set_u16(4, 1), Err(ActorError::Kind(_))),
        "a narrow store into a pointer word"
    );
    assert_eq!(b.ptr(4).unwrap(), Some(Ptr::Heap(8)));
    b.set_u32(4, 0).unwrap();
    assert_eq!(b.ptr(4).unwrap(), None, "a zero word is the null pointer");
    b.set_u32(4, 5).unwrap();
    assert!(
        matches!(b.ptr(4), Err(ActorError::Kind(_))),
        "a non-zero integer is not a pointer"
    );
}

#[test]
fn guest_addresses_become_handles_or_errors() {
    let g = GuestMap {
        dpsx_base: 0x000C_6FE0,
        dpsx_len: 0x100,
        heap_base: 0x0018_7E44,
        objects: vec![0x0019_CA60],
    };
    assert_eq!(
        g.resolve(0x800C_6FE4, 0x40).unwrap(),
        Ptr::Dpsx(4),
        "KSEG0 addresses map too"
    );
    assert!(g.resolve(0x000C_70E0, 0x40).is_err(), "one past the chunk");
    assert_eq!(g.resolve(0x0018_7E48, 0x40).unwrap(), Ptr::Heap(4));
    assert!(g.resolve(0x0018_7E84, 0x40).is_err(), "one past the heap");
    assert_eq!(g.resolve(0x0007_F7F0, 0).unwrap(), Ptr::Global(1));
    assert!(g.resolve(0x0007_F7F1, 0).is_err(), "unaligned global");
    assert_eq!(g.resolve(0x0019_CA60, 0).unwrap(), Ptr::Object(0));
    assert!(
        g.resolve(0x0019_CA94, 0).is_err(),
        "a field of an object is not an object"
    );
    assert!(g.resolve(0x0000_1000, 0).is_err(), "unmapped");
}

#[test]
fn fixmul_matches_the_64_bit_product_shifted_by_12() {
    for &(a, b) in &[
        (0x1000, 0x1000),
        (-0x1000, 0x2345),
        (0x7FFF_FFFF, 0x7FFF_FFFF),
        (i32::MIN, 0x1000),
        (-1, -1),
        (3, -5),
    ] {
        let expect = ((i64::from(a) * i64::from(b)) >> 12) as i32;
        assert_eq!(fixmul(a, b), expect, "{a:#x} * {b:#x}");
    }
}

#[test]
fn rand_is_the_library_lcg() {
    let mut r = Rand { seed: 1 };
    let mut seed: u32 = 1;
    for _ in 0..5 {
        seed = seed.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        assert_eq!(r.call(), (seed >> 16) & 0x7FFF);
        assert_eq!(r.seed, seed);
    }
}

#[test]
fn edges_follow_the_action_word() {
    let mut e = Edges::default();
    e.tick(0x10);
    assert_eq!((e.pressed, e.released, e.previous), (0x10, 0, 0x10));
    e.tick(0x30);
    assert_eq!((e.pressed, e.released, e.previous), (0x20, 0, 0x30));
    e.tick(0x20);
    assert_eq!((e.pressed, e.released, e.previous), (0, 0x10, 0x20));
}

#[test]
fn thresholds_take_the_smallest_half_range() {
    // mids 128, maxima 255/250, minima 0/10: half-ranges 128, 127, 118, 122 -> 118
    let t = Thresholds::from_calibration([128, 128, 255, 250, 0, 10]);
    assert_eq!(t.direction, (118 * 3) >> 3);
    assert_eq!(
        t.relative,
        ((u64::from(236u32) * 0xAAAA_AAAB) >> 32) as u32 >> 1
    );
}

fn us_gam() -> Option<Executable> {
    hp2_test_data::us_gam()
        .ok()
        .map(|b| Executable::parse(&b).unwrap())
}

#[test]
fn mapper_directions_and_rotation_at_zero() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let Some(exe) = us_gam() else {
        eprintln!("skipped: US.GAM is not present");
        return;
    };
    let tables = Tables::new(&exe).unwrap();
    let th = Thresholds::from_executable(&exe).unwrap();
    assert_eq!(
        (th.direction, th.relative),
        (47, 84),
        "the calibration words of US.GAM"
    );
    let none = map_digital(&tables, 0xFFFF, PadKind::Digital, th, 0, Some(0), 2).unwrap();
    assert_eq!((none.actions, none.magnitude), (0, 0));
    for (bit, x, y) in [
        (0x10u16, 0, 0x1FC0),
        (0x40, 0, -0x2000),
        (0x80, 0x1FC0, 0),
        (0x20, -0x2000, 0),
    ] {
        let o = map_digital(&tables, !bit, PadKind::Digital, th, 0, Some(0), 2).unwrap();
        assert_eq!(o.pad, u32::from(bit));
        assert_eq!(o.magnitude, 0xB5);
        assert_eq!(
            (o.stick_x, o.stick_y),
            (!(x as u32), !(y as u32)),
            "stick of {bit:#x} stored inverted"
        );
        assert_eq!(o.actions & 0xF0, u32::from(bit));
        assert_ne!(o.actions & 0xF_0000, 0, "a relative direction bit");
    }
    let r = rot_matrix(&exe, [0, 0, 0]).unwrap();
    assert_eq!(r, [4096, 0, 0, 0, 4096, 0, 0, 0, 4096]);
}
