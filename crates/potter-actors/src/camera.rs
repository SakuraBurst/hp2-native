//! The camera of a frame: the eye from the camera actor (`fn_00024C64`, `0x00029314` in the state-2
//! update `fn_000292C0`) and the view matrix (`fn_00013D40`, called from `fn_00028D7C` right after).

use hp2_potter_static_world::Executable;

use crate::ActorError;
use crate::natives::apply_matrix_lv;
use crate::world::World;

/// The `rcossin` table of `RotMatrix` (`fn_00063778`): 4096 words at `0x00075C6C`, sine in the low
/// halfword, cosine in the high one.
pub const RCOSSIN_TABLE: u32 = 0x0007_5C6C;

/// The camera of one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Camera {
    /// `[0x0007DB0C]`: pitch, 12-bit (`[cam+0x24] >> 12`).
    pub pitch: i16,
    /// `[0x0007DB0E]`: yaw, 12-bit (`[cam+0x28] >> 12`).
    pub yaw: i16,
    /// `[0x0007DB14..0x0007DB1C]`: the eye.
    pub eye: [i32; 3],
    /// `[0x0007F404]`: the view rotation (3x3 halfwords).
    pub rotation: [i16; 9],
    /// `[0x0007F418..0x0007F420]`: the view translation `R * -eye`.
    pub translation: [i32; 3],
}

fn sin(world: &World, i: i32) -> i32 {
    world.tables.sin(i)
}

/// `fn_00024C64`: the eye 1024 units behind the camera actor along its view direction
/// (`0x00024C78..0x00024D50`); with the byte `[0x0007F1DC]` set, a fixed offset
/// (`+0x1A, -0x13, +0x20`, `0x00024D58..0x00024D78`).
pub fn eye(world: &World) -> Result<(i16, i16, [i32; 3]), ActorError> {
    let c = world
        .actor_of(world.camera)
        .ok_or_else(|| ActorError::Range("the camera object is not a ported actor".into()))?;
    let o = &world.actor(c)?.obj;
    let pitch = (o.i32(0x24)? >> 12) as i16;
    let yaw = (o.i32(0x28)? >> 12) as i16;
    let p = i32::from(pitch);
    let y = i32::from(yaw);
    let cosp = sin(world, (-p).wrapping_add(0x400) & 0xFFF);
    let x_off = sin(world, y & 0xFFF).wrapping_mul(cosp) >> 14;
    let y_off = ((sin(world, -p & 0xFFF) as u32) << 16) as i32 >> 18;
    let z_off = sin(world, (y.wrapping_add(0x400)) & 0xFFF).wrapping_mul(cosp) >> 14;
    let mut e = [
        o.i32(0x34)?.wrapping_sub(x_off),
        o.i32(0x38)?.wrapping_sub(y_off),
        o.i32(0x3C)?.wrapping_sub(z_off),
    ];
    if world.engine.words.read(0x24D58, 0x0007_F1DC, 1)? != 0 {
        e = [
            e[0].wrapping_add(0x1A),
            e[1].wrapping_sub(0x13),
            e[2].wrapping_add(0x20),
        ];
    }
    Ok((pitch, yaw, e))
}

fn gpf(ir0: i32, ir: [i32; 3]) -> [i32; 3] {
    ir.map(|v| {
        let mac = (i64::from(ir0) * i64::from(v)) >> 12;
        mac.clamp(-0x8000, 0x7FFF) as i32
    })
}

/// `RotMatrix` (`fn_00063778`) of the halfword angles `(x, y, z)`, transcribed from its `GPF`
/// sequence (`0x00063778..0x00063984`).
pub fn rot_matrix(exe: &Executable, angles: [i16; 3]) -> Result<[i16; 9], ActorError> {
    let entry = |a: i16| -> Result<(i32, i32), ActorError> {
        let v = i32::from(a);
        let s = v >> 31;
        let abs = (v.wrapping_add(s)) ^ s;
        let off = ((abs << 2) & 0x3FFC) as u32;
        let w = exe.bytes_at(RCOSSIN_TABLE + off, 4)?;
        let word = u32::from_le_bytes([
            w.first().copied().unwrap_or(0),
            w.get(1).copied().unwrap_or(0),
            w.get(2).copied().unwrap_or(0),
            w.get(3).copied().unwrap_or(0),
        ]);
        // high half kept, low half (sine) negated for negative angles (0x000637EC..0x0006383C)
        let cos = (word as i32) >> 16;
        let sin_hi = ((word << 16) as i32).wrapping_add(s) ^ s;
        let sin = ((sin_hi as u32) >> 16) as u16 as i16;
        Ok((i32::from(sin), cos))
    };
    let (sz, cz) = entry(angles[2])?;
    let (sy, cy) = entry(angles[1])?;
    let (sx, cx) = entry(angles[0])?;
    let lo1 = cy.wrapping_mul(cx);
    let [t0, t1, t2] = gpf(cx, [sy, sz, cz]);
    let m8 = (lo1 >> 12) as i16;
    let [t3, t4, t5] = gpf(sx, [sy, sz, cz]);
    let lo2 = cy.wrapping_mul(sx);
    let [a0, a1, a2] = gpf(cz, [cy, t3, t0]);
    let [r1, r2, r3] = gpf(sz, [cy, t3, t0]);
    let w4 = ((t1.wrapping_add(a1) as u32) << 16) | (sy as u32 & 0xFFFF);
    let w0 = (((r1.wrapping_neg()) as u32) << 16) | (a0 as u32 & 0xFFFF);
    let w8 = (((lo2 >> 12).wrapping_neg() as u32) << 16) | ((t2.wrapping_sub(r2)) as u32 & 0xFFFF);
    let w12 = ((t4.wrapping_sub(a2)) as u32 & 0xFFFF) | (((t5.wrapping_add(r3)) as u32) << 16);
    let h = |w: u32, hi: bool| (if hi { w >> 16 } else { w }) as u16 as i16;
    Ok([
        h(w0, false),
        h(w0, true),
        h(w4, false),
        h(w4, true),
        h(w8, false),
        h(w8, true),
        h(w12, false),
        h(w12, true),
        m8,
    ])
}

/// The camera of the frame: eye (`fn_00024C64`) and view matrix (`fn_00013D40`: `RotMatrix` of
/// `(pitch, yaw, 0x800)`, optional `RotMatrixZYX(0,0,roll)` left multiplication, and
/// `TR = ApplyMatrixLV(R, -eye)`).
pub fn frame_camera(world: &mut World) -> Result<Camera, ActorError> {
    let (pitch, yaw, eye) = eye(world)?;
    world.engine.camera_angles = [pitch as u16, yaw as u16];
    world.engine.camera_eye = eye;
    let c = world
        .actor_of(world.camera)
        .ok_or_else(|| ActorError::Range("the camera object is not a ported actor".into()))?;
    let roll = world.actor(c)?.obj.i32(0x2C)?;
    let mut rotation = rot_matrix(&world.exe, [pitch, yaw, 0x800])?;
    if roll != 0 {
        // 13E10..13E24: only the Z angle is nonzero. Both source rotation constructors
        // then reduce to the same exact sine/cosine matrix (no rounded mixed-axis products).
        let z = rot_matrix(&world.exe, [0, 0, (roll >> 12) as i16])?;
        rotation = crate::render::multiply(
            hp2_potter_static_world::gte::MvmvaMatrix::Rotation,
            &z,
            &rotation,
        );
    }
    let translation = apply_matrix_lv(
        &rotation,
        [
            eye[0].wrapping_neg(),
            eye[1].wrapping_neg(),
            eye[2].wrapping_neg(),
        ],
    );
    world.engine.camera_view = Some(hp2_potter_static_world::draw::Matrix {
        m: rotation,
        t: translation,
    });
    Ok(Camera {
        pitch,
        yaw,
        eye,
        rotation,
        translation,
    })
}
