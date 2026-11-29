//! Source page normals `14A40`, GTE projection `153F8`, and the `158EC` quad inventory.
use super::*;
use crate::camera::Camera;
use hp2_potter_static_world::{
    draw::{Matrix, element_translation, multiply_rotations},
    gte::Gte,
};
impl InitialVm {
    pub(crate) fn execute_story_draw(
        &mut self,
        world: &mut World,
        level: &LevelState,
        camera: &Camera,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        if world.engine.words.read(0x28E1C, 0x7E148, 4)? == 255 {
            return Ok(());
        }
        Book {
            vm: self,
            world,
            level,
            observe,
        }
        .draw(camera)
    }
}
impl Book<'_> {
    fn vector(&self, address: u32) -> Result<[i32; 3], ActorError> {
        let mut values = [0; 3];
        for (k, v) in values.iter_mut().enumerate() {
            *v = self.r(0x14B00, address + k as u32 * 2, 2)? as i16 as i32;
        }
        Ok(values)
    }
    fn normalize(&self, values: [i32; 3], shift: u32) -> Result<[i32; 3], ActorError> {
        let v = values.map(|v| v.wrapping_shl(shift));
        let n = v
            .into_iter()
            .fold(0i32, |sum, v| sum.wrapping_add(v.wrapping_mul(v)));
        let denominator = self.world.tables.square_root0(n)?.wrapping_add(1);
        let mut output = [0; 3];
        for (out, v) in output.iter_mut().zip(v) {
            *out = v
                .wrapping_shl(12)
                .checked_div(denominator)
                .ok_or_else(|| ActorError::Range("14834 signed division BREAK".into()))?;
        }
        Ok(output)
    }
    fn shade(&mut self) -> Result<(), ActorError> {
        let grid = self.r(0x14A54, 0x7E4BC, 4)?;
        let buffer = self.r(0x14CF8, 0x7FBEC, 4)?;
        let exevec = |a| -> Result<[i32; 3], ActorError> {
            let bytes = self.world.exe.bytes_at(a, 12)?;
            let mut out = [0; 3];
            for (o, b) in out.iter_mut().zip(bytes.chunks_exact(4)) {
                *o = i32::from_le_bytes(
                    b.try_into()
                        .map_err(|_| ActorError::Range("storybook executable vector".into()))?,
                );
            }
            Ok(out)
        };
        let light = exevec(0x7CC54)?;
        let reference = exevec(0x7CC64)?;
        let mut values = Vec::with_capacity(33);
        for col in 0..33u32 {
            let (a, b) = if col == 32 {
                (
                    self.vector(grid + col * 8)?,
                    self.vector(grid + (col - 1) * 8)?,
                )
            } else {
                (
                    self.vector(grid + (col + 1) * 8)?,
                    self.vector(grid + col * 8)?,
                )
            };
            let tangent = self.normalize(
                [
                    a[0].wrapping_sub(b[0]),
                    a[1].wrapping_sub(b[1]),
                    a[2].wrapping_sub(b[2]),
                ],
                8,
            )?;
            let mut normal = [
                tangent[1]
                    .wrapping_mul(reference[2])
                    .wrapping_sub(tangent[2].wrapping_mul(reference[1])),
                tangent[2]
                    .wrapping_mul(reference[0])
                    .wrapping_sub(tangent[0].wrapping_mul(reference[2])),
                tangent[0]
                    .wrapping_mul(reference[1])
                    .wrapping_sub(tangent[1].wrapping_mul(reference[0])),
            ];
            while normal.iter().any(|v| v.wrapping_abs() > 4096) {
                normal = normal.map(|v| v >> 1);
            }
            normal = self.normalize(normal, 0)?;
            normal[1] = normal[1].clamp(-4096, 4096);
            let dot = normal
                .into_iter()
                .zip(light)
                .fold(0i32, |sum, (n, l)| sum.wrapping_add(n.wrapping_mul(l)))
                >> 16;
            values.push(if dot > 192 {
                dot.wrapping_sub(128)
            } else if dot < -192 {
                dot.wrapping_add(256)
            } else {
                64
            });
        }
        for (col, &v) in values.iter().enumerate() {
            let n = if col == 0 {
                v
            } else {
                v.wrapping_add(
                    *values
                        .get(col - 1)
                        .ok_or_else(|| ActorError::Range("page shade index".into()))?,
                ) >> 1
            };
            let (a, b) = (
                n.clamp(0, 127) as u32,
                128i32.wrapping_sub(n).clamp(0, 127) as u32,
            );
            self.w(0x14D60, buffer + 0xD68 + col as u32 * 4, 4, a * 0x010101)?;
            self.w(0x14D90, buffer + 0x141C + col as u32 * 4, 4, b * 0x010101)?;
        }
        Ok(())
    }
    fn project(&mut self, camera: &Camera) -> Result<(), ActorError> {
        let map = self.r(0x15598, 0x7E15B, 1)?;
        let pos = [
            self.r(0x154B0, 0x7E138, 4)? as i32,
            self.r(0x154B4, 0x7E13C, 4)? as i32,
            self.r(0x154BC, 0x7E140, 4)? as i32,
        ];
        let matrix = Matrix {
            m: camera.rotation,
            t: camera.translation,
        };
        // 1565C..157E8: the camera is the GTE's left operand. The source feeds
        // columns of yaw, then reloads that product and feeds columns of scale.
        let rotation = match map {
            7 => matrix.m,
            2 | 9 => {
                let angle = if map == 9 { 0x798 } else { 0x400 };
                let sin = self.world.tables.sin(angle) as i16;
                let cos = self.world.tables.cos(angle) as i16;
                let yaw = [cos, 0, sin, 0, 0x1000, 0, -sin, 0, cos];
                let scale = [0xC00, 0, 0, 0, 0xC00, 0, 0, 0, 0xC00];
                multiply_rotations(multiply_rotations(matrix.m, yaw), scale)
            }
            _ => {
                return Err(ActorError::Unsupported {
                    what: format!("153F8 page rotation for map{map}"),
                    site: None,
                });
            }
        };
        let screen = &self.world.engine.static_screen;
        let mut gte = Gte {
            rt: rotation,
            tr: element_translation(&matrix, pos),
            ofx: screen.ofx,
            ofy: screen.ofy,
            h: screen.h,
            dqa: screen.dqa,
            dqb: screen.dqb,
            ..Gte::default()
        };
        let grid = self.r(0x15460, 0x7E4BC, 4)?;
        let buffer = self.r(0x15860, 0x7FBEC, 4)?;
        for row in 0..13u32 {
            for col in 0..33u32 {
                let v = self.vector(grid + (row * 33 + col) * 8)?.map(|v| v as i16);
                gte.rtps(v);
                let xy = *gte
                    .sxy
                    .get(2)
                    .ok_or_else(|| ActorError::Range("page GTE screen".into()))?;
                let y = (xy as i32) >> 16;
                let scaled = (y >> 1).wrapping_add(y >> 3);
                self.w(
                    0x15870,
                    buffer + (col * 13 + row) * 4,
                    4,
                    (xy & 0xFFFF) | ((scaled as u32) << 16),
                )?;
                self.w(
                    0x15888,
                    buffer + 0x6B4 + (col * 13 + row) * 4,
                    4,
                    u32::from(
                        *gte.sz
                            .get(3)
                            .ok_or_else(|| ActorError::Range("page GTE depth".into()))?,
                    ),
                )?;
            }
        }
        Ok(())
    }
    fn quad(
        &mut self,
        vertices: [u32; 4],
        colors: [u32; 4],
        uv: [[u8; 2]; 4],
        clut: u16,
        page: u16,
        bucket: u32,
    ) -> Result<(), ActorError> {
        if bucket >= 1024 {
            return Err(ActorError::Range("158EC page OT bucket".into()));
        }
        let toggle = self.r(0x159C0, 0x7DB50, 4)?;
        let cell = 0x7F77Cu32.wrapping_add(toggle.wrapping_mul(4));
        let packet = self.r(0x159E0, cell, 4)?;
        self.w(0x15C34, packet + 3, 1, 12)?;
        for (i, ((xy, color), [u, v])) in vertices.into_iter().zip(colors).zip(uv).enumerate() {
            let p = packet + 4 + i as u32 * 12;
            self.w(
                0x15A80,
                p,
                4,
                (color & 0xFFFFFF) | if i == 0 { 0x3C000000 } else { 0 },
            )?;
            self.w(0x15BE0, p + 4, 4, xy)?;
            let texture = u32::from(u)
                | (u32::from(v) << 8)
                | if i == 0 {
                    u32::from(clut) << 16
                } else if i == 1 {
                    u32::from(page) << 16
                } else {
                    0
                };
            // Remaining UV upper halfwords are unused, and need not be invented.
            self.w(0x15AE8, p + 8, if i < 2 { 4 } else { 2 }, texture)?;
        }
        let ot = self.r(0x15CD4, 0x7FC00, 4)?.wrapping_add(bucket * 4);
        let link = self
            .world
            .engine
            .words
            .read_masked_word(0x15CE4, ot, 0xFFFFFF)?;
        self.w(0x15CF8, packet, 4, (12 << 24) | (link & 0xFFFFFF))?;
        let high = self
            .world
            .engine
            .words
            .read_masked_word(0x15D00, ot, 0xFF000000)?;
        self.w(0x15D1C, ot, 4, (high & 0xFF000000) | (packet & 0xFFFFFF))?;
        self.w(0x15D28, cell, 4, packet.wrapping_add(0x34))
    }
    fn xy(&self, col: u32, row: u32) -> Result<u32, ActorError> {
        let b = self.r(0x15BCC, 0x7FBEC, 4)?;
        self.r(0x15BD8, b + (col * 13 + row) * 4, 4)
    }
    fn z(&self, col: u32, row: u32) -> Result<i32, ActorError> {
        let b = self.r(0x15C44, 0x7FBEC, 4)?;
        Ok(self.r(0x15C5C, b + 0x6B4 + (col * 13 + row) * 4, 4)? as i32)
    }
    fn colors(&self, col: u32, back: bool) -> Result<[u32; 4], ActorError> {
        let b = self.r(0x15A6C, 0x7FBEC, 4)? + if back { 0x141C } else { 0xD68 };
        let a = self.r(0x15A78, b + col * 4, 4)?;
        let b = self.r(0x15A84, b + (col + 1) * 4, 4)?;
        Ok([a, b, a, b])
    }
    fn bucket(&self, col: u32, row: u32, bias: i32) -> Result<u32, ActorError> {
        let mut sum = 0i32;
        for (c, r) in [
            (col, row),
            (col + 1, row),
            (col, row + 1),
            (col + 1, row + 1),
        ] {
            sum = sum.wrapping_add(self.z(c, r)?);
        }
        let n = (sum >> 2)
            .wrapping_sub((col * 4) as i32)
            .wrapping_sub(bias)
            .max(0)
            >> 5;
        Ok(if n > 256 { (n >> 3) + 224 } else { n } as u32)
    }
    pub(super) fn draw(&mut self, camera: &Camera) -> Result<(), ActorError> {
        self.advance()?;
        self.shade()?;
        self.project(camera)?;
        let special = self.r(0x15930, 0x7E156, 1)? != 0;
        for row in 0..12u32 {
            for col in (if special { 16 } else { 0 }..32u32).rev() {
                let v = [
                    self.xy(col, row)?,
                    self.xy(col + 1, row)?,
                    self.xy(col, row + 1)?,
                    self.xy(col + 1, row + 1)?,
                ];
                let mut gte = Gte {
                    sxy: [v[0], v[1], v[3]],
                    ..Gte::default()
                };
                let front = gte.nclip() > 0;
                let colors = if front && special {
                    [0x999999; 4]
                } else {
                    self.colors(col, !front)?
                };
                let (uv, clut, page) = if front && (special || col >= 16) {
                    let u = ((col * 32) & 127) as u8;
                    let right = ((col * 32 + 31) & 127) as u8;
                    let top = (row * 20) as u8;
                    let bottom = (row * 20 + 19) as u8;
                    (
                        [[u, top], [right, top], [u, bottom], [right, bottom]],
                        0x3FF0,
                        ((((col * 16 + 512) & 1023) >> 6)
                            | 0x80
                            | (((row * 20) & 256) >> 4)
                            | (((row * 20) & 512) << 2)) as u16,
                    )
                } else {
                    ([[0, 0], [31, 0], [0, 31], [31, 31]], 0x7FE0, 0x9B)
                };
                self.quad(v, colors, uv, clut, page, self.bucket(col, row, 80)?)?;
            }
        }
        self.reset_grid()?;
        self.project(camera)?;
        self.shade()?;
        for row in 0..12u32 {
            for col in (16..32u32).rev() {
                let v = [
                    self.xy(col, row)?,
                    self.xy(col + 1, row)?,
                    self.xy(col, row + 1)?,
                    self.xy(col + 1, row + 1)?,
                ];
                let u = ((col * 32) & 127) as u8;
                let right = ((col * 32 + 31) & 127) as u8;
                let top = (row * 20) as u8;
                let bottom = (row * 20 + 19) as u8;
                let page = ((((col * 16 + 512) & 1023) >> 6)
                    | 0x80
                    | ((((row * 20) + 256) & 256) >> 4)
                    | ((((row * 20) + 256) & 512) << 2)) as u16;
                self.quad(
                    v,
                    self.colors(col, false)?,
                    [[u, top], [right, top], [u, bottom], [right, bottom]],
                    0x7FF0,
                    page,
                    self.bucket(col, row, 16)?,
                )?;
            }
        }
        Ok(())
    }
}
