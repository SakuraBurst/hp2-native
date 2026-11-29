//! Typed single owner of the small SPU descriptor allocator at `4C6A0..4C737`.
//!
//! The descriptor address and all four initial words are explicit inputs. This component preserves
//! the original wrapping arithmetic, unsigned comparisons and completed stores; it does not provide
//! SPU hardware, audible output or natural descriptor construction. The `4C738` reservation table
//! is an explicit source-resource input.

use std::fmt;

/// One completed original word store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SpuAllocatorStore {
    /// Original storing instruction, including jump delay slots.
    pub pc: u32,
    /// Guest compatibility address, not a native pointer.
    pub address: u32,
    /// Store width in bytes; every store in these helpers is one word.
    pub width: u8,
    /// Complete stored word.
    pub value: u32,
}

/// The four descriptor words at offsets `+0`, `+4`, `+8` and `+0xC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SpuAllocatorSnapshot {
    /// Minimum and initial cursor value written by `4C6A0`.
    pub min: u32,
    /// Maximum and initial limit value written by `4C6A0`.
    pub max: u32,
    /// Current allocation cursor at descriptor offset `+8`.
    pub cursor: u32,
    /// Inclusive allocation candidate limit at descriptor offset `+0xC`.
    pub limit: u32,
}

/// Explicit construction input, not a recovered natural prestart descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpuAllocatorInput {
    /// Guest descriptor base used for compatibility addresses and identity checks.
    pub guest_base: u32,
    /// Initial descriptor words supplied by the caller.
    pub snapshot: SpuAllocatorSnapshot,
}

/// Descriptor identity failure detected before any mutation or observer call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpuAllocatorError {
    /// A different native context already owns this allocator lifetime.
    ForeignContext,
    /// The wrapping selector offset leaves the ten-word local table copied by `4C738`.
    ReservationTableOffset {
        /// Original selector before its wrapping shift.
        selector: u32,
        /// Byte offset produced by the original `sll`.
        offset: u32,
    },
    /// The argument does not identify this owner's descriptor.
    ForeignDescriptor {
        /// Descriptor base accepted by this owner.
        expected: u32,
        /// Rejected argument.
        actual: u32,
    },
}

impl fmt::Display for SpuAllocatorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ForeignContext => f.write_str("foreign sound context for SPU allocator"),
            Self::ReservationTableOffset { selector, offset } => write!(
                f,
                "SPU reservation selector {selector:#x} addresses unported local offset {offset:#x}"
            ),
            Self::ForeignDescriptor { expected, actual } => write!(
                f,
                "foreign SPU allocator descriptor {actual:#010x}; expected {expected:#010x}"
            ),
        }
    }
}

impl std::error::Error for SpuAllocatorError {}

/// Single mutable owner of one 16-byte descriptor.
///
/// This type deliberately does not implement `Clone`; moving or borrowing it cannot create a
/// second mutable cursor history.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SpuAllocator {
    context_identity: Option<crate::sound_voice_init::SoundContextIdentity>,
    guest_base: u32,
    state: SpuAllocatorSnapshot,
}

impl SpuAllocator {
    /// Takes ownership of the explicit descriptor base and initial words.
    pub const fn new(input: SpuAllocatorInput) -> Self {
        Self {
            context_identity: None,
            guest_base: input.guest_base,
            state: input.snapshot,
        }
    }

    pub(crate) fn detach_retired(
        &mut self,
        old: &crate::sound_context_init::ContextInitState,
    ) -> Result<(), SpuAllocatorError> {
        if !old.is_retired() || !self.belongs_to(old.identity()) {
            return Err(SpuAllocatorError::ForeignContext);
        }
        self.context_identity = None;
        Ok(())
    }
    pub(crate) fn bind_context(
        &mut self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> Result<(), SpuAllocatorError> {
        if self
            .context_identity
            .as_ref()
            .is_some_and(|bound| !bound.same_owner(identity))
        {
            return Err(SpuAllocatorError::ForeignContext);
        }
        self.context_identity = Some(identity.clone());
        Ok(())
    }
    pub(crate) fn belongs_to(
        &self,
        identity: &crate::sound_voice_init::SoundContextIdentity,
    ) -> bool {
        self.context_identity
            .as_ref()
            .is_some_and(|bound| bound.same_owner(identity))
    }
    /// Guest descriptor base accepted by all three source helpers.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Copies the current four-word observation without cloning the mutable owner.
    pub const fn snapshot(&self) -> SpuAllocatorSnapshot {
        self.state
    }

    /// Executes `4C6A0`, returning the original `min` result in `v0`.
    pub fn initialize_4c6a0(
        &mut self,
        descriptor: u32,
        min: u32,
        max: u32,
    ) -> Result<u32, SpuAllocatorError> {
        self.initialize_4c6a0_observed(descriptor, min, max, |_| {})
    }

    /// Executes `4C6A0` and reports each completed store in original order.
    pub fn initialize_4c6a0_observed(
        &mut self,
        descriptor: u32,
        min: u32,
        max: u32,
        mut observe: impl FnMut(SpuAllocatorStore),
    ) -> Result<u32, SpuAllocatorError> {
        self.check_descriptor(descriptor)?;
        self.state.min = min;
        observe(self.store(0x0004_C6A0, 0, min));
        self.state.max = max;
        observe(self.store(0x0004_C6A8, 4, max));
        self.state.cursor = min;
        observe(self.store(0x0004_C6B0, 8, min));
        self.state.limit = max;
        observe(self.store(0x0004_C6B8, 0x0C, max));
        Ok(min)
    }

    /// Executes `4C6BC`; zero is the original exhaustion result, not a typed service failure.
    pub fn allocate_4c6bc(
        &mut self,
        descriptor: u32,
        bytes: u32,
    ) -> Result<u32, SpuAllocatorError> {
        self.allocate_4c6bc_observed(descriptor, bytes, |_| {})
    }

    /// Executes `4C6BC` and reports its successful cursor store, including a zero old cursor.
    pub fn allocate_4c6bc_observed(
        &mut self,
        descriptor: u32,
        bytes: u32,
        mut observe: impl FnMut(SpuAllocatorStore),
    ) -> Result<u32, SpuAllocatorError> {
        self.check_descriptor(descriptor)?;
        let aligned = bytes.wrapping_add(0x3F) & !0x3F;
        let old_cursor = self.state.cursor;
        let candidate = old_cursor.wrapping_add(aligned);
        if self.state.limit < candidate {
            return Ok(0);
        }
        self.state.cursor = candidate;
        observe(self.store(0x0004_C6E4, 8, candidate));
        Ok(old_cursor)
    }

    /// Executes the void rollback helper `4C6F0`.
    pub fn rollback_4c6f0(
        &mut self,
        descriptor: u32,
        requested: u32,
    ) -> Result<(), SpuAllocatorError> {
        self.rollback_4c6f0_observed(descriptor, requested, |_| {})
    }

    /// Executes `4C6F0` and reports its sole store only when all three unsigned gates pass.
    pub fn rollback_4c6f0_observed(
        &mut self,
        descriptor: u32,
        requested: u32,
        mut observe: impl FnMut(SpuAllocatorStore),
    ) -> Result<(), SpuAllocatorError> {
        self.check_descriptor(descriptor)?;
        if requested < self.state.min
            || self.state.limit < requested
            || self.state.cursor <= requested
        {
            return Ok(());
        }
        self.state.cursor = requested;
        observe(self.store(0x0004_C72C, 8, requested));
        Ok(())
    }

    /// Executes `4C738` with the ten source words copied from `0x7D928`.
    ///
    /// The candidate limit is stored before comparing it with the cursor. An overlapping
    /// reservation restores the maximum limit and returns table entry zero. The table is not
    /// inferred from a reference snapshot; the caller supplies its source-resource words.
    pub fn reserve_4c738_observed(
        &mut self,
        descriptor: u32,
        selector: u32,
        table: &[u32; 10],
        mut observe: impl FnMut(SpuAllocatorStore),
    ) -> Result<u32, SpuAllocatorError> {
        self.check_descriptor(descriptor)?;
        let offset = selector.wrapping_shl(2);
        let index = usize::try_from(offset / 4)
            .ok()
            .and_then(|index| table.get(index))
            .copied()
            .ok_or(SpuAllocatorError::ReservationTableOffset { selector, offset })?;
        self.state.limit = self.state.max.wrapping_sub(index);
        observe(self.store(0x4C7A4, 0xC, self.state.limit));
        if self.state.limit < self.state.cursor {
            self.state.limit = self.state.max;
            observe(self.store(0x4C7BC, 0xC, self.state.limit));
            // Array length is part of this API's type; first() keeps the checked-access rule.
            return table
                .first()
                .copied()
                .ok_or(SpuAllocatorError::ReservationTableOffset {
                    selector: 0,
                    offset: 0,
                });
        }
        Ok(index)
    }

    fn check_descriptor(&self, descriptor: u32) -> Result<(), SpuAllocatorError> {
        if descriptor != self.guest_base {
            return Err(SpuAllocatorError::ForeignDescriptor {
                expected: self.guest_base,
                actual: descriptor,
            });
        }
        Ok(())
    }

    fn store(&self, pc: u32, offset: u32, value: u32) -> SpuAllocatorStore {
        SpuAllocatorStore {
            pc,
            address: self.guest_base.wrapping_add(offset),
            width: 4,
            value,
        }
    }
}

impl crate::sound_stream_init::StreamSpuAllocator for SpuAllocator {
    type Error = SpuAllocatorError;

    fn allocate_4c6bc(&mut self, descriptor: u32, bytes: u32) -> Result<u32, Self::Error> {
        Self::allocate_4c6bc(self, descriptor, bytes)
    }
}
