//! Source101FE0 raw sixteen-bit branch, mode5 uploads to both draw buffers.
use super::*;
use hp2_potter_actors::startup_graphics_device::Clock as _;
use std::ffi::CStr;
pub(super) struct Image {
    base: u32,
    copied: u32,
    legal: bool,
}
impl Loader {
    pub(super) fn begin_image(&mut self, legal: bool) -> Result<Image, ActorError> {
        let query: &CStr = if legal { c"LEGAL.IMG" } else { c"HOGWARTS.IMG" };
        //1007D4/10B10's confirmed original twelve-byte lookup is shared by ArchiveIndex.
        let index = hp2_potter_archive::ArchiveIndex::parse(&self.directory).map_err(error)?;
        let offset = index
            .lookup(query)
            .ok_or_else(|| error(format!("archive image {query:?} missing")))?
            .data_offset();
        //101FE0 a1=10000 selects two bytes/pixel,512x240; no palette/RLE branch is taken.
        let base = self.allocate(512 * 240 * 2)?;
        //1007D4 selects the archive extent and records the intra-sector byte skip.
        let sector = self.data_file.extent_lba().wrapping_add(offset >> 11);
        self.store(0x10088C, 0x11116C, 4, 0)?;
        if sector != self.read(0x100898, 0x111164, 4)? {
            self.store(0x1008CC, 0x111164, 4, sector)?;
            self.store(0x1008D4, 0x111184, 4, 1)?;
            self.store(0x1008E4, 0x11115C, 4, 0)?;
            self.store(0x1008F0, 0x111160, 4, 2048 - (offset & 2047))?;
            self.cd
                .command(&mut self.clock, &mut self.memory, 14, Some(&[0x80]), true)?;
            if self.read(0x100910, 0x111170, 4)? != 0 {
                return Err(error("100920 archive interleave VSync(4) branch"));
            }
        } else {
            self.store(0x1008B4, 0x11115C, 4, 0)?;
            self.store(0x1008C0, 0x111160, 4, 2048 - (offset & 2047))?;
        }
        self.cd.callback(0x100588)?;
        self.clock.register_dma_callback(3, 0x10062C)?;
        if self.read(0x1009D4, 0x111184, 4)? != 0 {
            self.cd.restart_archive(&mut self.clock, &mut self.memory)?;
        }
        self.cd.ready.clear();
        Ok(Image {
            base,
            copied: 0,
            legal,
        })
    }
    pub(super) fn image_vblank(&mut self, image: &mut Image) -> Result<bool, ActorError> {
        self.cd.ready.clear();
        while image.copied < 512 * 240 * 2 {
            let copied = self.cd.copy_available(
                &mut self.clock,
                &mut self.memory,
                image.base + image.copied,
                512 * 240 * 2 - image.copied,
            )?;
            if copied == 0 {
                break;
            }
            image.copied += copied;
        }
        if image.copied != 512 * 240 * 2 {
            return Ok(false);
        }
        let buffer = self.read(0x1022F8, 0x1110A8, 4)?;
        for current in [buffer, buffer ^ 1] {
            let x = self.read(0x10231C, 0x111220 + current * 92, 2)? as u16;
            let y = self.read(0x10232C, 0x111222 + current * 92, 2)? as u16;
            self.gpu(Operation::DrawSync(0))?;
            self.gpu(Operation::LoadImage {
                rectangle: hp2_potter_actors::startup_gpu_upload::Rectangle::Local([
                    x, y, 512, 240,
                ]),
                pixels: image.base,
            })?;
            self.gpu(Operation::DrawSync(0))?;
        }
        //10095C closes the archive callbacks;100560 rolls back to allocation base.
        // The lower bound is inclusive in the shared allocator.
        self.cd.callback(0)?;
        self.clock.register_dma_callback(3, 0)?;
        self.rollback_image(image.base)?;
        if image.legal {
            self.mark(0x100260);
            self.wait_until = Some(self.counter()?.wrapping_add(240));
            self.phase = Phase::Legal;
        } else {
            self.mark(0x1002B4);
            self.phase = Phase::Exec;
        }
        Ok(true)
    }
    fn rollback_image(&mut self, base: u32) -> Result<(), ActorError> {
        // The image's allocation checkpoint is retained before allocation, not guessed afterward.
        let token = self
            .image_checkpoint
            .take()
            .ok_or_else(|| error("image allocation checkpoint missing"))?;
        if token.cursor() != base {
            return Err(error("image rollback pointer differs from101FE0 v0"));
        }
        self.allocator.rollback(token);
        self.store(0x1004FC, 0x111118, 4, self.allocator.state().cursor)
    }
}
