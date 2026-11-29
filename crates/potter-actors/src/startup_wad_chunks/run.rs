use super::*;
impl Construction {
    fn word<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        c: &mut Context<'_, O>,
        i: Input,
    ) -> Result<u32, ActorError> {
        self.local = [None; 4];
        self.reader.read_local_word(
            c.services,
            c.table,
            &mut self.local,
            i.copy.for_read(4)?,
            i.io,
        )
    }
    fn header<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        c: &mut Context<'_, O>,
        i: Input,
        expected: u32,
    ) -> Result<u32, ActorError> {
        let tag = self.word(c, i)?;
        let bytes = self.word(c, i)?;
        self.headers.push(Header { tag, bytes });
        if tag != expected {
            return Err(error(format!(
                "unsupported chunk order: actual{tag:08X}, expected{expected:08X}"
            )));
        }
        Ok(bytes)
    }
    pub(super) fn run_inner<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        mut c: Context<'_, O>,
        i: Input,
    ) -> Result<u32, ActorError> {
        // 179AC discards this word; do not invent a magic validator absent from the original.
        self.magic = Some(self.word(&mut c, i)?);
        let bytes = self.header(&mut c, i, wad::TAG_TPSX)?;
        let raw = c.executable.bytes_at(0x7CCD8, 32)?;
        let mut rectangles = [[0u16; 4]; 4];
        for (rectangle, raw) in rectangles.iter_mut().zip(raw.as_chunks::<8>().0) {
            for (value, raw) in rectangle.iter_mut().zip(raw.as_chunks::<2>().0) {
                *value = u16::from_le_bytes(*raw);
            }
        }
        self.tpsx
            .as_mut()
            .ok_or_else(|| error("TPSX owner moved"))?
            .run(
                tpsx::Context {
                    session: c.session,
                    services: c.services,
                    table: c.table,
                },
                tpsx::Input {
                    chunk_len: bytes,
                    copy_budget: i.copy.for_read(bytes)?,
                    io_budget: i.io,
                    decode_budget: i.operations,
                    upload_budget: i.uploads,
                },
                &rectangles,
            )?;
        let textures = self.tpsx.take().ok_or_else(|| error("TPSX owner moved"))?;
        match textures.into_loaded() {
            Ok((p, image)) => {
                self.physical = Some(p);
                self.textures = Some(image);
            }
            Err(p) => {
                self.tpsx = Some(*p);
                return Err(error("TPSX incomplete"));
            }
        }
        let bytes = self.header(&mut c, i, wad::TAG_SPSX)?;
        self.spsx.run_observed(
            spsx::Context {
                session: c.session,
                services: c.services,
                table: c.table,
            },
            spsx::Input {
                chunk_len: bytes,
                copy_budget: i.copy.for_read(bytes)?,
                io_budget: i.io,
                ordinary_budget: i.ordinary,
            },
            &mut |event| {
                if let crate::sound_native_table::OrdinaryEvent::DmaTail(tail) = event
                    && let Some(history) = self.history.as_mut()
                {
                    history.observe_spsx_dma_tail(tail);
                }
            },
        )?;
        let bytes = self.header(&mut c, i, wad::TAG_UNIF)?;
        // New frontend modes read the unused font-cache lanes through world effects.
        // Preserve the actual source allocator overlap instead of losing the TPSX writes.
        let frontend = matches!(
            c.session
                .inspect(|p| p.globals.read(0x18120, 0x7DBB8, 4))??,
            1 | 4 | 5
        );
        let context = font::Context {
            session: c.session,
            services: c.services,
            table: c.table,
        };
        let input = font::Input {
            chunk_len: bytes,
            copy_budget: i.copy.for_read(bytes)?,
            io_budget: i.io,
        };
        if frontend {
            // SPSX read later than the TPSX decoder and therefore wins in their overlap.
            let (base, bytes) = self.spsx.take_reusable_tail()?;
            self.physical
                .as_mut()
                .ok_or_else(|| error("frontend physical owner missing"))?
                .adopt_temporary_tail(base, bytes)?;
            self.font.run_with_reused_storage(
                context,
                input,
                c.font_tables,
                c.loading_bar,
                self.physical
                    .as_mut()
                    .ok_or_else(|| error("reused font physical owner missing"))?,
            )?;
        } else {
            self.font
                .run_with_loading_bar(context, input, c.font_tables, c.loading_bar)?;
        }
        let bytes = self.header(&mut c, i, wad::TAG_LPSX)?;
        self.lpsx
            .as_mut()
            .ok_or_else(|| error("LPSX owner moved"))?
            .run(
                lpsx::Context {
                    session: c.session,
                    services: c.services,
                    table: c.table,
                },
                lpsx::Input {
                    chunk_len: bytes,
                    language: i.language,
                    copy_budget: i.copy.for_read(bytes)?,
                    io_budget: i.io,
                },
            )?;
        let language = self.lpsx.take().ok_or_else(|| error("LPSX owner moved"))?;
        match language.into_handoff() {
            Ok(p) => self.language = Some(p),
            Err(p) => {
                self.lpsx = Some(*p);
                return Err(error("LPSX incomplete"));
            }
        }
        let bytes = self.header(&mut c, i, wad::TAG_DPSX)?;
        self.dpsx = Some(dpsx::Construction::new(
            self.physical
                .take()
                .ok_or_else(|| error("physical owner moved"))?,
        ));
        self.dpsx_report = Some(
            self.dpsx
                .as_mut()
                .ok_or_else(|| error("DPSX owner moved"))?
                .run(
                    dpsx::Context {
                        session: c.session,
                        services: c.services,
                        table: c.table,
                    },
                    dpsx::Input {
                        phase: crate::startup_dpsx_phase::Input {
                            chunk_len: bytes,
                            previous_world: 0,
                            previous_chain: 0,
                            budget: i.operations,
                        },
                        copy_budget: i.copy.for_read(bytes)?,
                        io_budget: i.io,
                        helper_budget: i.operations,
                    },
                )?,
        );
        let geometry = self.dpsx.take().ok_or_else(|| error("DPSX owner moved"))?;
        match finish::Construction::new(geometry, c.level) {
            Ok(p) => self.finish = Some(p),
            Err(p) => {
                self.dpsx = Some(*p);
                return Err(error("DPSX incomplete"));
            }
        }
        let bytes = self.header(&mut c, i, wad::TAG_PORT)?;
        let limits = finish::Limits {
            operations: i.operations,
            copy: i.copy,
            io: i.io,
        };
        self.finish
            .as_mut()
            .ok_or_else(|| error("finish owner missing"))?
            .load_port(
                finish::Context {
                    session: c.session,
                    services: c.services,
                    table: c.table,
                    level: c.level,
                    reflection: c.reflection,
                },
                bytes,
                limits,
            )?;
        let bytes = self.header(&mut c, i, wad::TAG_END)?;
        self.finish
            .as_mut()
            .ok_or_else(|| error("finish owner missing"))?
            .end_chunk(
                finish::Context {
                    session: c.session,
                    services: c.services,
                    table: c.table,
                    level: c.level,
                    reflection: c.reflection,
                },
                bytes,
                0,
                limits,
            )?;
        self.finish
            .as_mut()
            .ok_or_else(|| error("finish owner missing"))?
            .finish_with_history(
                finish::Context {
                    session: c.session,
                    services: c.services,
                    table: c.table,
                    level: c.level,
                    reflection: c.reflection,
                },
                i.arguments,
                limits,
                self.history.as_mut(),
            )
    }
}
