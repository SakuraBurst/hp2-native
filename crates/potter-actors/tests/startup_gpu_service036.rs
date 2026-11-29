#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_gpu_service::{
    Call, GenericOwner, execute_gpu_service_60404, execute_gpu_sync_5e5dc, execute_gpu_sync_607a0,
};

const GP1: u32 = 0x1F801814;
const D2_CHCR: u32 = 0x1F8010A8;
const DMA_ACTIVE: u32 = 0x0100_0000;
const GP1_READY: u32 = 0x0400_0000;
const RECORDS: u32 = 0x87D04;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}

fn r(pc: u32, address: u32, width: u8) -> Event {
    Event::Read(pc, address, width)
}
fn w(pc: u32, address: u32, width: u8, value: u32) -> Event {
    Event::Write(pc, address, width, value)
}

#[derive(Clone)]
struct Owner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    reset_result: u32,
    poll_results: Vec<u32>,
    poll_index: usize,
    scripts: BTreeMap<(u32, u32), Vec<u32>>,
    script_indices: BTreeMap<(u32, u32), usize>,
    service_release: bool,
    callback_starts_dma: bool,
    sync_result: u32,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            bytes: BTreeMap::new(),
            events: Vec::new(),
            completed_writes: Vec::new(),
            fail_at: None,
            reset_result: 0x1234_5678,
            poll_results: Vec::new(),
            poll_index: 0,
            scripts: BTreeMap::new(),
            script_indices: BTreeMap::new(),
            service_release: false,
            callback_starts_dma: false,
            sync_result: 0x89AB_CDEF,
        }
    }
}

impl Owner {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for byte in 0..width {
            self.bytes.insert(
                address.wrapping_add(u32::from(byte)),
                value.wrapping_shr(u32::from(byte) * 8) as u8,
            );
        }
    }
    fn get(&self, address: u32, width: u8) -> u32 {
        let mut value = 0;
        for byte in 0..width {
            value |= u32::from(self.bytes[&address.wrapping_add(u32::from(byte))])
                .wrapping_shl(u32::from(byte) * 8);
        }
        value
    }
    fn script(&mut self, pc: u32, address: u32, values: &[u32]) {
        self.scripts.insert((pc, address), values.to_vec());
    }
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, width));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected read {pc:X}/{address:X}"
            )));
        }
        if let Some(values) = self.scripts.get(&(pc, address)) {
            let index = self.script_indices.entry((pc, address)).or_insert(0);
            let value = values[*index];
            *index = (*index + 1).min(values.len() - 1);
            return Ok(value);
        }
        let mut value = 0;
        for byte in 0..width {
            let part = self
                .bytes
                .get(&address.wrapping_add(u32::from(byte)))
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing {pc:X}/{address:X}/{byte}")))?;
            value |= u32::from(part).wrapping_shl(u32::from(byte) * 8);
        }
        Ok(value)
    }
}

impl GenericOwner for Owner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|value| value as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|value| value as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.events.push(w(pc, address, width, value));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected write {pc:X}/{address:X}"
            )));
        }
        self.put(address, width, value);
        self.completed_writes.push(w(pc, address, width, value));
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected call {:X}", call.pc())));
        }
        match call {
            Call::SyncPoll60910 { .. } => {
                let result = self.poll_results.get(self.poll_index).copied().unwrap_or(0);
                self.poll_index += 1;
                Ok(result)
            }
            Call::InterruptMask5DE30 { .. } => Ok(self.reset_result),
            Call::Service60404 { .. } => {
                if self.service_release {
                    let read = self.get(0x74BAC, 4);
                    self.put(0x74BA8, 4, read);
                }
                Ok(0xDEAD_BEEF)
            }
            Call::Callback600B8 { pc: 0x60554, .. } => {
                if self.callback_starts_dma {
                    self.put(D2_CHCR, 4, DMA_ACTIVE);
                }
                Ok(0xDEAD_BEEF)
            }
            Call::Sync607A0 { .. } => Ok(self.sync_result),
            Call::SyncStart608DC { .. }
            | Call::RegisterCallback5DD8C { .. }
            | Call::Callback600B8 { .. }
            | Call::Report60D9C { .. } => Ok(0xDEAD_BEEF),
        }
    }
}

fn fixture() -> Owner {
    let mut owner = Owner::default();
    owner.put(0x74B88, 4, GP1);
    owner.put(0x74B94, 4, D2_CHCR);
    owner.put(GP1, 4, GP1_READY);
    owner.put(D2_CHCR, 4, 0);
    owner.put(0x74BA8, 4, 0);
    owner.put(0x74BAC, 4, 0);
    owner.put(0x74BB4, 4, 0);
    owner.put(0x74A88, 4, 0);
    owner.put(0x74A8C, 4, 0);
    owner.put(0x74A7C, 4, 0x60D9C);
    owner.put(0x74A78, 4, 0x90000);
    owner.put(0x9003C, 4, 0x607A0);
    owner.put(0x74A82, 1, 0);
    owner
}

fn record(owner: &mut Owner, slot: u32, target: u32, ot: u32, payload: u32) {
    let base = RECORDS + slot * 96;
    owner.put(base, 4, target);
    owner.put(base + 4, 4, ot);
    owner.put(base + 8, 4, payload);
}

fn queued_fixture(slots: &[u32]) -> Owner {
    let mut owner = fixture();
    owner.put(0x74BAC, 4, slots[0]);
    owner.put(0x74BA8, 4, slots[slots.len() - 1] + 1);
    for (index, slot) in slots.iter().enumerate() {
        record(
            &mut owner,
            *slot,
            0x600B8,
            0xA0000 + index as u32,
            0xB0000 + index as u32,
        );
    }
    owner
}

fn pump(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_service_60404(owner).map(|_| ())
}
fn sync_zero(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_sync_607a0(owner, 0).map(|_| ())
}
fn sync_nonzero(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_sync_607a0(owner, 1).map(|_| ())
}
fn wrapper(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_sync_5e5dc(owner, 7).map(|_| ())
}

fn assert_every_failure_preserves_prefix(
    template: Owner,
    execute: fn(&mut Owner) -> Result<(), ActorError>,
) {
    let mut baseline_owner = template.clone();
    execute(&mut baseline_owner).unwrap();
    let baseline = baseline_owner.events;
    assert!(!baseline.is_empty());
    for fail_at in 0..baseline.len() {
        let mut owner = template.clone();
        owner.fail_at = Some(fail_at);
        assert!(execute(&mut owner).is_err(), "operation {fail_at}");
        assert_eq!(owner.events, baseline[..=fail_at], "operation {fail_at}");
        let completed: Vec<Event> = baseline[..fail_at]
            .iter()
            .filter(|event| matches!(event, Event::Write(..)))
            .copied()
            .collect();
        assert_eq!(owner.completed_writes, completed, "operation {fail_at}");
    }
}

fn raw_word(bytes: &[u8], pc: u32) -> u32 {
    let offset = (pc - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

#[test]
fn raw_anchors_cover_pump_sync_wrapper_branches_widths_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x60408, 0x8C42_4B94),
        (0x6041C, 0x8C42_0000),
        (0x60424, 0x0050_1024),
        (0x60428, 0x1440_0089),
        (0x6042C, 0x2402_0001),
        (0x60430, 0x0C01_778C),
        (0x6043C, 0x8C84_4BA8),
        (0x60444, 0x8C63_4BAC),
        (0x6044C, 0x1083_0059),
        (0x60450, 0xAC22_4BB4),
        (0x60458, 0x8C42_4B94),
        (0x60460, 0x8C42_0000),
        (0x6046C, 0x1440_0051),
        (0x60480, 0x8C42_4BAC),
        (0x60488, 0x8C63_4BA8),
        (0x6048C, 0x2442_0001),
        (0x60490, 0x3042_003F),
        (0x60494, 0x1443_0008),
        (0x604A0, 0x8C42_4A8C),
        (0x604A8, 0x1440_0003),
        (0x604B0, 0x0C01_7763),
        (0x604B4, 0x0000_2821),
        (0x604BC, 0x8C63_4B88),
        (0x604C4, 0x8C62_0000),
        (0x604CC, 0x0051_1024),
        (0x604D0, 0x1440_0006),
        (0x604D8, 0x8C62_0000),
        (0x604E0, 0x0044_1024),
        (0x604E4, 0x1040_FFFC),
        (0x604F0, 0x8CA5_4BAC),
        (0x604F8, 0x8C63_4BAC),
        (0x6051C, 0x8C84_7D08),
        (0x60524, 0x8CA5_4BAC),
        (0x60540, 0x8CA5_7D0C),
        (0x6054C, 0x8C42_7D04),
        (0x60554, 0x0040_F809),
        (0x60560, 0x8C42_4BAC),
        (0x60568, 0x2442_0001),
        (0x6056C, 0x3042_003F),
        (0x60574, 0xAC22_4BAC),
        (0x6057C, 0x8C63_4BA8),
        (0x60584, 0x8C42_4BAC),
        (0x6058C, 0x1062_0009),
        (0x60598, 0x8C42_4B94),
        (0x605A0, 0x8C42_0000),
        (0x605AC, 0x1040_FFB3),
        (0x605B8, 0x8C84_4BB4),
        (0x605BC, 0x0C01_778C),
        (0x605C8, 0x8C63_4BA8),
        (0x605D0, 0x8C42_4BAC),
        (0x605D8, 0x1462_0016),
        (0x605E4, 0x8C42_4B94),
        (0x605EC, 0x8C42_0000),
        (0x605F4, 0x0043_1024),
        (0x605F8, 0x1440_000E),
        (0x60608, 0x8C62_0000),
        (0x60610, 0x1040_0008),
        (0x60618, 0x8C64_0004),
        (0x60620, 0x1080_0004),
        (0x60624, 0x2462_FFF8),
        (0x60628, 0xAC40_0008),
        (0x6062C, 0x0080_F809),
        (0x60638, 0x8C42_4BA8),
        (0x60640, 0x8C63_4BAC),
        (0x60648, 0x0043_1023),
        (0x6064C, 0x3042_003F),
        (0x607A8, 0x1480_002A),
        (0x607B0, 0x0C01_8237),
        (0x607C0, 0x0C01_8101),
        (0x607C8, 0x0C01_8244),
        (0x607D0, 0x1440_003E),
        (0x607D4, 0x2402_FFFF),
        (0x607DC, 0x8C63_4BA8),
        (0x607E4, 0x8C42_4BAC),
        (0x607EC, 0x1062_0007),
        (0x607FC, 0x0C01_8244),
        (0x60804, 0x1440_0031),
        (0x60808, 0x2402_FFFF),
        (0x60810, 0x8C42_4B94),
        (0x60818, 0x8C42_0000),
        (0x60820, 0x0043_1024),
        (0x60824, 0x1440_FFF5),
        (0x60830, 0x8C42_4B88),
        (0x60838, 0x8C42_0000),
        (0x60840, 0x0043_1024),
        (0x60844, 0x1040_FFED),
        (0x60848, 0x0000_1021),
        (0x60858, 0x8C42_4BA8),
        (0x60860, 0x8C63_4BAC),
        (0x60868, 0x0043_1023),
        (0x6086C, 0x3050_003F),
        (0x60870, 0x1200_0003),
        (0x60878, 0x0C01_8101),
        (0x60884, 0x8C42_4B94),
        (0x6088C, 0x8C42_0000),
        (0x60894, 0x0043_1024),
        (0x60898, 0x1440_0009),
        (0x608A4, 0x8C42_4B88),
        (0x608AC, 0x8C42_0000),
        (0x608B4, 0x0043_1024),
        (0x608B8, 0x1440_0004),
        (0x608BC, 0x0200_1021),
        (0x608C0, 0x1600_0002),
        (0x608C4, 0x0200_1021),
        (0x608C8, 0x2402_0001),
        (0x5E5E0, 0x9042_4A82),
        (0x5E5F0, 0x2C42_0002),
        (0x5E5F4, 0x1440_0008),
        (0x5E600, 0x2484_BCC4),
        (0x5E608, 0x8C42_4A7C),
        (0x5E610, 0x0040_F809),
        (0x5E614, 0x0200_2821),
        (0x5E61C, 0x8C42_4A78),
        (0x5E624, 0x8C42_003C),
        (0x5E62C, 0x0040_F809),
        (0x5E630, 0x0200_2021),
        (0x5DD9C, 0x8C42_0004),
        (0x5DDA4, 0x0040_F809),
        (0x5DE34, 0x8C63_4A18),
        (0x5DE3C, 0x9462_0000),
        (0x5DE44, 0xA464_0000),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
}

#[test]
fn initial_busy_delay_slot_returns_one_without_mask_or_queue_effects() {
    let mut owner = fixture();
    owner.put(D2_CHCR, 4, DMA_ACTIVE | 0x401);
    assert_eq!(execute_gpu_service_60404(&mut owner), Ok(1));
    assert_eq!(
        owner.events,
        vec![r(0x60408, 0x74B94, 4), r(0x6041C, D2_CHCR, 4)]
    );
    assert!(owner.completed_writes.is_empty());
}

#[test]
fn empty_pump_saves_and_restores_mask_then_returns_zero() {
    let mut owner = fixture();
    assert_eq!(execute_gpu_service_60404(&mut owner), Ok(0));
    assert_eq!(
        owner.events,
        vec![
            r(0x60408, 0x74B94, 4),
            r(0x6041C, D2_CHCR, 4),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x60430,
                mode: 0
            }),
            r(0x6043C, 0x74BA8, 4),
            r(0x60444, 0x74BAC, 4),
            w(0x60450, 0x74BB4, 4, 0x1234_5678),
            r(0x605B8, 0x74BB4, 4),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x605BC,
                mode: 0x1234_5678,
            }),
            r(0x605C8, 0x74BA8, 4),
            r(0x605D0, 0x74BAC, 4),
            r(0x605E4, 0x74B94, 4),
            r(0x605EC, D2_CHCR, 4),
            r(0x60608, 0x74A88, 4),
            r(0x60638, 0x74BA8, 4),
            r(0x60640, 0x74BAC, 4),
        ]
    );
}

#[test]
fn queued_records_wrap_and_advance_with_final_pending_callback() {
    let mut owner = queued_fixture(&[63, 0]);
    owner.put(0x74A88, 4, 1);
    owner.put(0x74A8C, 4, 0x600B8);
    owner.script(0x604C4, GP1, &[0, GP1_READY]);
    owner.script(0x604D8, GP1, &[GP1_READY]);
    assert_eq!(execute_gpu_service_60404(&mut owner), Ok(0));
    assert_eq!(owner.get(0x74BAC, 4), 1);
    assert_eq!(owner.get(0x74A88, 4), 0);
    let callbacks: Vec<Call> = owner
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Call(call @ Call::Callback600B8 { .. }) => Some(*call),
            _ => None,
        })
        .collect();
    assert_eq!(
        callbacks,
        vec![
            Call::Callback600B8 {
                pc: 0x60554,
                ot: 0xA0000,
                payload: Some(0xB0000),
            },
            Call::Callback600B8 {
                pc: 0x60554,
                ot: 0xA0001,
                payload: Some(0xB0001),
            },
            Call::Callback600B8 {
                pc: 0x6062C,
                ot: 0x600B8,
                payload: None,
            },
        ]
    );
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::RegisterCallback5DD8C { .. })))
    );
    assert!(owner.events.contains(&r(0x604D8, GP1, 4)));
}

#[test]
fn almost_full_queue_with_no_pending_callback_registers_once() {
    let mut owner = queued_fixture(&[0]);
    assert_eq!(execute_gpu_service_60404(&mut owner), Ok(0));
    assert_eq!(
        owner
            .events
            .iter()
            .filter(|event| **event
                == Event::Call(Call::RegisterCallback5DD8C {
                    pc: 0x604B0,
                    kind: 2,
                    callback: 0,
                }))
            .count(),
        1
    );
}

#[test]
fn record_target_ot_and_payload_use_independent_queue_read_loads() {
    let mut owner = queued_fixture(&[0]);
    for slot in 5..=7 {
        record(
            &mut owner,
            slot,
            0x600B8,
            0x1111_0000 + slot,
            0x2222_0000 + slot,
        );
    }
    owner.script(0x604F0, 0x74BAC, &[5]);
    owner.script(0x604F8, 0x74BAC, &[6]);
    owner.script(0x60524, 0x74BAC, &[7]);
    pump(&mut owner).unwrap();
    assert!(owner.events.contains(&Event::Call(Call::Callback600B8 {
        pc: 0x60554,
        ot: 0x1111_0006,
        payload: Some(0x2222_0007),
    })));
    assert!(owner.events.contains(&r(0x6054C, RECORDS + 5 * 96, 4)));
}

#[test]
fn callback_dma_start_stops_pump_and_returns_remaining_delta() {
    let mut owner = queued_fixture(&[0, 1]);
    owner.callback_starts_dma = true;
    assert_eq!(execute_gpu_service_60404(&mut owner), Ok(1));
    assert_eq!(owner.get(0x74BAC, 4), 1);
    assert_eq!(
        owner
            .events
            .iter()
            .filter(|event| matches!(event, Event::Call(Call::Callback600B8 { pc: 0x60554, .. })))
            .count(),
        1
    );
}

#[test]
fn foreign_callbacks_fail_before_their_indirect_effects() {
    let mut record_owner = queued_fixture(&[0]);
    record(&mut record_owner, 0, 0xDEAD_BEEF, 1, 2);
    let error = pump(&mut record_owner).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("startup GPU service record callback")
    );
    assert!(
        !record_owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::Callback600B8 { .. })))
    );
    assert_eq!(record_owner.get(0x74BAC, 4), 0);

    let mut pending_owner = fixture();
    pending_owner.put(0x74A88, 4, 1);
    pending_owner.put(0x74A8C, 4, 0xDEAD_BEEF);
    let error = pump(&mut pending_owner).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("startup GPU service pending callback")
    );
    assert_eq!(pending_owner.get(0x74A88, 4), 0);
    assert_eq!(
        pending_owner.completed_writes.last(),
        Some(&w(0x60628, 0x74A88, 4, 0))
    );
    assert_eq!(
        pending_owner.events.last(),
        Some(&w(0x60628, 0x74A88, 4, 0))
    );
}

#[test]
fn sync_zero_direct_queue_poll_dma_gp1_and_timeouts_follow_source() {
    let mut direct = fixture();
    assert_eq!(execute_gpu_sync_607a0(&mut direct, 0), Ok(0));
    assert_eq!(
        direct.events,
        vec![
            Event::Call(Call::SyncStart608DC { pc: 0x607B0 }),
            r(0x607DC, 0x74BA8, 4),
            r(0x607E4, 0x74BAC, 4),
            r(0x60810, 0x74B94, 4),
            r(0x60818, D2_CHCR, 4),
            r(0x60830, 0x74B88, 4),
            r(0x60838, GP1, 4),
        ]
    );

    let mut queued = fixture();
    queued.put(0x74BA8, 4, 1);
    queued.service_release = true;
    assert_eq!(execute_gpu_sync_607a0(&mut queued, 0), Ok(0));
    assert!(
        queued
            .events
            .contains(&Event::Call(Call::Service60404 { pc: 0x607C0 }))
    );
    assert!(
        queued
            .events
            .contains(&Event::Call(Call::SyncPoll60910 { pc: 0x607C8 }))
    );

    let mut waiting = fixture();
    waiting.script(0x60818, D2_CHCR, &[DMA_ACTIVE, 0, 0]);
    waiting.script(0x60838, GP1, &[0, GP1_READY]);
    assert_eq!(execute_gpu_sync_607a0(&mut waiting, 0), Ok(0));
    assert_eq!(
        waiting.events,
        vec![
            Event::Call(Call::SyncStart608DC { pc: 0x607B0 }),
            r(0x607DC, 0x74BA8, 4),
            r(0x607E4, 0x74BAC, 4),
            r(0x60810, 0x74B94, 4),
            r(0x60818, D2_CHCR, 4),
            Event::Call(Call::SyncPoll60910 { pc: 0x607FC }),
            r(0x60810, 0x74B94, 4),
            r(0x60818, D2_CHCR, 4),
            r(0x60830, 0x74B88, 4),
            r(0x60838, GP1, 4),
            Event::Call(Call::SyncPoll60910 { pc: 0x607FC }),
            r(0x60810, 0x74B94, 4),
            r(0x60818, D2_CHCR, 4),
            r(0x60830, 0x74B88, 4),
            r(0x60838, GP1, 4),
        ]
    );

    let mut timeout = fixture();
    timeout.put(D2_CHCR, 4, DMA_ACTIVE);
    timeout.poll_results.push(1);
    assert_eq!(execute_gpu_sync_607a0(&mut timeout, 0), Ok(u32::MAX));
    assert_eq!(
        timeout.events.last(),
        Some(&Event::Call(Call::SyncPoll60910 { pc: 0x607FC }))
    );
}

#[test]
fn sync_nonzero_returns_original_delta_or_device_busy_boolean() {
    let mut delta = fixture();
    delta.put(0x74BA8, 4, 0x40);
    delta.put(0x74BAC, 4, 2);
    assert_eq!(execute_gpu_sync_607a0(&mut delta, 9), Ok(62));
    assert!(
        delta
            .events
            .contains(&Event::Call(Call::Service60404 { pc: 0x60878 }))
    );
    assert!(!delta.events.iter().any(|event| matches!(
        event,
        Event::Call(Call::SyncStart608DC { .. } | Call::SyncPoll60910 { .. })
    )));

    let mut empty_ready = fixture();
    assert_eq!(execute_gpu_sync_607a0(&mut empty_ready, 1), Ok(0));
    assert!(
        !empty_ready
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(Call::Service60404 { .. })))
    );

    let mut dma_busy = fixture();
    dma_busy.put(D2_CHCR, 4, DMA_ACTIVE);
    assert_eq!(execute_gpu_sync_607a0(&mut dma_busy, 1), Ok(1));
    assert!(!dma_busy.events.contains(&r(0x608A4, 0x74B88, 4)));

    let mut gp_not_ready = fixture();
    gp_not_ready.put(GP1, 4, 0);
    assert_eq!(execute_gpu_sync_607a0(&mut gp_not_ready, 1), Ok(1));
}

#[test]
fn wrapper_reports_then_calls_actual_sync_and_propagates_v0() {
    let mut owner = fixture();
    owner.put(0x74A82, 1, 2);
    assert_eq!(execute_gpu_sync_5e5dc(&mut owner, 7), Ok(0x89AB_CDEF));
    assert_eq!(
        owner.events,
        vec![
            r(0x5E5E0, 0x74A82, 1),
            r(0x5E608, 0x74A7C, 4),
            Event::Call(Call::Report60D9C {
                pc: 0x5E610,
                format: 0x7BCC4,
                mode: 7,
            }),
            r(0x5E61C, 0x74A78, 4),
            r(0x5E624, 0x9003C, 4),
            Event::Call(Call::Sync607A0 {
                pc: 0x5E62C,
                mode: 7
            }),
        ]
    );
}

#[test]
fn foreign_wrapper_targets_and_hardware_pointers_are_source_prefixed_errors() {
    let mut report = fixture();
    report.put(0x74A82, 1, 2);
    report.put(0x74A7C, 4, 0xDEAD_BEEF);
    let error = wrapper(&mut report).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("startup GPU service report target")
    );
    assert_eq!(report.events.len(), 2);

    let mut sync = fixture();
    sync.put(0x9003C, 4, 0xDEAD_BEEF);
    let error = wrapper(&mut sync).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("startup GPU service sync target")
    );
    assert!(
        !sync
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );

    let mut hardware = fixture();
    hardware.put(0x74B94, 4, 0xDEAD_BEEF);
    let error = pump(&mut hardware).unwrap_err();
    assert!(error.to_string().contains("startup GPU service pointer"));
    assert!(hardware.completed_writes.is_empty());
    assert!(pump(&mut Owner::default()).is_err());
}

#[test]
fn every_reached_failure_preserves_exact_completed_prefix() {
    assert_every_failure_preserves_prefix(fixture(), pump);
    let mut queued = queued_fixture(&[63, 0]);
    queued.put(0x74A88, 4, 1);
    queued.put(0x74A8C, 4, 0x600B8);
    assert_every_failure_preserves_prefix(queued, pump);
    assert_every_failure_preserves_prefix(fixture(), sync_zero);
    let mut waiting = fixture();
    waiting.put(0x74BA8, 4, 1);
    waiting.service_release = true;
    assert_every_failure_preserves_prefix(waiting, sync_zero);
    assert_every_failure_preserves_prefix(fixture(), sync_nonzero);
    assert_every_failure_preserves_prefix(fixture(), wrapper);
    let mut reported = fixture();
    reported.put(0x74A82, 1, 2);
    assert_every_failure_preserves_prefix(reported, wrapper);
}
