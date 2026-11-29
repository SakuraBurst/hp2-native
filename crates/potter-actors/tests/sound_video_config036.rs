use std::collections::VecDeque;

use hp2_potter_actors::sound_video_config::{
    AccessError, Backend, CONTINUATION_PC, DispEnv, Error, Event, FullOutcome, GP1_WRITER_PC,
    ModePrefix, Outcome, RETURN_PC, ResourceError,
};

#[derive(Debug, PartialEq, Eq)]
enum Operation {
    Report(u32, u32, Result<(), ()>),
    Video(u32, Result<u32, ()>),
    Gp1(u32, u32, Result<(), ()>),
}

#[derive(Default)]
struct Fixture {
    operations: VecDeque<Operation>,
}

impl Fixture {
    fn report(&mut self, result: Result<(), ()>) {
        self.operations
            .push_back(Operation::Report(0x5EC80, 0x8BDB0, result));
    }

    fn video(&mut self, value: u32) {
        self.operations
            .push_back(Operation::Video(0x67A0C, Ok(value)));
    }

    fn video_error(&mut self) {
        self.operations
            .push_back(Operation::Video(0x67A0C, Err(())));
    }

    fn gp1(&mut self, pc: u32, command: u32) {
        self.operations
            .push_back(Operation::Gp1(pc, command, Ok(())));
    }

    fn gp1_error(&mut self, pc: u32, command: u32) {
        self.operations
            .push_back(Operation::Gp1(pc, command, Err(())));
    }

    fn next(&mut self) -> Operation {
        self.operations
            .pop_front()
            .expect("unexpected backend call")
    }
}

impl Backend for Fixture {
    type Error = ();

    fn report_60d9c(&mut self, pc: u32, format: u32, _env: &DispEnv) -> Result<(), ()> {
        match self.next() {
            Operation::Report(expected_pc, expected_format, result) => {
                assert_eq!((pc, format), (expected_pc, expected_format));
                result
            }
            actual => panic!("unexpected report, next {actual:?}"),
        }
    }

    fn read_video_mode_67a08(&mut self, pc: u32) -> Result<u32, ()> {
        match self.next() {
            Operation::Video(expected_pc, result) => {
                assert_eq!(pc, expected_pc);
                result
            }
            actual => panic!("unexpected video read, next {actual:?}"),
        }
    }

    fn write_gp1(&mut self, pc: u32, command: u32) -> Result<(), ()> {
        match self.next() {
            Operation::Gp1(expected_pc, expected_command, result) => {
                assert_eq!((pc, command), (expected_pc, expected_command));
                result
            }
            actual => panic!("unexpected GP1 write, next {actual:?}"),
        }
    }
}

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn instruction(bytes: &[u8], pc: u32) -> u32 {
    let start = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[start..start + 4].try_into().unwrap())
}

fn env(width: u16, height: u16) -> DispEnv {
    DispEnv::construct_62bcc(0, 256, width, height, |_| {}).unwrap()
}

fn prefix() -> ModePrefix {
    ModePrefix::from_us_gam(&source()).unwrap()
}

fn run(
    owner: &mut ModePrefix,
    env: &mut DispEnv,
    backend: &mut Fixture,
) -> (Result<Outcome, Error<()>>, Vec<Event>) {
    let mut events = Vec::new();
    let result = owner.execute(env, backend, |event| events.push(event));
    assert!(backend.operations.is_empty());
    (result, events)
}

fn run_full(
    owner: &mut ModePrefix,
    env: &mut DispEnv,
    backend: &mut Fixture,
) -> (Result<FullOutcome, Error<()>>, Vec<Event>) {
    let mut events = Vec::new();
    let result = owner.execute_full(env, backend, |event| events.push(event));
    assert!(backend.operations.is_empty());
    (result, events)
}

fn queue_full(backend: &mut Fixture, video: u32, horizontal: u32, vertical: u32) {
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(video);
    backend.gp1(0x5EE0C, if video == 1 { 0x0800000A } else { 0x08000002 });
    backend.video(video);
    backend.gp1(0x5F0CC, horizontal);
    backend.gp1(0x5F0F8, vertical);
}

#[test]
fn builder_has_twelve_ordered_stores_and_no_unknown_fill() {
    let mut events = Vec::new();
    let env =
        DispEnv::construct_62bcc(0x1234, 0x5678, 512, 240, |event| events.push(event)).unwrap();
    assert_eq!(
        env.bytes(),
        [
            Some(0x34),
            Some(0x12),
            Some(0x78),
            Some(0x56),
            Some(0),
            Some(2),
            Some(0xF0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
            Some(0),
        ]
    );
    let stores: Vec<_> = events
        .iter()
        .map(|event| match event {
            Event::Store(store) => (
                store.pc,
                store.offset,
                store.width,
                store.before,
                store.after,
            ),
            _ => panic!("unexpected builder event"),
        })
        .collect();
    assert_eq!(stores.len(), 12);
    assert_eq!(
        stores.iter().map(|row| row.0).collect::<Vec<_>>(),
        [
            0x62BD4, 0x62BD8, 0x62BDC, 0x62BE0, 0x62BE4, 0x62BE8, 0x62BEC, 0x62BF0, 0x62BF4,
            0x62BF8, 0x62BFC, 0x62C04,
        ]
    );
    assert_eq!(stores.first().unwrap().1, 0);
    assert_eq!(stores.last().unwrap().1, 6);
    assert!(stores.iter().all(|row| row.3 == [None; 4]));
    assert_eq!(stores.first().unwrap().4[..2], [Some(0x34), Some(0x12)]);
    assert_eq!(stores.last().unwrap().4[..2], [Some(0xF0), Some(0)]);
}

#[test]
fn raw_instruction_words_anchor_builder_thresholds_flags_and_continuation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (pc, word) in [
        (0x62BD4, 0xA4450000),
        (0x62BF0, 0xA0400011),
        (0x62C04, 0xA4430006),
        (0x5EC88, 0x3C020500),
        (0x5EC9C, 0x306303FF),
        (0x5ECB4, 0x0040F809),
        (0x5ED28, 0x1043003C),
        (0x5ED4C, 0x36100008),
        (0x5ED60, 0x36100010),
        (0x5ED74, 0x36100020),
        (0x5ED8C, 0x36100080),
        (0x5ED98, 0x28620119),
        (0x5EDA0, 0x28620161),
        (0x5EDA8, 0x28620191),
        (0x5EDB8, 0x28620231),
        (0x5EDE4, 0x28620121),
        (0x5EDE8, 0x28620101),
        (0x5EDF4, 0x36100024),
        (0x5EE0C, 0x0040F809),
        (0x5EE18, 0xA2220012),
        (0x5EE24, 0x94820000),
        (0x5EE28, 0x86230008),
        (0x5EE8C, 0x1462009C),
        (0x5EE9C, 0xA2220012),
        (0x5EF18, 0x00620018),
        (0x5EF68, 0x00071203),
        (0x5F0A8, 0x30630FFF),
        (0x5F0CC, 0x0040F809),
        (0x5F0D4, 0x324303FF),
        (0x5F0F8, 0x0040F809),
        (0x5F10C, 0x0C019657),
        (0x6596C, 0x90A20000),
        (0x65978, 0xA0820000),
    ] {
        assert_eq!(instruction(&bytes, pc), word, "instruction at {pc:X}");
    }
}

#[test]
fn actual_512_by_240_environment_produces_origin_and_mode() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    assert_eq!(owner.cached().bytes(), [Some(0); 20]);
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0);
    backend.gp1(0x5EE0C, 0x08000002);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Ok(Outcome::Produced {
            next_pc: CONTINUATION_PC,
            origin: 0x05040000,
            mode: 0x08000002,
        })
    );
    assert_eq!(CONTINUATION_PC, 0x5EE1C);
    assert_eq!(
        events,
        [
            Event::Gp1 {
                writer_pc: GP1_WRITER_PC,
                pc: 0x5ECB4,
                command: 0x05040000,
            },
            Event::VideoMode {
                pc: 0x67A0C,
                value: 0
            },
            Event::Store(hp2_potter_actors::sound_video_config::Store {
                pc: 0x5ED38,
                offset: 18,
                width: 1,
                value: 0,
                before: [Some(0), None, None, None],
                after: [Some(0), None, None, None],
            }),
            Event::Gp1 {
                writer_pc: GP1_WRITER_PC,
                pc: 0x5EE0C,
                command: 0x08000002,
            },
            Event::Store(hp2_potter_actors::sound_video_config::Store {
                pc: 0x5EE18,
                offset: 18,
                width: 1,
                value: 8,
                before: [Some(0), None, None, None],
                after: [Some(8), None, None, None],
            }),
        ]
    );
    assert_eq!(env.bytes()[18], Some(8));
}

#[test]
fn signed_width_thresholds_include_every_boundary() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (width, bits) in [
        (0x8000u16, 0),
        (0, 0),
        (280, 0),
        (281, 1),
        (352, 1),
        (353, 0x40),
        (400, 0x40),
        (401, 2),
        (560, 2),
        (561, 3),
        (0x7FFF, 3),
    ] {
        let mut owner = prefix();
        let mut env = env(width, 240);
        let mut backend = Fixture::default();
        backend.gp1(0x5ECB4, 0x05040000);
        backend.video(0);
        backend.gp1(0x5EE0C, 0x08000000 | bits);
        let (result, _) = run(&mut owner, &mut env, &mut backend);
        assert_eq!(
            result,
            Ok(Outcome::Produced {
                next_pc: CONTINUATION_PC,
                origin: 0x05040000,
                mode: 0x08000000 | bits,
            }),
            "width {width}"
        );
    }
}

#[test]
fn signed_height_thresholds_depend_on_actual_video_byte() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (video, height, extra) in [
        (0, 0xFFFF, 0),
        (0, 256, 0),
        (0, 257, 0x24),
        (1, 256, 0),
        (1, 288, 0),
        (1, 289, 0x24),
        (2, 256, 0),
        (2, 257, 0),
        (2, 288, 0),
        (2, 289, 0x24),
    ] {
        let mut owner = prefix();
        let mut env = env(512, height);
        let video_bits = if video == 1 { 8 } else { 0 };
        let mode = 0x08000000 | 2 | video_bits | extra;
        let mut backend = Fixture::default();
        backend.gp1(0x5ECB4, 0x05040000);
        backend.video(video);
        backend.gp1(0x5EE0C, mode);
        let (result, _) = run(&mut owner, &mut env, &mut backend);
        assert_eq!(
            result,
            Ok(Outcome::Produced {
                next_pc: CONTINUATION_PC,
                origin: 0x05040000,
                mode,
            })
        );
    }
}

#[test]
fn all_mode_flags_and_full_video_word_low_byte_are_preserved() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut bytes = source();
    bytes[0x74A83 - 0xF800] = 1;
    let mut owner = ModePrefix::from_us_gam(&bytes).unwrap();
    let mut env = env(640, 480);
    env.store_bits(0x100, 17, 1, 1).unwrap();
    env.store_bits(0x100, 16, 1, 2).unwrap();
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0xFFFFFF01);
    backend.gp1(0x5EE0C, 0x080000BF);
    let (result, _) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Ok(Outcome::Produced {
            next_pc: CONTINUATION_PC,
            origin: 0x05040000,
            mode: 0x080000BF,
        })
    );
}

#[test]
fn cache_hit_emits_only_origin_and_preserves_video_marker() {
    let mut env = env(512, 240);
    env.store_bits(0x100, 18, 1, 7).unwrap();
    let mut owner = ModePrefix::from_initialized(0, 0, env.clone());
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(result, Ok(Outcome::CacheHit { next_pc: 0x5EE1C }));
    assert_eq!(
        events,
        [Event::Gp1 {
            writer_pc: GP1_WRITER_PC,
            pc: 0x5ECB4,
            command: 0x05040000,
        }]
    );
    assert_eq!(env.bytes()[18], Some(7));
}

#[test]
fn status_report_precedes_origin_and_its_failure_has_no_gp1_effect() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = ModePrefix::from_initialized(2, 0, env(512, 240));
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.report(Err(()));
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x5EC80,
            source: ()
        })
    );
    assert!(events.is_empty());
    assert_eq!(
        owner.execute(&mut env, &mut Fixture::default(), |_| {}),
        Err(Error::Terminal)
    );
}

#[test]
fn origin_failure_does_not_attempt_video_or_change_environment() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let before = env.bytes();
    let mut backend = Fixture::default();
    backend.gp1_error(0x5ECB4, 0x05040000);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x5ECB4,
            source: ()
        })
    );
    assert!(events.is_empty());
    assert_eq!(env.bytes(), before);
}

#[test]
fn video_failure_retains_completed_origin_only() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video_error();
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x67A0C,
            source: ()
        })
    );
    assert_eq!(events.len(), 1);
    assert_eq!(env.bytes()[18], Some(0));
}

#[test]
fn mode_failure_retains_video_store_but_not_marker_or_success_event() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(1);
    backend.gp1_error(0x5EE0C, 0x0800000A);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x5EE0C,
            source: ()
        })
    );
    assert_eq!(events.len(), 3);
    assert!(matches!(
        events.get(2),
        Some(Event::Store(store)) if store.pc == 0x5ED38 && store.value == 1
    ));
    assert_eq!(env.bytes()[18], Some(1));
    assert_eq!(
        owner.execute(&mut env, &mut Fixture::default(), |_| {}),
        Err(Error::Terminal)
    );
}

#[test]
fn missing_flag_word_fails_during_cache_compare_before_video() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut bytes = env.bytes();
    bytes[17] = None;
    env = DispEnv::from_bytes(bytes);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Access(AccessError::Missing {
            pc: 0x5ECC0,
            offset: 17,
            width: 4,
        }))
    );
    assert_eq!(events.len(), 1);
    assert_eq!(env.bytes()[18], Some(0));
}

#[test]
fn missing_cache_word_stops_before_video_read() {
    let mut cache = env(512, 240).bytes();
    cache[16] = None;
    let mut owner = ModePrefix::from_initialized(0, 0, DispEnv::from_bytes(cache));
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    let (result, events) = run(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Access(AccessError::Missing {
            pc: 0x5ECBC,
            offset: 16,
            width: 4,
        }))
    );
    assert_eq!(events.len(), 1);
}

#[test]
fn resource_parser_checks_dispatch_identity_and_truncation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    assert!(matches!(
        ModePrefix::from_us_gam(&[]),
        Err(ResourceError::Truncated { address: 0x74A78 })
    ));
    let mut bytes = source();
    bytes[0x74A48 - 0xF800] ^= 1;
    assert!(matches!(
        ModePrefix::from_us_gam(&bytes),
        Err(ResourceError::Pointer {
            address: 0x74A48,
            expected: 0x6005C,
            ..
        })
    ));
}

#[test]
fn store_validation_rejects_unaligned_and_out_of_range_writes() {
    let mut env = env(512, 240);
    assert_eq!(
        env.store_bits(0, 1, 2, 0),
        Err(AccessError::Unaligned {
            offset: 1,
            width: 2
        })
    );
    assert_eq!(
        env.store_bits(0, 18, 4, 0),
        Err(AccessError::OutOfRange {
            offset: 18,
            width: 4
        })
    );
    assert_eq!(
        env.store_bits(0, 0, 3, 0),
        Err(AccessError::OutOfRange {
            offset: 0,
            width: 3
        })
    );
}

#[test]
fn split_prefix_success_is_pending_without_public_resume() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0);
    backend.gp1(0x5EE0C, 0x08000002);
    let (result, _) = run(&mut owner, &mut env, &mut backend);
    assert!(matches!(result, Ok(Outcome::Produced { .. })));
    assert_eq!(
        owner.execute(&mut env, &mut Fixture::default(), |_| {}),
        Err(Error::ContinuationPending { next_pc: 0x5EE1C })
    );
    assert_eq!(
        owner.execute_full(&mut env, &mut Fixture::default(), |_| {}),
        Err(Error::ContinuationPending { next_pc: 0x5EE1C })
    );
}

#[test]
fn all_ten_halfword_range_pairs_drive_independent_gp1_results() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for video in 0..=1u32 {
        for (category, width) in [240, 320, 384, 512, 640].into_iter().enumerate() {
            let index = video as usize * 5 + category;
            let address = 0x74B54usize + index * 4;
            let start = u16::from_le_bytes([bytes[address - 0xF800], bytes[address - 0xF800 + 1]]);
            let end =
                u16::from_le_bytes([bytes[address - 0xF800 + 2], bytes[address - 0xF800 + 3]]);
            let horizontal = 0x06000000 | u32::from(start) | (u32::from(end) << 12);
            let vertical = if video == 0 { 0x07040010 } else { 0x07040C13 };
            let mode = 0x08000000
                | match category {
                    0 => 0,
                    1 => 1,
                    2 => 0x40,
                    3 => 2,
                    _ => 3,
                }
                | if video == 1 { 8 } else { 0 };
            let mut owner = prefix();
            let mut env = env(width, 240);
            let mut backend = Fixture::default();
            backend.gp1(0x5ECB4, 0x05040000);
            backend.video(video);
            backend.gp1(0x5EE0C, mode);
            backend.video(video);
            backend.gp1(0x5F0CC, horizontal);
            backend.gp1(0x5F0F8, vertical);
            let (result, _) = run_full(&mut owner, &mut env, &mut backend);
            assert_eq!(
                result,
                Ok(FullOutcome {
                    prefix: Outcome::Produced {
                        next_pc: 0x5EE1C,
                        origin: 0x05040000,
                        mode,
                    },
                    horizontal: Some(horizontal),
                    vertical: Some(vertical),
                    return_pc: RETURN_PC,
                }),
                "video {video}, category {category}"
            );
        }
    }
}

#[test]
fn full_first_call_recomputes_and_repeat_cache_hit_skips_ranges() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    queue_full(&mut backend, 0, 0x06C67267, 0x07040010);
    let (first, first_events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        first,
        Ok(FullOutcome {
            prefix: Outcome::Produced {
                next_pc: 0x5EE1C,
                origin: 0x05040000,
                mode: 0x08000002,
            },
            horizontal: Some(0x06C67267),
            vertical: Some(0x07040010),
            return_pc: 0x5F128,
        })
    );
    assert_eq!(owner.cached().bytes(), env.bytes());
    assert_eq!(
        first_events
            .iter()
            .filter(|event| matches!(event, Event::CacheStore { .. }))
            .count(),
        20
    );

    backend.gp1(0x5ECB4, 0x05040000);
    let (second, second_events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        second,
        Ok(FullOutcome {
            prefix: Outcome::CacheHit { next_pc: 0x5EE1C },
            horizontal: None,
            vertical: None,
            return_pc: 0x5F128,
        })
    );
    assert_eq!(
        second_events
            .iter()
            .filter(|event| matches!(event, Event::VideoMode { .. }))
            .count(),
        0
    );
    assert_eq!(
        second_events
            .iter()
            .filter(|event| matches!(event, Event::CacheStore { .. }))
            .count(),
        20
    );
}

#[test]
fn cache_hit_with_non_eight_marker_skips_range_production() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut env = env(512, 240);
    env.store_bits(0x100, 18, 1, 7).unwrap();
    let mut owner = ModePrefix::from_initialized(0, 0, env.clone());
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    let (result, events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Ok(FullOutcome {
            prefix: Outcome::CacheHit { next_pc: 0x5EE1C },
            horizontal: None,
            vertical: None,
            return_pc: 0x5F128,
        })
    );
    assert!(!events.iter().any(|event| matches!(
        event,
        Event::VideoMode { .. }
            | Event::Gp1 {
                pc: 0x5F0CC | 0x5F0F8,
                ..
            }
    )));
    assert_eq!(env.bytes()[18], Some(7));
}

#[test]
fn new_mode_with_unchanged_screen_still_recomputes_ranges() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    queue_full(&mut backend, 0, 0x06C67267, 0x07040010);
    run_full(&mut owner, &mut env, &mut backend).0.unwrap();
    env.store_bits(0x100, 16, 1, 1).unwrap();

    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0);
    backend.gp1(0x5EE0C, 0x08000022);
    backend.video(0);
    backend.gp1(0x5F0CC, 0x06C67267);
    backend.gp1(0x5F0F8, 0x07040010);
    let (result, _) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Ok(FullOutcome {
            prefix: Outcome::Produced {
                next_pc: 0x5EE1C,
                origin: 0x05040000,
                mode: 0x08000022,
            },
            horizontal: Some(0x06C67267),
            vertical: Some(0x07040010),
            return_pc: 0x5F128,
        })
    );
}

#[test]
fn range_arithmetic_covers_zero_nonzero_negative_and_high_inputs() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (video, screen_x, screen_y, screen_width, screen_height, horizontal, vertical) in [
        (0, 2, 4, 128, 120, 0x06771271, 0x07023014),
        (0, -2, -20, -1, -1, 0x0627125D, 0x07004810),
        (0, 1000, 1000, 0, 0, 0x06CDACB2, 0x07040901),
        (1, 0, 0, 0, 0, 0x06C7B27B, 0x07040C13),
        (1, -1000, -100, 0, 0, 0x0623021C, 0x07027C13),
        (1, 1000, 1000, 0, 0, 0x06CBCC94, 0x0704C52F),
    ] {
        let mut owner = prefix();
        let mut env = env(512, 240);
        for (offset, value) in [
            (8, screen_x),
            (10, screen_y),
            (12, screen_width),
            (14, screen_height),
        ] {
            env.store_bits(0x100, offset, 2, value as u32).unwrap();
        }
        let mut backend = Fixture::default();
        queue_full(&mut backend, video, horizontal, vertical);
        let (result, _) = run_full(&mut owner, &mut env, &mut backend);
        assert_eq!(
            result,
            Ok(FullOutcome {
                prefix: Outcome::Produced {
                    next_pc: 0x5EE1C,
                    origin: 0x05040000,
                    mode: if video == 1 { 0x0800000A } else { 0x08000002 },
                },
                horizontal: Some(horizontal),
                vertical: Some(vertical),
                return_pc: 0x5F128,
            })
        );
    }
}

#[test]
fn vertical_clamps_include_ntsc_257_258_and_pal_303_304() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (video, screen_y, vertical) in [
        (0, 241, 0x07040901),
        (0, 242, 0x07040901),
        (1, 284, 0x0704C52F),
        (1, 285, 0x0704C52F),
    ] {
        let mut owner = prefix();
        let mut env = env(512, 240);
        env.store_bits(0x100, 10, 2, screen_y).unwrap();
        let horizontal = if video == 0 { 0x06C67267 } else { 0x06C7B27B };
        let mut backend = Fixture::default();
        queue_full(&mut backend, video, horizontal, vertical);
        let (result, _) = run_full(&mut owner, &mut env, &mut backend);
        assert_eq!(
            result.map(|outcome| outcome.vertical),
            Ok(Some(vertical)),
            "video {video}, screen_y {screen_y}"
        );
    }
}

#[test]
fn horizontal_failure_retains_prefix_and_old_cache_without_copy() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let old_cache = owner.cached().bytes();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0);
    backend.gp1(0x5EE0C, 0x08000002);
    backend.video(0);
    backend.gp1_error(0x5F0CC, 0x06C67267);
    let (result, events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x5F0CC,
            source: ()
        })
    );
    assert_eq!(owner.cached().bytes(), old_cache);
    assert_eq!(env.bytes()[18], Some(0));
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::CacheStore { .. }))
    );
    assert_eq!(
        owner.execute_full(&mut env, &mut Fixture::default(), |_| {}),
        Err(Error::Terminal)
    );
}

#[test]
fn suffix_unknown_screen_x_stops_at_range_compare_before_second_video() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let old_cache = owner.cached().bytes();
    let mut env = env(512, 240);
    let mut bytes = env.bytes();
    bytes[8] = None;
    env = DispEnv::from_bytes(bytes);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(0);
    backend.gp1(0x5EE0C, 0x08000002);
    let (result, events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::Access(AccessError::Missing {
            pc: 0x5EE28,
            offset: 8,
            width: 2,
        }))
    );
    assert_eq!(owner.cached().bytes(), old_cache);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::CacheStore { .. }))
    );
}

#[test]
fn unsupported_video_retains_video_store_and_stops_before_range_gp1() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = prefix();
    let old_cache = owner.cached().bytes();
    let mut env = env(512, 240);
    let mut backend = Fixture::default();
    backend.gp1(0x5ECB4, 0x05040000);
    backend.video(2);
    backend.gp1(0x5EE0C, 0x08000002);
    backend.video(2);
    let (result, events) = run_full(&mut owner, &mut env, &mut backend);
    assert_eq!(
        result,
        Err(Error::UnsupportedVideo {
            pc: 0x5EF3C,
            video: 2,
        })
    );
    assert_eq!(env.bytes()[18], Some(2));
    assert_eq!(owner.cached().bytes(), old_cache);
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::CacheStore { .. }))
    );
}

#[test]
fn resource_parser_requires_actual_gp1_address() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut bytes = source();
    bytes[0x74B88 - 0xF800] ^= 1;
    assert!(matches!(
        ModePrefix::from_us_gam(&bytes),
        Err(ResourceError::Pointer {
            address: 0x74B88,
            expected: 0x1F801814,
            ..
        })
    ));
}
