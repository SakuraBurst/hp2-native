//! Explicit device-input component tests; these do not establish native physical CD history.
use hp2_potter_actors::sound_sdk_cd::{Device, Event, InterruptServices, IoError, SdkCd};
use std::collections::VecDeque;
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn sdk() -> SdkCd {
    SdkCd::from_us_gam(&source()).unwrap()
}
struct Bus {
    bank: u8,
    responses: VecDeque<(u8, VecDeque<u8>)>,
    irq_reads: VecDeque<u8>,
    fail_pc: Option<u32>,
    calls: Vec<(u32, u32, u32, u32)>,
    replace_completion: Option<u32>,
}
impl Bus {
    fn new(cause: u8, bytes: &[u8]) -> Self {
        Self {
            bank: 2,
            responses: [(cause, bytes.iter().copied().collect())].into(),
            irq_reads: VecDeque::new(),
            fail_pc: None,
            calls: Vec::new(),
            replace_completion: None,
        }
    }
}
impl Device for Bus {
    type Error = &'static str;
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err("device read");
        }
        match address {
            0x1F801800 => Ok(0x18
                | self.bank
                | if self.responses.front().is_some_and(|r| !r.1.is_empty()) {
                    0x20
                } else {
                    0
                }),
            0x1F801803 => {
                assert_eq!(self.bank, 1);
                Ok(self
                    .irq_reads
                    .pop_front()
                    .unwrap_or_else(|| self.responses.front().map_or(0, |r| r.0)))
            }
            0x1F801801 => self
                .responses
                .front_mut()
                .and_then(|r| r.1.pop_front())
                .ok_or("empty FIFO"),
            _ => Err("address"),
        }
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err("device write");
        }
        match (address, self.bank, value) {
            (0x1F801800, _, value) => self.bank = value & 3,
            (0x1F801803, 1, 7) => {
                self.responses.pop_front();
            }
            (0x1F801803, 0, 0) | (0x1F801802, 1, 7) => {}
            _ => return Err("write"),
        }
        Ok(())
    }
}
impl InterruptServices for Bus {
    fn callback(
        &mut self,
        sdk: &mut SdkCd,
        pc: u32,
        target: u32,
        status: u32,
        response: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        if self.fail_pc == Some(pc) {
            return Err("callback");
        }
        self.calls.push((pc, target, status, response));
        assert_eq!(sdk.read(0, response, 1).unwrap(), 0x11);
        if pc == 0x68E60
            && let Some(next) = self.replace_completion
        {
            sdk.callback_60b44(next, observe).unwrap();
        }
        Ok(())
    }
}
fn stores(events: &[Event]) -> Vec<(u32, u32, u32)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Store(s) => Some((
                s.pc,
                s.address,
                u32::from_le_bytes(s.after.map(|b| b.unwrap_or(0))),
            )),
            _ => None,
        })
        .collect()
}
#[test]
fn no_irq_has_only_bank_write_and_keeps_unwritten_response_bytes_unknown() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    let before = sdk.bytes().to_vec();
    let mut bus = Bus::new(0, &[]);
    let mut events = Vec::new();
    assert_eq!(
        sdk.poll_67a24(&mut bus, 3, &mut |e| events.push(e))
            .unwrap(),
        0
    );
    assert_eq!(sdk.bytes(), before);
    assert!(sdk.work_bytes().iter().all(Option::is_none));
    assert_eq!(events.len(), 2);
    assert!(stores(&events).is_empty());
    assert_eq!(bus.bank, 1);
}
#[test]
fn ack_response_uses_original_command_tables_and_zero_fills_only_its_actual_buffer() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (last, payload, returned, status, pc) in [
        (14, vec![2], 2, 2, 0x67D4C),
        (9, vec![2, 0xCC], 1, 3, 0x67D04),
        (6, vec![0x11, 0x80], 2, 5, 0x67C98),
    ] {
        let mut sdk = sdk();
        sdk.store(0, 0x75649, 1, last, &mut |_| {}).unwrap();
        let mut bus = Bus::new(3, &payload);
        let mut events = Vec::new();
        assert_eq!(
            sdk.poll_67a24(&mut bus, 3, &mut |e| events.push(e))
                .unwrap(),
            returned
        );
        assert_eq!(sdk.read(0, 0x75908, 1).unwrap(), status);
        assert_eq!(sdk.read(0, 0x75638, 4).unwrap(), u32::from(payload[0]));
        assert_eq!(
            sdk.read(0, 0x7563C, 4).unwrap(),
            u32::from(*payload.get(1).unwrap_or(&0))
        );
        let rows = stores(&events);
        assert!(rows.contains(&(pc, 0x75908, status)));
        let padded: Vec<_> = payload
            .iter()
            .copied()
            .chain(std::iter::repeat(0))
            .take(8)
            .map(Some)
            .collect();
        assert_eq!(&sdk.work_bytes()[..8], padded);
        assert!(sdk.work_bytes()[8..].iter().all(Option::is_none));
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::LocalResponse { .. }))
                .count(),
            8
        );
        assert_eq!(
            sdk.read(0, 0x75640, 4).unwrap(),
            if payload[0] & 0x10 != 0 { 1 } else { 0 }
        );
        assert_eq!(bus.bank, 1);
    }
}
#[test]
fn getloc_ack_skips_status_writers_and_sector_single_byte_exception_is_preserved() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    sdk.store(0, 0x75649, 1, 16, &mut |_| {}).unwrap();
    sdk.store(0, 0x75638, 4, 0xABCDEF02, &mut |_| {}).unwrap();
    let mut bus = Bus::new(3, &[0x11, 0x90]);
    let mut events = Vec::new();
    assert_eq!(
        sdk.poll_67a24(&mut bus, 3, &mut |e| events.push(e))
            .unwrap(),
        2
    );
    assert_eq!(sdk.read(0, 0x75638, 4).unwrap(), 0xABCDEF02);
    assert_eq!(sdk.read(0, 0x75908, 1).unwrap(), 2);
    assert!(
        stores(&events)
            .iter()
            .all(|r| !matches!(r.0, 0x67BB4 | 0x67BCC | 0x67BD4))
    );
    for (payload, status) in [(vec![0x11], 1), (vec![0x11, 0x80], 5)] {
        let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
        let mut bus = Bus::new(1, &payload);
        let mut events = Vec::new();
        assert_eq!(
            sdk.poll_67a24(&mut bus, 3, &mut |e| events.push(e))
                .unwrap(),
            4
        );
        assert_eq!(sdk.read(0, 0x75909, 1).unwrap(), status);
        assert_eq!(bus.bank, 0);
        assert!(matches!(
            events.last(),
            Some(Event::Write {
                pc: 0x67E50,
                address: 0x1F801803,
                value: 0
            })
        ));
        assert!(sdk.work_bytes()[..8].iter().all(Option::is_none));
        assert!(sdk.work_bytes()[16..].iter().all(Option::is_none));
    }
}
#[test]
fn completion_end_error_and_invalid_causes_keep_their_distinct_masks_and_buffers() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (cause, returned, states) in [
        (2, 2, [2, 0, 0]),
        (4, 4, [0, 4, 4]),
        (5, 6, [5, 5, 0]),
        (6, 0, [0, 0, 0]),
        (7, 0, [0, 0, 0]),
    ] {
        let mut sdk = sdk();
        let mut bus = Bus::new(cause, &[2, 0x99, 3, 4, 5, 6, 7, 8]);
        let mut events = Vec::new();
        assert_eq!(
            sdk.poll_67a24(&mut bus, 3, &mut |e| events.push(e))
                .unwrap(),
            returned
        );
        for (offset, state) in states.into_iter().enumerate() {
            assert_eq!(sdk.read(0, 0x75908 + offset as u32, 1).unwrap(), state);
        }
        for (index, written) in [
            cause == 2 || cause == 5,
            cause == 4 || cause == 5,
            cause == 4,
        ]
        .into_iter()
        .enumerate()
        {
            let range = &sdk.work_bytes()[index * 8..index * 8 + 8];
            if written {
                assert_eq!(
                    range,
                    [
                        Some(2),
                        Some(0x99),
                        Some(3),
                        Some(4),
                        Some(5),
                        Some(6),
                        Some(7),
                        Some(8)
                    ]
                );
            } else {
                assert!(range.iter().all(Option::is_none));
            }
        }
        assert_eq!(
            events
                .iter()
                .filter(|e| matches!(e, Event::Diagnostic { .. }))
                .count(),
            if cause >= 6 { 2 } else { 0 }
        );
    }
}
#[test]
fn stable_cause_recheck_and_errors_retain_the_exact_completed_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = sdk();
    let mut bus = Bus::new(3, &[2]);
    bus.irq_reads = [2, 3, 3, 3].into();
    let mut events = Vec::new();
    assert_eq!(
        sdk.poll_67a24(&mut bus, 2, &mut |e| events.push(e))
            .unwrap(),
        2
    );
    let pcs: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Read {
                pc,
                address: 0x1F801803,
                ..
            } => Some(*pc),
            _ => None,
        })
        .collect();
    assert_eq!(pcs, [0x67A50, 0x67A88, 0x67A78, 0x67A88]);
    let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
    let mut bus = Bus::new(3, &[2]);
    bus.irq_reads = [2, 3, 2, 3, 2].into();
    let mut events = Vec::new();
    assert_eq!(
        sdk.poll_67a24(&mut bus, 2, &mut |e| events.push(e)),
        Err(IoError::LoopBudget { pc: 0x67A94 })
    );
    assert!(sdk.work_bytes().iter().all(Option::is_none));
    assert!(stores(&events).is_empty());
    assert_eq!(bus.responses.len(), 1);
    let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
    let mut bus = Bus::new(3, &[2]);
    bus.fail_pc = Some(0x67B38);
    let mut events = Vec::new();
    assert_eq!(
        sdk.poll_67a24(&mut bus, 2, &mut |e| events.push(e)),
        Err(IoError::Device {
            pc: 0x67B38,
            error: "device write"
        })
    );
    assert!(bus.responses.is_empty());
    assert!(stores(&events).is_empty());
    assert!(sdk.work_bytes().iter().all(Option::is_none));
    assert!(matches!(
        events.last(),
        Some(Event::Write { pc: 0x67B28, .. })
    ));
}
#[test]
fn irq_dispatch_reloads_completion_pointer_after_sector_callback_and_restores_bank_only_on_return()
{
    if hp2_test_data::disc().is_none() {
        return;
    }

    for fail in [false, true] {
        let mut sdk = sdk();
        sdk.callback_60ddc(0x4CDB0, &mut |_| {}).unwrap();
        sdk.callback_60b44(0x4CE14, &mut |_| {}).unwrap();
        let mut bus = Bus::new(5, &[0x11, 0x80]);
        bus.replace_completion = Some(0x12345678);
        if fail {
            bus.fail_pc = Some(0x68E90);
        }
        let mut events = Vec::new();
        let result = sdk.interrupt_68df4(&mut bus, 3, &mut |e| events.push(e));
        assert_eq!(bus.calls[0], (0x68E60, 0x4CDB0, 5, 0x8B9AC));
        if fail {
            assert_eq!(
                result,
                Err(IoError::Device {
                    pc: 0x68E90,
                    error: "callback"
                })
            );
            assert_eq!(bus.calls.len(), 1);
            assert_eq!(bus.bank, 1);
            assert!(matches!(
                events.last(),
                Some(Event::Callback {
                    pc: 0x68E90,
                    target: 0x12345678,
                    ..
                })
            ));
        } else {
            result.unwrap();
            assert_eq!(bus.calls[1], (0x68E90, 0x12345678, 5, 0x8B9A4));
            assert_eq!(bus.bank, 2);
            assert!(matches!(
                events.last(),
                Some(Event::Write {
                    pc: 0x68EAC,
                    value: 2,
                    ..
                })
            ));
        }
        assert_eq!(sdk.read(0, 0x7562C, 4).unwrap(), 0x12345678);
    }
}
#[test]
fn raw_instruction_and_jump_table_anchors_cover_widths_delays_and_source_gates() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = source();
    for (pc, word) in [
        (0x67A40, 0xA0620000),
        (0x67A50, 0x90820000),
        (0x67A94, 0x1462FFF8),
        (0x67AD4, 0xA0620000),
        (0x67AF8, 0xA0400000),
        (0x67B28, 0xA0430000),
        (0x67B38, 0xA0430000),
        (0x67B64, 0x8C2257F0),
        (0x67BB4, 0xAC225640),
        (0x67BCC, 0xAC225638),
        (0x67BD4, 0xAC23563C),
        (0x67CEC, 0x8C2256F0),
        (0x67DDC, 0x16020002),
        (0x67E50, 0xA0600000),
        (0x67EE8, 0xA0430001),
        (0x67EF4, 0xA0430000),
        (0x68E60, 0x0040F809),
        (0x68E64, 0x24A5B9AC),
        (0x68E78, 0x8C42562C),
        (0x68E90, 0x0040F809),
        (0x68E94, 0x24A5B9A4),
        (0x68EAC, 0xA0520000),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
    for (index, target) in [0x67DD4u32, 0x67D88, 0x67C88, 0x67E54, 0x67ED4]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            u32::from_le_bytes(
                source[0x7C568 - 0xF800 + 4 * index..0x7C568 - 0xF800 + 4 * index + 4]
                    .try_into()
                    .unwrap()
            ),
            target
        );
    }
}
