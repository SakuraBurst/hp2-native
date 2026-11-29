//! Ordinary forest movement, R1+CROSS input and native memory reset.
use super::{Pad, Phase};
const fn phase(label: &'static str, frames: u32, pad: Pad, reset: bool, resize: bool) -> Phase {
    Phase {
        label,
        frames,
        pad,
        reset,
        resize,
        skip_intro: false,
    }
}
const NONE: Pad = super::NONE;
pub(super) const SCRIPT: [Phase; 6] = [
    phase("start", 0, NONE, false, true),
    phase("move", 60, Pad { down: true, ..NONE }, false, false),
    phase(
        "r1-cross",
        30,
        Pad {
            r1: true,
            cross: true,
            ..NONE
        },
        false,
        false,
    ),
    phase("release", 30, NONE, false, false),
    phase("idle", 10, NONE, false, false),
    phase("reset", 0, NONE, true, false),
];
