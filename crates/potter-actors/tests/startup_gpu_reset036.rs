use hp2_potter_actors::{ActorError, engine_globals::Globals, startup_gpu_reset::*};
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Call(Call),
}
struct Owner {
    globals: Globals,
    events: Vec<Event>,
    fail_pc: Option<u32>,
    call_result: u32,
}
impl Owner {
    fn new() -> Self {
        let source = hp2_test_data::us_gam().unwrap();
        let mut globals = Globals::new();
        for a in (0x74A38u32..0x74BC4).step_by(4) {
            let o = (a - 0xF800) as usize;
            globals.insert(a, u32::from_le_bytes(source[o..o + 4].try_into().unwrap()));
        }
        globals.insert(0x1F8010F0, 0x13570);
        globals.insert(0x1F801814, 0x14802000);
        globals.insert(0x1F801810, 0x400);
        Self {
            globals,
            events: Vec::new(),
            fail_pc: None,
            call_result: 0xABCD,
        }
    }
    fn read(&mut self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.events.push(Event::Read(pc, a, w));
        if self.fail_pc == Some(pc) {
            return Err(ActorError::Range("injected read".into()));
        }
        if a == 0x1F801814 {
            return Ok(0x14802000);
        }
        self.globals.read(pc, a, w)
    }
}
impl GenericOwner for Owner {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if self.fail_pc == Some(p) {
            return Err(ActorError::Range("injected write".into()));
        }
        self.globals.write(p, a, w, v)?;
        self.events.push(Event::Write(p, a, w, v));
        Ok(())
    }
    fn call(&mut self, c: Call) -> Result<u32, ActorError> {
        self.events.push(Event::Call(c));
        if self.fail_pc == Some(c.pc()) {
            return Err(ActorError::Range("injected call".into()));
        }
        Ok(self.call_result)
    }
}
#[test]
fn mode_two_skips_both_device_reset_sequences() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut o = Owner::new();
    assert_eq!(execute_gpu_low_level_reset_60664(&mut o, 2).unwrap(), 0);
    assert!(
        !o.events
            .iter()
            .any(|e| matches!(e,Event::Write(_,a,_,_) if *a>=0x1F800000))
    );
    assert_eq!(o.globals.read(0, 0x74BB8, 4).unwrap(), 0xABCD);
}
#[test]
fn version_probe_compares_low_twenty_four_bits_to_two() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut o = Owner::new();
    o.globals.insert(0x1F801810, 0xAB000002);
    assert_eq!(execute_gpu_version_probe_60a54(&mut o, 0).unwrap(), 1);
    assert!(
        !o.events
            .iter()
            .any(|e| matches!(e, Event::Write(_, 0x1F801810, _, _)))
    );
    let mut o = Owner::new();
    o.globals.insert(0x1F801810, 0x20000);
    assert_eq!(execute_gpu_version_probe_60a54(&mut o, 0).unwrap(), 0);
    assert!(
        o.events
            .contains(&Event::Write(0x60AA8, 0x1F801810, 4, 0xE1003000))
    );
}
#[test]
fn display_mask_zero_disables_and_nonzero_enables_with_delay_slot_value() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for mode in [0, 1, u32::MAX] {
        let mut o = Owner::new();
        o.globals.write(0, 0x74A82, 1, 0).unwrap();
        o.globals.insert(0x74AEC, 0x12345678);
        assert_eq!(execute_gpu_status_5e544(&mut o, mode).unwrap(), 0xABCD);
        assert_eq!(
            o.events.last(),
            Some(&Event::Call(Call::Gp1Command6005C {
                pc: 0x5E5C0,
                command: if mode == 0 { 0x03000001 } else { 0x03000000 }
            }))
        );
        assert_eq!(
            o.globals.read(0, 0x74AEC, 4).unwrap(),
            if mode == 0 { u32::MAX } else { 0x12345678 }
        );
    }
}
#[test]
fn all_low_reset_branches_preserve_exact_queue_and_restore_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for mode in 0..8 {
        let mut o = Owner::new();
        execute_gpu_low_level_reset_60664(&mut o, mode).unwrap();
        let writes: Vec<_> = o
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Write(p, a, _, v) if *a == 0x1F801814 => Some((*p, *v)),
                _ => None,
            })
            .collect();
        let expected = match mode {
            0 => vec![(0x60714, 0), (0x60A64, 0x10000007)],
            5 => vec![(0x60714, 0)],
            1 | 3 => vec![(0x60758, 0x02000000), (0x60768, 0x01000000)],
            _ => vec![],
        };
        assert_eq!(writes, expected, "mode {mode}");
        assert_eq!(
            o.events
                .iter()
                .filter(|e| matches!(e, Event::Write(0x60B28, _, _, _)))
                .count(),
            if mode == 0 || mode == 5 { 0x1800 } else { 0 }
        );
        assert!(o.events.contains(&Event::Call(Call::InterruptMask5DE30 {
            pc: 0x60774,
            mode: 0xABCD
        })));
    }
}
#[test]
fn full_wrapper_retains_byte_fills_and_table_widths() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut o = Owner::new();
    assert_eq!(execute_gpu_reset_5e374(&mut o, 5).unwrap(), 0);
    assert_eq!(
        o.events
            .iter()
            .filter(|e| matches!(e, Event::Write(0x60B28, _, 1, _)))
            .count(),
        128 + 6144 + 92 + 20
    );
    assert_eq!(o.globals.read(0, 0x74A80, 4).unwrap(), 0x100);
    assert_eq!(
        o.globals.read(0, 0x74A84, 2).unwrap(),
        o.globals.read(0, 0x74B00, 2).unwrap()
    );
    assert_eq!(
        o.globals.read(0, 0x74A86, 2).unwrap(),
        o.globals.read(0, 0x74B0C, 2).unwrap()
    );
    assert_eq!(o.globals.read(0, 0x74A90, 4).unwrap(), u32::MAX);
    assert_eq!(o.globals.read(0, 0x74AFC, 4).unwrap(), u32::MAX);
    assert!(
        !o.events
            .iter()
            .any(|e| matches!(e, Event::Call(Call::ResetReport60D9C { .. })))
    );
}
#[test]
fn failure_preserves_clear_prefix_and_new_diagnostic_byte() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut o = Owner::new();
    o.fail_pc = Some(0x5E3F4);
    assert!(execute_gpu_reset_5e374(&mut o, 0).is_err());
    assert_eq!(
        o.events
            .iter()
            .filter(|e| matches!(e, Event::Write(_, _, _, _)))
            .count(),
        128
    );
    assert_eq!(o.globals.read(0, 0x74AFC, 4).unwrap(), 0);
    let mut o = Owner::new();
    o.globals.insert(0x74A7C, 0xDEADBEEF);
    assert!(execute_gpu_diagnostic_status_5e4e8(&mut o, 0x103).is_err());
    assert_eq!(o.globals.read(0, 0x74A82, 1).unwrap(), 3);
    assert!(!o.events.iter().any(|e| matches!(e, Event::Call(_))));
}
#[test]
fn zero_length_memset_and_wrapping_byte_destination_are_source_exact() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut o = Owner::new();
    execute_memset_60b1c(&mut o, 0xFFFFFFFF, 0x1234, 0).unwrap();
    assert!(o.events.is_empty());
    execute_memset_60b1c(&mut o, 0xFFFFFFFF, 0x1234, 2).unwrap();
    assert_eq!(
        o.events,
        [
            Event::Write(0x60B28, 0xFFFFFFFF, 1, 0x34),
            Event::Write(0x60B28, 0, 1, 0x34)
        ]
    );
}

#[test]
fn fallback_dispatch_uses_actual_resource_table_reset_target() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for mode in [1, 2, 4, 6, 7] {
        let mut o = Owner::new();
        o.globals.write(0, 0x74A82, 1, 0).unwrap();
        assert_eq!(o.globals.read(0, 0x74A6C, 4).unwrap(), 0x60664);
        assert_eq!(execute_gpu_reset_5e374(&mut o, mode).unwrap(), 0xABCD);
    }
}
