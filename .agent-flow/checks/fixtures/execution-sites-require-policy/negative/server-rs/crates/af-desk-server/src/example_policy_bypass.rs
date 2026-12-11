pub async fn bypass_missing_gate() {
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_gate_after_launch() {
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
}

pub async fn bypass_discarded_gate() {
    let _ = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false);
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_discarded_named_underscore_gate() {
    let _unused = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false);
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_discarded_ok_gate() {
    crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).ok();
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_discarded_run_db_gate() {
    let _ = run_db(db, |d| {
        Ok(crate::policy_shadow::enforce_stop_policy(
            d, host_mode, false, false,
        ))
    })
    .await;
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_unrechecked_retry() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
    let _ = run_turn(&cli, &retry_transport, handles2, |_| {}).await;
}

pub fn bypass_create_automation_run() {
    let _ = db.create_automation_run(&id, None);
}

pub fn bypass_create_bot_run() {
    let _ = db.create_bot_run(&bot_id, &body);
}

pub async fn bypass_execute_managed_one_shot() {
    let _ = execute_managed_one_shot(&cli, &spawn, timeout, handles, tracker, |_| {}).await;
}

pub async fn bypass_run_one_shot() {
    let _ = run_one_shot(&cli, &spawn, dialect, timeout, handles, |_| {}).await;
}

pub fn bypass_provider_command_new() {
    let _ = Command::new("codex").arg("app-server").spawn();
}

pub async fn bypass_discarded_typed_underscore_gate() {
    let _: Result<(), StopReason> = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false);
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_discarded_std_mem_drop_gate() {
    std::mem::drop(crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false));
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn bypass_swallowed_unwrap_or_default_gate() {
    let allowed = crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).unwrap_or_default();
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}
