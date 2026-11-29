//! Streamed live hooks preserve actual sequences and journal transfers.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{
    Site,
    effect_nodes::Store,
    startup_events::{StartupEventKind, StartupJournal, StartupWrite},
};
use std::{cell::RefCell, rc::Rc};
#[test]
fn live_stream_equals_full_hooks_without_retaining_or_renumbering() {
    let mut full = StartupJournal::new();
    let mut live = StartupJournal::new();
    let records = Rc::new(RefCell::new(Vec::new()));
    live.disable_retention();
    let observed = Rc::clone(&records);
    live.set_event_stream(Some(Rc::new(move |event| {
        observed.borrow_mut().push(event.clone())
    })));
    for i in 0..128u32 {
        let kind = StartupEventKind::Write(StartupWrite {
            script: Site {
                actor: 0,
                pc: 0x1234,
                word: i,
            },
            store: Store {
                pc: 0x5678,
                address: 0x112200 + i * 4,
                width: 4,
                value: i,
            },
        });
        full.record(kind.clone());
        live.record(kind);
    }
    assert_eq!(full.events(), records.borrow().as_slice());
    assert!(live.events().is_empty());
    assert_eq!(live.event_count(), 128);
    let moved = live.take();
    assert_eq!(moved.len(), 0);
    // The actual native code moves JournalEvents back through InitialRun and
    // StartupJournal::from_recorded_events; complete runtime audit checks this path.
    assert_eq!(records.borrow().len(), 128);
    live.set_event_stream(None);
    assert_eq!(live.event_count(), 0);
}
