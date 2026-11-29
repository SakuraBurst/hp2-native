//! Original constructor traversal using the completed loader's actual physical values.
use super::*;
use crate::{
    actor_bootstrap::{ConstructionInputs, ConstructorGlobals},
    initial_objects::{
        InitialConstructionInputs, InitialResource, SecondaryConstructionInputs,
        SecondaryTailScales,
    },
    startup_events::StartupEventKind,
};
use hp2_potter_static_world::Executable;
impl Pools {
    /// Continue3C154..3C1B8 on the actual pools and current history. The only caller residual
    /// here is the fourth transform word from the original loader's CPU temporary. Secondary
    /// tail scales come from actual adjacent pair-storage bytes; ordinary+150 stays per-record.
    /// No VM bytecode runs and no World is materialized by this operation.
    pub fn construct_all<O: FnMut(sound_sdk_platform::Event)>(
        &mut self,
        context: Context<'_, O>,
        executable: &Executable,
        transform_word_0c: i32,
    ) -> Result<(), ActorError> {
        if self.constructor_terminal || self.constructor_complete {
            return Err(error("constructor retry"));
        }
        if !self.loaded.physical.belongs_to(context.session)
            || !self.loaded.level.matches(&context.level.owner_key())
        {
            return Err(error("foreign constructor owners"));
        }
        context.services.check_table(context.table).map_err(error)?;
        context
            .services
            .check_loading_session(context.session)
            .map_err(error)?;
        if self.history.is_none() {
            self.bind_current_history(context.session, context.level)?;
        }
        self.transform_word_0c = Some(transform_word_0c);
        let result = self.construct_inner(context.session, executable, transform_word_0c);
        self.constructor_terminal = result.is_err();
        self.constructor_complete = result.is_ok();
        result
    }
    fn construct_inner(
        &mut self,
        session: &mut Session<GraphicsDevice>,
        executable: &Executable,
        transform_word_0c: i32,
    ) -> Result<(), ActorError> {
        let image = &self.loaded.geometry;
        let base = self.loaded.dpsx.allocation;
        let bytes = self
            .loaded
            .physical
            .view(base, u32::try_from(image.bytes().len()).map_err(error)?)?
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| error("unknown loaded DPSX byte"))?;
        let mut parsed = image.parsed().clone();
        if base.checked_add(u32::try_from(parsed.world_header).map_err(error)?)
            != Some(self.loaded.world)
        {
            return Err(error("actual world/header identity"));
        }
        for (&offset, &target) in &parsed.relocations {
            let actual = self
                .loaded
                .physical
                .read(0x3BE18, base.wrapping_add(offset), 4)?;
            if actual != target.map_or(0, |v| base.wrapping_add(v)) {
                return Err(error(format!("actual relocation differs at{offset:X}")));
            }
        }
        let header = bytes
            .get(parsed.world_header..parsed.world_header + 0x98)
            .ok_or_else(|| error("physical world header"))?;
        parsed.world_header_bytes = header.to_vec();
        let resource = InitialResource::new(&bytes, &parsed);
        let counts = resource.creation_table().map_err(error)?;
        if u32::from(counts.primary_capacity) != self.report.primary_count
            || counts.secondary_capacity != self.report.secondary_count
        {
            return Err(error("physical constructor capacity changed"));
        }
        let flag = session.update(|p| p.globals.read(0x39870, 0x803EC, 4))?;
        let globals = ConstructorGlobals {
            word_803ec_nonzero: flag != 0,
            bytes_803e0: [0; 3],
        };
        if globals.word_803ec_nonzero {
            // The prefix just cleared this predicate. Mutating it outside this continuous owner
            // is not an alternative source path for this preconstructor handoff.
            return Err(error("pool reset global changed before constructors"));
        }
        let end = self
            .report
            .secondary
            .checked_add(
                self.report
                    .secondary_count
                    .checked_mul(204)
                    .ok_or_else(|| error("secondary tail"))?,
            )
            .ok_or_else(|| error("secondary tail"))?;
        let address = end
            .checked_add(4)
            .ok_or_else(|| error("secondary scale tail"))?;
        session.update(|p| {
            self.loaded
                .physical
                .adopt_retained_globals(&mut p.globals, address, 6)
        })?;
        // Read knownness without inventing source loads or values for old GPU-packet lanes.
        let lanes = self.loaded.physical.view(address, 6)?;
        let scales = if let Some(missing) = lanes.iter().position(Option::is_none) {
            SecondaryTailScales::Unknown {
                address: address + missing as u32,
            }
        } else {
            let bytes = lanes
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| error("secondary scale knownness changed"))?;
            let half = |i| -> Result<u16, ActorError> {
                let pair = bytes
                    .get(i..i + 2)
                    .ok_or_else(|| error("secondary scale pair"))?;
                Ok(u16::from_le_bytes(
                    pair.try_into()
                        .map_err(|_| error("secondary scale width"))?,
                ))
            };
            SecondaryTailScales::Known([half(0)?, half(2)?, half(4)?])
        };
        self.initial
            .construct_all(
                resource,
                executable,
                InitialConstructionInputs {
                    ordinary: ConstructionInputs {
                        globals,
                        residual_half_150: None,
                    },
                    secondary: SecondaryConstructionInputs {
                        transform_word_0c,
                        matrix_scales: scales,
                    },
                },
            )
            .map_err(error)?;
        let language = session.update(|p| p.globals.read(0x3C160, 0x802D0, 4))?;
        // Traversal has ended: move/resume the retained journal, never reset it.
        let mut journal = self.initial.take_startup_journal();
        let result = crate::initial_loader_globals::write_vm_language_after_constructors(
            &mut self.vm_globals,
            language,
            |s| journal.record(StartupEventKind::LoaderGlobal(s)),
        );
        self.initial
            .resume_startup_journal(journal)
            .map_err(error)?;
        result
    }
}
