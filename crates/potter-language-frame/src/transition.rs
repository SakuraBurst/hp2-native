//! The screen transition the state-8 update starts on confirm, and the per-frame call of its
//! callback.
//!
//! * `fn_0002B534(1)` (jump table `0x0007ADD8`, case `0x0002B584..0x0002B5A4`, common tail
//!   `0x0002B770..0x0002B788`): callback `[0x0007DB58] = 0x00029A00`, level `[0x0007D14C] = 0`,
//!   step `[0x0007D150] = 0x20`, an audio call `fn_00052520(0x6000, -0x200)` (not ported), done
//!   `[0x0007D148] = 0`. Other cases are not ported.
//! * `fn_0002B4D4` (`0x0002B4D4..0x0002B533`, called by `fn_00010720` before the draw) calls the
//!   callback while `[0x0007DB58]` is non-zero; `[0x0007DB5C]` (a second callback) is zero in every
//!   traced frame and not ported.
//! * `fn_00029A00` (`0x00029A00..0x00029A67`): `fn_00029768` draws the overlay at the current
//!   level, then, unless done, `level += step`; when `step * 2 + 0x100 < level`, `fn_000299CC` sets
//!   done = 1. The callback stays installed.
//! * `fn_00029768` (`0x00029768..0x000299A7`): level < 0 draws nothing; level >= 0x100 adds an
//!   opaque black TILE (GP0(60h), 512 x 256 at 0, 0) to ordering-table entry 0; otherwise a
//!   semi-transparent TILE (GP0(62h), color = level in each channel) and before it in drawing order
//!   a DR_MODE `SetDrawMode(p, 0, 1, 0x148, NULL)` (texture page with blend function 2, B - F).
//! * `fn_000299A8` (`0x000299A8..0x000299B3`): returns done.

use hp2_psx_gpu_subset::{Gp0, Rectangle};

use crate::FrameError;
use crate::background::draw_mode;
use crate::ot::{Element, OrderingTable};

/// The transition callback `fn_0002B534(1)` installs.
pub const FADE_OUT_CALLBACK: u32 = 0x0002_9A00;
/// The texture page of the fade's DR_MODE (`a3` of the `SetDrawMode` call at `0x0002992C`).
pub const FADE_TPAGE: u16 = 0x148;

/// The transition globals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    /// `[0x0007DB58]`: the callback (0: none). Only [`FADE_OUT_CALLBACK`] is ported.
    pub callback: u32,
    /// `[0x0007D148]`: done.
    pub done: u32,
    /// `[0x0007D14C]`: level.
    pub level: i32,
    /// `[0x0007D150]`: step.
    pub step: i32,
}

/// What the callback did in one frame, for diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FadeFrame {
    /// The level the overlay was drawn at.
    pub level_drawn: i32,
    /// The level after the callback.
    pub level_after: i32,
    /// Done after the callback.
    pub done_after: u32,
}

impl Transition {
    /// Whether a callback is installed (`[0x0007DB58] != 0`).
    pub fn active(&self) -> bool {
        self.callback != 0
    }

    /// `fn_0002B534(1)`.
    pub fn start_fade_out(&mut self) {
        self.callback = FADE_OUT_CALLBACK;
        self.level = 0;
        self.step = 0x20;
        self.done = 0;
    }

    /// `fn_0002B4D4`: the callback of this frame, if one is installed.
    pub fn frame(&mut self, ot: &mut OrderingTable) -> Result<Option<FadeFrame>, FrameError> {
        match self.callback {
            0 => Ok(None),
            FADE_OUT_CALLBACK => {
                let level_drawn = self.level;
                overlay(ot, self.level)?;
                if self.done == 0 {
                    self.level = self.level.wrapping_add(self.step);
                }
                if self.step.wrapping_mul(2).wrapping_add(0x100) < self.level {
                    self.done = 1;
                }
                Ok(Some(FadeFrame {
                    level_drawn,
                    level_after: self.level,
                    done_after: self.done,
                }))
            }
            _ => Err(FrameError::Unsupported(
                "a transition callback other than 0x00029A00",
            )),
        }
    }

    /// `fn_000299A8`.
    pub fn finished(&self) -> bool {
        self.done != 0
    }
}

/// `fn_00029768` at `level`.
fn overlay(ot: &mut OrderingTable, level: i32) -> Result<(), FrameError> {
    if level < 0 {
        return Ok(());
    }
    let tile = |opcode: u8, color: u32| {
        Gp0::Rectangle(Rectangle {
            opcode,
            color,
            x: 0,
            y: 0,
            u: 0,
            v: 0,
            clut: 0,
            w: 0x200,
            h: 0x100,
        })
    };
    if level >= 0x100 {
        ot.add_prim(0, Element::FadeOverlay, vec![tile(0x60, 0)])?;
    } else {
        let c = u32::try_from(level & 0xff).map_err(|_| FrameError::Internal("fade level"))?;
        ot.add_prim(
            0,
            Element::FadeOverlay,
            vec![tile(0x62, c | (c << 8) | (c << 16))],
        )?;
        ot.add_prim(0, Element::FadeOverlay, draw_mode(FADE_TPAGE))?;
    }
    Ok(())
}
