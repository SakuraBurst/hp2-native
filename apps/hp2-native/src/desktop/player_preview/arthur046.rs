//! Eastern M007 gate, Arthur greeting and in-memory after-card reset.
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
pub(super) const SCRIPT: [Phase; 4] = [
    phase("start", 0, 0, false, true),
    phase("east-gate-square", 3, 4, false, false),
    phase("arthur-greeting", 300, 0, false, false),
    phase("reset", 0, 0, true, false),
];
