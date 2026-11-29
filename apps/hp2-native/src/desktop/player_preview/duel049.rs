//! Ordinary arena entry, dialogue, casting inputs and in-memory garden reset.
use super::{Pad, Phase};
const fn phase(label: &'static str, frames: u32, bits: u16, reset: bool, resize: bool) -> Phase {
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
            up: bits & 0x10 != 0,
            down: bits & 0x40 != 0,
            left: bits & 0x80 != 0,
            right: bits & 0x20 != 0,
            cross: bits & 0x4000 != 0,
            circle: bits & 0x2000 != 0,
            triangle: bits & 0x1000 != 0,
            square: bits & 0x8000 != 0,
        },
    }
}
pub(super) const SCRIPT: [Phase; 18] = [
    phase("start", 0, 0, false, true),
    phase("arena", 600, 0, false, false),
    phase("square-0", 3, 0x8000, false, false),
    phase("rules", 150, 0, false, false),
    phase("square-1", 3, 0x8000, false, false),
    phase("release-1", 150, 0, false, false),
    phase("square-2", 3, 0x8000, false, false),
    phase("release-2", 150, 0, false, false),
    phase("square-3", 3, 0x8000, false, false),
    phase("release-3", 150, 0, false, false),
    phase("charge-0", 90, 0x4000, false, false),
    phase("cast-0", 60, 0, false, false),
    phase("charge-1", 90, 0x4000, false, false),
    phase("cast-1", 60, 0, false, false),
    phase("circle", 30, 0x2000, false, false),
    phase("circle-release", 30, 0, false, false),
    phase("idle", 10, 0, false, false),
    phase("reset", 0, 0, true, false),
];
