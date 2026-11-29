//! Typed DPSX loader accesses to the existing sound headers/context, with no scalar mirrors.
use super::*;
use crate::ActorError;
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("DPSX sound owner: {e}"))
}
impl LiveTable {
    pub(crate) fn loader_read(
        &self,
        pc: u32,
        address: u32,
        width: u8,
    ) -> Result<Option<u32>, ActorError> {
        self.require_complete()
            .map_err(|e: Error<Infallible>| error(e))?;
        if address == CONTEXT_GLOBAL || (RESOURCE_BASE..RESOURCE_END).contains(&address) {
            if width != 4 {
                return Err(error("unsupported resource access width"));
            }
            return self.resource_word(pc, address).map(Some).map_err(error);
        }
        for (slot, header) in self.headers.iter().enumerate() {
            if header.base != 0 && (header.base..header.base.saturating_add(16)).contains(&address)
            {
                return self
                    .header_bits(pc, slot, address - header.base, width)
                    .map(Some)
                    .map_err(error);
            }
        }
        let base = self
            .context
            .core()
            .context_base()
            .ok_or_else(|| error("missing actual context"))?;
        if (base..base.saturating_add(0x170)).contains(&address) {
            if width != 4 || address & 3 != 0 {
                return Err(error("unsupported context width/alignment"));
            }
            return self
                .context
                .context_word(address - base)
                .map_err(error)?
                .map(Some)
                .ok_or_else(|| error(format!("missing context byte at {pc:X}/{address:X}")));
        }
        Ok(None)
    }
    pub(crate) fn loader_write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        observe: &mut impl FnMut(ContextInitEvent),
    ) -> Result<bool, ActorError> {
        self.require_complete()
            .map_err(|e: Error<Infallible>| error(e))?;
        if address == CONTEXT_GLOBAL || (RESOURCE_BASE..RESOURCE_END).contains(&address) {
            self.write_resource_word(pc, address, width, value)
                .map_err(error)?;
            return Ok(true);
        }
        for (slot, header) in self.headers.iter().enumerate() {
            if header.base != 0 && (header.base..header.base.saturating_add(16)).contains(&address)
            {
                let offset = address - header.base;
                self.store_header_bits(pc, slot, offset, width, value)
                    .map_err(error)?;
                return Ok(true);
            }
        }
        let base = self
            .context
            .core()
            .context_base()
            .ok_or_else(|| error("missing actual context"))?;
        if (base..base.saturating_add(0x170)).contains(&address) {
            if width != 4 || address & 3 != 0 {
                return Err(error("unsupported context width/alignment"));
            }
            self.context
                .store_core_word(pc, address - base, value, observe)
                .map_err(error)?;
            return Ok(true);
        }
        Ok(false)
    }
}
