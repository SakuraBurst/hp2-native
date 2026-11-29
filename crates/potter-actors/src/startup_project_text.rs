//! `202 / 460C0`: project three raw world-coordinate words into the retained text center.
//! The previous completed camera matrix is consumed during the next logic phase. Presentation
//! never computes this operation, and missing producers fail after the original operand pops.
use crate::{ActorError, Site, effect_nodes::Store, vm, world::World};
use hp2_potter_static_world::{
    draw::{Matrix, Screen},
    gte::Gte,
};

/// The two source MVMVA operations and zero-vertex RTPS of `4616C..462F0`.
/// Splitting is sign-symmetric, including wrapping negation of i32::MIN. Y retains both signed
/// shifts from `46304..46310`, rather than scaling an unsigned packed screen word.
pub fn project(view: Matrix, screen: Screen, template: [i16; 9], vector: [i32; 3]) -> [i32; 2] {
    let parts = vector.map(|value| {
        if value < 0 {
            let positive = value.wrapping_neg();
            (
                (positive >> 15).wrapping_neg(),
                (positive & 0x7FFF).wrapping_neg(),
            )
        } else {
            (value >> 15, value & 0x7FFF)
        }
    });
    let mut gte = Gte {
        rt: view.m,
        tr: view.t,
        ir: parts.map(|p| p.0 as i16),
        ..Gte::default()
    };
    let high = gte.mvmva_rt_ir(false).map(|v| v.wrapping_shl(3));
    gte.ir = parts.map(|p| p.1 as i16);
    let low = gte.mvmva_rt_ir_tr(true);
    gte.rt = template;
    let [lx, ly, lz] = low;
    let [hx, hy, hz] = high;
    gte.tr = [
        lx.wrapping_add(hx),
        ly.wrapping_add(hy),
        lz.wrapping_add(hz),
    ];
    gte.ofx = screen.ofx;
    gte.ofy = screen.ofy;
    gte.h = screen.h;
    gte.dqa = screen.dqa;
    gte.dqb = screen.dqb;
    gte.rtps([0; 3]);
    let packed = gte.sxy[2];
    let x = i32::from(packed as u16 as i16);
    let y = i32::from((packed >> 16) as u16 as i16);
    [x, (y >> 1).wrapping_add(y >> 3)]
}

/// Pops Z/Y/X at their three source SP stores, then completes the two ordered text writes.
pub fn execute(
    world: &mut World,
    actor: usize,
    site: Site,
    observer: &mut dyn vm::Observer,
) -> Result<(), ActorError> {
    let mut vector = [0; 3];
    for (component, pc) in vector.iter_mut().rev().zip([0x460D8, 0x460E4, 0x460F0]) {
        let a = world.actor(actor)?;
        let sp = a.sp.wrapping_sub(1);
        let frame = a.frame;
        let object = world
            .guest
            .objects
            .get(a.object)
            .copied()
            .ok_or_else(|| ActorError::Range("projected text object address".into()))?;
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
        *component =
            world.guest_word(world.heap.value(frame.wrapping_add(sp.wrapping_mul(4)))?)? as i32;
    }
    // Eight source LW reads copy this immutable executable template, including its padding.
    let bytes = world.exe.bytes_at(0x7D8AC, 32)?;
    let mut template = [0; 9];
    for (index, value) in template.iter_mut().enumerate() {
        let pair = bytes
            .get(index * 2..index * 2 + 2)
            .ok_or_else(|| ActorError::Range("projected text template".into()))?;
        *value = i16::from_le_bytes(
            pair.try_into()
                .map_err(|_| ActorError::Range("projected text template halfword".into()))?,
        );
    }
    let view = world.engine.camera_view.ok_or_else(|| {
        ActorError::Range("projected text requires completed 13D40 camera matrix".into())
    })?;
    let [x, y] = project(view, world.engine.static_screen, template, vector);
    for (pc, address, value) in [(0x46318, 0x7D708, x as u32), (0x4631C, 0x7D70C, y as u32)] {
        world.engine.text_parameters.store(pc, address, 4, value)?;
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
    }
    Ok(())
}
