//! Flying-car intro, ordinary control and reset to the actual cached book boundary.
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
pub(super) const SCRIPT: [Phase; 5] = [
    phase("start", 20, NONE, false, true),
    phase("car-control-before", 1180, NONE, false, false),
    phase(
        "car-control-after",
        60,
        Pad { left: true, ..NONE },
        false,
        false,
    ),
    phase("release", 30, NONE, false, false),
    phase("reset", 20, NONE, true, false),
];
