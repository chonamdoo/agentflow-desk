async fn send_now(ctx: &Ctx, session: &Session) {
    let _ = RoleTarget::from_session(&session.role, None);
    dispatch_session_turn_action_locked(ctx, session.id.clone(), "steer").await;
}

fn create_with_prompt(db: &Db, input: &Input) {
    let (session, _) = db.create_session(input).unwrap();
    db.append_session_turn_message(&session.id, "messages", input).unwrap();
    spawn_session_turn(session);
}

fn resume_recovery(db: &Db) {
    let refs = db.role_session_refs().unwrap();
    spawn_session_turn(refs);
}

fn automation_run(db: &Db, input: &Input) {
    let (session, _) = db.create_session(input).unwrap();
    db.append_session_turn_with_model(&session.id, "message", input, None, &Patch::default())
        .unwrap();
}
