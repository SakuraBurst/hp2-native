//! Ordinary approach, one Leviosa lift/drop and in-memory Arthur reset.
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
            up: bits & 0x10 != 0,
            down: bits & 0x40 != 0,
            left: bits & 0x80 != 0,
            right: bits & 0x20 != 0,
            cross: bits & 0x4000 != 0,
            r1: false,
            circle: false,
            triangle: bits & 0x1000 != 0,
            square: false,
        },
    }
}
pub(super) const SCRIPT: [Phase; 12] = [
    phase("start", 0, 0, false, true),
    phase("approach-right", 7, 0x20, false, false),
    phase("approach-down-right", 5, 0x60, false, false),
    phase("approach-right-2", 15, 0x20, false, false),
    phase("approach-up-right", 13, 0x30, false, false),
    phase("approach", 360, 0x10, false, false),
    phase("cast", 60, 0x4000, false, false),
    phase("raised", 220, 0x4010, false, false),
    phase("triangle", 3, 0x5000, false, false),
    phase("success-text", 87, 0, false, false),
    phase("broken", 93, 0, false, false),
    phase("reset", 0, 0, true, false),
];
