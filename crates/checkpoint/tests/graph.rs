use hp2_checkpoint::{Decoder, Encoder, Snapshot};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
#[derive(Snapshot)]
struct Graph {
    parent: Rc<(Rc<RefCell<Vec<u32>>>, u32)>,
    alias: Rc<RefCell<Vec<u32>>>,
}
fn encoded<T: Snapshot>(v: &T) -> Vec<u8> {
    let mut e = Encoder::new();
    v.encode(&mut e).unwrap();
    e.finish()
}
#[test]
fn roundtrip_allocates_new_graph_preserving_nested_aliases_and_releases_decode_roots() {
    let cell = Rc::new(RefCell::new(vec![1, 2, u32::MAX]));
    let graph = Graph {
        parent: Rc::new((cell.clone(), 7)),
        alias: cell.clone(),
    };
    let bytes = encoded(&graph);
    let mut d = Decoder::new(&bytes, &[]);
    let restored = Graph::decode(&mut d).unwrap();
    d.finish().unwrap();
    assert!(Rc::ptr_eq(&restored.parent.0, &restored.alias));
    assert!(!Rc::ptr_eq(&cell, &restored.alias));
    assert_eq!(Rc::strong_count(&restored.alias), 2);
    restored.alias.borrow_mut().push(9);
    assert_eq!(restored.parent.0.borrow().len(), 4);
    assert_eq!(cell.borrow().len(), 3);
}
#[test]
fn forward_mistyped_duplicate_graph_ordinals_and_truncated_payload_are_rejected() {
    let a = Rc::new(7u32);
    let bytes = encoded(&(a.clone(), a));
    let mut bad = bytes.clone();
    bad[0] = 0;
    assert!(<(Rc<u32>, Rc<u32>)>::decode(&mut Decoder::new(&bad, &[])).is_err());
    let mut bad = bytes.clone();
    bad[14..22].copy_from_slice(&8u64.to_le_bytes());
    assert!(<(Rc<u32>, Rc<u32>)>::decode(&mut Decoder::new(&bad, &[])).is_err());
    for n in 0..bytes.len() {
        assert!(<(Rc<u32>, Rc<u32>)>::decode(&mut Decoder::new(&bytes[..n], &[])).is_err());
    }
    let mut d = Decoder::new(&bytes, &[]);
    Rc::<u32>::decode(&mut d).unwrap();
    assert!(Rc::<u16>::decode(&mut d).is_err());
}
#[derive(Snapshot)]
struct Node(RefCell<Option<Rc<Node>>>);
#[test]
fn cyclic_graphs_and_active_mutable_borrows_cannot_produce_a_checkpoint() {
    let a = Rc::new(Node(RefCell::new(None)));
    *a.0.borrow_mut() = Some(a.clone());
    assert!(a.encode(&mut Encoder::new()).is_err());
    *a.0.borrow_mut() = None;
    let borrow = a.0.borrow_mut();
    assert!(a.encode(&mut Encoder::new()).is_err());
    drop(borrow);
}
#[derive(Snapshot)]
struct Boundary {
    #[snapshot(empty)]
    failure: Option<std::io::Error>,
    value: u32,
}
#[test]
fn explicit_empty_policy_rejects_failure_and_noncanonical_file_marker() {
    let good = Boundary {
        failure: None,
        value: 7,
    };
    let mut bytes = encoded(&good);
    bytes[0] = 1;
    assert!(Boundary::decode(&mut Decoder::new(&bytes, &[])).is_err());
    assert!(
        Boundary {
            failure: Some(std::io::Error::other("terminal")),
            value: 7
        }
        .encode(&mut Encoder::new())
        .is_err()
    );
}
#[test]
fn strict_values_lengths_order_literals_resources_and_tail() {
    assert!(bool::decode(&mut Decoder::new(&[2], &[])).is_err());
    assert!(Vec::<u8>::decode(&mut Decoder::new(&u32::MAX.to_le_bytes(), &[])).is_err());
    let bytes = encoded(&vec![(1u32, 7u8), (1, 8)]);
    assert!(BTreeMap::<u32, u8>::decode(&mut Decoder::new(&bytes, &[])).is_err());
    let bytes = encoded(&"source-literal");
    assert!(<&'static str>::decode(&mut Decoder::new(&bytes, &[])).is_err());
    let mut d = Decoder::new(&bytes, &["source-literal"]);
    assert_eq!(<&'static str>::decode(&mut d).unwrap(), "source-literal");
    d.finish().unwrap();
    assert!(Decoder::new(&[0], &[]).finish().is_err());
    let mut d = Decoder::new(&[], &[]);
    assert!(d.take::<u32>().is_err());
    d.supply(7u32).unwrap();
    assert!(d.supply(8u32).is_err());
    assert!(d.finish().is_err());
}

struct HostDomain;
static NEXT_HOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(10000);
impl hp2_checkpoint::IdentityDomain for HostDomain {
    fn mint() -> Result<u64, hp2_checkpoint::Error> {
        Ok(NEXT_HOST.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}
#[derive(Snapshot)]
struct NumericCapabilities {
    #[snapshot(identity(HostDomain))]
    owner: u64,
    #[snapshot(identity(HostDomain))]
    epoch: Option<u64>,
    #[snapshot(identity(HostDomain))]
    alias: u64,
}
#[test]
fn numeric_capabilities_are_normalized_reminted_and_alias_bound() {
    let old = NumericCapabilities {
        owner: 99,
        epoch: Some(555),
        alias: 99,
    };
    let bytes = encoded(&old);
    let mut d = Decoder::new(&bytes, &[]);
    let new = NumericCapabilities::decode(&mut d).unwrap();
    d.finish().unwrap();
    assert_ne!(new.owner, old.owner);
    assert_eq!(new.owner, new.alias);
    assert_ne!(new.epoch, old.epoch);
    assert_eq!(encoded(&new), bytes);
    let mut bad = bytes.clone();
    bad[..8].copy_from_slice(&1u64.to_le_bytes());
    assert!(NumericCapabilities::decode(&mut Decoder::new(&bad, &[])).is_err());
    assert!(
        NumericCapabilities {
            owner: 0,
            epoch: None,
            alias: 0
        }
        .encode(&mut Encoder::new())
        .is_err()
    );
}
