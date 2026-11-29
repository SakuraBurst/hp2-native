//! Borrowed typed image payload; only actual image transfers can consume unknown halfwords.
use super::*;
use crate::{
    startup_gpu_upload::{self as upload, Rectangle},
    startup_native_text::NativeText,
};

/// Immutable transfer view of the caller's actual image buffer. Ordinary missing scalar memory
/// is never converted into image data. The view remains borrowed through sync/upload/sync.
#[derive(Clone, Copy)]
pub struct ImageSource<'a> {
    base: u32,
    end: u32,
    words: &'a [u16],
    known: &'a [bool],
}
impl<'a> ImageSource<'a> {
    /// Checks a complete, word-aligned source span and its halfword validity.
    /// Any padding halfword actually read by PIO/DMA must also be present in this span.
    pub fn new(base: u32, words: &'a [u16], known: &'a [bool]) -> Result<Self, ActorError> {
        let size = u32::try_from(words.len())
            .ok()
            .and_then(|n| n.checked_mul(2))
            .ok_or_else(|| failure("image span size"))?;
        let end = base
            .checked_add(size)
            .ok_or_else(|| failure("image span overflow"))?;
        if base & 3 != 0
            || size == 0
            || size & 3 != 0
            || end > 0x200000
            || words.len() != known.len()
        {
            return Err(failure("invalid image span/validity"));
        }
        Ok(Self {
            base,
            end,
            words,
            known,
        })
    }
    pub(super) fn contains(self, address: u32) -> bool {
        address >= self.base && address < self.end
    }
    pub(super) fn read(self, address: u32) -> Result<[Option<u16>; 2], dma2::MemoryError> {
        if address & 3 != 0 {
            return Err(dma2::MemoryError::Unaligned);
        }
        let offset = address
            .checked_sub(self.base)
            .ok_or(dma2::MemoryError::OutOfBounds)? as usize
            / 2;
        let mut result = [None; 2];
        for (i, slot) in result.iter_mut().enumerate() {
            let index = offset
                .checked_add(i)
                .ok_or(dma2::MemoryError::OutOfBounds)?;
            let value = *self
                .words
                .get(index)
                .ok_or(dma2::MemoryError::OutOfBounds)?;
            if *self
                .known
                .get(index)
                .ok_or(dma2::MemoryError::OutOfBounds)?
            {
                *slot = Some(value);
            }
        }
        Ok(result)
    }
}
impl GraphicsDevice {
    /// Executes selected loading-bar upload `17D88..17DC4` on the actual queue and GPU.
    /// `resource` is the retained 336-byte `FE2_LBAR.IMG` read by earlier `19428`;
    /// this entry does not execute that archive read or choose the outer state gate.
    pub fn upload_loading_bar(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
        resource: &[u8],
    ) -> Result<(), ActorError> {
        if resource.len() != 0x150 {
            return Err(failure(
                "loading-bar resource must be the 336-byte 19428 output",
            ));
        }
        let (pairs, _) = resource.as_chunks::<2>();
        let words: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        let known = vec![true; words.len()];
        self.sync_upload_sync(
            globals,
            clock,
            Rectangle::Local([960, 460, 12, 14]),
            ImageSource::new(0x7E164, &words, &known)?,
        )
    }

    /// Executes the font palette suffix of `5B054`: actual coordinate loads and
    /// sync/LoadImage/sync. The caller-local palette comes from its zeroing and final `SH -1`;
    /// it is consumed by the real queue/PIO path without an invented stack address.
    /// Physical font/cache initialization before `5B15C` is a separate caller operation in
    /// `startup_font_cache_init`; this suffix does not reset a glyph cache or its dirty flag.
    pub fn initialize_font_palette(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
    ) -> Result<(), ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let result = (|| {
            let x = globals.read(0x5B170, 0x7DCD8, 2)? as u16;
            let y = globals.read(0x5B174, 0x7DCDC, 2)? as u16;
            let rectangle = Rectangle::Local([x.wrapping_sub(16), y.wrapping_add(0x41), 16, 1]);
            let mut adapter = Adapter {
                graphics: self,
                globals,
                clock,
                image: None,
            };
            service::execute_gpu_sync_5e5dc(&mut adapter, 0)?;
            // 657BC zeroes all 32 bytes; 5B074 overwrites the last halfword.
            let palette = [0, 0, 0, 0, 0, 0, 0, 0xFFFF0000];
            upload::execute_load_source_5e888(
                &mut adapter,
                rectangle,
                upload::PixelSource::Local(&palette),
            )?;
            service::execute_gpu_sync_5e5dc(&mut adapter, 0)?;
            Ok(())
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Executes the original font's sync/upload/sync sequence using a typed image buffer.
    /// Successful return means its source buffer is no longer needed by this queue operation.
    /// Any failure is terminal; earlier device, queue and interrupt effects remain intact.
    pub fn sync_upload_sync(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
        rectangle: Rectangle,
        source: ImageSource<'_>,
    ) -> Result<(), ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let result = (|| {
            let mut adapter = Adapter {
                graphics: self,
                globals,
                clock,
                image: Some(source),
            };
            service::execute_gpu_sync_5e5dc(&mut adapter, 0)?;
            upload::execute_load_image_5e888(&mut adapter, rectangle, source.base)?;
            service::execute_gpu_sync_5e5dc(&mut adapter, 0)?;
            Ok(())
        })();
        self.terminal |= result.is_err();
        result
    }
    /// Finishes the caller's actual physical font cache on this GPU. The live `7DB78` pointer
    /// binds its texture buffer for this source call; scalar poison at those addresses is ignored.
    /// Cache dirty/used flags clear only after the real sync/upload/sync returns successfully.
    pub fn finish_loading_font(
        &mut self,
        globals: &mut Globals,
        text: &mut NativeText,
        clock: &mut LoadingClock<'_>,
    ) -> Result<(), ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let result = text.finish_loading_physical_font_with_upload(|transfer, known| {
            self.upload_font_transfer(globals, clock, transfer, known)
        });
        self.terminal |= result.is_err();
        result
    }

    pub(crate) fn finish_bound_font(
        &mut self,
        globals: &mut Globals,
        text: &mut NativeText,
        clock: &mut LoadingClock<'_>,
        owner: (
            &crate::startup_lifecycle::WorldOwner,
            &crate::startup_lifecycle::OwnerKey,
        ),
    ) -> Result<(), ActorError> {
        if self.terminal {
            return Err(failure("terminal owner"));
        }
        let result = text.finish_bound_physical_font_with_upload(owner, |transfer, known| {
            self.upload_font_transfer(globals, clock, transfer, known)
        });
        self.terminal |= result.is_err();
        result
    }

    fn upload_font_transfer(
        &mut self,
        globals: &mut Globals,
        clock: &mut LoadingClock<'_>,
        transfer: hp2_potter_language_frame::Transfer,
        known: Vec<bool>,
    ) -> Result<(), ActorError> {
        // 5B3F0 precedes the source pointer load at5B3FC.
        self.execute(globals, clock, Operation::DrawSync(0))?;
        let base = globals.read(0x5B3FC, 0x7DB78, 4)?;
        let source = ImageSource::new(base, &transfer.words, &known)?;
        let mut adapter = Adapter {
            graphics: self,
            globals,
            clock,
            image: Some(source),
        };
        upload::execute_load_image_5e888(
            &mut adapter,
            Rectangle::Local([transfer.x, transfer.y, transfer.w, transfer.h]),
            base,
        )?;
        service::execute_gpu_sync_5e5dc(&mut adapter, 0)?;
        Ok(())
    }
}
