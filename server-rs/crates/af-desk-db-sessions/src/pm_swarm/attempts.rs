use rusqlite::{Connection, params};

use super::{
    PmWorkTask, WORK_FROM, attach_session_facts, load_work_task, require_work_task,
    row_to_work_task, work_columns,
};
use crate::SessionsDb;
use af_desk_db_core::DbError;

pub(crate) fn session_is_visible(
    conn: &Connection,
    session_id: Option<&str>,
) -> Result<bool, DbError> {
    let Some(session_id) = session_id else {
        return Ok(false);
    };
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 \
         AND deleted_at IS NULL AND archived_at IS NULL)",
        [session_id],
        |r| r.get(0),
    )?)
}

pub(super) fn task_attempts_on_conn(
    conn: &Connection,
    task: &PmWorkTask,
) -> Result<Vec<PmWorkTask>, DbError> {
    let Some(plan_id) = task.slice.plan_id.as_deref() else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {} {WORK_FROM} AND s.parent_session_id = ?1 AND s.plan_id = ?2 \
         AND s.project_id = ?3 \
         AND NOT (n.consumed_at IS NOT NULL AND n.approved_at IS NULL) \
         ORDER BY n.created_at ASC, n.rowid ASC, s.rowid ASC",
        work_columns()
    ))?;
    let rows = stmt
        .query_map(
            params![task.parent_session_id, plan_id, task.slice.project_id],
            row_to_work_task,
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .into_iter()
        .filter(|row| row.slice_ref == task.slice_ref)
        .collect())
}

pub fn is_prior_work_attempt_on_conn(conn: &Connection, session_id: &str) -> Result<bool, DbError> {
    let Some(task) = load_work_task(conn, "session_id", session_id)? else {
        return Ok(false);
    };
    let attempts = task_attempts_on_conn(conn, &task)?;
    Ok(attempts
        .last()
        .is_some_and(|latest| latest.slice.slice_id != task.slice.slice_id))
}

impl SessionsDb<'_> {
    pub fn list_prior_pm_work_attempts(
        &self,
        task_id: &str,
    ) -> Result<Vec<(PmWorkTask, bool)>, DbError> {
        self.with_conn(|conn| {
            let task = require_work_task(conn, task_id)?;
            let mut attempts = task_attempts_on_conn(conn, &task)?;
            let Some(latest) = attempts.pop() else {
                return Ok(Vec::new());
            };
            if latest.slice.slice_id != task.slice.slice_id {
                return Ok(Vec::new());
            }
            let mut out = Vec::with_capacity(attempts.len());
            for mut prior in attempts {
                let session_visible = session_is_visible(conn, prior.session_id.as_deref())?;
                attach_session_facts(conn, &mut prior)?;
                out.push((prior, session_visible));
            }
            Ok(out)
        })
    }

    pub fn is_prior_pm_work_attempt_session(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| is_prior_work_attempt_on_conn(conn, session_id))
    }

    pub fn reject_if_prior_pm_work_attempt_session(&self, session_id: &str) -> Result<(), DbError> {
        if self.is_prior_pm_work_attempt_session(session_id)? {
            return Err(DbError::Conflict {
                code: "session_read_only",
                message: "지난 시도의 대화는 읽기만 할 수 있어요. 새 말, 답, 멈춤, 이어 가기는 최신 시도에서 해 주세요."
                    .to_string(),
            });
        }
        Ok(())
    }
}
