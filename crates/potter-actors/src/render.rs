//! The actor draw of the draw pass `fn_00020270` (task 015): for an actor whose visibility test of
//! the same pass passed (`[obj+0xA0] & 0x8800 == 0`, [`crate::visibility`]), the instructions
//! `0x00020474..0x000228B8` project its model-list-1 model with the segment matrices of its pose,
//! light its vertex normals and build one textured gouraud packet per front face into the ordering
//! table of the frame, after the static world pass of the same frame (`fn_00028D7C` calls
//! `fn_0001EB5C` -> `fn_0001D920` before `fn_0003BD1C` -> `fn_00022AB0` -> `fn_00020270`).
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | model `[obj+0xCC]` (a header of model list 1), skip without faces or with `[obj+0x9C] & 0x01000084` | `0x00020458..0x00020490` | [`draw_actor`] |
//! | object matrix `[obj+0x64]` (translation `+0x78..+0x80`); model-view `R = R_view R_obj` (`MVMVA` per column), `TR = R_view t + TR_view` (`t` split as in the static pass) | `0x00020494..0x00020784` | [`model_view`] |
//! | the nine header vectors by `RTPT`; skip when all of 1..8 are outside one side (`x` 0..0x1FF, `y` 0..0x17F, depth 0x200..0xF800) | `0x00020788..0x0002094C` | [`Bounds`] |
//! | two lights `[obj+0x156]`, `[obj+0x157]`: direction rows of the light matrix (from the base matrix), color columns of the color matrix scaled by the distance falloff; `LLM = L R_obj`; `BK` from the environment record | `0x00020950..0x00020EF0` | [`Lighting`] |
//! | depth fade from the first vector's depth (`[0x0007E4CC]`, `[0x0007E0F4]`), `[obj+0x134]` | `0x00020EF0..0x00021014` | [`draw_actor`] |
//! | pose `fn_000236FC` | `0x000210E8` | [`crate::pose`] |
//! | vertices: `RTPT` per triple with `R_mv S_g`, `TR = R_mv t_g + TR_mv` of segment `g`; the pad halfword of a triple's first vertex below 4 ends the segment after that many vertices; screen word `((sy * 5 / 8) << 16) + sx` and depth | `0x00021168..0x000215F8` | [`project`] |
//! | normals: `NCT` or fading `NCDT` per triple with `LLM S_g` (the same segment rule over the normals' pads) | `0x000215FC..0x00021B9C` | [`light_normals_faded`] |
//! | faces: `NCLIP` back-face tests (quads: either half, flag `0x400` none), depth bucket from the largest corner depth (`z >> 5`, beyond `0x2000` `(z >> 8) + 0xE0`), `GP0(3Ch/3Eh)` quad or `GP0(34h/36h)` triangle with the corner colors (`0x808080` with flag `0x4000`) and the texture record | `0x00022308..0x000228B8` | [`faces`] |
//! | the face's texture index `[face+0x10]` and its record `[0x00080358] + 12 * index`: the shared model as the face texture swaps of the same tick left it (task 016, [`crate::material`]) | `0x000224B4..0x000224D8` | [`TextureSource`] |
//!
//! Not covered (an error names the instruction):
//! the per-frame matrices variant (see [`crate::pose`]), `[rec+0x10] != 0` (`0x000211C0`).
//! The environment pass (`21758..22304`) uses22AFC
//! UVs from model-view columns and additive packets with CLUT503C/tpage3F.
//! The
//! frame-end work of the pass after its two object lists (`0x000229F0..0x00022A7C`) is simulation,
//! not drawing: its `rand()` and the color set `[0x0007DC0C]` are [`crate::frame_tail`] (task 020),
//! run by [`crate::scene::frame`] once per frame, never by a draw; the packet pointer and the GTE
//! background color it also sets stay renderer state (this draw builds its own packets, its
//! background color is [`Assets::ambient`]).
//!
//! The draw reads the world and writes nothing into it: everything it builds (the pose, the GTE
//! matrices the guest keeps at `0x0007FC04`, `0x0007F434`, `0x0007F730`, `0x0007E3FC`, `0x0007E438`,
//! the vertex buffers) is renderer state that only the draw passes read.

use std::collections::BTreeMap;

use hp2_potter_static_world::dpsx::{DpsxWorld, Model};
use hp2_potter_static_world::draw::{Matrix, Packet, Screen, element_translation};
use hp2_potter_static_world::gte::{Gte, MvmvaMatrix, MvmvaTranslation, MvmvaVector};
use hp2_potter_static_world::tpsx::TextureRecord;

use crate::lights::Lights;
use crate::material::{FACE_BYTES, Materials};
use crate::pose::{self, Animations, SegmentMatrix};
use crate::value::Ptr;
use crate::world::World;
use crate::{ActorError, unsupported};

mod environment;

/// One face of an actor mesh in engine form.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MeshFace {
    /// Vertex indices (the fourth only for quads).
    pub corners: [u16; 4],
    /// The texture record.
    pub texture: u16,
    /// The flags (`hp2_potter_static_world::dpsx::ModelFace::flags`).
    pub flags: u16,
}

impl MeshFace {
    /// A quad (`0x800`).
    pub fn quad(&self) -> bool {
        self.flags & 0x800 != 0
    }
}

/// A model of model list 1 in engine form: no guest pointers, no capacity limits beyond the data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorMesh {
    /// The `DPSX` offset of the guest header (the handle `[obj+0xCC]` resolves to).
    pub header: u32,
    /// The `DPSX` offset of the face array (`[header+0x58]`): face `k`'s texture halfword is at
    /// `faces_at + 20 * k + 0x10`, the name the face texture swaps use for it.
    pub faces_at: u32,
    /// The nine bounding vectors.
    pub bounds: [[i16; 3]; 9],
    /// Vertices.
    pub vertices: Vec<[i16; 3]>,
    /// The fourth halfword of every vertex (the segment rule).
    pub vertex_pads: Vec<i16>,
    /// Normals.
    pub normals: Vec<[i16; 3]>,
    /// The fourth halfword of every normal.
    pub normal_pads: Vec<i16>,
    /// Faces.
    pub faces: Vec<MeshFace>,
}

impl ActorMesh {
    /// The engine mesh of a decoded model; every face index is checked against the vertices.
    pub fn new(m: &Model) -> Result<Self, ActorError> {
        let n = m.vertices.len();
        let mut faces = Vec::with_capacity(m.faces.len());
        for (k, f) in m.faces.iter().enumerate() {
            let corners = f.indices();
            let used = if f.flags() & 0x800 != 0 { 4 } else { 3 };
            if corners.iter().take(used).any(|&c| usize::from(c) >= n) {
                return Err(ActorError::Range(format!(
                    "model {}: face {k} indexes a vertex beyond the {n} vertices",
                    m.index
                )));
            }
            faces.push(MeshFace {
                corners,
                texture: f.texture(),
                flags: f.flags(),
            });
        }
        Ok(Self {
            header: u32::try_from(m.header_range.start)
                .map_err(|_| ActorError::Range("model header offset".into()))?,
            faces_at: u32::try_from(m.faces_range.start)
                .map_err(|_| ActorError::Range("model faces offset".into()))?,
            bounds: m.bounds.map(|v| [v.x, v.y, v.z]),
            vertices: m.vertices.iter().map(|v| [v.x, v.y, v.z]).collect(),
            vertex_pads: m.vertices.iter().map(|v| v.pad).collect(),
            normals: m.normals.iter().map(|v| [v.x, v.y, v.z]).collect(),
            normal_pads: m.normals.iter().map(|v| v.pad).collect(),
            faces,
        })
    }
}

/// What the actor draw reads besides the world: the meshes and the keyed animation records of the
/// chunk, the environment record's background color and fade start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assets {
    /// The meshes of model list 1, by header offset.
    pub meshes: BTreeMap<u32, ActorMesh>,
    /// The animation records.
    pub animations: Animations,
    /// The environment record's bytes `+0x44..+0x46` (`BK = c << 4`, `0x00020EC0`).
    pub ambient: [u8; 3],
    /// `[0x0007E0F4]` = the environment record's `+0x3C` (`fn_000486B4`, `0x00048790`).
    pub fade_start: i32,
}

impl Assets {
    /// The assets of a decoded `DPSX` chunk; `environment` is the record [`crate::visibility`]
    /// selected as `[0x0007E0F8]`.
    pub fn new(parsed: &DpsxWorld, dpsx: &[u8], environment: u32) -> Result<Self, ActorError> {
        let mut meshes = BTreeMap::new();
        for m in &parsed.models {
            let mesh = ActorMesh::new(m)?;
            meshes.insert(mesh.header, mesh);
        }
        let byte = |o: u32| -> Result<u8, ActorError> {
            dpsx.get(o as usize)
                .copied()
                .ok_or_else(|| ActorError::Range("environment record".into()))
        };
        let word = |o: u32| -> Result<i32, ActorError> {
            Ok(i32::from_le_bytes([
                byte(o)?,
                byte(o + 1)?,
                byte(o + 2)?,
                byte(o + 3)?,
            ]))
        };
        Ok(Self {
            meshes,
            animations: Animations::new(&parsed.animations),
            ambient: [
                byte(environment + 0x44)?,
                byte(environment + 0x45)?,
                byte(environment + 0x46)?,
            ],
            fade_start: word(environment + 0x3C)?,
        })
    }
}

/// The word `[0x0007DC58]` the draw pass loads into the GTE's RGBC (`0x00020310..0x00020314`):
/// `0x00FFFFFF` in original initialized data and at every player draw of the task015 run.
/// `NCT` consumes its CODE byte; the fading `NCDT` branch also consumes its RGB modulation.
pub const OBSERVED_RGBC: u32 = 0x00FF_FFFF;

/// The camera and screen the draw projects with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The view matrix `[0x0007F404]` (rotation and translation).
    pub camera: Matrix,
    /// The GTE screen registers.
    pub screen: Screen,
    /// `[0x0007E4CC]`: the far end of the depth fade (the actor visibility's range).
    pub range: i32,
    /// RGBC (`[0x0007DC58]`, loaded at `0x00020314`): its CODE byte goes into the high byte of the
    /// vertex colors.
    pub rgbc: u32,
    /// Color set read by this frame's draw (`TailEvent::color_before`), before its tail.
    pub color_set_global: u32,
}

/// Why an actor produced no packets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    /// `[obj+0xA0] & 0x8800` set by the visibility pass.
    Hidden(u32),
    /// No model, or a model without faces.
    NoModel,
    /// `[obj+0x9C] & 0x01000084`.
    Flags(u32),
    /// All eight corners outside one side of the screen or depth range (the AND of their bits).
    Bounds(u32),
    /// The first bounding vector at or beyond the fade end.
    Far(i32),
    /// Source20FEC: zero opacity without the separate environment pass.
    Transparent,
}

/// The bounding test (`0x00020788..0x0002094C`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    /// The `SXY` word of each vector (unscaled).
    pub screen: [u32; 9],
    /// Its depth.
    pub depth: [u32; 9],
    /// The AND of the outside bits of vectors 1..8.
    pub outside: u32,
}

/// The lighting of the draw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lighting {
    /// The light (direction) matrix `[0x0007E3FC]`.
    pub light: [i16; 9],
    /// The color matrix `[0x0007E438]` (LCM).
    pub color: [i16; 9],
    /// `LLM = L R_obj` (`[0x0007F730]`).
    pub object: [i16; 9],
    /// BK.
    pub background: [i32; 3],
}

/// Everything one actor draw computed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActorDraw {
    /// The model-view matrix (`[0x0007F434]`).
    pub model_view: Matrix,
    /// The bounding test.
    pub bounds: Bounds,
    /// The lighting.
    pub lighting: Lighting,
    /// The pose (`0x0007FC04`).
    pub pose: Vec<SegmentMatrix>,
    /// The screen word of each vertex (`[0x0007E41C]`).
    pub screen: Vec<u32>,
    /// The depth word of each vertex (`[0x0007E0E4]`).
    pub depth: Vec<u32>,
    /// The color word of each vertex (`[0x0007E090]`).
    pub colors: Vec<u32>,
    /// The packets in build order with their buckets (inserted after the static pass's).
    pub packets: Vec<Packet>,
}

/// `R = A B` as the guest forms it: one `MVMVA` (`sf = 1`, `lm = 0`, no translation) per column of
/// `B` with the matrix `mx` holding `A`, the saturated `IR` as the column.
pub(crate) fn multiply(mx: MvmvaMatrix, a: &[i16; 9], b: &[i16; 9]) -> [i16; 9] {
    let mut g = Gte {
        rt: *a,
        llm: *a,
        ..Gte::default()
    };
    let [b0, b1, b2, b3, b4, b5, b6, b7, b8] = *b;
    let mut column = |ir: [i16; 3]| {
        g.ir = ir;
        g.mvmva(true, false, mx, MvmvaVector::Ir, MvmvaTranslation::None);
        g.ir
    };
    let [c00, c10, c20] = column([b0, b3, b6]);
    let [c01, c11, c21] = column([b1, b4, b7]);
    let [c02, c12, c22] = column([b2, b5, b8]);
    [c00, c01, c02, c10, c11, c12, c20, c21, c22]
}

/// `TR' = R t + TR` (`MVMVA sf = 1`, `cv = TR`, `IR = t`): MAC1..3.
fn translate(m: &Matrix, t: [i16; 3]) -> [i32; 3] {
    let mut g = Gte {
        rt: m.m,
        tr: m.t,
        ir: t,
        ..Gte::default()
    };
    g.mvmva(
        true,
        false,
        MvmvaMatrix::Rotation,
        MvmvaVector::Ir,
        MvmvaTranslation::Tr,
    )
}

/// The model-view matrix of an object matrix under the view (`0x00020494..0x00020784`).
pub fn model_view(view: &Matrix, object: &Matrix) -> Matrix {
    Matrix {
        m: multiply(MvmvaMatrix::Rotation, &view.m, &object.m),
        t: element_translation(view, object.t),
    }
}

/// The matrix of segment `s`: `R_mv S`, `TR = R_mv t + TR_mv` (`0x000211C8..0x000212EC`).
fn segment_matrix(mv: &Matrix, s: &SegmentMatrix) -> Matrix {
    Matrix {
        m: multiply(MvmvaMatrix::Rotation, &mv.m, &s.rotation),
        t: translate(mv, s.translation),
    }
}

fn gte_for(m: &Matrix, screen: &Screen) -> Gte {
    Gte {
        rt: m.m,
        tr: m.t,
        ofx: screen.ofx,
        ofy: screen.ofy,
        h: screen.h,
        dqa: screen.dqa,
        dqb: screen.dqb,
        ..Gte::default()
    }
}

/// The guest's triple loop over `n` entries with the pad rule: per triple `f(start, segment)`;
/// a triple whose first pad is below 4 ends the segment after that many entries.
fn segment_triples(
    pads: &[i16],
    mut f: impl FnMut(usize, usize) -> Result<(), ActorError>,
) -> Result<(), ActorError> {
    let n = pads.len();
    let mut i = 0usize;
    let mut segment = 0usize;
    while i < n {
        f(i, segment)?;
        let p = pads.get(i).copied().unwrap_or(0);
        if p < 4 {
            if p <= 0 {
                return unsupported(format!(
                    "segment pad {p} at entry {i}: the guest loop would not advance (0x00021550)"
                ));
            }
            i += p as usize;
            segment += 1;
        } else {
            i += 3;
        }
    }
    Ok(())
}

fn pose_entry(pose: &[SegmentMatrix], s: usize) -> Result<&SegmentMatrix, ActorError> {
    pose.get(s).ok_or_else(|| {
        ActorError::Range(format!(
            "segment {s} of the vertices beyond the {} pose segments",
            pose.len()
        ))
    })
}

fn triple(src: &[[i16; 3]], i: usize) -> [[i16; 3]; 3] {
    // The guest reads past the array for a last partial triple; those results are not kept.
    [0, 1, 2].map(|k| src.get(i + k).copied().unwrap_or([0; 3]))
}

/// The vertex pass (`0x00021308..0x000215F8`): screen words and depths of every vertex.
pub fn project(
    mesh: &ActorMesh,
    mv: &Matrix,
    pose: &[SegmentMatrix],
    screen: &Screen,
) -> Result<(Vec<u32>, Vec<u32>), ActorError> {
    let n = mesh.vertices.len();
    let mut xy = vec![0u32; n];
    let mut z = vec![0u32; n];
    // Segment 0 is applied before the loop (`[rec+0x10] == 0`, 0x000211C8), the loop continues at 1.
    segment_triples(&mesh.vertex_pads, |i, s| {
        let m = segment_matrix(mv, pose_entry(pose, s)?);
        let mut g = gte_for(&m, screen);
        g.v = triple(&mesh.vertices, i);
        g.rtpt();
        let depths = [g.sz[1], g.sz[2], g.sz[3]];
        for (k, (word, depth)) in g.sxy.into_iter().zip(depths).enumerate() {
            if let (Some(o), Some(d)) = (xy.get_mut(i + k), z.get_mut(i + k)) {
                let w = word as i32;
                let y = (w >> 17).wrapping_add(w >> 19);
                *o = ((y as u32) << 16).wrapping_add(word & 0xFFFF);
                *d = u32::from(depth);
            }
        }
        Ok(())
    })?;
    Ok((xy, z))
}

/// The normal pass (`0x000219A4..0x00021B9C`, `NCT` without the depth fade): the color word of
/// every vertex.
pub fn light_normals(
    mesh: &ActorMesh,
    lighting: &Lighting,
    pose: &[SegmentMatrix],
    rgbc: u32,
) -> Result<Vec<u32>, ActorError> {
    light_normals_faded(mesh, lighting, pose, rgbc, None)
}

/// The same segment loop with the source NCDT branch selected by the actor fade flag.
/// FC is zero from1C16C..1C174; the temporary color-blend helper restores those registers.
pub fn light_normals_faded(
    mesh: &ActorMesh,
    lighting: &Lighting,
    pose: &[SegmentMatrix],
    rgbc: u32,
    fade: Option<u32>,
) -> Result<Vec<u32>, ActorError> {
    let n = mesh.normals.len();
    let mut colors = vec![0u32; n];
    segment_triples(&mesh.normal_pads, |i, s| {
        let llm = multiply(
            MvmvaMatrix::Light,
            &lighting.object,
            &pose_entry(pose, s)?.rotation,
        );
        let mut g = Gte {
            llm,
            lcm: lighting.color,
            bk: lighting.background,
            rgbc,
            v: triple(&mesh.normals, i),
            ..Gte::default()
        };
        g.ir0 = fade.unwrap_or(0) as i16;
        if fade.is_some() {
            g.ncdt(true, true);
        } else {
            g.nct(true, true);
        }
        for (k, rgb) in g.rgb.into_iter().enumerate() {
            if let Some(c) = colors.get_mut(i + k) {
                *c = rgb;
            }
        }
        Ok(())
    })?;
    Ok(colors)
}

// Source20C78..20CF8: signed half-factor for kind 1; MULT/MFLO/SRL for kind 2.
fn light_factor(f: i32, kind: u8, factor: i32, color_set: u32) -> i32 {
    match (kind, color_set) {
        (1, 1) => f.wrapping_add(f >> 1),
        (1, 3) => f.wrapping_sub(f >> 1),
        (2, _) => ((f.wrapping_mul(factor) as u32) >> 12) as i32,
        _ => f,
    }
}

/// The lighting (`0x00020950..0x00020EF0`) of actor `a` with object matrix `object`.
pub fn lighting(
    world: &World,
    lights: &Lights,
    assets: &Assets,
    a: usize,
    object: &Matrix,
    color_set_global: u32,
) -> Result<Lighting, ActorError> {
    let ac = world.actor(a)?;
    let slots = [ac.obj.u8(0x156)?, ac.obj.u8(0x157)?];
    let mut light = lights.direction_base;
    let mut color = lights.color_base;
    for (i, &idx) in slots.iter().enumerate() {
        if idx == 0xFF {
            continue;
        }
        let other = slots.get(i ^ 1).copied().unwrap_or(0xFF);
        let row = if other == 0xFF { 2 } else { i + 1 };
        let l = lights.record(idx)?;
        // 0x00020A64..0x00020AB0: object minus light.
        let d = [
            object.t[0].wrapping_sub(l.position[0]),
            object.t[1].wrapping_sub(l.position[1]),
            object.t[2].wrapping_sub(l.position[2]),
        ];
        let sq = crate::natives::square12(d);
        let sum = sq[0].wrapping_add(sq[1]).wrapping_add(sq[2]);
        // $5: the length for a positive sum, else the sum itself (0x00020AE0, 0x00020BD4).
        let mut len = sum;
        if sum > 0 {
            len = world.tables.sqrt(sum)?;
            for (k, c) in d.iter().enumerate() {
                let q = (c.wrapping_shl(12))
                    .wrapping_neg()
                    .checked_div(len)
                    .ok_or_else(|| ActorError::Range("light direction division".into()))?;
                if let Some(e) = light.get_mut(3 * row + k) {
                    *e = q as i16;
                }
            }
        } else {
            for k in 0..3 {
                if let Some(e) = light.get_mut(3 * row + k) {
                    *e = 0;
                }
            }
        }
        let outer = l.outer();
        let f = if len < outer {
            if l.inner < len {
                let q = (len - l.inner)
                    .wrapping_shl(12)
                    .checked_div(outer - l.inner)
                    .ok_or_else(|| ActorError::Range("light falloff division".into()))?;
                0x1000 - q
            } else {
                0x1000
            }
        } else {
            0
        };
        // 0x00020C78..0x00020CF8: kinds 1 and 2 change f ([0x0007DC0C], the +0x1C factor).
        let f = light_factor(f, l.kind, l.factor, color_set_global);
        for (k, c) in l.color.iter().enumerate() {
            if let Some(e) = color.get_mut(3 * k + row) {
                *e = (i32::from(*c).wrapping_mul(f) >> 8) as i16;
            }
        }
    }
    let background = if ac.obj.u8(0x15B)? != 0 {
        [
            i32::from(ac.obj.u8(0x158)?) << 4,
            i32::from(ac.obj.u8(0x159)?) << 4,
            i32::from(ac.obj.u8(0x15A)?) << 4,
        ]
    } else {
        assets.ambient.map(|c| i32::from(c) << 4)
    };
    Ok(Lighting {
        light,
        color,
        object: multiply(MvmvaMatrix::Rotation, &light, &object.m),
        background,
    })
}

fn bounds(mesh: &ActorMesh, mv: &Matrix, screen: &Screen) -> Bounds {
    let mut g = gte_for(mv, screen);
    let mut out = Bounds {
        screen: [0; 9],
        depth: [0; 9],
        outside: 0xFF,
    };
    for t in 0..3 {
        g.v = [0, 1, 2].map(|k| mesh.bounds.get(3 * t + k).copied().unwrap_or([0; 3]));
        g.rtpt();
        let depths = [g.sz[1], g.sz[2], g.sz[3]];
        for (k, (word, depth)) in g.sxy.into_iter().zip(depths).enumerate() {
            if let (Some(s), Some(d)) =
                (out.screen.get_mut(3 * t + k), out.depth.get_mut(3 * t + k))
            {
                *s = word;
                *d = u32::from(depth);
            }
        }
    }
    // 0x0002088C..0x00020944: vectors 1..8.
    for (&w, &zw) in out.screen.iter().zip(out.depth.iter()).skip(1) {
        let sx = i32::from(w as u16 as i16);
        let sy = i32::from((w >> 16) as u16 as i16);
        let z = zw as i32;
        let mut bits = u32::from(sx < 0);
        if sx >= 0x200 {
            bits |= 2;
        }
        if sy < 0 {
            bits |= 4;
        }
        if sy >= 0x180 {
            bits |= 8;
        }
        if z < 0x200 {
            bits |= 0x10;
        }
        if 0xF800 < z {
            bits |= 0x20;
        }
        out.outside &= bits;
    }
    out
}

/// Where the face pass takes a face's texture record from.
pub trait TextureSource {
    /// The record of face `k` of `mesh` (whose chunk index is `face.texture`).
    fn face_record(
        &self,
        mesh: &ActorMesh,
        k: usize,
        face: &MeshFace,
    ) -> Result<TextureRecord, ActorError>;
}

fn texture(textures: &[TextureRecord], i: u16) -> Result<TextureRecord, ActorError> {
    textures.get(usize::from(i)).copied().ok_or_else(|| {
        ActorError::Range(format!(
            "texture record {i} beyond the {} records",
            textures.len()
        ))
    })
}

/// The `TPSX` table as read: the chunk's index of every face.
impl TextureSource for [TextureRecord] {
    fn face_record(
        &self,
        _: &ActorMesh,
        _: usize,
        face: &MeshFace,
    ) -> Result<TextureRecord, ActorError> {
        texture(self, face.texture)
    }
}

impl TextureSource for Vec<TextureRecord> {
    fn face_record(
        &self,
        mesh: &ActorMesh,
        k: usize,
        face: &MeshFace,
    ) -> Result<TextureRecord, ActorError> {
        self.as_slice().face_record(mesh, k, face)
    }
}

/// The table with the face texture swaps in effect.
impl TextureSource for Materials {
    fn face_record(
        &self,
        mesh: &ActorMesh,
        k: usize,
        face: &MeshFace,
    ) -> Result<TextureRecord, ActorError> {
        let k = u32::try_from(k).map_err(|_| ActorError::Range("face index".into()))?;
        let at = mesh.faces_at + FACE_BYTES * k + 0x10;
        self.record(u32::from(self.face_texture(at, face.texture)))
    }
}

fn bucket(z: u32) -> u32 {
    // 0x000224DC..0x000224EC: srl 5, and for z >= 0x2000 a further srl 3 + 0xE0.
    let b = z >> 5;
    if z < 0x2000 { b } else { (b >> 3) + 0xE0 }
}

/// The face pass (`0x00022308..0x000228B8` without the fade overlay): the packets in face order.
pub fn faces(
    mesh: &ActorMesh,
    xy: &[u32],
    z: &[u32],
    colors: &[u32],
    textures: &dyn TextureSource,
) -> Result<Vec<Packet>, ActorError> {
    let mut out = Vec::new();
    let mut g = Gte::default();
    let at = |v: &[u32], i: u16| -> Result<u32, ActorError> {
        v.get(usize::from(i))
            .copied()
            .ok_or_else(|| ActorError::Range(format!("vertex {i}")))
    };
    for (fi, f) in mesh.faces.iter().enumerate() {
        let [a, b, c, d] = f.corners;
        let flags = f.flags;
        let semi = u32::from(flags & 0x2000) << 12;
        let tex = textures.face_record(mesh, fi, f)?;
        let fixed = flags & 0x4000 != 0;
        if f.quad() {
            g.sxy = [at(xy, a)?, at(xy, b)?, at(xy, c)?];
            let xy3 = at(xy, d)?;
            if g.nclip() < 0 && flags & 0x400 == 0 {
                // 0x00022438..0x0002245C: SXY0 = corner 3 (mtc2), NCLIP, then SXY0 restored by an
                // `mtc2` whose write the `swc2` of the branch delay slot does not see yet (a GTE
                // write is visible to the third instruction after it in the exact build,
                // `psxinterpreter.cc` `gteQueueWrite`): the packet's first corner is corner 3.
                g.sxy[0] = xy3;
                if g.nclip() > 0 {
                    continue;
                }
            }
            let zs = [at(z, a)?, at(z, b)?, at(z, c)?, at(z, d)?];
            let max = zs.iter().fold(zs[0] as i32, |m, &v| m.max(v as i32));
            if max == 0 {
                continue;
            }
            let col = if fixed {
                [0x0080_8080; 4]
            } else {
                [
                    at(colors, a)?,
                    at(colors, b)?,
                    at(colors, c)?,
                    at(colors, d)?,
                ]
            };
            out.push(Packet {
                bucket: bucket(max as u32),
                words: vec![
                    0x0C00_0000,
                    col[0] | 0x3C00_0000 | semi,
                    g.sxy[0],
                    tex.words[0],
                    col[1],
                    g.sxy[1],
                    tex.words[1],
                    col[2],
                    g.sxy[2],
                    tex.words[2] & 0xFFFF,
                    col[3],
                    xy3,
                    tex.words[2] >> 16,
                ],
                face: fi,
            });
        } else {
            g.sxy = [at(xy, a)?, at(xy, b)?, at(xy, c)?];
            let m = g.nclip();
            if flags & 0x400 == 0 && m <= 0 {
                continue;
            }
            let zs = [at(z, a)?, at(z, b)?, at(z, c)?];
            // add of the three depths (0x0002273C..0x00022744): a zero sum is skipped.
            if zs[0].wrapping_add(zs[1]).wrapping_add(zs[2]) == 0 {
                continue;
            }
            let max = zs.iter().fold(zs[0] as i32, |m, &v| m.max(v as i32));
            let col = if fixed {
                [0x0080_8080; 3]
            } else {
                [at(colors, a)?, at(colors, b)?, at(colors, c)?]
            };
            out.push(Packet {
                bucket: bucket(max as u32),
                words: vec![
                    0x0900_0000,
                    col[0] | 0x3400_0000 | semi,
                    g.sxy[0],
                    tex.words[0],
                    col[1],
                    g.sxy[1],
                    tex.words[1],
                    col[2],
                    g.sxy[2],
                    tex.words[2] & 0xFFFF,
                ],
                face: fi,
            });
        }
    }
    Ok(out)
}

/// Source22560/22800 fade overlays, in OT insertion order (overlay executes before base).
pub fn faces_faded(
    mesh: &ActorMesh,
    xy: &[u32],
    z: &[u32],
    colors: &[u32],
    textures: &dyn TextureSource,
    fade: u32,
) -> Result<Vec<Packet>, ActorError> {
    let base = faces(mesh, xy, z, colors, textures)?;
    if fade == 0 {
        return Ok(base);
    }
    let lane = ((fade & 0xFF0) ^ 0xFF0) >> 5;
    let gray = lane | (lane << 8) | (lane << 16);
    let mut out = Vec::with_capacity(base.len() * 2);
    for mut packet in base {
        let f = mesh
            .faces
            .get(packet.face)
            .ok_or_else(|| ActorError::Range("fade face".into()))?;
        if f.flags & 0x2000 != 0 {
            out.push(packet);
            continue;
        }
        let words = &mut packet.words;
        let word = |i: usize| {
            words
                .get(i)
                .copied()
                .ok_or_else(|| ActorError::Range("fade packet".into()))
        };
        let (xy0, xy1, xy2) = (word(2)?, word(5)?, word(8)?);
        let overlay = if f.quad() {
            // The second NCLIP branch restores SXY0 too late for the base packet's first
            // SWC2, but it has become visible by the overlay's later SWC2. Reload corner0
            // rather than copying the base packet's delayed corner3 value.
            let xy0 = xy
                .get(usize::from(f.corners[0]))
                .copied()
                .ok_or_else(|| ActorError::Range("fade corner0".into()))?;
            let xy3 = word(11)?;
            if f.flags & 4 != 0 {
                let tpage = ((word(6)? >> 16) & 0xFF9F) | 0x40;
                vec![
                    0x0900_0000,
                    0x2E00_0000 | gray,
                    xy0,
                    (word(3)? & 0xFFFF) | 0x3FE0_0000,
                    xy1,
                    (word(6)? & 0xFFFF) | (tpage << 16),
                    xy2,
                    word(9)?,
                    xy3,
                    word(12)?,
                ]
            } else {
                vec![
                    0x0600_0000,
                    0xE100_0640,
                    0x2A00_0000 | gray,
                    xy0,
                    xy1,
                    xy2,
                    xy3,
                ]
            }
        } else {
            vec![0x0500_0000, 0xE100_0640, 0x2200_0000 | gray, xy0, xy1, xy2]
        };
        let first = words
            .get_mut(1)
            .ok_or_else(|| ActorError::Range("fade command".into()))?;
        *first |= 0x0200_0000;
        let overlay = Packet {
            bucket: packet.bucket,
            face: packet.face,
            words: overlay,
        };
        out.push(packet);
        out.push(overlay);
    }
    Ok(out)
}

/// A packet's words with what the GPU does not read cleared, for comparisons with the guest: the
/// link of the tag (a guest address), the high bytes of the colors of the vertices after the first,
/// the high halves of the third and fourth UV words (the guest's `sh` stores leave the previous
/// contents of its packet buffer there).
pub fn canonical_words(words: &[u32]) -> Vec<u32> {
    if words.get(1).is_some_and(|w| w >> 24 == 0xE1) {
        let mut out = words.to_vec();
        if let Some(tag) = out.first_mut() {
            *tag &= 0xFF00_0000;
        }
        return out;
    }
    if words.get(1).is_some_and(|w| w >> 24 == 0x2E) {
        return words
            .iter()
            .enumerate()
            .map(|(i, &word)| match i {
                0 => word & 0xFF00_0000,
                7 | 9 => word & 0xFFFF,
                _ => word,
            })
            .collect();
    }
    let quad = words.len() == 13;
    words
        .iter()
        .enumerate()
        .map(|(k, &w)| match k {
            0 => w & 0xFF00_0000,
            4 | 7 | 10 => w & 0x00FF_FFFF,
            9 => w & 0xFFFF,
            12 if quad => w & 0xFFFF,
            _ => w,
        })
        .collect()
}

/// The draw of the ported actor at object-table index `object`, or why it draws nothing. Callers
/// that compose several actors pass their object-table indices in list order; an unported or removed
/// entry is an error, not an empty draw.
pub fn draw_object(
    world: &World,
    assets: &Assets,
    object: usize,
    view: &View,
) -> Result<Result<ActorDraw, Skip>, ActorError> {
    draw_object_sampled(world, assets, object, view, None)
}

/// Continuous draw inputs owned only by presentation; source selection remains current.
pub struct Presentation<'a> {
    /// Object matrix rebuilt from sampled angles/scale and sampled translation.
    pub object: Matrix,
    /// Optional fractional animation frame inputs.
    pub frames: Option<&'a pose::presentation::Frames>,
    /// Sampled source opacity134.
    pub opacity: u32,
}

/// Draw an object with optional read-only presentation inputs, through the same source pass.
pub fn draw_object_sampled(
    world: &World,
    assets: &Assets,
    object: usize,
    view: &View,
    sample: Option<&Presentation<'_>>,
) -> Result<Result<ActorDraw, Skip>, ActorError> {
    draw_actor_sampled(
        world,
        assets,
        actor_for_draw(world, object)?,
        view,
        sample,
        None,
    )
}

/// Execute the native frame draw, including the source matrix-record store when reached.
pub fn draw_object_frame(
    world: &mut World,
    assets: &Assets,
    object: usize,
    view: &View,
) -> Result<Result<ActorDraw, Skip>, ActorError> {
    let actor = actor_for_draw(world, object)?;
    let mut store = None;
    let draw = draw_actor_sampled(world, assets, actor, view, None, Some(&mut store));
    if let Some(destination) = store {
        world.store(destination, crate::value::Value::ZERO)?;
    }
    draw
}

fn actor_for_draw(world: &World, object: usize) -> Result<usize, ActorError> {
    world.actor_of(object).ok_or_else(|| {
        let address = world.guest.objects.get(object).copied();
        ActorError::Range(format!(
            "object-table entry {object} ({address:#x?}) is not a ported actor"
        ))
    })
}

/// The draw of actor `a` (`0x00020474..0x000228B8`), or why it draws nothing; the texture records
/// are the world's table with the face swaps in effect ([`World::materials`]).
pub fn draw_actor(
    world: &World,
    assets: &Assets,
    a: usize,
    view: &View,
) -> Result<Result<ActorDraw, Skip>, ActorError> {
    draw_actor_sampled(world, assets, a, view, None, None)
}

fn draw_actor_sampled(
    world: &World,
    assets: &Assets,
    a: usize,
    view: &View,
    sample: Option<&Presentation<'_>>,
    frame_store: Option<&mut Option<Ptr>>,
) -> Result<Result<ActorDraw, Skip>, ActorError> {
    let ac = world.actor(a)?;
    let a0 = ac.obj.u32(0xA0)?;
    if a0 & 0x8800 != 0 {
        return Ok(Err(Skip::Hidden(a0 & 0x8800)));
    }
    let model = ac.obj.value(0xCC)?;
    if model.is_zero() {
        return Ok(Err(Skip::NoModel));
    }
    let mesh = match world.as_ptr(model, "model")? {
        Ptr::Dpsx(o) => assets.meshes.get(&o).ok_or_else(|| {
            ActorError::Range(format!(
                "[obj+0xCC] = DPSX {o:#x} is not a model of model list 1"
            ))
        })?,
        p => return Err(ActorError::Kind(format!("model {p:?}"))),
    };
    if mesh.faces.is_empty() {
        return Ok(Err(Skip::NoModel));
    }
    let f9c = ac.obj.u32(0x9C)?;
    if f9c & 0x0100_0084 != 0 {
        return Ok(Err(Skip::Flags(f9c & 0x0100_0084)));
    }
    let mut rot = [0i16; 9];
    for (k, r) in rot.iter_mut().enumerate() {
        *r = ac.obj.i16(0x64 + 2 * k as u32)?;
    }
    let object = Matrix {
        m: rot,
        t: [ac.obj.i32(0x78)?, ac.obj.i32(0x7C)?, ac.obj.i32(0x80)?],
    };
    let object = sample.map_or(object, |s| s.object);
    let mv = model_view(&view.camera, &object);
    let bounds = bounds(mesh, &mv, &view.screen);
    if bounds.outside != 0 {
        return Ok(Err(Skip::Bounds(bounds.outside)));
    }
    // 0x00020EF0..0x00020FB8: the fade. The guest computes the lighting (0x00020950..0x00020EF0)
    // before these tests; it writes nothing the tests read, so it is computed after them here and an
    // uncovered lighting variant is an error only for an actor that is drawn.
    let (fade_start, range) = if a0 & 0x40_0000 != 0 {
        //20F0C..20F40: same signed fade math, but the static far/start words.
        (world.engine.word(0x7F3B0)? as i32, world.engine.static_far)
    } else {
        (assets.fade_start, view.range)
    };
    let depth = bounds.depth[0] as i32;
    if depth >= range {
        return Ok(Err(Skip::Far(depth)));
    }
    let mut faded = fade_start < depth;
    let mut fade = if faded {
        let n = depth.wrapping_sub(fade_start).wrapping_shl(12);
        let d = range.wrapping_sub(fade_start);
        n.checked_div(d)
            .ok_or_else(|| ActorError::Range("actor depth fade DIV trap at20F88/20FA0".into()))?
            as u32
    } else {
        0
    };
    let opacity = sample.map_or(ac.obj.u32(0x134)?, |s| s.opacity);
    if opacity < 0x1000 {
        if opacity == 0 && a0 & 0x10 == 0 {
            return Ok(Err(Skip::Transparent));
        }
        faded = true;
        fade = 0x1000u32.wrapping_sub(0x1000u32.wrapping_sub(fade).wrapping_mul(opacity) >> 12);
    }
    let rigid = ac.obj.value(0x138)?.is_zero();
    if !rigid && world.dpsx_u32(record(world, a)? + 0x10)? != 0 {
        return unsupported("[rec+0x10] != 0: no segment applied before the loops (0x000211C0)");
    }
    let lighting = lighting(
        world,
        &world.lights,
        assets,
        a,
        &object,
        view.color_set_global,
    )?;
    let pose = if rigid {
        Vec::new()
    } else {
        pose::pose_sampled(world, &assets.animations, a, sample.and_then(|s| s.frames))?
    };
    if let Some(store) = frame_store
        && !rigid
    {
        *store = pose::frame_matrix_store(world, record(world, a)?)?;
    }
    let (screen, mut depths, colors) = if rigid {
        let (xy, z) = project_rigid(mesh, &mv, &view.screen);
        (
            xy,
            z,
            light_rigid_faded(mesh, &lighting, view.rgbc, faded.then_some(fade)),
        )
    } else {
        let (xy, z) = project(mesh, &mv, &pose, &view.screen)?;
        (
            xy,
            z,
            light_normals_faded(mesh, &lighting, &pose, view.rgbc, faded.then_some(fade))?,
        )
    };
    if f9c & 0x1000_0000 != 0 {
        //21E2C..21E5C: wrapping ADDIU, its delay-slot store, then signed clamp.
        for depth in &mut depths {
            *depth = (depth.wrapping_sub(0x100) as i32).max(0) as u32;
        }
    }
    let mut packets = if a0 & 0x10 != 0 {
        environment::packets(mesh, &mv, &screen, &depths)?
    } else {
        Vec::new()
    };
    // 22318 skips the base faces at zero opacity, retaining the environment pass.
    if opacity != 0 {
        packets.extend(faces_faded(
            mesh,
            &screen,
            &depths,
            &colors,
            &world.materials,
            fade,
        )?);
    }
    Ok(Ok(ActorDraw {
        model_view: mv,
        bounds,
        lighting,
        pose,
        screen,
        depth: depths,
        colors,
        packets,
    }))
}

fn record(world: &World, a: usize) -> Result<u32, ActorError> {
    let v = world.actor(a)?.obj.value(0x138)?;
    if v.is_zero() {
        return unsupported("actor draw without an animation record (0x00021BA0)");
    }
    match world.as_ptr(v, "animation record")? {
        Ptr::Dpsx(o) => Ok(o),
        p => Err(ActorError::Kind(format!("animation record {p:?}"))),
    }
}

/// Unsegmented RTPT loop21C18..21CC8. The pad halfwords are not segment selectors here.
pub fn project_rigid(mesh: &ActorMesh, mv: &Matrix, screen: &Screen) -> (Vec<u32>, Vec<u32>) {
    let mut xy = vec![0; mesh.vertices.len()];
    let mut z = vec![0; mesh.vertices.len()];
    let mut g = gte_for(mv, screen);
    for i in (0..mesh.vertices.len()).step_by(3) {
        g.v = triple(&mesh.vertices, i);
        g.rtpt();
        for (k, (word, depth)) in g
            .sxy
            .into_iter()
            .zip([g.sz[1], g.sz[2], g.sz[3]])
            .enumerate()
        {
            if let (Some(xy), Some(z)) = (xy.get_mut(i + k), z.get_mut(i + k)) {
                let w = word as i32;
                let y = (w >> 17).wrapping_add(w >> 19);
                *xy = ((y as u32) << 16).wrapping_add(word & 0xFFFF);
                *z = u32::from(depth);
            }
        }
    }
    (xy, z)
}
/// Unsegmented NCT loop21DA0..21DF0, reached when actor+138 is null and fade is zero.
pub fn light_rigid(mesh: &ActorMesh, lighting: &Lighting, rgbc: u32) -> Vec<u32> {
    light_rigid_faded(mesh, lighting, rgbc, None)
}

/// Source21D14..21DF0: unsegmented NCDT when fading, otherwise NCT.
pub fn light_rigid_faded(
    mesh: &ActorMesh,
    lighting: &Lighting,
    rgbc: u32,
    fade: Option<u32>,
) -> Vec<u32> {
    let mut colors = vec![0; mesh.normals.len()];
    let mut g = Gte {
        llm: lighting.object,
        lcm: lighting.color,
        bk: lighting.background,
        rgbc,
        ..Gte::default()
    };
    for i in (0..mesh.normals.len()).step_by(3) {
        g.v = triple(&mesh.normals, i);
        g.ir0 = fade.unwrap_or(0) as i16;
        if fade.is_some() {
            g.ncdt(true, true);
        } else {
            g.nct(true, true);
        }
        for (k, rgb) in g.rgb.into_iter().enumerate() {
            if let Some(c) = colors.get_mut(i + k) {
                *c = rgb;
            }
        }
    }
    colors
}

#[cfg(test)]
mod lighting054_tests {
    use super::light_factor;
    #[test]
    fn hogwarts054_light_kinds_all_color_sets_and_zero_full_falloff() {
        for (set, expected) in [0x1000, 0x1800, 0x1000, 0x800].into_iter().enumerate() {
            assert_eq!(light_factor(0x1000, 1, 0, set as u32), expected);
            assert_eq!(light_factor(0, 1, 0, set as u32), 0);
            assert_eq!(light_factor(0x1000, 2, 0x800, set as u32), 0x800);
            assert_eq!(light_factor(0x1000, 2, 0x1000, set as u32), 0x1000);
            assert_eq!(light_factor(0, 2, i32::MAX, set as u32), 0);
            assert_eq!(light_factor(0x1000, 2, -1, set as u32), 0xFFFFF);
            assert_eq!(light_factor(0x1000, 2, 0x100000, set as u32), 0);
        }
        assert_eq!(light_factor(-3, 1, 0, 1), -5);
        assert_eq!(light_factor(-3, 1, 0, 3), -1);
    }
}
