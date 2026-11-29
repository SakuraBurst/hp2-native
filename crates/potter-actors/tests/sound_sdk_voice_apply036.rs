//! Hand-built attribute/device checks for source `66F2C`, `664CC`, `6F56C` and `6E978`.
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;
use hp2_potter_actors::sound_sdk_voice::PitchTables;
use hp2_potter_actors::sound_sdk_voice_apply::{
    self as sdk, Attr, Error, Globals, StatusError, StatusOutput,
};
use std::cell::RefCell;

fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}

struct Raw {
    bytes: [Option<u8>; 0x40],
    reads: RefCell<Vec<(u32, u32, u8)>>,
    fail: Option<u32>,
}
impl Default for Raw {
    fn default() -> Self {
        Self {
            bytes: [Some(0); 0x40],
            reads: RefCell::new(Vec::new()),
            fail: None,
        }
    }
}
impl Raw {
    fn set(&mut self, offset: usize, width: usize, value: u32) {
        for (target, source) in self.bytes[offset..offset + width]
            .iter_mut()
            .zip(value.to_le_bytes())
        {
            *target = Some(source);
        }
    }
    fn read(&self, pc: u32, offset: u32, width: u8) -> Result<u32, &'static str> {
        if self.fail == Some(pc) {
            return Err("attribute");
        }
        self.reads.borrow_mut().push((pc, offset, width));
        let mut value = 0u32;
        for (shift, byte) in (0..32)
            .step_by(8)
            .zip(&self.bytes[offset as usize..offset as usize + usize::from(width)])
        {
            value |= u32::from(byte.ok_or("unknown attribute")?) << shift;
        }
        Ok(value)
    }
}
impl Attr for Raw {
    type Error = &'static str;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.read(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        self.read(pc, offset, 4)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Access {
    Read(u32, u32, u16),
    Write(u32, u32, u16),
}
struct Registers {
    words: [u16; 0x180],
    accesses: Vec<Access>,
    fail: Option<u32>,
}
impl Default for Registers {
    fn default() -> Self {
        Self {
            words: [0; 0x180],
            accesses: Vec::new(),
            fail: None,
        }
    }
}
impl Device for Registers {
    type Error = &'static str;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        if self.fail == Some(pc) {
            return Err("device");
        }
        let value = self.words[offset as usize];
        self.accesses.push(Access::Read(pc, offset, value));
        Ok(value)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("device");
        }
        self.words[offset as usize] = value;
        self.accesses.push(Access::Write(pc, offset, value));
        Ok(())
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("unexpected diagnostic")
    }
}

#[derive(Default)]
struct PitchBases {
    words: [u16; 24],
    accesses: Vec<Access>,
    fail: Option<u32>,
}
impl PitchBases {
    fn index(address: u32) -> usize {
        assert!((0x75A98..0x75AC8).contains(&address) && address.is_multiple_of(2));
        ((address - 0x75A98) / 2) as usize
    }
}
impl Globals for PitchBases {
    type Error = &'static str;
    fn half(&self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        if self.fail == Some(pc) {
            return Err("global");
        }
        let value = self.words[Self::index(address)];
        // The fixture uses interior access only for completed-event checks through device order;
        // global values themselves remain the one mutable owner passed to apply.
        assert_eq!(pc, 0x66FD4);
        Ok(value)
    }
    fn store_half(&mut self, pc: u32, address: u32, value: u16) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("global");
        }
        self.words[Self::index(address)] = value;
        self.accesses.push(Access::Write(pc, address, value));
        Ok(())
    }
}

fn run(
    raw: &Raw,
    globals: &mut PitchBases,
    device: &mut Registers,
) -> Result<u32, Error<&'static str, &'static str, &'static str>> {
    let source = source();
    sdk::apply(
        raw,
        globals,
        &SdkTransfer::from_us_gam(&source).unwrap(),
        &PitchTables::from_us_gam(&source).unwrap(),
        device,
    )
}

fn selected(bit: u32) -> Raw {
    let mut raw = Raw::default();
    raw.set(0, 4, 1);
    raw.set(4, 4, bit);
    raw
}

#[test]
fn every_primary_attribute_branch_and_zero_mask_execute_all_24_voices() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for bit in [
        0x10, 0x40, 0x20, 1, 2, 0x80, 0x10000, 0x20000, 0x40000, 0x800, 0x1000, 0x2000, 0x4000,
        0x8000,
    ] {
        let raw = selected(bit);
        let mut globals = PitchBases::default();
        let mut device = Registers::default();
        assert_eq!(run(&raw, &mut globals, &mut device), Ok(1), "bit {bit:X}");
        assert!(
            !device.accesses.is_empty() || !globals.accesses.is_empty(),
            "bit {bit:X}"
        );
    }

    let mut raw = Raw::default();
    raw.set(0, 4, 0x00FF_FFFF);
    for (offset, width, value) in [
        (0x14, 2, 0x2345),
        (0x18, 2, 0x3C00),
        (0x16, 2, 0x3C00),
        (8, 2, 0x81),
        (0xC, 2, 1),
        (0xA, 2, 0xFFFF),
        (0xE, 2, 0),
        (0x1C, 4, 0x100),
        (0x20, 4, 0x200),
        (0x3A, 2, 0x1234),
        (0x3C, 2, 0x5678),
        (0x30, 2, 200),
        (0x24, 4, 5),
        (0x32, 2, 20),
        (0x34, 2, 200),
        (0x28, 4, 7),
        (0x36, 2, 40),
        (0x2C, 4, 7),
        (0x38, 2, 20),
    ] {
        raw.set(offset, width, value);
    }
    let mut globals = PitchBases::default();
    let mut device = Registers::default();
    assert_eq!(run(&raw, &mut globals, &mut device), Ok(1));
    assert_eq!(
        raw.reads
            .borrow()
            .iter()
            .filter(|(pc, _, _)| *pc == 0x66F68)
            .count(),
        24
    );
    assert_eq!(globals.words, [0x3C00; 24]);
    assert_eq!(globals.accesses.len(), 24);
    assert_eq!(
        device
            .accesses
            .iter()
            .filter(|event| matches!(event, Access::Write(..)))
            .count(),
        24 * 13
    );
    assert_eq!(
        device
            .accesses
            .iter()
            .filter(|event| matches!(event, Access::Read(..)))
            .count(),
        24 * 5
    );
    for voice in 0..24u32 {
        let base = (voice * 16) as usize;
        assert_eq!(device.words[base], 0x807F);
        assert_eq!(device.words[base + 2], 0x7FFF);
        assert_eq!(device.words[base + 4], 0x1000);
        assert_eq!(device.words[base + 6], 0x20);
        assert_eq!(device.words[base + 8], 0xFFFF);
        assert_eq!(device.words[base + 0xA], 0xDFFF);
        assert_eq!(device.words[base + 0xE], 0x40);
    }
}

#[test]
fn fixed_and_sweep_volumes_use_signed_source_clamps_for_both_channels() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for right in [false, true] {
        for mode in 0u16..=8 {
            for value in [0, 1, 127, 128, 0x7FFF, 0x8000, 0xFFFF] {
                let mut raw = selected(if right { 0xA } else { 5 });
                raw.set(if right { 0xA } else { 8 }, 2, u32::from(value));
                raw.set(if right { 0xE } else { 0xC }, 2, u32::from(mode));
                let mut device = Registers::default();
                assert_eq!(run(&raw, &mut PitchBases::default(), &mut device), Ok(1));
                let expected = if (1..=7).contains(&mode) {
                    (0x7000 + mode * 0x1000) | (value as i16).clamp(0, 127) as u16
                } else {
                    value & 0x7FFF
                };
                assert_eq!(device.words[if right { 2 } else { 0 }], expected);
            }
        }
    }
}

#[test]
fn note_conversion_and_address_rounding_have_independent_actual_register_results() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = source();
    for (address, expected) in [
        (0x7A7DC, 0x8000),
        (0x7A7DE, 0x879C),
        (0x7A7F4, 0x8000),
        (0x7A8F2, 0x878C),
    ] {
        let i = address - 0xF800;
        assert_eq!(u16::from_le_bytes([bytes[i], bytes[i + 1]]), expected);
    }
    for (base, note, expected) in [
        (0x3C00, 0x3C00, 0x1000),
        (0x3C00, 0x3D00, 0x10F4),
        (0x3C7F, 0x3C00, 0x10F2),
        (0, 0, 0x1000),
    ] {
        let mut raw = selected(0x60);
        raw.set(0x18, 2, base);
        raw.set(0x16, 2, note);
        let mut device = Registers::default();
        assert_eq!(run(&raw, &mut PitchBases::default(), &mut device), Ok(1));
        assert_eq!(device.words[4], expected);
    }
    let mut raw = selected(0x10080);
    raw.set(0x1C, 4, 0x101);
    raw.set(0x20, 4, 0x207);
    let mut device = Registers::default();
    assert_eq!(run(&raw, &mut PitchBases::default(), &mut device), Ok(1));
    assert_eq!(device.words[6], 0x21);
    assert_eq!(device.words[0xE], 0x41);
}

#[test]
fn mask_selects_only_low_24_voices_and_status_uses_the_same_register_layout() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut raw = Raw::default();
    raw.set(0, 4, (1 << 24) | (1 << 23) | 1);
    raw.set(4, 4, 0x10);
    raw.set(0x14, 2, 0x1234);
    let mut device = Registers::default();
    assert_eq!(run(&raw, &mut PitchBases::default(), &mut device), Ok(1));
    assert_eq!(
        device.accesses,
        [
            Access::Write(0x66FA4, 4, 0x1234),
            Access::Write(0x66FA4, 0x174, 0x1234)
        ]
    );
    raw.set(0, 4, 1 << 24);
    device.accesses.clear();
    assert_eq!(run(&raw, &mut PitchBases::default(), &mut device), Ok(1));
    assert!(device.accesses.is_empty());

    device.words[0x17C] = 0xABCD;
    #[derive(Default)]
    struct Output(Option<(u32, u16)>);
    impl StatusOutput for Output {
        type Error = &'static str;
        fn store_half(&mut self, pc: u32, value: u16) -> Result<(), Self::Error> {
            self.0 = Some((pc, value));
            Ok(())
        }
    }
    let mut output = Output::default();
    assert_eq!(sdk::status(23, &mut device, &mut output), Ok(0xABCD));
    assert_eq!(output.0, Some((0x664E4, 0xABCD)));
    assert_eq!(
        device.accesses.last(),
        Some(&Access::Read(0x664DC, 0x17C, 0xABCD))
    );
}

#[test]
fn failures_stop_at_the_source_access_and_retain_only_completed_writes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut raw = selected(0x11);
    raw.set(0x14, 2, 0x2222);
    raw.set(8, 2, 0x1234);
    let mut device = Registers {
        fail: Some(0x670E0),
        ..Registers::default()
    };
    assert_eq!(
        run(&raw, &mut PitchBases::default(), &mut device),
        Err(Error::Device {
            pc: 0x670E0,
            offset: 0,
            source: "device"
        })
    );
    assert_eq!(device.accesses, [Access::Write(0x66FA4, 4, 0x2222)]);

    device.fail = None;
    raw.fail = Some(0x67014);
    device.accesses.clear();
    assert_eq!(
        run(&raw, &mut PitchBases::default(), &mut device),
        Err(Error::Attr("attribute"))
    );
    assert_eq!(device.accesses, [Access::Write(0x66FA4, 4, 0x2222)]);

    let raw = selected(0x40);
    let mut globals = PitchBases {
        fail: Some(0x66FC0),
        ..PitchBases::default()
    };
    assert_eq!(
        run(&raw, &mut globals, &mut Registers::default()),
        Err(Error::Global {
            pc: 0x66FC0,
            address: 0x75A98,
            source: "global"
        })
    );

    struct FailedOutput;
    impl StatusOutput for FailedOutput {
        type Error = &'static str;
        fn store_half(&mut self, _: u32, _: u16) -> Result<(), Self::Error> {
            Err("output")
        }
    }
    assert_eq!(
        sdk::status(0, &mut Registers::default(), &mut FailedOutput),
        Err(StatusError::Output("output"))
    );
}

#[test]
fn raw_source_anchors_cover_widths_delay_slots_callees_and_loop_bound() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let game = source();
    for (pc, expected) in [
        (0x66F54, 0x8E110004),
        (0x66F68, 0x8E030000),
        (0x66F9C, 0x96040014),
        (0x66FA4, 0xA4440004),
        (0x66FC0, 0xA6A20000),
        (0x66FD4, 0x96A50000),
        (0x66FD8, 0x96070016),
        (0x66FE8, 0x0C01BD5B),
        (0x67000, 0xA4620004),
        (0x670A4, 0x86030008),
        (0x670E0, 0xA4620000),
        (0x671D4, 0x8E05001C),
        (0x671D8, 0x0C01BA5E),
        (0x672B8, 0x94820008),
        (0x673BC, 0x9482000A),
        (0x674A0, 0x26940001),
        (0x674A4, 0x2A820018),
        (0x664D4, 0x00042100),
        (0x664DC, 0x9482000C),
        (0x664E4, 0xA4A20000),
        (0x6F5FC, 0x00620018),
        (0x6F61C, 0x00022023),
        (0x6E998, 0x00A4001B),
        (0x6EA10, 0xA4670000),
    ] {
        let offset = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(game[offset..offset + 4].try_into().unwrap()),
            expected,
            "PC {pc:X}"
        );
    }
}

#[test]
fn a_later_voice_mask_read_can_fail_after_completed_first_voice_writes() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    struct Changing {
        inner: Raw,
        reads: std::cell::Cell<u32>,
    }
    impl Attr for Changing {
        type Error = &'static str;
        fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
            self.inner.half(pc, offset)
        }
        fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
            if pc == 0x66F68 {
                let n = self.reads.get();
                self.reads.set(n + 1);
                if n == 1 {
                    return Err("second mask");
                }
            }
            self.inner.word(pc, offset)
        }
    }
    let mut raw = selected(0x10);
    raw.set(0x14, 2, 0x2345);
    let input = Changing {
        inner: raw,
        reads: std::cell::Cell::new(0),
    };
    let bytes = source();
    let mut device = Registers::default();
    let result = sdk::apply(
        &input,
        &mut PitchBases::default(),
        &SdkTransfer::from_us_gam(&bytes).unwrap(),
        &PitchTables::from_us_gam(&bytes).unwrap(),
        &mut device,
    );
    assert_eq!(result, Err(Error::Attr("second mask")));
    assert_eq!(device.accesses, [Access::Write(0x66FA4, 4, 0x2345)]);
}
