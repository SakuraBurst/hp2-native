//! Hand-built chunks for the pointer words of the DPSX walk: one `0x30` record and the world-tail
//! records, their values, truncation and oversized counts.

use hp2_potter_static_world::WorldError;
use hp2_potter_static_world::dpsx::DpsxWorld;

fn w32(v: &mut Vec<u8>, x: u32) {
    v.extend_from_slice(&x.to_le_bytes());
}

/// One `0x30` record: event count, frames, `+0xC` word, `+0x10`, `+0x18`, `+0x20`.
#[derive(Clone, Copy)]
struct Record {
    events: u32,
    frames: u32,
    w0c: u32,
    c10: u32,
    c18: u32,
    c20: u32,
}

/// A minimal world (as in `synthetic.rs`) plus one optional `0x30` record and world-tail records.
#[derive(Clone)]
struct Chunk {
    record: Option<Record>,
    /// `+0x24` words of the `0x54`-byte records.
    h18: Vec<u32>,
    /// `+0` words of the `0x24`-byte records.
    c20: Vec<u32>,
    /// `(+0x18, +0x34, +0x20)` of the 64-byte records.
    h4: Vec<(u32, u32, u32)>,
    /// Overrides of the `0x30` record count.
    record_count: Option<u32>,
}

/// Offsets the builder reports.
struct Layout {
    record: usize,
    header: usize,
    t1c: usize,
    t24: usize,
    t30: usize,
}

impl Chunk {
    fn new() -> Self {
        Chunk {
            record: None,
            h18: Vec::new(),
            c20: Vec::new(),
            h4: Vec::new(),
            record_count: None,
        }
    }

    fn build(&self) -> (Vec<u8>, Layout) {
        let mut v = Vec::new();
        w32(&mut v, 0x8000);
        w32(&mut v, 0);
        v.extend(std::iter::repeat_n(0u8, 0x800));
        w32(&mut v, 0); // model list 1
        w32(
            &mut v,
            self.record_count
                .unwrap_or(u32::from(self.record.is_some())),
        );
        let record = v.len();
        if let Some(r) = self.record {
            let mut h = vec![0u8; 0x30];
            for (o, x) in [
                (0, r.events),
                (8, r.frames),
                (0xC, r.w0c),
                (0x10, r.c10),
                (0x18, r.c18),
                (0x20, r.c20),
            ] {
                h[o..o + 4].copy_from_slice(&x.to_le_bytes());
            }
            v.extend_from_slice(&h);
            let mut n = 4 * r.events as usize;
            if r.w0c != 1 {
                n += 8 * r.frames as usize;
            }
            if r.c10 != 0 {
                n += 4 * r.frames as usize;
            }
            n += 4 * r.frames as usize;
            if r.c20 != 0 {
                n += 4 * r.c20 as usize;
            }
            for i in 0..r.frames as usize {
                if r.c10 != 0 {
                    let c = r.c10 as usize;
                    n += if i == 0 {
                        8 * c
                    } else if c & 1 != 0 {
                        2 * (c + 1)
                    } else {
                        2 * c
                    };
                }
                if r.c20 == 0 {
                    n += 24 * r.c18 as usize;
                }
            }
            if r.c20 != 0 {
                n += 16 * (r.c20 * r.c18) as usize;
            }
            v.extend(std::iter::repeat_n(0u8, n));
        }
        w32(&mut v, 0); // word lists
        w32(&mut v, 1); // model list 2
        let mut hdr = vec![0u8; 0x68];
        hdr[0x48..0x4C].copy_from_slice(&4u32.to_le_bytes());
        hdr[0x54..0x58].copy_from_slice(&1u32.to_le_bytes());
        v.extend_from_slice(&hdr);
        v.extend(std::iter::repeat_n(0u8, 32)); // four vertices
        for w in [0x0001_0000u32, 0x0003_0002, 0x0800_0000] {
            w32(&mut v, w);
        }
        w32(&mut v, 1); // world present
        w32(&mut v, 0); // word table count
        let header = v.len();
        let mut world = vec![0u8; 0x98];
        world[0..4].copy_from_slice(&1u32.to_le_bytes());
        world[4..6].copy_from_slice(&(self.h4.len() as u16).to_le_bytes());
        world[0x0C..0x10].copy_from_slice(&1u32.to_le_bytes());
        world[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
        world[0x14..0x18].copy_from_slice(&1u32.to_le_bytes());
        world[0x18..0x1A].copy_from_slice(&(self.h18.len() as u16).to_le_bytes());
        world[0x20..0x24].copy_from_slice(&(self.c20.len() as u32).to_le_bytes());
        v.extend_from_slice(&world);
        w32(&mut v, 0); // cell 0 -> node 0
        w32(&mut v, 0); // node: element 0
        w32(&mut v, u32::MAX); // next = -1
        v.extend(std::iter::repeat_n(0u8, 8));
        let mut rec = vec![0u8; 24];
        rec[16..20].copy_from_slice(&2000i32.to_le_bytes());
        v.extend_from_slice(&rec);
        w32(&mut v, 0); // mesh index
        let t1c = v.len();
        for &x in &self.h18 {
            let mut r = vec![0u8; 0x54];
            r[0x24..0x28].copy_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&r);
        }
        let t24 = v.len();
        for &x in &self.c20 {
            let mut r = vec![0u8; 0x24];
            r[0..4].copy_from_slice(&x.to_le_bytes());
            v.extend_from_slice(&r);
        }
        let t30 = v.len();
        for &(a, b, c) in &self.h4 {
            let mut r = vec![0u8; 0x40];
            r[0x18..0x1C].copy_from_slice(&a.to_le_bytes());
            r[0x34..0x38].copy_from_slice(&b.to_le_bytes());
            r[0x20..0x24].copy_from_slice(&c.to_le_bytes());
            v.extend_from_slice(&r);
        }
        v.extend(std::iter::repeat_n(0u8, 64)); // [hdr]*64
        w32(&mut v, 0); // 0x7F3DC count
        w32(&mut v, 1); // color table: one set
        for k in 0..4u32 {
            w32(&mut v, 0x0080_8080 + k);
        }
        (
            v,
            Layout {
                record,
                header,
                t1c,
                t24,
                t30,
            },
        )
    }
}

fn get(w: &DpsxWorld, at: usize) -> Option<Option<u32>> {
    w.relocations.get(&(at as u32)).copied()
}

#[test]
fn a_record_and_its_frame_tables() {
    let mut c = Chunk::new();
    c.record = Some(Record {
        events: 2,
        frames: 3,
        w0c: 0,
        c10: 3,
        c18: 2,
        c20: 0,
    });
    let (bytes, l) = c.build();
    let w = DpsxWorld::parse(&bytes).unwrap();
    let r = l.record;
    let events = r + 0x30;
    assert_eq!(get(&w, r + 4), Some(Some(events as u32)));
    let root = events + 8;
    assert_eq!(get(&w, r + 0xC), Some(Some(root as u32)));
    let t14 = root + 24;
    assert_eq!(get(&w, r + 0x14), Some(Some(t14 as u32)));
    let t1c = t14 + 12;
    assert_eq!(get(&w, r + 0x1C), Some(Some(t1c as u32)));
    // Frame blocks: c10 (3) * 8 for frame 0, (3 + 1) * 2 for odd c10 afterwards, c18 * 24 each.
    let mut s1 = t1c + 12;
    for i in 0..3usize {
        assert_eq!(
            get(&w, t14 + 4 * i),
            Some(Some(s1 as u32)),
            "+0x14 table {i}"
        );
        s1 += if i == 0 { 24 } else { 8 };
        assert_eq!(
            get(&w, t1c + 4 * i),
            Some(Some(s1 as u32)),
            "+0x1C table {i}"
        );
        s1 += 48;
    }
    assert_eq!(get(&w, r + 0x24), None);
}

#[test]
fn a_record_without_root_motion_and_with_the_0x20_table() {
    let mut c = Chunk::new();
    c.record = Some(Record {
        events: 0,
        frames: 2,
        w0c: 1,
        c10: 0,
        c18: 1,
        c20: 2,
    });
    let (bytes, l) = c.build();
    let w = DpsxWorld::parse(&bytes).unwrap();
    let r = l.record;
    assert_eq!(get(&w, r + 0xC), Some(None));
    assert_eq!(get(&w, r + 0x14), None);
    let t1c = r + 0x30;
    assert_eq!(get(&w, r + 0x1C), Some(Some(t1c as u32)));
    let t24 = t1c + 8;
    assert_eq!(get(&w, r + 0x24), Some(Some(t24 as u32)));
    assert_eq!(get(&w, r + 0x28), Some(None));
    assert_eq!(get(&w, r + 0x2C), Some(None));
    assert_eq!(get(&w, t1c), Some(None));
    assert_eq!(get(&w, t1c + 4), Some(None));
    let blocks = t24 + 8;
    assert_eq!(get(&w, t24), Some(Some(blocks as u32)));
    assert_eq!(get(&w, t24 + 4), Some(Some((blocks + 16) as u32)));
}

#[test]
fn world_tail_records_chain_and_last() {
    let mut c = Chunk::new();
    c.h18 = vec![0, 0x124];
    c.c20 = vec![1, 1, 0, 1, 0];
    c.h4 = vec![(0x40, 0, u32::MAX), (0x80, 36 * 3, 0), (0, u32::MAX, 4)];
    let (bytes, l) = c.build();
    let w = DpsxWorld::parse(&bytes).unwrap();
    assert_eq!(get(&w, l.t1c + 0x24), None, "a zero +0x24 is left alone");
    assert_eq!(get(&w, l.t1c + 0x54 + 0x24), Some(Some(0x124)));
    let rec = |k: usize| l.t24 + 36 * k;
    assert_eq!(get(&w, rec(0)), Some(Some(rec(1) as u32)));
    assert_eq!(get(&w, rec(1)), Some(Some(rec(2) as u32)));
    assert_eq!(get(&w, rec(2)), None);
    assert_eq!(get(&w, rec(3)), Some(Some(rec(4) as u32)));
    assert_eq!(get(&w, rec(0) + 4), None, "the first record keeps its +4");
    assert_eq!(get(&w, rec(1) + 4), Some(Some(rec(0) as u32)));
    assert_eq!(get(&w, rec(2) + 4), Some(Some(rec(1) as u32)));
    assert_eq!(
        get(&w, rec(3) + 4),
        None,
        "after an end of chain the previous is cleared"
    );
    assert_eq!(get(&w, rec(4) + 4), Some(Some(rec(3) as u32)));
    let r64 = |k: usize| l.t30 + 64 * k;
    assert_eq!(get(&w, r64(0) + 0x18), Some(Some(0x40)));
    assert_eq!(get(&w, r64(0) + 0x34), Some(Some(rec(0) as u32)));
    assert_eq!(get(&w, r64(0) + 0x20), Some(None));
    assert_eq!(
        get(&w, r64(0) + 0x38),
        Some(Some(rec(2) as u32)),
        "last of 0 -> 1 -> 2"
    );
    assert_eq!(get(&w, r64(1) + 0x34), Some(Some(rec(3) as u32)));
    assert_eq!(get(&w, r64(1) + 0x38), Some(Some(rec(4) as u32)));
    let words = l.header; // the empty word table ends where the header starts
    assert_eq!(get(&w, r64(1) + 0x20), Some(Some(words as u32)));
    assert_eq!(get(&w, r64(2) + 0x34), Some(None));
    assert_eq!(
        get(&w, r64(2) + 0x38),
        None,
        "no chain: +0x38 is not written"
    );
    assert_eq!(get(&w, r64(2) + 0x20), Some(Some((words + 4) as u32)));
}

#[test]
fn a_chain_leaving_its_table_and_targets_outside_the_chunk() {
    let mut c = Chunk::new();
    c.c20 = vec![1];
    c.h4 = vec![(0, 0, u32::MAX)];
    let (bytes, _) = c.build();
    assert!(matches!(
        DpsxWorld::parse(&bytes),
        Err(WorldError::Unsupported(_))
    ));
    let mut c = Chunk::new();
    c.h4 = vec![(0x7FFF_FFF0, u32::MAX, u32::MAX)];
    let (bytes, _) = c.build();
    assert!(matches!(
        DpsxWorld::parse(&bytes),
        Err(WorldError::Range(_))
    ));
}

#[test]
fn truncations_and_oversized_counts_are_errors() {
    let mut c = Chunk::new();
    c.record = Some(Record {
        events: 1,
        frames: 2,
        w0c: 0,
        c10: 1,
        c18: 1,
        c20: 1,
    });
    c.h18 = vec![8];
    c.c20 = vec![1, 0];
    c.h4 = vec![(4, 0, 0)];
    let (bytes, l) = c.build();
    assert!(DpsxWorld::parse(&bytes).is_ok());
    for len in (0..bytes.len()).step_by(3) {
        assert!(
            DpsxWorld::parse(&bytes[..len]).is_err(),
            "truncated to {len}"
        );
    }
    // Counts that would describe gigabytes stop at the bounds check, before any loop or table.
    for (at, what) in [
        (l.record + 8, "frames"),
        (l.record, "events"),
        (l.record + 0x20, "0x20 count"),
        (l.header + 0x20, "0x24-byte record count"),
    ] {
        let mut b = bytes.clone();
        b[at..at + 4].copy_from_slice(&0x3FFF_FFFFu32.to_le_bytes());
        assert!(DpsxWorld::parse(&b).is_err(), "{what}");
    }
    let mut c = c.clone();
    c.record_count = Some(u32::MAX);
    assert!(DpsxWorld::parse(&c.build().0).is_err());
}
