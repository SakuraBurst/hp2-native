//! Move-owned physical allocations used by the UNIF loader and font-cache initializer.
//!
//! Allocation, resource reading and GPU operations remain external collaborators. This owner only
//! records their actual allocation results and source writes; it owns neither global RAM nor the
//! loader tables/services. Bounds, alignment and byte-validity failures are typed native guards,
//! not checks present in the original unchecked MIPS code.

use hp2_potter_language_frame::FrameError;
use hp2_potter_language_frame::text::{FONT_H, FONT_W, Font, FontTables, FontVram, GlyphCache};

use crate::ActorError;

const GUEST_RAM_END: u32 = 0x0020_0000;
const TEXTURE_ALLOCATION_BYTES: u32 = 0x6000;
const SLOT_ALLOCATION_BYTES: u32 = 0x300;
const TEXTURE_BYTES: usize = FONT_W as usize * FONT_H as usize * 2;

/// One of the three physical allocations made by `17AB4..17B14`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Loaded UNIF resource and its source-modified glyph/icon records.
    Font,
    /// The `0x6000`-byte texture allocation; only its first `48*159*2` bytes form the glyph texture.
    Texture,
    /// Ninety-six eight-byte cache slots.
    Slots,
}

impl Kind {
    const fn index(self) -> usize {
        match self {
            Self::Font => 0,
            Self::Texture => 1,
            Self::Slots => 2,
        }
    }
}

/// Actual allocation addresses retained after the checked representation handoff.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocationBases {
    font: u32,
    texture: u32,
    slots: u32,
}

impl AllocationBases {
    /// Returns the actual base of one allocation.
    pub const fn base(self, kind: Kind) -> u32 {
        match kind {
            Kind::Font => self.font,
            Kind::Texture => self.texture,
            Kind::Slots => self.slots,
        }
    }

    /// Actual UNIF allocation base returned by `107EC` at `17AB8`.
    pub const fn font(self) -> u32 {
        self.font
    }

    /// Actual texture allocation base returned by `107EC` at `17AF8`.
    pub const fn texture(self) -> u32 {
        self.texture
    }

    /// Actual slot allocation base returned by `107EC` at `17B08`.
    pub const fn slots(self) -> u32 {
        self.slots
    }
}

#[derive(Debug)]
struct Allocation {
    base: u32,
    bytes: Vec<Option<u8>>,
}

impl Allocation {
    fn end(&self) -> u64 {
        u64::from(self.base) + self.bytes.len() as u64
    }
}

/// The three actual allocations, with independent validity for every byte.
///
/// This type is deliberately not cloneable. A failed claim does not roll back the external
/// allocator: the caller already executed `107EC`, and must retain that allocator-side prefix.
#[derive(Debug)]
pub struct Payload {
    allocations: [Option<Allocation>; 3],
}

impl Payload {
    /// Creates an empty owner without inventing allocation addresses or initialized bytes.
    pub const fn new() -> Self {
        Self {
            allocations: [None, None, None],
        }
    }

    fn allocation(&self, kind: Kind) -> Option<&Allocation> {
        self.allocations.get(kind.index())?.as_ref()
    }

    fn allocation_mut(&mut self, kind: Kind) -> Option<&mut Allocation> {
        self.allocations.get_mut(kind.index())?.as_mut()
    }

    /// Returns an actual allocation base, or `None` before its successful claim.
    pub fn base(&self, kind: Kind) -> Option<u32> {
        self.allocation(kind).map(|allocation| allocation.base)
    }

    /// Borrows actual bytes and their independent validity without exposing mutable storage.
    pub fn bytes(&self, kind: Kind) -> Option<&[Option<u8>]> {
        self.allocation(kind)
            .map(|allocation| allocation.bytes.as_slice())
    }

    /// Move the still-valid bytes of a reused allocation from its previous native owner.
    /// Unknown lanes remain unknown; this executes no guest store and never supplies a value.
    pub(crate) fn adopt_reused(
        &mut self,
        kind: Kind,
        previous: &mut crate::startup_tpsx_construction::Payload,
    ) -> Result<(), ActorError> {
        let allocation = self
            .allocation_mut(kind)
            .ok_or_else(|| ActorError::Range("missing reused font allocation".into()))?;
        let len = u32::try_from(allocation.bytes.len())
            .map_err(|_| ActorError::Range("font reuse size".into()))?;
        previous.extend_to(allocation.base, len)?;
        let bytes = previous.view(allocation.base, len)?;
        previous.release_spans(&[(allocation.base, len)])?;
        allocation.bytes = bytes;
        Ok(())
    }
    /// Registers the result of an actual `107EC` call as completely unknown bytes.
    ///
    /// Texture and slot lengths must be exactly `0x6000` and `0x300`. The UNIF length is the
    /// positive four-byte-aligned resource argument. Every base and the UNIF length use the
    /// allocator's four-byte alignment. Repeated, overlapping, null, wrapping and out-of-RAM
    /// claims are rejected without changing previously registered allocations.
    pub fn claim(&mut self, kind: Kind, base: u32, len: u32) -> Result<(), ActorError> {
        let expected = match kind {
            Kind::Font if len != 0 => len,
            Kind::Font => {
                return Err(ActorError::Range(
                    "startup font payload: zero UNIF allocation".into(),
                ));
            }
            Kind::Texture => TEXTURE_ALLOCATION_BYTES,
            Kind::Slots => SLOT_ALLOCATION_BYTES,
        };
        if len != expected {
            return Err(ActorError::Range(format!(
                "startup font payload: {kind:?} length {len:#x}, expected {expected:#x}"
            )));
        }
        if base == 0 || !base.is_multiple_of(4) || !len.is_multiple_of(4) {
            return Err(ActorError::Range(format!(
                "startup font payload: null or unaligned {kind:?} allocation {base:#x}/{len:#x}"
            )));
        }
        let end = base.checked_add(len).ok_or_else(|| {
            ActorError::Range(format!(
                "startup font payload: wrapping {kind:?} allocation {base:#x}/{len:#x}"
            ))
        })?;
        if end > GUEST_RAM_END {
            return Err(ActorError::Range(format!(
                "startup font payload: {kind:?} allocation {base:#x}..{end:#x} outside 2 MiB RAM"
            )));
        }
        if self.allocation(kind).is_some() {
            return Err(ActorError::Range(format!(
                "startup font payload: repeated {kind:?} allocation"
            )));
        }
        if self.allocations.iter().flatten().any(|allocation| {
            u64::from(base) < allocation.end() && u64::from(end) > u64::from(allocation.base)
        }) {
            return Err(ActorError::Range(format!(
                "startup font payload: overlapping {kind:?} allocation {base:#x}..{end:#x}"
            )));
        }
        let len = usize::try_from(len).map_err(|_| {
            ActorError::Range("startup font payload: allocation does not fit host size".into())
        })?;
        let slot = self.allocations.get_mut(kind.index()).ok_or_else(|| {
            ActorError::Range("startup font payload: invalid allocation kind".into())
        })?;
        *slot = Some(Allocation {
            base,
            bytes: vec![None; len],
        });
        Ok(())
    }

    /// Publishes bytes returned by the actual `10CF4(destination, length)` collaborator.
    ///
    /// The caller must invoke this only after that resource read completed. A missing font claim
    /// or a length mismatch changes nothing and never substitutes zero for an unread byte.
    pub fn load_font(&mut self, bytes: &[u8]) -> Result<(), ActorError> {
        let allocation = self.allocation(Kind::Font).ok_or_else(|| {
            ActorError::Range("startup font payload: UNIF load before allocation".into())
        })?;
        if bytes.len() != allocation.bytes.len() {
            return Err(ActorError::Range(format!(
                "startup font payload: UNIF read length {:#x}, expected {:#x}",
                bytes.len(),
                allocation.bytes.len()
            )));
        }
        let allocation = self.allocation_mut(Kind::Font).ok_or_else(|| {
            ActorError::Range("startup font payload: UNIF allocation disappeared".into())
        })?;
        for (destination, source) in allocation.bytes.iter_mut().zip(bytes.iter().copied()) {
            *destination = Some(source);
        }
        Ok(())
    }

    fn locate(
        &self,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<Option<(Kind, usize, usize)>, ActorError> {
        if !matches!(width, 1 | 2 | 4) {
            return Err(ActorError::Range(format!(
                "startup font payload: invalid width {width} at {pc:#x}/{address:#x}"
            )));
        }
        let start = u64::from(address);
        let end = start + u64::from(width);
        for kind in [Kind::Font, Kind::Texture, Kind::Slots] {
            let Some(allocation) = self.allocation(kind) else {
                continue;
            };
            let base = u64::from(allocation.base);
            if start < allocation.end() && end > base {
                if start < base || end > allocation.end() {
                    return Err(ActorError::Range(format!(
                        "startup font payload: truncated {kind:?} access at {pc:#x}/{address:#x}, width {width}"
                    )));
                }
                if !address.is_multiple_of(u32::from(width)) {
                    return Err(ActorError::Range(format!(
                        "startup font payload: misaligned {kind:?} access at {pc:#x}/{address:#x}, width {width}"
                    )));
                }
                let offset = usize::try_from(start - base).map_err(|_| {
                    ActorError::Range("startup font payload: offset does not fit host size".into())
                })?;
                return Ok(Some((kind, offset, usize::from(width))));
            }
        }
        Ok(None)
    }

    /// Reads an aligned little-endian value from an owned allocation.
    ///
    /// `Ok(None)` means that the request does not overlap any owned span. Unknown bytes,
    /// truncation and misalignment inside an owned span are errors, never zero-filled fallthrough.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<Option<u32>, ActorError> {
        let Some((kind, offset, width)) = self.locate(pc, address, width)? else {
            return Ok(None);
        };
        let allocation = self.allocation(kind).ok_or_else(|| {
            ActorError::Range("startup font payload: allocation disappeared during read".into())
        })?;
        let end = offset.checked_add(width).ok_or_else(|| {
            ActorError::Range("startup font payload: read offset overflow".into())
        })?;
        let bytes = allocation.bytes.get(offset..end).ok_or_else(|| {
            ActorError::Range(format!(
                "startup font payload: truncated read at {pc:#x}/{address:#x}"
            ))
        })?;
        let mut value = 0_u32;
        for (shift, byte) in (0..32).step_by(8).zip(bytes) {
            let byte = byte.ok_or_else(|| {
                ActorError::Range(format!(
                    "startup font payload: unknown {kind:?} byte at {pc:#x}/{address:#x}"
                ))
            })?;
            value |= u32::from(byte) << shift;
        }
        Ok(Some(value))
    }

    /// Writes exactly the addressed 1-, 2- or 4-byte source width.
    ///
    /// `Ok(false)` means that the request does not overlap any owned span. Other bytes and their
    /// validity are unchanged. Unknown owned storage is never routed to a fallback owner.
    pub fn write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<bool, ActorError> {
        let Some((kind, offset, width)) = self.locate(pc, address, width)? else {
            return Ok(false);
        };
        let allocation = self.allocation_mut(kind).ok_or_else(|| {
            ActorError::Range("startup font payload: allocation disappeared during write".into())
        })?;
        let end = offset.checked_add(width).ok_or_else(|| {
            ActorError::Range("startup font payload: write offset overflow".into())
        })?;
        let bytes = allocation.bytes.get_mut(offset..end).ok_or_else(|| {
            ActorError::Range(format!(
                "startup font payload: truncated write at {pc:#x}/{address:#x}"
            ))
        })?;
        for (destination, source) in bytes.iter_mut().zip(value.to_le_bytes()) {
            *destination = Some(source);
        }
        Ok(true)
    }

    fn required_bases(&self) -> Result<AllocationBases, ActorError> {
        let base = |kind| {
            self.base(kind).ok_or_else(|| {
                ActorError::Range(format!(
                    "startup font payload: missing {kind:?} allocation at handoff"
                ))
            })
        };
        Ok(AllocationBases {
            font: base(Kind::Font)?,
            texture: base(Kind::Texture)?,
            slots: base(Kind::Slots)?,
        })
    }

    fn convert(
        &self,
        tables: &FontTables,
        vram: FontVram,
        dirty: bool,
    ) -> Result<(GlyphCache, Vec<Option<u8>>), ActorError> {
        let font_bytes = self
            .bytes(Kind::Font)
            .ok_or_else(|| {
                ActorError::Range("startup font payload: missing UNIF at handoff".into())
            })?
            .iter()
            .copied()
            .map(|byte| {
                byte.ok_or_else(|| {
                    ActorError::Range("startup font payload: unknown UNIF byte at handoff".into())
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let texture_bytes = self.bytes(Kind::Texture).ok_or_else(|| {
            ActorError::Range("startup font payload: missing texture at handoff".into())
        })?;
        let active = texture_bytes.get(..TEXTURE_BYTES).ok_or_else(|| {
            ActorError::Range("startup font payload: short texture at handoff".into())
        })?;
        let texture_tail = texture_bytes.get(TEXTURE_BYTES..).ok_or_else(|| {
            ActorError::Range("startup font payload: missing texture tail at handoff".into())
        })?;
        let mut texture = Vec::with_capacity(usize::from(FONT_W) * usize::from(FONT_H));
        for pair in active.chunks_exact(2) {
            match (pair.first(), pair.get(1)) {
                (Some(Some(low)), Some(Some(high))) => {
                    texture.push(Some(u16::from_le_bytes([*low, *high])));
                }
                (Some(None), Some(None)) => texture.push(None),
                _ => {
                    return Err(ActorError::Range(
                        "startup font payload: partially known texture halfword".into(),
                    ));
                }
            }
        }
        let font = Font::from_initialized(font_bytes, tables, vram).map_err(frame_error)?;
        let slots = self.bytes(Kind::Slots).ok_or_else(|| {
            ActorError::Range("startup font payload: missing slots at handoff".into())
        })?;
        let cache =
            GlyphCache::from_initialized(font, slots, texture, dirty).map_err(frame_error)?;
        Ok((cache, texture_tail.to_vec()))
    }

    /// Checks and moves the physical representation into a glyph cache and allocation bases.
    ///
    /// This is only a representation handoff: it does not prove that resource reads, loader
    /// history or GPU operations executed. On every failure the returned [`Failure`] retains this
    /// complete payload, including all partial writes and byte validity.
    pub fn finish(
        self,
        tables: &FontTables,
        vram: FontVram,
        dirty: bool,
    ) -> Result<Completed, Failure> {
        let bases = match self.required_bases() {
            Ok(bases) => bases,
            Err(error) => {
                return Err(Failure {
                    payload: Box::new(self),
                    error,
                });
            }
        };
        match self.convert(tables, vram, dirty) {
            Ok((cache, texture_tail)) => Ok(Completed {
                cache,
                bases,
                texture_tail,
            }),
            Err(error) => Err(Failure {
                payload: Box::new(self),
                error,
            }),
        }
    }
}

impl Default for Payload {
    fn default() -> Self {
        Self::new()
    }
}

/// Successful checked conversion of all three physical allocations.
#[derive(Debug)]
pub struct Completed {
    cache: GlyphCache,
    bases: AllocationBases,
    texture_tail: Vec<Option<u8>>,
}

impl Completed {
    /// Actual initialized font/cache, retaining texture validity, slot padding and explicit dirty.
    pub const fn cache(&self) -> &GlyphCache {
        &self.cache
    }

    /// Actual addresses returned by the three allocator calls.
    pub const fn bases(&self) -> AllocationBases {
        self.bases
    }

    /// Bytes after the `48*159*2` glyph texture, still independently known or unknown.
    pub fn texture_tail(&self) -> &[Option<u8>] {
        &self.texture_tail
    }

    /// Consumes the handoff without discarding its allocation or texture-tail diagnostics.
    pub fn into_parts(self) -> (GlyphCache, AllocationBases, Vec<Option<u8>>) {
        (self.cache, self.bases, self.texture_tail)
    }
}

/// Failed checked conversion, owning the original physical payload and its completed prefix.
#[derive(Debug)]
pub struct Failure {
    payload: Box<Payload>,
    error: ActorError,
}

impl Failure {
    /// Original payload, including partial writes and unknown bytes.
    pub const fn payload(&self) -> &Payload {
        &self.payload
    }

    /// Typed native validation or representation error.
    pub const fn error(&self) -> &ActorError {
        &self.error
    }

    /// Recovers the original owner and error for diagnostics or a subsequent checked operation.
    pub fn into_parts(self) -> (Payload, ActorError) {
        (*self.payload, self.error)
    }
}

fn frame_error(error: FrameError) -> ActorError {
    ActorError::Unsupported {
        what: format!("startup font payload handoff: {error}"),
        site: None,
    }
}
