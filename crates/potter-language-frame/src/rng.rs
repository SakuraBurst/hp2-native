//! `rand()` of `US.GAM` (`0x00062B7C..0x00062BAB`): the seed word `[0x0008B904]` becomes
//! `seed * 0x41C64E6D + 0x3039` (wrapping), and the result is `(seed >> 16) & 0x7FFF`.
//!
//! The state-8 frame calls it from fixed sites only; each call is recorded with its site so a
//! step's calls can be compared with the `rand.entry` events of the task-011 traces (their return
//! address is the site + 8).

/// A call site of `rand()` in the state-8 frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RandSite {
    /// `0x000126D0`: `fn_00012654`, the second effect timer `[0x0007E468]` reached zero.
    TimerSound,
    /// `0x000127D0`: `fn_00012654`, flash countdown 3, the sound request value.
    LightningSound,
    /// `0x000127F4`: `fn_00012654`, flash countdown 3, the new second timer.
    LightningTimer,
    /// `0x000128E4`: `fn_00012654`, flash countdown 0, the next countdown.
    FlashCountdown,
    /// `0x000128FC`: `fn_00012654`, flash countdown 0, the lightning X.
    LightningX,
    /// `0x00012914`: `fn_00012654`, flash countdown 0, the lightning Y.
    LightningY,
    /// `0x00022A0C`: the tail of `fn_00020270`, reached every frame from `fn_000292C0` through
    /// `fn_00028D7C`, `fn_0003BD1C`, `fn_00022AB0` (see [`crate::world`]).
    World,
}

impl RandSite {
    /// The address of the `jal rand` instruction.
    pub fn address(self) -> u32 {
        match self {
            RandSite::TimerSound => 0x0001_26D0,
            RandSite::LightningSound => 0x0001_27D0,
            RandSite::LightningTimer => 0x0001_27F4,
            RandSite::FlashCountdown => 0x0001_28E4,
            RandSite::LightningX => 0x0001_28FC,
            RandSite::LightningY => 0x0001_2914,
            RandSite::World => 0x0002_2A0C,
        }
    }
}

/// One call: the site, the seed before it and the value returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RandCall {
    /// Where it was called from.
    pub site: RandSite,
    /// `[0x0008B904]` before the call.
    pub seed_before: u32,
    /// The returned value.
    pub value: u32,
}

/// The generator state `[0x0008B904]` and the calls made since the last [`Rand::take_calls`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rand {
    seed: u32,
    calls: Vec<RandCall>,
}

impl Rand {
    /// A generator with the given seed word.
    pub fn new(seed: u32) -> Self {
        Self {
            seed,
            calls: Vec::new(),
        }
    }

    /// The seed word.
    pub fn seed(&self) -> u32 {
        self.seed
    }

    /// One call of `rand()` from `site`.
    pub fn call(&mut self, site: RandSite) -> u32 {
        let before = self.seed;
        self.seed = self.seed.wrapping_mul(0x41C6_4E6D).wrapping_add(0x3039);
        let value = (self.seed >> 16) & 0x7fff;
        self.calls.push(RandCall {
            site,
            seed_before: before,
            value,
        });
        value
    }

    /// The calls since the previous take, in call order.
    pub fn take_calls(&mut self) -> Vec<RandCall> {
        std::mem::take(&mut self.calls)
    }
}
