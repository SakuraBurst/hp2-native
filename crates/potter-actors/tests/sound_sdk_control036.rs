//! SDK IRQ controls with explicit device readback and installation inputs.
use hp2_potter_actors::sound_sdk_control::*;
use hp2_potter_actors::sound_sdk_transfer::{SdkTransfer, Store};
use std::collections::VecDeque;
#[derive(Debug, PartialEq, Eq)]
enum Event {
    Read(u32, u32),
    Write(u32, u32, u16),
    Diagnostic(u32, u32, u32),
}
#[derive(Default)]
struct Io {
    control: u16,
    events: Vec<Event>,
    reads: VecDeque<u16>,
    stuck: bool,
    fail: Option<u32>,
}
impl Device for Io {
    type Error = &'static str;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        self.events.push(Event::Read(pc, offset));
        if self.fail == Some(pc) {
            return Err("read");
        };
        Ok(self.reads.pop_front().unwrap_or(self.control))
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        self.events.push(Event::Write(pc, offset, value));
        if self.fail == Some(pc) {
            return Err("write");
        };
        if offset == 0x1AA && !self.stuck {
            self.control = value
        }
        Ok(())
    }
    fn diagnostic(&mut self, pc: u32, format: u32, argument: u32) -> Result<(), Self::Error> {
        self.events.push(Event::Diagnostic(pc, format, argument));
        if self.fail == Some(pc) {
            Err("diagnostic")
        } else {
            Ok(())
        }
    }
}
fn sdk() -> SdkTransfer {
    SdkTransfer::from_us_gam(&hp2_test_data::us_gam().unwrap()).unwrap()
}
#[test]
fn irq_address_uses_same_sdk_rounding_and_upper_gate_without_transfer_lower_gate() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let s = sdk();
    let before = *s.bytes();
    let mut io = Io::default();
    for (address, result, raw) in [
        (0, 0, 0),
        (1, 8, 1),
        (0x11210, 0x11210, 0x2242),
        (0x7FFF8, 0x7FFF8, 0xFFFF),
    ] {
        assert_eq!(set_irq_address(&s, &mut io, address), Ok(result));
        assert_eq!(io.events.last(), Some(&Event::Write(0x6EA10, 0x1A4, raw)));
    }
    let len = io.events.len();
    assert_eq!(set_irq_address(&s, &mut io, 0x7FFF9), Ok(0));
    assert_eq!(io.events.len(), len);
    assert_eq!(*s.bytes(), before);
}
#[test]
fn irq_control_three_clears_then_sets_and_other_arguments_do_not_touch_device() {
    let mut io = Io {
        control: 0xC321,
        ..Default::default()
    };
    assert_eq!(set_irq_enabled(&mut io, 3), Ok(3));
    assert_eq!(io.control, 0xC361);
    assert_eq!(
        io.events,
        [
            Event::Read(0x65FF0, 0x1AA),
            Event::Write(0x65FFC, 0x1AA, 0xC321),
            Event::Read(0x66000, 0x1AA),
            Event::Read(0x6607C, 0x1AA),
            Event::Write(0x66088, 0x1AA, 0xC361),
            Event::Read(0x6608C, 0x1AA)
        ]
    );
    io.events.clear();
    for arg in [2, 4, u32::MAX] {
        assert_eq!(set_irq_enabled(&mut io, arg), Ok(arg));
    }
    assert!(io.events.is_empty());
    assert_eq!(set_irq_enabled(&mut io, 0), Ok(0));
    assert_eq!(io.control, 0xC321);
}
#[test]
fn delayed_readback_exact_timeout_budget_and_required_diagnostic_failure() {
    let mut io = Io {
        reads: VecDeque::from([0x40, 0x40, 0x40, 0]),
        ..Default::default()
    };
    assert_eq!(set_irq_enabled(&mut io, 0), Ok(0));
    assert_eq!(
        io.events
            .iter()
            .filter(|e| matches!(e, Event::Read(0x66044, _)))
            .count(),
        2
    );
    for (arg, control, poll, message) in [(0, 0x40, 0x66044, 0x7C2E8), (1, 0, 0x660DC, 0x7C2F8)] {
        let mut io = Io {
            control,
            stuck: true,
            ..Default::default()
        };
        assert_eq!(set_irq_enabled(&mut io, arg), Ok(u32::MAX));
        assert_eq!(
            io.events
                .iter()
                .filter(|e| matches!(e,Event::Read(pc,_) if *pc==poll))
                .count(),
            0xF00
        );
        assert_eq!(
            io.events.last(),
            Some(&Event::Diagnostic(0x660C0, 0x7C2D8, message))
        );
    }
    let mut io = Io {
        stuck: true,
        fail: Some(0x660C0),
        ..Default::default()
    };
    assert_eq!(
        set_irq_enabled(&mut io, 1),
        Err(Error::Service("diagnostic"))
    );
    let mut io = Io {
        control: 0x40,
        fail: Some(0x66000),
        ..Default::default()
    };
    assert_eq!(set_irq_enabled(&mut io, 3), Err(Error::Service("read")));
    assert_eq!(io.control, 0);
    assert_eq!(io.events.len(), 3);
}
struct Installer {
    calls: usize,
    fail: bool,
}
impl IrqInstaller for Installer {
    type Error = &'static str;
    fn install(
        &mut self,
        callback: u32,
        sdk: &mut SdkTransfer,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), Self::Error> {
        self.calls += 1;
        assert_eq!(sdk.word(0x24), Ok(callback));
        sdk.set_callback(0x4CA2C, observe).unwrap();
        if self.fail { Err("install") } else { Ok(()) }
    }
}
#[test]
fn callback_delay_slot_store_survives_installer_failure_and_unchanged_gate_skips_call() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut s = sdk();
    let mut i = Installer {
        calls: 0,
        fail: true,
    };
    let mut stores = Vec::new();
    assert_eq!(
        set_irq_callback(&mut s, &mut i, 0, |_| panic!("no store")),
        Ok(0)
    );
    assert_eq!(i.calls, 0);
    assert_eq!(
        set_irq_callback(&mut s, &mut i, 0x4D840, |e| stores.push(e)),
        Err(Error::Service("install"))
    );
    assert_eq!(
        stores
            .iter()
            .map(|s| (s.pc, s.address, s.value))
            .collect::<Vec<_>>(),
        [(0x66130, 0x7A4D8, 0x4D840), (0x666E4, 0x7A4D4, 0x4CA2C)]
    );
    assert_eq!(s.word(0x24), Ok(0x4D840));
    assert_eq!(
        set_irq_callback(&mut s, &mut i, 0x4D840, |_| panic!("same")),
        Ok(0x4D840)
    );
    assert_eq!(i.calls, 1);
    i.fail = false;
    assert_eq!(set_irq_callback(&mut s, &mut i, 0, |_| {}), Ok(0x4D840));
}
#[test]
fn source_words_cover_irq_bits_call_delay_store_timeout_and_address_gate() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let bytes = hp2_test_data::us_gam().unwrap();
    for (pc, word) in [
        (0x668BC, 0x0045102B),
        (0x668CC, 0x240400D2),
        (0x6EA10, 0xA4670000),
        (0x66130, 0xAC24A4D8),
        (0x65FF8, 0x3063FFBF),
        (0x65FFC, 0xA44301AA),
        (0x66018, 0x2C620F01),
        (0x66054, 0x24630001),
        (0x66084, 0x34630040),
        (0x66088, 0xA44301AA),
        (0x660A4, 0x2C620F01),
        (0x660EC, 0x24630001),
    ] {
        assert_eq!(
            u32::from_le_bytes(bytes[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "PC{pc:X}"
        );
    }
}
