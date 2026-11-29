//! The face texture swap primitives (task 016, `material`) on hand-built records and faces: the pool
//! record of `fn_00047D0C` (CLUT, texture page, the U and V pair exchanges), the corner test
//! `fn_00047C8C`, the face loop (which faces a swap takes, a face swapped twice in one tick), the
//! undo `fn_00039DC8` (last entry first), full-pool skips, and errors for undefined accesses.

use std::rc::Rc;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::material::{
    FaceSlot, Materials, POOL_RECORDS, Undo, pool_record, shares_corner, swap_faces,
};
use hp2_potter_static_world::tpsx::TextureRecord;

/// A record from its twelve bytes `u0 v0 clut u1 v1 tpage u2 v2 u3 v3`.
fn rec(uv: [(u8, u8); 4], clut: u16, tpage: u16) -> TextureRecord {
    let [(u0, v0), (u1, v1), (u2, v2), (u3, v3)] = uv;
    TextureRecord {
        words: [
            u32::from(u0) | u32::from(v0) << 8 | u32::from(clut) << 16,
            u32::from(u1) | u32::from(v1) << 8 | u32::from(tpage) << 16,
            u32::from(u2) | u32::from(v2) << 8 | u32::from(u3) << 16 | u32::from(v3) << 24,
        ],
    }
}

fn bytes(r: &TextureRecord) -> Vec<u8> {
    r.words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The new record's bytes land in the pool record by the face's own record (`0x00047E00..0x00047F38`);
/// every traced swap is compared in `reference_render.rs`.
#[test]
fn pool_record_copies_clut_and_page_and_exchanges_pairs() {
    let new = rec(
        [(0x8C, 0xFB), (0xA7, 0xFB), (0x8C, 0xEC), (0xA7, 0xEC)],
        0x6A20,
        0x2F,
    );
    // own record with u3 < u0 and v3 < v2: everything kept
    let keep = rec([(9, 9), (1, 1), (5, 9), (1, 1)], 0, 0);
    assert_eq!(bytes(&pool_record(&new, &keep)), bytes(&new));
    // u3 >= u0: u0 <-> u1, u2 <-> u3; v3 < v2 kept
    let swap_u = rec([(1, 9), (9, 1), (1, 9), (9, 1)], 0, 0);
    assert_eq!(
        bytes(&pool_record(&new, &swap_u)),
        bytes(&rec(
            [(0xA7, 0xFB), (0x8C, 0xFB), (0xA7, 0xEC), (0x8C, 0xEC)],
            0x6A20,
            0x2F
        ))
    );
    // v3 >= v2: v0 <-> v1, v2 <-> v3
    let swap_v = rec([(9, 1), (1, 9), (9, 1), (1, 9)], 0, 0);
    assert_eq!(
        bytes(&pool_record(&new, &swap_v)),
        bytes(&rec(
            [(0x8C, 0xFB), (0xA7, 0xFB), (0x8C, 0xEC), (0xA7, 0xEC)],
            0x6A20,
            0x2F
        )),
        "this new record has equal V in each pair"
    );
    let tall = rec([(0, 1), (0, 2), (0, 3), (0, 4)], 7, 0x40);
    let out = pool_record(&tall, &swap_v);
    assert_eq!(bytes(&out)[1..2], [2], "v0 <- v1");
    assert_eq!(bytes(&out)[5..6], [1], "v1 <- v0");
    assert_eq!(bytes(&out)[9..10], [4], "v2 <- v3");
    assert_eq!(bytes(&out)[11..12], [3], "v3 <- v2");
    // the texture page: bit 0x40 set -> minus 0x20 (semi-transparency 2/3 -> 1/2); else as is
    assert_eq!(out.tpage(), 0x20);
    assert_eq!(out.clut(), 7);
    assert_eq!(pool_record(&rec([(0, 0); 4], 0, 0x60), &keep).tpage(), 0x40);
    assert_eq!(pool_record(&rec([(0, 0); 4], 0, 0x2F), &keep).tpage(), 0x2F);
}

#[test]
fn corner_test_needs_page_clut_and_a_shared_uv() {
    let b = rec([(1, 1), (2, 2), (3, 3), (4, 4)], 5, 6);
    for k in 0..4u8 {
        let a = rec([(9, 9), (k + 1, k + 1), (9, 9), (9, 9)], 5, 6);
        assert!(shares_corner(&a, &b), "second UV equal to corner {k}");
    }
    let off = rec([(1, 1), (7, 7), (3, 3), (4, 4)], 5, 6);
    assert!(
        !shares_corner(&off, &b),
        "only the second UV of a is compared"
    );
    assert!(!shares_corner(
        &rec([(9, 9), (2, 2), (9, 9), (9, 9)], 4, 6),
        &b
    ));
    assert!(!shares_corner(
        &rec([(9, 9), (2, 2), (9, 9), (9, 9)], 5, 7),
        &b
    ));
}

/// A table of `n` records (the last 16 the pool) with records 0..4 set.
fn table(n: usize) -> Materials {
    let mut r = vec![rec([(0, 0); 4], 0, 0); n];
    r[0] = rec([(1, 1), (2, 2), (3, 3), (4, 4)], 5, 6); // a face record
    r[1] = rec([(9, 9), (3, 3), (9, 9), (9, 9)], 5, 6); // shares a corner with 0
    r[2] = rec([(9, 9), (3, 3), (9, 9), (9, 9)], 5, 7); // other page
    r[3] = rec([(10, 20), (30, 40), (50, 60), (70, 80)], 0x1234, 0x48); // the new record
    Materials::new(Rc::new(r)).unwrap()
}

fn faces(textures: &[u16]) -> Vec<FaceSlot> {
    textures
        .iter()
        .enumerate()
        .map(|(k, &t)| FaceSlot {
            at: 0x1000 + 20 * k as u32 + 0x10,
            chunk: t,
        })
        .collect()
}

#[test]
fn a_swap_takes_the_face_and_the_later_faces_like_it() {
    let mut m = table(40);
    assert_eq!(m.pool_base(), 24);
    let f = faces(&[0, 0, 1, 0, 2, 1]);
    let w = swap_faces(&mut m, &f, 1, 3).unwrap();
    // from face 1 on: 1 (index 0), 2 (record 1 shares a corner), 3 (index 0); not 4 (other page)
    assert_eq!(
        w.iter().map(|x| (x.face, x.old, x.new)).collect::<Vec<_>>(),
        vec![
            (f[1].at, 0, 24),
            (f[2].at, 1, 25),
            (f[3].at, 0, 26),
            (f[5].at, 1, 27)
        ]
    );
    assert_eq!(m.count(), 4);
    assert_eq!(m.face_texture(f[0].at, 0), 0, "faces before the first stay");
    assert_eq!(m.face_texture(f[2].at, 1), 25);
    assert_eq!(m.record(25).unwrap(), w[1].record);
    assert_eq!(m.record(26).unwrap().tpage(), 0x28, "0x48 - 0x20");
    m.undo(&|at| Ok(f.iter().find(|s| s.at == at).unwrap().chunk))
        .unwrap();
    assert_eq!(m.count(), 0);
    assert!(m.swapped().is_empty(), "every face back to the chunk");
    assert_eq!(
        m.record(25).unwrap(),
        w[1].record,
        "the undo leaves the pool records"
    );
}

#[test]
fn a_face_swapped_twice_in_a_tick_is_restored_last_entry_first() {
    let mut m = table(40);
    let f = faces(&[0, 2]);
    swap_faces(&mut m, &f, 0, 3).unwrap();
    // the second swap sees the face at its pool record: that record is the reference and the
    // face's own record
    let w = swap_faces(&mut m, &f, 0, 1).unwrap();
    assert_eq!(w.len(), 1);
    assert_eq!((w[0].old, w[0].new), (24, 25));
    assert_eq!(
        m.undo_entries(),
        &[
            Undo {
                face: f[0].at,
                index: 0
            },
            Undo {
                face: f[0].at,
                index: 24
            }
        ]
    );
    let restored = m.undo(&|_| Ok(0)).unwrap();
    assert_eq!(restored[0].index, 24, "the last entry first");
    assert_eq!(m.face_texture(f[0].at, 0), 0, "then the first: the chunk's");
}

#[test]
fn full_pool_skips_matching_faces_without_writes() {
    for occupied in [15, 16] {
        let mut m = table(40);
        swap_faces(&mut m, &faces(&vec![0; occupied]), 0, 3).unwrap();
        let mut f = faces(&[0, 1, 0]);
        for slot in &mut f {
            slot.at += 0x10000;
        }
        let before = m.clone();
        let writes = swap_faces(&mut m, &f, 0, 3).unwrap();
        assert_eq!(writes.len(), 16 - occupied);
        assert_eq!(m.count(), POOL_RECORDS);
        if occupied == 16 {
            assert_eq!(m, before, "full pool leaves all state unchanged");
        } else {
            assert_eq!(writes[0].face, f[0].at);
            assert_eq!(m.face_texture(f[0].at, 0), 39);
        }
        for slot in &f[16 - occupied..] {
            assert_eq!(m.face_texture(slot.at, slot.chunk), slot.chunk);
        }
    }
}

#[test]
fn undefined_guest_paths_are_errors() {
    let mut m = table(40);
    let f = faces(&[0; 20]);
    assert!(matches!(
        swap_faces(&mut m, &f, 20, 3),
        Err(ActorError::Range(_))
    ));
    assert!(matches!(
        swap_faces(&mut m, &f, 0, 40),
        Err(ActorError::Range(_))
    ));
    match swap_faces(&mut m, &f, 0, 30) {
        Err(e @ ActorError::Unsupported { .. }) => assert!(e.to_string().contains("pool record")),
        other => panic!("a pool record as the new one: {other:?}"),
    }
    assert!(
        matches!(m.record(24), Err(ActorError::Range(_))),
        "a pool record nothing wrote"
    );
    assert!(matches!(
        Materials::new(Rc::new(vec![rec([(0, 0); 4], 0, 0); 15])),
        Err(ActorError::Range(_))
    ));
    // a declared external swap must name a pool record
    assert!(m.set_external(0x10, 0, 3, rec([(0, 0); 4], 0, 0)).is_err());
}

#[test]
fn undo_failure_retains_count_and_completed_reverse_write() {
    let mut m = table(40);
    let f = faces(&[0, 0]);
    swap_faces(&mut m, &f, 0, 3).unwrap();
    let before = m.undo_entries().to_vec();
    let mut stores = Vec::new();
    let error = m.undo_observed(
        &|at| {
            if at == f[0].at {
                Err(ActorError::Range("missing face".into()))
            } else {
                Ok(0)
            }
        },
        &mut |entry| stores.push(entry),
    );
    assert!(error.is_err());
    assert_eq!(stores, vec![before[1]]);
    assert_eq!(m.undo_entries(), before);
    assert_eq!(m.count(), 2);
    assert_eq!(m.face_texture(f[1].at, 0), 0);
    assert_eq!(m.face_texture(f[0].at, 0), 24);
}
