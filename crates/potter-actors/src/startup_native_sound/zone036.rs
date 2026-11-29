//! Original `52658` camera-zone sound update on the retained native owners.
use super::*;

const ZONE_ADDRESS: u32 = 0x0007_F280;

impl NativeSound {
    pub(crate) fn update_zone(
        &mut self,
        world: &World,
        parameter_address: u32,
        budget: usize,
        observe: impl FnMut(crate::sound_native_table::ZoneEvent),
    ) -> Result<(), ActorError> {
        self.check_world(world)?;
        let result = (|| {
            let zone = world.engine.words.read(0x0005_2660, ZONE_ADDRESS, 4)?;
            let requested_mask = 1u32.wrapping_shl(zone);
            self.services
                .update_zone(
                    &mut self.table,
                    crate::sound_native_table::ZoneUpdate {
                        requested_mask,
                        parameter_address,
                        budget,
                    },
                    observe,
                )
                .map_err(|error| failure(error, None))
        })();
        self.complete(result)
    }
}
