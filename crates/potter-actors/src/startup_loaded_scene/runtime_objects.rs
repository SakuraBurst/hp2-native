//! Actual graphics/UI storage transfer after the source10064..100DC calls.
use super::*;
use crate::{
    effect_nodes::{self, Nodes},
    effects::{Effects, Pool},
    engine_globals::Globals,
    ui_contexts::UiContexts,
};
/// Move-only runtime structures, produced without a second reset or allocator.
pub struct RuntimeObjects {
    pub(crate) effects: Effects,
    pub(crate) ui: UiContexts,
}
impl RuntimeObjects {
    pub(super) const GLOBAL_SPANS: &[(u32, u32)] = &[
        (0x70938, 48 * 84),
        (0x7DA30, 20),
        (0x7DA44, 68),
        (0x7E558, 0x5F4),
        (0x7EBCC, 0x5F4),
    ];
    /// Actual250-record pool and48 descriptor nodes, with per-byte residue validity.
    pub const fn effects(&self) -> &Effects {
        &self.effects
    }
    /// The actual sparse UI records, including unchanged neighboring bytes.
    pub const fn ui(&self) -> &UiContexts {
        &self.ui
    }
    pub(super) fn prepare(
        loaded: &Handoff,
        globals: &Globals,
        report: crate::startup_main_init::Pool,
    ) -> Result<Self, ActorError> {
        if report.count.checked_mul(68) != Some(report.bytes)
            || globals.read(0, 0x7DA38, 4)? != report.base
        {
            return Err(error("graphics allocation/count changed before adoption"));
        }
        let bytes = loaded.physical.view(report.base, report.bytes)?;
        let pool = Pool::adopt_reset(
            &bytes,
            report.base,
            globals.read(0, 0x7DA3C, 4)?,
            globals.read(0, 0x7DA40, 4)?,
        )?;
        let data = |base: u32, bytes: u32| {
            (base..base + bytes)
                .map(|a| {
                    globals
                        .bytes(a & !3)
                        .get((a & 3) as usize)
                        .copied()
                        .flatten()
                })
                .collect::<Vec<_>>()
        };
        let template = data(effect_nodes::TEMPLATE_ADDRESS, 68);
        let known = template.iter().filter(|b| b.is_some()).count();
        let template = if known == 0 {
            None
        } else if known == 68 {
            template.into_iter().collect::<Option<Vec<_>>>()
        } else {
            return Err(error(
                "partially known incoming descriptor template cannot be adopted",
            ));
        };
        let nodes = Nodes::adopt_reset(
            &data(0x70938, 48 * 84),
            globals.read(0, 0x7DA30, 4)?,
            globals.read(0, 0x7DA34, 4)?,
            template.as_deref(),
        )?;
        let mut effects = Effects::new(pool, nodes);
        effects.guest_base = report.base;
        let ui = UiContexts::adopt_globals(globals)?;
        Ok(Self { effects, ui })
    }
}
