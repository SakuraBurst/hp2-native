//! SDK port-mode scalars on the same machine as the physical VBlank clock.
use super::{Error, Event, Machine};
use crate::{effect_nodes::Store, startup_sdk_pad::State};

pub(super) fn vblank(
    registers: &mut super::Registers,
    events: &std::cell::RefCell<Vec<Event>>,
) -> Result<(), Error> {
    if let Some(pad) = registers.pad.as_mut() {
        pad.on_vblank(|store| events.borrow_mut().push(Event::PadStore(store)))
            .map_err(|e| Error::Pad(Box::new(e)))?;
    }
    Ok(())
}

impl Machine {
    /// Installs the unique explicit native PAD boundary before its first source operation.
    pub fn install_pad(&mut self, state: State) -> Result<(), Error> {
        if !self.initialized || self.terminal || self.registers.pad.is_some() {
            return Err(Error::Lifecycle);
        }
        self.registers.pad = Some(state);
        Ok(())
    }

    /// Reads the retained SDK PAD owner without advancing it.
    pub const fn pad(&self) -> Option<&State> {
        self.registers.pad.as_ref()
    }

    /// Runs source `60C7C` on the actual port state, preserving its completed failure prefix.
    pub fn sdk_mode(&mut self, mode: u32, mut observe: impl FnMut(Store)) -> Result<u32, Error> {
        if !self.initialized || self.terminal {
            return Err(Error::Lifecycle);
        }
        let events = &self.events;
        let result = self
            .registers
            .pad
            .as_mut()
            .ok_or(Error::Lifecycle)?
            .set_mode(mode, |store| {
                events.borrow_mut().push(Event::PadStore(store));
                observe(store);
            })
            .map_err(|e| Error::Pad(Box::new(e)));
        self.terminal |= result.is_err();
        result
    }
}
