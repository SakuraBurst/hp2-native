use super::*;
use hp2_potter_actors::initial_objects::{
    FramePayloadSnapshot, InitialObject, InitialWorldInputs, SecondaryValue,
};

fn install(
    transform_word_0c: Option<u32>,
) -> (Fixture, InitialState, World, Vec<FramePayloadSnapshot>) {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    let payload_before = world.heap.frame_blocks().unwrap().payload_snapshots();
    initial
        .install_initial_world(
            &mut world,
            next_object_layout(),
            InitialWorldInputs { transform_word_0c },
        )
        .unwrap();
    (fixture, initial, world, payload_before)
}

fn install_original_style() -> (Fixture, InitialState, World, Vec<FramePayloadSnapshot>) {
    let fixture = fixture();
    let resource = InitialResource::new(&fixture.dpsx, &fixture.parsed);
    let mut initial =
        InitialState::reset_with_frame_guest_base(resource, 12288, 0x0018_8624).unwrap();
    initial
        .construct_all(
            resource,
            &fixture.exe,
            InitialConstructionInputs {
                ordinary: ConstructionInputs::after_level_reset(0x9988, [0xA1, 0xB2, 0xC3]),
                secondary: SecondaryConstructionInputs {
                    transform_word_0c: 0xA7000,
                    matrix_scales: hp2_potter_actors::initial_objects::SecondaryTailScales::Known(
                        [0x4443, 0x3444, 0],
                    ),
                },
            },
        )
        .unwrap();
    assert!(initial.construction_complete());
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    let payload_before = world.heap.frame_blocks().unwrap().payload_snapshots();
    initial
        .install_initial_world(
            &mut world,
            next_object_layout(),
            InitialWorldInputs {
                transform_word_0c: Some(0xA7000),
            },
        )
        .unwrap();
    (fixture, initial, world, payload_before)
}

fn actor_for<'a>(initial: &InitialState, world: &'a World, identity: PoolObject) -> &'a Actor {
    let index = initial.world_object_index(identity).unwrap();
    world.actor(world.actor_of(index).unwrap()).unwrap()
}

fn guest_word(world: &World, value: Value) -> u32 {
    match value {
        Value::Int(value) => value as u32,
        Value::Ptr(pointer) => match pointer {
            Ptr::Dpsx(offset) | Ptr::Light(offset) => world.guest.dpsx_base.wrapping_add(offset),
            Ptr::Heap(offset) => world.guest.heap_base.wrapping_add(offset),
            Ptr::Global(index) => 0x0007_F7ECu32.wrapping_add(index.wrapping_mul(4)),
            Ptr::Initial(address) => address,
            Ptr::Field { actor, offset } => {
                let object = world.actor(actor).unwrap().object;
                world.guest.objects[object].wrapping_add(u32::from(offset))
            }
            Ptr::Object(object) => world.guest.objects[object],
            Ptr::Engine(word) => word.address(),
        },
    }
}

fn assert_unknown(actor: &Actor, offset: u32) {
    assert!(
        actor.obj.value(offset).is_err(),
        "expected unknown +{offset:X}, got {:?}",
        actor.obj.value(offset)
    );
}

fn secondary_word(
    object: &hp2_potter_actors::initial_objects::SecondaryObject,
    offset: u32,
) -> i32 {
    match object.word(offset).unwrap() {
        SecondaryValue::Word(value) => value as i32,
        other => panic!("secondary scalar +{offset:X} is not a word: {other:?}"),
    }
}

#[test]
fn default_install_preserves_unknowns_and_source_values() {
    let (_fixture, initial, world, payload_before) = install(None);
    assert_eq!(initial.execution_attachment_count(), 0);
    assert_eq!(world.actors.len(), 61);
    assert!(world.objects.len() >= 156);
    assert!(world.guest.objects.len() >= 156);
    assert_eq!(world.object_order.len(), 55);
    assert_eq!(
        payload_before,
        world.heap.frame_blocks().unwrap().payload_snapshots()
    );

    let mut host_indices = BTreeSet::new();
    for created in initial.objects() {
        let identity = created.identity();
        let index = initial.world_object_index(identity).unwrap();
        assert!(host_indices.insert(index));
        let actor = actor_for(&initial, &world, identity);
        let expected_address = next_object_layout().address(identity).unwrap();
        assert_eq!(world.guest.objects[index], expected_address);
        assert_eq!(actor.object, index);
        assert_eq!(actor.frame, created.frame().base_word.wrapping_mul(4));
        assert_eq!(actor.sp, created.record().frame_base_words);
        assert_eq!(
            actor.obj.value(0x20).unwrap(),
            Value::Ptr(Ptr::Engine(
                hp2_potter_actors::value::EngineWord::ConstructorSentinel
            ))
        );

        match created {
            InitialObject::Ordinary(created) => {
                assert_unknown(actor, 0x30);
                assert_unknown(actor, 0x50);
                assert_eq!(actor.obj.len_bytes(), OBJECT_SIZE);
                assert_eq!(
                    actor.obj.value(0).unwrap(),
                    Value::Ptr(Ptr::Dpsx(created.record.script_anchor.0))
                );
                assert_eq!(
                    actor.obj.value(4).unwrap(),
                    Value::Ptr(Ptr::Heap(created.frame.stack_word.wrapping_mul(4)))
                );
                assert_eq!(
                    actor.obj.value(8).unwrap(),
                    Value::Ptr(Ptr::Heap(created.frame.base_word.wrapping_mul(4)))
                );
                assert_eq!(
                    actor.obj.value(0xA8).unwrap(),
                    Value::Ptr(Ptr::Heap(created.frame.event_word.wrapping_mul(4)))
                );
                for (offset, angle) in [(0x24, 0), (0x28, 1), (0x2C, 2)] {
                    assert_eq!(
                        actor.obj.i32(offset).unwrap(),
                        created.native.state.angles[angle]
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x20).unwrap(),
                        created.native.state.angles[angle]
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x60).unwrap(),
                        created.native.state.home_angles[angle]
                    );
                }
                for (offset, position) in [(0x34, 0), (0x38, 1), (0x3C, 2)] {
                    assert_eq!(
                        actor.obj.i32(offset).unwrap(),
                        created.native.state.position[position]
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x20).unwrap(),
                        created.native.state.position[position]
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x44).unwrap(),
                        created.native.draw_position[position]
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x5C).unwrap(),
                        created.native.state.home[position]
                    );
                }
                assert_eq!(
                    actor.obj.u32(0x40).unwrap(),
                    created.native.state.word_40 as u32
                );
                assert_eq!(
                    actor.obj.u32(0x60).unwrap(),
                    created.native.state.word_40 as u32
                );
                assert_eq!(
                    actor.obj.u16(0x74).unwrap(),
                    created.native.matrix[8] as u16
                );
                assert_unknown(actor, 0x76);
                assert_unknown(actor, 0x150);
                assert_eq!(actor.obj.u32(0x13C).unwrap(), 0);
                let extra = if created.record.extra_frame_words == 0 {
                    Value::ZERO
                } else {
                    Value::Ptr(Ptr::Heap(
                        created
                            .frame
                            .event_word
                            .wrapping_add(u32::from(created.record.event_count).wrapping_mul(4))
                            .wrapping_mul(4),
                    ))
                };
                assert_eq!(actor.obj.value(0x118).unwrap(), extra);
            }
            InitialObject::Secondary(created) => {
                assert_eq!(actor.obj.u32(0x30).unwrap(), 0x0BAD_C0DE);
                assert_eq!(actor.obj.u32(0x50).unwrap(), 0x0BAD_C0DE);
                assert_eq!(actor.obj.len_bytes(), 0xCC);
                assert_eq!(
                    actor.obj.value(0).unwrap(),
                    Value::Ptr(Ptr::Dpsx(created.record.script_anchor.0))
                );
                let native = initial.secondary().object(created.object).unwrap();
                for offset in [0x24, 0x28, 0x2C] {
                    let expected = secondary_word(native, offset);
                    assert_eq!(actor.obj.i32(offset).unwrap(), expected);
                    assert_eq!(actor.obj.i32(offset + 0x20).unwrap(), expected);
                    assert_eq!(
                        actor.obj.i32(offset + 0x60).unwrap(),
                        secondary_word(native, offset + 0x60)
                    );
                }
                for offset in [0x34, 0x38, 0x3C] {
                    let expected = secondary_word(native, offset);
                    assert_eq!(actor.obj.i32(offset).unwrap(), expected);
                    assert_eq!(actor.obj.i32(offset + 0x20).unwrap(), expected);
                    assert_eq!(
                        actor.obj.i32(offset + 0x44).unwrap(),
                        secondary_word(native, offset + 0x44)
                    );
                    assert_eq!(
                        actor.obj.i32(offset + 0x5C).unwrap(),
                        secondary_word(native, offset + 0x5C)
                    );
                }
                assert_eq!(actor.obj.u16(0x74).unwrap(), native.halfword(0x74).unwrap());
                if let Some(padding) = native.halfword(0x76) {
                    assert_eq!(actor.obj.u16(0x76).unwrap(), padding);
                } else {
                    assert_unknown(actor, 0x76);
                }
                for offset in native.defined_offsets() {
                    if native.word(offset).is_some() {
                        assert!(
                            actor.obj.value(offset).is_ok(),
                            "secondary word +{offset:X} missing"
                        );
                    } else if native.halfword(offset).is_some() {
                        assert_eq!(
                            actor.obj.u16(offset).unwrap(),
                            native.halfword(offset).unwrap()
                        );
                    } else if native.byte(offset).is_some() {
                        assert_eq!(actor.obj.u8(offset).unwrap(), native.byte(offset).unwrap());
                    }
                }
            }
        }
    }
    assert_eq!(host_indices.len(), 61);
}

fn export_rows(initial: &InitialState, world: &World) {
    for (serial, created) in initial.objects().iter().enumerate() {
        let identity = created.identity();
        let index = initial.world_object_index(identity).unwrap();
        let actor = actor_for(initial, world, identity);
        let size = actor.obj.len_bytes() as u32;
        let mut words = Vec::new();
        for offset in (0..size).step_by(4) {
            let full = actor.obj.value(offset).ok();
            let guest = full.map(|value| guest_word(world, value));
            let raw = guest.map(u32::to_le_bytes);
            let mut validity = 0u8;
            let mut bytes = Vec::new();
            for lane in 0..4u32 {
                if let Ok(byte) = actor.obj.u8(offset + lane) {
                    validity |= 1 << lane;
                    bytes.push(byte.to_string());
                } else if let Some(raw) = raw {
                    validity |= 1 << lane;
                    bytes.push(raw[lane as usize].to_string());
                } else {
                    bytes.push("null".into());
                }
            }
            words.push(format!(
                "{{\"offset\":{offset},\"valid\":{validity},\"guest\":{},\"bytes\":[{}]}}",
                guest.map_or_else(|| "null".into(), |value| format!("{value}")),
                bytes.join(",")
            ));
        }
        println!(
            "WORLD036_ROW {{\"serial\":{},\"pool\":\"{:?}\",\"index\":{},\"guest\":{},\"words\":[{}]}}",
            serial + 1,
            identity.pool,
            index,
            world.guest.objects[index],
            words.join(",")
        );
    }
}

#[test]
fn original_differential_with_explicit_component_inputs() {
    let (_fixture, initial, world, _payload_before) = install_original_style();
    assert_eq!(initial.objects().len(), 61);
    for created in initial.objects() {
        let actor = actor_for(&initial, &world, created.identity());
        assert_eq!(actor.obj.u32(0x30).unwrap(), 0xA7000);
        assert_eq!(actor.obj.u32(0x50).unwrap(), 0xA7000);
        if matches!(created, InitialObject::Ordinary(_)) {
            assert_unknown(actor, 0x76);
        }
    }
    export_rows(&initial, &world);
}

#[test]
fn poison_retry_foreign_heap_and_attachment_do_not_rewrite() {
    let fixture = fixture();
    let mut initial = constructed_all(&fixture);
    let mut world = native_world_with_shared_frames(&fixture, &mut initial);
    let first_frame = initial.objects()[0].frame().id;
    let (base, payload_word) = {
        let frames = world.heap.frame_blocks().unwrap();
        let allocation = frames.allocation(first_frame).unwrap();
        (
            frames.guest_base_address().unwrap(),
            allocation.payload_word,
        )
    };
    let address = base.wrapping_add(payload_word.wrapping_mul(4));
    world
        .heap
        .frame_blocks_mut()
        .unwrap()
        .write_word_value(address, FramePayloadValue::Word(0xDEADBEEF))
        .unwrap();
    initial
        .install_initial_world(
            &mut world,
            next_object_layout(),
            InitialWorldInputs::default(),
        )
        .unwrap();
    assert_eq!(
        world
            .heap
            .frame_blocks()
            .unwrap()
            .read_word(address)
            .unwrap(),
        FramePayloadValue::Word(0xDEADBEEF)
    );

    let objects_before = world.objects.clone();
    let guests_before = world.guest.objects.clone();
    let actors_before = world.actors.len();
    let order_before = world.object_order.clone();
    let payload_before = world.heap.frame_blocks().unwrap().payload_snapshots();
    assert!(
        initial
            .install_initial_world(
                &mut world,
                next_object_layout(),
                InitialWorldInputs::default()
            )
            .is_err()
    );
    assert_eq!(world.objects, objects_before);
    assert_eq!(world.guest.objects, guests_before);
    assert_eq!(world.actors.len(), actors_before);
    assert_eq!(world.object_order, order_before);
    assert_eq!(
        world.heap.frame_blocks().unwrap().payload_snapshots(),
        payload_before
    );

    let selected = initial.begin_next_completed_object().unwrap().unwrap();
    let _execution = initial
        .attach_selected_execution(
            Resource::new(&fixture.dpsx, &fixture.parsed),
            &selected,
            &mut world,
            globals(),
            next_object_layout(),
        )
        .unwrap();
    let attached_before = world
        .actor_of(FIRST_OBJECT)
        .map(|actor| world.actor(actor).unwrap().obj.clone());
    assert!(
        initial
            .install_initial_world(
                &mut world,
                next_object_layout(),
                InitialWorldInputs::default()
            )
            .is_err()
    );
    assert_eq!(
        world
            .actor_of(FIRST_OBJECT)
            .map(|actor| world.actor(actor).unwrap().obj.clone()),
        attached_before
    );

    let mut foreign_initial = constructed_all(&fixture);
    let mut foreign_world = native_world_with_shared_frames(&fixture, &mut foreign_initial);
    let foreign_objects = foreign_world.objects.clone();
    let foreign_guests = foreign_world.guest.objects.clone();
    let foreign_actors = foreign_world.actors.len();
    let foreign_payload = foreign_world
        .heap
        .frame_blocks()
        .unwrap()
        .payload_snapshots();
    let mut other = constructed_all(&fixture);
    assert!(
        other
            .install_initial_world(
                &mut foreign_world,
                next_object_layout(),
                InitialWorldInputs::default()
            )
            .is_err()
    );
    assert_eq!(foreign_world.objects, foreign_objects);
    assert_eq!(foreign_world.guest.objects, foreign_guests);
    assert_eq!(foreign_world.actors.len(), foreign_actors);
    assert_eq!(
        foreign_world
            .heap
            .frame_blocks()
            .unwrap()
            .payload_snapshots(),
        foreign_payload
    );
}
