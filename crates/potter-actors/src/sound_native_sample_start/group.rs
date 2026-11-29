//! Group sample scheduling13/14/15/16 and the selector helpers4EAE0..4EDEC.
use super::*;
use std::collections::BTreeSet;

fn queue<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    pc: u32,
    delay: u32,
    entry_v0: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    required_call(
        owner,
        pc,
        Call::Requeue4D418 {
            queue: driver.wrapping_add(0x20),
            command,
            delay,
            entry_v0,
        },
        observe,
    )
    .map(|_| ())
}
fn random<O: WholeOwner>(
    owner: &mut O,
    pc: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    required_call(owner, pc, Call::Random62B7C, observe)
}

/// Executes command13/4F078, including selector4EDC8 and the queued16/15 phases.
pub fn group_start_4f078<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let mut record = read(owner, 0x4F0A0, driver.wrapping_add(0x18), 4)?;
    let group = read(owner, 0x4F0A4, command.wrapping_add(12), 4)?;
    let mut matched = 0u32;
    let mut visited = BTreeSet::new();
    while record != 0 {
        if !visited.insert(record) {
            return Err(Error::Cycle {
                pc: 0x4F0F8,
                address: record,
            });
        }
        if read(owner, 0x4F0B4, record.wrapping_add(12), 4)? == group {
            let selector = read(owner, 0x4EDC8, record.wrapping_add(0x18), 4)?;
            let ready =
                selector != 0 && read(owner, 0x4EDD8, selector.wrapping_add(2), 2)? & 0x10 == 0;
            if ready {
                store(owner, 0x4F0D4, command.wrapping_add(12), 4, record, observe)?;
                store(owner, 0x4F0D8, command, 2, 16, observe)?;
                let delay = read(owner, 0x4F0DC, driver.wrapping_add(0x58), 4)?;
                queue(owner, driver, command, 0x4F0E0, delay, 1, observe)?;
            }
            let count = read(owner, 0x4F0E8, record.wrapping_add(0x3D), 1)?;
            matched = matched.wrapping_add(1);
            if matched == count {
                break;
            }
        }
        record = read(owner, 0x4F0F8, record, 4)?;
    }
    store(owner, 0x4F110, command.wrapping_add(12), 4, group, observe)?;
    store(owner, 0x4F114, command, 2, 15, observe)?;
    let delay = read(owner, 0x4F118, driver.wrapping_add(0x58), 4)?;
    queue(owner, driver, command, 0x4F11C, delay, 15, observe)
}

/// Executes command14/4EDF0: cancel each matching record, request its stop and queue cleanup.
pub fn group_stop_4edf0<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let mut record = read(owner, 0x4EE1C, driver.wrapping_add(0x18), 4)?;
    let group = read(owner, 0x4EE20, command.wrapping_add(12), 4)?;
    let mut matched = 0u32;
    let mut visited = BTreeSet::new();
    while record != 0 {
        if !visited.insert(record) {
            return Err(Error::Cycle {
                pc: 0x4EE80,
                address: record,
            });
        }
        if read(owner, 0x4EE34, record.wrapping_add(12), 4)? == group {
            required_call(
                owner,
                0x4EE44,
                Call::Remove4D4F8 {
                    queue: driver.wrapping_add(0x20),
                    record,
                },
                observe,
            )?;
            store(owner, 0x4EE58, command.wrapping_add(12), 4, record, observe)?;
            let entry_v0 = required_call(
                owner,
                0x4EE54,
                Call::RequestStop4DE7C { driver, command },
                observe,
            )?;
            store(owner, 0x4EE60, command, 2, 4, observe)?;
            let delay = read(owner, 0x4EE64, driver.wrapping_add(0x58), 4)?;
            queue(owner, driver, command, 0x4EE68, delay, entry_v0, observe)?;
            let count = read(owner, 0x4EE70, record.wrapping_add(0x3D), 1)?;
            matched = matched.wrapping_add(1);
            if matched == count {
                break;
            }
        }
        record = read(owner, 0x4EE80, record, 4)?;
    }
    Ok(())
}

/// Executes command15/4F148 on each group's live voice and recycling state.
pub fn group_complete_4f148<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let mut record = read(owner, 0x4F170, driver.wrapping_add(0x18), 4)?;
    let group = read(owner, 0x4F174, command.wrapping_add(12), 4)?;
    let mut matched = 0u32;
    let mut entry_v0 = 0x4F148;
    let mut visited = BTreeSet::new();
    while record != 0 {
        if !visited.insert(record) {
            return Err(Error::Cycle {
                pc: 0x4F1E0,
                address: record,
            });
        }
        entry_v0 = read(owner, 0x4F180, record.wrapping_add(12), 4)?;
        if entry_v0 == group {
            let voice = read(owner, 0x4F190, record.wrapping_add(0x10), 4)?;
            if voice != 0
                && read(owner, 0x4F1A0, voice.wrapping_add(0x10), 4)? == 0
                && read(owner, 0x4F1B0, record.wrapping_add(0x3A), 1)? != 0
            {
                let context = read(owner, 0x4F1C0, driver.wrapping_add(8), 4)?;
                required_call(
                    owner,
                    0x4F1C4,
                    Call::RecycleRecord4DB1C { context, record },
                    observe,
                )?;
                store(owner, 0x4F1CC, record.wrapping_add(0x3A), 1, 0, observe)?;
            }
            entry_v0 = read(owner, 0x4F1D0, record.wrapping_add(0x3D), 1)?;
            matched = matched.wrapping_add(1);
            if matched == entry_v0 {
                break;
            }
        }
        record = read(owner, 0x4F1E0, record, 4)?;
    }
    let delay = read(owner, 0x4F1F4, driver.wrapping_add(0x58), 4)?;
    queue(owner, driver, command, 0x4F1F8, delay, entry_v0, observe)
}

fn duration<O: WholeOwner>(
    owner: &mut O,
    record: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<u32, Error<O::Error>> {
    let selector = read(owner, 0x4EAFC, record.wrapping_add(0x18), 4)?;
    let descriptor = read(owner, 0x4EB00, record.wrapping_add(0x44), 4)?;
    let mut extra = 0;
    if selector != 0 {
        let range = read(owner, 0x4EB0C, selector.wrapping_add(12), 4)?;
        let flags = read(owner, 0x4EB10, selector.wrapping_add(2), 2)?;
        let lower = range >> 16;
        let span = (range & 0xFFFF).wrapping_sub(lower);
        extra = if flags & 8 == 0 {
            span
        } else if span == 0 {
            lower
        } else {
            lower.wrapping_add(random(owner, 0x4EB30, observe)? % span)
        };
    }
    let samples = read(owner, 0x4EB58, descriptor, 4)?;
    let pitch = read(owner, 0x4EB5C, record.wrapping_add(0x24), 4)?;
    let mut time = samples.wrapping_mul(1000);
    time = time.checked_div(pitch).unwrap_or(time);
    Ok(extra.wrapping_add(time))
}
fn pitch<O: WholeOwner>(
    owner: &mut O,
    record: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let selector = read(owner, 0x4EBC8, record.wrapping_add(0x18), 4)?;
    let mut value = -24i32;
    if selector != 0 {
        let lower = read(owner, 0x4EBD8, selector.wrapping_add(10), 2)? as i16 as i32;
        let upper = read(owner, 0x4EBDC, selector.wrapping_add(8), 2)? as i16 as i32;
        let flags = read(owner, 0x4EBE0, selector.wrapping_add(2), 2)?;
        let span = upper.wrapping_sub(lower);
        value = if flags & 4 == 0 {
            span
        } else if span == 0 {
            lower
        } else {
            lower.wrapping_add((random(owner, 0x4EBFC, observe)? as i32).wrapping_rem(span))
        };
    }
    let index = value.wrapping_add(24).clamp(0, 36) as u32;
    let value = read(owner, 0x4EC68, 0x7D950 + 4 * index, 4)?;
    store(owner, 0x4EC70, record.wrapping_add(0x20), 4, value, observe)
}
fn volume<O: WholeOwner>(
    owner: &mut O,
    record: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let selector = read(owner, 0x4ECAC, record.wrapping_add(0x18), 4)?;
    if selector == 0 {
        return Ok(());
    }
    let lower = read(owner, 0x4ECBC, selector.wrapping_add(5), 1)?;
    let upper = read(owner, 0x4ECC0, selector.wrapping_add(4), 1)?;
    let flags = read(owner, 0x4ECC4, selector.wrapping_add(2), 2)?;
    let span = upper.wrapping_sub(lower);
    let gain = if flags & 1 == 0 {
        span
    } else if span == 0 {
        lower
    } else {
        lower.wrapping_add(random(owner, 0x4ECE0, observe)? % span)
    };
    let range = read(owner, 0x4ED08, selector.wrapping_add(4), 4)?;
    let flags = read(owner, 0x4ED0C, selector.wrapping_add(2), 2)?;
    let lower = range >> 24;
    let span = ((range >> 16) & 0xFF).wrapping_sub(lower);
    let pan = if flags & 2 == 0 {
        span
    } else if span == 0 {
        lower
    } else {
        lower.wrapping_add(random(owner, 0x4ED30, observe)? % span)
    };
    if pan < 128 {
        store(
            owner,
            0x4ED70,
            record.wrapping_add(0x28),
            4,
            gain.wrapping_mul(127) >> 8,
            observe,
        )?;
        store(
            owner,
            0x4EDA4,
            record.wrapping_add(0x2C),
            4,
            gain.wrapping_mul(pan) >> 8,
            observe,
        )
    } else {
        store(
            owner,
            0x4ED94,
            record.wrapping_add(0x28),
            4,
            gain.wrapping_mul(255u32.wrapping_sub(pan)) >> 8,
            observe,
        )?;
        store(
            owner,
            0x4EDA4,
            record.wrapping_add(0x2C),
            4,
            gain.wrapping_mul(127) >> 8,
            observe,
        )
    }
}

/// Executes command16/4EEB8, using the selector ranges and the shared voice/LCG owners.
pub fn group_play_4eeb8<O: WholeOwner>(
    owner: &mut O,
    driver: u32,
    command: u32,
    observe: &mut dyn FnMut(Store),
) -> Result<(), Error<O::Error>> {
    let record = read(owner, 0x4EEDC, command.wrapping_add(12), 4)?;
    let flags = read(owner, 0x4EEE4, record.wrapping_add(0x1C), 4)?;
    let descriptor = read(owner, 0x4EEE8, record.wrapping_add(0x44), 4)?;
    if flags & 2 != 0 {
        let value = duration(owner, record, observe)?;
        let delay = if value == 0 {
            read(owner, 0x4EF0C, driver.wrapping_add(0x58), 4)?
        } else {
            value
        };
        return queue(owner, driver, command, 0x4EF10, delay, value, observe);
    }
    if read(owner, 0x4EF20, record.wrapping_add(0x3A), 1)? == 0 {
        let context = read(owner, 0x4EF34, driver.wrapping_add(8), 4)?;
        let priority = owner
            .priority_byte(0x4EF38, record)
            .map_err(|source| Error::Access {
                pc: 0x4EF38,
                address: record.wrapping_add(0x3C),
                width: 1,
                source,
            })?;
        if required_call(
            owner,
            0x4EF3C,
            Call::Allocate4DA5C {
                context,
                record,
                channel: 0,
                priority,
            },
            observe,
        )? == 0
        {
            return required_call(owner, 0x4EF50, Call::Stop4DF84 { driver, command }, observe)
                .map(|_| ());
        }
        store(owner, 0x4EF60, record.wrapping_add(0x3A), 1, 2, observe)?;
    }
    let voice = read(owner, 0x4EF6C, record.wrapping_add(0x10), 4)?;
    volume(owner, record, observe)?;
    pitch(owner, record, observe)?;
    let schedule = read(owner, 0x4EF84, record.wrapping_add(0x40), 2)?;
    let value = if schedule == 1 {
        duration(owner, record, observe)?
    } else {
        1000
    };
    let delay = if value == 0 {
        read(owner, 0x4EFA8, driver.wrapping_add(0x58), 4)?
    } else {
        value
    };
    if read(owner, 0x4EFAC, record.wrapping_add(0x40), 2)? == 1 {
        queue(owner, driver, command, 0x4EFC0, delay, 1, observe)?;
    }
    let value = read(owner, 0x4EFCC, record.wrapping_add(0x3B), 1)?;
    store(owner, 0x4EFD8, command.wrapping_add(4), 4, value, observe)?;
    required_call(
        owner,
        0x4EFD4,
        Call::Volume4E3F8 {
            driver,
            command,
            volume: value,
        },
        observe,
    )?;
    let value = read(owner, 0x4EFE0, record.wrapping_add(0x24), 4)?;
    store(owner, 0x4EFEC, command.wrapping_add(4), 4, value, observe)?;
    required_call(
        owner,
        0x4EFE8,
        Call::Pitch4E354 {
            driver,
            command,
            pitch: value,
        },
        observe,
    )?;
    let schedule = read(owner, 0x4EFF0, record.wrapping_add(0x40), 2)?;
    let target = if schedule == 1 {
        0x1000
    } else {
        read(owner, 0x4F00C, descriptor.wrapping_add(0x10), 4)?
    };
    required_call(
        owner,
        0x4F014,
        Call::LoopTarget4DD2C { voice, target },
        observe,
    )?;
    let sample_data = read(owner, 0x4F01C, descriptor.wrapping_add(0x10), 4)?;
    required_call(
        owner,
        0x4F020,
        Call::LoopPoint4DCFC { voice, sample_data },
        observe,
    )?;
    let flags_4e = read(owner, 0x4F028, descriptor.wrapping_add(12), 2)?;
    let flags_50 = read(owner, 0x4F02C, descriptor.wrapping_add(14), 2)?;
    required_call(
        owner,
        0x4F030,
        Call::VoiceFlags4DD5C {
            voice,
            flags_4e,
            flags_50,
        },
        observe,
    )?;
    let context = read(owner, 0x4F038, driver.wrapping_add(8), 4)?;
    let enabled = read(owner, 0x4F03C, record.wrapping_add(0x42), 2)?;
    required_call(
        owner,
        0x4F040,
        Call::StreamMask4DDB0 {
            context,
            voice,
            enabled,
        },
        observe,
    )?;
    let context = read(owner, 0x4F048, driver.wrapping_add(8), 4)?;
    required_call(
        owner,
        0x4F04C,
        Call::VoiceKey4DBC0 { context, voice },
        observe,
    )
    .map(|_| ())
}
