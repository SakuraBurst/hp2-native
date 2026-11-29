//! Create-new, bounded headless capture. Full presentation pictures are streamed to
//! one RGB5 file with a JSONL index; no per-frame output list or World journal is retained.
use super::*;
use crate::capture::OutputDir;
use std::io::{BufWriter, Write};
fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}
/// Run a finite ordinary input schedule with bounded diagnostics and optional subframes.
/// With interpolation enabled every subframe is written into presentations.rgb5-le.bin.
/// Off captures only the schedule's selected frames, preserving bounded disk use.
pub fn run(
    cue: &Path,
    input: &Path,
    output: &Path,
    rule: ClutRule,
    mode: PlayerRender,
    effects: EffectLayer,
    options: Options,
) -> Result<HeadlessReport, String> {
    if options.substeps == 0 || options.substeps > 16 || options.max_fps.is_some() {
        return Err("invalid headless presentation options".into());
    }
    if !options.interpolation && options.substeps != 1 {
        return Err("substeps require interpolation".into());
    }
    if options.interpolation && mode != PlayerRender::Model {
        return Err("interpolation requires model render mode".into());
    }
    if options.start == crate::player_preview::checkpoint::Start::Loader {
        return crate::native_loader::headless::run(cue, input, output, rule, options);
    }
    crate::capture::ensure_absent(output).map_err(io)?;
    let text = std::fs::read_to_string(input).map_err(io)?;
    let schedule = parse_schedule(&text).map_err(io)?;
    let mut scene = PlayerPreview::load_start(cue, options.start).map_err(io)?;
    if options.start != crate::player_preview::checkpoint::Start::Courtyard {
        crate::player_preview::checkpoint::cache::prune_previous_engines();
    }
    scene
        .configure_memory_card(&options.memory_card, false)
        .map_err(io)?;
    scene.mode = mode;
    scene.effects = effects;
    let mut pair = Presentation::new(&scene).map_err(io)?;
    let mut out = OutputDir::create(output).map_err(io)?;
    let mut audio = crate::audio::Capture::new(options.audio, &mut out)?;
    let mut frames = BufWriter::new(out.stream("frames.jsonl").map_err(io)?);
    let mut index = BufWriter::new(out.stream("presentations.jsonl").map_err(io)?);
    let mut pictures = BufWriter::new(out.stream("presentations.rgb5-le.bin").map_err(io)?);
    let mut pad = schedule.initial_pad();
    let mut next = 0;
    let mut run = 0u32;
    let mut ticks = 0u64;
    let mut count = 0u64;
    let mut offset = 0u64;
    let mut stepped = 0u64;
    let mut capture = |scene: &PlayerPreview,
                       pair: &Presentation,
                       f: Option<u64>,
                       after_frames: u64,
                       run: u32|
     -> Result<(), String> {
        for k in 1..=options.substeps {
            let alpha = Alpha::new(k, options.substeps).map_err(io)?;
            let fb = if options.interpolation {
                pair.render(scene, alpha, rule)
            } else {
                scene.render(rule)
            }
            .map_err(io)?;
            let bytes = fb.rgb5_le_bytes();
            // Check the real endpoint pixels, rather than a summary/hash shortcut.
            if k == options.substeps && fb != scene.render(rule).map_err(io)? {
                return Err("presentation endpoint differs from simulation".to_owned());
            }
            pictures.write_all(&bytes).map_err(io)?;
            let record = Json::obj([
                ("frame", f.into()),
                ("after_frames", after_frames.into()),
                ("scene_frame", scene.frames.into()),
                ("run", run.into()),
                ("resource_epoch", epoch(scene).into()),
                ("numerator", k.into()),
                ("denominator", options.substeps.into()),
                ("offset", offset.into()),
                ("bytes", bytes.len().into()),
                ("rgb5_le_sha256", crate::hash::sha256_hex(&bytes).into()),
                ("snapshots", pair.snapshot_count().into()),
            ]);
            writeln!(index, "{}", record.to_compact()).map_err(io)?;
            count += 1;
            offset = offset
                .checked_add(bytes.len() as u64)
                .ok_or("presentation stream size overflow")?;
        }
        Ok(())
    };
    if schedule.captures.first() == Some(&0) {
        capture(&scene, &pair, None, 0, run)?;
    }
    let mut stopped = None;
    for f in 0..schedule.frames {
        while let Some((at, action)) = schedule.events.get(next) {
            if *at != f {
                break;
            }
            match action {
                ScheduleAction::Axis(a, v) => pad.set_axis(a, *v)?,
                ScheduleAction::Press(b) => pad.set(b, true)?,
                ScheduleAction::Release(b) => pad.set(b, false)?,
                ScheduleAction::Reset => {
                    scene.try_reset().map_err(io)?;
                    pad = schedule.initial_pad();
                    run = run.checked_add(1).ok_or("reset counter overflow")?;
                }
            }
            next += 1;
        }
        let delta = schedule
            .vsync_deltas
            .get(f as usize)
            .copied()
            .unwrap_or(DEFAULT_VSYNCS_PER_FRAME);
        let report = match scene.step_plain(pad, delta) {
            Ok(report) => report,
            Err(e) => {
                stopped = Some(format!("frame{f}: {e}"));
                break;
            }
        };
        audio.step(&mut scene, f)?;
        pair.advance(&scene, &report).map_err(io)?;
        ticks += u64::from(report.ticks);
        stepped += 1;
        let mut row = frame_json_with_player(
            f,
            pad,
            delta,
            &report,
            scene.diagnostic_player().map_err(io)?.as_ref(),
        );
        if let Json::Obj(fields) = &mut row {
            fields.push(("run".into(), run.into()));
            fields.push(("room".into(), scene.room_state_json().map_err(io)?));
            fields.push(("rng".into(), scene.world.rand.seed.into()));
            fields.push(("scene_frames".into(), scene.frames.into()));
            fields.push(("total_ticks".into(), scene.ticks.into()));
            fields.push(("dialogue".into(), scene.dialogue_state_json().map_err(io)?));
            {
                let SceneWorld::Native(native) = &scene.world;
                fields.push((
                    "journal_count".into(),
                    native.journal().event_count().into(),
                ));
                fields.push((
                    "journal_retained".into(),
                    native.journal().events().len().into(),
                ));
                if let Some(memory) = native.parts.level.initial_memory() {
                    fields.push((
                        "current".into(),
                        Json::Arr(memory.current().iter().copied().map(Json::from).collect()),
                    ));
                    fields.push((
                        "saved".into(),
                        Json::Arr(memory.saved().iter().copied().map(Json::from).collect()),
                    ));
                    fields.push((
                        "current_known".into(),
                        Json::Arr(
                            memory
                                .current_known_masks()
                                .iter()
                                .copied()
                                .map(Json::from)
                                .collect(),
                        ),
                    ));
                    fields.push((
                        "saved_known".into(),
                        Json::Arr(
                            memory
                                .saved_known_masks()
                                .iter()
                                .copied()
                                .map(Json::from)
                                .collect(),
                        ),
                    ));
                }
            }
        }
        writeln!(frames, "{}", row.to_compact()).map_err(io)?;
        if options.interpolation || schedule.captures.contains(&(f + 1)) {
            capture(&scene, &pair, Some(f), f + 1, run)?;
        }
    }
    for stream in [&mut frames, &mut index, &mut pictures] {
        stream.flush().map_err(io)?;
        stream.get_ref().sync_all().map_err(io)?;
    }
    let mut manifest = vec![
        (
            "schema".into(),
            "hp2.native.player-preview-presentation/1".into(),
        ),
        (
            "input_schedule_sha256".into(),
            crate::hash::sha256_hex(text.as_bytes()).into(),
        ),
        ("frames_stepped".into(), stepped.into()),
        ("start".into(), options.start.name().into()),
        ("ticks_run".into(), ticks.into()),
        ("interpolation".into(), options.interpolation.into()),
        ("substeps".into(), options.substeps.into()),
        ("pictures".into(), count.into()),
        ("picture_bytes".into(), offset.into()),
        (
            "diagnostics".into(),
            "bounded; stream every frame; zero retained World journal".into(),
        ),
        ("frame_format".into(), crate::capture::frame_format_json()),
        ("stopped".into(), stopped.as_deref().into()),
    ];
    manifest.push(("audio".into(), audio.finish(scene.audio_features())?));
    manifest.extend(scene.level.manifest_sections(cue));
    out.write("manifest.json", Json::Obj(manifest).to_pretty().as_bytes())
        .map_err(io)?;
    if let Some(e) = stopped {
        return Err(e);
    }
    Ok(HeadlessReport {
        files: out.files().to_vec(),
        frames: stepped,
        ticks,
    })
}
