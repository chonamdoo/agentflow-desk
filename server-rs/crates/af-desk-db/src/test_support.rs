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

pub fn report_qa_attempt_with_evidence_at(
    db: &crate::DeskDb,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    input: &serde_json::Value,
    commit_mono_ms: i64,
) -> Result<serde_json::Value, crate::DbError> {
    db.report_qa_attempt_with_evidence_at(request_id, platform, attempt, input, commit_mono_ms)
}

pub fn report_qa_attempt_with_evidence_files_at(
    db: &crate::DeskDb,
    request_id: Option<&str>,
    platform: Option<&str>,
    attempt: Option<i64>,
    input: &serde_json::Value,
    evidence_root: &std::path::Path,
    commit_then_pre_update_mono_ms: (i64, i64),
) -> Result<serde_json::Value, crate::DbError> {
    db.report_qa_attempt_with_evidence_files_at(
        request_id,
        platform,
        attempt,
        input,
        evidence_root,
        commit_then_pre_update_mono_ms,
    )
}
