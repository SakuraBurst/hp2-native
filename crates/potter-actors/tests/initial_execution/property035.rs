use super::*;

#[derive(Default)]
struct Stores(Vec<hp2_potter_actors::effect_nodes::Store>);
impl vm::Observer for Stores {
    fn fetch(&mut self, _: &World, _: usize, _: u32, _: u32, _: [Value; 4]) {}
    fn store(&mut self, _: usize, _: Site, store: hp2_potter_actors::effect_nodes::Store) {
        self.0.push(store);
    }
}

fn component(sp: u32, stack: Vec<Value>, object_size: usize) -> World {
    let fixture = fixture();
    let initial = constructed_first(&fixture);
    let mut world = native_world(&fixture, &initial);
    world.actors[0].obj = Block::zeroed(object_size, "property134 component object");
    world.actors[0]
        .obj
        .set_value(0, Value::Ptr(Ptr::Dpsx(0x65544)))
        .unwrap();
    world.actors[0].frame = 0;
    world.actors[0].sp = sp;
    world.heap = Block::from_words(stack, "property134 component operands");
    // Replace only the following opcode with a source-defined, operand-free yield.
    world.dpsx[0x65548..0x6554C].copy_from_slice(&0xB3u32.to_le_bytes());
    world
}

#[test]
fn property134_preserves_order_and_failure_prefix() {
    for (sp, stack, size, expected_stores, success) in [
        (1, vec![Value::Int(0x1000_0000)], OBJECT_SIZE, 3, true),
        (0, vec![], OBJECT_SIZE, 1, false),
        (1, vec![], OBJECT_SIZE, 2, false),
        (1, vec![Value::Int(-1)], 0x168, 2, false),
    ] {
        let mut world = component(sp, stack, size);
        let mut observer = Stores::default();
        let result = vm::run(&mut world, 0, &mut observer);
        assert_eq!(result.is_ok(), success, "{result:?}");
        assert_eq!(world.engine.pair_request, 1);
        assert_eq!(world.actors[0].sp, sp.saturating_sub(1));
        assert_eq!(observer.0.len(), expected_stores);
        assert_eq!(
            observer.0[0],
            hp2_potter_actors::effect_nodes::Store {
                pc: 0x41AD4,
                address: 0x7E530,
                width: 4,
                value: 1,
            }
        );
        if expected_stores >= 2 {
            assert_eq!(
                observer.0[1],
                hp2_potter_actors::effect_nodes::Store {
                    pc: 0x43FD8,
                    address: FIRST_OBJECT_GUEST + 4,
                    width: 4,
                    value: 0x188624,
                }
            );
        }
        if success {
            assert_eq!(world.actors[0].obj.u32(0x168).unwrap(), 0x1000_0000);
            assert_eq!(
                observer.0[2],
                hp2_potter_actors::effect_nodes::Store {
                    pc: 0x43FE4,
                    address: FIRST_OBJECT_GUEST + 0x168,
                    width: 4,
                    value: 0x1000_0000,
                }
            );
        }
    }
}

#[test]
fn property134_tracing_and_pointer_store_preserve_behavior() {
    let mut traced = component(1, vec![Value::Ptr(Ptr::Dpsx(0x1234))], OBJECT_SIZE);
    let mut silent = traced.clone();
    let mut observer = Stores::default();
    assert_eq!(
        vm::run(&mut traced, 0, &mut observer),
        vm::run(&mut silent, 0, &mut Silent)
    );
    assert_eq!(traced.actors[0].obj, silent.actors[0].obj);
    assert_eq!(traced.actors[0].sp, silent.actors[0].sp);
    assert_eq!(traced.heap, silent.heap);
    assert_eq!(traced.engine.pair_request, silent.engine.pair_request);
    assert_eq!(observer.0[2].value, 0xC6FE0 + 0x1234);
}

#[test]
fn parameter_properties_use_the_actual_owner_and_preserve_stack_failures() {
    for (property, extra) in [(52u32, 0x10u16), (61, 0x28)] {
        for pointer in [
            Ptr::Field {
                actor: 0,
                offset: 0x20,
            },
            Ptr::Heap(0x20),
        ] {
            let mut world = component(1, vec![Value::Int(0x1357_9BDF); 32], OBJECT_SIZE);
            world.dpsx[0x65544..0x65548].copy_from_slice(&((property << 16) | 0x40).to_le_bytes());
            world.actors[0]
                .obj
                .set_value(0xE4, Value::Ptr(pointer))
                .unwrap();
            let mut observer = Stores::default();
            vm::run(&mut world, 0, &mut observer).unwrap();
            assert_eq!(world.engine.pair_request, 0);
            assert_eq!(observer.0.len(), 2);
            let target = match pointer {
                Ptr::Field { actor, offset } => Ptr::Field {
                    actor,
                    offset: offset + extra,
                },
                Ptr::Heap(offset) => Ptr::Heap(offset + u32::from(extra)),
                _ => unreachable!(),
            };
            assert_eq!(world.load(target).unwrap(), Value::Int(0x1357_9BDF));
            assert_eq!(observer.0[1].address, world.guest_address(target).unwrap());
        }
        let mut world = component(0, vec![], OBJECT_SIZE);
        world.dpsx[0x65544..0x65548].copy_from_slice(&((property << 16) | 0x40).to_le_bytes());
        world.actors[0]
            .obj
            .set_value(
                0xE4,
                Value::Ptr(Ptr::Field {
                    actor: 0,
                    offset: 0xE8,
                }),
            )
            .unwrap();
        let mut observer = Stores::default();
        assert!(vm::run(&mut world, 0, &mut observer).is_err());
        assert!(observer.0.is_empty());
        assert_eq!(world.actors[0].sp, 0);
    }
}

#[test]
fn property035_dispatch_and_store_words_match_the_original_binary() {
    let fixture = fixture();
    let word = |pc| u32::from_le_bytes(fixture.exe.bytes_at(pc, 4).unwrap().try_into().unwrap());
    for (property, target) in [(52, 0x419A8), (61, 0x419B4), (134, 0x41ACC)] {
        assert_eq!(word(0x7B5D8 + 4 * (property - 1)), target);
    }
    for (pc, expected) in [
        (0x419A8, 0x8E0200E4),
        (0x419B0, 0x24420010),
        (0x419B4, 0x8E0200E4),
        (0x419BC, 0x24420028),
        (0x41ACC, 0x24020001),
        (0x41AD4, 0xAC22E530),
        (0x41ADC, 0x26020168),
        (0x43FD8, 0xAE030004),
        (0x43FDC, 0x8C83FFFC),
        (0x43FE4, 0xAC430000),
    ] {
        assert_eq!(word(pc), expected, "source {pc:#x}");
    }
}
