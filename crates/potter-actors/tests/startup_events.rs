use hp2_potter_actors::Site;
use hp2_potter_actors::effect_nodes::{Nodes, OP_SET_CHANNEL_STEPS, OP_SET_LIFE, Store};
use hp2_potter_actors::effects::Descriptor;
use hp2_potter_actors::startup_events::{
    StartupEventKind, StartupJournal, StartupRecorder, StartupWrite,
};
use hp2_potter_actors::vm::Observer;

#[test]
fn repeated_store_pcs_remain_distinct_actual_events() {
    let script = Site {
        actor: 3,
        pc: 0x61408,
        word: 0x18B,
    };
    let store = Store {
        pc: 0x657D4,
        address: 0x7DA44,
        width: 1,
        value: 0,
    };
    let mut journal = StartupJournal::new();
    journal.record_write(StartupWrite { script, store });
    journal.record_write(StartupWrite { script, store });

    let events = journal.events();
    assert_eq!(events.len(), 2);
    for (sequence, event) in events.iter().enumerate() {
        assert_eq!(event.sequence, sequence);
        assert_eq!(
            event.kind,
            StartupEventKind::Write(StartupWrite { script, store })
        );
    }
    assert_eq!(journal.take().len(), 2);
    assert!(journal.events().is_empty());
}

#[test]
fn descriptor_setters_report_all_six_stores_at_their_native_sites() {
    let mut nodes = Nodes::fresh();
    nodes.template = Some(Descriptor([0; 0x44]));
    nodes.journal = Some(Vec::new());
    let mut recorder = StartupRecorder::default();
    let channel = Site {
        actor: 3,
        pc: 0x61408,
        word: OP_SET_CHANNEL_STEPS,
    };
    nodes
        .apply_observed(
            OP_SET_CHANNEL_STEPS,
            3,
            &[0x1000, 0x2000, 0x3000],
            &mut |store| {
                recorder.store(3, channel, store);
            },
        )
        .unwrap();
    let life = Site {
        actor: 3,
        pc: 0x61410,
        word: OP_SET_LIFE,
    };
    nodes
        .apply_observed(OP_SET_LIFE, 3, &[0x7000], &mut |store| {
            recorder.store(3, life, store);
        })
        .unwrap();

    let expected = [
        (channel, 0x54954, 0x7DA6D, 1, 1),
        (channel, 0x54958, 0x7DA6E, 1, 2),
        (channel, 0x5495C, 0x7DA6F, 1, 3),
        (channel, 0x54980, 0x7DA84, 4, 0x0400_0000),
        (life, 0x54A84, 0x7DA70, 1, 7),
        (life, 0x54A88, 0x7DA71, 1, 0),
    ];
    let events = recorder.journal().events();
    assert_eq!(events.len(), expected.len());
    for (event, (script, pc, address, width, value)) in events.iter().zip(expected) {
        assert_eq!(
            event.kind,
            StartupEventKind::Write(StartupWrite {
                script,
                store: Store {
                    pc,
                    address,
                    width,
                    value,
                },
            })
        );
    }
    assert_eq!(nodes.journal.as_ref().unwrap().len(), expected.len());
}
