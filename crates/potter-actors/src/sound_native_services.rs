//! Fresh native platform services for the reached sound kernel calls.
//!
//! The owner starts with an explicitly empty 16-slot event registry, not a BIOS memory image.
//! Critical operations change only native dispatch gating. Event delivery and callbacks remain
//! explicit engine operations; no interrupt, clock, CPU register state, or hardware success is made up.
use crate::sound_kernel_callbacks::{Backend as KernelBackend, KernelState, NativeContinuation};
use crate::sound_kernel_events::{
    Descriptor, Error as EventError, Event as RegistryEvent, EventId, Registry,
    State as EventState, Wait,
};
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

const EVENT_CAPACITY: u32 = 16;
const ROOT_COUNTER_COUNT: u32 = 4;

/// Native service failure; ordinary event exhaustion is not an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceError {
    /// Actual event registry operation failed.
    Event(EventError),
    /// An SDK descriptor word was not produced by an actual open in this owner.
    UnknownEventWord {
        /// Rejected descriptor word.
        word: u32,
    },
    /// A root-counter clear-mode index is outside the four native words.
    RootCounter {
        /// Rejected counter index.
        counter: u32,
    },
    /// A different kernel continuation tried to replace the established binding.
    ForeignContinuation,
    /// Native CD initialization has already installed its bounded registration.
    CdAlreadyRegistered,
    /// One actual event capability was supplied for more than one CD event role.
    DuplicateCdEvent {
        /// Duplicated original-format descriptor word.
        word: u32,
    },
    /// Native handler allocation or list storage is exhausted.
    Allocation,
    /// Native handler serials are exhausted.
    HandlerGenerationExhausted,
    /// A registered native handler is absent from its actual priority list.
    MissingHandler {
        /// Missing native serial, not a guest address.
        serial: u64,
    },
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Event(error) => error.fmt(f),
            Self::UnknownEventWord { word } => {
                write!(f, "native sound service: unknown event word {word:#010X}")
            }
            Self::RootCounter { counter } => {
                write!(f, "native sound service: invalid root counter {counter}")
            }
            Self::ForeignContinuation => {
                f.write_str("native sound service: foreign kernel continuation")
            }
            Self::CdAlreadyRegistered => {
                f.write_str("native sound service: CD registration already exists")
            }
            Self::DuplicateCdEvent { word } => {
                write!(f, "native sound service: duplicate CD event {word:#010X}")
            }
            Self::Allocation => f.write_str("native sound service: handler allocation failed"),
            Self::HandlerGenerationExhausted => {
                f.write_str("native sound service: handler generation exhausted")
            }
            Self::MissingHandler { serial } => {
                write!(f, "native sound service: missing native handler {serial}")
            }
        }
    }
}

impl std::error::Error for ServiceError {}

impl From<EventError> for ServiceError {
    fn from(error: EventError) -> Self {
        Self::Event(error)
    }
}

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
struct NativeHandlerId {
    owner: Rc<()>,
    serial: u64,
}

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
struct CdRegistration {
    events: [EventId; 5],
    handlers: [NativeHandlerId; 2],
}

/// Completed effects of native CdRemove, in source service order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CdEvent {
    /// The native dispatch gate was disabled. CdRemove does not re-enable it.
    CriticalEnter,
    /// An actual event registry transition completed for one CD role.
    Registry {
        /// Zero-based ACK/DNE/RDY/END/ERR role.
        index: usize,
        /// Actual close transition.
        event: RegistryEvent,
    },
    /// One owner-bound native handler was removed from priority zero.
    HandlerRemoved {
        /// Native serial, not a BIOS node address.
        serial: u64,
    },
}

/// Move-only owner of native dispatch, clear-mode, event and CD-registration state.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct NativeServices {
    events: Registry,
    event_words: BTreeMap<u32, EventId>,
    dispatch_enabled: bool,
    continuation: Option<NativeContinuation>,
    clear_pad: Option<u32>,
    clear_rcnt: [Option<u32>; ROOT_COUNTER_COUNT as usize],
    cd: Option<CdRegistration>,
    handler_owner: Rc<()>,
    handlers: Vec<NativeHandlerId>,
    next_handler: u64,
}

impl NativeServices {
    /// Constructs the explicit fresh native boundary with no inherited BIOS CD registration.
    pub fn new() -> Result<Self, ServiceError> {
        Ok(Self {
            events: Registry::empty(EVENT_CAPACITY)?,
            event_words: BTreeMap::new(),
            dispatch_enabled: true,
            continuation: None,
            clear_pad: None,
            clear_rcnt: [None; ROOT_COUNTER_COUNT as usize],
            cd: None,
            handler_owner: Rc::new(()),
            handlers: Vec::new(),
            next_handler: 1,
        })
    }

    /// Whether native interrupt dispatch is currently enabled.
    pub const fn dispatch_enabled(&self) -> bool {
        self.dispatch_enabled
    }

    /// Performs EnterCriticalSection's native dispatch effect, without nesting or an MMIO access.
    pub fn enter_critical(&mut self) {
        self.dispatch_enabled = false;
    }

    /// Performs ExitCriticalSection's native dispatch effect; its old-status return is not modeled.
    pub fn exit_critical(&mut self) {
        self.dispatch_enabled = true;
    }

    /// Binds this service owner to the actual kernel continuation. Rebinding the same token is safe.
    pub fn bind_continuation(
        &mut self,
        continuation: &NativeContinuation,
    ) -> Result<(), ServiceError> {
        if let Some(current) = self.continuation.as_ref() {
            if !current.same_identity(continuation) {
                return Err(ServiceError::ForeignContinuation);
            }
        } else {
            self.continuation = Some(continuation.clone());
        }
        Ok(())
    }

    /// Returns the actual bound continuation without exposing any fabricated CPU registers.
    pub const fn continuation(&self) -> Option<&NativeContinuation> {
        self.continuation.as_ref()
    }

    /// BIOS ResetEntryInt removes this same installed native exception entry.
    pub fn reset_entry_int(
        &mut self,
        continuation: &NativeContinuation,
    ) -> Result<(), ServiceError> {
        if !self
            .continuation
            .as_ref()
            .is_some_and(|bound| bound.same_identity(continuation))
        {
            return Err(ServiceError::ForeignContinuation);
        }
        self.continuation = None;
        Ok(())
    }

    /// Stores ChangeClearPAD's actual mode word. The source-ignored old return remains unknown.
    pub fn change_clear_pad(&mut self, value: u32) {
        self.clear_pad = Some(value);
    }

    /// Returns the reaching PAD clear-mode writer, or `None` before any writer.
    pub const fn clear_pad(&self) -> Option<u32> {
        self.clear_pad
    }

    /// Stores ChangeClearRCnt's actual mode word in one of four native slots.
    pub fn change_clear_rcnt(&mut self, counter: u32, value: u32) -> Result<(), ServiceError> {
        let slot = self
            .clear_rcnt
            .get_mut(usize::try_from(counter).map_err(|_| ServiceError::RootCounter { counter })?)
            .ok_or(ServiceError::RootCounter { counter })?;
        *slot = Some(value);
        Ok(())
    }

    /// Returns a counter's reaching clear-mode writer, or `None` before any writer.
    pub fn clear_rcnt(&self, counter: u32) -> Result<Option<u32>, ServiceError> {
        self.clear_rcnt
            .get(usize::try_from(counter).map_err(|_| ServiceError::RootCounter { counter })?)
            .copied()
            .ok_or(ServiceError::RootCounter { counter })
    }

    /// Opens an actual disabled event and retains its owner-bound SDK word bridge.
    pub fn open(
        &mut self,
        descriptor: Descriptor,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<Option<EventId>, ServiceError> {
        let Some(id) = self.events.open(descriptor, observe)? else {
            return Ok(None);
        };
        self.event_words.insert(id.word(), id.clone());
        Ok(Some(id))
    }

    /// Executes the reached B0(08) argument mapping: class, spec, mode and callback respectively.
    pub fn open_event_6f914(
        &mut self,
        spec: u32,
        size: u32,
        mode: u32,
        flags: u32,
    ) -> Result<Option<EventId>, ServiceError> {
        self.open(
            Descriptor {
                class: spec,
                spec: size,
                mode,
                callback: flags,
            },
            |_| {},
        )
    }

    /// Resolves and enables an actual SDK-opened event; unknown words never succeed.
    pub fn enable_event_6f924(&mut self, word: u32) -> Result<(), ServiceError> {
        let id = self
            .event_words
            .get(&word)
            .cloned()
            .ok_or(ServiceError::UnknownEventWord { word })?;
        self.enable(&id, |_| {})
    }

    /// Resolves and disables the exact SDK event on this native registry.
    pub fn disable_event_6f54c(&mut self, word: u32) -> Result<(), ServiceError> {
        let id = self
            .event_words
            .get(&word)
            .cloned()
            .ok_or(ServiceError::UnknownEventWord { word })?;
        self.disable(&id, |_| {})
    }
    /// Closes the exact SDK event and removes its word bridge after completion.
    pub fn close_event_6f55c(&mut self, word: u32) -> Result<(), ServiceError> {
        let id = self
            .event_words
            .get(&word)
            .cloned()
            .ok_or(ServiceError::UnknownEventWord { word })?;
        self.close(&id, |_| {})
    }

    /// Enables an actual owner-bound capability.
    pub fn enable(
        &mut self,
        id: &EventId,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<(), ServiceError> {
        self.events.enable(id, observe)?;
        Ok(())
    }

    /// Disables an actual owner-bound capability.
    pub fn disable(
        &mut self,
        id: &EventId,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<(), ServiceError> {
        self.events.disable(id, observe)?;
        Ok(())
    }

    /// Closes an actual capability and removes its SDK word bridge after successful close.
    pub fn close(
        &mut self,
        id: &EventId,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<(), ServiceError> {
        self.events.close(id, observe)?;
        self.event_words.remove(&id.word());
        Ok(())
    }

    /// Tests and consumes pending delivery on the actual registry.
    pub fn test(
        &mut self,
        id: &EventId,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<bool, ServiceError> {
        Ok(self.events.test(id, observe)?)
    }

    /// Performs the nonblocking WaitEvent operation without inventing delivery or elapsed time.
    pub fn wait(
        &mut self,
        id: &EventId,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<Wait, ServiceError> {
        Ok(self.events.wait(id, observe)?)
    }

    /// Resolves a WaitEvent word to this registry's actual live SDK capability.
    pub(crate) fn wait_event_6fcc4(
        &mut self,
        word: u32,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<Wait, ServiceError> {
        let id = self
            .event_words
            .get(&word)
            .cloned()
            .ok_or(ServiceError::UnknownEventWord { word })?;
        self.wait(&id, observe)
    }

    /// Inspects actual event state through its owner-bound capability.
    pub fn event_state(&self, id: &EventId) -> Result<EventState, ServiceError> {
        Ok(self.events.state(id)?)
    }

    /// Delivers an explicit engine event through the one actual registry, never through the critical gate.
    /// The integrating scheduler decides when a device event exists and when dispatch is permitted.
    pub fn deliver<E>(
        &mut self,
        class: u32,
        spec: u32,
        callback: &mut impl FnMut(u32, &mut Registry, &mut dyn FnMut(RegistryEvent)) -> Result<(), E>,
        observe: impl FnMut(RegistryEvent),
    ) -> Result<(), E> {
        self.events.deliver(class, spec, callback, observe)
    }

    /// Registers five distinct actual CD event capabilities and two fresh priority-zero native nodes.
    /// Node order is a native engine property, not a claim about retail SysDeqIntRP nonhead behavior.
    pub fn register_cd(&mut self, events: [EventId; 5]) -> Result<(), ServiceError> {
        if self.cd.is_some() {
            return Err(ServiceError::CdAlreadyRegistered);
        }
        for (index, id) in events.iter().enumerate() {
            self.events.state(id)?;
            if events
                .iter()
                .skip(index.saturating_add(1))
                .any(|other| other.word() == id.word())
            {
                return Err(ServiceError::DuplicateCdEvent { word: id.word() });
            }
        }
        let first_serial = self.next_handler;
        let second_serial = first_serial
            .checked_add(1)
            .ok_or(ServiceError::HandlerGenerationExhausted)?;
        let following = second_serial
            .checked_add(1)
            .ok_or(ServiceError::HandlerGenerationExhausted)?;
        self.handlers
            .try_reserve(2)
            .map_err(|_| ServiceError::Allocation)?;
        let first = NativeHandlerId {
            owner: Rc::clone(&self.handler_owner),
            serial: first_serial,
        };
        let second = NativeHandlerId {
            owner: Rc::clone(&self.handler_owner),
            serial: second_serial,
        };
        self.handlers.insert(0, first.clone());
        self.handlers.insert(0, second.clone());
        self.next_handler = following;
        self.cd = Some(CdRegistration {
            events,
            handlers: [first, second],
        });
        Ok(())
    }

    /// Whether actual native CD events and handlers are currently registered.
    pub const fn cd_registered(&self) -> bool {
        self.cd.is_some()
    }

    /// Number of actual native priority-zero handler nodes.
    pub fn handler_count(&self) -> usize {
        self.handlers.len()
    }

    /// Executes native CdRemove: enter, close ACK/DNE/RDY/END/ERR, dequeue two nodes, no exit.
    /// Empty fresh construction performs only the enter. A close failure retains its completed prefix.
    pub fn cd_remove(&mut self, mut observe: impl FnMut(CdEvent)) -> Result<(), ServiceError> {
        self.enter_critical();
        observe(CdEvent::CriticalEnter);
        let Some(registration) = self.cd.as_ref() else {
            return Ok(());
        };
        let events = registration.events.clone();
        let handlers = registration.handlers.clone();
        for (index, id) in events.iter().enumerate() {
            self.close(id, |event| observe(CdEvent::Registry { index, event }))?;
        }
        for id in &handlers {
            let position = self
                .handlers
                .iter()
                .position(|candidate| {
                    Rc::ptr_eq(&candidate.owner, &id.owner) && candidate.serial == id.serial
                })
                .ok_or(ServiceError::MissingHandler { serial: id.serial })?;
            self.handlers.remove(position);
            observe(CdEvent::HandlerRemoved { serial: id.serial });
        }
        self.cd = None;
        Ok(())
    }
}

/// Required physical MMIO and callback services used by [`View`].
/// Every operation is required; there are no default zero reads or ignored callbacks.
pub trait Hardware {
    /// Hardware-specific failure.
    type Error;
    /// Reads an actual hardware halfword.
    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error>;
    /// Writes an actual hardware halfword and returns its previous value when known.
    fn write_half(&mut self, pc: u32, address: u32, value: u16)
    -> Result<Option<u16>, Self::Error>;
    /// Reads an actual hardware word.
    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error>;
    /// Writes an actual hardware word and returns its previous value when known.
    fn write_word(&mut self, pc: u32, address: u32, value: u32)
    -> Result<Option<u32>, Self::Error>;
    /// Executes an actual native callback under its diagnostic game-address key.
    fn invoke_callback(
        &mut self,
        pc: u32,
        callback: u32,
        state: &mut KernelState,
    ) -> Result<(), Self::Error>;
}

/// Error from either the required hardware boundary or a native platform service.
#[derive(Debug, PartialEq, Eq)]
pub enum ViewError<E> {
    /// Hardware operation failed at its source instruction.
    Hardware {
        /// Original instruction.
        pc: u32,
        /// Hardware-specific failure.
        error: E,
    },
    /// Native platform service rejected the operation.
    Service(ServiceError),
}

impl<E: fmt::Display> fmt::Display for ViewError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hardware { pc, error } => {
                write!(f, "native sound hardware at {pc:05X}: {error}")
            }
            Self::Service(error) => error.fmt(f),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for ViewError<E> {}

/// Borrowed composition implementing the kernel backend without duplicating either owner.
pub struct View<'a, H> {
    services: &'a mut NativeServices,
    hardware: &'a mut H,
}

impl<'a, H> View<'a, H> {
    /// Borrows the actual native services and hardware for one kernel operation.
    pub const fn new(services: &'a mut NativeServices, hardware: &'a mut H) -> Self {
        Self { services, hardware }
    }

    /// Borrows the native service owner for inspection.
    pub const fn services(&self) -> &NativeServices {
        self.services
    }
}

impl<H: Hardware> KernelBackend for View<'_, H> {
    type Error = ViewError<H::Error>;

    fn read_half(&mut self, pc: u32, address: u32) -> Result<u16, Self::Error> {
        self.hardware
            .read_half(pc, address)
            .map_err(|error| ViewError::Hardware { pc, error })
    }

    fn write_half(
        &mut self,
        pc: u32,
        address: u32,
        value: u16,
    ) -> Result<Option<u16>, Self::Error> {
        self.hardware
            .write_half(pc, address, value)
            .map_err(|error| ViewError::Hardware { pc, error })
    }

    fn read_word(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        self.hardware
            .read_word(pc, address)
            .map_err(|error| ViewError::Hardware { pc, error })
    }

    fn write_word(
        &mut self,
        pc: u32,
        address: u32,
        value: u32,
    ) -> Result<Option<u32>, Self::Error> {
        self.hardware
            .write_word(pc, address, value)
            .map_err(|error| ViewError::Hardware { pc, error })
    }

    fn critical_enter_679d8(&mut self, _pc: u32) -> Result<(), Self::Error> {
        self.services.enter_critical();
        Ok(())
    }

    fn critical_exit_67998(&mut self, _pc: u32) -> Result<(), Self::Error> {
        self.services.exit_critical();
        Ok(())
    }

    fn custom_exit_from_exception_675a8(
        &mut self,
        _pc: u32,
        continuation: &NativeContinuation,
    ) -> Result<(), Self::Error> {
        self.services
            .bind_continuation(continuation)
            .map_err(ViewError::Service)
    }

    fn cd_remove_67980(&mut self, _pc: u32) -> Result<(), Self::Error> {
        self.services.cd_remove(|_| {}).map_err(ViewError::Service)
    }

    fn change_clear_pad_679b8(&mut self, _pc: u32, value: u32) -> Result<(), Self::Error> {
        self.services.change_clear_pad(value);
        Ok(())
    }

    fn change_clear_rcnt_679c8(
        &mut self,
        _pc: u32,
        first: u32,
        second: u32,
    ) -> Result<(), Self::Error> {
        self.services
            .change_clear_rcnt(first, second)
            .map_err(ViewError::Service)
    }

    fn invoke_callback(
        &mut self,
        pc: u32,
        address: u32,
        state: &mut KernelState,
    ) -> Result<(), Self::Error> {
        self.hardware
            .invoke_callback(pc, address, state)
            .map_err(|error| ViewError::Hardware { pc, error })
    }
}
