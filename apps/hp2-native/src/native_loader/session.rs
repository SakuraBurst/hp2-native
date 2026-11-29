//! Host session that constructs US.GAM only after SLUS reaches BIOS Exec.
use super::*;
#[cfg(feature = "desktop")]
use crate::frame::Framebuffer;
use crate::{
    json::Json,
    player_preview::{Pad, PlayerPreview, SceneWorld, presentation::Options},
};
/// A display readback retaining the source's channel precision and pixel width.
pub enum Picture {
    ///512x240 raw RGB5 words from the ordinary sixteen-bit display.
    Rgb5(Vec<u16>),
    ///320x240 packed RGB24 bytes from the movie display.
    Rgb24(Vec<u8>),
}
impl Picture {
    /// Source pixel width.
    pub fn width(&self) -> u32 {
        match self {
            Self::Rgb5(_) => 512,
            Self::Rgb24(_) => 320,
        }
    }
    /// Native bytes with no RGB24-to-RGB5 conversion.
    pub fn bytes(&self) -> Vec<u8> {
        match self {
            Self::Rgb5(words) => words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            Self::Rgb24(bytes) => bytes.clone(),
        }
    }
    /// Host RGBA8 presentation, preserving all eight movie channel bits.
    pub fn rgba8(&self) -> Vec<u8> {
        match self {
            Self::Rgb5(words) => words.iter().flat_map(|&w| crate::frame::rgba8(w)).collect(),
            Self::Rgb24(bytes) => bytes
                .chunks_exact(3)
                .flat_map(|b| [b[0], b[1], b[2], 255])
                .collect(),
        }
    }
    /// Storage format identifier.
    pub fn format(&self) -> &'static str {
        match self {
            Self::Rgb5(_) => "rgb5-le",
            Self::Rgb24(_) => "rgb24",
        }
    }
}
impl Loader {
    /// Reads the current display without moving the source, devices or stream.
    pub fn picture(&self) -> Result<Picture, ActorError> {
        if self.read(0, 0x1110AC, 1)? != 0 {
            self.rgb24().map(Picture::Rgb24)
        } else {
            self.rgb5().map(Picture::Rgb5)
        }
    }
}
pub(crate) struct Session {
    pub(crate) loader: Loader,
    pub(crate) game: Option<PlayerPreview>,
    pub(crate) options: Options,
    cue: std::path::PathBuf,
    window: bool,
}
impl Session {
    pub(crate) fn new(cue: &Path, options: Options, window: bool) -> Result<Self, String> {
        Ok(Self {
            loader: Loader::new(cue).map_err(|e| e.to_string())?,
            game: None,
            options,
            cue: cue.to_owned(),
            window,
        })
    }
    pub(crate) fn step(&mut self, pad: Pad, delta: u32) -> Result<Vec<[i16; 2]>, String> {
        if let Some(game) = &mut self.game {
            game.step_plain(pad, delta).map_err(|e| e.to_string())?;
            Ok(game.take_audio())
        } else {
            self.loader.step(delta).map_err(|e| e.to_string())?;
            let mut pcm = self.loader.take_audio();
            if self.loader.phase() == Phase::Complete {
                let mut game =
                    PlayerPreview::load_after_loader(&self.cue).map_err(|e| e.to_string())?;
                game.configure_memory_card(&self.options.memory_card, self.window)
                    .map_err(|e| e.to_string())?;
                pcm.extend(game.take_audio());
                self.game = Some(game);
            }
            Ok(pcm)
        }
    }
    pub(crate) fn picture(&self, rule: hp2_psx_gpu_subset::ClutRule) -> Result<Picture, String> {
        if let Some(game) = &self.game {
            game.render(rule)
                .map(|f| Picture::Rgb5(f.words().to_vec()))
                .map_err(|e| e.to_string())
        } else {
            self.loader.picture().map_err(|e| e.to_string())
        }
    }
    // BIOS Exec starts the ordinary root's native timing epoch. Diagnostics retain
    // both actually produced edge counts; the SLUS software callback counter is frozen.
    fn vblanks(&self) -> Result<u64, String> {
        let game = if let Some(game) = &self.game {
            let SceneWorld::Native(n) = &game.world;
            n.parts
                .vm
                .sound_owner()
                .ok_or("US.GAM sound owner missing")?
                .services()
                .platform()
                .backend()
                .clock()
                .edges()
        } else {
            0
        };
        self.loader
            .vblanks()
            .checked_add(game)
            .ok_or_else(|| "loader session VBlank count exhausted".into())
    }
    pub(crate) fn state(&self, frame: u64) -> Result<Json, String> {
        let mut fields = vec![
            ("frame".into(), frame.into()),
            ("vblank".into(), self.vblanks()?.into()),
            (
                "loader_phase".into(),
                format!("{:?}", self.loader.phase()).into(),
            ),
            ("movie_frame".into(), self.loader.movie_frame().into()),
        ];
        if let Some(game) = &self.game {
            fields.extend([
                ("scene_frames".into(), game.frames.into()),
                (
                    "room".into(),
                    game.room_state_json().map_err(|e| e.to_string())?,
                ),
                (
                    "dialogue".into(),
                    game.dialogue_state_json().map_err(|e| e.to_string())?,
                ),
            ]);
            {
                let SceneWorld::Native(n) = &game.world;
                fields.push((
                    "mode".into(),
                    n.parts
                        .world
                        .engine
                        .word(0x7DBB8)
                        .map_err(|e| e.to_string())?
                        .into(),
                ));
            }
        }
        Ok(Json::Obj(fields))
    }
    pub(crate) fn features(&self) -> hp2_psx_spu::Features {
        let mut f = self.loader.audio_features().clone();
        if let Some(game) = &self.game {
            let g = game.audio_features();
            f.sweep |= g.sweep;
            f.noise |= g.noise;
            f.pitch_modulation |= g.pitch_modulation;
            f.reverb_voices |= g.reverb_voices;
            f.reverb_volume |= g.reverb_volume;
            f.reverb |= g.reverb;
            f.cd_audio |= g.cd_audio;
        }
        f
    }
    #[cfg(feature = "desktop")]
    pub(crate) fn framebuffer(picture: &Picture) -> Result<Framebuffer, String> {
        let Picture::Rgb5(words) = picture else {
            return Err("RGB24 is not an RGB5 framebuffer".into());
        };
        Framebuffer::from_words(words).ok_or_else(|| "RGB5 display size".into())
    }
}
