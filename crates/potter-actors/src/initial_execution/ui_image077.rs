//! Source34930 on the paused UI's same scalar, CD, sound and GPU owners.
use super::SceneUiService;
use crate::{ActorError, effect_nodes::Store, startup_ui_owner::State};
impl SceneUiService<'_> {
    pub(super) fn save_image(
        &mut self,
        state: &mut State<'_>,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        use crate::startup_gpu_upload::Rectangle;
        use crate::startup_graphics_device::{ImageSource, Operation};
        for (pc, address, value) in [
            (0x275AC, 0x7F728, 255),
            (0x275B4, 0x7F724, 0),
            (0x275BC, 0x7E374, 0),
            (0x275C4, 0x7E480, 0),
        ] {
            state.write(pc, address, 1, value, &mut *observe)?;
        }
        let bytes = self.sound.read_paused_ui_image(
            &mut state.engine.words,
            crate::sound_native_tick::Limits {
                nodes: 64,
                callbacks_per_node: 64,
                dispatch: 1024,
            },
            &mut |event| {
                if let crate::sound_native_table::TickEvent::Payload(s) = event {
                    (self.observe.borrow_mut())(super::UiEvent::Sound(
                        crate::startup_native_sound::Event::Group(s),
                    ));
                }
            },
            &mut *observe,
        )?;
        let (pairs, tail) = bytes.as_chunks::<2>();
        if !tail.is_empty() {
            return crate::unsupported("34930 odd image bytes");
        }
        let mut words: Vec<u16> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        for (i, color) in words.iter_mut().take(256).enumerate() {
            if *color == 0x8000 {
                *color = 0;
                state.write(0x349A8, 0x80FC0 + i as u32 * 2, 2, 0, &mut *observe)?;
            }
        }
        let known = vec![true; words.len()];
        let graphics = self
            .graphics
            .as_mut()
            .ok_or_else(|| ActorError::Range("34930 UI graphics missing".into()))?;
        self.sound
            .with_graphics_clock(self.world, &self.vm, |clock| {
                let mut graphics = graphics.borrow_mut()?;
                graphics.execute_with_image(
                    &mut state.engine.words,
                    clock,
                    Operation::DrawSync(0),
                    ImageSource::new(0x80FC0, &words, &known)?,
                )?;
                for (offset, rectangle) in [
                    (0x200u32, [0x3D0, 0x19F, 0x30, 0x60]),
                    (0, [0x300, 0x1FF, 0x100, 1]),
                ] {
                    let start = (offset / 2) as usize;
                    let pixels = words
                        .get(start..)
                        .ok_or_else(|| ActorError::Range("34930 UI pixels".into()))?;
                    let valid = known
                        .get(start..)
                        .ok_or_else(|| ActorError::Range("34930 UI validity".into()))?;
                    let image = ImageSource::new(0x80FC0 + offset, pixels, valid)?;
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
                            rectangle: Rectangle::Local(rectangle),
                            pixels: 0x80FC0 + offset,
                        },
                        image,
                    )?;
                    graphics.execute_with_image(
                        &mut state.engine.words,
                        clock,
                        Operation::DrawSync(0),
                        image,
                    )?;
                }
                Ok(())
            })
    }
}
impl SceneUiService<'_> {
    pub(super) fn tiny_image(
        &mut self,
        state: &mut State<'_>,
        phase: Option<super::SelectRead>,
        observe: &mut dyn FnMut(Store),
    ) -> Result<bool, ActorError> {
        use crate::startup_ui_owner::{Call, Service};
        let phase_value = phase.unwrap_or(super::SelectRead {
            border: false,
            polling: false,
        });
        let polling = phase_value.polling;
        if phase.is_none() {
            self.sound.begin_tiny_ui_read(&state.engine.words)?;
        }
        let result = self.sound.tiny_ui_read_step(polling, phase_value.border)?;
        self.sound.tick_paused_ui(&mut |event| {
            if let crate::sound_native_table::TickEvent::Payload(s) = event {
                (self.observe.borrow_mut())(super::UiEvent::Sound(
                    crate::startup_native_sound::Event::Group(s),
                ));
            }
        })?;
        self.sound.ui_sdk_poll(self.world, &self.vm)?;
        self.sound.ui_zone_from_words(&state.engine.words)?;
        self.call_observed(
            state,
            Call::Gate(crate::startup_ui_gates::Call::PollInput),
            observe,
        )?;
        if polling && result == 5 {
            self.sound
                .finish_tiny_ui_read(&mut state.engine.words, observe)?;
            self.upload_select_image(state, phase_value.border, observe)?;
            if !phase_value.border {
                self.sound.begin_tiny_ui_read(&state.engine.words)?;
                self.select_wait = Some(super::SelectRead {
                    border: true,
                    polling: false,
                });
                return Ok(false);
            }
            self.select_wait = None;
            return Ok(true);
        }
        self.select_wait = Some(super::SelectRead {
            border: phase_value.border,
            polling: polling || result == 4,
        });
        Ok(false)
    }
}

impl SceneUiService<'_> {
    fn upload_select_image(
        &mut self,
        state: &mut State<'_>,
        border: bool,
        observe: &mut dyn FnMut(Store),
    ) -> Result<(), ActorError> {
        use crate::startup_gpu_upload::Rectangle;
        use crate::startup_graphics_device::{ImageSource, Operation};
        if !border {
            for i in 0..16u32 {
                if state.read(0x32E84, 0x80FC0 + i * 2, 2)? == 0x8000 {
                    state.write(0x32E94, 0x80FC0 + i * 2, 2, 0, &mut *observe)?;
                }
            }
        }
        let len = if border { 0x820 } else { 0x120 };
        let mut words = Vec::new();
        for offset in (0..len).step_by(2) {
            words.push(state.engine.words.read(0x61A4C, 0x80FC0 + offset, 2)? as u16);
        }
        let known = vec![true; words.len()];
        let graphics = self
            .graphics
            .as_mut()
            .ok_or_else(|| ActorError::Range("Select GPU missing".into()))?;
        self.sound
            .with_graphics_clock(self.world, &self.vm, |clock| {
                let mut graphics = graphics.borrow_mut()?;
                for (offset, rect) in if border {
                    [(0u32, [992, 415, 16, 1]), (32, [992, 416, 32, 32])]
                } else {
                    [(0u32, [976, 415, 16, 1]), (32, [976, 431, 8, 16])]
                } {
                    let start = (offset / 2) as usize;
                    let pixels = words
                        .get(start..)
                        .ok_or_else(|| ActorError::Range("Select image pixels".into()))?;
                    let valid = known
                        .get(start..)
                        .ok_or_else(|| ActorError::Range("Select image validity".into()))?;
                    let image = ImageSource::new(0x80FC0 + offset, pixels, valid)?;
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
                            rectangle: Rectangle::Local(rect),
                            pixels: 0x80FC0 + offset,
                        },
                        image,
                    )?;
                    graphics.execute_with_image(
                        &mut state.engine.words,
                        clock,
                        Operation::DrawSync(0),
                        image,
                    )?;
                }
                Ok(())
            })
    }
}
