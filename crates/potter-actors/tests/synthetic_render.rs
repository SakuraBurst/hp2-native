//! Hand-built inputs of the actor draw and pose (task 015): the face pass (back faces, the second
//! `NCLIP` of a quad and the corner it leaves in the packet, the no-cull flag, the fixed color and
//! semi-transparency flags, the bucket rule, zero depths, indices), the segment rule of the vertex
//! pass, the engine mesh's index checks, the rotation matrix of `fn_0005B908`, the blend of
//! `fn_0005BA88`, the key lookup of `fn_00059C50`, the canonical packet words.

use hp2_potter_actors::ActorError;
use hp2_potter_actors::pose::{self, SegmentMatrix};
use hp2_potter_actors::render::{self, ActorMesh, MeshFace};
use hp2_potter_static_world::dpsx::{
    AnimationRecord, KeyBlock, Model, ModelFace, SegmentKey, Vertex,
};
use hp2_potter_static_world::draw::{Matrix, Screen};
use hp2_potter_static_world::tpsx::TextureRecord;

fn xy(x: i16, y: i16) -> u32 {
    (u32::from(y as u16) << 16) | u32::from(x as u16)
}

fn records() -> Vec<TextureRecord> {
    vec![TextureRecord {
        words: [0x1234_0102, 0x0028_0304, 0x0708_0506],
    }]
}

fn mesh(faces: Vec<MeshFace>) -> ActorMesh {
    ActorMesh {
        header: 0,
        faces_at: 0x68,
        bounds: [[0; 3]; 9],
        vertices: vec![[0; 3]; 4],
        vertex_pads: vec![4; 4],
        normals: vec![[0; 3]; 4],
        normal_pads: vec![4; 4],
        faces,
    }
}

fn quad(flags: u16) -> MeshFace {
    MeshFace {
        corners: [0, 1, 2, 3],
        texture: 0,
        flags: 0x800 | flags,
    }
}

fn tri(flags: u16) -> MeshFace {
    MeshFace {
        corners: [0, 1, 2, 0],
        texture: 0,
        flags,
    }
}

const COLORS: [u32; 4] = [0x0011_2233, 0x0044_5566, 0x0077_8899, 0x00AA_BBCC];

#[test]
fn the_face_pass() {
    // A Z-ordered quad facing the viewer: 0 (0,0), 1 (10,0), 2 (0,10), 3 (10,10).
    let front = [xy(0, 0), xy(10, 0), xy(0, 10), xy(10, 10)];
    let z = [0x100, 0x180, 0x140, 0x120];
    let out = render::faces(&mesh(vec![quad(0)]), &front, &z, &COLORS, &records()).unwrap();
    assert_eq!(out.len(), 1);
    let p = &out[0];
    assert_eq!(p.bucket, 0x180 >> 5);
    assert_eq!(
        p.words,
        vec![
            0x0C00_0000,
            0x3C11_2233,
            front[0],
            0x1234_0102,
            0x0044_5566,
            front[1],
            0x0028_0304,
            0x0077_8899,
            front[2],
            0x0506,
            0x00AA_BBCC,
            front[3],
            0x0708,
        ]
    );
    // mirrored: both halves face away -> culled; with flag 0x400 kept
    let back = [front[1], front[0], front[3], front[2]];
    assert!(
        render::faces(&mesh(vec![quad(0)]), &back, &z, &COLORS, &records())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        render::faces(&mesh(vec![quad(0x400)]), &back, &z, &COLORS, &records())
            .unwrap()
            .len(),
        1
    );
    // first half away, the other half (3, 1, 2) not: drawn, and its first corner is corner 3
    let bent = [xy(0, 0), xy(10, 0), xy(0, -10), xy(-10, 10)];
    let out = render::faces(&mesh(vec![quad(0)]), &bent, &z, &COLORS, &records()).unwrap();
    assert_eq!(out.len(), 1);
    assert_eq!(
        out[0].words[2], bent[3],
        "the swc2 sees the SXY0 the restore has not reached"
    );
    // fixed color, semi-transparency, the far bucket, a zero largest depth
    let out = render::faces(
        &mesh(vec![quad(0x6000)]),
        &front,
        &[0x2400, 0, 0, 0],
        &COLORS,
        &records(),
    )
    .unwrap();
    assert_eq!(out[0].words[1], 0x3E80_8080);
    assert_eq!(out[0].words[4], 0x0080_8080);
    assert_eq!(out[0].bucket, (0x2400 >> 8) + 0xE0);
    assert!(
        render::faces(&mesh(vec![quad(0)]), &front, &[0; 4], &COLORS, &records())
            .unwrap()
            .is_empty()
    );
    // triangles: a zero area is culled, a zero depth sum is skipped, the semi command is 0x36
    let out = render::faces(&mesh(vec![tri(0x2000)]), &front, &z, &COLORS, &records()).unwrap();
    assert_eq!(
        (out[0].words.len(), out[0].words[0], out[0].words[1] >> 24),
        (10, 0x0900_0000, 0x36)
    );
    let flat = [xy(0, 0), xy(5, 5), xy(10, 10), 0];
    assert!(
        render::faces(&mesh(vec![tri(0)]), &flat, &z, &COLORS, &records())
            .unwrap()
            .is_empty()
    );
    assert!(
        render::faces(
            &mesh(vec![tri(0)]),
            &front,
            &[0, 0, 0, 1],
            &COLORS,
            &records()
        )
        .unwrap()
        .is_empty()
    );
    // a texture record beyond the table
    let mut f = quad(0);
    f.texture = 1;
    assert!(matches!(
        render::faces(&mesh(vec![f]), &front, &z, &COLORS, &records()),
        Err(ActorError::Range(_))
    ));
}

fn model(faces: Vec<ModelFace>) -> Model {
    let v = Vertex {
        x: 0,
        y: 0,
        z: 0,
        pad: 4,
    };
    Model {
        index: 0,
        header: vec![0; 0x68],
        header_range: 0..0x68,
        bounds: [v; 9],
        vertices: vec![v; 3],
        vertices_range: 0..0,
        normals: vec![v; 3],
        normals_range: 0..0,
        faces,
        faces_range: 0..0,
        polygon_block_range: 0..0,
    }
}

#[test]
fn the_engine_mesh_checks_every_corner() {
    let ok = ModelFace {
        words: [0, 0, 0x0001_0000, 0x0000_0002, 0],
    };
    assert_eq!(
        ActorMesh::new(&model(vec![ok])).unwrap().faces[0].corners,
        [0, 1, 2, 0]
    );
    // a triangle's unused fourth index is not checked, a quad's is
    let tri4 = ModelFace {
        words: [0, 0, 0x0001_0000, 0x0009_0002, 0],
    };
    assert!(ActorMesh::new(&model(vec![tri4])).is_ok());
    let quad4 = ModelFace {
        words: [0, 0, 0x0001_0000, 0x0009_0002, 0x0800_0000],
    };
    assert!(matches!(
        ActorMesh::new(&model(vec![quad4])),
        Err(ActorError::Range(_))
    ));
}

fn identity() -> SegmentMatrix {
    SegmentMatrix {
        rotation: [4096, 0, 0, 0, 4096, 0, 0, 0, 4096],
        translation: [0; 3],
    }
}

#[test]
fn the_segment_rule_of_the_vertex_pass() {
    let screen = Screen {
        ofx: 256 << 16,
        ofy: 120 << 16,
        h: 256,
        dqa: 0,
        dqb: 0,
    };
    let mv = Matrix {
        m: [4096, 0, 0, 0, 4096, 0, 0, 0, 4096],
        t: [0, 0, 1000],
    };
    // pads 2, x, then 4: vertices 0..2 in segment 0, 2..5 in segment 1 (its triple 2, 3, 4)
    let mut m = mesh(Vec::new());
    m.vertices = vec![[0, 0, 0], [0, 0, 0], [100, 0, 0], [100, 0, 0], [100, 0, 0]];
    m.vertex_pads = vec![2, 9, 4, 4, 4];
    let shifted = SegmentMatrix {
        rotation: identity().rotation,
        translation: [0, 50, 0],
    };
    let (xy, z) = render::project(&m, &mv, &[identity(), shifted], &screen).unwrap();
    assert_eq!(xy[0], xy[1]);
    assert_eq!(xy[2], xy[3]);
    assert_ne!(
        xy[0] & 0xFFFF_0000,
        xy[2] & 0xFFFF_0000,
        "segment 1 is shifted down"
    );
    assert!(z.iter().all(|&d| d == 1000));
    // a segment beyond the pose, a pad that would not advance
    assert!(matches!(
        render::project(&m, &mv, &[identity()], &screen),
        Err(ActorError::Range(_))
    ));
    m.vertex_pads = vec![0, 4, 4, 4, 4];
    assert!(matches!(
        render::project(&m, &mv, &[identity(), shifted], &screen),
        Err(ActorError::Unsupported { .. })
    ));
}

#[test]
fn rotation_blend_and_keys() {
    assert_eq!(
        pose::rotation_matrix([0x1000, 0, 0, 0]).unwrap(),
        identity().rotation
    );
    // a quarter turn about y: 0x0B50 (cos 45 deg) for the scalar and the y part
    let m = pose::rotation_matrix([0x0B50, 0, 0x0B50, 0]).unwrap();
    assert!(m[0].abs() < 8 && m[4] > 4080 && m[8].abs() < 8, "{m:?}");
    assert!(matches!(
        pose::rotation_matrix([0; 4]),
        Err(ActorError::Range(_))
    ));
    let q = [0x1000, 0, 0, 0];
    assert_eq!(pose::blend_rotation(q, q, 0x800), q);
    // the negated quaternion is the same rotation: the blend flips it instead of passing zero
    let b = pose::blend_rotation(q, [-0x1000, 0, 0, 0], 0x800);
    assert_eq!(b, q);
    let key = |frame: u16, t: i16| KeyBlock {
        frame,
        segments: vec![SegmentKey {
            rotation: [0x1000, 0, 0, 0],
            translation: [t, 0, 0],
            tail: frame,
        }],
        range: 0..16,
    };
    let rec = AnimationRecord {
        index: 0,
        words: [0; 12],
        range: 0..0x30,
        frames: 9,
        segments: 1,
        keys: vec![key(2, 0), key(6, 400)],
    };
    assert_eq!(pose::keys_around(&rec, 2).unwrap(), (0, Some(1), 0));
    assert_eq!(pose::keys_around(&rec, 3).unwrap(), (0, Some(1), 0x400));
    assert_eq!(pose::keys_around(&rec, 8).unwrap(), (1, None, 0));
    assert!(matches!(
        pose::keys_around(&rec, 1),
        Err(ActorError::Range(_))
    ));
    let mid = pose::interpolate(
        &rec.keys[0].segments[0],
        Some(&rec.keys[1].segments[0]),
        0x400,
    )
    .unwrap();
    assert_eq!(mid.translation, [100, 0, 0]);
}

#[test]
fn canonical_words_clear_what_the_gpu_does_not_read() {
    let quad: Vec<u32> = (0..13).map(|k| 0xFFFF_FFF0 + k).collect();
    let c = render::canonical_words(&quad);
    assert_eq!(c[0], 0xFF00_0000);
    assert_eq!((c[4], c[7], c[10]), (0x00FF_FFF4, 0x00FF_FFF7, 0x00FF_FFFA));
    assert_eq!((c[9], c[12]), (0xFFF9, 0xFFFC));
    assert_eq!(
        (c[1], c[2], c[3], c[5], c[11]),
        (quad[1], quad[2], quad[3], quad[5], quad[11])
    );
    let tri: Vec<u32> = (0..10).map(|k| 0xFFFF_FFF0 + k).collect();
    assert_eq!(render::canonical_words(&tri)[9], 0xFFF9);
}
