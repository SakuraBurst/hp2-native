//! Shared source11220/SLUS101C64 display-origin stores.
use crate::ActorError;
/// The executable's own scalar addresses and instruction base.
#[derive(Clone, Copy)]
pub struct Layout {
    /// Entry instruction.
    pub pc: u32,
    /// Second draw Y, vertical origin, first Y, horizontal origin, second Y, second X, first X.
    pub addresses: [u32; 7],
}
/// US.GAM11220 layout.
pub const GAME: Layout = Layout {
    pc: 0x11220,
    addresses: [
        0x7DE4E, 0x7CB90, 0x7DDB2, 0x7CB8C, 0x7DDC6, 0x7DDCC, 0x7DDB8,
    ],
};
/// SLUS101C64 layout.
pub const LOADER: Layout = Layout {
    pc: 0x101C64,
    addresses: [
        0x11127E, 0x1110A4, 0x1111E2, 0x1110A0, 0x1111F6, 0x1111FC, 0x1111E8,
    ],
};
/// One ordered load/store against the actual owner. `None` loads a halfword; `Some` stores it.
pub fn execute(
    layout: Layout,
    mut access: impl FnMut(u32, u32, Option<u32>) -> Result<u32, ActorError>,
) -> Result<(), ActorError> {
    let [draw_y, y, first_y, x, second_y, second_x, first_x] = layout.addresses;
    let pc = layout.pc;
    let draw_y = access(pc, draw_y, None)?;
    let y = access(pc.wrapping_add(4), y, None)?;
    access(pc.wrapping_add(16), first_y, Some(draw_y.wrapping_sub(y)))?;
    let x = access(pc.wrapping_add(20), x, None)?;
    access(pc.wrapping_add(28), second_y, Some(y.wrapping_neg()))?;
    access(pc.wrapping_add(32), second_x, Some(x))?;
    access(pc.wrapping_add(36), first_x, Some(x))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_x_keeps_the_preceding_y_store() {
        let mut writes = Vec::new();
        let result = execute(LOADER, |p, a, v| {
            if let Some(v) = v {
                writes.push((p, a, v));
                return Ok(0);
            }
            match a {
                0x11127E => Ok(256),
                0x1110A4 => Ok(3),
                _ => Err(ActorError::Range("missing x".into())),
            }
        });
        assert!(result.is_err());
        assert_eq!(writes, [(0x101C74, 0x1111E2, 253)]);
    }
}
