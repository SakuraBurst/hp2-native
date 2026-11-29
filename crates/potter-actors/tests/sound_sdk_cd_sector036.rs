//! DMA register/source checks with an explicit component transfer implementation, not a CD backend.
use hp2_potter_actors::sound_sdk_cd::{
    CommandServices, Device, Event, InterruptServices, IoError, SdkCd, SectorServices,
};
fn source() -> Vec<u8> {
    hp2_test_data::us_gam().unwrap()
}
struct Transfer {
    ready: bool,
    allow_progress: bool,
    fail: Option<u32>,
    dpcr: u32,
    madr: u32,
    bcr: u32,
    chcr: u32,
    buffer: Vec<u8>,
    progress: usize,
    writes: Vec<(u32, u32, u32)>,
    copied: bool,
}
impl Transfer {
    fn new() -> Self {
        Self {
            ready: false,
            allow_progress: true,
            fail: None,
            dpcr: 0x7654321,
            madr: 0,
            bcr: 0,
            chcr: 0,
            buffer: vec![0xCC; 0x800],
            progress: 0,
            writes: Vec::new(),
            copied: false,
        }
    }
}
impl Device for Transfer {
    type Error = &'static str;
    fn read8(&mut self, _: u32, address: u32) -> Result<u8, Self::Error> {
        assert_eq!(address, 0x1F801800);
        Ok(if self.ready { 0x40 } else { 0 })
    }
    fn write8(&mut self, pc: u32, address: u32, value: u8) -> Result<(), Self::Error> {
        self.writes.push((pc, address, value.into()));
        Ok(())
    }
}
impl InterruptServices for Transfer {
    fn callback(
        &mut self,
        _: &mut SdkCd,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        Err("no callback expected")
    }
}
impl CommandServices for Transfer {
    fn vblank_60ebc(&mut self, _: u32) -> Result<u32, Self::Error> {
        Err("no clock expected")
    }
    fn depth_5de20(&mut self, _: u32) -> Result<u16, Self::Error> {
        Err("no depth expected")
    }
    fn wait_progress(
        &mut self,
        _: &mut SdkCd,
        _: u32,
        _: &mut dyn FnMut(Event),
    ) -> Result<(), Self::Error> {
        self.progress += 1;
        if self.allow_progress {
            if self.chcr & 0x01000000 != 0 {
                assert_eq!(self.madr, 0x100000);
                let n = (self.bcr & 0xFFFF) as usize * 4;
                for (index, byte) in self.buffer[..n].iter_mut().enumerate() {
                    *byte = index as u8;
                }
                self.chcr &= !0x01000000;
                self.copied = true;
            } else {
                self.ready = true;
            }
        }
        Ok(())
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error> {
        if self.fail == Some(pc) {
            return Err("physical transfer refused");
        }
        self.writes.push((pc, address, value));
        match address {
            0x1F8010F0 => self.dpcr = value,
            0x1F8010B0 => self.madr = value,
            0x1F8010B4 => self.bcr = value,
            0x1F8010B8 => self.chcr = value,
            0x1F801018 | 0x1F801020 => {}
            _ => return Err("word address"),
        };
        Ok(())
    }
}
impl SectorServices for Transfer {
    fn read32(&mut self, _: u32, address: u32) -> Result<u32, Self::Error> {
        match address {
            0x1F8010F0 => Ok(self.dpcr),
            0x1F8010B8 => Ok(self.chcr),
            _ => Err("word read"),
        }
    }
}
#[test]
fn sector_wrapper_uses_exact_dma_register_order_and_requires_actual_completion() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    for words in [3, 0x200] {
        let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
        let mut device = Transfer::new();
        let mut events = Vec::new();
        assert_eq!(
            sdk.sector_61a4c(0x100000, words, &mut device, 4, &mut |e| events.push(e))
                .unwrap(),
            1
        );
        assert_eq!(
            device.writes,
            [
                (0x6B51C, 0x1F801800, 0),
                (0x6B52C, 0x1F801803, 0x80),
                (0x6B53C, 0x1F801018, 0x20943),
                (0x6B54C, 0x1F801020, 0x1323),
                (0x6B568, 0x1F8010F0, 0x765C321),
                (0x6B578, 0x1F8010B0, 0x100000),
                (0x6B58C, 0x1F8010B4, 0x10000 | words),
                (0x6B5BC, 0x1F8010B8, 0x11000000),
                (0x6B604, 0x1F801020, 0x1325)
            ]
        );
        assert!(device.copied);
        assert_eq!(device.progress, 2);
        assert_eq!(device.buffer[..12], [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]);
        assert!(
            device.buffer[words as usize * 4..]
                .iter()
                .all(|b| *b == 0xCC)
        );
        assert!(matches!(
            events.last(),
            Some(Event::WriteWord { pc: 0x6B604, .. })
        ));
        assert!(sdk.work_bytes().iter().all(Option::is_none));
    }
}
#[test]
fn missing_data_readiness_retains_configuration_before_launch_and_never_restores_success_suffix() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
    let mut device = Transfer::new();
    device.allow_progress = false;
    assert_eq!(
        sdk.sector_6b510(0x100000, 3, &mut device, 2, &mut |_| {}),
        Err(IoError::LoopBudget { pc: 0x6B59C })
    );
    assert_eq!(device.writes.len(), 7);
    assert_eq!(device.bcr, 0x10003);
    assert_eq!(device.chcr, 0);
    assert!(!device.copied);
}
#[test]
fn dma_failure_and_noncompletion_preserve_busy_and_prior_configuration() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
    let mut device = Transfer::new();
    device.ready = true;
    device.fail = Some(0x6B5BC);
    assert_eq!(
        sdk.sector_6b510(0x100000, 3, &mut device, 2, &mut |_| {}),
        Err(IoError::Device {
            pc: 0x6B5BC,
            error: "physical transfer refused"
        })
    );
    assert_eq!(device.writes.len(), 7);
    device.fail = None;
    device.allow_progress = false;
    assert_eq!(
        sdk.sector_6b510(0x100000, 3, &mut device, 2, &mut |_| {}),
        Err(IoError::LoopBudget { pc: 0x6B5E4 })
    );
    assert_eq!(device.chcr, 0x11000000);
    assert!(!device.copied);
    assert_ne!(device.writes.last().unwrap().0, 0x6B604);
}
#[test]
fn original_word_count_is_ored_without_a_silent_size_cap() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut sdk = SdkCd::from_us_gam(&source()).unwrap();
    let mut device = Transfer::new();
    device.allow_progress = false;
    assert_eq!(
        sdk.sector_6b510(0x100000, 0xABCD1234, &mut device, 1, &mut |_| {}),
        Err(IoError::LoopBudget { pc: 0x6B59C })
    );
    assert_eq!(device.bcr, 0xABCD1234 | 0x10000);
}
#[test]
fn raw_pointer_tables_widths_dma_words_and_wrapper_result_are_independently_anchored() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let source = source();
    for (index, address) in [
        0x1F801800u32,
        0x1F801803,
        0x1F801020,
        0x1F801018,
        0x1F8010F0,
        0x1F8010B8,
        0x1F8010B0,
        0x1F8010B4,
    ]
    .into_iter()
    .enumerate()
    {
        let at = 0x759FC - 0xF800 + index * 4;
        assert_eq!(
            u32::from_le_bytes(source[at..at + 4].try_into().unwrap()),
            address
        );
    }
    for (pc, word) in [
        (0x61A54, 0x0C01AD44),
        (0x61A60, 0x2C420001),
        (0x6B51C, 0xA0400000),
        (0x6B52C, 0xA0620000),
        (0x6B53C, 0xAC460000),
        (0x6B54C, 0xAC620000),
        (0x6B564, 0x34428000),
        (0x6B578, 0xAC440000),
        (0x6B588, 0x00A22825),
        (0x6B58C, 0xAC650000),
        (0x6B5AC, 0x3C021100),
        (0x6B5BC, 0xAC620000),
        (0x6B604, 0xAC620000),
        (0x6B60C, 0x00001021),
    ] {
        assert_eq!(
            u32::from_le_bytes(source[pc - 0xF800..pc - 0xF800 + 4].try_into().unwrap()),
            word,
            "{pc:X}"
        );
    }
}
