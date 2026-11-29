//! Host audio policy, streaming PCM WAV capture and bounded statistics.
use crate::{capture::OutputDir, json::Json, player_preview::PlayerPreview};
use std::{
    fs::File,
    io::{BufWriter, Seek, SeekFrom, Write},
};

/// Audio transport policy; synthesis always remains part of native state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Discard output after mixing.
    #[default]
    Off,
    /// Send real-time window output to the default device.
    On,
    /// Write 16-bit stereo 44.1 kHz audio.wav in a headless output directory.
    Wav,
}
impl Mode {
    /// Parses the public CLI spelling.
    pub fn parse(value: &str) -> Result<Self, String> {
        match value {
            "on" => Ok(Self::On),
            "off" => Ok(Self::Off),
            "wav" => Ok(Self::Wav),
            _ => Err("--audio expects on|off|wav".into()),
        }
    }
    /// Stable manifest spelling.
    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::On => "on",
            Self::Wav => "wav",
        }
    }
}

/// Feature observations from the read-only native mixer.
pub fn features_json(f: &hp2_psx_spu::Features) -> Json {
    Json::obj([
        ("sweep", f.sweep.into()),
        ("noise", f.noise.into()),
        ("pitch_modulation", f.pitch_modulation.into()),
        ("reverb_voices", f.reverb_voices.into()),
        ("reverb_volume", f.reverb_volume.into()),
        ("reverb", f.reverb.into()),
        ("cd_audio", f.cd_audio.into()),
    ])
}

/// Streaming capture: PCM and key-on records are never retained across frames.
pub(crate) struct Capture {
    mode: Mode,
    wav: Option<BufWriter<File>>,
    keys: Option<BufWriter<File>>,
    samples: u64,
    peak: u32,
    energy: u128,
    clipped: u64,
}
fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn header(samples: u64) -> Result<Vec<u8>, String> {
    let bytes = samples
        .checked_mul(4)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or("WAV exceeds RIFF length")?;
    let riff = bytes.checked_add(36).ok_or("WAV exceeds RIFF length")?;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&riff.to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    for n in [1u16, 2] {
        h.extend_from_slice(&n.to_le_bytes());
    }
    for n in [44100u32, 176400] {
        h.extend_from_slice(&n.to_le_bytes());
    }
    for n in [4u16, 16] {
        h.extend_from_slice(&n.to_le_bytes());
    }
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    Ok(h)
}
impl Capture {
    pub(crate) fn new(mode: Mode, out: &mut OutputDir) -> Result<Self, String> {
        let (wav, keys) = if mode == Mode::Wav {
            let mut wav = BufWriter::new(out.stream("audio.wav").map_err(io)?);
            wav.write_all(&header(0)?).map_err(io)?;
            (
                Some(wav),
                Some(BufWriter::new(
                    out.stream("audio-key-ons.jsonl").map_err(io)?,
                )),
            )
        } else {
            (None, None)
        };
        Ok(Self {
            mode,
            wav,
            keys,
            samples: 0,
            peak: 0,
            energy: 0,
            clipped: 0,
        })
    }
    pub(crate) fn step(&mut self, scene: &mut PlayerPreview, frame: u64) -> Result<(), String> {
        let pcm = scene.take_audio();
        let origin = scene.audio_clock().saturating_sub(pcm.len() as u64);
        for k in scene.take_audio_key_ons() {
            if let Some(keys) = &mut self.keys {
                let row = Json::obj([
                    ("frame", frame.into()),
                    (
                        "sample",
                        (self.samples + k.sample.saturating_sub(origin)).into(),
                    ),
                    ("native_sample", k.sample.into()),
                    ("voice", k.voice.into()),
                    (
                        "volume",
                        Json::Arr(k.volume.into_iter().map(Json::from).collect()),
                    ),
                ]);
                writeln!(keys, "{}", row.to_compact()).map_err(io)?;
            }
        }
        self.pcm(pcm)
    }
    pub(crate) fn pcm(&mut self, pcm: Vec<[i16; 2]>) -> Result<(), String> {
        self.samples = self
            .samples
            .checked_add(pcm.len() as u64)
            .ok_or("audio sample count overflow")?;
        for stereo in pcm {
            for sample in stereo {
                let amplitude = i64::from(sample);
                self.peak = self.peak.max(amplitude.unsigned_abs() as u32);
                self.energy += (amplitude * amplitude) as u128;
                self.clipped += u64::from(sample == i16::MIN || sample == i16::MAX);
                if let Some(wav) = &mut self.wav {
                    wav.write_all(&sample.to_le_bytes()).map_err(io)?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn finish(mut self, features: &hp2_psx_spu::Features) -> Result<Json, String> {
        if let Some(wav) = &mut self.wav {
            wav.flush().map_err(io)?;
            wav.seek(SeekFrom::Start(0)).map_err(io)?;
            wav.write_all(&header(self.samples)?).map_err(io)?;
            wav.flush().map_err(io)?;
            wav.get_ref().sync_all().map_err(io)?;
        }
        if let Some(keys) = &mut self.keys {
            keys.flush().map_err(io)?;
            keys.get_ref().sync_all().map_err(io)?;
        }
        let rms = if self.samples == 0 {
            0.0
        } else {
            (self.energy as f64 / (self.samples as f64 * 2.0)).sqrt()
        };
        Ok(Json::obj([
            ("mode", self.mode.name().into()),
            ("sample_rate", 44100u32.into()),
            ("channels", 2u32.into()),
            ("samples", self.samples.into()),
            ("peak", self.peak.into()),
            ("rms", Json::F64(rms)),
            ("clipped_lanes", self.clipped.into()),
            ("features", features_json(features)),
        ]))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn riff_lengths_and_oversized_output_are_checked() {
        let h = header(1470).unwrap();
        assert_eq!(h.len(), 44);
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(&h[40..44], &5880u32.to_le_bytes());
        assert!(header(u64::MAX).is_err());
        assert!(Mode::parse("auto").is_err());
    }
}
