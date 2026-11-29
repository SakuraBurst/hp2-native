//! Storybook image reads on the scene's existing archive/CD/allocator owners.
use super::*;
use crate::startup_native_archive::{Destination, Read, Reader};
pub(crate) struct Image {
    pub base: u32,
    pub bytes: Vec<u8>,
}
struct Buffer {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl Destination for Buffer {
    fn write_byte(&mut self, _: u32, address: u32, value: u8) -> Result<bool, ActorError> {
        let offset = address
            .checked_sub(self.base)
            .ok_or_else(|| failure("storybook image destination", None))?;
        let slot = self
            .bytes
            .get_mut(offset as usize)
            .ok_or_else(|| failure("storybook image destination", None))?;
        *slot = Some(value);
        Ok(true)
    }
}
impl NativeSound {
    pub(crate) fn story_allocate(
        &mut self,
        world: &World,
        vm: &OwnerKey,
        bytes: u32,
        pc: u32,
    ) -> Result<u32, ActorError> {
        self.check_binding(world, vm)?;
        self.table
            .allocate_scene_observed(bytes, pc, |_| {})
            .map_err(|e| failure(e, None))
    }
    pub(crate) fn story_read(
        &mut self,
        world: &World,
        vm: &OwnerKey,
        name: &std::ffi::CStr,
    ) -> Result<Image, ActorError> {
        self.check_binding(world, vm)?;
        // 1086C requests rounded_size+alignment, then adds alignment-remainder (including 64).
        let raw = self
            .table
            .allocate_scene_observed(0x1F040, 0x12434, |_| {})
            .map_err(|e| failure(e, None))?;
        let base = raw.wrapping_add(64u32.wrapping_sub(raw % 64));
        let mut buffer = Buffer {
            base,
            bytes: vec![None; 0x1E200],
        };
        let mut reader = Reader::new();
        let mut globals = world.engine.words.share();
        reader.open_scene_name(
            &mut self.services,
            &mut self.table,
            &mut globals,
            name,
            self.inputs.io_budget,
        )?;
        reader.read(
            &mut self.services,
            &mut self.table,
            &mut buffer,
            Read {
                address: base,
                bytes: 0x1E200,
                copy_budget: crate::startup_archive_read::copy_budget(0x1E200)?,
                io_budget: self.inputs.io_budget,
            },
        )?;
        reader.close(&mut self.services, &mut self.table, self.inputs.io_budget)?;
        let bytes = buffer
            .bytes
            .into_iter()
            .collect::<Option<Vec<u8>>>()
            .ok_or_else(|| failure("storybook image incomplete", None))?;
        Ok(Image { base, bytes })
    }
    pub(crate) fn story_release(
        &mut self,
        world: &World,
        vm: &OwnerKey,
        base: u32,
        pc: u32,
    ) -> Result<(), ActorError> {
        self.check_binding(world, vm)?;
        self.table
            .rollback_scene_address_observed(base, pc, |_| {})
            .map(|_| ())
            .map_err(|e| failure(e, None))
    }
}
