//! Declared global effects of loader `17644` and its font-coordinate selection.
//!
//! Both helpers operate on one actual byte-valid [`Owner`]. The resource-template CPU stack copy
//! at `17698..17718`, archive/resource loading, UNIF installation and the rest of `17644` are
//! outside this component.

use hp2_potter_language_frame::text::FontVram;

use crate::ActorError;
use crate::effect_nodes::Store;

const MODE: u32 = 0x0007_DBB8;
const PROGRESS: u32 = 0x0008_4A98;
const LOADER_FLAG: u32 = 0x0007_E54C;
const CAMERA_FLAG: u32 = 0x0007_F1DC;

/// Actual owner of the byte-valid guest globals used by these bounded helpers.
///
/// Every operation carries its original instruction PC. Implementations must preserve partial
/// writes and actual read/write failures; a failed write is not a completed store.
pub trait Owner {
    /// Executes an unsigned byte load at `pc` from `address`.
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError>;

    /// Executes a little-endian word load at `pc` from `address`.
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError>;

    /// Completes a 1-, 2- or 4-byte little-endian store at its source instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
}

fn write(
    owner: &mut impl Owner,
    observer: &mut impl FnMut(Store),
    pc: u32,
    address: u32,
    width: u8,
    value: u32,
) -> Result<(), ActorError> {
    owner.write(pc, address, width, value)?;
    observer(Store {
        pc,
        address,
        width,
        value,
    });
    Ok(())
}

/// Executes275A4, unconditionally called by27EBC before this scene's17644 loader.
/// All four stores are bytes; neighboring prior-scene validity and values are preserved.
pub fn execute_scene_reset(owner: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, address, value) in [
        (0x275AC, 0x7F728, u32::MAX),
        (0x275B4, 0x7F724, 0),
        (0x275BC, 0x7E374, 0),
        (0x275C4, 0x7E480, 0),
    ] {
        owner.write(pc, address, 1, value)?;
    }
    Ok(())
}

/// Executes the declared global effects of `17654` and `17728..17884` in source order.
///
/// State two first writes progress byte `84A98 + a1 * 10 + a2` with wrapping guest arithmetic.
/// The ten unconditional resets follow for every state. The two special argument paths preserve
/// their unsigned argument-byte stores and read `7E54C` before writing it. No resource-template
/// stack bytes are copied or reported by this helper.
pub fn execute_prelude(
    owner: &mut impl Owner,
    args: [u32; 4],
    mut observer: impl FnMut(Store),
) -> Result<(), ActorError> {
    let state = owner.read32(0x0001_7654, MODE)?;
    if state == 2 {
        let offset = args[1].wrapping_mul(10).wrapping_add(args[2]);
        write(
            owner,
            &mut observer,
            0x0001_7750,
            PROGRESS.wrapping_add(offset),
            1,
            1,
        )?;
    }

    for (pc, address, width, value) in [
        (0x0001_7760, 0x0007_E148, 4, 0xFF),
        (0x0001_776C, 0x0007_DB68, 4, 0),
        (0x0001_7774, 0x0007_DB6C, 4, 0),
        (0x0001_777C, CAMERA_FLAG, 1, 0),
        (0x0001_7784, 0x0007_F3B8, 1, 0),
        (0x0001_778C, 0x0007_E14C, 2, 0),
        (0x0001_7794, 0x0007_E158, 1, 0),
        (0x0001_779C, 0x0007_E159, 1, 0),
        (0x0001_77A4, 0x0007_E15A, 1, 0),
        (0x0001_77AC, 0x0007_E15C, 1, 0),
    ] {
        write(owner, &mut observer, pc, address, width, value)?;
    }

    if args[0] == 1 && args[1] == 1 && (args[2] == 7 || args[2] == 9) {
        let value = u32::from(args[1] as u8);
        let previous = owner.read8(0x0001_77E8, LOADER_FLAG)?;
        write(owner, &mut observer, 0x0001_77F4, 0x0007_F3B8, 1, value)?;
        write(owner, &mut observer, 0x0001_77FC, CAMERA_FLAG, 1, value)?;
        if previous == 0 {
            write(owner, &mut observer, 0x0001_7810, LOADER_FLAG, 1, value)?;
            write(owner, &mut observer, 0x0001_781C, 0x0007_E15C, 1, value)?;
        }
    }

    if args[0] == 1 && args[1] == 5 && args[2] == 2 {
        let previous = owner.read8(0x0001_7854, LOADER_FLAG)?;
        let value = u32::from(args[0] as u8);
        write(owner, &mut observer, 0x0001_7860, CAMERA_FLAG, 1, value)?;
        if previous == 0 {
            write(owner, &mut observer, 0x0001_7874, LOADER_FLAG, 1, value)?;
            write(owner, &mut observer, 0x0001_7880, 0x0007_E15C, 1, value)?;
        }
    }
    Ok(())
}

/// Selects and stores font VRAM coordinates at `180C0..18190`.
///
/// The state is read from the owner at `180C4`; states taking `18134` perform the second source
/// read at `18138`. Only the ordinary branch reads byte `7F1DC`. Both coordinate stores are
/// completed on every successful path, and the returned value is derived from the selected scalar
/// rather than read back from an output mirror.
pub fn execute_font_coordinates(
    owner: &mut impl Owner,
    mut observer: impl FnMut(Store),
) -> Result<FontVram, ActorError> {
    let state = owner.read32(0x0001_80C4, MODE)?;
    let (vram, x_pc, y_pc) = if matches!(state, 8 | 1 | 4 | 10 | 5 | 11 | 6) {
        let selected = owner.read32(0x0001_8138, MODE)?;
        let x = if selected == 9 { 0x3D0 } else { 0x2D0 };
        (FontVram { x, y: 0 }, 0x0001_8150, 0x0001_8158)
    } else if state == 9 {
        (FontVram { x: 0x3D0, y: 0 }, 0x0001_8150, 0x0001_8158)
    } else {
        let flag = owner.read8(0x0001_8168, CAMERA_FLAG)?;
        let x = if flag == 0 { 0x3D0 } else { 0x2D0 };
        (FontVram { x, y: 0x100 }, 0x0001_8180, 0x0001_818C)
    };
    write(owner, &mut observer, x_pc, 0x0007_DCD8, 4, vram.x as u32)?;
    write(owner, &mut observer, y_pc, 0x0007_DCDC, 4, vram.y as u32)?;
    Ok(vram)
}
