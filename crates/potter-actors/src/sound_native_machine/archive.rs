//! Main-archive state on the same machine as CD DMA and sound transfers.
use super::{Error, Machine};
use crate::startup_archive_state::State;

struct DmaOwner<'a>(&'a mut State);
impl crate::startup_archive_callbacks::GenericOwner for DmaOwner<'_> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, crate::ActorError> {
        self.0.read(pc, address, 4)
    }
    fn write32(&mut self, pc: u32, address: u32, value: u32) -> Result<(), crate::ActorError> {
        self.0.write(pc, address, 4, value)
    }
    fn get_sector61a4c(&mut self, _: u32, _: u32, _: u32) -> Result<u32, crate::ActorError> {
        Err(crate::ActorError::Range(
            "sector request inside archive DMA completion".into(),
        ))
    }
    fn wait_poll(&mut self, _: u32) -> Result<(), crate::ActorError> {
        Err(crate::ActorError::Range(
            "poll inside archive DMA completion".into(),
        ))
    }
}

pub(super) fn complete(registers: &mut super::Registers) -> Result<(), Error> {
    let state = registers.archive.as_mut().ok_or(Error::Lifecycle)?;
    crate::startup_archive_callbacks::dma_complete(&mut DmaOwner(state))
        .map_err(|e| Error::Archive(Box::new(e)))
}

impl Machine {
    /// Installs the one main-archive owner. No globals, callbacks or sector data are synthesized.
    pub fn install_archive(&mut self, state: State) -> Result<(), Error> {
        if !self.initialized || self.terminal || self.registers.archive.is_some() {
            return Err(Error::Lifecycle);
        }
        self.registers.archive = Some(state);
        Ok(())
    }

    /// Read-only access to the retained main-archive owner, including failed DMA prefixes.
    pub const fn archive(&self) -> Option<&State> {
        self.registers.archive.as_ref()
    }

    /// Reads the actual archive scalar or sector payload without progressing device time.
    pub fn archive_read(&self, pc: u32, address: u32, width: u8) -> Result<u32, Error> {
        self.registers
            .archive
            .as_ref()
            .ok_or(Error::Lifecycle)?
            .read(pc, address, width)
            .map_err(|e| Error::Archive(Box::new(e)))
    }

    /// Completes one reaching archive scalar store. A failed source operation is terminal.
    pub fn archive_write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<(), Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let result = self
            .registers
            .archive
            .as_mut()
            .ok_or(Error::Lifecycle)?
            .write(pc, address, width, value)
            .map_err(|e| Error::Archive(Box::new(e)));
        self.terminal |= result.is_err();
        result
    }
}
