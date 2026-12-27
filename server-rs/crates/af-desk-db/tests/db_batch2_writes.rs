#![forbid(unsafe_code)]

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::personal_safety::PersonalViolation;
use af_desk_db::rusqlite::Connection;
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_desk_db::{ConfirmChannelPairingInput, CreateChannelPairingRequestInput, DbError, DeskDb};
use serde_json::json;

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-w-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn project_slugs_fit_the_wire_contract_without_rewriting_legacy_paths() {
    let dir = temp_dir("project-slugs");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");
    let create = |path: &str, name: &str| {
        let (project, created) = db
            .create_project(&json!({"name": name, "path": dir.join(path)}))
            .expect("create project");
        assert!(created);
        assert_eq!(project.name, name);
        project
    };
    let prefix = "a".repeat(40);
    let first = create("first", &prefix);
    assert_eq!(first.slug, prefix);
    assert_eq!(
        create("second", &format!("{prefix}b")).slug,
        format!("{}-1", "a".repeat(38))
    );
    assert_eq!(create("korean", "자료집 교정").slug, "project");
    assert_eq!(create("more", "회의록").slug, "project-1");
    assert_eq!(
        create("separator", &format!("{} abc", "b".repeat(39))).slug,
        "b".repeat(39)
    );

    let legacy = "longprojectname".repeat(4);
    let old = create("old", "기존 프로젝트");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET slug = ?1 WHERE id = ?2",
            [&legacy, &old.id],
        )?;
        let mut insert = conn.prepare(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES (?1, 'local', ?1, ?2, ?1, '2026-01-01', '2026-01-01')",
        )?;
        for index in 2..500 {
            let suffix = format!("-{index}");
            insert.execute([
                format!("reserved-{index}"),
                format!("{}{suffix}", &prefix[..40 - suffix.len()]),
            ])?;
        }
        Ok(())
    })
    .expect("seed legacy and duplicate projects");
    let fallback = create("fallback", &format!("{prefix}c"));
    assert_eq!(fallback.slug.len(), 40);
    assert!(fallback.slug.starts_with(&format!("{}-", "a".repeat(31))));
    assert!(fallback.slug[32..].bytes().all(|b| b.is_ascii_hexdigit()));

    let stored = db.get_project(&old.id).expect("old project");
    let serialized = json!(stored);
    let alias = serialized["slug"].as_str().expect("wire slug");
    assert!(alias.len() <= 40 && alias.starts_with("p--"));
    assert!(
        alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    );
    assert_eq!(serialized["name"], old.name);
    assert_eq!(serialized["path"], old.path);
    assert_eq!(serialized["id"], old.id);
    for key in [&legacy[..], alias] {
        let matches = db
            .find_active_projects_by_name(key)
            .expect("resolve project");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].id, old.id);
        assert!(matches[0].matches_slug(key));
    }
    assert_eq!(db.get_project(&old.id).expect("unchanged").slug, legacy);
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn project_slugs_round_trip_only_their_own_raw_and_wire_addresses() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open");
    let korean = "한".repeat(20);
    let boundary = "9".repeat(40);
    let slugs = [
        ("digit", "0", true),
        ("hyphens", "a--z-", true),
        ("boundary", boundary.as_str(), true),
        ("empty", "", false),
        ("leading", "-bad", false),
        ("uppercase", "AbC", false),
        ("underscore", "a_b", false),
        ("short", "한글", false),
        ("multibyte", korean.as_str(), false),
        ("nul", "nul\0tail", false),
    ];
    db.with_conn(|conn| {
        let mut insert = conn.prepare(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES (?1, 'local', ?1, ?2, ?1, '2026-01-01', '2026-01-01')",
        )?;
        for (id, slug, _) in slugs {
            insert.execute([id, slug])?;
        }
        Ok(())
    })
    .expect("seed slugs");
    for (id, slug, valid) in slugs {
        let stored = db.get_project(id).expect("project");
        let project = json!(stored);
        let wire = project["slug"].as_str().expect("wire slug");
        if valid {
            assert_eq!(wire, slug);
        } else {
            let hash = wire.strip_prefix("p--").expect("legacy alias");
            assert_eq!(hash.len(), 37);
            assert!(
                hash.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            );
            assert!(!stored.matches_slug(&wire.to_ascii_uppercase()));
        }
        assert!(stored.matches_slug(slug));
        assert!(stored.matches_slug(wire));
        for key in [slug, wire] {
            let hits = db.find_active_projects_by_name(key).expect("lookup");
            if key.is_empty() {
                assert!(hits.is_empty());
            } else {
                assert_eq!(hits.len(), 1, "{id}");
                assert_eq!(hits[0].id, id);
                assert_eq!(hits[0].slug, slug);
            }
        }
    }
}

#[test]
fn normalized_literal_slug_does_not_hide_another_projects_alias() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('old', 'local', 'Original', '비정상', '/old', '2026-01-01', '2026-01-01')",
            [],
        )?;
        Ok(())
    })
    .expect("legacy project");
    let wire = json!(db.get_project("old").expect("old"));
    let alias = wire["slug"].as_str().expect("alias");
    let literal = format!(" {} ", alias.to_ascii_uppercase());
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('literal', 'local', 'Literal', ?1, '/literal', '2026-01-01', '2026-01-01')",
            [&literal],
        )?;
        Ok(())
    })
    .expect("literal project");
    let hits = db.find_active_projects_by_name(&literal).expect("lookup");
    let ids: Vec<_> = hits.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(ids, ["literal", "old"]);
    assert!(!hits[0].matches_slug(alias));
    assert!(hits[1].matches_slug(alias));
}

#[test]
fn writes_projects_settings_accounts_mcp_automations_github_and_qa_transactionally() {
    let dir = temp_dir("batch2");
    let data_dir = dir.join("data");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");

    let proj_path = dir.join("repo1");
    fs::create_dir_all(proj_path.join(".git")).expect("mkdir .git");
    let (p, created) = db
        .create_project(&json!({ "path": proj_path.display().to_string(), "name": "Repo One" }))
        .expect("create_project");
    assert!(created);
    assert_eq!(p.slug, "repo-one");
    assert!(p.is_git_repo);

    let updated = db
        .update_project(
            &p.id,
            &json!({ "pinned": true, "defaultProvider": "codex" }),
        )
        .expect("update_project");
    assert!(updated.pinned);
    assert_eq!(updated.default_provider.as_deref(), Some("codex"));

    let patched_settings = db
        .patch_settings_json(&data_dir, &json!({ "theme": "light", "locale": "en" }))
        .expect("patch settings");
    assert_eq!(patched_settings["theme"], "light");

    let acc = db
        .create_provider_account(&json!({
            "providerKind": "claude",
            "label": "Personal",
            "authMode": "api_key",
            "profileIsolation": "isolated_dir"
        }))
        .expect("create provider account");
    let aid = acc["id"].as_str().expect("id");
    assert!(
        acc["vaultSecretRef"]
            .as_str()
            .expect("vault")
            .starts_with("vault:")
    );
    db.update_provider_account(aid, &json!({ "enabled": false }))
        .expect("update account");
    db.reorder_provider_accounts(&[aid.to_string()])
        .expect("reorder accounts");

    let mcp = db
        .upsert_mcp_install(&json!({
            "catalogId": "fs",
            "name": "filesystem",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "stdio",
            "riskTier": "read_only"
        }))
        .expect("upsert mcp")
        .install;
    let iid = mcp["installId"].as_str().expect("installId");
    db.update_mcp_install(iid, &json!({ "enabled": false }))
        .expect("update mcp");

    let auto = db
        .create_automation(&json!({
            "name": "Daily Audit",
            "trigger": { "kind": "cron", "expr": "0 9 * * *" },
            "action": { "kind": "prompt", "text": "audit" }
        }))
        .expect("create automation");
    db.set_automation_schedule_flag(&auto.id, &p.id, Some(true), Some(true), false)
        .expect("schedule flag");
    let run = db
        .create_automation_run(&auto.id, Some(&p.id))
        .expect("create run");
    let cancelled = db.cancel_automation_run(&run.id).expect("cancel run");
    assert_eq!(cancelled.status, "cancelled");

    let issue = db
        .upsert_github_issue(
            &p.id,
            &json!({
                "number": 1,
                "title": "Fix bug",
                "url": "https://github.com/acme/demo/issues/1",
                "labels": ["bug"]
            }),
        )
        .expect("upsert issue");
    assert_eq!(issue["number"], 1);
    assert!(
        db.upsert_github_issue(&p.id, &json!({ "title": "Missing number" }))
            .is_err()
    );
    assert!(
        db.upsert_github_issue(
            &p.id,
            &json!({
                "number": 2,
                "title": "Fake local url",
                "url": "https://github.com/local/issues/2"
            })
        )
        .is_err()
    );

    let qa = db
        .create_qa_request(&json!({
            "projectId": p.id,
            "afRun": "run-qa",
            "cardKey": "c1",
            "commitSha": "abc1234",
            "requiredPlatforms": ["android", "ios"]
        }))
        .expect("create qa");
    let qid = qa["requestId"].as_str().expect("qid");
    let approved = db
        .approve_qa_request(qid, "tester", None)
        .expect("approve qa");
    assert_eq!(approved["state"], "approved");
    assert_eq!(approved["attempts"].as_array().expect("attempts").len(), 2);

    assert!(db.head_seq().expect("head_seq") >= 4);

    db.delete_provider_account(aid).expect("delete account");
    db.delete_mcp_install(iid).expect("delete mcp");
    db.delete_automation(&auto.id).expect("delete automation");
    db.archive_project(&p.id).expect("archive project");

    db.close().expect("close");
    let _ = fs::remove_dir_all(&dir);
}

const SEEDED_FINISHED_AT: &str = "2020-01-01T00:00:00+00:00";

struct TxProbeDb {
    root: PathBuf,
    db: DeskDb,
}

impl Drop for TxProbeDb {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl TxProbeDb {
    fn open() -> Self {
        let root = std::env::temp_dir().join(format!("af-desk-db-write-tx-{}", new_uuid()));
        fs::create_dir_all(&root).expect("create temp dir");
        let db = DeskDb::open(&root.join("agentflow.db"), Some(&migrations_dir())).expect("open");
        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TABLE tx_parent (id INTEGER PRIMARY KEY);
                 CREATE TABLE tx_child (
                     parent_id INTEGER REFERENCES tx_parent(id) DEFERRABLE INITIALLY DEFERRED
                 );",
            )?;
            Ok(())
        })
        .expect("create probe tables");
        Self { root, db }
    }

    fn second(&self) -> Connection {
        Connection::open(self.root.join("agentflow.db")).expect("open second connection")
    }

    fn run_batch(&self, sql: &str) {
        self.db
            .with_conn(|conn| {
                conn.execute_batch(sql)?;
                Ok(())
            })
            .expect("run batch");
    }

    fn pending_pairing_id(&self, code_hash: &str) -> String {
        self.db
            .create_channel_pairing_request(&CreateChannelPairingRequestInput {
                provider: "telegram".to_string(),
                sender_id: "tg_write_tx".to_string(),
                display_name: "Ops".to_string(),
                requested_scopes: vec!["board:read".to_string()],
                allowed_projects: None,
                confirmation_code_hash: code_hash.to_string(),
                ttl_ms: None,
            })
            .expect("create pending pairing")
            .pairing_id
    }
}

fn confirm_pairing_input(pairing_id: &str, code_hash: &str) -> ConfirmChannelPairingInput {
    ConfirmChannelPairingInput {
        pairing_id: pairing_id.to_string(),
        candidate_code_hash: code_hash.to_string(),
        granted_scopes: None,
        granted_projects: None,
        is_owner: false,
        token_hash: sha256_lower_hex(b"pairing-token"),
        ttl_ms: None,
    }
}

fn probe_count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count rows")
}

fn assert_commit_failure(error: &DbError) {
    assert!(
        error.to_string().contains("FOREIGN KEY constraint failed"),
        "{error}"
    );
}

#[test]
fn write_tx_and_pairing_commit_failures_rollback_and_keep_connection_usable() {
    let direct = TxProbeDb::open();
    let error = direct
        .db
        .with_write_tx(|conn| {
            conn.execute("INSERT INTO tx_child (parent_id) VALUES (1)", [])?;
            Ok(())
        })
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&error);
    direct
        .db
        .with_write_tx(|conn| {
            conn.execute("INSERT INTO tx_parent (id) VALUES (2)", [])?;
            Ok(())
        })
        .expect("next write");
    let direct_second = direct.second();
    assert_eq!(probe_count(&direct_second, "tx_parent"), 1);
    assert_eq!(probe_count(&direct_second, "tx_child"), 0);

    let confirm_fx = TxProbeDb::open();
    let code_hash = sha256_lower_hex(b"ABCD2345");
    let pairing_id = confirm_fx.pending_pairing_id(&code_hash);
    confirm_fx.run_batch(
        "CREATE TRIGGER fail_confirm_commit AFTER INSERT ON channel_pairings
         BEGIN INSERT INTO tx_child (parent_id) VALUES (1); END;",
    );
    let confirm_err = confirm_fx
        .db
        .confirm_channel_pairing(&confirm_pairing_input(&pairing_id, &code_hash))
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&confirm_err);
    confirm_fx
        .db
        .with_write_tx(|conn| {
            conn.execute_batch("DROP TRIGGER fail_confirm_commit;")?;
            Ok(())
        })
        .expect("next write after confirm commit failure");
    confirm_fx
        .db
        .confirm_channel_pairing(&confirm_pairing_input(&pairing_id, &code_hash))
        .expect("confirm after the failed commit");
    assert_eq!(probe_count(&confirm_fx.second(), "channel_pairings"), 1);

    let wrong_fx = TxProbeDb::open();
    let wrong_hash = sha256_lower_hex(b"WRONG999");
    let wrong_pairing_id = wrong_fx.pending_pairing_id(&code_hash);
    wrong_fx.run_batch(
        "CREATE TRIGGER fail_attempt_commit
         AFTER UPDATE OF failed_attempts ON channel_pairing_requests
         BEGIN INSERT INTO tx_child (parent_id) VALUES (1); END;",
    );
    let attempt_err = wrong_fx
        .db
        .confirm_channel_pairing(&confirm_pairing_input(&wrong_pairing_id, &wrong_hash))
        .expect_err("deferred foreign key must fail the commit");
    assert_commit_failure(&attempt_err);
    wrong_fx
        .db
        .with_write_tx(|conn| {
            conn.execute_batch("DROP TRIGGER fail_attempt_commit;")?;
            Ok(())
        })
        .expect("next write after wrong-code commit failure");
    let rejected = wrong_fx
        .db
        .confirm_channel_pairing(&confirm_pairing_input(&wrong_pairing_id, &wrong_hash))
        .expect_err("wrong code");
    assert!(
        matches!(
            rejected,
            DbError::InvalidInput {
                code: "invalid_confirmation_code",
                ..
            }
        ),
        "{rejected}"
    );
    let attempts: i64 = wrong_fx
        .second()
        .query_row(
            "SELECT failed_attempts FROM channel_pairing_requests WHERE pairing_id = ?1",
            [&wrong_pairing_id],
            |row| row.get(0),
        )
        .expect("read failed attempts");
    assert_eq!(attempts, 1);
}

#[test]
fn panic_in_write_tx_rolls_back_propagates_and_allows_safety_stop() {
    let fx = TxProbeDb::open();
    let broken = catch_unwind(AssertUnwindSafe(|| {
        fx.db.with_write_tx::<()>(|conn| {
            conn.execute("INSERT INTO tx_parent (id) VALUES (1)", [])?;
            panic!("interrupted write")
        })
    }));
    assert!(broken.is_err());
    let second = fx.second();
    second
        .busy_timeout(Duration::ZERO)
        .expect("set busy timeout");
    second
        .execute_batch("BEGIN IMMEDIATE; ROLLBACK;")
        .expect("write lock is released");
    assert_eq!(probe_count(&second, "tx_parent"), 0);
    assert!(matches!(
        fx.db.personal_safety_stops(),
        Err(DbError::Poisoned)
    ));
    fx.db
        .record_personal_safety_stop("deploy-write-tx", PersonalViolation::DuplicateExecution)
        .expect("safety stop after poisoned write_tx");
    assert_eq!(probe_count(&second, "personal_assist_safety_stops"), 1);
}

fn automation_run_events(db: &DeskDb, run_id: &str) -> Vec<String> {
    db.list_events_after(0, 2000)
        .expect("list events")
        .into_iter()
        .filter(|event| event.payload["runId"] == run_id)
        .map(|event| event.event_type)
        .collect()
}

#[test]
fn late_cancel_preserves_finished_automation_runs_while_cancelling_open_runs() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let automation = db
        .create_automation(&json!({
            "name": "Daily Audit",
            "trigger": { "kind": "cron", "expr": "0 9 * * *" },
            "action": { "kind": "prompt", "text": "audit" }
        }))
        .expect("create automation");

    for finished in ["completed", "failed", "cancelled"] {
        let run = db
            .create_automation_run(&automation.id, None)
            .expect("create run");
        db.update_automation_run_state(&run.id, finished, None, None, true)
            .expect("finish run");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE automation_runs SET finished_at = ?1 WHERE id = ?2",
                [SEEDED_FINISHED_AT, run.id.as_str()],
            )?;
            Ok(())
        })
        .expect("seed finished_at");
        let events_before = automation_run_events(&db, &run.id);

        let late = db.cancel_automation_run(&run.id).expect("late cancel");

        assert_eq!(late.status, finished);
        assert_eq!(late.finished_at.as_deref(), Some(SEEDED_FINISHED_AT));
        assert_eq!(automation_run_events(&db, &run.id), events_before);
    }

    for open in ["queued", "running"] {
        let run = db
            .create_automation_run(&automation.id, None)
            .expect("create run");
        db.update_automation_run_state(&run.id, open, None, None, false)
            .expect("set open status");

        let cancelled = db.cancel_automation_run(&run.id).expect("cancel run");

        assert_eq!(cancelled.status, "cancelled");
        assert!(cancelled.finished_at.is_some());
        assert_eq!(
            automation_run_events(&db, &run.id)
                .last()
                .map(String::as_str),
            Some("automation.run.cancelled")
        );
    }

    let failed_run = db
        .create_automation_run(&automation.id, None)
        .expect("create failed run");
    db.update_automation_run_state(&failed_run.id, "failed", None, None, true)
        .expect("fail run");
    let error = json!({ "code": "provider_update_in_progress" });
    let with_error = db
        .update_automation_run_state(&failed_run.id, "failed", None, Some(&error), true)
        .expect("attach error");
    assert_eq!(with_error.status, "failed");
    assert_eq!(with_error.error, Some(error));
}

#[test]
fn approved_realtime_db_writes_emit_exact_events_only_on_success() {
    use std::collections::BTreeSet;

    use af_desk_db::approved_recall::ApproveRecallMemoryInput;
    use af_desk_db::conversation_recall::{QuoteRef, compute_content_sha256};
    use af_desk_db::write::sha256_lower_hex;
    use af_desk_db::write_sessions::TurnOrigin;
    use af_desk_db::{
        ConfirmChannelPairingInput, CreateChannelPairingRequestInput, UsageInitiatorKind,
    };

    let dir = temp_dir("approved-realtime-events");
    let repo_dir = dir.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");

    let (proj, _) = db
        .create_project(&json!({
            "name": "Demo",
            "path": repo_dir.to_string_lossy()
        }))
        .expect("create project");
    let bot = db
        .create_bot_with_actor(
            &json!({ "name": "Ops Bot", "projectId": proj.id }),
            "desktop_owner:local-human",
        )
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let connector = db
        .upsert_connector_with_vault_meta(
            &json!({
                "id": "conn-slack",
                "kind": "slack",
                "label": "Slack"
            }),
            None,
            None,
            None,
        )
        .expect("upsert connector");
    let connector_id = connector.id;

    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "cwd": repo_dir.to_string_lossy()
            }),
            UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    let secret_text = "private memory text should never enter realtime events";
    let turn = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": secret_text }),
            TurnOrigin::Owner,
        )
        .expect("owner message");
    let item_id = turn["itemId"].as_str().expect("itemId").to_string();

    let drain_since = |after: i64| {
        let head = db.head_seq().expect("head_seq");
        db.list_events_in_range(after, head, 100)
            .expect("list events")
    };
    let keys = |v: &serde_json::Value| -> BTreeSet<String> {
        v.as_object().expect("object").keys().cloned().collect()
    };

    let mut cursor = db.head_seq().expect("cursor");
    assert!(
        db.record_created_github_issue(&proj.id, &json!({ "title": "bad" }))
            .is_err()
    );
    assert!(db.mark_github_pr_merged(&proj.id, 999).is_err());
    db.upsert_github_issue(
        &proj.id,
        &json!({
            "number": 10,
            "title": "Read refresh only",
            "url": "https://github.com/acme/demo/issues/10"
        }),
    )
    .expect("read refresh");
    assert!(drain_since(cursor).is_empty());

    db.sync_github_cache(
        &proj.id,
        &[],
        &[json!({
            "number": 7,
            "title": "Secret PR title",
            "state": "open",
            "url": "https://github.com/acme/demo/pull/7",
            "headBranch": "feat/x",
            "baseBranch": "main"
        })],
    )
    .expect("sync");
    db.record_created_github_issue(
        &proj.id,
        &json!({
            "number": 11,
            "title": "Secret issue title",
            "url": "https://github.com/acme/demo/issues/11"
        }),
    )
    .expect("issue created");
    db.mark_github_pr_merged(&proj.id, 7).expect("pr merged");
    db.upsert_github_prs_reconciled(
        &proj.id,
        &[json!({
            "number": 7,
            "title": "Secret PR title",
            "state": "merged",
            "url": "https://github.com/acme/demo/pull/7",
            "headBranch": "feat/x",
            "baseBranch": "main"
        })],
        Some(7),
    )
    .expect("pr reconciled");
    let gh_events = drain_since(cursor);
    let gh_summary: Vec<(&str, &str, Option<i64>)> = gh_events
        .iter()
        .map(|ev| {
            assert_eq!(
                keys(&ev.payload),
                BTreeSet::from([
                    "projectId".to_string(),
                    "kind".to_string(),
                    "number".to_string()
                ])
            );
            assert_eq!(ev.payload["projectId"], proj.id);
            (
                ev.event_type.as_str(),
                ev.payload["kind"].as_str().unwrap_or(""),
                ev.payload["number"].as_i64(),
            )
        })
        .collect();
    assert_eq!(
        gh_summary,
        vec![
            ("github.updated", "sync", None),
            ("github.updated", "issue_created", Some(11)),
            ("github.updated", "pr_merged", Some(7)),
            ("github.updated", "pr_reconciled", Some(7)),
        ]
    );

    cursor = db.head_seq().expect("cursor");
    assert!(
        db.record_bot_dashboard_metrics("missing-bot", &json!({ "metrics": [] }), 100)
            .is_err()
    );
    assert!(
        db.upsert_bot_dashboard_decisions("missing-bot", &json!({ "decisionItems": [] }), "owner")
            .is_err()
    );
    assert!(drain_since(cursor).is_empty());

    db.record_bot_dashboard_metrics(
        &bot_id,
        &json!({ "metrics": [{ "metricId": "m1", "label": "M1", "value": 1 }] }),
        1234,
    )
    .expect("metrics");
    db.upsert_bot_dashboard_decisions(
        &bot_id,
        &json!({ "decisionItems": [{ "title": "Ship" }] }),
        "owner",
    )
    .expect("decisions");
    let dash_events = drain_since(cursor);
    assert_eq!(dash_events.len(), 2);
    for (ev, section) in dash_events.iter().zip(["metrics", "decisions"]) {
        assert_eq!(ev.event_type, "bot.dashboard.updated");
        assert_eq!(
            keys(&ev.payload),
            BTreeSet::from([
                "botId".to_string(),
                "section".to_string(),
                "updatedAt".to_string()
            ])
        );
        assert_eq!(ev.payload["botId"], bot_id);
        assert_eq!(ev.payload["section"], section);
        assert!(ev.payload["updatedAt"].as_i64().is_some());
    }

    cursor = db.head_seq().expect("cursor");
    let code_hash = sha256_lower_hex(b"CODE1234");
    let wrong_hash = sha256_lower_hex(b"WRONG999");
    let tok_hash = sha256_lower_hex(b"secret-channel-token");
    assert!(
        !db.revoke_channel_pairing("missing-pair")
            .expect("missing revoke")
    );
    assert!(
        db.upsert_bot_channel_binding_atomic(
            "missing-bot",
            &connector_id,
            "owner_chat",
            true,
            &json!({})
        )
        .is_err()
    );
    assert!(drain_since(cursor).is_empty());

    let pending = db
        .create_channel_pairing_request(&CreateChannelPairingRequestInput {
            provider: "slack".to_string(),
            sender_id: "U123".to_string(),
            display_name: "Alice".to_string(),
            requested_scopes: vec!["board:read".to_string()],
            allowed_projects: Some(vec![proj.id.clone()]),
            confirmation_code_hash: code_hash.clone(),
            ttl_ms: None,
        })
        .expect("request pairing");
    let after_req = db.head_seq().expect("after req");
    assert!(
        db.confirm_channel_pairing(&ConfirmChannelPairingInput {
            pairing_id: pending.pairing_id.clone(),
            candidate_code_hash: wrong_hash,
            granted_scopes: None,
            granted_projects: None,
            is_owner: false,
            token_hash: tok_hash.clone(),
            ttl_ms: None,
        })
        .is_err()
    );
    assert!(drain_since(after_req).is_empty());

    let paired = db
        .confirm_channel_pairing(&ConfirmChannelPairingInput {
            pairing_id: pending.pairing_id.clone(),
            candidate_code_hash: code_hash,
            granted_scopes: None,
            granted_projects: None,
            is_owner: false,
            token_hash: tok_hash,
            ttl_ms: None,
        })
        .expect("confirm pairing");
    assert!(
        db.revoke_channel_pairing(&paired.id)
            .expect("revoke pairing")
    );
    db.upsert_bot_channel_binding_atomic(&bot_id, &connector_id, "owner_chat", true, &json!({}))
        .expect("upsert binding");
    let pair_events = drain_since(cursor);
    assert_eq!(pair_events.len(), 4);
    for (ev, (etype, expected_id, status)) in pair_events[..3].iter().zip([
        (
            "channel_pairing.requested",
            pending.pairing_id.as_str(),
            "pending",
        ),
        ("channel_pairing.confirmed", paired.id.as_str(), "confirmed"),
        ("channel_pairing.revoked", paired.id.as_str(), "revoked"),
    ]) {
        assert_eq!(ev.event_type, etype);
        assert_eq!(
            keys(&ev.payload),
            BTreeSet::from([
                "id".to_string(),
                "provider".to_string(),
                "status".to_string()
            ])
        );
        assert_eq!(ev.payload["id"], expected_id);
        assert_eq!(ev.payload["provider"], "slack");
        assert_eq!(ev.payload["status"], status);
    }
    assert_eq!(pair_events[3].event_type, "bot.channel_binding.updated");
    assert_eq!(
        keys(&pair_events[3].payload),
        BTreeSet::from([
            "botId".to_string(),
            "connectorId".to_string(),
            "mode".to_string()
        ])
    );
    assert_eq!(pair_events[3].payload["botId"], bot_id);
    assert_eq!(pair_events[3].payload["connectorId"], connector_id);
    assert_eq!(pair_events[3].payload["mode"], "owner_chat");

    cursor = db.head_seq().expect("cursor");
    let bad_ref = QuoteRef {
        session_id: sess.id.clone(),
        item_id: item_id.clone(),
        content_revision: 99,
        content_sha256: compute_content_sha256(secret_text),
    };
    assert!(
        db.approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &bad_ref,
            pinned: false,
            supersedes_id: None,
        })
        .is_err()
    );
    assert!(db.revoke_recall_memory("missing-memory").is_err());
    assert!(drain_since(cursor).is_empty());

    let good_ref = QuoteRef {
        session_id: sess.id.clone(),
        item_id,
        content_revision: 1,
        content_sha256: compute_content_sha256(secret_text),
    };
    let approved = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &good_ref,
            pinned: false,
            supersedes_id: None,
        })
        .expect("approve recall");
    let dup = db
        .approve_recall_memory(&ApproveRecallMemoryInput {
            actor: "desktop_owner:local-human",
            source: &good_ref,
            pinned: false,
            supersedes_id: None,
        })
        .expect("dup approve");
    assert!(dup.duplicate);
    db.revoke_recall_memory(&approved.memory.memory_id)
        .expect("revoke recall");
    let already = db
        .revoke_recall_memory(&approved.memory.memory_id)
        .expect("repeat revoke");
    assert!(already.already_revoked);
    let recall_events = drain_since(cursor);
    assert_eq!(recall_events.len(), 2);
    for (ev, (etype, status)) in recall_events.iter().zip([
        ("recall.memory.approved", "active"),
        ("recall.memory.revoked", "revoked"),
    ]) {
        assert_eq!(ev.event_type, etype);
        assert_eq!(
            keys(&ev.payload),
            BTreeSet::from([
                "memoryId".to_string(),
                "projectId".to_string(),
                "status".to_string(),
                "updatedAt".to_string()
            ])
        );
        assert_eq!(ev.payload["memoryId"], approved.memory.memory_id);
        assert_eq!(ev.payload["projectId"], proj.id);
        assert_eq!(ev.payload["status"], status);
        assert!(!ev.payload.to_string().contains(secret_text));
    }

    db.close().expect("close");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_write_readback_failures_roll_back_github_updated_events() {
    let dir = temp_dir("github-readback-rollback");
    let repo_dir = dir.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");

    let (proj, _) = db
        .create_project(&json!({
            "name": "Demo",
            "path": repo_dir.to_string_lossy()
        }))
        .expect("create project");
    let cursor = db.head_seq().expect("cursor");

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER drop_inserted_issue AFTER INSERT ON github_issues
             BEGIN DELETE FROM github_issues WHERE project_id = NEW.project_id AND number = NEW.number; END;",
        )?;
        Ok(())
    })
    .expect("install issue trigger");
    assert!(
        db.record_created_github_issue(
            &proj.id,
            &json!({
                "number": 41,
                "title": "Should roll back",
                "url": "https://github.com/acme/demo/issues/41"
            }),
        )
        .is_err()
    );
    assert_eq!(db.head_seq().expect("head"), cursor);
    assert!(
        db.list_github_issues(&proj.id)
            .expect("list issues")
            .is_empty()
    );
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER drop_inserted_issue;")?;
        Ok(())
    })
    .expect("drop issue trigger");

    db.sync_github_cache(
        &proj.id,
        &[],
        &[json!({
            "number": 42,
            "title": "Merge rollback",
            "state": "open",
            "url": "https://github.com/acme/demo/pull/42",
            "headBranch": "feat/rb",
            "baseBranch": "main"
        })],
    )
    .expect("seed pr");
    let after_seed = db.head_seq().expect("after_seed");
    assert_eq!(after_seed, cursor + 1);

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER drop_merged_pr AFTER UPDATE ON github_prs
             BEGIN DELETE FROM github_prs WHERE project_id = NEW.project_id AND number = NEW.number; END;",
        )?;
        Ok(())
    })
    .expect("install pr trigger");
    assert!(db.mark_github_pr_merged(&proj.id, 42).is_err());
    assert_eq!(db.head_seq().expect("head"), after_seed);
    let pr = db
        .find_github_pr("42", Some(&proj.id))
        .expect("pr still present");
    assert_eq!(pr["state"], "open");
    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER drop_merged_pr;")?;
        Ok(())
    })
    .expect("drop pr trigger");

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER corrupt_issue_on_sync AFTER INSERT ON github_sync_state
             BEGIN UPDATE github_issues SET comments = 'bad-int' WHERE project_id = NEW.project_id; END;
             CREATE TRIGGER corrupt_issue_on_sync_upd AFTER UPDATE ON github_sync_state
             BEGIN UPDATE github_issues SET comments = 'bad-int' WHERE project_id = NEW.project_id; END;",
        )?;
        Ok(())
    })
    .expect("install sync trigger");
    assert!(
        db.sync_github_cache(
            &proj.id,
            &[json!({
                "number": 43,
                "title": "Sync rollback",
                "url": "https://github.com/acme/demo/issues/43"
            })],
            &[],
        )
        .is_err()
    );
    assert_eq!(db.head_seq().expect("head"), after_seed);
    assert!(
        db.list_github_issues(&proj.id)
            .expect("list issues after rollback")
            .is_empty()
    );

    db.close().expect("close");
    let _ = fs::remove_dir_all(&dir);
}
