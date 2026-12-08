fn both(ctx: &Ctx) {
    ensure_role_session_with_enabled_provider(ctx);
    spawn_session_turn(ctx);
    ctx.port.deliver_wake(1);
}
