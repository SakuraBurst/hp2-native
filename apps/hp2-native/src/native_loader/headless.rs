//! Bounded loader and root capture with independent RGB24 and RGB5 streams.
use super::*;
use crate::{
    capture::OutputDir,
    json::Json,
    player_preview::{HeadlessReport, ScheduleAction, parse_schedule, presentation::Options},
};
use std::io::{BufWriter, Write};
/// Runs an ordinary pad schedule from SLUS through the native US.GAM root.
pub fn run(
    cue: &Path,
    input: &Path,
    output: &Path,
    rule: hp2_psx_gpu_subset::ClutRule,
    options: Options,
) -> Result<HeadlessReport, String> {
    crate::capture::ensure_absent(output).map_err(|e| e.to_string())?;
    let input_text = std::fs::read_to_string(input).map_err(|e| e.to_string())?;
    let schedule = parse_schedule(&input_text).map_err(|e| e.to_string())?;
    let mut session = session::Session::new(cue, options.clone(), false)?;
    let mut out = OutputDir::create(output).map_err(|e| e.to_string())?;
    let mut frames = BufWriter::new(out.stream("frames.jsonl").map_err(|e| e.to_string())?);
    let mut index = BufWriter::new(
        out.stream("presentations.jsonl")
            .map_err(|e| e.to_string())?,
    );
    let mut rgb5 = BufWriter::new(
        out.stream("presentations.rgb5-le.bin")
            .map_err(|e| e.to_string())?,
    );
    let mut rgb24 = BufWriter::new(
        out.stream("presentations.rgb24.bin")
            .map_err(|e| e.to_string())?,
    );
    let mut audio = crate::audio::Capture::new(options.audio, &mut out)?;
    let mut pad = schedule.initial_pad();
    let mut next = 0;
    let mut offsets = [0u64; 2];
    let mut stepped = 0;
    let mut count = 0u64;
    let mut stopped = None;
    for frame in 0..schedule.frames {
        while let Some((at, action)) = schedule.events.get(next) {
            if *at != frame {
                break;
            }
            match action {
                ScheduleAction::Axis(axis, value) => pad.set_axis(axis, *value)?,
                ScheduleAction::Press(button) => pad.set(button, true)?,
                ScheduleAction::Release(button) => pad.set(button, false)?,
                ScheduleAction::Reset => {
                    session = session::Session::new(cue, options.clone(), false)?;
                    pad = schedule.initial_pad();
                }
            }
            next += 1;
        }
        let delta = schedule
            .vsync_deltas
            .get(frame as usize)
            .copied()
            .unwrap_or(2);
        let pcm = match session.step(pad, delta) {
            Ok(pcm) => pcm,
            Err(e) => {
                stopped = Some(format!("frame{frame}: {e}"));
                break;
            }
        };
        audio.pcm(pcm)?;
        stepped += 1;
        writeln!(frames, "{}", session.state(frame)?.to_compact()).map_err(|e| e.to_string())?;
        if options.interpolation || schedule.captures.contains(&(frame + 1)) {
            let picture = session.picture(rule)?;
            let bytes = picture.bytes();
            let which = usize::from(matches!(picture, Picture::Rgb24(_)));
            let file = if which == 0 {
                "presentations.rgb5-le.bin"
            } else {
                "presentations.rgb24.bin"
            };
            for k in 1..=options.substeps {
                if which == 0 {
                    rgb5.write_all(&bytes)
                } else {
                    rgb24.write_all(&bytes)
                }
                .map_err(|e| e.to_string())?;
                let row = Json::obj([
                    ("frame", frame.into()),
                    ("after_frames", (frame + 1).into()),
                    ("format", picture.format().into()),
                    ("file", file.into()),
                    ("width", picture.width().into()),
                    ("height", 240u32.into()),
                    ("offset", offsets[which].into()),
                    ("bytes", bytes.len().into()),
                    ("numerator", k.into()),
                    ("denominator", options.substeps.into()),
                    ("sha256", crate::hash::sha256_hex(&bytes).into()),
                ]);
                writeln!(index, "{}", row.to_compact()).map_err(|e| e.to_string())?;
                offsets[which] += bytes.len() as u64;
                count += 1;
            }
        }
    }
    for stream in [&mut frames, &mut index, &mut rgb5, &mut rgb24] {
        stream.flush().map_err(|e| e.to_string())?;
        stream.get_ref().sync_all().map_err(|e| e.to_string())?;
    }
    let milestones = session
        .loader
        .milestones()
        .iter()
        .map(|m| {
            Json::obj([
                ("pc", format!("{:06X}", m.pc).into()),
                ("vblank", m.vblank.into()),
            ])
        })
        .collect();
    let manifest = Json::obj([
        ("schema", "hp2.native.player-preview-presentation/1".into()),
        ("start", "loader".into()),
        (
            "input_schedule_sha256",
            crate::hash::sha256_hex(input_text.as_bytes()).into(),
        ),
        ("frames_stepped", stepped.into()),
        ("pictures", count.into()),
        ("picture_bytes", (offsets[0] + offsets[1]).into()),
        ("loader_milestones", Json::Arr(milestones)),
        (
            "bios_printf",
            Json::Arr(
                session
                    .loader
                    .bios_messages()
                    .iter()
                    .cloned()
                    .map(Json::Str)
                    .collect(),
            ),
        ),
        ("audio", audio.finish(&session.features())?),
        ("stopped", stopped.as_deref().into()),
    ]);
    out.write("manifest.json", manifest.to_pretty().as_bytes())
        .map_err(|e| e.to_string())?;
    if let Some(e) = stopped {
        return Err(e);
    }
    Ok(HeadlessReport {
        files: out.files().to_vec(),
        frames: stepped,
        ticks: session.game.as_ref().map_or(0, |game| game.ticks),
    })
}
