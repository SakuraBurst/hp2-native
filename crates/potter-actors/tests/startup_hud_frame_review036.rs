#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use hp2_potter_actors::{
    ActorError,
    startup_hud_frame::{Call, GenericOwner, execute_2e050},
};
use std::{cell::RefCell, collections::BTreeMap};

#[derive(Default)]
struct Owner {
    bytes: BTreeMap<u32, u8>,
    stores: Vec<(u32, u32, u8, u32)>,
    reads: RefCell<Vec<u32>>,
    fail_read: Option<u32>,
    fail_store: Option<u32>,
    mutate_progress: bool,
    calls: Vec<Call>,
}
impl Owner {
    fn seed(&mut self, address: u32, width: u8, value: u32) {
        for i in 0..width {
            self.bytes
                .insert(address + u32::from(i), (value >> (8 * i)) as u8);
        }
    }
    fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.reads.borrow_mut().push(pc);
        if self.fail_read == Some(pc) {
            return Err(ActorError::Range(format!("injected read {pc:x}")));
        }
        Ok((0..width).fold(0, |v, i| {
            v | (u32::from(
                self.bytes
                    .get(&(address + u32::from(i)))
                    .copied()
                    .unwrap_or(0),
            ) << (8 * i))
        }))
    }
}
impl GenericOwner for Owner {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if self.fail_store == Some(pc) {
            return Err(ActorError::Range(format!("injected store {pc:x}")));
        }
        self.seed(address, width, value);
        self.stores.push((pc, address, width, value));
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<u32, ActorError> {
        self.calls.push(call);
        if matches!(call, Call::Call2C7A0 { .. }) && self.mutate_progress {
            self.seed(0x7D460, 4, 0x3000);
        }
        Ok(0)
    }
}

fn lower_hud(flags: u32) -> Owner {
    let mut o = Owner::default();
    o.seed(0x7DC6C, 4, flags);
    o.seed(0x7E378, 4, 0x400);
    for a in [0x7D482, 0x7D484, 0x7D486, 0x7D48A, 0x7D48C, 0x7D48E] {
        o.seed(a, 2, 80);
    }
    o
}
#[test]
fn gradient_delay_slots_use_ff_even_when_center_is_below_threshold() {
    let mut o = lower_hud(0x400);
    o.fail_read = Some(0x2EEDC);
    assert!(execute_2e050(&mut o).is_err());
    assert!(o.calls.contains(&Call::Call2D7EC {
        pc: 0x2EE80,
        args: [0xFF, 0, 0, 0xFF, 0, 0, 0xDA, 0]
    }));
    assert!(o.calls.contains(&Call::Call2D7EC {
        pc: 0x2EECC,
        args: [0xFF, 0x80, 0, 0xFF, 0x80, 0, 0x12C, 0]
    }));
}
#[test]
fn lower_hud_each_observed_read_has_an_actual_load_instruction() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    for flag in [0x400, 8, 0x80000] {
        let mut o = lower_hud(flag);
        o.seed(0x7D278, 4, 1); // gp+960
        o.seed(0x7D27C, 4, 2); // gp+964
        execute_2e050(&mut o).unwrap();
        for pc in o.reads.into_inner() {
            let i = (pc - 0xF800) as usize;
            let word = u32::from_le_bytes(source[i..i + 4].try_into().unwrap());
            assert!(
                matches!(word >> 26, 0x20 | 0x21 | 0x23 | 0x24 | 0x25),
                "read at non-load {pc:x}: {word:08x} (flags{flag:x})"
            );
        }
    }
}
#[test]
fn early_hud_return_jumps_over_counter_increment() {
    let mut o = Owner::default();
    o.seed(0x7DC68, 4, 1);
    o.seed(0x7DC70, 4, 42);
    execute_2e050(&mut o).unwrap();
    assert_eq!(o.read32(0, 0x7DC70).unwrap(), 42);
    assert!(!o.reads.borrow().contains(&0x2F9D4));
}
#[test]
fn missing_current_prevents_later_zero_store() {
    let mut o = Owner {
        fail_read: Some(0x2E0D4),
        ..Owner::default()
    };
    assert!(execute_2e050(&mut o).is_err());
    assert!(o.stores.is_empty());
}
#[test]
fn reset_path_load_failure_precedes_step_initialization() {
    let mut o = Owner {
        fail_read: Some(0x2E118),
        ..Owner::default()
    };
    o.seed(0x7DBD0, 4, 1);
    assert!(execute_2e050(&mut o).is_err());
    assert_eq!(o.stores.last().unwrap().0, 0x2E114);
}
#[test]
fn increase_always_accelerates_and_does_not_read_decrease_opacity() {
    let mut o = Owner {
        fail_store: Some(0x2E2BC),
        ..Owner::default()
    };
    o.seed(0x7D482, 2, 80);
    o.seed(0x7D4B1, 1, 2);
    assert!(execute_2e050(&mut o).is_err());
    assert_eq!(o.read8(0, 0x7D4B1).unwrap(), 3);
    assert!(!o.reads.borrow().contains(&0x2E204));
    assert!(o.reads.borrow().contains(&0x2E278));
}
#[test]
fn missing_decrease_opacity_prevents_timer_decrement() {
    let mut o = Owner {
        fail_read: Some(0x2E204),
        ..Owner::default()
    };
    o.seed(0x7D468, 4, 5);
    assert!(execute_2e050(&mut o).is_err());
    assert_eq!(o.read32(0, 0x7D468).unwrap(), 5);
    assert!(!o.stores.iter().any(|s| s.0 == 0x2E210));
}
#[test]
fn progress_is_reloaded_after_nested_service() {
    let mut o = Owner {
        fail_store: Some(0x2E2BC),
        mutate_progress: true,
        ..Owner::default()
    };
    o.seed(0x7D460, 4, 0x1000);
    o.seed(0x84860, 4, 0x2000);
    assert!(execute_2e050(&mut o).is_err());
    assert_eq!(o.read32(0, 0x84860).unwrap(), 0x3000);
    assert!(o.reads.borrow().contains(&0x2E1E8));
}

#[test]
fn middle_gradient_uses_half_red_after_the_first_threshold() {
    let mut o = lower_hud(0x400);
    o.seed(0x7E378, 4, 0x560);
    o.fail_read = Some(0x2EEDC);
    assert!(execute_2e050(&mut o).is_err());
    let args = o
        .calls
        .iter()
        .find_map(|c| match c {
            Call::Call2D7EC { pc: 0x2EE80, args } => Some(*args),
            _ => None,
        })
        .unwrap();
    assert_eq!(args, [0xFF, 0, 0, 0x80, 0, 0, 0xDA, 0]);
}
