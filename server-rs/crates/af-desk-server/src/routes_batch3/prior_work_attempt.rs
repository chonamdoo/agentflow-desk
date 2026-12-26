use std::sync::Arc;

use af_desk_db::{DbError, DeskDb};

use crate::http_primitives::run_db;

pub(crate) fn reject_if_prior_attempt_on_db(db: &DeskDb, session_id: &str) -> Result<(), DbError> {
    db.reject_if_prior_pm_work_attempt_session(session_id)
}

pub(crate) async fn reject_if_prior_attempt(
    db: &Arc<DeskDb>,
    session_id: &str,
) -> Result<(), DbError> {
    let sid = session_id.to_string();
    run_db(db, move |db| reject_if_prior_attempt_on_db(db, &sid)).await
}
