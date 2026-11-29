//! Player command-line parsing, independent of the window adapter.
use crate::player_preview::{
    EffectLayer, checkpoint::Start, memory_card::Policy, presentation::Options,
};
use std::{ffi::OsString, fmt, path::PathBuf};

/// Short player help, shared by the executable and tests.
pub const USAGE: &str = "\
hp2-native — Harry Potter and the Chamber of Secrets (PlayStation, SLUS-01503)
Native engine. Supply your own NTSC-U CUE/BIN disc image.

Usage: hp2-native [--cue] <GAME.cue> [options]
You can also drag a .cue file onto hp2-native.exe.

Controls:
  Arrows / WASD  Move       Space  Cast / confirm    Left Shift  Aim
  F  Talk / advance        E  Drop a held object    Q  Special jinx
  Enter  Pause             Tab  Photo album        Escape  Quit
  R  Restore selected start; click Skip Intro to fast-forward the opening.
  See README.md for pause, menus, gamepads and all controls.

Options:
  --start <name>              loader (default), boot, menu, courtyard, after-*
                             Quick starts require the official English disc.
  --memory-card <path>       Use a raw 128-KiB memory card (created if absent).
  --no-memory-card           Play without a memory card.
  --record-input <file>      Record window input to a new JSON file.
  --audio on|off|wav         Window: on; headless: off. WAV needs headless.
  --frame-interpolation on|off   Smooth window presentation (default: on).
  --effects on|off           Show original visual effects (default: on).
  --headless --input <json> --output <new-dir>   Replay without a window.
  --diagnostics bounded|full   Full tracing requires --start boot.
  --smoke --output <new-dir>  Automatic window check.
  --help, -h                 Show this help.
  --version                  Show the engine version.

Saves: Windows %APPDATA%\\hp2-native\\memory-card-1.mcd
       Linux $XDG_DATA_HOME/hp2-native/memory-card-1.mcd
       (default: ~/.local/share/hp2-native/memory-card-1.mcd).
Headless and smoke use no card unless --memory-card is supplied.
README.md documents quick starts, supported images and known limitations.
";

/// One parsed invocation.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Print player help.
    Help,
    /// Print package version.
    Version,
    /// Run the game or an input replay.
    Play {
        /// User's disc image.
        cue: PathBuf,
        /// Headless input replay, if requested.
        input: Option<PathBuf>,
        /// New input recording file for a window session.
        record_input: Option<PathBuf>,
        /// New replay or smoke output directory.
        output: Option<PathBuf>,
        /// Run the automatic window check.
        smoke: bool,
        /// Retain full boot diagnostics instead of bounded presentation.
        full: bool,
        /// Visual effect policy.
        effects: EffectLayer,
        /// Simulation entry and presentation policies.
        options: Options,
    },
}

/// Invalid or conflicting player arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(String);
impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for UsageError {}
fn error(text: impl Into<String>) -> UsageError {
    UsageError(text.into())
}
fn flag(value: &mut bool, name: &str) -> Result<(), UsageError> {
    if *value {
        return Err(error(format!("{name} given more than once")));
    }
    *value = true;
    Ok(())
}
fn value<T: From<OsString>>(
    slot: &mut Option<T>,
    name: &str,
    next: Option<OsString>,
) -> Result<(), UsageError> {
    let next = next
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error(format!("{name} needs a value")))?;
    if slot.replace(next.into()).is_some() {
        return Err(error(format!("{name} given more than once")));
    }
    Ok(())
}
fn toggle(text: Option<&str>, default: bool, name: &str) -> Result<bool, UsageError> {
    match text {
        None => Ok(default),
        Some("on") => Ok(true),
        Some("off") => Ok(false),
        _ => Err(error(format!("{name} expects on|off"))),
    }
}

/// Parse positional CUE paths (including non-UTF-8 paths) and the supported player options.
pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Command, UsageError> {
    let (mut cue, mut input, mut output, mut record_input, mut card) =
        (None, None, None, None, None);
    let mut start: Option<OsString> = None;
    let mut audio: Option<OsString> = None;
    let mut interpolation: Option<OsString> = None;
    let mut effects: Option<OsString> = None;
    let mut diagnostics: Option<OsString> = None;
    let (mut headless, mut smoke, mut no_card, mut help, mut version) =
        (false, false, false, false, false);
    let mut args = args.into_iter();
    let mut positional = false;
    while let Some(arg) = args.next() {
        let name = arg.to_str().unwrap_or("");
        if positional || !name.starts_with('-') {
            value(&mut cue, "CUE path", Some(arg))?;
            continue;
        }
        match name {
            "--" => positional = true,
            "--help" | "-h" => flag(&mut help, name)?,
            "--version" => flag(&mut version, name)?,
            "--headless" => flag(&mut headless, name)?,
            "--smoke" => flag(&mut smoke, name)?,
            "--no-memory-card" => flag(&mut no_card, name)?,
            "--cue" => value(&mut cue, name, args.next())?,
            "--input" => value(&mut input, name, args.next())?,
            "--output" => value(&mut output, name, args.next())?,
            "--record-input" => value(&mut record_input, name, args.next())?,
            "--memory-card" => value(&mut card, name, args.next())?,
            "--start" => value(&mut start, name, args.next())?,
            "--audio" => value(&mut audio, name, args.next())?,
            "--frame-interpolation" => value(&mut interpolation, name, args.next())?,
            "--effects" => value(&mut effects, name, args.next())?,
            "--diagnostics" => value(&mut diagnostics, name, args.next())?,
            _ => return Err(error(format!("unknown option: {}", arg.to_string_lossy()))),
        }
    }
    if help {
        return Ok(Command::Help);
    }
    if version {
        return Ok(Command::Version);
    }
    let cue = cue.ok_or_else(|| error("a CUE path is required; see --help"))?;
    if headless && smoke {
        return Err(error("--headless and --smoke exclude each other"));
    }
    if headless != input.is_some() {
        return Err(error(
            "--headless requires --input; --input requires --headless",
        ));
    }
    if (headless || smoke) != output.is_some() {
        return Err(error("--output is required for --headless/--smoke only"));
    }
    if record_input.is_some() && (headless || smoke) {
        return Err(error("--record-input requires an ordinary window"));
    }
    if no_card && (card.is_some() || headless || smoke) {
        return Err(error(
            "--no-memory-card requires an ordinary window and excludes --memory-card",
        ));
    }
    let text = |s: &Option<OsString>| -> Result<Option<String>, UsageError> {
        s.as_ref()
            .map(|s| {
                s.to_str()
                    .map(str::to_owned)
                    .ok_or_else(|| error("option value must be UTF-8"))
            })
            .transpose()
    };
    let start = text(&start)?
        .as_deref()
        .map(Start::parse)
        .transpose()
        .map_err(error)?
        .unwrap_or(Start::Loader);
    let full = match text(&diagnostics)?.as_deref() {
        None | Some("bounded") => false,
        Some("full") => true,
        _ => return Err(error("--diagnostics expects bounded|full")),
    };
    if diagnostics.is_some() && !headless {
        return Err(error("--diagnostics requires --headless"));
    }
    if full && start != Start::Boot {
        return Err(error("full diagnostics require --start boot"));
    }
    let interpolation = toggle(
        text(&interpolation)?.as_deref(),
        !headless && !smoke,
        "--frame-interpolation",
    )?;
    if full && interpolation {
        return Err(error("full diagnostics require --frame-interpolation off"));
    }
    let effects = text(&effects)?
        .as_deref()
        .map(EffectLayer::parse)
        .transpose()
        .map_err(error)?
        .unwrap_or_default();
    let audio = text(&audio)?
        .as_deref()
        .map(crate::audio::Mode::parse)
        .transpose()
        .map_err(error)?
        .unwrap_or(if headless {
            crate::audio::Mode::Off
        } else {
            crate::audio::Mode::On
        });
    if audio == crate::audio::Mode::Wav && !headless {
        return Err(error("--audio wav requires --headless"));
    }
    let memory_card = match card {
        Some(p) => Policy::Path(p),
        None if no_card => Policy::None,
        None => Policy::Automatic,
    };
    Ok(Command::Play {
        cue,
        input,
        output,
        record_input,
        smoke,
        full,
        effects,
        options: Options {
            start,
            memory_card,
            interpolation,
            max_fps: None,
            substeps: 1,
            audio,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(args: &[&str]) -> Result<Command, UsageError> {
        parse(args.iter().map(OsString::from))
    }
    #[test]
    fn player_invocations() {
        assert_eq!(run(&["--help"]), Ok(Command::Help));
        assert_eq!(run(&["--version"]), Ok(Command::Version));
        assert_eq!(run(&["game.cue"]), run(&["--cue", "game.cue"]));
        assert!(matches!(
            run(&["game.cue"]),
            Ok(Command::Play {
                options: Options {
                    start: Start::Loader,
                    interpolation: true,
                    ..
                },
                ..
            })
        ));
        assert!(
            run(&[
                "game.cue",
                "--headless",
                "--input",
                "a.json",
                "--output",
                "new"
            ])
            .is_ok()
        );
        assert!(USAGE.lines().count() <= 60);
    }
    #[test]
    fn rejects_removed_modes_and_conflicts() {
        for args in [
            vec![],
            vec!["game.cue", "other.cue"],
            vec!["game.cue", "--scene", "language"],
            vec!["game.cue", "--player-render", "marker"],
            vec!["game.cue", "--clut-rule", "pcsx-redux"],
            vec!["game.cue", "--headless"],
            vec!["game.cue", "--input", "a"],
            vec!["game.cue", "--output", "a"],
            vec!["game.cue", "--memory-card", "a", "--no-memory-card"],
            vec!["game.cue", "--effects", "bad"],
            vec!["game.cue", "--start", "bad"],
            vec!["game.cue", "--audio", "wav"],
            vec![
                "game.cue",
                "--start",
                "loader",
                "--headless",
                "--input",
                "a",
                "--output",
                "b",
                "--diagnostics",
                "full",
            ],
        ] {
            assert!(run(&args).is_err(), "{args:?}");
        }
        assert!(
            run(&["--scene", "language"])
                .is_err_and(|error| error.to_string().contains("unknown option"))
        );
    }
}
