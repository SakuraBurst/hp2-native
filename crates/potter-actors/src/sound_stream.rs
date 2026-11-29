//! Reached parameter-command and command-2 stream effects through the first hardware boundary.
//!
//! [`SoundStream`] extends [`VoicePool`] with the record, node and global fields consumed by
//! `fn_0004E06C`, `fn_0004E3F8`, `fn_0004E354`, `fn_0004E5AC` and their reached node writers. Native handles
//! replace guest record, node and sample-data pointers. The two caller delay-slot stores are
//! explicit: command word `+4` receives record `+3B` before volume processing and record `+24`
//! before pitch processing. Helper return values are not substituted for those stores.
//!
//! The component performs allocation, record/node writes and `fn_0004DBC0`, then returns the
//! existing typed voice boundaries. It does not emit audio, complete a record, schedule command 4
//! or advance a clock. Allocation exhaustion returns the original requeue/failure frontier with
//! all preceding writes intact.

use std::fmt;

use crate::sound_init::SelectedSample;
use crate::sound_voice::{
    AllocationTransition, SpuStatusRequest, StreamStartTransition, VoiceBoundary, VoiceError,
    VoiceNodeId, VoicePool, VoiceRecordId,
};

/// Native identifier of sample data owned by the resource layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub struct SampleDataId(usize);

impl SampleDataId {
    /// Creates an identifier to be interpreted by the resource owner, not as a guest address.
    pub const fn new(index: usize) -> Self {
        Self(index)
    }

    /// Returns the native resource identifier.
    pub const fn index(self) -> usize {
        self.0
    }
}

/// Typed value written to voice-node word `+0x34` by `fn_0004DD2C`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopTarget {
    /// The original non-loop sentinel `0x1000`, selected by record halfword `+0x40 == 1`.
    NonLoop,
    /// The selected sample's data handle, used by the reached loop path.
    Sample(SampleDataId),
}

/// Sample fields consumed by command 2 after native SPSX selection and construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamSample {
    /// Signed descriptor halfword `+0x06`, used by the volume helper.
    pub volume: i16,
    /// Descriptor halfword `+0x08`; bit `0x8` selects the reached volume/record branches.
    pub flags_08: u16,
    /// Constructed descriptor halfword `+0x0C` written to node `+0x4E`.
    pub flags_0c: u16,
    /// Constructed descriptor halfword `+0x0E` written to node `+0x50`.
    pub flags_0e: u16,
    /// Native replacement for the relocated sample-data pointer at descriptor `+0x10`.
    pub data: SampleDataId,
}

impl StreamSample {
    /// Constructs command-2 inputs from the already proven SPSX descriptor transformations.
    pub fn from_selected(data: SampleDataId, sample: SelectedSample) -> Self {
        Self {
            volume: (sample.raw.pitch_flags >> 16) as u16 as i16,
            flags_08: sample.raw.word_08 as u16,
            flags_0c: sample.flags_0c,
            flags_0e: sample.flags_0e,
            data,
        }
    }
}

/// Driver words read by the reached command-2 path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamDriver {
    /// Driver word `+0x4C`; zero selects the descriptor-dependent volume path.
    pub mode_4c: u32,
    /// Driver word `+0x58`, used as the allocation-failure requeue delay.
    pub minimum_delay: u32,
    /// Driver word `+0x5C`, the first signed volume multiplier.
    pub volume_scale: u32,
}

/// Global/context words read or written by the reached stream path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamContext {
    /// Context word `+0x2C`, updated by `fn_0004DDB0`.
    pub mask_2c: u32,
    /// Context word `+0x80`; zero suppresses `fn_0004DDB0`.
    pub stream_ready_80: u32,
    /// Global word `+0x90`; bit `0x4` selects descriptor-dependent volume shifts.
    pub flags_90: u32,
    /// Global word `+0xA4`; values other than two enable signed-halfword absolute values.
    pub mode_a4: u32,
    /// Global word `+0xBC`; zero enables the command-10 signed-halfword ramp when record flag
    /// `0x40` was already set before that invocation.
    pub balance_control_bc: u32,
    /// Global word `+0xC0`, the second volume multiplier on the non-descriptor-scaled path.
    pub volume_scale_c0: u32,
}

/// Record fields consumed or written by reached command 2.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRecord {
    /// Checked handle of the corresponding [`VoicePool`] record.
    pub id: VoiceRecordId,
    /// Record word `+0x1C`.
    pub flags: u32,
    /// Record word `+0x20`, the pitch multiplier.
    pub pitch: u32,
    /// Record word `+0x24`, preserved through the caller delay slot before pitch processing.
    pub rate_divisor: u32,
    /// Record word `+0x28`, the left volume multiplier.
    pub volume_left: u32,
    /// Record word `+0x2C`, the right volume multiplier.
    pub volume_right: u32,
    /// Record word `+0x30`, the left balance multiplier.
    pub balance_left: u32,
    /// Record word `+0x34`, the right balance multiplier.
    pub balance_right: u32,
    /// Record byte `+0x3A`.
    pub state: u8,
    /// Record byte `+0x3B`, copied to command `+4` by the caller delay slot.
    pub volume_select: u8,
    /// Record byte `+0x3E`; it must equal the voice record's constructed channel count.
    pub channel_count: u8,
    /// Record byte `+0x3F`, incremented with byte wrapping on every allocation failure.
    pub retry: u8,
    /// Record halfword `+0x40`; one selects the non-loop sentinel and zero suppresses command 4.
    pub schedule_mode: u16,
    /// Record halfword `+0x42`, passed to `fn_0004DDB0`.
    pub stream_flag: u16,
    /// Selected sample at record `+0x44`, if constructed.
    pub sample: Option<StreamSample>,
}

/// Voice-node fields consumed or written by reached stream helpers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamNode {
    /// Checked handle of the corresponding [`VoicePool`] node.
    pub id: VoiceNodeId,
    /// Node word `+0x18`, the original changed-field mask.
    pub flags_18: u32,
    /// Node halfword `+0x1C`, the current left volume.
    pub volume_left: u16,
    /// Node halfword `+0x1E`, the current right volume.
    pub volume_right: u16,
    /// Node halfword `+0x28`, the current converted pitch.
    pub pitch: u16,
    /// Typed replacement for sample-data word `+0x30`.
    pub sample_data: SampleDataId,
    /// Typed replacement for loop/sample word `+0x34`.
    pub loop_target: LoopTarget,
    /// Node halfword `+0x4E`.
    pub flags_4e: u16,
    /// Node halfword `+0x50`.
    pub flags_50: u16,
}

/// Ordered native effects performed by one command-2 invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamOperation {
    /// One allocator call, including its failure writes when no node is returned.
    Allocate(AllocationTransition),
    /// Record byte `+0x3A` became two at `0x0004E130`.
    RecordState {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous byte value.
        previous: u8,
    },
    /// Caller store at `0x0004E144` or `0x0004E158`.
    CommandValue {
        /// New command word `+0x4` value.
        value: u32,
    },
    /// Record byte `+0x3B` was written by `fn_0004E3F8`.
    VolumeSelect {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous byte value.
        previous: u8,
        /// Written byte value.
        value: u8,
    },
    /// Node left-volume write and flag update from `fn_0004DC5C`.
    NodeVolumeLeft {
        /// Changed node.
        node: VoiceNodeId,
        /// Written halfword.
        value: u16,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Node right-volume write and flag update from `fn_0004DC5C`.
    NodeVolumeRight {
        /// Changed node.
        node: VoiceNodeId,
        /// Written halfword.
        value: u16,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Record word `+0x24` write from `fn_0004E354`.
    RateDivisor {
        /// Changed record.
        record: VoiceRecordId,
        /// Written value from command `+4`.
        value: u32,
    },
    /// Record word `+0x30` write at `0x0004E5D0`.
    BalanceLeft {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous word.
        previous: u32,
        /// Written command `+4` word.
        value: u32,
    },
    /// Record word `+0x34` write in the branch delay slot at `0x0004E5E4`.
    BalanceRight {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous word.
        previous: u32,
        /// Written command `+8` word.
        value: u32,
    },
    /// Node pitch write and flag update from `fn_0004DCB4`.
    NodePitch {
        /// Changed node.
        node: VoiceNodeId,
        /// Input to `fn_0004DCB4` after low32 multiplication and logical SRL 12.
        source: u32,
        /// Written low halfword of the converted pitch.
        value: u16,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Record flags write at `0x0004E194..0x0004E198` or `0x0004E830..0x0004E83C`.
    RecordFlags {
        /// Changed record.
        record: VoiceRecordId,
        /// Previous flags.
        previous: u32,
        /// Flags after the original OR.
        value: u32,
    },
    /// Node loop-target write from `fn_0004DD2C`.
    NodeLoopTarget {
        /// Changed node.
        node: VoiceNodeId,
        /// Written typed value.
        value: LoopTarget,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Node sample-data write from `fn_0004DCFC`.
    NodeSampleData {
        /// Changed node.
        node: VoiceNodeId,
        /// Written typed value.
        value: SampleDataId,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Node `+0x4E` write from `fn_0004DD5C`.
    NodeFlags4e {
        /// Changed node.
        node: VoiceNodeId,
        /// Written halfword.
        value: u16,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Node `+0x50` write from `fn_0004DD5C`.
    NodeFlags50 {
        /// Changed node.
        node: VoiceNodeId,
        /// Written halfword.
        value: u16,
        /// Node flags after the OR.
        flags_18: u32,
    },
    /// Context `+0x2C` write from `fn_0004DDB0`.
    ContextMask2c {
        /// Previous mask.
        previous: u32,
        /// Written mask.
        value: u32,
    },
    /// Actual `fn_0004DBC0` state transition through the existing voice API.
    Start(StreamStartTransition),
    /// Allocation-failure retry byte write at `0x0004E104`.
    Retry {
        /// Changed record.
        record: VoiceRecordId,
        /// Written retry value.
        value: u8,
    },
}

/// Normal result after all reached stream writers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command2Started {
    /// Started record.
    pub record: VoiceRecordId,
    /// Actual stream-start transitions in record-channel order.
    pub started: Vec<StreamStartTransition>,
    /// Existing typed hardware boundaries after all starts, in record-channel order.
    pub hardware: Vec<VoiceBoundary>,
}

/// Result of one reached command-2 invocation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command2Outcome {
    /// Record flag `0x10` suppressed every operation.
    Suppressed,
    /// Allocation failed with old retry below four; the caller must requeue the same command.
    Retry {
        /// Record whose allocation failed.
        record: VoiceRecordId,
        /// Retry byte after the original increment.
        retry: u8,
        /// Driver `+0x58` delay; no queue insertion is performed by this component.
        delay: u32,
    },
    /// Allocation failed with old retry at least four; `fn_0004DF84` is the next real consumer.
    RecordCompletionRequired {
        /// Record requiring the unported completion path.
        record: VoiceRecordId,
    },
    /// All reached stream writes completed; the original command-4 tail is the next pure-code consumer.
    Started(Command2Started),
}

/// Checked stream-component failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundStreamError {
    /// The underlying checked voice operation failed.
    Voice(VoiceError),
    /// Two stream records claim the same native handle.
    DuplicateRecord(VoiceRecordId),
    /// Two stream nodes claim the same native handle.
    DuplicateNode(VoiceNodeId),
    /// A stream record has no corresponding metadata in this component.
    UnknownRecord(VoiceRecordId),
    /// A voice node has no explicit stream-field state.
    MissingNodeState(VoiceNodeId),
    /// Record and voice-pool channel counts disagree.
    ChannelCountMismatch {
        /// Mismatched record.
        record: VoiceRecordId,
        /// Stream metadata count.
        stream: u8,
        /// Voice-pool storage count.
        voice: usize,
    },
    /// Record state differs between the two views before execution.
    RecordStateMismatch {
        /// Mismatched record.
        record: VoiceRecordId,
        /// Stream metadata state.
        stream: u8,
        /// Voice-pool state.
        voice: u8,
    },
    /// Node changed-field flags differ between the two views before execution.
    NodeFlagsMismatch {
        /// Mismatched node.
        node: VoiceNodeId,
        /// Stream metadata flags.
        stream: u32,
        /// Voice-pool flags.
        voice: u32,
    },
    /// A reached path dereferences a sample that was not constructed.
    MissingSample {
        /// Record being processed.
        record: VoiceRecordId,
        /// Channel at which the missing sample was required.
        channel: u8,
    },
}

impl fmt::Display for SoundStreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Voice(error) => error.fmt(f),
            Self::DuplicateRecord(record) => {
                write!(f, "duplicate stream record {}", record.index())
            }
            Self::DuplicateNode(node) => write!(f, "duplicate stream node {}", node.index()),
            Self::UnknownRecord(record) => write!(f, "unknown stream record {}", record.index()),
            Self::MissingNodeState(node) => {
                write!(f, "missing stream state for voice node {}", node.index())
            }
            Self::ChannelCountMismatch {
                record,
                stream,
                voice,
            } => write!(
                f,
                "record {} stream channel count {stream} differs from voice count {voice}",
                record.index()
            ),
            Self::RecordStateMismatch {
                record,
                stream,
                voice,
            } => write!(
                f,
                "record {} stream state {stream} differs from voice state {voice}",
                record.index()
            ),
            Self::NodeFlagsMismatch {
                node,
                stream,
                voice,
            } => write!(
                f,
                "node {} stream flags {stream:#x} differ from voice flags {voice:#x}",
                node.index()
            ),
            Self::MissingSample { record, channel } => write!(
                f,
                "record {} channel {channel} requires a constructed sample",
                record.index()
            ),
        }
    }
}

impl std::error::Error for SoundStreamError {}

impl From<VoiceError> for SoundStreamError {
    fn from(error: VoiceError) -> Self {
        Self::Voice(error)
    }
}

/// Native command-2 state layered on the existing checked voice pool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundStream {
    pool: VoicePool,
    driver: StreamDriver,
    context: StreamContext,
    records: Vec<StreamRecord>,
    nodes: Vec<StreamNode>,
    operations: Vec<StreamOperation>,
}

impl SoundStream {
    /// Connects explicit stream fields to an existing native voice pool.
    ///
    /// Every voice node must have explicit stream-field state because the original hardware/node
    /// initialization of those fields is outside this component. No checkpoint bytes are read.
    pub fn new(
        pool: VoicePool,
        driver: StreamDriver,
        context: StreamContext,
        records: Vec<StreamRecord>,
        nodes: Vec<StreamNode>,
    ) -> Result<Self, SoundStreamError> {
        for (index, record) in records.iter().enumerate() {
            if records
                .iter()
                .take(index)
                .any(|previous| previous.id == record.id)
            {
                return Err(SoundStreamError::DuplicateRecord(record.id));
            }
            let voice = pool.record(record.id)?;
            if voice.channels().len() != usize::from(record.channel_count) {
                return Err(SoundStreamError::ChannelCountMismatch {
                    record: record.id,
                    stream: record.channel_count,
                    voice: voice.channels().len(),
                });
            }
            if voice.state() != record.state {
                return Err(SoundStreamError::RecordStateMismatch {
                    record: record.id,
                    stream: record.state,
                    voice: voice.state(),
                });
            }
        }
        for (index, node) in nodes.iter().enumerate() {
            if nodes
                .iter()
                .take(index)
                .any(|previous| previous.id == node.id)
            {
                return Err(SoundStreamError::DuplicateNode(node.id));
            }
            let voice = pool.node(node.id)?;
            if voice.flags_18() != node.flags_18 {
                return Err(SoundStreamError::NodeFlagsMismatch {
                    node: node.id,
                    stream: node.flags_18,
                    voice: voice.flags_18(),
                });
            }
        }
        for node in pool
            .available()
            .iter()
            .chain(pool.recyclable())
            .chain(pool.active())
        {
            if !nodes.iter().any(|candidate| candidate.id == *node) {
                return Err(SoundStreamError::MissingNodeState(*node));
            }
        }
        Ok(Self {
            pool,
            driver,
            context,
            records,
            nodes,
            operations: Vec::new(),
        })
    }

    /// Returns the underlying voice pool for inspection.
    pub const fn pool(&self) -> &VoicePool {
        &self.pool
    }

    pub(crate) fn pool_mut(&mut self) -> &mut VoicePool {
        &mut self.pool
    }

    /// Returns stream metadata by checked record handle.
    pub fn record(&self, record: VoiceRecordId) -> Result<&StreamRecord, SoundStreamError> {
        self.records
            .iter()
            .find(|current| current.id == record)
            .ok_or(SoundStreamError::UnknownRecord(record))
    }

    /// Returns mutable stream metadata by checked record handle.
    pub fn record_mut(
        &mut self,
        record: VoiceRecordId,
    ) -> Result<&mut StreamRecord, SoundStreamError> {
        self.records
            .iter_mut()
            .find(|current| current.id == record)
            .ok_or(SoundStreamError::UnknownRecord(record))
    }

    /// Returns stream fields by checked node handle.
    pub fn node(&self, node: VoiceNodeId) -> Result<&StreamNode, SoundStreamError> {
        self.nodes
            .iter()
            .find(|current| current.id == node)
            .ok_or(SoundStreamError::MissingNodeState(node))
    }

    /// Returns mutable stream fields by checked node handle.
    pub fn node_mut(&mut self, node: VoiceNodeId) -> Result<&mut StreamNode, SoundStreamError> {
        self.nodes
            .iter_mut()
            .find(|current| current.id == node)
            .ok_or(SoundStreamError::MissingNodeState(node))
    }

    /// Returns driver fields.
    pub const fn driver(&self) -> &StreamDriver {
        &self.driver
    }

    /// Returns mutable driver fields for explicit external initialization.
    pub fn driver_mut(&mut self) -> &mut StreamDriver {
        &mut self.driver
    }

    /// Returns global/context fields.
    pub const fn context(&self) -> &StreamContext {
        &self.context
    }

    /// Returns mutable global/context fields for explicit external initialization.
    pub fn context_mut(&mut self) -> &mut StreamContext {
        &mut self.context
    }

    /// Returns ordered effects of the latest invocation, including a prefix before an error.
    pub fn operations(&self) -> &[StreamOperation] {
        &self.operations
    }

    /// Executes the original `4E354` handler selected by jump-table entry 8.
    pub fn execute_command8(
        &mut self,
        record: VoiceRecordId,
        value_04: u32,
    ) -> Result<(), SoundStreamError> {
        self.operations.clear();
        self.apply_pitch(record, value_04)
    }

    /// Executes the original `4E3F8` handler selected by jump-table entry 9.
    pub fn execute_command9(
        &mut self,
        record: VoiceRecordId,
        value_04: u32,
    ) -> Result<(), SoundStreamError> {
        self.operations.clear();
        self.apply_volume(record, value_04)
    }

    /// Executes the original `4E5AC` handler selected by jump-table entry 10.
    pub fn execute_command10(
        &mut self,
        record: VoiceRecordId,
        value_04: u32,
        value_08: u32,
    ) -> Result<(), SoundStreamError> {
        self.execute_command10_prefix(record, value_04)?;
        self.execute_command10_tail(record, value_08)
    }

    /// Executes the store at `4E5D0`, before command `+8` is read at `4E5D4`.
    pub(crate) fn execute_command10_prefix(
        &mut self,
        record: VoiceRecordId,
        value_04: u32,
    ) -> Result<(), SoundStreamError> {
        self.operations.clear();
        let previous = self.record(record)?.balance_left;
        self.record_mut(record)?.balance_left = value_04;
        self.operations.push(StreamOperation::BalanceLeft {
            record,
            previous,
            value: value_04,
        });
        Ok(())
    }

    /// Continues command 10 after its `+8` payload has been read.
    pub(crate) fn execute_command10_tail(
        &mut self,
        record: VoiceRecordId,
        value_08: u32,
    ) -> Result<(), SoundStreamError> {
        self.apply_balance(record, value_08)
    }

    /// Executes reached command 2 through stream start and returns explicit consumers.
    ///
    /// The `command` models word `+4`; both caller delay-slot stores update it in original order.
    /// Exhaustion is an outcome rather than an error so earlier allocator effects cannot roll back.
    pub fn execute_command2(
        &mut self,
        record: VoiceRecordId,
        command: &mut u32,
    ) -> Result<Command2Outcome, SoundStreamError> {
        self.operations.clear();
        let (flags, state, channel_count) = {
            let current = self.record(record)?;
            (current.flags, current.state, current.channel_count)
        };
        if flags & 0x10 != 0 {
            return Ok(Command2Outcome::Suppressed);
        }
        if state == 0 {
            for channel in 0..channel_count {
                let command_byte = self.pool.record(record)?.command_byte();
                let allocation = self.pool.allocate(record, channel, command_byte)?;
                self.operations.push(StreamOperation::Allocate(allocation));
                if allocation.allocated() {
                    continue;
                }
                let retry = self.record(record)?.retry;
                // The SB at 4E104 is the branch delay slot: it also runs on the terminal path.
                let value = retry.wrapping_add(1);
                self.record_mut(record)?.retry = value;
                self.operations
                    .push(StreamOperation::Retry { record, value });
                if retry < 4 {
                    return Ok(Command2Outcome::Retry {
                        record,
                        retry: value,
                        delay: self.driver.minimum_delay,
                    });
                }
                return Ok(Command2Outcome::RecordCompletionRequired { record });
            }
            self.record_mut(record)?.state = 2;
            self.pool.set_record_state(record, 2)?;
            self.operations.push(StreamOperation::RecordState {
                record,
                previous: 0,
            });
        }

        *command = u32::from(self.record(record)?.volume_select);
        self.operations
            .push(StreamOperation::CommandValue { value: *command });
        self.apply_volume(record, *command)?;

        *command = self.record(record)?.rate_divisor;
        self.operations
            .push(StreamOperation::CommandValue { value: *command });
        self.apply_pitch(record, *command)?;

        let channels = self.pool.record(record)?.channels().to_vec();
        let mut started = Vec::new();
        for (channel, node) in channels.iter().copied().enumerate() {
            let channel = u8::try_from(channel).map_err(|_| {
                SoundStreamError::Voice(VoiceError::InvalidChannel {
                    record,
                    channel: u8::MAX,
                    channel_count,
                })
            })?;
            let sample = self
                .record(record)?
                .sample
                .ok_or(SoundStreamError::MissingSample { record, channel })?;
            if sample.flags_08 & 8 != 0 {
                let previous = self.record(record)?.flags;
                let value = previous | 0x100;
                self.record_mut(record)?.flags = value;
                self.operations.push(StreamOperation::RecordFlags {
                    record,
                    previous,
                    value,
                });
            }
            let Some(node) = node else {
                continue;
            };
            let schedule_mode = self.record(record)?.schedule_mode;
            let target = if schedule_mode == 1 {
                LoopTarget::NonLoop
            } else {
                LoopTarget::Sample(sample.data)
            };
            self.update_loop_target(node, target)?;
            self.update_sample_data(node, sample.data)?;
            self.update_stream_flags(node, sample.flags_0c, sample.flags_0e)?;
            self.update_mask_2c(node, self.record(record)?.stream_flag)?;
            let transition = self.pool.start_stream(record, channel)?;
            self.operations.push(StreamOperation::Start(transition));
            started.push(transition);
        }
        let mut hardware = Vec::new();
        for (channel, node) in channels.iter().enumerate() {
            if node.is_some() {
                let channel = u8::try_from(channel).map_err(|_| {
                    SoundStreamError::Voice(VoiceError::InvalidChannel {
                        record,
                        channel: u8::MAX,
                        channel_count,
                    })
                })?;
                hardware.push(self.pool.next_boundary(record, channel)?);
            }
        }
        Ok(Command2Outcome::Started(Command2Started {
            record,
            started,
            hardware,
        }))
    }

    /// Delegates the next existing typed voice boundary.
    pub fn next_boundary(
        &self,
        record: VoiceRecordId,
        channel: u8,
    ) -> Result<VoiceBoundary, SoundStreamError> {
        Ok(self.pool.next_boundary(record, channel)?)
    }

    /// Completes only the explicit context-`+0x24` hardware operation.
    pub fn complete_mask24(&mut self, mask: u32) -> Result<(), SoundStreamError> {
        Ok(self.pool.complete_mask24(mask)?)
    }

    /// Writes only an explicit, current SPU-status result through the epoch-checked voice API.
    pub fn complete_spu_status(
        &mut self,
        request: SpuStatusRequest,
        status: i16,
    ) -> Result<(), SoundStreamError> {
        Ok(self.pool.complete_spu_status(request, status)?)
    }

    /// Recycles one channel through the existing voice API without clearing node `+0x10` directly.
    pub fn release_channel(
        &mut self,
        record: VoiceRecordId,
        channel: u8,
    ) -> Result<(), SoundStreamError> {
        self.pool.release_channel(record, channel)?;
        Ok(())
    }

    fn apply_volume(
        &mut self,
        record: VoiceRecordId,
        command: u32,
    ) -> Result<(), SoundStreamError> {
        let selector = command as u8;
        let previous = self.record(record)?.volume_select;
        self.record_mut(record)?.volume_select = selector;
        self.operations.push(StreamOperation::VolumeSelect {
            record,
            previous,
            value: selector,
        });
        // The SB at 4E420 executes before the zero-state branch returns.
        if self.record(record)?.state == 0 {
            return Ok(());
        }
        let channels = self.pool.record(record)?.channels().to_vec();
        for (channel, node) in channels.iter().copied().enumerate() {
            let driver_base = mult_low(self.driver.volume_scale, u32::from(selector)) >> 7;
            let mut base = driver_base;
            let mut descriptor_loop_flag = false;
            if self.driver.mode_4c == 0 {
                let sample =
                    self.record(record)?
                        .sample
                        .ok_or(SoundStreamError::MissingSample {
                            record,
                            channel: channel as u8,
                        })?;
                let descriptor_product = mult_low(sample.volume as i32 as u32, driver_base);
                descriptor_loop_flag = sample.flags_08 & 8 != 0;
                // The SRA at 4E48C is unconditional, including the branch to 4E49C.
                base = arithmetic_shift(descriptor_product, 7);
                if self.context.flags_90 & 4 != 0 && !descriptor_loop_flag {
                    base = arithmetic_shift(descriptor_product, 8);
                }
            }
            // Both non-loop paths fall through 4E49C to the global-C0 multiplication.
            if !descriptor_loop_flag {
                base = arithmetic_shift(mult_low(base, self.context.volume_scale_c0), 12);
            }
            let record_state = self.record(record)?.clone();
            let left_base = arithmetic_shift(mult_low(base, record_state.volume_left), 7);
            let left = mult_low(record_state.balance_left, left_base) as u16;
            let right_base = arithmetic_shift(mult_low(base, record_state.volume_right), 7);
            let right = mult_low(record_state.balance_right, right_base) as u16;
            let (mut left, mut right) = if self.context.mode_a4 == 2 {
                (left, right)
            } else {
                (halfword_abs(left), halfword_abs(right))
            };
            if record_state.channel_count >= 2 {
                if channel == 0 {
                    right = 0;
                } else {
                    left = 0;
                }
            }
            if let Some(node) = node {
                self.update_volume(node, left, right)?;
            }
        }
        Ok(())
    }

    fn apply_pitch(&mut self, record: VoiceRecordId, command: u32) -> Result<(), SoundStreamError> {
        self.record_mut(record)?.rate_divisor = command;
        self.operations.push(StreamOperation::RateDivisor {
            record,
            value: command,
        });
        // The SW at 4E380 is the flag-2 branch delay slot, not part of the skipped loop.
        if self.record(record)?.flags & 2 != 0 {
            return Ok(());
        }
        if self.record(record)?.state == 0 || self.record(record)?.channel_count == 0 {
            return Ok(());
        }
        let channels = self.pool.record(record)?.channels().to_vec();
        for node in channels.into_iter().flatten() {
            let current = self.record(record)?;
            let product = mult_low(current.rate_divisor, current.pitch);
            let pitch = product >> 12;
            self.update_pitch(node, pitch)?;
        }
        Ok(())
    }

    fn apply_balance(&mut self, record: VoiceRecordId, right: u32) -> Result<(), SoundStreamError> {
        let previous_right = self.record(record)?.balance_right;
        self.record_mut(record)?.balance_right = right;
        // The second SW at 4E5E4 executes before the zero-state branch returns.
        self.operations.push(StreamOperation::BalanceRight {
            record,
            previous: previous_right,
            value: right,
        });
        if self.record(record)?.state == 0 {
            return Ok(());
        }
        let channels = self.pool.record(record)?.channels().to_vec();
        for (channel, node) in channels.iter().copied().enumerate() {
            let selector = self.record(record)?.volume_select;
            let driver_base = mult_low(self.driver.volume_scale, u32::from(selector)) >> 7;
            let mut base = driver_base;
            let mut descriptor_loop_flag = false;
            if self.driver.mode_4c == 0 {
                let sample =
                    self.record(record)?
                        .sample
                        .ok_or(SoundStreamError::MissingSample {
                            record,
                            channel: channel as u8,
                        })?;
                let descriptor_product = mult_low(sample.volume as i32 as u32, driver_base);
                descriptor_loop_flag = sample.flags_08 & 8 != 0;
                base = arithmetic_shift(descriptor_product, 7);
                if self.context.flags_90 & 4 != 0 && !descriptor_loop_flag {
                    base = arithmetic_shift(descriptor_product, 8);
                }
            }
            if !descriptor_loop_flag {
                base = arithmetic_shift(mult_low(base, self.context.volume_scale_c0), 12);
            }
            let record_state = self.record(record)?.clone();
            let left_base = arithmetic_shift(mult_low(base, record_state.volume_left), 7);
            let mut left = mult_low(record_state.balance_left, left_base) as u16;
            let right_base = arithmetic_shift(mult_low(base, record_state.volume_right), 7);
            let mut right = mult_low(record_state.balance_right, right_base) as u16;
            if self.context.mode_a4 != 2 {
                left = halfword_abs(left);
                right = halfword_abs(right);
            }
            if self.context.balance_control_bc == 0
                && record_state.flags & 0x40 != 0
                && let Some(node) = node
            {
                left = ramp_halfword(self.node(node)?.volume_left, left);
                right = ramp_halfword(self.node(node)?.volume_right, right);
            }
            if record_state.channel_count >= 2 {
                if channel == 0 {
                    right = 0;
                } else {
                    left = 0;
                }
            }
            if let Some(node) = node {
                self.update_volume(node, left, right)?;
            }
        }
        let previous = self.record(record)?.flags;
        let value = previous | 0x40;
        self.record_mut(record)?.flags = value;
        self.operations.push(StreamOperation::RecordFlags {
            record,
            previous,
            value,
        });
        Ok(())
    }

    fn update_volume(
        &mut self,
        node: VoiceNodeId,
        left: u16,
        right: u16,
    ) -> Result<(), SoundStreamError> {
        if (self.node(node)?.volume_left as i16) != (left as i16) {
            let target = self.node_mut(node)?;
            target.volume_left = left;
            target.flags_18 |= 1;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeVolumeLeft {
                node,
                value: left,
                flags_18,
            });
        }
        if (self.node(node)?.volume_right as i16) != (right as i16) {
            let target = self.node_mut(node)?;
            target.volume_right = right;
            target.flags_18 |= 2;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeVolumeRight {
                node,
                value: right,
                flags_18,
            });
        }
        Ok(())
    }

    fn update_pitch(&mut self, node: VoiceNodeId, pitch: u32) -> Result<(), SoundStreamError> {
        let shifted = pitch.wrapping_shl(12);
        let product = u64::from(shifted) * u64::from(0xBE37_C63Bu32);
        let converted = ((product >> 32) as u32) >> 15;
        let value = converted as u16;
        if i32::from(self.node(node)?.pitch) != i32::from(value as i16) {
            let target = self.node_mut(node)?;
            target.pitch = value;
            target.flags_18 |= 0x10;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodePitch {
                node,
                source: pitch,
                value,
                flags_18,
            });
        }
        Ok(())
    }

    fn update_loop_target(
        &mut self,
        node: VoiceNodeId,
        value: LoopTarget,
    ) -> Result<(), SoundStreamError> {
        if self.node(node)?.loop_target != value {
            let target = self.node_mut(node)?;
            target.loop_target = value;
            target.flags_18 |= 0x1_0000;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeLoopTarget {
                node,
                value,
                flags_18,
            });
        }
        Ok(())
    }

    fn update_sample_data(
        &mut self,
        node: VoiceNodeId,
        value: SampleDataId,
    ) -> Result<(), SoundStreamError> {
        if self.node(node)?.sample_data != value {
            let target = self.node_mut(node)?;
            target.sample_data = value;
            target.flags_18 |= 0x80;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeSampleData {
                node,
                value,
                flags_18,
            });
        }
        Ok(())
    }

    fn update_stream_flags(
        &mut self,
        node: VoiceNodeId,
        flags_4e: u16,
        flags_50: u16,
    ) -> Result<(), SoundStreamError> {
        if self.node(node)?.flags_4e != flags_4e {
            let target = self.node_mut(node)?;
            target.flags_4e = flags_4e;
            target.flags_18 |= 0x2_0000;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeFlags4e {
                node,
                value: flags_4e,
                flags_18,
            });
        }
        if self.node(node)?.flags_50 != flags_50 {
            let target = self.node_mut(node)?;
            target.flags_50 = flags_50;
            target.flags_18 |= 0x4_0000;
            let flags_18 = target.flags_18;
            self.pool.set_node_flags_18(node, flags_18)?;
            self.operations.push(StreamOperation::NodeFlags50 {
                node,
                value: flags_50,
                flags_18,
            });
        }
        Ok(())
    }

    fn update_mask_2c(
        &mut self,
        node: VoiceNodeId,
        stream_flag: u16,
    ) -> Result<(), SoundStreamError> {
        if self.context.stream_ready_80 == 0 {
            return Ok(());
        }
        let voice_bit = self.pool.node(node)?.voice_bit();
        let previous = self.context.mask_2c;
        let value = if stream_flag != 0 {
            if previous & voice_bit != 0 {
                return Ok(());
            }
            previous | 0x8000_0000 | voice_bit
        } else {
            if previous & voice_bit == 0 {
                return Ok(());
            }
            (previous & !voice_bit) | 0x8000_0000
        };
        self.context.mask_2c = value;
        self.operations
            .push(StreamOperation::ContextMask2c { previous, value });
        Ok(())
    }
}

fn mult_low(a: u32, b: u32) -> u32 {
    (a as i32).wrapping_mul(b as i32) as u32
}

fn arithmetic_shift(value: u32, shift: u32) -> u32 {
    ((value as i32) >> shift) as u32
}

fn ramp_halfword(current: u16, target: u16) -> u16 {
    let current = i32::from(current as i16);
    let target_signed = i32::from(target as i16);
    if target_signed < current {
        if target_signed + 0x100 < current {
            (current - 0x100) as u16
        } else {
            target
        }
    } else if current < target_signed && current < target_signed - 0x100 {
        (current + 0x100) as u16
    } else {
        target
    }
}

fn halfword_abs(value: u16) -> u16 {
    let signed = i32::from(value as i16);
    if signed < 0 {
        signed.wrapping_neg() as u16
    } else {
        value
    }
}
