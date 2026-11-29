use std::collections::VecDeque;

use hp2_potter_actors::sound_sdk_vsync::{
    Backend, COUNTER, Error, Event, Limits, ResourceError, State,
};

const GPU: u32 = 0x1F801814;
const TIMER: u32 = 0x1F801110;
const LIMITS: Limits = Limits {
    timer_pairs: 4,
    parity_reads: 4,
    counter_reads: 32769,
};

#[derive(Debug, PartialEq, Eq)]
enum Operation {
    Read(u32, u32, Result<u32, ()>),
    Service(u32, Result<(), ()>),
}
#[derive(Default)]
struct Fixture {
    operations: VecDeque<Operation>,
    masks: Vec<(u32, u32)>,
}
impl Fixture {
    fn read(&mut self, pc: u32, address: u32, value: u32) {
        self.operations
            .push_back(Operation::Read(pc, address, Ok(value)));
    }
    fn service(&mut self, pc: u32) {
        self.operations.push_back(Operation::Service(pc, Ok(())));
    }
    fn initial(&mut self, status: u32, timer: u32) {
        self.read(0x60EDC, GPU, status);
        self.read(0x60EE0, TIMER, timer);
        self.read(0x60EF0, TIMER, timer);
    }
    fn complete(&mut self, counter: u32, timer: u32) {
        self.read(0x60FE4, COUNTER, counter);
        self.read(0x60FF8, TIMER, timer);
        self.read(0x6100C, TIMER, timer);
    }
    fn timeout(&mut self) {
        for pc in [0x61080, 0x61088, 0x61094] {
            self.service(pc);
        }
    }
    fn check_service(&mut self, pc: u32) -> Result<(), ()> {
        match self.operations.pop_front() {
            Some(Operation::Service(expected, result)) => {
                assert_eq!(pc, expected);
                result
            }
            actual => panic!("unexpected service {pc:X}, next {actual:?}"),
        }
    }
}
impl Backend for Fixture {
    type Error = ();
    fn wait_progress(
        &mut self,
        _: hp2_potter_actors::sound_sdk_vsync::WaitPoint,
    ) -> Result<(), ()> {
        // This fixture supplies a read stream explicitly; it does not claim native timing.
        Ok(())
    }

    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, ()> {
        match self.operations.pop_front() {
            Some(Operation::Read(expected, expected_address, result)) => {
                assert_eq!((pc, address), (expected, expected_address));
                result
            }
            actual => panic!("unexpected read {pc:X}/{address:X}, next {actual:?}"),
        }
    }
    fn read_word_masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ()> {
        self.masks.push((pc, mask));
        self.read_word(pc, address).map(|value| value & mask)
    }
    fn diagnostic_6b3f0(&mut self, pc: u32, format: u32) -> Result<(), ()> {
        assert_eq!(format, 0x7BE08);
        self.check_service(pc)
    }
    fn change_clear_pad_679b8(&mut self, pc: u32, value: u32) -> Result<(), ()> {
        assert_eq!(value, 0);
        self.check_service(pc)
    }
    fn change_clear_rcnt_679c8(&mut self, pc: u32, counter: u32, value: u32) -> Result<(), ()> {
        assert_eq!((counter, value), (3, 0));
        self.check_service(pc)
    }
}
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn state(timer: u32, counter: u32) -> State {
    let mut bytes = source();
    bytes[0x74C04 - 0xF800..0x74C08 - 0xF800].copy_from_slice(&timer.to_le_bytes());
    bytes[0x74C08 - 0xF800..0x74C0C - 0xF800].copy_from_slice(&counter.to_le_bytes());
    State::from_us_gam(&bytes).unwrap()
}

#[test]
fn resource_initialization_requires_the_actual_device_pointers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut bytes = source();
    let owner = State::from_us_gam(&bytes).unwrap();
    assert_eq!((owner.previous_timer(), owner.previous_counter()), (0, 0));
    assert_eq!(
        State::from_us_gam(&[]).unwrap_err(),
        ResourceError::Truncated
    );
    bytes[0x74C00 - 0xF800] ^= 8;
    assert!(matches!(
        State::from_us_gam(&bytes),
        Err(ResourceError::Pointer {
            address: 0x74C00,
            ..
        })
    ));
}

#[test]
fn negative_and_one_keep_the_original_early_reads_and_never_store() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (argument, expected) in [(u32::MAX, 0xFFFF1234), (1, 3)] {
        let mut owner = state(0xFFFF, 77);
        let mut backend = Fixture::default();
        backend.initial(0, 2);
        if argument == u32::MAX {
            backend.read(0x60F20, COUNTER, 0xFFFF1234);
        }
        let mut events = Vec::new();
        assert_eq!(
            owner.vsync(argument, &mut backend, LIMITS, |e| events.push(e)),
            Ok(expected)
        );
        assert!(backend.operations.is_empty());
        assert_eq!(backend.masks.first(), Some(&(0x60EDC, 0)));
        assert!(matches!(
            events.get(2),
            Some(Event::Read {
                pc: 0x60EDC,
                mask: 0,
                value: 0,
                ..
            })
        ));
        assert_eq!(
            (owner.previous_timer(), owner.previous_counter()),
            (0xFFFF, 77)
        );
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, Event::Store { .. } | Event::Wait { .. }))
        );
    }
}

#[test]
fn waits_use_the_second_gpu_status_and_retain_each_stable_timer_attempt_store() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(2, 0);
    let mut backend = Fixture::default();
    backend.read(0x60EDC, GPU, 0x80000000); // No interlace; this value is overwritten.
    for (pc, value) in [(0x60EE0, 5), (0x60EF0, 6), (0x60EE0, 7), (0x60EF0, 7)] {
        backend.read(pc, TIMER, value);
    }
    backend.read(0x61044, COUNTER, 0);
    backend.read(0x60F80, GPU, 0x00400000);
    backend.read(0x60F88, COUNTER, 2);
    backend.read(0x61044, COUNTER, 2);
    backend.read(0x610A8, COUNTER, 3);
    backend.read(0x60FB4, GPU, 0x00400000);
    backend.read(0x60FC8, GPU, 0x80400000);
    backend.read(0x60FE4, COUNTER, 3);
    for (pc, value) in [(0x60FF8, 12), (0x6100C, 13), (0x60FF8, 14), (0x6100C, 14)] {
        backend.read(pc, TIMER, value);
    }
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(0, &mut backend, LIMITS, |e| events.push(e)),
        Ok(5)
    );
    assert!(backend.operations.is_empty());
    let stores: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Store {
                pc,
                address,
                before,
                after,
            } => Some((*pc, *address, *before, *after)),
            _ => None,
        })
        .collect();
    assert_eq!(
        stores,
        [
            (0x60FF4, 0x74C08, 0, 3),
            (0x61000, 0x74C04, 2, 12),
            (0x61000, 0x74C04, 12, 14)
        ]
    );
}

#[test]
fn signed_targets_wrap_without_unsigned_extra_waits() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(0, 0x7FFFFFFF);
    let mut backend = Fixture::default();
    backend.initial(0x400000, 4);
    backend.read(0x61044, COUNTER, 0); // Signed zero already exceeds target 80000000.
    backend.read(0x60F80, GPU, 0); // Entry interlace must not cause parity reads.
    backend.read(0x60F88, COUNTER, 0x7FFFFFFF);
    backend.read(0x61044, COUNTER, 0);
    backend.complete(1, 8);
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(2, &mut backend, LIMITS, |e| events.push(e)),
        Ok(4)
    );
    assert!(backend.operations.is_empty());
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                Event::Wait {
                    target: 0x80000000,
                    timed_out: false,
                    ..
                }
            ))
            .count(),
        2
    );
}

#[test]
fn original_timeout_services_continue_after_exactly_32768_later_reads() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(0, 1);
    let mut backend = Fixture::default();
    backend.initial(0, 4);
    backend.read(0x61044, COUNTER, 0); // mode zero times out without a later read.
    backend.timeout();
    backend.read(0x60F80, GPU, 0);
    backend.read(0x60F88, COUNTER, 0);
    backend.read(0x61044, COUNTER, 0);
    for _ in 0..32768 {
        backend.read(0x610A8, COUNTER, 0);
    }
    backend.timeout();
    backend.complete(0, 8);
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(0, &mut backend, LIMITS, |e| events.push(e)),
        Ok(4)
    );
    assert!(backend.operations.is_empty());
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Read { pc: 0x610A8, .. }))
            .count(),
        32768
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(
                e,
                Event::Wait {
                    timed_out: true,
                    ..
                }
            ))
            .count(),
        2
    );
    assert!(!owner.is_terminal());
}

#[test]
fn failed_final_timer_read_retains_both_global_stores_and_blocks_retry() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(1, 0);
    let mut backend = Fixture::default();
    backend.initial(0, 4);
    backend.read(0x61044, COUNTER, 0);
    backend.read(0x60F80, GPU, 0);
    backend.read(0x60F88, COUNTER, 0);
    backend.read(0x61044, COUNTER, 1);
    backend.read(0x60FE4, COUNTER, 1);
    backend.read(0x60FF8, TIMER, 9);
    backend
        .operations
        .push_back(Operation::Read(0x6100C, TIMER, Err(())));
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(0, &mut backend, LIMITS, |e| events.push(e)),
        Err(Error::Backend {
            pc: 0x6100C,
            source: ()
        })
    );
    assert_eq!((owner.previous_timer(), owner.previous_counter()), (9, 1));
    let len = events.len();
    assert_eq!(
        owner.vsync(0, &mut backend, LIMITS, |e| events.push(e)),
        Err(Error::Terminal)
    );
    assert_eq!(events.len(), len);
}

#[test]
fn execution_limit_is_not_a_timeout_or_counter_advance() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(0, 0);
    let mut backend = Fixture::default();
    backend.initial(0, 4);
    backend.read(0x61044, COUNTER, 0);
    backend.read(0x60F80, GPU, 0);
    backend.read(0x60F88, COUNTER, 0);
    backend.read(0x61044, COUNTER, 0);
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(
            0,
            &mut backend,
            Limits {
                counter_reads: 1,
                ..LIMITS
            },
            |e| events.push(e)
        ),
        Err(Error::Limit { pc: 0x610A8 })
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Service { .. } | Event::Store { .. }))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, Event::Wait { .. }))
            .count(),
        1
    );
}

#[test]
fn timeout_service_failure_stops_before_later_services_or_caller_return() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut owner = state(0, 1);
    let mut backend = Fixture::default();
    backend.initial(0, 4);
    backend.read(0x61044, COUNTER, 0);
    backend.service(0x61080);
    backend
        .operations
        .push_back(Operation::Service(0x61088, Err(())));
    let mut events = Vec::new();
    assert_eq!(
        owner.vsync(0, &mut backend, LIMITS, |e| events.push(e)),
        Err(Error::Backend {
            pc: 0x61088,
            source: ()
        })
    );
    assert_eq!(events.last(), Some(&Event::Service { pc: 0x61080 }));
}
