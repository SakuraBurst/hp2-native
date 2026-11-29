//! Stateless native execution of the original `4D8AC..4DA58` sound-service tail.
//!
//! The integrating owner retains the actual context, 24 physical voice nodes and callback
//! platform. This module keeps no mirror of any of them. Every nested call is fallible and every
//! observed store is emitted only after the owner completes that store.

use std::fmt;

/// Number of physical voices constructed by the original sound implementation.
pub const PHYSICAL_VOICE_COUNT: usize = 24;
/// SPU allocator descriptor used by `4D988`.
pub const SPU_DESCRIPTOR_ADDRESS: u32 = 0x0007_D918;

/// Exact nested calls offered by `4D8AC` and its `4DE24` status helper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Deferred-transfer pass `4C83C()` at `4D8C0`.
    Deferred4C83C,
    /// Key mask operation `664EC(mode, mask)`.
    Key664EC {
        /// Original `a0`.
        mode: u32,
        /// Original `a1`.
        mask: u32,
    },
    /// Changed-voice operation `66F2C(voice+0x14)`.
    Apply66F2C {
        /// Exact original `a0` address.
        address: u32,
    },
    /// Direct status operation `664CC(voice+0x0C, stack+0x10)`; the return represents the
    /// halfword written by the callee, not a fabricated fixed status.
    Status664CC {
        /// Original `a0`, read from voice `+0x0C`.
        index: u32,
    },
    /// SPU reservation `4C738(0x7D918, context+0x80)`.
    Reserve4C738 {
        /// Original descriptor address.
        descriptor: u32,
        /// Original reverb selector read from context `+0x80`.
        selector: u32,
    },
    /// Reverb operation `65A9C(context+0x7C)`.
    Reverb65A9C {
        /// Exact original `a0` address.
        address: u32,
    },
    /// Mask operation `6678C(8, masked_context_2c)`.
    Mask6678C {
        /// Original `a0`; the reached path always supplies eight.
        mode: u32,
        /// Original `a1` after clearing the context sign bit.
        mask: u32,
    },
}

/// Typed destination of one completed source store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreTarget {
    /// A field in the actual context owner.
    Context {
        /// Byte offset from the context base.
        offset: u32,
    },
    /// A field in one actual physical voice node.
    Voice {
        /// Physical voice index in the owner.
        index: usize,
        /// Byte offset from the voice base.
        offset: u32,
    },
}

/// One completed context or voice write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Store {
    /// Original storing instruction PC.
    pub pc: u32,
    /// Typed destination in the integrating owner.
    pub target: StoreTarget,
    /// Wrapping diagnostic guest address.
    pub address: u32,
    /// Source width in bytes.
    pub width: u8,
    /// Previous accessed bits, or `None` when any were unknown.
    pub previous: Option<u32>,
    /// Stored bits.
    pub value: u32,
}

/// Source-ordered diagnostics. Calls are offered before entry and returns follow success only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A nested call is about to be offered to the owner.
    Call {
        /// Original call instruction PC.
        pc: u32,
        /// Exact callee and arguments.
        call: Call,
    },
    /// A nested call returned successfully.
    Return {
        /// Original call instruction PC.
        pc: u32,
        /// Exact callee and arguments.
        call: Call,
        /// Established callee value; `None` for source-ignored, unmodeled return registers.
        result: Option<u32>,
    },
    /// A write completed in the actual owner.
    Store(Store),
}

/// Typed location of an address inside one owned voice allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VoiceLocation {
    /// Physical voice index.
    pub index: usize,
    /// Byte offset inside that voice.
    pub offset: u32,
}

/// Short-borrow facade over the actual context, voices and callback platform.
///
/// Implementations must resolve guest addresses only into their own allocations. `Ok(None)` from
/// a read means unknown bits and is never a zero value. Store methods return the previous
/// accessed bits after completing the mutation. The root facade can reborrow its context and
/// platform independently for each call; no mutable context borrow crosses a callback here.
pub trait WholeOwner {
    /// Caller-owned access or callback failure, retained without interpretation.
    type Error;

    /// Nonnull diagnostic guest base of the actual context.
    fn context_base(&self) -> u32;
    /// Number of physical voice allocations; the source body requires exactly 24.
    fn physical_voice_count(&self) -> usize;
    /// Resolves an address within an owned voice, including interior field addresses.
    fn voice_location(&self, address: u32) -> Option<VoiceLocation>;
    /// Reads context bits at the original instruction.
    fn context_read_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error>;
    /// Completes a context store at the original instruction.
    fn context_store_bits(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error>;
    /// Reads voice bits at the original instruction.
    fn voice_read_bits(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        width: u8,
    ) -> Result<Option<u32>, Self::Error>;
    /// Completes a voice store at the original instruction.
    fn voice_store_bits(
        &mut self,
        pc: u32,
        index: usize,
        offset: u32,
        width: u8,
        value: u32,
    ) -> Result<Option<u32>, Self::Error>;
    /// Executes one exact nested call against the same actual owners.
    fn call(&mut self, pc: u32, call: Call) -> Result<Option<u32>, Self::Error>;
}

/// Explicit host-work bound for each original list traversal and the recycle loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceLimits {
    /// Maximum nodes visited per traversal, from one through 24.
    pub max_nodes: usize,
}

/// Successful execution counters; these are diagnostics, not another sound state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServiceReport {
    /// Nested calls that returned successfully.
    pub calls: usize,
    /// Stores completed in the actual owners.
    pub stores: usize,
    /// Active nodes visited.
    pub active_nodes: usize,
    /// Status words stored after actual `664CC` calls.
    pub status_stores: usize,
    /// Recyclable nodes removed and reinserted.
    pub recycled_nodes: usize,
}

/// First terminal source or host-bound failure, after all earlier effects remain completed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServiceError<E> {
    /// The root owner does not contain the fixed original physical voice set.
    PhysicalVoiceCount {
        /// Actual count supplied by the root owner.
        actual: usize,
    },
    /// The explicit host-work bound is outside `1..=24`.
    InvalidNodeLimit {
        /// Rejected limit.
        max_nodes: usize,
    },
    /// A caller-owned read or completed-write operation failed.
    Access {
        /// Original access instruction PC.
        pc: u32,
        /// Exact diagnostic guest address.
        address: u32,
        /// Source width in bytes.
        width: u8,
        /// Caller-owned failure.
        source: E,
    },
    /// Required source bits have no reaching writer in the caller-owned state.
    Missing {
        /// Original read instruction PC.
        pc: u32,
        /// Exact diagnostic guest address.
        address: u32,
        /// Source width in bytes.
        width: u8,
    },
    /// A nonnull list pointer does not resolve into the actual context or voice owner.
    Pointer {
        /// Original dereference instruction PC.
        pc: u32,
        /// Rejected guest address.
        address: u32,
    },
    /// An offered nested call failed; its following source store is not attempted.
    Call {
        /// Original call instruction PC.
        pc: u32,
        /// Exact offered call.
        call: Call,
        /// Caller-owned callback failure.
        source: E,
    },
    /// A consumed callee value was unavailable after the call's completed effects.
    MissingReturn {
        /// Original call instruction.
        pc: u32,
        /// Exact offered call.
        call: Call,
    },
    /// A list remained nonnull after the explicit host-work bound.
    NodeLimit {
        /// Original loop/read instruction at which another node would be processed.
        pc: u32,
        /// Next nonnull guest pointer.
        address: u32,
        /// Configured per-traversal limit.
        max_nodes: usize,
    },
}

impl<E: fmt::Display> fmt::Display for ServiceError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PhysicalVoiceCount { actual } => {
                write!(
                    f,
                    "native sound service: physical voice count {actual}, expected 24"
                )
            }
            Self::InvalidNodeLimit { max_nodes } => {
                write!(f, "native sound service: invalid node limit {max_nodes}")
            }
            Self::Access {
                pc,
                address,
                width,
                source,
            } => write!(
                f,
                "native sound service access at {pc:05X}, {address:#010X}/{width}: {source}"
            ),
            Self::Missing { pc, address, width } => write!(
                f,
                "native sound service missing bits at {pc:05X}, {address:#010X}/{width}"
            ),
            Self::Pointer { pc, address } => {
                write!(
                    f,
                    "native sound service foreign pointer at {pc:05X}: {address:#010X}"
                )
            }
            Self::Call { pc, call, source } => {
                write!(f, "native sound service {call:?} at {pc:05X}: {source}")
            }
            Self::MissingReturn { pc, call } => write!(
                f,
                "native sound service missing return {call:?} at {pc:05X}"
            ),
            Self::NodeLimit {
                pc,
                address,
                max_nodes,
            } => write!(
                f,
                "native sound service list limit {max_nodes} at {pc:05X}, next {address:#010X}"
            ),
        }
    }
}

impl<E: std::error::Error + 'static> std::error::Error for ServiceError<E> {}

/// Executes original `4D8AC..4DA58`, including `4DE24` and the exact `4D2A8/4D280` list bodies.
///
/// The function is stateless. A failure returns immediately and preserves the completed prefix in
/// the actual owner and observer; it never converts missing bits, unsupported calls or bad links
/// into successful zero work.
pub fn service_4d8ac<O: WholeOwner>(
    owner: &mut O,
    limits: ServiceLimits,
    observe: &mut dyn FnMut(Event),
) -> Result<ServiceReport, ServiceError<O::Error>> {
    let actual = owner.physical_voice_count();
    if actual != PHYSICAL_VOICE_COUNT {
        return Err(ServiceError::PhysicalVoiceCount { actual });
    }
    if limits.max_nodes == 0 || limits.max_nodes > PHYSICAL_VOICE_COUNT {
        return Err(ServiceError::InvalidNodeLimit {
            max_nodes: limits.max_nodes,
        });
    }
    let mut report = ServiceReport::default();
    nested(owner, 0x4D8C0, Call::Deferred4C83C, observe, &mut report)?;

    let mask = read_context(owner, 0x4D8C8, 0x28)?;
    if mask != 0 {
        nested(
            owner,
            0x4D8D8,
            Call::Key664EC { mode: 0, mask },
            observe,
            &mut report,
        )?;
        store_context(owner, 0x4D8E0, 0x28, 0, observe, &mut report)?;
    }

    let mut active = read_context(owner, 0x4D8E4, 0x18)?;
    let mut visited = 0usize;
    while active != 0 {
        if visited == limits.max_nodes {
            return Err(ServiceError::NodeLimit {
                pc: 0x4D8F8,
                address: active,
                max_nodes: limits.max_nodes,
            });
        }
        let index = voice_base(owner, 0x4D8F8, active)?;
        visited = visited.saturating_add(1);
        report.active_nodes = report.active_nodes.saturating_add(1);

        let changed = read_voice(owner, 0x4D8F8, active, index, 0x18)?;
        if changed != 0 {
            nested(
                owner,
                0x4D908,
                Call::Apply66F2C {
                    address: active.wrapping_add(0x14),
                },
                observe,
                &mut report,
            )?;
            store_voice(
                owner,
                0x4D910,
                (active, index),
                0x18,
                0,
                observe,
                &mut report,
            )?;
        }

        let disabled = read_context(owner, 0x4D914, 0x24)?;
        let bit = read_voice(owner, 0x4D918, active, index, 0x14)?;
        if disabled & bit == 0 {
            let previous = read_voice(owner, 0x4D92C, active, index, 0x10)?;
            if previous != u32::MAX {
                let status = status_4de24(owner, active, index, observe, &mut report)?;
                let signed = (status as u16) as i16 as i32 as u32;
                store_voice(
                    owner,
                    0x4D94C,
                    (active, index),
                    0x10,
                    signed,
                    observe,
                    &mut report,
                )?;
                report.status_stores = report.status_stores.saturating_add(1);
            }
        }
        active = read_voice(owner, 0x4D950, active, index, 0)?;
    }

    let reverb = read_context(owner, 0x4D960, 0x7C)?;
    if reverb != 0 {
        let address = owner.context_base().wrapping_add(0x7C);
        if reverb & 1 != 0 {
            let selector = read_context(owner, 0x4D97C, 0x80)?;
            let reserved = value_call(
                owner,
                0x4D988,
                Call::Reserve4C738 {
                    descriptor: SPU_DESCRIPTOR_ADDRESS,
                    selector,
                },
                observe,
                &mut report,
            )?;
            if reserved != 0 {
                nested(
                    owner,
                    0x4D998,
                    Call::Reverb65A9C { address },
                    observe,
                    &mut report,
                )?;
            }
        } else {
            nested(
                owner,
                0x4D998,
                Call::Reverb65A9C { address },
                observe,
                &mut report,
            )?;
        }
        store_context(owner, 0x4D9A0, 0x7C, 0, observe, &mut report)?;
    }

    let mask = read_context(owner, 0x4D9A4, 0x2C)?;
    if (mask as i32) < 0 {
        let masked = mask & 0x7FFF_FFFF;
        store_context(owner, 0x4D9BC, 0x2C, masked, observe, &mut report)?;
        nested(
            owner,
            0x4D9C0,
            Call::Mask6678C {
                mode: 8,
                mask: masked,
            },
            observe,
            &mut report,
        )?;
    }

    let mask = read_context(owner, 0x4D9C8, 0x24)?;
    if mask != 0 {
        nested(
            owner,
            0x4D9D8,
            Call::Key664EC { mode: 1, mask },
            observe,
            &mut report,
        )?;
        store_context(owner, 0x4D9E0, 0x24, 0, observe, &mut report)?;
    }

    let mut recyclable = read_context(owner, 0x4D9E4, 0x10)?;
    if recyclable != 0 {
        let available = read_context(owner, 0x4D9F4, 0x08)?;
        let tail = if available == 0 {
            owner.context_base().wrapping_add(8)
        } else {
            let mut tail = available;
            let mut tail_nodes = 0usize;
            loop {
                if tail_nodes == limits.max_nodes {
                    return Err(ServiceError::NodeLimit {
                        pc: 0x4DA08,
                        address: tail,
                        max_nodes: limits.max_nodes,
                    });
                }
                let index = voice_base(owner, 0x4DA08, tail)?;
                tail_nodes = tail_nodes.saturating_add(1);
                let next = read_voice(owner, 0x4DA08, tail, index, 0)?;
                if next == 0 {
                    break tail;
                }
                tail = next;
            }
        };
        recyclable = read_context(owner, 0x4DA34, 0x10)?;
        let mut recycled = 0usize;
        while recyclable != 0 {
            if recycled == limits.max_nodes {
                return Err(ServiceError::NodeLimit {
                    pc: 0x4DA20,
                    address: recyclable,
                    max_nodes: limits.max_nodes,
                });
            }
            remove_4d2a8(owner, recyclable, observe, &mut report)?;
            insert_4d280(owner, recyclable, tail, observe, &mut report)?;
            recycled = recycled.saturating_add(1);
            report.recycled_nodes = report.recycled_nodes.saturating_add(1);
            recyclable = read_context(owner, 0x4DA34, 0x10)?;
        }
    }
    Ok(report)
}

fn status_4de24<O: WholeOwner>(
    owner: &mut O,
    voice: u32,
    index: usize,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<u32, ServiceError<O::Error>> {
    let index = read_voice(owner, 0x4DE34, voice, index, 0x0C)?;
    let result = value_call(owner, 0x4DE38, Call::Status664CC { index }, observe, report)?;
    Ok((result as u16) as i16 as i32 as u32)
}

struct ListOwner<'a, O> {
    owner: &'a mut O,
    observe: &'a mut dyn FnMut(Event),
    report: &'a mut ServiceReport,
}
impl<O: WholeOwner> crate::sound_native_list::Owner for ListOwner<'_, O> {
    type Error = ServiceError<O::Error>;
    fn read(&mut self, pc: u32, address: u32) -> Result<u32, Self::Error> {
        read_address(self.owner, pc, address, 4)
    }
    fn store(&mut self, pc: u32, address: u32, value: u32) -> Result<(), Self::Error> {
        store_address(self.owner, pc, address, value, self.observe, self.report)
    }
}
fn remove_4d2a8<O: WholeOwner>(
    owner: &mut O,
    node: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    crate::sound_native_list::remove(
        &mut ListOwner {
            owner,
            observe,
            report,
        },
        node,
    )
}
fn insert_4d280<O: WholeOwner>(
    owner: &mut O,
    node: u32,
    tail: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    crate::sound_native_list::insert(
        &mut ListOwner {
            owner,
            observe,
            report,
        },
        node,
        tail,
    )
}

#[derive(Clone, Copy)]
enum Location {
    Context(u32),
    Voice(VoiceLocation),
}

fn location<O: WholeOwner>(
    owner: &O,
    pc: u32,
    address: u32,
) -> Result<Location, ServiceError<O::Error>> {
    let offset = address.wrapping_sub(owner.context_base());
    if offset < 0x170 {
        return Ok(Location::Context(offset));
    }
    owner
        .voice_location(address)
        .map(Location::Voice)
        .ok_or(ServiceError::Pointer { pc, address })
}

fn voice_base<O: WholeOwner>(
    owner: &O,
    pc: u32,
    address: u32,
) -> Result<usize, ServiceError<O::Error>> {
    match location(owner, pc, address)? {
        Location::Voice(VoiceLocation { index, offset: 0 }) => Ok(index),
        _ => Err(ServiceError::Pointer { pc, address }),
    }
}

fn read_context<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    offset: u32,
) -> Result<u32, ServiceError<O::Error>> {
    let address = owner.context_base().wrapping_add(offset);
    owner
        .context_read_bits(pc, offset, 4)
        .map_err(|source| ServiceError::Access {
            pc,
            address,
            width: 4,
            source,
        })?
        .ok_or(ServiceError::Missing {
            pc,
            address,
            width: 4,
        })
}

fn read_voice<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    base: u32,
    index: usize,
    offset: u32,
) -> Result<u32, ServiceError<O::Error>> {
    let address = base.wrapping_add(offset);
    owner
        .voice_read_bits(pc, index, offset, 4)
        .map_err(|source| ServiceError::Access {
            pc,
            address,
            width: 4,
            source,
        })?
        .ok_or(ServiceError::Missing {
            pc,
            address,
            width: 4,
        })
}

fn read_address<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    width: u8,
) -> Result<u32, ServiceError<O::Error>> {
    let value = match location(owner, pc, address)? {
        Location::Context(offset) => owner.context_read_bits(pc, offset, width),
        Location::Voice(VoiceLocation { index, offset }) => {
            owner.voice_read_bits(pc, index, offset, width)
        }
    }
    .map_err(|source| ServiceError::Access {
        pc,
        address,
        width,
        source,
    })?;
    value.ok_or(ServiceError::Missing { pc, address, width })
}

fn store_context<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    store_typed(
        owner,
        pc,
        owner.context_base().wrapping_add(offset),
        Location::Context(offset),
        value,
        observe,
        report,
    )
}

fn store_voice<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    voice: (u32, usize),
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    let (base, index) = voice;
    store_typed(
        owner,
        pc,
        base.wrapping_add(offset),
        Location::Voice(VoiceLocation { index, offset }),
        value,
        observe,
        report,
    )
}

fn store_address<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    let target = location(owner, pc, address)?;
    store_typed(owner, pc, address, target, value, observe, report)
}

fn store_typed<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    address: u32,
    target: Location,
    value: u32,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<(), ServiceError<O::Error>> {
    let previous = match target {
        Location::Context(offset) => owner.context_store_bits(pc, offset, 4, value),
        Location::Voice(VoiceLocation { index, offset }) => {
            owner.voice_store_bits(pc, index, offset, 4, value)
        }
    }
    .map_err(|source| ServiceError::Access {
        pc,
        address,
        width: 4,
        source,
    })?;
    let target = match target {
        Location::Context(offset) => StoreTarget::Context { offset },
        Location::Voice(VoiceLocation { index, offset }) => StoreTarget::Voice { index, offset },
    };
    observe(Event::Store(Store {
        pc,
        target,
        address,
        width: 4,
        previous,
        value,
    }));
    report.stores = report.stores.saturating_add(1);
    Ok(())
}

fn nested<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<Option<u32>, ServiceError<O::Error>> {
    observe(Event::Call { pc, call });
    let result = owner
        .call(pc, call)
        .map_err(|source| ServiceError::Call { pc, call, source })?;
    observe(Event::Return { pc, call, result });
    report.calls = report.calls.saturating_add(1);
    Ok(result)
}

fn value_call<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    call: Call,
    observe: &mut dyn FnMut(Event),
    report: &mut ServiceReport,
) -> Result<u32, ServiceError<O::Error>> {
    nested(owner, pc, call, observe, report)?.ok_or(ServiceError::MissingReturn { pc, call })
}
