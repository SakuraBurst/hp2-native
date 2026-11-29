//! The three flags: `fn_000165A4` (one 9 x 9 vertex mesh, 8 x 8 gouraud textured quads) and its
//! helpers `fn_00016020` (vertex Z from the sine table), `fn_0001641C` (vertex grey levels) and
//! `fn_00016128` (translation through the rotation matrix, then `RotTransPers` per vertex and the
//! Y squash `sy = (sy >> 1) + (sy >> 3)`).

use hp2_psx_gpu_subset::{Gp0, PolyVertex, Polygon};

use crate::FrameError;
use crate::background::{coord, get_clut};
use crate::gte::Gte;
use crate::ot::{Element, OrderingTable};
use crate::usgam::Tables;

/// The arguments of one `fn_000165A4` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlagCall {
    /// `a0`: translation X (stored to `[0x0007E128]`).
    pub x: i32,
    /// `a1`: translation Y (`[0x0007E12C]`).
    pub y: i32,
    /// `a2`: translation Z (`[0x0007E130]`).
    pub z: i32,
    /// `a3`: texture X in VRAM words.
    pub tex_x: i32,
    /// `sp+0x10`: texture Y (its low byte is the first V).
    pub tex_y: i32,
    /// `sp+0x14`: flag index.
    pub index: i32,
    /// `sp+0x18`: selected flag (`[0x000802D0]`).
    pub selected: i32,
}

/// The three calls of `fn_00028E44` (`0x00028E68..0x00028EF0`).
pub fn calls(selected: i32) -> [FlagCall; 3] {
    let base = FlagCall {
        x: -0x500,
        y: 0,
        z: 0x800,
        tex_x: 0x200,
        tex_y: 0x100,
        index: 0,
        selected,
    };
    [
        base,
        FlagCall {
            x: 0,
            tex_y: 0x144,
            index: 1,
            ..base
        },
        FlagCall {
            x: 0x500,
            tex_y: 0x188,
            index: 2,
            ..base
        },
    ]
}

/// One vertex of the mesh buffer `[0x0007F3AC]` (SVECTOR: x, y, z, pad).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct MeshVertex {
    /// X.
    pub x: i16,
    /// Y.
    pub y: i16,
    /// Z.
    pub z: i16,
}

/// The intermediate buffers of one flag, for comparison with the oracle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FlagMesh {
    /// `[0x0007F3AC]`: 81 vertices, index `r * 9 + c`.
    pub vertices: Vec<MeshVertex>,
    /// `[0x0007FBFC] + 0`: 81 packed SXY words after the Y squash, index `c * 9 + r`.
    pub screen: Vec<u32>,
    /// `[0x0007FBFC] + 0x144`: 81 IR0 words, index `c * 9 + r`.
    pub depth: Vec<u32>,
    /// `[0x0007FBFC] + 0x288`: 81 color words, index `r * 9 + c`.
    pub colors: Vec<u32>,
    /// GTE registers after each RTPS, in call order (vertex `r * 9 + c`).
    pub rtps: Vec<Gte>,
}

fn sin_index(counter: u32, phase: i32) -> i32 {
    ((counter << 5) as i32).wrapping_sub(phase) & 0xfff
}

/// `trunc(value / 48)` as the code computes it (`mult 0x2AAAAAAB`, `mfhi`, `sra 3`, minus the sign).
fn div48(value: i32) -> i32 {
    let hi = ((i64::from(value) * 0x2AAA_AAAB) >> 32) as i32;
    (hi >> 3) - (value >> 31)
}

/// `trunc(value / 96)` (`sra 4` of the same high word).
fn div96(value: i32) -> i32 {
    let hi = ((i64::from(value) * 0x2AAA_AAAB) >> 32) as i32;
    (hi >> 4) - (value >> 31)
}

/// `fn_00016020(index, selected)`.
fn vertices(tables: &Tables, counter: u32, index: i32, selected: i32) -> Vec<MeshVertex> {
    let sel = index == selected;
    let mut out = Vec::with_capacity(81);
    for r in 0..9 {
        for c in 0..9 {
            let phase = (r + c + (index << 2)) << 8;
            let value = i32::from(tables.sin(sin_index(counter, phase)));
            let z = if sel {
                div48(value)
            } else if value < 0 {
                (value + 63) >> 6
            } else {
                value >> 6
            };
            out.push(MeshVertex {
                x: (-0x200 + 0x80 * r) as i16,
                y: (-0x180 + 0x60 * c) as i16,
                z: z as i16,
            });
        }
    }
    out
}

/// `fn_0001641C(index, selected)` with `[0x0007F424] != 1`.
fn colors(tables: &Tables, counter: u32, index: i32, selected: i32, flash_state: u8) -> Vec<u32> {
    if flash_state == 1 {
        return vec![0; 81];
    }
    let sel = index == selected;
    let mut out = Vec::with_capacity(81);
    for r in 0..9 {
        for c in 0..9 {
            let phase = ((r + c + (index << 2)) << 8) + 0x800;
            let value = i32::from(tables.sin(sin_index(counter, phase)));
            let level = if sel {
                i32::from(div48(value) as i16) + 0x80
            } else {
                i32::from(div96(value) as i16) + 0x40
            };
            let v = level as u32;
            out.push(v.wrapping_add(v << 8).wrapping_add(v << 16));
        }
    }
    out
}

/// `fn_00016128`: rotation from the MATRIX template, translation = template rotation applied to
/// `(x, y, z)` with the split `ApplyMatrixLV` sequence (`MVMVA sf=0` on the high 15-bit parts,
/// `MVMVA sf=1` on the low parts, `(hi << 3) + lo`), then `RotTransPers` of each vertex.
fn project(
    tables: &Tables,
    gte: &mut Gte,
    call: &FlagCall,
    verts: &[MeshVertex],
) -> Result<FlagMesh, FrameError> {
    gte.rt = tables.rotation;
    gte.tr = tables.translation;
    let split = |v: i32| -> (i32, i32) {
        if v < 0 {
            let n = v.wrapping_neg();
            ((n >> 15).wrapping_neg(), (n & 0x7fff).wrapping_neg())
        } else {
            (v >> 15, v & 0x7fff)
        }
    };
    let parts = [split(call.x), split(call.y), split(call.z)];
    gte.ir = parts.map(|(hi, _)| hi as i16);
    let high = gte.mvmva_rt_ir(false).map(|m| m.wrapping_shl(3));
    gte.ir = parts.map(|(_, lo)| lo as i16);
    let low = gte.mvmva_rt_ir(true);
    gte.tr = [
        low[0].wrapping_add(high[0]),
        low[1].wrapping_add(high[1]),
        low[2].wrapping_add(high[2]),
    ];
    let mut screen = vec![0u32; 81];
    let mut depth = vec![0u32; 81];
    let mut rtps = Vec::with_capacity(81);
    for r in 0..9usize {
        for c in 0..9usize {
            let v = verts
                .get(r * 9 + c)
                .ok_or(FrameError::Internal("mesh vertex"))?;
            gte.rtps([v.x, v.y, v.z]);
            rtps.push(*gte);
            let slot = c * 9 + r;
            let sxy = gte.sxy[2];
            let sy = (sxy >> 16) as u16 as i16;
            let squashed = (i32::from(sy) >> 1) + (i32::from(sy) >> 3);
            let word = (sxy & 0xffff) | ((squashed as u32 & 0xffff) << 16);
            *screen
                .get_mut(slot)
                .ok_or(FrameError::Internal("screen slot"))? = word;
            *depth
                .get_mut(slot)
                .ok_or(FrameError::Internal("depth slot"))? = i32::from(gte.ir0) as u32;
        }
    }
    Ok(FlagMesh {
        vertices: verts.to_vec(),
        screen,
        depth,
        colors: Vec::new(),
        rtps,
    })
}

/// `fn_000165A4`: builds the mesh of one flag and adds its 64 quads to entry 0.
pub fn draw_flag(
    ot: &mut OrderingTable,
    tables: &Tables,
    gte: &mut Gte,
    call: &FlagCall,
    counter: u32,
    flash_state: u8,
) -> Result<FlagMesh, FrameError> {
    let verts = vertices(tables, counter, call.index, call.selected);
    let cols = colors(tables, counter, call.index, call.selected, flash_state);
    let mut mesh = project(tables, gte, call, &verts)?;
    mesh.colors = cols;
    let clut = get_clut(0x200, 0x1fe);
    let tpage = ((((call.tex_x & 0x3ff) >> 6)
        | 0x80
        | ((call.tex_y & 0x100) >> 4)
        | ((call.tex_y & 0x200) << 2))
        & 0x9ff) as u16;
    let opcode = if call.selected == call.index {
        0x3c
    } else {
        0x3e
    };
    let mut v_row = call.tex_y;
    for s in 0..8usize {
        for t in 0..8usize {
            let idx = |a: usize, b: usize| a * 9 + b;
            let corner = |a: usize, b: usize, u: u8, v: u8| -> Result<PolyVertex, FrameError> {
                let sxy = *mesh
                    .screen
                    .get(idx(a, b))
                    .ok_or(FrameError::Internal("screen"))?;
                let color = *mesh
                    .colors
                    .get(idx(a, b))
                    .ok_or(FrameError::Internal("color"))?
                    & 0xff_ffff;
                Ok(PolyVertex {
                    color,
                    x: coord((sxy & 0xffff) as i32),
                    y: coord((sxy >> 16) as i32),
                    u,
                    v,
                })
            };
            let u0 = (t * 16) as u8;
            let u1 = (t * 16 + 16) as u8;
            let v0 = (v_row & 0xff) as u8;
            let v1 = ((v_row + 8) & 0xff) as u8;
            let poly = Polygon {
                opcode,
                vertices: vec![
                    corner(s, t, u0, v0)?,
                    corner(s, t + 1, u1, v0)?,
                    corner(s + 1, t, u0, v1)?,
                    corner(s + 1, t + 1, u1, v1)?,
                ],
                clut,
                tpage,
            };
            ot.add_prim(
                0,
                Element::Flag((call.index & 0xff) as u8),
                vec![Gp0::Polygon(poly)],
            )?;
        }
        v_row += 8;
    }
    Ok(mesh)
}
