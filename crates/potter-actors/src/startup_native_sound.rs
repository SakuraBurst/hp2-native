//! One retained native sound owner bound to an initial VM and its actual World.
mod card072;
mod card_image073;
mod select078;
mod story052;
mod zone036;
mod zones038;
use crate::sound_native_startup::Services;
use crate::sound_native_table::{LiveTable, StartEvent};
use crate::startup_lifecycle::OwnerKey;
use crate::{ActorError, Site, vm, world::World};

/// A completed sound mutation recorded at its producer, including partial byte validity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Event {
    /// Silenced language-selector read in an actual GPU packet allocation (ADR 0037).
    PacketSelector(crate::sound_native_table::PacketSelectorRead),
    /// Completed DPSX zone row mutation by53088.
    Zone(crate::effect_nodes::Store),
    /// Raw group/list payload write.
    Group(crate::sound_command_storage::Store),
    /// Record, stream, request, context or queue write during 52B80.
    Start(StartEvent),
}

/// Explicit call-local diagnostic coordinates and finite execution limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Inputs {
    /// Original caller-local word passed to the CD SetMode operation, not a RAM snapshot.
    pub parameter_address: u32,
    /// Finite native service cap; exhaustion is an error, never ordinary completion.
    pub io_budget: usize,
}

/// Move-only actual table/SDK/device/voice owners for the initial script service.
/// Its checked resources and initialization are supplied before binding to one World/VM pair.
#[derive(hp2_checkpoint::Snapshot)]
pub struct NativeSound {
    graphics_memory: Option<crate::engine_globals::Globals>,
    table: LiveTable,
    services: Services<fn(crate::sound_sdk_platform::Event)>,
    inputs: Inputs,
    binding: Option<(OwnerKey, OwnerKey)>,
    terminal: bool,
}
impl std::fmt::Debug for NativeSound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeSound")
            .field("binding", &self.binding)
            .field("terminal", &self.terminal)
            .finish_non_exhaustive()
    }
}
fn failure(what: impl std::fmt::Display, site: Option<Site>) -> ActorError {
    ActorError::Unsupported {
        what: format!("native startup sound: {what}"),
        site,
    }
}
type RetiredSoundParts = (LiveTable, Services<fn(crate::sound_sdk_platform::Event)>);
type RejectedRetirement = Box<(NativeSound, ActorError)>;
impl NativeSound {
    pub(crate) fn into_retired_parts(
        mut self,
        world: &World,
        vm: &OwnerKey,
    ) -> Result<RetiredSoundParts, RejectedRetirement> {
        let result = (|| {
            self.check_binding(world, vm)?;
            if !self.table.is_retired() {
                return Err(failure("scene sound not retired", None));
            }
            self.services
                .detach_retired_graphics(&self.table)
                .map_err(|e| failure(e, None))
        })();
        match result {
            Ok(()) => Ok((self.table, self.services)),
            Err(e) => Err(Box::new((self, e))),
        }
    }
    pub(crate) fn leave_scene_call(
        &mut self,
        world: &World,
        call: crate::startup_outer_reload::Call,
        observe: &mut dyn FnMut(crate::sound_native_table::RetireEvent),
    ) -> Result<u32, ActorError> {
        self.check_world(world)?;
        use crate::sound_native_machine::CdCall;
        use crate::startup_outer_reload::Arguments;
        let result = (|| match (call.pc, call.target, call.arguments) {
            (0x10170, 0x60B44, Arguments::One(0)) | (0x10178, 0x60DDC, Arguments::One(0)) => self
                .services
                .cd_call(
                    &mut self.table,
                    if call.target == 0x60B44 {
                        CdCall::CompletionCallback(0)
                    } else {
                        CdCall::SectorCallback(0)
                    },
                    self.inputs.io_budget,
                )
                .map_err(|e| failure(e, None))?
                .ok_or_else(|| failure("missing CD callback replacement return", None)),
            (0x10180, 0x52414, Arguments::None) => self
                .services
                .retire_table_52414(&mut self.table, self.inputs.io_budget, observe)
                .map(|_| 0) //10180 ignores v0; no shutdown return value is inferred.
                .map_err(|e| failure(e, None)),
            _ => Err(failure(format!("outer leave callee {call:?}"), None)),
        })();
        self.complete(result)
    }
    pub(crate) fn take_audio(&mut self) -> Option<crate::sound_native_machine::AudioBatch> {
        self.services.take_audio()
    }
    pub(crate) fn discard_diagnostics(&mut self) {
        self.services.discard_diagnostics();
    }

    pub(crate) fn release_group(
        &mut self,
        world: &World,
        driver: u8,
        bank: u32,
        observe: &mut dyn FnMut(Event),
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .release_group_52cf0(u32::from(driver), bank, &mut |store| {
                observe(Event::Group(store));
            })
            .map(|_| ())
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn ui_pause_drivers(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        pause: bool,
        observe: &mut dyn FnMut(Event),
    ) -> Result<u32, ActorError> {
        if self.terminal
            || !self
                .binding
                .as_ref()
                .is_some_and(|(w, v)| w.matches(&owner.0.key()) && v.matches(owner.1))
        {
            return Err(failure("foreign or terminal UI sound owner", None));
        }
        let result = self
            .services
            .pause_drivers(&mut self.table, pause, |e| {
                if let crate::sound_native_table::TickEvent::Payload(s) = e {
                    observe(Event::Group(s));
                }
            })
            .map(|_| 0)
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn dialogue_operation(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        engine: &mut crate::world::Engine,
        source: crate::sound_native_table::DpsxMapping<'_>,
        call: crate::startup_dialogue::Call,
        observe_store: &mut dyn FnMut(crate::effect_nodes::Store),
        observe_sound: &mut dyn FnMut(Event),
    ) -> Result<u32, ActorError> {
        if self.terminal
            || !self
                .binding
                .as_ref()
                .is_some_and(|(w, v)| w.matches(&owner.0.key()) && v.matches(owner.1))
        {
            return Err(failure("foreign or terminal dialogue sound owner", None));
        }
        use crate::startup_dialogue::Call;
        let result = match call {
            Call::AuxiliaryStore {
                pc,
                offset,
                width,
                value,
            } => self.table.with_aux_request(|_, request| {
                match width {
                    2 => request.write_half(pc, offset, value as u16, observe_store),
                    4 => request.write_word(pc, offset, value, observe_store),
                    _ => Err(failure("auxiliary UI request width", None)),
                }
                .map(|()| 0)
            }),
            Call::CursorPrepare => self.table.with_aux_request(|table, request| {
                let mut resources = table.language_selector(&engine.words);
                crate::startup_sound_select::prepare(request, &mut resources, 0, 0, observe_store)
            }),
            Call::CursorStart => self.table.with_aux_request(|table, request| {
                self.services
                    .start(
                        table,
                        0,
                        request,
                        self.inputs.parameter_address,
                        self.inputs.io_budget,
                        &mut |e| observe_sound(Event::Start(e)),
                    )
                    .map(|v| v as u32)
                    .map_err(|e| failure(e, None))
            }),
            Call::Group => self
                .table
                .construct_group_52cb0(1, 1, &mut |s| observe_sound(Event::Group(s)))
                .map(|r| r.returned)
                .map_err(|e| failure(e, None)),
            Call::Stop => self
                .table
                .stop_52d8c(1, &engine.sound_request, &mut |s| {
                    observe_sound(Event::Group(s))
                })
                .map_err(|e| failure(e, None)),
            Call::Prepare { selector, number } => {
                let mut resources = self.table.language_selector(&engine.words);
                crate::startup_sound_select::prepare(
                    &mut engine.sound_request,
                    &mut resources,
                    selector,
                    number,
                    observe_store,
                )
            }
            Call::Start => self
                .services
                .start(
                    &mut self.table,
                    1,
                    &mut engine.sound_request,
                    self.inputs.parameter_address,
                    self.inputs.io_budget,
                    &mut |e| observe_sound(Event::Start(e)),
                )
                .map(|v| v as u32)
                .map_err(|e| failure(e, None)),
            Call::Query => self
                .table
                .query_52dc0(1, &mut engine.sound_request, observe_store)
                .map_err(|e| failure(e, None)),
            Call::Adjust => self
                .services
                .adjust_with_source(
                    &mut self.table,
                    1,
                    &mut engine.sound_request,
                    self.inputs.parameter_address,
                    self.inputs.io_budget,
                    Some(source),
                    &mut |e| observe_sound(Event::Start(e)),
                )
                .map_err(|e| failure(e, None)),
        };
        self.complete(result)
    }
    pub(crate) fn stop_dialogue(
        &mut self,
        world: &mut World,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .stop_52d8c(1, &world.engine.sound_request, &mut |s| {
                observer.startup_sound(site, Event::Group(s))
            })
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
    /// Takes the actual initialized owners and verifies their shared context identity.
    pub fn new(
        mut table: LiveTable,
        mut services: Services<fn(crate::sound_sdk_platform::Event)>,
        inputs: Inputs,
    ) -> Result<Self, ActorError> {
        services
            .check_table(&mut table)
            .map_err(|e| failure(e, None))?;
        Ok(Self {
            graphics_memory: None,
            table,
            services,
            inputs,
            binding: None,
            terminal: false,
        })
    }
    /// Retained actual record/context/queue owner, for read-only diagnostics.
    pub const fn table(&self) -> &LiveTable {
        &self.table
    }
    /// Retained actual native SDK/device services, for read-only diagnostics.
    pub const fn services(&self) -> &Services<fn(crate::sound_sdk_platform::Event)> {
        &self.services
    }
    pub(crate) fn bind(&mut self, world: &World, vm: OwnerKey) -> Result<(), ActorError> {
        if !world
            .lifecycle
            .accepts_sound(self.table.context().identity())
        {
            return Err(failure(
                "sound context differs from the actual World loader",
                None,
            ));
        }
        if self.binding.is_some() || self.terminal {
            return Err(failure("owner is already bound or terminal", None));
        }
        self.binding = Some((world.lifecycle.key(), vm));
        Ok(())
    }
    pub(crate) fn check_binding(&self, world: &World, vm: &OwnerKey) -> Result<(), ActorError> {
        self.check_world(world)?;
        if !self
            .binding
            .as_ref()
            .is_some_and(|(_, key)| key.matches(vm))
        {
            return Err(failure("foreign initial VM", None));
        }
        Ok(())
    }
    fn check_world(&self, world: &World) -> Result<(), ActorError> {
        if self
            .graphics_memory
            .as_ref()
            .is_some_and(|memory| !memory.same_owner(&world.engine.words))
        {
            return Err(failure("foreign scene scalar/packet owner", None));
        }
        if self.terminal {
            return Err(failure("terminal owner", None));
        }
        if !self
            .binding
            .as_ref()
            .is_some_and(|(key, _)| key.matches(&world.lifecycle.key()))
        {
            return Err(failure("foreign or unbound World", None));
        }
        Ok(())
    }
    fn complete<T>(&mut self, result: Result<T, ActorError>) -> Result<T, ActorError> {
        self.terminal |= result.is_err();
        result
    }
    pub(crate) fn with_graphics_clock<T>(
        &mut self,
        world: &crate::startup_lifecycle::WorldOwner,
        vm: &OwnerKey,
        operation: impl FnOnce(
            &mut crate::sound_native_machine::LoadingClock<'_>,
        ) -> Result<T, ActorError>,
    ) -> Result<T, ActorError> {
        if self.terminal
            || !self
                .binding
                .as_ref()
                .is_some_and(|(w, v)| w.matches(&world.key()) && v.matches(vm))
        {
            return Err(failure("foreign or terminal graphics clock owner", None));
        }
        let result = self
            .services
            .with_graphics_clock(&mut self.table, |clock| {
                operation(clock)
                    .map_err(|e| crate::sound_native_machine::Error::Loading(Box::new(e)))
            })
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn check_graphics_service_install(
        &mut self,
        world: &World,
        vm: &OwnerKey,
    ) -> Result<(), ActorError> {
        self.check_binding(world, vm)?;
        self.services
            .check_graphics_service_install()
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn install_graphics_service(
        &mut self,
        world: &World,
        service: Box<dyn crate::sound_native_machine::GraphicsService>,
    ) -> Result<(), ActorError> {
        self.services
            .install_graphics_service(service)
            .map_err(|e| failure(e, None))?;
        self.graphics_memory = Some(world.engine.words.share());
        Ok(())
    }
    pub(crate) fn sdk_mode(
        &mut self,
        world: &World,
        mode: u32,
        observe: impl FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .sdk_mode(&mut self.table, mode, observe)
            .map_err(|error| failure(error, None));
        self.complete(result)
    }

    pub(crate) fn tick(
        &mut self,
        world: &mut World,
        limits: crate::sound_native_tick::Limits,
        observe: impl FnMut(crate::sound_native_table::TickEvent),
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .tick_with_world(
                &mut self.table,
                world,
                limits,
                self.inputs.io_budget,
                observe,
            )
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn advance_to_vblank(&mut self, world: &World) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .advance_to_vblank(&mut self.table, self.inputs.io_budget)
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn vsync(&mut self, world: &World, argument: u32) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .vsync(&mut self.table, argument, self.inputs.io_budget)
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn frame_service(
        &mut self,
        world: &mut World,
        mut observe: impl FnMut(Event),
    ) -> Result<crate::sound_native_table::FrameServiceReport, ActorError> {
        self.check_world(world)?;
        let result = (|| {
            // Visibility owns the resource-derived last environment record selected by 1889C.
            // The halfword is read from the live DPSX owner, including native subword stores.
            let offset = world
                .visibility
                .environment
                .checked_add(0x4E)
                .ok_or_else(|| failure("environment halfword offset overflow", None))?;
            let half = world.dpsx_i16(offset)? as u16;
            self.zones_frame(world, half, &mut observe)
        })();
        self.complete(result)
    }
    pub(crate) fn set_volume_ramp(
        &mut self,
        world: &World,
        arguments: [u32; 2],
        observe: impl FnMut(crate::sound_context_init::ContextInitEvent),
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .set_volume_ramp_52520(arguments, observe)
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
    pub(crate) fn object_services(
        &mut self,
        world: &mut World,
        initial: &crate::initial_objects::InitialState,
        observe: &mut dyn FnMut(crate::startup_object_sound::Event),
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result =
            crate::startup_object_sound::execute_lists_with_head(world, self, observe, |world| {
                initial.secondary_world_head(world)
            });
        self.complete(result)
    }
}
impl crate::startup_object_sound::Service for NativeSound {
    fn zone_mask(&mut self, world: &World) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = self.table.zone_mask_527e8().map_err(|e| failure(e, None));
        self.complete(result)
    }
    fn release(
        &mut self,
        world: &mut World,
        driver: u8,
        bank: u32,
        observe: &mut dyn FnMut(crate::startup_object_sound::Event),
    ) -> Result<(), ActorError> {
        self.release_group(world, driver, bank, &mut |event| {
            observe(crate::startup_object_sound::Event::Sound(event));
        })
    }
    fn adjust(
        &mut self,
        world: &mut World,
        driver: u8,
        observe: &mut dyn FnMut(crate::startup_object_sound::Event),
    ) -> Result<i32, ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .adjust_with_source(
                &mut self.table,
                u32::from(driver),
                &mut world.engine.sound_request,
                self.inputs.parameter_address,
                self.inputs.io_budget,
                Some(crate::sound_native_table::DpsxMapping {
                    base: world.guest.dpsx_base,
                    source: &world.dpsx,
                    writes: &world.dpsx_state,
                }),
                &mut |event| {
                    observe(crate::startup_object_sound::Event::Sound(Event::Start(
                        event,
                    )))
                },
            )
            .map(|value| value as i32)
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
}
impl crate::startup_sound_start::Service for NativeSound {
    fn construct_group(
        &mut self,
        world: &mut World,
        driver: u32,
        count: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .construct_group_52cb0(driver, count, &mut |store| {
                observer.startup_sound(site, Event::Group(store));
            })
            .map(|report| report.returned)
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
    fn prepare_resource(
        &mut self,
        world: &mut World,
        selector: u32,
        argument: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError> {
        self.check_world(world)?;
        let result = {
            let observer = std::cell::RefCell::new(observer);
            let mut packet_read = |read| {
                observer
                    .borrow_mut()
                    .startup_sound(site, Event::PacketSelector(read))
            };
            let mut resources = self
                .table
                .language_selector_with_dpsx(
                    &world.engine.words,
                    world.guest.dpsx_base,
                    &world.dpsx,
                    &world.dpsx_state,
                )
                .with_packet_buffers(&world.packet_spans, &mut packet_read);
            crate::startup_sound_select::prepare(
                &mut world.engine.sound_request,
                &mut resources,
                selector,
                argument,
                |store| observer.borrow_mut().store(site.actor, site, store),
            )
        };
        self.complete(result)
    }
    fn start(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<i32, ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .start(
                &mut self.table,
                u32::from(driver),
                &mut world.engine.sound_request,
                self.inputs.parameter_address,
                self.inputs.io_budget,
                &mut |event| observer.startup_sound(site, Event::Start(event)),
            )
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
}
impl crate::startup_sound_adjust::StopService for NativeSound {
    fn stop(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .stop_52d8c(u32::from(driver), &world.engine.sound_request, &mut |s| {
                observer.startup_sound(site, Event::Group(s))
            })
            .map(|_| ())
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
}
impl crate::startup_sound_status::Service for NativeSound {
    fn prepare(
        &mut self,
        world: &mut World,
        selector: u32,
        argument: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError> {
        crate::startup_sound_start::Service::prepare_resource(
            self, world, selector, argument, site, observer,
        )
        .map(|count| count != 0)
    }
    fn query(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError> {
        self.check_world(world)?;
        let result = self
            .table
            .query_52dc0(
                u32::from(driver),
                &mut world.engine.sound_request,
                |store| observer.store(site.actor, site, store),
            )
            .map(|value| value != 0)
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
    fn retained_slot(&mut self, world: &World) -> Result<i16, ActorError> {
        self.check_world(world)?;
        let result = world
            .engine
            .sound_request
            .half(0x0E)
            .map(|value| value as i16);
        self.complete(result)
    }
}

impl crate::startup_sound_adjust::Service for NativeSound {
    fn adjust(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = self
            .services
            .adjust_with_source(
                &mut self.table,
                u32::from(driver),
                &mut world.engine.sound_request,
                self.inputs.parameter_address,
                self.inputs.io_budget,
                Some(crate::sound_native_table::DpsxMapping {
                    base: world.guest.dpsx_base,
                    source: &world.dpsx,
                    writes: &world.dpsx_state,
                }),
                &mut |event| observer.startup_sound(site, Event::Start(event)),
            )
            .map(|_| ())
            .map_err(|e| failure(e, Some(site)));
        self.complete(result)
    }
}

impl NativeSound {
    /// Attaches the host card to this scene's existing physical device.
    pub fn attach_memory_card(&mut self, path: &std::path::Path) -> Result<(), ActorError> {
        self.services
            .with_memcard(&mut self.table, |card| card.attach_file(path))
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn menu_operation(
        &mut self,
        owner: (&crate::startup_lifecycle::WorldOwner, &OwnerKey),
        engine: &mut crate::world::Engine,
        call: crate::startup_main_menu::Call,
        observe: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<u32, ActorError> {
        if self.terminal
            || !self
                .binding
                .as_ref()
                .is_some_and(|(w, v)| w.matches(&owner.0.key()) && v.matches(owner.1))
        {
            return Err(failure("foreign or terminal menu sound owner", None));
        }
        use crate::startup_main_menu::Call;
        let result = match call {
            Call::SoundSelect(argument) => self.table.with_aux_request(|table, request| {
                let mut resources = table.language_selector(&engine.words);
                crate::startup_sound_select::prepare(request, &mut resources, 0, argument, observe)
            }),
            Call::SoundPlay => self.table.with_aux_request(|table, request| {
                self.services
                    .start(
                        table,
                        0,
                        request,
                        self.inputs.parameter_address,
                        self.inputs.io_budget,
                        &mut |_| {},
                    )
                    .map(|v| v as u32)
                    .map_err(|e| failure(e, None))
            }),
            Call::OutputQuery => self.table.output_mode_5260c().map_err(|e| failure(e, None)),
            Call::VolumeQuery([index, scale]) => self
                .table
                .driver_volume_525a8(index, scale)
                .map_err(|e| failure(e, None)),
            Call::CardVolume(args) => self
                .table
                .set_driver_volume_5254c(args, self.inputs.io_budget, |_| {})
                .map_err(|e| failure(e, None)),
            Call::CardOutput(mode) => self
                .table
                .set_output_mode_525ec(mode, |_| {})
                .map(|_| 0)
                .map_err(|e| failure(e, None)),
            Call::VolumeRamp(args) => self
                .table
                .set_volume_ramp_52520(args, |_| {})
                .map(|_| 0)
                .map_err(|e| failure(e, None)),
            other => Err(failure(format!("unported menu service {other:?}"), None)),
        };
        self.complete(result)
    }
}
impl NativeSound {
    pub(crate) fn ui_sdk_poll(
        &mut self,
        owner: &crate::startup_lifecycle::WorldOwner,
        vm: &OwnerKey,
    ) -> Result<(), ActorError> {
        self.with_graphics_clock(owner, vm, |_| Ok(()))?;
        self.services
            .sdk_mode(&mut self.table, 3, |_| {})
            .map_err(|e| failure(e, None))?;
        self.services
            .vsync(&mut self.table, 0, self.inputs.io_budget)
            .map_err(|e| failure(e, None))?;
        self.services
            .sdk_mode(&mut self.table, 0, |_| {})
            .map_err(|e| failure(e, None))?;
        Ok(())
    }
    pub(crate) fn tick_paused_ui(
        &mut self,
        observe: &mut dyn FnMut(crate::sound_native_table::TickEvent),
    ) -> Result<(), ActorError> {
        let result = self
            .services
            .tick(
                &mut self.table,
                crate::sound_native_tick::Limits {
                    nodes: 64,
                    callbacks_per_node: 64,
                    dispatch: 1024,
                },
                self.inputs.io_budget,
                observe,
            )
            .map_err(|e| failure(e, None));
        self.complete(result)
    }
}
