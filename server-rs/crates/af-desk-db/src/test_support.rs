use std::path::PathBuf;

pub fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("migrations")
}

pub fn seed_room_bots(db: &crate::DeskDb, ids: &[&str]) {
    for id in ids {
        db.create_bot(&serde_json::json!({"botId":id, "slug":id, "displayName":id}))
            .expect("create room member");
    }
}
