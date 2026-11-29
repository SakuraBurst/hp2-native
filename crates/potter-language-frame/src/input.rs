//! The controller words of the state-8 frame.
//!
//! * The sample: `fn_00013208` (`0x00013208..0x00013AF3`) reads the button halfword the libpad
//!   code copied into the game's pad buffer (`0x0007DEA8 + 6`, the reply bytes 3 and 4 of the
//!   0x42 read, a pressed button reading 0) and, for a connected pad, stores its complement as the
//!   held word `[0x0007DF14]` (`0x0001392C..0x0001393C`). For pad type 4 (`fn_00062CBC(port, 1,
//!   0)`, a digital pad, as in every traced frame) it also sets `[0x0007DF68] = 2`
//!   (`0x00013344..0x0001335C`), the value `fn_000283BC` treats as "no message". The analog-stick
//!   branches (pad buffer byte `+0x30` non-zero), the demo replay (`[0x0007DFB4]` non-zero) and the
//!   other pad types are not ported.
//! * The edges: `fn_00013AF4` (`0x00013AF4..0x00013B1F`, called first by `fn_000292C0` at the end
//!   of the draw) computes `[0x0007DFBC] = held & !previous` (pressed this frame),
//!   `[0x0007DFB8] = previous & !held` (released) and stores `held` as the next previous word
//!   `[0x0007DFB0]`.
//!
//! There is no auto-repeat in this path: a held button produces one pressed edge.

/// Button bits as the state-8 update `fn_00025DF4` tests them in `[0x0007DFBC]`. They are the bit
/// numbers of the pad reply (PCSX-Redux `PCSX.CONSTS.PAD.BUTTON`: RIGHT 5, LEFT 7, CROSS 14).
pub mod buttons {
    /// Bit 5 (`andi 0x20` at `0x00025F30`): the next language.
    pub const RIGHT: u16 = 1 << 5;
    /// Bit 7 (`andi 0x80` at `0x00025E70`): the previous language.
    pub const LEFT: u16 = 1 << 7;
    /// Bit 14 (`andi 0x4000` at `0x00025E68`): confirm.
    pub const CROSS: u16 = 1 << 14;
}

/// `[0x0007DF68]` after `fn_00013208` for a digital pad (type 4).
pub const MESSAGE_STATE_DIGITAL_PAD: u32 = 2;

/// The pad words of the frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pad {
    /// `[0x0007DF14]`: the buttons held at this frame's sample.
    pub held: u32,
    /// `[0x0007DFB0]`: the held word of the previous edge computation.
    pub previous: u32,
    /// `[0x0007DFBC]`: pressed this frame.
    pub pressed: u32,
    /// `[0x0007DFB8]`: released this frame.
    pub released: u32,
}

impl Pad {
    /// `fn_00013208` for a connected digital pad: `buttons` are the held buttons (bit set =
    /// pressed), i.e. the complement of the reply halfword the game copied.
    pub fn sample(&mut self, buttons: u16) {
        self.held = u32::from(buttons);
    }

    /// `fn_00013AF4`.
    pub fn edges(&mut self) {
        self.pressed = !self.previous & self.held;
        self.released = self.previous & !self.held;
        self.previous = self.held;
    }
}

/// The held word `fn_00013208` derives from the reply halfword as the game stores it (bit clear =
/// pressed).
pub fn held_from_reply(reply_halfword: u16) -> u16 {
    !reply_halfword
}
