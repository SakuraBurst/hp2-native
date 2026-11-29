//! Source-ordered wrapper tests with explicitly supplied command/sync component outcomes.
use hp2_potter_actors::sound_sdk_cd::{
    Backend, Command, Error, Event, Parameters, Response, SdkCd,
};
use std::collections::VecDeque;
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn sdk() -> SdkCd {
    SdkCd::from_us_gam(&source()).unwrap()
}
#[test]
fn ack_wrapper_waits_for_ack_only_restores_callbacks_and_uses_four_source_attempts() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (results, expected) in [(vec![Ok(0)], 1), (vec![Ok(1); 4], 0)] {
        let mut sdk = sdk();
        let mut calls = Calls::new(results);
        let mut events = Vec::new();
        sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
        let mut bytes = [None; 8];
        assert_eq!(
            sdk.command_626bc(
                0x109,
                None,
                Some(Response {
                    address: 0xA0000,
                    bytes: &mut bytes
                }),
                &mut calls,
                &mut |e| events.push(e)
            )
            .unwrap(),
            expected
        );
        assert_eq!(calls.syncs, 0);
        assert!(
            calls
                .commands
                .iter()
                .all(|c| *c == (9, 0, 0x4CE14, None, Some(0xA0000)))
        );
        assert_eq!(calls.commands.len(), if expected == 1 { 1 } else { 4 });
        assert_eq!(bytes[0], Some(9));
        assert_eq!(sdk.read(0, 0x7562C, 4).unwrap(), 0x4CE14);
        assert!(events.iter().all(|e| match e {
            Event::Store(s) => [0x62720, 0x6278C, 0x627BC].contains(&s.pc),
            Event::Command { pc, .. } => *pc == 0x6279C,
            _ => false,
        }));
    }
    let mut sdk = sdk();
    let mut calls = Calls::new([Err("actual command failure")]);
    sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
    let error = sdk
        .command_626bc(9, None, None, &mut calls, &mut |_| {})
        .unwrap_err();
    assert_eq!(
        error,
        Error::Backend {
            pc: 0x6279C,
            error: "actual command failure"
        }
    );
    assert_eq!(calls.commands.len(), 1);
}
type CommandOffer = (u32, u32, u32, Option<u32>, Option<u32>);
struct Calls {
    results: VecDeque<Result<u32, &'static str>>,
    sync: u32,
    commands: Vec<CommandOffer>,
    syncs: usize,
    change_callback: Option<u32>,
}
impl Calls {
    fn new(results: impl IntoIterator<Item = Result<u32, &'static str>>) -> Self {
        Self {
            results: results.into_iter().collect(),
            sync: 2,
            commands: Vec::new(),
            syncs: 0,
            change_callback: None,
        }
    }
}
impl Backend for Calls {
    type Error = &'static str;
    fn command_684d0(
        &mut self,
        sdk: &mut SdkCd,
        mut call: Command<'_>,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        self.commands.push((
            call.command,
            call.asynchronous,
            sdk.read(0, 0x7562C, 4).unwrap(),
            call.parameters.map(|p| p.address()),
            call.response.as_ref().map(|r| r.address),
        ));
        if let Some(callback) = self.change_callback {
            sdk.callback_60b44(callback, observe).unwrap();
        }
        if call.command == 0xE {
            // Explicit component implementation of the real 685E8 mode store; hardware is not claimed.
            let parameters = call.parameters.ok_or("missing command parameters")?;
            sdk.store(
                0x685E8,
                0x75648,
                1,
                u32::from(parameters.byte(0).flatten().ok_or("short parameters")?),
                observe,
            )
            .unwrap();
        }
        if let Some(response) = call.response.as_mut() {
            response.bytes[0] = Some(call.command as u8);
        }
        self.results.pop_front().expect("explicit command result")
    }
    fn sync_67f88(
        &mut self,
        _: &mut SdkCd,
        mode: u32,
        response: Option<Response<'_>>,
        _: &mut dyn FnMut(Event),
    ) -> Result<u32, Self::Error> {
        assert_eq!(mode, 0);
        self.syncs += 1;
        if let Some(response) = response {
            response.bytes[0] = Some(0xCC);
        }
        Ok(self.sync)
    }
}
#[test]
fn resource_and_unconditional_callback_delay_stores_preserve_neighbors() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    let source = source();
    assert_eq!(
        sdk.mode_659dc().unwrap(),
        u32::from(source[0x75648 - 0xF800])
    );
    let before = sdk.bytes().to_vec();
    let mut events = Vec::new();
    assert_eq!(sdk.callback_60b44(0, &mut |e| events.push(e)).unwrap(), 0);
    assert_eq!(
        sdk.callback_60ddc(0x4CDB0, &mut |e| events.push(e))
            .unwrap(),
        0
    );
    assert_eq!(events.len(), 2);
    assert!(matches!(events[0], Event::Store(s) if s.pc == 0x60B54 && s.address == 0x7562C));
    assert!(matches!(events[1], Event::Store(s) if s.pc == 0x60DEC && s.address == 0x75630));
    assert_eq!(&sdk.bytes()[8..], &before[8..]);
    assert!(SdkCd::from_us_gam(&source[..0x400]).is_err());
    assert!(sdk.read(123, 0x7562D, 4).is_err());
    assert!(sdk.store(123, 0x75928, 1, 0, &mut |_| {}).is_err());
}
#[test]
fn blocking_setmode_restores_callback_before_command_and_uses_actual_sync_result() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (sync, returned) in [(0, 0), (1, 0), (2, 1), (3, 0), (u32::MAX, 0)] {
        let mut sdk = sdk();
        sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
        let mut calls = Calls::new([Ok(0)]);
        calls.sync = sync;
        let mut bytes = [None; 4];
        let mut events = Vec::new();
        let result = sdk
            .command_6292c(
                0x10E,
                Some(Parameters::Known {
                    address: 0x807FF000,
                    bytes: &[0xA0, 0, 0, 0],
                }),
                Some(Response {
                    address: 0x100000,
                    bytes: &mut bytes,
                }),
                &mut calls,
                &mut |e| events.push(e),
            )
            .unwrap();
        assert_eq!(result, returned);
        assert_eq!(
            calls.commands,
            [(14, 0, 0x4CE14, Some(0x807FF000), Some(0x100000))]
        );
        assert_eq!(calls.syncs, 1);
        assert_eq!(bytes, [Some(0xCC), None, None, None]);
        assert_eq!(sdk.mode_659dc().unwrap(), 0xA0);
        let stores: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                Event::Store(s) => Some(s.pc),
                _ => None,
            })
            .collect();
        assert_eq!(stores, [0x62994, 0x629F4, 0x685E8]);
    }
}
#[test]
fn status_and_location_gates_then_async_command_use_the_same_sdk_callback_owner() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    sdk.store(0, 0x75638, 1, 0x10, &mut |_| {}).unwrap();
    sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
    let mut calls = Calls::new([Ok(9), Ok(0), Ok(0)]);
    let result = sdk
        .command_627f8(
            6,
            Some(Parameters::Known {
                address: 0x9586C,
                bytes: &[1, 2, 3, 0],
            }),
            &mut calls,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(result, 1);
    assert_eq!(calls.syncs, 0);
    assert_eq!(
        calls.commands,
        [
            (1, 0, 0, None, None),
            (2, 0, 0, Some(0x9586C), None),
            (6, 1, 0x4CE14, Some(0x9586C), None)
        ]
    );
    // Command one skips the status probe; null parameters skip the lookup-dependent location call.
    let mut calls = Calls::new([Ok(0)]);
    assert_eq!(
        sdk.command_627f8(1, None, &mut calls, &mut |_| {}).unwrap(),
        1
    );
    assert_eq!(calls.commands.len(), 1);
}
#[test]
fn four_failed_location_attempts_restore_original_callback_without_final_command() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for blocking in [false, true] {
        let mut sdk = sdk();
        sdk.callback_60b44(0x12345678, &mut |_| {}).unwrap();
        let mut calls = Calls::new([Ok(1), Ok(2), Ok(u32::MAX), Ok(1)]);
        calls.change_callback = Some(0x87654321);
        let p = Some(Parameters::Known {
            address: 0x100000,
            bytes: &[0; 4],
        });
        let mut events = Vec::new();
        let result = if blocking {
            sdk.command_6292c(6, p, None, &mut calls, &mut |e| events.push(e))
        } else {
            sdk.command_627f8(6, p, &mut calls, &mut |e| events.push(e))
        }
        .unwrap();
        assert_eq!(result, 0);
        assert_eq!(calls.commands.len(), 4);
        assert_eq!(calls.syncs, 0);
        assert!(
            calls
                .commands
                .iter()
                .all(|c| c.0 == 2 && c.1 == 0 && c.2 == 0)
        );
        assert_eq!(sdk.read(0, 0x7562C, 4).unwrap(), 0x12345678);
        assert!(
            matches!(events.last(), Some(Event::Store(s)) if s.pc == if blocking {0x62A24} else {0x628F0})
        );
    }
}
#[test]
fn typed_command_failure_keeps_prefix_instead_of_fabricating_an_ordinary_retry() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
    let mut calls = Calls::new([Err("physical command failed")]);
    let mut events = Vec::new();
    let result = sdk.command_6292c(
        6,
        Some(Parameters::Known {
            address: 0x100000,
            bytes: &[0; 4],
        }),
        None,
        &mut calls,
        &mut |e| events.push(e),
    );
    assert_eq!(
        result,
        Err(Error::Backend {
            pc: 0x629E0,
            error: "physical command failed"
        })
    );
    assert_eq!(sdk.read(0, 0x7562C, 4).unwrap(), 0);
    assert_eq!(calls.commands.len(), 1);
    assert_eq!(calls.syncs, 0);
    assert_eq!(events.len(), 2);
}
#[test]
fn raw_wrapper_gates_writers_and_delay_slots_match_original() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = source();
    for (pc, expected) in [
        (0x60B54usize, 0xAC24562Cu32),
        (0x60DEC, 0xAC245630),
        (0x659D0, 0x90425638),
        (0x659E0, 0x90425648),
        (0x62860, 0xAC20562C),
        (0x628D4, 0x24070001),
        (0x628E4, 0x1617FFDC),
        (0x628F0, 0xAC34562C),
        (0x62994, 0xAC20562C),
        (0x629D4, 0x24040002),
        (0x629F4, 0xAC35562C),
        (0x62A08, 0x00003821),
        (0x62A18, 0x1617FFDC),
        (0x62A24, 0xAC35562C),
        (0x62A38, 0x38420002),
        (0x62A40, 0x2C420001),
        (0x685E8, 0xA0225648),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            expected,
            "{pc:x}"
        );
    }
}
