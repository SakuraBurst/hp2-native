//! Deterministic 44.1 kHz stereo SPU synthesis from original registers and sound RAM.
//! The bus is read-only: this mixer cannot affect guest ENVX, ENDX, IRQ or DMA behavior.
//! Semantics follow PCSX-Redux 176ab981.
//! Register writes are applied at the native owner's VBlank granularity.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

use hp2_checkpoint::Snapshot;
mod envelope;
mod gauss;
/// CD-ROM XA ADPCM and resampling, separate from the SPU voice decoder.
pub mod xa;
pub use envelope::Envelope;

/// Immutable original device storage; missing bytes/registers read as silence/zero.
pub trait Bus {
    /// Register offset relative to 0x1F801C00.
    fn reg(&self, offset: u32) -> u16;
    /// Byte address, wrapped to the 512 KiB sound RAM.
    fn ram(&self, address: u32) -> u8;
    /// CD controller output at this render call's stereo-frame offset, after CD attenuation.
    /// The default bus has no connected CD source.
    fn cd_sample(&self, _offset: usize) -> [i16; 2] {
        [0; 2]
    }
}

/// Features actually encountered, accumulated across the native lifetime.
#[derive(Clone, Debug, Default, PartialEq, Eq, Snapshot)]
pub struct Features {
    /// A voice or main volume used sweep mode.
    pub sweep: bool,
    /// At least one noise voice was enabled.
    pub noise: bool,
    /// At least one pitch modulation target was enabled.
    pub pitch_modulation: bool,
    /// At least one reverb voice was enabled.
    pub reverb_voices: bool,
    /// A nonzero reverb output volume was written.
    pub reverb_volume: bool,
    /// Reverb routing and nonzero output volume were simultaneous.
    pub reverb: bool,
    /// CD input was enabled with nonzero input volume.
    pub cd_audio: bool,
}

/// Diagnostic key-on timestamp on the mixer's sample timeline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyOn {
    /// Next output sample at the key-on boundary.
    pub sample: u64,
    /// Voice ordinal, 0..23.
    pub voice: u8,
    /// Raw left/right volume registers at that boundary.
    pub volume: [u16; 2],
}

#[derive(Clone, Debug, PartialEq, Eq, Snapshot)]
struct Voice {
    address: u32,
    start: u32,
    repeat: u32,
    ignore_loop: bool,
    end_pending: bool,
    decoded: [i32; 28],
    position: usize,
    predictor: [i32; 2],
    window: [i16; 4],
    counter: u32,
    age: u8,
    service: u8,
    envelope: Envelope,
}
impl Default for Voice {
    fn default() -> Self {
        Self {
            address: 0,
            start: 0,
            repeat: 0,
            ignore_loop: false,
            end_pending: false,
            decoded: [0; 28],
            position: 28,
            predictor: [0; 2],
            window: [0; 4],
            counter: 0,
            age: 0,
            service: 0,
            envelope: Envelope::default(),
        }
    }
}

/// Twenty-four voices and their deterministic decode, interpolation and envelope state.
#[derive(Clone, Debug, Default, PartialEq, Eq, Snapshot)]
pub struct Mixer {
    voices: [Voice; 24],
    features: Features,
    endx: u32,
    sample_clock: u64,
    #[snapshot(empty)]
    key_ons: Vec<KeyOn>,
}
impl Mixer {
    /// Starts selected voices at 16-byte block-aligned addresses and clears their audible ENDX.
    pub fn key_on(&mut self, mask: u32, bus: &impl Bus) {
        for (n, voice) in self.voices.iter_mut().enumerate() {
            if mask & (1 << n) == 0 {
                continue;
            }
            let base = n as u32 * 16;
            let start = (u32::from(bus.reg(base + 6)) << 3) & !0xF;
            *voice = Voice {
                start,
                address: start,
                repeat: (u32::from(bus.reg(base + 14)) << 3) & !0xF,
                counter: 3 << 12,
                service: if self.sample_clock & 1 == 0 { 1 } else { 2 },
                ..Voice::default()
            };
            voice.envelope.key_on();
            self.endx &= !(1 << n);
            self.key_ons.push(KeyOn {
                sample: self.sample_clock,
                voice: n as u8,
                volume: [bus.reg(base), bus.reg(base + 2)],
            });
        }
    }
    /// Requests release on selected voices without resetting their envelopes.
    pub fn key_off(&mut self, mask: u32) {
        for (n, voice) in self.voices.iter_mut().enumerate() {
            if mask & (1 << n) != 0 {
                voice.envelope.key_off();
            }
        }
    }
    /// Observes a completed write. All storage and guest-visible side effects stay on the bus.
    pub fn write(&mut self, offset: u32, value: u16, bus: &impl Bus) {
        match offset {
            0x188 => self.key_on(u32::from(value), bus),
            0x18a => self.key_on(u32::from(value) << 16, bus),
            0x18c => self.key_off(u32::from(value)),
            0x18e => self.key_off(u32::from(value) << 16),
            n if n < 0x180 && n & 15 == 14 => {
                if let Some(voice) = self.voices.get_mut((n / 16) as usize) {
                    voice.repeat = (u32::from(value) << 3) & !0xF;
                    voice.ignore_loop = voice.age >= voice.service + 3;
                }
            }
            _ => {}
        }
        self.observe_features(bus);
    }
    fn observe_features(&mut self, bus: &impl Bus) {
        self.features.sweep |= (0..24)
            .any(|n| (bus.reg(n * 16) | bus.reg(n * 16 + 2)) & 0x8000 != 0)
            || (bus.reg(0x180) | bus.reg(0x182)) & 0x8000 != 0;
        self.features.noise |= bus.reg(0x194) | bus.reg(0x196) != 0;
        self.features.pitch_modulation |= bus.reg(0x190) & !1 | bus.reg(0x192) != 0;
        let routed = bus.reg(0x198) | bus.reg(0x19a) != 0;
        let volume = bus.reg(0x184) | bus.reg(0x186) != 0;
        self.features.reverb_voices |= routed;
        self.features.reverb_volume |= volume;
        self.features.reverb |= routed && volume;
        self.features.cd_audio |= bus.reg(0x1aa) & 1 != 0 && bus.reg(0x1b0) | bus.reg(0x1b2) != 0;
    }
    /// Features encountered by completed writes or rendering.
    pub fn features(&self) -> &Features {
        &self.features
    }
    /// Audible end flags, deliberately separate from guest-readable LogicalSpu ENDX.
    pub fn endx(&self) -> u32 {
        self.endx
    }
    /// Number of output stereo frames rendered since device construction.
    pub fn sample_clock(&self) -> u64 {
        self.sample_clock
    }
    /// Drains bounded diagnostics; owners drain even when host audio is disabled.
    pub fn take_key_ons(&mut self) -> Vec<KeyOn> {
        std::mem::take(&mut self.key_ons)
    }
    /// Appends exactly `samples` stereo frames. Muting does not stop the internal timeline.
    pub fn render(&mut self, samples: usize, bus: &impl Bus, out: &mut Vec<[i16; 2]>) {
        self.observe_features(bus);
        for offset in 0..samples {
            let mut sum = [0i64; 2];
            for (n, voice) in self.voices.iter_mut().enumerate() {
                let sample = voice.sample(n, bus, &mut self.endx);
                if sample == 0 {
                    continue;
                }
                for (side, total) in sum.iter_mut().enumerate() {
                    *total += (i64::from(sample)
                        * i64::from(fixed_volume(bus.reg(n as u32 * 16 + side as u32 * 2))))
                        >> 15;
                }
            }
            let control = bus.reg(0x1aa);
            let cd = bus.cd_sample(offset);
            let mut stereo = [0; 2];
            for (side, ((sample, mut total), cd)) in stereo.iter_mut().zip(sum).zip(cd).enumerate()
            {
                // SPUCNT mute gates the voices, but does not gate CD audio.
                if control & 0xc000 != 0xc000 {
                    total = 0;
                }
                if control & 1 != 0 {
                    total +=
                        (i64::from(cd) * i64::from(bus.reg(0x1b0 + side as u32 * 2) as i16)) >> 15;
                }
                let level =
                    (total * i64::from(fixed_volume(bus.reg(0x180 + side as u32 * 2)))) >> 15;
                *sample = level.clamp(-32768, 32767) as i16;
            }
            out.push(stereo);
            self.sample_clock = self.sample_clock.wrapping_add(1);
        }
    }
}

fn fixed_volume(raw: u16) -> i32 {
    ((raw << 1) as i16) as i32
}

impl Voice {
    fn decode(&mut self, n: usize, bus: &impl Bus, endx: &mut u32) {
        let header = bus.ram(self.address & 0x7ffff);
        let flags = bus.ram(self.address.wrapping_add(1) & 0x7ffff);
        let filter = [(0, 0), (60, 0), (115, -52), (98, -55), (122, -60)]
            .get(usize::from(header >> 4))
            .copied()
            .unwrap_or((122, -60));
        let [mut h1, mut h2] = self.predictor;
        for (i, sample) in self.decoded.iter_mut().enumerate() {
            let packed = bus.ram(self.address.wrapping_add(2 + i as u32 / 2) & 0x7ffff);
            let nibble = (packed >> ((i & 1) * 4)) & 15;
            let input = i32::from(((u16::from(nibble)) << 12) as i16) >> (header & 15);
            let value = input
                .wrapping_add(h1.wrapping_mul(filter.0) >> 6)
                .wrapping_add(h2.wrapping_mul(filter.1) >> 6);
            h2 = h1;
            h1 = value;
            *sample = value;
        }
        self.predictor = [h1, h2];
        self.position = 0;
        if flags & 4 != 0 && !self.ignore_loop {
            self.repeat = self.address;
        }
        if flags & 1 != 0 {
            *endx |= 1 << n;
            self.address = self.repeat;
            self.end_pending = flags != 3;
        } else {
            self.address = self.address.wrapping_add(16) & 0x7ffff;
        }
    }
    fn sample(&mut self, n: usize, bus: &impl Bus, endx: &mut u32) -> i32 {
        if self.envelope.stopped() {
            return 0;
        }
        if self.age < self.service + 4 {
            if self.age >= self.service
                && self.age < self.service + 3
                && bus.ram(self.start.wrapping_add(1) & 0x7ffff) & 4 != 0
                && !self.ignore_loop
            {
                self.repeat = self.start;
            }
            self.age += 1;
            return 0;
        }
        while self.counter >= 4096 {
            if self.position == 28 {
                if self.end_pending {
                    self.envelope.stop();
                    return 0;
                }
                self.decode(n, bus, endx);
            }
            let value = self.decoded.get(self.position).copied().unwrap_or(0);
            self.position += 1;
            self.window.rotate_left(1);
            if let Some(last) = self.window.last_mut() {
                *last = if bus.reg(0x1aa) & 0x4000 != 0 {
                    value.clamp(-32768, 32767) as i16
                } else {
                    0
                };
            }
            self.counter -= 4096;
        }
        let base = n as u32 * 16;
        let raw = gauss::interpolate(self.window, (self.counter >> 4) & 255);
        let level = self.envelope.step(bus.reg(base + 8), bus.reg(base + 10));
        self.counter += u32::from(bus.reg(base + 4).min(0x3fff));
        (raw * i32::from(level)) >> 15
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod cd_tests078 {
    use super::*;
    struct Cd {
        control: u16,
        volume: [u16; 2],
    }
    impl Bus for Cd {
        fn reg(&self, a: u32) -> u16 {
            match a {
                0x180 | 0x182 => 0x3fff,
                0x1aa => self.control,
                0x1b0 => self.volume[0],
                0x1b2 => self.volume[1],
                _ => 0,
            }
        }
        fn ram(&self, _: u32) -> u8 {
            0
        }
        fn cd_sample(&self, _: usize) -> [i16; 2] {
            [16000, -8000]
        }
    }
    #[test]
    fn cd_uses_signed_input_volume_and_bypasses_voice_mute() {
        let mut m = Mixer::default();
        let mut out = Vec::new();
        let mut bus = Cd {
            control: 0x8001,
            volume: [0x4000, 0x8000],
        };
        m.render(1, &bus, &mut out);
        assert_eq!(out, [[7999, 7999]]);
        bus.control = 0xc000;
        m.render(1, &bus, &mut out);
        assert_eq!(out.last(), Some(&[0, 0]));
        bus.control = 1;
        m.render(1, &bus, &mut out);
        assert_eq!(out.last(), Some(&[7999, 7999]));
        assert!(m.features().cd_audio);
        assert_eq!(m.sample_clock(), 3);
    }
}
