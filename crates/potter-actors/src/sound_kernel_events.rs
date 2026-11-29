//! Owned logical event services used by the reached sound SDK calls.
//!
//! This is a native service, not a BIOS memory image. Capacity and an initially empty registry
//! are explicit construction inputs. Opening/enabling an event never delivers a device event.
//! Event transitions follow the documented polling/callback contract; device causality belongs
//! to the integrating backend. No CPU, interrupt timing, or busy-wait success is supplied here.
use std::fmt;
use std::rc::Rc;

/// Original event lifecycle flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum State {
    /// Available slot.
    Free,
    /// Allocated but unable to receive delivery.
    Disabled,
    /// Allocated and able to receive delivery.
    Enabled,
    /// Polling event has received delivery and has not been consumed.
    Pending,
}
/// Actual descriptor fields of one allocated event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Descriptor {
    /// Event class passed to OpenEvent.
    pub class: u32,
    /// Exact event specifier, not an intersection mask.
    pub spec: u32,
    /// `0x2000` polls, `0x1000` invokes a nonnull callback.
    pub mode: u32,
    /// Callback identity; zero denotes no callback.
    pub callback: u32,
}
/// An event capability bound to its registry and allocation generation.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct EventId {
    owner: Rc<()>,
    slot: usize,
    generation: u64,
    word: u32,
}
impl EventId {
    /// Original-format diagnostic descriptor word; it does not identify another registry.
    pub const fn word(&self) -> u32 {
        self.word
    }
}
/// Native ownership/bounds failure, distinct from the original no-free-slot return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Capacity cannot be addressed by the original low-sixteen-bit slot field.
    Capacity,
    /// Host storage could not be reserved.
    Allocation,
    /// This capability came from a different registry.
    Foreign,
    /// The slot has since been reused or does not exist.
    Stale,
    /// Native allocation generations are exhausted.
    GenerationExhausted,
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sound kernel event: {self:?}")
    }
}
impl std::error::Error for Error {}
/// Nonblocking representation of the original WaitEvent outcomes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait {
    /// Pending was consumed, restoring Enabled; original return is one.
    Complete,
    /// Enabled but no delivery has occurred; no successful return is invented.
    AwaitDelivery,
    /// Free/disabled event; original return is zero.
    Inactive,
}
/// Completed native service effects, without invented BIOS instruction addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// A free slot was allocated and disabled.
    Opened {
        /// Original-format descriptor word.
        handle: u32,
        /// Actual source arguments.
        descriptor: Descriptor,
    },
    /// An actual lifecycle transition completed.
    State {
        /// Original-format descriptor word.
        handle: u32,
        /// Previous lifecycle state.
        before: State,
        /// Completed lifecycle state.
        after: State,
    },
    /// A matching callback is about to execute; it may fail after its own effects.
    Callback {
        /// Original-format descriptor word.
        handle: u32,
        /// Actual registered callback identity.
        callback: u32,
    },
}
#[derive(Debug, hp2_checkpoint::Snapshot)]
struct Slot {
    descriptor: Option<Descriptor>,
    state: State,
    generation: u64,
}
/// Move-only registry. Descriptors and lifecycle flags have one authoritative owner.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct Registry {
    identity: Rc<()>,
    slots: Vec<Slot>,
}
impl Registry {
    /// Creates an explicitly empty native event service of the supplied capacity.
    /// This does not assert that an original boot's BIOS event table was empty.
    pub fn empty(capacity: u32) -> Result<Self, Error> {
        if capacity > 0x10000 {
            return Err(Error::Capacity);
        }
        let capacity = usize::try_from(capacity).map_err(|_| Error::Capacity)?;
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(capacity)
            .map_err(|_| Error::Allocation)?;
        slots.resize_with(capacity, || Slot {
            descriptor: None,
            state: State::Free,
            generation: 0,
        });
        Ok(Self {
            identity: Rc::new(()),
            slots,
        })
    }
    /// Executes OpenEvent allocation. `None` is the original `0xFFFFFFFF` no-free-slot outcome.
    /// A new event is disabled, and no callback or completion runs here.
    pub fn open(
        &mut self,
        descriptor: Descriptor,
        mut observe: impl FnMut(Event),
    ) -> Result<Option<EventId>, Error> {
        let Some(index) = self.slots.iter().position(|slot| slot.state == State::Free) else {
            return Ok(None);
        };
        let word = 0xF100_0000 | u32::try_from(index).map_err(|_| Error::Capacity)?;
        let slot = self.slots.get_mut(index).ok_or(Error::Stale)?;
        let generation = slot
            .generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        slot.generation = generation;
        slot.descriptor = Some(descriptor);
        slot.state = State::Disabled;
        let id = EventId {
            owner: Rc::clone(&self.identity),
            slot: index,
            generation,
            word,
        };
        observe(Event::Opened {
            handle: word,
            descriptor,
        });
        Ok(Some(id))
    }
    /// Inspects the actual state using an owner-bound capability.
    pub fn state(&self, id: &EventId) -> Result<State, Error> {
        Ok(self.checked(id)?.state)
    }
    /// Enables a nonfree event, discarding an unconsumed Pending flag as the original does.
    pub fn enable(&mut self, id: &EventId, observe: impl FnMut(Event)) -> Result<(), Error> {
        self.set_nonfree(id, State::Enabled, observe)
    }
    /// Disables a nonfree event. A still-free slot is unchanged.
    pub fn disable(&mut self, id: &EventId, observe: impl FnMut(Event)) -> Result<(), Error> {
        self.set_nonfree(id, State::Disabled, observe)
    }
    /// Releases the slot. Reuse invalidates the old native capability even if guest bits coincide.
    pub fn close(&mut self, id: &EventId, mut observe: impl FnMut(Event)) -> Result<(), Error> {
        self.checked(id)?;
        self.transition(id.slot, State::Free, &mut observe)
    }
    /// Tests and consumes Pending; other lifecycle states return false without mutation.
    pub fn test(&mut self, id: &EventId, mut observe: impl FnMut(Event)) -> Result<bool, Error> {
        if self.checked(id)?.state == State::Pending {
            self.transition(id.slot, State::Enabled, &mut observe)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    /// Performs the immediate part of WaitEvent; the integrating device must satisfy a wait.
    pub fn wait(&mut self, id: &EventId, mut observe: impl FnMut(Event)) -> Result<Wait, Error> {
        match self.checked(id)?.state {
            State::Pending => {
                self.transition(id.slot, State::Enabled, &mut observe)?;
                Ok(Wait::Complete)
            }
            State::Enabled => Ok(Wait::AwaitDelivery),
            State::Free | State::Disabled => Ok(Wait::Inactive),
        }
    }
    /// Delivers one actual class/spec event in slot order. Callbacks borrow this same registry;
    /// changes to later descriptors are observed. A callback error retains earlier transitions.
    pub fn deliver<E>(
        &mut self,
        class: u32,
        spec: u32,
        callback: &mut impl FnMut(u32, &mut Self, &mut dyn FnMut(Event)) -> Result<(), E>,
        mut observe: impl FnMut(Event),
    ) -> Result<(), E> {
        for index in 0..self.slots.len() {
            let Some(slot) = self.slots.get(index) else {
                continue;
            };
            let Some(descriptor) = slot.descriptor else {
                continue;
            };
            if slot.state != State::Enabled || descriptor.class != class || descriptor.spec != spec
            {
                continue;
            }
            let handle = 0xF100_0000 | index as u32;
            if descriptor.mode == 0x2000 {
                // The index comes from this immutable-length scan. Callback APIs cannot resize it.
                if let Some(slot) = self.slots.get_mut(index) {
                    let before = slot.state;
                    slot.state = State::Pending;
                    observe(Event::State {
                        handle,
                        before,
                        after: State::Pending,
                    });
                }
            } else if descriptor.mode == 0x1000 && descriptor.callback != 0 {
                observe(Event::Callback {
                    handle,
                    callback: descriptor.callback,
                });
                callback(descriptor.callback, self, &mut observe)?;
            }
        }
        Ok(())
    }
    fn checked(&self, id: &EventId) -> Result<&Slot, Error> {
        if !Rc::ptr_eq(&self.identity, &id.owner) {
            return Err(Error::Foreign);
        }
        self.slots
            .get(id.slot)
            .filter(|slot| slot.generation == id.generation)
            .ok_or(Error::Stale)
    }
    fn set_nonfree(
        &mut self,
        id: &EventId,
        state: State,
        mut observe: impl FnMut(Event),
    ) -> Result<(), Error> {
        if self.checked(id)?.state != State::Free {
            self.transition(id.slot, state, &mut observe)?;
        }
        Ok(())
    }
    fn transition(
        &mut self,
        index: usize,
        after: State,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), Error> {
        let slot = self.slots.get_mut(index).ok_or(Error::Stale)?;
        let before = slot.state;
        slot.state = after;
        observe(Event::State {
            handle: 0xF100_0000 | index as u32,
            before,
            after,
        });
        Ok(())
    }
}
