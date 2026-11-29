//! Startup sound preparation `fn_0003DB68` and the reached logical sound-start wrappers.

use crate::effect_nodes::Store;
use crate::startup_sound_spatial::{distance, pitch_scale};
use crate::value::{Ptr, Value};
use crate::vm;
use crate::world::World;
use crate::{ActorError, Site};

/// Arguments passed to `fn_0003DB68` by its caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreparationArguments {
    /// Logical driver number, also stored as a byte at object `+0xAF` when `+0xBC` is zero.
    pub driver: u32,
    /// Resource selector passed as the first argument of `fn_00052C14`.
    pub resource: u32,
    /// Full argument word passed as the second argument of `fn_00052C14`.
    pub argument: u32,
    /// Volume input multiplied by unsigned object byte `+0xC0`.
    pub volume: u32,
    /// Pitch input adjusted by signed object byte `+0xC1`.
    pub pitch: i32,
}

/// The source gate or service result that selected the wrapper result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Gate {
    /// Engine update mode `0x0007DBB8` was five.
    UpdateModeFive,
    /// The popped argument was `0xFFFF_FFFF`.
    ArgumentMinusOne,
    /// `fn_0003DB68` returned false.
    PrepareFalse,
    /// `fn_00052B80` returned `-1`.
    StartReturnedMinusOne,
    /// `fn_00052B80` returned any other full signed word.
    Started,
}

/// Scalar result of one completed start wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Actor stack pointer before the source pop.
    pub old_sp: u32,
    /// Actor stack pointer after the result push.
    pub final_sp: u32,
    /// Update-mode word read after the source pop.
    pub mode: u32,
    /// Full guest bits of the popped argument.
    pub argument: u32,
    /// Gate or service result that selected the result.
    pub gate: Gate,
    /// Full signed result pushed onto the actor stack.
    pub result: i32,
}

/// Completed void wrapper `D0/9A`; its service result is never pushed onto the VM stack.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct VoidReport {
    /// Operand stack before the actual pop.
    pub old_sp: u32,
    /// Actual stack pointer after all nested calls.
    pub final_sp: u32,
    /// Enclosing mode read before the operand load.
    pub mode: u32,
    /// Complete popped guest argument, without a fixed-point shift.
    pub argument: u32,
    /// Resource selector when preparation was reached, absent in mode five.
    pub resource: Option<u32>,
    /// Actual branch taken by the wrapper.
    pub gate: Gate,
    /// Full `52B80` result, absent if that call did not execute.
    pub start_result: Option<i32>,
}

/// Parameterized void starts `A7/3E0DC` and `DD/3DF40` with their actual volume/pitch inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ParameterReport {
    /// Source wrapper's completed branch and stack result.
    pub start: VoidReport,
    /// Unsigned volume operand shifted right twelve before preparation.
    pub volume: u32,
    /// Unshifted signed top operand for A7, or source zero for DD.
    pub pitch: i32,
}

/// Parameterized result-producing start `DE/3DE68`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct ParameterResultReport {
    /// Completed wrapper, including the signed result and actual final stack pointer.
    pub start: Report,
    /// Unsigned top operand shifted right twelve before preparation.
    pub volume: u32,
}

/// Logical sound operations whose reached implementations are owned by the integration layer.
pub trait Service {
    /// Executes `fn_00052CB0(driver, count)` and returns its guest bank result or zero.
    fn construct_group(
        &mut self,
        world: &mut World,
        driver: u32,
        count: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError>;

    /// Executes `fn_00052C14(selector, argument, 0x0007F7B8)` and returns its resource count.
    fn prepare_resource(
        &mut self,
        world: &mut World,
        selector: u32,
        argument: u32,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError>;

    /// Executes `fn_00052B80(driver, 0x0007F7B8)` and returns its full signed result.
    fn start(
        &mut self,
        world: &mut World,
        driver: u8,
        site: Site,
        observer: &mut dyn vm::Observer,
    ) -> Result<i32, ActorError>;
}

/// Explicit boundary for a startup route that has not received the logical sound service.
#[derive(Clone, Copy, Debug, Default)]
pub struct MissingService;

impl Service for MissingService {
    fn construct_group(
        &mut self,
        _world: &mut World,
        _driver: u32,
        _count: u32,
        site: Site,
        _observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound start helper fn_00052CB0".into(),
            site: Some(site),
        })
    }

    fn prepare_resource(
        &mut self,
        _world: &mut World,
        _selector: u32,
        _argument: u32,
        site: Site,
        _observer: &mut dyn vm::Observer,
    ) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound start helper fn_00052C14".into(),
            site: Some(site),
        })
    }

    fn start(
        &mut self,
        _world: &mut World,
        _driver: u8,
        site: Site,
        _observer: &mut dyn vm::Observer,
    ) -> Result<i32, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup sound start helper fn_00052B80".into(),
            site: Some(site),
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
                "startup sound start guest address of object {object}"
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

fn store_object_word(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
    offset: u32,
    value: u32,
) -> Result<(), ActorError> {
    let address = object_address(world, actor)?.wrapping_add(offset);
    world.actor_mut(actor)?.obj.set_u32(offset, value)?;
    emit(
        observer,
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

#[derive(Clone, Copy)]
struct WrapperPcs {
    pop: u32,
    mask: u32,
    result: u32,
    sp: u32,
}

const OPCODE_9D_PCS: WrapperPcs = WrapperPcs {
    pop: 0x0003_E5BC,
    mask: 0x0003_E62C,
    result: 0x0003_E638,
    sp: 0x0003_E640,
};

const OPCODE_99_PCS: WrapperPcs = WrapperPcs {
    pop: 0x0003_E2D0,
    mask: 0x0003_E340,
    result: 0x0003_E34C,
    sp: 0x0003_E354,
};

const OPCODE_D1_PCS: WrapperPcs = WrapperPcs {
    pop: 0x3DD18,
    mask: 0x3DD94,
    result: 0x3DDA0,
    sp: 0x3DDA8,
};

fn pop_sp(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    pc: u32,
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
            pc,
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
    pcs: WrapperPcs,
) -> Result<Report, ActorError> {
    let Report {
        old_sp,
        mode,
        argument,
        gate,
        result,
        ..
    } = pending;
    let result_sp = world.actor(actor)?.sp;
    let result_address = stack_address(world, actor, result_sp)?;
    let frame = world.actor(actor)?.frame;
    world.store(
        Ptr::Heap(frame.wrapping_add(result_sp.wrapping_mul(4))),
        Value::Int(result),
    )?;
    emit(
        observer,
        actor,
        site,
        Store {
            pc: pcs.result,
            address: result_address,
            width: 4,
            value: result as u32,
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
            pc: pcs.sp,
            address: address.wrapping_add(4),
            width: 4,
            value: final_stack_address,
        },
    );
    Ok(Report {
        old_sp,
        final_sp,
        mode,
        argument,
        gate,
        result,
    })
}

/// Executes `fn_0003DB68` with explicit scalar arguments and the shared request scratch.
///
/// The logical services own group construction, resource lookup and their native identities. The
/// returned guest bank word is retained only as compatibility data in the object and request bytes.
pub fn prepare(
    world: &mut World,
    actor: usize,
    arguments: PreparationArguments,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<bool, ActorError> {
    let object_volume = u32::from(world.actor(actor)?.obj.u8(0xC0)?);
    let volume = arguments.volume.wrapping_mul(object_volume) >> 7;
    let object_pitch = i32::from(world.actor(actor)?.obj.u8(0xC1)? as i8);
    let pitch = arguments
        .pitch
        .wrapping_add(object_pitch.wrapping_shl(6))
        .clamp(-0xA000, 0xA000);

    let position = [
        object_word(world, actor, 0x34)? as i32,
        object_word(world, actor, 0x38)? as i32,
        object_word(world, actor, 0x3C)? as i32,
    ];
    let report = distance(
        &world.tables,
        position,
        world.engine.camera_eye,
        world.engine.camera_angles[1] as i16,
        true,
        false,
    )?;
    let distance = report.distance.ok_or_else(|| {
        ActorError::Range("fn_00052DF4 distance output missing (0x00052E84)".into())
    })?;
    let flags = if (distance as u32) < object_word(world, actor, 0xB4)? {
        0
    } else {
        0x8000_0000
    };
    world.engine.sound_request.write_word(
        if flags == 0 { 0x0003_DC14 } else { 0x0003_DC24 },
        0,
        flags,
        |store| emit(observer, actor, site, store),
    )?;

    let bank = object_word(world, actor, 0xBC)?;
    if bank == 0 {
        let address = object_address(world, actor)?.wrapping_add(0xAF);
        world
            .actor_mut(actor)?
            .obj
            .set_u8(0xAF, arguments.driver as u8)?;
        emit(
            observer,
            actor,
            site,
            Store {
                pc: 0x0003_DC44,
                address,
                width: 1,
                value: arguments.driver & 0xFF,
            },
        );
        let bank = service.construct_group(world, arguments.driver, 1, site, observer)?;
        store_object_word(world, actor, site, observer, 0x0003_DC4C, 0xBC, bank)?;
        if bank == 0 {
            return Ok(false);
        }
        world
            .engine
            .sound_request
            .write_word(0x0003_DC54, 8, bank, |store| {
                emit(observer, actor, site, store)
            })?;
        world
            .engine
            .sound_request
            .write_half(0x0003_DC5C, 0x0E, 0, |store| {
                emit(observer, actor, site, store)
            })?;
    } else {
        world
            .engine
            .sound_request
            .write_word(0x0003_DC6C, 8, bank, |store| {
                emit(observer, actor, site, store)
            })?;
        world
            .engine
            .sound_request
            .write_half(0x0003_DC78, 0x0E, u16::MAX, |store| {
                emit(observer, actor, site, store)
            })?;
    }

    if service.prepare_resource(
        world,
        arguments.resource,
        arguments.argument,
        site,
        observer,
    )? == 0
    {
        return Ok(false);
    }
    let retained_flags = world.engine.sound_request.word(0)?;
    world
        .engine
        .sound_request
        .write_word(0x0003_DCA0, 0x2C, arguments.resource, |store| {
            emit(observer, actor, site, store)
        })?;
    world
        .engine
        .sound_request
        .write_word(0x0003_DCA8, 0x10, volume, |store| {
            emit(observer, actor, site, store)
        })?;
    world
        .engine
        .sound_request
        .write_word(0x0003_DCB4, 0, retained_flags | 0xD, |store| {
            emit(observer, actor, site, store)
        })?;
    let pitch = pitch_scale(pitch)?;
    world
        .engine
        .sound_request
        .write_word(0x0003_DCC4, 0x1C, pitch as u32, |store| {
            emit(observer, actor, site, store)
        })?;
    Ok(true)
}

/// Executes opcode `0x9D` in source order without recording a legacy `World.sound` request.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    execute_wrapper(world, actor, site, observer, service, 1, OPCODE_9D_PCS)
}

/// Executes opcode `0x99`, `fn_0003E2AC`, with driver two and its actual source PCs.
pub fn execute_99(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    execute_wrapper(world, actor, site, observer, service, 2, OPCODE_99_PCS)
}

/// Executes `D1/3DCF8`: driver zero, selector one/three from the argument's high half, and
/// the full signed start result pushed back. Minus one is an input to selector three, not a skip.
pub fn execute_d1(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<Report, ActorError> {
    execute_wrapper(world, actor, site, observer, service, 0, OPCODE_D1_PCS)
}

/// Executes `A7/3E0DC..3E19C` on the retained logical sound owner.
/// All three source pops and operand reads precede the mode-five return. There is no result push.
pub fn execute_a7(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<ParameterReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let frame = world.actor(actor)?.frame;
    let top = pop_sp(world, actor, site, observer, 0x3E0F8)?;
    let pitch =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(top.wrapping_mul(4))))?)? as i32;
    let second = pop_sp(world, actor, site, observer, 0x3E104)?;
    let volume =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(second.wrapping_mul(4))))?)? >> 12;
    let third = pop_sp(world, actor, site, observer, 0x3E110)?;
    let mode = world.engine.word(0x7DBB8)?;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(third.wrapping_mul(4))))?)?;
    start_parameters(
        world,
        actor,
        site,
        observer,
        service,
        ParameterReport {
            start: VoidReport {
                old_sp,
                final_sp: third,
                mode,
                argument,
                resource: None,
                gate: Gate::UpdateModeFive,
                start_result: None,
            },
            volume,
            pitch,
        },
        0x3E18C,
    )
}

/// Executes `DD/3DF40..3DFF4`: unsigned shifted volume, raw sound argument, source pitch zero.
/// The second pop completes before the mode read; no return value is pushed.
pub fn execute_dd(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<ParameterReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let frame = world.actor(actor)?.frame;
    let top = pop_sp(world, actor, site, observer, 0x3DF5C)?;
    let volume =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(top.wrapping_mul(4))))?)? >> 12;
    let second = pop_sp(world, actor, site, observer, 0x3DF68)?;
    let mode = world.engine.word(0x7DBB8)?;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(second.wrapping_mul(4))))?)?;
    start_parameters(
        world,
        actor,
        site,
        observer,
        service,
        ParameterReport {
            start: VoidReport {
                old_sp,
                final_sp: second,
                mode,
                argument,
                resource: None,
                gate: Gate::UpdateModeFive,
                start_result: None,
            },
            volume,
            pitch: 0,
        },
        0x3DFE4,
    )
}

/// Executes `DE/3DE68..3DF3C`: two pops, unsigned volume, pitch zero and a signed result push.
/// The argument `-1` selects resource three; it does not skip preparation.
pub fn execute_de(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<ParameterResultReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let frame = world.actor(actor)?.frame;
    let top = pop_sp(world, actor, site, observer, 0x3DE88)?;
    let volume =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(top.wrapping_mul(4))))?)? >> 12;
    let second = pop_sp(world, actor, site, observer, 0x3DE94)?;
    let mode = world.engine.word(0x7DBB8)?;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(second.wrapping_mul(4))))?)?;
    let report = start_parameters(
        world,
        actor,
        site,
        observer,
        service,
        ParameterReport {
            start: VoidReport {
                old_sp,
                final_sp: second,
                mode,
                argument,
                resource: None,
                gate: Gate::UpdateModeFive,
                start_result: None,
            },
            volume,
            pitch: 0,
        },
        0x3DF14,
    )?;
    let start = finish(
        world,
        actor,
        site,
        observer,
        Report {
            old_sp,
            final_sp: second,
            mode,
            argument,
            gate: report.start.gate,
            result: report.start.start_result.unwrap_or(-1),
        },
        WrapperPcs {
            pop: 0x3DE88,
            mask: 0x3DF14,
            result: 0x3DF20,
            sp: 0x3DF28,
        },
    )?;
    Ok(ParameterResultReport { start, volume })
}

fn start_parameters(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
    report: ParameterReport,
    mask_pc: u32,
) -> Result<ParameterReport, ActorError> {
    let ParameterReport {
        mut start,
        volume,
        pitch,
    } = report;
    let mode = start.mode;
    let argument = start.argument;
    if mode != 5 {
        let resource = if argument & 0xFFFF_0000 == 0 { 1 } else { 3 };
        start.resource = Some(resource);
        if !prepare(
            world,
            actor,
            PreparationArguments {
                driver: 0,
                resource,
                argument,
                volume,
                pitch,
            },
            site,
            observer,
            service,
        )? {
            start.gate = Gate::PrepareFalse;
        } else {
            let driver = world.actor(actor)?.obj.u8(0xAF)?;
            let result = service.start(world, driver, site, observer)?;
            start.start_result = Some(result);
            if result == -1 {
                start.gate = Gate::StartReturnedMinusOne;
            } else {
                let mask = object_word(world, actor, 0xB8)? | 1u32.wrapping_shl(result as u32);
                store_object_word(world, actor, site, observer, mask_pc, 0xB8, mask)?;
                start.gate = Gate::Started;
            }
        }
    }
    start.final_sp = world.actor(actor)?.sp;
    Ok(ParameterReport {
        start,
        volume,
        pitch,
    })
}

/// Executes `0xD0`, `3DDC0..3DE64`: driver zero and selector one or three, with no result push.
/// The mode-five branch still completes the pop and operand read. An argument of minus one
/// selects resource three; it is not the separate skip gate used by wrappers `99/9D`.
pub fn execute_d0(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<VoidReport, ActorError> {
    execute_void(world, actor, site, observer, service, false)
}

/// Executes `9A/3E4F4..3E594`: driver one, resource four and the separate minus-one gate.
/// The pop precedes both gates; a completed start updates the mask without pushing a result.
pub fn execute_9a(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
) -> Result<VoidReport, ActorError> {
    execute_void(world, actor, site, observer, service, true)
}

fn execute_void(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
    one: bool,
) -> Result<VoidReport, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let popped_sp = pop_sp(
        world,
        actor,
        site,
        observer,
        if one { 0x3E514 } else { 0x3DDDC },
    )?;
    let mode = world.engine.word(0x7DBB8)?;
    let frame = world.actor(actor)?.frame;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(popped_sp.wrapping_mul(4))))?)?;
    let mut report = VoidReport {
        old_sp,
        final_sp: popped_sp,
        mode,
        argument,
        resource: None,
        gate: Gate::UpdateModeFive,
        start_result: None,
    };
    if mode == 5 {
        return Ok(report);
    }
    if one && argument == u32::MAX {
        report.gate = Gate::ArgumentMinusOne;
        return Ok(report);
    }
    let resource = if one {
        4
    } else if argument & 0xFFFF_0000 == 0 {
        1
    } else {
        3
    };
    report.resource = Some(resource);
    if !prepare(
        world,
        actor,
        PreparationArguments {
            driver: u32::from(one),
            resource,
            argument,
            volume: 127,
            pitch: 0,
        },
        site,
        observer,
        service,
    )? {
        report.gate = Gate::PrepareFalse;
    } else {
        let driver = world.actor(actor)?.obj.u8(0xAF)?;
        let result = service.start(world, driver, site, observer)?;
        report.start_result = Some(result);
        if result == -1 {
            report.gate = Gate::StartReturnedMinusOne;
        } else {
            let mask = object_word(world, actor, 0xB8)? | 1u32.wrapping_shl(result as u32);
            store_object_word(
                world,
                actor,
                site,
                observer,
                if one { 0x3E580 } else { 0x3DE54 },
                0xB8,
                mask,
            )?;
            report.gate = Gate::Started;
        }
    }
    report.final_sp = world.actor(actor)?.sp;
    Ok(report)
}

fn execute_wrapper(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
    service: &mut dyn Service,
    driver: u32,
    pcs: WrapperPcs,
) -> Result<Report, ActorError> {
    let old_sp = world.actor(actor)?.sp;
    let popped_sp = pop_sp(world, actor, site, observer, pcs.pop)?;
    let mode = world.engine.word(0x0007_DBB8)?;
    let frame = world.actor(actor)?.frame;
    let argument =
        world.guest_word(world.load(Ptr::Heap(frame.wrapping_add(popped_sp.wrapping_mul(4))))?)?;
    // Only 99/9D have the separate minus-one skip. D1 tests the mode, then the high half.
    if mode == 5 || (driver != 0 && argument == u32::MAX) {
        return finish(
            world,
            actor,
            site,
            observer,
            Report {
                old_sp,
                final_sp: old_sp,
                mode,
                argument,
                gate: if mode == 5 {
                    Gate::UpdateModeFive
                } else {
                    Gate::ArgumentMinusOne
                },
                result: -1,
            },
            pcs,
        );
    }

    let prepared = prepare(
        world,
        actor,
        PreparationArguments {
            driver,
            resource: if driver == 0 {
                if argument & 0xFFFF_0000 == 0 { 1 } else { 3 }
            } else {
                4
            },
            argument,
            volume: 127,
            pitch: 0,
        },
        site,
        observer,
        service,
    )?;
    let (result, gate) = if !prepared {
        (-1, Gate::PrepareFalse)
    } else {
        let driver = world.actor(actor)?.obj.u8(0xAF)?;
        let result = service.start(world, driver, site, observer)?;
        if result == -1 {
            (result, Gate::StartReturnedMinusOne)
        } else {
            let mask = object_word(world, actor, 0xB8)? | 1u32.wrapping_shl(result as u32);
            store_object_word(world, actor, site, observer, pcs.mask, 0xB8, mask)?;
            (result, Gate::Started)
        }
    };
    finish(
        world,
        actor,
        site,
        observer,
        Report {
            old_sp,
            final_sp: old_sp,
            mode,
            argument,
            gate,
            result,
        },
        pcs,
    )
}
