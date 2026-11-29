//! Native mode-1 platform adapter over the actual Machine, SDK, context and voice owners.
//!
//! `4FB60` executes through the Machine's physical DMA progress and actual callback chain. Waiting
//! and failure retain the completed local 64-byte payload; no count, IRQ or hardware read is injected.

use crate::sound_driver_mode1::{Event as Mode1Event, Platform, PlatformCall};
use crate::sound_native_machine::{DmaOwners, Error as MachineError, FillTransfers, Machine};
use crate::sound_sdk_control::{self as control, Error as SdkControlError};
use crate::sound_sdk_transfer::{SdkTransfer, Store as SdkStore};
use crate::sound_spu_fill::{self as fill, Fill, Progress};

/// One retained fill-attempt outcome. The error itself is returned without erasing its source type.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum AttemptStatus {
    /// The source poll remained busy; native completion is pending, not fabricated.
    Waiting {
        /// Source `jal 4C914` instruction.
        pc: u32,
    },
    /// Actual nonzero final poll bits.
    Returned(u32),
    /// A nested transfer or game callback failed.
    Failed,
    /// The checked host work bound was reached without a final source return.
    Exhausted,
}

/// Retained arguments and current local bytes for one `4FB60` invocation.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct FillAttempt {
    /// Original SPU destination argument.
    pub address: u32,
    /// Original total byte count argument, not a guessed fixed size.
    pub bytes: u32,
    /// Explicit original caller-local diagnostic address.
    pub local_address: u32,
    /// Actual local payload and independent validity after the completed prefix.
    pub block: [Option<u8>; 64],
    /// Attempt outcome at the retained boundary.
    pub status: AttemptStatus,
}

/// Adapter-local nested effects, in addition to the actual Machine event journal.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Actual `4FB60` local/transfer event.
    Fill(fill::Event),
    /// Actual SDK callback store.
    Sdk(SdkStore),
    /// Completed `668AC` call at `4FD94`.
    IrqAddress {
        /// Original caller instruction.
        pc: u32,
        /// Original unrounded argument.
        address: u32,
        /// Actual SDK-rounded result.
        rounded: u32,
    },
    /// Completed `6610C` call at `4FDA0`.
    IrqCallback {
        /// Original caller instruction.
        pc: u32,
        /// Actual callback argument.
        callback: u32,
        /// Previous callback returned by the SDK.
        previous: u32,
    },
    /// Completed `65FCC` call at `4FDA8`.
    IrqEnabled {
        /// Original caller instruction.
        pc: u32,
        /// Original enable argument.
        argument: u32,
        /// Actual helper return.
        value: u32,
    },
    /// A retained `4FB60` attempt boundary.
    Attempt {
        /// Zero-based index in this adapter's attempt history.
        index: usize,
        /// Retained outcome.
        status: AttemptStatus,
    },
    /// A platform call failed; its completed prefix remains in the owners and history.
    Failed(PlatformCall),
}

/// Failure at an actual platform boundary. `attempt` indexes the retained block when applicable.
#[derive(Debug)]
pub enum Error {
    /// `4FB60` returned Waiting; no success or new completion is invented.
    Waiting {
        /// Source poll instruction.
        pc: u32,
        /// Index in `NativeMode1::attempts`.
        attempt: usize,
    },
    /// The source-derived host work bound was exhausted.
    Exhausted {
        /// Index in `NativeMode1::attempts`.
        attempt: usize,
        /// Upfront computed maximum number of source steps.
        steps: u32,
    },
    /// A nested transfer or actual game callback failed.
    Fill {
        /// Index in `NativeMode1::attempts`.
        attempt: usize,
        /// Actual fill error, including Machine and callback prefixes.
        source: fill::Error<MachineError>,
    },
    /// `668AC` failed.
    IrqAddress(SdkControlError<MachineError>),
    /// `6610C` failed after any completed SDK callback store.
    IrqCallback(SdkControlError<MachineError>),
    /// `65FCC` failed.
    IrqEnabled(SdkControlError<MachineError>),
}

/// Borrowed native mode-1 platform. No external DMA state or second context owner is introduced.
pub struct NativeMode1<'a> {
    machine: &'a mut Machine,
    sdk: &'a mut SdkTransfer,
    local_address: u32,
    attempts: Vec<FillAttempt>,
    events: Vec<Event>,
}

impl<'a> NativeMode1<'a> {
    /// Borrows actual owners and the original `4FB60` `sp+18` local diagnostic address.
    pub const fn new(
        machine: &'a mut Machine,
        sdk: &'a mut SdkTransfer,
        local_address: u32,
    ) -> Self {
        Self {
            machine,
            sdk,
            local_address,
            attempts: Vec::new(),
            events: Vec::new(),
        }
    }

    /// Actual Machine after all currently completed effects.
    pub const fn machine(&self) -> &Machine {
        self.machine
    }

    /// Actual SDK transfer owner after all currently completed effects.
    pub const fn sdk(&self) -> &SdkTransfer {
        self.sdk
    }

    /// Drains the actual Machine journal without replacing its owner or advancing simulation.
    pub fn take_machine_events(&mut self) -> Vec<crate::sound_native_machine::Event> {
        self.machine.take_events()
    }

    /// Every retained fill attempt, including failed and waiting local payloads.
    pub fn attempts(&self) -> &[FillAttempt] {
        &self.attempts
    }

    /// Borrows the adapter-local nested history without changing the simulation.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    /// Drains adapter-local history without changing owners or simulation.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn fill(
        &mut self,
        address: u32,
        bytes: u32,
        context: &mut crate::sound_context_init::ContextInitState,
        voices: &mut crate::sound_voice_init::SoundVoiceInit,
        observe: &mut dyn FnMut(Mode1Event),
    ) -> Result<(), Error> {
        let transfers = FillTransfers::new(
            self.machine,
            DmaOwners {
                sdk: self.sdk,
                context,
                voices,
            },
        );
        let mut fill = Fill::new(transfers, address, bytes, self.local_address);
        let maximum_steps = bytes.wrapping_div(0x40).saturating_add(2);
        for _ in 0..maximum_steps {
            let progress = fill.step(|event| {
                observe(Mode1Event::Fill(event));
                self.events.push(Event::Fill(event));
            });
            match progress {
                Ok(Progress::Continue) => {}
                Ok(Progress::Waiting { pc }) => {
                    let attempt = Self::retain(
                        &mut self.attempts,
                        &mut self.events,
                        &fill,
                        address,
                        bytes,
                        AttemptStatus::Waiting { pc },
                    );
                    return Err(Error::Waiting { pc, attempt });
                }
                Ok(Progress::Returned(value)) => {
                    Self::retain(
                        &mut self.attempts,
                        &mut self.events,
                        &fill,
                        address,
                        bytes,
                        AttemptStatus::Returned(value),
                    );
                    return Ok(());
                }
                Err(source) => {
                    let attempt = Self::retain(
                        &mut self.attempts,
                        &mut self.events,
                        &fill,
                        address,
                        bytes,
                        AttemptStatus::Failed,
                    );
                    return Err(Error::Fill { attempt, source });
                }
            }
        }
        let attempt = Self::retain(
            &mut self.attempts,
            &mut self.events,
            &fill,
            address,
            bytes,
            AttemptStatus::Exhausted,
        );
        Err(Error::Exhausted {
            attempt,
            steps: maximum_steps,
        })
    }

    fn retain<T: fill::Transfers>(
        attempts: &mut Vec<FillAttempt>,
        events: &mut Vec<Event>,
        fill: &Fill<T>,
        address: u32,
        bytes: u32,
        status: AttemptStatus,
    ) -> usize {
        let index = attempts.len();
        attempts.push(FillAttempt {
            address,
            bytes,
            local_address: fill.block().address(),
            block: *fill.block().bytes(),
            status,
        });
        events.push(Event::Attempt { index, status });
        index
    }
}

impl Platform for NativeMode1<'_> {
    type Error = Error;

    fn call(
        &mut self,
        call: PlatformCall,
        context: &mut crate::sound_context_init::ContextInitState,
        voices: &mut crate::sound_voice_init::SoundVoiceInit,
        observe: &mut dyn FnMut(Mode1Event),
    ) -> Result<(), Self::Error> {
        let result = match call {
            PlatformCall::Fill { address, bytes } => {
                self.fill(address, bytes, context, voices, observe)
            }
            PlatformCall::IrqAddress(address) => {
                control::set_irq_address(self.sdk, self.machine, address)
                    .map(|rounded| {
                        self.events.push(Event::IrqAddress {
                            pc: 0x4FD94,
                            address,
                            rounded,
                        });
                    })
                    .map_err(Error::IrqAddress)
            }
            PlatformCall::IrqCallback(callback) => {
                let previous =
                    control::set_irq_callback(self.sdk, self.machine, callback, |store| {
                        self.events.push(Event::Sdk(store));
                    })
                    .map_err(Error::IrqCallback)?;
                self.events.push(Event::IrqCallback {
                    pc: 0x4FDA0,
                    callback,
                    previous,
                });
                Ok(())
            }
            PlatformCall::IrqEnable(argument) => control::set_irq_enabled(self.machine, argument)
                .map(|value| {
                    self.events.push(Event::IrqEnabled {
                        pc: 0x4FDA8,
                        argument,
                        value,
                    });
                })
                .map_err(Error::IrqEnabled),
        };
        if result.is_err() {
            self.events.push(Event::Failed(call));
        }
        result
    }
}
