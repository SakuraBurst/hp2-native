use super::*;
use crate::level_state::{INITIAL_CURRENT_ADDRESS, INITIAL_GLOBAL_BYTES};
pub(super) struct Adapter<'a, O> {
    pub(super) construction: &'a mut Construction,
    pub(super) context: Context<'a, O>,
    pub(super) limits: Limits,
    pub(super) history: Option<&'a mut crate::startup_preconstructor::History>,
}
fn current(address: u32) -> bool {
    (INITIAL_CURRENT_ADDRESS..INITIAL_CURRENT_ADDRESS + INITIAL_GLOBAL_BYTES).contains(&address)
}
struct DestinationView<'a> {
    payload: &'a mut Payload,
    base: u32,
    len: u32,
}
impl Destination for DestinationView<'_> {
    fn write_byte(&mut self, pc: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        if address < self.base || address - self.base >= self.len {
            return Ok(false);
        }
        self.payload.write(pc, address, 1, u32::from(value))?;
        Ok(true)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> Adapter<'_, O> {
    fn graphics(&mut self, operation: Operation) -> Result<(), ActorError> {
        // Both immutable source images stay available through following DrawSync calls, when
        // the SDK may consume a previously queued upload. No second mutable image owner exists.
        let image = self.context.reflection.image()?;
        let session = &mut *self.context.session;
        self.context
            .services
            .with_graphics_clock(self.context.table, |clock| {
                session
                    .update(|p| {
                        p.graphics
                            .execute_with_image(&mut p.globals, clock, operation, image)
                            .map(|_| ())
                    })
                    .map_err(|e| crate::sound_native_machine::Error::Loading(Box::new(e)))
            })
            .map_err(error)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> source::Owner for Adapter<'_, O> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        if current(address) {
            let m = self
                .context
                .level
                .initial_memory()
                .ok_or_else(|| error("missing current owner"))?;
            return match width {
                1 => m.read_current_u8(address).map(u32::from),
                2 => m.read_current_u16(address).map(u32::from),
                4 => m.read_current_u32(address),
                _ => return Err(error("current load width")),
            }
            .map_err(error);
        }
        if address >= self.construction.payload.base() {
            return self
                .construction
                .payload
                .read(pc, address, u32::from(width));
        }
        self.context
            .session
            .update(|p| p.globals.read(pc, address, width))
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if current(address) {
            let m = self
                .context
                .level
                .initial_memory_mut()
                .ok_or_else(|| error("missing current owner"))?;
            match width {
                1 => m.write_current_u8(address, value as u8),
                2 => m.write_current_u16(address, value as u16),
                4 => m.write_current_u32(address, value),
                _ => return Err(error("current store width")),
            }
            .map_err(error)?;
        } else if address >= self.construction.payload.base() {
            self.construction
                .payload
                .write(pc, address, u32::from(width), value)?;
        } else {
            self.context
                .session
                .update(|p| p.globals.write(pc, address, width, value))?;
        }
        self.construction.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        if let Some(history) = self.history.as_mut() {
            history.observe(Store {
                pc,
                address,
                width,
                value,
            })?;
        }
        Ok(())
    }
    fn call(&mut self, pc: u32, call: source::Call) -> Result<Option<u32>, ActorError> {
        match call {
            source::Call::Allocate(bytes) => {
                let events = &mut self.construction.allocator_events;
                let base = self
                    .context
                    .table
                    .allocate_scene_observed(bytes, pc, |e| events.push(e))
                    .map_err(error)?;
                self.construction.payload.extend_to(base, bytes)?;
                if pc == 0x17E5C {
                    self.construction.allocation = Some((base, bytes));
                }
                if pc == 0x18F10 {
                    self.construction.zones = Some((base, bytes));
                }
                Ok(Some(base))
            }
            source::Call::Read(base, bytes) => {
                if self.construction.allocation != Some((base, bytes)) {
                    return Err(error("foreign PORT read"));
                }
                self.construction.reader.read(
                    self.context.services,
                    self.context.table,
                    &mut DestinationView {
                        payload: &mut self.construction.payload,
                        base,
                        len: bytes,
                    },
                    Read {
                        address: base,
                        bytes,
                        copy_budget: self.limits.copy.for_read(bytes)?,
                        io_budget: self.limits.io,
                    },
                )?;
                self.construction.port_bytes = Some(
                    self.construction
                        .payload
                        .view(base, bytes)?
                        .into_iter()
                        .collect::<Option<Vec<_>>>()
                        .ok_or_else(|| error("incomplete actual PORT source bytes"))?,
                );
                Ok(None)
            }
            source::Call::Position => self
                .construction
                .reader
                .position(self.context.services, self.context.table)
                .map(Some),
            source::Call::RelocateSound(position) => {
                let events = &mut self.construction.sound_events;
                self.context
                    .table
                    .relocate_zone_resources(position, |e| events.push(e))
                    .map_err(error)?;
                let stores = &mut self.construction.stores;
                self.context
                    .table
                    .relocate_mode1_resources(position, |e| stores.push(e))
                    .map_err(error)?;
                Ok(None)
            }
            source::Call::Close => self
                .construction
                .reader
                .close(self.context.services, self.context.table, self.limits.io)
                .map(Some),
            source::Call::DrawSync => {
                self.graphics(Operation::DrawSync(0))?;
                Ok(None)
            }
            source::Call::LoadImage(rectangle, pixels) => {
                self.graphics(Operation::LoadImage {
                    rectangle: crate::startup_gpu_upload::Rectangle::Local(rectangle),
                    pixels,
                })?;
                Ok(None)
            }
        }
    }
}
