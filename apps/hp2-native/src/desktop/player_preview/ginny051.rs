//! M009 entry, movement, spell input and reset to the cached native boundary.
use super::{Pad, Phase};
const NONE: Pad = super::NONE;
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
pub(super) const SCRIPT: [Phase; 6] = [
    phase("start", 0, NONE, false, true),
    phase("m009-entry", 600, NONE, false, false),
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
    phase("reset", 0, NONE, true, false),
];
