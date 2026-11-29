//! The tail of the actor pass `fn_00020270` (task 020, part B): after its two object loops the pass
//! calls the library `rand()` (`jal 0x00062B7C` at `0x00022A0C`, return `0x00022A14`) and, for an
//! odd result outside the pause, advances the color-set global `[0x0007DC0C]`.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | the draw-buffer word `[0x0007F77C + 4 * [0x0007DB50]]` gets the pass's packet pointer `[sp+0x3C]` back (delay slot of the call; read at `0x00020330` on entry) | `0x000229F0..0x00022A10` | not ported (renderer boundary) |
//! | one `rand()` | `0x00022A0C` (`jal 0x00062B7C`), return [`RAND_RETURN`] | [`run`] through [`crate::math::Lcg::rand_at`] |
//! | `result & 1 == 0`: done | `0x00022A14..0x00022A1C` | [`run`] |
//! | pause word `[0x0007DBD0] != 0`: done | `0x00022A20..0x00022A30` | [`run`] (`pause`) |
//! | `[0x0007DC0C] = ([0x0007DC0C] + 1) & 3` | `0x00022A34..0x00022A4C` | [`TailState::color_set`] |
//! | GTE `BK` (control 13..15) = the environment record's bytes `[[0x0007E0F8] + 0x44..0x46] << 4` | `0x00022A50..0x00022A7C` | not ported (renderer boundary) |
//!
//! Reaching condition. The only call of `fn_00020270` is `0x00022AD4` in `fn_00022AB0` (which moves the
//! stack to the scratchpad around it, `fn_0006564C`); the only call of `fn_00022AB0` is `0x0003BD2C` in
//! `fn_0003BD1C`, called once at `0x00028DDC` by the frame draw `fn_00028D7C`, which in turn is the last
//! call of the state-2 update `fn_000292C0` (`0x0002931C`). `fn_00028D7C` returns at once when the update
//! mode `[0x0007DBB8] == 10` or the pause word `[0x0007DBD0] == 3` (`0x00028D80..0x00028DA4`, see
//! [`reached`]); otherwise nothing between its entry and `0x00028DDC` leaves it. `fn_00020270` has one
//! exit (`jr $ra` at `0x00022AA8`) and no indirect call; both object loops (`[0x0007DCB8]`, `[0x0007DCC0]`)
//! end at `0x000229F0`. Its callees (`fn_00022AFC`, `fn_000236FC`, `fn_00023CD0`, `fn_000633E8`,
//! `fn_0006565C`) do not reach `rand()`, and in the static callee closure of `fn_00028D7C` the only path
//! to `rand()` is this one. So every frame whose draw pass runs makes exactly one tail call, whatever
//! the actors drew, and the call comes after the visibility bits of the first list
//! ([`crate::visibility::actor_bits`]) and the actor draw ([`crate::render`]) of the same pass.
//!
//! Readers of the color set. `[0x0007DC0C]` is loaded at `0x0001F114` (`fn_0001EF2C`, the dynamic world
//! light), `0x0001DAD0` (`fn_0001D920`) and `0x0001C7FC` (`fn_0001C664`), the static world pass of
//! `fn_0001EB5C` (`0x00028DCC`), all for color tables of mode 1 (`set 1` for the value 1, `set 2` for 3,
//! else `set 0`), and at `0x00020C8C` in the actor draw for lights of kind 1 (the falloff factor times
//! 1.5 for the value 1, times 0.5 for 3). All of them run inside `fn_00028D7C` before `0x00028DDC`,
//! so the draw of a frame reads the value the previous frame's tail left ([`TailEvent::color_before`]),
//! and the tail's new value is first read by the next frame's draw. The only store is `0x00022A4C`.
//!
//! The state the service keeps is the color set alone; the LCG is the world's shared generator, and
//! the pause word is an input read at the moment of the call. A renderer only reads the events.

use crate::math::Lcg;

/// The return address of the tail's `jal 0x00062B7C` (`0x00022A0C`).
pub const RAND_RETURN: u32 = 0x0002_2A14;
/// The color-set global the tail advances.
pub const COLOR_SET: u32 = 0x0007_DC0C;
/// The pause word the tail tests (`0x00022A24`) and `fn_00028D7C` compares with 3 (`0x00028D98`).
pub const PAUSE: u32 = 0x0007_DBD0;
/// The update mode `fn_00028D7C` compares with 10 (`0x00028D84`).
pub const UPDATE_MODE: u32 = 0x0007_DBB8;

/// What the tail reads and writes besides the LCG.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct TailState {
    /// `[0x0007DC0C]`.
    pub color_set: u32,
}

/// What one call of the tail did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TailEvent {
    /// The LCG state `[0x0008B904]` before the call.
    pub seed_before: u32,
    /// The value of `rand()` (`(seed >> 16) & 0x7FFF`).
    pub result: u32,
    /// The LCG state after the call.
    pub seed_after: u32,
    /// The pause word `[0x0007DBD0]` at the call (the guest loads it only for an odd result).
    pub pause: u32,
    /// `[0x0007DC0C]` before the call: the value the draw passes of the same frame read.
    pub color_before: u32,
    /// `[0x0007DC0C]` after the call: the value the next frame's draw passes read.
    pub color_after: u32,
}

impl TailEvent {
    /// Whether the tail stored the advanced color set (`0x00022A34..0x00022A4C` ran).
    pub fn advanced(&self) -> bool {
        self.result & 1 != 0 && self.pause == 0
    }
}

/// `fn_00028D7C` goes on past its skip tests (`0x00028D80..0x00028DA4`): `update_mode != 10` and
/// `pause != 3`. Only then does the frame reach the tail.
pub fn reached(update_mode: u32, pause: u32) -> bool {
    update_mode != 10 && pause != 3
}

/// One reached tail (`0x000229F0..0x00022A4C`): one `rand()` from [`RAND_RETURN`]; for an odd result
/// and `pause == 0` the color set becomes `(color_set + 1) & 3`.
pub fn run(rand: &mut dyn Lcg, state: &mut TailState, pause: u32) -> TailEvent {
    let seed_before = rand.state();
    let result = rand.rand_at(RAND_RETURN);
    let seed_after = rand.state();
    let color_before = state.color_set;
    // 0x00022A14..0x00022A30: andi 1; beqz; [0x0007DBD0]; bnez.
    if result & 1 != 0 && pause == 0 {
        // 0x00022A34..0x00022A4C: lw, addiu 1, andi 3, sw.
        state.color_set = color_before.wrapping_add(1) & 3;
    }
    TailEvent {
        seed_before,
        result,
        seed_after,
        pause,
        color_before,
        color_after: state.color_set,
    }
}
