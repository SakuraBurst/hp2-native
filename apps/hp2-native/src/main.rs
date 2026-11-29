//! The player executable.
#![forbid(unsafe_code)]
use hp2_native::{
    cli::{self, Command},
    player_preview::{self, PlayerRender},
};
use std::process::ExitCode;
fn main() -> ExitCode {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    if args.is_empty() {
        print!("{}", cli::USAGE);
        return ExitCode::from(2);
    }
    let command = match cli::parse(args) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("hp2-native: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match command {
        Command::Help => {
            print!("{}", cli::USAGE);
            Ok(())
        }
        Command::Version => {
            println!("hp2-native {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::Play {
            cue,
            input,
            output,
            record_input,
            smoke,
            full,
            effects,
            options,
        } => {
            match hp2_native::disc_identity::inspect(&cue) {
                Ok(identity) => {
                    for notice in identity.notices() {
                        eprintln!("hp2-native: {notice}");
                    }
                }
                Err(error) => {
                    eprintln!("hp2-native: {error}");
                    return ExitCode::from(2);
                }
            }
            let rule = hp2_psx_gpu_subset::ClutRule::Retail9Bit;
            match (input, output) {
                (Some(input), Some(output)) if full => player_preview::run_headless_audio(
                    &cue,
                    &input,
                    &output,
                    rule,
                    PlayerRender::Model,
                    effects,
                    options.audio,
                    &options.memory_card,
                )
                .map(|_| ()),
                (Some(input), Some(output)) => player_preview::presentation::headless::run(
                    &cue,
                    &input,
                    &output,
                    rule,
                    PlayerRender::Model,
                    effects,
                    options,
                )
                .map(|_| ()),
                (_, output) => player_presented(
                    &cue,
                    rule,
                    PlayerRender::Model,
                    effects,
                    if smoke { output } else { None },
                    options,
                    record_input,
                ),
            }
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hp2-native: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(feature = "desktop")]
fn player_presented(
    cue: &std::path::Path,
    rule: hp2_psx_gpu_subset::ClutRule,
    mode: hp2_native::player_preview::PlayerRender,
    effects: hp2_native::player_preview::EffectLayer,
    output: Option<std::path::PathBuf>,
    options: hp2_native::player_preview::presentation::Options,
    record_input: Option<std::path::PathBuf>,
) -> Result<(), String> {
    hp2_native::desktop::player_preview::run_presented_with_recording(
        cue,
        rule,
        mode,
        effects,
        output,
        options,
        record_input,
    )
    .map_err(|e| e.to_string())
}
#[cfg(not(feature = "desktop"))]
fn player_presented(
    cue: &std::path::Path,
    _rule: hp2_psx_gpu_subset::ClutRule,
    _mode: hp2_native::player_preview::PlayerRender,
    _effects: hp2_native::player_preview::EffectLayer,
    output: Option<std::path::PathBuf>,
    _options: hp2_native::player_preview::presentation::Options,
    _record_input: Option<std::path::PathBuf>,
) -> Result<(), String> {
    let _ = (cue, output);
    Err("this build has no desktop adapter; use --headless".into())
}
