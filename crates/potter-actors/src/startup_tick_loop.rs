//! Source bookkeeping around the native initial object/physics/post/effect loop (`28B80`).
//! These operations use the existing Engine fields; they do not run a second scheduler or clock.
use crate::effect_nodes::Store;
use crate::world::Engine;
use crate::{ActorError, unsupported};

fn write(engine: &mut Engine, pc: u32, address: u32, value: u32, observe: &mut impl FnMut(Store)) {
    engine.words.insert(address, value);
    observe(Store {
        pc,
        address,
        width: 4,
        value,
    });
}

/// Executes the three edge-history clears at `13110..13118` before the input mapper.
/// This is the prefix of `13108`; recorded-input loading and its caller argument remain separate.
/// In particular, this helper does not clear the secondary controller's current word `7DFAC`.
pub fn clear_input_edge_history(engine: &mut Engine, mut observe: impl FnMut(Store)) {
    write(engine, 0x13110, 0x7DFB0, 0, &mut observe);
    write(engine, 0x13114, 0x7DFA8, 0, &mut observe);
    engine.edges.previous = 0;
    observe(Store {
        pc: 0x13118,
        address: 0x7DF98,
        width: 4,
        value: 0,
    });
}

/// Executes28B80 through its accumulator test, or28C44 without advancing the paused world.
/// The per-frame tick count is reset only after both source global reads have succeeded.
pub fn begin(engine: &mut Engine, mut observe: impl FnMut(Store)) -> Result<bool, ActorError> {
    if engine.word(0x7DBD0)? != 0 {
        input_edges(engine, &mut observe)?;
        if engine.word(0x7DBD8)? & 5 != 0 {
            return unsupported("28C4C paused cheat branches");
        }
        return Ok(false);
    }
    let mode = engine.word(0x7DBB8)?;
    write(engine, 0x28BA4, 0x7E534, 0, &mut observe);
    if mode != 2 {
        engine.accumulator = 0x100;
        observe(Store {
            pc: 0x28BB4,
            address: 0x7F1C8,
            width: 4,
            value: 0x100,
        });
    }
    Ok(engine.accumulator >= 0x100)
}

/// Executes all of `13B20`, including the separate controller word on the first tick.
/// Missing first-tick controller words preserve the three completed ordinary action-edge writes.
pub fn input_edges(engine: &mut Engine, mut observe: impl FnMut(Store)) -> Result<(), ActorError> {
    let previous = engine.edges.previous;
    let actions = engine.mapper.actions;
    let ticks = engine.word(0x7E534)?;
    engine.edges.pressed = !previous & actions;
    observe(Store {
        pc: 0x13B38,
        address: 0x7DF8C,
        width: 4,
        value: engine.edges.pressed,
    });
    engine.edges.released = previous & !actions;
    observe(Store {
        pc: 0x13B44,
        address: 0x7DF88,
        width: 4,
        value: engine.edges.released,
    });
    engine.edges.previous = actions;
    observe(Store {
        pc: 0x13B48,
        address: 0x7DF98,
        width: 4,
        value: actions,
    });
    if ticks == 0 {
        let previous = engine.word(0x7DFA8)?;
        let current = engine.word(0x7DFAC)?;
        write(engine, 0x13B64, 0x7DF64, !previous & current, &mut observe);
        write(engine, 0x13B68, 0x7DFA8, current, &mut observe);
    }
    Ok(())
}

/// Completes `28BFC..28C24` after effects; returns the actual unsigned loop condition.
/// Reads precede both stores. Accumulator subtraction and tick increment wrap as original words.
pub fn finish(engine: &mut Engine, mut observe: impl FnMut(Store)) -> Result<bool, ActorError> {
    let ticks = engine.word(0x7E534)?;
    let accumulator = engine.accumulator.wrapping_sub(0x100);
    let ticks = ticks.wrapping_add(1);
    engine.accumulator = accumulator;
    observe(Store {
        pc: 0x28C14,
        address: 0x7F1C8,
        width: 4,
        value: accumulator,
    });
    let repeat = accumulator >= 0x100;
    write(engine, 0x28C20, 0x7E534, ticks, &mut observe);
    Ok(repeat)
}
