use hp2_potter_actors::{ActorError, engine_globals::Globals, startup_gpu_upload::*};
#[derive(Debug, PartialEq, Eq)]
enum E {
    Read(u32, u32, u8),
    Write(u32, u32, u8, u32),
    Start(u32),
    Poll(u32),
}
struct Fixture {
    g: Globals,
    e: Vec<E>,
    ready: bool,
    poll: u32,
    fail: Option<u32>,
}
impl Fixture {
    fn new(w: u16, h: u16) -> Self {
        let mut g = Globals::new();
        for (a, v) in [
            (0x74B84, 0x1F801810),
            (0x74B88, 0x1F801814),
            (0x74B8C, 0x1F8010A0),
            (0x74B90, 0x1F8010A4),
            (0x74B94, 0x1F8010A8),
            (0x74A84, 0x02000400),
            (0x110000, 0x00030002),
            (0x110004, u32::from(w) | (u32::from(h) << 16)),
        ] {
            g.insert(a, v);
        }
        for i in 0..16u32 {
            g.insert(0x120000 + i * 4, 0x1000 + i);
        }
        Self {
            g,
            e: Vec::new(),
            ready: true,
            poll: 0,
            fail: None,
        }
    }
}
impl Owner for Fixture {
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.e.push(E::Read(p, a, 2));
        self.g.read(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.e.push(E::Read(p, a, 4));
        if a == 0x1F801814 {
            return Ok(if self.ready { 0x04000000 } else { 0 });
        }
        self.g.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if self.fail == Some(p) {
            return Err(ActorError::Range("injected".into()));
        }
        self.g.write(p, a, w, v)?;
        self.e.push(E::Write(p, a, w, v));
        Ok(())
    }
    fn sync_start(&mut self, p: u32) -> Result<(), ActorError> {
        self.e.push(E::Start(p));
        Ok(())
    }
    fn sync_poll(&mut self, p: u32) -> Result<u32, ActorError> {
        self.e.push(E::Poll(p));
        self.ready = true;
        Ok(self.poll)
    }
}
#[test]
fn pio_remainder_precedes_sixteen_word_blocks_and_uses_advanced_source() {
    let mut f = Fixture::new(16, 3);
    assert_eq!(execute_5fba0(&mut f, 0x110000, 0x120000).unwrap(), 0);
    let writes: Vec<_> =
        f.e.iter()
            .filter_map(|e| match e {
                E::Write(p, a, _, v) if *a >= 0x1F800000 => Some((*p, *a, *v)),
                _ => None,
            })
            .collect();
    assert_eq!(
        &writes[..5],
        &[
            (0x5FCE8, 0x1F801814, 0x04000000),
            (0x5FCF8, 0x1F801810, 0x01000000),
            (0x5FD10, 0x1F801810, 0xA0000000),
            (0x5FD24, 0x1F801810, 0x00030002),
            (0x5FD38, 0x1F801810, 0x00030010)
        ]
    );
    for (i, v) in writes[5..13].iter().enumerate() {
        assert_eq!(*v, (0x5FD64, 0x1F801810, 0x1000 + i as u32));
    }
    assert_eq!(
        &writes[13..],
        &[
            (0x5FD7C, 0x1F801814, 0x04000002),
            (0x5FD8C, 0x1F8010A0, 0x120020),
            (0x5FDA0, 0x1F8010A4, 0x10010),
            (0x5FDB0, 0x1F8010A8, 0x1000201)
        ]
    );
}
#[test]
fn signed_clamps_write_width_before_height_and_skip_negative_max_reads() {
    for (w, h) in [(0xFFFF, 3), (16, 0xFFFF), (0, 8)] {
        let mut f = Fixture::new(w, h);
        assert_eq!(execute_5fba0(&mut f, 0x110000, 0x120000).unwrap(), u32::MAX);
        let writes: Vec<_> = f.e.iter().filter(|e| matches!(e, E::Write(..))).collect();
        assert_eq!(writes.len(), 2);
        assert!(matches!(writes[0], E::Write(0x5FC14, 0x110004, 2, _)));
        assert!(matches!(writes[1], E::Write(0x5FC54, 0x110006, 2, _)));
        if w == 0xFFFF {
            assert!(!f.e.contains(&E::Read(0x5FBE4, 0x74A84, 2)));
        }
        if h == 0xFFFF {
            assert!(!f.e.contains(&E::Read(0x5FC20, 0x74A86, 2)));
        }
    }
    let mut f = Fixture::new(100, 100);
    f.g.insert(0x74A84, 0x00030010);
    execute_5fba0(&mut f, 0x110000, 0x120000).unwrap();
    assert_eq!(f.g.read(0, 0x110004, 4).unwrap(), 0x00030010);
}
#[test]
fn odd_small_upload_is_pio_only_and_ready_timeout_retains_clamps() {
    let mut f = Fixture::new(3, 1);
    f.ready = false;
    execute_5fba0(&mut f, 0x110000, 0x120000).unwrap();
    assert_eq!(
        f.e.iter()
            .filter(|e| matches!(e, E::Write(0x5FD64, _, _, _)))
            .count(),
        2
    );
    assert!(f.e.contains(&E::Poll(0x5FCAC)));
    assert!(!f.e.iter().any(|e| matches!(e, E::Write(0x5FDB0, _, _, _))));
    let mut f = Fixture::new(3, 1);
    f.ready = false;
    f.poll = 1;
    assert_eq!(execute_5fba0(&mut f, 0x110000, 0x120000).unwrap(), u32::MAX);
    assert!(
        !f.e.iter()
            .any(|e| matches!(e,E::Write(_,a,_,_)if *a>=0x1F800000))
    );
}
#[test]
fn device_write_failure_retains_pio_prefix_without_dma_suffix() {
    let mut f = Fixture::new(16, 3);
    f.fail = Some(0x5FD64);
    assert!(execute_5fba0(&mut f, 0x110000, 0x120000).is_err());
    assert!(f.e.contains(&E::Write(0x5FD38, 0x1F801810, 4, 0x00030010)));
    assert!(
        !f.e.iter()
            .any(|e| matches!(e, E::Write(0x5FD64 | 0x5FDB0, _, _, _)))
    );
    let mut f = Fixture::new(16, 3);
    f.g.insert(0x74B84, 0xDEADBEEF);
    assert!(execute_5fba0(&mut f, 0x110000, 0x120000).is_err());
    assert!(f.e.contains(&E::Write(0x5FCE8, 0x1F801814, 4, 0x04000000)));
}

impl WrapperOwner for Fixture {
    fn read8(&mut self, pc: u32, a: u32) -> Result<u8, ActorError> {
        self.e.push(E::Read(pc, a, 1));
        self.g.read(pc, a, 1).map(|v| v as u8)
    }
    fn report(&mut self, pc: u32, format: u32, args: &[u32]) -> Result<(), ActorError> {
        self.e.push(E::Write(pc, format, args.len() as u8, args[0]));
        if self.fail == Some(pc) {
            return Err(ActorError::Range("diagnostic".into()));
        }
        Ok(())
    }
    fn queue_image(&mut self, pc: u32, rect: Rectangle, pixels: u32) -> Result<u32, ActorError> {
        assert_eq!(pc, 0x5E8CC);
        execute_rectangle_5fba0(self, &mut { rect }, pixels)
    }
}
fn wrapper(w: u16, h: u16) -> Fixture {
    let mut f = Fixture::new(w, h);
    f.g.write(0, 0x74A82, 1, 0).unwrap();
    f.g.insert(0x74A78, 0x74A38);
    f.g.insert(0x74A58, 0x5FBA0);
    f.g.insert(0x74A40, 0x60154);
    f.g.insert(0x74A7C, 0x60D9C);
    f
}
#[test]
fn typed_local_rectangle_clamps_without_invented_guest_memory() {
    let mut f = wrapper(3, 1);
    f.g.remove(&0x110000);
    f.g.remove(&0x110004);
    assert_eq!(
        execute_load_image_5e888(&mut f, Rectangle::Local([2, 3, 3, 1]), 0x120000).unwrap(),
        0
    );
    assert!(f.e.contains(&E::Write(0x5FD24, 0x1F801810, 4, 0x00030002)));
    assert!(f.e.contains(&E::Write(0x5FD38, 0x1F801810, 4, 0x00010003)));
    assert_eq!(f.g.bytes(0x110000), [None; 4]);
}
#[test]
fn diagnostic_short_circuit_signed_operands_and_dispatch_failure_preserve_prefix() {
    let mut f = wrapper(1025, 1);
    f.g.write(0, 0x74A82, 1, 1).unwrap();
    f.fail = Some(0x5E720);
    assert!(execute_load_image_5e888(&mut f, Rectangle::Memory(0x110000), 0x120000).is_err());
    assert_eq!(
        &f.e[..4],
        &[
            E::Read(0x5E65C, 0x74A82, 1),
            E::Read(0x5E680, 0x110004, 2),
            E::Read(0x5E684, 0x74A84, 2),
            E::Read(0x5E718, 0x74A7C, 4)
        ]
    );
    assert!(!f.e.iter().any(|e| matches!(e, E::Start(_))));
    let mut f = wrapper(3, 1);
    f.g.write(0, 0x74A82, 1, 2).unwrap();
    f.g.insert(0x74A40, 0xDEADBEEF);
    assert!(
        execute_load_image_5e888(&mut f, Rectangle::Local([0xFFFF, 0x8000, 3, 1]), 0x120000)
            .is_err()
    );
    assert!(f.e.contains(&E::Write(0x5E748, 0x7BCE4, 4, u32::MAX)));
    assert_eq!(f.e.last(), Some(&E::Read(0x5E8C4, 0x74A40, 4)));
    assert!(!f.e.iter().any(|e| matches!(e, E::Start(_))));
}

#[test]
fn caller_local_palette_uses_only_actual_eight_pio_words_and_no_guest_source() {
    let mut f = Fixture::new(16, 1);
    let palette = [0, 0, 0, 0, 0, 0, 0, 0xFFFF0000];
    assert_eq!(
        execute_source_5fba0(
            &mut f,
            &mut Rectangle::Local([960, 321, 16, 1]),
            PixelSource::Local(&palette)
        )
        .unwrap(),
        0
    );
    assert!(!f.e.iter().any(|e| matches!(e, E::Read(0x5FD4C, ..))));
    assert!(!f.e.iter().any(|e| matches!(e, E::Write(0x5FD8C, ..))));
    let pio: Vec<_> =
        f.e.iter()
            .filter_map(|e| match e {
                E::Write(0x5FD64, _, _, v) => Some(*v),
                _ => None,
            })
            .collect();
    assert_eq!(pio, palette);
}
#[test]
fn truncated_local_payload_and_unowned_local_dma_preserve_exact_completed_prefix() {
    let mut f = Fixture::new(16, 1);
    assert!(
        execute_source_5fba0(
            &mut f,
            &mut Rectangle::Local([960, 321, 16, 1]),
            PixelSource::Local(&[1, 2, 3])
        )
        .is_err()
    );
    assert_eq!(
        f.e.iter()
            .filter(|e| matches!(e, E::Write(0x5FD64, ..)))
            .count(),
        3
    );
    assert!(!f.e.iter().any(|e| matches!(e, E::Write(0x5FD8C, ..))));
    let mut f = Fixture::new(16, 2);
    assert!(
        execute_source_5fba0(
            &mut f,
            &mut Rectangle::Local([960, 321, 16, 2]),
            PixelSource::Local(&[0; 16])
        )
        .is_err()
    );
    assert!(f.e.contains(&E::Write(0x5FD7C, 0x1F801814, 4, 0x04000002)));
    assert!(!f.e.iter().any(|e| matches!(
        e,
        E::Write(0x5FD8C, ..) | E::Write(0x5FDA0, ..) | E::Write(0x5FDB0, ..)
    )));
}
