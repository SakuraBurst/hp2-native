//! Exclusive lending of the actual7E484 auxiliary request bytes to the existing sound helpers.
use super::*;
use crate::{
    ActorError,
    effect_nodes::Store as Observed,
    startup_sound_request::{BYTES, Request},
};
struct Auxiliary<'a>(&'a mut [Option<u8>; AUX_BYTES]);
fn error(e: impl fmt::Display) -> ActorError {
    ActorError::Range(format!("auxiliary sound request: {e}"))
}
impl Auxiliary<'_> {
    fn read(&self, offset: u32, width: u8) -> Result<u32, ActorError> {
        let bytes = self.0.get(..BYTES).ok_or_else(|| error("request span"))?;
        read_resource(bytes, 0, AUX_BASE, AUX_BASE.wrapping_add(offset), width).map_err(error)
    }
    fn write(
        &mut self,
        pc: u32,
        offset: u32,
        width: u8,
        value: u32,
        observe: &mut dyn FnMut(Observed),
    ) -> Result<(), ActorError> {
        if offset
            .checked_add(u32::from(width))
            .is_none_or(|end| end > BYTES as u32)
        {
            return Err(error("request store span"));
        }
        write_bytes(
            self.0,
            pc,
            AUX_BASE,
            AUX_BASE.wrapping_add(offset),
            width,
            value,
        )
        .map_err(error)?;
        observe(Observed {
            pc,
            address: AUX_BASE.wrapping_add(offset),
            width,
            value,
        });
        Ok(())
    }
}
impl Request for Auxiliary<'_> {
    fn address(&self) -> u32 {
        AUX_BASE
    }
    fn word(&self, offset: u32) -> Result<u32, ActorError> {
        self.read(offset, 4)
    }
    fn half(&self, offset: u32) -> Result<u16, ActorError> {
        self.read(offset, 2).map(|v| v as u16)
    }
    fn write_word(
        &mut self,
        pc: u32,
        offset: u32,
        value: u32,
        observe: &mut dyn FnMut(Observed),
    ) -> Result<(), ActorError> {
        self.write(pc, offset, 4, value, observe)
    }
    fn write_half(
        &mut self,
        pc: u32,
        offset: u32,
        value: u16,
        observe: &mut dyn FnMut(Observed),
    ) -> Result<(), ActorError> {
        self.write(pc, offset, 2, u32::from(value), observe)
    }
}
impl LiveTable {
    /// Borrow the actual7E484 auxiliary request for a source UI call, preserving sparse lanes
    /// and restoring the same payload even when the nested operation fails.
    pub fn with_aux_request<T>(
        &mut self,
        call: impl FnOnce(&mut Self, &mut dyn Request) -> Result<T, ActorError>,
    ) -> Result<T, ActorError> {
        // Move the payload out for this exclusive borrow. Nested table access sees unknown lanes,
        // so it cannot observe a second mutable request. Restore the same payload on every result.
        let mut bytes = std::mem::replace(&mut self.aux, [None; AUX_BYTES]);
        let result = call(self, &mut Auxiliary(&mut bytes));
        self.aux = bytes;
        result
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn auxiliary_request_keeps_partial_validity_and_rejects_crossing_stores() {
        let mut bytes = [None; AUX_BYTES];
        let mut request = Auxiliary(&mut bytes);
        assert!(request.word(0).is_err());
        let mut stores = Vec::new();
        request
            .write_half(0x5956C, 0xE, 0xFFFF, &mut |s| stores.push(s))
            .unwrap();
        assert_eq!(request.half(0xE).unwrap(), 0xFFFF);
        assert!(request.word(0xC).is_err());
        assert!(
            request
                .write_word(1, (BYTES - 2) as u32, 1, &mut |s| stores.push(s))
                .is_err()
        );
        assert_eq!(stores.len(), 1);
        assert_eq!(stores.first().unwrap().address, AUX_BASE + 0xE);
        assert_eq!(bytes[0xC], None);
        assert_eq!(bytes[0xE], Some(0xFF));
    }
}
