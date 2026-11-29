//! Original static-item selection of `fn_0001EB5C`: the portal/region producer `fn_0001B034`,
//! its fallback `fn_0001B788`, and their camera inputs from `fn_0001A9D0`.
//!
//! The normal producer traverses the original region queue and each sector's cell list in order.
//! The fallback walks the inclusive, clamped cell rectangle in row-major order. Both preserve cell
//! node order, construct the ordinary [`Item`] from the base mesh, test the original bounds, write
//! cell marks, and append only meshes with faces. This is not a modern frustum or distance
//! substitute: LOD selection stays in [`crate::draw`] and the builders never read the LOD mesh.
//!
//! Selection is pure. [`SelectionOutput`] declares bounds, mark and traversal-stamp transitions so
//! a caller can apply them once at the frame boundary rather than updating simulation from
//! rendering or capture. The portal path increments the 16-bit mark with wrapping; the fallback
//! reads it without incrementing.

use crate::WorldError;
use crate::dpsx::{DpsxWorld, Element, Mesh};
use crate::draw::{Item, Matrix, Screen, element_matrices};
use crate::gte::Gte;

const BOUNDING_VECTORS: usize = 9;
const CELL_SIDE: i32 = 0x1000;
const BOUNDS_PADDING: i32 = 0x800;

/// World-space rectangle at `[0x0007E4DC..0x0007E4F4]`, before the builder clamps it to cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldBounds {
    /// Minimum X (`[0x0007E4DC]`).
    pub min_x: i32,
    /// Minimum Z (`[0x0007E4E4]`).
    pub min_z: i32,
    /// Maximum X (`[0x0007E4EC]`).
    pub max_x: i32,
    /// Maximum Z (`[0x0007E4F4]`).
    pub max_z: i32,
}

/// Inclusive cell rectangle after the writes at `0x0001B86C..0x0001B8FC`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CellBounds {
    /// First column.
    pub min_x: i32,
    /// First row.
    pub min_z: i32,
    /// Last column.
    pub max_x: i32,
    /// Last row.
    pub max_z: i32,
}

/// Zone inputs derived from the `PORT` chunk. `None` models `[0x0007E500] == 0` and suppresses the
/// element-zone comparison; the normal Burrow path has sectors and uses `Some`.
#[derive(Clone, Copy, Debug)]
pub struct ZoneInput<'a> {
    /// Zone byte of every grid cell (`[0x0007E4C8]`).
    pub cells: &'a [u8],
}

/// One 32-byte `PORT` portal record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Portal {
    /// The two sector indices (`+0`, `+4`).
    pub sectors: [u32; 2],
    /// First end X/Z in units of 128 (`+8`, `+0xC`).
    pub a: [i32; 2],
    /// Second end X/Z (`+0x10`, `+0x14`).
    pub b: [i32; 2],
}

/// One 12-byte `PORT` sector record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sector {
    /// Zone byte used by the loader's zone table (`+1`).
    pub zone: u8,
    /// Number of entries in the sector's cell run (`+2`).
    pub cell_count: u8,
    /// First entry of the cell run (`+4`).
    pub cell_start: u16,
    /// Portal indices in record order (`+6..`).
    pub portals: Vec<u8>,
}

/// Checked `PORT` data needed by the original region traversal and zone loader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortChunk {
    /// Portals in file order.
    pub portals: Vec<Portal>,
    /// Sectors in file order.
    pub sectors: Vec<Sector>,
    /// Cell indices; each sector owns `cell_start..cell_start + cell_count`.
    pub cells: Vec<u16>,
}

/// Non-degenerate doubled frustum edges from `fn_0001A9D0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrustumEdges {
    /// Left edge X/Y/Z.
    pub left: [i32; 3],
    /// Right edge X/Y/Z.
    pub right: [i32; 3],
}

/// A line `a*x + b*z + c` over positions in units of 128.
pub type Line = [i32; 3];

/// One record of the original region queue at `0x000871C4`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Region {
    /// Sector index.
    pub sector: usize,
    /// First clipping line (`+4..+0xC`).
    pub first: Line,
    /// Second clipping line (`+0x10..+0x18`).
    pub second: Line,
}

/// External persistent inputs of portal traversal. The builder returns their writes explicitly.
#[derive(Clone, Copy, Debug)]
pub struct PortalInput<'a> {
    /// Parsed `PORT` chunk.
    pub port: &'a PortChunk,
    /// Sector index of every DPSX cell (`[hdr+0x48]`).
    pub cell_sectors: &'a [i32],
    /// Current stamp byte of every sector.
    pub sector_stamps: &'a [u8],
    /// Current traversal stamp `[gp+0x13BC]`.
    pub traversal_stamp: u8,
}

/// Camera, projection and current-mark inputs of one builder call.
#[derive(Clone, Copy, Debug)]
pub struct SelectionInput<'a> {
    /// View matrix `[0x0007F404]`, including its translation.
    pub camera: Matrix,
    /// Eye position `[0x0007DB14..0x0007DB1C]`; only X/Z are used for the camera zone.
    pub camera_position: [i32; 3],
    /// Camera-object X/Z `[camera+0x34/+0x3C]`, the distinct origin used by portal traversal.
    pub portal_origin: [i32; 2],
    /// GTE projection registers. The builder uses OFX/OFY/H; DQA/DQB are carried for exact RTPS.
    pub screen: Screen,
    /// Far depth `[0x0007F428]`; the near comparison is the literal 512, not the face-pass global.
    pub far: i32,
    /// Raw world bounds produced by [`frustum_bounds`] or supplied as a component input.
    pub world_bounds: WorldBounds,
    /// Doubled edges for the portal path; `None` selects the degenerate-frustum fallback.
    pub frustum_edges: Option<FrustumEdges>,
    /// Optional zone comparison corresponding to a nonzero sector count in the fallback.
    pub zones: Option<ZoneInput<'a>>,
    /// Portal data for the normal producer; `None` leaves only the fallback available.
    pub portals: Option<PortalInput<'a>>,
    /// Optional runtime values of element word `+0x14`; absent entries use the decoded file record.
    pub element_words_14: Option<&'a [i32]>,
    /// Portal-only TR.x/TR.z absolute limit (`far + 0x1000` when `[0x0007F3C4] != 5`, else `None`).
    pub portal_distance_limit: Option<i32>,
    /// Mark before the call. The portal path increments it; the fallback writes it unchanged.
    pub mark: u16,
}

impl<'a> SelectionInput<'a> {
    /// Builds inputs from the camera and the inverse view `[0x0007F6E4]`, calculating the original
    /// frustum bounds. The inverse view is explicit: its independently rounded rotation can differ
    /// by one from a transpose of `camera.m`, and its translation is the eye.
    #[allow(clippy::too_many_arguments)]
    pub fn from_camera(
        camera: Matrix,
        camera_position: [i32; 3],
        portal_origin: [i32; 2],
        inverse_view: Matrix,
        screen: Screen,
        far: i32,
        screen_word: i32,
        zones: Option<ZoneInput<'a>>,
        mark: u16,
    ) -> Self {
        let frustum = frustum(&inverse_view, screen_word);
        Self {
            camera,
            camera_position,
            portal_origin,
            screen,
            far,
            world_bounds: frustum.bounds,
            frustum_edges: frustum.edges,
            zones,
            portals: None,
            element_words_14: None,
            portal_distance_limit: None,
            mark,
        }
    }
}

/// One 16-byte position record written at the original position-list cursor `[0x0007E4C0]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PositionRecord {
    /// Element words `+8`, `+0xC`, `+0x10`, `+0x14`, in that order.
    pub words: [i32; 4],
}

impl PositionRecord {
    /// The exact little-endian bytes of the guest record.
    pub fn to_bytes(self) -> [u8; 16] {
        let mut out = [0u8; 16];
        for (dst, src) in out
            .iter_mut()
            .zip(self.words.iter().flat_map(|v| v.to_le_bytes()))
        {
            *dst = src;
        }
        out
    }
}

/// One original halfword store into the cell-mark grid, in program order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CellMarkWrite {
    /// Grid cell index.
    pub cell: u32,
    /// Stored mark (the fallback input or the portal path's incremented mark).
    pub mark: u16,
}

/// One sector-stamp byte store in region traversal order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SectorStampWrite {
    /// Sector index.
    pub sector: usize,
    /// Stored stamp.
    pub stamp: u8,
}

/// Declared state effects of a builder call.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SelectionTransitions {
    /// Fallback-only clamped bounds writes; the portal path does not write these globals.
    pub cell_bounds: Option<CellBounds>,
    /// Every mark store, including repeated stores to one cell and stores for empty meshes.
    pub cell_marks: Vec<CellMarkWrite>,
    /// Portal-only mark after its wrapping increment; the fallback leaves the input mark unchanged.
    pub current_mark: Option<u16>,
    /// Sector stamps written by portal traversal.
    pub sector_stamps: Vec<SectorStampWrite>,
    /// Portal-only traversal stamp after its wrapping increment.
    pub traversal_stamp: Option<u8>,
}

/// Counts for whole-window comparison and performance diagnostics; these do not affect selection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SelectionStats {
    /// Cells whose table entry was visited, including empty cells.
    pub cells_visited: usize,
    /// Element nodes visited.
    pub nodes_visited: usize,
    /// Bounding vectors or region corners tested before acceptance or rejection.
    pub bounding_vectors: usize,
    /// Nodes rejected by the intersected six-bit bounding mask.
    pub bounds_rejected: usize,
    /// Bounding-accepted nodes rejected by a different element/camera zone.
    pub zone_rejected: usize,
    /// Bounding/zone-accepted nodes whose base mesh has no faces.
    pub empty_meshes: usize,
    /// Portal items rejected by the optional absolute TR.x/TR.z limit.
    pub distance_rejected: usize,
    /// Portal items rejected after the 256-item capacity was reached.
    pub capacity_rejected: usize,
}

/// Ordered result and explicit transitions of either original producer.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct SelectionOutput {
    /// Items in original cell/node order.
    pub items: Vec<Item>,
    /// Position records in exactly the same order as `items`.
    pub positions: Vec<PositionRecord>,
    /// Processed portal regions in original order; empty for the fallback producer.
    pub regions: Vec<Region>,
    /// Bounds and mark stores.
    pub transitions: SelectionTransitions,
    /// Traversal counters.
    pub stats: SelectionStats,
}

impl SelectionOutput {
    /// Exact 32-byte guest items in list order.
    pub fn item_bytes(&self) -> Vec<[u8; 32]> {
        self.items.iter().map(Item::to_bytes).collect()
    }
}

/// Applies declared mark stores to a caller-owned grid. This is deliberately separate from
/// [`select`] so repeated renders cannot advance or rewrite simulation. Existing entries not named
/// by a store are preserved, as they are in the original grid.
pub fn apply_mark_transitions(
    transitions: &[CellMarkWrite],
    cells: &mut [u16],
) -> Result<(), WorldError> {
    for write in transitions {
        let index = to_usize(write.cell)?;
        if index >= cells.len() {
            return Err(WorldError::Range("cell-mark transition index"));
        }
    }
    for write in transitions {
        let index = to_usize(write.cell)?;
        let cell = cells
            .get_mut(index)
            .ok_or(WorldError::Range("cell-mark transition index"))?;
        *cell = write.mark;
    }
    Ok(())
}

/// The bounds and optional edges written by `fn_0001A9D0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frustum {
    /// World bounds consumed by the fallback.
    pub bounds: WorldBounds,
    /// Doubled edges consumed by portal traversal, absent for the degenerate case.
    pub edges: Option<FrustumEdges>,
}

/// Computes `fn_0001A9D0` from the inverse view and `[0x00080230]`.
///
/// It transforms the eye and four far corners with translation `eye >> 1`, takes min/max X/Z over
/// all five results, doubles each bound, and pads minima/maxima by `0x800`. The edge selection and
/// degeneracy test use the original wrapping 32-bit products.
pub fn frustum(inverse_view: &Matrix, screen_word: i32) -> Frustum {
    let z = screen_word.wrapping_mul(50) as i16;
    let vectors = [
        [0, 0, 0],
        [-0x6400, 0x2ee0, z],
        [0x6400, 0x2ee0, z],
        [0x6400, -0x2ee0, z],
        [-0x6400, -0x2ee0, z],
    ];
    let mut gte = Gte {
        rt: inverse_view.m,
        tr: inverse_view.t.map(|v| v >> 1),
        ..Gte::default()
    };
    let mut points = [[0i32; 3]; 5];
    for (point, vector) in points.iter_mut().zip(vectors) {
        gte.ir = vector;
        *point = gte.mvmva_rt_ir_tr(true);
    }
    let [first_x, _, first_z] = points.first().copied().unwrap_or([0; 3]);
    let (mut min_x, mut max_x) = (first_x, first_x);
    let (mut min_z, mut max_z) = (first_z, first_z);
    for &[x, _, z] in points.iter().skip(1) {
        min_x = min_x.min(x);
        max_x = max_x.max(x);
        min_z = min_z.min(z);
        max_z = max_z.max(z);
    }
    let bounds = WorldBounds {
        min_x: min_x.wrapping_shl(1).wrapping_sub(BOUNDS_PADDING),
        min_z: min_z.wrapping_shl(1).wrapping_sub(BOUNDS_PADDING),
        max_x: max_x.wrapping_shl(1).wrapping_add(BOUNDS_PADDING),
        max_z: max_z.wrapping_shl(1).wrapping_add(BOUNDS_PADDING),
    };
    let [p0, p1, p2, p3, p4] = points;
    let xz = |point: [i32; 3]| {
        let [x, _, z] = point;
        (x, z)
    };
    let (p0x, p0z) = xz(p0);
    let turns = [(p1, p2), (p2, p3), (p3, p4), (p4, p1)].map(|(a, b)| {
        let (ax, az) = xz(a);
        let (bx, bz) = xz(b);
        let (dx, dz) = (ax.wrapping_sub(p0x), az.wrapping_sub(p0z));
        let (ex, ez) = (bx.wrapping_sub(ax), bz.wrapping_sub(az));
        ex.wrapping_mul(dz).wrapping_sub(dx.wrapping_mul(ez))
    });
    let degenerate = turns.iter().all(|&turn| turn >= 0) || turns.iter().all(|&turn| turn <= 0);
    if degenerate {
        return Frustum {
            bounds,
            edges: None,
        };
    }
    let relative = |point: [i32; 3]| {
        let [x, y, z] = point;
        [x.wrapping_sub(p0x), y, z.wrapping_sub(p0z)]
    };
    let cross = |edge: [i32; 3], corner: [i32; 3]| {
        let [ex, _, ez] = edge;
        let [cx, _, cz] = corner;
        ex.wrapping_mul(cz).wrapping_sub(cx.wrapping_mul(ez))
    };
    let mut left = relative(p1);
    let mut right = left;
    for point in [p2, p3, p4] {
        let corner = relative(point);
        if cross(left, corner) < 0 {
            left = corner;
        }
        if cross(right, corner) > 0 {
            right = corner;
        }
    }
    Frustum {
        bounds,
        edges: Some(FrustumEdges {
            left: left.map(|value| value.wrapping_shl(1)),
            right: right.map(|value| value.wrapping_shl(1)),
        }),
    }
}

/// Only the world-bounds part of [`frustum`].
pub fn frustum_bounds(inverse_view: &Matrix, screen_word: i32) -> WorldBounds {
    frustum(inverse_view, screen_word).bounds
}

impl PortChunk {
    /// Parses the `PORT` layout of `0x00017E58..0x00017EC8`, checking all counts and references
    /// before traversal. Portal sector pointers are represented by their original file indices.
    pub fn parse(bytes: &[u8]) -> Result<Self, WorldError> {
        let sector_count = to_usize(read_u32(bytes, 0, "PORT sector count")?)?;
        let portal_count = to_usize(read_u32(bytes, 4, "PORT portal count")?)?;
        let sector_table = add(8, mul(portal_count, 32)?)?;
        let cell_list = add(sector_table, mul(sector_count, 12)?)?;
        if cell_list > bytes.len() {
            return Err(WorldError::Range("PORT records beyond the chunk"));
        }
        let cells = (bytes.len() - cell_list) / 2;
        let mut portals = Vec::with_capacity(portal_count);
        for index in 0..portal_count {
            let record = add(8, mul(index, 32)?)?;
            let sectors = [
                read_u32(bytes, record, "PORT portal sector")?,
                read_u32(bytes, add(record, 4)?, "PORT portal sector")?,
            ];
            if sectors.iter().any(|&sector| {
                usize::try_from(sector).map_or(true, |sector| sector >= sector_count)
            }) {
                return Err(WorldError::Range("PORT portal sector index"));
            }
            let coordinate = |offset| {
                read_u32(bytes, add(record, offset)?, "PORT portal end")
                    .map(|value| value.cast_signed())
            };
            portals.push(Portal {
                sectors,
                a: [coordinate(8)?, coordinate(0x0c)?],
                b: [coordinate(0x10)?, coordinate(0x14)?],
            });
        }
        let mut sectors = Vec::with_capacity(sector_count);
        for index in 0..sector_count {
            let record = add(sector_table, mul(index, 12)?)?;
            let count = usize::from(read_u8(bytes, add(record, 3)?, "PORT sector portal count")?);
            if count > 6 {
                return Err(WorldError::Unsupported(
                    "PORT sector with more than six portals",
                ));
            }
            let mut portal_indices = Vec::with_capacity(count);
            for k in 0..count {
                let portal = read_u8(bytes, add(record, add(6, k)?)?, "PORT portal index")?;
                if usize::from(portal) >= portal_count {
                    return Err(WorldError::Range("PORT sector portal index"));
                }
                portal_indices.push(portal);
            }
            let cell_start = read_u16(bytes, add(record, 4)?, "PORT sector cell start")?;
            let cell_count = read_u8(bytes, add(record, 2)?, "PORT sector cell count")?;
            let end = usize::from(cell_start)
                .checked_add(usize::from(cell_count))
                .ok_or(WorldError::Range("PORT sector cell range"))?;
            if end > cells {
                return Err(WorldError::Range("PORT sector cell range"));
            }
            sectors.push(Sector {
                zone: read_u8(bytes, add(record, 1)?, "PORT sector zone")?,
                cell_count,
                cell_start,
                portals: portal_indices,
            });
        }
        let cells = (0..cells)
            .map(|index| read_u16(bytes, add(cell_list, mul(index, 2)?)?, "PORT cell"))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            portals,
            sectors,
            cells,
        })
    }
}

/// Builds the zone byte of every DPSX cell from a raw `PORT` chunk (`0x00018EF8..0x00018FF4`).
pub fn zones_from_port(bytes: &[u8], cell_count: usize) -> Result<Vec<u8>, WorldError> {
    let port = PortChunk::parse(bytes)?;
    let mut zones = vec![0u8; cell_count];
    for sector in &port.sectors {
        for k in 0..usize::from(sector.cell_count) {
            let index = usize::from(sector.cell_start)
                .checked_add(k)
                .ok_or(WorldError::Range("PORT zone cell range"))?;
            let cell = usize::from(
                *port
                    .cells
                    .get(index)
                    .ok_or(WorldError::Range("PORT zone cell range"))?,
            );
            let dst = zones
                .get_mut(cell)
                .ok_or(WorldError::Range("PORT sector cell beyond the DPSX grid"))?;
            *dst = sector.zone;
        }
    }
    Ok(zones)
}

/// Decodes the per-cell sector table relocated at DPSX world-header `+0x48`.
pub fn cell_sectors_from_dpsx(world: &DpsxWorld, bytes: &[u8]) -> Result<Vec<i32>, WorldError> {
    if world.flags & 0x1000 == 0 {
        return Err(WorldError::Unsupported("DPSX without a cell-sector table"));
    }
    let header = world.world_header;
    let relocation = u32::try_from(add(header, 0x48)?)
        .map_err(|_| WorldError::Range("DPSX cell-sector relocation"))?;
    let table = world
        .relocations
        .get(&relocation)
        .copied()
        .flatten()
        .ok_or(WorldError::Range("DPSX cell-sector table is not relocated"))?;
    let table = to_usize(table)?;
    let count = to_usize(read_u32(
        bytes,
        table
            .checked_sub(4)
            .ok_or(WorldError::Range("DPSX cell-sector count"))?,
        "DPSX cell-sector count",
    )?)?;
    if count != world.grid.cells.len() {
        return Err(WorldError::Range("DPSX cell-sector table length"));
    }
    (0..count)
        .map(|index| {
            read_u32(bytes, add(table, mul(index, 4)?)?, "DPSX cell-sector entry")
                .map(|value| value.cast_signed())
        })
        .collect()
}

/// Runs the fallback builder `fn_0001B788` over `world`. `rotations` are the four quarter-turn
/// matrices already decoded by [`crate::draw::quarter_turns`]. Use [`select_original`] for the
/// original portal/fallback choice rather than calling this fallback unconditionally.
pub fn select(
    world: &DpsxWorld,
    rotations: &[[i16; 9]; 4],
    input: &SelectionInput<'_>,
) -> Result<SelectionOutput, WorldError> {
    let width = world.grid.width;
    let height = world.grid.height;
    let cell_count = mul(to_usize(width)?, to_usize(height)?)?;
    if world.grid.cells.len() != cell_count {
        return Err(WorldError::Range("DPSX grid shape"));
    }
    if to_usize(read_u32(
        &world.world_header_bytes,
        0x0c,
        "DPSX cell count",
    )?)? != cell_count
        || read_u32(&world.world_header_bytes, 0x10, "DPSX grid width")? != width
        || read_u32(&world.world_header_bytes, 0x14, "DPSX grid height")? != height
    {
        return Err(WorldError::Range("DPSX world-header grid shape"));
    }
    let bounds = normalize_bounds(input.world_bounds, width, height)?;
    let [camera_x, _, camera_z] = input.camera_position;
    let camera_zone = match input.zones {
        Some(zones) => Some(zone_at(zones.cells, cell_count, width, camera_x, camera_z)?),
        None => None,
    };
    let matrices = element_matrices(&input.camera, rotations);
    let mut output = SelectionOutput {
        items: Vec::new(),
        positions: Vec::new(),
        regions: Vec::new(),
        transitions: SelectionTransitions {
            cell_bounds: Some(bounds),
            cell_marks: Vec::new(),
            current_mark: None,
            sector_stamps: Vec::new(),
            traversal_stamp: None,
        },
        stats: SelectionStats::default(),
    };
    if bounds.max_z < bounds.min_z {
        return Ok(output);
    }
    for row in bounds.min_z..=bounds.max_z {
        if bounds.max_x < bounds.min_x {
            break;
        }
        for column in bounds.min_x..=bounds.max_x {
            let cell = row
                .wrapping_mul(width.cast_signed())
                .wrapping_add(column)
                .cast_unsigned();
            let nodes = world
                .grid
                .cells
                .get(to_usize(cell)?)
                .ok_or(WorldError::Range("DPSX cell index"))?;
            output.stats.cells_visited = output.stats.cells_visited.saturating_add(1);
            for &element_index in nodes {
                output.stats.nodes_visited = output.stats.nodes_visited.saturating_add(1);
                let element = world
                    .elements
                    .get(to_usize(element_index)?)
                    .ok_or(WorldError::Range("DPSX cell element index"))?;
                let mesh = world
                    .meshes
                    .get(to_usize(element.mesh)?)
                    .ok_or(WorldError::Range("DPSX element mesh index"))?;
                let item = Item::new(&input.camera, &matrices, element)?;
                if !bounds_accept(mesh, &item, input, &mut output.stats)? {
                    output.stats.bounds_rejected = output.stats.bounds_rejected.saturating_add(1);
                    continue;
                }
                if let Some(zones) = input.zones {
                    let [element_x, _, element_z] = element.position();
                    let element_zone =
                        zone_at(zones.cells, cell_count, width, element_x, element_z)?;
                    if Some(element_zone) != camera_zone {
                        output.stats.zone_rejected = output.stats.zone_rejected.saturating_add(1);
                        continue;
                    }
                }
                output.transitions.cell_marks.push(CellMarkWrite {
                    cell,
                    mark: input.mark,
                });
                if read_u32(&mesh.header, 0x54, "DPSX mesh face count")? == 0 {
                    output.stats.empty_meshes = output.stats.empty_meshes.saturating_add(1);
                    continue;
                }
                output.items.push(item);
                output
                    .positions
                    .push(position_record(element, input.element_words_14)?);
            }
        }
    }
    Ok(output)
}

/// Original chooser of `fn_0001EB5C`: the portal/region producer when the frustum is
/// non-degenerate and sectors exist, otherwise the cell-bounds producer of `fn_0001B788`.
pub fn select_original(
    world: &DpsxWorld,
    rotations: &[[i16; 9]; 4],
    input: &SelectionInput<'_>,
) -> Result<SelectionOutput, WorldError> {
    select_original_observed(world, rotations, input, |_| Ok(()))
}

/// Original chooser with the completed region traversal exposed before static-item processing.
/// The observer may commit its sector stamps, `5AEFC` zone and `5AF00` increment on their actual
/// owners. A later static-item failure does not undo that completed traversal prefix.
pub fn select_original_observed<E: From<WorldError>>(
    world: &DpsxWorld,
    rotations: &[[i16; 9]; 4],
    input: &SelectionInput<'_>,
    observe: impl FnMut(&RegionTraversal) -> Result<(), E>,
) -> Result<SelectionOutput, E> {
    match (input.portals, input.frustum_edges) {
        (Some(portals), Some(edges)) if !portals.port.sectors.is_empty() => {
            select_regions_observed(world, rotations, input, portals, edges, observe)
        }
        _ => select(world, rotations, input).map_err(E::from),
    }
}

/// Ordered region traversal and its declared stamp effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionTraversal {
    /// Processed region queue in original order.
    pub regions: Vec<Region>,
    /// Sector-stamp stores in original order.
    pub sector_stamps: Vec<SectorStampWrite>,
    /// Traversal stamp after the final wrapping increment.
    pub next_stamp: u8,
    /// Starting sector's unsigned `+1` byte, written as a word to `7F280` at `5AEFC`.
    pub zone: u8,
}

/// The normal static-item producer of `fn_0001B034`, including its original region traversal.
pub fn select_regions(
    world: &DpsxWorld,
    rotations: &[[i16; 9]; 4],
    input: &SelectionInput<'_>,
    portals: PortalInput<'_>,
    edges: FrustumEdges,
) -> Result<SelectionOutput, WorldError> {
    select_regions_observed(world, rotations, input, portals, edges, |_| Ok(()))
}
fn select_regions_observed<E: From<WorldError>>(
    world: &DpsxWorld,
    rotations: &[[i16; 9]; 4],
    input: &SelectionInput<'_>,
    portals: PortalInput<'_>,
    edges: FrustumEdges,
    mut observe: impl FnMut(&RegionTraversal) -> Result<(), E>,
) -> Result<SelectionOutput, E> {
    let cell_count = mul(to_usize(world.grid.width)?, to_usize(world.grid.height)?)?;
    if world.grid.cells.len() != cell_count {
        return Err(WorldError::Range("DPSX grid shape").into());
    }
    if to_usize(read_u32(
        &world.world_header_bytes,
        0x0c,
        "DPSX cell count",
    )?)? != cell_count
        || read_u32(&world.world_header_bytes, 0x10, "DPSX grid width")? != world.grid.width
        || read_u32(&world.world_header_bytes, 0x14, "DPSX grid height")? != world.grid.height
    {
        return Err(WorldError::Range("DPSX world-header grid shape").into());
    }
    let traversal = traverse_regions(world, input, portals, edges)?;
    observe(&traversal)?;
    let matrices = element_matrices(&input.camera, rotations);
    let mark = input.mark.wrapping_add(1);
    let mut output = SelectionOutput {
        items: Vec::new(),
        positions: Vec::new(),
        regions: traversal.regions.clone(),
        transitions: SelectionTransitions {
            cell_bounds: None,
            cell_marks: Vec::new(),
            current_mark: Some(mark),
            sector_stamps: traversal.sector_stamps,
            traversal_stamp: Some(traversal.next_stamp),
        },
        stats: SelectionStats::default(),
    };
    let [_, _, _, _, _, _, forward_x, _, forward_z] = input.camera.m;
    let (dx, dz) = (i32::from(forward_x) >> 1, i32::from(forward_z) >> 1);
    for region in &traversal.regions {
        let sector = portals
            .port
            .sectors
            .get(region.sector)
            .ok_or(WorldError::Range("region sector index"))?;
        for k in 0..usize::from(sector.cell_count) {
            let entry = usize::from(sector.cell_start)
                .checked_add(k)
                .ok_or(WorldError::Range("region cell-list range"))?;
            let cell = u32::from(
                *portals
                    .port
                    .cells
                    .get(entry)
                    .ok_or(WorldError::Range("region cell-list range"))?,
            );
            let nodes = world
                .grid
                .cells
                .get(to_usize(cell)?)
                .ok_or(WorldError::Range("region DPSX cell index"))?;
            output.stats.cells_visited = output.stats.cells_visited.saturating_add(1);
            for &element_index in nodes {
                output.stats.nodes_visited = output.stats.nodes_visited.saturating_add(1);
                let element = world
                    .elements
                    .get(to_usize(element_index)?)
                    .ok_or(WorldError::Range("region element index"))?;
                let mesh = world
                    .meshes
                    .get(to_usize(element.mesh)?)
                    .ok_or(WorldError::Range("region mesh index"))?;
                let item = Item::new(&input.camera, &matrices, element)?;
                if !region_accept(mesh, element, region, dx, dz, &mut output.stats)? {
                    output.stats.bounds_rejected = output.stats.bounds_rejected.saturating_add(1);
                    continue;
                }
                output
                    .transitions
                    .cell_marks
                    .push(CellMarkWrite { cell, mark });
                if read_u32(&mesh.header, 0x54, "DPSX mesh face count")? == 0 {
                    output.stats.empty_meshes = output.stats.empty_meshes.saturating_add(1);
                    continue;
                }
                let [tx, _, tz] = item.matrix.t;
                if input
                    .portal_distance_limit
                    .is_some_and(|limit| limit < tx.wrapping_abs() || limit < tz.wrapping_abs())
                {
                    output.stats.distance_rejected =
                        output.stats.distance_rejected.saturating_add(1);
                    continue;
                }
                if output.items.len() >= 256 {
                    output.stats.capacity_rejected =
                        output.stats.capacity_rejected.saturating_add(1);
                    continue;
                }
                output.items.push(item);
                output
                    .positions
                    .push(position_record(element, input.element_words_14)?);
            }
        }
    }
    Ok(output)
}

/// Pure `fn_0005AD34`/`fn_0005A86C` region traversal used by [`select_regions`].
pub fn traverse_regions(
    world: &DpsxWorld,
    input: &SelectionInput<'_>,
    portals: PortalInput<'_>,
    edges: FrustumEdges,
) -> Result<RegionTraversal, WorldError> {
    const MAX_REGIONS: usize = 50;
    if portals.cell_sectors.len() != world.grid.cells.len()
        || portals.sector_stamps.len() < portals.port.sectors.len()
    {
        return Err(WorldError::Range("portal state table length"));
    }
    let [camera_x, camera_z] = input.portal_origin;
    let (cx7, cz7) = (camera_x >> 7, camera_z >> 7);
    let cell = world
        .grid
        .width
        .cast_signed()
        .wrapping_mul(camera_z >> 12)
        .wrapping_add(camera_x >> 12);
    let cell = usize::try_from(cell).map_err(|_| WorldError::Range("negative camera cell"))?;
    let sector_value = *portals
        .cell_sectors
        .get(cell)
        .ok_or(WorldError::Range("camera cell beyond the sector table"))?;
    let start = if (sector_value as u32 as usize) < portals.port.sectors.len() {
        usize::try_from(sector_value).map_err(|_| WorldError::Range("camera sector"))?
    } else {
        0
    };
    let mut stamps = portals.sector_stamps.to_vec();
    let mut stamp_writes = Vec::new();
    set_sector_stamp(
        &mut stamps,
        &mut stamp_writes,
        start,
        portals.traversal_stamp,
    )?;
    let [m0, _, m2, _, _, _, _, _, _] = input.camera.m;
    let near = through(
        i32::from(m2) >> 3,
        (i32::from(m0) >> 3).wrapping_neg(),
        cx7,
        cz7,
    );
    let [left_x, _, left_z] = edges.left;
    let [right_x, _, right_z] = edges.right;
    let mut queue = vec![Region {
        sector: start,
        first: camera_line(left_x, left_z, cx7, cz7, false),
        second: camera_line(right_x, right_z, cx7, cz7, true),
    }];
    let mut k = 0;
    loop {
        let current = *queue.get(k).ok_or(WorldError::Range("region queue"))?;
        let sector = portals
            .port
            .sectors
            .get(current.sector)
            .ok_or(WorldError::Range("region sector"))?;
        for &portal_index in &sector.portals {
            let portal = *portals
                .port
                .portals
                .get(usize::from(portal_index))
                .ok_or(WorldError::Range("region portal index"))?;
            let [s0, s1] = portal.sectors;
            let other = if s0 as usize != current.sector {
                s0
            } else {
                s1
            } as usize;
            if *stamps
                .get(other)
                .ok_or(WorldError::Range("portal sector stamp"))?
                == portals.traversal_stamp
            {
                continue;
            }
            let [x0, z0] = portal.a;
            let [x1, z1] = portal.b;
            let (first, second) = (current.first, current.second);
            let crosses = (eval(first, x0, z0) < 0 && eval(second, x0, z0) < 0)
                || (eval(first, x1, z1) < 0 && eval(second, x1, z1) < 0)
                || (eval(first, x0, z0) < 0 && eval(second, x1, z1) < 0)
                || (eval(first, x1, z1) < 0 && eval(second, x0, z0) < 0);
            if !crosses {
                continue;
            }
            let (n0, n1) = (eval(near, x0, z0), eval(near, x1, z1));
            if !(n0 > 0 || n1 > 0 || (n0 == 0 && n1 == 0)) {
                continue;
            }
            let mut d0 = [
                (x0 << 7).wrapping_sub(camera_x),
                (z0 << 7).wrapping_sub(camera_z),
            ];
            let mut d1 = [
                (x1 << 7).wrapping_sub(camera_x),
                (z1 << 7).wrapping_sub(camera_z),
            ];
            let [d0x, d0z] = d0;
            let [d1x, d1z] = d1;
            if d0x.wrapping_mul(d1z).wrapping_sub(d0z.wrapping_mul(d1x)) < 0 {
                std::mem::swap(&mut d0, &mut d1);
            }
            let [d0x, d0z] = d0;
            let [d1x, d1z] = d1;
            let mut new_first = camera_line(d0x, d0z, cx7, cz7, false);
            let mut new_second = camera_line(d1x, d1z, cx7, cz7, true);
            let [fa, fb, _] = first;
            let [sa, sb, _] = second;
            let [nfa, nfb, _] = new_first;
            let [nsa, nsb, _] = new_second;
            if nfa.wrapping_mul(fb).wrapping_sub(fa.wrapping_mul(nfb)) > 0 {
                new_first = first;
            }
            if nsa.wrapping_mul(sb).wrapping_sub(sa.wrapping_mul(nsb)) < 0 {
                new_second = second;
            }
            set_sector_stamp(
                &mut stamps,
                &mut stamp_writes,
                other,
                portals.traversal_stamp,
            )?;
            queue.push(Region {
                sector: other,
                first: new_first,
                second: new_second,
            });
            if queue.len() > MAX_REGIONS {
                return Err(WorldError::Unsupported("more than 50 portal regions"));
            }
        }
        k += 1;
        if k == queue.len() || k >= MAX_REGIONS {
            break;
        }
    }
    queue.truncate(k);
    Ok(RegionTraversal {
        zone: portals
            .port
            .sectors
            .get(start)
            .ok_or(WorldError::Range("camera sector"))?
            .zone,
        regions: queue,
        sector_stamps: stamp_writes,
        next_stamp: portals.traversal_stamp.wrapping_add(1),
    })
}

fn set_sector_stamp(
    stamps: &mut [u8],
    writes: &mut Vec<SectorStampWrite>,
    sector: usize,
    stamp: u8,
) -> Result<(), WorldError> {
    let current = stamps
        .get_mut(sector)
        .ok_or(WorldError::Range("sector-stamp index"))?;
    *current = stamp;
    writes.push(SectorStampWrite { sector, stamp });
    Ok(())
}

fn eval(line: Line, x: i32, z: i32) -> i32 {
    let [a, b, c] = line;
    x.wrapping_mul(a)
        .wrapping_add(z.wrapping_mul(b))
        .wrapping_add(c)
}

fn through(a: i32, b: i32, cx7: i32, cz7: i32) -> Line {
    [
        a,
        b,
        a.wrapping_neg()
            .wrapping_mul(cx7)
            .wrapping_sub(b.wrapping_mul(cz7)),
    ]
}

fn camera_line(dx: i32, dz: i32, cx7: i32, cz7: i32, second: bool) -> Line {
    let (a, b) = if second {
        ((dz >> 7).wrapping_neg(), dx >> 7)
    } else {
        (dz >> 7, (dx >> 7).wrapping_neg())
    };
    through(a, b, cx7, cz7)
}

fn region_accept(
    mesh: &Mesh,
    element: &Element,
    region: &Region,
    dx: i32,
    dz: i32,
    stats: &mut SelectionStats,
) -> Result<bool, WorldError> {
    let [element_x, _, element_z] = element.position();
    let x = element_x.wrapping_add(dx);
    let z = element_z.wrapping_add(dz);
    for offset in [8usize, 0x10, 0x28, 0x30] {
        let corner_x = i32::from(read_i16(&mesh.header, offset, "DPSX region corner X")?);
        let corner_z = i32::from(read_i16(
            &mesh.header,
            add(offset, 4)?,
            "DPSX region corner Z",
        )?);
        output_stats_vector(stats);
        let px = x.wrapping_add(corner_x) >> 7;
        let pz = z.wrapping_add(corner_z) >> 7;
        if eval(region.first, px, pz) <= 0 || eval(region.second, px, pz) <= 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn normalize_bounds(raw: WorldBounds, width: u32, height: u32) -> Result<CellBounds, WorldError> {
    let width = i32::try_from(width).map_err(|_| WorldError::Range("grid width beyond i32"))?;
    let height = i32::try_from(height).map_err(|_| WorldError::Range("grid height beyond i32"))?;
    if width == 0 || height == 0 {
        return Err(WorldError::Unsupported("empty DPSX grid"));
    }
    Ok(CellBounds {
        min_x: (raw.min_x >> 12).max(0),
        min_z: (raw.min_z >> 12).max(0),
        max_x: (raw.max_x >> 12).min(width - 1),
        max_z: (raw.max_z >> 12).min(height - 1),
    })
}

fn trunc_cell_coordinate(value: i32) -> i32 {
    if value < 0 {
        value.wrapping_add(CELL_SIDE - 1) >> 12
    } else {
        value >> 12
    }
}

fn zone_at(zones: &[u8], cell_count: usize, width: u32, x: i32, z: i32) -> Result<u8, WorldError> {
    let cell = width
        .cast_signed()
        .wrapping_mul(trunc_cell_coordinate(z))
        .wrapping_add(trunc_cell_coordinate(x));
    let index = usize::try_from(cell).map_err(|_| WorldError::Range("negative zone cell"))?;
    if index >= cell_count {
        return Err(WorldError::Range("zone cell beyond the DPSX grid"));
    }
    zones
        .get(index)
        .copied()
        .ok_or(WorldError::Range("zone table shorter than the DPSX grid"))
}

fn bounds_accept(
    mesh: &Mesh,
    item: &Item,
    input: &SelectionInput<'_>,
    stats: &mut SelectionStats,
) -> Result<bool, WorldError> {
    let mut gte = Gte {
        rt: item.matrix.m,
        tr: item.matrix.t,
        ofx: input.screen.ofx,
        ofy: input.screen.ofy,
        h: input.screen.h,
        dqa: input.screen.dqa,
        dqb: input.screen.dqb,
        ..Gte::default()
    };
    let mut mask = 0x3fu32;
    for k in 0..BOUNDING_VECTORS {
        let offset = mul(k, 8)?;
        let vertex = [
            read_i16(&mesh.header, offset, "DPSX bounding X")?,
            read_i16(&mesh.header, add(offset, 2)?, "DPSX bounding Y")?,
            read_i16(&mesh.header, add(offset, 4)?, "DPSX bounding Z")?,
        ];
        gte.rtps(vertex);
        output_stats_vector(stats);
        let sz = u32::from(*gte.sz.get(3).ok_or(WorldError::Internal("SZ3"))?);
        let sxy = *gte.sxy.get(2).ok_or(WorldError::Internal("SXY2"))?;
        let sx = sxy & 0xffff;
        let sy = sxy >> 16;
        let mut flags = 0u32;
        if sz < 512 {
            flags |= 0x10;
        }
        if input.far < sz.cast_signed() {
            flags |= 0x20;
        }
        if sx > 0x1ff {
            flags |= 1u32.wrapping_shl(sx >> 15);
        }
        if sy > 0x17f {
            flags |= 1u32.wrapping_shl((sy >> 15).wrapping_add(2));
        }
        mask &= flags;
        if mask == 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

fn output_stats_vector(stats: &mut SelectionStats) {
    stats.bounding_vectors = stats.bounding_vectors.saturating_add(1);
}

fn position_record(
    element: &Element,
    runtime_words: Option<&[i32]>,
) -> Result<PositionRecord, WorldError> {
    let [x, y, z] = element.position();
    let word_14 = match runtime_words {
        Some(words) => *words
            .get(element.index)
            .ok_or(WorldError::Range("runtime element +0x14 table"))?,
        None => element.lod_colors(),
    };
    Ok(PositionRecord {
        words: [x, y, z, word_14],
    })
}

fn read_slice<'a>(
    bytes: &'a [u8],
    offset: usize,
    len: usize,
    what: &'static str,
) -> Result<&'a [u8], WorldError> {
    let end = offset
        .checked_add(len)
        .ok_or(WorldError::Range("selection offset overflow"))?;
    bytes.get(offset..end).ok_or(WorldError::Truncated {
        what,
        needed: offset..end,
        len: bytes.len(),
    })
}

fn read_u8(bytes: &[u8], offset: usize, what: &'static str) -> Result<u8, WorldError> {
    read_slice(bytes, offset, 1, what)?
        .first()
        .copied()
        .ok_or(WorldError::Range("selection u8"))
}

fn read_u16(bytes: &[u8], offset: usize, what: &'static str) -> Result<u16, WorldError> {
    let slice = read_slice(bytes, offset, 2, what)?;
    Ok(u16::from_le_bytes([
        *slice.first().ok_or(WorldError::Range("selection u16"))?,
        *slice.get(1).ok_or(WorldError::Range("selection u16"))?,
    ]))
}

fn read_i16(bytes: &[u8], offset: usize, what: &'static str) -> Result<i16, WorldError> {
    Ok(read_u16(bytes, offset, what)?.cast_signed())
}

fn read_u32(bytes: &[u8], offset: usize, what: &'static str) -> Result<u32, WorldError> {
    let slice = read_slice(bytes, offset, 4, what)?;
    let mut word = [0u8; 4];
    word.copy_from_slice(slice);
    Ok(u32::from_le_bytes(word))
}

fn add(a: usize, b: usize) -> Result<usize, WorldError> {
    a.checked_add(b)
        .ok_or(WorldError::Range("selection offset arithmetic overflows"))
}

fn mul(a: usize, b: usize) -> Result<usize, WorldError> {
    a.checked_mul(b)
        .ok_or(WorldError::Range("selection size arithmetic overflows"))
}

fn to_usize(value: u32) -> Result<usize, WorldError> {
    usize::try_from(value).map_err(|_| WorldError::Range("selection u32 does not fit usize"))
}
