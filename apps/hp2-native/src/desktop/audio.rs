//! Optional default-device output. The callback consumes PCM and cannot touch simulation.
use crate::audio::Mode;
use cpal::{
    FromSample, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

const TARGET: usize = 4410;
const LIMIT: usize = 13230;
struct Ring {
    queue: VecDeque<[i16; 2]>,
    fraction: f64,
    underruns: u64,
    overflows: u64,
}
impl Ring {
    fn new() -> Self {
        Self {
            queue: vec![[0; 2]; TARGET].into(),
            fraction: 0.0,
            underruns: 0,
            overflows: 0,
        }
    }
    fn clear(&mut self) {
        self.queue.clear();
        self.fraction = 0.0;
    }
    fn push(&mut self, pcm: &[[i16; 2]]) {
        self.queue.extend(pcm.iter().copied());
        if self.queue.len() > LIMIT {
            let lost = self.queue.len() - TARGET;
            self.queue.drain(..lost);
            self.fraction = 0.0;
            self.overflows = self.overflows.saturating_add(lost as u64);
        }
    }
    fn sample(&mut self, ratio: f64) -> [f32; 2] {
        let (Some(a), Some(b)) = (self.queue.front(), self.queue.get(1)) else {
            self.underruns = self.underruns.saturating_add(1);
            return [0.0; 2];
        };
        let [al, ar] = *a;
        let [bl, br] = *b;
        let lerp = |a: i16, b: i16| {
            ((f64::from(a) * (1.0 - self.fraction) + f64::from(b) * self.fraction) / 32768.0) as f32
        };
        let output = [lerp(al, bl), lerp(ar, br)];
        self.fraction += ratio;
        while self.fraction >= 1.0 {
            self.queue.pop_front();
            self.fraction -= 1.0;
        }
        output
    }
}

/// A real-time stream and bounded native-rate queue; failed initialization is a silent sink.
pub struct Output {
    stream: Option<cpal::Stream>,
    ring: Arc<Mutex<Ring>>,
}
impl Output {
    /// Opens only for `on`. A missing/unusable device emits one warning and keeps the game running.
    pub fn open(mode: Mode) -> Self {
        let mut output = Self {
            stream: None,
            ring: Arc::new(Mutex::new(Ring::new())),
        };
        if mode == Mode::On {
            match output.connect() {
                Ok(stream) => output.stream = Some(stream),
                Err(error) => eprintln!(
                    "hp2-native: audio unavailable: {error}; continuing without device output"
                ),
            }
        }
        output
    }
    fn connect(&self) -> Result<cpal::Stream, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no default output device")?;
        let default = device.default_output_config().map_err(|e| e.to_string())?;
        let config = device
            .supported_output_configs()
            .ok()
            .and_then(|ranges| {
                ranges
                    .filter(|r| {
                        r.channels() == default.channels()
                            && matches!(
                                r.sample_format(),
                                cpal::SampleFormat::I16 | cpal::SampleFormat::F32
                            )
                    })
                    .find(|r| r.min_sample_rate().0 <= 44100 && r.max_sample_rate().0 >= 44100)
                    .map(|r| r.with_sample_rate(cpal::SampleRate(44100)))
            })
            .unwrap_or(default);
        if config.channels() == 0 || config.sample_rate().0 == 0 {
            return Err("invalid output format".into());
        }
        let stream = match config.sample_format() {
            cpal::SampleFormat::I16 => build::<i16>(&device, &config.config(), self.ring.clone()),
            cpal::SampleFormat::F32 => build::<f32>(&device, &config.config(), self.ring.clone()),
            format => return Err(format!("unsupported device format {format}")),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        eprintln!(
            "hp2-native: audio {} Hz, {} channels, {:?}; native 44100 Hz, queue target 100 ms",
            config.sample_rate().0,
            config.channels(),
            config.sample_format()
        );
        Ok(stream)
    }
    /// Queues one simulation frame. Overflow discards old audio down to the 100 ms target.
    pub fn push(&mut self, pcm: &[[i16; 2]]) {
        if self.stream.is_some()
            && let Ok(mut ring) = self.ring.lock()
        {
            ring.push(pcm);
        }
    }
    /// Clears queued audio and resampling phase at reset, entry changes or intro skipping.
    pub fn clear(&mut self) {
        if let Ok(mut ring) = self.ring.lock() {
            ring.clear();
        }
    }
}
impl Drop for Output {
    fn drop(&mut self) {
        if self.stream.take().is_some()
            && let Ok(ring) = self.ring.lock()
        {
            eprintln!(
                "hp2-native: audio underrun output frames {}, overflow discarded native frames {}",
                ring.underruns, ring.overflows
            );
        }
    }
}
fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ring: Arc<Mutex<Ring>>,
) -> Result<cpal::Stream, String> {
    let channels = usize::from(config.channels);
    let ratio = 44100.0 / f64::from(config.sample_rate.0);
    let warned = AtomicBool::new(false);
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                let Ok(mut ring) = ring.lock() else {
                    data.fill(T::from_sample(0.0));
                    return;
                };
                for frame in data.chunks_mut(channels) {
                    let [left, right] = ring.sample(ratio);
                    for (side, sample) in frame.iter_mut().enumerate() {
                        *sample = T::from_sample(if channels == 1 {
                            (left + right) * 0.5
                        } else {
                            match side {
                                0 => left,
                                1 => right,
                                _ => 0.0,
                            }
                        });
                    }
                }
            },
            move |error| {
                if !warned.swap(true, Ordering::Relaxed) {
                    eprintln!("hp2-native: audio device error: {error}");
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn linear_resampling_consumes_native_frames_and_reset_removes_tail() {
        let mut r = Ring::new();
        r.clear();
        r.push(&[[0, 0], [16384, -16384], [32767, -32768], [0, 0]]);
        assert_eq!(r.sample(0.5), [0.0, 0.0]);
        assert_eq!(r.sample(0.5), [0.25, -0.25]);
        assert_eq!(r.sample(0.5), [0.5, -0.5]);
        assert_eq!(r.queue.len(), 3);
        r.clear();
        assert_eq!(r.sample(1.0), [0.0; 2]);
        assert_eq!(r.underruns, 1);
    }
    #[test]
    fn overflow_discards_oldest_and_retains_exact_target() {
        let mut r = Ring::new();
        r.push(&vec![[123, -123]; LIMIT]);
        assert_eq!(r.queue.len(), TARGET);
        assert_eq!(r.overflows, LIMIT as u64);
        assert_eq!(r.queue.front(), Some(&[123, -123]));
    }
}
