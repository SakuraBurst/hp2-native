#![allow(clippy::indexing_slicing, clippy::unwrap_used)]

use std::collections::BTreeMap;

use hp2_potter_actors::ActorError;
use hp2_potter_actors::startup_gpu_control::{
    Call, GenericOwner, execute_clear_ot_5ea00, execute_display_env_5ec38,
};

const DISPLAY: u32 = 0x90000;
const OT: u32 = 0x91000;
const DISPATCH: u32 = 0x74A78;
const TABLE: u32 = 0x74A38;
const CACHE: u32 = 0x74AEC;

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

#[derive(Clone, Default)]
struct Owner {
    bytes: BTreeMap<u32, u8>,
    events: Vec<Event>,
    completed_writes: Vec<Event>,
    fail_at: Option<usize>,
    mutate_on_call: Option<(u32, u32, u32)>,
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
    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        self.events.push(Event::Call(call));
        if self.fail_at == Some(self.events.len() - 1) {
            return Err(ActorError::Range(format!("injected call {:X}", call.pc())));
        }
        if let Some((pc, address, value)) = self.mutate_on_call
            && pc == call.pc()
        {
            self.put(address, 4, value);
        }
        Ok(())
    }
}

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn raw_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address - 0xF800) as usize;
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn fixture() -> Owner {
    let mut owner = Owner::default();
    owner.put(DISPATCH, 4, TABLE);
    owner.put(TABLE + 0x10, 4, 0x6005C);
    owner.put(TABLE + 0x2C, 4, 0x5F890);
    owner.put(0x74A7C, 4, 0x60D9C);
    owner.put(0x74B88, 4, 0x1F801814);
    owner.put(0x74A82, 1, 0);
    owner.put(0x74A83, 1, 0);
    owner.put(0x75614, 4, 0);
    for (index, (start, end)) in [
        (590, 3150),
        (600, 3160),
        (539, 3227),
        (615, 3175),
        (620, 3180),
        (610, 3170),
        (624, 3184),
        (560, 3248),
        (635, 3195),
        (640, 3200),
    ]
    .into_iter()
    .enumerate()
    {
        owner.put(0x74B54 + index as u32 * 4, 2, start);
        owner.put(0x74B56 + index as u32 * 4, 2, end);
    }
    for (index, value) in [10, 8, 7, 5, 4].into_iter().enumerate() {
        owner.put(0x74B7C + index as u32, 1, value);
    }
    for offset in 0..20 {
        owner.put(DISPLAY + offset, 1, 0);
        owner.put(CACHE + offset, 1, 0);
    }
    owner.put(DISPLAY + 2, 2, 256);
    owner.put(DISPLAY + 4, 2, 512);
    owner.put(DISPLAY + 6, 2, 240);
    owner
}

fn gp1_events(owner: &Owner) -> Vec<(u32, u32)> {
    owner
        .events
        .iter()
        .filter_map(|event| match event {
            Event::Call(Call::Gp1 { pc, command, .. }) => Some((*pc, *command)),
            _ => None,
        })
        .collect()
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

fn clear(owner: &mut Owner) -> Result<(), ActorError> {
    execute_clear_ot_5ea00(owner, OT, 0x400)
}
fn display(owner: &mut Owner) -> Result<(), ActorError> {
    execute_display_env_5ec38(owner, DISPLAY)
}

#[test]
fn raw_anchors_and_initialized_dispatch_table_match_actual_addresses() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (pc, expected) in [
        (0x5EA04, 0x90424A82),
        (0x5EA2C, 0x2484BD50),
        (0x5EA38, 0x8C424A7C),
        (0x5EA4C, 0x8C424A78),
        (0x5EA54, 0x8C42002C),
        (0x5EA5C, 0x0040F809),
        (0x5EA8C, 0xACA30000),
        (0x5EA94, 0xAC450000),
        (0x5EC58, 0x92420000),
        (0x5EC70, 0x2484BDB0),
        (0x5ECB4, 0x0040F809),
        (0x5ED38, 0xA2220012),
        (0x5EE0C, 0x0040F809),
        (0x5EE18, 0xA2220012),
        (0x5F0CC, 0x0040F809),
        (0x5F0F8, 0x0040F809),
        (0x5F10C, 0x0C019657),
        (0x5F890, 0x27BDFFE0),
        (0x5F8E0, 0xAC640000),
        (0x5F8F0, 0xAC500000),
        (0x5F904, 0xAC430000),
        (0x60060, 0x8C424B88),
        (0x6006C, 0xAC440000),
        (0x6596C, 0x90A20000),
        (0x65978, 0xA0820000),
    ] {
        assert_eq!(raw_word(&bytes, pc), expected, "raw word {pc:05X}");
    }
    assert_eq!(raw_word(&bytes, 0x74A78), TABLE);
    assert_eq!(raw_word(&bytes, 0x74A48), 0x6005C);
    assert_eq!(raw_word(&bytes, 0x74A64), 0x5F890);
    assert_eq!(raw_word(&bytes, 0x74A7C), 0x60D9C);
    assert_eq!(raw_word(&bytes, 0x74B88), 0x1F801814);
    assert_eq!(raw_word(&bytes, 0x74B98), 0x1F8010E0);
    assert_eq!(raw_word(&bytes, 0x74B9C), 0x1F8010E4);
    assert_eq!(raw_word(&bytes, 0x74BA0), 0x1F8010E8);
    assert_eq!(raw_word(&bytes, 0x74BA4), 0x1F8010F0);
}

#[test]
fn clear_ot_preserves_dma_arguments_and_both_terminator_writes() {
    let mut owner = fixture();
    clear(&mut owner).unwrap();
    assert_eq!(owner.get(0x74B40, 4), 0x04074B2C);
    assert_eq!(owner.get(OT, 4), 0x00074B40);
    assert_eq!(
        owner.events,
        vec![
            r(0x5EA04, 0x74A82, 1),
            r(0x5EA4C, DISPATCH, 4),
            r(0x5EA54, TABLE + 0x2C, 4),
            Event::Call(Call::ClearOtDma5F890 {
                pc: 0x5EA5C,
                ot: OT,
                length: 0x400,
            }),
            w(0x5EA8C, 0x74B40, 4, 0x04074B2C),
            w(0x5EA94, OT, 4, 0x00074B40),
        ]
    );
}

#[test]
fn clear_status_report_has_actual_format_and_precedes_dma() {
    let mut owner = fixture();
    owner.put(0x74A82, 1, 2);
    clear(&mut owner).unwrap();
    assert_eq!(
        owner.events[..4],
        [
            r(0x5EA04, 0x74A82, 1),
            r(0x5EA38, 0x74A7C, 4),
            Event::Call(Call::Report60D9C {
                pc: 0x5EA40,
                format: 0x7BD50,
                display: OT,
                length: Some(0x400),
            }),
            r(0x5EA4C, DISPATCH, 4),
        ]
    );
}

#[test]
fn clear_foreign_targets_do_not_call_or_write_terminators() {
    let mut owner = fixture();
    owner.put(TABLE + 0x2C, 4, 0x12345678);
    let error = clear(&mut owner).unwrap_err();
    assert!(matches!(error, ActorError::Unsupported { .. }));
    assert!(owner.completed_writes.is_empty());
    assert!(
        !owner
            .events
            .iter()
            .any(|event| matches!(event, Event::Call(_)))
    );

    let mut owner = fixture();
    owner.put(0x74A82, 1, 2);
    owner.put(0x74A7C, 4, 0x12345678);
    assert!(matches!(
        clear(&mut owner),
        Err(ActorError::Unsupported { .. })
    ));
    assert!(owner.completed_writes.is_empty());
}

#[test]
fn clear_every_failure_preserves_exact_completed_prefix() {
    assert_every_failure_preserves_prefix(fixture(), clear);
    let mut reported = fixture();
    reported.put(0x74A82, 1, 0xFF);
    assert_every_failure_preserves_prefix(reported, clear);
}

#[test]
fn ordinary_ntsc_display_emits_all_commands_and_twenty_cache_stores() {
    let mut owner = fixture();
    display(&mut owner).unwrap();
    assert_eq!(
        gp1_events(&owner),
        vec![
            (0x5ECB4, 0x05040000),
            (0x5EE0C, 0x08000002),
            (0x5F0CC, 0x06C67267),
            (0x5F0F8, 0x07040010),
        ]
    );
    for event in owner.events.iter().filter_map(|event| match event {
        Event::Call(Call::Gp1 {
            writer_pc, address, ..
        }) => Some((*writer_pc, *address)),
        _ => None,
    }) {
        assert_eq!(event, (0x6006C, 0x1F801814));
    }
    let cache_writes: Vec<_> = owner
        .completed_writes
        .iter()
        .filter(|event| matches!(event, Event::Write(0x65978, ..)))
        .collect();
    assert_eq!(cache_writes.len(), 20);
    assert_eq!(owner.get(DISPLAY + 0x12, 1), 0);
    for offset in 0..20 {
        assert_eq!(owner.get(CACHE + offset, 1), owner.get(DISPLAY + offset, 1));
    }
}

#[test]
fn display_status_report_uses_seven_bdb0_not_an_invented_high_address() {
    let mut owner = fixture();
    owner.put(0x74A82, 1, 3);
    display(&mut owner).unwrap();
    assert_eq!(
        owner.events[2],
        Event::Call(Call::Report60D9C {
            pc: 0x5EC80,
            format: 0x7BDB0,
            display: DISPLAY,
            length: None,
        })
    );
}

#[test]
fn display_origin_masks_both_unsigned_halfwords() {
    let mut owner = fixture();
    owner.put(DISPLAY, 2, 0xFC01);
    owner.put(DISPLAY + 2, 2, 0xFE02);
    display(&mut owner).unwrap();
    assert_eq!(gp1_events(&owner)[0], (0x5ECB4, 0x05080801));
}

#[test]
fn signed_width_height_and_mode_flag_branches_cover_boundaries() {
    for (width, bits) in [
        (0x8000u16, 0),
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
        let mut owner = fixture();
        owner.put(DISPLAY + 4, 2, u32::from(width));
        display(&mut owner).unwrap();
        assert_eq!(
            gp1_events(&owner)[1],
            (0x5EE0C, 0x08000000 | bits),
            "width {width:04X}"
        );
    }
    for (video, height, extra) in [
        (0, 256, 0),
        (0, 257, 0x24),
        (1, 288, 0),
        (1, 289, 0x24),
        (2, 288, 0),
        (2, 289, 0x24),
    ] {
        let mut owner = fixture();
        owner.put(0x75614, 4, video);
        owner.put(DISPLAY + 6, 2, height);
        display(&mut owner).unwrap();
        let video_bit = if video == 1 { 8 } else { 0 };
        assert_eq!(
            gp1_events(&owner)[1],
            (0x5EE0C, 0x08000002 | video_bit | extra),
            "video {video}, height {height}"
        );
    }
    let mut owner = fixture();
    owner.put(0x75614, 4, 0xFFFFFF01);
    owner.put(0x74A83, 1, 1);
    owner.put(DISPLAY + 4, 2, 640);
    owner.put(DISPLAY + 6, 2, 480);
    owner.put(DISPLAY + 0x10, 1, 2);
    owner.put(DISPLAY + 0x11, 1, 1);
    display(&mut owner).unwrap();
    assert_eq!(gp1_events(&owner)[1], (0x5EE0C, 0x080000BF));
    assert_eq!(gp1_events(&owner)[2], (0x5F0CC, 0x06C80280));
    assert_eq!(gp1_events(&owner)[3], (0x5F0F8, 0x07040C13));
}

#[test]
fn cache_gates_skip_only_their_source_regions() {
    let mut cached = fixture();
    for offset in 0..20 {
        let value = cached.get(DISPLAY + offset, 1);
        cached.put(CACHE + offset, 1, value);
    }
    cached.put(DISPLAY + 0x12, 1, 7);
    cached.put(CACHE + 0x12, 1, 7);
    display(&mut cached).unwrap();
    assert_eq!(gp1_events(&cached), vec![(0x5ECB4, 0x05040000)]);
    assert!(
        !cached
            .events
            .iter()
            .any(|event| matches!(event, Event::Read(0x67A0C, ..)))
    );
    assert_eq!(
        cached
            .completed_writes
            .iter()
            .filter(|event| matches!(event, Event::Write(0x65978, ..)))
            .count(),
        20
    );

    let mut ranges_only = fixture();
    for offset in 0..20 {
        let value = ranges_only.get(DISPLAY + offset, 1);
        ranges_only.put(CACHE + offset, 1, value);
    }
    ranges_only.put(DISPLAY + 0x12, 1, 8);
    ranges_only.put(CACHE + 0x12, 1, 8);
    display(&mut ranges_only).unwrap();
    assert_eq!(gp1_events(&ranges_only).len(), 3);
    assert_eq!(gp1_events(&ranges_only)[0].0, 0x5ECB4);
    assert_eq!(gp1_events(&ranges_only)[1].0, 0x5F0CC);
    assert_eq!(gp1_events(&ranges_only)[2].0, 0x5F0F8);
}

#[test]
fn display_reloads_and_rejects_a_target_changed_by_previous_gp1() {
    let mut owner = fixture();
    owner.mutate_on_call = Some((0x5ECB4, TABLE + 0x10, 0xDEADBEEF));
    let error = display(&mut owner).unwrap_err();
    assert!(matches!(error, ActorError::Unsupported { .. }));
    assert_eq!(gp1_events(&owner), vec![(0x5ECB4, 0x05040000)]);
    assert!(
        !owner
            .completed_writes
            .iter()
            .any(|event| matches!(event, Event::Write(0x5EE18, ..)))
    );
}

#[test]
fn display_every_failure_preserves_exact_completed_prefix() {
    assert_every_failure_preserves_prefix(fixture(), display);
}
