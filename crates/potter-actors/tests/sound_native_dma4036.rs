//! Focused physical DMA4 channel tests without kernel or timing fixtures.
use hp2_potter_actors::sound_native_dma4::{
    BCR, BLOCK_BYTES, CHCR, Channel, Completed, Error, Event, MADR, MAX_BLOCKS, MAX_TRANSFER_BYTES,
    Progress, SUPPORTED_CHCR, Source,
};
use hp2_potter_actors::sound_sdk_control::Device;
use hp2_potter_actors::sound_spu_device::{Error as SpuError, LogicalSpu};

const DPCR_ENABLE: u32 = 1 << 19;

fn bytes(count: usize) -> Vec<Option<u8>> {
    (0..count)
        .map(|index| Some((index.wrapping_mul(37).wrapping_add(11) & 0xFF) as u8))
        .collect()
}

fn cursor(spu: &mut LogicalSpu, address: u32) {
    spu.write_half(0, 0x1A6, (address >> 3) as u16).unwrap();
}

fn arm(
    channel: &mut Channel,
    spu: &LogicalSpu,
    source: Source<'_>,
    bcr: u32,
    events: &mut Vec<Event>,
) -> Result<(), Error> {
    channel.write_word(0x6E850, MADR, source.address, None, spu, &mut |event| {
        events.push(event)
    })?;
    channel.write_word(0x6E86C, BCR, bcr, None, spu, &mut |event| {
        events.push(event)
    })?;
    channel.write_word(
        0x6E898,
        CHCR,
        SUPPORTED_CHCR,
        Some(source),
        spu,
        &mut |event| events.push(event),
    )
}

fn progress(channel: &mut Channel, spu: &mut LogicalSpu) -> Progress {
    channel.progress(spu, DPCR_ENABLE, &mut |_| {}).unwrap()
}

fn complete(channel: &mut Channel, spu: &mut LogicalSpu) -> Completed {
    let completion = match progress(channel, spu) {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    channel.consume(completion).unwrap()
}

#[test]
fn rounded_64_byte_transfer_has_source_then_physical_order_and_one_shot_consume() {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    assert!(matches!(
        channel.read_word(0, MADR),
        Err(Error::Missing { address: MADR, .. })
    ));
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x8000_2000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(channel.pending_bytes(), Some(64));
    assert_eq!(channel.pending_generation(), Some(1));
    assert!(matches!(
        spu.ram_bytes(0x1000, 64),
        Err(SpuError::Missing { .. })
    ));

    let completion = match channel
        .progress(&mut spu, DPCR_ENABLE, &mut |event| events.push(event))
        .unwrap()
    {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    assert_eq!(completion.generation(), 1);
    assert_eq!(completion.bytes(), 64);
    assert_eq!(completion.destination(), 0x1000);
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Ready)
    ));
    let expected: Vec<u8> = payload.into_iter().map(Option::unwrap).collect();
    assert_eq!(spu.ram_bytes(0x1000, 64).unwrap(), expected);
    assert_eq!(spu.read_half(0, 0x1A6), Ok(0x208));
    assert_eq!(channel.read_word(0, MADR), Ok(0x2040));
    assert_eq!(channel.read_word(0, BCR), Ok(0x10));
    assert_eq!(channel.read_word(0, CHCR), Ok(0x0000_0201));
    assert_eq!(
        channel.consume(completion),
        Ok(Completed {
            generation: 1,
            source: 0x2000,
            destination: 0x1000,
            bytes: 64,
        })
    );
    assert!(matches!(progress(&mut channel, &mut spu), Progress::Idle));

    let payload_at = events
        .iter()
        .position(|event| matches!(event, Event::PayloadCopied { .. }))
        .unwrap();
    let registers_at = events
        .iter()
        .position(|event| matches!(event, Event::RegistersCompleted { .. }))
        .unwrap();
    assert!(payload_at < registers_at);
    assert!(events[..payload_at].iter().any(|event| matches!(
        event,
        Event::SourceWrite {
            pc: 0x6E898,
            address: CHCR,
            value: SUPPORTED_CHCR,
        }
    )));
}

#[test]
fn multiple_blocks_and_kseg1_source_advance_full_length() {
    let payload = bytes(192);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x400);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0xA000_3000,
            bytes: &payload,
        },
        0x0003_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(
        complete(&mut channel, &mut spu),
        Completed {
            generation: 1,
            source: 0x3000,
            destination: 0x400,
            bytes: 192,
        }
    );
    assert_eq!(channel.read_word(0, MADR), Ok(0x30C0));
    assert_eq!(spu.read_half(0, 0x1A6), Ok((0x400_u32 + 192) as u16 >> 3));
}

#[test]
fn dma_write_wraps_at_spu_ram_boundary_and_advances_cursor() {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x7FFF8);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x4000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    let completion = match channel
        .progress(&mut spu, DPCR_ENABLE, &mut |event| events.push(event))
        .unwrap()
    {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    channel.consume(completion).unwrap();
    let expected: Vec<u8> = payload.into_iter().map(Option::unwrap).collect();
    assert_eq!(spu.ram_bytes(0x7FFF8, 8).unwrap(), expected[..8]);
    assert_eq!(spu.ram_bytes(0, 56).unwrap(), expected[8..]);
    assert_eq!(spu.read_half(0, 0x1A6), Ok(0x38 >> 3));
    assert!(events.iter().any(|event| matches!(
        event,
        Event::PayloadCopied {
            destination: 0x7FFF8,
            bytes: 64,
            next: 0x38,
            ..
        }
    )));
}

#[test]
fn exact_sdk_maximum_is_1fc0_blocks_not_7f0() {
    assert_eq!(MAX_BLOCKS, 0x1FC0);
    assert_eq!(MAX_TRANSFER_BYTES, 0x7F000);
    assert_eq!(BLOCK_BYTES, 64);
    let payload = bytes(MAX_TRANSFER_BYTES as usize);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x7F000);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x5000,
            bytes: &payload,
        },
        MAX_BLOCKS << 16 | 0x10,
        &mut events,
    )
    .unwrap();
    assert_eq!(complete(&mut channel, &mut spu).bytes, 0x7F000);
    assert_eq!(spu.read_half(0, 0x1A6), Ok((0x7E000_u32 >> 3) as u16));
    assert_eq!(
        spu.ram_bytes(0x7F000, 16).unwrap(),
        payload[..16].iter().map(|v| v.unwrap()).collect::<Vec<_>>()
    );
    assert_eq!(
        spu.ram_bytes(0x7DFF0, 16).unwrap(),
        payload[payload.len() - 16..]
            .iter()
            .map(|v| v.unwrap())
            .collect::<Vec<_>>()
    );
}

#[test]
fn pure_reads_and_dpcr_blocked_progress_have_no_payload_effects() {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x6000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    let before = events.len();
    assert_eq!(channel.read_word(0, MADR), Ok(0x6000));
    assert_eq!(channel.read_word(0, BCR), Ok(0x0001_0010));
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert_eq!(events.len(), before);
    assert!(matches!(
        channel.progress(&mut spu, 0, &mut |_| {}),
        Ok(Progress::Blocked)
    ));
    assert_eq!(events.len(), before);
    assert!(matches!(
        spu.ram_bytes(0x1000, 64),
        Err(SpuError::Missing { .. })
    ));
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    complete(&mut channel, &mut spu);
}

#[test]
fn truncated_and_unknown_source_fail_after_chcr_without_irq_or_zero_fill() {
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    let short = bytes(63);
    let mut events = Vec::new();
    assert_eq!(
        arm(
            &mut channel,
            &spu,
            Source {
                address: 0x7000,
                bytes: &short,
            },
            0x0001_0010,
            &mut events,
        ),
        Err(Error::SourceTruncated {
            required: 64,
            actual: 63,
        })
    );
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert_eq!(channel.pending_bytes(), None);
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Terminal)
    ));
    assert!(matches!(
        spu.ram_bytes(0x1000, 1),
        Err(SpuError::Missing { .. })
    ));

    let mut channel = Channel::new();
    let mut unknown = bytes(64);
    unknown[17] = None;
    assert_eq!(
        arm(
            &mut channel,
            &spu,
            Source {
                address: 0x7000,
                bytes: &unknown,
            },
            0x0001_0010,
            &mut events,
        ),
        Err(Error::UnknownSourceByte { index: 17 })
    );
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert!(matches!(
        spu.ram_bytes(0x1000, 1),
        Err(SpuError::Missing { .. })
    ));
}

fn arm_error(madr: u32, source: u32, bcr: u32, chcr: u32, with_cursor: bool) -> Error {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    if with_cursor {
        cursor(&mut spu, 0x1000);
    }
    let mut channel = Channel::new();
    let mut events = Vec::new();
    channel
        .write_word(0x6E850, MADR, madr, None, &spu, &mut |event| {
            events.push(event)
        })
        .unwrap();
    channel
        .write_word(0x6E86C, BCR, bcr, None, &spu, &mut |event| {
            events.push(event)
        })
        .unwrap();
    channel
        .write_word(
            0x6E898,
            CHCR,
            chcr,
            Some(Source {
                address: source,
                bytes: &payload,
            }),
            &spu,
            &mut |event| events.push(event),
        )
        .unwrap_err()
}

#[test]
fn nonreached_direction_counts_and_address_variants_are_typed_after_source_stores() {
    assert_eq!(
        arm_error(0x7000, 0x7000, 0x0001_0010, 0x0100_0200, true),
        Error::UnsupportedChcr(0x0100_0200)
    );
    assert_eq!(
        arm_error(0x7000, 0x7000, 0x0000_0010, SUPPORTED_CHCR, true),
        Error::UnsupportedBcr(0x0000_0010)
    );
    assert_eq!(
        arm_error(0x7000, 0x7000, 0x0001_0000, SUPPORTED_CHCR, true),
        Error::UnsupportedBcr(0x0001_0000)
    );
    assert_eq!(
        arm_error(
            0x7000,
            0x7000,
            (MAX_BLOCKS + 1) << 16 | 0x10,
            SUPPORTED_CHCR,
            true,
        ),
        Error::UnsupportedBcr((MAX_BLOCKS + 1) << 16 | 0x10)
    );
    assert_eq!(
        arm_error(0x7001, 0x7001, 0x0001_0010, SUPPORTED_CHCR, true),
        Error::UnalignedAddress(0x7001)
    );
    assert_eq!(
        arm_error(0x7000, 0x4000_7000, 0x0001_0010, SUPPORTED_CHCR, true),
        Error::UnsupportedAddress(0x4000_7000)
    );
    assert_eq!(
        arm_error(0x7000, 0x7004, 0x0001_0010, SUPPORTED_CHCR, true),
        Error::SourceIdentity {
            madr: 0x7000,
            source: 0x7004,
        }
    );
    assert_eq!(
        arm_error(0x7000, 0x7000, 0x0001_0010, SUPPORTED_CHCR, false),
        Error::MissingCursor
    );
}

#[test]
fn missing_source_and_cursor_retarget_retain_armed_prefix_and_block_retry() {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    channel
        .write_word(0x6E850, MADR, 0x7000, None, &spu, &mut |_| {})
        .unwrap();
    channel
        .write_word(0x6E86C, BCR, 0x0001_0010, None, &spu, &mut |_| {})
        .unwrap();
    assert_eq!(
        channel.write_word(0x6E898, CHCR, SUPPORTED_CHCR, None, &spu, &mut |_| {},),
        Err(Error::SourceRequired)
    );
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));

    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    cursor(&mut spu, 0x2000);
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::CursorChanged {
            expected: 0x1000,
            actual: 0x2000,
        })
    ));
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Terminal)
    ));
    assert!(matches!(
        spu.ram_bytes(0x1000, 1),
        Err(SpuError::Missing { .. })
    ));
}

#[test]
fn busy_rearm_keeps_old_pending_diagnostic_and_makes_channel_terminal() {
    let payload = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(
        channel.write_word(
            0x6E898,
            CHCR,
            SUPPORTED_CHCR,
            Some(Source {
                address: 0x7000,
                bytes: &payload,
            }),
            &spu,
            &mut |_| {},
        ),
        Err(Error::Busy)
    );
    assert_eq!(channel.pending_bytes(), Some(64));
    assert_eq!(channel.pending_generation(), Some(1));
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Terminal)
    ));
}

#[test]
fn foreign_and_stale_completion_are_rejected_before_effects() {
    let payload = bytes(64);
    let mut spu_a = LogicalSpu::unknown();
    let mut spu_b = LogicalSpu::unknown();
    cursor(&mut spu_a, 0x1000);
    cursor(&mut spu_b, 0x2000);
    let mut a = Channel::new();
    let mut b = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut a,
        &spu_a,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    arm(
        &mut b,
        &spu_b,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    let completion_a = match progress(&mut a, &mut spu_a) {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    let completion_b = match progress(&mut b, &mut spu_b) {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    assert_eq!(a.consume(completion_b), Err(Error::ForeignCompletion));
    assert!(matches!(
        a.progress(&mut spu_a, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Ready)
    ));
    assert_eq!(a.consume(completion_a).unwrap().bytes, 64);

    let mut c = Channel::new();
    arm(
        &mut c,
        &spu_b,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    let completion_c = match progress(&mut c, &mut spu_b) {
        Progress::Completed(completion) => completion,
        _ => panic!("expected completion"),
    };
    assert_eq!(a.consume(completion_c), Err(Error::StaleCompletion));
    assert!(matches!(progress(&mut a, &mut spu_a), Progress::Idle));
}

fn armed_channel(spu: &LogicalSpu) -> Channel {
    let payload = bytes(64);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        spu,
        Source {
            address: 0x7000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    channel
}

#[test]
fn armed_madr_and_bcr_rewrites_are_busy_after_the_actual_store() {
    for (address, pc, value) in [(MADR, 0x6E850, 0x9000), (BCR, 0x6E86C, 0x0002_0010)] {
        let mut spu = LogicalSpu::unknown();
        cursor(&mut spu, 0x1000);
        let mut channel = armed_channel(&spu);
        let mut events = Vec::new();
        assert_eq!(
            channel.write_word(pc, address, value, None, &spu, &mut |event| {
                events.push(event)
            }),
            Err(Error::Busy)
        );
        assert_eq!(channel.read_word(0, address), Ok(value));
        assert_eq!(channel.pending_bytes(), Some(64));
        assert_eq!(channel.pending_generation(), Some(1));
        assert!(events.iter().any(|event| matches!(
            event,
            Event::SourceWrite {
                pc: actual_pc,
                address: actual_address,
                value: actual_value,
            } if *actual_pc == pc && *actual_address == address && *actual_value == value
        )));
        assert!(matches!(
            channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
            Err(Error::Terminal)
        ));
        assert!(matches!(
            spu.ram_bytes(0x1000, 1),
            Err(SpuError::Missing { .. })
        ));
        assert_eq!(
            channel.write_word(pc, address, 0x1234, None, &spu, &mut |_| {}),
            Err(Error::Terminal)
        );
        assert_eq!(channel.read_word(0, address), Ok(value));
    }
}

#[test]
fn ready_madr_and_bcr_rewrites_preserve_payload_but_forbid_token_or_new_copy() {
    for (address, pc, value) in [(MADR, 0x6E850, 0x9000), (BCR, 0x6E86C, 0x0002_0010)] {
        let mut spu = LogicalSpu::unknown();
        cursor(&mut spu, 0x1000);
        let mut channel = armed_channel(&spu);
        let completion = match progress(&mut channel, &mut spu) {
            Progress::Completed(completion) => completion,
            _ => panic!("expected completion"),
        };
        let before = spu.ram_bytes(0x1000, 64).unwrap();
        assert_eq!(
            channel.write_word(pc, address, value, None, &spu, &mut |_| {}),
            Err(Error::Busy)
        );
        assert_eq!(channel.read_word(0, address), Ok(value));
        assert_eq!(channel.pending_bytes(), Some(64));
        assert_eq!(channel.pending_generation(), Some(1));
        assert_eq!(spu.ram_bytes(0x1000, 64).unwrap(), before);
        assert!(matches!(
            channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
            Err(Error::Terminal)
        ));
        assert_eq!(channel.consume(completion), Err(Error::Terminal));
    }
}

#[test]
fn idle_setup_and_new_arm_after_consume_remain_supported() {
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = armed_channel(&spu);
    assert_eq!(complete(&mut channel, &mut spu).generation, 1);
    let payload = bytes(64);
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x8000,
            bytes: &payload,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(channel.pending_generation(), Some(2));
    assert_eq!(complete(&mut channel, &mut spu).generation, 2);
}

#[test]
fn source_span_exact_end_is_legal_but_crossing_24_bit_view_is_typed() {
    let exact = bytes(64);
    let mut spu = LogicalSpu::unknown();
    cursor(&mut spu, 0x1000);
    let mut channel = Channel::new();
    let mut events = Vec::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x00FF_FFC0,
            bytes: &exact,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    complete(&mut channel, &mut spu);
    assert_eq!(channel.read_word(0, MADR), Ok(0));

    let crossing = bytes(128);
    let mut channel = Channel::new();
    assert_eq!(
        arm(
            &mut channel,
            &spu,
            Source {
                address: 0x00FF_FFC0,
                bytes: &crossing,
            },
            0x0002_0010,
            &mut events,
        ),
        Err(Error::SourceSpan {
            address: 0x00FF_FFC0,
            bytes: 128,
        })
    );
    assert_eq!(channel.read_word(0, CHCR), Ok(SUPPORTED_CHCR));
    assert!(matches!(
        channel.progress(&mut spu, DPCR_ENABLE, &mut |_| {}),
        Err(Error::Terminal)
    ));

    let mut channel = Channel::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x807F_FED8,
            bytes: &crossing,
        },
        0x0002_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(complete(&mut channel, &mut spu).source, 0x007F_FED8);

    let beyond_eight_mib = bytes(64);
    let mut channel = Channel::new();
    arm(
        &mut channel,
        &spu,
        Source {
            address: 0x00A0_0000,
            bytes: &beyond_eight_mib,
        },
        0x0001_0010,
        &mut events,
    )
    .unwrap();
    assert_eq!(complete(&mut channel, &mut spu).source, 0x00A0_0000);
}
