//! Direct/buffered SDK key effects and source-ordered failures.
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_sdk_key::{self, Error, Globals};
use std::{cell::RefCell, collections::BTreeMap, rc::Rc};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Access {
    write: bool,
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
}
type Log = Rc<RefCell<Vec<Access>>>;
struct State {
    words: BTreeMap<u32, u32>,
    log: Log,
    fail: Option<u32>,
}
impl State {
    fn new(buffered: bool, log: Log) -> Self {
        Self {
            words: [
                (0x75AC8, u32::from(buffered)),
                (0x75A68, 0xAB00_0000),
                (0x75A90, 0xCD00_0000),
                (0x75A94, 0x80),
                (0x8BFF0, 0),
                (0x8BFF4, 0),
            ]
            .into(),
            log,
            fail: None,
        }
    }
    fn get(&self, pc: u32, address: u32, width: u8) -> Result<u32, &'static str> {
        if self.fail == Some(pc) {
            return Err("state");
        }
        let value = self
            .words
            .get(&(address & !3))
            .ok_or("unknown")?
            .wrapping_shr((address & 3) * 8)
            & if width == 2 { 0xFFFF } else { u32::MAX };
        self.log.borrow_mut().push(Access {
            write: false,
            pc,
            address,
            width,
            value,
        });
        Ok(value)
    }
}
impl Globals for State {
    type Error = &'static str;
    fn half(&self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        self.get(pc, address, 2).map(|v| v as u16)
    }
    fn word(&self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.get(pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("state");
        }
        self.log.borrow_mut().push(Access {
            write: true,
            pc,
            address,
            width,
            value,
        });
        let shift = (address & 3) * 8;
        let mask = if width == 2 {
            0xFFFFu32 << shift
        } else {
            u32::MAX
        };
        let target = self
            .words
            .get_mut(&(address & !3))
            .ok_or("unknown destination")?;
        *target = (*target & !mask) | (value << shift) & mask;
        Ok(())
    }
}
struct MockDevice {
    log: Log,
    fail: Option<u32>,
}
impl Device for MockDevice {
    type Error = &'static str;
    fn read_half(&mut self, _: u32, _: u32) -> Result<u16, Self::Error> {
        Err("unexpected read")
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("device");
        }
        self.log.borrow_mut().push(Access {
            write: true,
            pc,
            address: 0x1F801C00 + offset,
            width: 2,
            value: u32::from(value),
        });
        Ok(())
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("unexpected diagnostic")
    }
}
fn setup(buffered: bool) -> (State, MockDevice, Log) {
    let log = Log::default();
    (
        State::new(buffered, log.clone()),
        MockDevice {
            log: log.clone(),
            fail: None,
        },
        log,
    )
}
#[test]
fn direct_masks_preserve_other_bits_and_the_two_different_source_read_orders() {
    let (mut s, mut d, log) = setup(false);
    sound_sdk_key::key(&mut s, &mut d, 1, 0xFFAB_CDEF).unwrap();
    assert_eq!(s.words[&0x75A68], 0xABAB_CDEF);
    assert_eq!(
        log.borrow().iter().map(|e| e.pc).collect::<Vec<_>>(),
        [0x66510, 0x665B4, 0x665C4, 0x665CC, 0x6669C]
    );
    assert_eq!(log.borrow()[2].value, 0xCDEF);
    assert_eq!(log.borrow()[3].value, 0xAB);
    log.borrow_mut().clear();
    sound_sdk_key::key(&mut s, &mut d, 0, 0xF00F_000F).unwrap();
    assert_eq!(s.words[&0x75A68], 0xABA0_CDE0);
    assert_eq!(
        log.borrow().iter().map(|e| e.pc).collect::<Vec<_>>(),
        [0x665D4, 0x66680, 0x66684, 0x6668C, 0x6669C]
    );
    log.borrow_mut().clear();
    s.words.clear();
    sound_sdk_key::key(&mut s, &mut d, 2, u32::MAX).unwrap();
    sound_sdk_key::key(&mut s, &mut d, u32::MAX, 0).unwrap();
    assert!(log.borrow().is_empty());
}
#[test]
fn buffered_on_off_uses_shared_pending_words_and_cancels_opposite_halves() {
    let (mut s, mut d, log) = setup(true);
    s.words.insert(0x8BFF4, 0x00FF_FFFF);
    sound_sdk_key::key(&mut s, &mut d, 1, 0xFF80_0011).unwrap();
    assert_eq!(s.words[&0x8BFF0], 0x0080_0011);
    assert_eq!(s.words[&0x8BFF4], 0x007F_FFEE);
    assert_eq!(s.words[&0x75A94], 0x81);
    assert_eq!(s.words[&0x75A90], 0xCD80_0011);
    assert_eq!(
        log.borrow().iter().map(|e| e.pc).collect::<Vec<_>>(),
        [
            0x66510, 0x6652C, 0x66530, 0x66538, 0x66548, 0x66550, 0x66560, 0x66564, 0x66578,
            0x66584, 0x66588, 0x6659C, 0x665AC
        ]
    );
    log.borrow_mut().clear();
    sound_sdk_key::key(&mut s, &mut d, 0, 0x0080_0010).unwrap();
    assert_eq!(s.words[&0x8BFF4], 0x0080_0010);
    assert_eq!(s.words[&0x8BFF0], 1);
    assert_eq!(s.words[&0x75A90], 0xCD00_0001);
    assert_eq!(
        log.borrow().iter().map(|e| e.pc).collect::<Vec<_>>(),
        [
            0x665D4, 0x665F0, 0x665F4, 0x665FC, 0x6660C, 0x66614, 0x66624, 0x66628, 0x6663C,
            0x66648, 0x6664C, 0x66660, 0x66670
        ]
    );
    assert!(log.borrow().iter().all(|e| e.address < 0x1F800000));
    log.borrow_mut().clear();
    sound_sdk_key::key(&mut s, &mut d, 0, 0).unwrap();
    assert!(
        !log.borrow()
            .iter()
            .any(|e| [0x6663C, 0x66648, 0x66660, 0x66670].contains(&e.pc))
    );
}
#[test]
fn missing_state_and_device_failure_preserve_source_prefix_without_later_stores() {
    let (mut s, mut d, log) = setup(false);
    s.words.remove(&0x75A68);
    assert_eq!(
        sound_sdk_key::key(&mut s, &mut d, 1, 1),
        Err(Error::State("unknown"))
    );
    assert_eq!(log.borrow().len(), 1);
    log.borrow_mut().clear();
    assert_eq!(
        sound_sdk_key::key(&mut s, &mut d, 0, 1),
        Err(Error::State("unknown"))
    );
    assert_eq!(log.borrow().len(), 3);
    let (mut s, mut d, log) = setup(false);
    d.fail = Some(0x665CC);
    assert_eq!(
        sound_sdk_key::key(&mut s, &mut d, 1, 1),
        Err(Error::Device("device"))
    );
    assert_eq!(s.words[&0x75A68], 0xAB00_0000);
    assert_eq!(log.borrow().last().unwrap().pc, 0x665C4);
    let (mut s, mut d, log) = setup(true);
    s.fail = Some(0x66550);
    assert_eq!(
        sound_sdk_key::key(&mut s, &mut d, 1, 3),
        Err(Error::State("state"))
    );
    assert_eq!(s.words[&0x8BFF0], 3);
    assert_eq!(s.words[&0x75A94], 0x81);
    assert_eq!(s.words[&0x75A90], 0xCD00_0000);
    assert_eq!(log.borrow().last().unwrap().pc, 0x66548);
}
#[test]
fn every_executed_access_matches_raw_width_and_base_operand() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let gam = hp2_test_data::us_gam().unwrap();
    for buffered in [false, true] {
        let (mut s, mut d, log) = setup(buffered);
        s.words.insert(0x8BFF0, 0xFFFFFF);
        s.words.insert(0x8BFF4, 0xFFFFFF);
        for arg in [1, 0] {
            sound_sdk_key::key(&mut s, &mut d, arg, 0xFFFFFF).unwrap();
        }
        for a in log.borrow().iter() {
            let i = a.pc as usize - 0xF800;
            let word = u32::from_le_bytes(gam[i..i + 4].try_into().unwrap());
            let opcode = match (a.write, a.width) {
                (true, 2) => 41,
                (true, 4) => 43,
                (false, 2) => 37,
                (false, 4) => 35,
                _ => unreachable!(),
            };
            assert_eq!(word >> 26, opcode, "{:X}", a.pc);
            let base = match (word >> 21) & 31 {
                1 | 2 if a.address < 0x1F800000 => 0x70000,
                2 | 3 if a.address >= 0x1F800000 => 0x1F801C00,
                4 => 0x8BFF0,
                _ => panic!("unexpected base {:X}", a.pc),
            };
            assert_eq!(base + (word & 0xFFFF), a.address, "{:X}", a.pc);
        }
    }
}

struct MaskDevice(MockDevice);
impl Device for MaskDevice {
    type Error = &'static str;
    fn read_half(&mut self, pc: u32, offset: u32) -> Result<u16, Self::Error> {
        if self.0.fail == Some(pc) {
            return Err("device");
        }
        let value = match offset {
            0x19A => 0xFF12,
            0x198 => 0x3456,
            _ => return Err("offset"),
        };
        self.0.log.borrow_mut().push(Access {
            write: false,
            pc,
            address: 0x1F801C00 + offset,
            width: 2,
            value: u32::from(value),
        });
        Ok(value)
    }
    fn write_half(&mut self, pc: u32, offset: u32, value: u16) -> Result<(), Self::Error> {
        self.0.write_half(pc, offset, value)
    }
    fn diagnostic(&mut self, _: u32, _: u32, _: u32) -> Result<(), Self::Error> {
        Err("diagnostic")
    }
}
#[test]
fn reverb_replacement_reads_both_old_halves_then_writes_only_low24_in_source_order() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for buffered in [false, true] {
        let (mut s, d, log) = setup(buffered);
        let mut d = MaskDevice(d);
        s.words.insert(0x8C000, 0xFF123456);
        assert_eq!(
            sound_sdk_key::replace_reverb_mask_6678c(&mut s, &mut d, 0xABFEDCBA).unwrap(),
            0xFEDCBA
        );
        let pcs = log.borrow().iter().map(|e| e.pc).collect::<Vec<_>>();
        assert_eq!(
            pcs,
            if buffered {
                vec![
                    0x6F264, 0x6F290, 0x6F29C, 0x6F474, 0x6F49C, 0x6F4A8, 0x6F4B8, 0x6F4C8,
                ]
            } else {
                vec![0x6F264, 0x6F290, 0x6F29C, 0x6F474, 0x6F4EC, 0x6F4F8]
            }
        );
        if buffered {
            assert_eq!(s.words[&0x8C000], 0xFEDCBA);
            assert_eq!(s.words[&0x75A94], 0x88);
        }
        let writes = log
            .borrow()
            .iter()
            .filter(|e| e.write && e.width == 2)
            .map(|e| e.value)
            .collect::<Vec<_>>();
        assert_eq!(writes, [0xDCBA, 0xFE]);
        let gam = hp2_test_data::us_gam().unwrap();
        for e in log.borrow().iter() {
            let i = e.pc as usize - 0xF800;
            let instruction = u32::from_le_bytes(gam[i..i + 4].try_into().unwrap());
            assert_eq!(
                instruction >> 26,
                match (e.write, e.width) {
                    (true, 2) => 41,
                    (true, 4) => 43,
                    (false, 2) => 37,
                    (false, 4) => 35,
                    _ => panic!(),
                }
            );
        }
    }
}
#[test]
fn reverb_replacement_missing_old_word_and_partial_store_failure_are_preserved() {
    let (mut s, d, log) = setup(true);
    let mut d = MaskDevice(d);
    assert_eq!(
        sound_sdk_key::replace_reverb_mask_6678c(&mut s, &mut d, 0),
        Err(Error::State("unknown"))
    );
    assert_eq!(log.borrow().len(), 1);
    s.words.insert(0x8C000, 0x12345678);
    s.fail = Some(0x6F4C8);
    log.borrow_mut().clear();
    assert_eq!(
        sound_sdk_key::replace_reverb_mask_6678c(&mut s, &mut d, 0xFEDCBA),
        Err(Error::State("state"))
    );
    assert_eq!(s.words[&0x8C000], 0xFEDCBA);
    assert_eq!(s.words[&0x75A94], 0x80);
    let (mut s, d, log) = setup(false);
    let mut d = MaskDevice(d);
    d.0.fail = Some(0x6F4F8);
    assert_eq!(
        sound_sdk_key::replace_reverb_mask_6678c(&mut s, &mut d, 0),
        Err(Error::Device("device"))
    );
    assert_eq!(log.borrow().last().unwrap().pc, 0x6F4EC);
}

#[test]
fn reverb_clear_and_set_preserve_high_half_neighbors_and_reload_both_halves() {
    for buffered in [false, true] {
        for mode in [0, 1] {
            let (mut s, d, log) = setup(buffered);
            let mut d = MaskDevice(d);
            s.words.insert(0x8C000, 0xFF123456);
            let mask = 0xAB012305;
            let old = 0x123456;
            let expected = if mode == 0 {
                old & !(mask & 0xFFFFFF)
            } else {
                old | (mask & 0xFFFFFF)
            };
            assert_eq!(
                sound_sdk_key::reverb_mask_6678c(&mut s, &mut d, mode, mask).unwrap(),
                expected
            );
            let ops = log.borrow();
            assert_eq!(ops.iter().filter(|e| !e.write && e.width == 2).count(), 4);
            let stores: Vec<_> = ops
                .iter()
                .filter(|e| e.write && e.width == 2)
                .map(|e| e.value)
                .collect();
            assert_eq!(stores, [expected & 0xFFFF, 0xFF00 | (expected >> 16)]);
            if buffered {
                assert_eq!(s.words[&0x8C000], 0xFF000000 | expected);
                assert_eq!(s.words[&0x75A94], 0x88);
            }
        }
    }
    for mode in [2, 7, 9, 0x80000000, u32::MAX] {
        let (mut s, d, log) = setup(false);
        let mut d = MaskDevice(d);
        assert_eq!(
            sound_sdk_key::reverb_mask_6678c(&mut s, &mut d, mode, u32::MAX).unwrap(),
            0x123456
        );
        assert_eq!(log.borrow().len(), 3);
        assert!(log.borrow().iter().all(|e| !e.write));
    }
}
#[test]
fn every_reverb_clear_or_set_failure_retains_actual_completed_access_prefix() {
    for buffered in [false, true] {
        for mode in [0, 1] {
            let (mut s, d, log) = setup(buffered);
            let mut d = MaskDevice(d);
            s.words.insert(0x8C000, 0xFF123456);
            sound_sdk_key::reverb_mask_6678c(&mut s, &mut d, mode, 0x012305).unwrap();
            let baseline = log.borrow().clone();
            for (i, at) in baseline.iter().enumerate() {
                let (mut s, d, log) = setup(buffered);
                let mut d = MaskDevice(d);
                s.words.insert(0x8C000, 0xFF123456);
                if at.address >= 0x1F801C00 {
                    d.0.fail = Some(at.pc);
                } else {
                    s.fail = Some(at.pc);
                }
                assert!(sound_sdk_key::reverb_mask_6678c(&mut s, &mut d, mode, 0x012305).is_err());
                assert_eq!(*log.borrow(), baseline[..i]);
            }
        }
    }
}
