//! A native port of the static world pass of `US.GAM`: the per-element transform, the vertex pass
//! `fn_0005D748` and the face pass `fn_0005D87C`, producing the GP0 packets and ordering-table
//! buckets the game produces for the same inputs.
//!
//! | Step | US.GAM instructions | Here |
//! |---|---|---|
//! | `B[k] = rot(0, k * 0x400 << 12, 0)` with the Euler-angle routine `fn_00013ED4` and the sine table at `0x000718F8` | call `0x0001C0EC` (angles `{0, k << 22, 0}`), `0x00013ED4..0x000141B4` | [`rotation_matrix`], [`quarter_turns`] |
//! | Per frame: `M[k] = R_cam * B[k]`, three `MVMVA sf=1 cv=none` per matrix (one per column) | `0x0001B900..0x0001BA04` | [`element_matrices`] |
//! | Per element: `TR = R_cam * p + TR_cam`, `p` split into `p >> 15` (`MVMVA sf=0`, then `<< 3`) and `p & 0x7FFF` (`MVMVA sf=1 cv=TR`), sign handled on the magnitude | `0x0001BB1C..0x0001BC00` | [`element_translation`] |
//! | The item: `M[(h2 >> 10) & 3]`, element index at `+0x12`, `TR` | `0x0001BC04..0x0001BC64`, `0x0001BE28` | [`Item`] |
//! | Per item: LOD mesh (`h62`) when `(x - cx)^2 + (z - cz)^2 > [0x0007E4D8]`, color set by the mode byte and `[0x0007DC0C]` | `0x0001D9B8..0x0001DB7C` | [`select_mesh_and_colors`] |
//! | Vertex pass: `RTPS`; screen word `((sy * 5 / 8) << 16) + sx` (unsigned halves); flag word `SZ3 << 8` with near, far, twice-near and off-screen bits | `0x0005D748..0x0005D878` | [`vertex_pass`] |
//! | Face pass: clip tests on the flag words, back-face `NCLIP`, packet `GP0(3Ch/3Eh)` quad or `GP0(34h/36h)` triangle with vertex colors and the texture record, ordering-table bucket from the largest depth | `0x0005D87C..0x0005DD28` | [`face_pass`] |
//! | Near pass: triangle/quad case selection, 12-bit position/color/UV interpolation at depth `0x400`, `RTPT`/`RTPS`, winding, packets and OT insertion | `0x0001DBE8..0x0001EAE4` | [`near_face_pass`] |
//!
//! Not ported: the visibility builder that chooses the items (`fn_0001B788` outside its transform
//! arithmetic). Faces the face pass marks with bit 20 of their third word are reported in
//! [`ItemOutput::near_faces`] and emitted by [`near_face_pass`].

use crate::dpsx::{DpsxWorld, Element, Face, Mesh};
use crate::gte::Gte;
use crate::tpsx::TextureRecord;
use crate::{Executable, WorldError};

/// The sine table `fn_00013ED4` reads (4096 halfwords).
pub const SINE_TABLE: u32 = 0x0007_18F8;

/// A 3 x 3 rotation matrix as libgte stores it (row-major halfwords) plus a translation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, hp2_checkpoint::Snapshot)]
pub struct Matrix {
    /// Rows.
    pub m: [i16; 9],
    /// Translation.
    pub t: [i32; 3],
}

/// The GTE screen registers `RTPS` uses (set outside the static pass).
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Screen {
    /// OFX.
    pub ofx: i32,
    /// OFY.
    pub ofy: i32,
    /// H.
    pub h: u16,
    /// DQA.
    pub dqa: i16,
    /// DQB.
    pub dqb: i32,
}

/// Globals the passes read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct PassGlobals {
    /// `[0x0007F72C]`: the near depth of the vertex flags.
    pub near: i32,
    /// `[0x0007F428]`: the far depth.
    pub far: i32,
    /// `[0x0007E4D8]`: squared LOD distance.
    pub lod_distance_sq: u32,
    /// `[0x0007DC0C]`: the global the color-set choice of mode 1 reads.
    pub color_set_global: u32,
}

/// `fn_00013ED4(angles, out)`: the rotation matrix of the angle vector `angles` (words, the
/// routine shifts each right by 12 and wraps it to 12 bits).
pub fn rotation_matrix(exe: &Executable, angles: [i32; 3]) -> Result<[i16; 9], WorldError> {
    let s = |i: i32| -> Result<i32, WorldError> {
        let index = u32::try_from(i & 0xFFF).map_err(|_| WorldError::Range("angle"))?;
        Ok(i32::from(exe.i16_at(SINE_TABLE + index * 2)?))
    };
    let c = |i: i32| s(i.wrapping_add(0x400));
    let (t0, t1, t2) = (angles[0] >> 12, angles[1] >> 12, angles[2] >> 12);
    let mut m = [0i32; 9];
    m[5] = s(t0)?.wrapping_neg();
    m[3] = (s(t0.wrapping_add(t2))? - s(t0.wrapping_sub(t2))?) >> 1;
    m[4] = (c(t0.wrapping_add(t2))? + c(t0.wrapping_sub(t2))?) >> 1;
    m[2] = (s(t0.wrapping_add(t1))? - s(t0.wrapping_sub(t1))?) >> 1;
    m[8] = (c(t0.wrapping_add(t1))? + c(t0.wrapping_sub(t1))?) >> 1;
    let (a, b) = (t0.wrapping_sub(t1), t0.wrapping_add(t1));
    // 0x00013FE0..0x000140C0
    let x = s(a.wrapping_add(t2))?;
    let y = s(a.wrapping_sub(t2))?;
    let mut t6 = y + x;
    let mut t4 = x - y;
    let z = s(b.wrapping_add(t2))?;
    t6 += z;
    t4 -= z;
    let w = s(b.wrapping_sub(t2))?;
    t6 += w;
    t4 += w;
    t4 >>= 2;
    t6 >>= 2;
    let u = s(t1.wrapping_sub(t2).wrapping_add(0x400))? >> 1;
    t4 += u;
    t6 += u;
    let v = s(t1.wrapping_add(t2).wrapping_add(0x400))? >> 1;
    t4 += v;
    t6 -= v;
    m[0] = t4;
    m[7] = t6;
    // 0x000140C4..0x000141AC
    let p = s(a.wrapping_sub(t2).wrapping_add(0x400))?;
    let q = s(a.wrapping_add(t2).wrapping_add(0x400))?;
    let mut t6 = p - q;
    let mut t4 = p + q;
    let r = s(b.wrapping_sub(t2).wrapping_add(0x400))?;
    t6 += r;
    t4 -= r;
    let o = s(b.wrapping_add(t2).wrapping_add(0x400))?;
    t6 -= o;
    t4 -= o;
    t4 >>= 2;
    t6 >>= 2;
    let g = s(t1.wrapping_sub(t2))? >> 1;
    t4 += g;
    t6 -= g;
    let h = s(t1.wrapping_add(t2))? >> 1;
    t4 -= h;
    t6 -= h;
    m[1] = t4;
    m[6] = t6;
    Ok(m.map(|v| v as i16))
}

/// The four element rotations `B[k] = fn_00013ED4({0, k << 22, 0})`, `k = 0..3` (call
/// `0x0001C0EC`: `sll v0, s3, 0x16`, the matrices at `0x0007E37C + 0x20 k`).
pub fn quarter_turns(exe: &Executable) -> Result<[[i16; 9]; 4], WorldError> {
    let mut out = [[0i16; 9]; 4];
    for (k, m) in out.iter_mut().enumerate() {
        let a = i32::try_from(k).map_err(|_| WorldError::Range("k"))? << 22;
        *m = rotation_matrix(exe, [0, a, 0])?;
    }
    Ok(out)
}

fn gte_with(rt: [i16; 9], tr: [i32; 3]) -> Gte {
    Gte {
        rt,
        tr,
        ..Gte::default()
    }
}

/// `M[k] = R_cam * B[k]` as `0x0001B918..0x0001BA04` computes it: for each column `j` of `B[k]`,
/// `MVMVA sf=1, v=IR, cv=none` with `IR = column j`, the results stored as column `j`.
pub fn element_matrices(camera: &Matrix, b: &[[i16; 9]; 4]) -> [[i16; 9]; 4] {
    b.map(|rotation| multiply_rotations(camera.m, rotation))
}

/// Multiplies two Q12 rotations by supplying each right-hand column to GTE MVMVA.
pub fn multiply_rotations(left: [i16; 9], right: [i16; 9]) -> [i16; 9] {
    let [b0, b1, b2, b3, b4, b5, b6, b7, b8] = right;
    let mut g = gte_with(left, [0; 3]);
    let mut column = |ir: [i16; 3]| {
        g.ir = ir;
        g.mvmva_rt_ir(true);
        g.ir
    };
    let [c00, c10, c20] = column([b0, b3, b6]);
    let [c01, c11, c21] = column([b1, b4, b7]);
    let [c02, c12, c22] = column([b2, b5, b8]);
    [c00, c01, c02, c10, c11, c12, c20, c21, c22]
}

/// `TR` of an element at `p` (`0x0001BB1C..0x0001BC00`).
pub fn element_translation(camera: &Matrix, p: [i32; 3]) -> [i32; 3] {
    // Each component: magnitude split into high (>> 15) and low (& 0x7FFF) parts, signs restored.
    let split = |v: i32| -> (i16, i16) {
        if v >= 0 {
            ((v >> 15) as i16, (v & 0x7FFF) as i16)
        } else {
            let n = v.wrapping_neg();
            (
                ((n >> 15) as i16).wrapping_neg(),
                ((n & 0x7FFF) as i16).wrapping_neg(),
            )
        }
    };
    let (hx, lx) = split(p[0]);
    let (hy, ly) = split(p[1]);
    let (hz, lz) = split(p[2]);
    let mut g = gte_with(camera.m, camera.t);
    g.ir = [hx, hy, hz];
    let high = g.mvmva_rt_ir(false);
    g.ir = [lx, ly, lz];
    let low = g.mvmva_rt_ir_tr(true);
    [
        low[0].wrapping_add(high[0].wrapping_shl(3)),
        low[1].wrapping_add(high[1].wrapping_shl(3)),
        low[2].wrapping_add(high[2].wrapping_shl(3)),
    ]
}

/// One drawn item: the matrix (rotation and translation) the face of an element is projected with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Item {
    /// The element index (`+0x12` of the guest item).
    pub element: u16,
    /// Rotation `M[k]` and translation `TR`.
    pub matrix: Matrix,
}

impl Item {
    /// The item the builder makes for `element` under `camera` (`M` from [`element_matrices`]).
    pub fn new(
        camera: &Matrix,
        matrices: &[[i16; 9]; 4],
        element: &Element,
    ) -> Result<Self, WorldError> {
        let m = matrices
            .get(usize::from(element.rotation()))
            .copied()
            .ok_or(WorldError::Range("rotation selector"))?;
        Ok(Self {
            element: u16::try_from(element.index)
                .map_err(|_| WorldError::Range("element index beyond 16 bits"))?,
            matrix: Matrix {
                m,
                t: element_translation(camera, element.position()),
            },
        })
    }

    /// The 32 bytes of the guest item (`RT`, element index, `TR`).
    pub fn to_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        let halves = self
            .matrix
            .m
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .chain(self.element.to_le_bytes());
        let words = self.matrix.t.iter().flat_map(|v| v.to_le_bytes());
        for (o, b) in out.iter_mut().zip(halves.chain(words)) {
            *o = b;
        }
        out
    }
}

struct Selected<'w> {
    mesh: &'w Mesh,
    colors: &'w [u32],
    dpsx_start: Option<u32>,
}

/// The mesh and the color words `fn_0001D920` passes to the two passes for `element`, and the
/// camera position it measures the LOD distance from (`[0x0007DB14]`, `[0x0007DB1C]`).
pub fn select_mesh_and_colors<'w>(
    world: &'w DpsxWorld,
    element: &'w Element,
    camera_xz: [i32; 2],
    globals: &PassGlobals,
) -> Result<(&'w Mesh, &'w [u32]), WorldError> {
    let selected = select(world, element, camera_xz, globals, &Default::default())?;
    Ok((selected.mesh, selected.colors))
}

fn select<'w>(
    world: &'w DpsxWorld,
    element: &'w Element,
    camera_xz: [i32; 2],
    globals: &PassGlobals,
    overrides: &std::collections::BTreeMap<u32, u32>,
) -> Result<Selected<'w>, WorldError> {
    let mesh_of = |i: u32| -> Result<&'w Mesh, WorldError> {
        world
            .meshes
            .get(crate::to_usize(i)?)
            .ok_or(WorldError::Range("mesh index"))
    };
    let colors_of = |i: usize| -> Result<&'w crate::dpsx::ColorSets, WorldError> {
        let sets = if i < world.elements.len() {
            world.elements.get(i).and_then(|e| e.colors.as_ref())
        } else {
            world
                .extra_colors
                .get(i - world.elements.len())
                .and_then(|c| c.as_ref())
        };
        sets.ok_or(WorldError::Unsupported("element without color sets"))
    };
    let mut mesh = mesh_of(element.mesh)?;
    let mut color_sets = colors_of(element.index)?;
    if mesh.lod_mesh != 0 {
        let [x, _, z] = element.position();
        let dx = i64::from(x) - i64::from(camera_xz[0]);
        let dz = i64::from(z) - i64::from(camera_xz[1]);
        // mult/mflo: 32-bit products, addu, sltu against the unsigned global.
        let d = (dx.wrapping_mul(dx) as u32).wrapping_add(dz.wrapping_mul(dz) as u32);
        if globals.lod_distance_sq < d {
            mesh = mesh_of(u32::from(mesh.lod_mesh))?;
            let idx = usize::try_from(element.lod_colors())
                .map_err(|_| WorldError::Range("LOD color index"))?;
            color_sets = colors_of(idx)?;
        }
    }
    let n1 = mesh.vertices.len();
    if n1 == 0 {
        // 30 elements of T1L2M001 have a mesh without vertices or faces and no color words: the
        // guest's mode load reads past them, but the set offset is `set * 0` and the mesh has no
        // faces to draw.
        return Ok(Selected {
            mesh,
            colors: &[],
            dpsx_start: None,
        });
    }
    let mode_offset = color_sets
        .range
        .start
        .checked_add(4)
        .and_then(|at| u32::try_from(at).ok())
        .ok_or(WorldError::Range("color mode offset"))?;
    let mode = overrides
        .get(&mode_offset)
        .or_else(|| color_sets.words.get(1))
        .map(|w| (w >> 24) as u8)
        .ok_or(WorldError::Range("color words"))?;
    let set = match mode & 0x3F {
        1 => match globals.color_set_global {
            1 => 1,
            3 => 2,
            _ => 0,
        },
        2 => match mode >> 6 {
            1 => 1,
            2 => 2,
            _ => 0,
        },
        _ => 0,
    };
    let start = set * n1;
    let colors = color_sets
        .words
        .get(start..start + n1)
        .ok_or(WorldError::Range("color set beyond the color words"))?;
    let relative = start
        .checked_mul(4)
        .and_then(|bytes| color_sets.range.start.checked_add(bytes))
        .ok_or(WorldError::Range("selected color byte range"))?;
    let dpsx_start = u32::try_from(relative).map_err(|_| WorldError::Range("color DPSX offset"))?;
    Ok(Selected {
        mesh,
        colors,
        dpsx_start: Some(dpsx_start),
    })
}

/// The two scratchpad buffers of the vertex pass: screen words (`0x1F800000`) and flag words
/// (`0x1F800200`).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct VertexBuffers {
    /// Screen word per vertex.
    pub screen: Vec<u32>,
    /// Flag word per vertex.
    pub flags: Vec<u32>,
}

/// `fn_0005D748`: projects the mesh vertices with `item` and `screen`.
pub fn vertex_pass(
    mesh: &Mesh,
    item: &Item,
    screen: &Screen,
    globals: &PassGlobals,
) -> Result<VertexBuffers, WorldError> {
    if mesh.vertices.is_empty() {
        return Err(WorldError::Unsupported(
            "mesh without vertices (the pass would project one vertex past the array)",
        ));
    }
    let mut g = gte_with(item.matrix.m, item.matrix.t);
    g.ofx = screen.ofx;
    g.ofy = screen.ofy;
    g.h = screen.h;
    g.dqa = screen.dqa;
    g.dqb = screen.dqb;
    let near = globals.near;
    let far = globals.far;
    let twice_near = near.wrapping_add(near);
    let mut out = VertexBuffers::default();
    for v in &mesh.vertices {
        g.rtps([v.x, v.y, v.z]);
        let sz3 = i32::from(g.sz[3]);
        let sxy = g.sxy[2];
        let mut flags: u32 = (u32::from(sz3 < near) << 4)
            | (u32::from(far < sz3) << 5)
            | (u32::from(sz3 < twice_near) << 6);
        flags |= (sz3 as u32) << 8;
        let sy = sxy >> 16;
        let sx = sxy & 0xFFFF;
        let y = (sy >> 1) + (sy >> 3);
        let word = (y << 16).wrapping_add(sx);
        flags |= u32::from(0x1FF < sx) << (sx >> 15);
        flags |= u32::from(0xEF < y) << ((y >> 15) + 2);
        out.screen.push(word);
        out.flags.push(flags);
    }
    Ok(out)
}

/// One packet of the face pass: its ordering-table bucket and its words (tag first, as built).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packet {
    /// The bucket index.
    pub bucket: u32,
    /// The words: the tag word (length in the high byte, the link field 0 here), then the GP0
    /// command words.
    pub words: Vec<u32>,
    /// The face index in the mesh.
    pub face: usize,
}

impl Packet {
    /// The GP0 words (without the tag).
    pub fn gp0(&self) -> &[u32] {
        self.words.get(1..).unwrap_or(&[])
    }
}

/// The result of the passes for one item.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ItemOutput {
    /// Packets in build order.
    pub packets: Vec<Packet>,
    /// Faces the face pass marked for the near-plane path (bit 20 of the third word).
    pub near_faces: Vec<usize>,
    /// Faces culled by the clip-flag AND test.
    pub clipped: usize,
    /// Faces culled as back faces.
    pub back_faces: usize,
}

fn word_at(v: &[u32], i: u16) -> Result<u32, WorldError> {
    v.get(usize::from(i))
        .copied()
        .ok_or(WorldError::Range("vertex index beyond the mesh"))
}

/// The ordering-table bucket the face pass computes from the largest flag word and the face.
fn bucket(max_flags: u32, face: &Face) -> u32 {
    let mut t8 = ((max_flags as i32) >> 13) as u32;
    if t8 >= 0x100 {
        t8 = (t8 >> 3) + 0xE0;
    }
    match face.ot_bits() {
        0 => {}
        1 => t8 = t8.wrapping_add(0x200),
        _ => t8 = 0x200,
    }
    let mode = face.mode();
    if mode & 0x12 != 0 {
        t8 = t8.wrapping_add(if mode & 0x10 != 0 { 4 } else { 1 });
    }
    t8
}

/// `fn_0005D87C`: builds the packets of the mesh faces from the vertex buffers, the per-vertex
/// color words and the texture records.
pub fn face_pass(
    mesh: &Mesh,
    buffers: &VertexBuffers,
    colors: &[u32],
    textures: &[TextureRecord],
) -> Result<ItemOutput, WorldError> {
    let mut out = ItemOutput::default();
    let mut g = Gte::default();
    for (fi, face) in mesh.faces.iter().enumerate() {
        let idx = face.indices();
        let mode = face.mode();
        let quad = mode & 8 != 0;
        let n = if quad { 4 } else { 3 };
        let corners = idx.get(..n).ok_or(WorldError::Internal("corner count"))?;
        let gather = |v: &[u32]| -> Result<[u32; 4], WorldError> {
            let mut out = [0u32; 4];
            for (o, &i) in out.iter_mut().zip(corners) {
                *o = word_at(v, i)?;
            }
            Ok(out)
        };
        let flags = gather(&buffers.flags)?;
        let used = flags.get(..n).ok_or(WorldError::Internal("corner count"))?;
        let mut max = flags[0] as i32;
        let mut and = flags[0];
        let mut or = flags[0];
        for f in used.iter().skip(1) {
            if max < *f as i32 {
                max = *f as i32;
            }
            and &= f;
            or |= f;
        }
        if and & 0x3F != 0 {
            out.clipped += 1;
            continue;
        }
        if or & 0x10 != 0 {
            out.near_faces.push(fi);
            continue;
        }
        let xy = gather(&buffers.screen)?;
        if mode & 4 == 0 {
            g.sxy = [xy[0], xy[1], xy[2]];
            let first = g.nclip();
            if quad {
                if first < 0 {
                    g.sxy = [xy[3], xy[1], xy[2]];
                    if g.nclip() > 0 {
                        out.back_faces += 1;
                        continue;
                    }
                }
            } else if first < 0 {
                out.back_faces += 1;
                continue;
            }
        }
        let tex = textures
            .get(usize::from(face.texture()))
            .ok_or(WorldError::Range("texture index beyond the TPSX records"))?;
        let c = gather(colors)?;
        let semi = u32::from(mode & 0x20 != 0) << 1;
        let words = if quad {
            vec![
                0x0C00_0000,
                (c[0] & 0x00FF_FFFF) | ((0x3C | semi) << 24),
                xy[0],
                tex.words[0],
                c[1],
                xy[1],
                tex.words[1],
                c[2],
                xy[2],
                tex.words[2] & 0xFFFF,
                c[3],
                xy[3],
                tex.words[2] >> 16,
            ]
        } else {
            vec![
                0x0900_0000,
                (c[0] & 0x00FF_FFFF) | ((0x34 | semi) << 24),
                xy[0],
                tex.words[0],
                c[1],
                xy[1],
                tex.words[1],
                c[2],
                xy[2],
                tex.words[2] & 0xFFFF,
            ]
        };
        out.packets.push(Packet {
            bucket: bucket(max as u32, face),
            words,
            face: fi,
        });
    }
    Ok(out)
}

#[derive(Clone, Copy)]
struct NearVertex {
    position: [i16; 3],
    color: u32,
    uv: u16,
    depth: i32,
    near: bool,
}

#[derive(Clone, Copy, Debug)]
struct NearCase {
    base: usize,
    edge_a: usize,
    edge_b: usize,
    clipped: bool,
}

fn near_triangle_case(vertices: &[NearVertex; 4]) -> NearCase {
    let (n0, n1, n2) = (vertices[0].near, vertices[1].near, vertices[2].near);
    let (base, edge_a, edge_b, clipped) = if n0 == n1 {
        if n0 == n2 {
            (0, 1, 2, false)
        } else {
            (2, 0, 1, true)
        }
    } else if n0 == n2 {
        (1, 2, 0, true)
    } else {
        (0, 1, 2, true)
    };
    NearCase {
        base,
        edge_a,
        edge_b,
        clipped,
    }
}

fn near_quad_case(vertices: &[NearVertex; 4]) -> NearCase {
    let (n1, n2, n3) = (vertices[1].near, vertices[2].near, vertices[3].near);
    let (base, edge_a, edge_b, clipped) = if n1 == n3 {
        if n1 == n2 {
            (1, 3, 2, false)
        } else {
            (2, 1, 3, true)
        }
    } else if n1 == n2 {
        (3, 2, 1, true)
    } else {
        (1, 3, 2, true)
    };
    NearCase {
        base,
        edge_a,
        edge_b,
        clipped,
    }
}

fn near_ratio(numerator: i32, denominator: i32) -> Result<i32, WorldError> {
    if denominator == 0 {
        return Err(WorldError::Unsupported(
            "near-plane interpolation with zero depth delta",
        ));
    }
    numerator
        .checked_div(denominator)
        .ok_or(WorldError::Unsupported(
            "near-plane interpolation division overflow",
        ))
}

fn near_vertex(vertices: &[NearVertex; 4], index: usize) -> Result<NearVertex, WorldError> {
    vertices
        .get(index)
        .copied()
        .ok_or(WorldError::Internal("near case vertex index"))
}

fn near_ratios(vertices: &[NearVertex; 4], case: NearCase) -> Result<[i32; 2], WorldError> {
    if !case.clipped {
        return Ok([0x1000; 2]);
    }
    let base = near_vertex(vertices, case.base)?.depth;
    let numerator = base.wrapping_sub(0x400).wrapping_shl(12).wrapping_neg();
    Ok([
        near_ratio(
            numerator,
            near_vertex(vertices, case.edge_a)?.depth.wrapping_sub(base),
        )?,
        near_ratio(
            numerator,
            near_vertex(vertices, case.edge_b)?.depth.wrapping_sub(base),
        )?,
    ])
}

fn near_lerp_i16(a: i16, b: i16, ratio: i32) -> i16 {
    let delta = i32::from(b).wrapping_sub(i32::from(a));
    let adjustment = delta.wrapping_mul(ratio) >> 12;
    (i32::from(a as u16).wrapping_add(adjustment) as u16) as i16
}

fn near_lerp_u8(a: u8, b: u8, ratio: i32) -> u8 {
    let delta = i32::from(b).wrapping_sub(i32::from(a));
    i32::from(a).wrapping_add(delta.wrapping_mul(ratio) >> 12) as u8
}

fn near_lerp_color(a: u32, b: u32, ratio: i32) -> u32 {
    let mut out = 0u32;
    for shift in [0, 8, 16] {
        let ac = ((a >> shift) & 0xFF) as u8;
        let bc = ((b >> shift) & 0xFF) as u8;
        out |= u32::from(near_lerp_u8(ac, bc, ratio)) << shift;
    }
    out
}

fn near_lerp_uv(a: u16, b: u16, ratio: i32) -> u16 {
    let u = near_lerp_u8(a as u8, b as u8, ratio);
    let v = near_lerp_u8((a >> 8) as u8, (b >> 8) as u8, ratio);
    u16::from(u) | (u16::from(v) << 8)
}

fn near_interpolate(a: NearVertex, b: NearVertex, ratio: i32) -> NearVertex {
    NearVertex {
        position: [
            near_lerp_i16(a.position[0], b.position[0], ratio),
            near_lerp_i16(a.position[1], b.position[1], ratio),
            near_lerp_i16(a.position[2], b.position[2], ratio),
        ],
        color: near_lerp_color(a.color, b.color, ratio),
        uv: near_lerp_uv(a.uv, b.uv, ratio),
        depth: 0,
        near: false,
    }
}

fn near_screen(word: u32) -> u32 {
    let y = (word as i32 >> 17).wrapping_add(word as i32 >> 19);
    (word & 0xFFFF).wrapping_add((y as u32).wrapping_shl(16))
}

fn near_clamp_y(word: u32) -> u32 {
    let y = ((word >> 16) as u16 as i16).clamp(-400, 400);
    (word & 0xFFFF) | (u32::from(y as u16) << 16)
}

fn near_bucket(max_flags: u32, face: &Face) -> u32 {
    let mut bucket = ((max_flags as i32) >> 13) as u32;
    if bucket >= 0x100 {
        bucket = (bucket >> 3) + 0xE0;
    }
    let mode = face.mode();
    if mode & 2 != 0 {
        bucket = bucket.wrapping_add(1);
    }
    if mode & 0x10 != 0 {
        bucket = bucket.wrapping_add(4);
    }
    bucket
}

/// The near-plane path of `fn_0001D920` (`0x0001DBE8..0x0001EAE4`) for the faces marked by
/// [`face_pass`]. A triangle is processed once; a quad is processed as its `1..4` triangle and then
/// its `0..3` triangle. Every clipped iteration can also emit the original conditional quad between
/// the two intersection points. Projection, 12-bit interpolation, back-face tests, texture UV
/// selection, depth bucket and packet order follow that instruction range. The color slice is the
/// same current, possibly overridden slice used by [`face_pass`]. Undefined high halves of UV2/UV3
/// are zeroed rather than inheriting the original packet buffer's unrelated previous contents.
pub fn near_face_pass(
    mesh: &Mesh,
    buffers: &VertexBuffers,
    colors: &[u32],
    textures: &[TextureRecord],
    item: &Item,
    screen: &Screen,
) -> Result<Vec<Packet>, WorldError> {
    let mut out = Vec::new();
    let mut g = gte_with(item.matrix.m, item.matrix.t);
    g.ofx = screen.ofx;
    g.ofy = screen.ofy;
    g.h = screen.h;
    g.dqa = screen.dqa;
    g.dqb = screen.dqb;
    for (fi, face) in mesh.faces.iter().enumerate() {
        let indices = face.indices();
        let mode = face.mode();
        let quad = mode & 8 != 0;
        let n = if quad { 4 } else { 3 };
        let corners = indices
            .get(..n)
            .ok_or(WorldError::Internal("corner count"))?;
        let mut flags = [0u32; 4];
        for (word, &index) in flags.iter_mut().zip(corners) {
            *word = word_at(&buffers.flags, index)?;
        }
        let used = flags.get(..n).ok_or(WorldError::Internal("corner count"))?;
        let first = *used.first().ok_or(WorldError::Internal("corner count"))?;
        let mut max = first as i32;
        let mut and = first;
        let mut or = first;
        for &flag in used.iter().skip(1) {
            if max < flag as i32 {
                max = flag as i32;
            }
            and &= flag;
            or |= flag;
        }
        if and & 0x3F != 0 || or & 0x10 == 0 {
            continue;
        }
        let tex = textures
            .get(usize::from(face.texture()))
            .ok_or(WorldError::Range("texture index beyond the TPSX records"))?;
        let uv = [
            tex.words[0] as u16,
            tex.words[1] as u16,
            tex.words[2] as u16,
            (tex.words[2] >> 16) as u16,
        ];
        let clut = (tex.words[0] >> 16) as u16;
        let tpage = (tex.words[1] >> 16) as u16;
        let mut vertices = [NearVertex {
            position: [0; 3],
            color: 0,
            uv: 0,
            depth: 0,
            near: false,
        }; 4];
        for (i, &index) in corners.iter().enumerate() {
            let vertex = mesh
                .vertices
                .get(usize::from(index))
                .ok_or(WorldError::Range("vertex index beyond the mesh"))?;
            let flag = *flags.get(i).ok_or(WorldError::Internal("near flag slot"))?;
            let uv = *uv.get(i).ok_or(WorldError::Internal("near UV slot"))?;
            let slot = vertices
                .get_mut(i)
                .ok_or(WorldError::Internal("near vertex slot"))?;
            *slot = NearVertex {
                position: [vertex.x, vertex.y, vertex.z],
                color: word_at(colors, index)?,
                uv,
                depth: (flag as i32) >> 8,
                near: flag & 0x10 != 0,
            };
        }
        let bucket = near_bucket(max as u32, face);
        let semi = u32::from(mode & 0x20 != 0) << 1;
        let iterations = if quad { 2 } else { 1 };
        for iteration in 0..iterations {
            let first_quad = quad && iteration == 0;
            let case = if first_quad {
                near_quad_case(&vertices)
            } else {
                near_triangle_case(&vertices)
            };
            let [ratio_a, ratio_b] = near_ratios(&vertices, case)?;
            let base = near_vertex(&vertices, case.base)?;
            let edge_a = near_vertex(&vertices, case.edge_a)?;
            let edge_b = near_vertex(&vertices, case.edge_b)?;
            let point_a = near_interpolate(base, edge_a, ratio_a);
            let point_b = near_interpolate(base, edge_b, ratio_b);
            if !base.near {
                g.v = [base.position, point_a.position, point_b.position];
                g.rtpt();
                let xy = [
                    near_clamp_y(near_screen(g.sxy[0])),
                    near_clamp_y(near_screen(g.sxy[1])),
                    near_clamp_y(near_screen(g.sxy[2])),
                ];
                let winding = g.nclip();
                if winding >= 0 || mode & 4 != 0 {
                    out.push(Packet {
                        bucket,
                        words: vec![
                            0x0900_0000,
                            (base.color & 0x00FF_FFFF) | ((0x34 | semi) << 24),
                            xy[0],
                            u32::from(base.uv) | (u32::from(clut) << 16),
                            point_a.color,
                            xy[1],
                            u32::from(point_a.uv) | (u32::from(tpage) << 16),
                            point_b.color,
                            xy[2],
                            u32::from(point_b.uv),
                        ],
                        face: fi,
                    });
                }
            }
            if case.clipped && !edge_a.near {
                g.v = [edge_b.position, edge_a.position, point_b.position];
                g.rtpt();
                let mut xy = [
                    near_screen(g.sxy[0]),
                    near_screen(g.sxy[1]),
                    near_screen(g.sxy[2]),
                    0,
                ];
                let winding = g.nclip();
                if winding < 0 || mode & 4 != 0 {
                    g.rtps(point_a.position);
                    xy[3] = near_screen(g.sxy[2]);
                    for word in &mut xy {
                        *word = near_clamp_y(*word);
                    }
                    out.push(Packet {
                        bucket,
                        words: vec![
                            0x0C00_0000,
                            (edge_b.color & 0x00FF_FFFF) | ((0x3C | semi) << 24),
                            xy[0],
                            u32::from(edge_b.uv) | (u32::from(clut) << 16),
                            edge_a.color,
                            xy[1],
                            u32::from(edge_a.uv) | (u32::from(tpage) << 16),
                            point_b.color,
                            xy[2],
                            u32::from(point_b.uv),
                            point_a.color,
                            xy[3],
                            u32::from(point_a.uv),
                        ],
                        face: fi,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// Orders packets as `DrawOTag` on a reverse-cleared ordering table walks them: highest bucket
/// first; within a bucket, the packet added last first (each face links in at the bucket head).
pub fn ot_order<'a>(packets: impl IntoIterator<Item = &'a Packet>) -> Vec<&'a Packet> {
    let mut all: Vec<(usize, &Packet)> = packets.into_iter().enumerate().collect();
    all.sort_by(|(ia, a), (ib, b)| b.bucket.cmp(&a.bucket).then(ib.cmp(ia)));
    all.into_iter().map(|(_, p)| p).collect()
}

/// The static pass for a list of items: per item the mesh/color selection, the vertex pass, the
/// far face pass and then the near face pass.
pub fn draw_items(
    world: &DpsxWorld,
    textures: &[TextureRecord],
    items: &[Item],
    camera_xz: [i32; 2],
    screen: &Screen,
    globals: &PassGlobals,
) -> Result<Vec<ItemOutput>, WorldError> {
    draw_items_with_color_overrides(
        world,
        textures,
        items,
        camera_xz,
        screen,
        globals,
        &std::collections::BTreeMap::new(),
    )
}

/// [`draw_items`] with explicit replacements keyed by the selected color word's byte offset in
/// `DPSX`. The replacements affect only a temporary color slice used by both face passes; neither
/// the decoded resource nor a later draw is mutated. An unaligned offset is rejected.
pub fn draw_items_with_color_overrides(
    world: &DpsxWorld,
    textures: &[TextureRecord],
    items: &[Item],
    camera_xz: [i32; 2],
    screen: &Screen,
    globals: &PassGlobals,
    overrides: &std::collections::BTreeMap<u32, u32>,
) -> Result<Vec<ItemOutput>, WorldError> {
    if overrides.keys().any(|offset| offset & 3 != 0) {
        return Err(WorldError::Range("unaligned color override"));
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let element = world
            .elements
            .get(usize::from(item.element))
            .ok_or(WorldError::Range("item element index"))?;
        let selected = select(world, element, camera_xz, globals, overrides)?;
        if selected.mesh.vertices.is_empty() && selected.mesh.faces.is_empty() {
            // The guest's vertex pass projects one word past the empty array into the scratchpad;
            // with no faces nothing reads it and no packet is written.
            out.push(ItemOutput::default());
            continue;
        }
        let mut replaced;
        let colors = if overrides.is_empty() {
            selected.colors
        } else {
            replaced = selected.colors.to_vec();
            if let Some(base) = selected.dpsx_start {
                for (index, color) in replaced.iter_mut().enumerate() {
                    let Some(relative) = index.checked_mul(4) else {
                        return Err(WorldError::Range("color override index"));
                    };
                    let Some(offset) = base.checked_add(relative as u32) else {
                        return Err(WorldError::Range("color override offset"));
                    };
                    if let Some(value) = overrides.get(&offset) {
                        *color = *value;
                    }
                }
            }
            &replaced
        };
        let buffers = vertex_pass(selected.mesh, item, screen, globals)?;
        let mut item_out = face_pass(selected.mesh, &buffers, colors, textures)?;
        let near = near_face_pass(selected.mesh, &buffers, colors, textures, item, screen)?;
        item_out.packets.extend(near);
        out.push(item_out);
    }
    Ok(out)
}
