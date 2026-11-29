#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use hp2_potter_actors::effect_nodes::{NodeAcquisition, Nodes, Store};
use hp2_potter_actors::effects::{Descriptor, Owner};

fn template() -> Descriptor {
    let mut template = Descriptor([0x5A; 0x44]);
    template.0[0x40..0x44].copy_from_slice(&0u32.to_le_bytes());
    template
}

fn create(n: &mut Nodes, owner: Owner, address: u32) -> (NodeAcquisition, Vec<Store>) {
    let mut stores = Vec::new();
    let result = n
        .create_unique_observed(owner, address, &mut |store| {
            stores.push(store);
        })
        .unwrap();
    (result, stores)
}

#[test]
fn op1f3_raw_call_and_caller_words_match_binary() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x54C1C, 0x27BDFFE8),
        (0x54C34, 0x0C014E3A),
        (0x54C3C, 0x0C014EAC),
        (0x54C4C, 0xAC620000),
        (0x54C54, 0xAE030004),
        (0x538F0, 0x34420007),
        (0x538FC, 0x3C020170),
        (0x53900, 0x34624000),
        (0x53904, 0xAC820040),
        (0x53918, 0x3C020020),
        (0x53920, 0xAC820040),
    ] {
        let offset = pc - 0xF800;
        let actual = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        assert_eq!(actual, expected, "raw word at {pc:08X}");
    }
}

#[test]
fn forced_duplicate_allocates_new_node_with_normalized_flags_and_actual_owner() {
    for (owner, address) in [
        (Owner::Object(149), 0x001A_1A00),
        (Owner::Object(148), 0x001A_1894),
    ] {
        let mut n = Nodes::fresh();
        let template = template();
        n.template = Some(template);
        n.nodes[0].descriptor = template;
        let (result, stores) = create(&mut n, owner, address);
        assert_eq!(result, NodeAcquisition::Allocated(47));
        assert_ne!(result.node(), Some(0));
        assert_eq!(n.nodes[0].refs, 0);
        let mut normalized = template;
        normalized.0[0x40..0x44].copy_from_slice(&0x0020_4000u32.to_le_bytes());
        assert_eq!(n.nodes[47].descriptor, normalized);
        assert_eq!(n.nodes[47].owner, owner);
        assert_eq!(n.nodes[47].refs, 1);
        assert_eq!(n.used, Some(47));
        assert_eq!(n.free, Some(46));
        assert_eq!(stores.first().map(|store| store.pc), Some(0x53904));
        assert_eq!(stores.get(1).map(|store| store.pc), Some(0x53920));
        assert_eq!(stores.get(2).map(|store| store.pc), Some(0x53AF0));
        assert_eq!(
            stores
                .iter()
                .filter(|store| [0x53904, 0x53920, 0x5393C].contains(&store.pc))
                .count(),
            2
        );
        assert!(
            !stores
                .iter()
                .any(|store| [0x54BC0, 0x54C4C, 0x54C54].contains(&store.pc))
        );
    }
}

#[test]
fn exhaustion_returns_used_head_without_allocation_or_fake_success() {
    let mut n = Nodes::fresh();
    n.template = Some(template());
    n.used = Some(0);
    n.free = None;
    let (result, stores) = create(&mut n, Owner::Object(149), 0x001A_1A00);
    assert_eq!(result, NodeAcquisition::Exhausted(Some(0)));
    assert_eq!(stores.len(), 2);
    assert!(
        stores
            .iter()
            .all(|store| [0x53904, 0x53920].contains(&store.pc))
    );

    n.used = None;
    let (result, stores) = create(&mut n, Owner::Object(149), 0x001A_1A00);
    assert_eq!(result, NodeAcquisition::Exhausted(None));
    // 538F0's mask 0x20007 excludes bit 0x4000: this store repeats even when
    // normalization leaves the value unchanged. The 0x01700000 test suppresses 53920.
    assert_eq!(
        stores,
        [Store {
            pc: 0x53904,
            address: 0x7DA84,
            width: 4,
            value: 0x0020_4000
        }]
    );
    assert_eq!((n.used, n.free), (None, None));
}

#[test]
fn final_free_error_preserves_completed_prefix() {
    let mut n = Nodes::fresh();
    n.template = Some(template());
    n.used = Some(1);
    n.free = Some(0);
    let mut stores = Vec::new();
    let error = n
        .create_unique_observed(Owner::Object(149), 0x001A_1A00, &mut |store| {
            stores.push(store);
        })
        .unwrap_err();
    assert!(error.to_string().contains("0x00053B30"), "{error}");
    assert!(error.to_string().contains("0x00000004"), "{error}");
    assert_eq!(stores.len(), 22);
    assert_eq!(stores.last().map(|store| store.pc), Some(0x53B2C));
    assert!(!stores.iter().any(|store| store.pc == 0x53B30));
    assert_eq!((n.used, n.free), (Some(1), None));
    assert_eq!(n.nodes[0].descriptor, n.template().unwrap());
    assert_eq!(n.nodes[0].refs, 1);
}

#[test]
fn missing_template_is_typed_error_without_stores() {
    let mut n = Nodes::fresh();
    let mut stores = Vec::new();
    assert!(
        n.create_unique_observed(Owner::Object(149), 0x001A_1A00, &mut |store| {
            stores.push(store);
        })
        .is_err()
    );
    assert!(stores.is_empty());
    assert_eq!(n.free, Some(47));
}
