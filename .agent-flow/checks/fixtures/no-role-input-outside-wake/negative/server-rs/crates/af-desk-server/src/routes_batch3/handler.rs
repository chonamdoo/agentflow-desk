async fn handle_orchestration(ctx: &Ctx) {
    let session = ensure_role_session_with_enabled_provider(ctx, "pm");
    dispatch_session_turn_action(ctx, session.id, "message").await;
}

fn push_wake(port: &dyn RoleWakePort) {
    port.deliver_wake(1);
}
