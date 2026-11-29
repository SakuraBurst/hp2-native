//! Host-only controls, composed on a copy of the native framebuffer.
use crate::frame::{Framebuffer, HEIGHT, WIDTH};
use std::time::{Duration, Instant};

use super::super::presenter::letterbox;

const BUTTON_X: usize = WIDTH - 116;
const BUTTON_Y: usize = 4;
const BUTTON_WIDTH: usize = 112;
const BUTTON_HEIGHT: usize = 13;

/// Successful window presents per elapsed host second, sampled over at least half a second.
#[derive(Default)]
pub(super) struct FrameRate {
    start: Option<Instant>,
    frames: u32,
    pub(super) value: Option<f64>,
}

impl FrameRate {
    pub(super) fn presented(&mut self, now: Instant) {
        let Some(start) = self.start else {
            self.start = Some(now);
            return;
        };
        self.frames = self.frames.saturating_add(1);
        let elapsed = now.saturating_duration_since(start);
        if elapsed >= Duration::from_millis(500) {
            self.value = Some(f64::from(self.frames) / elapsed.as_secs_f64());
            self.start = Some(now);
            self.frames = 0;
        }
    }
}

pub(super) fn skip_hit(cursor: (f64, f64), size: (u32, u32)) -> bool {
    let Some(v) = letterbox(size.0, size.1) else {
        return false;
    };
    let x = (cursor.0 - f64::from(v.x)) * WIDTH as f64 / f64::from(v.width);
    let y = (cursor.1 - f64::from(v.y)) * HEIGHT as f64 / f64::from(v.height);
    (BUTTON_X as f64..(BUTTON_X + BUTTON_WIDTH) as f64).contains(&x)
        && (BUTTON_Y as f64..(BUTTON_Y + BUTTON_HEIGHT) as f64).contains(&y)
}

pub(super) fn compose(
    frame: &Framebuffer,
    fps: Option<f64>,
    simulation: Option<f64>,
    intro: bool,
    skipping: bool,
) -> Framebuffer {
    let mut words = frame.words().to_vec();
    let counter = format!(
        "FPS {} SIM {}",
        fps.map_or_else(|| "--".into(), |v| format!("{v:.1}")),
        simulation.map_or_else(|| "--".into(), |v| format!("{v:.1}"))
    );
    panel(&mut words, 4, 4, counter.len() * 6 + 6, 13);
    text(&mut words, 7, 7, &counter);
    if intro {
        panel(&mut words, BUTTON_X, BUTTON_Y, BUTTON_WIDTH, BUTTON_HEIGHT);
        text(
            &mut words,
            BUTTON_X + 5,
            BUTTON_Y + 3,
            if skipping {
                "SKIPPING"
            } else {
                "SKIP INTRO (ENTER)"
            },
        );
    }
    Framebuffer::from_words(&words).unwrap_or_else(|| frame.clone())
}

fn panel(words: &mut [u16], x: usize, y: usize, width: usize, height: usize) {
    for row in y..y + height {
        for column in x..x + width {
            if let Some(pixel) = words.get_mut(row * WIDTH + column) {
                *pixel = if row == y
                    || row == y + height - 1
                    || column == x
                    || column == x + width - 1
                {
                    0x4210
                } else {
                    0
                };
            }
        }
    }
}

fn text(words: &mut [u16], x: usize, y: usize, value: &str) {
    for (index, letter) in value.bytes().enumerate() {
        for (row, bits) in glyph(letter).into_iter().enumerate() {
            for column in 0..5 {
                if bits & (1 << (4 - column)) != 0
                    && let Some(pixel) = words.get_mut((y + row) * WIDTH + x + index * 6 + column)
                {
                    *pixel = 0x7FFF;
                }
            }
        }
    }
}

fn glyph(letter: u8) -> [u8; 7] {
    match letter {
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 14],
        b'I' => [14, 4, 4, 4, 4, 4, 14],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'(' => [2, 4, 8, 8, 8, 4, 2],
        b')' => [8, 4, 2, 2, 2, 4, 8],
        b'.' => [0, 0, 0, 0, 0, 6, 6],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        _ => [0; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::{FrameRate, skip_hit};
    use std::time::{Duration, Instant};

    #[test]
    fn fps_measures_actual_present_intervals_and_includes_stalls() {
        let start = Instant::now();
        let mut fps = FrameRate::default();
        fps.presented(start);
        for i in 1..15 {
            fps.presented(start + Duration::from_secs_f64(f64::from(i) / 30.0));
        }
        assert_eq!(fps.value, None);
        fps.presented(start + Duration::from_millis(500));
        assert_eq!(fps.value, Some(30.0));
        fps.presented(start + Duration::from_millis(1500));
        assert_eq!(fps.value, Some(1.0));
    }

    #[test]
    fn button_hit_tracks_letterboxing_and_excludes_black_bars() {
        assert!(skip_hit((800.0, 140.0), (1024, 720)));
        assert!(!skip_hit((800.0, 100.0), (1024, 720)));
        assert!(!skip_hit((800.0, 155.0), (1024, 720)));
        assert!(!skip_hit((800.0, 140.0), (0, 720)));
        assert!(skip_hit((400.0, 8.0), (512, 240)));
        assert!(!skip_hit((395.0, 8.0), (512, 240)));
    }
}
