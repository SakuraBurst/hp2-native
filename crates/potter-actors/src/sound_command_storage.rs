//! Raw bounded command-pool storage for `4D310`, `4D418`, `4D394` and `4D4F8`.
//!
//! One move-only queue owns the actual 28-byte header and 28-byte command nodes. Guest addresses
//! identify only these explicit allocations. Payload bytes retain independent validity, including
//! residual high halfwords and foreign record pointers. This is not guest RAM or a CPU emulator.

use std::fmt;

/// Size of the queue header and of each command node.
pub const COMMAND_NODE_BYTES: u32 = 0x1C;
/// Size of the copied command payload.
pub const COMMAND_PAYLOAD_BYTES: usize = 16;

/// A byte-valid 16-byte pending, current or copied command payload.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct RawPayload([Option<u8>; COMMAND_PAYLOAD_BYTES]);

impl RawPayload {
    /// Creates a payload with no established bytes.
    pub const fn unknown() -> Self {
        Self([None; COMMAND_PAYLOAD_BYTES])
    }

    /// Creates a payload from explicit reaching bytes without filling unknown neighbors.
    pub const fn from_bytes(bytes: [Option<u8>; COMMAND_PAYLOAD_BYTES]) -> Self {
        Self(bytes)
    }

    /// Returns independently valid bytes.
    pub const fn bytes(&self) -> &[Option<u8>; COMMAND_PAYLOAD_BYTES] {
        &self.0
    }

    /// Reads a complete aligned little-endian word.
    pub fn word(&self, pc: u32, offset: u32) -> Result<u32, CommandStorageError> {
        read_bytes(&self.0, pc, offset, offset, 4)
    }

    /// Reads a complete aligned little-endian halfword.
    pub fn half(&self, pc: u32, offset: u32) -> Result<u16, CommandStorageError> {
        let value = read_bytes(&self.0, pc, offset, offset, 2)?;
        u16::try_from(value).map_err(|_| CommandStorageError::InvalidOffset {
            pc,
            address: offset,
            width: 2,
        })
    }

    /// Stores 1, 2 or 4 bytes without changing any neighbor.
    pub fn store_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<PayloadStore, CommandStorageError> {
        let store = write_bytes(&mut self.0, pc, offset, offset, width, value)?;
        Ok(PayloadStore {
            pc: store.pc,
            offset,
            width: store.width,
            before: store.before,
            after: store.after,
        })
    }
}

/// One completed payload store with independently valid previous bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PayloadStore {
    /// Original storing instruction.
    pub pc: u32,
    /// Byte offset inside the 16-byte payload.
    pub offset: u32,
    /// Store width in bytes.
    pub width: u8,
    /// Previous bytes, or `None` where validity was not established.
    pub before: [Option<u8>; 4],
    /// Resulting bytes in little-endian order; `None` is unknown validity or an unused slot.
    pub after: [Option<u8>; 4],
}

/// One completed queue-header or command-node store.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// Original storing instruction, including delay slots.
    pub pc: u32,
    /// Wrapping diagnostic guest address within an owned allocation.
    pub address: u32,
    /// Store width in bytes.
    pub width: u8,
    /// Previous bytes, or `None` where validity was not established.
    pub before: [Option<u8>; 4],
    /// Resulting bytes in little-endian order; `None` is unknown validity or an unused slot.
    pub after: [Option<u8>; 4],
}

/// First checked failure or an original non-terminating boundary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandStorageError {
    /// An address required by the reached source operation is null.
    NullAddress {
        /// Source access.
        pc: u32,
        /// Rejected address.
        address: u32,
    },
    /// An address is not aligned to its access width.
    UnalignedAddress {
        /// Source access.
        pc: u32,
        /// Rejected address.
        address: u32,
        /// Access width.
        width: u8,
    },
    /// An address is outside the header and all owned nodes.
    ForeignAddress {
        /// Source access.
        pc: u32,
        /// Rejected address.
        address: u32,
    },
    /// A link does not identify the exact base of an owned node.
    ForeignLink {
        /// Source access requiring the node.
        pc: u32,
        /// Rejected link.
        address: u32,
    },
    /// A raw payload offset or width is outside its established shape.
    InvalidOffset {
        /// Source access.
        pc: u32,
        /// Rejected byte offset or diagnostic address.
        address: u32,
        /// Access width.
        width: u8,
    },
    /// A source read needs bytes that have no reaching writer.
    MissingBytes {
        /// Source read.
        pc: u32,
        /// Actual read address.
        address: u32,
        /// Access width.
        width: u8,
        /// Available and missing bytes in access order.
        bytes: [Option<u8>; 4],
    },
    /// A positive constructor count exceeds the supplied allocation.
    CountExceedsAllocation {
        /// Raw constructor count.
        count: u32,
        /// Number of supplied nodes.
        capacity: usize,
    },
    /// Two supplied allocation ranges overlap.
    OverlappingAllocation {
        /// First base.
        first: u32,
        /// Second base.
        second: u32,
    },
    /// An external payload aliases queue-owned bytes and cannot be borrowed independently.
    ExternalPayloadAlias {
        /// Source access requiring the external payload.
        pc: u32,
        /// External payload base rejected before the operation.
        address: u32,
    },
    /// A bounded traversal detected a cycle rather than looping forever.
    ListCycle {
        /// Source traversal.
        pc: u32,
    },
    /// An index is outside owned node storage.
    InvalidNode {
        /// Rejected native index.
        index: usize,
    },
    /// The original code would loop without a defined finite result.
    NonTerminating {
        /// Original loop instruction.
        pc: u32,
    },
    /// Host vector storage could not be reserved.
    HostAllocation,
}

impl fmt::Display for CommandStorageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NullAddress { pc, address } => {
                write!(f, "null command-storage address {address:#x} at {pc:#x}")
            }
            Self::UnalignedAddress { pc, address, width } => write!(
                f,
                "unaligned command-storage address {address:#x} for width {width} at {pc:#x}"
            ),
            Self::ForeignAddress { pc, address } => {
                write!(f, "foreign command-storage address {address:#x} at {pc:#x}")
            }
            Self::ForeignLink { pc, address } => {
                write!(f, "foreign command-node link {address:#x} at {pc:#x}")
            }
            Self::InvalidOffset { pc, address, width } => write!(
                f,
                "invalid command-payload offset {address:#x} for width {width} at {pc:#x}"
            ),
            Self::MissingBytes {
                pc,
                address,
                width,
                bytes,
            } => write!(
                f,
                "missing command-storage bytes {bytes:?} at {address:#x}, width {width}, pc {pc:#x}"
            ),
            Self::CountExceedsAllocation { count, capacity } => write!(
                f,
                "command count {count:#x} exceeds supplied allocation of {capacity} nodes"
            ),
            Self::OverlappingAllocation { first, second } => write!(
                f,
                "overlapping command allocations at {first:#x} and {second:#x}"
            ),
            Self::ExternalPayloadAlias { pc, address } => write!(
                f,
                "external command payload {address:#x} aliases queue storage at {pc:#x}"
            ),
            Self::ListCycle { pc } => write!(f, "cyclic command list at {pc:#x}"),
            Self::InvalidNode { index } => write!(f, "invalid command-node index {index}"),
            Self::NonTerminating { pc } => {
                write!(
                    f,
                    "original command-storage loop does not terminate at {pc:#x}"
                )
            }
            Self::HostAllocation => write!(f, "host command-node allocation failed"),
        }
    }
}

impl std::error::Error for CommandStorageError {}

/// One owned command node with its actual base and independently valid bytes.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CommandNode {
    guest_base: u32,
    bytes: [Option<u8>; COMMAND_NODE_BYTES as usize],
}

impl CommandNode {
    /// Creates an entirely unknown node at a checked nonnull aligned base.
    pub fn unknown(guest_base: u32) -> Result<Self, CommandStorageError> {
        Self::from_bytes(guest_base, [None; COMMAND_NODE_BYTES as usize])
    }

    /// Creates a node from explicit reaching bytes.
    pub fn from_bytes(
        guest_base: u32,
        bytes: [Option<u8>; COMMAND_NODE_BYTES as usize],
    ) -> Result<Self, CommandStorageError> {
        validate_base(0x0004_D338, guest_base, 4)?;
        checked_end(0x0004_D338, guest_base, u64::from(COMMAND_NODE_BYTES))?;
        Ok(Self { guest_base, bytes })
    }

    /// Actual base used by list links and diagnostics.
    pub const fn guest_base(&self) -> u32 {
        self.guest_base
    }

    /// Independently valid node bytes, including links, delay and payload.
    pub const fn bytes(&self) -> &[Option<u8>; COMMAND_NODE_BYTES as usize] {
        &self.bytes
    }

    /// Reads one complete aligned node word.
    pub fn word(&self, pc: u32, offset: u32) -> Result<u32, CommandStorageError> {
        let address = self.guest_base.wrapping_add(offset);
        read_bytes(&self.bytes, pc, address, offset, 4)
    }
}

/// Explicit allocation inputs of `4D310`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueConstructionInput {
    /// Actual queue-header allocation base (`a0`).
    pub header_address: u32,
    /// Actual command-node allocation base (`a1`).
    pub nodes_address: u32,
    /// Number of `0x1C`-byte nodes available at `nodes_address`.
    pub node_capacity: usize,
    /// Raw signed-compared constructor count (`a2`).
    pub count: u32,
}

/// Constructor failure retaining ownership of every completed store.
#[derive(Debug)]
pub struct QueueFailure {
    /// First checked failure.
    pub error: CommandStorageError,
    /// Partial queue after source execution began, or `None` for entry validation failure.
    pub queue: Option<CommandQueue>,
}

/// Result of `4D418`, keeping old-link and full-pool returns distinct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InsertOutcome {
    /// A free node was copied and inserted; this is the old `*a1` returned by `4D280`.
    Inserted {
        /// Old insertion link; zero is a valid successful value.
        old_insertion_link: u32,
    },
    /// The free list was empty. No payload or list mutation occurred.
    Full {
        /// Explicit value inherited in `v0` at entry to `4D418`.
        inherited_v0: u32,
    },
}

/// Completed `4D4F8` traversal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoveOutcome {
    /// Number of matching raw record pointers unlinked and freed.
    pub removed: usize,
}

/// Move-only owner of the actual queue header and bounded command nodes.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CommandQueue {
    header_address: u32,
    header: [Option<u8>; COMMAND_NODE_BYTES as usize],
    nodes: Vec<CommandNode>,
}

impl CommandQueue {
    /// Executes `4D310` against explicit allocation addresses and count.
    pub fn new(
        input: QueueConstructionInput,
        observe: &mut dyn FnMut(Store),
    ) -> Result<Self, QueueFailure> {
        let queue = match Self::allocate_unknown(input) {
            Ok(queue) => queue,
            Err(error) => {
                return Err(QueueFailure { error, queue: None });
            }
        };
        let mut queue = queue;
        let result = queue.construct_4d310(input.count, observe);
        match result {
            Ok(()) => Ok(queue),
            Err(error) => Err(QueueFailure {
                error,
                queue: Some(queue),
            }),
        }
    }

    /// Takes ownership of explicit reaching bytes without presuming valid list links.
    pub fn from_raw_parts(
        header_address: u32,
        header: [Option<u8>; COMMAND_NODE_BYTES as usize],
        nodes: Vec<CommandNode>,
    ) -> Result<Self, CommandStorageError> {
        validate_allocation(header_address, &nodes)?;
        Ok(Self {
            header_address,
            header,
            nodes,
        })
    }

    /// Actual header allocation base.
    pub const fn header_address(&self) -> u32 {
        self.header_address
    }

    /// Independently valid header bytes.
    pub const fn header_bytes(&self) -> &[Option<u8>; COMMAND_NODE_BYTES as usize] {
        &self.header
    }

    /// Owned nodes in native allocation order.
    pub fn nodes(&self) -> &[CommandNode] {
        &self.nodes
    }

    /// Reads one complete aligned header word.
    pub fn header_word(&self, pc: u32, offset: u32) -> Result<u32, CommandStorageError> {
        read_bytes(
            &self.header,
            pc,
            self.header_address.wrapping_add(offset),
            offset,
            4,
        )
    }

    /// Reads one complete aligned node word by bounded native index.
    pub fn node_word(
        &self,
        index: usize,
        pc: u32,
        offset: u32,
    ) -> Result<u32, CommandStorageError> {
        let node = self
            .nodes
            .get(index)
            .ok_or(CommandStorageError::InvalidNode { index })?;
        node.word(pc, offset)
    }

    fn allocate_unknown(input: QueueConstructionInput) -> Result<Self, CommandStorageError> {
        let positive = (input.count as i32) > 0;
        if positive && u64::from(input.count) > input.node_capacity as u64 {
            return Err(CommandStorageError::CountExceedsAllocation {
                count: input.count,
                capacity: input.node_capacity,
            });
        }
        if input.node_capacity > 0 {
            validate_base(0x0004_D280, input.nodes_address, 4)?;
            let bytes = u64::try_from(input.node_capacity)
                .ok()
                .and_then(|count| count.checked_mul(u64::from(COMMAND_NODE_BYTES)))
                .ok_or(CommandStorageError::HostAllocation)?;
            checked_end(0x0004_D280, input.nodes_address, bytes)?;
        }
        let mut nodes = Vec::new();
        nodes
            .try_reserve_exact(input.node_capacity)
            .map_err(|_| CommandStorageError::HostAllocation)?;
        for index in 0..input.node_capacity {
            let offset = u32::try_from(index)
                .ok()
                .and_then(|index| index.checked_mul(COMMAND_NODE_BYTES))
                .ok_or(CommandStorageError::HostAllocation)?;
            let address = input.nodes_address.checked_add(offset).ok_or(
                CommandStorageError::ForeignAddress {
                    pc: 0x0004_D280,
                    address: input.nodes_address.wrapping_add(offset),
                },
            )?;
            nodes.push(CommandNode::unknown(address)?);
        }
        Self::from_raw_parts(
            input.header_address,
            [None; COMMAND_NODE_BYTES as usize],
            nodes,
        )
    }

    fn construct_4d310(
        &mut self,
        count: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        for (pc, offset) in [
            (0x0004_D338, 4),
            (0x0004_D33C, 0),
            (0x0004_D340, 0x0C),
            (0x0004_D344, 8),
            (0x0004_D348, 0x14),
            (0x0004_D34C, 0x10),
        ] {
            self.write_header(pc, offset, 0, observe)?;
        }
        self.write_header(0x0004_D354, 0x18, count, observe)?;
        if (count as i32) <= 0 {
            return Ok(());
        }
        for index in 0..(count as usize) {
            self.insert_4d280(index, self.header_address, observe)?;
        }
        Ok(())
    }

    /// Executes `4D418` with an external pending payload and explicit entry `v0`.
    pub fn insert(
        &mut self,
        source: &RawPayload,
        source_address: u32,
        delay: u32,
        entry_v0: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<InsertOutcome, CommandStorageError> {
        let free_address = self.read_header(0x0004_D438, 0)?;
        if free_address == 0 {
            return Ok(InsertOutcome::Full {
                inherited_v0: entry_v0,
            });
        }
        self.validate_external_payload(0x0004_D2EC, source_address)?;
        let free = self.node_index(0x0004_D448, free_address)?;
        self.unlink_4d2a8(free, observe)?;
        self.copy_from_payload(free, source, source_address, observe)?;

        let mut link_owner = self.header_address.wrapping_add(8);
        let mut remaining = delay;
        let mut steps = 0usize;
        loop {
            steps = steps
                .checked_add(1)
                .ok_or(CommandStorageError::ListCycle { pc: 0x0004_D468 })?;
            if steps > self.nodes.len() {
                return Err(CommandStorageError::ListCycle { pc: 0x0004_D468 });
            }
            let current = self.read_at(0x0004_D468, link_owner, 4)?;
            if current == 0 {
                self.write_node(0x0004_D47C, free, 8, remaining, observe)?;
                break;
            }
            let current_index = self.node_index(0x0004_D480, current)?;
            let current_delay = self.read_node(0x0004_D480, current_index, 8)?;
            if (remaining as i32) < (current_delay as i32) {
                self.write_node(0x0004_D494, free, 8, remaining, observe)?;
                self.write_node(
                    0x0004_D4A8,
                    current_index,
                    8,
                    current_delay.wrapping_sub(remaining),
                    observe,
                )?;
                break;
            }
            remaining = remaining.wrapping_sub(current_delay);
            link_owner = current;
        }

        let count = self.read_header(0x0004_D4B8, 0x10)?;
        let high_water = self.read_header(0x0004_D4BC, 0x14)?;
        let new_count = count.wrapping_add(1);
        self.write_header(0x0004_D4CC, 0x10, new_count, observe)?;
        if (new_count as i32) > (high_water as i32) {
            self.write_header(0x0004_D4D0, 0x14, new_count, observe)?;
        }
        let old_insertion_link = self.insert_4d280(free, link_owner, observe)?;
        Ok(InsertOutcome::Inserted { old_insertion_link })
    }

    /// Executes `4D394`; empty pop leaves the supplied current payload unchanged.
    pub fn pop(
        &mut self,
        destination: &mut RawPayload,
        destination_address: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<Option<u32>, CommandStorageError> {
        let active_address = self.read_header(0x0004_D3AC, 8)?;
        if active_address == 0 {
            return Ok(None);
        }
        self.validate_external_payload(0x0004_D2EC, destination_address)?;
        let active = self.node_index(0x0004_D3BC, active_address)?;
        self.unlink_4d2a8(active, observe)?;
        self.copy_to_payload(active, destination, destination_address, observe)?;
        self.insert_4d280(active, self.header_address, observe)?;
        let count = self.read_header(0x0004_D3DC, 0x10)?;
        let delay = self.read_node(0x0004_D3E0, active, 8)?;
        let new_count = count.wrapping_sub(1);
        self.write_header(0x0004_D3EC, 0x10, new_count, observe)?;
        if (new_count as i32) < 0 {
            return Err(CommandStorageError::NonTerminating { pc: 0x0004_D3F0 });
        }
        Ok(Some(delay))
    }

    /// Executes `4D4F8` using raw pointer equality, without record ownership interpretation.
    pub fn remove(
        &mut self,
        record: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<RemoveOutcome, CommandStorageError> {
        if record == 0 {
            return Err(CommandStorageError::NonTerminating { pc: 0x0004_D51C });
        }
        let mut outcome = RemoveOutcome::default();
        let mut current = self.read_header(0x0004_D524, 8)?;
        let mut steps = 0usize;
        while current != 0 {
            steps = steps
                .checked_add(1)
                .ok_or(CommandStorageError::ListCycle { pc: 0x0004_D588 })?;
            if steps > self.nodes.len() {
                return Err(CommandStorageError::ListCycle { pc: 0x0004_D588 });
            }
            let current_index = self.node_index(0x0004_D534, current)?;
            let current_record = self.read_node(0x0004_D534, current_index, 0x18)?;
            let next = self.read_node(0x0004_D538, current_index, 0)?;
            if current_record == record {
                if next != 0 {
                    let next_index = self.node_index(0x0004_D54C, next)?;
                    let next_delay = self.read_node(0x0004_D54C, next_index, 8)?;
                    let current_delay = self.read_node(0x0004_D550, current_index, 8)?;
                    self.write_node(
                        0x0004_D55C,
                        next_index,
                        8,
                        next_delay.wrapping_add(current_delay),
                        observe,
                    )?;
                }
                self.unlink_4d2a8(current_index, observe)?;
                self.insert_4d280(current_index, self.header_address, observe)?;
                let count = self.read_header(0x0004_D574, 0x10)?;
                self.write_header(0x0004_D580, 0x10, count.wrapping_sub(1), observe)?;
                outcome.removed = outcome
                    .removed
                    .checked_add(1)
                    .ok_or(CommandStorageError::HostAllocation)?;
            }
            current = next;
        }
        Ok(outcome)
    }

    fn copy_from_payload(
        &mut self,
        destination: usize,
        source: &RawPayload,
        source_address: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        validate_access(0x0004_D2EC, source_address, 4)?;
        for word in 0..4u32 {
            let offset = word
                .checked_mul(4)
                .ok_or(CommandStorageError::InvalidOffset {
                    pc: 0x0004_D2F0,
                    address: source_address,
                    width: 4,
                })?;
            let address = source_address.wrapping_add(offset);
            let bytes = opaque_word(source.bytes(), 0x0004_D2EC, address, offset)?;
            let destination_base = self.node_base(destination)?;
            self.write_opaque_at(
                0x0004_D2F8,
                destination_base.wrapping_add(0x0C).wrapping_add(offset),
                bytes,
                observe,
            )?;
        }
        Ok(())
    }

    fn copy_to_payload(
        &self,
        source: usize,
        destination: &mut RawPayload,
        destination_address: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        validate_access(0x0004_D2EC, destination_address, 4)?;
        let source_base = self.node_base(source)?;
        let source_bytes = &self
            .nodes
            .get(source)
            .ok_or(CommandStorageError::InvalidNode { index: source })?
            .bytes;
        for word in 0..4u32 {
            let offset = word
                .checked_mul(4)
                .ok_or(CommandStorageError::InvalidOffset {
                    pc: 0x0004_D2F0,
                    address: destination_address,
                    width: 4,
                })?;
            let address = source_base.wrapping_add(0x0C).wrapping_add(offset);
            let bytes = opaque_word(source_bytes, 0x0004_D2EC, address, 0x0C + offset)?;
            let store = copy_bytes(
                &mut destination.0,
                0x0004_D2F8,
                destination_address.wrapping_add(offset),
                offset,
                bytes,
            )?;
            observe(store);
        }
        Ok(())
    }

    fn unlink_4d2a8(
        &mut self,
        node: usize,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let next = self.read_node(0x0004_D2A8, node, 0)?;
        if next != 0 {
            let next_index = self.node_index(0x0004_D2C0, next)?;
            let previous = self.read_node(0x0004_D2B8, node, 4)?;
            self.write_node(0x0004_D2C0, next_index, 4, previous, observe)?;
        }
        let previous = self.read_node(0x0004_D2C4, node, 4)?;
        if previous != 0 {
            let next = self.read_node(0x0004_D2D4, node, 0)?;
            self.write_at(0x0004_D2DC, previous, 4, next, observe)?;
        }
        Ok(())
    }

    fn insert_4d280(
        &mut self,
        node: usize,
        link_owner: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<u32, CommandStorageError> {
        let old = self.read_at(0x0004_D280, link_owner, 4)?;
        let node_address = self.node_base(node)?;
        self.write_node(0x0004_D284, node, 4, link_owner, observe)?;
        self.write_node(0x0004_D288, node, 0, old, observe)?;
        let reloaded = self.read_at(0x0004_D28C, link_owner, 4)?;
        if reloaded != 0 {
            let old_index = self.node_index(0x0004_D29C, reloaded)?;
            self.write_node(0x0004_D29C, old_index, 4, node_address, observe)?;
        }
        self.write_at(0x0004_D2A4, link_owner, 4, node_address, observe)?;
        Ok(reloaded)
    }

    fn node_index(&self, pc: u32, address: u32) -> Result<usize, CommandStorageError> {
        self.nodes
            .iter()
            .position(|node| node.guest_base == address)
            .ok_or(CommandStorageError::ForeignLink { pc, address })
    }

    fn node_base(&self, node: usize) -> Result<u32, CommandStorageError> {
        self.nodes
            .get(node)
            .map(|node| node.guest_base)
            .ok_or(CommandStorageError::InvalidNode { index: node })
    }

    fn read_header(&self, pc: u32, offset: u32) -> Result<u32, CommandStorageError> {
        read_bytes(
            &self.header,
            pc,
            self.header_address.wrapping_add(offset),
            offset,
            4,
        )
    }

    fn write_header(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let store = write_bytes(
            &mut self.header,
            pc,
            self.header_address.wrapping_add(offset),
            offset,
            4,
            value,
        )?;
        observe(store);
        Ok(())
    }

    fn read_node(&self, pc: u32, node: usize, offset: u32) -> Result<u32, CommandStorageError> {
        let base = self.node_base(node)?;
        let bytes = &self
            .nodes
            .get(node)
            .ok_or(CommandStorageError::InvalidNode { index: node })?
            .bytes;
        read_bytes(bytes, pc, base.wrapping_add(offset), offset, 4)
    }

    fn write_node(
        &mut self,
        pc: u32,
        node: usize,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let base = self.node_base(node)?;
        let bytes = &mut self
            .nodes
            .get_mut(node)
            .ok_or(CommandStorageError::InvalidNode { index: node })?
            .bytes;
        let store = write_bytes(bytes, pc, base.wrapping_add(offset), offset, 4, value)?;
        observe(store);
        Ok(())
    }

    fn validate_external_payload(&self, pc: u32, address: u32) -> Result<(), CommandStorageError> {
        validate_access(pc, address, 4)?;
        let end = checked_end(pc, address, COMMAND_PAYLOAD_BYTES as u64)?;
        let header_end = u64::from(self.header_address) + u64::from(COMMAND_NODE_BYTES);
        if u64::from(address) < header_end && u64::from(self.header_address) < end {
            return Err(CommandStorageError::ExternalPayloadAlias { pc, address });
        }
        for node in &self.nodes {
            let node_end = u64::from(node.guest_base) + u64::from(COMMAND_NODE_BYTES);
            if u64::from(address) < node_end && u64::from(node.guest_base) < end {
                return Err(CommandStorageError::ExternalPayloadAlias { pc, address });
            }
        }
        Ok(())
    }

    fn locate(
        &self,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<(Option<usize>, u32), CommandStorageError> {
        validate_access(pc, address, width)?;
        let header_relative = address.wrapping_sub(self.header_address);
        if header_relative < COMMAND_NODE_BYTES
            && header_relative + u32::from(width) <= COMMAND_NODE_BYTES
        {
            return Ok((None, header_relative));
        }
        for (index, node) in self.nodes.iter().enumerate() {
            let relative = address.wrapping_sub(node.guest_base);
            if relative < COMMAND_NODE_BYTES && relative + u32::from(width) <= COMMAND_NODE_BYTES {
                return Ok((Some(index), relative));
            }
        }
        Err(CommandStorageError::ForeignAddress { pc, address })
    }

    fn read_at(&self, pc: u32, address: u32, width: u8) -> Result<u32, CommandStorageError> {
        let (node, offset) = self.locate(pc, address, width)?;
        match node {
            Some(index) => {
                let bytes = &self
                    .nodes
                    .get(index)
                    .ok_or(CommandStorageError::InvalidNode { index })?
                    .bytes;
                read_bytes(bytes, pc, address, offset, width)
            }
            None => read_bytes(&self.header, pc, address, offset, width),
        }
    }

    fn write_at(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let (node, offset) = self.locate(pc, address, width)?;
        let store = match node {
            Some(index) => {
                let bytes = &mut self
                    .nodes
                    .get_mut(index)
                    .ok_or(CommandStorageError::InvalidNode { index })?
                    .bytes;
                write_bytes(bytes, pc, address, offset, width, value)?
            }
            None => write_bytes(&mut self.header, pc, address, offset, width, value)?,
        };
        observe(store);
        Ok(())
    }

    fn write_opaque_at(
        &mut self,
        pc: u32,
        address: u32,
        bytes: [Option<u8>; 4],
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), CommandStorageError> {
        let (node, offset) = self.locate(pc, address, 4)?;
        let store = match node {
            Some(index) => {
                let destination = &mut self
                    .nodes
                    .get_mut(index)
                    .ok_or(CommandStorageError::InvalidNode { index })?
                    .bytes;
                copy_bytes(destination, pc, address, offset, bytes)?
            }
            None => copy_bytes(&mut self.header, pc, address, offset, bytes)?,
        };
        observe(store);
        Ok(())
    }
}

fn validate_base(pc: u32, address: u32, width: u8) -> Result<(), CommandStorageError> {
    if address == 0 {
        return Err(CommandStorageError::NullAddress { pc, address });
    }
    if !address.is_multiple_of(u32::from(width)) {
        return Err(CommandStorageError::UnalignedAddress { pc, address, width });
    }
    Ok(())
}

fn validate_access(pc: u32, address: u32, width: u8) -> Result<(), CommandStorageError> {
    if !matches!(width, 1 | 2 | 4) {
        return Err(CommandStorageError::InvalidOffset { pc, address, width });
    }
    validate_base(pc, address, width)
}

fn validate_bytes_access(
    pc: u32,
    address: u32,
    offset: u32,
    width: u8,
) -> Result<(), CommandStorageError> {
    if !matches!(width, 1 | 2 | 4) || !offset.is_multiple_of(u32::from(width)) {
        return Err(CommandStorageError::InvalidOffset { pc, address, width });
    }
    if address != offset {
        validate_access(pc, address, width)?;
    }
    Ok(())
}

fn validate_allocation(
    header_address: u32,
    nodes: &[CommandNode],
) -> Result<(), CommandStorageError> {
    validate_base(0x0004_D338, header_address, 4)?;
    let header_end = checked_end(0x0004_D338, header_address, u64::from(COMMAND_NODE_BYTES))?;
    for (index, node) in nodes.iter().enumerate() {
        let header_start = u64::from(header_address);
        let node_start = u64::from(node.guest_base);
        let node_end = node_start + u64::from(COMMAND_NODE_BYTES);
        if header_start < node_end && node_start < header_end {
            return Err(CommandStorageError::OverlappingAllocation {
                first: header_address,
                second: node.guest_base,
            });
        }
        for previous in nodes.iter().take(index) {
            let previous_end = u64::from(previous.guest_base) + u64::from(COMMAND_NODE_BYTES);
            if u64::from(previous.guest_base) < node_end && node_start < previous_end {
                return Err(CommandStorageError::OverlappingAllocation {
                    first: previous.guest_base,
                    second: node.guest_base,
                });
            }
        }
    }
    Ok(())
}

fn checked_end(pc: u32, address: u32, bytes: u64) -> Result<u64, CommandStorageError> {
    u64::from(address)
        .checked_add(bytes)
        // A one-past-end value of 2^32 is valid: the last accessed byte is still FFFFFFFF.
        .filter(|end| *end <= 0x1_0000_0000)
        .ok_or(CommandStorageError::ForeignAddress { pc, address })
}

fn opaque_word<const N: usize>(
    bytes: &[Option<u8>; N],
    pc: u32,
    address: u32,
    offset: u32,
) -> Result<[Option<u8>; 4], CommandStorageError> {
    validate_bytes_access(pc, address, offset, 4)?;
    let start = usize::try_from(offset).map_err(|_| CommandStorageError::InvalidOffset {
        pc,
        address,
        width: 4,
    })?;
    let end = start
        .checked_add(4)
        .ok_or(CommandStorageError::InvalidOffset {
            pc,
            address,
            width: 4,
        })?;
    let source = bytes
        .get(start..end)
        .ok_or(CommandStorageError::InvalidOffset {
            pc,
            address,
            width: 4,
        })?;
    let mut result = [None; 4];
    for (index, byte) in source.iter().enumerate() {
        if let Some(slot) = result.get_mut(index) {
            *slot = *byte;
        }
    }
    Ok(result)
}

pub(crate) fn read_bytes<const N: usize>(
    bytes: &[Option<u8>; N],
    pc: u32,
    address: u32,
    offset: u32,
    width: u8,
) -> Result<u32, CommandStorageError> {
    validate_bytes_access(pc, address, offset, width)?;
    let start = usize::try_from(offset).map_err(|_| CommandStorageError::InvalidOffset {
        pc,
        address,
        width,
    })?;
    let end = start
        .checked_add(usize::from(width))
        .ok_or(CommandStorageError::InvalidOffset { pc, address, width })?;
    let source = bytes
        .get(start..end)
        .ok_or(CommandStorageError::InvalidOffset { pc, address, width })?;
    let mut present = [None; 4];
    for (index, byte) in source.iter().enumerate() {
        if let Some(slot) = present.get_mut(index) {
            *slot = *byte;
        }
    }
    if source.iter().any(Option::is_none) {
        return Err(CommandStorageError::MissingBytes {
            pc,
            address,
            width,
            bytes: present,
        });
    }
    let mut value = 0u32;
    for (index, byte) in source.iter().enumerate() {
        let shift = u32::try_from(index)
            .ok()
            .and_then(|index| index.checked_mul(8))
            .ok_or(CommandStorageError::InvalidOffset { pc, address, width })?;
        if let Some(byte) = byte {
            value |= u32::from(*byte) << shift;
        }
    }
    Ok(value)
}

pub(crate) fn write_bytes<const N: usize>(
    bytes: &mut [Option<u8>; N],
    pc: u32,
    address: u32,
    offset: u32,
    width: u8,
    value: u32,
) -> Result<Store, CommandStorageError> {
    validate_bytes_access(pc, address, offset, width)?;
    let start = usize::try_from(offset).map_err(|_| CommandStorageError::InvalidOffset {
        pc,
        address,
        width,
    })?;
    let end = start
        .checked_add(usize::from(width))
        .ok_or(CommandStorageError::InvalidOffset { pc, address, width })?;
    let target = bytes
        .get_mut(start..end)
        .ok_or(CommandStorageError::InvalidOffset { pc, address, width })?;
    let mut before = [None; 4];
    let mut after = [None; 4];
    for (index, (target, value)) in target.iter_mut().zip(value.to_le_bytes()).enumerate() {
        if let Some(slot) = before.get_mut(index) {
            *slot = *target;
        }
        *target = Some(value);
        if let Some(slot) = after.get_mut(index) {
            *slot = Some(value);
        }
    }
    Ok(Store {
        pc,
        address,
        width,
        before,
        after,
    })
}

fn copy_bytes<const N: usize>(
    destination: &mut [Option<u8>; N],
    pc: u32,
    address: u32,
    offset: u32,
    bytes: [Option<u8>; 4],
) -> Result<Store, CommandStorageError> {
    validate_bytes_access(pc, address, offset, 4)?;
    let start = usize::try_from(offset).map_err(|_| CommandStorageError::InvalidOffset {
        pc,
        address,
        width: 4,
    })?;
    let end = start
        .checked_add(4)
        .ok_or(CommandStorageError::InvalidOffset {
            pc,
            address,
            width: 4,
        })?;
    let target = destination
        .get_mut(start..end)
        .ok_or(CommandStorageError::InvalidOffset {
            pc,
            address,
            width: 4,
        })?;
    let mut before = [None; 4];
    for (index, (target, source)) in target.iter_mut().zip(bytes).enumerate() {
        if let Some(slot) = before.get_mut(index) {
            *slot = *target;
        }
        *target = source;
    }
    Ok(Store {
        pc,
        address,
        width: 4,
        before,
        after: bytes,
    })
}
