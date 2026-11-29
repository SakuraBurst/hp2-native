//! Environment UV helper22AFC and the additive face pass21F0C..22304.
use super::*;

fn uv(matrix: &[i16; 9], normal: [i16; 3]) -> u32 {
    // Signed MULTLO, wrapping sums, SRA19, +32 and AND63; columns of7F434.
    let coordinate = |column: [i16; 3]| {
        let sum = normal.into_iter().zip(column).fold(0i32, |sum, (n, m)| {
            sum.wrapping_add(i32::from(m).wrapping_mul(i32::from(n)))
        });
        ((sum >> 19).wrapping_add(32) as u32) & 63
    };
    {
        let [a, b, _, d, e, _, g, h, _] = *matrix;
        coordinate([a, d, g]) | (coordinate([b, e, h]) << 8)
    }
}

struct Environment<'a>(&'a [u32]);
impl TextureSource for Environment<'_> {
    fn face_record(
        &self,
        _: &ActorMesh,
        _: usize,
        face: &MeshFace,
    ) -> Result<TextureRecord, ActorError> {
        let mut corners = [0; 4];
        for (out, corner) in
            corners
                .iter_mut()
                .zip(face.corners)
                .take(if face.quad() { 4 } else { 3 })
        {
            *out = self
                .0
                .get(usize::from(corner))
                .copied()
                .ok_or_else(|| ActorError::Range(format!("environment normal {corner}")))?;
        }
        let [a, b, c, d] = corners;
        Ok(TextureRecord {
            words: [a | 0x503C_0000, b | 0x003F_0000, c | (d << 16)],
        })
    }
}

pub(super) fn packets(
    mesh: &ActorMesh,
    mv: &Matrix,
    xy: &[u32],
    depths: &[u32],
) -> Result<Vec<Packet>, ActorError> {
    let uvs = mesh
        .normals
        .iter()
        .map(|n| uv(&mv.m, *n))
        .collect::<Vec<_>>();
    let colors = vec![0x0080_8080; mesh.normals.len()];
    let mut packets = faces(mesh, xy, depths, &colors, &Environment(&uvs))?;
    for packet in &mut packets {
        let command = packet
            .words
            .get_mut(1)
            .ok_or_else(|| ActorError::Range("environment packet command".into()))?;
        *command |= 0x0200_0000;
    }
    Ok(packets)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(clippy::unwrap_used, clippy::indexing_slicing)]
    #[test]
    fn source_environment_packet_uses_fixed_texture_and_additive_color() {
        let mut mesh = ActorMesh {
            header: 0,
            faces_at: 0,
            bounds: [[0; 3]; 9],
            vertices: vec![[0; 3]; 3],
            vertex_pads: vec![3; 3],
            normals: vec![[0; 3]; 3],
            normal_pads: vec![3; 3],
            faces: vec![MeshFace {
                corners: [0, 1, 2, 0],
                texture: u16::MAX,
                flags: 0,
            }],
        };
        let mv = Matrix {
            m: [4096, 0, 0, 0, 4096, 0, 0, 0, 4096],
            t: [0; 3],
        };
        let xy = [0, 16, 0x100000];
        let output = packets(&mesh, &mv, &xy, &[1024; 3]).unwrap();
        assert_eq!(output.len(), 1);
        assert_eq!(output[0].bucket, 32);
        assert_eq!(
            output[0].words,
            [
                0x09000000, 0x36808080, 0, 0x503C2020, 0x808080, 16, 0x003F2020, 0x808080,
                0x100000, 0x2020
            ]
        );
        mesh.normals.pop();
        assert!(packets(&mesh, &mv, &xy, &[1024; 3]).is_err());
    }
    #[test]
    fn source_uv_uses_columns_wrapping_products_and_six_bit_coordinates() {
        let identity = [4096, 0, 0, 0, 4096, 0, 0, 0, 4096];
        assert_eq!(uv(&identity, [0, 0, 0]), 0x2020);
        assert_eq!(uv(&identity, [4096, 0, 0]), 0x2000);
        assert_eq!(uv(&identity, [-4096, 0, 0]), 0x2000);
        assert_eq!(uv(&identity, [0, 4096, 0]), 0x0020);
        let rotated = [0, 4096, 0, -4096, 0, 0, 0, 0, 4096];
        assert_eq!(uv(&rotated, [0, 4096, 0]), 0x2000);
    }
}
