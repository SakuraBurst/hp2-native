//! Native scene construction and transitions from the checked US.GAM root.
mod entry;
mod frame;
mod reload;
use hp2_potter_actors::{
    ActorError, initial_objects::GuestObjectLayout, level_state::LevelState,
    sound_native_startup::Services, sound_native_table::LiveTable, sound_sdk_platform,
    startup_dpsx_construction::ResourceImage, startup_graphics_device::GraphicsDevice,
    startup_hud_number::DecimalFormat, startup_loaded_scene as loaded,
    startup_loading_service::Session, startup_runtime::Parts, startup_wad_chunks as wad,
};
use hp2_potter_static_world::Executable;
pub use reload::Root;
use std::path::Path;
type SoundServices = Services<fn(sound_sdk_platform::Event)>;
/// Source WAD filename selection shared by the loader and immutable presenter metadata.
pub(crate) fn wad_name(
    exe: &Executable,
    args: [u32; 4],
) -> Result<String, hp2_potter_static_world::WorldError> {
    use hp2_potter_static_world::WorldError;
    match args[3] {
        0 => hp2_potter_static_world::level_wad_name(exe, args[0], args[1], args[2]),
        3 => {
            let format = exe.c_string_at(0x7CD28)?;
            let suffix = exe.c_string_at(0x7CD38)?;
            if format != "T%1dI%1dM%03d" || suffix != ".WAD" {
                return Err(WorldError::Executable(
                    "alternate WAD filename format differs from source",
                ));
            }
            if args[0] > 9 || args[1] > 9 || args[2] > 999 {
                return Err(WorldError::Unsupported(
                    "WAD numbers wider than the format's fields",
                ));
            }
            Ok(format!("T{}I{}M{:03}{suffix}", args[0], args[1], args[2]))
        }
        _ => Err(WorldError::Unsupported("alternate WAD filename suffix")),
    }
}

fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native startup: {e}"))
}
/// The source World and mutable startup services, with snapshot owners rebound on restore.
#[derive(hp2_checkpoint::Snapshot)]
pub struct NativeScene {
    /// Same constructor/current/World/VM/driver owners used by every following frame.
    pub parts: Parts,
    script_image: ResourceImage,
    object_layout: GuestObjectLayout,
    scene_arguments: [u32; 4],
    reload_count: u64,
    wad_data_offset: u32,
    presentation: loaded::PresentationResources,
    format: DecimalFormat,
    // Source-read scratch and loader callback diagnostics retain their actual lifetime.
    _remaining_physical: hp2_potter_actors::startup_tpsx_construction::Payload,
    _loading_stores: Vec<hp2_potter_actors::effect_nodes::Store>,
    reload_assets: Option<reload::Assets>,
    #[snapshot(empty)]
    reload_attempt: reload::Transient,
}
impl NativeScene {
    /// Completed native room replacements since the fresh root entry; reset starts at zero.
    pub const fn reload_count(&self) -> u64 {
        self.reload_count
    }
    /// The actual17644 arguments of this resource generation.
    pub const fn scene_arguments(&self) -> [u32; 4] {
        self.scene_arguments
    }
    /// Catalog offset selected by the native archive open.
    pub const fn wad_data_offset(&self) -> u32 {
        self.wad_data_offset
    }
    /// Immutable reads retained from this same native WAD load.
    pub const fn presentation_resources(&self) -> &loaded::PresentationResources {
        &self.presentation
    }
    /// Immutable layout from the actual WAD read, for the existing renderer.
    pub const fn script_image(&self) -> &ResourceImage {
        &self.script_image
    }
    /// Actual pool allocation coordinates; renderer targets must use these, never old RAM addresses.
    pub const fn object_layout(&self) -> GuestObjectLayout {
        self.object_layout
    }
    /// Research-only view of the retained physical loader span; unknown bytes stay `None`.
    #[doc(hidden)]
    pub fn research_physical_view(
        &self,
        address: u32,
        bytes: u32,
    ) -> Result<Vec<Option<u8>>, ActorError> {
        self._remaining_physical.view(address, bytes)
    }
}

fn construct_parts(
    context: wad::Context<'_, fn(sound_sdk_platform::Event)>,
    arguments: [u32; 4],
    wad: &mut Option<wad::Construction>,
    loaded: &mut Option<loaded::Construction>,
) -> Result<(), ActorError> {
    (*wad)
        .as_mut()
        .ok_or_else(|| error("WAD owner moved"))?
        .run(
            wad::Context {
                session: &mut *context.session,
                services: &mut *context.services,
                table: &mut *context.table,
                level: &mut *context.level,
                executable: context.executable,
                reflection: context.reflection,
                font_tables: context.font_tables,
                loading_bar: context.loading_bar,
            },
            wad::Input {
                arguments,
                language: 0,
                operations: 2_000_000,
                copy: hp2_potter_actors::startup_archive_read::CopyBudget::FromLength,
                io: 128,
                ordinary: 128,
                uploads: 4,
            },
        )?;
    let attempt = (*wad).take().ok_or_else(|| error("WAD owner moved"))?;
    let handoff = match attempt.into_handoff() {
        Ok(v) => v,
        Err(prefix) => {
            (*wad) = Some(*prefix);
            return Err(error("incomplete WAD transfer"));
        }
    };
    (*loaded) = Some(loaded::Construction::new(handoff));
    let scene = loaded
        .as_mut()
        .ok_or_else(|| error("scene owner missing"))?;
    let input = loaded::Input {
        transform_word_0c: 0xA7000,
        operations: 100_000,
        io: 128,
    };
    scene.run(
        loaded::Context {
            session: &mut *context.session,
            services: &mut *context.services,
            table: &mut *context.table,
            level: &mut *context.level,
            executable: context.executable,
        },
        input,
    )?;
    if matches!(
        context
            .session
            .inspect(|p| p.globals.read(0x10034, 0x7DBB8, 4))??,
        1 | 4 | 5 | 8 | 10 | 11
    ) {
        scene.run_frontend_entry(
            loaded::Context {
                session: &mut *context.session,
                services: &mut *context.services,
                table: &mut *context.table,
                level: &mut *context.level,
                executable: context.executable,
            },
            input,
        )?;
    }
    scene.run_main_init(
        loaded::Context {
            session: &mut *context.session,
            services: &mut *context.services,
            table: &mut *context.table,
            level: &mut *context.level,
            executable: context.executable,
        },
        input,
    )?;
    scene.adopt_runtime_objects(&mut *context.session, context.level)?;
    scene.adopt_resources(&*context.session, &*context.level, context.executable)?;
    scene.materialize(
        loaded::Context {
            session: &mut *context.session,
            services: &mut *context.services,
            table: &mut *context.table,
            level: &mut *context.level,
            executable: context.executable,
        },
        loaded::WorldInputs {
            screen: crate::level_preview::SCREEN,
            portal_distance_limit: None,
            legacy_interaction: hp2_potter_actors::interaction_state::InteractionState::new(17),
        },
    )
}

impl NativeScene {
    /// Read-only 55CBC view of the actual 1EC18 allocation between marks and PORT.
    /// Immutable loader coordinates bound the span; unknown physical lanes remain unknown.
    pub fn effect_mark_tail(
        &self,
    ) -> Result<Option<hp2_potter_actors::effect_draw::NativeMarkTail>, ActorError> {
        let Some((marks, bytes)) = self.script_image.marks_allocation() else {
            return Ok(None);
        };
        let Some(base) = marks.checked_add(bytes) else {
            return Ok(None);
        };
        let world = &self.parts.world;
        let count = world.engine.word(0x7E024)?;
        let Some(length) = count.checked_mul(8) else {
            return Ok(None);
        };
        if world.engine.word(0x7E11C)? != base
            || base.checked_add(length) != Some(self.presentation.port.report().base)
        {
            return Ok(None);
        }
        // The native frame commits every reached 1EF2C record into this physical owner.
        // Captures only borrow its current known lanes.
        hp2_potter_actors::effect_draw::NativeMarkTail::new(
            base,
            self._remaining_physical.view(base, length)?,
        )
        .map(Some)
    }
}

/// Reopens the immutable boot input after the checkpoint cache verifies the original medium.
pub(crate) fn checkpoint_reflection(
    cue: &Path,
) -> Result<hp2_potter_actors::startup_reflection_image::ReflectionImage, ActorError> {
    entry::reopen_reflection(cue)
}
