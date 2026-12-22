use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Duration, Utc};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{EventRecord, SessionRecord, SessionWireRole, classify_session_wire_role};
use crate::write::{
    append_event_on_conn, now_iso, now_millis, set_policy_flag_on_tx, with_write_tx,
};

pub const SESSION_FINISHED: &str = "session.finished";
pub const SESSION_FAILED: &str = "session.failed";
pub const SESSION_NEEDS_INPUT: &str = "session.needs_input";
pub const PR_OPENED: &str = "pr.opened";
pub const PR_MERGED: &str = "pr.merged";
pub const PR_CHECKS_FAILED: &str = "pr.checks_failed";
pub const PR_REVIEW_REQUESTED: &str = "pr.review_requested";
pub const ISSUE_OPENED: &str = "issue.opened";
pub const ISSUE_LABELED: &str = "issue.labeled";
pub const ISSUE_COMMENTED: &str = "issue.commented";

pub const AUTOMATION_EVENT_NAMES: [&str; 10] = [
    SESSION_FINISHED,
    SESSION_FAILED,
    SESSION_NEEDS_INPUT,
    PR_OPENED,
    PR_MERGED,
    PR_CHECKS_FAILED,
    PR_REVIEW_REQUESTED,
    ISSUE_OPENED,
    ISSUE_LABELED,
    ISSUE_COMMENTED,
];

const LEGACY_EVENT_PREFIX: &str = "github.";
const CURSOR_KEY: &str = "automation_event_cursor";
const BASELINE_KEY_PREFIX: &str = "github_event_baseline:";
const MAX_BASELINE_ITEMS: usize = 300;
const MAX_EVENT_COMMENTS: usize = 10;
const MAX_REPLAY_AGE_MINUTES: i64 = 10;

pub fn canonical_automation_event_name(raw: &str) -> &str {
    let name = raw.trim();
    name.strip_prefix(LEGACY_EVENT_PREFIX)
        .filter(|rest| is_automation_event_name(rest))
        .unwrap_or(name)
}

pub fn is_automation_event_name(name: &str) -> bool {
    AUTOMATION_EVENT_NAMES.contains(&name)
}

pub fn is_github_automation_event(name: &str) -> bool {
    is_automation_event_name(name) && (name.starts_with("pr.") || name.starts_with("issue."))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GithubItemFacts {
    pub author_association: Option<String>,
    pub labels: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct IssueMark {
    updated_at: Option<String>,
    labels: Vec<String>,
    last_comment_id: i64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PrMark {
    updated_at: Option<String>,
    merged: bool,
    failing: bool,
    head_sha: Option<String>,
    reviewers: Vec<String>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct GithubEventBaseline {
    since: String,
    issues: BTreeMap<i64, IssueMark>,
    prs: BTreeMap<i64, PrMark>,
}

#[derive(Debug, Clone, PartialEq)]
struct GithubChange {
    event: &'static str,
    number: i64,
    detail: Option<(&'static str, Value)>,
}

fn millis(raw: Option<&str>) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw?.trim())
        .ok()
        .map(|at| at.timestamp_millis())
}

fn at_or_after(raw: Option<&str>, since: &str) -> bool {
    millis(raw)
        .zip(millis(Some(since)))
        .is_some_and(|(at, base)| at >= base)
}

fn is_stale(incoming: Option<&str>, stored: Option<&str>) -> bool {
    millis(incoming)
        .zip(millis(stored))
        .is_some_and(|(new, old)| new < old)
}

fn strings(raw: Option<&Value>) -> Vec<String> {
    raw.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(ToString::to_string)
        .collect()
}

fn added(next: &[String], prev: &[String]) -> Vec<String> {
    next.iter()
        .filter(|item| !prev.contains(item))
        .cloned()
        .collect()
}

fn item_number(item: &Value) -> Option<i64> {
    item["number"].as_i64().filter(|&n| n > 0)
}

fn keep_newest<T>(map: &mut BTreeMap<i64, T>) {
    while map.len() > MAX_BASELINE_ITEMS {
        map.pop_first();
    }
}

fn diff_issue(
    prev: Option<&IssueMark>,
    issue: &Value,
    since: &str,
) -> (IssueMark, Vec<GithubChange>) {
    let updated_at = issue["updatedAt"].as_str();
    if let Some(prev) = prev
        && is_stale(updated_at, prev.updated_at.as_deref())
    {
        return (prev.clone(), Vec::new());
    }
    let comments = issue["recentComments"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let last_seen = prev.map_or(0, |mark| mark.last_comment_id);
    let next = IssueMark {
        updated_at: updated_at.map(ToString::to_string),
        labels: strings(issue.get("labels")),
        last_comment_id: comments
            .iter()
            .filter_map(|comment| comment["id"].as_i64())
            .fold(last_seen, i64::max),
    };
    let is_new = prev.is_none();
    let is_open = issue["state"].as_str() == Some("open");
    if is_new && !(is_open && at_or_after(issue["createdAt"].as_str(), since)) {
        return (next, Vec::new());
    }
    let number = issue["number"].as_i64().unwrap_or_default();
    let mut changes = Vec::new();
    if is_new {
        changes.push(GithubChange {
            event: ISSUE_OPENED,
            number,
            detail: None,
        });
    }
    let labels = added(&next.labels, prev.map_or(&[][..], |mark| &mark.labels));
    if !labels.is_empty() {
        changes.push(GithubChange {
            event: ISSUE_LABELED,
            number,
            detail: Some(("added", json!(labels))),
        });
    }
    let fresh: Vec<&Value> = comments
        .iter()
        .filter(|comment| comment["id"].as_i64().is_some_and(|id| id > last_seen))
        .collect();
    if !fresh.is_empty() {
        let newest = &fresh[fresh.len().saturating_sub(MAX_EVENT_COMMENTS)..];
        changes.push(GithubChange {
            event: ISSUE_COMMENTED,
            number,
            detail: Some(("comments", json!(newest))),
        });
    }
    (next, changes)
}

fn diff_pr(prev: Option<&PrMark>, pr: &Value, since: &str) -> (PrMark, Vec<GithubChange>) {
    let updated_at = pr["updatedAt"].as_str();
    if let Some(prev) = prev
        && is_stale(updated_at, prev.updated_at.as_deref())
    {
        return (prev.clone(), Vec::new());
    }
    let state = pr["state"].as_str().unwrap_or("open");
    let next = PrMark {
        updated_at: updated_at.map(ToString::to_string),
        merged: state == "merged",
        failing: pr["checks"]["state"].as_str() == Some("failure"),
        head_sha: pr["headSha"].as_str().map(ToString::to_string),
        reviewers: match pr.get("requestedReviewers") {
            Some(raw) => strings(Some(raw)),
            None => prev.map(|mark| mark.reviewers.clone()).unwrap_or_default(),
        },
    };
    let number = pr["number"].as_i64().unwrap_or_default();
    let mut changes = Vec::new();
    let known = prev.is_some();
    if next.merged
        && !prev.is_some_and(|mark| mark.merged)
        && (known || at_or_after(pr["mergedAt"].as_str(), since))
    {
        changes.push(GithubChange {
            event: PR_MERGED,
            number,
            detail: None,
        });
    }
    let is_open = matches!(state, "open" | "draft");
    if !is_open || !(known || at_or_after(pr["createdAt"].as_str(), since)) {
        return (next, changes);
    }
    if !known {
        changes.push(GithubChange {
            event: PR_OPENED,
            number,
            detail: None,
        });
    }
    if next.failing && !prev.is_some_and(|mark| mark.failing && mark.head_sha == next.head_sha) {
        changes.push(GithubChange {
            event: PR_CHECKS_FAILED,
            number,
            detail: None,
        });
    }
    let reviewers = added(
        &next.reviewers,
        prev.map_or(&[][..], |mark| &mark.reviewers),
    );
    if !reviewers.is_empty() {
        changes.push(GithubChange {
            event: PR_REVIEW_REQUESTED,
            number,
            detail: Some(("reviewers", json!(reviewers))),
        });
    }
    (next, changes)
}

fn diff_github(
    prev: Option<&GithubEventBaseline>,
    issues: &[Value],
    prs: &[Value],
    now: &str,
) -> (GithubEventBaseline, Vec<GithubChange>) {
    let mut next = prev.cloned().unwrap_or_else(|| GithubEventBaseline {
        since: now.to_string(),
        ..GithubEventBaseline::default()
    });
    let since = next.since.clone();
    let mut changes = Vec::new();
    for issue in issues {
        let Some(number) = item_number(issue) else {
            continue;
        };
        let (mark, found) = diff_issue(next.issues.get(&number), issue, &since);
        next.issues.insert(number, mark);
        changes.extend(found);
    }
    for pr in prs {
        let Some(number) = item_number(pr) else {
            continue;
        };
        let (mark, found) = diff_pr(next.prs.get(&number), pr, &since);
        next.prs.insert(number, mark);
        changes.extend(found);
    }
    keep_newest(&mut next.issues);
    keep_newest(&mut next.prs);
    if prev.is_none() {
        changes.clear();
    }
    (next, changes)
}

fn read_flag(conn: &Connection, key: &str) -> Result<Option<String>, DbError> {
    Ok(conn
        .query_row("SELECT value FROM desk_flags WHERE key = ?1", [key], |r| {
            r.get(0)
        })
        .optional()?)
}

fn baseline_key(project_id: &str) -> String {
    format!("{BASELINE_KEY_PREFIX}{project_id}")
}

fn read_baseline(
    conn: &Connection,
    project_id: &str,
) -> Result<Option<GithubEventBaseline>, DbError> {
    Ok(read_flag(conn, &baseline_key(project_id))?.and_then(|raw| serde_json::from_str(&raw).ok()))
}

pub(crate) fn emit_session_automation_event(
    conn: &Connection,
    session: &SessionRecord,
    event: &str,
    turn_id: Option<&str>,
) -> Result<(), DbError> {
    if matches!(
        classify_session_wire_role(&session.role),
        Some(SessionWireRole::Pm | SessionWireRole::Orchestrator)
    ) {
        return Ok(());
    }
    append_event_on_conn(
        conn,
        Some(&session.id),
        event,
        &json!({ "sessionId": session.id, "projectId": session.project_id, "turnId": turn_id }),
    )?;
    Ok(())
}

pub(crate) fn emit_session_settled_event(
    conn: &Connection,
    session: &SessionRecord,
    event: &str,
    turn_id: Option<&str>,
) -> Result<(), DbError> {
    if matches!(session.status.as_str(), "running" | "starting" | "queued") {
        return Ok(());
    }
    emit_session_automation_event(conn, session, event, turn_id)
}

impl DeskDb {
    pub fn pending_github_event_numbers(
        &self,
        project_id: &str,
        issues: &[Value],
        prs: &[Value],
    ) -> Result<Vec<i64>, DbError> {
        self.with_conn(|conn| {
            let prev = read_baseline(conn, project_id)?;
            let (_, changes) = diff_github(prev.as_ref(), issues, prs, &now_iso());
            let mut numbers: Vec<i64> = changes.iter().map(|change| change.number).collect();
            numbers.sort_unstable();
            numbers.dedup();
            Ok(numbers)
        })
    }

    pub fn record_github_automation_events(
        &self,
        project_id: &str,
        issues: &[Value],
        prs: &[Value],
        facts: &HashMap<i64, GithubItemFacts>,
    ) -> Result<usize, DbError> {
        let saved_issues = self.list_github_issues(project_id)?;
        let saved_prs = self.list_github_prs(project_id)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let prev = read_baseline(tx, project_id)?;
                let (next, changes) = diff_github(prev.as_ref(), issues, prs, &now_iso());
                for change in &changes {
                    let is_pr = change.event.starts_with("pr.");
                    let (key, rows) = if is_pr {
                        ("pr", &saved_prs)
                    } else {
                        ("issue", &saved_issues)
                    };
                    let mut row = rows
                        .iter()
                        .find(|row| row["number"].as_i64() == Some(change.number))
                        .cloned()
                        .unwrap_or_else(|| json!({ "number": change.number }));
                    let known = facts.get(&change.number);
                    if is_pr && let Some(known) = known {
                        row["labels"] = json!(known.labels);
                    }
                    let mut payload = json!({
                        "projectId": project_id,
                        "authorAssociation": known.and_then(|f| f.author_association.as_deref()),
                        key: row,
                    });
                    if let Some((name, value)) = &change.detail {
                        payload[*name] = value.clone();
                    }
                    append_event_on_conn(tx, None, change.event, &payload)?;
                }
                if prev.as_ref() != Some(&next) {
                    set_policy_flag_on_tx(
                        tx,
                        &baseline_key(project_id),
                        &serde_json::to_string(&next)?,
                        now_millis(),
                    )?;
                }
                Ok(changes.len())
            })
        })
    }

    pub fn clear_github_event_baseline(&self, project_id: &str) -> Result<(), DbError> {
        self.with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [baseline_key(project_id)],
            )?;
            Ok(())
        })
    }

    pub fn ensure_automation_event_cursor(&self) -> Result<(), DbError> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT OR IGNORE INTO desk_flags (key, value, updated_at)
                 SELECT ?1, CAST(COALESCE(MAX(seq), 0) AS TEXT), ?2 FROM events",
                params![CURSOR_KEY, now_millis()],
            )?;
            Ok(())
        })
    }

    pub fn take_automation_event(&self) -> Result<Option<EventRecord>, DbError> {
        let oldest = (Utc::now() - Duration::minutes(MAX_REPLAY_AGE_MINUTES)).timestamp_millis();
        let names = serde_json::to_string(&AUTOMATION_EVENT_NAMES)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut after: i64 = read_flag(tx, CURSOR_KEY)?
                    .and_then(|raw| raw.parse().ok())
                    .unwrap_or(0);
                loop {
                    let row: Option<(i64, Option<String>, String, String, String)> = tx
                        .query_row(
                            "SELECT seq, session_id, type, payload, ts FROM events
                             WHERE seq > ?1 AND type IN (SELECT value FROM json_each(?2))
                             ORDER BY seq ASC LIMIT 1",
                            params![after, names],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                        )
                        .optional()?;
                    let Some((seq, session_id, event_type, payload, ts)) = row else {
                        return Ok(None);
                    };
                    set_policy_flag_on_tx(tx, CURSOR_KEY, &seq.to_string(), now_millis())?;
                    after = seq;
                    if millis(Some(&ts)).is_none_or(|at| at < oldest) {
                        continue;
                    }
                    return Ok(Some(EventRecord {
                        seq,
                        session_id,
                        event_type,
                        payload: serde_json::from_str(&payload).unwrap_or_else(|_| json!({})),
                        ts,
                    }));
                }
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: &str = "2026-12-22T00:00:00Z";
    const LATER: &str = "2026-12-22T01:00:00Z";
    const OLD: &str = "2026-12-01T00:00:00Z";

    fn issue(number: i64, created_at: &str, updated_at: &str) -> Value {
        json!({
            "number": number, "state": "open", "labels": [], "recentComments": [],
            "createdAt": created_at, "updatedAt": updated_at,
        })
    }

    fn pr(number: i64, created_at: &str, updated_at: &str) -> Value {
        json!({
            "number": number, "state": "open", "headSha": "a", "checks": { "state": "success" },
            "requestedReviewers": [], "createdAt": created_at, "updatedAt": updated_at,
        })
    }

    fn names(changes: &[GithubChange]) -> Vec<(&'static str, i64)> {
        changes
            .iter()
            .map(|change| (change.event, change.number))
            .collect()
    }

    fn temp_db(label: &str) -> (std::path::PathBuf, DeskDb) {
        let dir = std::env::temp_dir().join(format!(
            "af-automation-events-{label}-{}",
            crate::write::new_uuid()
        ));
        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        (dir, db)
    }

    #[test]
    fn event_names_match_the_published_contract() {
        let source = include_str!("../../../../app/packages/contracts/src/entities/automation.ts");
        let body = source
            .split_once("export const AutomationEventName = z.enum([")
            .and_then(|(_, rest)| rest.split_once("]);"))
            .expect("contract event list")
            .0;
        let contract: Vec<&str> = body
            .split(',')
            .map(|entry| entry.trim().trim_matches('"'))
            .filter(|entry| !entry.is_empty())
            .collect();
        assert_eq!(contract, AUTOMATION_EVENT_NAMES);
    }

    #[test]
    fn old_names_map_to_contract_names_and_unknown_names_stay() {
        for name in AUTOMATION_EVENT_NAMES {
            assert_eq!(canonical_automation_event_name(name), name);
            assert_eq!(
                canonical_automation_event_name(&format!("github.{name}")),
                name
            );
        }
        assert_eq!(
            canonical_automation_event_name("github.push"),
            "github.push"
        );
    }

    #[test]
    fn first_sync_is_silent_and_old_items_never_count_as_new() {
        let (base, changes) = diff_github(
            None,
            &[issue(1, LATER, LATER)],
            &[pr(2, LATER, LATER)],
            START,
        );
        assert!(changes.is_empty());
        let issues = [
            issue(1, LATER, LATER),
            issue(3, OLD, LATER),
            issue(4, LATER, LATER),
        ];
        let prs = [pr(2, LATER, LATER), pr(5, OLD, LATER), pr(6, LATER, LATER)];
        let (next, changes) = diff_github(Some(&base), &issues, &prs, LATER);
        assert_eq!(names(&changes), [(ISSUE_OPENED, 4), (PR_OPENED, 6)]);
        let (_, changes) = diff_github(Some(&next), &issues, &prs, LATER);
        assert!(changes.is_empty());
    }

    #[test]
    fn a_stale_reply_neither_fires_nor_rewinds_the_baseline() {
        let mut labeled = issue(1, OLD, LATER);
        labeled["labels"] = json!(["bug"]);
        let (base, _) = diff_github(None, &[labeled.clone()], &[], START);
        let (next, changes) = diff_github(Some(&base), &[issue(1, OLD, OLD)], &[], LATER);
        assert!(changes.is_empty());
        let (_, changes) = diff_github(Some(&next), &[labeled], &[], LATER);
        assert!(changes.is_empty(), "the stale reply must not reset labels");
    }

    #[test]
    fn failing_checks_fire_once_for_each_pushed_commit() {
        let (base, _) = diff_github(None, &[], &[pr(1, OLD, OLD)], START);
        let mut broken = pr(1, OLD, LATER);
        broken["checks"] = json!({ "state": "failure" });
        let (next, changes) = diff_github(Some(&base), &[], &[broken.clone()], LATER);
        assert_eq!(names(&changes), [(PR_CHECKS_FAILED, 1)]);
        let (next, changes) = diff_github(Some(&next), &[], &[broken.clone()], LATER);
        assert!(changes.is_empty());
        broken["headSha"] = json!("b");
        let (_, changes) = diff_github(Some(&next), &[], &[broken], LATER);
        assert_eq!(names(&changes), [(PR_CHECKS_FAILED, 1)]);
    }

    #[test]
    fn a_stored_event_is_taken_once_and_an_expired_one_is_dropped() {
        let (dir, db) = temp_db("cursor");
        let push = |event: &str| {
            db.with_conn(|conn| append_event_on_conn(conn, None, event, &json!({})))
                .expect("event")
        };
        push(ISSUE_OPENED);
        db.ensure_automation_event_cursor().expect("cursor");
        assert!(db.take_automation_event().expect("take").is_none());
        let expired = push(PR_OPENED);
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE events SET ts = ?1 WHERE seq = ?2",
                params![OLD, expired],
            )?;
            Ok(())
        })
        .expect("age event");
        push("session.updated");
        let live = push(PR_MERGED);
        db.ensure_automation_event_cursor()
            .expect("a restart keeps the cursor");
        let taken = db.take_automation_event().expect("take").expect("event");
        assert_eq!((taken.seq, taken.event_type.as_str()), (live, PR_MERGED));
        assert!(db.take_automation_event().expect("take").is_none());
        drop(db);
        let _ = std::fs::remove_dir_all(dir);
    }
}
