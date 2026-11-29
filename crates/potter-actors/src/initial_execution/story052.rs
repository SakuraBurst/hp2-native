//! Storybook `47C24 -> 143DC`, native image IO and page-grid initialization.
use super::*;
mod draw;
mod frame;
use crate::startup_gpu_upload::Rectangle;
use crate::startup_graphics_device::{ImageSource, Operation};
impl InitialVm {
    pub(super) fn execute_story_page(
        &mut self,
        world: &mut World,
        level: &LevelState,
        actor: usize,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        let backwards = site.word & 0xFFFF == 0x203;
        let a = world.actor(actor)?;
        let sp = a.sp.wrapping_sub(1);
        let frame = a.frame;
        let pc = if backwards { 0x47C6C } else { 0x47C38 };
        vm::set_sp_observed(world, actor, site, pc, sp, observer)?;
        let n = (world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? >> 12)
            as i32;
        let mut book = Book {
            vm: self,
            world,
            level,
            observe: &mut |s| observer.store(actor, site, s),
        };
        if backwards {
            book.select_backward(n)
        } else {
            book.select(n)
        }
    }
}
pub(super) struct Book<'a> {
    pub(super) vm: &'a mut InitialVm,
    pub(super) world: &'a mut World,
    pub(super) level: &'a LevelState,
    pub(super) observe: &'a mut dyn FnMut(Store),
}
impl Book<'_> {
    pub(super) fn r(&self, pc: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.world.engine.words.read(pc, a, w)
    }
    pub(super) fn w(&mut self, pc: u32, a: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.world.engine.words.write(pc, a, width, value)?;
        (self.observe)(Store {
            pc,
            address: a,
            width,
            value,
        });
        Ok(())
    }
    pub(super) fn image(&mut self, name: &str, mode: i32) -> Result<(), ActorError> {
        let name = std::ffi::CString::new(name).map_err(|e| ActorError::Range(e.to_string()))?;
        let key = self.vm.owner.key();
        let raw = self
            .vm
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("storybook CD owner".into()))?
            .story_read(self.world, &key, &name)?;
        let (pairs, tail) = raw.bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return Err(ActorError::Range(
                "storybook image has an odd byte count".into(),
            ));
        }
        let mut words = pairs
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>();
        for color in words.iter_mut().take(256) {
            if *color == 0 {
                *color = 0x8000;
            }
        }
        let known = vec![true; words.len()];
        let (palette, image) = if mode < 2 {
            (
                [0x300, if mode == 0 { 0xFF } else { 0x1FF }, 0x100, 1],
                [0x300, if mode == 0 { 0 } else { 0x100 }, 0x100, 0xF0],
            )
        } else {
            ([0x200, 0x1FF, 0x100, 1], [0x2C0, 0x100, 0x10, 0x20])
        };
        self.vm.execute_graphics_image(
            self.world,
            Operation::DrawSync(0),
            ImageSource::new(raw.base, &words, &known)?,
        )?;
        self.upload(raw.base, &words, &known, palette)?;
        self.upload(
            raw.base + 0x200,
            words
                .get(256..)
                .ok_or_else(|| ActorError::Range("storybook pixels".into()))?,
            known
                .get(256..)
                .ok_or_else(|| ActorError::Range("storybook validity".into()))?,
            image,
        )?;
        self.vm
            .sound_owner
            .as_mut()
            .ok_or_else(|| ActorError::Range("storybook CD owner".into()))?
            .story_release(self.world, &key, raw.base, 0x12560)
    }
    fn upload(
        &mut self,
        base: u32,
        words: &[u16],
        known: &[bool],
        rectangle: [u16; 4],
    ) -> Result<(), ActorError> {
        let image = ImageSource::new(base, words, known)?;
        self.vm.execute_graphics_image(
            self.world,
            Operation::LoadImage {
                rectangle: Rectangle::Local(rectangle),
                pixels: base,
            },
            image,
        )?;
        self.vm
            .execute_graphics_image(self.world, Operation::DrawSync(0), image)?;
        Ok(())
    }
    pub(super) fn load(&mut self, mode: i32, n: i32) -> Result<(), ActorError> {
        if self.world.exe.c_string_at(0x7CC38)? != "STORY%ld.IMG"
            || self.world.exe.c_string_at(0x7CC48)? != "PAGE.IMG"
        {
            return Err(ActorError::Range(
                "142DC image format differs from source".into(),
            ));
        }
        match mode {
            0 => {
                let page = self.r(0x1432C, 0x7E148, 4)?;
                self.image(&format!("STORY{page}.IMG"), 1)
            }
            1 => {
                if self.r(0x1434C, 0x7E15C, 1)? == 1 {
                    let page = self.r(0x14364, 0x7E148, 4)?;
                    self.image(&format!("STORY{page}.IMG"), 0)?;
                }
                self.image("PAGE.IMG", 2)
            }
            2 => {
                let page = self.r(0x14398, 0x7E148, 4)?;
                self.image(&format!("STORY{page}.IMG"), 0)
            }
            3 => self.image(&format!("STORY{}.IMG", n.wrapping_sub(1000)), 0),
            _ => Err(ActorError::Range("142DC unknown story mode".into())),
        }
    }
    pub(super) fn select(&mut self, n: i32) -> Result<(), ActorError> {
        match n {
            500 => return self.w(0x143FC, 0x7E15A, 1, 1),
            501 => return self.w(0x14418, 0x7E15A, 1, 0),
            _ => {}
        }
        if n >= 1001 {
            return self.load(3, n);
        }
        if self.r(0x14440, 0x7E14C, 2)? != 0 {
            return Ok(());
        }
        if self.r(0x14454, 0x7E54C, 1)? != 0 {
            self.w(0x14468, 0x7E54C, 1, 0)?;
            self.initialize(0)?;
            self.w(0x14480, 0x7E154, 1, 0)?;
            self.w(0x14488, 0x7E148, 4, n as u32)?;
            self.w(0x14490, 0x7E156, 1, 1)?;
            self.load(1, 0)?;
        } else {
            self.w(0x144A8, 0x7E159, 1, 1)?;
            self.w(0x144B0, 0x7E154, 1, 1)?;
            self.w(0x144B8, 0x7E148, 4, n as u32)?;
            self.load(0, 0)?;
        }
        for (pc, a, width, value) in [
            (0x144CC, 0x7E157, 1, 0),
            (0x144D4, 0x7E14C, 2, 0),
            (0x144DC, 0x7E155, 1, 1),
            (0x144E4, 0x7E158, 1, 1),
        ] {
            self.w(pc, a, width, value)?;
        }
        Ok(())
    }
    fn select_backward(&mut self, page: i32) -> Result<(), ActorError> {
        if self.r(0x144FC, 0x7E14C, 2)? != 0 {
            return Ok(());
        }
        if page % 100 == 0 {
            self.w(0x1454C, 0x7E156, 1, 1)?;
        }
        for (pc, address, width, value) in [
            (0x14558, 0x7E154, 1, 1),
            (0x14560, 0x7E157, 1, 1),
            (0x14568, 0x7E148, 4, page as u32),
            (0x14570, 0x7E14C, 2, 0x800),
            (0x14578, 0x7E155, 1, 0),
            (0x14580, 0x7E158, 1, 1),
            (0x14588, 0x7E159, 1, 1),
        ] {
            self.w(pc, address, width, value)?;
        }
        self.vm
            .execute_graphics(self.world, Operation::DrawSync(0))?;
        self.vm.execute_graphics(
            self.world,
            Operation::MoveImage {
                rectangle: Rectangle::Local([0x300, 0, 0x100, 0x100]),
                x: 0x300,
                y: 0x100,
            },
        )?;
        self.vm
            .execute_graphics(self.world, Operation::DrawSync(0))?;
        Ok(())
    }
    pub(super) fn initialize(&mut self, mode: u32) -> Result<(), ActorError> {
        if mode == 0 {
            let key = self.vm.owner.key();
            let grid = self
                .vm
                .sound_owner
                .as_mut()
                .ok_or_else(|| ActorError::Range("storybook allocator".into()))?
                .story_allocate(self.world, &key, 0xD68, 0x14DD0)?;
            self.w(0x14DDC, 0x7E4BC, 4, grid)?;
            let buffer = self
                .vm
                .sound_owner
                .as_mut()
                .ok_or_else(|| ActorError::Range("storybook allocator".into()))?
                .story_allocate(self.world, &key, 0x14A0, 0x14DE0)?;
            self.w(0x14DF4, 0x7FBEC, 4, buffer)?;
            let map = u32::from(
                self.level
                    .initial_memory()
                    .ok_or_else(|| ActorError::Range("storybook current owner".into()))?
                    .read_current_u8(0x844C4)
                    .map_err(|e| ActorError::Range(e.to_string()))?,
            );
            self.w(0x14E00, 0x7E15B, 1, map)?;
            let (coords, pcs) = match map {
                7 => ([0x7404, 0x170C, 0x58DE], [0x14E14, 0x14E20, 0x14E78]),
                9 => ([0x6798, 0x780, 0x8B92], [0x14E40, 0x14E4C, 0x14E78]),
                _ => ([0xEBBE, 0x3070, 0x19B22], [0x14E64, 0x14E70, 0x14E78]),
            };
            for ((a, v), pc) in [0x7E138, 0x7E13C, 0x7E140].into_iter().zip(coords).zip(pcs) {
                self.w(pc, a, 4, v)?;
            }
        }
        for (pc, a, width, value) in [
            (0x14E80, 0x7E155, 1, 0),
            (0x14E88, 0x7E157, 1, 0),
            (0x14E90, 0x7E14E, 2, 0),
            (0x14E98, 0x7E150, 2, 0),
            (0x14EA0, 0x7E152, 2, 0),
        ] {
            self.w(pc, a, width, value)?;
        }
        self.reset_grid()
    }
    pub(super) fn curve(&self, x: i32) -> Result<i32, ActorError> {
        let sine = self.world.tables.sin(x);
        if x.wrapping_abs() <= 1024 {
            Ok(self
                .world
                .tables
                .square_root0(sine.wrapping_shl(12).wrapping_abs())?
                .wrapping_abs())
        } else {
            Ok((sine.wrapping_abs() >> 1).wrapping_add(2048))
        }
    }
    pub(super) fn reset_grid(&mut self) -> Result<(), ActorError> {
        let base = self.r(0x146F4, 0x7E4BC, 4)?;
        for row in 0..13u32 {
            for col in 0..33u32 {
                let p = base.wrapping_add((row * 33 + col) * 8);
                let x = -2048i32 + (col as i32) * 128;
                self.w(0x14724, p, 2, x as u32)?;
                self.w(0x14728, p + 2, 2, 0)?;
                self.w(0x1472C, p + 4, 2, (-768i32 + (row as i32) * 128) as u32)?;
                let amount = self.r(0x14740, 0x7E14E, 2)? as i16 as i32;
                let y = self.curve(x)?.wrapping_mul(amount) >> 12;
                self.w(0x1475C, p + 2, 2, y as u32)?;
            }
        }
        Ok(())
    }
}
