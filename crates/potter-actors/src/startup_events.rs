//! Actual chronological observations shared by initial construction and first-script execution.
//!
//! A sequence is assigned only when a producer records an event. The journal does not infer order
//! from script PCs, event counts, or separate output vectors.

use crate::Site;
use crate::effect_nodes::Store;
use crate::initial_execution::{InitialFetch, InitialNative};
use crate::initial_objects::InitialStageEvent;
use crate::value::Value;
use crate::world::World;
use crate::{ActorError, actor_bootstrap::ObjectId, vm};

/// One template/native store associated with the script instruction that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupWrite {
    /// Script instruction whose native handler performed the store.
    pub script: Site,
    /// Actual native store, in producer order.
    pub store: Store,
}

/// A completed store performed by the callback's native caller, outside script dispatch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupCallerWrite {
    /// Stable native object identity.
    pub object: ObjectId,
    /// Original caller instruction and the completed store.
    pub store: Store,
}

/// A terminal execution failure recorded after every earlier completed effect.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupFailure {
    /// Stable constructed object identity.
    pub object: ObjectId,
    /// Exact producer error; partial writes remain in earlier journal events and native state.
    pub error: ActorError,
}

/// One completed byte clear in the source reset preceding object construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupCurrentReset {
    /// Caller-supplied initialization epoch, distinct from a claim of complete boot history.
    pub epoch: u64,
    /// Original call to the byte-fill routine for this range.
    pub call_pc: u32,
    /// Prior byte when known; reset does not read or require the old value.
    pub before: Option<u8>,
    /// Completed byte store, with the original store PC and physical compatibility address.
    pub store: Store,
}

/// Payload of one actual startup observation.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum StartupEventKind {
    /// Source resource-owner mutation or bounded allocator stage before constructors.
    Resource(crate::initial_resource_owner::ResourceOwnerEvent),
    /// Completed initialization write to a shared global owner.
    LoaderGlobal(Store),
    /// Completed global or resource write in the scheduler prologue or tail.
    SweepWrite(Store),
    /// Completed current-memory store by the outer frame, without an invented script identity.
    OuterCurrentWrite(Store),
    /// Source reset recorded immediately after mutation, before constructor stages.
    CurrentReset(StartupCurrentReset),
    /// Constructor, allocator, or scheduler stage emitted by the initial-state owner.
    Stage(Box<InitialStageEvent>),
    /// Ordinary VM fetch with its live frame snapshot.
    Fetch(Box<InitialFetch>),
    /// Completed initial-native handler with its typed payload.
    Native(InitialNative),
    /// Actual sound write at its producer, preserving raw partial-byte validity.
    Sound {
        /// Script instruction that entered the native sound service.
        script: Site,
        /// Actual source mutation on the retained sound owners.
        event: crate::startup_native_sound::Event,
    },
    /// Actual sound mutation from an outer update call, without a fabricated bytecode site.
    CallerSound {
        /// Original caller's JAL instruction.
        call_pc: u32,
        /// Mutation on the same retained native sound owners.
        event: crate::startup_native_sound::Event,
    },
    /// Native store recorded at the write site.
    Write(StartupWrite),
    /// Caller cleanup recorded between the callback return and scheduler advance.
    CallerWrite(StartupCallerWrite),
    /// Terminal script/callback failure after all completed effects.
    Failure(StartupFailure),
    /// Explicit zero tail of an ordinary SPSX DMA upload (ADR 0038).
    SpsxDmaTail(crate::sound_native_table::DmaTail),
    /// False event predicate proven without defining unknown A4 bytes (ADR 0039).
    BroadcastMaskSkip {
        /// Actual bytecode instruction that called the broadcast.
        script: Site,
        /// Known operands and original load PC.
        event: crate::startup_event_signal::MaskSkip,
    },
    /// Completed outgoing scene snapshot11668, after conversion, upload and allocator rollback.
    TransitionImage(Box<crate::startup_transition_image::Report>),
    /// Unwritten bone word read using the reader's own established coordinate (ADR 0045).
    BoneBeforeC5(crate::props::BoneBeforeC5),
}

/// One event in a single actual startup run.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct StartupEvent {
    /// Monotonic zero-based sequence assigned when the event was recorded.
    pub sequence: usize,
    /// Actual event payload.
    pub kind: StartupEventKind,
}

/// Optional read-only observer of actual journal hooks, including full per-fetch frame
/// snapshots in live mode. Only the current event is materialized; nothing is retained.
/// A writer should capture/report its I/O failure itself; observation cannot change native
/// completion or invent an event. Moving the journal preserves the same observer.
pub type EventStream = std::rc::Rc<dyn Fn(&StartupEvent)>;

/// Journal storage that retains a validated sequence prefix across ownership transfers.
///
/// Read access never invalidates the prefix. Every mutable borrow invalidates it before the
/// caller receives access, including changes made through indexing, iterators or Vec methods.
/// The cache is private and cannot authorize an externally modified sequence.
#[derive(Clone, hp2_checkpoint::Snapshot)]
pub struct JournalEvents {
    events: Vec<StartupEvent>,
    // Validated prefix in full mode; actual hook count in live mode.
    cursor: usize,
    retain: bool,
    exhausted: bool,
    #[snapshot(empty)]
    stream: Option<EventStream>,
}
impl Default for JournalEvents {
    fn default() -> Self {
        Self::new()
    }
}
impl JournalEvents {
    const fn new() -> Self {
        Self {
            events: Vec::new(),
            cursor: 0,
            retain: true,
            exhausted: false,
            stream: None,
        }
    }
    fn record(&mut self, kind: StartupEventKind) {
        if self.retain {
            let position = self.events.len();
            let sequence = position;
            self.events.push(StartupEvent { sequence, kind });
            if self.cursor == position {
                self.cursor += 1;
            }
            if let Some(stream) = &self.stream
                && let Some(event) = self.events.last()
            {
                stream(event);
            }
        } else if let Some(next) = self.cursor.checked_add(1) {
            let sequence = self.cursor;
            self.cursor = next;
            if let Some(stream) = &self.stream {
                stream(&StartupEvent { sequence, kind });
            }
        } else {
            self.exhausted = true;
        }
    }
    fn validate_sequence(&mut self) -> Result<(), (usize, usize)> {
        if self.exhausted {
            return Err((usize::MAX, 0));
        }
        if !self.retain
            && let Some(event) = self.events.first()
        {
            return Err((self.cursor, event.sequence));
        }
        for (position, event) in
            self.events
                .iter()
                .enumerate()
                .skip(if self.retain { self.cursor } else { 0 })
        {
            let expected = position;
            if expected != event.sequence {
                return Err((expected, event.sequence));
            }
        }
        if self.retain {
            self.cursor = self.events.len();
        }
        Ok(())
    }
}
impl std::fmt::Debug for JournalEvents {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.events.fmt(f)
    }
}
impl PartialEq for JournalEvents {
    fn eq(&self, other: &Self) -> bool {
        self.events == other.events
            && (self.retain || self.cursor == other.cursor)
            && self.retain == other.retain
            && self.exhausted == other.exhausted
    }
}
impl Eq for JournalEvents {}
impl PartialEq<Vec<StartupEvent>> for JournalEvents {
    fn eq(&self, other: &Vec<StartupEvent>) -> bool {
        self.events == *other
    }
}
impl PartialEq<JournalEvents> for Vec<StartupEvent> {
    fn eq(&self, other: &JournalEvents) -> bool {
        *self == other.events
    }
}
impl PartialEq<JournalEvents> for &[StartupEvent] {
    fn eq(&self, other: &JournalEvents) -> bool {
        *self == other.events.as_slice()
    }
}
impl PartialEq<&[StartupEvent]> for JournalEvents {
    fn eq(&self, other: &&[StartupEvent]) -> bool {
        self.events.as_slice() == *other
    }
}
impl std::ops::Deref for JournalEvents {
    type Target = Vec<StartupEvent>;
    fn deref(&self) -> &Self::Target {
        &self.events
    }
}
impl std::ops::DerefMut for JournalEvents {
    fn deref_mut(&mut self) -> &mut Self::Target {
        if self.retain {
            self.cursor = 0;
        }
        &mut self.events
    }
}
impl From<Vec<StartupEvent>> for JournalEvents {
    fn from(events: Vec<StartupEvent>) -> Self {
        Self {
            events,
            cursor: 0,
            retain: true,
            exhausted: false,
            stream: None,
        }
    }
}
impl IntoIterator for JournalEvents {
    type Item = StartupEvent;
    type IntoIter = std::vec::IntoIter<StartupEvent>;
    fn into_iter(self) -> Self::IntoIter {
        self.events.into_iter()
    }
}
impl<'a> IntoIterator for &'a JournalEvents {
    type Item = &'a StartupEvent;
    type IntoIter = std::slice::Iter<'a, StartupEvent>;
    fn into_iter(self) -> Self::IntoIter {
        self.events.iter()
    }
}
impl<'a> IntoIterator for &'a mut JournalEvents {
    type Item = &'a mut StartupEvent;
    type IntoIter = std::slice::IterMut<'a, StartupEvent>;
    fn into_iter(self) -> Self::IntoIter {
        if self.retain {
            self.cursor = 0;
        }
        self.events.iter_mut()
    }
}

/// One chronological sink for constructor and script observations.
#[derive(Clone, Debug, Default, hp2_checkpoint::Snapshot)]
pub struct StartupJournal {
    events: JournalEvents,
}

impl StartupJournal {
    pub(crate) fn from_recorded_events(events: JournalEvents) -> Self {
        Self { events }
    }

    /// Creates an empty journal. It does not alter simulation behavior.
    pub const fn new() -> Self {
        Self {
            events: JournalEvents::new(),
        }
    }

    /// Events in their actual recording order.
    pub fn events(&self) -> &[StartupEvent] {
        &self.events
    }

    /// Number of actual event hooks, including explicitly unretained diagnostics.
    pub fn event_count(&self) -> usize {
        if self.events.retain {
            self.events.events.len()
        } else {
            self.events.cursor
        }
    }

    /// Whether complete event payloads and VM frame snapshots are retained.
    pub const fn retains_events(&self) -> bool {
        self.events.retain
    }

    /// Stops retaining payloads, preserving the monotonic actual event count across transfers.
    /// This cannot recreate a full trace later; choose a fresh full-trace owner when required.
    pub fn disable_retention(&mut self) {
        self.events.cursor = self.event_count();
        self.events.events = Vec::new();
        self.events.retain = false;
    }

    /// Attach/detach a bounded external stream without enabling retained payloads or
    /// resetting the actual hook cursor. The next hook keeps its original sequence.
    pub fn set_event_stream(&mut self, stream: Option<EventStream>) {
        self.events.stream = stream;
    }

    /// Removes and returns the journal without resetting any native owner.
    pub fn take(&mut self) -> JournalEvents {
        std::mem::take(&mut self.events)
    }

    /// Records one event and assigns its sequence at this call site.
    pub fn record(&mut self, kind: StartupEventKind) {
        self.events.record(kind);
    }

    pub(crate) fn validate_sequence(&mut self) -> Result<(), (usize, usize)> {
        self.events.validate_sequence()
    }

    /// Records an initial-state stage at its actual hook.
    pub fn record_stage(&mut self, stage: InitialStageEvent) {
        self.record(StartupEventKind::Stage(Box::new(stage)));
    }

    /// Records a completed current-memory reset byte at the actual writer hook.
    pub fn record_current_reset(&mut self, reset: StartupCurrentReset) {
        self.record(StartupEventKind::CurrentReset(reset));
    }

    /// Records an ordinary VM fetch before dispatch.
    pub fn record_fetch(&mut self, fetch: InitialFetch) {
        self.record(StartupEventKind::Fetch(Box::new(fetch)));
    }

    /// Records a completed native handler.
    pub fn record_native(&mut self, native: InitialNative) {
        self.record(StartupEventKind::Native(native));
    }

    /// Records one native write immediately after it completes.
    pub fn record_write(&mut self, write: StartupWrite) {
        self.record(StartupEventKind::Write(write));
    }

    /// Records a terminal failure after all preceding completed effects.
    pub fn record_failure(&mut self, failure: StartupFailure) {
        self.record(StartupEventKind::Failure(failure));
    }
}

/// Ordinary VM observer that records legacy diagnostics and the shared journal at the same hook.
#[derive(Clone, Debug, Default)]
pub struct StartupRecorder {
    journal: StartupJournal,
    fetches: Vec<InitialFetch>,
    natives: Vec<InitialNative>,
}

impl StartupRecorder {
    /// Continues an existing constructor journal without renumbering its actual events.
    pub fn from_journal(journal: StartupJournal) -> Self {
        Self {
            journal,
            fetches: Vec::new(),
            natives: Vec::new(),
        }
    }

    /// Shared journal, including constructor events supplied at creation.
    pub const fn journal(&self) -> &StartupJournal {
        &self.journal
    }

    /// Mutable journal for recording the terminal failure after callback return.
    pub fn journal_mut(&mut self) -> &mut StartupJournal {
        &mut self.journal
    }

    /// Legacy fetch diagnostics recorded by the same fetch hooks.
    pub fn fetches(&self) -> &[InitialFetch] {
        &self.fetches
    }

    /// Legacy native diagnostics recorded by the same native hooks.
    pub fn natives(&self) -> &[InitialNative] {
        &self.natives
    }

    /// Consumes only diagnostics, leaving native simulation state untouched.
    pub fn into_parts(self) -> (StartupJournal, Vec<InitialFetch>, Vec<InitialNative>) {
        (self.journal, self.fetches, self.natives)
    }
}

impl vm::Observer for StartupRecorder {
    fn bone_before_c5(&mut self, event: crate::props::BoneBeforeC5) {
        self.journal.record(StartupEventKind::BoneBeforeC5(event));
    }

    fn broadcast_mask_skip(&mut self, script: Site, event: crate::startup_event_signal::MaskSkip) {
        self.journal
            .record(StartupEventKind::BroadcastMaskSkip { script, event });
    }

    fn startup_sound(&mut self, script: Site, event: crate::startup_native_sound::Event) {
        self.journal
            .record(StartupEventKind::Sound { script, event });
    }

    fn startup_stage(&mut self, stage: InitialStageEvent) {
        self.journal.record_stage(stage);
    }

    fn fetch(&mut self, world: &World, actor: usize, pc: u32, word: u32, top: [Value; 4]) {
        let sp = world.actor(actor).map_or(0, |actor| actor.sp);
        let frame = if !self.journal.retains_events() && self.journal.events.stream.is_none() {
            Err(ActorError::Unsupported {
                what: "VM frame snapshot omitted by explicit diagnostic policy".into(),
                site: None,
            })
        } else {
            world.actor(actor).and_then(|actor| {
                let bytes = actor
                    .sp
                    .checked_mul(4)
                    .ok_or_else(|| ActorError::Range("initial frame size".into()))?;
                let end = actor
                    .frame
                    .checked_add(bytes)
                    .ok_or_else(|| ActorError::Range("initial frame end".into()))?;
                if usize::try_from(end)
                    .map_err(|_| ActorError::Range("initial frame end".into()))?
                    > world.heap.len_bytes()
                {
                    return Err(ActorError::Range(
                        "initial frame exceeds its explicit heap".into(),
                    ));
                }
                world.heap.word_snapshot(actor.frame, end)
            })
        };
        let fetch = InitialFetch {
            pc,
            word,
            sp,
            top,
            frame,
        };
        self.fetches.push(fetch.clone());
        self.journal.record_fetch(fetch);
    }

    fn native(&mut self, _world: &World, _actor: usize, native: &InitialNative) {
        self.natives.push(*native);
        self.journal.record_native(*native);
    }

    fn store(&mut self, _actor: usize, script: Site, store: Store) {
        self.journal.record_write(StartupWrite { script, store });
    }

    fn caller_store(&mut self, object: ObjectId, store: Store) {
        self.journal
            .record(StartupEventKind::CallerWrite(StartupCallerWrite {
                object,
                store,
            }));
    }
}

#[cfg(test)]
mod sequence_cache_tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    fn kind() -> StartupEventKind {
        StartupEventKind::LoaderGlobal(Store {
            pc: 1,
            address: 2,
            width: 4,
            value: 3,
        })
    }
    #[test]
    fn every_mutable_view_invalidates_even_an_already_validated_prefix() {
        let mut journal = StartupJournal::new();
        for _ in 0..8 {
            journal.record(kind());
        }
        assert_eq!(journal.events.cursor, 8);
        let mut moved = StartupJournal::from_recorded_events(journal.take());
        assert_eq!(journal.events.cursor, 0);
        assert_eq!(moved.events.cursor, 8);
        moved.validate_sequence().unwrap();
        moved.events[2].sequence = 9;
        assert_eq!(moved.events.cursor, 0);
        assert_eq!(moved.validate_sequence(), Err((2, 9)));
        moved.record(kind());
        assert_eq!(moved.validate_sequence(), Err((2, 9)));
        moved.events[2].sequence = 2;
        moved.validate_sequence().unwrap();
        assert_eq!(moved.events.cursor, 9);
        let mut copy = moved.clone();
        for e in &mut copy.events {
            if e.sequence == 5 {
                e.sequence = 7;
            }
        }
        assert_eq!(copy.validate_sequence(), Err((5, 7)));
        moved.validate_sequence().unwrap();
        let mut rows = moved.take();
        rows.swap(3, 4);
        let mut invalid = StartupJournal::from_recorded_events(rows);
        assert_eq!(invalid.validate_sequence(), Err((3, 4)));
        invalid.events.remove(3);
        assert_eq!(invalid.validate_sequence(), Err((4, 5)));
        invalid.events.clear();
        invalid.record(kind());
        invalid.validate_sequence().unwrap();
        assert_eq!(invalid.events[0].sequence, 0);
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;
    fn write() -> StartupEventKind {
        StartupEventKind::SweepWrite(Store {
            pc: 0x28BA4,
            address: 0x7E534,
            width: 4,
            value: 0,
        })
    }

    #[test]
    fn discarded_payloads_keep_their_count_and_mode_across_every_handoff() {
        let mut journal = StartupJournal::new();
        for _ in 0..7 {
            journal.record(write());
        }
        journal.disable_retention();
        for _ in 0..100 {
            let events = journal.take();
            assert_eq!(journal.event_count(), 0);
            journal = StartupJournal::from_recorded_events(events);
            assert!(!journal.retains_events());
            journal.record(write());
            assert!(journal.events().is_empty());
            assert!(journal.validate_sequence().is_ok());
        }
        assert_eq!(journal.event_count(), 107);
        journal.disable_retention();
        assert_eq!(journal.event_count(), 107);
    }

    #[test]
    fn dropped_trace_cannot_accept_forged_rows_or_wrap_its_counter() {
        let mut journal = StartupJournal::new();
        journal.disable_retention();
        journal.record(write());
        let mut events = journal.take();
        events.push(StartupEvent {
            sequence: 0,
            kind: write(),
        });
        assert!(
            StartupJournal::from_recorded_events(events)
                .validate_sequence()
                .is_err()
        );
        let mut journal = StartupJournal::new();
        journal.disable_retention();
        journal.events.cursor = usize::MAX;
        journal.record(write());
        assert!(journal.validate_sequence().is_err());
    }
}
