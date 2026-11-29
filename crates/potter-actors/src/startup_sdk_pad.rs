//! SDK port timeout state retained by the native physical clock.
//!
//! The mapper already accepts a connected native digital pad as an external platform input.
//! This owner retains the source timeout/mode scalars across frames. Serial PAD transport and
//! BIOS registration are not reconstructed: callback eligibility and completed native polling
//! are explicit platform inputs, not values recovered from a reference frame.

use crate::{ActorError, effect_nodes::Store, engine_globals::Globals, startup_sdk_mode};

/// Scalar state inherited at the declared pre-Burrow platform boundary.
#[derive(Clone, Copy, Debug)]
pub struct Boundary {
    /// Original `75994` and `75998` words, not normalized Boolean flags.
    pub modes: [u32; 2],
    /// Original signed-capped `8B9E8` and `8B9EC` timeout counters.
    pub counters: [u32; 2],
}

/// Native platform input to the counter projection of an actual VBlank callback.
#[derive(Clone, Copy, Debug, hp2_checkpoint::Snapshot)]
pub enum Polling {
    /// No PAD callback is registered; physical edges alone do not invoke one.
    Disabled,
    /// The native host supplies a complete digital-pad poll, with no pending serial exchange.
    /// This is the platform boundary used by the mapper, not original SIO timing equality.
    CompletedNativePoll,
}

/// Single mutable SDK scalar owner. It is neither cloneable nor stored again in Engine globals.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct State {
    globals: Globals,
    polling: Polling,
}

impl State {
    /// Retains explicit incoming modes/counters and the executable's immutable SIO base pointer.
    /// InitPAD6C050/6C0C0/6C008 history is explicit at this boundary.
    pub fn from_boundary(
        source: &[u8],
        boundary: Boundary,
        polling: Polling,
    ) -> Result<Self, ActorError> {
        let pointer = source
            .get(0x759BC - 0xF800..0x759C0 - 0xF800)
            .and_then(|bytes| <[u8; 4]>::try_from(bytes).ok())
            .map(u32::from_le_bytes)
            .ok_or_else(|| ActorError::Range("SDK PAD immutable pointer missing".into()))?;
        if pointer != 0x1F80_1040 {
            return Err(ActorError::Unsupported {
                what: "SDK PAD SIO base".into(),
                site: None,
            });
        }
        let [first_mode, second_mode] = boundary.modes;
        let [first_counter, second_counter] = boundary.counters;
        let mut state = Self {
            globals: [
                (0x75994, first_mode),
                (0x75998, second_mode),
                (0x8B9E8, first_counter),
                (0x8B9EC, second_counter),
                (0x759BC, pointer),
            ]
            .into_iter()
            .collect(),
            polling,
        };
        for (pc, a, v) in [(0x6C050, 0x75948, 0x6C0E0), (0x6C0C0, 0x75978, 0x8B9F0)] {
            state.globals.write(pc, a, 4, v)?;
        }
        // The completed-native-poll backend never starts a serial PAD transfer.
        for a in [0x8B9F0 + 0x49, 0x8BAE0 + 0x49] {
            state.globals.write(0x6C008, a, 1, 0)?;
        }
        Ok(state)
    }

    /// Reads the retained scalar without advancing time.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.globals.read(pc, address, width)
    }

    /// Executes original `60C7C` on this same owner. Unknown recovery remains a source failure.
    pub fn set_mode(&mut self, mode: u32, observe: impl FnMut(Store)) -> Result<u32, ActorError> {
        startup_sdk_mode::execute(
            &mut self.globals,
            mode,
            |g, call| {
                if call.target != 0x6C0E0 || !matches!(call.argument, 0x8B9F0 | 0x8BAE0) {
                    return crate::unsupported(format!("SDK PAD recovery {call:?}"));
                }
                if g.read(0x6C0E0, call.argument + 0x49, 1)? != 0 {
                    return crate::unsupported("6C0E0 pending serial PAD recovery");
                }
                Ok(())
            },
            observe,
        )
    }

    /// Explicit platform policy retained through the same native scene lifetime.
    pub const fn polling(&self) -> Polling {
        self.polling
    }

    /// Projects one actual physical VBlank through the source timer prefix.
    /// Eligibility is the explicit native input backend policy; this does not execute SIO exchange
    /// or the original callback tail at `68FE0`. No game-counter delta or replay count is used.
    pub fn on_vblank(&mut self, mut observe: impl FnMut(Store)) -> Result<(), ActorError> {
        if matches!(self.polling, Polling::Disabled) {
            return Ok(());
        }
        struct Adapter<'a, O> {
            globals: &'a mut Globals,
            observe: O,
        }
        impl<O: FnMut(Store)> crate::startup_pad_timers::Owner for Adapter<'_, O> {
            fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
                if address == 0x1F80104A {
                    Ok(0)
                } else {
                    Err(ActorError::Range(format!(
                        "native PAD control at {address:#x}, PC {pc:#x}"
                    )))
                }
            }
            fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
                self.globals.read(pc, address, 4)
            }
            fn write16(&mut self, pc: u32, address: u32, _: u16) -> Result<(), ActorError> {
                Err(ActorError::Unsupported {
                    what: format!("native PAD serial reset at {pc:#x}, {address:#x}"),
                    site: None,
                })
            }
            fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), ActorError> {
                self.globals.write(pc, address, 4, value)?;
                (self.observe)(Store {
                    pc,
                    address,
                    width: 4,
                    value,
                });
                Ok(())
            }
        }
        crate::startup_pad_timers::execute(&mut Adapter {
            globals: &mut self.globals,
            observe: &mut observe,
        })?;
        Ok(())
    }
}
