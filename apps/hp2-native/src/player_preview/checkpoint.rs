//! Complete native state transfer for the explicit native gameplay entries.
//! No host address, file descriptor, reference continuation or presentation pair crosses processes.
use super::*;
use hp2_checkpoint::{Decoder, Encoder, Snapshot};

const STRINGS: &[&str] = hp2_checkpoint::snapshot_strings!("../../crates");
mod after_match;
mod apothecary;
mod aragog;
mod arthur;
mod barrels;
mod boomslang;
mod boot;
mod brewing;
pub mod cache;
mod car;
mod card;
mod castle;
mod chamber_entry;
mod chamber_slide;
mod chamber_tunnels;
mod common_room;
mod courtyard;
mod credits;
mod dark_forest;
mod deathday;
mod duel;
mod dwarf_chase;
mod floo;
mod forest;
mod front_door;
mod garden;
mod ginny;
mod gloves;
mod herbology;
mod lockhart;
mod lockhart_duel;
mod lumos;
mod match_intro;
mod menagerie;
mod menu;
mod myrtle;
mod polyjuice;
mod potions;
mod preparation;
mod quidditch;
mod slug;
mod slytherin;
mod sneak;
mod willow;

/// User-selected native entry and reset policy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Start {
    /// Controlled courtyard after ordinary English first-flag, menu, book and introduction input.
    #[default]
    Courtyard,
    /// SLUS main, EA movie and bootstrap images before the fresh US.GAM root.
    Loader,
    /// Fresh main root, with the language fade-in complete and no checkpoint chain.
    Boot,
    /// Original main menu, accepting input after ordinary pause-menu quit.
    Menu,
    /// Successful native attic route, after the concluding conversation and before barrels.
    AfterAttic,
    /// Successful native barrel lesson, immediately before the courtyard gate.
    AfterBarrels,
    /// Ginny's card collected, at the eastern M007 gate before Arthur.
    AfterCard,
    /// Arthur demonstration complete, before the Wingardium Leviosa lesson.
    AfterArthur,
    /// Leviosa lesson and gloves complete, before the garden door.
    AfterGloves,
    /// Garden complete and twins conversation finished, immediately before the duel arena.
    AfterGarden,
    /// Duel won and Ron's forest conversation finished, with native player control.
    AfterDuel,
    /// First forest complete, at the door request into the Ginny forest.
    AfterForest,
    /// Ginny forest complete, at the request into the Floo course.
    AfterGinny,
    /// Floo and the following storybook complete, at the flying-car request.
    AfterFloo,
    /// Both flying-car sections complete, at the Whomping Willow request.
    AfterCar,
    /// Willow defeated and sorting storybook complete, at the Hogwarts request.
    AfterWillow,
    /// Hogwarts traversed, at the north door request into the library.
    AfterCastle,
    /// Common room traversed, at its western door request into the DADA platforms.
    AfterCommonRoom,
    /// Hermione's next lesson announced, with control in the front courtyard.
    AfterFrontDoor,
    /// Mandrake lesson finished, with control in the grounds courtyard `T1L8M001`.
    AfterHerbology,
    /// Training complete, at the first control frame of Ron's duel in `T1L9M006`.
    AfterQuidditch,
    /// Ron's duel, chase and Hagrid's slug bowl complete; full-health control upstairs in `T1L4M005`.
    AfterSlug,
    /// Lockhart's course and pixie lesson complete; full-health castle control after the exit scenes.
    AfterLockhart,
    /// Peeves defeated and subsequent story scenes complete, with full-health Potions-class control.
    AfterDeathday,
    /// Snape lesson passed, with full health at Hagrid's snowy de-gnoming game.
    AfterPotions,
    /// Snowy de-gnoming won and Boomslang skin earned, with full-health grounds control.
    AfterBoomslang,
    /// Walk to the pitch, Rogue Bludger match entry and commentary done: first broom control in
    /// `T1L9M001` with full health.
    AfterMatchIntro,
    /// Rogue Bludger match won, storybook and the snowy Diagon Alley arrival scenes done: first
    /// stable on-foot control in `T1L3M001` with full health.
    AfterMatch,
    /// Malfoy's scene and the Apothecary pixie game won: free on-foot control back in snowy
    /// Diagon Alley `T1L3M001` with full health.
    AfterApothecary,
    /// Five Menagerie flies collected, with full-health control after the success scene.
    AfterMenagerie,
    /// Polyjuice brewing finished, with full-health control in Myrtle's bathroom.
    AfterBrewing,
    /// Draco defeated and Polyjuice drunk: full-health Goyle control in T1L6M008.
    AfterPolyjuice,
    /// Slytherin chase and Malfoy conversation complete, at the full-health bathroom request.
    AfterSlytherin,
    /// Myrtle survived without damage, with stable full-health corridor control.
    AfterMyrtle,
    /// Lumos learned and its platform course complete, at the full-health night-scene request.
    AfterLumos,
    /// Dwarf chase survived without damage, at the full-health storybook request.
    AfterDwarfChase,
    /// Night stealth and Ron's scene complete: first stable full-health Forest control.
    AfterSneak,
    /// Forbidden Forest complete: first stable full-health control after Aragog's introduction.
    AfterDarkForest,
    /// Aragog defeated and story scenes complete: full-health control in the upper Hogwarts corridor.
    AfterAragog,
    /// Lockhart and Myrtle scenes complete: full-health control on the Chamber slide.
    AfterChamberEntry,
    /// Full-health control after the Chamber slide and Lockhart introduction.
    AfterChamberSlide,
    /// Lockhart defeated: stable full-health control after the rockfall and dialogue.
    AfterLockhartDuel,
    /// Tunnels completed: full-health control after the Basilisk introduction.
    AfterChamberTunnels,
    /// Ending and book replay complete: ordinary frog/potion healing and full-health common-room control.
    AfterCredits,
}
impl Start {
    /// Exact CLI/manifest value.
    pub fn name(self) -> &'static str {
        match self {
            Self::Courtyard => "courtyard",
            Self::Loader => "loader",
            Self::Boot => "boot",
            Self::Menu => "menu",
            Self::AfterAttic => "after-attic",
            Self::AfterBarrels => "after-barrels",
            Self::AfterCard => "after-card",
            Self::AfterArthur => "after-arthur",
            Self::AfterGloves => "after-gloves",
            Self::AfterGarden => "after-garden",
            Self::AfterDuel => "after-duel",
            Self::AfterForest => "after-forest",
            Self::AfterGinny => "after-ginny",
            Self::AfterFloo => "after-floo",
            Self::AfterCar => "after-car",
            Self::AfterWillow => "after-willow",
            Self::AfterCastle => "after-castle",
            Self::AfterCommonRoom => "after-common-room",
            Self::AfterFrontDoor => "after-front-door",
            Self::AfterHerbology => "after-herbology",
            Self::AfterQuidditch => "after-quidditch",
            Self::AfterSlug => "after-slug",
            Self::AfterLockhart => "after-lockhart",
            Self::AfterDeathday => "after-deathday",
            Self::AfterPotions => "after-potions",
            Self::AfterBoomslang => "after-boomslang",
            Self::AfterMatchIntro => "after-match-intro",
            Self::AfterMatch => "after-match",
            Self::AfterApothecary => "after-apothecary",
            Self::AfterMenagerie => "after-menagerie",
            Self::AfterBrewing => "after-brewing",
            Self::AfterPolyjuice => "after-polyjuice",
            Self::AfterSlytherin => "after-slytherin",
            Self::AfterMyrtle => "after-myrtle",
            Self::AfterLumos => "after-lumos",
            Self::AfterDwarfChase => "after-dwarf-chase",
            Self::AfterSneak => "after-sneak",
            Self::AfterDarkForest => "after-dark-forest",
            Self::AfterAragog => "after-aragog",
            Self::AfterChamberEntry => "after-chamber-entry",
            Self::AfterChamberSlide => "after-chamber-slide",
            Self::AfterLockhartDuel => "after-lockhart-duel",
            Self::AfterChamberTunnels => "after-chamber-tunnels",
            Self::AfterCredits => "after-credits",
        }
    }
    /// Checked CLI selection.
    pub fn parse(text: &str) -> Result<Self, String> {
        match text {
            "courtyard" => Ok(Self::Courtyard),
            "loader" => Ok(Self::Loader),
            "boot" => Ok(Self::Boot),
            "menu" => Ok(Self::Menu),
            "after-attic" => Ok(Self::AfterAttic),
            "after-barrels" => Ok(Self::AfterBarrels),
            "after-card" => Ok(Self::AfterCard),
            "after-arthur" => Ok(Self::AfterArthur),
            "after-gloves" => Ok(Self::AfterGloves),
            "after-garden" => Ok(Self::AfterGarden),
            "after-duel" => Ok(Self::AfterDuel),
            "after-forest" => Ok(Self::AfterForest),
            "after-ginny" => Ok(Self::AfterGinny),
            "after-floo" => Ok(Self::AfterFloo),
            "after-car" => Ok(Self::AfterCar),
            "after-willow" => Ok(Self::AfterWillow),
            "after-castle" => Ok(Self::AfterCastle),
            "after-common-room" => Ok(Self::AfterCommonRoom),
            "after-front-door" => Ok(Self::AfterFrontDoor),
            "after-herbology" => Ok(Self::AfterHerbology),
            "after-quidditch" => Ok(Self::AfterQuidditch),
            "after-slug" => Ok(Self::AfterSlug),
            "after-lockhart" => Ok(Self::AfterLockhart),
            "after-deathday" => Ok(Self::AfterDeathday),
            "after-potions" => Ok(Self::AfterPotions),
            "after-boomslang" => Ok(Self::AfterBoomslang),
            "after-match-intro" => Ok(Self::AfterMatchIntro),
            "after-match" => Ok(Self::AfterMatch),
            "after-apothecary" => Ok(Self::AfterApothecary),
            "after-menagerie" => Ok(Self::AfterMenagerie),
            "after-brewing" => Ok(Self::AfterBrewing),
            "after-polyjuice" => Ok(Self::AfterPolyjuice),
            "after-slytherin" => Ok(Self::AfterSlytherin),
            "after-myrtle" => Ok(Self::AfterMyrtle),
            "after-lumos" => Ok(Self::AfterLumos),
            "after-dwarf-chase" => Ok(Self::AfterDwarfChase),
            "after-sneak" => Ok(Self::AfterSneak),
            "after-dark-forest" => Ok(Self::AfterDarkForest),
            "after-aragog" => Ok(Self::AfterAragog),
            "after-chamber-entry" => Ok(Self::AfterChamberEntry),
            "after-chamber-slide" => Ok(Self::AfterChamberSlide),
            "after-lockhart-duel" => Ok(Self::AfterLockhartDuel),
            "after-chamber-tunnels" => Ok(Self::AfterChamberTunnels),
            "after-credits" => Ok(Self::AfterCredits),
            _ => Err(
                "--start expects menu|courtyard|after-attic|after-barrels|after-card|after-arthur|after-gloves|after-garden|after-duel|after-forest|after-ginny|after-floo|after-car|after-willow|after-castle|after-common-room|after-front-door|after-herbology|after-quidditch|after-slug|after-lockhart|after-deathday|after-potions|after-boomslang|after-match-intro|after-match|after-apothecary|after-menagerie|after-brewing|after-polyjuice|after-slytherin|after-myrtle|after-lumos|after-dwarf-chase|after-sneak|after-dark-forest|after-aragog|after-chamber-entry|after-chamber-slide|after-lockhart-duel|after-chamber-tunnels|after-credits"
                    .into(),
            ),
        }
    }
}

#[derive(Snapshot)]
struct State {
    native: crate::native_startup::NativeScene,
    camera: Camera,
    globals: PassGlobals,
    marks: Vec<u32>,
    selection: SelectionOutput,
    light_requests: Vec<LightRequest>,
    last_dialogue: Vec<(u32, u32, Option<u32>)>,
    sky: Option<hp2_potter_actors::sky::Frame>,
    frames: u64,
    ticks: u64,
    draw_targets: [u32; 3],
    draw_all_models: bool,
}

impl PlayerPreview {
    /// Selected native entry, also used by R and the ordinary window title.
    pub fn start_point(&self) -> Start {
        self.native_start
    }

    /// Restores the fixed versioned cache, preparing it once with ordinary native input if absent.
    pub fn load_after_attic(cue: &Path) -> Result<Self, PlayerError> {
        cache::load(cue, Start::AfterAttic)
    }
    /// Loads the selected supported entry, including the versioned native cache when requested.
    pub fn load_start(cue: &Path, start: Start) -> Result<Self, PlayerError> {
        if start == Start::Loader {
            Err(PlayerError::Continuation(
                "loader requires its SLUS host session before US.GAM".into(),
            ))
        } else if start == Start::Boot {
            boot::run(cue)
        } else {
            cache::load(cue, start)
        }
    }

    /// Loads full diagnostics from the fresh root; checkpoints do not retain earlier events.
    pub fn load_start_traced(cue: &Path, start: Start) -> Result<Self, PlayerError> {
        if start != Start::Boot {
            return Err(PlayerError::Continuation(
                "full diagnostics require the fresh root; use --start boot".into(),
            ));
        }
        boot::run_traced(cue)
    }

    /// Runs the fixed ordinary native pad route without rendering, solely for preparing and
    /// verifying the explicit checkpoint. No gameplay memory/flags or reference state are set.
    #[doc(hidden)]
    pub fn prepare_after_attic(cue: &Path) -> Result<Self, PlayerError> {
        preparation::run(cue)
    }

    /// Exports the actual native owner graph for finite checkpoint verification. The supported
    /// user entry point selects a fixed successful gameplay boundary before calling this codec.
    #[doc(hidden)]
    pub fn native_checkpoint_bytes(&self) -> Result<Vec<u8>, PlayerError> {
        let mut e = Encoder::new();
        self.encode_native_checkpoint(&mut e)?;
        Ok(e.finish())
    }

    /// Encodes the real native graph into a caller's finite diagnostic stream. Subsequent typed
    /// events can share its canonical host identity namespace without persisting host IDs.
    #[doc(hidden)]
    pub fn encode_native_checkpoint(&self, e: &mut Encoder) -> Result<(), PlayerError> {
        let SceneWorld::Native(native) = &self.world;
        if self.native_trace {
            return Err(PlayerError::Continuation(
                "checkpoint requires bounded native diagnostics".into(),
            ));
        }
        native.parts.validate_checkpoint()?;
        let result = (|| -> Result<(), hp2_checkpoint::Error> {
            native.encode(e)?;
            self.camera.encode(e)?;
            self.globals.encode(e)?;
            self.marks.encode(e)?;
            self.selection.encode(e)?;
            self.light_requests.encode(e)?;
            self.last_dialogue.encode(e)?;
            self.sky.encode(e)?;
            self.frames.encode(e)?;
            self.ticks.encode(e)?;
            self.draw_targets.encode(e)?;
            self.draw_all_models.encode(e)
        })();
        result.map_err(|e| PlayerError::Continuation(e.to_string()))?;
        Ok(())
    }

    /// Restores an actual native export onto a fresh graph and checked original medium. Production
    /// cache loading additionally validates schema, asset/engine identities and the fixed boundary.
    #[doc(hidden)]
    pub fn from_native_checkpoint(cue: &Path, bytes: &[u8]) -> Result<Self, PlayerError> {
        let mut decoder = Decoder::new(bytes, STRINGS);
        decoder
            .supply(hp2_potter_actors::sound_native_cd::checkpoint_medium(
                crate::native_sound::DiscSource::open(cue)
                    .map_err(|e| PlayerError::Continuation(e.to_string()))?,
            ))
            .map_err(|e| PlayerError::Continuation(e.to_string()))?;
        decoder
            .supply(crate::native_startup::checkpoint_reflection(cue)?)
            .map_err(|e| PlayerError::Continuation(e.to_string()))?;
        let state =
            State::decode(&mut decoder).map_err(|e| PlayerError::Continuation(e.to_string()))?;
        decoder
            .finish()
            .map_err(|e| PlayerError::Continuation(e.to_string()))?;
        state.native.parts.validate_checkpoint()?;
        let mut level = LevelPreview::load(cue).map_err(PlayerError::Preview)?;
        level
            .adopt_native(&state.native)
            .map_err(PlayerError::Preview)?;
        let assets = Assets::new(
            state.native.script_image().parsed(),
            state.native.script_image().bytes(),
            state.native.parts.world.visibility.environment,
        )?;
        let shapes = Shapes::new(level.executable())?;
        let light_tables = WorldLightTables::new(level.executable())?;
        Ok(Self {
            level,
            world: SceneWorld::Native(Box::new(state.native)),
            native_cue: Some(cue.to_path_buf()),
            memory_card: None,
            native_trace: false,
            audio: Default::default(),
            native_start: Start::Courtyard,
            native_reset: None,
            draw_targets: state.draw_targets,
            draw_all_models: state.draw_all_models,
            last_dialogue: state.last_dialogue,
            sky: state.sky,
            camera: state.camera,
            globals: state.globals,
            assets,
            mode: PlayerRender::Model,
            effects: EffectLayer::On,
            marks: state.marks,
            selection: state.selection.clone(),
            shapes,
            light_tables,
            light_requests: state.light_requests,
            pictures: std::cell::RefCell::default(),
            frames: state.frames,
            ticks: state.ticks,
        })
    }
}

// Each boundary is reached by the ordinary pad route in its module. These are invariants to
// reject a validly encoded graph saved under the wrong start name, never assignments to gameplay.
fn validate_boundary(
    scene: &PlayerPreview,
    start: Start,
    frames: u64,
    wad: &str,
    reloads: u64,
    arguments: [u32; 4],
) -> Result<(), PlayerError> {
    validate_full_health(scene, start)?;
    let SceneWorld::Native(native) = &scene.world;
    if scene.frames != frames
        || scene.level.world.name != wad
        || native.reload_count() != reloads
        || native.scene_arguments() != arguments
    {
        return Err(PlayerError::Continuation(format!(
            "{} invalid boundary: frame {}, WAD {}, reloads {}, args {:?}",
            start.name(),
            scene.frames,
            scene.level.world.name,
            native.reload_count(),
            native.scene_arguments()
        )));
    }
    scene.diagnostic_player()?;
    native.parts.validate_checkpoint()?;
    Ok(())
}

fn validate_full_health(scene: &PlayerPreview, start: Start) -> Result<(), PlayerError> {
    let SceneWorld::Native(native) = &scene.world;
    let memory = native.parts.level.initial_memory().ok_or_else(|| {
        PlayerError::Continuation(format!("{} current memory missing", start.name()))
    })?;
    let health = memory
        .read_current_u32(0x84A7C)
        .map_err(|e| PlayerError::Continuation(e.to_string()))?;
    if health != 0x8000 {
        return Err(PlayerError::Continuation(format!(
            "{} requires full health: {health:#x}, expected 0x8000",
            start.name()
        )));
    }
    Ok(())
}
