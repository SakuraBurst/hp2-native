//! One-time materialization of the actual loader/constructor owners into World.
use super::*;
use crate::{
    actor::Block,
    initial_objects::{GuestObjectLayout, InitialWorldInputs},
    lights::Lights,
    math::{Rand, Tables},
    world::{GuestMap, World},
};
use std::{collections::BTreeMap, rc::Rc};

/// Completed storage handoff. This is not proof that the startup scripts or ordinary frame ran.
/// The caller moves these owners into the retained VM and continues its same sound services.
pub struct WorldOwners {
    /// Actual immutable inputs read by the same native loader, retained for presentation.
    pub presentation: PresentationResources,
    /// Original constructor, scheduler and lifecycle owner.
    pub initial: crate::initial_objects::InitialState,
    /// Actual resources, objects, frame heap, UI, effects and bound current-history ledger.
    pub world: World,
    /// Actual LPSX resource table and language payloads.
    pub resources: crate::initial_resource_owner::InitialResourceOwner,
    /// Immutable DPSX image captured by the actual reader, for new script attachment metadata.
    pub script_image: crate::startup_dpsx_construction::ResourceImage,
    /// Actual source-created pool coordinates, retained for dynamic script attachments.
    pub object_layout: GuestObjectLayout,
    /// Actual loader font/glyph cache, never recreated from UNIF.
    pub text: crate::startup_native_text::NativeText,
    /// Actual checked language table.
    pub language: crate::startup_language_text::LanguageText,
    /// Actual GPU, queues and packet device.
    pub graphics: GraphicsDevice,
    /// Unconsumed physical scratch/residue. Every span now owned by World rejects access here.
    pub remaining_physical: crate::startup_tpsx_construction::Payload,
    /// Completed loader callback stores, unchanged by this handoff.
    pub loading_stores: Vec<Store>,
}
/// Immutable source inputs produced by the same native loader, never a second WAD load.
#[derive(hp2_checkpoint::Snapshot)]
pub struct PresentationResources {
    /// Actual texture chunk read.
    pub textures: crate::startup_tpsx_construction::ResourceImage,
    /// Actual portal chunk read.
    pub port: crate::startup_finish_construction::PortImage,
    /// Actual native stream's header observations.
    pub manifest: crate::startup_wad_chunks::ReadManifest,
}
impl WorldOwners {
    /// Checks the retained constructor/World/current capabilities before attaching runtime services.
    pub fn check_owners(&self, level: &LevelState) -> Result<(), ActorError> {
        self.initial.check_installed_world(&self.world)?;
        if !self.initial.has_bound_level(level) {
            return Err(error("foreign runtime current owner"));
        }
        self.world.check_history_owner(Some(level))
    }
}
impl Construction {
    /// Actual materialized World, including a retained partial handoff failure.
    pub const fn world(&self) -> Option<&World> {
        self.world.as_ref()
    }

    /// Move constructor, resource and scalar storage without running any reset, callback or frame.
    /// Missing/foreign inputs fail before detaching the loading callback or moving any owner.
    pub fn materialize<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        input: WorldInputs,
    ) -> Result<(), ActorError> {
        if self.terminal || self.world.is_some() || self.main_init.is_none() {
            return Err(error(
                "World transfer repeated, terminal or before main initialization",
            ));
        }
        let pools = self
            .pools
            .as_ref()
            .ok_or_else(|| error("missing constructors"))?;
        if !pools.constructors_complete()
            || pools.constructors_terminal()
            || !pools.loaded.physical.belongs_to(context.session)
            || !pools.loaded.level.matches(&context.level.owner_key())
        {
            return Err(error("incomplete or foreign World transfer owners"));
        }
        context.session.check_live()?;
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        if context.services.platform().backend().loading_watchdog() != 0 {
            return Err(error("World transfer while loading callback enabled"));
        }
        let resources = self
            .resources
            .as_ref()
            .ok_or_else(|| error("resource adoption missing"))?;
        self.runtime_objects
            .as_ref()
            .ok_or_else(|| error("graphics/UI adoption missing"))?;
        let transform = pools
            .transform_word_0c
            .ok_or_else(|| error("actual constructor temporary missing"))?;
        let tables = Tables::new(context.executable)?;
        let lights = Lights::new(&resources.decoded)?;
        let mut scalars = context.session.inspect(|p| {
            p.text.loaded()?;
            scalars::Scalars::prepare(&p.globals, pools, context.level, context.executable, &input)
        })??;
        let report = pools.report;
        let packets = self
            .allocations
            .iter()
            .filter_map(|e| match e {
                SoundAllocatorEvent::Allocation {
                    caller_pc,
                    returned_cursor,
                    aligned_bytes,
                    ..
                } if matches!(
                    *caller_pc,
                    0x13C20 | 0x13C54 | 0x13C70 | 0x13C88 | 0x13C98 | 0x13CAC
                ) =>
                {
                    Some((*returned_cursor, *aligned_bytes))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let [first, second] = packets.as_slice() else {
            return Err(error("actual packet allocation history missing"));
        };
        context.session.inspect(|p| -> Result<(), ActorError> {
            for (a, v) in [
                (0x80330, first.0),
                (0x80334, second.0),
                (0x7E524, report.pairs),
                (0x7E52C, report.pair_count),
                (0x7E528, 0),
            ] {
                if p.globals.read(0, a, 4)? != v {
                    return Err(error(format!("changed allocation selector{a:X}")));
                }
            }
            Ok(())
        })??;
        let pair_len = report
            .pair_count
            .checked_mul(8)
            .ok_or_else(|| error("pair size"))?;
        let pair_storage = crate::pairs::NativeStorage::adopt(
            report.pairs,
            pools.loaded.physical.view(report.pairs, pair_len)?,
        )?;
        let mut ui_spans = packets.clone();
        for e in &self.allocations {
            if let SoundAllocatorEvent::Allocation {
                caller_pc: 0x13164,
                returned_cursor,
                aligned_bytes,
                ..
            } = e
            {
                ui_spans.push((*returned_cursor, *aligned_bytes));
            }
        }
        if context
            .session
            .inspect(|p| p.globals.read(0, 0x7DBB8, 4))??
            == 8
        {
            for (cell, bytes) in [(0x7F3AC, 0x288), (0x7FBFC, 0x3CC)] {
                let address = context.session.inspect(|p| p.globals.read(0, cell, 4))??;
                ui_spans.push((address, bytes));
            }
        }
        let mut packet_bytes = Vec::new();
        for &(a, n) in &ui_spans {
            packet_bytes.push(pools.loaded.physical.view(a, n)?);
        }
        if pools.history.as_ref().and_then(|h| h.pending()).is_none()
            || !pools.initial.has_bound_level(context.level)
        {
            return Err(error("actual current history unavailable"));
        }
        pools
            .history
            .as_ref()
            .ok_or_else(|| error("history missing"))?
            .check_pre_world(&pools.initial, context.level)?;
        let heap_base = pools
            .initial
            .attached_frames()
            .and_then(|f| f.guest_base_address())
            .ok_or_else(|| error("actual frames missing"))?;
        // Task 038: a nonempty TPSX animation table (already initialized by 23D5C) moves with its
        // actual data-word count (the word published at 18190, eight bytes before the table).
        let animation_count = context.session.inspect(|p| {
            p.globals
                .read(0, crate::startup_tpsx_animation::COUNT_ADDRESS, 4)
        })??;
        let animation = if animation_count != 0 {
            let table = context.session.inspect(|p| {
                p.globals
                    .read(0, crate::startup_tpsx_animation::TABLE_ADDRESS, 4)
            })??;
            let words = pools
                .loaded
                .physical
                .view(table.wrapping_sub(8), 4)?
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| error("unknown TPSX animation word count"))?;
            let words = u32::from_le_bytes(
                words
                    .try_into()
                    .map_err(|_| error("TPSX animation word count width"))?,
            );
            let len = words
                .checked_mul(4)
                .ok_or_else(|| error("TPSX animation table size"))?;
            let bytes = pools
                .loaded
                .physical
                .view(table, len)?
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| error("unknown TPSX animation byte"))?;
            Some((table, len, bytes))
        } else {
            None
        };
        let mut spans = ui_spans.clone();
        spans.push((report.pairs, pair_len));
        if let Some((table, len, _)) = &animation {
            spans.push((*table, *len));
        }
        pools.loaded.physical.check_release_spans(&spans)?;
        // From this point failures are terminal and every moved object remains in Construction.
        let result = (|| {
            drop(context.services.take_loading_service().map_err(error)?);
            self.loading_parts = Some(context.session.take_parts()?);
            let parts = self
                .loading_parts
                .as_mut()
                .ok_or_else(|| error("loading outputs missing"))?;
            let pools = self
                .pools
                .as_mut()
                .ok_or_else(|| error("constructors moved"))?;
            pools.loaded.physical.release_spans(&spans)?;
            // Prior loading packets can overlap subsequently loaded resources. Physical typed
            // owners won that lifetime; never retain their stale scalar aliases in Engine.words.
            parts.globals.retire(
                pools.loaded.physical.base(),
                pools.loaded.physical.bytes().len() as u32,
            );
            for ((base, _), bytes) in ui_spans.iter().zip(packet_bytes) {
                for (offset, byte) in bytes.into_iter().enumerate() {
                    if let Some(byte) = byte {
                        parts
                            .globals
                            .write(0, *base + offset as u32, 1, u32::from(byte))?;
                    }
                }
            }
            let globals = std::mem::take(&mut parts.globals);
            scalars.install_words(globals);
            let frames = pools.initial.detach_frames().map_err(error)?;
            let resources = self
                .resources
                .take()
                .ok_or_else(|| error("resources moved"))?;
            let objects = self
                .runtime_objects
                .take()
                .ok_or_else(|| error("runtime objects moved"))?;
            scalars.engine.ui_contexts = Some(objects.ui);
            self.world = Some(World {
                lifecycle: crate::startup_lifecycle::WorldOwner::from_loaded_sound(
                    context.table.context().identity(),
                ),
                dpsx: resources.dpsx,
                relocations: resources.decoded.relocations.clone(),
                dpsx_state: BTreeMap::new(),
                packet_spans: packets.clone(),
                tables,
                exe: context.executable.clone(),
                objects: Vec::new(),
                object_order: Vec::new(),
                actors: Vec::new(),
                heap: Block::from_frame_blocks(frames, "actual loader frame owner"),
                vmg: std::mem::replace(
                    &mut pools.vm_globals,
                    Block::unknown(0, "moved VM globals"),
                ),
                rand: Rand {
                    seed: scalars.random,
                },
                engine: scalars.engine,
                interaction: input.legacy_interaction,
                progress_history: None,
                property_98: scalars.property,
                guest: GuestMap {
                    dpsx_base: pools.loaded.dpsx.allocation,
                    dpsx_len: pools.loaded.geometry.bytes().len() as u32,
                    heap_base,
                    objects: Vec::new(),
                },
                player: scalars.player.unwrap_or(usize::MAX),
                camera: scalars.camera.unwrap_or(usize::MAX),
                sound: Vec::new(),
                light_requests: Vec::new(),
                world_light_requested: false,
                record_requests: Vec::new(),
                effects: Some(objects.effects),
                world_header: Some(resources.decoded.world_header as u32),
                rng_input: None,
                rng_log: None,
                rng_actor: None,
                geometry: None,
                visibility: Rc::new(resources.visibility),
                static_world: Rc::new(resources.decoded),
                static_cell_marks: resources.cell_marks,
                lights: Rc::new(lights),
                materials: resources.materials,
                pairs: crate::pairs::Pairs {
                    native: Some(pair_storage),
                    mask: scalars.pair_mask,
                    ..Default::default()
                },
                frame_tail: scalars.tail,
            });
            let world = self.world.as_mut().ok_or_else(|| error("World missing"))?;
            if let Some((table, _, bytes)) = animation {
                world.materials.adopt_animation(table, bytes)?;
            }
            pools.initial.install_initial_world(
                world,
                GuestObjectLayout {
                    primary_base: report.primary,
                    secondary_base: report.secondary,
                },
                InitialWorldInputs {
                    transform_word_0c: Some(transform as u32),
                },
            )?;
            pools
                .history
                .as_mut()
                .ok_or_else(|| error("history moved"))?
                .install(&mut pools.initial, world, context.level)
        })();
        self.terminal = result.is_err();
        result
    }

    /// Consume the completed storage handoff once. This does not create a second World.
    pub fn into_world_owners(mut self) -> Result<WorldOwners, Box<Self>> {
        if self.terminal
            || self.world.is_none()
            || self.loading_parts.is_none()
            || self.pools.is_none()
        {
            return Err(Box::new(self));
        }
        let (pools, mut parts, world) = match (
            self.pools.take(),
            self.loading_parts.take(),
            self.world.take(),
        ) {
            (Some(pools), Some(parts), Some(world)) => (pools, parts, world),
            (pools, parts, world) => {
                self.pools = pools;
                self.loading_parts = parts;
                self.world = world;
                return Err(Box::new(self));
            }
        };
        let Some(text) = parts.text.take_loaded() else {
            self.pools = Some(pools);
            self.loading_parts = Some(parts);
            self.world = Some(world);
            return Err(Box::new(self));
        };
        Ok(WorldOwners {
            presentation: PresentationResources {
                textures: pools.loaded.textures,
                port: pools.loaded.port,
                manifest: pools.loaded.read_manifest,
            },
            object_layout: GuestObjectLayout {
                primary_base: pools.report.primary,
                secondary_base: pools.report.secondary,
            },
            initial: pools.initial,
            world,
            resources: pools.loaded.resources,
            script_image: pools.loaded.geometry,
            text,
            language: parts.language,
            graphics: parts.graphics,
            remaining_physical: pools.loaded.physical,
            loading_stores: parts.stores,
        })
    }
}
