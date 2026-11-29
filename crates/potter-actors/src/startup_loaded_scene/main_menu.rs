//! Menu entry services on the loader's existing physical, scalar, graphics and sound owners.
use super::*;
use crate::{
    startup_gpu_upload::Rectangle,
    startup_graphics_device::{ImageSource, Operation},
    startup_main_menu as source,
    startup_native_archive::{Destination, Read, Reader},
};
impl<O: FnMut(sound_sdk_platform::Event)> source::Owner for adapter::Adapter<'_, O> {
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read(p, a, w)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(p, a, w, v)
    }
    fn call(&mut self, c: source::Call) -> Result<u32, ActorError> {
        match c {
            source::Call::OutputQuery => {
                return self.context.table.output_mode_5260c().map_err(error);
            }
            source::Call::VolumeQuery([index, scale]) => {
                return self
                    .context
                    .table
                    .driver_volume_525a8(index, scale)
                    .map_err(error);
            }
            source::Call::ResetCurrent(argument) => source::reset_current(self, argument)?,
            source::Call::CardSync(mode) => {
                return self
                    .context
                    .services
                    .memcard_sync(self.context.table, mode)
                    .map(|v| v as u32)
                    .map_err(error);
            }
            source::Call::Allocate { pc, bytes } => return self.allocate(pc, bytes),
            source::Call::Hud => crate::startup_hud_init::execute_2c7c8(self)?,
            source::Call::SceneReset => crate::startup_loader_prelude::execute_scene_reset(self)?,
            source::Call::Random(_) => {
                let mut rand = crate::math::Rand {
                    seed: self.read(0x62B7C, 0x8B904, 4)?,
                };
                let value = rand.call();
                self.write(0x62B9C, 0x8B904, 4, rand.seed)?;
                return Ok(value);
            }
            source::Call::ResumeSound => self
                .context
                .services
                .pause_drivers(self.context.table, false, |_| {})
                .map_err(error)?,
            source::Call::LoaderFade => crate::startup_fade_state::execute_275d0(self, 2, |_| {})?,
            source::Call::Clear(rect) => self.menu_graphics(
                Operation::ClearImage {
                    rectangle: Rectangle::Local(rect),
                    color: [0; 3],
                    high_bit: false,
                },
                None,
            )?,
            source::Call::Image { name, args } => self.menu_image(name, args)?,
            other => return Err(error(format!("menu loader callee {other:?}"))),
        }
        Ok(0)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> crate::startup_loader_prelude::Owner
    for adapter::Adapter<'_, O>
{
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.read(p, a, 1).map(|v| v as u8)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.write(p, a, w, v)
    }
}
struct ImageBytes {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl Destination for ImageBytes {
    fn write_byte(&mut self, _: u32, a: u32, v: u8) -> Result<bool, ActorError> {
        if let Some(i) = a
            .checked_sub(self.base)
            .and_then(|i| self.bytes.get_mut(i as usize))
        {
            *i = Some(v);
            return Ok(true);
        }
        Ok(false)
    }
}
impl<O: FnMut(sound_sdk_platform::Event)> adapter::Adapter<'_, O> {
    fn menu_graphics(
        &mut self,
        op: Operation,
        image: Option<ImageSource<'_>>,
    ) -> Result<(), ActorError> {
        let session = &mut self.context.session;
        self.context
            .services
            .with_graphics_clock(self.context.table, |clock| {
                session
                    .update(|p| match image {
                        Some(i) => p.graphics.execute_with_image(&mut p.globals, clock, op, i),
                        None => p.graphics.execute(&mut p.globals, clock, op),
                    })
                    .map_err(|e| crate::sound_native_machine::Error::Loading(Box::new(e)))
            })
            .map(|_| ())
            .map_err(error)
    }
    fn read_image_bytes(
        &mut self,
        reader: &mut Reader,
        base: u32,
        bytes: u32,
    ) -> Result<Vec<u8>, ActorError> {
        let mut out = ImageBytes {
            base,
            bytes: vec![None; bytes as usize],
        };
        reader.read(
            self.context.services,
            self.context.table,
            &mut out,
            Read {
                address: base,
                bytes,
                copy_budget: crate::startup_archive_read::copy_budget(bytes)?,
                io_budget: self.input.io,
            },
        )?;
        out.bytes
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error("menu image incomplete"))
    }
    fn upload_menu_transfer(
        &mut self,
        base: u32,
        t: hp2_potter_fe_image::Transfer,
    ) -> Result<(), ActorError> {
        let known = vec![true; t.words.len()];
        let source = ImageSource::new(base, &t.words, &known)?;
        for op in [
            Operation::DrawSync(0),
            Operation::LoadImage {
                rectangle: Rectangle::Local([t.x, t.y, t.w, t.h]),
                pixels: base,
            },
            Operation::DrawSync(0),
        ] {
            self.menu_graphics(op, Some(source))?;
        }
        Ok(())
    }
    fn menu_image(&mut self, name: u32, args: [u32; 8]) -> Result<(), ActorError> {
        let [a1, a2, a3, image_x, image_y, clut_x, clut_y, mode] = args;
        let call = hp2_potter_fe_image::LoaderCall {
            a1,
            a2,
            a3,
            image_x,
            image_y,
            clut_x,
            clut_y,
            mode,
        };
        let name =
            std::ffi::CString::new(self.context.executable.c_string_at(name)?).map_err(error)?;
        let mut reader = Reader::new();
        reader.open_name(
            self.context.services,
            self.context.table,
            self.context.session,
            &name,
            self.input.io,
        )?;
        let size = u32::try_from(call.image_read_len().map_err(error)?).map_err(error)?;
        let base = self
            .context
            .table
            .allocate_scene_observed(size, 0x11A60, |e| self.construction.allocations.push(e))
            .map_err(error)?;
        let clut = call
            .clut_read_len()
            .map(|n| self.read_image_bytes(&mut reader, base, n as u32))
            .transpose()?;
        if let Some(clut) = call.clut_transfer(clut.as_deref()).map_err(error)? {
            self.upload_menu_transfer(base, clut.transfer)?;
        }
        let image = self.read_image_bytes(&mut reader, base, size)?;
        for transfer in call.image_transfers(&image).map_err(error)? {
            self.upload_menu_transfer(base, transfer)?;
        }
        reader.close(self.context.services, self.context.table, self.input.io)?;
        self.context
            .table
            .rollback_scene_address_observed(
                call.free_pointer(base).map_err(error)?,
                0x11D44,
                |e| self.construction.allocations.push(e),
            )
            .map_err(error)?;
        Ok(())
    }
}
