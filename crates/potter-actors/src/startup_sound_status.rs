//! Startup-only sound-status wrapper `fn_0003E1C8` (opcode `0x121`).

use crate::effect_nodes::Store;
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::World;
use crate::{ActorError, Site};

/// The source gate or query that selected the returned value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Gate {
    /// Object word `+0xBC` was zero.
    BankZero,
    /// Object word `+0xB8` was zero.
    OwnerMaskZero,
    /// The popped argument was `0xFFFF_FFFF`.
    ArgumentMinusOne,
    /// `fn_00052C14` returned zero.
    PrepareFalse,
    /// `fn_00052DC0` returned zero.
    QueryFalse,
    /// `fn_00052DC0` returned nonzero and the retained signed halfword was read.
    QueryTrue,
}

/// Scalar result of one completed status wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Actor stack pointer before the source pop.
    pub old_sp: u32,
    /// Actor stack pointer after the result push.
    pub final_sp: u32,
    /// Full guest bits of the popped argument.
    pub argument: u32,
    /// Selector passed to `fn_00052C14`, absent when an earlier gate stopped the wrapper.
    pub selector: Option<u32>,
    /// Gate or query that selected the result.
    pub gate: Gate,
    /// Signed result pushed onto the actor stack.
    pub result: i16,
}

/// Logical sound operations whose reached implementations are owned by the integration layer.
pub trait Service {
    /// Executes `fn_00052C14(selector, argument, 0x0007F7B8)`.
    fn prepare(
        &mut self,
        world: &mut World,
        selector: u32,
        argument: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError>;

    /// Executes `fn_00052DC0(driver, 0x0007F7B8)`.
    fn query(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError>;

    /// Reads signed halfword `0x0007F7C6` after a successful query.
    fn retained_slot(&mut self, world: &World) -> Result<i16, ActorError>;
}

/// Explicit boundary for a startup route that has not received the logical sound service.
#[derive(Clone, Copy, Debug, Default)]
pub struct MissingService;

impl Service for MissingService {
    fn prepare(
        &mut self,
        _world: &mut World,
        _selector: u32,
        _argument: u32,
        site: Site,
        _observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound status helper fn_00052C14".into(),
            site: Some(site),
        })
    }

    fn query(
        &mut self,
        _world: &mut World,
        _driver: u8,
        site: Site,
        _observer: &mut dyn vm::Observer,
    ) -> Result<bool, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound status helper fn_00052DC0".into(),
            site: Some(site),
        })
    }

    fn retained_slot(&mut self, _world: &World) -> Result<i16, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound status retained slot at 0x0007F7C6".into(),
            site: None,
        })
    }
}

fn object_address(world: &World, actor: usize) -> Result<u32, ActorError> {
    let object = world.actor(actor)?.object;
    world
        .guest
        .objects
        .get(object)
        .copied()
        .filter(|address| *address != 0)
        .ok_or_else(|| {
            ActorError::Range(format!(
                "startup sound status guest address of object {object}"
            ))
        })
}

fn object_word(world: &World, actor: usize, offset: u32) -> Result<u32, ActorError> {
    let value = world.actor(actor)?.obj.value(offset)?;
    world.guest_word(value)
}

fn stack_address(world: &World, actor: usize, sp: u32) -> Result<u32, ActorError> {
    let frame = world.actor(actor)?.frame;
    Ok(world
        .guest
        .heap_base
        .wrapping_add(frame.wrapping_add(sp.wrapping_mul(4))))
}

fn emit(observer: &mut dyn vm::Observer, actor: usize, site: Site, store: Store) {
    observer.store(actor, site, store);
}

fn pop_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<u32, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let sp = old_sp.wrapping_sub(1);
    let address = object_address(world, actor)?;
    let value = stack_address(world, actor, sp)?;
    world.actor_mut(actor)?.set_stack_pointer(sp)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0003_E1EC,
            address: address.wrapping_add(4),
            width: 4,
            value,
        },
    );
    Ok(sp)
}

fn finish(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pending: Report,
) -> Result<Report, ActorError> {
    let Report {
        old_sp,
        argument,
        selector,
        gate,
        result,
        ..
    } = pending;
    let result_sp = world.actor(actor)?.sp;
    let result_address = stack_address(world, actor, result_sp)?;
    let frame = world.actor(actor)?.frame;
    world.store(
        Ptr::Heap(frame.wrapping_add(result_sp.wrapping_mul(4))),
        Value::Int(i32::from(result)),
    )?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0003_E288,
            address: result_address,
            width: 4,
            value: i32::from(result) as u32,
        },
    );

    let final_sp = result_sp.wrapping_add(1);
    let final_stack_address = stack_address(world, actor, final_sp)?;
    let address = object_address(world, actor)?;
    world.actor_mut(actor)?.set_stack_pointer(final_sp)?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: 0x0003_E290,
            address: address.wrapping_add(4),
            width: 4,
            value: final_stack_address,
        },
    );
    Ok(Report {
        old_sp,
        final_sp,
        argument,
        selector,
        gate,
        result,
    })
}

/// Executes opcode `0x121`, dispatched through table entry `0x000703EC`.
///
/// The object PC has already advanced. The source pop, bank read and operand read retain their
/// original order on failures. Logical helper calls receive the same world and observer; this
/// wrapper never records a legacy `World.sound` request.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let popped_sp = pop_sp(world, actor, site, observer)?;
    let bank = object_word(world, actor, 0xBC)?;
    let frame = world.actor(actor)?.frame;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(popped_sp.wrapping_mul(4))))?)?;
    if bank == 0 {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                argument,
                selector: None,
                gate: Gate::BankZero,
                result: -1,
            },
        );
    }
    if object_word(world, actor, 0xB8)? == 0 {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                argument,
                selector: None,
                gate: Gate::OwnerMaskZero,
                result: -1,
            },
        );
    }
    if argument == u32::MAX {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                argument,
                selector: None,
                gate: Gate::ArgumentMinusOne,
                result: -1,
            },
        );
    }

    let selector = if argument & 0xFFFF_0000 != 0 {
        3
    } else if world.actor(actor)?.obj.u8(0xAF)? == 0 {
        1
    } else {
        4
    };
    if !service.prepare(world, selector, argument, site, observer)? {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                argument,
                selector: Some(selector),
                gate: Gate::PrepareFalse,
                result: -1,
            },
        );
    }

    world
        .engine
        .sound_request
        .write_word(0x0003_E254, 0, 1, |store| {
            emit(observer, actor, site, store);
        })?;
    let bank = object_word(world, actor, 0xBC)?;
    world
        .engine
        .sound_request
        .write_word(0x0003_E260, 8, bank, |store| {
            emit(observer, actor, site, store);
        })?;
    let driver = world.actor(actor)?.obj.u8(0xAF)?;
    if !service.query(world, driver, site, observer)? {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                argument,
                selector: Some(selector),
                gate: Gate::QueryFalse,
                result: -1,
            },
        );
    }
    let result = service.retained_slot(world)?;
    finish(
        world,
        actor,
        site,
        observer,
        Report {
            old_sp,
            final_sp: old_sp,
            argument,
            selector: Some(selector),
            gate: Gate::QueryTrue,
            result,
        },
    )
}
