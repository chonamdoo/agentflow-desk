fn locked(db: &Db, session: &Session, body: &Body) {
    let guard = RoleTarget::from_session(&session.role, None)
        .map(|target| authorize_role_wake(db, target, WakeProvenance::User, WakeOrigin::Direct))
        .transpose()
        .unwrap();
    db.append_session_turn_guarded(&session.id, "messages", body, None, &Patch::default(), guard.as_ref())
        .unwrap();
}

fn resume_recovery(db: &Db, session: &Session) {
    let _ = db.role_session_refs().unwrap();
    authorize_session_turn(db, &session.role, session.project_id.as_deref()).unwrap();
    spawn_session_turn(session);
}
