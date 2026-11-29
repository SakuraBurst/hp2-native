//! Hand-built chunks: boundaries of the TPSX/DPSX readers (truncation, counts, offsets, indices,
//! overflow) and the sensitivity of the static pass to a vertex and to a texture index.

use hp2_potter_static_world::dpsx::DpsxWorld;
use hp2_potter_static_world::draw::{self, Item, Matrix, PassGlobals, Screen};
use hp2_potter_static_world::tpsx::{self, TextureRecord};
use hp2_potter_static_world::{Executable, WorldError};

fn w32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}
fn w16(v: &mut Vec<u8>, x: u16) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// A minimal DPSX: flags 0x8000, no list-1 models, no 0x30 records, no word lists, one mesh of
/// four vertices and one quad face (texture 0), one world element on a 1 x 1 grid, one color set.
struct Dpsx {
    vertices: Vec<[i16; 3]>,
    face: [u32; 3],
    element_mesh: u32,
    cell_node: i32,
    count_override: Option<u32>,
}

impl Default for Dpsx {
    fn default() -> Self {
        Self {
            vertices: vec![
                [-100, 0, -100],
                [100, 0, -100],
                [-100, 0, 100],
                [100, 0, 100],
            ],
            face: [0x0001_0000, 0x0003_0002, 0x0800_0000],
            element_mesh: 0,
            cell_node: 0,
            count_override: None,
        }
    }
}

impl Dpsx {
    fn build(&self) -> Vec<u8> {
        let mut v = Vec::new();
        w32(&mut v, 0x8000); // flags
        w32(&mut v, 0); // word -> [0x7E000]
        v.extend(std::iter::repeat_n(0u8, 0x800));
        w32(&mut v, 0); // model list 1
        w32(&mut v, 0); // 0x30 records
        w32(&mut v, 0); // word lists
        w32(&mut v, 1); // model list 2
        let mut hdr = vec![0u8; 0x68];
        hdr[0x48..0x4C].copy_from_slice(&(self.vertices.len() as u32).to_le_bytes());
        hdr[0x54..0x58].copy_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&hdr);
        for p in &self.vertices {
            for c in p {
                w16(&mut v, *c as u16);
            }
            w16(&mut v, 0);
        }
        for w in self.face {
            w32(&mut v, w);
        }
        w32(&mut v, 1); // world present
        w32(&mut v, 0); // word table count
        let mut world = vec![0u8; 0x98];
        let count = self.count_override.unwrap_or(1);
        world[0..4].copy_from_slice(&count.to_le_bytes());
        world[0x0C..0x10].copy_from_slice(&1u32.to_le_bytes()); // cells
        world[0x10..0x14].copy_from_slice(&1u32.to_le_bytes()); // width
        world[0x14..0x18].copy_from_slice(&1u32.to_le_bytes()); // height
        v.extend_from_slice(&world);
        w32(&mut v, self.cell_node as u32); // cell 0 -> node 0
        w32(&mut v, 0); // node: element 0
        w32(&mut v, u32::MAX); // next = -1
        v.extend(std::iter::repeat_n(0u8, 8)); // [hdr]*8 (flags & 0x1000 clear)
        // No 0x00777666 marker: the walk only peeks at the next word (the element record).
        // element record: position (0, 0, 2000)
        let mut rec = vec![0u8; 24];
        rec[16..20].copy_from_slice(&2000i32.to_le_bytes());
        v.extend_from_slice(&rec);
        w32(&mut v, self.element_mesh); // mesh index table
        v.extend(std::iter::repeat_n(0u8, 64)); // [hdr]*64 (flags & 0x800000 clear)
        w32(&mut v, 0); // 0x7F3DC count
        w32(&mut v, 1); // color table: one set for element 0
        for k in 0..self.vertices.len() {
            w32(&mut v, 0x0080_8080 + k as u32);
        }
        v
    }
}

fn camera() -> Matrix {
    Matrix {
        m: [4096, 0, 0, 0, 4096, 0, 0, 0, 4096],
        t: [0, 0, 0],
    }
}
const SCREEN: Screen = Screen {
    ofx: 256 << 16,
    ofy: 120 << 16,
    h: 256,
    dqa: 0,
    dqb: 0,
};
const GLOBALS: PassGlobals = PassGlobals {
    near: 16,
    far: 0x8000,
    lod_distance_sq: u32::MAX,
    color_set_global: 0,
};
fn records() -> Vec<TextureRecord> {
    vec![
        TextureRecord {
            words: [0x1020_0000, 0x0028_000F, 0x0F0F_0F00],
        },
        TextureRecord {
            words: [0x1020_1111, 0x0028_2222, 0x4444_3333],
        },
    ]
}

fn render(d: &Dpsx) -> Result<Vec<draw::Packet>, WorldError> {
    let world = DpsxWorld::parse(&d.build())?;
    let b = [[4096, 0, 0, 0, 4096, 0, 0, 0, 4096]; 4];
    let m = draw::element_matrices(&camera(), &b);
    let item = Item::new(&camera(), &m, &world.elements[0])?;
    let out = draw::draw_items(&world, &records(), &[item], [0, 0], &SCREEN, &GLOBALS)?;
    Ok(out.into_iter().flat_map(|o| o.packets).collect())
}

#[test]
fn the_minimal_world_decodes_and_draws_one_quad() {
    let d = Dpsx::default();
    let world = DpsxWorld::parse(&d.build()).unwrap();
    assert_eq!(world.meshes.len(), 1);
    assert_eq!(world.elements.len(), 1);
    assert_eq!(world.grid.cells, vec![vec![0]]);
    assert_eq!(world.elements[0].position(), [0, 0, 2000]);
    let packets = render(&d).unwrap();
    assert_eq!(packets.len(), 1);
    assert_eq!(packets[0].words[0] >> 24, 12);
    assert_eq!(packets[0].gp0()[0] >> 24, 0x3C);
}

#[test]
fn color_overrides_are_scoped_to_one_face_pass() {
    let world = DpsxWorld::parse(&Dpsx::default().build()).unwrap();
    let b = [[4096, 0, 0, 0, 4096, 0, 0, 0, 4096]; 4];
    let matrices = draw::element_matrices(&camera(), &b);
    let item = Item::new(&camera(), &matrices, &world.elements[0]).unwrap();
    let original =
        draw::draw_items(&world, &records(), &[item], [0, 0], &SCREEN, &GLOBALS).unwrap();
    let colors = world.elements[0].colors.as_ref().unwrap();
    let offset = u32::try_from(colors.range.start).unwrap();
    let replacement = 0x0011_2233;
    let overrides = std::collections::BTreeMap::from([(offset, replacement)]);
    let changed = draw::draw_items_with_color_overrides(
        &world,
        &records(),
        &[item],
        [0, 0],
        &SCREEN,
        &GLOBALS,
        &overrides,
    )
    .unwrap();
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].packets.len(), 1);
    assert_eq!(changed[0].packets[0].words[1], 0x3C11_2233);
    assert_ne!(changed[0].packets[0].words, original[0].packets[0].words);
    assert_eq!(colors.words[0], 0x0080_8080);
    let repeated =
        draw::draw_items(&world, &records(), &[item], [0, 0], &SCREEN, &GLOBALS).unwrap();
    assert_eq!(repeated, original);
    let unaligned = std::collections::BTreeMap::from([(offset + 1, replacement)]);
    assert!(matches!(
        draw::draw_items_with_color_overrides(
            &world,
            &records(),
            &[item],
            [0, 0],
            &SCREEN,
            &GLOBALS,
            &unaligned,
        ),
        Err(WorldError::Range("unaligned color override"))
    ));
}

#[test]
fn every_truncation_of_the_chunk_is_an_error_not_a_panic() {
    let bytes = Dpsx::default().build();
    for len in 0..bytes.len() {
        let r = DpsxWorld::parse(&bytes[..len]);
        assert!(r.is_err(), "length {len} decoded");
    }
}

#[test]
fn bad_counts_offsets_and_indices_are_errors() {
    let d = Dpsx {
        count_override: Some(u32::MAX),
        ..Dpsx::default()
    };
    assert!(
        DpsxWorld::parse(&d.build()).is_err(),
        "element count beyond the chunk"
    );
    let d = Dpsx {
        cell_node: 0x7FFF_FFF0,
        ..Dpsx::default()
    };
    assert!(
        DpsxWorld::parse(&d.build()).is_err(),
        "cell node offset beyond the chunk"
    );
    let d = Dpsx {
        element_mesh: 5,
        ..Dpsx::default()
    };
    assert!(
        matches!(DpsxWorld::parse(&d.build()), Err(WorldError::Range(_))),
        "mesh index"
    );
    let d = Dpsx {
        face: [0x0001_0000, 0x0009_0002, 0x0800_0000],
        ..Dpsx::default()
    };
    assert!(
        matches!(render(&d), Err(WorldError::Range(_))),
        "vertex index beyond the mesh"
    );
    let d = Dpsx {
        face: [0x0001_0000, 0x0003_0002, 0x0800_0007],
        ..Dpsx::default()
    };
    assert!(
        matches!(render(&d), Err(WorldError::Range(_))),
        "texture index beyond the records"
    );
    let d = Dpsx {
        vertices: vec![],
        face: [0, 0, 0],
        ..Dpsx::default()
    };
    assert!(render(&d).is_err(), "mesh without vertices");
}

#[test]
fn counts_are_checked_against_chunk_bytes_before_allocating() {
    let base = Dpsx::default().build();
    // List-2 count, vertex count, face count and the element's color-set count.
    for offset in [0x814, 0x818 + 0x48, 0x818 + 0x54, base.len() - 20] {
        let mut bytes = base.clone();
        bytes[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(DpsxWorld::parse(&bytes).is_err(), "count at {offset:#x}");
    }
    for pages in [0, 5, 1_000_000, usize::MAX] {
        assert!(tpsx::rle_decode(&[], pages).is_err());
        assert!(tpsx::rle_overshoot(&[], pages).is_err());
    }
}

#[test]
fn cell_nodes_stay_inside_their_own_table() {
    for offset in [1, 8] {
        let d = Dpsx {
            cell_node: offset,
            ..Dpsx::default()
        };
        assert!(matches!(
            DpsxWorld::parse(&d.build()),
            Err(WorldError::Range(_))
        ));
    }
}

#[test]
fn a_vertex_and_a_texture_index_change_the_packet() {
    let base = render(&Dpsx::default()).unwrap();
    let mut moved = Dpsx::default();
    moved.vertices[3] = [130, 0, 100];
    let after = render(&moved).unwrap();
    let diff: Vec<usize> = (0..base[0].words.len())
        .filter(|&k| base[0].words[k] != after[0].words[k])
        .collect();
    assert_eq!(diff, vec![11], "only the XY word of vertex 3 changes");
    let retextured = Dpsx {
        face: [0x0001_0000, 0x0003_0002, 0x0800_0001],
        ..Dpsx::default()
    };
    let after = render(&retextured).unwrap();
    let diff: Vec<usize> = (0..base[0].words.len())
        .filter(|&k| base[0].words[k] != after[0].words[k])
        .collect();
    assert_eq!(diff, vec![3, 6, 9, 12], "the four texture words change");
    assert_eq!(after[0].words[3], 0x1020_1111);
    assert_eq!(after[0].words[12], 0x4444);
}

#[test]
fn rle_runs_literals_truncation_and_the_unwritten_last_halfword() {
    // One page: a literal of 2, then runs of 0x7FFF and 0x7FFE: 2 + 0x7FFF + 0x7FFE = 0xFFFF = the
    // limit, so the last halfword is never written.
    let mut s = Vec::new();
    w16(&mut s, 2);
    w16(&mut s, 0x1111);
    w16(&mut s, 0x2222);
    w16(&mut s, (-0x7FFFi16) as u16);
    w16(&mut s, 0x3333);
    w16(&mut s, (-0x7FFEi16) as u16);
    w16(&mut s, 0x4444);
    let (out, used) = tpsx::rle_decode(&s, 1).unwrap();
    assert_eq!(used, s.len());
    assert_eq!(out[0], Some(0x1111));
    assert_eq!(out[1], Some(0x2222));
    assert_eq!(out[2], Some(0x3333));
    assert_eq!(out[0x8000], Some(0x3333));
    assert_eq!(out[0x8001], Some(0x4444));
    assert_eq!(out[0xFFFE], Some(0x4444));
    assert_eq!(out[0xFFFF], None, "the last halfword is not written");
    // Truncated streams are errors.
    for len in 0..s.len() {
        assert!(tpsx::rle_decode(&s[..len], 1).is_err(), "length {len}");
    }
    // A run crossing the end is cut at the uploaded pages and counted.
    let mut s = Vec::new();
    w16(&mut s, (-0x7FFFi16) as u16);
    w16(&mut s, 1);
    w16(&mut s, (-0x7FFFi16) as u16);
    w16(&mut s, 2);
    w16(&mut s, (-0x10i16) as u16);
    w16(&mut s, 3);
    assert_eq!(
        tpsx::rle_overshoot(&s, 1).unwrap(),
        0x7FFF * 2 + 0x10 - 0x10000
    );
    assert!(tpsx::rle_decode(&s, 0).is_err(), "zero pages");
}

#[test]
fn tpsx_page_count_and_truncation() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let exe = hp2_test_data::us_gam();
    let Ok(exe) = exe else {
        eprintln!("skipped: US.GAM not present");
        return;
    };
    let exe = Executable::parse(&exe).unwrap();
    let build = |pages: u32, raw_len: usize| {
        let mut v = Vec::new();
        w32(&mut v, 0); // flags: no skipped blocks, raw pages
        w32(&mut v, 1); // one record
        w32(&mut v, pages);
        for x in [0x1020_0000u32, 0x0028_000F, 0x0F0F_0F00] {
            w32(&mut v, x);
        }
        w32(&mut v, 0);
        w32(&mut v, 0);
        v.extend(std::iter::repeat_n(0x5Au8, raw_len));
        v
    };
    let ok = tpsx::TexturePages::parse(&build(1, 0x20000), &exe).unwrap();
    assert_eq!(ok.pages.len(), 1);
    assert_eq!((ok.pages[0].rect.x, ok.pages[0].rect.y), (512, 0));
    assert!(ok.pages[0].words.iter().all(|w| *w == Some(0x5A5A)));
    assert!(
        tpsx::TexturePages::parse(&build(1, 0x1FFFF), &exe).is_err(),
        "short raw page"
    );
    assert!(matches!(
        tpsx::TexturePages::parse(&build(5, 5 * 0x20000), &exe),
        Err(WorldError::Unsupported(_))
    ));
    assert!(tpsx::TexturePages::parse(&build(0, 0), &exe).is_err());
    let b = build(1, 0x20000);
    for len in [0, 3, 8, 11, 20, 23, 27] {
        assert!(
            tpsx::TexturePages::parse(&b[..len], &exe).is_err(),
            "length {len}"
        );
    }
}
