//! Finite ordinary-pad held/release/recast presentation regression; no room-handoff claim.
use super::{CROSS, NONE, Pad, Phase, UP};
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
pub(super) const SCRIPT: [Phase; 20] = [
    phase("start", 0, NONE, false, false),
    phase("ready", 1740, NONE, false, false),
    phase("hold-start", 8, CROSS, false, false),
    phase("hold-second-sound", 25, CROSS, false, false),
    phase("held-220", 187, CROSS, false, true),
    phase("release", 90, NONE, false, false),
    phase("recast-start", 8, CROSS, false, false),
    phase("recast-second-sound", 25, CROSS, false, false),
    phase("recast-held-250", 217, CROSS, false, false),
    phase("recast-release", 100, NONE, false, false),
    phase("moving-cast-start", 8, CROSS, false, false),
    phase("moving-held", 242, Pad { cross: true, ..UP }, false, false),
    phase("moving-release", 20, UP, false, false),
    phase("stop", 80, NONE, false, false),
    phase("reset", 0, NONE, true, false),
    phase("replay-ready", 1740, NONE, false, false),
    phase("replay-hold", 220, CROSS, false, false),
    phase("replay-release", 90, NONE, false, false),
    phase("reset-held", 8, CROSS, false, false),
    phase("reset-after-held", 0, NONE, true, false),
];
