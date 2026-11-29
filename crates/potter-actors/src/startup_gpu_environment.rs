//! Native display/draw-environment initializers and their reached packet-word helpers.
//!
//! This is the bounded `5F164`, `5F1E4`, `60DFC` and `62BCC` source slice. It owns neither a GPU
//! device nor generic packet execution. Scalar storage stays on [`Owner`]; all direct callees in
//! these windows (`5F6AC`, `5F744`, `5F7DC` and `67A08`) are implemented locally.

use crate::ActorError;

const SCREEN_WIDTH: u32 = 0x0007_4A84;
const SCREEN_HEIGHT: u32 = 0x0007_4A86;
const VIDEO_MODE: u32 = 0x0007_5614;

/// Required nested operations outside this component.
///
/// This enum is intentionally uninhabited: every direct callee in the four ported windows is a
/// proven local helper. It makes the absence of an external service explicit without fabricating a
/// successful nested call. A future wider window must add a source-typed variant and implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {}

/// Caller-owned scalar storage and the typed nested-call boundary.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;
    /// Executes an unsigned little-endian halfword load at `pc` from `address`.
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError>;
    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;
    /// Reads only bits retained by the immediately following source operation.
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read32(pc, address).map(|value| value & mask)
    }
    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    /// `value` is the source register; the owner applies the store width.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Executes a typed unported nested call and returns its source `v0`.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}

#[derive(Clone, Copy)]
struct ClipPcs {
    x_signed: u32,
    x_unsigned: u32,
    y_signed: u32,
    y_unsigned: u32,
}

const AREA_PCS: ClipPcs = ClipPcs {
    x_signed: 0x0005_F6C0,
    x_unsigned: 0x0005_F6D4,
    y_signed: 0x0005_F6FC,
    y_unsigned: 0x0005_F710,
};
const OFFSET_PCS: ClipPcs = ClipPcs {
    x_signed: 0x0005_F758,
    x_unsigned: 0x0005_F76C,
    y_signed: 0x0005_F794,
    y_unsigned: 0x0005_F7A8,
};

fn signed_half(owner: &mut impl Owner, pc: u32, address: u32) -> Result<u32, ActorError> {
    Ok(i32::from(owner.read16(pc, address)? as i16) as u32)
}

fn clip_coordinate(
    owner: &mut impl Owner,
    value: u32,
    address: u32,
    signed_pc: u32,
    unsigned_pc: u32,
) -> Result<u32, ActorError> {
    let signed = i32::from(value as u16 as i16);
    if signed < 0 {
        return Ok(0);
    }
    let dimension = i32::from(owner.read16(signed_pc, address)? as i16);
    let above_limit = dimension.wrapping_sub(1) < signed;
    let unsigned_dimension = u32::from(owner.read16(unsigned_pc, address)?);
    if above_limit {
        Ok(unsigned_dimension.wrapping_sub(1))
    } else {
        Ok(value)
    }
}

fn clipped_packet(
    owner: &mut impl Owner,
    x: u32,
    y: u32,
    command: u32,
    pcs: ClipPcs,
) -> Result<u32, ActorError> {
    let x = clip_coordinate(owner, x, SCREEN_WIDTH, pcs.x_signed, pcs.x_unsigned)?;
    let y = clip_coordinate(owner, y, SCREEN_HEIGHT, pcs.y_signed, pcs.y_unsigned)?;
    Ok(command | ((y & 0x3FF).wrapping_shl(10)) | (x & 0x3FF))
}

fn signed_sum_low_half(first: u16, second: u16) -> u32 {
    let sum = u32::from(first)
        .wrapping_add(u32::from(second))
        .wrapping_sub(1);
    i32::from(sum as u16 as i16) as u32
}

/// Executes complete `5F164(environment, rectangle)` through `5F1E0`.
///
/// `environment` is source `a0`; `rectangle` is source `a1` and supplies four little-endian
/// halfwords x/y/width/height. Both initial coordinates use LH, while the four rectangle fields
/// used to form the lower-right coordinate use LHU. The function returns the E400 packet word left
/// in source `v0`; it also stores that word at environment+8 after storing the E300 word at +4.
pub fn execute_5f164(
    owner: &mut impl Owner,
    environment: u32,
    rectangle: u32,
) -> Result<u32, ActorError> {
    owner.write(0x0005_F180, environment.wrapping_add(3), 1, 2)?;
    let x = signed_half(owner, 0x0005_F184, rectangle)?;
    let y = signed_half(owner, 0x0005_F188, rectangle.wrapping_add(2))?;
    let area = execute_5f6ac(owner, x, y)?;
    owner.write(0x0005_F194, environment.wrapping_add(4), 4, area)?;

    let x = owner.read16(0x0005_F198, rectangle)?;
    let width = owner.read16(0x0005_F19C, rectangle.wrapping_add(4))?;
    let y = owner.read16(0x0005_F1A0, rectangle.wrapping_add(2))?;
    let right = signed_sum_low_half(x, width);
    let height = owner.read16(0x0005_F1B0, rectangle.wrapping_add(6))?;
    let bottom = signed_sum_low_half(y, height);
    let offset = execute_5f744(owner, right, bottom)?;
    owner.write(0x0005_F1CC, environment.wrapping_add(8), 4, offset)?;
    Ok(offset)
}

/// Executes complete `5F1E4(environment, origin)` through `5F220`.
///
/// `environment` is source `a0`; `origin` is source `a1` and supplies signed halfword x/y values.
/// The returned E500 word is the value left in source `v0` by local helper `5F7DC`. Environment+8
/// is cleared after the E500 store; no screen-dimension loads occur in this window.
pub fn execute_5f1e4(
    owner: &mut impl Owner,
    environment: u32,
    origin: u32,
) -> Result<u32, ActorError> {
    owner.write(0x0005_F1F8, environment.wrapping_add(3), 1, 2)?;
    let x = signed_half(owner, 0x0005_F1FC, origin)?;
    let y = signed_half(owner, 0x0005_F200, origin.wrapping_add(2))?;
    let word = execute_5f7dc(x, y);
    owner.write(0x0005_F20C, environment.wrapping_add(4), 4, word)?;
    owner.write(0x0005_F210, environment.wrapping_add(8), 4, 0)?;
    Ok(word)
}

/// Executes complete `60DFC` draw-environment initialization through `60EAC`.
///
/// `args` contains source `a0..a3` followed by the caller stack word at +0x10:
/// environment, x, y, width and height. The local `67A08` helper reads video mode before any store.
/// The height flag uses signed full-word comparisons against 257 for zero video mode and 289 for
/// nonzero mode; it does not compare the truncated halfword. Source `v0` returns `environment`.
pub fn execute_60dfc(owner: &mut impl Owner, args: [u32; 5]) -> Result<u32, ActorError> {
    let [environment, x, y, width, height] = args;
    let video = owner.read32(0x0006_7A0C, VIDEO_MODE)?;
    owner.write(0x0006_0E34, environment, 2, x)?;
    owner.write(0x0006_0E38, environment.wrapping_add(2), 2, y)?;
    owner.write(0x0006_0E3C, environment.wrapping_add(4), 2, width)?;
    for (pc, offset) in [
        (0x0006_0E40, 0x0C),
        (0x0006_0E44, 0x0E),
        (0x0006_0E48, 0x10),
        (0x0006_0E4C, 0x12),
    ] {
        owner.write(pc, environment.wrapping_add(offset), 2, 0)?;
    }
    for (pc, offset) in [
        (0x0006_0E50, 0x19),
        (0x0006_0E54, 0x1A),
        (0x0006_0E58, 0x1B),
    ] {
        owner.write(pc, environment.wrapping_add(offset), 1, 0)?;
    }
    owner.write(0x0006_0E5C, environment.wrapping_add(0x16), 1, 1)?;
    owner.write(0x0006_0E64, environment.wrapping_add(6), 2, height)?;
    let height_limit = if video == 0 { 0x101 } else { 0x121 };
    let height_flag = u32::from((height as i32) < height_limit);
    owner.write(0x0006_0E74, environment.wrapping_add(0x17), 1, height_flag)?;
    owner.write(0x0006_0E80, environment.wrapping_add(8), 2, x)?;
    owner.write(0x0006_0E84, environment.wrapping_add(0x0A), 2, y)?;
    owner.write(0x0006_0E88, environment.wrapping_add(0x14), 2, 10)?;
    owner.write(0x0006_0E8C, environment.wrapping_add(0x18), 1, 0)?;
    Ok(environment)
}

/// Executes complete `62BCC` display-environment initialization through its JR delay slot.
///
/// `args` contains source `a0..a3` followed by caller stack word +0x10:
/// environment, x, y, width and height. The function performs exactly twelve stores, preserves the
/// unusual byte-store order +11/+10/+13/+12 and writes height last at `62C04`. Source `v0` returns
/// `environment`.
pub fn execute_62bcc(owner: &mut impl Owner, args: [u32; 5]) -> Result<u32, ActorError> {
    let [environment, x, y, width, height] = args;
    owner.write(0x0006_2BD4, environment, 2, x)?;
    owner.write(0x0006_2BD8, environment.wrapping_add(2), 2, y)?;
    owner.write(0x0006_2BDC, environment.wrapping_add(4), 2, width)?;
    for (pc, offset) in [
        (0x0006_2BE0, 8),
        (0x0006_2BE4, 0x0A),
        (0x0006_2BE8, 0x0C),
        (0x0006_2BEC, 0x0E),
    ] {
        owner.write(pc, environment.wrapping_add(offset), 2, 0)?;
    }
    for (pc, offset) in [
        (0x0006_2BF0, 0x11),
        (0x0006_2BF4, 0x10),
        (0x0006_2BF8, 0x13),
        (0x0006_2BFC, 0x12),
    ] {
        owner.write(pc, environment.wrapping_add(offset), 1, 0)?;
    }
    owner.write(0x0006_2C04, environment.wrapping_add(6), 2, height)?;
    Ok(environment)
}

/// Source helper `5F6AC(x,y)`, including its signed dimension loads and clipping branches.
pub fn execute_5f6ac(owner: &mut impl Owner, x: u32, y: u32) -> Result<u32, ActorError> {
    clipped_packet(owner, x, y, 0xE3000000, AREA_PCS)
}
/// Source helper `5F744(x,y)`, including its signed dimension loads and clipping branches.
pub fn execute_5f744(owner: &mut impl Owner, x: u32, y: u32) -> Result<u32, ActorError> {
    clipped_packet(owner, x, y, 0xE4000000, OFFSET_PCS)
}
/// Source helper `5F7DC(x,y)` forming the original drawing offset command.
pub const fn execute_5f7dc(x: u32, y: u32) -> u32 {
    0xE5000000 | ((y & 0x7FF) << 11) | (x & 0x7FF)
}
