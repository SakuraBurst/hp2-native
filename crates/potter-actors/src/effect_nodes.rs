//! The descriptor nodes and the template of the graphics records (task 019, part A): the two node
//! lists, the 0x44-byte template at `0x0007DA44` and the descriptor ops object `0x0019FC24` runs on
//! them.
//!
//! A descriptor node is 0x54 bytes; its `+0x10..+0x53` is the descriptor that the requests of ops
//! `0x1A3`/`0x1A4` read ([`Descriptor`]). The template is one more descriptor outside the nodes: the
//! setters write it, op `0x1A7` requests records from it, and the node allocation `fn_00053AB0`
//! copies it into a new node. The stack-neutral ops below are leaves of the VM dispatch
//! (`fn_0003C1BC`, table `0x0007007C + 4 * (op - 0x45)`): they pop words from `[obj + 4]` and push
//! nothing. Op `0x18E` instead returns a node through [`Nodes::create_or_share`] for its caller to
//! push. `gp` is `0x0007C918` (`0x00060BE0`), so `gp + 0x1118` is the head of the list in use,
//! `gp + 0x111C` the head of the free list and `gp + 0x112C..+0x116F` the template.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | op `0x18D` (table word `0x0007059C`): pop a node word; copy node `+0x10..+0x4F` into the template in a loop of four words (`0x000545D4..0x000545FC`), then `+0x50` to template `+0x40` (`0x00054608`): all 0x44 bytes | `0x00054B38` → `fn_000545C4` | [`Nodes::load_template`] |
//! | op `0x18E` (table word `0x000705A0`): normalize flags, share the first equal in-use descriptor with wrapping `refs + 1`, or allocate and link the free head | `0x00054B6C` → `fn_000538E8`, `fn_00053AB0` | [`Nodes::create_or_share`], [`Nodes::allocate`] |
//! | op `0x191` (`0x000705AC`): pop three words, sign-extended halfwords, deepest first: velocity `+0x14/+0x16/+0x18`, its random ranges `+0x1A/+0x1C/+0x1E` = 0, flag `0x40000000` cleared | `0x00054E70` → `fn_000546D4` | [`Nodes::set_velocity`] |
//! | op `0x192` (`0x000705B0`): the same three halfwords; per axis a value below the velocity becomes the velocity and the range `old - v`, else the range is `v - velocity`; flag `0x40000000` set iff a range is non-zero | `0x00054EC8` → `fn_00054708` | [`Nodes::set_velocity_range`] |
//! | op `0x196` (`0x000705C0`): pop three words `(w >> 12) & 0xFF`: channel steps `+0x29/+0x2A/+0x2B`; flag `0x04000000` set iff one is non-zero | `0x00055038` → `fn_00054954` | [`Nodes::set_channel_steps`] |
//! | op `0x199` (`0x000705CC`): pop one sign-extended halfword: `+0x32` (the step of the record's `+0x38`) | `0x00055100` → `fn_000549E8` | [`Nodes::set_h38_step`] |
//! | op `0x1A0` (`0x000705E8`): pop one word `(w >> 12) & 0xFF`: life `+0x2C`, its random range `+0x2D` = 0 | `0x00055298` → `fn_00054A84` | [`Nodes::set_life`] |
//! | op `0x18F` (`0x000705A4`): pop a node word; its owner `+0x08` becomes 0 when it is the caller (`0x00054C98`); then one reference less | `0x00054C68` | [`Nodes::release`] |
//! | one reference less (`+0x0C`, `0x00054618`); at 0 unlink from the list in use (`0x00054628..0x00054670`) and push on the free list (`0x00054674..0x00054688`) | `fn_0005460C` | [`Nodes::unreference`] |
//!
//! Node header (stores of `fn_000539D0`, `fn_00053AB0`, `fn_0005460C`, op `0x18F`): `+0x00` the next
//! and `+0x04` the previous node of its list (both lists are doubly linked; a head's previous is 0),
//! `+0x08` the owner (the allocating object), `+0x0C` a halfword reference count, `+0x0E` a halfword no
//! function here writes.
//!
//! Op `0x18D` overwrites the whole template, so after it the template depends on the node alone; the
//! template's bytes at the continuation point are not held ([`Nodes::template`] is an error until the
//! first op `0x18D`). [`Nodes::fresh`] is instead the explicit source-derived state immediately after
//! `fn_000539D0`, not a later checkpoint. Every branch of the five setters and the decrement of a
//! node that keeps references is ported from the instructions; the reference window of task 017
//! reaches only one direction of some setters, so the others are checked synthetically. Op `0x18E`
//! and both allocation directions are covered separately. Still refused with an explicit error:
//! a release without references, an invalid unlink or node word, the last-free-node store through
//! null+4 at `0x00053B30`, and descriptor ops outside the listed subset. Op `0x1F3` normalizes and
//! allocates without sharing through [`Nodes::create_unique_observed`]. Template reset
//! `fn_00054564` (op `0x18B`) lives in the initial-execution bridge because its caller owns the stack.

use crate::effects::{
    DESCRIPTOR_BYTES, Descriptor, FLAG_FADES, FLAG_RANDOM_VELOCITY, NODE_BASE, NODE_BYTES,
    NODE_COUNT, Owner,
};
use crate::{ActorError, unsupported};

/// Guest address of the template (`gp + 0x112C`).
pub const TEMPLATE_ADDRESS: u32 = 0x0007_DA44;
/// Guest address of the head of the node list in use (`gp + 0x1118`).
pub const USED_HEAD_ADDRESS: u32 = 0x0007_DA30;
/// Guest address of the head of the free node list (`gp + 0x111C`).
pub const FREE_HEAD_ADDRESS: u32 = 0x0007_DA34;

// ADR 0054: 54C88 reads the BIOS stub's `jr k0` word at null + 8. It cannot
// equal an object address, so 54C98 never clears this owner.
const BIOS_WORD_08: u32 = 0x0340_0008;

/// Op `0x18D`: the template from a node.
pub const OP_LOAD_TEMPLATE: u32 = 0x18D;
/// Op `0x18E`: share an equal descriptor or allocate a node from the template.
pub const OP_CREATE_OR_SHARE: u32 = 0x18E;
/// Op `0x18F`: release a node.
pub const OP_RELEASE: u32 = 0x18F;
/// Op `0x191`: the velocity of the template.
pub const OP_SET_VELOCITY: u32 = 0x191;
/// Op `0x192`: the random range of the template's velocity.
pub const OP_SET_VELOCITY_RANGE: u32 = 0x192;
/// Op `0x196`: the channel steps of the template.
pub const OP_SET_CHANNEL_STEPS: u32 = 0x196;
/// Op `0x199`: the template's halfword `+0x32`.
pub const OP_SET_H38_STEP: u32 = 0x199;
/// Op `0x1A0`: the template's life.
pub const OP_SET_LIFE: u32 = 0x1A0;

/// The guest form of [`Nodes`]: the [`NODE_COUNT`] nodes' bytes, the head in use, the free head and the
/// template (`None`: unknown).
pub type GuestNodes = (Vec<u8>, u32, u32, Option<[u8; DESCRIPTOR_BYTES]>);

const NODES: usize = NODE_COUNT as usize;
const NODE_LEN: usize = NODE_BYTES as usize;

/// One guest store of a ported function, in the order the guest executes them (for comparisons with
/// a store trace; see [`Nodes::journal`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Store {
    /// The storing instruction.
    pub pc: u32,
    /// The guest address written.
    pub address: u32,
    /// Bytes written (1, 2 or 4).
    pub width: u8,
    /// The value written, masked to the width.
    pub value: u32,
}

/// Result of op `0x18E`, before its caller pushes the returned guest word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum NodeAcquisition {
    /// An equal in-use descriptor gained one wrapping 16-bit reference at `0x00054BC0`.
    Shared(usize),
    /// The free head was initialized from the template and moved to the in-use head.
    Allocated(usize),
    /// No free node remained: `0x00053AC0` returned the current in-use head without changing it.
    Exhausted(Option<usize>),
}

impl NodeAcquisition {
    /// Returned node index, or `None` for the original null word when both lists are empty.
    pub const fn node(self) -> Option<usize> {
        match self {
            Self::Shared(node) | Self::Allocated(node) => Some(node),
            Self::Exhausted(node) => node,
        }
    }
}

/// One descriptor node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Node {
    /// `+0x00`: the next node of its list.
    pub next: Option<usize>,
    /// `+0x04`: the previous node of its list (`None` at the head).
    pub prev: Option<usize>,
    /// `+0x08`: the object that allocated it (`fn_00053AB0` stores its argument); op `0x18F` of that
    /// object clears it. [`Owner::Stale`] only on a free node.
    pub owner: Owner,
    /// `+0x0C`: the reference count (1 at allocation, `0x00053B28`).
    pub refs: u16,
    /// `+0x0E`: kept from the guest bytes; no function here writes it.
    pub h0e: u16,
    /// `+0x10..+0x53`: the descriptor the requests read.
    pub descriptor: Descriptor,
}

/// The descriptor nodes, their two lists and the template.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Nodes {
    /// [`NODE_COUNT`] nodes in guest order (address `NODE_BASE + NODE_BYTES * index`).
    pub nodes: Vec<Node>,
    /// `[0x0007DA30]`: the first node in use.
    pub used: Option<usize>,
    /// `[0x0007DA34]`: the first free node.
    pub free: Option<usize>,
    /// The template at `0x0007DA44`; `None` while unknown (the continuation does not hold it).
    pub template: Option<Descriptor>,
    /// When `Some`, every op appends its guest stores here (template, node headers and both heads).
    pub journal: Option<Vec<Store>>,
    /// ADR 0054: halfword at null + 0xC, initially zero; only null op `0x18F` changes it.
    pub null_refs: u16,
    // None is the existing fully known component/continuation boundary. Native physical adoption
    // preserves every byte's validity, including the uninitialized +0E/+0F padding.
    known: Option<Vec<u128>>,
    // Completed545C4 copy groups when a later source load failed and no full template existed.
    partial_template: Option<(Descriptor, u128)>,
}
mod adoption;
pub use adoption::GuestNodeSnapshot;

/// The guest address of node `index`.
pub fn node_address(index: usize) -> u32 {
    NODE_BASE.wrapping_add(NODE_BYTES.wrapping_mul(index as u32))
}

fn link_address(i: Option<usize>) -> u32 {
    i.map_or(0, node_address)
}

/// The node index of a word popped by `op`: a node start (`0x00070938 + 0x54 * k`, `k < 0x30`;
/// KSEG bits ignored). Anything else is an error: the guest would read or write memory outside the
/// nodes.
pub fn node_index(word: u32, op: u32) -> Result<usize, ActorError> {
    let a = word & 0x1FFF_FFFF;
    let off = a.wrapping_sub(NODE_BASE);
    if a < NODE_BASE || !off.is_multiple_of(NODE_BYTES) || off / NODE_BYTES >= NODE_COUNT {
        return unsupported(format!(
            "op {op:#x} with node word {word:#x}, not a descriptor node start (0x{NODE_BASE:08X} + 0x54 * k, k < 0x30)"
        ));
    }
    Ok((off / NODE_BYTES) as usize)
}

/// `(w >> 12) & 0xFF` (`srl 12; andi 0xFF` of the handlers of ops `0x196`/`0x1A0`).
fn byte12(w: i32) -> u8 {
    ((w as u32) >> 12) as u8
}

fn mask(value: u32, width: u8) -> u32 {
    match width {
        1 => value & 0xFF,
        2 => value & 0xFFFF,
        _ => value,
    }
}

fn note(journal: &mut Option<Vec<Store>>, pc: u32, address: u32, width: u8, value: u32) {
    if let Some(j) = journal {
        j.push(Store {
            pc,
            address,
            width,
            value: mask(value, width),
        });
    }
}

/// A store of `width` bytes into the template at `off`.
fn put(
    t: &mut Descriptor,
    journal: &mut Option<Vec<Store>>,
    pc: u32,
    off: usize,
    width: u8,
    value: u32,
) {
    let n = usize::from(width);
    let bytes = value.to_le_bytes();
    if let (Some(d), Some(s)) = (t.0.get_mut(off..off + n), bytes.get(..n)) {
        d.copy_from_slice(s);
    }
    note(journal, pc, TEMPLATE_ADDRESS + off as u32, width, value);
}

fn unknown_template<T>(what: &str) -> Result<T, ActorError> {
    unsupported(format!(
        "{what}: the template at 0x0007DA44 is not held by the continuation (HP2RECS1) and no op 0x18D \
         (fn_000545C4) has set it yet"
    ))
}

fn le32(b: &[u8], o: usize, what: &str) -> Result<u32, ActorError> {
    let mut w = [0u8; 4];
    w.copy_from_slice(
        b.get(o..o + 4)
            .ok_or_else(|| ActorError::Range(format!("{what} at {o:#x}")))?,
    );
    Ok(u32::from_le_bytes(w))
}

impl Nodes {
    /// State immediately after `fn_000539D0` on the executable's zeroed node BSS, before any later
    /// node operation: no in-use nodes and free head 47, descending through next links to node 0.
    /// The template remains unknown. Calling this is an explicit component input, not a proof that
    /// the caller recovered the original initialization time or all subsequent node writes.
    pub fn fresh() -> Self {
        let mut nodes = Vec::with_capacity(NODES);
        for index in 0..NODES {
            nodes.push(Node {
                next: index.checked_sub(1),
                prev: (index + 1 < NODES).then_some(index + 1),
                owner: Owner::None,
                refs: 0,
                h0e: 0,
                descriptor: Descriptor([0; DESCRIPTOR_BYTES]),
            });
        }
        Self {
            nodes,
            used: None,
            free: NODES.checked_sub(1),
            template: None,
            journal: None,
            null_refs: 0,
            known: None,
            partial_template: None,
        }
    }

    /// The nodes from guest bytes: `nodes` holds [`NODE_COUNT`] nodes of [`NODE_BYTES`] from
    /// [`NODE_BASE`], `used` and `free` are the words at `0x0007DA30`/`0x0007DA34`, `template` the 0x44
    /// bytes at `0x0007DA44` (`None`: unknown). `owner` maps an owner word to an object-table index (0 is
    /// no owner; a word it cannot map is kept as [`Owner::Stale`], which only a free node may hold).
    /// The lists must be well formed ([`Nodes::check`]).
    pub fn from_guest(
        nodes: &[u8],
        used: u32,
        free: u32,
        template: Option<&[u8]>,
        owner: impl Fn(u32) -> Result<usize, ActorError>,
    ) -> Result<Self, ActorError> {
        if nodes.len() != NODES * NODE_LEN {
            return Err(ActorError::Range(format!(
                "descriptor nodes of {} bytes",
                nodes.len()
            )));
        }
        let link = |a: u32| -> Result<Option<usize>, ActorError> {
            if a == 0 {
                return Ok(None);
            }
            let off = (a & 0x1FFF_FFFF).wrapping_sub(NODE_BASE);
            if !off.is_multiple_of(NODE_BYTES) || off / NODE_BYTES >= NODE_COUNT {
                return Err(ActorError::Range(format!(
                    "node link {a:#x} is not a descriptor node start"
                )));
            }
            Ok(Some((off / NODE_BYTES) as usize))
        };
        let mut out = Vec::with_capacity(NODES);
        for k in 0..NODES {
            let b = nodes
                .get(k * NODE_LEN..(k + 1) * NODE_LEN)
                .ok_or_else(|| ActorError::Range("descriptor node".into()))?;
            let w = |o: usize| le32(b, o, "node word");
            let h = |o: usize| {
                u16::from_le_bytes([
                    b.get(o).copied().unwrap_or(0),
                    b.get(o + 1).copied().unwrap_or(0),
                ])
            };
            let o = w(8)?;
            out.push(Node {
                next: link(w(0)?)?,
                prev: link(w(4)?)?,
                owner: match o {
                    0 => Owner::None,
                    o => owner(o).map_or(Owner::Stale(o), Owner::Object),
                },
                refs: h(0xC),
                h0e: h(0xE),
                descriptor: Descriptor::of_node(b)?,
            });
        }
        let template = match template {
            None => None,
            Some(t) => {
                let mut d = [0u8; DESCRIPTOR_BYTES];
                if t.len() != DESCRIPTOR_BYTES {
                    return Err(ActorError::Range(format!("template of {} bytes", t.len())));
                }
                d.copy_from_slice(t);
                Some(Descriptor(d))
            }
        };
        let n = Nodes {
            nodes: out,
            used: link(used)?,
            free: link(free)?,
            template,
            journal: None,
            null_refs: 0,
            known: None,
            partial_template: None,
        };
        n.check()?;
        Ok(n)
    }

    /// The guest bytes (owner words through `owner`), for comparisons.
    pub fn to_guest(
        &self,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<GuestNodes, ActorError> {
        if self
            .known
            .as_ref()
            .is_some_and(|m| m.iter().any(|v| *v != (1u128 << NODE_LEN) - 1))
        {
            return unsupported(
                "descriptor node export contains unknown bytes; use guest_snapshot",
            );
        }
        self.encode_guest(owner)
    }
    fn encode_guest(
        &self,
        owner: impl Fn(usize) -> Result<u32, ActorError>,
    ) -> Result<GuestNodes, ActorError> {
        let mut out = Vec::with_capacity(self.nodes.len() * NODE_LEN);
        for n in &self.nodes {
            let o = match n.owner {
                Owner::None => 0,
                Owner::Object(i) => owner(i)?,
                Owner::Stale(w) => w,
            };
            out.extend_from_slice(&link_address(n.next).to_le_bytes());
            out.extend_from_slice(&link_address(n.prev).to_le_bytes());
            out.extend_from_slice(&o.to_le_bytes());
            out.extend_from_slice(&n.refs.to_le_bytes());
            out.extend_from_slice(&n.h0e.to_le_bytes());
            out.extend_from_slice(&n.descriptor.0);
        }
        Ok((
            out,
            link_address(self.used),
            link_address(self.free),
            self.template.map(|t| t.0),
        ))
    }

    fn node(&self, index: usize) -> Result<&Node, ActorError> {
        self.nodes
            .get(index)
            .ok_or_else(|| ActorError::Range(format!("descriptor node {index}")))
    }

    fn node_mut(&mut self, index: usize) -> Result<&mut Node, ActorError> {
        self.nodes
            .get_mut(index)
            .ok_or_else(|| ActorError::Range(format!("descriptor node {index}")))
    }

    /// The node indices of a list from its head (an error for a cycle or a link outside the nodes).
    pub fn list(&self, head: Option<usize>) -> Result<Vec<usize>, ActorError> {
        let mut out = Vec::new();
        let mut cur = head;
        while let Some(i) = cur {
            if out.len() >= self.nodes.len() {
                return Err(ActorError::Range(
                    "descriptor node list without an end".into(),
                ));
            }
            out.push(i);
            cur = self.node(i)?.next;
        }
        Ok(out)
    }

    /// The lists are well formed: [`NODE_COUNT`] nodes, each on exactly one of the two lists, every
    /// previous link the node before it (`None` at a head: what the unlink of `fn_0005460C` relies on),
    /// and no [`Owner::Stale`] on the list in use.
    pub fn check(&self) -> Result<(), ActorError> {
        if self.nodes.len() != NODES {
            return Err(ActorError::Range(format!(
                "{} descriptor nodes",
                self.nodes.len()
            )));
        }
        let used = self.list(self.used)?;
        let free = self.list(self.free)?;
        let mut seen = [false; NODES];
        for &k in used.iter().chain(&free) {
            match seen.get_mut(k) {
                Some(s) if !*s => *s = true,
                _ => {
                    return Err(ActorError::Range(format!(
                        "descriptor node {k} on two lists"
                    )));
                }
            }
        }
        if let Some(k) = seen.iter().position(|s| !s) {
            return Err(ActorError::Range(format!(
                "descriptor node {k} on neither list"
            )));
        }
        for l in [&used, &free] {
            let mut before = None;
            for &k in l {
                let n = self.node(k)?;
                if n.prev != before {
                    return Err(ActorError::Range(format!(
                        "descriptor node {k}: previous link {:#x}, the node before it is {:#x}",
                        link_address(n.prev),
                        link_address(before)
                    )));
                }
                before = Some(k);
            }
        }
        for &k in &used {
            if let Owner::Stale(w) = self.node(k)?.owner {
                return Err(ActorError::Range(format!(
                    "descriptor node {k} in use with owner word {w:#x}, no object of the table"
                )));
            }
        }
        Ok(())
    }

    /// Whether node `index` is on the list in use.
    pub fn is_used(&self, index: usize) -> Result<bool, ActorError> {
        self.node(index)?;
        Ok(self.list(self.used)?.contains(&index))
    }

    /// The descriptor of node `index` (`node + 0x10`, what ops `0x1A3`/`0x1A4` pass on). The guest
    /// reads it without looking at the lists, so a free node gives its bytes too ([`Nodes::is_used`]
    /// tells them apart).
    pub fn descriptor(&self, index: usize) -> Result<Descriptor, ActorError> {
        self.require_known(index, 16, DESCRIPTOR_BYTES)?;
        Ok(self.node(index)?.descriptor)
    }

    /// The current template; an error while it is unknown (before the first op `0x18D`).
    pub fn template(&self) -> Result<Descriptor, ActorError> {
        match self.template {
            Some(t) => Ok(t),
            None => unknown_template("template read"),
        }
    }

    /// The template for a change in place (op `0x1A7` runs `fn_000538E8` on it); an error while it is
    /// unknown.
    pub fn template_mut(&mut self) -> Result<&mut Descriptor, ActorError> {
        match self.template.as_mut() {
            Some(t) => Ok(t),
            None => unknown_template("template change"),
        }
    }

    /// The number of words the handler of `op` pops from the VM value stack (it pushes none); an error
    /// for an op outside this module.
    pub fn arity(op: u32) -> Result<usize, ActorError> {
        match op {
            OP_LOAD_TEMPLATE | OP_RELEASE | OP_SET_H38_STEP | OP_SET_LIFE => Ok(1),
            OP_SET_VELOCITY | OP_SET_VELOCITY_RANGE | OP_SET_CHANNEL_STEPS => Ok(3),
            _ => unsupported(format!(
                "descriptor op {op:#x} (table word {:#010x}) is not ported",
                0x0007_007Cu32.wrapping_add(4u32.wrapping_mul(op.wrapping_sub(0x45)))
            )),
        }
    }

    /// Op `op` of object `caller` (object-table index) with its popped words, deepest first (as
    /// [`crate::effects::RecordRequest::Create`]).
    pub fn apply(&mut self, op: u32, caller: usize, args: &[i32]) -> Result<(), ActorError> {
        self.apply_inner(op, caller, args, &mut None)
    }

    /// Applies an op and reports every template store of the reached `0x196`/`0x1A0` callees.
    pub fn apply_observed(
        &mut self,
        op: u32,
        caller: usize,
        args: &[i32],
        observer: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.apply_inner(op, caller, args, &mut Some(observer))
    }

    fn apply_inner(
        &mut self,
        op: u32,
        caller: usize,
        args: &[i32],
        observer: &mut Option<&mut dyn FnMut(Store)>,
    ) -> Result<(), ActorError> {
        let n = Nodes::arity(op)?;
        if args.len() != n {
            return Err(ActorError::Range(format!(
                "op {op:#x} pops {n} words, {} given",
                args.len()
            )));
        }
        let w = |k: usize| args.get(k).copied().unwrap_or(0);
        match op {
            // 0x00054B40..0x00054B50: pop; fn_000545C4(word)
            OP_LOAD_TEMPLATE => self.load_template(node_index(w(0) as u32, op)?),
            // 0x00054C70..0x00054C80: pop; owner check; fn_0005460C(word)
            OP_RELEASE if w(0) == 0 => self.release_null(caller),
            OP_RELEASE => self.release(caller, node_index(w(0) as u32, op)?),
            // 0x00054E78..0x00054EB4: $6 = top, $5 = second, $4 = lh third; sll/sra 16 (sign-extended halfwords)
            OP_SET_VELOCITY => self.set_velocity([w(0) as i16, w(1) as i16, w(2) as i16]),
            // 0x00054ED0..0x00054F0C: the same words
            OP_SET_VELOCITY_RANGE => {
                self.set_velocity_range([w(0) as i16, w(1) as i16, w(2) as i16])
            }
            // 0x00055040..0x00055084: srl 12, andi 0xFF
            OP_SET_CHANNEL_STEPS => {
                self.set_channel_steps_inner([byte12(w(0)), byte12(w(1)), byte12(w(2))], observer)
            }
            // 0x00055108..0x00055118: lh of the popped word
            OP_SET_H38_STEP => self.set_h38_step(w(0) as i16),
            // 0x000552A0..0x000552C0: srl 12, andi 0xFF
            OP_SET_LIFE => self.set_life_inner(byte12(w(0)), observer),
            _ => unsupported(format!("descriptor op {op:#x} is not ported")),
        }
    }

    fn note_with(
        observer: &mut Option<&mut dyn FnMut(Store)>,
        journal: &mut Option<Vec<Store>>,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) {
        let store = Store {
            pc,
            address,
            width,
            value: mask(value, width),
        };
        if let Some(journal) = journal {
            journal.push(store);
        }
        if let Some(observer) = observer.as_deref_mut() {
            observer(store);
        }
    }

    fn put_with(
        template: &mut Descriptor,
        journal: &mut Option<Vec<Store>>,
        observer: &mut Option<&mut dyn FnMut(Store)>,
        pc: u32,
        offset: usize,
        width: u8,
        value: u32,
    ) {
        let len = usize::from(width);
        let bytes = value.to_le_bytes();
        if let (Some(destination), Some(source)) =
            (template.0.get_mut(offset..offset + len), bytes.get(..len))
        {
            destination.copy_from_slice(source);
        }
        Self::note_with(
            observer,
            journal,
            pc,
            TEMPLATE_ADDRESS + offset as u32,
            width,
            value,
        );
    }

    fn normalize_template_flags_with(
        &mut self,
        observer: &mut Option<&mut dyn FnMut(Store)>,
    ) -> Result<(), ActorError> {
        let Nodes {
            template, journal, ..
        } = self;
        let Some(template) = template.as_mut() else {
            return unknown_template("op 0x18e (0x000538EC reads flags +0x40)");
        };
        let flags = template.flags();
        if flags & 0x0002_0007 == 0 {
            Self::put_with(
                template,
                journal,
                observer,
                0x0005_3904,
                0x40,
                4,
                flags | 0x0000_4000,
            );
        }
        let flags = template.flags();
        if flags & 0x0170_0000 == 0 {
            Self::put_with(
                template,
                journal,
                observer,
                0x0005_3920,
                0x40,
                4,
                flags | 0x0020_0000,
            );
        }
        let flags = template.flags();
        if flags & 0x0001_0000 != 0 {
            Self::put_with(
                template,
                journal,
                observer,
                0x0005_393C,
                0x40,
                4,
                flags & 0xFFFF_EFFF,
            );
        }
        Ok(())
    }

    /// `fn_000538E8`: normalize the three template-flag groups in original store order.
    pub fn normalize_template_flags(&mut self) -> Result<(), ActorError> {
        self.normalize_template_flags_with(&mut None)
    }

    /// The same `538E8` stores with each completed write exposed to the caller's observer.
    pub fn normalize_template_flags_observed(
        &mut self,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.normalize_template_flags_with(&mut Some(observe))
    }

    /// `fn_00053AB0(owner)`: allocate the free head from the template, or return the in-use head
    /// unchanged when no free node remains. The returned `None` is the original null word.
    ///
    /// The original `0x00053B30` has no null guard. Allocating the final free node therefore stops
    /// here after the descriptor/owner/reference/free-head stores, before that low-address write.
    fn allocate_with(
        &mut self,
        observer: &mut Option<&mut dyn FnMut(Store)>,
        owner: Owner,
        owner_word: u32,
    ) -> Result<Option<usize>, ActorError> {
        let Some(node) = self.free else {
            return Ok(self.used);
        };
        let template = self.template()?;
        for word in 0..DESCRIPTOR_BYTES / 4 {
            let offset = word * 4;
            let value = template.u32(offset);
            let pc = if word == DESCRIPTOR_BYTES / 4 - 1 {
                0x0005_3B14
            } else {
                0x0005_3AF0 + 4 * (word as u32 % 4)
            };
            let destination = self
                .node_mut(node)?
                .descriptor
                .0
                .get_mut(offset..offset + 4)
                .ok_or_else(|| ActorError::Range("descriptor allocation word".into()))?;
            destination.copy_from_slice(&value.to_le_bytes());
            self.mark_known(node, 16 + offset, 4);
            Self::note_with(
                observer,
                &mut self.journal,
                pc,
                node_address(node) + 0x10 + offset as u32,
                4,
                value,
            );
        }
        let next = self.node(node)?.next;
        self.node_mut(node)?.owner = owner;
        self.mark_known(node, 8, 4);
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B1C,
            node_address(node) + 8,
            4,
            owner_word,
        );
        let used = self.used;
        self.node_mut(node)?.refs = 1;
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B28,
            node_address(node) + 0xC,
            2,
            1,
        );
        self.free = next;
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B2C,
            FREE_HEAD_ADDRESS,
            4,
            link_address(next),
        );
        let Some(next) = next else {
            return unsupported(
                "op 0x18e final free-node allocation reaches 0x00053B30: original SW writes through null+4 (0x00000004), which has no owner",
            );
        };
        self.node_mut(next)?.prev = None;
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B30,
            node_address(next) + 4,
            4,
            0,
        );
        self.node_mut(node)?.next = used;
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B38,
            node_address(node),
            4,
            link_address(used),
        );
        if let Some(used) = used {
            self.node_mut(used)?.prev = Some(node);
            Self::note_with(
                observer,
                &mut self.journal,
                0x0005_3B3C,
                node_address(used) + 4,
                4,
                node_address(node),
            );
        }
        self.used = Some(node);
        Self::note_with(
            observer,
            &mut self.journal,
            0x0005_3B40,
            USED_HEAD_ADDRESS,
            4,
            node_address(node),
        );
        Ok(Some(node))
    }

    /// `fn_00053AB0(owner)`: allocate the free head from the template, or return the in-use head
    /// unchanged when no free node remains. The returned `None` is the original null word.
    pub fn allocate(&mut self, owner: Owner, owner_word: u32) -> Result<Option<usize>, ActorError> {
        self.allocate_with(&mut None, owner, owner_word)
    }

    fn create_or_share_with(
        &mut self,
        observer: &mut Option<&mut dyn FnMut(Store)>,
        owner: Owner,
        owner_word: u32,
    ) -> Result<NodeAcquisition, ActorError> {
        self.normalize_template_flags_with(observer)?;
        let template = self.template()?;
        let mut current = self.used;
        let mut visited = 0usize;
        while let Some(node) = current {
            if visited >= self.nodes.len() {
                return Err(ActorError::Range(
                    "descriptor node list without an end".into(),
                ));
            }
            if self.descriptor(node)? == template {
                let refs = self.node(node)?.refs.wrapping_add(1);
                self.node_mut(node)?.refs = refs;
                Self::note_with(
                    observer,
                    &mut self.journal,
                    0x0005_4BC0,
                    node_address(node) + 0xC,
                    2,
                    u32::from(refs),
                );
                return Ok(NodeAcquisition::Shared(node));
            }
            current = self.node(node)?.next;
            visited += 1;
        }
        if self.free.is_none() {
            return Ok(NodeAcquisition::Exhausted(self.used));
        }
        let node = self
            .allocate_with(observer, owner, owner_word)?
            .ok_or_else(|| ActorError::Range("non-null free head allocated null".into()))?;
        Ok(NodeAcquisition::Allocated(node))
    }

    /// Op `0x18E` before its wrapper's stack stores: normalize the template, share the first equal
    /// in-use descriptor, or allocate. The caller remains responsible for pushing
    /// [`NodeAcquisition::node`] at `0x00054BCC`/`0x00054BD8` or `0x00054BFC`/`0x00054C04`.
    pub fn create_or_share(
        &mut self,
        owner: Owner,
        owner_word: u32,
    ) -> Result<NodeAcquisition, ActorError> {
        self.create_or_share_with(&mut None, owner, owner_word)
    }

    /// Executes `0x18E` and reports every descriptor/node store at its actual operation.
    pub fn create_or_share_observed(
        &mut self,
        owner: Owner,
        owner_word: u32,
        observer: &mut dyn FnMut(Store),
    ) -> Result<NodeAcquisition, ActorError> {
        self.create_or_share_with(&mut Some(observer), owner, owner_word)
    }

    /// Op `0x1F3`: normalize the template once and allocate without searching for an equal descriptor.
    /// The caller owns the subsequent `0x00054C4C`/`0x00054C54` stack stores.
    pub fn create_unique_observed(
        &mut self,
        owner: Owner,
        owner_word: u32,
        observer: &mut dyn FnMut(Store),
    ) -> Result<NodeAcquisition, ActorError> {
        self.normalize_template_flags_with(&mut Some(observer))?;
        if self.free.is_none() {
            return Ok(NodeAcquisition::Exhausted(self.used));
        }
        let node = self
            .allocate_with(&mut Some(observer), owner, owner_word)?
            .ok_or_else(|| ActorError::Range("non-null free head allocated null".into()))?;
        Ok(NodeAcquisition::Allocated(node))
    }

    /// `fn_000545C4(node)` (op `0x18D`): the template becomes the node's descriptor, all 0x44 bytes, in
    /// ascending word order (`0x000545E4..0x000545F0` four times, then `0x00054608`).
    pub fn load_template(&mut self, node: usize) -> Result<(), ActorError> {
        if self.template.is_some() {
            self.partial_template = None;
        }
        // Source loads all four words before storing a group, then copies the last word alone.
        // A missing word in a later group cannot erase the stores of an earlier group.
        for offset in (0..DESCRIPTOR_BYTES).step_by(16) {
            let bytes = (DESCRIPTOR_BYTES - offset).min(16);
            self.require_known(node, 16 + offset, bytes)?;
            let src = self.node(node)?.descriptor;
            for at in (offset..offset + bytes).step_by(4) {
                let pc = if at == DESCRIPTOR_BYTES - 4 {
                    0x0005_4608
                } else {
                    0x0005_45E4 + 4 * (at as u32 / 4 % 4)
                };
                if let Some(t) = &mut self.template {
                    put(t, &mut self.journal, pc, at, 4, src.u32(at));
                } else {
                    let (t, mask) = self
                        .partial_template
                        .get_or_insert((Descriptor([0; DESCRIPTOR_BYTES]), 0));
                    put(t, &mut self.journal, pc, at, 4, src.u32(at));
                    *mask |= 0xF << at;
                }
            }
        }
        if let Some((t, _)) = self.partial_template.take() {
            self.template = Some(t);
        }
        Ok(())
    }

    /// Actual template byte validity, including the completed prefix of a failed545C4 copy.
    pub fn template_snapshot(&self) -> [Option<u8>; DESCRIPTOR_BYTES] {
        if let Some(t) = self.template {
            t.0.map(Some)
        } else if let Some((t, mask)) = self.partial_template {
            std::array::from_fn(|i| t.0.get(i).copied().filter(|_| mask & (1u128 << i) != 0))
        } else {
            [None; DESCRIPTOR_BYTES]
        }
    }

    /// `fn_000546D4(x, y, z)` (op `0x191`): velocity `+0x14/+0x16/+0x18`, ranges `+0x1A/+0x1C/+0x1E`
    /// zero, [`FLAG_RANDOM_VELOCITY`] cleared.
    pub fn set_velocity(&mut self, v: [i16; 3]) -> Result<(), ActorError> {
        let Nodes {
            template, journal, ..
        } = self;
        let Some(t) = template.as_mut() else {
            return unknown_template("op 0x191 (0x000546D8 reads flags +0x40)");
        };
        for (k, &x) in v.iter().enumerate() {
            put(
                t,
                journal,
                0x0005_46E0 + 4 * k as u32,
                0x14 + 2 * k,
                2,
                x as u16 as u32,
            );
        }
        for k in 0..3 {
            put(t, journal, 0x0005_46EC + 4 * k as u32, 0x1A + 2 * k, 2, 0);
        }
        let f = t.flags() & !FLAG_RANDOM_VELOCITY;
        put(t, journal, 0x0005_46FC, 0x40, 4, f);
        Ok(())
    }

    /// `fn_00054708(x, y, z)` (op `0x192`): per axis `k`, with `b` the signed velocity halfword
    /// `+0x14 + 2k`: for `v < b` the range `+0x1A + 2k` becomes `b - v` and the velocity `v`, else the
    /// range becomes `v - b` (16 bits); then [`FLAG_RANDOM_VELOCITY`] is set when halfword `+0x1A` or word
    /// `+0x1C` is non-zero (`0x000547A4..0x000547D0`), else cleared (`0x000547E8`).
    pub fn set_velocity_range(&mut self, v: [i16; 3]) -> Result<(), ActorError> {
        // (store of the range when v < b, store of the velocity, store of the range otherwise)
        const PCS: [(u32, u32, u32); 3] = [
            (0x0005_4724, 0x0005_4728, 0x0005_4738),
            (0x0005_4758, 0x0005_475C, 0x0005_476C),
            (0x0005_478C, 0x0005_4790, 0x0005_47A0),
        ];
        let Nodes {
            template, journal, ..
        } = self;
        let Some(t) = template.as_mut() else {
            return unknown_template("op 0x192 (0x0005470C reads velocity +0x14)");
        };
        for (k, (&x, &(pc_less_range, pc_less_base, pc_range))) in v.iter().zip(&PCS).enumerate() {
            let b = t.u16(0x14 + 2 * k);
            if x < b as i16 {
                put(
                    t,
                    journal,
                    pc_less_range,
                    0x1A + 2 * k,
                    2,
                    u32::from(b.wrapping_sub(x as u16)),
                );
                put(t, journal, pc_less_base, 0x14 + 2 * k, 2, x as u16 as u32);
            } else {
                put(
                    t,
                    journal,
                    pc_range,
                    0x1A + 2 * k,
                    2,
                    u32::from((x as u16).wrapping_sub(b)),
                );
            }
        }
        if t.u16(0x1A) != 0 || t.u32(0x1C) != 0 {
            let f = t.flags() | FLAG_RANDOM_VELOCITY;
            put(t, journal, 0x0005_47D0, 0x40, 4, f);
        } else {
            let f = t.flags() & !FLAG_RANDOM_VELOCITY;
            put(t, journal, 0x0005_47E8, 0x40, 4, f);
        }
        Ok(())
    }

    /// `fn_00054954(a, b, c)` (op `0x196`): channel steps `+0x29/+0x2A/+0x2B`; [`FLAG_FADES`] set when
    /// one of them is non-zero (word `+0x28 & 0xFFFFFF00`, `0x00054980`), else cleared (`0x00054998`).
    pub fn set_channel_steps(&mut self, s: [u8; 3]) -> Result<(), ActorError> {
        self.set_channel_steps_inner(s, &mut None)
    }

    fn set_channel_steps_inner(
        &mut self,
        s: [u8; 3],
        observer: &mut Option<&mut dyn FnMut(Store)>,
    ) -> Result<(), ActorError> {
        let Nodes {
            template, journal, ..
        } = self;
        let Some(t) = template.as_mut() else {
            return unknown_template("op 0x196 (0x00054960 reads word +0x28)");
        };
        for (k, &x) in s.iter().enumerate() {
            Self::put_with(
                t,
                journal,
                observer,
                0x0005_4954 + 4 * k as u32,
                0x29 + k,
                1,
                u32::from(x),
            );
        }
        if t.u32(0x28) & 0xFFFF_FF00 != 0 {
            let f = t.flags() | FLAG_FADES;
            Self::put_with(t, journal, observer, 0x0005_4980, 0x40, 4, f);
        } else {
            let f = t.flags() & !FLAG_FADES;
            Self::put_with(t, journal, observer, 0x0005_4998, 0x40, 4, f);
        }
        Ok(())
    }

    /// `fn_000549E8(v)` (op `0x199`): halfword `+0x32`, which the constructor copies to the record's
    /// step of `+0x38`.
    pub fn set_h38_step(&mut self, v: i16) -> Result<(), ActorError> {
        let Nodes {
            template, journal, ..
        } = self;
        let Some(t) = template.as_mut() else {
            return unknown_template("op 0x199 (0x000549E8 writes +0x32)");
        };
        put(t, journal, 0x0005_49E8, 0x32, 2, v as u16 as u32);
        Ok(())
    }

    /// `fn_00054A84(v)` (op `0x1A0`): life `+0x2C`, its random range `+0x2D` zero.
    pub fn set_life(&mut self, v: u8) -> Result<(), ActorError> {
        self.set_life_inner(v, &mut None)
    }

    fn set_life_inner(
        &mut self,
        v: u8,
        observer: &mut Option<&mut dyn FnMut(Store)>,
    ) -> Result<(), ActorError> {
        let Nodes {
            template, journal, ..
        } = self;
        let Some(t) = template.as_mut() else {
            return unknown_template("op 0x1A0 (0x00054A84 writes +0x2C)");
        };
        Self::put_with(t, journal, observer, 0x0005_4A84, 0x2C, 1, u32::from(v));
        Self::put_with(t, journal, observer, 0x0005_4A88, 0x2D, 1, 0);
        Ok(())
    }

    /// Null op `0x18F` (`54C88`, `5460C..54620`), limited to ADR 0054's BIOS words.
    /// The wrapping halfword store happens even when the subsequent null unlink is refused.
    pub fn release_null(&mut self, _caller: usize) -> Result<(), ActorError> {
        // BIOS_WORD_08 is outside physical RAM, hence outside every caller object.
        let _owner = BIOS_WORD_08;
        self.null_refs = self.null_refs.wrapping_sub(1);
        note(
            &mut self.journal,
            0x0005_4618,
            0xC,
            2,
            u32::from(self.null_refs),
        );
        if self.null_refs == 0 {
            return unsupported(
                "65536th release of null descriptor node: 0x00054628 would unlink address 0",
            );
        }
        Ok(())
    }

    /// Op `0x18F` of object `caller` on `node` (`0x00054C68`): the owner word becomes 0 when it is the
    /// caller (`0x00054C88..0x00054C98`), then [`Nodes::unreference`]. Checked before anything changes.
    pub fn release(&mut self, caller: usize, node: usize) -> Result<(), ActorError> {
        self.check_unreference(node)?;
        self.require_known(node, 8, 4)?;
        if self.node(node)?.owner == Owner::Object(caller) {
            self.node_mut(node)?.owner = Owner::None;
            note(&mut self.journal, 0x0005_4C98, node_address(node) + 8, 4, 0);
        }
        self.unreference(node)
    }

    /// What [`Nodes::unreference`] refuses: no references (the guest wraps the count), or a last
    /// reference of a node that is not on the list in use where its links say (the guest's unlink would
    /// corrupt the lists).
    fn check_unreference(&self, node: usize) -> Result<(), ActorError> {
        self.require_known(node, 12, 2)?;
        let n = self.node(node)?;
        if n.refs == 0 {
            return unsupported(format!(
                "release of descriptor node {node} ({:#x}) without references (0x00054614 wraps +0x0C to 0xFFFF; a second release, not reached)",
                node_address(node)
            ));
        }
        if n.refs == 1 {
            let used = self.list(self.used)?;
            let at = used.iter().position(|&k| k == node).ok_or_else(|| {
                ActorError::Range(format!(
                    "last release of descriptor node {node} ({:#x}), which is not on the list in use",
                    node_address(node)
                ))
            })?;
            let before = at.checked_sub(1).and_then(|p| used.get(p).copied());
            if n.prev != before || n.next != used.get(at + 1).copied() {
                return Err(ActorError::Range(format!(
                    "descriptor node {node}: links {:#x}/{:#x} are not its neighbours on the list in use",
                    link_address(n.next),
                    link_address(n.prev)
                )));
            }
        }
        Ok(())
    }

    /// `fn_0005460C(node)`: the reference count `+0x0C` one lower (`0x00054618`); at 0 the node leaves
    /// the list in use (head or previous node `+0x00`, next node `+0x04`) and becomes the free head
    /// (its `+0x04` = 0, `+0x00` = the old free head, whose `+0x04` becomes the node).
    pub fn unreference(&mut self, node: usize) -> Result<(), ActorError> {
        self.check_unreference(node)?;
        let n = *self.node(node)?;
        let a = node_address(node);
        let refs = n.refs.wrapping_sub(1);
        self.node_mut(node)?.refs = refs;
        note(&mut self.journal, 0x0005_4618, a + 0xC, 2, u32::from(refs));
        if refs != 0 {
            return Ok(());
        }
        // 0x00054628..0x00054654: the previous node's next, or the head in use
        match n.prev {
            None => {
                self.used = n.next;
                note(
                    &mut self.journal,
                    0x0005_4640,
                    USED_HEAD_ADDRESS,
                    4,
                    link_address(n.next),
                );
            }
            Some(p) => {
                self.node_mut(p)?.next = n.next;
                note(
                    &mut self.journal,
                    0x0005_4654,
                    node_address(p),
                    4,
                    link_address(n.next),
                );
            }
        }
        // 0x00054658..0x00054670: the next node's previous
        if let Some(x) = n.next {
            self.node_mut(x)?.prev = n.prev;
            note(
                &mut self.journal,
                0x0005_4670,
                node_address(x) + 4,
                4,
                link_address(n.prev),
            );
        }
        // 0x00054674..0x00054688: push on the free list
        let free = self.free;
        {
            let m = self.node_mut(node)?;
            m.prev = None;
            m.next = free;
        }
        note(&mut self.journal, 0x0005_4678, a + 4, 4, 0);
        note(&mut self.journal, 0x0005_4680, a, 4, link_address(free));
        if let Some(f) = free {
            self.node_mut(f)?.prev = Some(node);
            note(&mut self.journal, 0x0005_4684, node_address(f) + 4, 4, a);
        }
        self.free = Some(node);
        note(&mut self.journal, 0x0005_4688, FREE_HEAD_ADDRESS, 4, a);
        Ok(())
    }
}

#[cfg(test)]
mod null_release_tests {
    use super::*;

    #[test]
    #[allow(clippy::unwrap_used)]
    fn null_release_wraps_without_changing_owner_or_lists() {
        let mut nodes = Nodes::fresh();
        let before = nodes.clone();
        nodes.journal = Some(Vec::new());
        for (caller, expected) in [(0, 0xFFFF), (47, 0xFFFE)] {
            nodes.apply(OP_RELEASE, caller, &[0]).unwrap();
            assert_eq!(nodes.null_refs, expected);
            assert_eq!(nodes.nodes, before.nodes);
            assert_eq!((nodes.used, nodes.free), (before.used, before.free));
        }
        assert_eq!(
            nodes.journal,
            Some(vec![
                Store {
                    pc: 0x54618,
                    address: 0xC,
                    width: 2,
                    value: 0xFFFF
                },
                Store {
                    pc: 0x54618,
                    address: 0xC,
                    width: 2,
                    value: 0xFFFE
                },
            ])
        );
        assert!(nodes.apply(OP_LOAD_TEMPLATE, 0, &[0]).is_err());
        assert!(nodes.apply(OP_RELEASE, 0, &[4]).is_err());
        assert_eq!(nodes.null_refs, 0xFFFE);
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn null_release_65536_stores_zero_before_refusing_unlink() {
        let mut nodes = Nodes::fresh();
        for _ in 0..65535 {
            nodes.release_null(0).unwrap();
        }
        assert_eq!(nodes.null_refs, 1);
        nodes.journal = Some(Vec::new());
        assert!(matches!(
            nodes.release_null(0),
            Err(ActorError::Unsupported { .. })
        ));
        assert_eq!(nodes.null_refs, 0);
        assert_eq!(
            nodes.journal,
            Some(vec![Store {
                pc: 0x54618,
                address: 0xC,
                width: 2,
                value: 0,
            }])
        );
        assert_eq!(nodes.nodes, Nodes::fresh().nodes);
    }
}
