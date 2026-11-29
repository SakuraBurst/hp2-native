//! Raw handler rules, failure prefixes and live state-five precedence; no gameplay fixture writes.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{
    ActorError,
    effect_nodes::Store,
    engine_globals::Globals,
    startup_scene_select::{self as source, Call, Owner},
};
struct State {
    globals: Globals,
    calls: Vec<Call>,
    stores: Vec<Store>,
    fail_call: bool,
    state_after_call: Option<u32>,
}
impl Owner for State {
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.globals.read(pc, a, w)
    }
    fn write(&mut self, pc: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.globals.write(pc, a, w, v)?;
        self.stores.push(Store {
            pc,
            address: a,
            width: w,
            value: v,
        });
        Ok(())
    }
    fn call(&mut self, c: Call) -> Result<u32, ActorError> {
        self.calls.push(c);
        if self.fail_call {
            return Err(ActorError::Range("injected fade service failure".into()));
        }
        if let Some(v) = self.state_after_call {
            self.globals.write(0, 0x7E160, 4, v)?;
        }
        Ok(0)
    }
}
fn state(v: Option<u32>) -> State {
    let mut s = State {
        globals: Globals::new(),
        calls: Vec::new(),
        stores: Vec::new(),
        fail_call: false,
        state_after_call: None,
    };
    if let Some(v) = v {
        s.globals.write(0, 0x7E160, 4, v).unwrap();
    }
    s
}
#[test]
fn original_unsigned_selector_mapping_and_state_five_precedence() {
    for (encoded, fade) in [
        (0, 3),
        (1, 1),
        (2, 5),
        (3, 10),
        (4, 11),
        (5, 13),
        (6, 7),
        (7, 3),
        (0xFFFFF, 3),
    ] {
        for before in [0, 4, 5, u32::MAX] {
            let mut s = state(Some(before));
            source::restart(&mut s, encoded).unwrap();
            assert_eq!(s.calls, [Call::Fade(fade)]);
            assert_eq!(
                s.globals.read(0, 0x7E160, 4).unwrap(),
                if before == 5 { 5 } else { 4 }
            );
            assert_eq!(s.stores.len(), usize::from(before != 5));
            if before != 5 {
                assert_eq!(
                    s.stores[0],
                    Store {
                        pc: 0x3CDC0,
                        address: 0x7E160,
                        width: 4,
                        value: 4
                    }
                );
            }
        }
        let mut s = state(Some(0));
        s.state_after_call = Some(5);
        source::restart(&mut s, encoded).unwrap();
        assert!(s.stores.is_empty());
    }
}
#[test]
fn failed_fade_and_missing_postcall_state_never_create_restart_success() {
    let mut s = state(Some(9));
    s.fail_call = true;
    assert!(source::restart(&mut s, 3).is_err());
    assert!(s.stores.is_empty());
    assert_eq!(s.globals.read(0, 0x7E160, 4).unwrap(), 9);
    let mut s = state(None);
    assert!(source::restart(&mut s, 3).is_err());
    assert_eq!(s.calls, [Call::Fade(10)]);
    assert!(s.stores.is_empty());
}
#[test]
fn resume_complements_the_source_fade_and_clears_only_after_actual_call() {
    for (encoded, fade) in [
        (0, 4),
        (1, 2),
        (2, 4),
        (3, 9),
        (4, 12),
        (5, 14),
        (6, 4),
        (0xFFFFF, 4),
    ] {
        let mut s = state(Some(5));
        source::resume(&mut s, encoded).unwrap();
        assert_eq!(s.calls, [Call::Fade(fade)]);
        assert_eq!(
            s.stores,
            [Store {
                pc: 0x3CD10,
                address: 0x7E160,
                width: 4,
                value: 0
            }]
        );
        let mut s = state(Some(5));
        s.fail_call = true;
        assert!(source::resume(&mut s, encoded).is_err());
        assert!(s.stores.is_empty());
        assert_eq!(s.globals.read(0, 0x7E160, 4).unwrap(), 5);
    }
}
