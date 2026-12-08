fn resolve(db: &Db) {
    db.active_role_session_id("pm", None);
}

fn start(ctx: &Ctx) {
    spawn_session_turn(ctx);
    dispatch_granted_role_turn(ctx);
}

fn note() {
    let _ = "ensure_role_session_with_archived( spawn_session_turn( .deliver_wake(";
}

fn outer() {
    fn inner_lookup(db: &Db) {
        db.active_role_session_id("pm", None);
    }
    fn inner_turn(ctx: &Ctx) {
        spawn_session_turn(ctx);
    }
}

#[cfg(test)]
mod tests {
    fn both(ctx: &Ctx) {
        ensure_role_session_with_enabled_provider(ctx);
        dispatch_session_turn_action(ctx);
        ctx.port.deliver_wake(1);
    }
}
