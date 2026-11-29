use super::*;

#[test]
fn equal_guest_coordinates_do_not_authorize_foreign_execution_completion() {
    let mut local = run_natural_next();
    let foreign = run_natural_next();
    assert_eq!(local.selection.selected, foreign.selection.selected);
    assert_eq!(local.next_run.call, foreign.next_run.call);
    assert_eq!(local.next_run.outcome, foreign.next_run.outcome);
    assert!(local.next_execution.callback_completed());
    let before = local.selection.setup.initial.stages().to_vec();
    assert_eq!(
        local.selection.setup.initial.complete_callback(
            &local.next_execution,
            &foreign.next_run,
            &local.selection.setup.world
        ),
        Err(SchedulerError::CallbackOwnerMismatch(
            local.selection.selected.object
        )),
    );
    assert_eq!(local.selection.setup.initial.stages(), before);
    local
        .selection
        .setup
        .initial
        .resume_startup_journal(local.next_run.take_startup_journal())
        .unwrap();
    let next = local
        .selection
        .setup
        .initial
        .complete_callback(
            &local.next_execution,
            &local.next_run,
            &local.selection.setup.world,
        )
        .unwrap();
    assert_eq!(next.unwrap().object.0, 147);
}
