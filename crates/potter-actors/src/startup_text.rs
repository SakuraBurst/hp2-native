//! Byte-valid text parameters and the source reset of native helper `0x45A40`.
//!
//! The two records are independent checked ranges, not a general global-memory mirror. Unknown
//! bytes remain unknown, including global `0x7D713`, which the reset does not write. This module
//! does not implement text drawing, the accumulator gate, Engine state, or VM dispatch.

use crate::ActorError;
use crate::actor::Block;
use crate::effect_nodes::Store;

/// Global X/Y/RGB record at `gp + 0xDF0`.
pub const PARAMETERS_BASE: u32 = 0x0007_D708;
/// Text template record at `gp + 0x1754`.
pub const TEMPLATE_BASE: u32 = 0x0007_E06C;
const PARAMETERS_BYTES: u32 = 12;
const TEMPLATE_BYTES: u32 = 8;

#[derive(Clone, Copy)]
enum Region {
    Parameters,
    Template,
}

/// Single mutable owner of the global parameters and text template, with per-byte validity.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct TextParameters {
    parameters: Block,
    template: Block,
}

impl Default for TextParameters {
    fn default() -> Self {
        Self::unknown()
    }
}

impl TextParameters {
    pub(crate) fn restore_globals(
        &self,
        globals: &mut crate::engine_globals::Globals,
    ) -> Result<(), ActorError> {
        for (base, len) in [
            (PARAMETERS_BASE, PARAMETERS_BYTES),
            (TEMPLATE_BASE, TEMPLATE_BYTES),
        ] {
            for address in base..base + len {
                if let Ok(byte) = self.read_byte(address) {
                    globals.write(0, address, 1, u32::from(byte))?;
                }
            }
        }
        Ok(())
    }
    pub(crate) fn adopt_globals(
        globals: &crate::engine_globals::Globals,
    ) -> Result<Self, ActorError> {
        let mut out = Self::unknown();
        for (base, len) in [
            (PARAMETERS_BASE, PARAMETERS_BYTES),
            (TEMPLATE_BASE, TEMPLATE_BYTES),
        ] {
            for a in base..base + len {
                if let Some(byte) = globals
                    .bytes(a & !3)
                    .get((a & 3) as usize)
                    .copied()
                    .flatten()
                {
                    out.store(0, a, 1, u32::from(byte))?;
                }
            }
        }
        Ok(out)
    }
    /// Creates both records without inventing reaching writes or zero values.
    pub fn unknown() -> Self {
        Self {
            parameters: Block::unknown(PARAMETERS_BYTES as usize, "text parameters"),
            template: Block::unknown(TEMPLATE_BYTES as usize, "text template"),
        }
    }

    fn locate(address: u32, width: u8) -> Result<(Region, u32), ActorError> {
        if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
            return Err(ActorError::Range(format!(
                "text parameter access {address:#010x}/{width} has invalid width or alignment"
            )));
        }
        for (region, base, bytes) in [
            (Region::Parameters, PARAMETERS_BASE, PARAMETERS_BYTES),
            (Region::Template, TEMPLATE_BASE, TEMPLATE_BYTES),
        ] {
            if let Some(offset) = address.checked_sub(base)
                && offset
                    .checked_add(u32::from(width))
                    .is_some_and(|end| end <= bytes)
            {
                return Ok((region, offset));
            }
        }
        Err(ActorError::Range(format!(
            "text parameter address {address:#010x}/{width} is outside both owned records"
        )))
    }

    fn block(&self, region: Region) -> &Block {
        match region {
            Region::Parameters => &self.parameters,
            Region::Template => &self.template,
        }
    }

    fn block_mut(&mut self, region: Region) -> &mut Block {
        match region {
            Region::Parameters => &mut self.parameters,
            Region::Template => &mut self.template,
        }
    }

    /// Reads one established byte without requiring neighboring bytes to be known.
    pub fn read_byte(&self, address: u32) -> Result<u8, ActorError> {
        let (region, offset) = Self::locate(address, 1)?;
        self.block(region).u8(offset)
    }

    /// Reads a complete aligned little-endian halfword; every byte must be established.
    pub fn read_half(&self, address: u32) -> Result<u16, ActorError> {
        let (region, offset) = Self::locate(address, 2)?;
        self.block(region).u16(offset)
    }

    /// Reads a complete aligned little-endian word; every byte must be established.
    pub fn read_word(&self, address: u32) -> Result<u32, ActorError> {
        let (region, offset) = Self::locate(address, 4)?;
        self.block(region).u32(offset)
    }

    /// Completes one checked 1/2/4-byte little-endian store and returns its source identity.
    /// Only the actual width becomes valid; neighboring bytes retain their values and validity.
    pub fn store(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
    ) -> Result<Store, ActorError> {
        let (region, offset) = Self::locate(address, width)?;
        let value = match width {
            1 => value & 0xFF,
            2 => value & 0xFFFF,
            _ => value,
        };
        let block = self.block_mut(region);
        match width {
            1 => block.set_u8(offset, value as u8)?,
            2 => block.set_u16(offset, value as u16)?,
            4 => block.set_u32(offset, value)?,
            _ => {
                return Err(ActorError::Range(format!(
                    "text parameter store width {width}"
                )));
            }
        }
        Ok(Store {
            pc,
            address,
            width,
            value,
        })
    }

    /// Executes all eleven stores of `0x45A40` in source order, observing each completed store.
    pub fn reset_observed(&mut self, mut observe: impl FnMut(Store)) -> Result<(), ActorError> {
        for (pc, address, width, value) in [
            (0x45A44, PARAMETERS_BASE, 4, 0x100),
            (0x45A4C, PARAMETERS_BASE.wrapping_add(4), 4, 0x78),
            (0x45A54, PARAMETERS_BASE.wrapping_add(8), 1, 0x80),
            (0x45A58, PARAMETERS_BASE.wrapping_add(9), 1, 0x80),
            (0x45A5C, PARAMETERS_BASE.wrapping_add(10), 1, 0x80),
            (0x45A64, TEMPLATE_BASE, 1, 0),
            (0x45A68, TEMPLATE_BASE.wrapping_add(1), 1, 0),
            (0x45A6C, TEMPLATE_BASE.wrapping_add(2), 1, 0),
            (0x45A70, TEMPLATE_BASE.wrapping_add(3), 1, 1),
            (0x45A74, TEMPLATE_BASE.wrapping_add(4), 2, 0),
            (0x45A78, TEMPLATE_BASE.wrapping_add(6), 2, 0),
        ] {
            let store = self.store(pc, address, width, value)?;
            observe(store);
        }
        Ok(())
    }
}

/// Opcode20C /4662C: pop B/G/R/style, then write the actual four template bytes.
/// Source SRL12 is unsigned: negative input words saturate a color channel at255.
/// The style byte only truncates; every pop precedes all template writes.
pub fn execute_style(
    world: &mut crate::world::World,
    actor: usize,
    site: crate::Site,
    observer: &mut dyn crate::vm::Observer,
) -> Result<(), ActorError> {
    let mut values = [0; 4];
    for (value, pc) in values.iter_mut().zip([0x46638, 0x46644, 0x46650, 0x4665C]) {
        let a = world.actor(actor)?;
        let sp = a.sp.wrapping_sub(1);
        let frame = a.frame;
        let object = world.guest_address(crate::value::Ptr::Object(a.object))?;
        world.actor_mut(actor)?.set_stack_pointer(sp)?;
        observer.store(
            actor,
            site,
            Store {
                pc,
                address: object.wrapping_add(4),
                width: 4,
                value: world
                    .guest
                    .heap_base
                    .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4))),
            },
        );
        *value = world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? >> 12;
    }
    let [blue, green, red, style] = values;
    for (pc, offset, value) in [
        (0x4668C, 0, red.min(255)),
        (0x466AC, 1, green.min(255)),
        (0x466CC, 2, blue.min(255)),
        (0x466D0, 3, style & 255),
    ] {
        let address = TEMPLATE_BASE + offset;
        world.engine.text_parameters.store(pc, address, 1, value)?;
        observer.store(
            actor,
            site,
            Store {
                pc,
                address,
                width: 1,
                value,
            },
        );
    }
    Ok(())
}
