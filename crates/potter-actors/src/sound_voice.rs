//! Native voice-node construction, allocation and recycling for the reached sound driver.
//!
//! [`VoicePool`] ports the portable ownership part of `fn_0004D5C0`, the allocator
//! `fn_0004DA5C`, and record-channel recycling from `fn_0004DB1C`. Native indices replace guest
//! pointers. The constructor does not invent a value for node word `+0x10`, which the original
//! leaves unwritten until a later consumer. Hardware and streaming operations are explicit
//! boundaries: this module neither emits audio nor schedules record completion.

use std::fmt;

/// Voice count supplied by `fn_00052324` to the reached Burrow initialization path.
pub const BURROW_VOICE_COUNT: u32 = 24;
/// Size of one original voice node.
pub const VOICE_NODE_BYTES: usize = 0x54;
/// Node word `+0x10` written by allocation at `0x0004DAE0..0x0004DAE4`.
pub const STREAM_PENDING: i32 = -1;

/// Errors of the checked native voice component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VoiceError {
    /// More than 32 nodes would alias the original 32-bit voice mask.
    InvalidVoiceCount(u32),
    /// A record handle is outside native record storage.
    InvalidRecord(VoiceRecordId),
    /// A node handle is outside native node storage.
    InvalidNode(VoiceNodeId),
    /// A channel is outside the record's constructed channel array.
    InvalidChannel {
        /// Record being accessed.
        record: VoiceRecordId,
        /// Requested channel index.
        channel: u8,
        /// Constructed number of channels.
        channel_count: u8,
    },
    /// The record channel has no allocated node.
    MissingChannelNode {
        /// Record being accessed.
        record: VoiceRecordId,
        /// Channel being accessed.
        channel: u8,
    },
    /// A node is owned by a different record, or has no owner.
    WrongOwnership {
        /// Node being accessed.
        node: VoiceNodeId,
        /// Record supplied by the caller.
        expected: VoiceRecordId,
        /// Owner stored at node `+0x08`.
        actual: Option<VoiceRecordId>,
    },
    /// A hardware result arrived for a node outside the active list.
    NodeNotActive(VoiceNodeId),
    /// A hardware result does not match the currently required request.
    UnexpectedRequest(VoiceNodeId),
    /// A context-mask completion does not match the current nonzero mask.
    UnexpectedMask24(u32),
    /// Native-only status request epochs cannot advance without aliasing an older request.
    RequestEpochExhausted(VoiceNodeId),
    /// Host vector storage could not be reserved.
    Allocation,
}

impl fmt::Display for VoiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            Self::InvalidVoiceCount(count) => write!(f, "invalid voice count {count}"),
            Self::InvalidRecord(record) => write!(f, "invalid voice record {}", record.index()),
            Self::InvalidNode(node) => write!(f, "invalid voice node {}", node.index()),
            Self::InvalidChannel {
                record,
                channel,
                channel_count,
            } => write!(
                f,
                "channel {channel} is outside record {} with {channel_count} channels",
                record.index()
            ),
            Self::MissingChannelNode { record, channel } => write!(
                f,
                "record {} channel {channel} has no voice node",
                record.index()
            ),
            Self::WrongOwnership {
                node,
                expected,
                actual,
            } => write!(
                f,
                "voice node {} belongs to {:?}, not record {}",
                node.index(),
                actual.map(VoiceRecordId::index),
                expected.index()
            ),
            Self::NodeNotActive(node) => {
                write!(f, "voice node {} is not active", node.index())
            }
            Self::UnexpectedRequest(node) => {
                write!(
                    f,
                    "voice node {} has no matching SPU status request",
                    node.index()
                )
            }
            Self::UnexpectedMask24(mask) => {
                write!(f, "SPU mask {mask:#x} is not the current context mask")
            }
            Self::RequestEpochExhausted(node) => {
                write!(f, "voice request epoch exhausted at node {}", node.index())
            }
            Self::Allocation => write!(f, "voice allocation failed"),
        }
    }
}

impl std::error::Error for VoiceError {}

/// Checked native record index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceRecordId(usize);

impl VoiceRecordId {
    /// Creates a handle for a receiving [`VoicePool`] to validate.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native vector index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Checked native voice-node index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VoiceNodeId(usize);

impl VoiceNodeId {
    /// Creates a handle for a receiving [`VoicePool`] to validate.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native vector index.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Explicit record inputs before `fn_0004DA5C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceRecordInit {
    /// Number of record channel links at `record+0x10`.
    pub channel_count: u8,
    /// Record byte `+0x3A`; allocation clears it even on failure.
    pub state: u8,
    /// Record byte `+0x3C`; allocation replaces it with the command argument.
    pub command_byte: u8,
}

/// Native record fields touched by the ported voice paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceRecord {
    state: u8,
    command_byte: u8,
    channels: Vec<Option<VoiceNodeId>>,
}

impl VoiceRecord {
    /// Record byte `+0x3A`.
    pub const fn state(&self) -> u8 {
        self.state
    }

    /// Record byte `+0x3C`.
    pub const fn command_byte(&self) -> u8 {
        self.command_byte
    }

    /// Channel links in original index order.
    pub fn channels(&self) -> &[Option<VoiceNodeId>] {
        &self.channels
    }
}

/// One native node constructed by the portable part of `fn_0004D5C0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceNode {
    owner: Option<VoiceRecordId>,
    index: u32,
    voice_bit: u32,
    hardware_word: Option<i32>,
    flags_18: u32,
    request_epoch: u64,
}

impl VoiceNode {
    /// Owner record stored at node `+0x08`; recycling deliberately preserves it.
    pub const fn owner(&self) -> Option<VoiceRecordId> {
        self.owner
    }

    /// Original node index at `+0x0C`.
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Original node voice bit at `+0x14`.
    pub const fn voice_bit(&self) -> u32 {
        self.voice_bit
    }

    /// Sign-extended node word `+0x10`, or `None` while construction has not written it.
    pub const fn hardware_word(&self) -> Option<i32> {
        self.hardware_word
    }

    /// Node word `+0x18` after the constructor's hardware-init call boundary.
    pub const fn flags_18(&self) -> u32 {
        self.flags_18
    }

    /// Native status-request epoch invalidated by node reuse and stream restart.
    pub const fn request_epoch(&self) -> u64 {
        self.request_epoch
    }
}

/// Result of `fn_0004DA5C`, including the writes made on exhaustion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationTransition {
    /// Record passed to the allocator.
    pub record: VoiceRecordId,
    /// Channel passed to the allocator.
    pub channel: u8,
    /// Command byte stored at record `+0x3C`.
    pub command_byte: u8,
    /// Record state before the unconditional clear.
    pub previous_state: u8,
    /// Selected node, or `None` when both source lists were empty.
    pub node: Option<VoiceNodeId>,
    /// Context mask `+0x20` before a possible OR.
    pub previous_mask_20: u32,
    /// Context mask `+0x20` after allocation or failure.
    pub mask_20: u32,
}

impl AllocationTransition {
    /// Original Boolean return value.
    pub const fn allocated(self) -> bool {
        self.node.is_some()
    }
}

/// Result of recycling one record channel through `fn_0004DB1C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecycleTransition {
    /// Node removed from the active list.
    pub node: VoiceNodeId,
    /// Context mask `+0x20` before clearing the node bit.
    pub previous_mask_20: u32,
    /// Context mask `+0x20` after clearing the node bit.
    pub mask_20: u32,
}

/// Result of the portable state writes in `fn_0004DBC0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamStartTransition {
    /// Node whose word `+0x10` became one.
    pub node: VoiceNodeId,
    /// Context mask `+0x24` before the OR.
    pub previous_mask_24: u32,
    /// Context mask `+0x24` after the OR.
    pub mask_24: u32,
    /// Context mask `+0x28` after its conditional bit clear.
    pub mask_28: u32,
}

/// A typed SPU status-read request corresponding to `fn_0004DE24`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpuStatusRequest {
    /// Record that currently owns the node.
    pub record: VoiceRecordId,
    /// Active node passed to the original helper.
    pub node: VoiceNodeId,
    /// Original node index passed to the hardware status helper.
    pub voice: u32,
    /// Native-only epoch invalidated by node reuse, stream restart or a completed status request.
    /// This is not an original guest field and does not affect simulated voice state.
    pub request_epoch: u64,
}

/// First consumer that cannot be completed from pure voice-list state alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VoiceBoundary {
    /// The allocated node is still `-1`; command 2 must run stream effects before `fn_0004DBC0`.
    StreamEffects {
        /// Newly allocated node.
        node: VoiceNodeId,
    },
    /// `fn_0004D8AC` must finish its context-`+0x24` hardware/mask path before polling this node.
    SpuMask24 {
        /// Node suppressed by the current mask.
        node: VoiceNodeId,
        /// Nonzero context mask passed to the external operation.
        mask_24: u32,
    },
    /// `fn_0004D8AC` reaches `fn_0004DE24` and then writes its signed 16-bit result to node `+0x10`.
    SpuStatus(SpuStatusRequest),
}

/// Native voice nodes, record links and the three original ownership lists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoicePool {
    nodes: Vec<VoiceNode>,
    available: Vec<VoiceNodeId>,
    recyclable: Vec<VoiceNodeId>,
    active: Vec<VoiceNodeId>,
    mask_20: u32,
    mask_24: u32,
    mask_28: u32,
    records: Vec<VoiceRecord>,
}

impl VoicePool {
    /// Constructs the Burrow pool with the source-backed count of 24.
    pub fn burrow() -> Result<Self, VoiceError> {
        Self::new(BURROW_VOICE_COUNT)
    }

    /// Constructs nodes and list ownership from `fn_0004D5C0`.
    ///
    /// Head insertion makes the highest native index the first available node. Context words
    /// `+0x20/+0x24/+0x28` start at zero. Node `+0x10` remains explicitly unwritten. The original
    /// SPU/global constructor calls are outside this pure state constructor and are not treated as
    /// completed audio initialization.
    pub fn new(voice_count: u32) -> Result<Self, VoiceError> {
        if voice_count > 32 {
            return Err(VoiceError::InvalidVoiceCount(voice_count));
        }
        let count = usize::try_from(voice_count).map_err(|_| VoiceError::Allocation)?;
        let mut nodes = Vec::new();
        nodes
            .try_reserve(count)
            .map_err(|_| VoiceError::Allocation)?;
        let mut available = Vec::new();
        available
            .try_reserve(count)
            .map_err(|_| VoiceError::Allocation)?;
        let mut recyclable = Vec::new();
        recyclable
            .try_reserve(count)
            .map_err(|_| VoiceError::Allocation)?;
        let mut active = Vec::new();
        active
            .try_reserve(count)
            .map_err(|_| VoiceError::Allocation)?;
        for index in 0..voice_count {
            let id = VoiceNodeId(nodes.len());
            nodes.push(VoiceNode {
                owner: None,
                index,
                voice_bit: 1u32.wrapping_shl(index),
                hardware_word: None,
                flags_18: 0,
                request_epoch: 0,
            });
            available.insert(0, id);
        }
        Ok(Self {
            nodes,
            available,
            recyclable,
            active,
            mask_20: 0,
            mask_24: 0,
            mask_28: 0,
            records: Vec::new(),
        })
    }

    /// Adds a record with explicit pre-allocation state and channel storage.
    pub fn add_record(&mut self, init: VoiceRecordInit) -> Result<VoiceRecordId, VoiceError> {
        self.records
            .try_reserve(1)
            .map_err(|_| VoiceError::Allocation)?;
        let mut channels = Vec::new();
        channels
            .try_reserve(usize::from(init.channel_count))
            .map_err(|_| VoiceError::Allocation)?;
        channels.resize(usize::from(init.channel_count), None);
        let id = VoiceRecordId(self.records.len());
        self.records.push(VoiceRecord {
            state: init.state,
            command_byte: init.command_byte,
            channels,
        });
        Ok(id)
    }

    /// Returns a record by checked native handle.
    pub fn record(&self, record: VoiceRecordId) -> Result<&VoiceRecord, VoiceError> {
        self.records
            .get(record.index())
            .ok_or(VoiceError::InvalidRecord(record))
    }

    /// Returns a node by checked native handle.
    pub fn node(&self, node: VoiceNodeId) -> Result<&VoiceNode, VoiceError> {
        self.nodes
            .get(node.index())
            .ok_or(VoiceError::InvalidNode(node))
    }

    pub(crate) fn set_record_state(
        &mut self,
        record: VoiceRecordId,
        state: u8,
    ) -> Result<(), VoiceError> {
        let target = self
            .records
            .get_mut(record.index())
            .ok_or(VoiceError::InvalidRecord(record))?;
        target.state = state;
        Ok(())
    }

    pub(crate) fn set_node_flags_18(
        &mut self,
        node: VoiceNodeId,
        flags_18: u32,
    ) -> Result<(), VoiceError> {
        let target = self
            .nodes
            .get_mut(node.index())
            .ok_or(VoiceError::InvalidNode(node))?;
        target.flags_18 = flags_18;
        Ok(())
    }

    /// Available-list order at context `+0x08`; index zero is the head.
    pub fn available(&self) -> &[VoiceNodeId] {
        &self.available
    }

    /// Recyclable-list order at context `+0x10`; index zero is the head.
    pub fn recyclable(&self) -> &[VoiceNodeId] {
        &self.recyclable
    }

    /// Active-list order at context `+0x18`; index zero is the head.
    pub fn active(&self) -> &[VoiceNodeId] {
        &self.active
    }

    /// Context voice mask `+0x20`.
    pub const fn mask_20(&self) -> u32 {
        self.mask_20
    }

    /// Context mask `+0x24` used by `fn_0004DBC0`/`fn_0004D8AC`.
    pub const fn mask_24(&self) -> u32 {
        self.mask_24
    }

    /// Context mask `+0x28` used by `fn_0004DBC0`.
    pub const fn mask_28(&self) -> u32 {
        self.mask_28
    }

    pub(crate) fn set_mask_24(&mut self, mask: u32) {
        self.mask_24 = mask;
    }

    pub(crate) fn set_mask_28(&mut self, mask: u32) {
        self.mask_28 = mask;
    }

    pub(crate) fn restore_recyclable_to_available(&mut self) {
        self.available.extend(self.recyclable.drain(..).rev());
    }

    /// Allocates the available head, falling back to the recyclable head, as `fn_0004DA5C` does.
    ///
    /// Record command/state/channel writes happen before source-list selection. Consequently an
    /// exhausted call still clears the record state and channel and returns `false`; there is no
    /// atomic rollback. Success head-inserts the node into the active list, stores ownership and
    /// the record link, writes `-1` to node `+0x10`, and ORs its bit into context `+0x20`.
    pub fn allocate(
        &mut self,
        record: VoiceRecordId,
        channel: u8,
        command_byte: u8,
    ) -> Result<AllocationTransition, VoiceError> {
        self.channel_index(record, channel)?;
        let previous_state = self.record(record)?.state;
        let previous_mask_20 = self.mask_20;
        {
            let target = self.record_mut(record)?;
            target.command_byte = command_byte;
            target.state = 0;
        }
        self.set_channel(record, channel, None)?;

        let (node, from_available) = if let Some(node) = self.available.first().copied() {
            (Some(node), true)
        } else if let Some(node) = self.recyclable.first().copied() {
            (Some(node), false)
        } else {
            (None, false)
        };
        let Some(node) = node else {
            return Ok(AllocationTransition {
                record,
                channel,
                command_byte,
                previous_state,
                node: None,
                previous_mask_20,
                mask_20: self.mask_20,
            });
        };
        let request_epoch = self.next_request_epoch(node)?;
        if from_available {
            self.available.remove(0);
        } else {
            self.recyclable.remove(0);
        }
        self.active.insert(0, node);
        let voice_bit = self.node(node)?.voice_bit;
        {
            let target = self.node_mut(node)?;
            target.owner = Some(record);
            target.hardware_word = Some(STREAM_PENDING);
            target.request_epoch = request_epoch;
        }
        self.set_channel(record, channel, Some(node))?;
        self.mask_20 |= voice_bit;
        Ok(AllocationTransition {
            record,
            channel,
            command_byte,
            previous_state,
            node: Some(node),
            previous_mask_20,
            mask_20: self.mask_20,
        })
    }

    /// Recycles one allocated record channel through the `fn_0004DB1C` list transition.
    ///
    /// The node owner and hardware word are intentionally not cleared by this original path.
    pub fn release_channel(
        &mut self,
        record: VoiceRecordId,
        channel: u8,
    ) -> Result<RecycleTransition, VoiceError> {
        let node = self.channel_node(record, channel)?;
        self.check_owner(record, node)?;
        let active_index = self
            .active
            .iter()
            .position(|candidate| *candidate == node)
            .ok_or(VoiceError::NodeNotActive(node))?;
        let request_epoch = self.next_request_epoch(node)?;
        let previous_mask_20 = self.mask_20;
        self.mask_20 &= !self.node(node)?.voice_bit;
        self.node_mut(node)?.request_epoch = request_epoch;
        self.active.remove(active_index);
        self.recyclable.insert(0, node);
        self.set_channel(record, channel, None)?;
        Ok(RecycleTransition {
            node,
            previous_mask_20,
            mask_20: self.mask_20,
        })
    }

    /// Applies the pure record/node part of `fn_0004DBC0` after earlier stream effects.
    ///
    /// The caller must first perform the reached `fn_0004E3F8`, `fn_0004E354`, pitch and streaming
    /// operations. This method is not a substitute for them: it only ports the proven node word,
    /// context-`+0x28` conditional clear and context-`+0x24` OR.
    pub fn start_stream(
        &mut self,
        record: VoiceRecordId,
        channel: u8,
    ) -> Result<StreamStartTransition, VoiceError> {
        let node = self.channel_node(record, channel)?;
        self.check_owner(record, node)?;
        let request_epoch = self.next_request_epoch(node)?;
        let previous_mask_24 = self.mask_24;
        let voice_bit = self.node(node)?.voice_bit;
        let target = self.node_mut(node)?;
        target.hardware_word = Some(1);
        target.request_epoch = request_epoch;
        self.mask_28 &= !voice_bit;
        self.mask_24 |= voice_bit;
        Ok(StreamStartTransition {
            node,
            previous_mask_24,
            mask_24: self.mask_24,
            mask_28: self.mask_28,
        })
    }

    /// Classifies the next required streaming/SPU consumer for an allocated channel.
    pub fn next_boundary(
        &self,
        record: VoiceRecordId,
        channel: u8,
    ) -> Result<VoiceBoundary, VoiceError> {
        let node = self.channel_node(record, channel)?;
        self.check_owner(record, node)?;
        let current = self.node(node)?;
        if current.hardware_word == Some(STREAM_PENDING) {
            return Ok(VoiceBoundary::StreamEffects { node });
        }
        if self.mask_24 & current.voice_bit != 0 {
            return Ok(VoiceBoundary::SpuMask24 {
                node,
                mask_24: self.mask_24,
            });
        }
        Ok(VoiceBoundary::SpuStatus(SpuStatusRequest {
            record,
            node,
            voice: current.index,
            request_epoch: current.request_epoch,
        }))
    }

    /// Completes the context-`+0x24` external operation at `0x0004D9C8..0x0004D9E0`.
    ///
    /// This only clears the mask after the caller has performed the corresponding hardware call.
    pub fn complete_mask24(&mut self, mask_24: u32) -> Result<(), VoiceError> {
        if mask_24 == 0 || mask_24 != self.mask_24 {
            return Err(VoiceError::UnexpectedMask24(mask_24));
        }
        self.mask_24 = 0;
        Ok(())
    }

    /// Writes an explicit signed SPU status result as `fn_0004D8AC` does at `0x0004D944..0x0004D94C`.
    ///
    /// The request must still be current. No command-4 completion or record-state transition is
    /// inferred from a zero result; that remains the already separate command driver's decision.
    pub fn complete_spu_status(
        &mut self,
        request: SpuStatusRequest,
        status: i16,
    ) -> Result<(), VoiceError> {
        self.node(request.node)?;
        self.check_owner(request.record, request.node)?;
        if !self.active.contains(&request.node) {
            return Err(VoiceError::NodeNotActive(request.node));
        }
        if self.next_boundary(
            request.record,
            self.channel_for_node(request.record, request.node)?,
        ) != Ok(VoiceBoundary::SpuStatus(request))
        {
            return Err(VoiceError::UnexpectedRequest(request.node));
        }
        let request_epoch = self.next_request_epoch(request.node)?;
        let target = self.node_mut(request.node)?;
        target.hardware_word = Some(i32::from(status));
        target.request_epoch = request_epoch;
        Ok(())
    }

    fn next_request_epoch(&self, node: VoiceNodeId) -> Result<u64, VoiceError> {
        self.node(node)?
            .request_epoch
            .checked_add(1)
            .ok_or(VoiceError::RequestEpochExhausted(node))
    }

    fn channel_node(&self, record: VoiceRecordId, channel: u8) -> Result<VoiceNodeId, VoiceError> {
        let index = self.channel_index(record, channel)?;
        self.record(record)?
            .channels
            .get(index)
            .copied()
            .flatten()
            .ok_or(VoiceError::MissingChannelNode { record, channel })
    }

    fn set_channel(
        &mut self,
        record: VoiceRecordId,
        channel: u8,
        value: Option<VoiceNodeId>,
    ) -> Result<(), VoiceError> {
        let index = self.channel_index(record, channel)?;
        let target = self.record_mut(record)?;
        let channel_count = u8::try_from(target.channels.len()).unwrap_or(u8::MAX);
        let link = target
            .channels
            .get_mut(index)
            .ok_or(VoiceError::InvalidChannel {
                record,
                channel,
                channel_count,
            })?;
        *link = value;
        Ok(())
    }

    fn channel_index(&self, record: VoiceRecordId, channel: u8) -> Result<usize, VoiceError> {
        let current = self.record(record)?;
        let count =
            u8::try_from(current.channels.len()).map_err(|_| VoiceError::InvalidChannel {
                record,
                channel,
                channel_count: u8::MAX,
            })?;
        if channel >= count {
            return Err(VoiceError::InvalidChannel {
                record,
                channel,
                channel_count: count,
            });
        }
        Ok(usize::from(channel))
    }

    fn channel_for_node(&self, record: VoiceRecordId, node: VoiceNodeId) -> Result<u8, VoiceError> {
        let current = self.record(record)?;
        let index = current
            .channels
            .iter()
            .position(|candidate| *candidate == Some(node))
            .ok_or(VoiceError::WrongOwnership {
                node,
                expected: record,
                actual: self.node(node)?.owner,
            })?;
        u8::try_from(index).map_err(|_| VoiceError::InvalidChannel {
            record,
            channel: u8::MAX,
            channel_count: u8::MAX,
        })
    }

    fn check_owner(&self, record: VoiceRecordId, node: VoiceNodeId) -> Result<(), VoiceError> {
        self.record(record)?;
        let actual = self.node(node)?.owner;
        if actual != Some(record) {
            return Err(VoiceError::WrongOwnership {
                node,
                expected: record,
                actual,
            });
        }
        Ok(())
    }

    fn record_mut(&mut self, record: VoiceRecordId) -> Result<&mut VoiceRecord, VoiceError> {
        self.records
            .get_mut(record.index())
            .ok_or(VoiceError::InvalidRecord(record))
    }

    fn node_mut(&mut self, node: VoiceNodeId) -> Result<&mut VoiceNode, VoiceError> {
        self.nodes
            .get_mut(node.index())
            .ok_or(VoiceError::InvalidNode(node))
    }
}
