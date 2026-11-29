//! The part of the per-frame services of `fn_000292C0` that changes state the state-8 scene
//! depends on.
//!
//! `fn_000292C0` (`0x000292C0..0x00029333`, the last call of the state-8 draw) calls, after the pad
//! edges, `fn_0002845C`, `fn_0002FC7C` (when the former returns non-zero), `fn_00029334`,
//! `fn_00028CFC`, `fn_00028770`, `fn_00059684`, `fn_00028B80`, `fn_00024C64` and `fn_00028D7C`. In
//! every frame of the task-011 traces they add no packet and call `rand()` exactly once, from
//! `0x00022A0C`, through `fn_00028D7C` -> `fn_0003BD1C` -> `fn_00022AB0` -> `fn_00020270`:
//!
//! * the loop over the object list `[0x0007DCB8]` visits three objects (`0x000D8BE8`,
//!   `0x000D8A7C`, `0x000D8910`) in every traced frame, and each leaves through the skip at
//!   `0x00020410` (object word `+0xA0 |= 0x800`, no packet; the drawing path `0x00020498` is never
//!   reached); the list `[0x0007DCC0]` is empty (branch probes of the task-011 trace);
//! * the tail `0x000229F0..0x00022A7F` stores the packet pool pointer back unchanged, calls
//!   `rand()`, and if the result is odd and `[0x0007DBD0] == 0` sets
//!   `[0x0007DC0C] = ([0x0007DC0C] + 1) & 3`; it then loads three GTE background-color words, which
//!   the state-8 geometry (RTPS/MVMVA) does not read.
//!
//! Only the tail is ported. The object loop and the other callees are not; the per-frame comparison
//! of commands, captures and `rand()` sites against the traces covers their absence of effects in
//! the traced frames.

use crate::rng::{Rand, RandSite};

/// `[0x0007DBD0]` in every traced state-8 frame.
pub const G_7DBD0_STATE8: u32 = 0;

/// The tail of `fn_00020270`: one `rand()` and the counter `[0x0007DC0C]`.
pub fn tick(rand: &mut Rand, g_7dbd0: u32, counter: &mut u32) {
    let r = rand.call(RandSite::World);
    if r & 1 != 0 && g_7dbd0 == 0 {
        *counter = (*counter + 1) & 3;
    }
}
