//! The player CLI reports help and usage errors without a display or disc.
#![allow(clippy::unwrap_used)]
use std::process::Command;
#[test]
fn help_version_and_usage_do_not_open_a_window() {
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_hp2-native"))
            .args(args)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .output()
            .unwrap()
    };
    let help = run(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).lines().count() <= 60);
    assert!(run(&["--version"]).status.success());
    assert_eq!(run(&[]).status.code(), Some(2));
    let removed = run(&["--scene", "language"]);
    assert_eq!(removed.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&removed.stderr).contains("unknown option"));
}
