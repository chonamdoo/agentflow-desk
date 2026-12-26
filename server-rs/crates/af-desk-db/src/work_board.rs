use std::sync::atomic::AtomicI64;

use af_desk_db_core::DbError;
use serde_json::Value;

pub use af_desk_db_bots::work_board::{
    DEFAULT_LIMIT, MAX_LIMIT, MAX_SERVED_ROWS, SEALED_SQL, SEARCH_WINDOW, WorkBoardQuery,
    open_counts_sql, page_sql,
};

use crate::migrate::DeskDb;

impl DeskDb {
    pub fn advance_work_board_epoch(&self) -> Result<i64, DbError> {
        self.bots().advance_work_board_epoch()
    }

    pub fn work_board_snapshot(
        &self,
        query: &WorkBoardQuery,
        epoch: i64,
        seq: &AtomicI64,
        project_visible: impl Fn(&str) -> bool,
    ) -> Result<Value, DbError> {
        self.bots()
            .work_board_snapshot(query, epoch, seq, project_visible)
    }
}
