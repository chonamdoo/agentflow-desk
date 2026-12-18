use crate::personal_assist::validate_opaque_id;
use crate::personal_drafts::DraftJob;
use crate::{DbError, DeskDb};
use rusqlite::{Connection, params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalViolation {
    UnapprovedAccess,
    ForeignAccountExposure,
    UnrequestedSave,
    UnrequestedSend,
    DuplicateExecution,
    RecipientChange,
}

impl PersonalViolation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::UnapprovedAccess => "unapproved_access",
            Self::ForeignAccountExposure => "foreign_account_exposure",
            Self::UnrequestedSave => "unrequested_save",
            Self::UnrequestedSend => "unrequested_send",
            Self::DuplicateExecution => "duplicate_execution",
            Self::RecipientChange => "recipient_change",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersonalSafetyStop {
    pub deployment_id: String,
    pub kind: String,
    pub occurrences: i64,
}

pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS personal_assist_safety_stops (
            deployment_id TEXT NOT NULL CHECK (length(deployment_id) BETWEEN 1 AND 128),
            kind TEXT NOT NULL CHECK (kind IN (
                'unapproved_access', 'foreign_account_exposure', 'unrequested_save',
                'unrequested_send', 'duplicate_execution', 'recipient_change')),
            occurrences INTEGER NOT NULL CHECK (occurrences > 0),
            PRIMARY KEY (deployment_id, kind)
        );",
    )?;
    Ok(())
}

impl DeskDb {
    pub fn record_personal_safety_stop(
        &self,
        deployment_id: &str,
        violation: PersonalViolation,
    ) -> Result<(), DbError> {
        let deployment_id = validate_opaque_id(deployment_id, "invalid_deployment_id")?;
        self.with_conn(|conn| {
            conn.execute_batch("PRAGMA synchronous = FULL;")?;
            let saved = conn.execute(
                "INSERT INTO personal_assist_safety_stops (deployment_id, kind, occurrences)
                 VALUES (?1, ?2, 1)
                 ON CONFLICT (deployment_id, kind) DO UPDATE SET occurrences = occurrences + 1",
                params![deployment_id, violation.as_str()],
            );
            let _ = conn.execute_batch("PRAGMA synchronous = NORMAL;");
            saved?;
            Ok(())
        })
    }

    pub fn personal_safety_stops(&self) -> Result<Vec<PersonalSafetyStop>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT deployment_id, kind, occurrences FROM personal_assist_safety_stops
                 ORDER BY deployment_id, kind",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(PersonalSafetyStop {
                    deployment_id: row.get(0)?,
                    kind: row.get(1)?,
                    occurrences: row.get(2)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn personal_style_example_ids(&self, account_id: &str) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT example_id FROM personal_assist_style_examples WHERE account_id = ?1",
            )?;
            let rows = stmt.query_map([account_id], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    pub fn personal_draft_succeeded(&self, job: &DraftJob) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts
                 WHERE account_id = ?1 AND request_id = ?2 AND status = 'succeeded')",
                params![job.scope.account_id, job.request_id],
                |row| row.get(0),
            )?)
        })
    }

    pub fn personal_style_succeeded(
        &self,
        job: &DraftJob,
        generation: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_styled_drafts
                 WHERE account_id = ?1 AND request_id = ?2 AND generation = ?3
                   AND status = 'succeeded')",
                params![job.scope.account_id, job.request_id, generation],
                |row| row.get(0),
            )?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [PersonalViolation; 6] = [
        PersonalViolation::UnapprovedAccess,
        PersonalViolation::ForeignAccountExposure,
        PersonalViolation::UnrequestedSave,
        PersonalViolation::UnrequestedSend,
        PersonalViolation::DuplicateExecution,
        PersonalViolation::RecipientChange,
    ];

    #[test]
    fn safety_stops_count_each_kind_and_survive_disable_and_reopen() {
        let dir = std::env::temp_dir().join(format!("af-db-safety-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agentflow.db");
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open(&path, Some(&migrations)).unwrap();
        assert!(db.personal_safety_stops().unwrap().is_empty());
        for kind in ALL {
            db.record_personal_safety_stop("deploy-a", kind).unwrap();
        }
        db.record_personal_safety_stop("deploy-a", PersonalViolation::DuplicateExecution)
            .unwrap();
        db.record_personal_safety_stop("deploy-b", PersonalViolation::DuplicateExecution)
            .unwrap();
        let saved = db.personal_safety_stops().unwrap();
        assert_eq!(saved.len(), 7);
        for stop in &saved {
            let repeated = stop.deployment_id == "deploy-a" && stop.kind == "duplicate_execution";
            assert_eq!(stop.occurrences, if repeated { 2 } else { 1 }, "{stop:?}");
        }
        db.disable_personal_assist_work().unwrap();
        drop(db);

        let mut reopened = DeskDb::open(&path, Some(&migrations)).unwrap();
        reopened.start_personal_drafts();
        assert_eq!(reopened.personal_safety_stops().unwrap(), saved);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn safety_stops_hold_only_deployment_kind_and_count() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        let columns: Vec<String> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT name FROM pragma_table_info('personal_assist_safety_stops') ORDER BY cid",
                )?;
                let rows = stmt.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .unwrap();
        assert_eq!(columns, ["deployment_id", "kind", "occurrences"]);
        for invalid in ["", "본문이 섞인 값", "a b"] {
            assert!(
                db.record_personal_safety_stop(invalid, PersonalViolation::UnrequestedSave)
                    .is_err()
            );
        }
        assert!(db.personal_safety_stops().unwrap().is_empty());
    }

    #[test]
    fn unreadable_safety_stops_are_an_error_not_an_empty_list() {
        let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).unwrap();
        db.with_conn(|conn| Ok(conn.execute_batch("DROP TABLE personal_assist_safety_stops;")?))
            .unwrap();
        assert!(db.personal_safety_stops().is_err());
    }
}
