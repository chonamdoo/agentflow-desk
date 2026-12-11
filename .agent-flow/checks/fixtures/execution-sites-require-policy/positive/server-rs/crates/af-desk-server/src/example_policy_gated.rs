pub async fn launch_provider_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn launch_provider_retry_with_recheck() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let first = run_turn(&cli, &transport, handles, |_| {}).await;
    if first.is_err() {
        if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
            return;
        }
        let _ = run_turn(&cli, &fallback_transport, handles2, |_| {}).await;
    }
}

pub async fn launch_af_start_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = build_af_op_argv("start", &body);
    let _ = invoke_af_with_options(opts).await;
}

pub fn create_automation_and_bot_runs_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = db.create_automation_run(&id, None);
    let _ = db.create_bot_run(&bot_id, &body);
}

pub async fn spawn_provider_cmd_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = Command::new("codex").arg("app-server").spawn();
}

pub async fn launch_provider_with_typed_gate_binding() {
    let gate: Result<(), StopReason> = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false);
    if gate.is_err() {
        return;
    }
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}
