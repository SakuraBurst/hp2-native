//! Read-only address view of the loaded language payload and its 1921C pointer table.
//!
//! The caller supplies actual allocation coordinates after the two archive reads. This constructor
//! is a parser boundary, not a claim that the enclosing 190F0 allocator/I/O history ran.
use crate::ActorError;
use hp2_potter_language_frame::text::Strings;

/// One retained parsed payload with its actual table and buffer allocation coordinates.
#[derive(Debug, hp2_checkpoint::Snapshot)]
pub struct LanguageText {
    strings: Strings,
    table: u32,
    buffer: u32,
}
fn error(what: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native language text: {what}"))
}
impl LanguageText {
    /// Parses the exact second archive read; the initial four-byte file length is excluded.
    pub fn from_loaded_payload(
        payload: &[u8],
        table: u32,
        buffer: u32,
    ) -> Result<Self, ActorError> {
        if !table.is_multiple_of(4) || !buffer.is_multiple_of(2) {
            return Err(error("unaligned allocation coordinates"));
        }
        Ok(Self {
            strings: Strings::parse(payload).map_err(error)?,
            table,
            buffer,
        })
    }
    /// Reads the published table pointer or one relocated pointer cell. Other globals are rejected.
    pub fn read_word(&self, address: u32) -> Result<u32, ActorError> {
        if address == 0x8034C {
            return Ok(self.table);
        }
        let offset = address.wrapping_sub(self.table);
        let offset = usize::try_from(offset).map_err(error)?;
        let payload_offset = self.strings.entry_offset(offset).map_err(error)?;
        Ok(self
            .buffer
            .wrapping_add(u32::try_from(payload_offset).map_err(error)?))
    }
    /// Resolves a native text pointer into units from this same checked payload.
    pub fn text(&self, pointer: u32) -> Result<Vec<u16>, ActorError> {
        let offset = usize::try_from(pointer.wrapping_sub(self.buffer)).map_err(error)?;
        self.strings.text_at_payload_offset(offset).map_err(error)
    }
}
