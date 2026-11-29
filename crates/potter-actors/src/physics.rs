//! The physics loop (`fn_0003AF0C`) for the ported actors: wall contacts and the floor query.
//!
//! Per object of the list, in list order (`0x0003AF78..0x0003B0B8`): `[obj+0x9C] &= 0xFF3FFFFF`,
//! `[obj+0xA0] &= 0xFCFFFFFF`; objects with `([obj+0xA0] & 0x18000) == 0x18000` or `& 0x880 == 0x880`,
//! or without `[obj+0x9C] & 0x48000`, stop there. Otherwise the contact flags `[[obj+0xE4]+6]`
//! (`obj+0xEE`, the parameter block `[obj+0xE4]` is the object's own words from `+0xE8`) lose bits 2
//! and 3; with `[obj+0x9C] & 0x40000` the wall pass `fn_00049B98` runs (twice for the camera actor
//! `[0x0007DCAC]` when the first pass left a wall angle, `0x0003B040..0x0003B080`); with
//! `[obj+0x9C] & 0x8000` the floor query `fn_00048804` runs. Both take the world mesh list
//! `[0x0007F1D0]` (model list 2 of `DPSX`) and the world header `[0x0007E51C]`.
//!
//! | `US.GAM` | What | Here |
//! |---|---|---|
//! | `fn_00049B98` (`0x00049B98..0x00049ED4`) | wall pass: sums the pushes of the world walls and moves `x`/`z` by their mean; wall angle `obj+0x10C`, wall material `obj+0x106`, contact bit 4 | `walls` |
//! | `fn_00049ED8` (`0x00049ED8..0x0004A00C`) | the cells `(pos ± r) >> 12` of the grid | `wall_cells` |
//! | `fn_0004A010` (`0x0004A010..0x0004A5E4`) | wall polygons of the elements of one cell | `wall_cell` |
//! | `fn_0004A5E8` (`0x0004A5E8..0x0004AD34`) | wall polygons of the models of objects with `[obj+0xA0] & 0x20` | `object_walls` |
//! | `fn_00048804` (`0x00048804..0x00048FFC`) | floor query: floor height `obj+0xE8`/`+0xFC`, material `obj+0xEC`/`+0x104`, element/face `obj+0xF4`/`+0xF6`, contact bit 1 | `floor` |
//! | `fn_00049000` (`0x00049000..0x000495A4`) | floor polygons of the elements of the cell under the object | `world_floor` |
//! | `fn_000495A8` (`0x000495A8..0x00049B94`) | floor polygons of the models of objects with `[obj+0xA0] & 0x20` | `object_floor` |
//!
//! A polygon of the collision block (the `(h5C + h5E + h60) * 32` bytes after a mesh's faces, the
//! guest's `[header+0x64]`) is: `+0` flags (bit 0: four edges), `+1` material/mask bits, `+2..+4`
//! the plane normal (signed bytes, `<< 5`), `+6` the plane distance (halfword), then four edges of
//! six bytes from `+8` (normal bytes, a pad byte, the distance halfword at `+4`).
//!
//! Only the branches the reference scenario executes are ported (instruction coverage of the source physics loop); every other branch stops with
//! [`ActorError::Unsupported`] naming its address. The pair-list rebuild `fn_00039E14` (when
//! `[0x0007E530]` is set) is [`crate::pairs::rebuild`] (task 019). The object-pair pass
//! `fn_0004B694` is [`crate::pair_contact::run`] (task 026), called after the per-object loop.
//! The reached second-loop platform carry is implemented by [`crate::startup_platform`].

use hp2_potter_static_world::dpsx::DpsxWorld;

use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};
use crate::{ActorError, unsupported};

/// The world collision data `fn_00048804`/`fn_00049B98` read, from the parsed `DPSX` chunk.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Geometry {
    /// Grid width (`[hdr+0x10]`).
    pub width: u32,
    /// Grid height (`[hdr+0x14]`).
    pub height: u32,
    /// Element indices per cell, row-major, in the guest's node-chain order (`[hdr+0x40]`).
    pub cells: Vec<Vec<u32>>,
    /// Per element: the halfword `+2` (an angle in the collision code), the position `+8..+0x10`
    /// and the mesh index `[[hdr+0x4C] + 4*i]`.
    pub elements: Vec<ElementGeometry>,
    /// Per world mesh (model list 2): its collision block.
    pub meshes: Vec<CollisionMesh>,
    /// The model list 1 headers (object models `[obj+0xCC]`): header offset -> collision block.
    pub models: Vec<(u32, CollisionMesh)>,
}

/// One element as the collision code reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ElementGeometry {
    /// `(s16)[rec+2]`.
    pub angle: i16,
    /// `[rec+8]`, `[rec+0xC]`, `[rec+0x10]`.
    pub position: [i32; 3],
    /// Mesh index.
    pub mesh: u32,
}

/// A collision block: polygon count `h5C + h5E + h60` and the chunk offset of the first polygon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct CollisionMesh {
    /// Number of 32-byte polygons.
    pub polygons: u32,
    /// Chunk offset of polygon 0.
    pub block: u32,
}

fn rd_u32(d: &[u8], o: usize) -> Result<u32, ActorError> {
    let end = o
        .checked_add(4)
        .ok_or_else(|| ActorError::Range("model list 1 offset".into()))?;
    let b = d
        .get(o..end)
        .ok_or_else(|| ActorError::Range(format!("model list 1 word at {o:#x}")))?;
    let mut w = [0u8; 4];
    w.copy_from_slice(b);
    Ok(u32::from_le_bytes(w))
}

fn rd_u16(d: &[u8], o: usize) -> Result<u32, ActorError> {
    Ok(rd_u32(d, o & !3)? >> ((o & 2) * 8) & 0xFFFF)
}

fn polygons_of(header: &[u8]) -> Result<u32, ActorError> {
    Ok(rd_u16(header, 0x5C)? + rd_u16(header, 0x5E)? + rd_u16(header, 0x60)?)
}

impl Geometry {
    /// Builds the collision view of a parsed chunk.
    pub fn new(dpsx: &[u8], world: &DpsxWorld) -> Result<Self, ActorError> {
        let hdr = &world.world_header_bytes;
        let width = rd_u32(hdr, 0x10)?;
        let height = rd_u32(hdr, 0x14)?;
        let meshes = world
            .meshes
            .iter()
            .map(|m| {
                Ok(CollisionMesh {
                    polygons: polygons_of(&m.header)?,
                    block: m.polygon_block_range.start as u32,
                })
            })
            .collect::<Result<Vec<_>, ActorError>>()?;
        let elements = world
            .elements
            .iter()
            .map(|e| ElementGeometry {
                angle: i16::from_le_bytes([e.record[2], e.record[3]]),
                position: e.position(),
                mesh: e.mesh,
            })
            .collect();
        // Model list 1 (0x000182C4 walk): count at 0x808, then per model a 0x68 header followed by
        // n1*8, n1*8, n2*20 bytes and the collision block.
        let count = rd_u32(dpsx, 0x808)? as usize;
        let mut models = Vec::new();
        let mut h = 0x80Cusize;
        for _ in 0..count {
            let n1 = rd_u32(dpsx, h + 0x48)? as usize;
            let n2 = rd_u32(dpsx, h + 0x54)? as usize;
            let hb = dpsx
                .get(h..h + 0x68)
                .ok_or_else(|| ActorError::Range("model list 1 header".into()))?;
            let polygons = polygons_of(hb)?;
            let block = h + 0x68 + 16 * n1 + 20 * n2;
            models.push((
                h as u32,
                CollisionMesh {
                    polygons,
                    block: block as u32,
                },
            ));
            h = block + 32 * polygons as usize;
            if h > dpsx.len() {
                return Err(ActorError::Range("model list 1 beyond the chunk".into()));
            }
        }
        Ok(Geometry {
            width,
            height,
            cells: world.grid.cells.clone(),
            elements,
            meshes,
            models,
        })
    }

    /// Builds the view from this World's checked geometry layout and actual collision bytes.
    /// Native-loaded DPSX already contains relocated pointers and cannot be parsed as a file.
    pub fn from_world(world: &World) -> Result<Self, ActorError> {
        Geometry::new(&world.dpsx, &world.static_world)
    }

    fn element(&self, e: u32) -> Result<ElementGeometry, ActorError> {
        self.elements
            .get(e as usize)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("element {e}")))
    }

    fn mesh(&self, m: u32) -> Result<CollisionMesh, ActorError> {
        self.meshes
            .get(m as usize)
            .copied()
            .ok_or_else(|| ActorError::Range(format!("mesh {m}")))
    }

    fn model(&self, header: u32) -> Result<CollisionMesh, ActorError> {
        self.models
            .iter()
            .find(|(h, _)| *h == header)
            .map(|(_, m)| *m)
            .ok_or_else(|| ActorError::Unsupported {
                what: format!("object model at DPSX {header:#x} is not a model list 1 header"),
                site: None,
            })
    }

    fn cell(&self, x: u32, z: u32) -> Result<&[u32], ActorError> {
        let i = z
            .checked_mul(self.width)
            .and_then(|v| v.checked_add(x))
            .ok_or_else(|| ActorError::Range("cell index".into()))?;
        self.cells
            .get(i as usize)
            .map(Vec::as_slice)
            .ok_or_else(|| ActorError::Range(format!("cell {x},{z}")))
    }
}

/// One 32-byte collision polygon.
#[derive(Clone, Copy, Debug)]
struct Poly {
    flags: u8,
    material: u8,
    normal: [i32; 3],
    distance: i32,
    edges: [([i32; 3], i32); 4],
}

impl Poly {
    fn read(world: &World, mesh: CollisionMesh, i: u32) -> Result<Poly, ActorError> {
        let p = mesh.block + 32 * i;
        let s8 =
            |o: u32| -> Result<i32, ActorError> { Ok(i32::from(world.dpsx_u8(p + o)? as i8) << 5) };
        let mut edges = [([0; 3], 0); 4];
        for (k, e) in edges.iter_mut().enumerate() {
            let b = 8 + 6 * k as u32;
            *e = (
                [s8(b)?, s8(b + 1)?, s8(b + 2)?],
                i32::from(world.dpsx_i16(p + b + 4)?),
            );
        }
        Ok(Poly {
            flags: world.dpsx_u8(p)?,
            material: world.dpsx_u8(p + 1)?,
            normal: [s8(2)?, s8(3)?, s8(4)?],
            distance: i32::from(world.dpsx_i16(p + 6)?),
            edges,
        })
    }

    fn edge_count(&self) -> usize {
        if self.flags & 1 != 0 { 4 } else { 3 }
    }
}

fn div(a: i32, b: i32, at: u32) -> Result<i32, ActorError> {
    // MIPS `div`: `break 7` on zero, `break 6` on 0x80000000 / -1.
    a.checked_div(b)
        .ok_or_else(|| ActorError::Range(format!("division trap at {at:#010x} ({a} / {b})")))
}

/// `(a·b) >> 12` the way the code forms it: the low word of `mult`, then `sra`.
fn dot3(a: [i32; 3], b: [i32; 3]) -> i32 {
    a[0].wrapping_mul(b[0])
        .wrapping_add(a[1].wrapping_mul(b[1]))
        .wrapping_add(a[2].wrapping_mul(b[2]))
}

fn object_i32(world: &World, o: usize, off: u32) -> Result<i32, ActorError> {
    match world.objects.get(o) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.i32(off),
        Some(ObjectEntry::Static(b)) => b.i32(off),
        Some(ObjectEntry::Removed) | None => {
            Err(ActorError::Range(format!("object {o} is not in the list")))
        }
    }
}

fn object_i16(world: &World, o: usize, off: u32) -> Result<i16, ActorError> {
    match world.objects.get(o) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.i16(off),
        Some(ObjectEntry::Static(b)) => b.i16(off),
        Some(ObjectEntry::Removed) | None => {
            Err(ActorError::Range(format!("object {o} is not in the list")))
        }
    }
}

/// The linked objects in list order (`[0x0007DCB8]`, then `[obj+0xC]`).
fn listed(world: &World) -> Vec<usize> {
    std::iter::successors(world.first_object(), |&o| world.next_object(o)).collect()
}

fn object_model(world: &World, g: &Geometry, o: usize) -> Result<CollisionMesh, ActorError> {
    let v = match world.objects.get(o) {
        Some(ObjectEntry::Ported(a)) => world.actor(*a)?.obj.value(0xCC)?,
        Some(ObjectEntry::Static(b)) => b.value(0xCC)?,
        Some(ObjectEntry::Removed) | None => {
            return Err(ActorError::Range(format!("object {o} is not in the list")));
        }
    };
    match world.as_ptr(v, "object model [obj+0xCC]")? {
        Ptr::Dpsx(h) => g.model(h),
        p => Err(ActorError::Kind(format!("object model {p:?}"))),
    }
}

/// The ported actor's words the collision code reads.
#[derive(Clone, Copy, Debug)]
struct Body {
    object: usize,
    pos: [i32; 3],
    prev: [i32; 3],
    f9c: u32,
    a0: u32,
    radius: i32,
    lift: i32,
}

fn body(world: &World, a: usize) -> Result<Body, ActorError> {
    let ac = world.actor(a)?;
    let o = &ac.obj;
    Ok(Body {
        object: ac.object,
        pos: [o.i32(0x34)?, o.i32(0x38)?, o.i32(0x3C)?],
        prev: [o.i32(0x54)?, o.i32(0x58)?, o.i32(0x5C)?],
        f9c: o.u32(0x9C)?,
        a0: o.u32(0xA0)?,
        // [[obj+0xE4]+0x28], [[obj+0xE4]+0x26]
        radius: o.i32(0x110)?,
        lift: i32::from(o.i16(0x10E)?),
    })
}

fn check_param_block(world: &World, a: usize) -> Result<(), ActorError> {
    match world.actor(a)?.obj.value(0xE4)? {
        Value::Ptr(Ptr::Field {
            actor,
            offset: 0xE8,
        }) if actor == a => Ok(()),
        v => Err(ActorError::Unsupported {
            what: format!("[obj+0xE4] = {v:?} instead of the object's own words from +0xE8"),
            site: None,
        }),
    }
}

/// Wall contact accumulator (the guest's 0x30-byte frame records at `sp+0x10`/`sp+0x40` of
/// `fn_00049B98`).
#[derive(Clone, Copy, Debug, Default)]
struct Walls {
    /// `+0`: mesh of the strongest contact (world mesh index).
    mesh: Option<u32>,
    /// `+4`: the object of the last object wall contact (object-table index; `fn_0004A5E8`).
    object: Option<usize>,
    /// `+0xC`: its polygon.
    face: i32,
    /// `+0x1C`, `+0x24`: summed pushes.
    push: [i32; 2],
    /// `+0x28`: number of contacts.
    count: i32,
    /// `+0x2C`: summed penetration.
    depth: i32,
}

/// `fn_0004A010`: the wall polygons of the elements listed in cell (`x`, `z`).
fn wall_cell(
    world: &World,
    g: &Geometry,
    b: &Body,
    x: i32,
    z: i32,
    r: &mut Walls,
) -> Result<(), ActorError> {
    if x < 0 || (x as u32) >= g.width || z < 0 || (z as u32) >= g.height {
        return unsupported("wall cell outside the grid (0x0004A044..0x0004A07C taken)");
    }
    let mask = if b.f9c & 0x0800_0000 != 0 { 0x10 } else { 0x20 };
    let rad = b.radius;
    let r2 = rad.wrapping_mul(rad);
    for &e in g.cell(x as u32, z as u32)? {
        let el = g.element(e)?;
        let mesh = g.mesh(el.mesh)?;
        if mesh.polygons == 0 {
            continue;
        }
        let [ex, ey, ez] = el.position;
        let s1 = b.pos[0].wrapping_sub(ex);
        let s3 = b.pos[1].wrapping_add(b.lift).wrapping_sub(ey);
        let s0 = b.pos[2].wrapping_sub(ez);
        let px = b.prev[0].wrapping_sub(ex);
        let py = b.prev[1].wrapping_add(b.lift).wrapping_sub(ey);
        let pz = b.prev[2].wrapping_sub(ez);
        // 0x0004A19C..0x0004A264: a nonzero element angle turns both positions by its negation
        // (MULT/MFLO low words, wrapping sums, SRA 12); 0x0004A268 copies them otherwise.
        let turn = i32::from(el.angle).wrapping_neg();
        let [cx, cz, qx, qz] = if turn != 0 {
            let s = world.tables.sin(turn);
            let c = world.tables.sin(turn.wrapping_add(0x400));
            [
                s0.wrapping_mul(s).wrapping_add(s1.wrapping_mul(c)) >> 12,
                s0.wrapping_mul(c).wrapping_sub(s1.wrapping_mul(s)) >> 12,
                pz.wrapping_mul(s).wrapping_add(px.wrapping_mul(c)) >> 12,
                pz.wrapping_mul(c).wrapping_sub(px.wrapping_mul(s)) >> 12,
            ]
        } else {
            [s1, s0, px, pz]
        };
        let mv = [
            cx.wrapping_sub(qx),
            s3.wrapping_sub(py),
            cz.wrapping_sub(qz),
        ];
        let cur = [cx, s3, cz];
        for t6 in 0..mesh.polygons {
            let p = Poly::read(world, mesh, t6)?;
            if u32::from(p.material) & mask != 0 {
                continue;
            }
            let [nx, ny, nz] = p.normal;
            // 0x0004A2D0: objects with [obj+0xA0] & 0x100 also test steep polygons.
            if b.a0 & 0x100 == 0 && ny >= 0x801 {
                continue;
            }
            if nx == 0 && nz == 0 {
                continue;
            }
            if dot3(mv, p.normal) > 0 {
                continue;
            }
            let d = (dot3(cur, p.normal) >> 12).wrapping_sub(p.distance);
            if d < rad.wrapping_neg() || d >= rad {
                continue;
            }
            let thr = (d.wrapping_shl(2).wrapping_add(d) >> 2).wrapping_neg();
            let room = r2.wrapping_sub(d.wrapping_mul(d));
            let n = p.edge_count();
            let mut inside = true;
            for (en, ed) in p.edges.iter().take(n) {
                let v = (dot3(*en, cur) >> 12).wrapping_sub(*ed);
                if v >= 0 {
                    continue;
                }
                if v < thr || room < v.wrapping_mul(v) {
                    inside = false;
                    break;
                }
            }
            if !inside {
                continue;
            }
            // 0x0004A478..0x0004A594: the push along the wall normal turned by the element angle.
            let s = world.tables.sin(i32::from(el.angle));
            let c = world.tables.cos(i32::from(el.angle));
            let wx = nz.wrapping_mul(s).wrapping_add(nx.wrapping_mul(c)) >> 12;
            let wz = nz.wrapping_mul(c).wrapping_sub(nx.wrapping_mul(s)) >> 12;
            let push = rad.wrapping_sub(d);
            r.count = r.count.wrapping_add(1);
            r.depth = r.depth.wrapping_add(push);
            r.push[0] = r.push[0].wrapping_add(wx.wrapping_mul(push) >> 12);
            r.push[1] = r.push[1].wrapping_add(wz.wrapping_mul(push) >> 12);
            let replace = match r.mesh {
                None => true,
                Some(m) => {
                    let old = Poly::read(world, g.mesh(m)?, r.face as u32)?;
                    (old.material & 0xF) < (p.material & 0xF)
                }
            };
            if replace {
                r.mesh = Some(el.mesh);
                r.face = t6 as i32;
            }
        }
    }
    Ok(())
}

/// `0x00049F18..0x00049F8C`: the grid cells under `pos ± radius`, clamped like the source.
/// A negative first column/row becomes zero (signed BGEZ); a last column/row that is unsigned-larger
/// than `width-1`/`height-1` (SLTU) becomes that value. The loop bounds stay signed (SLT).
fn wall_cell_range(pos: [i32; 3], radius: i32, width: u32, height: u32) -> [i32; 4] {
    let mut x0 = pos[0].wrapping_sub(radius) >> 12;
    let mut x1 = pos[0].wrapping_add(radius) >> 12;
    let mut z0 = pos[2].wrapping_sub(radius) >> 12;
    let mut z1 = pos[2].wrapping_add(radius) >> 12;
    if x0 < 0 {
        x0 = 0;
    }
    let last_column = width.wrapping_sub(1);
    if last_column < x1 as u32 {
        x1 = last_column as i32;
    }
    if z0 < 0 {
        z0 = 0;
    }
    let last_row = height.wrapping_sub(1);
    if last_row < z1 as u32 {
        z1 = last_row as i32;
    }
    [x0, x1, z0, z1]
}

/// `fn_00049ED8`: the cells under the object's radius, clamped to the grid.
fn wall_cells(world: &World, g: &Geometry, b: &Body, r: &mut Walls) -> Result<(), ActorError> {
    let [x0, x1, z0, z1] = wall_cell_range(b.pos, b.radius, g.width, g.height);
    // 49F90..49FD8: signed SLT loop bounds.
    for x in x0..=x1 {
        for z in z0..=z1 {
            wall_cell(world, g, b, x, z, r)?;
        }
    }
    Ok(())
}

/// `fn_0004A5E8`: the wall polygons of nearby objects with `[obj+0xA0] & 0x20`.
fn object_walls(world: &World, g: &Geometry, b: &Body, r: &mut Walls) -> Result<(), ActorError> {
    let mask = if b.f9c & 0x0800_0000 != 0 { 0x10 } else { 0x20 };
    for o in listed(world) {
        if o == b.object || object_i32(world, o, 0xA0)? & 0x20 == 0 {
            continue;
        }
        let sx = i32::from(object_i16(world, o, 0xD0)?);
        if sx == 0 {
            // 4A678..4A684: a collapsed X/Z model is skipped before position or mesh reads.
            if object_i16(world, o, 0xD4)? == 0 {
                continue;
            }
            return unsupported("object wall test with a zero scale +0xD0 (0x0004A678)");
        }
        let op = [
            object_i32(world, o, 0x34)?,
            object_i32(world, o, 0x38)?,
            object_i32(world, o, 0x3C)?,
        ];
        let dx = b.pos[0].wrapping_sub(op[0]);
        let dz = b.pos[2].wrapping_sub(op[2]);
        if (dx.wrapping_add(0x1000) as u32) >= 0x2001 || !(-0x1000..0x1001).contains(&dz) {
            continue;
        }
        let model = object_model(world, g, o)?;
        if model.polygons == 0 {
            continue;
        }
        let sy = i32::from(object_i16(world, o, 0xD2)?);
        let sz = i32::from(object_i16(world, o, 0xD4)?);
        // 4A6E4..4A758: signed maximum first, then its absolute value. The
        // per-axis inverse transforms below still use their original signed scales.
        let Some(s1) = object_wall_radius(b.radius, [sx, sy, sz])? else {
            continue;
        };
        let lift = b.lift;
        let mut s2 = b.pos[1].wrapping_add(lift).wrapping_sub(op[1]);
        let mut t7 = b.prev[1].wrapping_add(lift).wrapping_sub(op[1]);
        let t6p = b.prev[0].wrapping_sub(op[0]);
        let t3p = b.prev[2].wrapping_sub(op[2]);
        let v1 = (object_i32(world, o, 0x28)? >> 12).wrapping_neg();
        let a0 = i32::from(v1 as i16);
        let (mut t6, mut a1, mut t5, mut v1z) = if a0 == 0 {
            // 4A864..4A870 deliberately copy the current coordinates to both endpoints.
            let x = dx.wrapping_shl(12);
            let z = dz.wrapping_shl(12);
            (x, x, z, z)
        } else {
            let s = world.tables.sin(v1);
            let c = world.tables.cos(a0);
            (
                dz.wrapping_mul(s).wrapping_add(dx.wrapping_mul(c)),
                t3p.wrapping_mul(s).wrapping_add(t6p.wrapping_mul(c)),
                dz.wrapping_mul(c).wrapping_sub(dx.wrapping_mul(s)),
                t3p.wrapping_mul(c).wrapping_sub(t6p.wrapping_mul(s)),
            )
        };
        (t6, a1) = wall_scaled_horizontal(t6, a1, sx, [0x4A884, 0x4A8B8])?;
        if sy == 0 {
            // 4A96C/4A970: collapse both vertical coordinates; no division is executed.
            s2 = 0;
            t7 = 0;
        } else {
            s2 = div(s2.wrapping_shl(12), sy, 0x0004_A904)?;
            t7 = div(t7.wrapping_shl(12), sy, 0x0004_A938)?;
        }
        (t5, v1z) = wall_scaled_horizontal(t5, v1z, sz, [0x4A984, 0x4A9B8])?;
        let mv = [
            t6.wrapping_sub(a1),
            s2.wrapping_sub(t7),
            t5.wrapping_sub(v1z),
        ];
        let cur = [t6, s2, t5];
        for t9 in 0..model.polygons {
            let p = Poly::read(world, model, t9)?;
            if u32::from(p.material) & mask != 0 {
                continue;
            }
            let [nx, ny, nz] = p.normal;
            // 0x0004AA50..0x0004AA7C: without [obj+0xA0] & 0x100 a polygon with a normal y of 0x801 or
            // more is no wall (task 019: object 0x0019FC24 has the bit, so every polygon counts); a
            // horizontal normal of zero never
            if (b.a0 & 0x100 == 0 && ny >= 0x801) || (nx == 0 && nz == 0) {
                continue;
            }
            if dot3(mv, p.normal) > 0 {
                continue;
            }
            let d = (dot3(cur, p.normal) >> 12).wrapping_sub(p.distance);
            if d < s1.wrapping_neg() || d >= s1 {
                continue;
            }
            // 0x0004AB10..0x0004ABE8: inside every edge (as fn_0004A010), the radius room s1² - d²
            // ([sp+0x10] = s1², 0x0004AA10..0x0004AA18)
            let thr = (d.wrapping_shl(2).wrapping_add(d) >> 2).wrapping_neg();
            let room = s1.wrapping_mul(s1).wrapping_sub(d.wrapping_mul(d));
            let mut inside = true;
            for (en, ed) in p.edges.iter().take(p.edge_count()) {
                let v = (dot3(*en, cur) >> 12).wrapping_sub(*ed);
                if v >= 0 {
                    continue;
                }
                if v < thr || room < v.wrapping_mul(v) {
                    inside = false;
                    break;
                }
            }
            if !inside {
                continue;
            }
            // 0x0004ABF0..0x0004ACD4: the push along the normal turned back by the object's heading
            // [o+0x28], the depth scaled by the largest scale ($7 = +0xD0 here); the contact's object
            // and polygon at +4/+0xC
            let h = object_i32(world, o, 0x28)? >> 12;
            let s = world.tables.sin(h);
            let c = world.tables.cos(h);
            let wx = nz.wrapping_mul(s).wrapping_add(nx.wrapping_mul(c)) >> 12;
            let wz = nz.wrapping_mul(c).wrapping_sub(nx.wrapping_mul(s)) >> 12;
            let push = s1.wrapping_sub(d).wrapping_mul(sx) >> 12;
            r.object = Some(o);
            r.face = t9 as i32;
            r.depth = r.depth.wrapping_add(push);
            r.count = r.count.wrapping_add(1);
            r.push[0] = r.push[0].wrapping_add(wx.wrapping_mul(push) >> 12);
            r.push[1] = r.push[1].wrapping_add(wz.wrapping_mul(push) >> 12);
            // 0x0004ACD8..0x0004ACE4: with [obj+0x9C] & 0x100000 the first contact ends the search
            if b.f9c & 0x10_0000 != 0 {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// 4A6E4..4A758: normalize the query radius by the largest signed model scale.
fn object_wall_radius(radius: i32, scales: [i32; 3]) -> Result<Option<i32>, ActorError> {
    let [sx, sy, sz] = scales;
    let scale = sx.max(sy).max(sz);
    if scale == 0 {
        return Ok(None);
    }
    div(radius.wrapping_shl(12), scale.wrapping_abs(), 0x4A730).map(Some)
}

// 4A87C/4A97C select arithmetic shifts at exactly positive unity. Signed division would round
// negative fractional values toward zero, which differs from SRA at 4A8EC/F0 and 4A9EC/F0.
fn wall_scaled_horizontal(
    current: i32,
    previous: i32,
    scale: i32,
    divide_pcs: [u32; 2],
) -> Result<(i32, i32), ActorError> {
    if scale == 0x1000 {
        Ok((current >> 12, previous >> 12))
    } else {
        Ok((
            div(current, scale, divide_pcs[0])?,
            div(previous, scale, divide_pcs[1])?,
        ))
    }
}

/// The touch an object wall contact gives `other` (`0x00049DC4..0x00049DDC`): `[other+0x9C] |=
/// 0x04000000`, `[other+0xE0]` = the moving object `me`.
fn touch(world: &mut World, other: usize, me: usize) -> Result<(), ActorError> {
    match world.objects.get(other) {
        Some(ObjectEntry::Ported(x)) => {
            let x = *x;
            let o = &mut world.actor_mut(x)?.obj;
            let f = o.u32(0x9C)?;
            o.set_u32(0x9C, f | 0x0400_0000)?;
            o.set_value(0xE0, Value::Ptr(Ptr::Object(me)))
        }
        Some(ObjectEntry::Static(_)) => {
            let address = world
                .guest
                .objects
                .get(me)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("object {me}")))?;
            let Some(ObjectEntry::Static(b)) = world.objects.get_mut(other) else {
                return Err(ActorError::Range(format!("object {other}")));
            };
            let f = b.u32(0x9C)?;
            b.set_u32(0x9C, f | 0x0400_0000)?;
            b.set_value(0xE0, Value::Int(address as i32))
        }
        _ => Err(ActorError::Range(format!("object {other} is not listed"))),
    }
}

/// `fn_00049B98` for actor `a`.
fn walls(world: &mut World, g: &Geometry, a: usize) -> Result<(), ActorError> {
    let b = body(world, a)?;
    let mut r1 = Walls {
        face: -1,
        ..Walls::default()
    };
    let mut r2 = Walls {
        face: -1,
        ..Walls::default()
    };
    wall_cells(world, g, &b, &mut r1)?;
    if b.f9c & 0x200 == 0 {
        object_walls(world, g, &b, &mut r2)?;
    }
    let mut n = 0i32;
    let mut acc = [0i32; 2];
    let object_contact = r2.count != 0 && r2.depth != 0;
    if r1.count != 0 && r1.depth != 0 {
        n = r1.count;
        acc[0] = acc[0].wrapping_add(r1.push[0]);
        acc[1] = acc[1].wrapping_add(r1.push[1]);
        // 0x00049C8C..0x00049C9C: with an object contact too, the object's material wins
        if !object_contact {
            let m = r1
                .mesh
                .ok_or_else(|| ActorError::Range("wall contact without a mesh".into()))?;
            let p = Poly::read(world, g.mesh(m)?, r1.face as u32)?;
            let o = &mut world.actor_mut(a)?.obj;
            o.set_u8(0x106, p.material)?;
            let f = o.u16(0xEE)?;
            o.set_u16(0xEE, f | 4)?;
        }
    }
    if object_contact {
        // 0x00049D00..0x00049DDC: the pushes and the count add up; the object polygon's material, the
        // contact bit 8; a group of one in the other's +0x164 marks a touch ([obj+0x9C] |= 0x04000000,
        // [obj+0xE0] = the other) on that side
        n = n.wrapping_add(r2.count);
        acc[0] = acc[0].wrapping_add(r2.push[0]);
        acc[1] = acc[1].wrapping_add(r2.push[1]);
        let other = r2
            .object
            .ok_or_else(|| ActorError::Range("object wall contact without an object".into()))?;
        let model = object_model(world, g, other)?;
        let p = Poly::read(world, model, r2.face as u32)?;
        let me = world.actor(a)?.object;
        let (my_a4, my_164) = (
            world.actor(a)?.obj.u32(0xA4)?,
            world.actor(a)?.obj.u32(0x164)?,
        );
        let (its_a4, its_164) = (
            object_i32(world, other, 0xA4)? as u32,
            object_i32(world, other, 0x164)? as u32,
        );
        let o = &mut world.actor_mut(a)?.obj;
        o.set_u8(0x106, p.material)?;
        let f = o.u16(0xEE)?;
        o.set_u16(0xEE, f | 8)?;
        if my_164 & its_a4 != 0 {
            let f = o.u32(0x9C)?;
            o.set_u32(0x9C, f | 0x0400_0000)?;
            o.set_value(0xE0, Value::Ptr(Ptr::Object(other)))?;
        }
        if its_164 & my_a4 != 0 {
            touch(world, other, me)?;
        }
    }
    let o = &mut world.actor_mut(a)?.obj;
    if n == 0 {
        o.set_u16(0x10C, 0xFFFF)?;
        o.set_u8(0x106, 0xE)?;
        return Ok(());
    }
    // 0x00049DE8..0x00049DF4: with [obj+0x9C] & 0x100000 a contact moves nothing and leaves the angle
    if b.f9c & 0x10_0000 != 0 {
        return Ok(());
    }
    let angle = world.tables.ratan2(acc[0], acc[1])?.wrapping_neg();
    let dx = div(acc[0], n, 0x0004_9E20)?;
    let dz = div(acc[1], n, 0x0004_9E64)?;
    let o = &mut world.actor_mut(a)?.obj;
    o.set_u16(0x10C, angle as u16)?;
    o.set_u32(0x34, b.pos[0].wrapping_add(dx) as u32)?;
    o.set_u32(0x3C, b.pos[2].wrapping_add(dz) as u32)?;
    Ok(())
}

/// The owner stored in the target slot of a floor accumulator.
#[derive(Clone, Copy, Debug)]
enum FloorTarget {
    /// World accumulator `+0/+18/+30`: model-list-2 mesh index.
    Mesh(u32),
    /// Object accumulator `+4/+1C/+34`: stable object-table index.
    Object(usize),
}

/// The common 0x44-byte accumulator at `sp+0x10`/`sp+0x58` of `fn_00048804`.
#[derive(Clone, Copy, Debug)]
struct Floor {
    /// World `+0`, object `+4`: target of the floor polygon.
    target: Option<FloorTarget>,
    /// `+8`: floor height.
    y: i32,
    /// `+0xC`: best distance.
    best: i32,
    /// World `+0x10`: element; the object accumulator leaves this at `-1`.
    element: i32,
    /// `+0x14`: polygon.
    face: i32,
    /// World `+0x18`, object `+0x1C`: target of the first below-floor record.
    below_target: Option<FloorTarget>,
    /// `+0x20`: height of the first below-floor record.
    below_y: i32,
    /// `+0x24`: distance of the first below-floor record (not the main face at `+0x14`).
    below_best: i32,
    /// World `+0x28`: element of the first below-floor record.
    below_element: i32,
    /// `+0x2C`: polygon of the first below-floor record.
    below_face: i32,
    /// World `+0x30`, object `+0x34`: target of the secondary below-floor record.
    secondary_target: Option<FloorTarget>,
    /// `+0x38`: polygon of the secondary below-floor record.
    secondary_face: i32,
    /// `+0x3C`: height of the secondary below-floor record.
    secondary_y: i32,
    /// `+0x40`: distance of the secondary below-floor record.
    below_limit: i32,
}

impl Floor {
    fn new(wide: bool) -> Self {
        Floor {
            target: None,
            y: 0xFFFF_0000u32 as i32,
            best: 1_000_000,
            element: -1,
            face: -1,
            below_target: None,
            below_y: 10_000_000,
            below_best: -1_000_000,
            below_element: -1,
            below_face: -1,
            secondary_target: None,
            secondary_face: -1,
            secondary_y: if wide { 10_000_000 } else { 0 },
            below_limit: if wide { -10_000_000 } else { 0 },
        }
    }

    fn material(
        &self,
        world: &World,
        g: &Geometry,
        target: FloorTarget,
        face: i32,
    ) -> Result<u8, ActorError> {
        let mesh = match target {
            FloorTarget::Mesh(mesh) => g.mesh(mesh)?,
            FloorTarget::Object(object) => object_model(world, g, object)?,
        };
        Poly::read(world, mesh, face as u32).map(|p| p.material)
    }
}

/// `fn_00049000`: the floor polygons of the elements of the cell under the object.
fn world_floor(
    world: &World,
    g: &Geometry,
    b: &Body,
    step: i32,
    f: &mut Floor,
) -> Result<(), ActorError> {
    let cx = b.pos[0] >> 12;
    let cz = b.pos[2] >> 12;
    if cx < 0 || (cx as u32) >= g.width || cz < 0 || (cz as u32) >= g.height {
        //49040/49054/4905C/49070 branch straight to4957C's epilogue, without
        // touching the caller's floor candidates. The caller still queries object floors.
        return Ok(());
    }
    let mask = if b.f9c & 0x0800_0000 != 0 { 0x10 } else { 0x20 };
    for &e in g.cell(cx as u32, cz as u32)? {
        let el = g.element(e)?;
        let mesh = g.mesh(el.mesh)?;
        if mesh.polygons == 0 {
            continue;
        }
        let [ex, ey, ez] = el.position;
        let s2 = b.pos[1].wrapping_sub(ey).wrapping_add(step);
        let (s1, a1) = floor_local_xz(
            &world.tables,
            b.pos[0].wrapping_sub(ex),
            b.pos[2].wrapping_sub(ez),
            el.angle,
        );
        let mut i = 0u32;
        while i < mesh.polygons {
            let p = Poly::read(world, mesh, i)?;
            i += 1;
            if u32::from(p.material) & mask != 0 {
                continue;
            }
            let [nx, ny, nz] = p.normal;
            if ny == 0 {
                continue;
            }
            if b.f9c & 0x20_0000 == 0 && ny < 0 {
                continue;
            }
            let num = p.distance.wrapping_shl(12).wrapping_sub(
                nx.wrapping_mul(s1)
                    .wrapping_add(ny.wrapping_mul(s2))
                    .wrapping_add(nz.wrapping_mul(a1)),
            );
            let t7 = div(num, ny.wrapping_neg(), 0x0004_9290)?;
            let thr = -0x40 - ((0x1000 - ny) >> 6);
            let t8 = s2.wrapping_sub(t7);
            let edges_pass = |p: &Poly| {
                p.edges
                    .iter()
                    .take(p.edge_count())
                    .all(|(en, ed)| (dot3(*en, [s1, t8, a1]) >> 12).wrapping_sub(*ed) >= thr)
            };
            if t7 < -0x80 {
                // a3 is sp+0x10: +0x24 is sp+0x34, the first below-floor distance.
                let first_below = ny > 0 && f.below_best < t7;
                let take = first_below || f.below_limit < t7;
                if take && edges_pass(&p) {
                    if first_below {
                        // 494E8..49524: the first below-floor record.
                        f.below_best = t7;
                        f.below_target = Some(FloorTarget::Mesh(el.mesh));
                        f.below_face = (i - 1) as i32;
                        f.below_y = t8.wrapping_add(ey);
                        f.below_element = e as i32;
                    } else {
                        // 49528..49558: the separate record consumed at 489E8.
                        f.secondary_target = Some(FloorTarget::Mesh(el.mesh));
                        f.secondary_face = (i - 1) as i32;
                        f.secondary_y = t8.wrapping_add(ey);
                        f.below_limit = t7;
                    }
                }
                continue;
            }
            if t7 >= f.best || ny <= 0 {
                continue;
            }
            if !edges_pass(&p) {
                continue;
            }
            f.best = t7;
            f.target = Some(FloorTarget::Mesh(el.mesh));
            f.y = t8.wrapping_add(ey);
            f.face = (i - 1) as i32;
            f.element = e as i32;
            if b.f9c & 0x10_0000 != 0 {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// `49148..491E0`: inverse element yaw, retaining only MULT's low word before SRA.
fn floor_local_xz(tables: &crate::math::Tables, x: i32, z: i32, angle: i16) -> (i32, i32) {
    if angle == 0 {
        // The original bypasses multiplication here, including its overflow behavior.
        return (x, z);
    }
    let inverse = i32::from(angle).wrapping_neg();
    let sin = tables.sin(inverse);
    let cos = tables.cos(inverse);
    (
        z.wrapping_mul(sin).wrapping_add(x.wrapping_mul(cos)) >> 12,
        z.wrapping_mul(cos).wrapping_sub(x.wrapping_mul(sin)) >> 12,
    )
}

/// `fn_000495A8`: the floor polygons of nearby objects with `[obj+0xA0] & 0x20`.
fn object_floor(
    world: &World,
    g: &Geometry,
    b: &Body,
    step: i32,
    f: &mut Floor,
) -> Result<(), ActorError> {
    let mask = if b.f9c & 0x0800_0000 != 0 { 0x10 } else { 0x20 };
    for o in listed(world) {
        if o == b.object || object_i32(world, o, 0xA0)? & 0x20 == 0 {
            continue;
        }
        let sx = i32::from(object_i16(world, o, 0xD0)?);
        let sz = i32::from(object_i16(world, o, 0xD4)?);
        // 49628..49644: only two zero horizontal scales skip the object here. Other zero divisors
        // retain the original division trap at their actual instruction site.
        if sx == 0 && sz == 0 {
            continue;
        }
        let op = [
            object_i32(world, o, 0x34)?,
            object_i32(world, o, 0x38)?,
            object_i32(world, o, 0x3C)?,
        ];
        let dx = b.pos[0].wrapping_sub(op[0]);
        let dz = b.pos[2].wrapping_sub(op[2]);
        if (dx.wrapping_add(0x1000) as u32) >= 0x2001 || !(-0x1000..0x1001).contains(&dz) {
            continue;
        }
        let model = object_model(world, g, o)?;
        if model.polygons == 0 {
            continue;
        }
        let ang = (object_i32(world, o, 0x28)? >> 12).wrapping_neg();
        let s = world.tables.sin(ang);
        let c = world.tables.cos(i32::from(ang as i16));
        let mut s0 = dz.wrapping_mul(s).wrapping_add(dx.wrapping_mul(c));
        let mut s1 = b.pos[1].wrapping_sub(op[1]);
        let mut a1 = dz.wrapping_mul(c).wrapping_sub(dx.wrapping_mul(s));
        let sy = i32::from(object_i16(world, o, 0xD2)?);
        // 49734..49778: zero Y scale produces zero before the common step add.
        s1 = if sy == 0 {
            0
        } else {
            div(s1.wrapping_shl(12), sy, 0x0004_9740)?
        }
        .wrapping_add(step);
        s0 = if sx == 0x1000 {
            s0 >> 12
        } else {
            div(s0, sx, 0x0004_9790)?
        };
        a1 = if sz == 0x1000 {
            a1 >> 12
        } else {
            div(a1, sz, 0x0004_97D8)?
        };
        for t9 in 0..model.polygons {
            let p = Poly::read(world, model, t9)?;
            if u32::from(p.material) & mask != 0 {
                continue;
            }
            let [nx, ny, nz] = p.normal;
            if ny == 0 {
                continue;
            }
            if b.f9c & 0x20_0000 == 0 && ny < 0 {
                continue;
            }
            let num = p.distance.wrapping_shl(12).wrapping_sub(
                nx.wrapping_mul(s0)
                    .wrapping_add(ny.wrapping_mul(s1))
                    .wrapping_add(nz.wrapping_mul(a1)),
            );
            let t7 = div(num, ny.wrapping_neg(), 0x0004_98BC)?;
            let t6 = s1.wrapping_sub(t7);
            let top = (t6.wrapping_mul(sy) >> 12).wrapping_add(op[1]);
            let thr = -0x40 - ((0x1000 - ny) >> 6);
            let edges_pass = || {
                p.edges
                    .iter()
                    .take(p.edge_count())
                    .all(|(en, ed)| (dot3(*en, [s0, t6, a1]) >> 12).wrapping_sub(*ed) >= thr)
            };
            if t7 >= -0x80 {
                // 498F8..49A0C: best distance first, then positive normal and strictly higher top.
                if t7 < f.best && ny > 0 && f.y < top && edges_pass() {
                    f.y = top;
                    f.best = t7;
                    f.target = Some(FloorTarget::Object(o));
                    f.face = t9 as i32;
                    if b.f9c & 0x10_0000 != 0 {
                        return Ok(());
                    }
                }
                continue;
            }
            // 49A10..49B44: the first positive below-floor record and the secondary record have
            // independent limits. A positive candidate that no longer beats below_y falls through
            // to the secondary record, exactly as 49B08..49B44 does.
            let first_below = ny > 0 && top < f.below_y;
            if !(first_below || top < f.secondary_y) || !edges_pass() {
                continue;
            }
            if ny > 0 && top < f.below_y {
                f.below_y = top;
                f.below_best = t7;
                f.below_target = Some(FloorTarget::Object(o));
                f.below_face = t9 as i32;
            } else {
                f.secondary_target = Some(FloorTarget::Object(o));
                f.secondary_face = t9 as i32;
                f.secondary_y = top;
                f.below_limit = t7;
            }
        }
    }
    Ok(())
}

fn write_contact(
    world: &mut World,
    g: &Geometry,
    a: usize,
    f: &Floor,
    below: bool,
) -> Result<(), ActorError> {
    let (target, y, element, face) = if below {
        (f.below_target, f.below_y, f.below_element, f.below_face)
    } else {
        (f.target, f.y, f.element, f.face)
    };
    // 48B00/48B80 and 48C40/48CC0 store the height before dereferencing the polygon owner.
    world.actor_mut(a)?.obj.set_u32(0xE8, y as u32)?;
    let target = target.ok_or_else(|| {
        let (branch, read) = if below {
            (0x48CB8, 0x48CCC)
        } else {
            (0x48B78, 0x48B8C)
        };
        ActorError::Range(format!(
            "floor record without a target: branch 0x{branch:08X}, object read 0x{read:08X}"
        ))
    })?;
    let material = f.material(world, g, target, face)?;
    world.actor_mut(a)?.obj.set_u8(0xEC, material)?;
    match target {
        FloorTarget::Mesh(_) => {
            let o = &mut world.actor_mut(a)?.obj;
            let fl = o.u16(0xEE)?;
            if below {
                o.set_u16(0xEE, fl | 1)?;
                let fl = o.u16(0xEE)?;
                o.set_u16(0xEE, fl & !2)?;
            } else {
                o.set_u16(0xEE, (fl & !2) | 1)?;
            }
            o.set_u16(0xF4, element as u16)?;
            o.set_u16(0xF6, face as u16)
        }
        FloorTarget::Object(object) => {
            // 48BC0..48BD8 and 48CFC..48D18 divide the guest pointer delta by OBJECT_SIZE (0x16C).
            let o = &mut world.actor_mut(a)?.obj;
            o.set_u16(0xF0, object as u16)?;
            o.set_u16(0xF2, face as u16)?;
            let fl = o.u16(0xEE)?;
            o.set_u16(0xEE, (fl & !1) | 2)
        }
    }
}

fn write_secondary(world: &mut World, g: &Geometry, a: usize, f: &Floor) -> Result<(), ActorError> {
    // 48A08/48A50 precede the selected polygon-owner dereference, including a null target.
    world
        .actor_mut(a)?
        .obj
        .set_u32(0x108, f.secondary_y as u32)?;
    let target = f.secondary_target.ok_or_else(|| {
        ActorError::Range(
            "secondary floor record without a target: branch 0x00048A48, object read 0x00048A5C"
                .into(),
        )
    })?;
    let material = f.material(world, g, target, f.secondary_face)?;
    let o = &mut world.actor_mut(a)?.obj;
    o.set_u8(0xED, material)?;
    let comparison = o.i32(0x38)?.wrapping_add(o.i32(0xF8)?);
    if comparison >= f.secondary_y {
        let fl = o.u16(0xEE)?;
        o.set_u16(0xEE, fl | 0x10)?;
    }
    Ok(())
}

fn write_history(
    world: &mut World,
    g: &Geometry,
    a: usize,
    f: &Floor,
    below: bool,
    object_history: bool,
) -> Result<(), ActorError> {
    let (target, y, face) = if below {
        (f.below_target, f.below_y, f.below_face)
    } else {
        (f.target, f.y, f.face)
    };
    let (height_offset, material_offset) = if object_history {
        (0x100, 0x105)
    } else {
        (0xFC, 0x104)
    };
    match target {
        Some(target) => {
            world.actor_mut(a)?.obj.set_u32(height_offset, y as u32)?;
            let material = f.material(world, g, target, face)?;
            world.actor_mut(a)?.obj.set_u8(material_offset, material)?;
        }
        None => {
            let o = &mut world.actor_mut(a)?.obj;
            o.set_u32(height_offset, 0xFFFF_0000)?;
            o.set_u8(material_offset, 0xE)?;
        }
    }
    let o = &mut world.actor_mut(a)?.obj;
    if o.u8(material_offset)? == 0xE {
        o.set_u32(height_offset, 0xFFFF_0000)?;
    }
    Ok(())
}

/// `fn_00048804` for actor `a`.
fn floor(world: &mut World, g: &Geometry, a: usize) -> Result<(), ActorError> {
    let b = body(world, a)?;
    let wide = b.f9c & 0x20_0000 != 0;
    // [gp+0x175C] = [obj+0x20] is a global the scenario's ported code never reads back.
    let step = if wide {
        world.actor(a)?.obj.i32(0xF8)? >> 1
    } else {
        0x400
    };
    let mut f = Floor::new(wide);
    let mut of = Floor::new(wide);
    world_floor(world, g, &b, step, &mut f)?;
    if b.f9c & 0x400 == 0 {
        object_floor(world, g, &b, step, &mut of)?;
    }
    if wide {
        let o = &mut world.actor_mut(a)?.obj;
        let fl = o.u16(0xEE)?;
        o.set_u16(0xEE, fl & 0xFFEF)?;
        o.set_u32(0x108, 0x003E_8000)?;
        o.set_u8(0xED, 0xE)?;
        if f.secondary_face != -1 || of.secondary_face != -1 {
            // 489E8..48A94: equal heights select the object record.
            let selected = if f.secondary_y < of.secondary_y {
                &f
            } else {
                &of
            };
            write_secondary(world, g, a, selected)?;
        }
    }
    if f.face != -1 || of.face != -1 {
        // 48AD0..48AF4: the world wins only at a strictly greater object height; equality selects
        // the object. The null object target is the original no-object fallback.
        let selected = if of.face != -1 && of.y >= f.y {
            &of
        } else {
            &f
        };
        write_contact(world, g, a, selected, false)?;
    } else {
        let below = if f.below_face != -1 || of.below_face != -1 {
            Some(if f.below_y < of.below_y { &f } else { &of })
        } else {
            None
        };
        let mut below_written = false;
        if b.f9c & 0x4_0000 == 0
            && let Some(selected) = below
        {
            write_contact(world, g, a, selected, true)?;
            below_written = true;
        }
        if !below_written && b.a0 & 0x100 == 0 {
            if b.f9c & 0x4_0000 != 0 {
                // 48D80 branches away when the bit is ZERO; restoration requires a set bit.
                let ac = world.actor(a)?;
                let previous = [ac.obj.i32(0x54)?, ac.obj.i32(0x5C)?];
                let current = [ac.obj.i32(0x34)?, ac.obj.i32(0x3C)?];
                let direction = world.tables.ratan2(
                    previous[0].wrapping_sub(current[0]),
                    previous[1].wrapping_sub(current[1]),
                )?;
                let o = &mut world.actor_mut(a)?.obj;
                o.set_u16(0x10C, direction.wrapping_neg() as u16)?;
                o.set_u32(0x34, previous[0] as u32)?;
                o.set_u32(0x3C, previous[1] as u32)?;
                let fl = o.u16(0xEE)?;
                o.set_u16(0xEE, (fl & !2) | 5)?;
            } else {
                world.actor_mut(a)?.obj.set_u8(0xEC, 0xE)?;
            }
        }
    }
    let o = &mut world.actor_mut(a)?.obj;
    // 48DFC..48E2C runs even when A0&0x100 preserves the previous material.
    if o.u8(0xEC)? == 0xE {
        o.set_u32(0xE8, 0xFFFF_0000)?;
        let fl = o.u16(0xEE)?;
        o.set_u16(0xEE, fl & !3)?;
    }
    // 48E30..48EFC and 48F00..48FDC retain independent world/object candidate histories.
    if f.face != -1 {
        write_history(world, g, a, &f, false, false)?;
    } else if f.below_face != -1 && b.f9c & 0x4_0000 == 0 {
        write_history(world, g, a, &f, true, false)?;
    } else {
        write_history(world, g, a, &Floor::new(wide), false, false)?;
    }
    if of.face != -1 {
        write_history(world, g, a, &of, false, true)?;
    } else if of.below_face != -1 && b.f9c & 0x4_0000 == 0 {
        write_history(world, g, a, &of, true, true)?;
    } else {
        write_history(world, g, a, &Floor::new(wide), false, true)?;
    }
    Ok(())
}

/// One pass of `fn_0003AF0C` over the ported actors with an already built [`Geometry`].
pub fn physics_phase_with(world: &mut World, g: &Geometry) -> Result<(), ActorError> {
    // 0x0003AF3C..0x0003AF58: a pending pair request runs the pair-list rebuild fn_00039E14 first
    // (task 019, crate::pairs); the request stays set until the next object phase clears it. A missing
    // initial list is rebuilt natively too; it is not an empty pair list.
    if world.engine.pair_request != 0 || world.pairs.list.is_none() {
        crate::pairs::rebuild(world)?;
    }
    let group_filter = world.engine.word(0x0008_03E4)?;
    let order: Vec<usize> = listed(world)
        .into_iter()
        .filter_map(|o| world.actor_of(o))
        .collect();
    for &a in &order {
        let o = &mut world.actor_mut(a)?.obj;
        let a0 = o.u32(0xA0)?;
        let f9c = o.u32(0x9C)? & 0xFF3F_FFFF;
        let a0m = a0 & 0xFCFF_FFFF;
        o.set_u32(0xA0, a0m)?;
        o.set_u32(0x9C, f9c)?;
        if a0m & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880 {
            continue;
        }
        // 0x0003AFB4..0x0003AFE0: with a group filter only the actors of its groups (or of none).
        if group_filter != 0 {
            let a4 = o.u32(0xA4)?;
            if group_filter & a4 == 0 && a4 != 0 {
                continue;
            }
        }
        if f9c & 0x4_8000 == 0 {
            continue;
        }
        check_param_block(world, a)?;
        let o = &mut world.actor_mut(a)?.obj;
        let fl = o.u16(0xEE)?;
        o.set_u16(0xEE, fl & 0xFFF3)?;
        if f9c & 0x4_0000 != 0 {
            walls(world, g, a)?;
            if world.actor(a)?.object == world.camera && world.actor(a)?.obj.i16(0x10C)? != -1 {
                walls(world, g, a)?;
            }
        }
        if world.actor(a)?.obj.u32(0x9C)? & 0x8000 != 0 {
            floor(world, g, a)?;
        }
    }
    // 0x0003B0C0: the pair-contact consumer runs once after the per-object floor/wall loop.
    crate::pair_contact::run(world)?;
    // Second loop (0x0003B0DC..0x0003B40C): the platform branch for objects standing on others.
    for &a in &order {
        let o = &world.actor(a)?.obj;
        let a0 = o.u32(0xA0)?;
        if a0 & 0x1_8000 == 0x1_8000 || a0 & 0x880 == 0x880 || o.u32(0x9C)? & 0x4_8000 == 0 {
            continue;
        }
        if group_filter != 0 {
            let group = o.u32(0xA4)?;
            if group_filter & group == 0 && group != 0 {
                continue;
            }
        }
        if o.u16(0xEE)? & 2 != 0 {
            crate::startup_platform::execute(world, a, |_| {})?;
        }
    }
    Ok(())
}

/// The wall query `fn_00049B98` for actor `a` outside the physics phase (op `0x1B6`,
/// `fn_0003ED70`): the same solver and resource geometry as the phase.
pub fn wall_query(world: &mut World, a: usize) -> Result<(), ActorError> {
    check_param_block(world, a)?;
    let g = match world.geometry.take() {
        Some(g) => g,
        None => std::rc::Rc::new(Geometry::from_world(world)?),
    };
    let r = walls(world, &g, a);
    world.geometry = Some(g);
    r
}

/// The floor query `fn_00048804` for actor `a` outside the physics phase (op `0xC0`, `fn_0003ECE0`, task
/// 020): the same query the phase runs, on the world's collision data (parsed first if no phase has
/// run yet). The caller does what the op does around it.
pub fn floor_query(world: &mut World, a: usize) -> Result<(), ActorError> {
    check_param_block(world, a)?;
    let g = match world.geometry.take() {
        Some(g) => g,
        None => std::rc::Rc::new(Geometry::from_world(world)?),
    };
    let r = floor(world, &g, a);
    world.geometry = Some(g);
    r
}

/// One pass of `fn_0003AF0C` over the ported actors (parses the chunk's collision data first).
pub fn physics_phase(world: &mut World) -> Result<(), ActorError> {
    let g = match world.geometry.take() {
        Some(g) => g,
        None => std::rc::Rc::new(Geometry::from_world(world)?),
    };
    let r = physics_phase_with(world, &g);
    world.geometry = Some(g);
    r
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod rotation036_tests {
    use super::floor_local_xz;
    use crate::math::Tables;
    use hp2_potter_static_world::Executable;

    #[test]
    fn wall_cells_clamp_to_the_grid_like_49ed8() {
        use super::wall_cell_range;
        // Inside: (pos ± r) >> 12 unchanged.
        assert_eq!(
            wall_cell_range([0x5800, 0, 0x7C00], 0x400, 32, 16),
            [5, 5, 7, 8]
        );
        // 49F48/49F70: negative first column/row become zero.
        assert_eq!(
            wall_cell_range([0x200, 0, 0x200], 0x400, 32, 16),
            [0, 0, 0, 0]
        );
        // 49F64/49F8C: a last column/row past width-1/height-1 becomes it (task063 Apothecary).
        assert_eq!(
            wall_cell_range([0x1F_F00, 0, 0xF_F00], 0x400, 32, 16),
            [31, 31, 15, 15]
        );
        // SLTU: a negative last column is unsigned-larger and also becomes width-1; the signed
        // loop then runs from 0 to width-1.
        assert_eq!(
            wall_cell_range([-0x2000, 0, 0x1000], 0x400, 32, 16),
            [0, 31, 0, 1]
        );
    }

    #[test]
    fn wall_radius_uses_signed_maximum_before_absolute_value_and_zero_gate() {
        use super::object_wall_radius;
        assert_eq!(
            object_wall_radius(513, [0x1000, 0x2000, 0x800]).unwrap(),
            Some(256)
        );
        assert_eq!(
            object_wall_radius(513, [0x1000, 0x800, 0x4000]).unwrap(),
            Some(128)
        );
        assert_eq!(
            object_wall_radius(513, [-0x4000, -0x1000, -0x2000]).unwrap(),
            Some(513)
        );
        assert_eq!(
            object_wall_radius(513, [-0x1000, 0, -0x2000]).unwrap(),
            None
        );
    }

    #[test]
    fn wall_unity_scale_uses_signed_shift_instead_of_division_rounding() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        use super::wall_scaled_horizontal;
        for pcs in [[0x4A884, 0x4A8B8], [0x4A984, 0x4A9B8]] {
            assert_eq!(
                wall_scaled_horizontal(-1, -4097, 0x1000, pcs).unwrap(),
                (-1, -2)
            );
            assert_eq!(
                wall_scaled_horizontal(i32::MIN, i32::MAX, 0x1000, pcs).unwrap(),
                (-524288, 524287)
            );
            assert_eq!(
                wall_scaled_horizontal(-1, -4097, 0x800, pcs).unwrap(),
                (0, -2)
            );
            assert_eq!(
                wall_scaled_horizontal(-1, -4097, -0x1000, pcs).unwrap(),
                (0, 1)
            );
            assert!(wall_scaled_horizontal(1, 2, 0, pcs).is_err());
            assert!(wall_scaled_horizontal(i32::MIN, 0, -1, pcs).is_err());
        }

        let exe = Executable::parse(&hp2_test_data::us_gam().unwrap()).unwrap();
        for (pc, word) in [
            (0x4A87C, 0x1082001Bu32),
            (0x4A8EC, 0x000E7303),
            (0x4A8F0, 0x00052B03),
            (0x4A8FC, 0x1080001B),
            (0x4A96C, 0x00009021),
            (0x4A970, 0x02407821),
            (0x4A97C, 0x1082001B),
            (0x4A9EC, 0x000D6B03),
            (0x4A9F0, 0x00031B03),
        ] {
            assert_eq!(exe.bytes_at(pc, 4).unwrap(), word.to_le_bytes(), "{pc:X}");
        }
    }

    #[test]
    fn floor_inverse_yaw_preserves_signed_angle_and_low_product_words() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let bytes = hp2_test_data::us_gam().unwrap();
        let exe = Executable::parse(&bytes).unwrap();
        let tables = Tables::new(&exe).unwrap();
        assert_eq!(floor_local_xz(&tables, 100, 200, 0x400), (-200, 100));
        assert_eq!(floor_local_xz(&tables, 100, 200, -0x400), (200, -100));
        assert_eq!(
            floor_local_xz(&tables, 524_288, -524_289, 0),
            (524_288, -524_289)
        );
        assert_eq!(
            floor_local_xz(&tables, 524_288, -524_289, 0x1000),
            (-524_288, 524_287)
        );
        assert_eq!(
            floor_local_xz(&tables, 524_288, -524_289, i16::MIN),
            (-524_288, 524_287)
        );
        // Independent source anchors: signed LH, inverse angle, low products and SRA.
        for (pc, word) in [
            (0x49148, 0x8463_0002u32),
            (0x49150, 0x0003_4023),
            (0x49178, 0x0083_0018),
            (0x491A0, 0x00A2_0018),
            (0x491B0, 0x0082_0018),
            (0x491C0, 0x00A3_0018),
            (0x491C8, 0x0002_8B03),
            (0x491D8, 0x0002_2B03),
        ] {
            assert_eq!(exe.bytes_at(pc, 4).unwrap(), word.to_le_bytes());
        }
    }
}
