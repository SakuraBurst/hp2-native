//! Source340D8 status image upload on the existing UI/CD/GPU owners.
use super::SceneUiService;
use crate::{ActorError, effect_nodes::Store, startup_ui_owner::State};
impl SceneUiService<'_> {
    pub(super) fn read_select_resource(
        &mut self,
        state: &mut State<'_>,
        name: &[u8],
        len: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        self.sound
            .read_paused_ui_resource(
                &mut state.engine.words,
                (name, len),
                &mut |event| {
                    if let crate::sound_native_table::TickEvent::Payload(s) = event {
                        (self.observe.borrow_mut())(super::UiEvent::Sound(
                            crate::startup_native_sound::Event::Group(s),
                        ));
                    }
                },
                observe,
            )
            .map(|_| ())
    }
    pub(super) fn upload(
        &mut self,
        state: &mut State<'_>,
        base: u32,
        rect: [u16; 4],
    ) -> Result<(), ActorError> {
        use crate::startup_graphics_device::{ImageSource, Operation};
        let len = u32::from(rect[2])
            .checked_mul(u32::from(rect[3]))
            .ok_or_else(|| ActorError::Range("Select upload dimensions".into()))?;
        let mut words = Vec::new();
        for i in 0..len {
            words.push(state.engine.words.read(0x61A4C, base + i * 2, 2)? as u16);
        }
        let known = vec![true; words.len()];
        let graphics = self
            .graphics
            .as_mut()
            .ok_or_else(|| ActorError::Range("Select GPU".into()))?;
        self.sound
            .with_graphics_clock(self.world, &self.vm, |clock| {
                let mut graphics = graphics.borrow_mut()?;
                let image = ImageSource::new(base, &words, &known)?;
                graphics.execute_with_image(
                    &mut state.engine.words,
                    clock,
                    Operation::DrawSync(0),
                    image,
                )?;
                graphics.execute_with_image(
                    &mut state.engine.words,
                    clock,
                    Operation::LoadImage {
                        rectangle: crate::startup_gpu_upload::Rectangle::Local(rect),
                        pixels: base,
                    },
                    image,
                )?;
                graphics
                    .execute_with_image(
                        &mut state.engine.words,
                        clock,
                        Operation::DrawSync(0),
                        image,
                    )
                    .map(|_| ())
            })
    }
    pub(super) fn status_image(
        &mut self,
        state: &mut State<'_>,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        if state.read(0x340E0, 0x7E374, 1)? as i8 == 1 {
            return Ok(());
        }
        for (pc, a, v) in [
            (0x34124, 0x7E374, 1),
            (0x3412C, 0x7F724, 0),
            (0x34134, 0x7F728, 255),
        ] {
            state.write(pc, a, 1, v, &mut *observe)?;
        }
        self.read_select_resource(state, b"REPORT.IMG", 0x1900, observe)?;
        let mut p = 0x80FC0;
        for row in 0..3u16 {
            for col in 0..4u16 {
                let i = row * 4 + col;
                for lane in 0..32 {
                    if state.read(0x341A0, p + lane * 2, 2)? == 0x8000 {
                        state.write(0x341B0, p + lane * 2, 2, 0, &mut *observe)?;
                    }
                }
                self.upload(state, p, [768 + i * 16, 255, 16, 1])?;
                if i == 6 {
                    for (step, y, pc) in [(0x484, 432, 0x3422C), (0x1041, 433, 0x34280)] {
                        for j in 0..8u32 {
                            state.write(pc, p + (15 - j) * 2, 2, j * step, &mut *observe)?;
                        }
                        self.upload(state, p, [976, y, 16, 1])?;
                    }
                }
                let small = (1..=3).contains(&i);
                self.upload(
                    state,
                    p + 32,
                    [
                        976 + col * 12,
                        448 + row * 24,
                        if small { 8 } else { 12 },
                        if small { 16 } else { 24 },
                    ],
                )?;
                p += if small { 0x120 } else { 0x260 };
            }
        }
        self.read_select_resource(state, b"WIZPAGE.IMG", 0x820, observe)?;
        self.upload(state, 0x80FC0, [992, 415, 16, 1])?;
        self.upload(state, 0x80FE0, [992, 416, 32, 32])
    }
}

impl SceneUiService<'_> {
    pub(super) fn owned_card_image(
        &mut self,
        state: &mut State<'_>,
        card: u32,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        let name = format!("CARD{card}.IMG");
        self.read_select_resource(state, name.as_bytes(), 0x1A00, observe)?;
        for i in 0..256u32 {
            if state.read(0x32F88, 0x80FC0 + i * 2, 2)? == 0x8000 {
                state.write(0x32F98, 0x80FC0 + i * 2, 2, 0, &mut *observe)?;
            }
        }
        self.upload(state, 0x80FC0, [768, 255, 256, 1])?;
        self.upload(state, 0x811C0, [976, 448, 48, 64])
    }
}
