use af_desk_db::DeskDb;
use af_policy::Decision;
use crate::boot_hold::is_boot_hold_blocked;
use crate::capability::is_enabled;
use crate::event_hub::publish_event;
use crate::mobile_project_scope::check_scope;
use crate::providers::run_model;
use crate::stop_guard::check_stop;
use crate::workflow_runtime::types::WorkflowStepRunner;

pub fn check_trial(_db: &DeskDb, _runner: &dyn WorkflowStepRunner) -> Decision {
    let _ = is_boot_hold_blocked();
    let _ = is_enabled();
    publish_event();
    check_scope();
    run_model();
    check_stop();
    Decision::Allow
}
