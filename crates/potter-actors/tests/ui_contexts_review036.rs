#![allow(clippy::unwrap_used)]
use hp2_potter_actors::ui_contexts::{FIRST_CONTEXT, SECOND_CONTEXT, UiContexts};

#[test]
fn zero_status_short_circuits_unknown_fields_and_flagged_status_clears_only_one_byte() {
    for base in [FIRST_CONTEXT, SECOND_CONTEXT] {
        let mut owner = UiContexts::unknown();
        owner.write_observed(1, base, 1, 0, |_| {}).unwrap();
        let mut stores = Vec::new();
        owner
            .service_59060(base, |store| stores.push(store))
            .unwrap();
        assert!(stores.is_empty());
        assert!(owner.read_half(base + 0x5A8).is_err());
        owner.write_observed(2, base, 2, 0xAB80, |_| {}).unwrap();
        owner
            .write_observed(3, base + 0x5A8, 2, 0x1000, |_| {})
            .unwrap();
        owner
            .service_59060(base, |store| stores.push(store))
            .unwrap();
        assert_eq!(stores.len(), 1);
        assert_eq!(
            (
                stores[0].pc,
                stores[0].address,
                stores[0].width,
                stores[0].value
            ),
            (0x5909C, base, 1, 0)
        );
        assert_eq!(owner.read_half(base).unwrap(), 0xAB00);
        assert!(owner.read_word(base).is_err());
    }
}

#[test]
fn unknown_live_and_foreign_contexts_stop_without_success_or_completed_store() {
    let mut owner = UiContexts::unknown();
    let mut stores = Vec::new();
    assert!(
        owner
            .service_59060(FIRST_CONTEXT, |s| stores.push(s))
            .is_err()
    );
    owner
        .write_observed(1, FIRST_CONTEXT, 1, 1, |_| {})
        .unwrap();
    assert!(
        owner
            .service_59060(FIRST_CONTEXT, |s| stores.push(s))
            .is_err()
    );
    owner
        .write_observed(2, FIRST_CONTEXT + 0x5A8, 2, 0, |_| {})
        .unwrap();
    let before = owner.clone();
    let error = owner
        .service_59060(FIRST_CONTEXT, |s| stores.push(s))
        .unwrap_err();
    assert!(error.to_string().contains("590A0"));
    assert!(
        owner
            .service_59060(FIRST_CONTEXT + 1, |s| stores.push(s))
            .is_err()
    );
    assert!(
        owner
            .write_observed(3, SECOND_CONTEXT + 0x5F3, 2, 0, |s| stores.push(s))
            .is_err()
    );
    assert!(stores.is_empty());
    assert_eq!(owner, before);
}
