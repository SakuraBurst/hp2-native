//! `53948`: allocator call and source-ordered link initialization. No payload clear occurs.
use super::{Effects, Pool, RECORD_BYTES, Record};
use crate::{ActorError, effect_nodes::Store, sound_init::SoundInitAllocator};

impl Pool {
    /// Storage conversion after the actual53948 loop, preserving unwritten physical residue.
    pub(crate) fn adopt_reset(
        bytes: &[Option<u8>],
        base: u32,
        active: u32,
        free: u32,
    ) -> Result<Self, ActorError> {
        if active != 0 || !bytes.len().is_multiple_of(RECORD_BYTES) {
            return Err(ActorError::Range(
                "native graphics reset span/active head".into(),
            ));
        }
        let mut masks = Vec::new();
        for record in bytes.chunks_exact(RECORD_BYTES) {
            let mask = record
                .iter()
                .enumerate()
                .fold(0u128, |m, (i, b)| m | ((u128::from(b.is_some())) << i));
            if mask & 0xFF != 0xFF {
                return Err(ActorError::Range(
                    "native graphics reset missing links".into(),
                ));
            }
            masks.push(mask);
        }
        let backing = bytes.iter().map(|b| b.unwrap_or(0)).collect::<Vec<_>>();
        let mut pool = Self::from_guest(&backing, base, active, free, |_| {
            Err(ActorError::Range("unbound stale owner".into()))
        })?;
        let count = u16::try_from(pool.records.len())
            .map_err(|_| ActorError::Range("native graphics pool count".into()))?;
        if pool.list(pool.free)? != (0..count).rev().collect::<Vec<_>>() {
            return Err(ActorError::Range("native graphics reset list".into()));
        }
        pool.known = Some(masks);
        Ok(pool)
    }
}

impl Effects {
    /// Executes `53948` using the retained general allocator. Its incoming cursor is an explicit
    /// component boundary unless the caller has executed the preceding allocation history.
    /// Descriptor nodes/template are untouched. Unknown record payload remains unknown in exports.
    /// Host index limits are checked before entry; failed address stores retain the actual prefix.
    pub fn reset_pool_observed(
        &mut self,
        count: u32,
        allocator: &mut SoundInitAllocator,
        mut observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        let count = u16::try_from(count).map_err(|_| {
            ActorError::Range("graphics record count exceeds native pool index width".into())
        })?;
        let base = allocator.allocate_aligned_observed(
            u32::from(count).wrapping_mul(RECORD_BYTES as u32),
            0x53960,
            &mut |event| {
                if let crate::sound_init::SoundAllocatorEvent::Allocation {
                    source_pc, after, ..
                } = event
                {
                    observe(Store {
                        pc: source_pc,
                        address: 0x7DD1C,
                        width: 4,
                        value: after.cursor,
                    });
                }
            },
        );
        self.guest_base = base;
        observe(Store {
            pc: 0x53974,
            address: 0x7DA38,
            width: 4,
            value: base,
        });
        self.pool = Pool {
            records: vec![Record::default(); usize::from(count)],
            active: None,
            free: None,
            known: Some(vec![0; usize::from(count)]),
        };
        observe(Store {
            pc: 0x53978,
            address: 0x7DA3C,
            width: 4,
            value: 0,
        });
        observe(Store {
            pc: 0x5397C,
            address: 0x7DA40,
            width: 4,
            value: 0,
        });
        let address = |index: u16| base.wrapping_add(u32::from(index) * RECORD_BYTES as u32);
        for index in 0..count {
            // The source tests the old head's raw pointer, not merely the index. Null or
            // unaligned record coordinates cannot be represented by this bounded typed owner.
            let current = address(index);
            let free = self.pool.free;
            if let Some(free) = free {
                self.pool.rec_mut(free)?.prev = Some(index);
                observe(Store {
                    pc: 0x5399C,
                    address: address(free).wrapping_add(4),
                    width: 4,
                    value: current,
                });
            }
            if current == 0 || !current.is_multiple_of(4) || current.checked_add(4).is_none() {
                return Err(ActorError::Range("graphics reset record address".into()));
            }
            self.pool.rec_mut(index)?.prev = None;
            if let Some(known) = self
                .pool
                .known
                .as_mut()
                .and_then(|m| m.get_mut(usize::from(index)))
            {
                *known |= 0xF0;
            }
            observe(Store {
                pc: 0x539A8,
                address: current + 4,
                width: 4,
                value: 0,
            });
            self.pool.free = Some(index);
            observe(Store {
                pc: 0x539AC,
                address: 0x7DA40,
                width: 4,
                value: current,
            });
            self.pool.rec_mut(index)?.next = free;
            if let Some(known) = self
                .pool
                .known
                .as_mut()
                .and_then(|m| m.get_mut(usize::from(index)))
            {
                *known |= 0x0F;
            }
            observe(Store {
                pc: 0x539B0,
                address: current,
                width: 4,
                value: free.map_or(0, address),
            });
        }
        Ok(())
    }
}
