//! Storage adoption from the actual completed native pool-prefix producer.
//! This private entry cannot be used to import arbitrary public reports or RAM fixtures.
use super::{
    FrameBlocks, GuestObjectLayout, InitialState, ObjectPool, SecondaryPool,
    initial_pool_residue::PrimaryResidue,
};
use crate::{
    ActorError,
    actor::{Block, OBJECT_SIZE},
    actor_bootstrap::ObjectId,
    startup_pool_prefix::Report,
    startup_tpsx_construction::Payload,
};
fn error(e: impl std::fmt::Display) -> ActorError {
    ActorError::Range(format!("native physical pool adoption: {e}"))
}
impl InitialState {
    pub(crate) fn adopt_native_pool_prefix(
        report: Report,
        physical: &Payload,
    ) -> Result<Self, ActorError> {
        let frames = physical.view(
            report.frames,
            report
                .frame_words
                .checked_mul(4)
                .ok_or_else(|| error("frame size"))?,
        )?;
        let frames = FrameBlocks::adopt_reset_payload(report.frame_words, report.frames, &frames)
            .map_err(error)?;
        let primary = physical.view(
            report.primary,
            report
                .primary_count
                .checked_mul(364)
                .ok_or_else(|| error("primary size"))?,
        )?;
        let secondary = physical.view(
            report.secondary,
            report
                .secondary_count
                .checked_mul(204)
                .ok_or_else(|| error("secondary size"))?,
        )?;
        let secondary = SecondaryPool::adopt_reset_payload(
            report.secondary_count,
            report.secondary,
            &secondary,
        )
        .map_err(error)?;
        let mut records = Vec::with_capacity(report.primary_count as usize);
        for (i, raw) in primary.chunks_exact(OBJECT_SIZE).enumerate() {
            let mut record = Block::unknown(OBJECT_SIZE, "actual native primary pool");
            for (offset, byte) in raw.iter().enumerate() {
                if let Some(byte) = byte {
                    record.set_u8(offset as u32, *byte)?;
                }
            }
            let previous = i
                .checked_sub(1)
                .map_or(0, |i| report.primary + i as u32 * 364);
            if record.u32(12)? != previous {
                return Err(error("primary free link differs from completed prefix"));
            }
            records.push(record);
        }
        let primary = ObjectPool::new(
            (0..report.primary_count)
                .rev()
                .map(|i| ObjectId(i as usize))
                .collect(),
            report.primary_count,
        );
        let mut initial = Self::new(primary, secondary, frames);
        initial.primary_residue = Some(PrimaryResidue {
            layout: GuestObjectLayout {
                primary_base: report.primary,
                secondary_base: report.secondary,
            },
            records,
            reset_complete: true,
        });
        initial.initial_pairs = Some((report.pair_count, Vec::new()));
        initial.pools_reset = true;
        Ok(initial)
    }
}
