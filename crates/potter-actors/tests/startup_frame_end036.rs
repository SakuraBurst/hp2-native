#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::effect_nodes::Store;
use hp2_potter_actors::input::Thresholds;
use hp2_potter_actors::startup_frame_end::{
    ACCUMULATE_ADDRESS, ACCUMULATOR_ADDRESS, Call, MissingService, PAUSE_ADDRESS,
    PREVIOUS_COUNTER_ADDRESS, Report, Service, execute,
};
use hp2_potter_actors::value::Value;
use hp2_potter_actors::world::Engine;

const GAME_COUNTER_ADDRESS: u32 = 0x7FBF4;

fn engine() -> Engine {
    Engine {
        mapper: Default::default(),
        edges: Default::default(),
        camera_angles: [0; 2],
        camera_eye: [0; 3],
        camera_view: None,
        tick_counter: 0,
        word_7e45c: Value::Int(0),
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
        thresholds: Thresholds::from_calibration([0; 6]),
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
    }
}

fn fault(what: &str) -> ActorError {
    ActorError::Unsupported {
        what: what.into(),
        site: None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Event {
    Call(Call),
    Counter(u32),
    Store(Store),
}

struct Mock {
    counters: VecDeque<Result<u32, ActorError>>,
    fail_call: Option<Call>,
    call_hook: Option<fn(&mut Engine, Call)>,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Mock {
    fn new(counters: impl IntoIterator<Item = Result<u32, ActorError>>) -> Self {
        Self {
            counters: counters.into_iter().collect(),
            fail_call: None,
            call_hook: None,
            events: Rc::new(RefCell::new(Vec::new())),
        }
    }

    fn values(counters: impl IntoIterator<Item = u32>) -> Self {
        Self::new(counters.into_iter().map(Ok))
    }

    fn events(&self) -> Vec<Event> {
        self.events.borrow().clone()
    }
}

impl Service for Mock {
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError> {
        self.events.borrow_mut().push(Event::Counter(pc));
        self.counters
            .pop_front()
            .unwrap_or_else(|| Err(fault("unexpected game counter read")))
    }

    fn call(&mut self, engine: &mut Engine, call: Call) -> Result<(), ActorError> {
        self.events.borrow_mut().push(Event::Call(call));
        if self.fail_call == Some(call) {
            return Err(fault("injected call failure"));
        }
        if let Some(hook) = self.call_hook {
            hook(engine, call);
        }
        Ok(())
    }
}

fn run(engine: &mut Engine, service: &mut Mock) -> (Result<Report, ActorError>, Vec<Store>) {
    let events = Rc::clone(&service.events);
    let mut stores = Vec::new();
    let result = execute(engine, service, |store| {
        stores.push(store);
        events.borrow_mut().push(Event::Store(store));
    });
    (result, stores)
}

fn store(pc: u32, address: u32, width: u8, value: u32) -> Store {
    Store {
        pc,
        address,
        width,
        value,
    }
}

fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn main_loop_entry_reads_live_counter_before_both_stores_and_preserves_failures() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    use hp2_potter_actors::startup_frame_end::{Owner, enter_main_loop};
    struct Entry {
        fail: Option<usize>,
        attempts: usize,
        stores: Vec<Store>,
    }
    impl Entry {
        fn next(&mut self) -> Result<(), ActorError> {
            let index = self.attempts;
            self.attempts += 1;
            if self.fail == Some(index) {
                Err(fault("entry fault"))
            } else {
                Ok(())
            }
        }
    }
    impl Owner for Entry {
        fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
            assert_eq!((pc, address, width), (0x100C4, GAME_COUNTER_ADDRESS, 4));
            assert_eq!(self.attempts, 0);
            self.next()?;
            Ok(0xFEDC_BA98)
        }
        fn write(
            &mut self,
            pc: u32,
            address: u32,
            width: u8,
            value: u32,
        ) -> Result<(), ActorError> {
            self.next()?;
            self.stores.push(store(pc, address, width, value));
            Ok(())
        }
        fn call(&mut self, _call: Call) -> Result<(), ActorError> {
            Err(fault("no entry service calls"))
        }
    }
    let expected = [
        store(0x100D0, ACCUMULATOR_ADDRESS, 4, 0x800),
        store(0x100D8, PREVIOUS_COUNTER_ADDRESS, 4, 0xFEDC_BA98),
    ];
    for fail in [Some(0), Some(1), Some(2), None] {
        let mut owner = Entry {
            fail,
            attempts: 0,
            stores: Vec::new(),
        };
        let result = enter_main_loop(&mut owner);
        if let Some(at) = fail {
            assert_eq!(result, Err(fault("entry fault")));
            assert_eq!(owner.attempts, at + 1);
            assert_eq!(owner.stores, expected[..at.saturating_sub(1)]);
        } else {
            assert_eq!(result, Ok(0xFEDC_BA98));
            assert_eq!(owner.stores, expected);
        }
    }
    let source = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x100C4, 0x8C63FBF4),
        (0x100C8, 0x24020800),
        (0x100D0, 0xAC22F1C8),
        (0x100D8, 0xAC23F278),
    ] {
        assert_eq!(raw_word(&source, pc), word, "{pc:05X}");
    }
}

fn assert_no_counter_or_typed_mirrors(engine: &Engine) {
    assert!(!engine.words.contains_key(&GAME_COUNTER_ADDRESS));
    assert!(!engine.words.contains_key(&ACCUMULATOR_ADDRESS));
    assert!(!engine.words.contains_key(&ACCUMULATE_ADDRESS));
}

#[test]
fn raw_frame_end_matches_immutable_us_gam() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x5A66C, 0x27BDFFE8),
        (0x5A670, 0xAFBF0010),
        (0x5A674, 0x0C017977),
        (0x5A678, 0x00002021),
        (0x5A67C, 0x0C0149A1),
        (0x5A680, 0x00000000),
        (0x5A684, 0x3C020008),
        (0x5A688, 0x8C42FBF4),
        (0x5A68C, 0x3C030008),
        (0x5A690, 0x8C63F278),
        (0x5A694, 0x2442FFFF),
        (0x5A698, 0x14620003),
        (0x5A69C, 0x00000000),
        (0x5A6A0, 0x0C0183AF),
        (0x5A6A4, 0x00002021),
        (0x5A6A8, 0x3C020008),
        (0x5A6AC, 0x8C42DBD0),
        (0x5A6B0, 0x00000000),
        (0x5A6B4, 0x1440001C),
        (0x5A6B8, 0x00000000),
        (0x5A6BC, 0x3C020008),
        (0x5A6C0, 0x8C42FBF4),
        (0x5A6C4, 0x3C030008),
        (0x5A6C8, 0x8C63F278),
        (0x5A6CC, 0x00000000),
        (0x5A6D0, 0x00431023),
        (0x5A6D4, 0x3C030008),
        (0x5A6D8, 0x9063E554),
        (0x5A6DC, 0x00000000),
        (0x5A6E0, 0x10600005),
        (0x5A6E4, 0x000221C0),
        (0x5A6E8, 0x3C020008),
        (0x5A6EC, 0x8C42F1C8),
        (0x5A6F0, 0x080169BF),
        (0x5A6F4, 0x00441021),
        (0x5A6F8, 0x24020100),
        (0x5A6FC, 0x3C010008),
        (0x5A700, 0xAC22F1C8),
        (0x5A704, 0x28820101),
        (0x5A708, 0x14400005),
        (0x5A70C, 0x24020001),
        (0x5A710, 0x3C010008),
        (0x5A714, 0xA022E554),
        (0x5A718, 0x080169CA),
        (0x5A71C, 0x00000000),
        (0x5A720, 0x3C010008),
        (0x5A724, 0xA020E554),
        (0x5A728, 0x3C020008),
        (0x5A72C, 0x8C42F1C8),
        (0x5A730, 0x00000000),
        (0x5A734, 0x2C420201),
        (0x5A738, 0x14400003),
        (0x5A73C, 0x24020200),
        (0x5A740, 0x3C010008),
        (0x5A744, 0xAC22F1C8),
        (0x5A748, 0x3C020008),
        (0x5A74C, 0x8C42FBF4),
        (0x5A750, 0x3C010008),
        (0x5A754, 0xAC22F278),
        (0x5A758, 0x0C01831F),
        (0x5A75C, 0x24040003),
        (0x5A760, 0x0C00451D),
        (0x5A764, 0x00000000),
        (0x5A768, 0x0C0050A7),
        (0x5A76C, 0x00000000),
        (0x5A770, 0x0C01831F),
        (0x5A774, 0x00002021),
        (0x5A778, 0x8FBF0010),
        (0x5A77C, 0x00000000),
        (0x5A780, 0x03E00008),
        (0x5A784, 0x27BD0018),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "PC {pc:08X}");
    }
}

#[test]
fn zero_one_two_three_and_overflow_deltas_follow_source_order() {
    for (
        previous,
        current,
        old_accumulator,
        expected_accumulator,
        expected_flag,
        expected_cap,
        waits,
    ) in [
        (100, 100, 0x140, 0x140, false, None, false),
        (100, 101, 0x40, 0x0C0, false, None, true),
        (100, 102, 0x40, 0x140, false, None, false),
        (100, 103, 0x40, 0x1C0, true, None, false),
        (0, u32::MAX, 0x40, 0xFFFF_FFC0, false, Some(0x200), false),
    ] {
        let mut engine = engine();
        engine.words.insert(PREVIOUS_COUNTER_ADDRESS, previous);
        engine.words.insert(PAUSE_ADDRESS, 0);
        engine.accumulator = old_accumulator;
        engine.accumulate = true;
        let mut service = Mock::values([current, current, current]);
        let (result, stores) = run(&mut engine, &mut service);
        let report = result.unwrap();
        let elapsed = current.wrapping_sub(previous).wrapping_shl(7);
        assert_eq!(
            report,
            Report {
                counter_after_sound: current,
                waited_for_vsync: waits,
                elapsed: Some(elapsed),
                accumulator_store: Some(expected_accumulator),
                accumulate_store: Some(expected_flag),
                accumulator_cap_store: expected_cap,
                previous_counter_store: current,
            }
        );
        let mut expected_stores = vec![
            store(0x5A700, ACCUMULATOR_ADDRESS, 4, expected_accumulator),
            store(
                if expected_flag { 0x5A714 } else { 0x5A724 },
                ACCUMULATE_ADDRESS,
                1,
                u32::from(expected_flag),
            ),
        ];
        if let Some(cap) = expected_cap {
            expected_stores.push(store(0x5A744, ACCUMULATOR_ADDRESS, 4, cap));
        }
        expected_stores.push(store(0x5A754, PREVIOUS_COUNTER_ADDRESS, 4, current));
        assert_eq!(stores, expected_stores);
        assert_eq!(
            engine.accumulator,
            expected_cap.unwrap_or(expected_accumulator)
        );
        assert_eq!(engine.accumulate, expected_flag);
        assert_eq!(engine.word(PREVIOUS_COUNTER_ADDRESS), Ok(current));
        assert_no_counter_or_typed_mirrors(&engine);

        let mut expected_events = vec![
            Event::Call(Call::DrawSync0),
            Event::Call(Call::SoundTick52684),
            Event::Counter(0x5A688),
        ];
        if waits {
            expected_events.push(Event::Call(Call::VSync0));
        }
        expected_events.push(Event::Counter(0x5A6C0));
        expected_events.extend(stores.iter().copied().map(Event::Store));
        let final_store = expected_events.pop().unwrap();
        expected_events.push(Event::Counter(0x5A74C));
        expected_events.push(final_store);
        expected_events.extend([
            Event::Call(Call::SdkMode3),
            Event::Call(Call::Present11474),
            Event::Call(Call::DrawUpload1429C),
            Event::Call(Call::SdkMode0),
        ]);
        assert_eq!(service.events(), expected_events);
    }
}

#[test]
fn false_accumulate_byte_resets_to_one_tick_before_signed_flag_update() {
    let mut engine = engine();
    engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 20);
    engine.words.insert(PAUSE_ADDRESS, 0);
    engine.accumulator = 0x333;
    engine.accumulate = false;
    let mut service = Mock::values([23, 23, 23]);
    let (result, stores) = run(&mut engine, &mut service);
    assert_eq!(result.unwrap().accumulator_store, Some(0x100));
    assert_eq!(engine.accumulator, 0x100);
    assert!(engine.accumulate);
    assert_eq!(
        stores,
        [
            store(0x5A700, ACCUMULATOR_ADDRESS, 4, 0x100),
            store(0x5A714, ACCUMULATE_ADDRESS, 1, 1),
            store(0x5A754, PREVIOUS_COUNTER_ADDRESS, 4, 23),
        ]
    );
}

#[test]
fn signed_negative_elapsed_clears_flag_but_unsigned_cap_still_applies() {
    let mut engine = engine();
    engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 2);
    engine.words.insert(PAUSE_ADDRESS, 0);
    engine.accumulator = 0;
    engine.accumulate = true;
    let mut service = Mock::values([1, 1, 1]);
    let (result, stores) = run(&mut engine, &mut service);
    let report = result.unwrap();
    assert_eq!(report.elapsed, Some(0xFFFF_FF80));
    assert_eq!(report.accumulate_store, Some(false));
    assert_eq!(report.accumulator_cap_store, Some(0x200));
    assert!(!engine.accumulate);
    assert_eq!(engine.accumulator, 0x200);
    assert_eq!(stores[1], store(0x5A724, ACCUMULATE_ADDRESS, 1, 0));
}

#[test]
fn paused_path_skips_elapsed_and_flag_but_still_caps_and_presents() {
    let mut engine = engine();
    engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 80);
    engine.words.insert(PAUSE_ADDRESS, 1);
    engine.accumulator = 0x300;
    engine.accumulate = true;
    let mut service = Mock::values([80, 85]);
    let (result, stores) = run(&mut engine, &mut service);
    assert_eq!(
        result.unwrap(),
        Report {
            counter_after_sound: 80,
            waited_for_vsync: false,
            elapsed: None,
            accumulator_store: None,
            accumulate_store: None,
            accumulator_cap_store: Some(0x200),
            previous_counter_store: 85,
        }
    );
    assert_eq!(engine.accumulator, 0x200);
    assert!(engine.accumulate);
    assert_eq!(
        stores,
        [
            store(0x5A744, ACCUMULATOR_ADDRESS, 4, 0x200),
            store(0x5A754, PREVIOUS_COUNTER_ADDRESS, 4, 85),
        ]
    );
    assert_eq!(
        service.events(),
        [
            Event::Call(Call::DrawSync0),
            Event::Call(Call::SoundTick52684),
            Event::Counter(0x5A688),
            Event::Store(stores[0]),
            Event::Counter(0x5A74C),
            Event::Store(stores[1]),
            Event::Call(Call::SdkMode3),
            Event::Call(Call::Present11474),
            Event::Call(Call::DrawUpload1429C),
            Event::Call(Call::SdkMode0),
        ]
    );
}

#[test]
fn conditional_wait_uses_later_dynamic_counter_values_not_a_snapshot() {
    let mut engine = engine();
    engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 40);
    engine.words.insert(PAUSE_ADDRESS, 0);
    engine.accumulator = 0x20;
    engine.accumulate = true;
    let mut service = Mock::values([41, 47, 50]);
    let (result, _) = run(&mut engine, &mut service);
    let report = result.unwrap();
    assert!(report.waited_for_vsync);
    assert_eq!(report.counter_after_sound, 41);
    assert_eq!(report.elapsed, Some(0x380));
    assert_eq!(report.accumulator_store, Some(0x3A0));
    assert_eq!(report.accumulator_cap_store, Some(0x200));
    assert_eq!(report.previous_counter_store, 50);
    assert_eq!(engine.word(PREVIOUS_COUNTER_ADDRESS), Ok(50));
    assert_eq!(
        service
            .events()
            .iter()
            .filter(|event| matches!(event, Event::Counter(_)))
            .cloned()
            .collect::<Vec<_>>(),
        [
            Event::Counter(0x5A688),
            Event::Counter(0x5A6C0),
            Event::Counter(0x5A74C),
        ]
    );
    assert!(service.events().contains(&Event::Call(Call::VSync0)));
}

#[test]
fn missing_service_is_a_typed_error_before_any_counter_or_store() {
    let mut engine = engine();
    engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 0);
    engine.words.insert(PAUSE_ADDRESS, 0);
    let before = engine.clone();
    let mut stores = Vec::new();
    let result = execute(&mut engine, &mut MissingService, |store| stores.push(store));
    assert_eq!(
        result.unwrap_err(),
        fault("startup frame end service DrawSync0 at 0x5a674")
    );
    assert!(stores.is_empty());
    assert_eq!(engine, before);
}

#[test]
fn every_call_failure_preserves_exact_prefix_and_stops_future_effects() {
    for (failing, previous) in [
        (Call::DrawSync0, 9),
        (Call::SoundTick52684, 9),
        (Call::VSync0, 9),
        (Call::SdkMode3, 10),
        (Call::Present11474, 10),
        (Call::DrawUpload1429C, 10),
        (Call::SdkMode0, 10),
    ] {
        let mut engine = engine();
        engine.words.insert(PREVIOUS_COUNTER_ADDRESS, previous);
        engine.words.insert(PAUSE_ADDRESS, 0);
        engine.accumulator = 0x40;
        engine.accumulate = true;
        let before = engine.clone();
        let mut service = Mock::values([10, 10, 10]);
        service.fail_call = Some(failing);
        let (result, stores) = run(&mut engine, &mut service);
        assert_eq!(
            result.unwrap_err(),
            fault("injected call failure"),
            "{failing:?}"
        );
        let all_calls = [
            Call::DrawSync0,
            Call::SoundTick52684,
            Call::VSync0,
            Call::SdkMode3,
            Call::Present11474,
            Call::DrawUpload1429C,
            Call::SdkMode0,
        ];
        let position = all_calls.iter().position(|call| *call == failing).unwrap();
        let source_prefix: Vec<Call> = if previous == 9 {
            all_calls[..=position].to_vec()
        } else {
            all_calls[..=position]
                .iter()
                .copied()
                .filter(|call| *call != Call::VSync0)
                .collect()
        };
        let actual_calls: Vec<Call> = service
            .events()
            .iter()
            .filter_map(|event| match event {
                Event::Call(call) => Some(*call),
                _ => None,
            })
            .collect();
        assert_eq!(actual_calls, source_prefix);
        if matches!(
            failing,
            Call::DrawSync0 | Call::SoundTick52684 | Call::VSync0
        ) {
            assert!(stores.is_empty());
            assert_eq!(engine, before);
        } else {
            assert_eq!(
                stores,
                [
                    store(0x5A700, ACCUMULATOR_ADDRESS, 4, 0x40),
                    store(0x5A724, ACCUMULATE_ADDRESS, 1, 0),
                    store(0x5A754, PREVIOUS_COUNTER_ADDRESS, 4, 10),
                ]
            );
            assert_eq!(engine.word(PREVIOUS_COUNTER_ADDRESS), Ok(10));
        }
    }
}

#[test]
fn every_counter_read_failure_stops_at_its_source_position() {
    let mut first_engine = engine();
    first_engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 10);
    first_engine.words.insert(PAUSE_ADDRESS, 0);
    let before = first_engine.clone();
    let mut first = Mock::new([Err(fault("first counter failure"))]);
    let (result, stores) = run(&mut first_engine, &mut first);
    assert_eq!(result.unwrap_err(), fault("first counter failure"));
    assert!(stores.is_empty());
    assert_eq!(first_engine, before);
    assert_eq!(
        first.events(),
        [
            Event::Call(Call::DrawSync0),
            Event::Call(Call::SoundTick52684),
            Event::Counter(0x5A688),
        ]
    );

    let mut second_engine = engine();
    second_engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 10);
    second_engine.words.insert(PAUSE_ADDRESS, 0);
    let before = second_engine.clone();
    let mut second = Mock::new([Ok(10), Err(fault("second counter failure"))]);
    let (result, stores) = run(&mut second_engine, &mut second);
    assert_eq!(result.unwrap_err(), fault("second counter failure"));
    assert!(stores.is_empty());
    assert_eq!(second_engine, before);
    assert_eq!(
        second.events(),
        [
            Event::Call(Call::DrawSync0),
            Event::Call(Call::SoundTick52684),
            Event::Counter(0x5A688),
            Event::Counter(0x5A6C0),
        ]
    );

    let mut final_engine = engine();
    final_engine.words.insert(PREVIOUS_COUNTER_ADDRESS, 10);
    final_engine.words.insert(PAUSE_ADDRESS, 0);
    final_engine.accumulator = 0x40;
    final_engine.accumulate = true;
    let mut final_read = Mock::new([Ok(10), Ok(10), Err(fault("final counter failure"))]);
    let (result, stores) = run(&mut final_engine, &mut final_read);
    assert_eq!(result.unwrap_err(), fault("final counter failure"));
    assert_eq!(
        stores,
        [
            store(0x5A700, ACCUMULATOR_ADDRESS, 4, 0x40),
            store(0x5A724, ACCUMULATE_ADDRESS, 1, 0),
        ]
    );
    assert_eq!(final_engine.word(PREVIOUS_COUNTER_ADDRESS), Ok(10));
    assert!(
        !final_read
            .events()
            .iter()
            .any(|event| matches!(event, Event::Call(Call::SdkMode3)))
    );
}

#[test]
fn missing_previous_pause_and_reread_previous_preserve_only_completed_calls() {
    let mut missing_previous = engine();
    missing_previous.words.insert(PAUSE_ADDRESS, 0);
    let before = missing_previous.clone();
    let mut service = Mock::values([10]);
    let (result, stores) = run(&mut missing_previous, &mut service);
    assert_eq!(
        result.unwrap_err(),
        fault("engine word 0x7f278 not in the continuation")
    );
    assert!(stores.is_empty());
    assert_eq!(missing_previous, before);

    fn remove_previous_on_vsync(engine: &mut Engine, call: Call) {
        if call == Call::VSync0 {
            engine.words.remove(&PREVIOUS_COUNTER_ADDRESS);
        }
    }
    let mut reread = engine();
    reread.words.insert(PREVIOUS_COUNTER_ADDRESS, 9);
    reread.words.insert(PAUSE_ADDRESS, 0);
    let mut service = Mock::values([10, 11]);
    service.call_hook = Some(remove_previous_on_vsync);
    let (result, stores) = run(&mut reread, &mut service);
    assert_eq!(
        result.unwrap_err(),
        fault("engine word 0x7f278 not in the continuation")
    );
    assert!(stores.is_empty());
    assert_eq!(
        service.events(),
        [
            Event::Call(Call::DrawSync0),
            Event::Call(Call::SoundTick52684),
            Event::Counter(0x5A688),
            Event::Call(Call::VSync0),
            Event::Counter(0x5A6C0),
        ]
    );

    let mut missing_pause = engine();
    missing_pause.words.insert(PREVIOUS_COUNTER_ADDRESS, 10);
    let before = missing_pause.clone();
    let mut service = Mock::values([10]);
    let (result, stores) = run(&mut missing_pause, &mut service);
    assert_eq!(
        result.unwrap_err(),
        fault("engine word 0x7dbd0 not in the continuation")
    );
    assert!(stores.is_empty());
    assert_eq!(missing_pause, before);
}
