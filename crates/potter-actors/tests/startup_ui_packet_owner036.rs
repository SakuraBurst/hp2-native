#![allow(clippy::unwrap_used)]

use std::{cell::RefCell, collections::BTreeMap};

use hp2_potter_actors::{
    ActorError,
    actor::Block,
    effect_nodes::Store,
    input::{Edges, Thresholds},
    level_state::{LevelInputs, LevelState, ProgressTable},
    startup_hud_leaves, startup_hud_sprite, startup_ui_counters,
    startup_ui_owner::{Adapter, Call, Service, State},
    startup_ui_primitives,
    value::Value,
    world::Engine,
};

const PACKET: u32 = 0x0010_0000;
const OT: u32 = 0x0011_0000;
const DESCRIPTOR: u32 = 0x0007_D224;
const RECORD: u32 = 0x0009_0000;

#[derive(Default)]
struct RejectService {
    calls: Vec<Call>,
    resources: BTreeMap<u32, u8>,
    reads: Vec<(u32, u32, u8)>,
}

impl Service for RejectService {
    fn game_counter(&mut self, _pc: u32) -> Result<u32, ActorError> {
        Err(ActorError::Range("unexpected machine service".into()))
    }

    fn resource_read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.reads.push((pc, address, width));
        let mut value = 0;
        for lane in 0..u32::from(width) {
            value |= u32::from(
                *self
                    .resources
                    .get(&address.wrapping_add(lane))
                    .ok_or_else(|| ActorError::Range("unexpected resource service".into()))?,
            ) << (lane * 8);
        }
        Ok(value)
    }

    fn call(&mut self, _state: &mut State<'_>, call: Call) -> Result<u32, ActorError> {
        self.calls.push(call);
        Err(ActorError::Range("required external service".into()))
    }
}

struct Owners {
    engine: Engine,
    level: LevelState,
    vm_globals: Block,
}

fn owners() -> Owners {
    let engine = Engine {
        mapper: Default::default(),
        edges: Edges::default(),
        camera_angles: [0; 2],
        camera_eye: [0; 3],
        camera_view: None,
        tick_counter: 0,
        word_7e45c: Value::ZERO,
        word_7dc64: 0,
        ui_contexts: None,
        text_parameters: Default::default(),
        sound_request: Default::default(),
        object_7dcb0: None,
        object_7dcb4: None,
        flags: Vec::new(),
        flags_level_base: 0,
        flags_next_id: 0,
        words: Default::default(),
        thresholds: Thresholds {
            direction: 0,
            relative: 0,
        },
        accumulator: 0,
        accumulate: false,
        traversal_stamp: 0,
        current_mark: 0,
        static_screen: hp2_potter_static_world::draw::Screen {
            ofx: 0,
            ofy: 0,
            h: 0,
            dqa: 0,
            dqb: 0,
        },
        static_far: 0,
        static_portal_distance_limit: None,
        pair_request: 0,
    };
    let table = ProgressTable::decode(&[0, 0, 0, 0]).unwrap();
    let level = LevelState::from_table(
        table,
        LevelInputs {
            state_index: 3,
            level: 2,
            progress: 1,
            previous_state: None,
            progress_flags: BTreeMap::new(),
        },
    )
    .unwrap();
    Owners {
        engine,
        level,
        vm_globals: Block::unknown(0x400, "startup UI packet test globals"),
    }
}

#[test]
fn transferred_scalar_aliases_keep_subword_neighbors_and_actual_engine_fields() {
    let mut o = owners();
    o.engine.current_mark = 0x1234;
    o.engine.mapper.angle = 0x5678;
    o.engine.camera_angles = [0x90AB, 0xCDEF];
    o.engine.words.insert(0x7DC54, 0xA1B2EEEE);
    o.engine.words.insert(0x7DF5C, 0x3344FFFF);
    o.engine.words.insert(0x7DB0C, 0xDEADBEEF);
    let mut s = State {
        engine: &mut o.engine,
        level: &mut o.level,
        vm_globals: &mut o.vm_globals,
        history: None,
    };
    assert_eq!(s.read(0, 0x7DC54, 4).unwrap(), 0xA1B21234);
    assert_eq!(s.read(0, 0x7DF5C, 4).unwrap(), 0x33445678);
    assert_eq!(s.read(0, 0x7DB0C, 4).unwrap(), 0xCDEF90AB);
    let mut events = Vec::new();
    s.write(7, 0x7DC54, 4, 0x11223344, |e| events.push(e))
        .unwrap();
    assert_eq!(s.engine.current_mark, 0x3344);
    assert_eq!(s.engine.words.read(0, 0x7DC56, 2).unwrap(), 0x1122);
    s.write(8, 0x7DB0E, 2, 0x1234, |e| events.push(e)).unwrap();
    assert_eq!(s.engine.camera_angles, [0x90AB, 0x1234]);
    s.write(9, 0x7DB18, 4, 0xFFFFFEED, |e| events.push(e))
        .unwrap();
    assert_eq!(s.engine.camera_eye[1], -275);
    s.write(10, 0x7E530, 4, 7, |e| events.push(e)).unwrap();
    assert_eq!(s.engine.pair_request, 7);
    s.write(11, 0x7E554, 1, 1, |e| events.push(e)).unwrap();
    assert!(s.engine.accumulate);
    assert!(s.write(12, 0x7E554, 1, 2, |e| events.push(e)).is_err());
    assert!(s.read(0, 0x7E554, 4).is_err());
    assert_eq!(
        events.iter().map(|e| e.pc).collect::<Vec<_>>(),
        [7, 8, 9, 10, 11]
    );
}

fn seed_rectangle(owners: &mut Owners) {
    for (address, value) in [(0x7DB50, 0), (0x7F77C, PACKET), (0x7FC00, OT)] {
        owners.engine.words.insert(address, value);
    }
    owners
        .engine
        .words
        .write(0, PACKET.wrapping_add(3), 1, 9)
        .unwrap();
    owners.engine.words.insert(OT, 0x0007_4B40);
    assert!(owners.engine.words.read(0, PACKET, 4).is_err());
}

#[test]
fn textured_bar_uses_actual_partial_packet_and_ot_storage() {
    let mut owners = owners();
    seed_rectangle(&mut owners);
    let mut service = RejectService::default();
    let stores = RefCell::new(Vec::new());
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |store| stores.borrow_mut().push(store),
    };
    let result =
        startup_ui_primitives::execute_5a070(&mut adapter, [10, 20, 3, 4, 30, 8, 40, 0]).unwrap();
    assert_eq!(result, 0x7F77C);
    assert!(adapter.service.calls.is_empty());
    assert_eq!(stores.borrow().last().map(|store| store.pc), Some(0x5A194));
    assert_eq!(
        adapter.state.engine.words.read(0, PACKET, 4).unwrap(),
        0x0907_4B40
    );
    assert_eq!(adapter.state.engine.words.read(0, OT, 4).unwrap(), PACKET);
    assert_eq!(
        adapter.state.engine.words.read(0, 0x7F77C, 4).unwrap(),
        PACKET.wrapping_add(0x28)
    );
    assert_eq!(
        adapter
            .state
            .engine
            .words
            .read(0, PACKET.wrapping_add(0x16), 2)
            .unwrap(),
        0x11F
    );
    assert!(
        adapter
            .state
            .engine
            .words
            .read(0, PACKET.wrapping_add(0x0E), 2)
            .is_err()
    );
}

#[test]
fn counter_parent_dispatches_rectangle_without_service_success() {
    let mut owners = owners();
    seed_rectangle(&mut owners);
    let mut service = RejectService::default();
    let stores = RefCell::new(Vec::new());
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |store| stores.borrow_mut().push(store),
    };
    let args = [10, 20, 30, 8, 1, 2, 3, 0];
    let result = startup_ui_counters::Owner::call(
        &mut adapter,
        startup_ui_counters::Call::Call2C5C8 { pc: 0x2FE64, args },
    )
    .unwrap();
    assert_eq!(result, 0x7F77C);
    assert!(adapter.service.calls.is_empty());
    assert_eq!(stores.borrow().last().map(|store| store.pc), Some(0x2C6C0));
    assert_eq!(
        adapter
            .state
            .engine
            .words
            .read(0, PACKET.wrapping_add(0x14), 2)
            .unwrap(),
        40
    );
    assert_eq!(
        adapter.state.engine.words.read(0, PACKET, 4).unwrap(),
        0x0507_4B40
    );
    assert_eq!(adapter.state.engine.words.read(0, OT, 4).unwrap(), PACKET);
    assert_eq!(
        adapter.state.engine.words.read(0, 0x7F77C, 4).unwrap(),
        PACKET.wrapping_add(0x18)
    );
}

fn seed_sprite(owners: &mut Owners) {
    const GP: u32 = 0x0007_C918;
    for (address, width, value) in [
        (0x7E000, 4, 0),
        (0x80358, 4, RECORD),
        (DESCRIPTOR, 2, 0x0080),
        (DESCRIPTOR + 0x0C, 4, 0),
        (DESCRIPTOR + 5, 1, 0),
        (DESCRIPTOR + 0x14, 4, 0x0000_8000),
        (DESCRIPTOR + 0x18, 4, 0x0000_FFF0),
        (DESCRIPTOR + 0x1D, 1, 1),
        (DESCRIPTOR + 0x20, 4, 0x8000_0001),
        (DESCRIPTOR + 0x24, 4, 0xFFFF_FFFF),
        (DESCRIPTOR + 0x28, 4, 0x1234_5678),
        (DESCRIPTOR + 0x2E, 1, 1),
        (DESCRIPTOR + 0x2F, 1, 1),
        (DESCRIPTOR + 0x34, 1, 0),
        (RECORD, 1, 10),
        (RECORD + 1, 1, 20),
        (RECORD + 2, 2, 0x1234),
        (RECORD + 6, 2, 0xABCD),
        (RECORD + 0x0A, 1, 30),
        (RECORD + 0x0B, 1, 40),
        (GP + 0x904, 4, PACKET),
        (GP + 0xB08, 4, 0),
        (GP + 0xB1C, 4, 0),
        (GP + 0xB28, 4, 0),
        (0x7FC00, 4, OT),
        (OT, 4, 0x1234_5678),
    ] {
        owners.engine.words.write(0, address, width, value).unwrap();
    }
    owners
        .engine
        .words
        .write(0, PACKET.wrapping_add(3), 1, 0xA9)
        .unwrap();
    assert!(owners.engine.words.read(0, PACKET, 4).is_err());
}

#[test]
fn hud_leaf_parent_dispatches_sprite_and_preserves_source_arguments() {
    let mut owners = owners();
    seed_sprite(&mut owners);
    let mut service = RejectService::default();
    for offset in [0, 1, 2, 3, 6, 7, 10, 11] {
        let value = owners.engine.words.read(0, RECORD + offset, 1).unwrap();
        service.resources.insert(RECORD + offset, value as u8);
        owners
            .engine
            .words
            .write(0, RECORD + offset, 1, 0xDD)
            .unwrap();
    }
    let stores = RefCell::new(Vec::new());
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |store| stores.borrow_mut().push(store),
    };
    let args = [DESCRIPTOR, 0xAAAA_AAAA, 0, 1];
    startup_hud_leaves::GenericOwner::call(
        &mut adapter,
        startup_hud_leaves::Call::Call2BC68 { pc: 0x2C3AC, args },
    )
    .unwrap();
    assert!(adapter.service.calls.is_empty());
    assert_eq!(adapter.service.reads.len(), 6);
    assert_eq!(
        adapter
            .state
            .engine
            .words
            .read(0, PACKET + 0x16, 2)
            .unwrap(),
        0xABCD
    );
    assert_eq!(
        adapter
            .state
            .engine
            .words
            .read(0, PACKET.wrapping_add(7), 1)
            .unwrap(),
        0x2E
    );
    assert_eq!(
        adapter.state.engine.words.read(0, PACKET, 4).unwrap(),
        0x0934_5678
    );
    assert_eq!(
        adapter.state.engine.words.read(0, OT, 4).unwrap(),
        0x1200_0000 | PACKET
    );
    assert_eq!(
        adapter.state.engine.words.read(0, 0x0007_D21C, 4).unwrap(),
        PACKET.wrapping_add(0x28)
    );
    assert_eq!(
        stores.borrow().last().copied(),
        Some(Store {
            pc: 0x2C320,
            address: 0x0007_D21C,
            width: 4,
            value: PACKET.wrapping_add(0x28),
        })
    );
}

#[test]
fn failed_packet_store_retains_only_completed_observer_prefix() {
    let mut owners = owners();
    seed_rectangle(&mut owners);
    let packet = PACKET.wrapping_add(1);
    owners.engine.words.insert(0x7F77C, packet);
    let mut service = RejectService::default();
    let stores = RefCell::new(Vec::new());
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |store| stores.borrow_mut().push(store),
    };
    assert!(startup_ui_primitives::execute_5a070(&mut adapter, [0; 8]).is_err());
    assert_eq!(
        *stores.borrow(),
        [
            Store {
                pc: 0x5A09C,
                address: packet.wrapping_add(3),
                width: 1,
                value: 9,
            },
            Store {
                pc: 0x5A0A8,
                address: packet.wrapping_add(7),
                width: 1,
                value: 0x2C,
            },
        ]
    );
    assert_eq!(
        adapter
            .state
            .engine
            .words
            .read(0, packet.wrapping_add(3), 1)
            .unwrap(),
        9
    );
    assert!(adapter.service.calls.is_empty());
}

#[test]
fn death_overlay_requires_its_actual_packet_owner() {
    let mut owners = owners();
    let mut service = RejectService::default();
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |_| {},
    };
    let call = startup_ui_counters::Call::Call2FA08 {
        pc: 0x2FC4C,
        value: 127,
    };
    let error = startup_ui_counters::Owner::call(&mut adapter, call).unwrap_err();
    assert!(error.to_string().contains("0x7db50"));
    assert!(service.calls.is_empty());
}

#[test]
fn sprite_masked_read_requires_consumed_bits_and_rejects_misalignment() {
    let mut owners = owners();
    let mut service = RejectService::default();
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |_| {},
    };
    adapter
        .state
        .engine
        .words
        .write(0, PACKET.wrapping_add(3), 1, 0x5A)
        .unwrap();
    assert_eq!(
        startup_hud_sprite::GenericOwner::read_masked_word(
            &mut adapter,
            0x2C2E4,
            PACKET,
            0xFF00_0000,
        )
        .unwrap(),
        0x5A00_0000
    );
    assert!(
        startup_hud_sprite::GenericOwner::read_masked_word(
            &mut adapter,
            0x2C2E8,
            PACKET,
            0x00FF_FFFF,
        )
        .is_err()
    );
    assert!(
        startup_hud_sprite::GenericOwner::read_masked_word(
            &mut adapter,
            0x2C2E4,
            PACKET.wrapping_add(1),
            0xFF00_0000,
        )
        .is_err()
    );
}

#[test]
fn masked_tags_use_actual_scalar_and_partial_vm_owners_not_poison_mirrors() {
    let mut owners = owners();
    owners.engine.mapper.pad = 0x12AB_CDEF;
    owners.engine.words.insert(0x7DF14, 0xFF00_0000);
    owners.engine.words.insert(0x7F7EC, 0xDEAD_BEEF);
    owners.vm_globals.set_u8(3, 0x34).unwrap();
    let mut service = RejectService::default();
    let mut adapter = Adapter {
        state: State {
            engine: &mut owners.engine,
            level: &mut owners.level,
            vm_globals: &mut owners.vm_globals,
            history: None,
        },
        service: &mut service,
        observe: |_| {},
    };
    assert_eq!(
        startup_ui_primitives::Owner::read_masked_word(&mut adapter, 0x5A118, 0x7DF14, 0xFF00_0000)
            .unwrap(),
        0x1200_0000
    );
    assert_eq!(
        startup_hud_sprite::GenericOwner::read_masked_word(
            &mut adapter,
            0x2C2E4,
            0x7F7EC,
            0xFF00_0000
        )
        .unwrap(),
        0x3400_0000
    );
    assert!(
        startup_hud_sprite::GenericOwner::read_masked_word(
            &mut adapter,
            0x2C2E4,
            0x7F7EC,
            0x00FF_FFFF
        )
        .is_err()
    );
    assert!(adapter.state.vm_globals.u32(0).is_err());
}

#[test]
fn dualshock_capability_survives_dpad_mode_without_defining_neighbor_bytes() {
    let mut o = owners();
    o.engine.mapper.mode = 2;
    let s = State {
        engine: &mut o.engine,
        level: &mut o.level,
        vm_globals: &mut o.vm_globals,
        history: None,
    };
    assert_eq!(s.read(0x31534, 0x7DED9, 1).unwrap(), 0);
    s.engine.words.write(0x133BC, 0x7DED9, 1, 1).unwrap();
    assert_eq!(s.read(0x31534, 0x7DED9, 1).unwrap(), 1);
    assert_eq!(s.engine.words.bytes(0x7DED8), [None, Some(1), None, None]);
}
