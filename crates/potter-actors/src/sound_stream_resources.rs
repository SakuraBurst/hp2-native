//! Owned mode-1 stream descriptors from the reached SPSX auxiliary table.
//!
//! `526A4..52754` relocates only descriptor word zero. The caller supplies the absolute ISO
//! logical-byte read position after the `END ` header; no disc position or reached pointer is
//! embedded in this component. Registration is a diagnostic snapshot for the existing six-pointer
//! owner, not another owner of that table or a natural loader history.

use std::fmt;
use std::ops::Range;

use crate::sound_init::{SoundInitError, SpsxSoundResources};

/// Size of one descriptor selected by `51884..518A4`.
pub const MODE1_DESCRIPTOR_BYTES: usize = 16;
/// Original instruction that stores each relocated word zero.
pub const DESCRIPTOR_RELOCATION_STORE_PC: u32 = 0x0005_2738;

/// Errors of the bounded stream-resource owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SoundStreamResourceError {
    /// The reached SPSX parser rejected the resource shape or flags.
    Resource(SoundInitError),
    /// An auxiliary window does not contain its declared table.
    Truncated {
        /// First byte needed.
        offset: usize,
        /// Bytes needed at that offset.
        needed: usize,
        /// Actual window length.
        len: usize,
    },
    /// Checked host offset, size or read-position arithmetic failed.
    SizeOverflow(&'static str),
    /// The auxiliary window has a shape outside the reached layout.
    Malformed(&'static str),
    /// The signed halfword selector fails the original unsigned table-bound check.
    InvalidSelector {
        /// Original signed selector.
        selector: i16,
        /// Number of descriptors.
        count: u32,
    },
    /// Host vector storage could not be reserved.
    Allocation,
}

impl fmt::Display for SoundStreamResourceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sound stream resources: ")?;
        match self {
            Self::Resource(error) => error.fmt(f),
            Self::Truncated {
                offset,
                needed,
                len,
            } => write!(
                f,
                "mode-1 auxiliary table needs {needed} bytes at {offset:#x}, input length is {len:#x}"
            ),
            Self::SizeOverflow(what) => write!(f, "size overflow: {what}"),
            Self::Malformed(what) => write!(f, "malformed mode-1 resource: {what}"),
            Self::InvalidSelector { selector, count } => {
                write!(f, "mode-1 selector {selector} is outside table of {count}")
            }
            Self::Allocation => write!(f, "mode-1 descriptor allocation failed"),
        }
    }
}

impl std::error::Error for SoundStreamResourceError {}

impl From<SoundInitError> for SoundStreamResourceError {
    fn from(error: SoundInitError) -> Self {
        Self::Resource(error)
    }
}

/// One immutable 16-byte descriptor and its original compatibility address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode1Descriptor {
    bytes: [u8; MODE1_DESCRIPTOR_BYTES],
    guest_address: u32,
}

impl Mode1Descriptor {
    /// Exact bytes borrowable by the mode-1 `511A0` constructor, including words `0` and `0x0C`.
    pub const fn bytes(&self) -> &[u8; MODE1_DESCRIPTOR_BYTES] {
        &self.bytes
    }

    /// Original descriptor pointer formed with wrapping guest-address arithmetic.
    pub const fn guest_address(&self) -> u32 {
        self.guest_address
    }
}

/// One completed `52738` word-zero store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptorRelocationStore {
    /// Always `52738`.
    pub pc: u32,
    /// Wrapping guest address of descriptor word zero.
    pub address: u32,
    /// Always four bytes.
    pub width: u8,
    /// Raw value before this relocation pass.
    pub old_value: u32,
    /// Value after wrapping addition of the pass delta.
    pub value: u32,
}

/// One explicit execution of `526A4..52754`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorRelocationReport {
    /// Absolute ISO logical-byte position supplied by the caller.
    pub absolute_end_read_position: u32,
    /// `(position + 0x7FF) & 0xFFFFF800`, with wrapping addition.
    pub aligned_position: u32,
    /// Auxiliary word `+4` used by `52714/52720`.
    pub auxiliary_word4: u32,
    /// `aligned_position + auxiliary_word4`, wrapping.
    pub delta: u32,
    /// Completed stores in descriptor order.
    pub stores: Vec<DescriptorRelocationStore>,
}

/// Values that the existing six-pointer owner registers at `52A58..52A78`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode1Registration {
    /// Resource record supplied by the integrating six-pointer owner.
    pub resource_record_base: u32,
    /// Count stored at record `+0` by `52A74`.
    pub count: u32,
    /// Auxiliary pointer stored to `gp+0x110C` by `52A70`.
    pub auxiliary_guest_address: u32,
    /// `auxiliary + 8`, stored at record `+0x0C` by `52A78`.
    pub descriptor_guest_base: u32,
}

/// Sole mutable owner of a copied mode-1 descriptor payload.
///
/// The raw SPSX input is borrowed only during construction. Repeating [`relocate`](Self::relocate)
/// deliberately adds the same delta again, as a repeated original pass would; it is not idempotent.
#[derive(Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Mode1DescriptorTable {
    bytes: Vec<u8>,
    count: u32,
    spsx_guest_base: u32,
    auxiliary_range: Range<usize>,
    auxiliary_word4: u32,
    auxiliary_guest_address: u32,
}

impl Mode1DescriptorTable {
    /// Parses raw reached SPSX bytes and takes ownership of only its auxiliary descriptors.
    pub fn from_spsx_bytes(
        bytes: &[u8],
        spsx_guest_base: u32,
    ) -> Result<Self, SoundStreamResourceError> {
        let resources = SpsxSoundResources::parse(bytes)?;
        let auxiliary = &resources.auxiliary;
        let window =
            bytes
                .get(auxiliary.range.clone())
                .ok_or(SoundStreamResourceError::Malformed(
                    "parsed auxiliary range is outside its source",
                ))?;
        Self::from_auxiliary_window(window, auxiliary.range.start, spsx_guest_base)
    }

    /// Validates and copies a complete auxiliary window, including its two leading words.
    ///
    /// A zero-count parser range is empty: no `+4` header word is read. Nonempty windows must have
    /// exactly `(4 * count + 2) * 4` bytes. `auxiliary_offset` is the window's SPSX byte offset.
    pub fn from_auxiliary_window(
        window: &[u8],
        auxiliary_offset: usize,
        spsx_guest_base: u32,
    ) -> Result<Self, SoundStreamResourceError> {
        let auxiliary_guest_address =
            spsx_guest_base.wrapping_add(u32::try_from(auxiliary_offset).map_err(|_| {
                SoundStreamResourceError::SizeOverflow("mode-1 auxiliary guest offset")
            })?);
        if window.is_empty() {
            return Ok(Self {
                bytes: Vec::new(),
                count: 0,
                spsx_guest_base,
                auxiliary_range: auxiliary_offset..auxiliary_offset,
                auxiliary_word4: 0,
                auxiliary_guest_address,
            });
        }
        let count = u32_at(window, 0)?;
        let count_host = usize::try_from(count)
            .map_err(|_| SoundStreamResourceError::SizeOverflow("mode-1 descriptor count"))?;
        let words = count_host
            .checked_mul(4)
            .and_then(|value| value.checked_add(2))
            .ok_or(SoundStreamResourceError::SizeOverflow(
                "mode-1 auxiliary words",
            ))?;
        let expected = words
            .checked_mul(4)
            .ok_or(SoundStreamResourceError::SizeOverflow(
                "mode-1 auxiliary bytes",
            ))?;
        if window.len() < expected {
            return Err(SoundStreamResourceError::Truncated {
                offset: window.len(),
                needed: expected - window.len(),
                len: window.len(),
            });
        }
        if window.len() != expected {
            return Err(SoundStreamResourceError::Malformed(
                "trailing bytes after the mode-1 auxiliary table",
            ));
        }
        let auxiliary_word4 = u32_at(window, 4)?;
        let descriptor_len = count_host.checked_mul(MODE1_DESCRIPTOR_BYTES).ok_or(
            SoundStreamResourceError::SizeOverflow("mode-1 descriptor bytes"),
        )?;
        let descriptor_end =
            8_usize
                .checked_add(descriptor_len)
                .ok_or(SoundStreamResourceError::SizeOverflow(
                    "mode-1 descriptor offset",
                ))?;
        if descriptor_end != expected {
            return Err(SoundStreamResourceError::Malformed(
                "mode-1 descriptor span differs from auxiliary length",
            ));
        }
        let mut owned = Vec::new();
        owned
            .try_reserve_exact(descriptor_len)
            .map_err(|_| SoundStreamResourceError::Allocation)?;
        let descriptors =
            window
                .get(8..descriptor_end)
                .ok_or(SoundStreamResourceError::Truncated {
                    offset: 8,
                    needed: descriptor_len,
                    len: window.len(),
                })?;
        owned.extend_from_slice(descriptors);
        let auxiliary_end = auxiliary_offset.checked_add(expected).ok_or(
            SoundStreamResourceError::SizeOverflow("mode-1 auxiliary range"),
        )?;
        Ok(Self {
            bytes: owned,
            count,
            spsx_guest_base,
            auxiliary_range: auxiliary_offset..auxiliary_end,
            auxiliary_word4,
            auxiliary_guest_address,
        })
    }

    /// Number of 16-byte descriptors.
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// Compatibility address supplied for the start of the raw SPSX resource.
    pub const fn spsx_guest_base(&self) -> u32 {
        self.spsx_guest_base
    }
    /// Address of the auxiliary count header registered by 52A70.
    pub const fn auxiliary_guest_address(&self) -> u32 {
        self.auxiliary_guest_address
    }

    /// SPSX byte range of the complete auxiliary table; empty for zero count.
    pub fn auxiliary_range(&self) -> Range<usize> {
        self.auxiliary_range.clone()
    }

    /// Wrapping address of the first descriptor (`SPSX + auxiliary offset + 8`).
    pub fn descriptor_guest_base(&self) -> u32 {
        self.auxiliary_guest_address.wrapping_add(8)
    }

    /// Borrows a currently retained descriptor; callers report source-point read failures.
    pub(crate) fn descriptor_bytes_at(&self, address: u32) -> Option<&[u8]> {
        let offset = address.checked_sub(self.descriptor_guest_base())?;
        if offset % 16 != 0 {
            return None;
        }
        let start = usize::try_from(offset).ok()?;
        self.bytes.get(start..start.checked_add(16)?)
    }

    /// Reports `52A58` values after its context and resource-pointer gates.
    /// The loader separately skips this call for count zero at `17FB8`; this callee does not.
    pub fn registration_52a58(
        &self,
        context_ready: bool,
        resource_record_base: u32,
    ) -> Option<Mode1Registration> {
        if !context_ready || resource_record_base == 0 {
            return None;
        }
        Some(Mode1Registration {
            resource_record_base,
            count: self.count,
            auxiliary_guest_address: self.auxiliary_guest_address,
            descriptor_guest_base: self.descriptor_guest_base(),
        })
    }

    /// Selects with the original signed `LH` followed by an unsigned count comparison.
    pub fn select(&self, selector: i16) -> Result<Mode1Descriptor, SoundStreamResourceError> {
        let unsigned = i32::from(selector) as u32;
        if unsigned >= self.count {
            return Err(SoundStreamResourceError::InvalidSelector {
                selector,
                count: self.count,
            });
        }
        let index = usize::try_from(unsigned)
            .map_err(|_| SoundStreamResourceError::SizeOverflow("mode-1 selector index"))?;
        let start = index.checked_mul(MODE1_DESCRIPTOR_BYTES).ok_or(
            SoundStreamResourceError::SizeOverflow("mode-1 selector offset"),
        )?;
        let end = start.checked_add(MODE1_DESCRIPTOR_BYTES).ok_or(
            SoundStreamResourceError::SizeOverflow("mode-1 selector end"),
        )?;
        let source = self
            .bytes
            .get(start..end)
            .ok_or(SoundStreamResourceError::Malformed(
                "mode-1 descriptor storage is shorter than count",
            ))?;
        let mut descriptor = [0_u8; MODE1_DESCRIPTOR_BYTES];
        descriptor.copy_from_slice(source);
        Ok(Mode1Descriptor {
            bytes: descriptor,
            guest_address: self
                .descriptor_guest_base()
                .wrapping_add(unsigned.wrapping_mul(16)),
        })
    }

    /// Executes one word-zero relocation pass over all descriptors in source loop order.
    pub fn relocate(
        &mut self,
        absolute_end_read_position: u32,
    ) -> Result<DescriptorRelocationReport, SoundStreamResourceError> {
        self.relocate_observed(absolute_end_read_position, |_| {})
    }

    /// Executes the same relocation and observes each completed word store immediately.
    pub fn relocate_observed(
        &mut self,
        absolute_end_read_position: u32,
        mut observe: impl FnMut(DescriptorRelocationStore),
    ) -> Result<DescriptorRelocationReport, SoundStreamResourceError> {
        let aligned_position = absolute_end_read_position.wrapping_add(0x7FF) & 0xFFFF_F800;
        let delta = aligned_position.wrapping_add(self.auxiliary_word4);
        let count = usize::try_from(self.count)
            .map_err(|_| SoundStreamResourceError::SizeOverflow("mode-1 relocation count"))?;
        let mut stores = Vec::new();
        stores
            .try_reserve_exact(count)
            .map_err(|_| SoundStreamResourceError::Allocation)?;
        for index in 0..count {
            let start = index.checked_mul(MODE1_DESCRIPTOR_BYTES).ok_or(
                SoundStreamResourceError::SizeOverflow("mode-1 relocation offset"),
            )?;
            let end = start
                .checked_add(4)
                .ok_or(SoundStreamResourceError::SizeOverflow(
                    "mode-1 relocation word",
                ))?;
            let word = self
                .bytes
                .get(start..end)
                .ok_or(SoundStreamResourceError::Malformed(
                    "mode-1 relocation storage is truncated",
                ))?;
            let old_value = u32::from_le_bytes(
                word.try_into()
                    .map_err(|_| SoundStreamResourceError::Malformed("mode-1 word read"))?,
            );
            let value = old_value.wrapping_add(delta);
            let destination =
                self.bytes
                    .get_mut(start..end)
                    .ok_or(SoundStreamResourceError::Malformed(
                        "mode-1 relocation storage is truncated",
                    ))?;
            destination.copy_from_slice(&value.to_le_bytes());
            let byte_offset = index
                .checked_mul(MODE1_DESCRIPTOR_BYTES)
                .and_then(|value| u32::try_from(value).ok())
                .ok_or(SoundStreamResourceError::SizeOverflow(
                    "mode-1 relocation guest offset",
                ))?;
            let store = DescriptorRelocationStore {
                pc: DESCRIPTOR_RELOCATION_STORE_PC,
                address: self.descriptor_guest_base().wrapping_add(byte_offset),
                width: 4,
                old_value,
                value,
            };
            stores.push(store);
            observe(store);
        }
        Ok(DescriptorRelocationReport {
            absolute_end_read_position,
            aligned_position,
            auxiliary_word4: self.auxiliary_word4,
            delta,
            stores,
        })
    }
}

/// Derives the absolute ISO logical-byte position after an `END ` header from explicit metadata.
pub fn absolute_end_read_position(
    potter_dat_extent_lba: u32,
    wad_archive_offset: u64,
    end_payload_wad_offset: u64,
) -> Result<u32, SoundStreamResourceError> {
    let iso_base = u64::from(potter_dat_extent_lba).checked_mul(2048).ok_or(
        SoundStreamResourceError::SizeOverflow("POTTER.DAT ISO base"),
    )?;
    let absolute = iso_base
        .checked_add(wad_archive_offset)
        .and_then(|value| value.checked_add(end_payload_wad_offset))
        .ok_or(SoundStreamResourceError::SizeOverflow(
            "absolute END read position",
        ))?;
    u32::try_from(absolute).map_err(|_| {
        SoundStreamResourceError::SizeOverflow("absolute END read position exceeds u32")
    })
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, SoundStreamResourceError> {
    let end = offset
        .checked_add(4)
        .ok_or(SoundStreamResourceError::SizeOverflow("mode-1 word offset"))?;
    let word = bytes
        .get(offset..end)
        .ok_or(SoundStreamResourceError::Truncated {
            offset,
            needed: 4,
            len: bytes.len(),
        })?;
    Ok(u32::from_le_bytes(word.try_into().map_err(|_| {
        SoundStreamResourceError::Malformed("mode-1 word read")
    })?))
}
