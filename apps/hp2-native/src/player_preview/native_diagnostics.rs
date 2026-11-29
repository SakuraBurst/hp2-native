//! Read-only diagnostics of the actual native owners. These are projections, not replay inputs.
use super::*;
use hp2_potter_actors::{
    initial_execution::InitialNative,
    progress_history::{ActualEvent, HistoryBinding, MemoryEventKind},
    startup_events::StartupEventKind,
};

impl PlayerPreview {
    /// Actual active chest model of M003, selected within this loaded resource generation.
    /// The original model offset614C is verified against the original chest's model pointer;
    /// pool indices and guest addresses are derived from the current World each time.
    pub fn attic_chest_position(&self) -> Result<Option<[i32; 3]>, PlayerError> {
        let SceneWorld::Native(scene) = &self.world;
        if scene.scene_arguments() != [1, 2, 3, 0] {
            return Ok(None);
        }
        let mut found = None;
        for &index in &self.world.object_order {
            let Some(actor) = self.world.actor_of(index) else {
                continue;
            };
            let obj = &self.world.actor(actor)?.obj;
            if obj.value(0xCC)? != Value::Ptr(hp2_potter_actors::value::Ptr::Dpsx(0x614C)) {
                continue;
            }
            if found.is_some() {
                return Err(PlayerError::Continuation(
                    "multiple active attic chest models".into(),
                ));
            }
            found = Some([obj.i32(0x34)?, obj.i32(0x38)?, obj.i32(0x3C)?]);
        }
        Ok(found)
    }

    /// Read-only room and control endpoint observation, independent of render mode.
    pub fn room_state_json(&self) -> Result<Json, PlayerError> {
        let SceneWorld::Native(scene) = &self.world;
        let mut room = Json::obj([
            (
                "wad",
                if scene.game_over_active() {
                    "T0I0M999.WAD".into()
                } else {
                    self.level.world.name.as_str().into()
                },
            ),
            (
                "arguments",
                Json::Arr(
                    scene
                        .scene_arguments()
                        .into_iter()
                        .map(Json::from)
                        .collect(),
                ),
            ),
            ("reloads", scene.reload_count().into()),
            (
                "resource_epoch",
                scene
                    .parts
                    .vm
                    .resource_owner()
                    .map(|r| r.epoch().get())
                    .into(),
            ),
            (
                "chest_position",
                self.attic_chest_position()?.map_or(Json::Null, |p| {
                    Json::Arr(p.into_iter().map(|v| Json::F64(f64::from(v))).collect())
                }),
            ),
        ]);
        if let Some((mode, item, frames)) = scene.game_over_state()?
            && let Json::Obj(fields) = &mut room
        {
            fields.push((
                "game_over".into(),
                Json::obj([
                    ("mode", mode.into()),
                    ("selected", item.into()),
                    ("post_frames", frames.into()),
                ]),
            ));
        }
        Ok(room)
    }
    /// Scene metadata with the actual startup boundary, independent of the renderer mode.
    pub fn tool_metadata(&self, mode: &str) -> Json {
        Json::obj([
            ("name", "hp2-native".into()),
            ("version", env!("CARGO_PKG_VERSION").into()),
            ("mode", mode.into()),
            ("scene", SCENE.into()),
            ("scope", "native Burrow resource/reset/constructors and continuous primary/secondary \
                scripts from the native US.GAM root through language, menu, book and gameplay; \
                bounded courtyard and live M003 static/actor/effect renderer with physical resource text; native sound logic and read-only ADPCM/Gaussian/ADSR stereo synthesis".into()),
        ])
    }

    /// Native state and declared entry inputs. No HP2CONT1/HP2RECS1 state is imported.
    pub fn startup_metadata(&self) -> Json {
        let SceneWorld::Native(scene) = &self.world;
        let history = scene.parts.world.progress_history.as_ref();
        let mut metadata = Json::obj([
            ("kind", "native-root".into()),
            (
                "entry",
                "fresh US.GAM root; ordinary input prepares cached starts".into(),
            ),
            ("continuations_loaded", Json::Arr(Vec::new())),
            ("initial_frame_executed_by_load", true.into()),
            ("frames_since_resource_load", self.frames.into()),
            ("ticks_since_resource_load", self.ticks.into()),
            (
                "journal_events",
                scene.parts.initial.startup_journal().event_count().into(),
            ),
            (
                "constructed_descriptors",
                scene.parts.initial.objects().len().into(),
            ),
            (
                "execution_attachments",
                scene.parts.initial.execution_attachment_count().into(),
            ),
            (
                "interaction_history",
                Json::Arr(interaction_history(
                    history.map_or(&[], |h| h.actual_events()),
                    0,
                )),
            ),
            (
                "current_inputs",
                Json::Arr(
                    history
                        .into_iter()
                        .flat_map(|h| h.actual_events())
                        .filter_map(|e| {
                            if let ActualEvent::BoundaryInput(b) = e {
                                Some(Json::obj([
                                    ("epoch", b.epoch.into()),
                                    ("address", b.address.into()),
                                    ("value", b.value.into()),
                                ]))
                            } else {
                                None
                            }
                        })
                        .collect(),
                ),
            ),
            ("scalar_inputs", Json::Arr(Vec::new())),
            (
                "other_entry_inputs",
                "source system construction, initialized US.GAM image and crt0 BSS; \
                checked original medium; completed host pad polls, native clock epoch, \
                operation budgets and host VBlank durations"
                    .into(),
            ),
        ]);
        if !self.native_trace
            && let Json::Obj(pairs) = &mut metadata
        {
            if let Some((_, value)) = pairs
                .iter_mut()
                .find(|(key, _)| key == "interaction_history")
            {
                *value = Json::Null;
            }
            pairs.push((
                "diagnostics".into(),
                Json::obj([
                    ("mode", "bounded-live-provenance".into()),
                    (
                        "journal_retained",
                        scene.parts.initial.startup_journal().events().len().into(),
                    ),
                    (
                        "history_retained",
                        history.map_or(0, |h| h.actual_events().len()).into(),
                    ),
                    (
                        "history_events",
                        history.map_or(0, |h| h.actual_event_count()).into(),
                    ),
                ]),
            ));
        }
        metadata
    }

    pub(super) fn native_cursor(&self) -> Option<(usize, usize)> {
        let SceneWorld::Native(s) = &self.world;
        Some((
            s.parts.initial.startup_journal().event_count(),
            s.parts
                .world
                .progress_history
                .as_ref()
                .map_or(0, |h| h.actual_event_count()),
        ))
    }

    pub(super) fn native_frame_metadata(&self, start: (usize, usize)) -> Json {
        let SceneWorld::Native(s) = &self.world;
        if !self.native_trace {
            return Json::obj([
                (
                    "diagnostics",
                    "bounded-live-provenance; full frame stream not retained".into(),
                ),
                ("journal_begin", start.0.into()),
                (
                    "journal_end",
                    s.parts.initial.startup_journal().event_count().into(),
                ),
                ("history_begin", start.1.into()),
                (
                    "history_end",
                    s.parts
                        .world
                        .progress_history
                        .as_ref()
                        .map_or(0, |h| h.actual_event_count())
                        .into(),
                ),
            ]);
        }
        let journal = s.journal().events();
        if start.0 > journal.len() {
            // An incomplete loading transfer can own the journal inside its retained constructor
            // prefix. Do not index the retired World's empty stream or label it a complete trace.
            return Json::obj([
                (
                    "diagnostics",
                    "journal retained by incomplete scene loader".into(),
                ),
                ("complete_frame", false.into()),
                ("previous_journal_cursor", start.0.into()),
            ]);
        }
        let mut counts = [0u64; 5];
        let mut interaction = Vec::new();
        for event in &journal[start.0..] {
            match &event.kind {
                StartupEventKind::Fetch(fetch) => {
                    counts[0] += 1;
                    if [0x69CDC, 0x69CE8, 0x69CF4, 0x6819C, 0x681B4].contains(&fetch.pc) {
                        interaction.push(Json::obj([
                            ("sequence", event.sequence.into()),
                            ("pc", fetch.pc.into()),
                            ("word", fetch.word.into()),
                            ("sp", fetch.sp.into()),
                            ("top", format!("{:?}", fetch.top).into()),
                        ]));
                    }
                }
                StartupEventKind::Native(native) => {
                    counts[1] += 1;
                    if let InitialNative::DynamicConstructor {
                        pc: 0x6819C,
                        result,
                    } = native
                    {
                        interaction.push(Json::obj([
                            ("sequence", event.sequence.into()),
                            ("pc", 0x6819Cu32.into()),
                            ("completed_constructor", construction_json(*result)),
                        ]));
                    }
                }
                StartupEventKind::Write(_)
                | StartupEventKind::CallerWrite(_)
                | StartupEventKind::SweepWrite(_)
                | StartupEventKind::OuterCurrentWrite(_) => counts[2] += 1,
                StartupEventKind::Sound { .. } | StartupEventKind::CallerSound { .. } => {
                    counts[3] += 1
                }
                StartupEventKind::Stage(_) => counts[4] += 1,
                _ => {}
            }
        }
        let history = s
            .parts
            .world
            .progress_history
            .as_ref()
            .map(|h| h.actual_events())
            .unwrap_or(&[]);
        let memory = interaction_history(history, start.1);
        Json::obj([
            ("journal_begin", start.0.into()),
            ("journal_end", journal.len().into()),
            ("fetches", counts[0].into()),
            ("native_handlers", counts[1].into()),
            ("completed_stores", counts[2].into()),
            ("sound_events", counts[3].into()),
            ("stage_events", counts[4].into()),
            ("interaction_flow", Json::Arr(interaction)),
            ("history_begin", start.1.into()),
            ("history_end", history.len().into()),
            ("interaction_memory", Json::Arr(memory)),
        ])
    }

    /// A physical slot diagnostic. Native slots can be reused; the binding identifies its
    /// current occupant and must never be interpreted as the historical checkpoint's object F.
    pub fn effects_state_metadata(&self) -> Json {
        let SceneWorld::Native(s) = &self.world;
        let slot = 128;
        let address = s.object_layout().primary_base + slot * 0x16C;
        let binding = s.parts.world.progress_history.as_ref().and_then(|history| {
            history.actual_binding(hp2_potter_actors::actor_bootstrap::ObjectId(slot as usize))
        });
        Json::obj([
            ("kind", "physical-pool-slot-observation".into()),
            ("primary_slot", slot.into()),
            ("occupant_binding", binding.map_or(Json::Null, binding_json)),
            ("occupant", scene_effects_at_json(&self.world, address)),
        ])
    }
}

fn interaction_history(history: &[ActualEvent], start: usize) -> Vec<Json> {
    history
        .iter()
        .enumerate()
        .skip(start)
        .filter_map(|(index, e)| {
            let ActualEvent::Memory(m) = e else {
                return None;
            };
            if m.address > 0x84542 || m.address + u32::from(m.width) <= 0x84541 {
                return None;
            }
            Some(Json::obj([
                ("index", index.into()),
                ("epoch", m.epoch.into()),
                (
                    "kind",
                    match m.kind {
                        MemoryEventKind::Read => "read",
                        MemoryEventKind::Write => "write",
                        MemoryEventKind::Reset => "reset",
                    }
                    .into(),
                ),
                ("script_pc", m.script_pc.map_or(Json::Null, Json::from)),
                ("native_pc", m.native_pc.into()),
                ("script_word", m.script_word.map_or(Json::Null, Json::from)),
                ("binding", m.binding.map_or(Json::Null, binding_json)),
                (
                    "masks",
                    Json::Arr(m.masks.iter().map(|b| (*b).into()).collect()),
                ),
                ("address", m.address.into()),
                ("width", m.width.into()),
                (
                    "bytes",
                    Json::Arr(
                        m.after[..usize::from(m.width)]
                            .iter()
                            .map(|b| (*b).into())
                            .collect(),
                    ),
                ),
                (
                    "origins",
                    Json::Arr(
                        m.origins
                            .iter()
                            .map(|&(bit, origin)| Json::Arr(vec![bit.into(), origin.into()]))
                            .collect(),
                    ),
                ),
            ]))
        })
        .collect()
}

fn binding_json(binding: HistoryBinding) -> Json {
    Json::obj([
        ("epoch", binding.epoch.into()),
        ("object_index", binding.actor.0.into()),
        ("record_offset", binding.record_offset.into()),
        ("generation", binding.generation.into()),
    ])
}

fn construction_json(result: hp2_potter_actors::dynamic_constructor::Construction) -> Json {
    use hp2_potter_actors::dynamic_constructor::Construction;
    match result {
        Construction::Created(created) => Json::obj([
            ("outcome", "created".into()),
            ("object_index", created.object.index().into()),
            (
                "frame_index",
                created
                    .frame
                    .map_or(Json::Null, |frame| frame.index().into()),
            ),
            ("consumed_operands", created.consumed_operands.into()),
        ]),
        Construction::Exhausted { consumed_operands } => Json::obj([
            ("outcome", "exhausted".into()),
            ("consumed_operands", consumed_operands.into()),
        ]),
    }
}

impl PlayerPreview {
    /// Read-only dialogue context and the original camera/player input gates for captures.
    /// Missing bytes remain null; this does not execute layout, sound, input or VM work.
    pub fn dialogue_state_json(&self) -> Result<Json, PlayerError> {
        if matches!(&self.world, SceneWorld::Native(native) if native.game_over_active()) {
            return Ok(Json::Null);
        }
        let contexts = self.world.engine.ui_contexts.as_ref().ok_or_else(|| {
            PlayerError::Slice(ActorError::Range("dialogue contexts missing".into()))
        })?;
        let context = (0..0x5F4)
            .map(|o| {
                contexts
                    .read_byte(0x7EBCC + o)
                    .map(|b| u32::from(b).into())
                    .unwrap_or(Json::Null)
            })
            .collect();
        // Story actors have no gameplay player's local12 control field. In the frozen
        // loading present the new scene has not selected any player at all. The frontend
        // dispatcher modes1/5/8/10/11 (menu, card dialogs, language, synopsis, card analysis) have no gameplay player.
        let frontend = matches!(self.world.engine.word(0x7DBB8), Ok(1 | 4 | 5 | 8 | 10 | 11));
        let control = if frontend
            || matches!(&self.world,SceneWorld::Native(native) if native.scene_arguments()==[1,1,7,0])
        {
            Json::Null
        } else {
            let actor = self.world.actor_of(self.world.player).ok_or_else(|| {
                PlayerError::Slice(ActorError::Range("dialogue player missing".into()))
            })?;
            Json::Arr(
                [
                    self.world.global(12)?,
                    self.world.local(actor, 12)?,
                    self.world.global(39)?,
                ]
                .into_iter()
                .map(|v| v.int("dialogue control").map(|v| Json::F64(f64::from(v))))
                .collect::<Result<Vec<_>, _>>()?,
            )
        };
        Ok(Json::obj([
            ("context", Json::Arr(context)),
            ("control", control),
        ]))
    }
}
