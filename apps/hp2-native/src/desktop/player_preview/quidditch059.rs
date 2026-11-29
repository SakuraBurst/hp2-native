//! Ron-duel arrival after training, ordinary movement, release and native reset.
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
    // The source duel holds Harry still during its opening frames.
    phase("quidditch-control-before", 180, NONE, false, false),
    phase(
        "quidditch-control-after",
        30,
        Pad {
            right: true,
            ..NONE
        },
        false,
        false,
    ),
    phase("quidditch-release", 60, NONE, false, false),
    phase("quidditch-still", 40, NONE, false, false),
    phase("reset", 20, NONE, true, false),
];
