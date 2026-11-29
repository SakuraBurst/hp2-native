use hp2_potter_actors::{ActorError, startup_gpu_dma2::*};
use hp2_psx_gpu_subset::{Device, DitherSetting, Provenance, Vram};
use std::collections::BTreeMap;
struct Ram(BTreeMap<u32, u32>);
impl MemoryOwner for Ram {
    fn read_word(&mut self, a: u32) -> Result<u32, MemoryError> {
        self.0.get(&a).copied().ok_or(MemoryError::Unknown)
    }
}
struct Sink(Device);
impl CommandSink for Sink {
    fn write_gp0(&mut self, w: u32) -> Result<(), ActorError> {
        self.0
            .write_data(w)
            .map_err(|e| ActorError::Range(e.to_string()))
    }
    fn block_request_low(&self) -> Result<bool, ActorError> {
        self.0
            .status_bits(0x10000000)
            .map(|v| v == 0)
            .map_err(|e| ActorError::Range(e.to_string()))
    }
}
fn sink() -> Sink {
    let mut d = Device::new(Vram::new(), DitherSetting::GameDependent);
    d.write_control(0).unwrap();
    d.write_control(0x04000002).unwrap();
    Sink(d)
}
fn upload_sink() -> Sink {
    let mut s = sink();
    for w in [0xA0000000, 0x00030002, 0x00040010] {
        s.0.write_data(w).unwrap();
    }
    s
}
fn memory() -> Ram {
    Ram((0..32u32)
        .map(|i| (0x120000 + i * 4, 0x10011000 + i * 0x20002))
        .collect())
}
fn arm(
    c: &mut Channel,
    m: &mut Ram,
    s: &mut Sink,
    bcr: u32,
    base: u32,
    events: &mut Vec<Event>,
) -> Result<(), Error> {
    for (a, v) in [(MADR, base), (BCR, bcr), (CHCR, BLOCK_CHCR)] {
        c.write_word(a, v, DPCR_ENABLE, m, s, &mut |e| events.push(e))?;
    }
    Ok(())
}
#[test]
fn actual_block_upload_uses_one_receiver_and_wrapper_register_suffix() {
    let mut c = Channel::new();
    let mut m = memory();
    let mut s = upload_sink();
    let mut e = Vec::new();
    arm(&mut c, &mut m, &mut s, 0x20010, 0x120000, &mut e).unwrap();
    assert_eq!(c.read_word(MADR), Ok(0x120080));
    assert_eq!(c.read_word(BCR), Ok(16));
    assert_eq!(c.completion_delay(), Some(14));
    assert_eq!(s.0.stream().unwrap().completed_commands(), 1);
    for i in 0..64u16 {
        assert_eq!(
            s.0.stream()
                .unwrap()
                .gpu()
                .vram()
                .word(u32::from(2 + i % 16), u32::from(3 + i / 16)),
            Some(0x1000 + i)
        );
    }
    let armed = e
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Armed {
                    delay: 14,
                    consumed_words: 32,
                    ..
                }
            )
        })
        .unwrap();
    assert_eq!(
        e[armed + 1],
        Event::RegisterWrite {
            address: MADR,
            value: 0x120080
        }
    );
    assert_eq!(
        e[armed + 2],
        Event::RegisterWrite {
            address: BCR,
            value: 16
        }
    );
    assert!(c.advance_cycles(13, &mut |_| {}).is_none());
    assert!(c.advance_cycles(1, &mut |_| {}).is_some());
    assert!(c.advance_cycles(100, &mut |_| {}).is_none());
    assert_eq!(c.read_word(CHCR), Ok(0x201));
}
#[test]
fn block_boundary_inside_polygon_stalls_without_irq_or_implicit_retry() {
    let mut c = Channel::new();
    let mut m = Ram(BTreeMap::from([
        (0x120000, 0x280000FF),
        (0x120004, 0x20002),
        (0x120008, 0x20004),
    ]));
    let mut s = sink();
    let mut e = Vec::new();
    arm(&mut c, &mut m, &mut s, 0x30001, 0x120000, &mut e).unwrap();
    assert_eq!(c.read_word(CHCR), Ok(BLOCK_CHCR));
    assert_eq!(c.read_word(MADR), Ok(0x120004));
    assert_eq!(c.read_word(BCR), Ok(0x20001));
    assert_eq!(c.completion_delay(), None);
    assert!(c.advance_cycles(u32::MAX, &mut |_| {}).is_none());
    assert!(e.contains(&Event::Blocked {
        words: 1,
        madr: 0x120004,
        bcr: 0x20001
    }));
    assert!(!e.iter().any(|e| matches!(e, Event::Armed { .. })));
    for w in [0x00020002, 0x00020004, 0x00040002, 0x00040004] {
        s.0.write_data(w).unwrap();
    }
    assert!(c.advance_cycles(100, &mut |_| {}).is_none());
    assert_eq!(c.read_word(CHCR), Ok(BLOCK_CHCR));
}
#[test]
fn payload_memory_failure_retains_upload_prefix_and_is_terminal() {
    let mut c = Channel::new();
    let mut m = memory();
    m.0.remove(&0x12001C);
    let mut s = upload_sink();
    let mut e = Vec::new();
    let error = arm(&mut c, &mut m, &mut s, 0x20010, 0x120000, &mut e).unwrap_err();
    assert!(matches!(
        error,
        Error::Memory {
            phase: Phase::Execution,
            address: 0x12001C,
            progress: Progress {
                execution_reads: 7,
                gp0_words: 7,
                ..
            },
            ..
        }
    ));
    assert_eq!(
        s.0.stream().unwrap().pending_image_pixels().unwrap().len(),
        14
    );
    assert_eq!(
        s.0.stream().unwrap().gpu().vram().provenance(2, 3),
        Some(Provenance::Unwritten)
    );
    assert!(c.is_terminal());
    assert_eq!(c.completion_delay(), None);
    assert_eq!(
        c.write_word(CHCR, 0, DPCR_ENABLE, &mut m, &mut s, &mut |_| {}),
        Err(Error::Terminal)
    );
}
#[test]
fn upload_can_span_two_completed_dma_jobs_without_copying_or_resetting_gpu() {
    let mut c = Channel::new();
    let mut m = memory();
    let mut s = upload_sink();
    let mut e = Vec::new();
    arm(&mut c, &mut m, &mut s, 0x10010, 0x120000, &mut e).unwrap();
    assert_eq!(
        s.0.stream().unwrap().pending_image_pixels().unwrap().len(),
        32
    );
    assert_eq!(s.0.stream().unwrap().completed_commands(), 0);
    c.advance_cycles(7, &mut |_| {}).unwrap();
    arm(&mut c, &mut m, &mut s, 0x10010, 0x120040, &mut e).unwrap();
    assert_eq!(s.0.stream().unwrap().completed_commands(), 1);
    assert_eq!(s.0.stream().unwrap().gpu().vram().word(17, 6), Some(0x103F));
}
#[test]
fn unsupported_zero_dimensions_and_gpu_failure_keep_actual_register_prefix() {
    for bcr in [0, 16, 0x10000] {
        let mut c = Channel::new();
        let mut m = memory();
        let mut s = sink();
        let mut e = Vec::new();
        assert_eq!(
            arm(&mut c, &mut m, &mut s, bcr, 0x120000, &mut e),
            Err(Error::UnsupportedBlockCount(bcr))
        );
        assert_eq!(e.len(), 3);
        assert_eq!(c.read_word(CHCR), Ok(BLOCK_CHCR));
        assert!(c.is_terminal());
    }
    let mut c = Channel::new();
    let mut m = Ram(BTreeMap::from([
        (0x120000, 0xE1000200),
        (0x120004, 0xFF000000),
    ]));
    let mut s = sink();
    let mut e = Vec::new();
    assert!(matches!(
        arm(&mut c, &mut m, &mut s, 0x10010, 0x120000, &mut e),
        Err(Error::Command {
            progress: Progress {
                gp0_words: 1,
                execution_reads: 2,
                ..
            },
            ..
        })
    ));
    assert_eq!(s.0.stream().unwrap().gpu().status_tpage_bits(), 0x200);
    assert_eq!(c.completion_delay(), None);
    assert!(c.is_terminal());
}
