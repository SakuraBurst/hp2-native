//! Focused raw-source, arithmetic, ordering and ownership checks for the SPU descriptor allocator.

use hp2_potter_actors::sound_spu_allocator::{
    SpuAllocator, SpuAllocatorError, SpuAllocatorInput, SpuAllocatorSnapshot, SpuAllocatorStore,
};
use hp2_potter_actors::sound_stream_init::StreamSpuAllocator;

const DESCRIPTOR: u32 = 0x0007_D918;
const US_GAM_SHA256: [u8; 32] = [
    0x95, 0x8f, 0xcb, 0x95, 0x9f, 0x73, 0xc0, 0x8f, 0x88, 0xfd, 0x8b, 0xc6, 0x6a, 0x97, 0x3c, 0xfa,
    0x7d, 0xd1, 0x05, 0x43, 0xdf, 0x62, 0xd3, 0x11, 0x0b, 0x44, 0x13, 0xbc, 0x25, 0x31, 0xd5, 0x1f,
];

fn snapshot(min: u32, max: u32, cursor: u32, limit: u32) -> SpuAllocatorSnapshot {
    SpuAllocatorSnapshot {
        min,
        max,
        cursor,
        limit,
    }
}

fn allocator(initial: SpuAllocatorSnapshot) -> SpuAllocator {
    SpuAllocator::new(SpuAllocatorInput {
        guest_base: DESCRIPTOR,
        snapshot: initial,
    })
}

fn store(pc: u32, offset: u32, value: u32) -> SpuAllocatorStore {
    SpuAllocatorStore {
        pc,
        address: DESCRIPTOR.wrapping_add(offset),
        width: 4,
        value,
    }
}

fn game() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

#[test]
fn raw_source_words_and_whole_us_gam_hash_match() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let expected = [
        (0x4C6A0, 0xAC850000),
        (0x4C6A4, 0x00A01021),
        (0x4C6A8, 0xAC860004),
        (0x4C6AC, 0x00C01821),
        (0x4C6B0, 0xAC820008),
        (0x4C6B4, 0x03E00008),
        (0x4C6B8, 0xAC83000C),
        (0x4C6BC, 0x24A5003F),
        (0x4C6C0, 0x2402FFC0),
        (0x4C6C4, 0x00A22824),
        (0x4C6C8, 0x8C860008),
        (0x4C6CC, 0x8C82000C),
        (0x4C6D0, 0x00C51821),
        (0x4C6D4, 0x0043102B),
        (0x4C6D8, 0x14400003),
        (0x4C6DC, 0x00C01021),
        (0x4C6E0, 0x03E00008),
        (0x4C6E4, 0xAC830008),
        (0x4C6E8, 0x03E00008),
        (0x4C6EC, 0x00001021),
        (0x4C6F0, 0x8C820000),
        (0x4C6F4, 0x00000000),
        (0x4C6F8, 0x00A2102B),
        (0x4C6FC, 0x1440000C),
        (0x4C700, 0x00000000),
        (0x4C704, 0x8C82000C),
        (0x4C708, 0x00000000),
        (0x4C70C, 0x0045102B),
        (0x4C710, 0x14400007),
        (0x4C714, 0x00000000),
        (0x4C718, 0x8C820008),
        (0x4C71C, 0x00000000),
        (0x4C720, 0x00A2102B),
        (0x4C724, 0x10400002),
        (0x4C728, 0x00000000),
        (0x4C72C, 0xAC850008),
        (0x4C730, 0x03E00008),
        (0x4C734, 0x00000000),
    ];
    let game = game();
    assert_eq!(sha256(&game), US_GAM_SHA256);
    for (pc, expected_word) in expected {
        let offset = usize::try_from(pc - 0xF800).unwrap();
        let actual = u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected_word, "raw source word at {pc:#010x}");
    }
    eprintln!(
        "HP2_SPU036_RAW anchors={} source_sha256=958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f",
        expected.len()
    );
}

#[test]
fn initialization_allocation_and_rollback_preserve_observer_order() {
    let mut allocator = allocator(snapshot(9, 9, 9, 9));
    let mut stores = Vec::new();
    assert_eq!(
        allocator.initialize_4c6a0_observed(DESCRIPTOR, 0x1010, 0x8_0000, |store| {
            stores.push(store);
        }),
        Ok(0x1010)
    );
    assert_eq!(
        allocator.allocate_4c6bc_observed(DESCRIPTOR, 1, |store| stores.push(store)),
        Ok(0x1010)
    );
    assert_eq!(
        allocator.rollback_4c6f0_observed(DESCRIPTOR, 0x1040, |store| stores.push(store)),
        Ok(())
    );
    assert_eq!(
        stores,
        [
            store(0x4C6A0, 0, 0x1010),
            store(0x4C6A8, 4, 0x8_0000),
            store(0x4C6B0, 8, 0x1010),
            store(0x4C6B8, 0x0C, 0x8_0000),
            store(0x4C6E4, 8, 0x1050),
            store(0x4C72C, 8, 0x1040),
        ]
    );
    assert_eq!(
        allocator.snapshot(),
        snapshot(0x1010, 0x8_0000, 0x1040, 0x8_0000)
    );
    assert_eq!(allocator.guest_base(), DESCRIPTOR);
    eprintln!("HP2_SPU036_ORDER completed_stores={}", stores.len());
}

#[test]
fn null_old_cursor_still_stores_and_exhaustion_has_no_store() {
    let mut allocator = allocator(snapshot(0, 0x100, 0, 0x100));
    let mut stores = Vec::new();
    assert_eq!(
        allocator.allocate_4c6bc_observed(DESCRIPTOR, 1, |store| stores.push(store)),
        Ok(0)
    );
    assert_eq!(stores, [store(0x4C6E4, 8, 0x40)]);
    assert_eq!(allocator.snapshot().cursor, 0x40);

    let before = allocator.snapshot();
    stores.clear();
    assert_eq!(
        allocator.allocate_4c6bc_observed(DESCRIPTOR, 0xC1, |store| stores.push(store)),
        Ok(0)
    );
    assert!(stores.is_empty());
    assert_eq!(allocator.snapshot(), before);
}

#[test]
fn rounding_candidate_and_limit_use_wrapping_unsigned_32_bit_rules() {
    let mut rounding = allocator(snapshot(0, u32::MAX, 0x80, 0x80));
    let mut stores = Vec::new();
    assert_eq!(
        rounding.allocate_4c6bc_observed(DESCRIPTOR, 0xFFFF_FFC1, |store| stores.push(store)),
        Ok(0x80),
        "rounding wraps to zero and candidate equal to limit is accepted"
    );
    assert_eq!(stores, [store(0x4C6E4, 8, 0x80)]);

    let mut candidate = allocator(snapshot(0, u32::MAX, 0xFFFF_FFF0, 0x40));
    assert_eq!(candidate.allocate_4c6bc(DESCRIPTOR, 1), Ok(0xFFFF_FFF0));
    assert_eq!(candidate.snapshot().cursor, 0x30);

    let mut unsigned = allocator(snapshot(0, u32::MAX, 0x7FFF_FF80, 0x8000_0000));
    assert_eq!(unsigned.allocate_4c6bc(DESCRIPTOR, 1), Ok(0x7FFF_FF80));
    assert_eq!(unsigned.snapshot().cursor, 0x7FFF_FFC0);

    let mut rejected = allocator(snapshot(0, u32::MAX, 0x7FFF_FFC0, 0x7FFF_FFFF));
    let before = rejected.snapshot();
    assert_eq!(rejected.allocate_4c6bc(DESCRIPTOR, 1), Ok(0));
    assert_eq!(rejected.snapshot(), before);
    eprintln!("HP2_SPU036_ARITHMETIC cases=4 rounding_wrap=1 candidate_wrap=1 unsigned=2");
}

#[test]
fn rollback_min_limit_and_current_edges_have_exact_store_gates() {
    let cases = [
        (0x100, 0x400, true, "minimum is inclusive"),
        (0x300, 0x400, true, "limit is inclusive"),
        (0x400, 0x400, false, "current cursor is excluded"),
        (0x0FF, 0x400, false, "below minimum"),
        (0x301, 0x400, false, "above limit"),
        (0x200, 0x200, false, "current equality without other edge"),
    ];
    let mut completed = 0;
    for (requested, cursor, should_store, why) in cases {
        let mut allocator = allocator(snapshot(0x100, 0, cursor, 0x300));
        let before = allocator.snapshot();
        let mut stores = Vec::new();
        assert_eq!(
            allocator.rollback_4c6f0_observed(DESCRIPTOR, requested, |store| stores.push(store)),
            Ok(()),
            "{why}"
        );
        if should_store {
            completed += 1;
            assert_eq!(stores, [store(0x4C72C, 8, requested)], "{why}");
            assert_eq!(allocator.snapshot().cursor, requested, "{why}");
        } else {
            assert!(stores.is_empty(), "{why}");
            assert_eq!(allocator.snapshot(), before, "{why}");
        }
    }
    eprintln!("HP2_SPU036_ROLLBACK cases=6 stores={completed}");
}

#[test]
fn every_helper_rejects_a_foreign_descriptor_before_mutation() {
    let initial = snapshot(0x100, 0x500, 0x200, 0x400);
    let mut allocator = allocator(initial);
    let expected = SpuAllocatorError::ForeignDescriptor {
        expected: DESCRIPTOR,
        actual: DESCRIPTOR + 0x10,
    };
    let mut observations = 0;
    assert_eq!(
        allocator.initialize_4c6a0_observed(DESCRIPTOR + 0x10, 1, 2, |_| observations += 1),
        Err(expected)
    );
    assert_eq!(allocator.snapshot(), initial);
    assert_eq!(
        allocator.allocate_4c6bc_observed(DESCRIPTOR + 0x10, 1, |_| observations += 1),
        Err(expected)
    );
    assert_eq!(allocator.snapshot(), initial);
    assert_eq!(
        allocator.rollback_4c6f0_observed(DESCRIPTOR + 0x10, 0x100, |_| observations += 1),
        Err(expected)
    );
    assert_eq!(allocator.snapshot(), initial);
    assert_eq!(observations, 0);
}

#[test]
fn stream_adapter_uses_the_same_owner_and_preserves_typed_rejection() {
    let mut allocator = allocator(snapshot(9, 9, 9, 9));
    assert_eq!(allocator.initialize_4c6a0(DESCRIPTOR, 0, 0x1000), Ok(0));
    assert_eq!(
        StreamSpuAllocator::allocate_4c6bc(&mut allocator, DESCRIPTOR, 0x81),
        Ok(0)
    );
    assert_eq!(allocator.snapshot().cursor, 0xC0);
    assert_eq!(allocator.rollback_4c6f0(DESCRIPTOR, 0x40), Ok(()));
    assert_eq!(allocator.snapshot().cursor, 0x40);
    assert_eq!(
        StreamSpuAllocator::allocate_4c6bc(&mut allocator, DESCRIPTOR + 4, 1),
        Err(SpuAllocatorError::ForeignDescriptor {
            expected: DESCRIPTOR,
            actual: DESCRIPTOR + 4,
        })
    );
    assert_eq!(allocator.snapshot().cursor, 0x40);
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4,
        0xAB1C5ED5, 0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE,
        0x9BDC06A7, 0xC19BF174, 0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F,
        0x4A7484AA, 0x5CB0A9DC, 0x76F988DA, 0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7,
        0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967, 0x27B70A85, 0x2E1B2138, 0x4D2C6DFC,
        0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85, 0xA2BFE8A1, 0xA81A664B,
        0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070, 0x19A4C116,
        0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
        0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7,
        0xC67178F2,
    ];
    let mut data = bytes.to_vec();
    data.push(0x80);
    while data.len() % 64 != 56 {
        data.push(0);
    }
    data.extend_from_slice(&(bytes.len() as u64).wrapping_mul(8).to_be_bytes());
    let mut hash = [
        0x6A09E667_u32,
        0xBB67AE85,
        0x3C6EF372,
        0xA54FF53A,
        0x510E527F,
        0x9B05688C,
        0x1F83D9AB,
        0x5BE0CD19,
    ];
    for chunk in data.chunks_exact(64) {
        let mut words = [0_u32; 64];
        for (index, word) in chunk.chunks_exact(4).enumerate() {
            words[index] = u32::from_be_bytes(word.try_into().unwrap());
        }
        for index in 16..64 {
            let s0 = words[index - 15].rotate_right(7)
                ^ words[index - 15].rotate_right(18)
                ^ (words[index - 15] >> 3);
            let s1 = words[index - 2].rotate_right(17)
                ^ words[index - 2].rotate_right(19)
                ^ (words[index - 2] >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = hash;
        for index in 0..64 {
            let sum1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choice = (e & f) ^ (!e & g);
            let temporary1 = h
                .wrapping_add(sum1)
                .wrapping_add(choice)
                .wrapping_add(K[index])
                .wrapping_add(words[index]);
            let sum0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let temporary2 = sum0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temporary1);
            d = c;
            c = b;
            b = a;
            a = temporary1.wrapping_add(temporary2);
        }
        for (state, value) in hash.iter_mut().zip([a, b, c, d, e, f, g, h]) {
            *state = state.wrapping_add(value);
        }
    }
    let mut output = [0_u8; 32];
    for (chunk, word) in output.chunks_exact_mut(4).zip(hash) {
        chunk.copy_from_slice(&word.to_be_bytes());
    }
    output
}

#[test]
fn reservation_table_preserves_candidate_store_and_fallback_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let table = [
        0, 0x26C0, 0x2328, 0x4840, 0x6FE0, 0xADE0, 0xF6C0, 0x18040, 0x18040, 0x1BA0,
    ];
    let game = game();
    for (index, expected) in table.iter().enumerate() {
        let start = 0x7D928 - 0xF800 + index * 4;
        assert_eq!(
            u32::from_le_bytes(game[start..start + 4].try_into().unwrap()),
            *expected
        );
    }
    for (pc, expected) in [
        (0x4C78C, 0x00051080),
        (0x4C7A0, 0x00431023),
        (0x4C7A4, 0xACC2000C),
        (0x4C7A8, 0x0044102B),
        (0x4C7AC, 0x10400005),
        (0x4C7B8, 0x00002821),
        (0x4C7BC, 0xACC2000C),
        (0x4C7C8, 0x8C420000),
    ] {
        assert_eq!(
            u32::from_le_bytes(game[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected
        );
    }
    let mut owner = allocator(snapshot(0x1010, 0x80000, 0x1010, 0x80000));
    let mut events = Vec::new();
    assert_eq!(
        owner
            .reserve_4c738_observed(DESCRIPTOR, 1, &table, |s| events.push(s))
            .unwrap(),
        0x26C0
    );
    assert_eq!(events, [store(0x4C7A4, 12, 0x7D940)]);
    let mut crowded = allocator(snapshot(0, 0x80000, 0x7D941, 0));
    events.clear();
    assert_eq!(
        crowded
            .reserve_4c738_observed(DESCRIPTOR, 1, &table, |s| events.push(s))
            .unwrap(),
        0
    );
    assert_eq!(
        events,
        [store(0x4C7A4, 12, 0x7D940), store(0x4C7BC, 12, 0x80000)]
    );
    events.clear();
    assert!(
        crowded
            .reserve_4c738_observed(DESCRIPTOR, 10, &table, |s| events.push(s))
            .is_err()
    );
    assert!(events.is_empty());
    let mut wrapping = allocator(snapshot(0, 1, u32::MAX - 0x26C0, 0));
    assert_eq!(
        wrapping
            .reserve_4c738_observed(DESCRIPTOR, 0x40000001, &table, |_| {})
            .unwrap(),
        0x26C0
    );
    assert_eq!(wrapping.snapshot().limit, 1u32.wrapping_sub(0x26C0));
    assert!(
        wrapping
            .reserve_4c738_observed(DESCRIPTOR + 4, 1, &table, |_| panic!("foreign store"))
            .is_err()
    );
}
