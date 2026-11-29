//! The reached script paths of the three objects of the Burrow that consume the shared library LCG
//! besides the player, the producer `0x0019F674` and object `0x0019FC24` (task 020, part A):
//! `0x0019D72C`, `0x001A1450` and `0x001A100C` ([`OBJECTS`]).
//!
//! The native object list runs each of these actors in its ordinary object phase: animation (`fn_0003A2B0`), event
//! slots (`fn_0003A820`) and script (`fn_0003C1BC`), with the opcodes, properties and native calls
//! their scripts reach in the covered 266-tick component window. This
//! module only names the objects; what their paths execute lives in the shared VM modules:
//!
//! | Part | `US.GAM` | Here |
//! |---|---|---|
//! | the model of `0x0019D72C` from VM global 95 every tick (event slot of kind 2, handler `+0x750B8`) | op `0x54`, `fn_00044130` | [`crate::natives::set_model`] |
//! | the path cursor one record back | op `0x75`, `fn_00040134` | [`crate::vm`] |
//! | the chicken's path box: the segment holding a point, the clamp into it | ops `0x1F5`/`0x16F`, `fn_0003FBC8` -> `fn_0003FA50`, `fn_0003FCD4` | [`crate::natives`] |
//! | the floor query of a script | op `0xC0`, `fn_0003ECE0` -> `fn_00048804` | [`crate::physics::floor_query`] |
//! | home position and angles, a turn by an angle, a turn toward a point, a step along the rotation | ops `0x71`, `0x63`/`0x64`, `0x6D`, `0x5F` (`fn_00040970`, `fn_000441F4`/`fn_00044220`, `fn_0003EFC8`, `fn_000413AC` -> `fn_00041328`) | [`crate::natives`] |
//! | the integer part of a word | op `0xAB`, `fn_0005B67C` | [`crate::vm`] |
//! | properties 19 (`(s16)[obj+0xD2]`) and 100 (`[obj+0x14]` of the running object) | `fn_00041C34` cases `0x00041DD8`, `0x00042674` | [`crate::props`] |
//! | the object matrix scaled by `[obj+0xD0..0xD4]` (the chicken: `0xC00`) | `0x000394DC..0x000395A4`, `0x0003B4FC..0x0003B5C4` | [`crate::natives::scale_matrix`] |
//! | the random ops and the slot reload, with their original return addresses | `fn_00040674`, `fn_00040878`, `fn_000407A4`, `0x0003AA44` | [`crate::natives`], [`crate::anim::events`] |
//!
//! Why each `rand()` of the window runs (every call: `tests/rng_actors.rs` against `t20_rng`):
//! - `0x0019D72C` (22 calls, ticks 7, 57, 107, 156, 206, 256): its animation `[obj+0x138]` (50
//!   frames) reaches its last frame, `fn_0003A2B0` clears `[obj+0x9C] & 8`, and the script loop
//!   (`+0x75658`, after the talk test that its state local 3 = 4.0 skips) calls the idle routine
//!   `+0x73E28`: with property 13 zero it takes `rand() % 0x3000` (`+0x73E40`, return `0x000406D8`)
//!   always, then, when the current animation is the base one (local 44) and that value is below
//!   `0x1000`, `rand() % 0x3000` (`+0x73E58`), `rand() & 0xFFF` twice (`+0x73E88`, `+0x73EB8`, return
//!   `0x0004074C`) for the variants local 45..47 gated by local 14 (zero: none taken, the base
//!   animation restarts); otherwise the base animation at speed `0xC00 + (rand() & 0x7FF)`
//!   (`+0x73F00`, tick 107).
//! - `0x001A1450` (18 calls): the same idle routine at `+0x68384` (14 calls at ticks 17, 60, 111, 177,
//!   228; its local 14 = `0x1000` enables the variant local 45, taken at tick 111; the bounds at
//!   `+0x683E4`/`+0x68414` are `0x4000`), and its event slot 5 of kind `0x10`: the countdown fires
//!   the blink handler `+0x68044` (three op `0x1FC` face swaps on the model `0x000CF228`) at counts 2
//!   and 1 and reloads `rand() % 90 + 2` at 1 (`0x0003AA44`, ticks 57, 136, 212, 254, before the
//!   script of the tick).
//! - `0x001A100C`, a chicken (4 calls, tick 251): it walks to its target (state local 4 = 1, ops
//!   `0x6D`/`0x5F`, arrival by op `0x12C` at tick 200 sets state 0 and its idle animation); at the end
//!   of that animation in state 0, with the player farther than the flee test `+0x6A430`
//!   (property 77 below `0x100`), `rand() & 0xFFF` (`+0x6A884`) above `0x800` calls the routine
//!   `+0x6A4AC`: a random heading `(rand() + (rand() << 16)) % 0xFFF000` (`+0x6A4D4`, returns
//!   `0x000406FC`/`0x00040704`, op `0x64`) and a random step `rand() & 0x7FF` (`+0x6A4E0`, op `0x5F`)
//!   from its home position give the new target (locals 7, 8).
//!
//! Inputs of the reached paths besides their own records and heap words (every fetch of the window):
//! VM global 95 (the model of `0x0019D72C`, stored by the producer's script), the progress flags of
//! their local 2 (op `0x174` at `+0x75974` / `+0x69ED4`: flag 0 for `0x0019D72C`, whose local 2 is 0,
//! and level flag 210 for `0x001A1450`, clear in the window; set, the object calls its clean-up routine
//! and removes itself, `+0x75980` / `+0x69EE0`), the player's position (property 77 of op `0x1C`:
//! `0x001A1450` every tick, the chicken in its flee test), their own animation and path records of
//! `DPSX`, the world geometry and the object floors of the floor query, and the draw-pass bits
//! `[obj+0xA0] & 0x8800` of the object-phase skip test (constant for the three in the window). The
//! unreached talk test reads more (VM globals 9, 35, 106, the player's properties 5, 14, 74,
//! property 174).
//!
//! Writes that other code reads: the model `[obj+0xCC]` and bit `0x20` of `[obj+0xA0]`
//! (`0x0019D72C`, every tick), the face texture swaps of `0x001A1450` (the shared model's faces and
//! the undo list `[0x0007E474]`, `0x0007EB4C..`), the chicken's position, heading, floor words and
//! animation (the draw pass, the actor draw and the unported pair test read them), the animation
//! records and frames of all three.
//! The floor query also stores `[gp+0x175C]` (`0x0007E074`) and `0x0007E0B4`, and op `0xC0` the saved
//! stack pointer `[0x0007F270]`; none of them is read by the ported code.
//!
//! Not reached in the window and stopping with [`crate::ActorError::Unsupported`] at their script
//! position (`tests/rng_actors.rs`, `unported_branches_stop_with_their_script_position`):
//! - the talk test of `0x001A1450` (`+0x69BB8..0x69CD4`: state local 3 not 4.0, the player's squared
//!   distance below local 30 = `0x1000`, the player's flag, VM globals 35/9, both headings) and of
//!   `0x0019D72C` (`+0x75658..`, local 30 = `0x5C2`, state local 3 = 4.0 in the whole window): op
//!   `0x173` (`fn_0003D160` -> `fn_00016DA0`, a byte of `0x000844DD + n` that no continuation section
//!   holds) at `+0x69CDC` / `+0x7577C`, the dialogue after it;
//! - the chicken's contact event (slot kind 4, handler `+0x6A508`, fired by the pair test's contact
//!   bit `0x04000000`, whose pass `fn_0004B694` is not ported): op `0x22` at `+0x6A51C`, then sound
//!   op `0xD0` and the feather records (ops `0x18D`, `0x1A7`). The chicken's flee path (`+0x6A454`,
//!   state 2 at `+0x6A948`) is ported from the raw words but not observed in the window.

/// Guest addresses of the objects whose reached script paths this module makes executable; the
/// native object list runs them through the same animation, event and VM services.
pub const OBJECTS: [u32; 3] = [0x0019_D72C, 0x001A_1450, 0x001A_100C];
