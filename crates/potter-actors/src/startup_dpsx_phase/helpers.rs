//! Native source callees, sharing the caller's physical owner and exact operation order.
use super::*;
mod packets;

/// Executes a DPSX game-local callee. Allocate/read/SDK operations remain required owner calls.
/// `budget` bounds actual memory/call operations and never supplies a fabricated return value.
pub fn execute_helper(
    owner: &mut impl Owner,
    operation: Operation,
    budget: usize,
) -> Result<(), ActorError> {
    let mut w = Walk {
        owner,
        budget,
        cursor: 0,
        world: 0,
        chain: 0,
    };
    match operation {
        Operation::Background(pointer) => w.background(pointer),
        Operation::Environment(mode) => w.environment(mode),
        Operation::ElementWords(world) => w.element_words(world),
        Operation::SoundTables(auxiliary, table) => w.sound_tables(auxiliary, table),
        Operation::LightAllocation(count) => {
            w.w(0x1EC10, 0x7E024, count)?;
            let base = w.alloc(0x1EC18, count.wrapping_shl(3))?;
            w.w(0x1EC28, 0x7E11C, base)
        }
        other => Err(ActorError::Range(format!(
            "DPSX helper requires external operation {other:?}"
        ))),
    }
}
impl<O: Owner> Walk<'_, O> {
    fn background(&mut self, pointer: u32) -> Result<(), ActorError> {
        if pointer == 0 {
            self.sb(0x11208, 0x7DE64, 0)?;
            return self.sb(0x1120C, 0x7DE08, 0);
        }
        self.sb(0x111F0, 0x7DE64, 1)?;
        self.sb(0x111F4, 0x7DE08, 1)?;
        for (read_pc, write_pc, offset, destination) in [
            (0x11190, 0x11198, 0, 0x7DE09),
            (0x1119C, 0x111A4, 1, 0x7DE0A),
            (0x111A8, 0x111B0, 2, 0x7DE0B),
            (0x111B4, 0x111BC, 0, 0x7DE65),
            (0x111C0, 0x111C8, 1, 0x7DE66),
            (0x111CC, 0x111D4, 2, 0x7DE67),
        ] {
            let value = self.b(read_pc, add(pointer, offset))?;
            self.sb(write_pc, destination, value)?;
        }
        Ok(())
    }
    fn element_words(&mut self, world: u32) -> Result<(), ActorError> {
        let mut count = self.h(0x173F0, add(world, 0x1A))?;
        let mut index = 0u32;
        while (index as i32) < count as i32 {
            let table = self.r(0x17404, add(world, 0x50))?;
            let word = self.r(0x17410, add(add(table, mul(index, 24)), 0xC))?;
            let elements = self.r(0x17428, add(world, 0x3C))?;
            self.w(
                0x17434,
                add(add(elements, mul(word >> 16, 24)), 0x14),
                word & 0xFFFF,
            )?;
            count = self.h(0x17438, add(world, 0x1A))?;
            index = add(index, 1);
        }
        Ok(())
    }
    fn sound_tables(&mut self, auxiliary: u32, table: u32) -> Result<(), ActorError> {
        let context = self.r(0x53514, 0x7DA08)?;
        if context == 0 {
            return Ok(());
        }
        let count = self.r(0x53524, context)?;
        if count == 0 || auxiliary == 0 || table == 0 {
            return Ok(());
        }
        let divisor = count.wrapping_shl(4);
        let size = self.r(0x53544, table)?;
        if divisor == 0 {
            return Err(ActorError::Range(
                "DPSX sound table source BREAK 53558".into(),
            ));
        }
        self.w(0x53560, 0x7DA18, auxiliary)?;
        self.w(0x53564, 0x7DA1C, table)?;
        self.w(0x5356C, table, size / divisor)?;
        self.w(0x53570, add(context, 8), table)?;
        self.w(0x53574, add(context, 4), 1)
    }
    fn sound_environment(&mut self, mode: u32) -> Result<(), ActorError> {
        // 5262C sign-extends both arguments; 4FF9C consumes only a0.
        let mode = mode as i16 as i32 as u32;
        let context = self.r(0x4FF9C, 0x7D914)?;
        if context != 0 && self.r(0x4FFAC, add(context, 0x80))? != mode {
            let flags = self.r(0x4FFBC, add(context, 0x7C))?;
            self.w(0x4FFC0, add(context, 0x80), mode)?;
            self.w(0x4FFC8, add(context, 0x7C), flags | 1)?;
        }
        Ok(())
    }
    fn environment(&mut self, mode: u32) -> Result<(), ActorError> {
        let environment = self.r(0x486BC, 0x7E0F8)?;
        if environment == 0 {
            return Ok(());
        }
        let value = self.h(0x486D0, add(environment, 0x30))?;
        let offset = self.r(0x486D4, add(environment, 0x34))?;
        let shift = self.r(0x486D8, add(environment, 0x38))?;
        let distance = self.r(0x486DC, add(environment, 0x50))?;
        self.w(0x486E8, 0x7F3C4, value)?;
        self.w(0x486F8, 0x7F3B0, offset)?;
        self.w(0x48700, 0x802A4, shift)?;
        if distance.wrapping_sub(0x1000) > 0x13000 {
            self.w(0x48710, 0x7E4D8, 0x9000000)?;
        } else {
            self.w(0x48728, 0x7E4D8, mul(distance, distance))?;
        }
        let shift = self.r(0x48730, 0x802A4)?;
        let environment = self.r(0x48738, 0x7E0F8)?;
        let offset = self.r(0x48754, 0x7F3B0)?;
        let far_offset = self.r(0x48758, add(environment, 0x3C))?;
        let far_shift = self.r(0x4875C, add(environment, 0x40))?;
        self.w(0x48770, 0x80228, far_shift)?;
        let delta = ((shift & 1) + 2).wrapping_shl(((shift as i32 >> 1) as u32).wrapping_add(8));
        let far_delta =
            ((far_shift & 1) + 2).wrapping_shl(((far_shift as i32 >> 1) as u32).wrapping_add(8));
        self.w(0x48788, 0x7F428, add(delta, offset))?;
        self.w(0x48790, 0x7E0F4, far_offset)?;
        self.w(0x48798, 0x7E4CC, add(far_delta, far_offset))?;
        if mode == 0 {
            self.background(add(environment, 0x48))?;
        }
        let environment = self.r(0x487B0, 0x7E0F8)?;
        let flags = self.h(0x487B8, add(environment, 0x4E))?;
        self.sound_environment(flags & 0xF)?;
        let environment = self.r(0x487D4, 0x7E0F8)?;
        if self.r(0x487DC, add(environment, 0x24))? != 0 {
            self.environment_packets(environment)?;
        }
        Ok(())
    }
}
