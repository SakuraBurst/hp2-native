use hp2_potter_actors::sound_kernel_callbacks::{self as k, KernelState, NativeContinuation};
use hp2_potter_actors::sound_kernel_interrupt::{self as irq, Error, Event, Isr};
use std::collections::BTreeMap;
const STAT: u32 = 0x1F801070;
const MASK: u32 = 0x1F801074;
#[derive(Default)]
struct Hardware {
    half: BTreeMap<u32, u16>,
    word: BTreeMap<u32, u32>,
    accesses: Vec<(u32, u32, u32)>,
    callbacks: Vec<u32>,
    returns: Vec<u32>,
    diagnostics: Vec<(u32, u32, Vec<u32>)>,
    fail: Option<u32>,
    inject: bool,
}
impl k::Backend for Hardware {
    type Error = ();
    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, ()> {
        if self.fail == Some(pc) {
            return Err(());
        }
        let v = *self.half.get(&address).unwrap_or(&0);
        self.accesses.push((pc, address, u32::from(v)));
        Ok(v)
    }
    fn write_half(&mut self, pc: u32, address: u32, value: u16) -> Result<Option<u16>, ()> {
        if self.fail == Some(pc) {
            return Err(());
        }
        let old = self.half.get(&address).copied();
        self.half.insert(
            address,
            if address == STAT {
                old.unwrap_or(0) & value
            } else {
                value
            },
        );
        self.accesses.push((pc, address, u32::from(value)));
        Ok(old)
    }
    fn read_word(&mut self, _: u32, address: u32) -> Result<u32, ()> {
        Ok(*self.word.get(&address).unwrap_or(&0))
    }
    fn write_word(&mut self, _: u32, address: u32, value: u32) -> Result<Option<u32>, ()> {
        Ok(self.word.insert(address, value))
    }
    fn critical_enter_679d8(&mut self, _: u32) -> Result<(), ()> {
        Ok(())
    }
    fn critical_exit_67998(&mut self, _: u32) -> Result<(), ()> {
        Ok(())
    }
    fn custom_exit_from_exception_675a8(
        &mut self,
        _: u32,
        _: &NativeContinuation,
    ) -> Result<(), ()> {
        Ok(())
    }
    fn cd_remove_67980(&mut self, _: u32) -> Result<(), ()> {
        Ok(())
    }
    fn change_clear_pad_679b8(&mut self, _: u32, _: u32) -> Result<(), ()> {
        Ok(())
    }
    fn change_clear_rcnt_679c8(&mut self, _: u32, _: u32, _: u32) -> Result<(), ()> {
        Ok(())
    }
    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), ()> {
        assert_eq!(state.half(0x7398A).unwrap(), 1);
        if self.fail == Some(pc) {
            return Err(());
        }
        self.callbacks.push(address);
        if address == 0x67610 {
            state.deliver_vblank(self, |_| {}).unwrap();
            if self.inject {
                self.inject = false;
                *self.half.get_mut(&STAT).unwrap() |= 8;
            }
        }
        Ok(())
    }
}
impl irq::Backend for Hardware {
    fn diagnostic_60d9c(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), ()> {
        if self.fail == Some(pc) {
            return Err(());
        }
        self.diagnostics.push((pc, format, args.to_vec()));
        Ok(())
    }
    fn return_from_exception(&mut self, pc: u32, _: &NativeContinuation) -> Result<(), ()> {
        if self.fail == Some(pc) {
            return Err(());
        }
        self.returns.push(pc);
        Ok(())
    }
}
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
fn initialized() -> (KernelState, Hardware, Isr) {
    let data = source();
    let mut kernel = KernelState::from_us_gam(&data).unwrap();
    let mut hw = Hardware::default();
    kernel.reset_5dd2c(&mut hw, |_| {}).unwrap();
    hw.accesses.clear();
    (kernel, hw, Isr::from_us_gam(&data).unwrap())
}
#[test]
fn actual_vblank_callback_runs_after_ack_and_clears_active_flag_on_return() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut kernel, mut hw, mut isr) = initialized();
    hw.half.insert(STAT, 1);
    let mut events = Vec::new();
    let r = isr
        .run(&mut kernel, &mut hw, 2, |e| events.push(e))
        .unwrap();
    assert_eq!((r.passes, r.callbacks), (1, 1));
    assert_eq!(kernel.word(0x755D4).unwrap(), 1);
    assert_eq!(kernel.half(0x7398A).unwrap(), 0);
    assert_eq!(hw.half[&STAT], 0);
    assert_eq!(hw.returns, [0x5E0C8]);
    let ack = events
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Write {
                    pc: 0x5DFE0,
                    value: 0xFFFE,
                    ..
                }
            )
        })
        .unwrap();
    let cb = events
        .iter()
        .position(|e| matches!(e, Event::Callback(0x67610)))
        .unwrap();
    assert!(ack < cb);
    let stores: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Kernel(k::Event::Store(s)) => Some((s.pc, s.address, s.width, s.after[0])),
            _ => None,
        })
        .collect();
    assert_eq!(
        stores,
        [
            (0x5DF88, 0x7398A, 2, Some(1)),
            (0x5E0CC, 0x7398A, 2, Some(0))
        ]
    );
    assert!(matches!(events.last(), Some(Event::Returned(0x5E0C8))));
}
#[test]
fn callback_injected_irq_is_a_new_outer_pass_and_budget_failure_retains_active_flag() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut kernel, mut hw, mut isr) = initialized();
    hw.half.insert(STAT, 1);
    hw.inject = true;
    let r = isr.run(&mut kernel, &mut hw, 2, |_| {}).unwrap();
    assert_eq!((r.passes, r.callbacks), (2, 2));
    assert_eq!(hw.callbacks, [0x67610, 0x67724]);
    let (mut kernel, mut hw, mut isr) = initialized();
    hw.half.insert(STAT, 1);
    hw.inject = true;
    assert_eq!(
        isr.run(&mut kernel, &mut hw, 1, |_| {}),
        Err(Error::PassLimit(1))
    );
    assert_eq!(kernel.half(0x7398A).unwrap(), 1);
    assert_eq!(hw.half[&STAT], 8);
    let count = hw.accesses.len();
    assert_eq!(
        isr.run(&mut kernel, &mut hw, 3, |_| {}),
        Err(Error::Terminal)
    );
    assert_eq!(hw.accesses.len(), count);
    assert!(hw.returns.is_empty());
}
#[test]
fn diagnostic_signed_threshold_delay_store_and_failure_prefix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for (old, expected, diagnostics) in [(0x800, 0x801, 0), (0x801, 0, 1), (u32::MAX, 0, 0)] {
        let (mut kernel, mut hw, _) = initialized();
        let mut data = source();
        data[0x74A20 - 0xF800..0x74A24 - 0xF800].copy_from_slice(&old.to_le_bytes());
        let mut isr = Isr::from_us_gam(&data).unwrap();
        hw.half.insert(STAT, 2);
        hw.half.insert(MASK, 2);
        let mut events = Vec::new();
        isr.run(&mut kernel, &mut hw, 0, |e| events.push(e))
            .unwrap();
        assert_eq!(isr.unhandled(), expected);
        assert_eq!(hw.diagnostics.len(), diagnostics);
        assert!(events.contains(&Event::Unhandled {
            pc: 0x5E088,
            before: old,
            value: old.wrapping_add(1)
        }));
        if diagnostics != 0 {
            assert_eq!(hw.diagnostics, [(0x5E09C, 0x7BBC8, vec![2, 2])]);
            assert_eq!(hw.half[&STAT], 0);
            assert!(events.iter().any(|e| matches!(
                e,
                Event::Write {
                    pc: 0x5E0B8,
                    value: 0,
                    ..
                }
            )));
        }
    }
    let (mut kernel, mut hw, _) = initialized();
    let mut data = source();
    data[0x74A20 - 0xF800..0x74A24 - 0xF800].copy_from_slice(&0x801u32.to_le_bytes());
    let mut isr = Isr::from_us_gam(&data).unwrap();
    hw.half.insert(STAT, 2);
    hw.half.insert(MASK, 2);
    hw.fail = Some(0x5E09C);
    assert_eq!(
        isr.run(&mut kernel, &mut hw, 0, |_| {}),
        Err(Error::Backend {
            pc: 0x5E09C,
            source: ()
        })
    );
    assert_eq!(isr.unhandled(), 0x802);
    assert_eq!(kernel.half(0x7398A).unwrap(), 1);
    assert_eq!(hw.half[&STAT], 2);
    assert!(hw.returns.is_empty());
}
#[test]
fn callback_failure_keeps_ack_and_active_flag_but_never_emits_completion() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut kernel, mut hw, mut isr) = initialized();
    hw.half.insert(STAT, 1);
    hw.fail = Some(0x5DFF4);
    let mut events = Vec::new();
    assert_eq!(
        isr.run(&mut kernel, &mut hw, 1, |e| events.push(e)),
        Err(Error::Backend {
            pc: 0x5DFF4,
            source: ()
        })
    );
    assert_eq!(hw.half[&STAT], 0);
    assert_eq!(kernel.half(0x7398A).unwrap(), 1);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Callback(_) | Event::Returned(_)))
    );
}
#[test]
fn equal_resource_coordinates_cannot_rebind_the_interrupt_owner() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut kernel, mut hw, mut isr) = initialized();
    isr.run(&mut kernel, &mut hw, 0, |_| {}).unwrap();
    let (mut foreign, mut other, _) = initialized();
    let before = other.accesses.len();
    assert_eq!(
        isr.run(&mut foreign, &mut other, 0, |_| {}),
        Err(Error::ForeignKernel)
    );
    assert_eq!(other.accesses.len(), before);
    let mut fresh = KernelState::from_us_gam(&source()).unwrap();
    let mut isr = Isr::from_us_gam(&source()).unwrap();
    assert_eq!(
        isr.run(&mut fresh, &mut other, 0, |_| {}),
        Err(Error::MissingContinuation)
    );
}

#[test]
fn interrupt_active_clear_precedes_return_exception_in_observed_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let (mut kernel, mut hw, mut isr) = initialized();
    hw.half.insert(STAT, 1);
    let mut events = Vec::new();
    isr.run(&mut kernel, &mut hw, 2, |event| events.push(event))
        .unwrap();
    let clear = events
        .iter()
        .position(|event| {
            matches!(
                event,
                Event::Kernel(k::Event::Store(store)) if store.pc == 0x5E0CC
            )
        })
        .unwrap();
    let returned = events
        .iter()
        .position(|event| matches!(event, Event::Returned(0x5E0C8)))
        .unwrap();
    assert!(clear < returned);
    assert_eq!(kernel.half(0x7398A).unwrap(), 0);
}
