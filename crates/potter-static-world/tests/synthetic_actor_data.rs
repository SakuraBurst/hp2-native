//! Hand-built chunks for the parts of the `DPSX` walk task 015 decodes: a model of model list 1, a
//! `0x30` record with key blocks, the light grid after the `0x00777666` marker and the light
//! records. Decoded values and ranges, every truncation an error, counts checked against the chunk
//! before anything is allocated, an odd cell count of the light grid refused.

use hp2_potter_static_world::WorldError;
use hp2_potter_static_world::dpsx::DpsxWorld;

fn w32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn w16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// A chunk with one list-1 model (3 vertices, 3 normals, 1 face), one `0x30` record with 2 key
/// blocks of 2 segments over 4 frames, the minimal world of `synthetic.rs` on a 2 x 1 grid with
/// the light grid, and two light records.
struct Chunk {
    n1: u32,
    n2: u32,
    segments: u32,
    keys: u32,
    lights: u32,
    width: u32,
    grid_marker: bool,
}

impl Default for Chunk {
    fn default() -> Self {
        Self {
            n1: 3,
            n2: 1,
            segments: 2,
            keys: 2,
            lights: 2,
            width: 2,
            grid_marker: true,
        }
    }
}

const MODEL_HEADER: usize = 0x80C;

impl Chunk {
    fn build(&self) -> Vec<u8> {
        let mut v = Vec::new();
        w32(&mut v, 0x8000); // flags
        w32(&mut v, 0);
        v.extend(std::iter::repeat_n(0u8, 0x800));
        // model list 1
        w32(&mut v, 1);
        let mut hdr = vec![0u8; 0x68];
        for k in 0..9 {
            hdr[8 * k..8 * k + 2].copy_from_slice(&(10 * k as i16).to_le_bytes());
            hdr[8 * k + 2..8 * k + 4].copy_from_slice(&(-(k as i16)).to_le_bytes());
        }
        hdr[0x48..0x4C].copy_from_slice(&self.n1.to_le_bytes());
        hdr[0x54..0x58].copy_from_slice(&self.n2.to_le_bytes());
        v.extend_from_slice(&hdr);
        for k in 0..self.n1.min(3) {
            for c in [k as u16, 1, 2, 3 - k as u16] {
                w16(&mut v, c);
            }
        }
        for _ in 0..self.n1.min(3) {
            for c in [0u16, 0x1000, 0, 3] {
                w16(&mut v, c);
            }
        }
        for _ in 0..self.n2.min(1) {
            for w in [
                0xAAAA_AAAA,
                0xBBBB_BBBB,
                0x0001_0000,
                0x0000_0002,
                0x2000_0007,
            ] {
                w32(&mut v, w);
            }
        }
        // 0x30 records
        w32(&mut v, 1);
        for w in [0, 0, 4, 1, 0, 0, self.segments, 0, self.keys, 0, 0, 0] {
            w32(&mut v, w);
        }
        v.extend(std::iter::repeat_n(0u8, 4 * 4)); // +0x1C table (4 frames)
        v.extend(std::iter::repeat_n(0u8, 4 * self.keys.min(2) as usize)); // +0x24 table
        for key in 0..self.keys.min(2) {
            for s in 0..self.segments.min(2) {
                for h in [0x1000u16, 0, 0, 0, s as u16, 0, 0] {
                    w16(&mut v, h);
                }
                w16(&mut v, if s == 0 { 3 * key as u16 } else { 0x7777 });
            }
        }
        w32(&mut v, 0); // word lists
        w32(&mut v, 0); // model list 2
        w32(&mut v, 1); // world present
        w32(&mut v, 0); // word table count
        let mut world = vec![0u8; 0x98];
        world[0..4].copy_from_slice(&1u32.to_le_bytes());
        let cells = self.width;
        world[0x0C..0x10].copy_from_slice(&cells.to_le_bytes());
        world[0x10..0x14].copy_from_slice(&self.width.to_le_bytes());
        world[0x14..0x18].copy_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&world);
        for c in 0..cells {
            w32(&mut v, if c == 0 { 0 } else { u32::MAX });
        }
        w32(&mut v, 0); // node: element 0
        w32(&mut v, u32::MAX);
        v.extend(std::iter::repeat_n(0u8, 8)); // [hdr]*8
        if self.grid_marker {
            w32(&mut v, 0x0077_7666);
            for c in 0..(cells >> 1) {
                w32(&mut v, 0x0100_0201 + c);
            }
        }
        v.extend(std::iter::repeat_n(0u8, 24)); // element record
        w32(&mut v, 0); // mesh index (no list-2 mesh: the colors entry stays empty)
        v.extend(std::iter::repeat_n(0u8, 64));
        w32(&mut v, self.lights);
        for l in 0..self.lights.min(2) {
            for w in [100 * l, 200, 300, 0xDEAD, 0x0102_0304 + l, 0x999, 7, 0x1000] {
                w32(&mut v, w);
            }
        }
        w32(&mut v, 0); // color table: no sets for element 0
        v
    }
}

#[test]
fn the_actor_data_decodes() {
    let c = Chunk::default();
    let bytes = c.build();
    let world = DpsxWorld::parse(&bytes).unwrap();
    assert_eq!(world.models.len(), 1);
    let m = &world.models[0];
    assert_eq!(m.header_range, MODEL_HEADER..MODEL_HEADER + 0x68);
    assert_eq!((m.bounds[2].x, m.bounds[2].y), (20, -2));
    assert_eq!(m.vertices.len(), 3);
    assert_eq!((m.vertices[1].x, m.vertices[1].pad), (1, 2));
    assert_eq!(m.normals[2].y, 0x1000);
    assert_eq!(m.faces[0].indices(), [0, 1, 2, 0]);
    assert_eq!((m.faces[0].texture(), m.faces[0].flags()), (7, 0x2000));
    assert_eq!(m.vertices_range.len(), 24);
    assert_eq!(m.faces_range.len(), 20);
    // the walk's pointer words for the model
    let rel = |o: usize| world.relocations[&(o as u32)];
    assert_eq!(
        rel(MODEL_HEADER + 0x4C),
        Some(m.vertices_range.start as u32)
    );
    assert_eq!(rel(MODEL_HEADER + 0x50), Some(m.normals_range.start as u32));
    assert_eq!(rel(MODEL_HEADER + 0x58), Some(m.faces_range.start as u32));
    let r = &world.animations[0];
    assert_eq!((r.frames, r.segments, r.keys.len()), (4, 2, 2));
    assert_eq!(r.keys[1].frame, 3);
    assert_eq!(r.keys[0].segments[1].translation, [1, 0, 0]);
    assert_eq!(r.keys[0].segments[1].tail, 0x7777);
    assert_eq!(
        rel(r.range.start + 0x24),
        Some(r.range.start as u32 + 0x30 + 16)
    );
    let g = world.light_grid.as_ref().unwrap();
    assert_eq!(g.cells, vec![[1, 2], [0, 1]]);
    assert_eq!(world.lights.len(), 2);
    let l = &world.lights[1];
    assert_eq!(l.position(), [100, 200, 300]);
    assert_eq!((l.color(), l.kind()), ([5, 3, 2], 1));
    assert_eq!(l.words[3], 0xDEAD);
}

#[test]
fn every_truncation_of_the_actor_data_is_an_error_not_a_panic() {
    let bytes = Chunk::default().build();
    for len in 0..bytes.len() {
        assert!(
            DpsxWorld::parse(&bytes[..len]).is_err(),
            "length {len} decoded"
        );
    }
}

#[test]
fn huge_counts_are_refused_before_allocating() {
    for c in [
        Chunk {
            n1: u32::MAX,
            ..Chunk::default()
        },
        Chunk {
            n2: 0x7FFF_FFFF,
            ..Chunk::default()
        },
        Chunk {
            segments: 0x1000_0000,
            ..Chunk::default()
        },
        Chunk {
            keys: u32::MAX,
            ..Chunk::default()
        },
        Chunk {
            lights: u32::MAX,
            ..Chunk::default()
        },
    ] {
        assert!(DpsxWorld::parse(&c.build()).is_err());
    }
}

#[test]
fn an_odd_light_grid_and_a_chunk_without_it() {
    let odd = Chunk {
        width: 3,
        ..Chunk::default()
    };
    assert!(matches!(
        DpsxWorld::parse(&odd.build()),
        Err(WorldError::Unsupported(_))
    ));
    let none = Chunk {
        grid_marker: false,
        ..Chunk::default()
    };
    assert_eq!(DpsxWorld::parse(&none.build()).unwrap().light_grid, None);
}
