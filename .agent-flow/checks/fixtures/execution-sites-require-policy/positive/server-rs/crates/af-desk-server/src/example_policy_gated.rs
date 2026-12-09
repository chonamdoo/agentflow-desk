pub async fn launch_provider_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = run_turn(&cli, &transport, handles, |_| {}).await;
}

pub async fn launch_af_start_with_policy() {
    if crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false).is_err() {
        return;
    }
    let _ = build_af_op_argv("start", &body);
    let _ = invoke_af_with_options(opts).await;
}
