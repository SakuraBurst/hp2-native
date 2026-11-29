//! Source-ordered resource selection of `fn_00052C14` on the common sound request.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::startup_sound_request::Request;

/// Resource-owner operations read by the selector. Guest pointers are diagnostic values only;
/// the owner resolves resources by its own slot and auxiliary-table identities.
pub trait Resources {
    /// Reads a six-pointer-table entry before any auxiliary-language gate.
    fn slot_address(&mut self, slot: u32) -> Result<u32, ActorError>;
    /// Reads the selected nonnull resource's count after the request stores.
    fn slot_count(&mut self, slot: u32) -> Result<u32, ActorError>;
    /// Reads the auxiliary pointer and, when nonnull, its first word. `None` denotes null.
    fn language_mask(&mut self) -> Result<Option<u32>, ActorError>;
    /// Reads current language word `0x7F280` only after the auxiliary sentinel gate.
    fn language(&mut self) -> Result<u32, ActorError>;
    /// Reads one mapping byte at its wrapping offset, retaining the original unsigned selector.
    fn mapped_selector(&mut self, offset: u32, selector: u16) -> Result<u8, ActorError>;
}

/// Executes the selector without allocating a bank or starting a logical record.
///
/// An auxiliary gate returns zero without request stores. Otherwise both the resource word and
/// selector halfword are written even when the resource pointer is zero: `52CA0` is the delay slot
/// of `52C9C`. A failure reading the nonnull resource count retains both completed stores.
pub fn prepare(
    request: &mut dyn Request,
    resources: &mut dyn Resources,
    slot: u32,
    argument: u32,
    mut observe: impl FnMut(Store),
) -> Result<u32, ActorError> {
    let address = resources.slot_address(slot)?;
    let mut selector = argument as u16;
    if argument >> 16 != 0 {
        let Some(mask) = resources.language_mask()? else {
            return Ok(0);
        };
        if mask == u32::MAX {
            return Ok(0);
        }
        let language = resources.language()?;
        if mask & 1u32.wrapping_shl(language) == 0 {
            return Ok(0);
        }
        let offset = u32::from(selector).wrapping_shl(4).wrapping_add(language);
        // 52C88 is LBU. Its comparison with the full -1 sentinel at 52C90 cannot match 255.
        selector = u16::from(resources.mapped_selector(offset, selector)?);
    }
    request.write_word(0x52C98, 4, address, &mut observe)?;
    request.write_half(0x52CA0, 0x0C, selector, &mut observe)?;
    if address == 0 {
        Ok(0)
    } else {
        resources.slot_count(slot)
    }
}
