use crate::DeskDb;
use crate::starter_issues::*;
use crate::test_support::migrations_dir;
use af_factory_core::{IssueRef, SpecApprovalRecord};
use af_factory_core::{ItemState, SpecApprovalState, StageData};
use chrono::Duration;
use chrono::{DateTime, Utc};
use rusqlite::params;
use serde_json::Value;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDbDir(PathBuf);

impl Drop for TempDbDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn open_test_db(label: &str) -> (DeskDb, TempDbDir) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-db-{label}-{}-{}-{nanos}",
        std::process::id(),
        TEST_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir).expect("create temp db dir");
    let db = DeskDb::open(&dir.join("test.db"), Some(&migrations_dir())).expect("open test db");
    (db, TempDbDir(dir))
}

fn seed_project(db: &DeskDb, id: &str, github: Option<Value>, archived_at: Option<&str>) {
    let now = "2026-12-13T03:00:00Z";
    let gh_str = github.map(|v| serde_json::to_string(&v).expect("github json"));
    db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, autonomy_mode, vision_path, kill_switch, pinned, sort_order, github, created_at, updated_at, archived_at)
                 VALUES (?1, 'github', ?2, ?2, '/tmp/demo', 1, 'assisted', 'VISION.md', 0, 0, 0, ?3, ?4, ?4, ?5)",
                params![id, id, gh_str, now, archived_at],
            )?;
            Ok(())
        })
        .expect("seed project");
}

fn seed_sync_state(
    db: &DeskDb,
    project_id: &str,
    last_sync_at: Option<&str>,
    last_error: Option<&str>,
) {
    db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO github_sync_state (project_id, last_sync_at, last_error, updated_at)
                 VALUES (?1, ?2, ?3, '2026-12-13T03:00:00Z')",
                params![project_id, last_sync_at, last_error],
            )?;
            Ok(())
        })
        .expect("seed sync state");
}

struct SeedIssue<'a> {
    project_id: &'a str,
    number: i64,
    title: &'a str,
    state: &'a str,
    url: &'a str,
    body: &'a str,
    synced_at: &'a str,
}

fn seed_issue(db: &DeskDb, issue: SeedIssue<'_>) {
    db.with_conn(|conn| {
            conn.execute(
                "INSERT OR REPLACE INTO github_issues (project_id, number, title, state, url, labels, author, body, comments, created_at, updated_at, closed_at, state_reason, synced_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, '[]', 'tester', ?6, 7, ?7, ?7, NULL, NULL, ?7)",
                params![
                    issue.project_id,
                    issue.number,
                    issue.title,
                    issue.state,
                    issue.url,
                    issue.body,
                    issue.synced_at
                ],
            )?;
            Ok(())
        })
        .expect("seed issue");
}

struct SeedSession<'a> {
    id: &'a str,
    project_id: &'a str,
    title: Option<&'a str>,
    status: &'a str,
    issue: Option<Value>,
    updated_at: &'a str,
    archived_at: Option<&'a str>,
    start_error: Option<&'a str>,
}

fn seed_session(db: &DeskDb, session: SeedSession<'_>) {
    let issue_str = session
        .issue
        .map(|v| serde_json::to_string(&v).expect("issue json"));
    db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, issue, created_at, updated_at, archived_at, start_error)
                 VALUES (?1, ?2, 'coding', '{\"kind\":\"human\"}', 'work', 'work', '{}', ?3, 'claude', 'supervised', 0, ?4, '/tmp/demo', ?5, ?6, ?6, ?7, ?8)",
                params![
                    session.id,
                    session.project_id,
                    session.title,
                    session.status,
                    issue_str,
                    session.updated_at,
                    session.archived_at,
                    session.start_error
                ],
            )?;
            Ok(())
        })
        .expect("seed session");
}

struct SeedInbox<'a> {
    id: &'a str,
    kind: &'a str,
    status: &'a str,
    project_id: &'a str,
    session_id: Option<&'a str>,
    item_id: Option<&'a str>,
    updated_at: &'a str,
}

fn seed_inbox(db: &DeskDb, inbox: SeedInbox<'_>) {
    db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, session_id, item_id, attempts, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'normal', 'normal', 'inbox title', ?4, ?5, ?6, 0, ?7, ?7)",
                params![
                    inbox.id,
                    inbox.kind,
                    inbox.status,
                    inbox.project_id,
                    inbox.session_id,
                    inbox.item_id,
                    inbox.updated_at
                ],
            )?;
            Ok(())
        })
        .expect("seed inbox");
}

fn seed_turn(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    status: &str,
    started_at: &str,
    completed_at: Option<&str>,
) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, 't-main', ?2)",
            params![session_id, started_at],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES (?1, ?2, 't-main', ?3, ?4, ?5)",
            params![session_id, turn_id, status, started_at, completed_at],
        )?;
        Ok(())
    })
    .expect("seed turn");
}

fn seed_factory_item(
    db: &DeskDb,
    id: &str,
    project_id: &str,
    work_key: &str,
    state: &ItemState,
    updated_at: &str,
) {
    let item_json = serde_json::to_string(state).expect("item json");
    let stage = state.stage().as_str().to_string();
    db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO factory_items (id, project_id, stage, work_key, item, rev, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?6)",
                params![id, project_id, stage, work_key, item_json, updated_at],
            )?;
            Ok(())
        })
        .expect("seed factory item");
}

#[test]
fn sanitize_plain_text_title_strips_controls_bidi_and_truncates_utf8() {
    let raw = "  \u{202E}<script>alert(1)</script>\n\t/deploy\x00 rm -rf  ";
    let clean = sanitize_plain_text_title(raw, 140);
    assert_eq!(clean, "<script>alert(1)</script> /deploy rm -rf");
    assert!(!clean.chars().any(char::is_control));

    let long = "한글제목 ".repeat(50);
    let truncated = sanitize_plain_text_title(&long, 20);
    assert!(truncated.chars().count() <= 20);
    assert!(truncated.ends_with('\u{2026}'));
}

#[test]
fn list_filters_cross_repo_unlinked_closed_stale_and_ranks_deterministically() {
    let (db, _dir) = open_test_db("starter-issues-rank");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:05:00Z";
    let older_sync = "2026-12-13T02:55:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "Example-Org", "repo": "Demo-App" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);

    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 10,
            title: "Linked open older",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/10",
            body: "SECRET BODY 10",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 11,
            title: "Failed turn issue",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/11",
            body: "SECRET BODY 11",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 12,
            title: "Approval needed\n<script>x</script>",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/12",
            body: "SECRET BODY 12",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 13,
            title: "Unlinked open issue",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/13",
            body: "SECRET BODY 13",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 14,
            title: "Closed linked issue",
            state: "closed",
            url: "https://github.com/example-org/demo-app/issues/14",
            body: "SECRET BODY 14",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 15,
            title: "Dropped from latest sync",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/15",
            body: "SECRET BODY 15",
            synced_at: older_sync,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 16,
            title: "Linked open tie-break lower",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/16",
            body: "SECRET BODY 16",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 17,
            title: "Same number other repo",
            state: "open",
            url: "https://github.com/example-org/demo-app/issues/17",
            body: "SECRET BODY 17",
            synced_at: synced,
        },
    );

    seed_session(
        &db,
        SeedSession {
            id: "s-10",
            project_id: "p1",
            title: Some("Session 10"),
            status: "idle",
            issue: Some(
                json!({ "number": 10, "url": "https://github.com/example-org/demo-app/issues/10" }),
            ),
            updated_at: "2026-12-13T03:04:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-11",
            project_id: "p1",
            title: Some("Session 11"),
            status: "idle",
            issue: Some(
                json!({ "number": 11, "url": "https://github.com/example-org/demo-app/issues/11" }),
            ),
            updated_at: "2026-12-13T03:01:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_turn(
        &db,
        "s-11",
        "turn-1",
        "failed",
        "2026-12-13T03:02:00Z",
        Some("2026-12-13T03:02:30Z"),
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-12-a",
            project_id: "p1",
            title: Some("Older 12"),
            status: "idle",
            issue: Some(
                json!({ "number": 12, "url": "https://github.com/example-org/demo-app/issues/12" }),
            ),
            updated_at: "2026-12-13T03:00:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-12-b",
            project_id: "p1",
            title: Some("Newer 12\x00"),
            status: "idle",
            issue: Some(
                json!({ "number": 12, "url": "https://github.com/example-org/demo-app/issues/12" }),
            ),
            updated_at: "2026-12-13T03:03:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_inbox(
        &db,
        SeedInbox {
            id: "inb-12",
            kind: "approval",
            status: "open",
            project_id: "p1",
            session_id: Some("s-12-a"),
            item_id: None,
            updated_at: "2026-12-13T03:03:30Z",
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-14",
            project_id: "p1",
            title: Some("Closed session"),
            status: "idle",
            issue: Some(
                json!({ "number": 14, "url": "https://github.com/example-org/demo-app/issues/14" }),
            ),
            updated_at: "2026-12-13T03:04:30Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-15",
            project_id: "p1",
            title: Some("Stale row session"),
            status: "idle",
            issue: Some(
                json!({ "number": 15, "url": "https://github.com/example-org/demo-app/issues/15" }),
            ),
            updated_at: "2026-12-13T03:04:40Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-16",
            project_id: "p1",
            title: Some("Session 16"),
            status: "idle",
            issue: Some(
                json!({ "number": 16, "url": "https://github.com/example-org/demo-app/issues/16" }),
            ),
            updated_at: "2026-12-13T03:01:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-17-other-repo",
            project_id: "p1",
            title: Some("Other repo link"),
            status: "idle",
            issue: Some(
                json!({ "number": 17, "url": "https://github.com/other-org/other-app/issues/17" }),
            ),
            updated_at: "2026-12-13T03:04:50Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-17-invalid-url",
            project_id: "p1",
            title: Some("Fallback invalid URL"),
            status: "idle",
            issue: Some(json!({ "number": 17, "url": "https://issue.invalid/p1/issues/17" })),
            updated_at: "2026-12-13T03:04:51Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-13-title-only",
            project_id: "p1",
            title: Some("fix #13 without explicit link"),
            status: "idle",
            issue: None,
            updated_at: "2026-12-13T03:04:55Z",
            archived_at: None,
            start_error: None,
        },
    );

    let res = db
        .list_starter_issues_at("p1", 10, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
        .expect("list starter issues");
    assert_eq!(res.status, StarterIssuesStatus::Ok);
    assert_eq!(res.repo.as_deref(), Some("Example-Org/Demo-App"));
    assert_eq!(res.synced_at.as_deref(), Some(synced));
    assert_eq!(res.items.len(), 3);

    assert_eq!(res.items[0].number, 12);
    assert_eq!(
        res.items[0].reason_kind,
        StarterIssueReasonKind::NeedsConfirmation
    );
    assert_eq!(res.items[0].linked_session_count, 2);
    assert_eq!(res.items[0].latest_session_id.as_deref(), Some("s-12-a"));
    assert_eq!(res.items[0].title, "Approval needed <script>x</script>");
    assert_eq!(res.items[0].state, "open");

    assert_eq!(res.items[1].number, 11);
    assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::FailedWork);
    assert_eq!(res.items[1].linked_session_count, 1);

    assert_eq!(res.items[2].number, 10);
    assert_eq!(res.items[2].reason_kind, StarterIssueReasonKind::LinkedOpen);

    let serialized = serde_json::to_string(&res).expect("serialize");
    assert!(!serialized.contains("SECRET BODY"));
    assert!(!serialized.contains("\"body\""));
    assert!(!serialized.contains("\"comments\""));

    let stale_now = now + Duration::seconds(901);
    let stale_res = db
        .list_starter_issues_at(
            "p1",
            3,
            stale_now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("stale list");
    assert_eq!(stale_res.status, StarterIssuesStatus::Stale);
    assert!(stale_res.items.is_empty());
}

#[test]
fn verified_factory_work_items_included_only_with_same_repo_and_active_stage() {
    let (db, _dir) = open_test_db("starter-issues-factory");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:08:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);
    for num in [20, 21, 22, 23] {
        seed_issue(
            &db,
            SeedIssue {
                project_id: "p1",
                number: num,
                title: &format!("Issue {num}"),
                state: "open",
                url: &format!("https://github.com/acme/desk/issues/{num}"),
                body: "BODY NEVER RETURNED",
                synced_at: synced,
            },
        );
    }

    let valid_state = ItemState {
        id: "fi-20".to_string(),
        issue: IssueRef {
            repo: "acme/desk".to_string(),
            number: 20,
            title: "Issue 20".to_string(),
            author: "dev".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        work_type: None,
        trust: None,
        last_request_id: None,
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        provider: None,
        spec_approval: Some(SpecApprovalRecord {
            state: SpecApprovalState::Pending,
            requested_at: None,
            decided_at: None,
            by: None,
            feedback: None,
            rounds: 1,
            sent_at: None,
        }),
        post_merge: None,
        data: StageData::Queued {
            request_id: "req-20".to_string(),
            resume_required: false,
        },
    };
    seed_factory_item(
        &db,
        "fi-20",
        "p1",
        "issue:acme/desk#20",
        &valid_state,
        "2026-12-13T03:07:00Z",
    );

    let wrong_repo_state = ItemState {
        id: "fi-21".to_string(),
        issue: IssueRef {
            repo: "other/repo".to_string(),
            number: 21,
            title: "Issue 21".to_string(),
            author: "dev".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        work_type: None,
        trust: None,
        last_request_id: None,
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        spec_approval: None,
        provider: None,
        post_merge: None,
        data: StageData::Queued {
            request_id: "req-21".to_string(),
            resume_required: false,
        },
    };
    seed_factory_item(
        &db,
        "fi-21",
        "p1",
        "issue:other/repo#21",
        &wrong_repo_state,
        "2026-12-13T03:07:30Z",
    );

    let candidate_only = ItemState::candidate(
        "fi-22",
        IssueRef {
            repo: "acme/desk".to_string(),
            number: 22,
            title: "Issue 22".to_string(),
            author: "dev".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
    );
    seed_factory_item(
        &db,
        "fi-22",
        "p1",
        "issue:acme/desk#22",
        &candidate_only,
        "2026-12-13T03:07:40Z",
    );

    let manual_item = ItemState {
        id: "fi-23".to_string(),
        issue: IssueRef {
            repo: "local".to_string(),
            number: 23,
            title: "Manual task".to_string(),
            author: "dev".to_string(),
            labels: Vec::new(),
            created_at: 100,
        },
        work_type: None,
        trust: None,
        last_request_id: None,
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        spec_approval: None,
        provider: None,
        post_merge: None,
        data: StageData::Queued {
            request_id: "req-23".to_string(),
            resume_required: false,
        },
    };
    seed_factory_item(
        &db,
        "fi-23",
        "p1",
        "manual-task-23",
        &manual_item,
        "2026-12-13T03:07:50Z",
    );

    let res = db
        .list_starter_issues_at("p1", 3, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
        .expect("list factory starter issues");
    assert_eq!(res.status, StarterIssuesStatus::Ok);
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].number, 20);
    assert_eq!(
        res.items[0].reason_kind,
        StarterIssueReasonKind::NeedsConfirmation
    );
    assert_eq!(res.items[0].link_source, StarterIssueLinkSource::WorkItem);
    assert_eq!(res.items[0].linked_session_count, 0);
    assert!(res.items[0].latest_session_id.is_none());
}

#[test]
fn revalidation_detects_closed_repo_mismatch_unlinked_and_sync_failed() {
    let (db, _dir) = open_test_db("starter-issues-revalidate");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:09:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 42,
            title: "Login white screen",
            state: "open",
            url: "https://github.com/acme/desk/issues/42",
            body: "PRIVATE BODY",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 43,
            title: "Unlinked open",
            state: "open",
            url: "https://github.com/acme/desk/issues/43",
            body: "PRIVATE BODY 43",
            synced_at: synced,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-42",
            project_id: "p1",
            title: Some("Fix login"),
            status: "idle",
            issue: Some(json!({ "number": 42, "url": "https://github.com/acme/desk/issues/42" })),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );

    let ok = db
        .revalidate_starter_issue_at(
            "p1",
            42,
            Some("ACME/DESK"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate ok");
    assert!(ok.valid);
    assert_eq!(ok.status, StarterIssueRevalidationStatus::Ok);
    assert_eq!(ok.item.as_ref().map(|i| i.number), Some(42));

    let mismatch = db
        .revalidate_starter_issue_at(
            "p1",
            42,
            Some("other/desk"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate mismatch");
    assert!(!mismatch.valid);
    assert_eq!(
        mismatch.status,
        StarterIssueRevalidationStatus::RepoMismatch
    );
    assert!(mismatch.item.is_none());

    let unlinked_issue = db
        .revalidate_starter_issue_at(
            "p1",
            43,
            Some("acme/desk"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate not linked");
    assert!(!unlinked_issue.valid);
    assert_eq!(
        unlinked_issue.status,
        StarterIssueRevalidationStatus::NotLinked
    );

    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 42,
            title: "Login white screen",
            state: "closed",
            url: "https://github.com/acme/desk/issues/42",
            body: "PRIVATE BODY",
            synced_at: synced,
        },
    );
    let closed = db
        .revalidate_starter_issue_at(
            "p1",
            42,
            Some("acme/desk"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate closed");
    assert!(!closed.valid);
    assert_eq!(closed.status, StarterIssueRevalidationStatus::Closed);

    seed_sync_state(&db, "p1", Some(synced), Some("offline"));
    let failed = db
        .revalidate_starter_issue_at(
            "p1",
            42,
            Some("acme/desk"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate sync failed");
    assert!(!failed.valid);
    assert_eq!(failed.status, StarterIssueRevalidationStatus::SyncFailed);

    db.disconnect_project_github("p1").expect("disconnect");
    let disconnected = db
        .revalidate_starter_issue_at(
            "p1",
            42,
            None,
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("revalidate unlinked");
    assert!(!disconnected.valid);
    assert_eq!(
        disconnected.status,
        StarterIssueRevalidationStatus::Unlinked
    );
    assert!(disconnected.repo.is_none());
}

#[test]
fn in_memory_af_failure_signals_promote_matching_session_and_factory_item() {
    let (db, _dir) = open_test_db("starter-issues-af-signals");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:09:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 51,
            title: "AF run linked session",
            state: "open",
            url: "https://github.com/acme/desk/issues/51",
            body: "SECRET 51",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 52,
            title: "Plain linked session",
            state: "open",
            url: "https://github.com/acme/desk/issues/52",
            body: "SECRET 52",
            synced_at: synced,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-51",
            project_id: "p1",
            title: Some("AF Session 51"),
            status: "idle",
            issue: Some(json!({ "number": 51, "url": "https://github.com/acme/desk/issues/51" })),
            updated_at: "2026-12-13T03:01:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET af_run = 'run-51' WHERE id = 's-51'",
            [],
        )?;
        Ok(())
    })
    .expect("set af_run");
    seed_session(
        &db,
        SeedSession {
            id: "s-52",
            project_id: "p1",
            title: Some("Plain Session 52"),
            status: "idle",
            issue: Some(json!({ "number": 52, "url": "https://github.com/acme/desk/issues/52" })),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );

    let af_signals = vec![StarterAfFailureSignal {
        run: Some("run-51".to_string()),
        card_key: Some("issue:acme/desk#51".to_string()),
        request_id: None,
        updated_at: "2026-12-13T03:09:30Z".to_string(),
    }];
    let res = db
        .list_starter_issues_at(
            "p1",
            3,
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &af_signals,
        )
        .expect("list with af signals");
    assert_eq!(res.items.len(), 2);
    assert_eq!(res.items[0].number, 51);
    assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);
    assert_eq!(res.items[0].last_activity_at, "2026-12-13T03:09:30Z");
    assert_eq!(res.items[1].number, 52);
    assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::LinkedOpen);
}

#[test]
fn latest_turn_query_scales_with_1200_multithread_turns_and_filters_accurately() {
    let (db, _dir) = open_test_db("starter-issues-1200-turns");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:09:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_project(
        &db,
        "p2",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 60,
            title: "Long conversation recovered",
            state: "open",
            url: "https://github.com/acme/desk/issues/60",
            body: "SECRET 60",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 61,
            title: "Tied timestamp latest failed",
            state: "open",
            url: "https://github.com/acme/desk/issues/61",
            body: "SECRET 61",
            synced_at: synced,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-big",
            project_id: "p1",
            title: Some("Big linked session"),
            status: "idle",
            issue: Some(json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" })),
            updated_at: "2026-12-13T03:05:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-tied-fail",
            project_id: "p1",
            title: Some("Tied fail session"),
            status: "idle",
            issue: Some(json!({ "number": 61, "url": "https://github.com/acme/desk/issues/61" })),
            updated_at: "2026-12-13T03:04:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-archived",
            project_id: "p1",
            title: Some("Archived session"),
            status: "idle",
            issue: Some(json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" })),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: Some("2026-12-13T03:08:30Z"),
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-other-proj",
            project_id: "p2",
            title: Some("Other project"),
            status: "idle",
            issue: Some(json!({ "number": 60, "url": "https://github.com/acme/desk/issues/60" })),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-empty-issue",
            project_id: "p1",
            title: Some("Blank issue"),
            status: "idle",
            issue: None,
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );

    db.with_conn(|conn| {
            conn.execute("UPDATE sessions SET issue = '   ' WHERE id = 's-empty-issue'", [])?;
            for tid in ["t-1", "t-2", "t-3"] {
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES ('s-big', ?1, '2026-12-13T00:00:00Z')",
                    params![tid],
                )?;
            }
            conn.execute_batch("BEGIN")?;
            let threads = ["t-1", "t-2", "t-3"];
            for idx in 0..1_200usize {
                let ts = (DateTime::parse_from_rfc3339("2026-12-13T00:00:00Z")
                    .unwrap()
                    .with_timezone(&Utc)
                    + Duration::seconds(idx as i64))
                .to_rfc3339();
                let status = if idx % 10 == 0 { "failed" } else { "completed" };
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                     VALUES ('s-big', ?1, ?2, ?3, ?4, ?4)",
                    params![format!("turn-{idx}"), threads[idx % threads.len()], status, ts],
                )?;
            }
            let tie_ts = "2026-12-13T03:07:00Z";
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-big', 'turn-tie-a', 't-2', 'failed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-big', 'turn-tie-b', 't-3', 'completed', ?1, ?1)",
                params![tie_ts],
            )?;

            for (sid, status) in [
                ("s-archived", "failed"),
                ("s-other-proj", "failed"),
                ("s-empty-issue", "failed"),
            ] {
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES (?1, 't-main', ?2)",
                    params![sid, tie_ts],
                )?;
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                     VALUES (?1, 'turn-x', 't-main', ?2, ?3, ?3)",
                    params![sid, status, tie_ts],
                )?;
            }
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-tied-fail', 't-a', ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES ('s-tied-fail', 't-b', ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-tied-fail', 'tf-1', 't-a', 'completed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
                 VALUES ('s-tied-fail', 'tf-2', 't-b', 'failed', ?1, ?1)",
                params![tie_ts],
            )?;
            conn.execute_batch("COMMIT")?;

            let latest = load_latest_turn_by_linked_session_for_test(conn, "p1")?;
            assert_eq!(latest.len(), 2);
            assert_eq!(latest.get("s-big").map(|v| v.0.as_str()), Some("completed"));
            assert_eq!(latest.get("s-tied-fail").map(|v| v.0.as_str()), Some("failed"));
            assert!(!latest.contains_key("s-archived"));
            assert!(!latest.contains_key("s-other-proj"));
            assert!(!latest.contains_key("s-empty-issue"));
            Ok(())
        })
        .expect("verify latest turn query");

    let res = db
        .list_starter_issues_at("p1", 3, now, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC, &[])
        .expect("list 1200-turn project");
    assert_eq!(res.items.len(), 2);
    assert_eq!(res.items[0].number, 61);
    assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);
    assert_eq!(res.items[1].number, 60);
    assert_eq!(res.items[1].reason_kind, StarterIssueReasonKind::LinkedOpen);
}

#[test]
fn cross_host_same_slug_url_is_rejected_and_case_insensitive_card_key_matches() {
    let (db, _dir) = open_test_db("starter-issues-host-cardkey");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:09:00Z";

    seed_project(
        &db,
        "p1",
        Some(json!({ "owner": "acme", "repo": "desk" })),
        None,
    );
    seed_sync_state(&db, "p1", Some(synced), None);
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 70,
            title: "Wrong host session only",
            state: "open",
            url: "https://github.com/acme/desk/issues/70",
            body: "SECRET 70",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p1",
            number: 71,
            title: "Same host uppercase URL",
            state: "open",
            url: "https://github.com/acme/desk/issues/71",
            body: "SECRET 71",
            synced_at: synced,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-70-evil-host",
            project_id: "p1",
            title: Some("Other host same slug"),
            status: "idle",
            issue: Some(
                json!({ "number": 70, "url": "https://evil-git.example/acme/desk/issues/70" }),
            ),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-71-good-host",
            project_id: "p1",
            title: Some("Valid host"),
            status: "idle",
            issue: Some(json!({ "number": 71, "url": "https://GITHUB.COM/acme/desk/issues/71" })),
            updated_at: "2026-12-13T03:07:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET work_key = 'issue:acme/desk#71' WHERE id = 's-71-good-host'",
            [],
        )?;
        Ok(())
    })
    .expect("set work_key");

    let af_signals = vec![StarterAfFailureSignal {
        run: None,
        card_key: Some("ISSUE:ACME/DESK#71".to_string()),
        request_id: None,
        updated_at: "2026-12-13T03:09:30Z".to_string(),
    }];
    let res = db
        .list_starter_issues_at(
            "p1",
            3,
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &af_signals,
        )
        .expect("list host filtered");
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].number, 71);
    assert_eq!(res.items[0].reason_kind, StarterIssueReasonKind::FailedWork);

    let reval_wrong_host = db
        .revalidate_starter_issue_at(
            "p1",
            70,
            Some("acme/desk"),
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &af_signals,
        )
        .expect("revalidate wrong host");
    assert!(!reval_wrong_host.valid);
    assert_eq!(
        reval_wrong_host.status,
        StarterIssueRevalidationStatus::NotLinked
    );
}

#[test]
fn issue_url_and_host_parser_enforce_scheme_port_ipv6_and_fallback_keys() {
    let upper =
        parse_issue_url_for_test("HTTPS://github.com/acme/desk/issues/80").expect("uppercase");
    assert_eq!(upper.0, "github.com");
    assert_eq!(upper.1, "acme/desk");
    assert_eq!(upper.2, 80);

    let default_port = parse_issue_url_for_test("https://github.com:443/acme/desk/issues/80")
        .expect("default port");
    assert_eq!(default_port.0, "github.com");

    let custom_port = parse_issue_url_for_test("https://github.com:8443/acme/desk/issues/80")
        .expect("custom port");
    assert_eq!(custom_port.0, "github.com:8443");
    assert_ne!(custom_port.0, upper.0);

    assert!(parse_issue_url_for_test("https://github.com:notaport/acme/desk/issues/80").is_none());
    assert!(parse_issue_url_for_test("https://github.com:0/acme/desk/issues/80").is_none());
    assert!(parse_issue_url_for_test("https://github.com:1:2/acme/desk/issues/80").is_none());
    assert!(parse_issue_url_for_test("http://[::1]/acme/desk/issues/80").is_none());
    assert!(parse_issue_url_for_test("http://[::1]:8080/acme/desk/issues/80").is_none());
    assert!(parse_issue_url_for_test("ssh://git@github.com/acme/desk/issues/80").is_none());
    assert!(parse_valid_host_for_test("ssh://git@github.com/acme/desk").is_none());
    assert!(parse_valid_host_for_test("javascript:alert(1)").is_none());
    assert!(parse_valid_host_for_test("http://[::1]:8080").is_none());
    assert_eq!(
        parse_valid_host_for_test("HTTPS://github.com:443/acme/desk").as_deref(),
        Some("github.com")
    );
    assert_eq!(
        parse_valid_host_for_test("https://github.com:8443/acme/desk").as_deref(),
        Some("github.com:8443")
    );

    let (db, _dir) = open_test_db("starter-issues-port-fallback");
    let now = DateTime::parse_from_rfc3339("2026-12-13T03:10:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let synced = "2026-12-13T03:09:00Z";
    seed_project(
        &db,
        "p-port",
        Some(json!({
            "owner": "acme",
            "repo": "desk",
            "host": "",
            "url": "https://github.com/acme/desk"
        })),
        None,
    );
    seed_sync_state(&db, "p-port", Some(synced), None);
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p-port",
            number: 81,
            title: "Port mismatch test",
            state: "open",
            url: "https://github.com/acme/desk/issues/81",
            body: "SECRET 81",
            synced_at: synced,
        },
    );
    seed_issue(
        &db,
        SeedIssue {
            project_id: "p-port",
            number: 82,
            title: "Uppercase scheme match",
            state: "open",
            url: "https://github.com/acme/desk/issues/82",
            body: "SECRET 82",
            synced_at: synced,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-81-custom-port",
            project_id: "p-port",
            title: Some("Wrong port"),
            status: "idle",
            issue: Some(
                json!({ "number": 81, "url": "https://github.com:8443/acme/desk/issues/81" }),
            ),
            updated_at: "2026-12-13T03:08:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    seed_session(
        &db,
        SeedSession {
            id: "s-82-upper-scheme",
            project_id: "p-port",
            title: Some("Upper scheme"),
            status: "idle",
            issue: Some(
                json!({ "number": 82, "url": "HTTPS://github.com:443/acme/desk/issues/82" }),
            ),
            updated_at: "2026-12-13T03:07:00Z",
            archived_at: None,
            start_error: None,
        },
    );
    let res = db
        .list_starter_issues_at(
            "p-port",
            3,
            now,
            DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
            &[],
        )
        .expect("list port filtered");
    assert_eq!(res.items.len(), 1);
    assert_eq!(res.items[0].number, 82);
}
