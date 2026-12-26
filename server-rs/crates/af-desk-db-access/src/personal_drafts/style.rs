use super::*;

pub struct StyleJob {
    pub original: DraftJob,
    pub generation: String,
    pub draft: String,
    pub examples: Vec<String>,
}

pub enum StyleResult {
    Start(Box<StyleJob>),
    Original(DraftResult),
    Unavailable,
    Changed,
    Pending,
    Failed,
    Unverified,
    Success { text: String, expires_at_ms: i64 },
}

pub(super) fn schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS personal_style_versions (
            account_id TEXT PRIMARY KEY NOT NULL, generation TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS personal_styled_drafts (
            account_id TEXT NOT NULL,
            request_id TEXT NOT NULL,
            generation TEXT,
            status TEXT NOT NULL CHECK(status IN ('pending','succeeded','changed','failed','unverified','cancelled','store_failed','expired')),
            styled TEXT,
            CHECK ((status='succeeded')=(styled IS NOT NULL)),
            CHECK ((status IN ('succeeded','pending'))=(generation IS NOT NULL)),
            PRIMARY KEY (account_id,request_id),
            FOREIGN KEY (account_id,request_id) REFERENCES personal_reply_drafts(account_id,request_id) ON DELETE CASCADE
        );
        CREATE TRIGGER IF NOT EXISTS expire_styled_drafts AFTER UPDATE OF status ON personal_reply_drafts
        WHEN NEW.status='expired' BEGIN
            UPDATE personal_styled_drafts SET status='expired',styled=NULL,generation=NULL
            WHERE account_id=NEW.account_id AND request_id=NEW.request_id;
        END;")?;
    Ok(())
}

pub(crate) fn rotate(tx: &Connection, account: &str) -> Result<(), DbError> {
    if tx.execute(
        "INSERT INTO personal_style_versions(account_id,generation) VALUES (?1,?2)
        ON CONFLICT(account_id) DO UPDATE SET generation=excluded.generation",
        params![account, uuid::Uuid::new_v4().to_string()],
    )? != 1
    {
        return Err(store_error());
    }
    tx.execute(
        "UPDATE personal_styled_drafts SET generation=NULL,status='changed',styled=NULL
        WHERE account_id=?1 AND status IN ('pending','succeeded')",
        [account],
    )?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM personal_styled_drafts
        WHERE account_id=?1 AND status IN ('pending','succeeded'))",
        [account],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(store_error());
    }
    Ok(())
}

struct Source {
    draft: String,
    closed_at: i64,
}

enum SourceState {
    Ready(Source),
    Rejected(DraftResult),
}

fn source(tx: &Connection, scope: &DraftScope, id: &str, at: i64) -> Result<SourceState, DbError> {
    let row=tx.query_row(
        "SELECT status,closed_at_ms,draft,coalesce(grant_generation=?4 AND account_generation=?5 AND feature_generation=?6,0)
        FROM personal_reply_drafts WHERE account_id=?1 AND request_id=?2 AND session_id=?3 AND task_kind='personal_reply'",
        params![scope.account_id,id,scope.session_id,scope.grant_generation,scope.account_generation,scope.feature_generation],
        |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<i64>>(1)?,r.get::<_,Option<String>>(2)?,r.get::<_,bool>(3)?))
    ).optional()?;
    let Some((status, closed, draft, current)) = row else {
        return Ok(SourceState::Rejected(DraftResult::NotFound));
    };
    Ok(SourceState::Rejected(match status.as_str() {
        "succeeded" => {
            let closed_at = closed.ok_or_else(store_error)?;
            if !current || at >= closed_at.saturating_add(DRAFT_LIFETIME_MS) {
                if tx.execute(
                    &format!("{EXPIRE} AND account_id=?1 AND request_id=?2"),
                    params![scope.account_id, id],
                )? != 1
                {
                    return Err(store_error());
                }
                DraftResult::Expired
            } else {
                return Ok(SourceState::Ready(Source {
                    draft: draft.ok_or_else(store_error)?,
                    closed_at,
                }));
            }
        }
        "pending" => DraftResult::Pending,
        "failed" => DraftResult::Failed,
        "expired" => DraftResult::Expired,
        "cancelled" => DraftResult::Cancelled,
        _ => DraftResult::StoreFailed,
    }))
}

enum Action<'a> {
    Reserve(Option<&'a str>),
    Read,
    Launch(&'a str),
    Commit(&'a str, DraftCompletion),
}

fn close(
    tx: &Connection,
    scope: &DraftScope,
    id: &str,
    status: &str,
    text: Option<&str>,
) -> Result<(), DbError> {
    if tx.execute(
        "UPDATE personal_styled_drafts SET status=?3,styled=?4,generation=CASE WHEN ?3='succeeded' THEN generation END
        WHERE account_id=?1 AND request_id=?2 AND status IN ('pending','succeeded')",
        params![scope.account_id,id,status,text])? != 1 {
        return Err(store_error());
    }
    Ok(())
}

fn apply(
    tx: &Connection,
    scope: &DraftScope,
    id: &str,
    at: i64,
    action: Action<'_>,
) -> Result<StyleResult, DbError> {
    let original = match source(tx, scope, id, at)? {
        SourceState::Rejected(reason) => return Ok(StyleResult::Original(reason)),
        SourceState::Ready(original) => original,
    };
    let expires_at_ms = original.closed_at.saturating_add(DRAFT_LIFETIME_MS);
    let existing = tx
        .query_row(
            "SELECT s.status,s.styled,s.generation,v.generation FROM personal_styled_drafts s
        LEFT JOIN personal_style_versions v USING(account_id)
        WHERE s.account_id=?1 AND s.request_id=?2",
            params![scope.account_id, id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, Option<String>>(3)?,
                ))
            },
        )
        .optional()?;
    let Some((status, text, generation, current)) = existing else {
        if !matches!(action, Action::Reserve(_)) {
            return Err(store_error());
        }
        let Some(examples) = crate::personal_assist::prompt_examples(tx, &scope.account_id)? else {
            return Ok(StyleResult::Unavailable);
        };
        tx.execute("INSERT INTO personal_style_versions(account_id,generation) VALUES (?1,?2) ON CONFLICT(account_id) DO NOTHING",
            params![scope.account_id,uuid::Uuid::new_v4().to_string()])?;
        let generation: String = tx.query_row(
            "SELECT generation FROM personal_style_versions WHERE account_id=?1",
            [&scope.account_id],
            |row| row.get(0),
        )?;
        if tx.execute(
            "INSERT INTO personal_styled_drafts(account_id,request_id,status,generation)
        VALUES (?1,?2,'pending',?3)",
            params![scope.account_id, id, generation],
        )? != 1
        {
            return Err(store_error());
        }
        return Ok(StyleResult::Start(Box::new(StyleJob {
            original: DraftJob {
                request_id: id.to_owned(),
                scope: scope.clone(),
                created_at_ms: original.closed_at,
            },
            generation,
            draft: original.draft,
            examples,
        })));
    };
    match status.as_str() {
        "store_failed" => return Ok(StyleResult::Original(DraftResult::StoreFailed)),
        "changed" => return Ok(StyleResult::Changed),
        "unverified" => return Ok(StyleResult::Unverified),
        "failed" => return Ok(StyleResult::Failed),
        "cancelled" => return Ok(StyleResult::Original(DraftResult::Cancelled)),
        "pending" | "succeeded" => {}
        _ => return Err(store_error()),
    }
    let generation = generation.ok_or_else(store_error)?;
    if current.ok_or_else(store_error)? != generation {
        close(tx, scope, id, "changed", None)?;
        return Ok(StyleResult::Changed);
    }
    if status == "succeeded" {
        return Ok(StyleResult::Success {
            text: text.ok_or_else(store_error)?,
            expires_at_ms,
        });
    }
    match action {
        Action::Reserve(active) if active != Some(generation.as_str()) => {
            close(tx, scope, id, "store_failed", None)?;
            Ok(StyleResult::Original(DraftResult::StoreFailed))
        }
        Action::Launch(key) | Action::Commit(key, _) if key != generation => Err(store_error()),
        Action::Commit(_, completion) => {
            let (status, text, result) = match completion {
                DraftCompletion::Success(text) if verified(&original.draft, &text) => (
                    "succeeded",
                    Some(text.clone()),
                    StyleResult::Success {
                        text,
                        expires_at_ms,
                    },
                ),
                DraftCompletion::Success(text) if !text.trim().is_empty() => {
                    ("unverified", None, StyleResult::Unverified)
                }
                DraftCompletion::Cancelled => (
                    "cancelled",
                    None,
                    StyleResult::Original(DraftResult::Cancelled),
                ),
                _ => ("failed", None, StyleResult::Failed),
            };
            close(tx, scope, id, status, text.as_deref())?;
            Ok(result)
        }
        _ => Ok(StyleResult::Pending),
    }
}

fn verified(original: &str, candidate: &str) -> bool {
    match original {
        "감사합니다" => return candidate == "고맙습니다",
        "고맙습니다" => return candidate == "감사합니다",
        "확인해 주시기 바랍니다" => return candidate == "확인해 주세요",
        "확인해 주세요" => return candidate == "확인해 주시기 바랍니다",
        _ => {}
    }
    let Some(prefix) = original.strip_suffix("시에 뵙겠습니다") else {
        return false;
    };
    let mut parts = prefix.split(' ');
    matches!(
        parts.next(),
        Some("월요일" | "화요일" | "수요일" | "목요일" | "금요일" | "토요일" | "일요일")
    ) && matches!(parts.next(), Some("오전" | "오후"))
        && matches!(
            parts.next(),
            Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12")
        )
        && parts.next().is_none()
        && candidate.strip_prefix("좋아요, ").unwrap_or(candidate)
            == format!("{prefix}시에 뵐게요!")
}

impl crate::AccessDb<'_> {
    pub fn reserve_personal_style(
        &self,
        ready: bool,
        scope: &DraftScope,
        id: &str,
        at: i64,
        running: Option<&str>,
    ) -> Result<StyleResult, DbError> {
        self.released_transaction(ready, |tx| {
            apply(tx, scope, id, at, Action::Reserve(running))
        })
    }
    pub fn read_personal_style(
        &self,
        ready: bool,
        scope: &DraftScope,
        id: &str,
        at: i64,
    ) -> Result<StyleResult, DbError> {
        self.released_transaction(ready, |tx| apply(tx, scope, id, at, Action::Read))
    }
    pub fn personal_style_pending(
        &self,
        ready: bool,
        job: &DraftJob,
        generation: &str,
        at: i64,
    ) -> Result<bool, DbError> {
        self.released_transaction(ready, |tx| {
            Ok(matches!(
                apply(
                    tx,
                    &job.scope,
                    &job.request_id,
                    at,
                    Action::Launch(generation)
                )?,
                StyleResult::Pending
            ))
        })
    }
    pub fn finish_personal_style(
        &self,
        ready: bool,
        job: &DraftJob,
        generation: &str,
        completion: DraftCompletion,
        at: i64,
        mut valid: impl FnMut() -> bool,
    ) -> Result<StyleResult, DbError> {
        let result = self.released_transaction(ready, |tx| {
            if !valid() {
                return Err(store_error());
            }
            if completion.has_text()
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM personal_styled_drafts
                     WHERE account_id=?1 AND request_id=?2 AND generation=?3
                       AND status='succeeded')",
                    params![job.scope.account_id, job.request_id, generation],
                    |row| row.get::<_, bool>(0),
                )?
            {
                return Err(crate::personal_safety::duplicate_execution());
            }
            let result = apply(
                tx,
                &job.scope,
                &job.request_id,
                at,
                Action::Commit(generation, completion),
            )?;
            if !valid() {
                return Err(store_error());
            }
            Ok(result)
        });
        if result
            .as_ref()
            .is_err_and(|error| !crate::personal_safety::is_safety_error(error))
        {
            self.draft_transaction(ready, |tx| {
                tx.execute(
                    "UPDATE personal_styled_drafts SET status='store_failed',generation=NULL
                    WHERE account_id=?1 AND request_id=?2 AND status='pending' AND generation=?3",
                    params![job.scope.account_id, job.request_id, generation],
                )?;
                Ok(())
            })?;
        }
        result
    }
}
