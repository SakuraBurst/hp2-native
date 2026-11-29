use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

use crate::json::Json;
use crate::player_preview::checkpoint::Start;
use crate::player_preview::{MAX_FRAMES, Pad, SCHEDULE_SCHEMA};

pub(super) struct InputRecording {
    path: PathBuf,
    start: Start,
    frames: u64,
    events: Vec<Json>,
    pad: Pad,
    pending_reset: bool,
    saved_frames: u64,
    failed_capture: Option<u64>,
    saved_capture: Option<u64>,
    finished: bool,
}

impl InputRecording {
    pub(super) fn new(path: PathBuf, start: Start) -> io::Result<Self> {
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    path.display().to_string(),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        Ok(Self {
            path,
            start,
            frames: 0,
            events: Vec::new(),
            pad: Pad::default(),
            pending_reset: false,
            saved_frames: 0,
            failed_capture: None,
            saved_capture: None,
            finished: false,
        })
    }

    pub(super) fn reset(&mut self) {
        self.pending_reset = true;
    }

    pub(super) fn finish(&mut self) {
        self.finished = true;
    }

    pub(super) fn step(&mut self, pad: Pad) {
        if self.finished {
            return;
        }
        if self.frames == MAX_FRAMES {
            eprintln!("hp2-native: input recording reached its {MAX_FRAMES}-frame limit");
            self.finish();
            return;
        }
        if self.pending_reset {
            self.events.push(Json::obj([
                ("frame", self.frames.into()),
                ("action", Json::str("reset")),
            ]));
            self.pending_reset = false;
            self.pad = Pad::default();
        }
        for (button, previous, current) in [
            ("START", self.pad.start, pad.start),
            ("SELECT", self.pad.select, pad.select),
            ("R1", self.pad.r1, pad.r1),
            ("UP", self.pad.up, pad.up),
            ("DOWN", self.pad.down, pad.down),
            ("LEFT", self.pad.left, pad.left),
            ("RIGHT", self.pad.right, pad.right),
            ("CROSS", self.pad.cross, pad.cross),
            ("CIRCLE", self.pad.circle, pad.circle),
            ("TRIANGLE", self.pad.triangle, pad.triangle),
            ("SQUARE", self.pad.square, pad.square),
        ] {
            if previous != current {
                self.events.push(Json::obj([
                    ("frame", self.frames.into()),
                    (
                        "action",
                        Json::str(if current { "press" } else { "release" }),
                    ),
                    ("button", Json::str(button)),
                ]));
            }
        }
        if let Some(axes) = pad.axes {
            for (i, name) in ["LX", "LY", "RX", "RY"].iter().enumerate() {
                if let Some(&value) = axes.get(i)
                    && self.pad.axes.and_then(|a| a.get(i).copied()) != Some(value)
                {
                    self.events.push(Json::obj([
                        ("frame", self.frames.into()),
                        ("action", Json::str("axis")),
                        ("axis", Json::str(*name)),
                        ("value", u32::from(value).into()),
                    ]));
                }
            }
        }
        self.pad = pad;
        self.frames += 1;
    }

    pub(super) fn finish_on_draw_error(&mut self) {
        if !self.finished && self.frames != 0 && !self.pending_reset {
            self.failed_capture = Some(self.frames);
            self.finish();
        }
    }

    fn json(&self) -> Json {
        Json::obj([
            ("schema", Json::str(SCHEDULE_SCHEMA)),
            ("frames", self.frames.into()),
            ("events", Json::Arr(self.events.clone())),
            (
                "captures",
                Json::Arr(self.failed_capture.into_iter().map(Json::from).collect()),
            ),
            ("notes", Json::str(format!("--start {}", self.start.name()))),
        ])
    }

    pub(super) fn save(&mut self) -> io::Result<()> {
        let frames = self.frames;
        if frames == self.saved_frames && self.failed_capture == self.saved_capture {
            return Ok(());
        }
        let mut temporary = self.path.as_os_str().to_owned();
        temporary.push(format!(".{}.tmp", std::process::id()));
        let temporary = PathBuf::from(temporary);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let result = (|| {
            writeln!(file, "{}", self.json().to_compact())?;
            file.sync_all()?;
            drop(file);
            if self.saved_frames == 0 {
                // Publish without replacing another recording created since startup.
                fs::hard_link(&temporary, &self.path)
            } else {
                fs::rename(&temporary, &self.path)
            }
        })();
        let _ = fs::remove_file(&temporary);
        result?;
        self.saved_frames = frames;
        self.saved_capture = self.failed_capture;
        eprintln!(
            "hp2-native: input recording saved to {}",
            self.path.display()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_preview::{ScheduleAction, parse_schedule};

    #[test]
    fn records_reset_and_held_final_button() -> Result<(), String> {
        let unused =
            std::env::temp_dir().join(format!("hp2-input-recording-{}.json", std::process::id()));
        let mut recording =
            InputRecording::new(unused, Start::Courtyard).map_err(|error| error.to_string())?;
        let held = Pad {
            cross: true,
            ..Pad::default()
        };
        recording.step(held);
        recording.step(held);
        recording.reset();
        recording.step(held);
        recording.step(held);
        let schedule = parse_schedule(&recording.json().to_compact())?;
        assert_eq!(schedule.frames, 4);
        assert_eq!(
            schedule.events,
            [
                (0, ScheduleAction::Press("CROSS".into())),
                (2, ScheduleAction::Reset),
                (2, ScheduleAction::Press("CROSS".into())),
            ]
        );
        Ok(())
    }
}
