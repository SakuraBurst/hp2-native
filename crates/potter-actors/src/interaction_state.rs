//! Byte-valued interaction flags used by the first Burrow talk gate.
//!
//! `fn_00016DA0` reads a signed byte at `0x000844DD + index` and `fn_00016C80` writes one. The VM
//! passes indices and values as 20.12 words. There is no original bounds check. This module checks
//! only the host-side 2 MiB guest-RAM address range; it does not invent an array length. Bytes that
//! were not supplied by a reaching writer are absent and return [`InteractionError::MissingByte`],
//! never an implicit zero.

use std::collections::BTreeMap;
use std::fmt;

/// Physical guest address of byte index zero (`0x00082F40 + 0x159D`).
pub const BYTE_ARRAY_BASE: u32 = 0x0008_44DD;
/// Index read by object `0x001A1450` from local 27 at `DPSX+0x69CD8`.
pub const BURROW_TALK_BYTE_INDEX: i32 = 0x65;
/// Physical guest address read by `op0x173` at `DPSX+0x69CDC` for that local.
pub const BURROW_TALK_BYTE_ADDRESS: u32 = BYTE_ARRAY_BASE + BURROW_TALK_BYTE_INDEX as u32;
/// Last address of the guest's 2 MiB RAM, used only as a host boundary.
pub const GUEST_RAM_END: u32 = 0x001F_FFFF;

/// A missing input or an address outside the representable guest-RAM range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InteractionError {
    /// No reaching writer or explicit initial-state source supplied this byte.
    MissingByte {
        /// Byte index after the original arithmetic 20.12 shift.
        index: i32,
        /// Physical guest address that `fn_00016DA0` would read.
        address: u32,
    },
    /// A direct index escapes the 2 MiB guest-RAM boundary.
    AddressOutOfRange {
        /// Byte index before address formation.
        index: i32,
        /// Signed address result, retained for diagnostics.
        address: i64,
    },
}

impl fmt::Display for InteractionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingByte { index, address } => write!(
                f,
                "interaction byte {index} at {address:#010x} has no reaching initial value or writer"
            ),
            Self::AddressOutOfRange { index, address } => write!(
                f,
                "interaction byte index {index} forms address {address:#x} outside guest RAM"
            ),
        }
    }
}

impl std::error::Error for InteractionError {}

/// Resolves an index to a physical guest address without claiming the original array's length.
pub fn address_of(index: i32) -> Result<u32, InteractionError> {
    let address = i64::from(BYTE_ARRAY_BASE) + i64::from(index);
    if !(0..=i64::from(GUEST_RAM_END)).contains(&address) {
        return Err(InteractionError::AddressOutOfRange { index, address });
    }
    u32::try_from(address).map_err(|_| InteractionError::AddressOutOfRange { index, address })
}

/// Sparse byte state and the allocator used by the owned-byte VM operations.
///
/// The map contains only values established by explicit initial inputs or by [`Self::write_fixed`]
/// and [`Self::write_owned_fixed`]. `next_owned_id` is the original halfword allocator at
/// `[gp+0x39C]`, not a per-tick or per-render counter.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct InteractionState {
    bytes: BTreeMap<i32, u8>,
    next_owned_id: u16,
}

impl InteractionState {
    /// Creates state with no byte values. Reads remain typed missing-state errors until written.
    pub fn new(next_owned_id: u16) -> Self {
        Self {
            bytes: BTreeMap::new(),
            next_owned_id,
        }
    }

    /// The next id returned by `fn_00016C50`.
    pub fn next_owned_id(&self) -> u16 {
        self.next_owned_id
    }

    /// `op0x173` / `fn_0003D160`: arithmetic-shift a 20.12 index, read a signed byte and return it
    /// shifted left by 12. Repeated reads do not mutate the state.
    pub fn read_fixed(&self, fixed_index: i32) -> Result<i32, InteractionError> {
        let index = fixed_index >> 12;
        let address = address_of(index)?;
        self.bytes
            .get(&index)
            .map(|byte| i32::from(*byte as i8) << 12)
            .ok_or(InteractionError::MissingByte { index, address })
    }

    /// `op0x175` / `fn_0003D0D8`: write the low byte of the arithmetic-shifted 20.12 value at the
    /// arithmetic-shifted 20.12 index. A write is an explicit state source, not a zero fill.
    pub fn write_fixed(
        &mut self,
        fixed_index: i32,
        fixed_value: i32,
    ) -> Result<(), InteractionError> {
        let index = fixed_index >> 12;
        address_of(index)?;
        self.bytes.insert(index, (fixed_value >> 12) as u8);
        Ok(())
    }

    /// `op0x173` followed by the `global2 | byte` test at `DPSX+0x69CE0..0x69CE8`.
    /// The byte read is mandatory even when `global2` is non-zero.
    pub fn talk_byte_or_global2(
        &self,
        local27: i32,
        global2: i32,
    ) -> Result<bool, InteractionError> {
        let byte = self.read_fixed(local27)?;
        Ok(byte != 0 || global2 != 0)
    }

    /// `op0x1B7` / `fn_0003D2C8`: allocate an owned id when it is zero, then perform the signed-byte
    /// read. Allocation precedes a possible missing-byte error, matching the original side effects.
    pub fn read_owned_fixed(&mut self, owned_id: &mut u16) -> Result<i32, InteractionError> {
        self.ensure_owned_id(owned_id);
        self.read_fixed(i32::from(*owned_id) << 12)
    }

    /// `op0x1B8` / `fn_0003D200`: allocate an owned id when it is zero, write the shifted value and
    /// retain the id in the object record. The wrapping counter is the original halfword counter.
    pub fn write_owned_fixed(
        &mut self,
        owned_id: &mut u16,
        fixed_value: i32,
    ) -> Result<(), InteractionError> {
        self.ensure_owned_id(owned_id);
        self.write_fixed(i32::from(*owned_id) << 12, fixed_value)
    }

    fn ensure_owned_id(&mut self, owned_id: &mut u16) {
        if *owned_id == 0 {
            *owned_id = self.next_owned_id;
            self.next_owned_id = self.next_owned_id.wrapping_add(1);
        }
    }
}
