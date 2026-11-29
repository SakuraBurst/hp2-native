//! Source-ordered sound adjustment E1/3DA80 and stop98/3DB08 on the World request owner.
use crate::{ActorError, Site, effect_nodes::Store, vm, world::World};

/// Required 52D24 operation on actual retained native sound records.
pub trait Service {
    /// Executes the selected driver's 51784 update; its scalar return is ignored by 3DA80.
    fn adjust(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError>;
}
/// Explicit unavailable native sound operation, reached only after the wrapper's real gates.
pub struct MissingService;
/// The actual stop52D8C operation selected by opcode98 after its gates.
pub trait StopService {
    /// Executes the selected driver's stop without releasing the logical group.
    fn stop(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<(), ActorError>;
}
impl StopService for MissingService {
    fn stop(
        &mut self,
        _: &mut World,
        _: u8,
        site: Site,
        _: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound stop helper fn_00052D8C".into(),
            site: Some(site),
        })
    }
}
impl Service for MissingService {
    fn adjust(
        &mut self,
        _: &mut World,
        _: u8,
        site: Site,
        _: &mut dyn vm::Observer,
    ) -> Result<(), ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound adjust helper fn_00052D24".into(),
            site: Some(site),
        })
    }
}
fn object_base(world: &World, actor: usize) -> Result<u32, ActorError> {
    world.guest_word(crate::value::Value::Ptr(crate::value::Ptr::Object(
        world.actor(actor)?.object,
    )))
}
fn set_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    sp: u32,
    pc: u32,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let address = object_base(world, actor)?.wrapping_add(4);
    let value = world
        .guest
        .heap_base
        .wrapping_add(world.actor(actor)?.frame.wrapping_add(sp.wrapping_mul(4)));
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    observer.store(
        actor,
        site,
        Store {
            pc,
            address,
            width: 4,
            value,
        },
    );
    Ok(())
}
fn operand(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    let address = world.actor(actor)?.frame.wrapping_add(sp.wrapping_mul(4));
    world.guest_word(world.heap.value(address)?)
}

/// Executes98: reads BC before popping, then tests bank/slot, writes request and stops AF's driver.
/// Negative raw slots skip the call; accepted slots are truncated only by the request SH.
pub fn execute_stop(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn StopService,
) -> Result<(), ActorError> {
    let old = world.actor(actor)?.sp;
    let bank = world.guest_word(world.actor(actor)?.obj.value(0xBC)?)?;
    let sp = old.wrapping_sub(1);
    set_sp(world, actor, site, sp, 0x3DB1C, observer)?;
    let slot = operand(world, actor, sp)?;
    if bank == 0 || (slot as i32) < 0 {
        return Ok(());
    }
    world
        .engine
        .sound_request
        .write_word(0x3DB38, 8, bank, |s| observer.store(actor, site, s))?;
    world
        .engine
        .sound_request
        .write_half(0x3DB40, 0x0E, slot as u16, |s| {
            observer.store(actor, site, s)
        })?;
    let driver = world.actor(actor)?.obj.u8(0xAF)?;
    service.stop(world, driver, site, observer)
}
/// Executes both source pops, owner/signed-slot gates, request stores and 52D24 in order.
/// An error retains each earlier SP or request write; no result is pushed.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<(), ActorError> {
    let old = world.actor(actor)?.sp;
    let first = old.wrapping_sub(1);
    set_sp(world, actor, site, first, 0x3DA98, observer)?;
    let volume = operand(world, actor, first)?;
    let second = old.wrapping_sub(2);
    set_sp(world, actor, site, second, 0x3DAA4, observer)?;
    let bank = world.guest_word(world.actor(actor)?.obj.value(0xBC)?)?;
    let slot = operand(world, actor, second)?;
    if bank == 0 || (slot as i32) < 0 {
        return Ok(());
    }
    world
        .engine
        .sound_request
        .write_word(0x3DAC4, 0, 8, |s| observer.store(actor, site, s))?;
    let bank = world.guest_word(world.actor(actor)?.obj.value(0xBC)?)?;
    world
        .engine
        .sound_request
        .write_half(0x3DAD0, 0x0E, slot as u16, |s| {
            observer.store(actor, site, s)
        })?;
    world
        .engine
        .sound_request
        .write_word(0x3DAD8, 0x10, volume >> 12, |s| {
            observer.store(actor, site, s)
        })?;
    world
        .engine
        .sound_request
        .write_word(0x3DAE0, 8, bank, |s| observer.store(actor, site, s))?;
    let driver = world.actor(actor)?.obj.u8(0xAF)?;
    service.adjust(world, driver, site, observer)
}

/// Executes E5/3D9A8: both pops, the BC/signed-slot gates, command4 request stores, the
/// 53744 scale of the first popped word into request+0x1C, then 52D24 on AF's driver.
/// The first popped word reaches 53744 unclamped (unlike 3DB68). Errors retain earlier stores.
pub fn execute_pitch(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<(), ActorError> {
    let old = world.actor(actor)?.sp;
    let first = old.wrapping_sub(1);
    set_sp(world, actor, site, first, 0x3D9C4, observer)?;
    let adjustment = operand(world, actor, first)?;
    let second = old.wrapping_sub(2);
    set_sp(world, actor, site, second, 0x3D9D0, observer)?;
    let bank = world.guest_word(world.actor(actor)?.obj.value(0xBC)?)?;
    let slot = operand(world, actor, second)?;
    if bank == 0 || (slot as i32) < 0 {
        return Ok(());
    }
    world
        .engine
        .sound_request
        .write_word(0x3D9F0, 0, 4, |s| observer.store(actor, site, s))?;
    let bank = world.guest_word(world.actor(actor)?.obj.value(0xBC)?)?;
    world
        .engine
        .sound_request
        .write_half(0x3D9FC, 0x0E, slot as u16, |s| {
            observer.store(actor, site, s)
        })?;
    world
        .engine
        .sound_request
        .write_word(0x3DA04, 8, bank, |s| observer.store(actor, site, s))?;
    let scale = crate::startup_sound_spatial::pitch_scale(adjustment as i32)?;
    world
        .engine
        .sound_request
        .write_word(0x3DA14, 0x1C, scale as u32, |s| {
            observer.store(actor, site, s)
        })?;
    let driver = world.actor(actor)?.obj.u8(0xAF)?;
    service.adjust(world, driver, site, observer)
}
