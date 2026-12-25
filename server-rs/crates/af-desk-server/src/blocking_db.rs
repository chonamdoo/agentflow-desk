use std::sync::Arc;

use af_desk_db::{DbError, DeskDb};

pub async fn run_db<T, F>(db: &Arc<DeskDb>, f: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce(&DeskDb) -> Result<T, DbError> + Send + 'static,
{
    let db_clone = Arc::clone(db);
    tokio::task::spawn_blocking(move || f(&db_clone))
        .await
        .map_err(|err| DbError::Io(std::io::Error::other(err.to_string())))?
}
