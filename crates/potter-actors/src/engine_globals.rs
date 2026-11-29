//! Sparse scalar engine globals with shared byte/halfword/word validity.
//!
//! This replaces the word-only map used by the continuation. It is not guest RAM: object, current
//! memory, frame, clock and other typed owners remain separate. Native adapters route each known
//! address to its actual owner before using this storage.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use crate::ActorError;

/// Known scalar globals. Complete words and partial words are disjoint physical entries.
#[derive(Debug, Default, hp2_checkpoint::Snapshot)]
pub struct Globals {
    storage: Rc<RefCell<Storage>>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
struct Storage {
    complete: BTreeMap<u32, u32>,
    partial: BTreeMap<u32, [Option<u8>; 4]>,
}

impl From<BTreeMap<u32, u32>> for Globals {
    fn from(complete: BTreeMap<u32, u32>) -> Self {
        Self {
            storage: Rc::new(RefCell::new(Storage {
                complete,
                partial: BTreeMap::new(),
            })),
        }
    }
}

impl FromIterator<(u32, u32)> for Globals {
    fn from_iter<T: IntoIterator<Item = (u32, u32)>>(iter: T) -> Self {
        BTreeMap::from_iter(iter).into()
    }
}

// Public cloning is a snapshot with independent storage, as required by legacy World reset.
// Only the private runtime callback handoff can share the actual live owner.
impl Clone for Globals {
    fn clone(&self) -> Self {
        Self {
            storage: Rc::new(RefCell::new(self.storage.borrow().clone())),
        }
    }
}
impl PartialEq for Globals {
    fn eq(&self, other: &Self) -> bool {
        *self.storage.borrow() == *other.storage.borrow()
    }
}
impl Eq for Globals {}
impl Globals {
    pub(crate) fn share(&self) -> Self {
        Self {
            storage: Rc::clone(&self.storage),
        }
    }
    pub(crate) fn same_owner(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.storage, &other.storage)
    }

    /// Retires only the lanes moved to a typed owner. Adjacent scalar bytes remain available.
    pub(crate) fn retire(&mut self, address: u32, length: u32) {
        for a in address..address + length {
            let base = a & !3;
            let mut bytes = self.bytes(base);
            if let Some(slot) = bytes.get_mut((a & 3) as usize) {
                *slot = None;
            }
            self.storage.borrow_mut().complete.remove(&base);
            if bytes == [None; 4] {
                self.storage.borrow_mut().partial.remove(&base);
            } else {
                self.storage.borrow_mut().partial.insert(base, bytes);
            }
        }
    }
    /// Empty storage; no implicit BSS value is introduced.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads a complete word by value. Partial words return `None`; no borrow escapes across
    /// a callback that can modify the same scalar/packet owner.
    pub fn get(&self, address: &u32) -> Option<u32> {
        self.storage.borrow().complete.get(address).copied()
    }

    /// Whether a complete word is defined at the address.
    pub fn contains_key(&self, address: &u32) -> bool {
        self.storage.borrow().complete.contains_key(address)
    }

    /// Defines one complete word from an established writer or explicit continuation input.
    /// Native instruction adapters use [`Self::write`] to check alignment and width first.
    pub fn insert(&mut self, address: u32, value: u32) -> Option<u32> {
        self.storage.borrow_mut().partial.remove(&address);
        self.storage.borrow_mut().complete.insert(address, value)
    }

    /// Forgets both complete and partial validity at a word base, returning its old complete value.
    pub fn remove(&mut self, address: &u32) -> Option<u32> {
        self.storage.borrow_mut().partial.remove(address);
        self.storage.borrow_mut().complete.remove(address)
    }

    /// Per-byte validity of a scalar word, without inventing unknown adjacent bytes.
    pub fn bytes(&self, address: u32) -> [Option<u8>; 4] {
        let storage = self.storage.borrow();
        storage.complete.get(&address).map_or_else(
            || storage.partial.get(&address).copied().unwrap_or([None; 4]),
            |value| value.to_le_bytes().map(Some),
        )
    }

    /// Copies one byte and its validity for an established memory-copy operation.
    /// Unknown input clears destination validity instead of creating a value. This does not
    /// authorize arithmetic or control flow on that unknown byte; ordinary reads remain strict.
    pub fn copy_byte(&mut self, source: u32, destination: u32) -> Option<u8> {
        let value = self
            .bytes(source & !3)
            .get((source & 3) as usize)
            .copied()
            .flatten();
        let base = destination & !3;
        let mut bytes = self.bytes(base);
        if let Some(slot) = bytes.get_mut((destination & 3) as usize) {
            *slot = value;
        }
        if let [Some(a), Some(b), Some(c), Some(d)] = bytes {
            self.insert(base, u32::from_le_bytes([a, b, c, d]));
        } else {
            self.storage.borrow_mut().complete.remove(&base);
            self.storage.borrow_mut().partial.insert(base, bytes);
        }
        value
    }

    fn check(pc: u32, address: u32, width: u8) -> Result<(), ActorError> {
        if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
            return Err(ActorError::Range(format!(
                "engine global {width}-byte access at {address:#x}, instruction {pc:#x}"
            )));
        }
        Ok(())
    }

    /// Reads an unsigned little-endian scalar with the original access width and source PC.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        Self::check(pc, address, width)?;
        let bytes = self.bytes(address & !3);
        let start = (address & 3) as usize;
        let mut value = 0;
        for index in 0..usize::from(width) {
            let byte = bytes.get(start + index).copied().flatten().ok_or_else(|| {
                ActorError::Unsupported {
                    what: format!(
                        "engine global missing byte {:#x}, {width}-byte read at {pc:#x}",
                        address.wrapping_add(index as u32)
                    ),
                    site: None,
                }
            })?;
            value |= u32::from(byte).wrapping_shl((index as u32).wrapping_mul(8));
        }
        Ok(value)
    }

    /// Reads only the consumed bits of an aligned word, leaving masked-out bytes unknown.
    /// This is used when the source immediately discards bits, such as an OT tag's old link.
    /// It does not define those discarded bytes in storage or permit an unmasked read of them.
    pub fn read_masked_word(&self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        Self::check(pc, address, 4)?;
        let mut value = 0;
        for index in 0..4u32 {
            let shift = index * 8;
            if (mask >> shift) & 0xFF != 0 {
                let byte = self.read(pc, address.wrapping_add(index), 1)?;
                value |= byte << shift;
            }
        }
        Ok(value & mask)
    }

    /// Completes an aligned scalar store, preserving every unaffected byte and its validity.
    pub fn write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), ActorError> {
        Self::check(pc, address, width)?;
        let base = address & !3;
        let mut bytes = self.bytes(base);
        let start = (address & 3) as usize;
        let source = value.to_le_bytes();
        for (slot, byte) in bytes
            .iter_mut()
            .skip(start)
            .take(usize::from(width))
            .zip(source)
        {
            *slot = Some(byte);
        }
        if let [Some(a), Some(b), Some(c), Some(d)] = bytes {
            self.insert(base, u32::from_le_bytes([a, b, c, d]));
        } else {
            self.storage.borrow_mut().complete.remove(&base);
            self.storage.borrow_mut().partial.insert(base, bytes);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    #[test]
    fn callback_handle_shares_partial_validity_but_world_snapshot_is_independent() {
        let mut owner = Globals::new();
        owner.write(0, 0x1000, 1, 0xA1).unwrap();
        owner.write(0, 0x1002, 1, 0xB2).unwrap();
        let mut callback = owner.share();
        let snapshot = owner.clone();
        assert!(callback.same_owner(&owner));
        assert!(!snapshot.same_owner(&owner));
        callback.write(0, 0x1001, 1, 0xC3).unwrap();
        assert_eq!(owner.read(0, 0x1000, 2).unwrap(), 0xC3A1);
        assert!(owner.read(0, 0x1000, 4).is_err());
        assert_eq!(snapshot.bytes(0x1000), [Some(0xA1), None, Some(0xB2), None]);
        owner.write(0, 0x1003, 1, 0xD4).unwrap();
        assert_eq!(callback.get(&0x1000), Some(0xD4B2C3A1));
        callback.retire(0x1001, 2);
        assert_eq!(owner.bytes(0x1000), [Some(0xA1), None, None, Some(0xD4)]);
        assert_eq!(callback, owner);
        assert_ne!(snapshot, owner);
    }
}
