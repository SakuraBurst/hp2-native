use hp2_potter_actors::{sound_native_clock::Clock, sound_native_machine::Machine};
#[test]
fn startup_registers_card_vsync_seven_and_keeps_other_slots() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = hp2_test_data::us_gam().unwrap();
    let mut m = Machine::from_us_gam(&source, Clock::native_epoch()).unwrap();
    m.initialize().unwrap();
    m.start_memcard().unwrap();
    assert_eq!(m.kernel().callback_vsync(7).unwrap(), 0x65354);
    assert_eq!(m.kernel().callback_vsync(4).unwrap(), 0x5A5D4);
    assert_eq!(m.memcard().word(0x79C6C).unwrap(), u32::MAX);
    assert_eq!(m.memcard().word(0x8B944).unwrap(), 0);
    assert_eq!(m.memcard().word(0x8B988).unwrap(), 0x16E34);
    assert!(m.memcard().word(0x8B994).is_err());
    assert!(m.memcard().word(0x8B998).is_err());
}
