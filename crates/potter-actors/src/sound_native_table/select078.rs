//! Source52D58/51B48 and52AF8/51138 for Select's actor sound suspension.
use super::*;
fn err(e: impl std::fmt::Display) -> crate::ActorError {
    crate::ActorError::Range(format!("Select sound: {e}"))
}
impl LiveTable {
    pub(crate) fn select_active(&self, selector: u32) -> Result<u32, crate::ActorError> {
        self.require_complete::<Infallible>().map_err(err)?;
        let address = self
            .resource_word(0x52B10, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
            .map_err(err)?;
        if address == 0 {
            return Ok(0);
        }
        let driver = self
            .attempts
            .iter()
            .find_map(|a| match a {
                Construction::Complete(d) if d.address() == address => Some(d),
                _ => None,
            })
            .ok_or_else(|| err("51138 foreign driver"))?;
        let mut p = driver
            .read_payload_bits(0x51148, address + 0x18, 4)
            .map_err(err)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut count = 0u32;
        while p != 0 {
            if !seen.insert(p) {
                return Err(err("51138 cyclic record list"));
            }
            if driver
                .read_payload_bits(0x51158, p + 0x3A, 1)
                .map_err(err)?
                != 0
            {
                count = count.wrapping_add(1);
            }
            p = driver.read_payload_bits(0x5116C, p, 4).map_err(err)?;
        }
        Ok(count)
    }
    pub(crate) fn select_query(
        &mut self,
        selector: u32,
        engine: &mut crate::world::Engine,
        observe: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, crate::ActorError> {
        self.require_complete::<Infallible>().map_err(err)?;
        let address = self
            .resource_word(0x52D70, 0x7D9F4u32.wrapping_add(selector.wrapping_mul(4)))
            .map_err(err)?;
        if self.context.core().global_context() == 0 || address == 0 {
            return Ok(0);
        }
        let driver = self
            .attempts
            .iter_mut()
            .find_map(|a| match a {
                Construction::Complete(d) if d.address() == address => Some(d),
                _ => None,
            })
            .ok_or_else(|| err("51B48 foreign driver"))?;
        let bank = engine.sound_request.word(8)?;
        let slot = engine.sound_request.half(14)? as i16;
        engine
            .sound_request
            .write_word(0x51B90, 16, 128, &mut *observe)?;
        engine
            .sound_request
            .write_word(0x51B94, 40, 0, &mut *observe)?;
        let store = crate::effect_nodes::Store {
            pc: 0x51B9C,
            address: 0x7F7E8,
            width: 4,
            value: 1,
        };
        engine.words.write(store.pc, store.address, 4, 1)?;
        observe(store);
        let record =
            crate::sound_native_group::select_51030(self.context.core(), Some(driver), bank, slot)
                .map_err(err)?;
        if record == 0 {
            return Ok(0);
        }
        let flags = engine.sound_request.word(0)?;
        if flags & 8 != 0 {
            engine.sound_request.write_word(
                0x51BD0,
                16,
                driver
                    .read_payload_bits(0x51BC8, record + 0x3B, 1)
                    .map_err(err)?,
                &mut *observe,
            )?;
        }
        let mode = if flags & 0x11 != 0 {
            driver
                .read_payload_bits(0x51BE8, address + 0x4C, 4)
                .map_err(err)?
        } else {
            0
        };
        if flags & 1 != 0 && mode == 1 {
            let header = engine.sound_request.word(4)?;
            let descriptor = driver
                .read_payload_bits(0x51C04, record + 0x44, 4)
                .map_err(err)?;
            let mut index = u16::MAX;
            if header != 0 {
                let h = self
                    .headers
                    .iter()
                    .find(|h| h.base == header)
                    .ok_or_else(|| err("51C10 foreign header"))?;
                let count = read_resource(&h.bytes, 0x51C10, header, header, 4).map_err(err)?;
                //51C3C loops to51C28 (after the load), incrementing the descriptor pointer by16.
                let base = read_resource(&h.bytes, 0x51C24, header, header + 12, 4).map_err(err)?;
                index = descriptor_index(base, count, descriptor);
            }
            engine
                .sound_request
                .write_half(0x51C48, 12, index, &mut *observe)?;
        }
        if flags & 0x10 != 0 && mode == 1 {
            let active = driver
                .read_payload_bits(0x510C0, record + 0x1C, 4)
                .map_err(err)?
                & 8
                != 0;
            let stream = driver
                .read_payload_bits(0x510C4, record + 0x18, 4)
                .map_err(err)?;
            let mut position = 0;
            if active && stream != 0 {
                let read = |_pc: u32, off| {
                    self.context
                        .streams()
                        .word_at_address(stream, off)
                        .map_err(err)?
                        .ok_or_else(|| err("510C0 unknown stream word"))
                };
                if read(0x510E4, 8)? & 1 != 0 {
                    let delta = read(0x510F8, 16)?.wrapping_sub(read(0x510FC, 20)?);
                    let end = read(0x51100, 24)?;
                    let value = end
                        .wrapping_sub(delta)
                        .wrapping_sub(read(0x51108, 76)?.wrapping_mul(2));
                    if (value as i32) >= 0 && value < end {
                        position = (value as i32 >> 11) as u32;
                    }
                }
            }
            engine
                .sound_request
                .write_word(0x51C80, 40, position, &mut *observe)?;
        }
        if flags & 0x20 != 0 {
            let value = driver
                .read_payload_bits(0x51C98, record + 0x40, 2)
                .map_err(err)?;
            let store = crate::effect_nodes::Store {
                pc: 0x51CA0,
                address: 0x7F7E8,
                width: 4,
                value,
            };
            engine.words.write(store.pc, store.address, 4, value)?;
            observe(store);
        }
        Ok(1)
    }
}

// First match of51C28..51C40, including wrapping address increments and the final SH.
fn descriptor_index(base: u32, count: u32, target: u32) -> u16 {
    let delta = target.wrapping_sub(base);
    if delta.is_multiple_of(16) && delta / 16 < count {
        (delta / 16) as u16
    } else {
        u16::MAX
    }
}
#[cfg(test)]
mod tests {
    use super::descriptor_index;
    #[test]
    fn descriptor_query_finds_later_entries_wraps_and_rejects_foreign_offsets() {
        assert_eq!(descriptor_index(0x100, 3, 0x120), 2);
        assert_eq!(descriptor_index(0xFFFF_FFF0, 3, 0), 1);
        assert_eq!(descriptor_index(0x100, 0, 0x100), u16::MAX);
        assert_eq!(descriptor_index(0x100, 3, 0x130), u16::MAX);
        assert_eq!(descriptor_index(0x100, 3, 0x111), u16::MAX);
    }
}
