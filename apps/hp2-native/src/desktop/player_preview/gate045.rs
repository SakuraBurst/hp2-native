//! Ordinary post-barrel gate input, actual M007 presentation, and in-memory R reset.
use super::{Pad, Phase};
const fn phase(label: &'static str, frames: u32, bits: u8, reset: bool, resize: bool) -> Phase {
    Phase {
        label,
        frames,
        reset,
        resize,
        skip_intro: false,
        pad: Pad {
            axes: None,
            start: false,
            select: false,
            r1: false,
            circle: false,
            triangle: false,
            up: bits & 1 != 0,
            left: bits & 2 != 0,
            square: bits & 4 != 0,
            down: false,
            right: false,
            cross: false,
        },
    }
}
pub(super) const SCRIPT: [Phase; 8] = [
    phase("start", 0, 0, false, true),
    phase("gate-prompt", 20, 3, false, false),
    phase("gate-release", 10, 0, false, false),
    phase("gate-square", 3, 4, false, false),
    phase("striped-fade", 65, 0, false, false),
    phase("m007-entry", 5, 0, false, false),
    phase("m007-presented", 240, 0, false, false),
    phase("reset", 0, 0, true, false),
];
