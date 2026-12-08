async fn wake(ctx: &Ctx) {
    let session = ensure_role_session_with_archived(ctx, "pm");
    spawn_session_turn(session);
    ctx.port.deliver_wake(session);
}
