//! Original `62A9C` draw-mode/texture-window packet builder on live caller-owned storage.
use crate::ActorError;

/// Actual packet and optional rectangle owner; failed operations retain their completed prefix.
pub trait Owner {
    /// Performs the original unsigned byte load.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Performs a halfword load; the builder applies the source signed extension.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Completes a source store, reporting it only after success.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

/// Executes `62A9C..62B2C` with `a0..a3` followed by the actual `sp+10` word.
/// The null texture-window branch writes a GP0 NOP. It does not fabricate a rectangle or clear
/// the packet link's three low bytes. The caller discards the source scalar return.
pub fn execute(owner: &mut impl Owner, args: [u32; 5]) -> Result<(), ActorError> {
    let [packet, dither, draw_to_display, page, rectangle] = args;
    owner.write(0x62AB0, packet.wrapping_add(3), 1, 2)?;
    let mode = 0xE100_0000
        | if draw_to_display != 0 { 0x200 } else { 0 }
        | (page & 0x9FF)
        | if dither != 0 { 0x400 } else { 0 };
    owner.write(0x62ACC, packet.wrapping_add(4), 4, mode)?;
    if rectangle == 0 {
        return owner.write(0x62B24, packet.wrapping_add(8), 4, 0);
    }
    let y = u32::from(owner.read8(0x62AD4, rectangle.wrapping_add(2))?);
    let x = u32::from(owner.read8(0x62AD8, rectangle)?);
    let height = i32::from(owner.read16(0x62AF4, rectangle.wrapping_add(6))? as i16) as u32;
    let width = i32::from(owner.read16(0x62AF8, rectangle.wrapping_add(4))? as i16) as u32;
    let window = 0xE200_0000
        | ((y >> 3) << 15)
        | ((x >> 3) << 10)
        | (height.wrapping_neg().wrapping_shl(2) & 0x3E0)
        | ((width.wrapping_neg() & 0xFF) >> 3);
    owner.write(0x62B20, packet.wrapping_add(8), 4, window)
}
