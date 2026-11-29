#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_gpu_queue::{
    Call, GenericOwner, execute_callback_600b8, execute_gpu_queue_60154,
};

const OT: u32 = 0x90000;
const PAYLOAD: u32 = 0xA0000;
const GP1: u32 = 0x1F801814;
const D2_MADR: u32 = 0x1F8010A0;
const D2_BCR: u32 = 0x1F8010A4;
const D2_CHCR: u32 = 0x1F8010A8;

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
    poll_result: u32,
    release_full: bool,
}

impl Default for Owner {
    fn default() -> Self {
        Self {
            bytes: BTreeMap::new(),
            events: Vec::new(),
            completed_writes: Vec::new(),
            fail_at: None,
            reset_result: 0x1234_5678,
            poll_result: 0,
            release_full: false,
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
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.events.push(r(pc, address, width));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!(
                "injected read {pc:X}/{address:X}"
            )));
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
            Call::SyncPoll60910 { .. } => Ok(self.poll_result),
            Call::InterruptMask5DE30 { .. } => Ok(self.reset_result),
            Call::Service60404 { pc } => {
                if pc == 0x60198 && self.release_full {
                    self.put(0x74BA8, 4, 2);
                    self.put(0x74BAC, 4, 1);
                }
                Ok(0)
            }
            Call::SyncStart608DC { .. } | Call::RegisterCallback5DD8C { .. } => Ok(0),
        }
    }
}

fn fixture() -> Owner {
    let mut owner = Owner::default();
    for (pointer, address) in [
        (0x74B88, GP1),
        (0x74B8C, D2_MADR),
        (0x74B90, D2_BCR),
        (0x74B94, D2_CHCR),
    ] {
        owner.put(pointer, 4, address);
    }
    owner.put(GP1, 4, 0x0400_0000);
    owner.put(D2_MADR, 4, 0);
    owner.put(D2_BCR, 4, 0);
    owner.put(D2_CHCR, 4, 0);
    owner.put(0x74BA8, 4, 0);
    owner.put(0x74BAC, 4, 0);
    owner.put(0x74BB0, 4, 0);
    owner.put(0x74A81, 1, 1);
    owner.put(0x74A88, 4, 0);
    owner.put(0x74A8C, 4, 0);
    owner.put(OT, 4, 0x1122_3344);
    owner.put(OT + 4, 4, 0x5566_7788);
    owner
}

fn queued_fixture() -> Owner {
    let mut owner = fixture();
    owner.put(0x74A8C, 4, 1);
    owner
}

fn direct(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_queue_60154(owner, 0x600B8, OT, 0, PAYLOAD).map(|_| ())
}
fn queued(owner: &mut Owner) -> Result<(), ActorError> {
    execute_gpu_queue_60154(owner, 0x600B8, OT, 8, PAYLOAD).map(|_| ())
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
fn raw_anchors_cover_direct_callback_all_queue_branches_and_delay_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, expected) in [
        (0x600B8, 0x3C03_0400),
        (0x600C0, 0x8C42_4B88),
        (0x600C8, 0xAC43_0000),
        (0x600D0, 0x8C42_4B8C),
        (0x600D8, 0xAC44_0000),
        (0x600E0, 0x8C42_4B90),
        (0x600E8, 0xAC40_0000),
        (0x600F0, 0x8C42_4B94),
        (0x600F8, 0x03E0_0008),
        (0x600FC, 0xAC43_0000),
        (0x60154, 0x27BD_FFD8),
        (0x60178, 0x0C01_8237),
        (0x60188, 0x0C01_8244),
        (0x60190, 0x1440_0095),
        (0x60194, 0x2402_FFFF),
        (0x60198, 0x0C01_8101),
        (0x601A4, 0x8C42_4BA8),
        (0x601AC, 0x8C63_4BAC),
        (0x601B0, 0x2442_0001),
        (0x601B4, 0x3042_003F),
        (0x601B8, 0x1043_FFF3),
        (0x601C0, 0x0C01_778C),
        (0x601D4, 0xAC22_4BB0),
        (0x601D8, 0x9083_0001),
        (0x601E0, 0x1060_0014),
        (0x601E4, 0xAC82_0008),
        (0x601FC, 0x1462_001E),
        (0x60210, 0x8C42_0000),
        (0x6021C, 0x1440_0016),
        (0x60224, 0x8C82_000C),
        (0x6022C, 0x1440_0012),
        (0x60238, 0x8C63_4B88),
        (0x60240, 0x8C62_0000),
        (0x6024C, 0x1040_FFFC),
        (0x60258, 0x0260_F809),
        (0x6025C, 0x0240_2821),
        (0x60264, 0x8C84_4BB0),
        (0x60268, 0x0C01_778C),
        (0x60274, 0x0000_1021),
        (0x60280, 0x0C01_7763),
        (0x60288, 0x1220_002A),
        (0x602A0, 0x0441_0002),
        (0x602A8, 0x2442_0003),
        (0x602AC, 0x0002_1083),
        (0x602B0, 0x00C2_102A),
        (0x602B4, 0x1040_000E),
        (0x602BC, 0x8CE5_0000),
        (0x602C8, 0x8C63_4BA8),
        (0x602E4, 0xAC85_0000),
        (0x602F4, 0x8C42_4BA8),
        (0x602FC, 0x8C63_4BA8),
        (0x60330, 0xAC22_7D08),
        (0x60354, 0xAC30_7D08),
        (0x60378, 0xAC32_7D0C),
        (0x6039C, 0xAC33_7D04),
        (0x603A4, 0x8C42_4BA8),
        (0x603AC, 0x8C84_4BB0),
        (0x603BC, 0x0C01_778C),
        (0x603C0, 0xAC22_4BA8),
        (0x603C4, 0x0C01_8101),
        (0x603D0, 0x8C42_4BA8),
        (0x603D8, 0x8C63_4BAC),
        (0x603E0, 0x0043_1023),
        (0x603E4, 0x3042_003F),
        (0x60400, 0x27BD_0028),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
}

#[test]
fn empty_ring_direct_callback_executes_real_gp1_and_dma2_stores_in_order() {
    let mut owner = fixture();
    assert_eq!(
        execute_gpu_queue_60154(&mut owner, 0x600B8, OT, 8, PAYLOAD),
        Ok(0)
    );
    assert_eq!(
        owner.events,
        vec![
            Event::Call(Call::SyncStart608DC { pc: 0x60178 }),
            r(0x601A4, 0x74BA8, 4),
            r(0x601AC, 0x74BAC, 4),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x601C0,
                mode: 0
            }),
            w(0x601D4, 0x74BB0, 4, 0x1234_5678),
            r(0x601D8, 0x74A81, 1),
            w(0x601E4, 0x74A88, 4, 1),
            r(0x601EC, 0x74BA8, 4),
            r(0x601F4, 0x74BAC, 4),
            r(0x60208, 0x74B94, 4),
            r(0x60210, D2_CHCR, 4),
            r(0x60224, 0x74A8C, 4),
            r(0x60238, 0x74B88, 4),
            r(0x60240, GP1, 4),
            r(0x600C0, 0x74B88, 4),
            w(0x600C8, GP1, 4, 0x0400_0002),
            r(0x600D0, 0x74B8C, 4),
            w(0x600D8, D2_MADR, 4, OT),
            r(0x600E0, 0x74B90, 4),
            w(0x600E8, D2_BCR, 4, 0),
            r(0x600F0, 0x74B94, 4),
            w(0x600FC, D2_CHCR, 4, 0x0100_0401),
            r(0x60264, 0x74BB0, 4),
            Event::Call(Call::InterruptMask5DE30 {
                pc: 0x60268,
                mode: 0x1234_5678,
            }),
        ]
    );
    assert_eq!(owner.get(0x74BA8, 4), 0);
    assert_eq!(owner.get(D2_MADR, 4), OT);
    assert_eq!(owner.get(D2_BCR, 4), 0);
    assert_eq!(owner.get(D2_CHCR, 4), 0x0100_0401);
}

#[test]
fn callback_entry_returns_dma2_chcr_and_preserves_store_prefix() {
    let mut owner = fixture();
    assert_eq!(execute_callback_600b8(&mut owner, OT), Ok(D2_CHCR));
    let mut bad = fixture();
    bad.put(0x74B90, 4, 0xDEAD_BEEF);
    let error = execute_callback_600b8(&mut bad, OT).unwrap_err();
    assert!(error.to_string().contains("startup GPU queue"));
    assert_eq!(
        bad.completed_writes,
        vec![w(0x600C8, GP1, 4, 0x0400_0002), w(0x600D8, D2_MADR, 4, OT)]
    );
}

#[test]
fn full_ring_waits_pumps_then_enqueues_and_timeout_returns_ffffffff() {
    let mut owner = queued_fixture();
    owner.put(0x74BA8, 4, 63);
    owner.release_full = true;
    assert_eq!(queued(&mut owner), Ok(()));
    assert_eq!(owner.get(0x74BA8, 4), 3);
    assert_eq!(owner.get(0x87D04 + 2 * 96, 4), 0x600B8);
    assert_eq!(owner.get(0x87D08 + 2 * 96, 4), 0x87D10 + 2 * 96);
    assert_eq!(owner.get(0x87D10 + 2 * 96, 4), 0x1122_3344);
    assert_eq!(owner.get(0x87D14 + 2 * 96, 4), 0x5566_7788);
    let service = owner
        .events
        .iter()
        .position(|event| *event == Event::Call(Call::Service60404 { pc: 0x60198 }))
        .unwrap();
    assert_eq!(
        &owner.events[..=service],
        &[
            Event::Call(Call::SyncStart608DC { pc: 0x60178 }),
            r(0x601A4, 0x74BA8, 4),
            r(0x601AC, 0x74BAC, 4),
            Event::Call(Call::SyncPoll60910 { pc: 0x60188 }),
            Event::Call(Call::Service60404 { pc: 0x60198 }),
        ]
    );

    let mut timeout = queued_fixture();
    timeout.put(0x74BA8, 4, 63);
    timeout.poll_result = 1;
    assert_eq!(
        execute_gpu_queue_60154(&mut timeout, 0x600B8, OT, 0, PAYLOAD),
        Ok(u32::MAX)
    );
    assert!(timeout.completed_writes.is_empty());
    assert_eq!(timeout.events.len(), 4);
}

#[test]
fn queued_copy_uses_96_byte_stride_and_delay_store_precedes_reset() {
    let mut owner = queued_fixture();
    owner.put(0x74BA8, 4, 1);
    assert_eq!(queued(&mut owner), Ok(()));
    assert_eq!(owner.get(0x87D70, 4), 0x1122_3344);
    assert_eq!(owner.get(0x87D74, 4), 0x5566_7788);
    assert_eq!(owner.get(0x87D68, 4), 0x87D70);
    assert_eq!(owner.get(0x87D6C, 4), PAYLOAD);
    assert_eq!(owner.get(0x87D64, 4), 0x600B8);
    let advance = owner
        .events
        .iter()
        .position(|event| *event == w(0x603C0, 0x74BA8, 4, 2))
        .unwrap();
    assert_eq!(
        owner.events[advance + 1],
        Event::Call(Call::InterruptMask5DE30 {
            pc: 0x603BC,
            mode: 0x1234_5678,
        })
    );
    assert_eq!(
        owner.events[advance + 2],
        Event::Call(Call::Service60404 { pc: 0x603C4 })
    );
}

#[test]
fn signed_zero_and_negative_counts_select_source_pointer_without_fake_copies() {
    let mut zero = queued_fixture();
    assert_eq!(
        execute_gpu_queue_60154(&mut zero, 0x600B8, OT, 0, PAYLOAD),
        Ok(1)
    );
    assert_eq!(zero.get(0x87D08, 4), OT);
    assert!(!zero.events.iter().any(|event| *event == r(0x602BC, OT, 4)));

    for count in [-1, -3, -4, -5, i32::MIN] {
        let mut negative = queued_fixture();
        assert_eq!(
            execute_gpu_queue_60154(&mut negative, 0x600B8, OT, count, PAYLOAD),
            Ok(1)
        );
        assert_eq!(negative.get(0x87D08, 4), 0x87D10);
        assert!(
            !negative
                .events
                .iter()
                .any(|event| matches!(event, Event::Read(0x602BC, ..)))
        );
        assert_eq!(negative.get(0x74BA8, 4), 1);
    }
}

#[test]
fn null_and_foreign_direct_callbacks_fail_before_callback_hardware_effects() {
    for callback in [0, 0xDEAD_BEEF] {
        let mut owner = fixture();
        let error = execute_gpu_queue_60154(&mut owner, callback, OT, 0, PAYLOAD).unwrap_err();
        assert!(matches!(error, ActorError::Unsupported { .. }));
        assert!(
            error
                .to_string()
                .contains("startup GPU queue direct callback")
        );
        assert_eq!(owner.events.last(), Some(&r(0x60240, GP1, 4)));
        assert!(
            !owner.completed_writes.iter().any(|event| matches!(
                event,
                Event::Write(_, GP1 | D2_MADR | D2_BCR | D2_CHCR, ..)
            ))
        );
        assert_eq!(owner.get(0x74A88, 4), 1);
    }
}

#[test]
fn every_reached_failure_preserves_exact_completed_prefix() {
    assert_every_failure_preserves_prefix(fixture(), direct);
    assert_every_failure_preserves_prefix(queued_fixture(), queued);
    let mut waiting = queued_fixture();
    waiting.put(0x74BA8, 4, 63);
    waiting.release_full = true;
    assert_every_failure_preserves_prefix(waiting, queued);
}

#[test]
fn missing_inputs_and_foreign_hardware_pointers_are_typed_errors() {
    assert!(direct(&mut Owner::default()).is_err());
    let mut owner = fixture();
    owner.put(0x74B88, 4, 0xDEAD_BEEF);
    let error = direct(&mut owner).unwrap_err();
    assert!(matches!(error, ActorError::Unsupported { .. }));
    assert!(error.to_string().contains("startup GPU queue pointer"));
}

#[test]
fn zero_status_jumps_directly_to_gpu_ready_without_queue_gates() {
    let mut owner = fixture();
    owner.put(0x74A81, 1, 0);
    owner.bytes.remove(&0x74A8C);
    assert_eq!(
        execute_gpu_queue_60154(&mut owner, 0x600B8, OT, 0, PAYLOAD),
        Ok(0)
    );
    assert!(owner.events.contains(&w(0x600FC, D2_CHCR, 4, 0x01000401)));
    assert!(
        !owner
            .events
            .iter()
            .any(|e| matches!(e, Event::Call(Call::RegisterCallback5DD8C { .. })))
    );
    assert!(!owner.events.contains(&r(0x601EC, 0x74BA8, 4)));
}

#[test]
fn queued_local_image_keeps_registration_and_rectangle_copy_without_fake_pointer() {
    use hp2_potter_actors::{
        startup_gpu_queue::execute_source_queue_60154,
        startup_gpu_upload::{PixelSource, Rectangle},
    };
    let mut owner = queued_fixture();
    let error = execute_source_queue_60154(
        &mut owner,
        0x5FBA0,
        Rectangle::Local([960, 321, 16, 1]),
        8,
        PixelSource::Local(&[0; 8]),
    )
    .unwrap_err();
    assert!(error.to_string().contains("60378"));
    assert!(
        owner
            .events
            .contains(&Event::Call(Call::RegisterCallback5DD8C {
                pc: 0x60280,
                kind: 2,
                callback: 0x60404
            }))
    );
    assert_eq!(owner.get(0x87D10, 4), 0x014103C0);
    assert_eq!(owner.get(0x87D14, 4), 0x00010010);
    assert_eq!(owner.get(0x87D08, 4), 0x87D10);
    assert!(!owner.bytes.contains_key(&0x87D0C));
    assert!(!owner.bytes.contains_key(&0x87D04));
    assert_eq!(owner.get(0x74BA8, 4), 0);
    assert!(
        !owner
            .events
            .iter()
            .any(|e| matches!(e, Event::Write(0x60378, ..) | Event::Write(0x603C0, ..)))
    );
}

#[test]
fn copied_packet_padding_keeps_unknown_lanes_and_retires_the_destination() {
    struct Partial(Owner);
    impl GenericOwner for Partial {
        fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
            self.0.read8(p, a)
        }
        fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
            self.0.read16(p, a)
        }
        fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
            self.0.read32(p, a)
        }
        fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.0.write(p, a, w, v)
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.0.call(c)
        }
        fn read_copy_word(&mut self, _p: u32, a: u32) -> Result<[Option<u8>; 4], ActorError> {
            Ok(std::array::from_fn(|i| {
                self.0.bytes.get(&(a + i as u32)).copied()
            }))
        }
        fn write_copy_word(
            &mut self,
            _p: u32,
            a: u32,
            b: [Option<u8>; 4],
        ) -> Result<(), ActorError> {
            for (i, v) in b.into_iter().enumerate() {
                match v {
                    Some(v) => {
                        self.0.bytes.insert(a + i as u32, v);
                    }
                    None => {
                        self.0.bytes.remove(&(a + i as u32));
                    }
                }
            }
            Ok(())
        }
    }
    let mut o = Partial(queued_fixture());
    o.0.bytes.remove(&(OT + 2));
    o.0.put(0x87D10, 4, u32::MAX);
    execute_gpu_queue_60154(&mut o, 0x600B8, OT, 8, PAYLOAD).unwrap();
    assert_eq!(o.0.bytes.get(&0x87D10), Some(&0x44));
    assert_eq!(o.0.bytes.get(&0x87D11), Some(&0x33));
    assert!(!o.0.bytes.contains_key(&0x87D12));
    assert_eq!(o.0.bytes.get(&0x87D13), Some(&0x11));
    assert_eq!(o.0.get(0x87D14, 4), 0x5566_7788);
    assert!(o.read32(0, 0x87D10).is_err());
    let mut strict = fixture();
    assert!(strict.write_copy_word(0, OT, [None; 4]).is_err());
}
