//! The actor visibility of the draw pass: the bits `[obj+0xA0] & 0x8800` that the slice reads
//! (property 25 `([obj+0xA0] & 0x8800) == 0`, the skip conditions `0x18000`/`0x880` of the object,
//! physics and post phases, the object search in visibility mode), computed from the `PORT` and `DPSX`
//! chunks of the WAD and the frame's camera.
//!
//! In the state-2 update `fn_000292C0` the tick loop `fn_00028B80` and the eye `fn_00024C64`
//! (`0x00029314`) are followed by `fn_00028D7C` (`0x0002931C`; skipped when `[0x0007DBB8] == 10` or
//! `[0x0007DBD0] == 3`, `0x00028D80..0x00028DA4`): the view matrices `fn_00013D40`, the frustum edges
//! `fn_0001A9D0`, with a camera object `[0x0007DCAC]` the builder chooser `fn_0001EB5C`
//! (`fn_0001B034` when `[gp+0x4D0] == 0` and `[0x0007E500] != 0`, else the static builder
//! `fn_0001B788`), `fn_000485CC`, and `fn_0003BD1C` -> `fn_00022AB0` -> the actor pass `fn_00020270`.
//! The bits written at the end of a frame are read by the ticks of the next one. No other code
//! changes them between the pass and those ticks.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | `PORT` chunk: sector count `[0x0007E500]`, portal count `[0x0007F70C]`, 32-byte portals `[0x000802C8]`, 12-byte sectors `[0x00080404]`, cell list `[0x0007E540]`; portal sector indices become pointers | `0x00017E58..0x00017EC8`, `fn_0005A788` | [`PortChunk`] |
//! | zone byte of every cell: zeroed `[hdr+0xC]` bytes, then per sector its byte `+1` for its cell entries | `0x00018EF8..0x00018FF4` | [`Visibility::zones`] |
//! | draw range `[0x0007E4CC]`: the last `[hdr+0x1C]` record with `+0x1E & 8` at level load, `((r40 & 1) + 2) << ((r40 >> 1) + 8) + r3C` | `0x0001886C..0x000188D8`, `fn_000486B4` `0x0004872C..0x00048798` | [`Visibility::range`] |
//! | `[0x00080230]` = `(h * 3) >> 1` of `fn_00013B74(0xA0)` at boot | `0x00010430`, `0x00013B74..0x00013B8C` | [`SCREEN_WORD`] |
//! | inverse view matrix `[0x0007F6E4]`: `fn_000639B8(-pitch, -yaw, -0x800)`, `TR = eye` | `fn_00013D40` `0x00013E48..0x00013E64`, `fn_000639B8` | [`inverse_matrix`] |
//! | frustum: `RotTrans` of the eye and four far corners, degenerate test, left/right edge vectors | `fn_0001A9D0`, `fn_000655FC` | [`frustum`] |
//! | camera sector: `[[hdr+0x48] + 4 * cell]`, 0 when not below the sector count | `fn_0005A7F8` | [`Visibility::sector_at`] |
//! | region queue through the portals, traversal stamp `[gp+0x13BC]` | `fn_0005AD34`, `fn_0005A86C` | [`regions`] |
//! | cell marks: a cell of a region is marked when a bounding corner of one of its elements is on the non-positive side of a region line | `fn_0001B034` `0x0001B264..0x0001B4A0` | [`marks`] |
//! | the actor bits: `0x800` first, `0x8800` for another zone, `0x800` (old `0x8000` kept) for an unmarked cell, `0x8800` out of range (`fn_00023CD0`), else both cleared | `fn_00020270` `0x0002034C..0x00020470` | [`actor_bits`] |
//!
//! Integer rules: products are the low words of `mult`/`multu`, sums wrap (`addu`/`subu`), shifts
//! are arithmetic where the instructions use `sra`. The five `RotTrans` products use the GTE model of
//! task 012 ([`hp2_potter_static_world::gte`]).
//!
//! State: the sector records' byte `+0` (the stamp of the last traversal that queued the sector)
//! has one explicit owner. A legacy continuation reads and writes the original PORT buffer at the
//! start of its script heap (the initial `[0x000802C8] - 8`).
//! A native loader installs only the initial stamps from its checked PORT resource; that path never
//! aliases the constructor frame heap and needs no guest PORT address. The stamp counter `[gp+0x13BC]` is
//! [`crate::world::Engine::traversal_stamp`]. One original selection call also produces the static
//! items and persistent cell-mark transitions. The continuation has no absolute guest mark, so the
//! native grid uses its own epoch starting from zero rather than importing a reference counter.
//! Consumers compare the persistent halfwords with that epoch, including retained cells when the
//! fallback leaves it unchanged or the native counter wraps. This does not establish the original
//! checkpoint's missing mark/grid initialization or equality of its later stale-mark aliases.
//!
//! Not covered (each stops the frame with [`ActorError::Unsupported`]): the skipped pass
//! (`[0x0007DBB8] == 10`), a `DPSX` world without the per-cell sector table (`flags & 0x1000`), a
//! sector with more than six portals. Objects of the second list `[0x0007DCC0]` get the same bits
//! from `+0x34..+0x3C` (`0x000228BC..0x000229EC`); the continuation holds no such object and no
//! covered consumer reads them, so they are not modelled.

use std::collections::BTreeMap;

use hp2_potter_static_world::Executable;
use hp2_potter_static_world::dpsx::DpsxWorld;
use hp2_potter_static_world::gte::Gte;

use crate::camera::{Camera, RCOSSIN_TABLE};
use crate::props;
use crate::world::{ObjectEntry, World};
use crate::{ActorError, unsupported};

/// Bytes of a portal record (`0x00017EA8`: `<< 5`).
pub const PORTAL_BYTES: usize = 32;
/// Bytes of a sector record (`0x00017E8C..0x00017E94`: `* 12`).
pub const SECTOR_BYTES: usize = 12;
/// The portal indices a 12-byte sector record holds (`+6..+0xB`, read as `[sector + 6 + i]` by
/// `fn_0005A86C` `0x0005A898`).
pub const MAX_SECTOR_PORTALS: usize = 6;
/// Regions `fn_0005AD34` processes at most (`0x0005AE7C`: `slti 0x32`).
pub const MAX_REGIONS: usize = 50;
/// `[0x00080230]`: `fn_00013B74(0xA0)` (`0x00010430`, `0x00010434`) stores `(0xA0 * 3) >> 1`
/// (`0x00013B78..0x00013B8C`). The only other writers are `fn_00024C1C` (also `0xA0`), `fn_00013B98`
/// and the script op of `fn_000467E4`; none runs in the covered movement windows.
pub const SCREEN_WORD: i32 = (0xA0 * 3) >> 1;
/// The far corners of `fn_0001A9D0` (`0x0001AA34..0x0001AAB4`): `x = ±0x6400`, `y = ±0x2EE0`,
/// `z = [0x00080230] * 50` stored as a halfword.
const CORNERS: [(i16, i16); 4] = [
    (-0x6400, 0x2EE0),
    (0x6400, 0x2EE0),
    (0x6400, -0x2EE0),
    (-0x6400, -0x2EE0),
];

fn rd_u32(b: &[u8], o: usize, what: &str) -> Result<u32, ActorError> {
    let s = o
        .checked_add(4)
        .and_then(|e| b.get(o..e))
        .ok_or_else(|| ActorError::Range(format!("{what}: word at {o:#x} beyond the data")))?;
    let mut w = [0u8; 4];
    w.copy_from_slice(s);
    Ok(u32::from_le_bytes(w))
}

fn rd_u16(b: &[u8], o: usize, what: &str) -> Result<u16, ActorError> {
    let s = o
        .checked_add(2)
        .and_then(|e| b.get(o..e))
        .ok_or_else(|| ActorError::Range(format!("{what}: halfword at {o:#x} beyond the data")))?;
    let mut w = [0u8; 2];
    w.copy_from_slice(s);
    Ok(u16::from_le_bytes(w))
}

fn rd_u8(b: &[u8], o: usize, what: &str) -> Result<u8, ActorError> {
    b.get(o)
        .copied()
        .ok_or_else(|| ActorError::Range(format!("{what}: byte at {o:#x} beyond the data")))
}

/// One sector record (12 bytes).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Sector {
    /// `+0` as stored in the file; at run time the traversal stamp (kept in the heap, not here).
    pub file_stamp: u8,
    /// `+1`: the zone byte (`0x00018FAC`, and `[0x0007F280]` in `fn_0005AD34`).
    pub zone: u8,
    /// `+2`: number of cell list entries (`0x00018F7C`, `0x0001B2BC`).
    pub cell_count: u8,
    /// `+4`: the first cell list entry (`0x00018F80`, `0x0001B274`).
    pub cell_start: u16,
    /// `+6 + i` for `i < [+3]`: the portal indices (`fn_0005A86C` `0x0005A888..0x0005A89C`).
    pub portals: Vec<u8>,
}

/// One portal record (32 bytes); `+0x18..+0x20` are not read by the covered code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Portal {
    /// `+0`, `+4`: the two sectors (indices in the file, pointers after `fn_0005A788`).
    pub sectors: [u32; 2],
    /// `+8`, `+0xC`: the first end (x, z) in units of 128.
    pub a: [i32; 2],
    /// `+0x10`, `+0x14`: the second end.
    pub b: [i32; 2],
}

/// The `PORT` chunk as the loader lays it out in its buffer (`0x00017E58..0x00017EC8`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PortChunk {
    /// The portals (`[0x000802C8]` = buffer + 8).
    pub portals: Vec<Portal>,
    /// The sectors (`[0x00080404]` = portals + 32 * portal count).
    pub sectors: Vec<Sector>,
    /// Byte offset of the sector records in the chunk.
    pub sectors_offset: usize,
    /// The cell list (`[0x0007E540]` = sectors + 12 * sector count), halfwords up to the chunk end;
    /// its extent comes from the chunk length, every sector's run is checked against it.
    pub cells: Vec<u16>,
}

impl PortChunk {
    /// Decodes the chunk (`bytes` = the chunk data as `fn_00010CF4` reads it, length from the chunk's
    /// length word). Counts and ranges are checked before anything is allocated.
    pub fn parse(bytes: &[u8]) -> Result<Self, ActorError> {
        const W: &str = "PORT chunk";
        let ns = rd_u32(bytes, 0, W)? as usize;
        let np = rd_u32(bytes, 4, W)? as usize;
        let sectors_offset = np
            .checked_mul(PORTAL_BYTES)
            .and_then(|v| v.checked_add(8))
            .ok_or_else(|| ActorError::Range(format!("{W}: {np} portals")))?;
        let cells_offset = ns
            .checked_mul(SECTOR_BYTES)
            .and_then(|v| v.checked_add(sectors_offset))
            .ok_or_else(|| ActorError::Range(format!("{W}: {ns} sectors")))?;
        if cells_offset > bytes.len() {
            return Err(ActorError::Range(format!(
                "{W}: {np} portals and {ns} sectors need {cells_offset:#x} bytes, the chunk has {:#x}",
                bytes.len()
            )));
        }
        let mut portals = Vec::with_capacity(np);
        for p in 0..np {
            let o = 8 + PORTAL_BYTES * p;
            let s = [rd_u32(bytes, o, W)?, rd_u32(bytes, o + 4, W)?];
            if s.iter().any(|&i| i as usize >= ns) {
                return Err(ActorError::Range(format!(
                    "{W}: portal {p} joins sectors {s:?} of {ns}"
                )));
            }
            let i = |k: usize| rd_u32(bytes, o + k, W).map(|v| v as i32);
            portals.push(Portal {
                sectors: s,
                a: [i(8)?, i(0xC)?],
                b: [i(0x10)?, i(0x14)?],
            });
        }
        let ncells = (bytes.len() - cells_offset) / 2;
        let mut sectors = Vec::with_capacity(ns);
        for s in 0..ns {
            let o = sectors_offset + SECTOR_BYTES * s;
            let count = usize::from(rd_u8(bytes, o + 3, W)?);
            if count > MAX_SECTOR_PORTALS {
                return unsupported(format!(
                    "{W}: sector {s} lists {count} portals, more than its record holds"
                ));
            }
            let mut list = Vec::with_capacity(count);
            for i in 0..count {
                let p = rd_u8(bytes, o + 6 + i, W)?;
                if usize::from(p) >= np {
                    return Err(ActorError::Range(format!(
                        "{W}: sector {s} names portal {p} of {np}"
                    )));
                }
                list.push(p);
            }
            let sector = Sector {
                file_stamp: rd_u8(bytes, o, W)?,
                zone: rd_u8(bytes, o + 1, W)?,
                cell_count: rd_u8(bytes, o + 2, W)?,
                cell_start: rd_u16(bytes, o + 4, W)?,
                portals: list,
            };
            if usize::from(sector.cell_start) + usize::from(sector.cell_count) > ncells {
                return Err(ActorError::Range(format!(
                    "{W}: sector {s} cell entries {}..{} beyond the {ncells} of the list",
                    sector.cell_start,
                    usize::from(sector.cell_start) + usize::from(sector.cell_count)
                )));
            }
            sectors.push(sector);
        }
        let cells = (0..ncells)
            .map(|k| rd_u16(bytes, cells_offset + 2 * k, W))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(PortChunk {
            portals,
            sectors,
            sectors_offset,
            cells,
        })
    }

    /// The byte offset of sector `s`'s record in the chunk (and in the guest buffer).
    pub fn sector_offset(&self, s: usize) -> usize {
        self.sectors_offset + SECTOR_BYTES * s
    }
}

/// The bounding corners of a world mesh the builder tests (`lh` of header `+8/+0xC`, `+0x10/+0x14`,
/// `+0x28/+0x2C`, `+0x30/+0x34`, `0x0001B3B0..0x0001B3E8`).
pub type Corners = [[i16; 2]; 4];

/// An element as the builder reads it: `[rec+8]` (x), `[rec+0x10]` (z), the mesh index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ElementBox {
    /// `[rec+8]`.
    pub x: i32,
    /// `[rec+0x10]`.
    pub z: i32,
    /// `[[hdr+0x4C] + 4 * e]`.
    pub mesh: u32,
}

/// The owner of the mutable sector traversal stamps.
///
/// A continuation keeps the original PORT buffer at the start of its script heap. A native world
/// instead installs stamps decoded from its checked PORT resource; it has no PORT heap allocation
/// and needs no guest buffer address or relocated portal pointers.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum PortStampOwner {
    /// Sector byte `+0` is read from and written to [`World::heap`] at [`Visibility::heap_offset`].
    LegacyHeap,
    /// Sector byte `+0` is owned here, initialized from the reaching native loader's PORT resource.
    Native(Vec<u8>),
}

/// Native PORT zone storage. Absent means18EFC skipped allocation; no byte may be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Zones {
    /// Actual allocated and populated zone bytes.
    Allocated(Vec<u8>),
    /// Zero sectors: the previous guest selector is stale and owns no storage here.
    Absent,
}
impl From<Vec<u8>> for Zones {
    fn from(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            Self::Absent
        } else {
            Self::Allocated(bytes)
        }
    }
}
impl std::ops::Deref for Zones {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Allocated(bytes) => bytes,
            Self::Absent => &[],
        }
    }
}
impl hp2_checkpoint::Snapshot for Zones {
    fn encode(&self, e: &mut hp2_checkpoint::Encoder) -> Result<(), hp2_checkpoint::Error> {
        match self {
            Self::Allocated(bytes) => hp2_checkpoint::Snapshot::encode(bytes, e),
            Self::Absent => hp2_checkpoint::Snapshot::encode(&Vec::<u8>::new(), e),
        }
    }
    fn decode(d: &mut hp2_checkpoint::Decoder<'_>) -> Result<Self, hp2_checkpoint::Error> {
        Ok(Vec::<u8>::decode(d)?.into())
    }
}

/// The data the pass reads, built once from the chunks.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Visibility {
    /// The `PORT` chunk.
    pub port: PortChunk,
    /// `[hdr+0x10]`: cells per row.
    pub width: u32,
    /// `[hdr+0xC]`: cells.
    pub cell_count: u32,
    /// The zone byte of every cell (`[0x0007E4C8]`).
    pub zones: Zones,
    /// `[hdr+0x48]`: the sector of every cell (the `flags & 0x1000` layout, `0x000187A4..0x000187C0`: its
    /// count at `-4`).
    pub cell_sectors: Vec<i32>,
    /// The elements of every cell in node-chain order (`[hdr+0x40]`).
    pub cell_elements: Vec<Vec<u32>>,
    /// The elements.
    pub elements: Vec<ElementBox>,
    /// The bounding corners of every world mesh (`[0x0007F1D0] + 0x68 * i`).
    pub meshes: Vec<Corners>,
    /// `[0x0007E4CC]`.
    pub range: i32,
    /// `DPSX` offset of the environment record `[0x0007E0F8]` the range comes from.
    pub environment: u32,
    /// Initial/legacy `[0x00080230]`; native runtime reads its live Engine.words owner.
    pub screen: i32,
    /// Legacy heap byte offset of the `PORT` buffer. Native stamp ownership has no guest offset.
    pub heap_offset: u32,
    /// The single owner used by both portal traversal implementations. Continuation constructors
    /// leave this as [`PortStampOwner::LegacyHeap`]; native loaders use [`Visibility::install_native_port`].
    pub stamp_owner: std::cell::RefCell<PortStampOwner>,
}

impl Visibility {
    fn selection_port(&self) -> hp2_potter_static_world::selection::PortChunk {
        hp2_potter_static_world::selection::PortChunk {
            portals: self
                .port
                .portals
                .iter()
                .map(|portal| hp2_potter_static_world::selection::Portal {
                    sectors: portal.sectors,
                    a: portal.a,
                    b: portal.b,
                })
                .collect(),
            sectors: self
                .port
                .sectors
                .iter()
                .map(|sector| hp2_potter_static_world::selection::Sector {
                    zone: sector.zone,
                    cell_count: sector.cell_count,
                    cell_start: sector.cell_start,
                    portals: sector.portals.clone(),
                })
                .collect(),
            cells: self.port.cells.clone(),
        }
    }

    /// Builds the pass's data from the `PORT` chunk and the decoded `DPSX` chunk (`dpsx` as read,
    /// `state` the words the loaded buffer holds differently, see [`World::dpsx_state`]).
    pub fn new(
        port: &[u8],
        dpsx: &[u8],
        parsed: &DpsxWorld,
        state: &BTreeMap<u32, u32>,
    ) -> Result<Self, ActorError> {
        let port = PortChunk::parse(port)?;
        let word = |o: usize| -> Result<u32, ActorError> {
            match state.get(&(o as u32)) {
                Some(v) => Ok(*v),
                None => rd_u32(dpsx, o, "DPSX"),
            }
        };
        let half = |o: usize| -> Result<i16, ActorError> {
            Ok((word(o & !3)? >> ((o & 2) * 8)) as u16 as i16)
        };
        let hdr = parsed.world_header;
        let width = word(hdr + 0x10)?;
        let cell_count = word(hdr + 0xC)?;
        let cells = cell_count as usize;
        if parsed.grid.cells.len() != cells {
            return Err(ActorError::Range(format!(
                "DPSX: {} grid cells, the header has {cells}",
                parsed.grid.cells.len()
            )));
        }
        // 0x00018EF8..0x00018FF4: zero [hdr+0xC] bytes, then every sector's zone into its cells.
        let mut zones = if port.sectors.is_empty() {
            Vec::new()
        } else {
            vec![0u8; cells]
        };
        for (s, sector) in port.sectors.iter().enumerate() {
            for k in 0..usize::from(sector.cell_count) {
                let c = usize::from(
                    port.cells
                        .get(usize::from(sector.cell_start) + k)
                        .copied()
                        .unwrap_or(u16::MAX),
                );
                let z = zones.get_mut(c).ok_or_else(|| {
                    ActorError::Range(format!("PORT: sector {s} lists cell {c} of {cells}"))
                })?;
                *z = sector.zone;
            }
        }
        if parsed.flags & 0x1000 == 0 {
            return unsupported(
                "DPSX world without the per-cell sector table (flags & 0x1000, 0x000187A4)",
            );
        }
        let table = parsed
            .relocations
            .get(&((hdr + 0x48) as u32))
            .copied()
            .flatten()
            .ok_or_else(|| ActorError::Range("DPSX: [hdr+0x48] not relocated".into()))?
            as usize;
        let n = word(
            table
                .checked_sub(4)
                .ok_or_else(|| ActorError::Range("DPSX: [hdr+0x48] at the chunk start".into()))?,
        )? as usize;
        if table
            .checked_add(n.saturating_mul(4))
            .is_none_or(|e| e > dpsx.len())
        {
            return Err(ActorError::Range(format!(
                "DPSX: the {n}-word cell sector table at {table:#x} beyond the chunk"
            )));
        }
        let cell_sectors = (0..n)
            .map(|k| word(table + 4 * k).map(|v| v as i32))
            .collect::<Result<Vec<_>, _>>()?;
        let elements = parsed
            .elements
            .iter()
            .map(|e| {
                Ok(ElementBox {
                    x: word(e.record_range.start + 8)? as i32,
                    z: word(e.record_range.start + 0x10)? as i32,
                    mesh: e.mesh,
                })
            })
            .collect::<Result<Vec<_>, ActorError>>()?;
        let meshes = parsed
            .meshes
            .iter()
            .map(|m| {
                let h = m.header_range.start;
                let c = |o: usize| -> Result<[i16; 2], ActorError> {
                    Ok([half(h + o)?, half(h + o + 4)?])
                };
                Ok([c(8)?, c(0x10)?, c(0x28)?, c(0x30)?])
            })
            .collect::<Result<Vec<_>, ActorError>>()?;
        // 0x0001886C..0x000188D0: the last [hdr+0x1C] record (0x54 bytes, [hdr+0x18] of them) with
        // +0x1E & 8 becomes [0x0007E0F8]; fn_000486B4 (0x000188D4) derives the range from it.
        let records = usize::from(half(hdr + 0x18)? as u16);
        let first = parsed
            .relocations
            .get(&((hdr + 0x1C) as u32))
            .copied()
            .flatten()
            .ok_or_else(|| ActorError::Range("DPSX: [hdr+0x1C] not relocated".into()))?
            as usize;
        let mut environment = None;
        for k in 0..records {
            let r = first + 0x54 * k;
            if half(r + 0x1E)? as u16 & 8 != 0 {
                environment = Some(r);
            }
        }
        let Some(env) = environment else {
            return unsupported(
                "no [hdr+0x1C] record with +0x1E & 8: [0x0007E0F8] not set at load",
            );
        };
        let r40 = word(env + 0x40)? as i32;
        let r3c = word(env + 0x3C)? as i32;
        let range = ((r40 & 1) + 2)
            .wrapping_shl(((r40 >> 1) + 8) as u32 & 31)
            .wrapping_add(r3c);
        Ok(Visibility {
            port,
            width,
            cell_count,
            zones: zones.into(),
            cell_sectors,
            cell_elements: parsed.grid.cells.clone(),
            elements,
            meshes,
            range,
            environment: env as u32,
            screen: SCREEN_WORD,
            heap_offset: 0,
            stamp_owner: std::cell::RefCell::new(PortStampOwner::LegacyHeap),
        })
    }

    /// Installs the reaching native loader's checked PORT resource as the stamp owner.
    ///
    /// The complete decoded chunk must equal the chunk used to build this visibility state,
    /// including its initial sector stamps. Only those stamps become mutable native state. Portal
    /// sector words remain decoded indices: `fn_0005A788` relocates them to guest pointers, but the
    /// native algorithms use indices and therefore need neither those pointers nor a guest base.
    /// A failed install leaves the previous owner unchanged; a second install is rejected.
    pub fn install_native_port(&self, resource: &[u8]) -> Result<(), ActorError> {
        let parsed = PortChunk::parse(resource)?;
        if parsed != self.port {
            return Err(ActorError::Range(
                "native PORT resource differs from the visibility chunk".into(),
            ));
        }
        let stamps = parsed
            .sectors
            .iter()
            .map(|sector| sector.file_stamp)
            .collect();
        let mut owner = self
            .stamp_owner
            .try_borrow_mut()
            .map_err(|_| ActorError::Range("native PORT stamp owner is already borrowed".into()))?;
        if matches!(&*owner, PortStampOwner::Native(_)) {
            return Err(ActorError::Range(
                "native PORT resource is already installed".into(),
            ));
        }
        *owner = PortStampOwner::Native(stamps);
        Ok(())
    }

    fn read_stamp(&self, world: &World, sector: usize) -> Result<u8, ActorError> {
        let owner = self
            .stamp_owner
            .try_borrow()
            .map_err(|_| ActorError::Range("PORT stamp owner is mutably borrowed".into()))?;
        match &*owner {
            PortStampOwner::LegacyHeap => world.heap.u8(self.stamp_offset(sector)),
            PortStampOwner::Native(stamps) => stamps
                .get(sector)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("native PORT stamp for sector {sector}"))),
        }
    }

    fn write_stamp(&self, world: &mut World, sector: usize, stamp: u8) -> Result<(), ActorError> {
        let mut owner = self
            .stamp_owner
            .try_borrow_mut()
            .map_err(|_| ActorError::Range("PORT stamp owner is already borrowed".into()))?;
        match &mut *owner {
            PortStampOwner::LegacyHeap => world.heap.set_u8(self.stamp_offset(sector), stamp),
            PortStampOwner::Native(stamps) => {
                let slot = stamps.get_mut(sector).ok_or_else(|| {
                    ActorError::Range(format!("native PORT stamp for sector {sector}"))
                })?;
                *slot = stamp;
                Ok(())
            }
        }
    }

    /// Reads every sector stamp from the active owner, without substituting heap or resource data.
    pub fn sector_stamps(&self, world: &World) -> Result<Vec<u8>, ActorError> {
        (0..self.port.sectors.len())
            .map(|sector| self.read_stamp(world, sector))
            .collect()
    }

    /// The grid cell of a position: `[hdr+0x10] * (z >> 12) + (x >> 12)` (`mult`, `addu`), checked
    /// against the cell count before it indexes anything.
    pub fn cell(&self, x: i32, z: i32) -> Result<u32, ActorError> {
        let c = (self.width as i32)
            .wrapping_mul(z >> 12)
            .wrapping_add(x >> 12);
        if c < 0 || c as u32 >= self.cell_count {
            return unsupported(format!(
                "position ({x}, {z}) outside the {}-cell grid (cell {c})",
                self.cell_count
            ));
        }
        Ok(c as u32)
    }

    /// `fn_0005A7F8(x, z)`: the sector of the cell, 0 when the table entry is not below the sector
    /// count (`sltu`, `0x0005A838`).
    pub fn sector_at(&self, x: i32, z: i32) -> Result<usize, ActorError> {
        let c = self.cell(x, z)?;
        let v = *self
            .cell_sectors
            .get(c as usize)
            .ok_or_else(|| ActorError::Range(format!("cell {c} beyond the cell sector table")))?;
        Ok(if (v as u32 as usize) < self.port.sectors.len() {
            v as usize
        } else {
            0
        })
    }

    /// Legacy heap offset of sector `s`'s stamp byte; native stamps have no guest offset.
    pub fn stamp_offset(&self, s: usize) -> u32 {
        self.heap_offset + self.port.sector_offset(s) as u32
    }

    /// Checks that `heap` (the legacy continuation's script heap from its start) holds this chunk's
    /// buffer: equal to the chunk except the portal words `+0/+4` (`fn_0005A788`: `heap_base + sector
    /// offset`) and the sectors' byte `+0` (the traversal stamps). Returns the stamps. Native mode
    /// rejects this continuation-only operation before reading the supplied heap.
    pub fn check_heap_copy(
        &self,
        heap: &[u8],
        chunk: &[u8],
        heap_base: u32,
    ) -> Result<Vec<u8>, ActorError> {
        let owner = self
            .stamp_owner
            .try_borrow()
            .map_err(|_| ActorError::Range("PORT stamp owner is mutably borrowed".into()))?;
        if matches!(&*owner, PortStampOwner::Native(_)) {
            return Err(ActorError::Range(
                "continuation PORT heap check after native installation".into(),
            ));
        }
        drop(owner);
        let copy = heap.get(..chunk.len()).ok_or_else(|| {
            ActorError::Range("continuation: script heap shorter than the PORT chunk".into())
        })?;
        let mut expected = chunk.to_vec();
        for (p, portal) in self.port.portals.iter().enumerate() {
            for (k, &s) in portal.sectors.iter().enumerate() {
                let o = 8 + PORTAL_BYTES * p + 4 * k;
                let v = heap_base + self.port.sector_offset(s as usize) as u32;
                if let Some(b) = expected.get_mut(o..o + 4) {
                    b.copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        let mut stamps = Vec::with_capacity(self.port.sectors.len());
        for s in 0..self.port.sectors.len() {
            let o = self.port.sector_offset(s);
            let b = copy.get(o).copied().unwrap_or(0);
            if let Some(e) = expected.get_mut(o) {
                *e = b;
            }
            stamps.push(b);
        }
        if let Some(k) = (0..chunk.len()).find(|&k| copy.get(k) != expected.get(k)) {
            return Err(ActorError::Range(format!(
                "continuation: the script heap does not start with the PORT buffer (byte {k:#x})"
            )));
        }
        Ok(stamps)
    }
}

fn rcossin(exe: &Executable, i: i32) -> Result<u32, ActorError> {
    let b = exe.bytes_at(RCOSSIN_TABLE + 4 * (i as u32 & 0xFFF), 4)?;
    Ok(u32::from_le_bytes([
        b.first().copied().unwrap_or(0),
        b.get(1).copied().unwrap_or(0),
        b.get(2).copied().unwrap_or(0),
        b.get(3).copied().unwrap_or(0),
    ]))
}

/// The sine and cosine `fn_000639B8` takes for one angle: the table entry of `|a| & 0xFFF`, the
/// sine negated for a negative angle (`0x000639B8..0x00063A18`).
fn sin_cos(exe: &Executable, a: i16) -> Result<(i32, i32), ActorError> {
    let v = i32::from(a);
    let w = rcossin(exe, if v < 0 { v.wrapping_neg() } else { v })?;
    let s = i32::from(w as u16 as i16);
    Ok((if v < 0 { s.wrapping_neg() } else { s }, (w as i32) >> 16))
}

/// `fn_000639B8(angles)` (`0x000639B8..0x00063C40`): the rotation matrix written by the CPU
/// (`multu` low words `>> 12`, halfword stores).
pub fn rot_matrix_639b8(exe: &Executable, angles: [i16; 3]) -> Result<[i16; 9], ActorError> {
    let (sx, cx) = sin_cos(exe, angles[0])?;
    let (sy, cy) = sin_cos(exe, angles[1])?;
    let (sz, cz) = sin_cos(exe, angles[2])?;
    let m = |a: i32, b: i32| a.wrapping_mul(b) >> 12;
    let sxsy = m(sx, sy);
    let sycx = m(sy, cx);
    Ok([
        m(cy, cz) as i16,
        m(sxsy, cz).wrapping_sub(m(sz, cx)) as i16,
        m(sycx, cz).wrapping_add(m(sx, sz)) as i16,
        m(sz, cy) as i16,
        m(sxsy, sz).wrapping_add(m(cx, cz)) as i16,
        m(sycx, sz).wrapping_sub(m(sx, cz)) as i16,
        sy.wrapping_neg() as i16,
        m(sx, cy) as i16,
        m(cx, cy) as i16,
    ])
}

/// `[0x0007F6E4]` of `fn_00013D40`: `fn_000639B8(-pitch, -yaw, -0x800)` (`0x00013DC4..0x00013DCC`,
/// `0x00013DDC`, `0x00013E48..0x00013E58`) with `TR = eye` (`fn_00063988`, `0x00013E5C..0x00013E64`).
pub fn inverse_matrix(
    exe: &Executable,
    camera: &Camera,
) -> Result<([i16; 9], [i32; 3]), ActorError> {
    let m = rot_matrix_639b8(
        exe,
        [
            camera.pitch.wrapping_neg(),
            camera.yaw.wrapping_neg(),
            -0x800,
        ],
    )?;
    Ok((m, camera.eye))
}

/// What `fn_0001A9D0` leaves for the builder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frustum {
    /// The inverse view matrix `[0x0007F6E4]` (rotation; its translation is the eye).
    pub inverse: [i16; 9],
    /// The five `RotTrans` results: the eye point and the four far corners (`TR = eye >> 1`).
    pub points: [[i32; 3]; 5],
    /// `[gp+0x4D0]`: set when the four corner triangles around the eye point all turn the same way.
    pub degenerate: bool,
    /// `[gp+0x16EC..]` (x, y, z): the left edge vector, doubled; `None` when degenerate.
    pub left: Option<[i32; 3]>,
    /// `[gp+0x16FC..]` (x, y, z): the right edge vector, doubled.
    pub right: Option<[i32; 3]>,
}

/// `fn_0001A9D0`: `RotTrans` (`fn_000655FC`, GTE `RT` with `sf = 1`) of `(0, 0, 0)` and the four
/// corners `(±0x6400, ±0x2EE0, [0x00080230] * 50)` by `[0x0007F6E4]` with its translation halved
/// (`0x0001AA48..0x0001AA94`, `0x0001AB00..0x0001AB28`); the degenerate test
/// (`0x0001AC00..0x0001AE4C`); from the corners relative to the eye point (x and z only,
/// `0x0001AE60..0x0001AE98`) the left edge (the first corner, replaced by a corner with
/// `left.x * c.z - c.x * left.z < 0`) and the right edge (replaced when that product with `right` is
/// positive), both doubled (`0x0001AEAC..0x0001B014`). The bounding box `[0x0007E4DC..]` it also
/// writes is not read by the covered code.
pub fn frustum(exe: &Executable, camera: &Camera, screen: i32) -> Result<Frustum, ActorError> {
    let (inverse, eye) = inverse_matrix(exe, camera)?;
    let z = screen.wrapping_mul(50) as i16;
    let mut gte = Gte {
        rt: inverse,
        tr: eye.map(|e| e >> 1),
        ..Gte::default()
    };
    let mut points = [[0i32; 3]; 5];
    let vectors = [
        [0, 0, 0],
        [CORNERS[0].0, CORNERS[0].1, z],
        [CORNERS[1].0, CORNERS[1].1, z],
        [CORNERS[2].0, CORNERS[2].1, z],
        [CORNERS[3].0, CORNERS[3].1, z],
    ];
    for (p, v) in points.iter_mut().zip(vectors) {
        gte.ir = v;
        *p = gte.mvmva_rt_ir_tr(true);
    }
    let [p0, p1, p2, p3, p4] = points;
    // (P[i] - P0) and (P[i+1] - P[i]) for i = 1..4, P[5] = P[1] (0x0001ACA4..0x0001AD3C).
    let turns = [(p1, p2), (p2, p3), (p3, p4), (p4, p1)].map(|(a, b)| {
        let (dx, dz) = (a[0].wrapping_sub(p0[0]), a[2].wrapping_sub(p0[2]));
        let (ex, ez) = (b[0].wrapping_sub(a[0]), b[2].wrapping_sub(a[2]));
        ex.wrapping_mul(dz).wrapping_sub(dx.wrapping_mul(ez))
    });
    let degenerate = turns.iter().all(|&t| t >= 0) || turns.iter().all(|&t| t <= 0);
    if degenerate {
        return Ok(Frustum {
            inverse,
            points,
            degenerate,
            left: None,
            right: None,
        });
    }
    let rel =
        |p: [i32; 3]| -> [i32; 3] { [p[0].wrapping_sub(p0[0]), p[1], p[2].wrapping_sub(p0[2])] };
    let cross = |e: [i32; 3], c: [i32; 3]| {
        e[0].wrapping_mul(c[2])
            .wrapping_sub(c[0].wrapping_mul(e[2]))
    };
    let mut left = rel(p1);
    let mut right = left;
    for p in [p2, p3, p4] {
        let c = rel(p);
        if cross(left, c) < 0 {
            left = c;
        }
        if cross(right, c) > 0 {
            right = c;
        }
    }
    Ok(Frustum {
        inverse,
        points,
        degenerate,
        left: Some(left.map(|v| v.wrapping_shl(1))),
        right: Some(right.map(|v| v.wrapping_shl(1))),
    })
}

/// A line `a * x + b * z + c` over positions in units of 128.
pub type Line = [i32; 3];

/// One record of the region queue at `0x000871C4` (28 bytes): the sector and two lines through
/// the camera; a point is inside a line's half-plane where the line is negative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    /// The sector (index; the guest stores the record pointer).
    pub sector: usize,
    /// `+4..+0xC`.
    pub first: Line,
    /// `+0x10..+0x18`.
    pub second: Line,
}

fn eval(l: Line, x: i32, z: i32) -> i32 {
    x.wrapping_mul(l[0])
        .wrapping_add(z.wrapping_mul(l[1]))
        .wrapping_add(l[2])
}

/// The line `(a, b, -a * cx7 - b * cz7)` through the camera `(cx7, cz7)`.
fn through(a: i32, b: i32, cx7: i32, cz7: i32) -> Line {
    [
        a,
        b,
        a.wrapping_neg()
            .wrapping_mul(cx7)
            .wrapping_sub(b.wrapping_mul(cz7)),
    ]
}

/// The line through the camera along `(dx, dz)` in the form of `fn_0005AD34`'s first line
/// (`a = dz >> 7`, `b = -(dx >> 7)`) or, with `second`, of its second line (`a = -(dz >> 7)`,
/// `b = dx >> 7`): `0x0005AD7C..0x0005AE4C`, and `fn_0005A86C` `0x0005ABC0..0x0005AC30` for the
/// lines through a portal's ends.
fn camera_line(dx: i32, dz: i32, cx7: i32, cz7: i32, second: bool) -> Line {
    let (a, b) = if second {
        ((dz >> 7).wrapping_neg(), dx >> 7)
    } else {
        (dz >> 7, (dx >> 7).wrapping_neg())
    };
    through(a, b, cx7, cz7)
}

/// `fn_0005AD34` with `fn_0005A86C`: the region queue from the camera's sector through the portals.
/// The camera sector gets the current stamp; a portal leads to the sector on its other side unless
/// that sector already holds the current stamp (`0x0005A8F8..0x0005A904`), the portal crosses the
/// region (one of its ends, or the pair of ends, on the negative side of both lines,
/// `0x0005A90C..0x0005AADC`) and lies ahead of the camera (the line `(m02 >> 3, -(m00 >> 3))` of the
/// view matrix: an end positive, or both zero, `0x0005AAE8..0x0005AB5C`). The new region's lines go
/// through the camera and the portal's ends (ordered by their cross product), each replaced by the
/// parent's when that is narrower (`0x0005AC34..0x0005ACD4`); the sector gets the stamp. At most
/// [`MAX_REGIONS`] records are processed; the stamp counter is incremented at the end. Returns the
/// processed regions.
pub fn regions(
    world: &mut World,
    vis: &Visibility,
    camera_xz: [i32; 2],
    left: [i32; 3],
    right: [i32; 3],
    view: &[i16; 9],
) -> Result<Vec<Region>, ActorError> {
    let [cx, cz] = camera_xz;
    let (cx7, cz7) = (cx >> 7, cz >> 7);
    let stamp = world.engine.traversal_stamp;
    let start = vis.sector_at(cx, cz)?;
    vis.write_stamp(world, start, stamp)?;
    // 0x0005ADCC..0x0005AE4C: the line (m02 >> 3, -(m00 >> 3)) of [0x0007F404] through the camera.
    let near = through(
        i32::from(view[2]) >> 3,
        (i32::from(view[0]) >> 3).wrapping_neg(),
        cx7,
        cz7,
    );
    let mut queue = vec![Region {
        sector: start,
        first: camera_line(left[0], left[2], cx7, cz7, false),
        second: camera_line(right[0], right[2], cx7, cz7, true),
    }];
    let mut k = 0;
    loop {
        let cur = *queue
            .get(k)
            .ok_or_else(|| ActorError::Range("region queue".into()))?;
        let sector = vis
            .port
            .sectors
            .get(cur.sector)
            .ok_or_else(|| ActorError::Range(format!("sector {}", cur.sector)))?;
        for &p in &sector.portals {
            let portal = *vis
                .port
                .portals
                .get(usize::from(p))
                .ok_or_else(|| ActorError::Range(format!("portal {p}")))?;
            let [s0, s1] = portal.sectors;
            let other = if s0 as usize != cur.sector { s0 } else { s1 } as usize;
            if vis.read_stamp(world, other)? == stamp {
                continue;
            }
            let (f, s) = (cur.first, cur.second);
            let [x0, z0] = portal.a;
            let [x1, z1] = portal.b;
            let crosses = (eval(f, x0, z0) < 0 && eval(s, x0, z0) < 0)
                || (eval(f, x1, z1) < 0 && eval(s, x1, z1) < 0)
                || (eval(f, x0, z0) < 0 && eval(s, x1, z1) < 0)
                || (eval(f, x1, z1) < 0 && eval(s, x0, z0) < 0);
            if !crosses {
                continue;
            }
            let (n0, n1) = (eval(near, x0, z0), eval(near, x1, z1));
            if !(n0 > 0 || n1 > 0 || (n0 == 0 && n1 == 0)) {
                continue;
            }
            let mut d0 = [(x0 << 7).wrapping_sub(cx), (z0 << 7).wrapping_sub(cz)];
            let mut d1 = [(x1 << 7).wrapping_sub(cx), (z1 << 7).wrapping_sub(cz)];
            if d0[0]
                .wrapping_mul(d1[1])
                .wrapping_sub(d0[1].wrapping_mul(d1[0]))
                < 0
            {
                std::mem::swap(&mut d0, &mut d1);
            }
            let mut first = camera_line(d0[0], d0[1], cx7, cz7, false);
            let mut second = camera_line(d1[0], d1[1], cx7, cz7, true);
            if first[0]
                .wrapping_mul(f[1])
                .wrapping_sub(f[0].wrapping_mul(first[1]))
                > 0
            {
                first = f;
            }
            if second[0]
                .wrapping_mul(s[1])
                .wrapping_sub(s[0].wrapping_mul(second[1]))
                < 0
            {
                second = s;
            }
            vis.write_stamp(world, other, stamp)?;
            queue.push(Region {
                sector: other,
                first,
                second,
            });
            if queue.len() > MAX_REGIONS {
                return unsupported(format!(
                    "more than {MAX_REGIONS} regions queued (the queue at 0x000871C4)"
                ));
            }
        }
        k += 1;
        if k == queue.len() || k >= MAX_REGIONS {
            break;
        }
    }
    world.engine.traversal_stamp = stamp.wrapping_add(1);
    queue.truncate(k);
    Ok(queue)
}

/// `fn_0001B034` `0x0001B264..0x0001B4A0`: per region, the cell entries of its sector; a cell is
/// marked when for one of its elements one bounding corner `((x + (m20 >> 1) + cx) >> 7,
/// (z + (m22 >> 1) + cz) >> 7)` is not positive on the first or on the second line of the region.
/// Returns the marked cells in ascending order.
pub fn marks(
    vis: &Visibility,
    regions: &[Region],
    view: &[i16; 9],
) -> Result<Vec<u32>, ActorError> {
    let (dx, dz) = (i32::from(view[6]) >> 1, i32::from(view[8]) >> 1);
    let mut marked = vec![false; vis.cell_count as usize];
    for r in regions {
        let sector = vis
            .port
            .sectors
            .get(r.sector)
            .ok_or_else(|| ActorError::Range(format!("sector {}", r.sector)))?;
        for j in 0..usize::from(sector.cell_count) {
            let c = *vis
                .port
                .cells
                .get(usize::from(sector.cell_start) + j)
                .ok_or_else(|| ActorError::Range("PORT cell list".into()))?
                as usize;
            let elements = vis.cell_elements.get(c).ok_or_else(|| {
                ActorError::Range(format!("cell {c} beyond the {}-cell grid", vis.cell_count))
            })?;
            for &e in elements {
                let el = vis
                    .elements
                    .get(e as usize)
                    .ok_or_else(|| ActorError::Range(format!("element {e}")))?;
                let corners = vis
                    .meshes
                    .get(el.mesh as usize)
                    .ok_or_else(|| ActorError::Range(format!("mesh {}", el.mesh)))?;
                let (x, z) = (el.x.wrapping_add(dx), el.z.wrapping_add(dz));
                let seen = corners.iter().any(|&[ox, oz]| {
                    let s1 = x.wrapping_add(i32::from(ox)) >> 7;
                    let s0 = z.wrapping_add(i32::from(oz)) >> 7;
                    eval(r.first, s1, s0) <= 0 || eval(r.second, s1, s0) <= 0
                });
                if seen && let Some(m) = marked.get_mut(c) {
                    *m = true;
                }
            }
        }
    }
    Ok(marked
        .iter()
        .enumerate()
        .filter(|(_, m)| **m)
        .map(|(c, _)| c as u32)
        .collect())
}

/// Which test of `fn_00020270` decided an object's bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Branch {
    /// The cell's zone differs from the camera's (`0x000203C4..0x000203D0`): `| 0x8800`.
    Zone,
    /// The cell is not marked (`0x000203F4..0x00020414`): `| 0x800`, the old `0x8000` kept.
    Mark,
    /// `fn_00023CD0` found an axis farther than the range (`0x00020428..0x00020448`): `| 0x8800`.
    Range,
    /// Visible (`0x0002044C..0x00020470`): `& !0x8800`.
    Visible,
}

/// The pass's result for one object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjectBits {
    /// Object-table index.
    pub object: usize,
    /// The cell of its draw position `+0x78/+0x80`.
    pub cell: u32,
    /// The cell's known zone byte, absent for zero sectors or an unknown off-grid byte.
    pub zone: Option<u8>,
    /// The deciding test.
    pub branch: Branch,
    /// `[obj+0xA0]` after the pass.
    pub a0: u32,
}

/// What one frame's pass did (for verification and diagnostics).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassReport {
    /// `fn_0001A9D0`.
    pub frustum: Frustum,
    /// The camera object's x/z the builder and the pass use.
    pub camera_xz: [i32; 2],
    /// The traversal stamp the frame used.
    pub stamp: u8,
    /// The processed regions.
    pub regions: Vec<Region>,
    /// Original ordered static items and their declared transitions from the same builder pass.
    pub selection: hp2_potter_static_world::selection::SelectionOutput,
    /// The marked cells.
    pub marked: Vec<u32>,
    /// The zone byte of the camera's cell.
    pub camera_zone: u8,
    /// `fn_00023CD0`'s bound: `[0x0007E4CC] + 0x800`.
    pub range: i32,
    /// Every object of the list, in list order.
    pub objects: Vec<ObjectBits>,
    /// ADR 0044 decisions emitted during this frame, without retaining earlier frames.
    pub offgrid: Vec<OffgridCell>,
}

/// `fn_00023CD0(p, r)`: an axis of `p - eye` above `r` or below `-r` (`slt`).
pub fn out_of_range(p: [i32; 3], eye: [i32; 3], r: i32) -> bool {
    p.iter().zip(eye).any(|(&p, e)| {
        let d = p.wrapping_sub(e);
        r < d || d < r.wrapping_neg()
    })
}

fn set_actor_bits(world: &mut World, object: usize, bits: u32) -> Result<(), ActorError> {
    let block = match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(a)) => {
            let a = *a;
            &mut world.actor_mut(a)?.obj
        }
        Some(ObjectEntry::Static(b)) => b,
        _ => return Err(ActorError::Range(format!("object {object}"))),
    };
    block.set_u32(0xA0, bits)
}

fn actor_out_of_range(
    world: &World,
    object: usize,
    eye: [i32; 3],
    range: i32,
) -> Result<bool, ActorError> {
    // 23CD0 returns immediately on the first failing axis; later unknown bytes are not read.
    for (offset, origin) in [0x78, 0x7C, 0x80].into_iter().zip(eye) {
        let p = props::object_word(world, object, offset)?.int("draw range position")?;
        let distance = p.wrapping_sub(origin);
        if range < distance || distance < range.wrapping_neg() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Read-only bytes retained by the native PORT loader, before pointer relocation.
/// Sector stamps and relocated pointers are read from their current owners instead.
#[derive(Clone, Copy)]
pub struct PortAlias<'a> {
    /// Actual allocation produced by the native loader.
    pub base: u32,
    /// Complete file bytes copied by10CF4, not padded host memory.
    pub bytes: &'a [u8],
}

/// ADR 0044: an unknown off-grid byte selected the source's hidden-object branch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OffgridCell {
    /// Source load instruction (203BC zone or203E4 mark).
    pub pc: u32,
    /// Object-table index at this load.
    pub object: usize,
    /// Wrapping unsigned source cell index, outside the grid.
    pub cell: u32,
    /// Exact guest address whose byte or halfword was unknown.
    pub address: u32,
}

/// A visibility store or an ADR 0044 branch decision at its actual producer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Completed camera-zone store.
    Store(crate::effect_nodes::Store),
    /// Unknown off-grid byte; no memory value was invented or written.
    Offgrid(OffgridCell),
}

enum CellByte {
    Known(u8),
    Unknown { address: u32 },
}

// 203B8..203BC adds the cell without a bounds test. Lockhart's HermCharmEffect leaves the
// zone allocation and reaches the adjacent frame allocator's live header (task 060).
fn actor_zone(
    world: &World,
    vis: &Visibility,
    cell: u32,
    port: Option<PortAlias<'_>>,
) -> Result<CellByte, ActorError> {
    if cell < vis.cell_count {
        return vis
            .zones
            .get(cell as usize)
            .copied()
            .map(CellByte::Known)
            .ok_or_else(|| ActorError::Range(format!("203BC zone of cell {cell}")));
    }
    if let Some(&zone) = vis.zones.get(cell as usize) {
        return Ok(CellByte::Known(zone));
    }
    let address = world.engine.word(0x7E4C8)?.wrapping_add(cell);
    if let Some(offset) = address
        .checked_sub(world.guest.dpsx_base)
        .filter(|offset| (*offset as usize) < world.dpsx.len())
    {
        return world.dpsx_u8(offset).map(CellByte::Known);
    }
    if let Some(port) = port
        && let Some(offset) = address.checked_sub(port.base)
        && let Some(&byte) = port.bytes.get(offset as usize)
    {
        // 10CF4 copied the whole PORT. 5A788 relocates only each portal's first two
        // words; traversal subsequently changes only sector +0. Preserve those live writes.
        let sectors = port
            .base
            .checked_add(u32::try_from(vis.port.sectors_offset).map_err(|_| {
                ActorError::Range("PORT sector offset beyond guest address space".into())
            })?)
            .ok_or_else(|| ActorError::Range("PORT sector base overflow".into()))?;
        if let Some(relative) = address.checked_sub(sectors)
            && ((relative / SECTOR_BYTES as u32) as usize) < vis.port.sectors.len()
            && relative.is_multiple_of(SECTOR_BYTES as u32)
        {
            return vis
                .read_stamp(world, (relative / SECTOR_BYTES as u32) as usize)
                .map(CellByte::Known);
        }
        if offset >= 8 && (offset as usize) < vis.port.sectors_offset {
            let relative = offset - 8;
            let lane = relative % PORTAL_BYTES as u32;
            if lane < 8 {
                let portal = vis
                    .port
                    .portals
                    .get((relative / PORTAL_BYTES as u32) as usize)
                    .ok_or_else(|| ActorError::Range("PORT alias portal index".into()))?;
                let index = portal
                    .sectors
                    .get((lane / 4) as usize)
                    .ok_or_else(|| ActorError::Range("PORT alias sector word".into()))?;
                let pointer = index
                    .checked_mul(SECTOR_BYTES as u32)
                    .and_then(|delta| sectors.checked_add(delta))
                    .ok_or_else(|| {
                        ActorError::Range("PORT alias sector pointer overflow".into())
                    })?;
                return Ok(CellByte::Known((pointer >> ((lane & 3) * 8)) as u8));
            }
        }
        return Ok(CellByte::Known(byte));
    }
    if let Some(frames) = world.heap.frame_blocks() {
        let header = frames.metadata_word(address & !3).map_err(|error| {
            ActorError::Range(format!("203BC frame metadata at {address:#x}: {error}"))
        })?;
        if let Some(word) = header {
            return Ok(CellByte::Known((word >> ((address & 3) * 8)) as u8));
        }
        use crate::initial_objects::FrameError;
        return match frames.read_byte(address) {
            Ok(byte) => Ok(CellByte::Known(byte)),
            Err(
                FrameError::UninitializedPayload { .. }
                | FrameError::ReleasedGuestAddress { .. }
                | FrameError::UnknownGuestAddress { .. },
            ) => Ok(CellByte::Unknown { address }),
            Err(error) => Err(ActorError::Range(format!(
                "203BC zone alias at {address:#x}: {error}"
            ))),
        };
    }
    Ok(CellByte::Unknown { address })
}

/// `fn_00020270` `0x0002034C..0x00020470` over the list `[0x0007DCB8]` (the object table in list
/// order; removed actors are no longer linked): `0x800` is set first; the zone byte of the cell of
/// `+0x78/+0x80` against the camera's (with sectors only); then the mark of the cell; then
/// `fn_00023CD0(+0x78, [0x0007E4CC] + 0x800)` against the eye; the drawing that follows a visible
/// object does not write `[obj+0xA0]`. The original unchecked zone load can leave its allocation;
/// only live DPSX bytes, actual native PORT bytes and known frame payload/header bytes are
/// accepted for that alias. Unknown off-grid bytes select a hidden branch under ADR 0044.
pub fn actor_bits(
    world: &mut World,
    vis: &Visibility,
    marked: &[u32],
    camera_zone: u8,
) -> Result<Vec<ObjectBits>, ActorError> {
    actor_bits_with_port(world, vis, marked, camera_zone, None)
}

/// Actor visibility with the native loader's retained PORT owner for unchecked aliases.
pub fn actor_bits_with_port(
    world: &mut World,
    vis: &Visibility,
    marked: &[u32],
    camera_zone: u8,
    port: Option<PortAlias<'_>>,
) -> Result<Vec<ObjectBits>, ActorError> {
    actor_bits_observed(world, vis, marked, camera_zone, port, None, |_| {})
}

/// Actor visibility with native zone/mark owners and immediate ADR 0044 observations.
pub fn actor_bits_observed(
    world: &mut World,
    vis: &Visibility,
    marked: &[u32],
    camera_zone: u8,
    port: Option<PortAlias<'_>>,
    mark_tail: Option<&crate::effect_draw::NativeMarkTail>,
    mut observe: impl FnMut(OffgridCell),
) -> Result<Vec<ObjectBits>, ActorError> {
    let eye = world.engine.camera_eye;
    let r = vis.range.wrapping_add(0x800);
    let mut out = Vec::new();
    for object in world.object_order.clone() {
        if matches!(world.objects.get(object), Some(ObjectEntry::Removed)) {
            continue;
        }
        let a0 = props::object_word(world, object, 0xA0)?.int("draw visibility flags")? as u32;
        // 20370 completes before the position loads at 20374/20388, even on a later error.
        set_actor_bits(world, object, a0 | 0x800)?;
        let z = props::object_word(world, object, 0x80)?.int("draw visibility z")?;
        let x = props::object_word(world, object, 0x78)?.int("draw visibility x")?;
        let cell = vis
            .width
            .wrapping_mul((z >> 12) as u32)
            .wrapping_add((x >> 12) as u32);
        //203A4 branches over the zone-selector load and LBU when7E500 is zero.
        let mut unknown_zone = false;
        let zone = if vis.port.sectors.is_empty() {
            None
        } else {
            match actor_zone(world, vis, cell, port)? {
                CellByte::Known(zone) => Some(zone),
                CellByte::Unknown { address } => {
                    observe(OffgridCell {
                        pc: 0x203BC,
                        object,
                        cell,
                        address,
                    });
                    unknown_zone = true;
                    None
                }
            }
        };
        let cell_marked = if unknown_zone || zone.is_some_and(|zone| zone != camera_zone) {
            false // 203CC skips the mark read entirely.
        } else if cell < vis.cell_count {
            marked.binary_search(&cell).is_ok()
        } else {
            // 203DC..203E4 does wrapping pointer arithmetic, without a grid-bounds test.
            // M003's train starts at negative Z: the preceding halfword belongs to the
            // current DPSX tail. Read that live owner, never invent an out-of-grid mark.
            let address = world
                .engine
                .word(0x80354)?
                .wrapping_add(cell.wrapping_mul(2));
            if !address.is_multiple_of(2) {
                return Err(ActorError::Range("203E4 unaligned halfword".into()));
            }
            let mark = if let Some(offset) =
                address.checked_sub(world.guest.dpsx_base).filter(|offset| {
                    offset
                        .checked_add(1)
                        .is_some_and(|last| (last as usize) < world.dpsx.len())
                }) {
                Some(world.dpsx_i16(offset)? as u16)
            } else if !world.world_light_requested
                && let Some(tail) = mark_tail
            {
                match (
                    tail.known_byte(address),
                    tail.known_byte(address.wrapping_add(1)),
                ) {
                    (Some(low), Some(high)) => Some(u16::from_le_bytes([low, high])),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(mark) = mark {
                mark == world.engine.current_mark
            } else {
                observe(OffgridCell {
                    pc: 0x203E4,
                    object,
                    cell,
                    address,
                });
                false
            }
        };
        let (branch, bits) = if unknown_zone || zone.is_some_and(|zone| zone != camera_zone) {
            (Branch::Zone, a0 | 0x8800)
        } else if !cell_marked {
            (Branch::Mark, a0 | 0x800)
        } else if actor_out_of_range(world, object, eye, r)? {
            (Branch::Range, a0 | 0x8800)
        } else {
            // 20458 loads the model pointer before the 20470 delay-slot flags store.
            props::object_word(world, object, 0xCC)?;
            (Branch::Visible, a0 & !0x8800)
        };
        set_actor_bits(world, object, bits)?;
        out.push(ObjectBits {
            object,
            cell,
            zone,
            branch,
            a0: bits,
        });
    }
    Ok(out)
}

/// The visibility and static-item part of `fn_00028D7C` for one frame. One original builder pass
/// supplies ordered static items, cell marks, portal stamps and the actor visibility inputs.
pub fn draw_pass(world: &mut World, camera: &Camera) -> Result<PassReport, ActorError> {
    draw_pass_observed(world, camera, |_| {})
}

/// The draw pass with the completed `5AEFC` camera-zone store reported at its reaching producer.
/// The observer covers this scalar store only, not every selection or actor-bit mutation.
pub fn draw_pass_observed(
    world: &mut World,
    camera: &Camera,
    observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<PassReport, ActorError> {
    draw_pass_with_port_observed(world, camera, None, observe)
}

/// Draw pass with the native loader's retained PORT bytes for unchecked zone reads.
pub fn draw_pass_with_port_observed(
    world: &mut World,
    camera: &Camera,
    port: Option<PortAlias<'_>>,
    mut observe: impl FnMut(crate::effect_nodes::Store),
) -> Result<PassReport, ActorError> {
    draw_pass_with_owners_observed(world, camera, port, None, |event| {
        if let Event::Store(store) = event {
            observe(store);
        }
    })
}

/// Native draw pass using live PORT and 1EC18 owners, observing stores and hidden branches.
pub fn draw_pass_with_owners_observed(
    world: &mut World,
    camera: &Camera,
    port: Option<PortAlias<'_>>,
    mark_tail: Option<&crate::effect_draw::NativeMarkTail>,
    mut observe: impl FnMut(Event),
) -> Result<PassReport, ActorError> {
    use hp2_potter_static_world::draw::{Matrix, quarter_turns};
    use hp2_potter_static_world::selection::{
        PortalInput, SelectionInput, ZoneInput, apply_mark_transitions, select_original_observed,
    };

    if world.engine.word(0x0007_DBB8)? == 10 {
        return unsupported("fn_00028D7C skipped ([0x0007DBB8] == 10, 0x00028D8C)");
    }
    if world.engine.word(0x0007_DBD0)? == 3 {
        return unsupported("fn_00028D7C skipped ([0x0007DBD0] == 3, 0x00028DA0)");
    }
    let vis = world.visibility.clone();
    // Native scripts can change13B74's scalar after loading. The legacy continuation keeps
    // this value in Visibility; native InitialMemory history requires its actual global writer.
    let screen_word = if world.progress_history.is_some() {
        world.engine.words.read(0x1AA8C, 0x80230, 4)? as i32
    } else {
        world
            .engine
            .words
            .get(&0x80230)
            .map_or(vis.screen, |v| v as i32)
    };
    let frustum = frustum(&world.exe, camera, screen_word)?;
    let c = world.camera;
    let w = |off: u32| -> Result<i32, ActorError> {
        props::object_word(world, c, off)?.int("camera object position")
    };
    let camera_xz = [w(0x34)?, w(0x3C)?];
    let stamp = world.engine.traversal_stamp;
    let (inverse, eye) = inverse_matrix(&world.exe, camera)?;
    let rotations = quarter_turns(&world.exe)?;
    let static_world = world.static_world.clone();
    let element_words_14 = static_world
        .elements
        .iter()
        .map(|element| {
            let offset = u32::try_from(element.record_range.start)
                .map_err(|_| ActorError::Range("static element record offset".into()))?
                .checked_add(0x14)
                .ok_or_else(|| ActorError::Range("static element word 14 offset".into()))?;
            world.dpsx_u32(offset).map(|value| value as i32)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let sector_stamps = vis.sector_stamps(world)?;
    let selection_port = vis.selection_port();
    let mut input = SelectionInput::from_camera(
        Matrix {
            m: camera.rotation,
            t: camera.translation,
        },
        camera.eye,
        camera_xz,
        Matrix { m: inverse, t: eye },
        world.engine.static_screen,
        world.engine.static_far,
        screen_word,
        if vis.port.sectors.is_empty() {
            None
        } else {
            Some(ZoneInput { cells: &vis.zones })
        },
        world.engine.current_mark,
    );
    input.portals = Some(PortalInput {
        port: &selection_port,
        cell_sectors: &vis.cell_sectors,
        sector_stamps: &sector_stamps,
        traversal_stamp: stamp,
    });
    input.element_words_14 = Some(&element_words_14);
    input.portal_distance_limit = world.engine.static_portal_distance_limit;
    let selection = select_original_observed(&static_world, &rotations, &input, |traversal| {
        for write in &traversal.sector_stamps {
            vis.write_stamp(world, write.sector, write.stamp)?;
        }
        // 5AEC4 reads the selected sector's +1 byte. It is not inferred from actor visibility
        // or the camera-cell zone table, whose overlapping sectors can yield a different byte.
        let store = crate::effect_nodes::Store {
            pc: 0x5AEFC,
            address: 0x7F280,
            width: 4,
            value: u32::from(traversal.zone),
        };
        world
            .engine
            .words
            .write(store.pc, store.address, store.width, store.value)?;
        observe(Event::Store(store));
        world.engine.traversal_stamp = traversal.next_stamp;
        Ok::<_, ActorError>(())
    })?;
    if let Some(next) = selection.transitions.current_mark {
        world.engine.current_mark = next;
    }
    apply_mark_transitions(
        &selection.transitions.cell_marks,
        &mut world.static_cell_marks,
    )?;
    let marked = world
        .static_cell_marks
        .iter()
        .enumerate()
        .filter(|(_, mark)| **mark == world.engine.current_mark)
        .map(|(cell, _)| {
            u32::try_from(cell).map_err(|_| ActorError::Range("cell-mark index beyond u32".into()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let regions = selection
        .regions
        .iter()
        .map(|region| Region {
            sector: region.sector,
            first: region.first,
            second: region.second,
        })
        .collect();
    //202AC establishes the stack byte to zero;202B0 skips the camera-zone LBU for no sectors.
    let camera_zone = if vis.port.sectors.is_empty() {
        0
    } else {
        let camera_cell = vis.cell(camera_xz[0], camera_xz[1])?;
        *vis.zones
            .get(camera_cell as usize)
            .ok_or_else(|| ActorError::Range(format!("20300 zone of cell {camera_cell}")))?
    };
    let mut offgrid = Vec::new();
    let objects = actor_bits_observed(
        world,
        &vis,
        &marked,
        camera_zone,
        port,
        mark_tail,
        |event| {
            observe(Event::Offgrid(event));
            offgrid.push(event);
        },
    )?;
    Ok(PassReport {
        frustum,
        camera_xz,
        stamp,
        regions,
        selection,
        marked,
        camera_zone,
        range: vis.range.wrapping_add(0x800),
        objects,
        offgrid,
    })
}
