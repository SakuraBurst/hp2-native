use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use hp2_potter_actors::sound_command_storage;
use hp2_potter_actors::sound_native_command_mix;
use hp2_potter_actors::sound_native_command_mix::{Mode, dispatch_word};
use sound_command_storage::Store;
use sound_native_command_mix::{Error, GLOBAL_CONTEXT, WholeOwner};

use hp2_potter_actors::sound_native_command_balance::command10_4e5ac;

const DRIVER: u32 = 0x1000;
const COMMAND: u32 = DRIVER + 0x3C;
const CONTEXT: u32 = 0x7000;
const RECORD: u32 = 0x9000;
const DESCRIPTOR: u32 = 0xA000;
const V0: u32 = 0x2000;
const V1: u32 = 0x2054;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Failure(&'static str);
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Failure {}

#[derive(Default, Debug)]
struct Mock {
    bytes: BTreeMap<u32, u8>,
    reads: Vec<(u32, u32, u8)>,
    writes: Vec<(u32, u32, u8, u32)>,
    scripted: BTreeMap<(u32, u32, u8), VecDeque<u32>>,
    store_hooks: BTreeMap<u32, Vec<(u32, u8, u32)>>,
    fail_read: Option<u32>,
    fail_store: Option<u32>,
}

impl Mock {
    fn put(&mut self, address: u32, width: u8, value: u32) {
        for index in 0..u32::from(width) {
            self.bytes
                .insert(address.wrapping_add(index), (value >> (index * 8)) as u8);
        }
    }

    fn get(&self, address: u32, width: u8) -> u32 {
        (0..u32::from(width))
            .map(|index| {
                u32::from(*self.bytes.get(&address.wrapping_add(index)).unwrap()) << (index * 8)
            })
            .sum()
    }

    fn script(&mut self, pc: u32, address: u32, width: u8, values: &[u32]) {
        self.scripted
            .insert((pc, address, width), values.iter().copied().collect());
    }

    fn hook_store(&mut self, pc: u32, address: u32, width: u8, value: u32) {
        self.store_hooks
            .entry(pc)
            .or_default()
            .push((address, width, value));
    }
}

impl WholeOwner for Mock {
    type Error = Failure;

    fn read_bits(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, Self::Error> {
        self.reads.push((pc, address, width));
        if self.fail_read == Some(pc) {
            return Err(Failure("injected read"));
        }
        if let Some(values) = self.scripted.get_mut(&(pc, address, width)) {
            return values.pop_front().ok_or(Failure("empty scripted read"));
        }
        let mut value = 0u32;
        for index in 0..u32::from(width) {
            let byte = self
                .bytes
                .get(&address.wrapping_add(index))
                .ok_or(Failure("unknown or foreign byte"))?;
            value |= u32::from(*byte) << (index * 8);
        }
        Ok(value)
    }

    fn store_bits(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, Self::Error> {
        if self.fail_store == Some(pc) {
            return Err(Failure("injected store"));
        }
        let mut before = [None; 4];
        let mut after = [None; 4];
        for index in 0..u32::from(width) {
            let slot = usize::try_from(index).unwrap();
            before[slot] = self.bytes.get(&address.wrapping_add(index)).copied();
            let byte = (value >> (index * 8)) as u8;
            self.bytes.insert(address.wrapping_add(index), byte);
            after[slot] = Some(byte);
        }
        self.writes.push((pc, address, width, value));
        if let Some(hooks) = self.store_hooks.get(&pc).cloned() {
            for (address, width, value) in hooks {
                self.put(address, width, value);
            }
        }
        Ok(Store {
            pc,
            address,
            width,
            before,
            after,
        })
    }
}

fn base_at(driver: u32, command: u32, record: u32, channels: u32) -> Mock {
    let mut mock = Mock::default();
    mock.put(command.wrapping_add(0x0C), 4, record);
    mock.put(command.wrapping_add(4), 4, 1);
    mock.put(command.wrapping_add(8), 4, 2);
    mock.put(record.wrapping_add(0x3A), 1, 1);
    mock.put(record.wrapping_add(0x3E), 1, channels);
    mock.put(record.wrapping_add(0x1C), 4, 0);
    mock.put(record.wrapping_add(0x3B), 1, 0x80);
    mock.put(record.wrapping_add(0x28), 4, 0x100);
    mock.put(record.wrapping_add(0x2C), 4, 0x100);
    mock.put(record.wrapping_add(0x30), 4, 0xAAAA_AAAA);
    mock.put(record.wrapping_add(0x34), 4, 0xBBBB_BBBB);
    mock.put(record.wrapping_add(0x10), 4, V0);
    mock.put(record.wrapping_add(0x14), 4, V1);
    mock.put(driver.wrapping_add(0x5C), 4, 0x2000);
    mock.put(driver.wrapping_add(0x4C), 4, 1);
    mock.put(GLOBAL_CONTEXT, 4, CONTEXT);
    mock.put(CONTEXT + 0xC0, 4, 0x1000);
    mock.put(CONTEXT + 0xA4, 4, 2);
    mock.put(CONTEXT + 0xBC, 4, 1);
    for voice in [V0, V1] {
        mock.put(voice + 0x1C, 2, 0);
        mock.put(voice + 0x1E, 2, 0);
        mock.put(voice + 0x18, 4, 0x20);
    }
    mock
}

fn base(channels: u32) -> Mock {
    base_at(DRIVER, COMMAND, RECORD, channels)
}

fn run(mut mock: Mock) -> (Mock, Vec<Store>) {
    let mut events = Vec::new();
    command10_4e5ac(&mut mock, DRIVER, COMMAND, &mut |event| events.push(event)).unwrap();
    (mock, events)
}

fn pcs(events: &[Store]) -> Vec<u32> {
    events.iter().map(|event| event.pc).collect()
}

fn read_pcs(mock: &Mock, wanted: u32) -> usize {
    mock.reads.iter().filter(|read| read.0 == wanted).count()
}

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

fn source_word(bytes: &[u8], address: u32) -> u32 {
    let offset = (address as usize) - 0xF800;
    (0..4)
        .map(|index| u32::from(bytes[offset + index]) << (index * 8))
        .sum()
}

#[test]
fn raw_anchors_and_both_mode_tables_match_source() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    assert_eq!(dispatch_word(Mode::Mode0, 10), Some(0x4E5AC));
    assert_eq!(dispatch_word(Mode::Mode1, 10), Some(0x4E5AC));
    for (pc, word) in [
        (0x4E5C4, 0x8CB0_000C),
        (0x4E5C8, 0x8CA2_0004),
        (0x4E5D0, 0xAE02_0030),
        (0x4E5D4, 0x8CA2_0008),
        (0x4E5D8, 0x9203_003A),
        (0x4E5E4, 0xAE02_0034),
        (0x4E61C, 0x0007_21C2),
        (0x4E628, 0x8462_0006),
        (0x4E654, 0x0006_21C3),
        (0x4E6B4, 0xA7A5_0010),
        (0x4E710, 0x8CC2_00BC),
        (0x4E734, 0x8E22_0010),
        (0x4E744, 0x8445_001C),
        (0x4E748, 0x8E22_0010),
        (0x4E758, 0x8444_001E),
        (0x4E764, 0x0065_102A),
        (0x4E770, 0x0045_102A),
        (0x4E790, 0x00A2_102A),
        (0x4E7A8, 0x0064_102A),
        (0x4E7D4, 0x0082_102A),
        (0x4E7E4, 0x9202_003E),
        (0x4E80C, 0x8E24_0010),
        (0x4E810, 0x2631_0004),
        (0x4E81C, 0x9202_003E),
        (0x4E830, 0x8E02_001C),
        (0x4E83C, 0xAE02_001C),
    ] {
        assert_eq!(source_word(&bytes, pc), word, "source word at {pc:05X}");
    }
}

#[test]
fn entry_delay_store_precedes_state_zero_return_and_zero_channels_still_set_flag40() {
    let mut stopped = base(1);
    stopped.put(RECORD + 0x3A, 1, 0);
    let (stopped, events) = run(stopped);
    assert_eq!(pcs(&events), [0x4E5D0, 0x4E5E4]);
    assert_eq!(stopped.get(RECORD + 0x30, 4), 1);
    assert_eq!(stopped.get(RECORD + 0x34, 4), 2);
    assert_eq!(stopped.get(RECORD + 0x1C, 4), 0);
    assert!(!stopped.reads.iter().any(|read| read.0 == 0x4E5E8));

    let (empty, events) = run(base(0));
    assert_eq!(pcs(&events), [0x4E5D0, 0x4E5E4, 0x4E83C]);
    assert_eq!(empty.get(RECORD + 0x1C, 4), 0x40);
    assert!(!empty.reads.iter().any(|read| read.0 == 0x4E5FC));
}

#[test]
fn mode1_uses_entry_balances_stereo_and_live_count_reloads() {
    let (mock, events) = run(base(2));
    assert_eq!(mock.get(V0 + 0x1C, 2), 0x4000);
    assert_eq!(mock.get(V0 + 0x1E, 2), 0);
    assert_eq!(mock.get(V1 + 0x1C, 2), 0);
    assert_eq!(mock.get(V1 + 0x1E, 2), 0x8000);
    assert_eq!(mock.get(RECORD + 0x1C, 4), 0x40);
    assert_eq!(
        pcs(&events),
        [
            0x4E5D0, 0x4E5E4, 0x4DC7C, 0x4DC84, 0x4DCA0, 0x4DCA8, 0x4E83C,
        ]
    );
    assert_eq!(read_pcs(&mock, 0x4E7E4), 2);
    assert_eq!(read_pcs(&mock, 0x4E81C), 2);
    assert!(!mock.reads.iter().any(|read| read.0 == 0x4E620));
    assert!(!mock.reads.iter().any(|read| read.0 == 0x4E720));
}

#[test]
fn mode0_context90_selects_shift_and_descriptor8_skips_c0() {
    let mut scaled = base(1);
    scaled.put(DRIVER + 0x5C, 4, 0x1000);
    scaled.put(RECORD + 0x3B, 1, 0xFF);
    scaled.put(DRIVER + 0x4C, 4, 0);
    scaled.put(RECORD + 0x44, 4, DESCRIPTOR);
    scaled.put(DESCRIPTOR + 6, 2, 0xFFFE);
    scaled.put(DESCRIPTOR + 8, 2, 0);
    scaled.put(CONTEXT + 0x90, 4, 4);
    scaled.put(CONTEXT + 0xC0, 4, 0x800);
    scaled.put(CONTEXT + 0xA4, 4, 1);
    scaled.put(RECORD + 0x28, 4, 0x1000);
    scaled.put(RECORD + 0x2C, 4, 0x1000);
    scaled.hook_store(0x4E5E4, RECORD + 0x34, 4, u32::MAX);
    let (scaled, _) = run(scaled);
    assert_eq!(scaled.get(V0 + 0x1C, 2), 0x0400);
    assert_eq!(scaled.get(V0 + 0x1E, 2), 0x0400);
    assert!(scaled.reads.contains(&(0x4E628, DESCRIPTOR + 6, 2)));
    assert!(scaled.reads.contains(&(0x4E640, CONTEXT + 0x90, 4)));

    let mut looped = base(1);
    looped.put(DRIVER + 0x5C, 4, 0x1000);
    looped.put(RECORD + 0x3B, 1, 0xFF);
    looped.put(DRIVER + 0x4C, 4, 0);
    looped.put(RECORD + 0x44, 4, DESCRIPTOR);
    looped.put(DESCRIPTOR + 6, 2, 0xFFFE);
    looped.put(DESCRIPTOR + 8, 2, 8);
    looped.put(CONTEXT + 0x90, 4, 0);
    looped.put(CONTEXT + 0xA4, 4, 1);
    looped.put(RECORD + 0x28, 4, 0x1000);
    looped.put(RECORD + 0x2C, 4, 0x1000);
    looped.hook_store(0x4E5E4, RECORD + 0x34, 4, 1);
    let (looped, _) = run(looped);
    assert_eq!(looped.get(V0 + 0x1C, 2), 0x1000);
    assert_eq!(looped.get(V0 + 0x1E, 2), 0x1000);
    assert!(!looped.reads.iter().any(|read| read.0 == 0x4E66C));
    assert!(!looped.reads.iter().any(|read| read.0 == 0x4E674));
}

#[test]
fn mode0_clear_context_flag_rereads_balance_and_record_flag_gates_smoothing() {
    let mut mock = base(1);
    mock.put(DRIVER + 0x5C, 4, 0x1000);
    mock.put(RECORD + 0x3B, 1, 0xFF);
    mock.put(DRIVER + 0x4C, 4, 0);
    mock.put(RECORD + 0x44, 4, DESCRIPTOR);
    mock.put(DESCRIPTOR + 6, 2, 0xFFFE);
    mock.put(DESCRIPTOR + 8, 2, 0);
    mock.put(CONTEXT + 0x90, 4, 0);
    mock.put(CONTEXT + 0xC0, 4, 0x800);
    mock.put(RECORD + 0x28, 4, 0x1000);
    mock.put(RECORD + 0x2C, 4, 0x1000);
    mock.hook_store(0x4E5D0, RECORD + 0x30, 4, u32::MAX);
    mock.hook_store(0x4E5E4, RECORD + 0x34, 4, 1);
    let (mock, _) = run(mock);
    assert_eq!(mock.get(V0 + 0x1C, 2), 0x0800);
    assert_eq!(mock.get(V0 + 0x1E, 2), 0xF800);
    assert!(mock.reads.contains(&(0x4E66C, GLOBAL_CONTEXT, 4)));
    assert!(mock.reads.contains(&(0x4E674, CONTEXT + 0xC0, 4)));

    let mut disabled = base(1);
    disabled.put(CONTEXT + 0xBC, 4, 0);
    disabled.put(RECORD + 0x1C, 4, 0);
    let (disabled, _) = run(disabled);
    assert_eq!(disabled.get(V0 + 0x1C, 2), 0x4000);
    assert_eq!(disabled.get(V0 + 0x1E, 2), 0x8000);
    assert_eq!(read_pcs(&disabled, 0x4E720), 1);
    assert!(!disabled.reads.iter().any(|read| read.0 == 0x4E734));
}

fn smoothing_case(cached_left: u32, cached_right: u32) -> (u32, u32) {
    let mut mock = base(1);
    mock.put(CONTEXT + 0xBC, 4, 0);
    mock.put(RECORD + 0x1C, 4, 0x40);
    mock.put(V0 + 0x1C, 2, cached_left);
    mock.put(V0 + 0x1E, 2, cached_right);
    let (mock, _) = run(mock);
    (mock.get(V0 + 0x1C, 2), mock.get(V0 + 0x1E, 2))
}

#[test]
fn smoothing_clamps_only_beyond_signed_256_thresholds() {
    assert_eq!(smoothing_case(0, 0), (0x0100, 0xFF00));
    assert_eq!(smoothing_case(0x4200, 0x7F00), (0x4100, 0x7E00));
    assert_eq!(smoothing_case(0x3F00, 0x8100), (0x4000, 0x8000));
    assert_eq!(smoothing_case(0x4100, 0x7FFF), (0x4000, 0x7EFF));
}

#[test]
fn smoothing_null_and_reread_rules_do_not_substitute_zero_targets() {
    let mut initial_null = base(1);
    initial_null.put(CONTEXT + 0xBC, 4, 0);
    initial_null.put(RECORD + 0x1C, 4, 0x40);
    initial_null.script(0x4E734, RECORD + 0x10, 4, &[0]);
    let (initial_null, _) = run(initial_null);
    assert_eq!(initial_null.get(V0 + 0x1C, 2), 0x0100);
    assert_eq!(initial_null.get(V0 + 0x1E, 2), 0xFF00);
    assert!(!initial_null.reads.iter().any(|read| read.0 == 0x4E744));
    assert!(!initial_null.reads.iter().any(|read| read.0 == 0x4E748));
    assert!(!initial_null.reads.iter().any(|read| read.0 == 0x4E758));

    let mut reread_null = base(1);
    reread_null.put(CONTEXT + 0xBC, 4, 0);
    reread_null.put(RECORD + 0x1C, 4, 0x40);
    reread_null.put(V0 + 0x1C, 2, 0);
    reread_null.script(0x4E748, RECORD + 0x10, 4, &[0]);
    let (reread_null, _) = run(reread_null);
    assert_eq!(reread_null.get(V0 + 0x1C, 2), 0x0100);
    assert_eq!(reread_null.get(V0 + 0x1E, 2), 0xFF00);
    assert_eq!(read_pcs(&reread_null, 0x4E748), 1);
    assert!(!reread_null.reads.iter().any(|read| read.0 == 0x4E758));
}

#[test]
fn current_voice_alias_rereads_and_changed_second_voice_are_source_ordered() {
    let mut mock = base(2);
    mock.put(CONTEXT + 0xBC, 4, 0);
    mock.put(RECORD + 0x1C, 4, 0x40);
    mock.put(V0 + 0x1C, 2, 0x3F00);
    mock.put(V1 + 0x1E, 2, 0x8100);
    mock.script(0x4E748, RECORD + 0x10, 4, &[V1]);
    mock.script(0x4E748, RECORD + 0x14, 4, &[0]);
    let (mock, _) = run(mock);
    assert!(mock.reads.contains(&(0x4E744, V0 + 0x1C, 2)));
    assert!(mock.reads.contains(&(0x4E758, V1 + 0x1E, 2)));
    for pc in [0x4E734, 0x4E748, 0x4E80C] {
        assert!(mock.reads.contains(&(pc, RECORD + 0x10, 4)));
        assert!(mock.reads.contains(&(pc, RECORD + 0x14, 4)));
    }
    assert_eq!(read_pcs(&mock, 0x4E758), 1);
}

#[test]
fn voice_leaf_mutations_grow_live_count_and_null_next_voice_still_finishes() {
    let mut mock = base(1);
    mock.put(RECORD + 0x14, 4, 0);
    mock.hook_store(0x4DC84, RECORD + 0x3E, 1, 2);
    let (mock, _) = run(mock);
    assert_eq!(read_pcs(&mock, 0x4E7E4), 2);
    assert_eq!(read_pcs(&mock, 0x4E81C), 2);
    assert_eq!(read_pcs(&mock, 0x4E5FC), 2);
    assert!(mock.reads.contains(&(0x4E80C, RECORD + 0x14, 4)));
    assert!(!mock.reads.iter().any(|read| read.1 == V1 + 0x1C));
    assert_eq!(mock.get(RECORD + 0x1C, 4), 0x40);
}

#[test]
fn signed_low_wrapping_abs8000_and_wrapping_addresses_match_raw_widths() {
    let mut wrapped = base(1);
    wrapped.put(DRIVER + 0x5C, 4, 0x7FFF_FFFF);
    wrapped.put(RECORD + 0x3B, 1, 0xFF);
    wrapped.hook_store(0x4E5E4, RECORD + 0x34, 4, 2);
    let (wrapped, _) = run(wrapped);
    assert_eq!(wrapped.get(V0 + 0x1C, 2), 0xFFFC);
    assert_eq!(wrapped.get(V0 + 0x1E, 2), 0xFFF8);

    let mut abs = base(1);
    abs.put(CONTEXT + 0xA4, 4, 1);
    let (abs, _) = run(abs);
    assert_eq!(abs.get(V0 + 0x1E, 2), 0x8000);

    let driver = 0xFFFF_FFA0;
    let command = 0xFFFF_FFFC;
    let mut mock = base_at(driver, command, RECORD, 1);
    let mut events = Vec::new();
    command10_4e5ac(&mut mock, driver, command, &mut |event| events.push(event)).unwrap();
    assert!(mock.reads.contains(&(0x4E5C8, 0, 4)));
    assert!(mock.reads.contains(&(0x4E5D4, 4, 4)));
    assert!(mock.reads.contains(&(0x4E5C4, 8, 4)));
    assert!(mock.reads.contains(&(0x4E600, 0xFFFF_FFFC, 4)));
    assert!(mock.reads.contains(&(0x4E610, 0xFFFF_FFEC, 4)));
    assert_eq!(
        pcs(&events),
        [
            0x4E5D0, 0x4E5E4, 0x4DC7C, 0x4DC84, 0x4DCA0, 0x4DCA8, 0x4E83C,
        ]
    );
}

#[test]
fn failures_keep_completed_prefix_and_share_mix_error_prefix() {
    let mut delay = base(1);
    delay.fail_store = Some(0x4E5E4);
    let mut events = Vec::new();
    let error =
        command10_4e5ac(&mut delay, DRIVER, COMMAND, &mut |event| events.push(event)).unwrap_err();
    assert!(matches!(
        error,
        Error::Access {
            pc: 0x4E5E4,
            address,
            width: 4,
            ..
        } if address == RECORD + 0x34
    ));
    assert_eq!(pcs(&events), [0x4E5D0]);
    assert_eq!(delay.get(RECORD + 0x30, 4), 1);
    assert_eq!(delay.get(RECORD + 0x34, 4), 0xBBBB_BBBB);
    assert!(!delay.reads.iter().any(|read| read.0 == 0x4E5E8));

    let mut read = base(1);
    read.fail_read = Some(0x4E710);
    let error = command10_4e5ac(&mut read, DRIVER, COMMAND, &mut |_| {}).unwrap_err();
    assert_eq!(
        error.to_string(),
        "native command mix access at 4E710, 0x000070BC/4: injected read"
    );

    let mut finish = base(1);
    finish.fail_store = Some(0x4E83C);
    let mut events = Vec::new();
    let error = command10_4e5ac(&mut finish, DRIVER, COMMAND, &mut |event| {
        events.push(event)
    })
    .unwrap_err();
    assert!(matches!(error, Error::Access { pc: 0x4E83C, .. }));
    assert_eq!(finish.get(RECORD + 0x1C, 4), 0);
    assert_eq!(events.last().map(|event| event.pc), Some(0x4DCA8));
}
