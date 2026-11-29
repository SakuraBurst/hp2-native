//! Functional controller tests. Synthetic sectors exercise FIFO ownership, not original timing.
use hp2_potter_actors::sound_native_cd::{
    DmaDestination, DmaError, DmaEvent, DmaFault, DmaProgress,
};
use hp2_potter_actors::sound_native_cd::{Drive, Error, Event, Progress, SectorSource};
use hp2_potter_actors::sound_sdk_cd::Device;

const REG: u32 = 0x1F801800;
#[derive(Default)]
struct Source {
    reads: Vec<u32>,
    fail: bool,
    wrong_identity: bool,
}
fn sector(lba: u32) -> [u8; 2352] {
    let mut raw = [0; 2352];
    for (i, byte) in raw.iter_mut().enumerate() {
        *byte = (i as u8).wrapping_mul(37).wrapping_add(lba as u8);
    }
    let absolute = lba + 150;
    let bcd = |n: u32| ((n / 10) * 16 + n % 10) as u8;
    raw[12..16].copy_from_slice(&[
        bcd(absolute / 4500),
        bcd(absolute / 75 % 60),
        bcd(absolute % 75),
        2,
    ]);
    raw
}
impl SectorSource for Source {
    type Error = &'static str;
    fn sector_count(&self) -> u32 {
        100
    }
    fn read_raw_form1_sector(&mut self, lba: u32) -> Result<[u8; 2352], Self::Error> {
        self.reads.push(lba);
        if self.fail {
            return Err("injected checked read failure");
        }
        Ok(sector(lba + u32::from(self.wrong_identity)))
    }
}
type Cd = Drive<Source>;
fn write(cd: &mut Cd, offset: u32, value: u8) {
    cd.write8(0x1234, REG + offset, value).unwrap();
}
fn response(cd: &mut Cd) -> (u8, Vec<u8>) {
    write(cd, 0, 1);
    let cause = cd.read8(0, REG + 3).unwrap() & 7;
    let mut out = Vec::new();
    while cd.read8(0, REG).unwrap() & 0x20 != 0 {
        out.push(cd.read8(0, REG + 1).unwrap());
    }
    write(cd, 3, 7);
    (cause, out)
}
fn command(cd: &mut Cd, command: u8, args: &[u8]) -> (u8, Vec<u8>) {
    write(cd, 0, 0);
    for &arg in args {
        write(cd, 2, arg);
    }
    write(cd, 1, command);
    assert_eq!(cd.progress().unwrap(), Progress::Command);
    response(cd)
}
fn initialized() -> Cd {
    let mut cd = Cd::new(Source::default());
    assert_eq!(command(&mut cd, 10, &[]), (3, vec![2]));
    assert_eq!(cd.progress().unwrap(), Progress::Completion);
    assert_eq!(response(&mut cd), (2, vec![2]));
    cd
}
fn reading(mode: u8) -> Cd {
    let mut cd = initialized();
    assert_eq!(command(&mut cd, 14, &[mode]), (3, vec![2]));
    assert_eq!(command(&mut cd, 2, &[0, 2, 5]), (3, vec![2]));
    assert_eq!(command(&mut cd, 6, &[]), (3, vec![2]));
    assert_eq!(cd.status(), 2);
    assert_eq!(cd.progress().unwrap(), Progress::Seeking);
    assert_eq!(cd.status(), 0x42);
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    assert_eq!(response(&mut cd), (1, vec![0x22]));
    cd
}
#[test]
fn fresh_motor_and_actual_init_responses_are_not_reference_seeded() {
    let mut cd = Cd::new(Source::default());
    assert_eq!(command(&mut cd, 1, &[]), (3, vec![0]));
    assert_eq!(command(&mut cd, 10, &[]), (3, vec![2]));
    assert_eq!(cd.progress().unwrap(), Progress::Completion);
    assert!(cd.irq_pending());
    assert_eq!(cd.progress().unwrap(), Progress::ResponsePending);
    assert_eq!(response(&mut cd), (2, vec![2]));
    assert_eq!(command(&mut cd, 12, &[]), (3, vec![2]));
    assert_eq!(cd.progress().unwrap(), Progress::Idle);
    assert!(cd.source().reads.is_empty());
}
#[test]
fn numeric_irq_mask_and_ack_do_not_discard_unread_response_bytes() {
    let mut cd = Cd::new(Source::default());
    write(&mut cd, 0, 1);
    write(&mut cd, 2, 0x1C);
    write(&mut cd, 0, 0);
    write(&mut cd, 1, 1);
    cd.progress().unwrap();
    assert!(!cd.irq_pending());
    write(&mut cd, 0, 1);
    assert_eq!(cd.read8(0, REG + 3).unwrap(), 0xE3);
    write(&mut cd, 2, 0x1B);
    assert!(cd.irq_pending());
    write(&mut cd, 3, 7);
    assert!(!cd.irq_pending());
    assert_ne!(cd.read8(0, REG).unwrap() & 0x20, 0);
    assert_eq!(cd.read8(0, REG + 1).unwrap(), 0);
    assert_eq!(cd.read8(0, REG).unwrap() & 0x20, 0);
}
#[test]
fn two_sector_reads_share_one_fifo_cursor_and_keep_original_raw_header() {
    let mut cd = reading(0xA0);
    assert_eq!(cd.data_available(), 0);
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    let raw = sector(5);
    assert_eq!(cd.take_data(12).unwrap(), raw[12..24]);
    write(&mut cd, 3, 0x80);
    assert_eq!(cd.take_data(2048).unwrap(), raw[24..2072]);
    assert_eq!(cd.data_available(), 280);
    assert_eq!(cd.source().reads, vec![5]);
    assert_eq!(cd.generation(), 1);
    assert_eq!(
        cd.take_data(281),
        Err(Error::DataRange {
            requested: 281,
            available: 280
        })
    );
    assert_eq!(cd.data_available(), 280);
    let data: Vec<_> = cd
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Data { offset, bytes, .. } => Some((offset, bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(data, vec![(0, 12), (12, 2048)]);
}
#[test]
fn fully_draining_data_requires_another_bfrd_and_clear_resets_cursor() {
    let mut cd = reading(0x80);
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    assert_eq!(cd.take_data(2048).unwrap(), sector(5)[24..2072]);
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    response(&mut cd);
    assert_eq!(cd.data_available(), 0);
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    assert_eq!(cd.take_data(4).unwrap(), sector(6)[24..28]);
    write(&mut cd, 3, 0);
    write(&mut cd, 3, 0x80);
    assert_eq!(cd.take_data(4).unwrap(), sector(6)[24..28]);
}
#[test]
fn repeated_read_preserves_seek_and_flow_but_pause_resumes_previous_sector() {
    let mut cd = initialized();
    command(&mut cd, 2, &[0, 2, 5]);
    command(&mut cd, 6, &[]);
    assert_eq!(command(&mut cd, 6, &[]), (3, vec![2]));
    assert_eq!(cd.progress().unwrap(), Progress::Seeking);
    assert_eq!(command(&mut cd, 6, &[]), (3, vec![0x42]));
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    response(&mut cd);
    assert_eq!(command(&mut cd, 6, &[]), (3, vec![0x22]));
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    response(&mut cd);
    assert_eq!(cd.source().reads, vec![5, 6]);
    assert_eq!(command(&mut cd, 9, &[]), (3, vec![0x22]));
    assert_eq!(cd.progress().unwrap(), Progress::Completion);
    assert_eq!(response(&mut cd), (2, vec![2]));
    command(&mut cd, 6, &[]);
    assert_eq!(cd.progress().unwrap(), Progress::Seeking);
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    response(&mut cd);
    assert_eq!(cd.source().reads, vec![5, 6, 5]);
}
#[test]
fn setloc_during_active_seek_restarts_only_when_target_changes() {
    let mut cd = initialized();
    command(&mut cd, 2, &[0, 2, 5]);
    command(&mut cd, 6, &[]);
    cd.progress().unwrap();
    command(&mut cd, 2, &[0, 2, 6]);
    command(&mut cd, 6, &[]);
    assert_eq!(cd.progress().unwrap(), Progress::Seeking);
    assert_eq!(cd.progress().unwrap(), Progress::Sector);
    response(&mut cd);
    assert_eq!(cd.source().reads, vec![6]);
}
#[test]
fn seek_ack_precedes_phase_then_completion_and_init_keeps_data_layout() {
    let mut cd = initialized();
    command(&mut cd, 14, &[0xA0]);
    command(&mut cd, 10, &[]);
    cd.progress().unwrap();
    response(&mut cd);
    assert_eq!(cd.mode(), 0xA0);
    command(&mut cd, 2, &[0, 2, 5]);
    assert_eq!(command(&mut cd, 21, &[]), (3, vec![2]));
    assert_eq!(cd.status(), 2);
    assert_eq!(cd.progress().unwrap(), Progress::Seeking);
    assert_eq!(cd.progress().unwrap(), Progress::Completion);
    assert_eq!(response(&mut cd), (2, vec![2]));
    assert!(cd.source().reads.is_empty());
    command(&mut cd, 6, &[]);
    cd.progress().unwrap();
    cd.progress().unwrap();
    response(&mut cd);
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    assert_eq!(cd.data_available(), 2340);
    assert_eq!(cd.source().reads, vec![5]);
}
#[test]
fn malformed_parameters_and_outside_medium_are_actual_error_responses() {
    let mut cd = initialized();
    assert_eq!(command(&mut cd, 2, &[0, 2]), (5, vec![3, 0x20]));
    for args in [[0, 0x60, 0], [0, 2, 0x75], [0xFA, 2, 0]] {
        assert_eq!(command(&mut cd, 2, &args), (5, vec![3, 0x10]));
    }
    command(&mut cd, 2, &[0, 1, 0]);
    command(&mut cd, 21, &[]);
    cd.progress().unwrap();
    cd.progress().unwrap();
    assert_eq!(response(&mut cd), (5, vec![6, 0x10]));
    assert!(cd.source().reads.is_empty());
}
#[test]
fn source_failure_or_wrong_identity_never_produces_data_ready_and_is_terminal() {
    for wrong_identity in [false, true] {
        let mut cd = Drive::new(Source {
            fail: !wrong_identity,
            wrong_identity,
            reads: Vec::new(),
        });
        command(&mut cd, 10, &[]);
        cd.progress().unwrap();
        response(&mut cd);
        command(&mut cd, 6, &[]);
        cd.progress().unwrap();
        let error = cd.progress().unwrap_err();
        if wrong_identity {
            assert_eq!(error, Error::SectorIdentity(0));
        } else {
            assert_eq!(
                error,
                Error::Source {
                    lba: 0,
                    error: "injected checked read failure"
                }
            );
        }
        assert_eq!(cd.generation(), 0);
        assert!(!cd.irq_pending());
        assert_eq!(cd.progress(), Err(Error::Terminal));
        assert!(
            !cd.take_events()
                .iter()
                .any(|e| matches!(e, Event::Response { cause: 1, .. } | Event::Sector { .. }))
        );
    }
}
#[test]
fn failed_command_preserves_completed_register_prefix_and_rejects_retry() {
    let mut cd = initialized();
    cd.take_events();
    write(&mut cd, 0, 0);
    write(&mut cd, 2, 0x40);
    write(&mut cd, 1, 14);
    assert_eq!(cd.progress(), Err(Error::UnsupportedMode(0x40)));
    assert_eq!(cd.mode(), 0);
    assert!(!cd.irq_pending());
    assert_eq!(cd.write8(0, REG, 1), Err(Error::Terminal));
    assert_eq!(
        cd.take_events().last(),
        Some(&Event::Command {
            command: 14,
            parameters: vec![0x40]
        })
    );
}
#[test]
fn fifo_capacity_clear_and_pending_command_overwrite_have_explicit_boundaries() {
    let mut cd = Cd::new(Source::default());
    for _ in 0..16 {
        write(&mut cd, 2, 0xA5);
    }
    assert_eq!(cd.read8(0, REG).unwrap() & 0x18, 0);
    write(&mut cd, 0, 1);
    write(&mut cd, 3, 0x40);
    write(&mut cd, 0, 0);
    assert_eq!(cd.read8(0, REG).unwrap() & 0x18, 0x18);
    write(&mut cd, 1, 1);
    assert_eq!(cd.write8(17, REG + 1, 10), Err(Error::CommandBusy));
    assert_eq!(cd.progress(), Err(Error::Terminal));
    assert_eq!(
        cd.take_events().last(),
        Some(&Event::Write {
            pc: 17,
            address: REG + 1,
            value: 10
        })
    );
    let mut cd = Cd::new(Source::default());
    for _ in 0..16 {
        write(&mut cd, 2, 0);
    }
    assert_eq!(cd.write8(0, REG + 2, 1), Err(Error::ParameterFull));
}

#[derive(Default)]
struct Destination {
    writes: Vec<(u32, Vec<u8>)>,
    fail: bool,
}
impl DmaDestination for Destination {
    type Error = &'static str;
    fn write_cd_bytes(&mut self, address: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        if self.fail {
            return Err("destination unavailable");
        }
        self.writes.push((address, bytes.to_vec()));
        Ok(())
    }
}
fn arm(cd: &mut Cd, address: u32, words: u32) {
    cd.dma_write_word(1, 0x1F8010B0, address).unwrap();
    cd.dma_write_word(2, 0x1F8010B4, words | 0x10000).unwrap();
    cd.dma_write_word(3, 0x1F8010B8, 0x11000000).unwrap();
}
#[test]
fn dma_header_and_payload_reach_actual_destination_and_keep_madr_bcr() {
    let mut cd = reading(0xA0);
    let mut out = Destination::default();
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    arm(&mut cd, 0x800A0000, 3);
    assert!(matches!(
        cd.dma_progress(0, &mut out).unwrap(),
        DmaProgress::Blocked
    ));
    assert!(out.writes.is_empty());
    assert_eq!(cd.data_available(), 2340);
    let DmaProgress::Completed(token) = cd.dma_progress(0x8000, &mut out).unwrap() else {
        panic!()
    };
    assert_eq!(cd.dma_read_word(0x1F8010B0).unwrap(), 0xA0000);
    assert_eq!(cd.dma_read_word(0x1F8010B4).unwrap(), 0x10003);
    assert_eq!(cd.dma_read_word(0x1F8010B8).unwrap(), 0x10000000);
    assert!(matches!(
        cd.dma_progress(0x8000, &mut out),
        Err(DmaError::Channel(DmaFault::Ready))
    ));
    let done = cd.dma_consume(token).unwrap();
    assert_eq!((done.generation, done.offset, done.bytes), (1, 0, 12));
    write(&mut cd, 3, 0x80);
    arm(&mut cd, 0xA00A0010, 512);
    let DmaProgress::Completed(token) = cd.dma_progress(0x8000, &mut out).unwrap() else {
        panic!()
    };
    let done = cd.dma_consume(token).unwrap();
    assert_eq!(
        (done.generation, done.sector, done.offset, done.bytes),
        (2, 1, 12, 2048)
    );
    assert_eq!(
        out.writes,
        vec![
            (0xA0000, sector(5)[12..24].to_vec()),
            (0xA0010, sector(5)[24..2072].to_vec())
        ]
    );
    let events: Vec<_> = cd
        .take_events()
        .into_iter()
        .filter_map(|e| match e {
            Event::Dma(e) => Some(e),
            _ => None,
        })
        .collect();
    assert_eq!(events.len(), 12);
    assert!(matches!(events[4], DmaEvent::Payload { bytes: 12, .. }));
    assert!(matches!(
        events[5],
        DmaEvent::Complete {
            chcr: 0x10000000,
            ..
        }
    ));
}
#[test]
fn dma_caps_to_available_and_zero_low_count_consumes_remaining_fifo() {
    let mut cd = reading(0x80);
    let mut out = Destination::default();
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    cd.take_data(2040).unwrap();
    arm(&mut cd, 0xA0000, 0);
    let DmaProgress::Completed(token) = cd.dma_progress(0x8000, &mut out).unwrap() else {
        panic!()
    };
    assert_eq!(cd.dma_consume(token).unwrap().bytes, 8);
    assert_eq!(out.writes, vec![(0xA0000, sector(5)[2064..2072].to_vec())]);
    arm(&mut cd, 0xA0010, 512);
    let DmaProgress::Completed(token) = cd.dma_progress(0x8000, &mut out).unwrap() else {
        panic!()
    };
    assert_eq!(cd.dma_consume(token).unwrap().bytes, 0);
    assert_eq!(out.writes.last(), Some(&(0xA0010, vec![])));
}
#[test]
fn dma_failed_cpu_write_has_no_fifo_or_completion_suffix() {
    let mut cd = reading(0xA0);
    let mut out = Destination {
        fail: true,
        ..Destination::default()
    };
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    arm(&mut cd, 0xA0000, 3);
    cd.take_events();
    assert!(matches!(
        cd.dma_progress(0x8000, &mut out),
        Err(DmaError::Destination("destination unavailable"))
    ));
    assert_eq!(cd.data_available(), 2340);
    assert_eq!(cd.dma_read_word(0x1F8010B8).unwrap(), 0x11000000);
    assert!(cd.take_events().is_empty());
    assert_eq!(cd.progress(), Err(Error::Terminal));
}
#[test]
fn dma_rejects_changed_fifo_and_foreign_completion_with_equal_coordinates() {
    let mut cd = reading(0xA0);
    let mut out = Destination::default();
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    arm(&mut cd, 0xA0000, 3);
    cd.take_data(1).unwrap();
    assert!(matches!(
        cd.dma_progress(0x8000, &mut out),
        Err(DmaError::Channel(DmaFault::FifoChanged))
    ));
    assert!(out.writes.is_empty());
    let mut a = reading(0x80);
    let mut b = reading(0x80);
    let mut tokens = Vec::new();
    for cd in [&mut a, &mut b] {
        write(cd, 0, 0);
        write(cd, 3, 0x80);
        arm(cd, 0xA0000, 3);
        let DmaProgress::Completed(token) = cd.dma_progress(0x8000, &mut out).unwrap() else {
            panic!()
        };
        tokens.push(token);
    }
    let own = tokens.pop().unwrap();
    let foreign = tokens.pop().unwrap();
    assert_eq!(b.dma_consume(foreign), Err(DmaFault::ForeignCompletion));
    assert_eq!(b.dma_consume(own).unwrap().bytes, 12);
}
#[test]
fn dma_pending_rewrite_retains_register_store_then_rejects_hybrid_job() {
    let mut cd = reading(0xA0);
    let mut out = Destination::default();
    write(&mut cd, 0, 0);
    write(&mut cd, 3, 0x80);
    arm(&mut cd, 0xA0000, 3);
    cd.take_events();
    assert_eq!(
        cd.dma_write_word(9, 0x1F8010B0, 0x800A0040),
        Err(DmaFault::Busy)
    );
    assert_eq!(cd.dma_read_word(0x1F8010B0).unwrap(), 0xA0040);
    assert_eq!(
        cd.take_events(),
        vec![Event::Dma(DmaEvent::Write {
            pc: 9,
            address: 0x1F8010B0,
            value: 0xA0040
        })]
    );
    assert!(matches!(
        cd.dma_progress(0x8000, &mut out),
        Err(DmaError::Channel(DmaFault::Terminal))
    ));
    assert!(out.writes.is_empty());
}
