//! Source110AC/32D18 on the retained catalog and raw MODE3 CD/DMA path.
use super::*;
impl NativeSound {
    fn position_110ac(&mut self, name: &[u8]) -> Result<u32, ActorError> {
        let count = self
            .services
            .archive_read(&mut self.table, 0x110DC, 0x7DD94, 4)
            .map_err(|e| failure(e, None))?;
        let base = self
            .services
            .archive_read(&mut self.table, 0x110F0, 0x7DD80, 4)
            .map_err(|e| failure(e, None))?;
        for i in 0..count {
            let record = base
                .checked_add(
                    i.checked_mul(20)
                        .ok_or_else(|| failure("110AC catalog overflow", None))?,
                )
                .ok_or_else(|| failure("110AC catalog overflow", None))?;
            let mut equal = true;
            for n in 0..12u32 {
                let b = self
                    .services
                    .archive_read(&mut self.table, 0x110FC, record + n, 1)
                    .map_err(|e| failure(e, None))? as u8;
                equal &= b == name.get(n as usize).copied().unwrap_or(0);
            }
            if equal {
                let offset = self
                    .services
                    .archive_read(&mut self.table, 0x11174, record + 16, 4)
                    .map_err(|e| failure(e, None))?;
                let mut pos = [0; 3];
                for (j, v) in pos.iter_mut().enumerate() {
                    *v = self
                        .services
                        .archive_read(&mut self.table, 0x1114C, 0x7DD40 + j as u32, 1)
                        .map_err(|e| failure(e, None))? as u8;
                }
                return Ok(
                    crate::sound_cd_complete::cd_pos_to_int(pos).wrapping_add(offset >> 11) << 11,
                );
            }
        }
        crate::unsupported("110AC missing archive resource")
    }
    pub(crate) fn read_card_image(
        &mut self,
        world: &mut World,
        limits: crate::sound_native_tick::Limits,
        observe: &mut dyn FnMut(crate::sound_native_table::TickEvent),
        store: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<Vec<u8>, ActorError> {
        self.check_world(world)?;
        let mut words = world.engine.words.share();
        self.read_ui_image_inner(
            &mut words,
            Some(world),
            (b"FE5_SAVE.IMG", 0x2600),
            limits,
            observe,
            store,
        )
    }
    pub(crate) fn read_paused_ui_image(
        &mut self,
        words: &mut crate::engine_globals::Globals,
        limits: crate::sound_native_tick::Limits,
        observe: &mut dyn FnMut(crate::sound_native_table::TickEvent),
        store: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<Vec<u8>, ActorError> {
        self.read_ui_image_inner(
            words,
            None,
            (b"FE5_SAVE.IMG", 0x2600),
            limits,
            observe,
            store,
        )
    }
    pub(crate) fn read_paused_ui_resource(
        &mut self,
        words: &mut crate::engine_globals::Globals,
        resource: (&[u8], u32),
        observe: &mut dyn FnMut(crate::sound_native_table::TickEvent),
        store: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<Vec<u8>, ActorError> {
        self.read_ui_image_inner(
            words,
            None,
            resource,
            crate::sound_native_tick::Limits {
                nodes: 64,
                callbacks_per_node: 64,
                dispatch: 1024,
            },
            observe,
            store,
        )
    }
    fn read_ui_image_inner(
        &mut self,
        words: &mut crate::engine_globals::Globals,
        mut world: Option<&mut World>,
        resource: (&[u8], u32),
        limits: crate::sound_native_tick::Limits,
        observe: &mut dyn FnMut(crate::sound_native_table::TickEvent),
        store: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<Vec<u8>, ActorError> {
        let base = 0x80FC0;
        let mut initial = Vec::with_capacity(0x2800);
        for a in base..base + 0x2800 {
            initial.push(words.bytes(a & !3).get((a & 3) as usize).copied().flatten());
        }
        self.table
            .attach_raw_image(base, initial)
            .map_err(|e| failure(e, None))?;
        let result = (|| {
            //32D18 starts/retries52814 until accepted, then polls the same descriptor until done.
            for starting in [true, false] {
                let mut done = false;
                for _ in 0..1024 {
                    let start = if starting {
                        Some((base, resource.1, self.position_110ac(resource.0)?))
                    } else {
                        None
                    };
                    let r = self
                        .services
                        .raw_image_52814(
                            &mut self.table,
                            start,
                            self.inputs.parameter_address,
                            self.inputs.io_budget,
                            &mut |_| {},
                        )
                        .map_err(|e| failure(e, None))?;
                    if let Some(world) = world.as_deref_mut() {
                        self.services.tick_with_world(
                            &mut self.table,
                            world,
                            limits,
                            self.inputs.io_budget,
                            &mut *observe,
                        )
                    } else {
                        // All pause drivers are stopped by52488. Any attempted actor service
                        // without its World remains a typed error in the sound dispatcher.
                        self.services.tick(
                            &mut self.table,
                            limits,
                            self.inputs.io_budget,
                            &mut *observe,
                        )
                    }
                    .map_err(|e| failure(e, None))?;
                    self.services
                        .sdk_mode(&mut self.table, 3, &mut *store)
                        .map_err(|e| failure(e, None))?;
                    self.services
                        .vsync(&mut self.table, 0, self.inputs.io_budget)
                        .map_err(|e| failure(e, None))?;
                    self.services
                        .sdk_mode(&mut self.table, 0, &mut *store)
                        .map_err(|e| failure(e, None))?;
                    let zone = words.read(0x52660, 0x7F280, 4)?;
                    self.services
                        .update_zone(
                            &mut self.table,
                            crate::sound_native_table::ZoneUpdate {
                                requested_mask: 1u32.wrapping_shl(zone),
                                parameter_address: self.inputs.parameter_address,
                                budget: self.inputs.io_budget,
                            },
                            |_| {},
                        )
                        .map_err(|e| failure(e, None))?;
                    //13208 uses the completed native digital-pad backend. Repeating its current
                    //poll changes no frame edges; the ordinary mapper owns the next input frame.
                    if r == if starting { 4 } else { 5 } {
                        done = true;
                        break;
                    }
                }
                if !done {
                    return crate::unsupported("32D18 native I/O budget exhausted");
                }
            }
            Ok(())
        })();
        // Return the actual DMA-written prefix to its scalar owner even on a source failure.
        let bytes = self
            .table
            .take_raw_image(base)
            .map_err(|e| failure(e, None))?;
        for (i, b) in bytes.iter().enumerate() {
            if let Some(v) = b {
                let s = crate::effect_nodes::Store {
                    pc: 0x61A4C,
                    address: base + i as u32,
                    width: 1,
                    value: u32::from(*v),
                };
                words.write(s.pc, s.address, 1, s.value)?;
                store(s);
            }
        }
        result?;
        bytes
            .into_iter()
            .take(resource.1 as usize)
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| failure("32D18 incomplete DMA image", None))
    }
}
impl NativeSound {
    pub(crate) fn begin_tiny_ui_read(
        &mut self,
        words: &crate::engine_globals::Globals,
    ) -> Result<(), ActorError> {
        let mut bytes = Vec::with_capacity(0x2800);
        for a in 0x80FC0..0x837C0u32 {
            bytes.push(words.bytes(a & !3).get((a & 3) as usize).copied().flatten());
        }
        self.table
            .attach_raw_image(0x80FC0, bytes)
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn tiny_ui_read_step(
        &mut self,
        polling: bool,
        border: bool,
    ) -> Result<u32, ActorError> {
        let request = if polling {
            None
        } else {
            Some((
                0x80FC0,
                if border { 0x820 } else { 0x120 },
                self.position_110ac(if border {
                    b"WIZPAGE.IMG"
                } else {
                    b"TINYWIZ.IMG"
                })?,
            ))
        };
        self.services
            .raw_image_52814(
                &mut self.table,
                request,
                self.inputs.parameter_address,
                self.inputs.io_budget,
                &mut |_| {},
            )
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn ui_zone_from_words(
        &mut self,
        words: &crate::engine_globals::Globals,
    ) -> Result<(), ActorError> {
        let zone = words.read(0x52660, 0x7F280, 4)?;
        self.services
            .update_zone(
                &mut self.table,
                crate::sound_native_table::ZoneUpdate {
                    requested_mask: 1u32.wrapping_shl(zone),
                    parameter_address: self.inputs.parameter_address,
                    budget: self.inputs.io_budget,
                },
                |_| {},
            )
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn finish_tiny_ui_read(
        &mut self,
        words: &mut crate::engine_globals::Globals,
        observe: &mut dyn FnMut(crate::effect_nodes::Store),
    ) -> Result<(), ActorError> {
        let bytes = self
            .table
            .take_raw_image(0x80FC0)
            .map_err(|e| failure(e, None))?;
        for (i, byte) in bytes.into_iter().enumerate() {
            if let Some(value) = byte {
                let s = crate::effect_nodes::Store {
                    pc: 0x61A4C,
                    address: 0x80FC0 + i as u32,
                    width: 1,
                    value: u32::from(value),
                };
                words.write(s.pc, s.address, s.width, s.value)?;
                observe(s);
            }
        }
        Ok(())
    }
}
