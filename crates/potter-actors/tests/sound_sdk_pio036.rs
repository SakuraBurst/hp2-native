//! SDK programmed transfers with explicit status progression and failure prefixes.
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_pio::{self as pio, BusyDevice};
use hp2_potter_actors::sound_sdk_transfer::SdkTransfer;
#[derive(Default)]
struct Io {
    events: Vec<(u32, u32, u32)>,
    status: u16,
    control: u16,
    fail: Option<u32>,
    stuck: bool,
}
impl Device for Io {
    type Error = u32;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, u32> {
        self.events.push((pc, offset, u32::MAX));
        if self.fail == Some(pc) {
            return Err(pc);
        }
        Ok(if offset == 0x1AA {
            self.control
        } else {
            self.status
        })
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), u32> {
        if self.fail == Some(pc) {
            return Err(pc);
        }
        self.events.push((pc, offset, u32::from(value)));
        if offset == 0x1AA {
            self.control = value;
            if !self.stuck {
                self.status = value & 0x30;
            }
        }
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), u32> {
        self.events.push((pc, format, argument));
        if self.fail == Some(pc) {
            Err(pc)
        } else {
            Ok(())
        }
    }
}
impl BusyDevice for Io {
    fn busy_6eac4(&mut self, pc: u32) -> Result<(), u32> {
        self.events.push((pc, 0x6EAC4, 0));
        if self.fail == Some(pc) {
            Err(pc)
        } else {
            Ok(())
        }
    }
}
fn sdk() -> SdkTransfer {
    SdkTransfer::from_us_gam(&hp2_test_data::us_gam().unwrap()).unwrap()
}
#[test]
fn multiple_chunks_odd_length_copies_final_halfword_and_keeps_sdk_cursor() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut s = sdk();
    s.set_address(0x2010, |_| {}).unwrap();
    let before = *s.bytes();
    let mut io = Io {
        control: 0xC000,
        ..Io::default()
    };
    let bytes: Vec<u8> = (0..66).collect();
    pio::write(&s, &mut io, 0xAB000, &bytes, 65).unwrap();
    let writes: Vec<_> = io.events.iter().filter(|e| e.0 == 0x6E424).collect();
    assert_eq!(writes.len(), 33);
    assert_eq!(writes[32].2, 0x4140);
    assert_eq!(io.events[1], (0x6E3E8, 0x1A6, 0x402));
    assert_eq!(io.events.iter().filter(|e| e.1 == 0x6EAC4).count(), 7);
    assert_eq!(io.control, 0xC000);
    assert_eq!(*s.bytes(), before);
}
#[test]
fn zero_length_still_sets_address_waits_and_restores_mode() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let s = sdk();
    let mut io = Io {
        control: 0xC000,
        ..Io::default()
    };
    pio::write(&s, &mut io, 1, &[], 0).unwrap();
    assert_eq!(io.events.len(), 6);
    assert_eq!(io.events[2], (0x6E3EC, 0x6EAC4, 0));
    assert_eq!(io.events[4], (0x6E4F4, 0x1AA, 0xC000));
}
#[test]
fn truncated_unaligned_and_device_failures_preserve_exact_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let s = sdk();
    let mut io = Io::default();
    assert_eq!(
        pio::write(&s, &mut io, 0x1000, &[1, 2, 3], 3),
        Err(pio::Error::Source { address: 0x1002 })
    );
    assert_eq!(io.events.last(), Some(&(0x6E424, 0x1A8, 0x201)));
    let mut io = Io::default();
    assert_eq!(
        pio::write(&s, &mut io, 1, &[1, 2], 1),
        Err(pio::Error::Source { address: 1 })
    );
    assert_eq!(io.events.len(), 3);
    let mut io = Io {
        fail: Some(0x6E450),
        ..Io::default()
    };
    assert_eq!(
        pio::write(&s, &mut io, 0, &[1, 2], 2),
        Err(pio::Error::Device(0x6E450))
    );
    assert_eq!(io.control, 0x10);
    assert_eq!(io.events.last(), Some(&(0x6E450, 0x6EAC4, 0)));
}
#[test]
fn original_timeout_continues_after_diagnostic_and_device_failure_does_not() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let s = sdk();
    let mut io = Io {
        status: 0x400,
        stuck: true,
        ..Io::default()
    };
    pio::write(&s, &mut io, 0, &[7, 7], 2).unwrap();
    assert_eq!(io.events.iter().filter(|e| e.0 == 0x6E4B0).count(), 0xF00);
    assert!(io.events.contains(&(0x6E494, 0x7C8C8, 0x7C8E8)));
    assert_eq!(io.events.last().unwrap().0, 0x6E4F8);
    let mut io = Io {
        status: 0x400,
        stuck: true,
        fail: Some(0x6E494),
        ..Io::default()
    };
    assert_eq!(
        pio::write(&s, &mut io, 0, &[7, 7], 2),
        Err(pio::Error::Device(0x6E494))
    );
    assert!(!io.events.iter().any(|e| e.0 == 0x6E4C4));
}
#[test]
fn source_instructions_anchor_mask_width_and_delay_stores() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let gam = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x6E3E0, 0x944501AE),
        (0x6E3E8, 0xA44301A6),
        (0x6E418, 0x96420000),
        (0x6E424, 0xA48201A8),
        (0x6E454, 0xA46201AA),
        (0x6E47C, 0x2C620F01),
        (0x6E4C0, 0x24630001),
        (0x6E4C8, 0x02308823),
        (0x6E4F4, 0xA44301AA),
        (0x6E510, 0x2C620F01),
    ] {
        let index = pc - 0xF800;
        assert_eq!(
            u32::from_le_bytes(gam[index..index + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}
