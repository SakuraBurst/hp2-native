#![allow(clippy::indexing_slicing, clippy::unwrap_used)]
use super::*;
struct Memory {
    regs: [u16; 256],
    bytes: Vec<u8>,
}
impl Default for Memory {
    fn default() -> Self {
        let mut out = Self {
            regs: [0; 256],
            bytes: vec![0; 512 * 1024],
        };
        for offset in [0, 2, 0x180, 0x182] {
            out.regs[offset / 2] = 0x3fff;
        }
        out.regs[4 / 2] = 0x1000;
        out.regs[8 / 2] = 15;
        out.regs[10 / 2] = 0x1fc0;
        out.regs[0x1aa / 2] = 0xc000;
        out.bytes[2..16].fill(0x11);
        out
    }
}
impl Bus for Memory {
    fn reg(&self, offset: u32) -> u16 {
        self.regs.get(offset as usize / 2).copied().unwrap_or(0)
    }
    fn ram(&self, address: u32) -> u8 {
        self.bytes
            .get((address & 0x7ffff) as usize)
            .copied()
            .unwrap_or(0)
    }
}
#[test]
fn adpcm_all_five_filters_and_nibble_sign() {
    let expected = [
        [1, 1, 1, 1],
        [94, 89, 84, 79],
        [220, 314, 386, 438],
        [196, 215, 161, 62],
        [237, 358, 460, 541],
    ];
    for (filter, expected) in expected.into_iter().enumerate() {
        let mut bus = Memory::default();
        bus.bytes[0] = (filter as u8) << 4 | 12;
        let mut v = Voice {
            predictor: [100, -50],
            ..Voice::default()
        };
        v.decode(0, &bus, &mut 0);
        assert_eq!(&v.decoded[..4], &expected);
    }
    let mut bus = Memory::default();
    bus.bytes[0] = 12;
    bus.bytes[2] = 0x87;
    let mut v = Voice::default();
    v.decode(0, &bus, &mut 0);
    assert_eq!(&v.decoded[..2], &[7, -8]);
}
#[test]
fn loop_flags_end_and_key_on_restart() {
    let mut bus = Memory::default();
    bus.bytes[1] = 4;
    bus.bytes[17] = 3;
    let mut m = Mixer::default();
    m.key_on(1, &bus);
    m.take_key_ons();
    m.render(100, &bus, &mut Vec::new());
    assert_eq!(m.endx(), 1);
    assert!(!m.voices[0].envelope.stopped());
    assert_eq!(m.voices[0].repeat, 0);
    m.key_on(1, &bus);
    assert_eq!(m.endx(), 0);
    assert_eq!(m.voices[0].position, 28);
    assert_eq!(m.voices[0].window, [0; 4]);
    assert_eq!(m.voices[0].envelope.level(), 0);
    bus.bytes[17] = 1;
    m.render(100, &bus, &mut Vec::new());
    assert!(m.voices[0].envelope.stopped());
}
#[test]
fn key_off_releases_and_delay_freezes_decode_and_envelope() {
    let bus = Memory::default();
    let mut m = Mixer::default();
    m.key_on(1, &bus);
    m.render(5, &bus, &mut Vec::new());
    assert_eq!(m.voices[0].position, 28);
    assert_eq!(m.voices[0].envelope.level(), 0);
    m.render(10, &bus, &mut Vec::new());
    assert!(m.voices[0].envelope.level() > 0);
    m.key_off(1);
    m.render(4, &bus, &mut Vec::new());
    assert!(m.voices[0].envelope.stopped());
}
#[test]
fn pitch_one_half_and_clamped_maximum() {
    for (pitch, position) in [(0x1000, 13), (0x0800, 8)] {
        let mut bus = Memory::default();
        bus.regs[2] = pitch;
        let mut m = Mixer::default();
        m.key_on(1, &bus);
        m.render(16, &bus, &mut Vec::new());
        assert_eq!(m.voices[0].position, position);
    }
    let mut bus = Memory::default();
    let mut a = Mixer::default();
    a.key_on(1, &bus);
    let mut b = a.clone();
    let mut oa = Vec::new();
    let mut ob = Vec::new();
    bus.regs[2] = 0x3fff;
    a.render(500, &bus, &mut oa);
    bus.regs[2] = 0xffff;
    b.render(500, &bus, &mut ob);
    assert_eq!(a, b);
    assert_eq!(oa, ob);
}
#[test]
fn gaussian_constant_and_hardware_attenuation() {
    for fraction in 0..256 {
        // The pinned canonical table has a documented ~0.4% attenuation, not unity gain.
        let actual = gauss::interpolate([10000; 4], fraction);
        assert!((actual - 9960).abs() <= 1, "{fraction}: {actual}");
    }
}
#[test]
fn mute_keeps_state_advancing_and_unknown_bus_is_silent() {
    let mut bus = Memory::default();
    let mut m = Mixer::default();
    m.key_on(1, &bus);
    let mut out = Vec::new();
    m.render(20, &bus, &mut out);
    assert!(out.iter().any(|s| *s != [0; 2]));
    for control in [0, 0x4000, 0x8000] {
        bus.regs[0x1aa / 2] = control;
        out.clear();
        m.render(10, &bus, &mut out);
        assert!(out.iter().all(|s| *s == [0; 2]));
    }
    assert_eq!(m.sample_clock(), 50);
}
#[test]
fn wrapped_ram_and_features_are_observations_only() {
    let mut bus = Memory::default();
    bus.regs[3] = 0xffff;
    bus.bytes[0x7fff8] = 12;
    bus.regs[0x194 / 2] = 1;
    bus.regs[0x190 / 2] = 2;
    bus.regs[0x198 / 2] = 1;
    bus.regs[0x184 / 2] = 1;
    bus.regs[0x1aa / 2] |= 1;
    bus.regs[0x1b0 / 2] = 1;
    let mut m = Mixer::default();
    m.key_on(1, &bus);
    m.render(40, &bus, &mut Vec::new());
    assert!(
        m.features.noise && m.features.pitch_modulation && m.features.reverb && m.features.cd_audio
    );
    assert!(m.voices[0].address < 512 * 1024);
}

#[test]
fn start_and_repeat_registers_align_to_adpcm_blocks() {
    let mut bus = Memory::default();
    bus.regs[6 / 2] = 0x1235;
    bus.regs[14 / 2] = 0x2347;
    let mut mixer = Mixer::default();
    mixer.key_on(1, &bus);
    assert_eq!(mixer.voices[0].start, 0x91A0);
    assert_eq!(mixer.voices[0].address, 0x91A0);
    assert_eq!(mixer.voices[0].repeat, 0x11A30);
    mixer.write(14, 0x3459, &bus);
    assert_eq!(mixer.voices[0].repeat, 0x1A2C0);
}
