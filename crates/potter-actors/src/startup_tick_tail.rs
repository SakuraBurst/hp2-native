//! Source-ordered scheduler tail `0x0003AE40..0x0003AEF0`.
//!
//! The three reaching words are explicit inputs in [`World::engine`]. The host stack epilogue at
//! `0x0003AEF4..0x0003AF08` has no guest-state effect in this component.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::world::World;

/// Guest word updated by the conditional maximum and decrement.
pub const COUNTER_ADDRESS: u32 = 0x0007_DF90;
/// Guest word updated by the signed delta and clamps.
pub const VALUE_ADDRESS: u32 = 0x0007_DF7C;
/// Signed guest delta applied to [`VALUE_ADDRESS`].
pub const DELTA_ADDRESS: u32 = 0x0007_DF80;

/// Source reads and stores of one completed scheduler tail.
///
/// `None` denotes a read or store skipped by the original control flow, not an implicit zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    /// Word `7DF90` read at `3AE44`.
    pub counter_before: u32,
    /// Value stored at `3AE60` when the signed counter is at least 91.
    pub counter_cap_store: Option<u32>,
    /// Word `7DF90` reloaded at `3AE68` on the nonzero path.
    pub counter_reloaded: Option<u32>,
    /// Wrapping decremented value stored at `3AE78` on the nonzero path.
    pub counter_decrement_store: Option<u32>,
    /// Word `7DF7C` read at `3AE80`.
    pub value_before: u32,
    /// Signed word `7DF80` read at `3AE94` when the value is nonzero.
    pub delta_before: Option<i32>,
    /// `-255` stored at `3AEA8` when the first delta read is positive.
    pub delta_replacement_store: Option<i32>,
    /// Signed word `7DF80` reloaded at `3AEB0` on the nonzero-value path.
    pub delta_reloaded: Option<i32>,
    /// Wrapping sum stored at `3AEC0` on the nonzero-value path.
    pub value_sum_store: Option<u32>,
    /// Zero stored at `3AED0` when the wrapping sum is signed-negative.
    pub value_zero_store: Option<u32>,
    /// Word `7DF7C` reloaded at `3AED8` after the lower clamp.
    pub value_reloaded: Option<u32>,
    /// `255` stored at `3AEF0` when the reloaded signed value is at least 256.
    pub value_max_store: Option<u32>,
}

fn store(world: &mut World, observer: &mut dyn FnMut(Store), pc: u32, address: u32, value: u32) {
    world.engine.words.insert(address, value);
    observer(Store {
        pc,
        address,
        width: 4,
        value,
    });
}

/// Executes the source tail through its final conditional store at `3AEF0`.
///
/// Missing words return the shared engine's typed error. Every completed mutation and observer
/// event remains committed if a later source read fails; a failed tail must not be retried as if
/// no prefix had executed.
pub fn execute(world: &mut World, mut observer: impl FnMut(Store)) -> Result<Report, ActorError> {
    let counter_before = world.engine.word(COUNTER_ADDRESS)?;
    let mut counter_cap_store = None;
    let mut counter_reloaded = None;
    let mut counter_decrement_store = None;
    if counter_before != 0 {
        if (counter_before as i32) >= 91 {
            store(world, &mut observer, 0x0003_AE60, COUNTER_ADDRESS, 90);
            counter_cap_store = Some(90);
        }
        let reloaded = world.engine.word(COUNTER_ADDRESS)?;
        let decremented = reloaded.wrapping_sub(1);
        store(
            world,
            &mut observer,
            0x0003_AE78,
            COUNTER_ADDRESS,
            decremented,
        );
        counter_reloaded = Some(reloaded);
        counter_decrement_store = Some(decremented);
    }

    let value_before = world.engine.word(VALUE_ADDRESS)?;
    let mut delta_before = None;
    let mut delta_replacement_store = None;
    let mut delta_reloaded = None;
    let mut value_sum_store = None;
    let mut value_zero_store = None;
    let mut value_reloaded = None;
    let mut value_max_store = None;
    if value_before != 0 {
        let first_delta = world.engine.word(DELTA_ADDRESS)? as i32;
        delta_before = Some(first_delta);
        if first_delta > 0 {
            store(
                world,
                &mut observer,
                0x0003_AEA8,
                DELTA_ADDRESS,
                -255i32 as u32,
            );
            delta_replacement_store = Some(-255);
        }
        let effective_delta = world.engine.word(DELTA_ADDRESS)? as i32;
        let sum = value_before.wrapping_add(effective_delta as u32);
        store(world, &mut observer, 0x0003_AEC0, VALUE_ADDRESS, sum);
        delta_reloaded = Some(effective_delta);
        value_sum_store = Some(sum);
        if (sum as i32) < 0 {
            store(world, &mut observer, 0x0003_AED0, VALUE_ADDRESS, 0);
            value_zero_store = Some(0);
        }
        let reloaded = world.engine.word(VALUE_ADDRESS)?;
        value_reloaded = Some(reloaded);
        if (reloaded as i32) >= 256 {
            store(world, &mut observer, 0x0003_AEF0, VALUE_ADDRESS, 255);
            value_max_store = Some(255);
        }
    }

    Ok(Report {
        counter_before,
        counter_cap_store,
        counter_reloaded,
        counter_decrement_store,
        value_before,
        delta_before,
        delta_replacement_store,
        delta_reloaded,
        value_sum_store,
        value_zero_store,
        value_reloaded,
        value_max_store,
    })
}
