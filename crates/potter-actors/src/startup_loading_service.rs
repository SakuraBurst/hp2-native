//! One loading-screen owner attached to the actual machine VBlank callback.
//!
//! Resource parsing and the chronological loader writes are explicit caller operations. This
//! adapter executes `5A4E8` when the machine calls it; it never advances a font cache by replaying
//! a reference frame count. Nested graphics operations remain required services.
use std::{cell::RefCell, rc::Rc};

use crate::{
    ActorError,
    effect_nodes::Store,
    engine_globals::Globals,
    sound_native_machine::{self as machine, LoadingClock, LoadingService},
    startup_language_text::LanguageText,
    startup_loading_draw::{self, Call, Owner},
    startup_native_text::NativeText,
};

/// Actual non-text drawing operations selected by `5A4E8`.
/// An implementation must execute the call or return an error. It receives the same mutable
/// globals and font so clear/upload operations cannot silently use a second cache.
pub trait Graphics {
    /// Executes one selected GPU/packet/presentation boundary.
    fn call(
        &mut self,
        globals: &mut Globals,
        text: &mut NativeText,
        clock: &mut LoadingClock<'_>,
        call: Call,
    ) -> Result<(), ActorError>;
    /// Executes actual queue service `60404` when the same machine delivers its DMA2 callback.
    fn service_queue(
        &mut self,
        _: &mut Globals,
        _: &mut LoadingClock<'_>,
    ) -> Result<(), ActorError> {
        Err(error("GPU DMA callback service missing"))
    }
}

/// Font lifecycle before and after the actual UNIF loader. A pending entry has only the
/// separately declared inherited dirty flag; it contains no font, cache, packets or pointers.
#[derive(Debug)]
pub enum LoadingFont {
    /// No loaded font can be used before UNIF succeeds.
    Pending {
        /// Incoming7DCE0 value, retained by the original cache initializer.
        dirty: bool,
    },
    /// Actual resource/cache owner retained through callbacks.
    Loaded(Box<NativeText>),
}
impl LoadingFont {
    /// Reads the single dirty flag without manufacturing a font payload.
    pub fn dirty(&self) -> bool {
        match self {
            Self::Pending { dirty } => *dirty,
            Self::Loaded(text) => text.cache().dirty,
        }
    }
    /// Actual font access; a pending entry is a typed error, never a dummy cache.
    pub fn loaded(&self) -> Result<&NativeText, ActorError> {
        match self {
            Self::Loaded(text) => Ok(text),
            Self::Pending { .. } => Err(error("font not loaded")),
        }
    }
    /// Mutable actual font access, preserving its cache and packet owner.
    pub fn loaded_mut(&mut self) -> Result<&mut NativeText, ActorError> {
        match self {
            Self::Loaded(text) => Ok(text),
            Self::Pending { .. } => Err(error("font not loaded")),
        }
    }
    pub(crate) fn take_loaded(&mut self) -> Option<NativeText> {
        if matches!(self, Self::Pending { .. }) {
            return None;
        }
        let dirty = self.dirty();
        match std::mem::replace(self, Self::Pending { dirty }) {
            Self::Loaded(text) => Some(*text),
            Self::Pending { .. } => None,
        }
    }
}
impl From<NativeText> for LoadingFont {
    fn from(text: NativeText) -> Self {
        Self::Loaded(Box::new(text))
    }
}

/// Move-only loader outputs retained through all callbacks and later handed to the scene.
pub struct Parts<G> {
    /// Actual scalar loader globals; the watchdog is owned by the machine instead.
    pub globals: Globals,
    /// Single native font and glyph cache created from the current WAD.
    pub text: LoadingFont,
    /// Loaded language table and its immutable text payload.
    pub language: LanguageText,
    /// Actual drawing services.
    pub graphics: G,
    /// Completed scalar writes by the loading helper, in callback order.
    pub stores: Vec<Store>,
}
struct Payload<G> {
    parts: Parts<G>,
    terminal: bool,
}
/// Opaque identity of the actual callback payload, independent of matching guest addresses.
/// Only a loading session creates one; callers cannot manufacture a matching foreign session.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct SessionIdentity(Rc<()>);
impl SessionIdentity {
    pub(crate) fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
fn error(message: &str) -> ActorError {
    ActorError::Range(format!("native loading owner: {message}"))
}

/// Unique host handle for attaching and then recovering the same loading outputs.
/// The callback shares private access to this owner; callers cannot clone the session or payload.
pub struct Session<G> {
    payload: Option<Rc<RefCell<Payload<G>>>>,
    attached: bool,
    identity: SessionIdentity,
}
impl<G> Session<G> {
    /// Takes ownership of resources and globals; this does not execute a loading callback.
    pub fn new(parts: Parts<G>) -> Self {
        Self {
            payload: Some(Rc::new(RefCell::new(Payload {
                parts,
                terminal: false,
            }))),
            attached: false,
            identity: SessionIdentity(Rc::new(())),
        }
    }
    pub(crate) const fn identity(&self) -> &SessionIdentity {
        &self.identity
    }
    /// Non-mutating guard before a storage handoff; diagnostic inspection remains available even
    /// after a failed callback, but failure does not authorize a successful runtime transfer.
    pub(crate) fn check_live(&self) -> Result<(), ActorError> {
        let payload = self
            .payload
            .as_ref()
            .ok_or_else(|| error("already transferred"))?;
        let borrow = payload
            .try_borrow()
            .map_err(|_| error("callback is active"))?;
        if borrow.terminal {
            Err(error("terminal"))
        } else {
            Ok(())
        }
    }
    /// Inspects retained outputs without advancing callbacks or touching the font.
    pub fn inspect<R>(&self, inspect: impl FnOnce(&Parts<G>) -> R) -> Result<R, ActorError> {
        let payload = self
            .payload
            .as_ref()
            .ok_or_else(|| error("already transferred"))?;
        let borrow = payload
            .try_borrow()
            .map_err(|_| error("callback is active"))?;
        Ok(inspect(&borrow.parts))
    }
    /// Executes a reaching loader operation on this same owner between callbacks.
    /// Any failure makes the loading session terminal, preserving its completed effects.
    pub fn update<R>(
        &mut self,
        update: impl FnOnce(&mut Parts<G>) -> Result<R, ActorError>,
    ) -> Result<R, ActorError> {
        let payload = self
            .payload
            .as_ref()
            .ok_or_else(|| error("already transferred"))?;
        let mut borrow = payload
            .try_borrow_mut()
            .map_err(|_| error("callback is active"))?;
        if borrow.terminal {
            return Err(error("terminal"));
        }
        let result = update(&mut borrow.parts);
        borrow.terminal |= result.is_err();
        result
    }
    /// Transfers the retained outputs only after the machine has removed and dropped its callback.
    /// The machine separately requires watchdog zero before removing the service.
    pub fn take_parts(&mut self) -> Result<Parts<G>, ActorError> {
        let payload = self
            .payload
            .as_ref()
            .ok_or_else(|| error("already transferred"))?;
        if Rc::strong_count(payload) != 1 {
            return Err(error("callback still attached"));
        }
        if payload
            .try_borrow()
            .map_err(|_| error("callback is active"))?
            .terminal
        {
            return Err(error("terminal"));
        }
        let payload = self
            .payload
            .take()
            .ok_or_else(|| error("already transferred"))?;
        match Rc::try_unwrap(payload) {
            Ok(payload) => Ok(payload.into_inner().parts),
            Err(payload) => {
                self.payload = Some(payload);
                Err(error("callback still attached"))
            }
        }
    }
}
impl<G: Graphics + 'static> Session<G> {
    /// Creates the sole callback for installation in the actual machine.
    /// A second attachment is rejected even if the first callback has already been removed.
    pub fn callback(&mut self) -> Result<Box<dyn LoadingService>, ActorError> {
        if self.attached {
            return Err(error("callback already issued"));
        }
        let payload = self
            .payload
            .as_ref()
            .ok_or_else(|| error("already transferred"))?;
        if payload
            .try_borrow()
            .map_err(|_| error("callback is active"))?
            .terminal
        {
            return Err(error("terminal"));
        }
        self.attached = true;
        Ok(Box::new(Callback {
            payload: Rc::clone(payload),
            identity: self.identity.clone(),
        }))
    }
}
struct Callback<G> {
    payload: Rc<RefCell<Payload<G>>>,
    identity: SessionIdentity,
}
impl<G: Graphics> LoadingService for Callback<G> {
    fn session_identity(&self) -> Option<&SessionIdentity> {
        Some(&self.identity)
    }
    fn gpu_dma_callback(
        &mut self,
        _: u32,
        clock: &mut LoadingClock<'_>,
    ) -> Result<(), machine::Error> {
        let mut payload = self
            .payload
            .try_borrow_mut()
            .map_err(|_| machine::Error::Loading(Box::new(error("graphics callback is active"))))?;
        if payload.terminal {
            return Err(machine::Error::Loading(Box::new(error("terminal"))));
        }
        let parts = &mut payload.parts;
        let result = parts.graphics.service_queue(&mut parts.globals, clock);
        payload.terminal |= result.is_err();
        result.map_err(|error| machine::Error::Loading(Box::new(error)))
    }
    fn draw(&mut self, clock: &mut LoadingClock<'_>) -> Result<(), machine::Error> {
        let mut payload = self
            .payload
            .try_borrow_mut()
            .map_err(|_| machine::Error::Loading(Box::new(error("callback is active"))))?;
        if payload.terminal {
            return Err(machine::Error::Loading(Box::new(error("terminal"))));
        }
        let result = startup_loading_draw::execute_5a4e8(&mut Adapter {
            parts: &mut payload.parts,
            clock,
        });
        payload.terminal |= result.is_err();
        result.map_err(|error| machine::Error::Loading(Box::new(error)))
    }
}
struct Adapter<'a, 'clock, G> {
    parts: &'a mut Parts<G>,
    clock: &'a mut LoadingClock<'clock>,
}
impl<G: Graphics> Owner for Adapter<'_, '_, G> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.parts.globals.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.parts.globals.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if address == 0x7DFF8 {
            return Ok(self.clock.watchdog());
        }
        if address == 0x8034C || matches!(pc, 0x5A570 | 0x5A598) {
            return self.parts.language.read_word(address);
        }
        self.parts.globals.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if address == 0x7DFF8 {
            if width != 4 {
                return Err(error("partial watchdog store"));
            }
            self.clock.write_watchdog(pc, value);
        } else {
            self.parts.globals.write(pc, address, width, value)?;
        }
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            _ => u32::MAX,
        };
        self.parts.stores.push(Store {
            pc,
            address,
            width,
            value: value & mask,
        });
        Ok(())
    }
    fn call(&mut self, call: Call) -> Result<(), ActorError> {
        match call {
            Call::DrawCentered19B94 {
                text,
                y,
                rgb,
                width,
                ..
            } => {
                // LanguageText validates and removes the resource NUL. The instruction-level
                // text helper consumes that terminator, so retain it in this call's slice.
                let mut units = self.parts.language.text(text)?;
                units.push(0);
                if self.parts.text.loaded()?.uses_physical_packets() {
                    self.parts
                        .text
                        .loaded_mut()?
                        .draw_loading_centered_physical(
                            &mut self.parts.globals,
                            &units,
                            y as i32,
                            rgb,
                            width,
                            &mut |store| self.parts.stores.push(store),
                        )?;
                } else {
                    self.parts
                        .text
                        .loaded_mut()?
                        .draw_loading_centered(&units, y as i32, rgb, width)?;
                }
                Ok(())
            }
            call => self.parts.graphics.call(
                &mut self.parts.globals,
                self.parts.text.loaded_mut()?,
                self.clock,
                call,
            ),
        }
    }
}
