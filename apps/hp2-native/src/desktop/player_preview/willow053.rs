//! Willow arrival, ordinary movement and R1 casting, followed by the selected native reset.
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
    phase("start", 20, NONE, false, true),
    phase("willow-control-before", 1330, NONE, false, false),
    phase(
        "willow-control-after",
        60,
        Pad { left: true, ..NONE },
        false,
        false,
    ),
    phase(
        "r1-cross",
        45,
        Pad {
            r1: true,
            cross: true,
            ..NONE
        },
        false,
        false,
    ),
    phase("release", 15, NONE, false, false),
    phase("reset", 20, NONE, true, false),
];
