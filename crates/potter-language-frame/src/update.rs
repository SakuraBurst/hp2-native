//! The state-8 update `fn_00025DF4` (`0x00025DF4..0x00025FF3`), called by the main loop after the
//! draw through the table at `0x0006FF30`; a non-zero result leaves the frame loop.
//!
//! Without an installed transition callback (`[0x0007DB58] == 0`):
//!
//! 1. `[0x000802CC] += 1`; a non-zero held word `[0x0007DF14]` resets it to 0
//!    (`0x00025E18..0x00025E40`).
//! 2. If it is below 7201 (`slti 0x1C21`) and Cross is not in the pressed word `[0x0007DFBC]`:
//!    LEFT (`0x80`) plays the navigation sound and moves the selection down, below 0 to 2; RIGHT
//!    (`0x20`) plays it and moves it up, from 3 to 0; both can apply in one frame; the selection
//!    is stored at `0x00025F98`. Result 0.
//! 3. Otherwise (Cross, or 7201 frames without a held button): the confirm sound and
//!    `fn_0002B534(1)` (the fade-out transition). The selection is not stored. Result 0.
//!
//! With a callback installed: if `fn_000299A8` (done) is non-zero, `fn_00038694` (not ported),
//! then `[0x0007DBB8] = 11`, `[0x0007DBBC] = 0`, byte `[0x0007E510] = 2`, result 1
//! (`0x00025FA4..0x00025FDC`); else result 0.
//!
//! The sounds are `fn_00052C14(0, variant, 0x0007E484)` and `fn_00052B80(0, 0x0007E484)` after
//! writing `[0x0007E484] = 9`, halfword `[0x0007E492] = -1`, `[0x0007E494] = 0x7F`; the port records
//! them as [`AudioCall`]s and plays nothing.

use crate::input::{Pad, buttons};
use crate::transition::Transition;

/// Frames of [`UpdateState::frames_in_state`] at which the update confirms by itself (`slti
/// 0x1C21` at `0x00025E50`: confirm when not below 7201).
pub const IDLE_CONFIRM_FRAMES: i32 = 0x1c21;

/// Number of languages; the selection wraps inside `0..LANGUAGES`.
pub const LANGUAGES: i32 = 3;

/// The state the update reads and writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdateState {
    /// `[0x000802D0]`: the selected language.
    pub selected: i32,
    /// `[0x000802CC]`: frames since the last held button (0 after the state-8 init).
    pub frames_in_state: i32,
}

/// An audio call of the frame, recorded and not played.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCall {
    /// `fn_00052C14(0, variant, 0x0007E484)` then `fn_00052B80(0, 0x0007E484)` from the update:
    /// variant 0 for LEFT/RIGHT (call sites `0x00025F00`/`0x00025F0C`, `0x00025F6C`/`0x00025F78`),
    /// 1 for the confirm (`0x00025EA4`/`0x00025EB0`).
    UpdateSound {
        /// `a1` of `fn_00052C14`.
        variant: u32,
    },
    /// `fn_00052520(0x6000, -0x200)` from `fn_0002B534(1)` (call site `0x0002B774`).
    TransitionAudio,
    /// `[0x0007E460]` written by `fn_00012654` (`0x00012700` or `0x000127F0`); a script
    /// interpreter outside the port reads it, issues its own sound calls and stores 0 in the same
    /// frame (`0x00043FE4`).
    SoundRequest {
        /// The value written.
        value: u32,
    },
}

/// Why the update started the transition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmCause {
    /// Cross in the pressed word.
    Cross,
    /// [`IDLE_CONFIRM_FRAMES`] frames without a held button.
    IdleTimeout,
}

/// The result of one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    /// Result 0, nothing started.
    Continue,
    /// Result 0, the transition was started.
    Confirmed(ConfirmCause),
    /// Result 1: state 8 is left (`[0x0007DBB8] = 11`).
    Exit,
}

/// `fn_00025DF4`.
pub fn update(
    st: &mut UpdateState,
    pad: &Pad,
    transition: &mut Transition,
    audio: &mut Vec<AudioCall>,
) -> UpdateOutcome {
    if transition.active() {
        return if transition.finished() {
            UpdateOutcome::Exit
        } else {
            UpdateOutcome::Continue
        };
    }
    st.frames_in_state = st.frames_in_state.wrapping_add(1);
    if pad.held != 0 {
        st.frames_in_state = 0;
    }
    let cross = pad.pressed & u32::from(buttons::CROSS) != 0;
    if st.frames_in_state < IDLE_CONFIRM_FRAMES && !cross {
        let mut sel = st.selected;
        if pad.pressed & u32::from(buttons::LEFT) != 0 {
            audio.push(AudioCall::UpdateSound { variant: 0 });
            sel -= 1;
            if sel < 0 {
                sel = LANGUAGES - 1;
            }
        }
        if pad.pressed & u32::from(buttons::RIGHT) != 0 {
            audio.push(AudioCall::UpdateSound { variant: 0 });
            sel += 1;
            if sel >= LANGUAGES {
                sel = 0;
            }
        }
        st.selected = sel;
        return UpdateOutcome::Continue;
    }
    audio.push(AudioCall::UpdateSound { variant: 1 });
    transition.start_fade_out();
    audio.push(AudioCall::TransitionAudio);
    UpdateOutcome::Confirmed(if cross {
        ConfirmCause::Cross
    } else {
        ConfirmCause::IdleTimeout
    })
}
