//!10B10 on the retained catalog/sector/CD owners. Local flat filenames use a typed host
//! string; its zero offset is local to619CC/6194C and never addresses guest memory.
use super::*;
use crate::{startup_archive_open as source, startup_loading_service::Session};
use std::ffi::CStr;
impl Reader {
    /// Open an original flat resource name using the actual retained index and CD callbacks.
    /// Names with path separators remain outside this local-string boundary.
    pub fn open_name<O: FnMut(sound_sdk_platform::Event), G>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        session: &mut Session<G>,
        name: &CStr,
        io_budget: usize,
    ) -> Result<u32, ActorError> {
        self.open_in(services, table, session, name, io_budget)
    }
    /// Opens a flat resource while the current scene owns the shared scalar bytes.
    /// Uses the same original catalog, CD callback and sector-buffer path as loading.
    pub fn open_scene_name<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        globals: &mut crate::engine_globals::Globals,
        name: &CStr,
        io_budget: usize,
    ) -> Result<u32, ActorError> {
        self.open_in(services, table, globals, name, io_budget)
    }
    fn open_in<O: FnMut(sound_sdk_platform::Event), D: ScalarDestination>(
        &mut self,
        services: &mut Services<O>,
        table: &mut LiveTable,
        destination: &mut D,
        name: &CStr,
        io_budget: usize,
    ) -> Result<u32, ActorError> {
        if self.terminal || self.closed || name.to_bytes().contains(&b'\\') {
            return Err(error("invalid local-name open"));
        }
        services.check_archive_table(table).map_err(error)?;
        let result = source::open(
            &mut Open {
                services,
                table,
                destination,
                name: name.to_bytes_with_nul(),
                io_budget,
                stores: &mut self.stores,
                selected_offset: &mut self.selected_offset,
            },
            0,
            16384,
            128,
        );
        self.terminal |= result.is_err();
        result
    }
}
trait ScalarDestination {
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}
impl<G> ScalarDestination for Session<G> {
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.update(|p| p.globals.write(pc, address, width, value))
    }
}
impl ScalarDestination for crate::engine_globals::Globals {
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.write(pc, address, width, value)
    }
}
struct Open<'a, O, D> {
    services: &'a mut Services<O>,
    table: &'a mut LiveTable,
    destination: &'a mut D,
    name: &'a [u8],
    io_budget: usize,
    stores: &'a mut Vec<Store>,
    selected_offset: &'a mut Option<u32>,
}
impl<O: FnMut(sound_sdk_platform::Event), D: ScalarDestination> source::Owner for Open<'_, O, D> {
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if address == 0x7FBF4 {
            self.services.game_counter(self.table).map_err(error)
        } else {
            let value = self
                .services
                .archive_read(self.table, pc, address, 4)
                .map_err(error)?;
            if pc == 0x10BFC {
                *self.selected_offset = Some(value);
            }
            Ok(value)
        }
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if (0x7F7B8..0x7F7C8).contains(&address) {
            self.destination.store(pc, address, width, value)?;
        } else {
            self.services
                .archive_write(self.table, pc, address, width, value)
                .map_err(error)?;
        }
        self.stores.push(Store {
            pc,
            address,
            width,
            value,
        });
        Ok(())
    }
    fn call(&mut self, pc: u32, call: source::Call) -> Result<u32, ActorError> {
        use source::Call;
        match call {
            Call::Call619Cc {
                filename: 0,
                flags: 0x5C,
            } => Ok(0), // scanned flat name has no slash
            Call::Call6194C {
                name: 0,
                record,
                size: 12,
            } => {
                for i in 0..12 {
                    let a = self.name.get(i).copied().unwrap_or(0);
                    let b = self
                        .services
                        .archive_read(self.table, pc, record + i as u32, 1)
                        .map_err(error)? as u8;
                    if a != b {
                        return Ok(i32::from(a).wrapping_sub(i32::from(b)) as u32);
                    }
                    if a == 0 {
                        break;
                    }
                }
                Ok(0)
            }
            Call::Call6252C {
                parameters: 0x7DD40,
            } => {
                let mut bcd = [0; 3];
                for (i, b) in bcd.iter_mut().enumerate() {
                    let v = self
                        .services
                        .archive_read(self.table, pc, 0x7DD40 + i as u32, 1)
                        .map_err(error)?;
                    *b = (v >> 4).wrapping_mul(10).wrapping_add(v & 15);
                }
                Ok(bcd[0]
                    .wrapping_mul(60)
                    .wrapping_add(bcd[1])
                    .wrapping_mul(75)
                    .wrapping_add(bcd[2])
                    .wrapping_sub(150))
            }
            Call::Call6292C {
                command: 14,
                parameters: source::LocalParameter::Byte(0x80),
                response: 0x7DD58,
            } => self
                .services
                .cd_call(self.table, CdCall::ArchiveSetMode, self.io_budget)
                .map_err(error)?
                .ok_or_else(|| error("missing open mode result")),
            Call::Call60Ddc { callback } => self
                .services
                .cd_call(self.table, CdCall::SectorCallback(callback), self.io_budget)
                .map_err(error)?
                .ok_or_else(|| error("missing sector callback result")),
            Call::Call61A1C { callback } => self
                .services
                .with_graphics_clock(self.table, |clock| clock.register_dma_callback(3, callback))
                .map_err(error),
            other => Err(error(format!(
                "unimplemented archive open call at{pc:X}: {other:?}"
            ))),
        }
    }
}
