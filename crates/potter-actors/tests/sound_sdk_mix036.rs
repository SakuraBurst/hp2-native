//! Selected descriptor reads, original signed clamps and completed device failure prefixes.
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_mix::{self, Descriptor, Error};
use hp2_potter_actors::sound_spu_device::LogicalSpu;
use hp2_potter_actors::sound_voice_init::VoiceDescriptor;
use std::cell::RefCell;

fn constructor() -> VoiceDescriptor {
    VoiceDescriptor {
        word_54: 0x303,
        half_58: 0x3FFF,
        half_5a: 0x3FFF,
        word_68: 0,
        word_6c: 0,
    }
}
struct Raw {
    fields: [Option<u8>; 0x28],
    reads: RefCell<Vec<(u32, u32, u8)>>,
}
impl Default for Raw {
    fn default() -> Self {
        Self {
            fields: [None; 0x28],
            reads: RefCell::new(Vec::new()),
        }
    }
}
impl Raw {
    fn set(&mut self, offset: usize, width: usize, value: u32) {
        for (target, source) in self.fields[offset..offset + width]
            .iter_mut()
            .zip(value.to_le_bytes())
        {
            *target = Some(source);
        }
    }
    fn read(&self, pc: u32, offset: u32, width: u8) -> Result<u32, &'static str> {
        self.reads.borrow_mut().push((pc, offset, width));
        let mut value = 0u32;
        for (shift, byte) in (0..32)
            .step_by(8)
            .zip(&self.fields[offset as usize..offset as usize + usize::from(width)])
        {
            value |= u32::from(byte.ok_or("unknown descriptor")?) << shift;
        }
        Ok(value)
    }
}
impl Descriptor for Raw {
    type Error = &'static str;
    fn half(&self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.read(pc, offset, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, offset: u32) -> Result<u32, Self::Error> {
        self.read(pc, offset, 4)
    }
}
#[derive(Default)]
struct Trace {
    control: u16,
    events: Vec<(bool, u32, u32, u16)>,
    fail: Option<u32>,
}
impl Device for Trace {
    type Error = &'static str;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        if self.fail == Some(pc) {
            return Err("device");
        }
        assert_eq!(offset, 0x1AA);
        self.events.push((false, pc, offset, self.control));
        Ok(self.control)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("device");
        }
        self.events.push((true, pc, offset, value));
        if offset == 0x1AA {
            self.control = value;
        }
        Ok(())
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("unexpected diagnostic")
    }
}
#[test]
fn actual_constructor_mask_writes_real_device_and_retains_prefix_on_unknown_control() {
    let mut spu = LogicalSpu::unknown();
    assert!(matches!(
        sound_sdk_mix::apply(&constructor(), &mut spu),
        Err(Error::Device { pc: 0x6639C, .. })
    ));
    assert_eq!(spu.read_half(0, 0x180), Ok(0x3FFF));
    assert_eq!(spu.read_half(0, 0x182), Ok(0x3FFF));
    spu.write_half(0x6E38C, 0x1AA, 0xC00F).unwrap();
    sound_sdk_mix::apply(&constructor(), &mut spu).unwrap();
    assert_eq!(spu.read_half(0, 0x1AA), Ok(0xC00A));
    let mut device = Trace::default();
    let mut descriptor = constructor();
    descriptor.word_54 = 1;
    sound_sdk_mix::apply(&descriptor, &mut device).unwrap();
    assert_eq!(device.events, [(true, 0x6621C, 0x180, 0x3FFF)]);
    descriptor.word_54 = 5;
    assert!(
        matches!(sound_sdk_mix::apply(&descriptor,&mut device),Err(Error::Descriptor(e)) if e.pc==0x66178 && e.offset==8)
    );
}
#[test]
fn both_sweep_tables_signed_clamps_and_invalid_modes_match_source() {
    for mode in [-32768i16, -1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 32767] {
        for raw in [0u16, 1, 127, 128, 0x7FFF, 0x8000, 0xFFFF] {
            let mut descriptor = Raw::default();
            descriptor.set(0, 4, 0xF);
            descriptor.set(4, 2, u32::from(raw));
            descriptor.set(6, 2, u32::from(raw));
            descriptor.set(8, 2, u32::from(mode as u16));
            descriptor.set(10, 2, u32::from(mode as u16));
            let mut device = Trace::default();
            sound_sdk_mix::apply(&descriptor, &mut device).unwrap();
            let expected = if (1..=7).contains(&mode) {
                ((mode as u16 + 7) << 12) | (raw as i16).clamp(0, 127) as u16
            } else {
                raw & 0x7FFF
            };
            assert_eq!(
                device.events,
                [
                    (true, 0x6621C, 0x180, expected),
                    (true, 0x662DC, 0x182, expected)
                ]
            );
            assert_eq!(
                descriptor.reads.borrow().len(),
                if (1..=7).contains(&mode) { 7 } else { 5 }
            );
        }
    }
}
#[test]
fn zero_mask_updates_every_field_and_every_executed_access_has_raw_width_and_offset_anchor() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let gam = hp2_test_data::us_gam().unwrap();
    for enabled in [false, true] {
        let mut descriptor = Raw {
            fields: [Some(0); 0x28],
            ..Raw::default()
        };
        for (offset, value) in [
            (4, 0xFFFF),
            (6, 0x8001),
            (0x10, 0x1234),
            (0x12, 0x5678),
            (0x1C, 0x9ABC),
            (0x1E, 0xDEF0),
        ] {
            descriptor.set(offset, 2, value);
        }
        for offset in [0x14, 0x18, 0x20, 0x24] {
            descriptor.set(offset, 4, u32::from(enabled));
        }
        let mut device = Trace {
            control: 0xC000 | (u16::from(!enabled) * 15),
            ..Trace::default()
        };
        sound_sdk_mix::apply(&descriptor, &mut device).unwrap();
        assert_eq!(device.control, if enabled { 0xC00F } else { 0xC000 });
        assert_eq!(device.events.iter().filter(|e| e.0).count(), 10);
        for (pc, offset, width) in descriptor.reads.borrow().iter().copied() {
            let i = pc as usize - 0xF800;
            let word = u32::from_le_bytes(gam[i..i + 4].try_into().unwrap());
            assert_eq!(
                word >> 26,
                if width == 4 {
                    35
                } else if matches!(pc, 0x66178 | 0x66238) {
                    33
                } else {
                    37
                },
                "{pc:X}"
            );
            assert_eq!(word & 0xFFFF, offset, "{pc:X}");
        }
        for (store, pc, offset, _) in device.events {
            let i = pc as usize - 0xF800;
            let word = u32::from_le_bytes(gam[i..i + 4].try_into().unwrap());
            assert_eq!(word >> 26, if store { 41 } else { 37 }, "{pc:X}");
            assert_eq!(word & 0xFFFF, offset, "{pc:X}");
        }
    }
    for (base, expected) in [
        (
            0x7C308,
            [
                0x661DC, 0x661A4, 0x661AC, 0x661B4, 0x661BC, 0x661C4, 0x661CC, 0x661D4,
            ],
        ),
        (
            0x7C328,
            [
                0x6629C, 0x66264, 0x6626C, 0x66274, 0x6627C, 0x66284, 0x6628C, 0x66294,
            ],
        ),
    ] {
        for (index, target) in expected.into_iter().enumerate() {
            let i = base - 0xF800 + index * 4;
            assert_eq!(
                u32::from_le_bytes(gam[i..i + 4].try_into().unwrap()),
                target
            );
        }
    }
}
#[test]
fn failure_prefix_is_ordered_and_masks_do_not_read_unselected_unknown_fields() {
    let mut device = Trace {
        fail: Some(0x662DC),
        ..Trace::default()
    };
    assert_eq!(
        sound_sdk_mix::apply(&constructor(), &mut device),
        Err(Error::Device {
            pc: 0x662DC,
            source: "device"
        })
    );
    assert_eq!(device.events, [(true, 0x6621C, 0x180, 0x3FFF)]);
    let mut descriptor = Raw::default();
    descriptor.set(0, 4, 0x100);
    descriptor.set(0x14, 4, 1);
    device.fail = None;
    sound_sdk_mix::apply(&descriptor, &mut device).unwrap();
    assert_eq!(
        *descriptor.reads.borrow(),
        [(0x66150, 0, 4), (0x66380, 0x14, 4)]
    );
    assert_eq!(device.control, 4);
    descriptor.set(0, 4, 0x300);
    device.events.clear();
    assert_eq!(
        sound_sdk_mix::apply(&descriptor, &mut device),
        Err(Error::Descriptor("unknown descriptor"))
    );
    assert_eq!(
        device.events,
        [(false, 0x663B4, 0x1AA, 4), (true, 0x663C0, 0x1AA, 4)]
    );
}
