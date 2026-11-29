//! Library arrival, ordinary movement and restoration of the selected native start.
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
pub(super) const SCRIPT: [Phase; 4] = [
    phase("start", 20, NONE, false, true),
    phase("library-control-before", 3000, NONE, false, false),
    phase(
        "library-control-after",
        60,
        Pad {
            right: true,
            ..NONE
        },
        false,
        false,
    ),
    phase("reset", 20, NONE, true, false),
];
