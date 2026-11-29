#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{ActorError, engine_globals::Globals, startup_sdk_mode::execute};

fn inputs() -> Globals {
    [
        (0x75994, 1),
        (0x75998, 0),
        (0x8B9E8, 0),
        (0x8B9EC, 0),
        (0x75948, 0x6C0E0),
        (0x75978, 0x100000),
    ]
    .into_iter()
    .collect()
}

#[test]
fn mode_pair_has_source_order_and_equal_mode_has_no_effects() {
    let mut g = inputs();
    let mut stores = Vec::new();
    assert_eq!(
        execute(&mut g, 3, |_, _| unreachable!(), |s| stores.push(s)).unwrap(),
        0
    );
    assert_eq!(
        stores
            .iter()
            .map(|s| (s.pc, s.address, s.value))
            .collect::<Vec<_>>(),
        [
            (0x60CBC, 0x7597C, 0),
            (0x60CD8, 0x75994, 0),
            (0x60D08, 0x8B9E8, 0),
            (0x60D30, 0x75998, 1),
            (0x60D60, 0x8B9EC, 0),
            (0x60D74, 0x7597C, 1)
        ]
    );
    let before = g.clone();
    execute(&mut g, 3, |_, _| unreachable!(), |_| unreachable!()).unwrap();
    assert_eq!(g, before);
    stores.clear();
    assert_eq!(
        execute(&mut g, 0, |_, _| unreachable!(), |s| stores.push(s)).unwrap(),
        3
    );
    assert_eq!(
        stores.iter().map(|s| s.pc).collect::<Vec<_>>(),
        [0x60CBC, 0x60D10, 0x60D68, 0x60D74]
    );
}

#[test]
fn signed_threshold_and_live_second_port_reload_follow_recovery() {
    let mut g = inputs();
    g.insert(0x8B9E8, 150);
    let mut calls = Vec::new();
    execute(
        &mut g,
        3,
        |g, c| {
            calls.push(c);
            if c.pc == 0x60CFC {
                g.insert(0x8B9EC, 150);
                g.insert(0x75978, 0xFFFFFF80);
            }
            Ok(())
        },
        |_| {},
    )
    .unwrap();
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.pc, c.target, c.argument))
            .collect::<Vec<_>>(),
        [(0x60CFC, 0x6C0E0, 0x100000), (0x60D54, 0x6C0E0, 0x70)]
    );
    for negative in [0x80000000, 0xFFFFFFFF] {
        let mut g = inputs();
        g.insert(0x8B9E8, negative);
        g.insert(0x8B9EC, negative);
        execute(&mut g, 3, |_, _| unreachable!(), |_| {}).unwrap();
        assert_eq!(g.read(0, 0x8B9E8, 4).unwrap(), 0);
    }
}

#[test]
fn failed_recovery_keeps_stores_before_jalr_and_never_clears_counter() {
    for (counter, pc, expected) in [
        (0x8B9E8, 0x60CFC, vec![0x60CBC, 0x60CD8]),
        (0x8B9EC, 0x60D54, vec![0x60CBC, 0x60CD8, 0x60D08, 0x60D30]),
    ] {
        let mut g = inputs();
        g.insert(counter, 150);
        let mut stores = Vec::new();
        assert!(
            execute(
                &mut g,
                3,
                |_, call| {
                    assert_eq!(call.pc, pc);
                    Err(ActorError::Range("injected".into()))
                },
                |s| stores.push(s.pc)
            )
            .is_err()
        );
        assert_eq!(stores, expected);
        assert_eq!(g.read(0, counter, 4).unwrap(), 150);
        assert_eq!(g.read(0, 0x7597C, 4).unwrap(), 0);
    }
}

#[test]
fn missing_counter_is_not_implicitly_zero() {
    let mut g = inputs();
    g.remove(&0x8B9E8);
    let mut stores = Vec::new();
    assert!(execute(&mut g, 3, |_, _| unreachable!(), |s| stores.push(s.pc)).is_err());
    assert_eq!(stores, [0x60CBC]);
    assert_eq!(g.read(0, 0x75994, 4).unwrap(), 1);
}
