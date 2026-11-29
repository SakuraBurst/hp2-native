//! TPSX scratch bytes retained by the subsequent primary pool allocation.

use super::{
    FrameBlocks, GuestObjectLayout, InitialError, InitialResource, InitialState, PoolError,
};
use crate::actor::{Block, OBJECT_SIZE};
use hp2_potter_static_world::tpsx::TexturePages;

#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub(super) struct PrimaryResidue {
    pub(super) layout: GuestObjectLayout,
    pub(super) records: Vec<Block>,
    pub(super) reset_complete: bool,
}

impl PrimaryResidue {
    fn decode(
        capacity: u32,
        layout: GuestObjectLayout,
        scratch_base: u32,
        pages: &TexturePages,
    ) -> Result<Self, PoolError> {
        if !pages.rle {
            return Err(PoolError::ResidueRequiresRle);
        }
        let pool_base = layout.primary_base;
        let pool_end = capacity
            .checked_mul(super::PRIMARY_OBJECT_STRIDE)
            .and_then(|bytes| pool_base.checked_add(bytes))
            .ok_or(PoolError::ResidueRange)?;
        let scratch_bytes = pages
            .pages
            .iter()
            .try_fold(0u32, |count, page| {
                count.checked_add(u32::try_from(page.words.len()).ok()?.checked_mul(2)?)
            })
            .ok_or(PoolError::ResidueRange)?;
        scratch_base
            .checked_add(scratch_bytes)
            .ok_or(PoolError::ResidueRange)?;
        if !pool_base.is_multiple_of(4) || !scratch_base.is_multiple_of(2) {
            return Err(PoolError::ResidueRange);
        }
        let mut records = (0..capacity)
            .map(|_| Block::unknown(OBJECT_SIZE, "resource-derived primary pool"))
            .collect::<Vec<_>>();
        let mut address = scratch_base;
        for page in &pages.pages {
            for word in &page.words {
                if let Some(word) = word {
                    for (part, byte) in word.to_le_bytes().into_iter().enumerate() {
                        let at = address.wrapping_add(part as u32);
                        if at >= pool_base && at < pool_end {
                            let offset = at.wrapping_sub(pool_base);
                            records
                                .get_mut((offset / super::PRIMARY_OBJECT_STRIDE) as usize)
                                .ok_or(PoolError::ResidueRange)?
                                .set_u8(offset % super::PRIMARY_OBJECT_STRIDE, byte)
                                .map_err(|_| PoolError::ResidueRange)?;
                        }
                    }
                }
                address = address.wrapping_add(2);
            }
        }
        Ok(Self {
            layout,
            records,
            reset_complete: false,
        })
    }
}

impl InitialState {
    /// Resets both pools after established TPSX scratch reuse, preserving unwritten bytes.
    ///
    /// Bases are explicit allocator inputs. The caller must establish that the decoded resource
    /// is the last writer of these spans before reset. Only written decoder halfwords define
    /// bytes; reset and constructor stores replace their actual lanes. The handoff requires this
    /// same layout and moves the resulting primary records into World, discarding the seed.
    pub fn reset_with_all_pool_tpsx_residue(
        resource: InitialResource<'_>,
        frames: FrameBlocks,
        layout: GuestObjectLayout,
        scratch_base: u32,
        pages: &TexturePages,
    ) -> Result<Self, InitialError> {
        let primary = PrimaryResidue::decode(
            u32::from(resource.creation_table()?.primary_capacity),
            layout,
            scratch_base,
            pages,
        )
        .map_err(InitialError::PrimaryResidue)?;
        let mut state = Self::reset_with_tpsx_residue(
            resource,
            frames,
            layout.secondary_base,
            scratch_base,
            pages,
        )?;
        state.primary_residue = Some(primary);
        Ok(state)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use hp2_potter_static_world::tpsx::{Page, PageRect};

    fn pages(words: Vec<Option<u16>>) -> TexturePages {
        TexturePages {
            flags: 2,
            word_7e000: None,
            records: Vec::new(),
            records_range: 0..0,
            pixels_range: 0..0,
            rle: true,
            rle_overshoot: 0,
            pages: vec![Page {
                rect: PageRect {
                    x: 0,
                    y: 0,
                    w: 256,
                    h: 256,
                },
                words,
            }],
        }
    }

    #[test]
    fn primary_residue_keeps_partial_halfwords_and_page_boundaries() {
        let layout = GuestObjectLayout {
            primary_base: 0x1000,
            secondary_base: 0x2000,
        };
        let mut source = pages(vec![Some(0x1234), None, Some(0xABCD)]);
        source.pages.push(Page {
            rect: source.pages[0].rect,
            words: vec![Some(0x80FF)],
        });
        let residue = PrimaryResidue::decode(1, layout, 0x1000, &source).unwrap();
        let block = &residue.records[0];
        assert_eq!(block.u16(0).unwrap(), 0x1234);
        assert!(block.u16(2).is_err());
        assert!(block.u32(0).is_err());
        assert_eq!(block.u32(4).unwrap(), 0x80FF_ABCD);
        assert!(block.u8(8).is_err());
        let outside = PrimaryResidue::decode(1, layout, 0x2000, &source).unwrap();
        assert!(outside.records[0].u8(0).is_err());
    }

    #[test]
    fn primary_residue_rejects_bad_spans_and_non_rle_upload() {
        let mut source = pages(vec![Some(1); 8]);
        for (capacity, base, scratch) in [
            (1, 1, 0),
            (1, 0, 1),
            (u32::MAX, 0, 0),
            (1, 0xFFFF_FFFC, 0),
            (1, 0, 0xFFFF_FFFE),
        ] {
            let layout = GuestObjectLayout {
                primary_base: base,
                secondary_base: 0,
            };
            assert!(matches!(
                PrimaryResidue::decode(capacity, layout, scratch, &source),
                Err(PoolError::ResidueRange)
            ));
        }
        source.rle = false;
        assert!(matches!(
            PrimaryResidue::decode(
                1,
                GuestObjectLayout {
                    primary_base: 0,
                    secondary_base: 0
                },
                0,
                &source
            ),
            Err(PoolError::ResidueRequiresRle)
        ));
    }
}
