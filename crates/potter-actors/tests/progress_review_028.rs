#![allow(clippy::unwrap_used)]
use actor_bootstrap::ObjectId;
use hp2_potter_actors::{actor_bootstrap, interaction_state, level_state, progress_history};
use hp2_potter_static_world::Executable;
use interaction_state::InteractionState;
use level_state::{INITIAL_GLOBAL_WORDS, InitialMemory, LevelInputs, LevelState, ProgressFlagId};
use progress_history::{
    AllocationSlot, ProgressHistory, TARGET_RECORD_OFFSET, TARGET_RESOURCE_ORDER,
};
use std::collections::BTreeMap;
fn history() -> ProgressHistory {
    ProgressHistory::new(
        9,
        ObjectId(145),
        TARGET_RECORD_OFFSET,
        &TARGET_RESOURCE_ORDER,
    )
    .unwrap()
}
fn level() -> LevelState {
    let exe = Executable::parse(&hp2_test_data::us_gam().unwrap()).unwrap();
    LevelState::from_executable(
        &exe,
        LevelInputs {
            state_index: 2,
            level: 2,
            progress: 1,
            previous_state: None,
            progress_flags: BTreeMap::new(),
        },
    )
    .unwrap()
}
#[test]
fn reviewer_allocation_before_reset_is_rejected() {
    let mut h = history();
    let result = h.record_allocation(h.binding(), AllocationSlot::ByteLocal24, 100);
    assert!(
        result.is_err(),
        "allocation accepted before reset: {result:?}; ledger={:?}",
        h.allocations()
    );
}
#[test]
fn reviewer_early_read_cannot_contradict_its_causal_reset() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut h = history();
    let mut l = level();
    let mut bytes = InteractionState::new(100);
    h.apply_initial_reset(9, &mut bytes, &mut l).unwrap();
    let id = l.allocate_owned_flag_id().0;
    h.record_early_owned_flag(9, ObjectId(149), 0xB9560, id)
        .unwrap();
    assert_eq!(l.progress_flag(ProgressFlagId(428)), Ok(false));
    let result = h.record_early_flag_read(9, ObjectId(149), 0xB9560, id, true, &l);
    assert!(
        result.is_err(),
        "false early read accepted: {result:?}; ledger={:?}",
        h.flag_ledger(ProgressFlagId(428))
    );
}
#[test]
fn reviewer_early_write_cannot_claim_false_for_source_constant_one() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let mut h = history();
    let mut l = level();
    let mut bytes = InteractionState::new(100);
    h.apply_initial_reset(9, &mut bytes, &mut l).unwrap();
    let id = l.allocate_owned_flag_id().0;
    h.record_early_owned_flag(9, ObjectId(149), 0xB9560, id)
        .unwrap();
    h.record_early_flag_read(9, ObjectId(149), 0xB9560, id, false, &l)
        .unwrap();
    // No 1BA executed: currentfalse still comes only from reset. The claim is fabricated.
    let result = h.record_early_flag_write(9, ObjectId(149), 0xB9560, id, false, &l);
    assert!(
        result.is_err(),
        "false early write accepted: {result:?}; ledger={:?}",
        h.flag_ledger(ProgressFlagId(428))
    );
}
#[test]
fn reviewer_actual_reset_clears_previously_missed_byte102_and_flag430() {
    if hp2_test_data::disc().is_none() {
        return;
    }

    let binding = history().binding();
    let mut h = ProgressHistory::for_actors(9, &[binding]).unwrap();
    let exe = Executable::parse(&hp2_test_data::us_gam().unwrap()).unwrap();
    let mut l = LevelState::from_executable_with_memory(
        &exe,
        LevelInputs {
            state_index: 2,
            level: 2,
            progress: 1,
            previous_state: None,
            progress_flags: BTreeMap::new(),
        },
        InitialMemory::new(
            [0xA5A5_A5A5; INITIAL_GLOBAL_WORDS],
            [0x5A5A_5A5A; INITIAL_GLOBAL_WORDS],
        ),
    )
    .unwrap();
    h.apply_actual_reset_to_level(9, &mut l).unwrap();
    assert_eq!(l.read_interaction_fixed(102 << 12), Ok(0));
    assert_eq!(l.progress_flag(ProgressFlagId(430)), Ok(false));
    assert!(h.actual_reset_complete());
    println!("REVIEW_D_RESET_FULL byte102=0 flag430=false; all three physical ranges cleared");
}
