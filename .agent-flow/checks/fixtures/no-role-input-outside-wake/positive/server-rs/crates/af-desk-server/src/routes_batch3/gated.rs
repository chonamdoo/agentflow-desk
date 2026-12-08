fn locked(db: &Db, session: &Session, body: &Body) {
    let guard = RoleTarget::from_session(&session.role, None)
        .map(|target| authorize_role_wake(db, target, WakeProvenance::User, WakeOrigin::Direct))
        .transpose()
        .unwrap();
    db.append_session_turn_guarded(&session.id, "messages", body, None, &Patch::default(), guard.as_ref())
        .unwrap();
}
