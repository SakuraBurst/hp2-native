use hp2_potter_actors::sound_native_clock::{Clock, Error};

fn initialized() -> Clock {
    let mut clock = Clock::native_epoch();
    clock.gp1(0).unwrap();
    clock.gp1(0x0800_0002).unwrap();
    assert_eq!(clock.write_timer_mode(0x100), None);
    clock
}

#[test]
fn reads_are_pure_and_only_physical_edges_change_the_timer_and_parity() {
    let mut clock = initialized();
    for _ in 0..100 {
        assert_eq!(clock.timer(), Ok(0));
        assert_eq!(clock.gpu_status(0x8040_0000), Ok(0));
        assert_eq!(clock.edges(), 0);
    }
    let edge = clock.advance_to_vblank().unwrap();
    assert_eq!((edge.ordinal(), edge.lines()), (1, 243));
    assert_eq!(clock.timer(), Ok(243));
    assert_eq!(clock.gpu_status(0x8040_0000), Ok(0x8000_0000));
    assert!(matches!(clock.advance_to_vblank(), Err(Error::PendingEdge)));
    clock.consume(edge).unwrap();
    let edge = clock.advance_to_vblank().unwrap();
    assert_eq!((edge.ordinal(), edge.lines()), (2, 263));
    assert_eq!(clock.timer(), Ok(506));
    assert_eq!(clock.gpu_status(0x8040_0000), Ok(0));
    clock.consume(edge).unwrap();
}

#[test]
fn timer_mode_write_resets_only_counter_and_count_wraps() {
    let mut clock = initialized();
    for _ in 0..250 {
        let edge = clock.advance_to_vblank().unwrap();
        clock.consume(edge).unwrap();
    }
    assert_eq!(clock.timer(), Ok((243 + 249 * 263) & 0xFFFF));
    assert_eq!(clock.write_timer_mode(0x100), Some(0x100));
    assert_eq!(
        (clock.timer(), clock.line(), clock.edges()),
        (Ok(0), 243, 250)
    );
    let edge = clock.advance_to_vblank().unwrap();
    assert_eq!(clock.timer(), Ok(263));
    clock.consume(edge).unwrap();
}

#[test]
fn missing_configuration_and_unsupported_modes_do_not_synthesize_progress() {
    let mut clock = Clock::native_epoch();
    assert_eq!(clock.gpu_status(0), Ok(0)); // Original discarded access asserts no bits.
    assert_eq!(clock.gpu_status(0x0040_0000), Err(Error::MissingDisplay));
    assert_eq!(clock.timer(), Err(Error::MissingTimer));
    assert!(matches!(
        clock.advance_to_vblank(),
        Err(Error::MissingDisplay)
    ));
    clock.gp1(0).unwrap();
    assert!(matches!(
        clock.advance_to_vblank(),
        Err(Error::MissingTimer)
    ));
    clock.write_timer_mode(0);
    assert!(matches!(
        clock.advance_to_vblank(),
        Err(Error::UnsupportedTimer(0))
    ));
    clock.write_timer_mode(0x100);
    clock.gp1(0x0800_0022).unwrap();
    assert_eq!(clock.gpu_status(0x0040_0000), Ok(0x0040_0000));
    assert!(matches!(
        clock.advance_to_vblank(),
        Err(Error::UnsupportedDisplay(0x22))
    ));
    assert_eq!((clock.timer(), clock.line(), clock.edges()), (Ok(0), 0, 0));
    assert_eq!(clock.gpu_status(1), Err(Error::StatusMask(1)));
}

#[test]
fn foreign_edge_cannot_drive_another_epoch_with_equal_coordinates() {
    let mut a = initialized();
    let mut b = initialized();
    let ea = a.advance_to_vblank().unwrap();
    let eb = b.advance_to_vblank().unwrap();
    assert_eq!(b.consume(ea), Err(Error::ForeignEdge));
    assert!(matches!(b.advance_to_vblank(), Err(Error::PendingEdge)));
    b.consume(eb).unwrap();
    assert!(b.advance_to_vblank().is_ok());
}

#[test]
fn gpu_reset_establishes_mode_and_parity_without_resetting_time() {
    let mut clock = initialized();
    let edge = clock.advance_to_vblank().unwrap();
    clock.consume(edge).unwrap();
    clock.gp1(0).unwrap();
    assert_eq!(
        (clock.edges(), clock.timer(), clock.line()),
        (1, Ok(243), 243)
    );
    assert_eq!(clock.gpu_status(0x8040_0000), Ok(0));
}

#[test]
fn functional_sample_projection_has_no_drift_and_never_advances_on_reads() {
    use hp2_potter_actors::sound_native_clock::FunctionalSamplePacing;
    let mut pacing = FunctionalSamplePacing::default();
    let mut samples = 0u64;
    for _ in 0..263 {
        let plan = pacing.project(samples, 1).unwrap();
        assert_eq!(plan.current(), samples);
        let again = pacing.project(samples, 1).unwrap();
        assert_eq!(plan, again);
        samples = plan.target();
        pacing.commit(plan, samples).unwrap();
    }
    assert_eq!((samples, pacing.remainder()), (735, 0));
    let plan = pacing.project(samples, 526).unwrap();
    assert_eq!(plan.target() - samples, 1470);
    samples = plan.target();
    pacing.commit(plan, samples).unwrap();
    assert_eq!(pacing.remainder(), 0);
}

#[test]
fn partial_initial_raster_then_whole_edges_preserve_fraction_and_failed_commit() {
    use hp2_potter_actors::sound_native_clock::FunctionalSamplePacing;
    let mut pacing = FunctionalSamplePacing::default();
    let first = pacing.project(0, 243).unwrap();
    assert_eq!(first.target(), 679);
    assert_eq!(pacing.commit(first, 678), Err(Error::IncompleteSamples));
    assert_eq!(pacing.remainder(), 0);
    let first = pacing.project(0, 243).unwrap();
    pacing.commit(first, 679).unwrap();
    assert_eq!(pacing.remainder(), 28);
    let next = pacing.project(679, 263).unwrap();
    assert_eq!(next.target(), 1414);
    pacing.commit(next, 1414).unwrap();
    assert_eq!(pacing.remainder(), 28);
    assert_eq!(pacing.project(u64::MAX, 1), Err(Error::Exhausted));
    assert_eq!(pacing.remainder(), 28);
}

#[test]
fn gpu_information_query_preserves_the_same_native_clock_phase() {
    let mut clock = initialized();
    let edge = clock.advance_to_vblank().unwrap();
    clock.consume(edge).unwrap();
    let before = (
        clock.mode(),
        clock.timer(),
        clock.line(),
        clock.edges(),
        clock.gpu_status(0x80400000),
    );
    clock.gp1(0x10000007).unwrap();
    assert_eq!(
        before,
        (
            clock.mode(),
            clock.timer(),
            clock.line(),
            clock.edges(),
            clock.gpu_status(0x80400000)
        )
    );
}
