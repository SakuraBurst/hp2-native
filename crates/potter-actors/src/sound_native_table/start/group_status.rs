//! `513D8` group adjustment on the same records, request, pending and queue owners.
use super::{RecordConstructor, Start, StartError, sound_native_group};

impl<P: RecordConstructor> Start<'_, P> {
    pub(super) fn group_status(&mut self, index: usize) -> Result<u32, StartError<P::Error>> {
        let bank = self.word(0x5140C, 8)?;
        let selector = self.half(0x5141C, 0x0C)?;
        let mut record = bank;
        let mut matched = 0u32;
        let mut mask = 0u32;
        let mut visited = std::collections::BTreeSet::new();
        while record != 0 {
            if matched == self.read(index, 0x51438, bank.wrapping_add(0x3D), 1)? {
                break;
            }
            if !visited.insert(record) {
                return Err(StartError::Group(sound_native_group::Error::ListCycle(
                    0x51448,
                )));
            }
            if self.read(index, 0x51448, record.wrapping_add(0x0C), 4)? == bank {
                let flags = self.word(0x51458, 0)?;
                let descriptor = if flags & 1 != 0 {
                    let header = self.word(0x5146C, 4)?;
                    let selection = self.source_bits(0x51474, header.wrapping_add(8), 4)?;
                    let mut descriptor = 0;
                    if selection != 0 && self.source_bits(0x51484, header.wrapping_add(4), 4)? == 1
                    {
                        let count = self.source_bits(0x51494, selection, 4)?;
                        if matched < count {
                            let id = self.source_bits(
                                0x514AC,
                                selection
                                    .wrapping_add(8)
                                    .wrapping_add(matched.wrapping_mul(16)),
                                2,
                            )?;
                            descriptor = self
                                .source_bits(0x514BC, header.wrapping_add(12), 4)?
                                .wrapping_add(id.wrapping_mul(20));
                        }
                        self.store(index, 0x514D0, record.wrapping_add(0x48), 4, 0)?;
                        let argument = self.word(0x514D4, 0x2C)?;
                        self.construct_record(index, record, descriptor, argument)?;
                        // 514E0 reloads the live count after511A0.
                        let count = self.source_bits(0x514E0, selection, 4)?;
                        let offset = (i32::from(selector) as u32)
                            .wrapping_mul(count)
                            .wrapping_add(matched)
                            .wrapping_mul(16);
                        self.store(
                            index,
                            0x51504,
                            record.wrapping_add(0x18),
                            4,
                            selection.wrapping_add(8).wrapping_add(offset),
                        )?;
                    }
                    mask |= 1u32.wrapping_shl(self.read(
                        index,
                        0x51508,
                        record.wrapping_add(0x38),
                        2,
                    )?);
                    descriptor
                } else {
                    self.read(index, 0x5151C, record.wrapping_add(0x44), 4)?
                };
                if descriptor != 0 {
                    self.group_adjust_record(index, record, &mut mask)?;
                }
                matched = matched.wrapping_add(1);
            }
            record = self.read(index, 0x51740, record.wrapping_add(4), 4)?;
        }
        Ok(mask)
    }

    fn group_adjust_record(
        &mut self,
        index: usize,
        record: u32,
        mask: &mut u32,
    ) -> Result<(), StartError<P::Error>> {
        let active = self.read(index, 0x51534, record.wrapping_add(0x1C), 4)? & 8;
        if active == 0 {
            if self.word(0x51548, 0)? & 0x8000_0000 != 0
                && self.read(index, 0x5155C, record.wrapping_add(0x40), 2)? == 1
            {
                return Ok(());
            }
            // This reload is observable on a partial owner and belongs to the original path.
            if self.read(index, 0x51574, record.wrapping_add(0x1C), 4)? & 8 != 0 {
                *mask |=
                    1u32.wrapping_shl(self.read(index, 0x51588, record.wrapping_add(0x38), 2)?);
            }
        } else {
            *mask |= 1u32.wrapping_shl(self.read(index, 0x51588, record.wrapping_add(0x38), 2)?);
        }
        let current = self.read(index, 0x51598, record.wrapping_add(0x1C), 4)?;
        let flags = self.word(0x5159C, 0)?;
        if current & flags & 0x8000_0000 != 0 {
            return Ok(());
        }
        self.pending(0x515B0, 12, 4, record)?;
        if self.word(0x515B4, 0)? & 8 != 0 {
            self.pending(0x515C8, 0, 2, 9)?;
            let volume = self.word(0x515CC, 0x10)?;
            self.pending(0x515E4, 4, 4, volume.min(0x80))?;
            self.queue(index, u32::from(volume < 0x81))?;
        }
        if self.word(0x515FC, 0)? & 2 != 0 {
            self.pending(0x51610, 0, 2, 10)?;
            let left = self.word(0x51614, 0x14)? as i32;
            self.pending(0x51638, 4, 4, left.clamp(-128, 127) as u32)?;
            let right = self.word(0x5163C, 0x18)? as i32;
            self.pending(0x51660, 8, 4, right.clamp(-128, 127) as u32)?;
            self.queue(index, u32::from(right < 128))?;
        }
        if self.word(0x51678, 0)? & 4 != 0 {
            return Err(StartError::Unsupported { pc: 0x5168C });
        }
        let requested = self.word(0x516E8, 0)? & 0x8000_0000;
        let current = self.read(index, 0x516EC, record.wrapping_add(0x1C), 4)?;
        if requested != current & 0x8000_0000 {
            self.store(
                index,
                0x51714,
                record.wrapping_add(0x1C),
                4,
                (current & 0x7FFF_FFFF) | requested,
            )?;
            if self.read(index, 0x51718, record.wrapping_add(0x40), 2)? == 0 {
                self.pending(0x51728, 0, 2, 12)?;
                self.queue(index, 12)?;
            }
        }
        Ok(())
    }
}
