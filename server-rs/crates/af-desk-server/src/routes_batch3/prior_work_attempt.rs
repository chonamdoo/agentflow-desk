use std::sync::Arc;

use af_desk_db::{DbError, DeskDb};

use crate::routes_batch1::run_db;

pub(crate) const PRIOR_ATTEMPT_READ_ONLY_MESSAGE: &str =
    "지난 시도의 대화는 읽기만 할 수 있어요. 새 말, 답, 멈춤, 이어 가기는 최신 시도에서 해 주세요.";

pub(crate) fn reject_if_prior_attempt_on_db(db: &DeskDb, session_id: &str) -> Result<(), DbError> {
    if db.is_prior_pm_work_attempt_session(session_id)? {
        return Err(DbError::Conflict {
            code: "session_read_only",
            message: PRIOR_ATTEMPT_READ_ONLY_MESSAGE.to_string(),
        });
    }
    Ok(())
}

pub(crate) async fn reject_if_prior_attempt(
    db: &Arc<DeskDb>,
    session_id: &str,
) -> Result<(), DbError> {
    let sid = session_id.to_string();
    run_db(db, move |db| reject_if_prior_attempt_on_db(db, &sid)).await
}
