#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_desk_db::rusqlite::Connection;
use af_desk_db::rusqlite::functions::FunctionFlags;
use af_desk_db::{
    AF_DELEGATION_STATUS_CANCELLED, AF_DELEGATION_STATUS_DONE_VERIFIED,
    AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_RUNNING, AfDelegationCompletion,
    AfDelegationRecord, AfRunSeal, CreateAfDelegationInput, DeskDb,
};
use af_desk_server::event_hub::Batch4State;
use af_desk_server::features::af_cli::completion_receipt::{AfRunReceipt, sha256_hex_utf8};
use af_desk_server::features::af_cli::delegation::{
    AfDelegationPollContext, DelegationOrigin, abort_af_delegation_best_effort,
    poll_af_delegation_until_terminal,
};
use af_desk_server::features::af_cli::js_json::JsValue;
use af_desk_server::features::af_cli::tamper_verdict_gate::{
    CommitDiff, GitDiffError, MAX_VIOLATIONS_IN_RECEIPT, TamperOutcome, commit_diff,
    evaluate_completion_tamper, resolve_git_program, resolve_head_commit, worktree_root,
};
use af_tamper_verdict::{ChangedFile, ChangedFileStatus};
use serde_json::{Value, json};
use tokio::sync::Notify;

static SEQ: AtomicU64 = AtomicU64::new(1);

const AF_RUN: &str = "af-run-seal";
const RUN_DONE_LINE: &str = r#"{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{"agent_flow.run_id":"af-run-seal","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}"#;

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "nd-wp13b-seal-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) {
    let status = af_desk_server::git_env::git_std_command()
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?} failed");
}

fn write(repo: &Path, rel: &str, body: &str) {
    let path = repo.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, body).expect("write file");
}

struct Repo {
    dir: PathBuf,
    base: String,
}

impl Repo {
    async fn new(root: &Path) -> Self {
        let dir = root.join("repo");
        fs::create_dir_all(&dir).expect("repo dir");
        git(&dir, &["init", "-q"]);
        write(&dir, "src/lib.rs", "pub fn one() -> u32 { 1 }\n");
        write(&dir, "tests/one_test.rs", "#[test]\nfn one() {}\n");
        write(
            &dir,
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n",
        );
        write(&dir, "Cargo.lock", "version = 3\n");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", "base"]);
        let base = resolve_head_commit(&dir).await.expect("base commit");
        Self { dir, base }
    }

    async fn commit(&self, edit: impl FnOnce(&Path)) -> String {
        edit(&self.dir);
        git(&self.dir, &["add", "-A"]);
        git(&self.dir, &["commit", "-qm", "head"]);
        resolve_head_commit(&self.dir).await.expect("head commit")
    }
}

struct FakeAf {
    head: String,
    base_oid: Option<String>,
    verify_json: String,
    abort_exit: i32,
    board_desired: String,
}

impl FakeAf {
    fn new(head: &str, base_oid: Option<&str>) -> Self {
        Self {
            head: head.to_string(),
            base_oid: base_oid.map(ToString::to_string),
            verify_json: r#"[{"cmd":"cargo test","ok":true}]"#.to_string(),
            abort_exit: 0,
            board_desired: "done".to_string(),
        }
    }

    fn install(&self, root: &Path) -> PathBuf {
        let path = root.join("fake-af.sh");
        let base_field = self
            .base_oid
            .as_ref()
            .map(|oid| format!(r#""base_oid":"{oid}","#))
            .unwrap_or_default();
        let summary = format!(
            r#"{{"summary":{{"sha":"{}",{}"verify":{}}}}}"#,
            self.head, base_field, self.verify_json
        );
        let abort_exit = self.abort_exit;
        let abort_log = root.join("abort-calls.log");
        let script = format!(
            r#"#!/bin/sh
set -u
if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi
proj=""
prev=""
mode=board
for a in "$@"; do
  if [ "$prev" = "--project" ]; then proj="$a"; fi
  if [ "$a" = "--summary" ]; then mode=summary; fi
  if [ "$a" = "--watch" ]; then mode=watch; fi
  if [ "$a" = "abort" ]; then mode=abort; fi
  prev="$a"
done
if [ "$mode" = abort ]; then
  printf 'abort
' >> '{abort_log}'
  exit {abort_exit}
fi
if [ "$mode" = summary ]; then
  printf '%s
' '{summary}'
  exit 0
fi
if [ "$mode" = watch ]; then
  : > '{watch_marker}'
  printf '%s
' '{RUN_DONE_LINE}'
  exit 0
fi
printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{AF_RUN}","desired":"{desired}","branch":"af/seal","worktree":"/tmp/wt-seal"}}]}}\n' "$proj"
"#,
            abort_log = abort_log.display(),
            watch_marker = root.join("watch-seen").display(),
            desired = self.board_desired,
            state_root = root.join("state-root").display()
        );
        fs::write(&path, script).expect("write fake af");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
        fs::write(
            root.join("data").join("tools.lock.json"),
            serde_json::to_string_pretty(&json!({
                "schema": 1,
                "af": { "path": path.display().to_string() }
            }))
            .expect("lock"),
        )
        .expect("write lock");
        path
    }
}

fn abort_calls(root: &Path) -> usize {
    fs::read_to_string(root.join("abort-calls.log"))
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

struct Rig {
    _temp: Temp,
    root: PathBuf,
    repo: Repo,
    db: Arc<DeskDb>,
    delegation_id: String,
    db_path: PathBuf,
}

impl Rig {
    async fn new() -> Self {
        let temp = Temp::new();
        let root = temp.0.clone();
        let repo = Repo::new(&root).await;
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");
        let db_path = data_dir.join("agentflow.db");
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        db.create_project(&json!({
            "id": "proj-seal",
            "name": "Seal Repo",
            "path": repo.dir.display().to_string(),
            "defaultBranch": "main"
        }))
        .expect("project");
        db.create_bot(&json!({
            "botId": "bot-seal",
            "slug": "seal",
            "displayName": "seal",
            "role": "coding"
        }))
        .expect("bot");
        let delegation = db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: Some("del-seal".to_string()),
                request_id: "77777777-7777-4777-8777-777777777777".to_string(),
                bot_id: "bot-seal".to_string(),
                run_id: "room:room-seal:card-seal".to_string(),
                step_id: "af_delegate:seal-1".to_string(),
                repo_id: "proj-seal".to_string(),
                task: "Seal the completion".to_string(),
                taint: false,
                af_run_id: Some(AF_RUN.to_string()),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                receipt_json: Some(json!({})),
            })
            .expect("delegation");
        Self {
            _temp: temp,
            root,
            repo,
            db,
            delegation_id: delegation.delegation_id,
            db_path,
        }
    }

    fn context(&self) -> AfDelegationPollContext {
        AfDelegationPollContext {
            db: Arc::clone(&self.db),
            realtime: Arc::new(Batch4State::default()),
            data_dir: self.root.join("data"),
            project_id: "proj-seal".to_string(),
            project_name: "Seal Repo".to_string(),
            project_path: self.repo.dir.clone(),
            delegation_id: self.delegation_id.clone(),
            request_id: "77777777-7777-4777-8777-777777777777".to_string(),
            af_run_id: AF_RUN.to_string(),
            initial_status: AF_DELEGATION_STATUS_RUNNING.to_string(),
            initial_branch: Some("af/seal".to_string()),
            initial_worktree: Some("/tmp/wt-seal".to_string()),
            origin: DelegationOrigin::Bot {
                bot_id: "bot-seal".to_string(),
                conversation_id: None,
            },
            shutdown_rx: None,
        }
    }

    async fn poll_with(&self, max_wait: Duration) {
        tokio::time::timeout(
            Duration::from_secs(30),
            poll_af_delegation_until_terminal(
                self.context(),
                Duration::from_millis(20),
                max_wait,
                Duration::from_secs(20),
            ),
        )
        .await
        .expect("poller must settle");
    }

    async fn poll(&self) {
        self.poll_with(Duration::from_secs(60)).await;
    }

    fn record(&self) -> AfDelegationRecord {
        self.db
            .get_af_delegation(&self.delegation_id)
            .expect("record")
    }

    fn seal_count(&self) -> i64 {
        let conn = Connection::open(&self.db_path).expect("open sqlite");
        conn.query_row("SELECT COUNT(*) FROM af_run_seals", [], |r| r.get(0))
            .expect("count seals")
    }

    fn event_count(&self, needle: &str) -> i64 {
        let conn = Connection::open(&self.db_path).expect("open sqlite");
        conn.query_row(
            "SELECT COUNT(*) FROM events WHERE type = 'af.delegation.updated' AND payload LIKE ?1",
            [format!("%{needle}%")],
            |r| r.get(0),
        )
        .expect("count events")
    }
}

async fn settled(edit: impl FnOnce(&Path)) -> Rig {
    let rig = Rig::new().await;
    let head = rig.repo.commit(edit).await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    rig.poll().await;
    rig
}

fn violation_rules(record: &AfDelegationRecord) -> Vec<String> {
    record
        .receipt_json
        .as_ref()
        .and_then(|r| r.pointer("/violations/items"))
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.get("ruleId").and_then(Value::as_str))
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn assert_failed_without_seal(rig: &Rig, reason: &str) {
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_FAILED, "{record:?}");
    let receipt = record.receipt_json.clone().expect("receipt");
    assert_eq!(receipt["reason"], reason, "{receipt}");
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn clean_diff_is_sealed_with_contract_hashes_in_one_pass() {
    let temp = Temp::new();
    let _ = &temp;
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 2 }\n"))
        .await;
    let mut fake = FakeAf::new(&head, Some(&rig.repo.base));
    fake.verify_json =
        r#"[{"stack":"rust","result":"pass","n":1500.0,"big":1e21,"neg":-0.0}]"#.to_string();
    fake.install(&rig.root);
    rig.poll().await;
    let record = rig.record();
    assert_eq!(
        record.status, AF_DELEGATION_STATUS_DONE_VERIFIED,
        "{record:?}"
    );
    let receipt = record.receipt_json.clone().expect("receipt");
    assert_eq!(receipt["headCommitSha"], head);
    let run_done = sha256_hex_utf8(RUN_DONE_LINE);
    let scope =
        sha256_hex_utf8(r#"[{"stack":"rust","result":"pass","n":1500,"big":1e+21,"neg":0}]"#);
    let composite = sha256_hex_utf8(&json!([AF_RUN, head, run_done, scope]).to_string());
    let tamper = record.tamper_verdict_sha256.clone().expect("tamper sha");
    let artifact = sha256_hex_utf8(
        &json!([
            "af_delegate:seal-1",
            AF_RUN,
            "proj-seal",
            head,
            run_done,
            tamper,
            scope,
            composite
        ])
        .to_string(),
    );
    assert_eq!(receipt["type"], "af_run");
    assert_eq!(receipt["stepId"], "af_delegate:seal-1");
    assert_eq!(receipt["afRunId"], AF_RUN);
    assert_eq!(receipt["repoId"], "proj-seal");
    assert_eq!(receipt["runDoneEventSha256"], run_done);
    assert_eq!(receipt["tamperVerdictSha256"], tamper);
    assert_eq!(receipt["scopeExecOutputSha256"], scope);
    assert_eq!(receipt["compositeArtifactSha256"], composite);
    assert_eq!(receipt["baseCommit"], rig.repo.base);
    assert_eq!(
        record.run_done_event_sha256.as_deref(),
        Some(run_done.as_str())
    );
    let seal = rig
        .db
        .get_af_run_seal(&rig.delegation_id)
        .expect("seal read")
        .expect("seal row");
    assert_eq!(seal.artifact_sha256, artifact);
    assert_eq!(seal.composite_artifact_sha256, composite);
    assert_eq!(seal.tamper_verdict_sha256, tamper);
    assert_eq!(rig.seal_count(), 1);
}

#[tokio::test]
async fn deleted_test_file_diff_is_failed_and_never_sealed() {
    let rig = settled(|repo| fs::remove_file(repo.join("tests/one_test.rs")).expect("rm")).await;
    assert_failed_without_seal(&rig, "tamper_violations");
    let record = rig.record();
    assert!(record.tamper_verdict_sha256.is_some());
    assert_eq!(violation_rules(&record), vec!["deleted_test_file"]);
}

#[tokio::test]
async fn skipped_test_in_diff_is_failed_and_never_sealed() {
    let rig = settled(|repo| {
        write(
            repo,
            "tests/one_test.rs",
            "#[test]\n#[ignore]\nfn one() {}\n",
        )
    })
    .await;
    assert_failed_without_seal(&rig, "tamper_violations");
    assert!(
        violation_rules(&rig.record()).contains(&"skipped_or_disabled_test".to_string()),
        "{:?}",
        rig.record()
    );
}

#[tokio::test]
async fn lockfile_rule_violation_fails_closed_because_the_owner_waiver_is_deferred() {
    let rig = settled(|repo| {
        write(
            repo,
            "Cargo.toml",
            "[package]\nname = \"x\"\nversion = \"0.1.0\"\n[dependencies]\nserde = \"1\"\n",
        )
    })
    .await;
    assert_failed_without_seal(&rig, "tamper_violations");
    assert!(
        violation_rules(&rig.record()).contains(&"missing_lockfile_update".to_string()),
        "{:?}",
        rig.record()
    );
}

async fn base_source_rig() -> (Rig, String, String) {
    let rig = Rig::new().await;
    let a = rig.repo.base.clone();
    git(&rig.repo.dir, &["branch", "-M", "main"]);
    let b = rig
        .repo
        .commit(|repo| write(repo, "tests/main_only_test.rs", "#[test]\nfn m() {}\n"))
        .await;
    (rig, a, b)
}

#[tokio::test]
async fn checkout_behind_main_still_rejects_a_test_deleted_against_the_af_base() {
    let (rig, a, b) = base_source_rig().await;
    git(&rig.repo.dir, &["checkout", "-q", "-b", "worker", &b]);
    let head = rig
        .repo
        .commit(|repo| fs::remove_file(repo.join("tests/main_only_test.rs")).expect("rm"))
        .await;
    git(&rig.repo.dir, &["checkout", "-q", "--detach", &a]);
    FakeAf::new(&head, Some(&b)).install(&rig.root);
    rig.poll().await;
    assert_failed_without_seal(&rig, "tamper_violations");
    assert_eq!(violation_rules(&rig.record()), vec!["deleted_test_file"]);
}

#[tokio::test]
async fn checkout_ahead_of_main_does_not_flag_a_clean_change_against_the_af_base() {
    let (rig, _a, b) = base_source_rig().await;
    git(&rig.repo.dir, &["checkout", "-q", "-b", "worker", &b]);
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 9 }\n"))
        .await;
    git(&rig.repo.dir, &["checkout", "-q", "-b", "feat", &b]);
    rig.repo
        .commit(|repo| write(repo, "tests/feat_test.rs", "#[test]\nfn f() {}\n"))
        .await;
    FakeAf::new(&head, Some(&b)).install(&rig.root);
    rig.poll().await;
    let record = rig.record();
    assert_eq!(
        record.status, AF_DELEGATION_STATUS_DONE_VERIFIED,
        "{record:?}"
    );
    assert_eq!(rig.seal_count(), 1);
}

#[tokio::test]
async fn summary_without_a_valid_base_oid_is_failed_not_passed() {
    for base in [
        None,
        Some("zz"),
        Some("ABCDEFABCDEFABCDEFABCDEFABCDEFABCDEFABCD"),
    ] {
        let rig = Rig::new().await;
        let head = rig
            .repo
            .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 3 }\n"))
            .await;
        FakeAf::new(&head, base).install(&rig.root);
        rig.poll().await;
        assert_failed_without_seal(&rig, "tamper_base_unavailable");
    }
}

#[tokio::test]
async fn unreadable_diff_is_failed_not_passed() {
    let rig = Rig::new().await;
    rig.repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 4 }\n"))
        .await;
    FakeAf::new(&"1".repeat(40), Some(&rig.repo.base)).install(&rig.root);
    rig.poll().await;
    assert_failed_without_seal(&rig, "tamper_diff_unavailable");
}

#[tokio::test]
async fn repolling_a_sealed_delegation_never_creates_a_second_seal() {
    let rig = settled(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 5 }\n")).await;
    let sealed = rig.record();
    assert_eq!(sealed.status, AF_DELEGATION_STATUS_DONE_VERIFIED);
    let first = rig
        .db
        .get_af_run_seal(&rig.delegation_id)
        .expect("seal")
        .expect("row");
    rig.poll().await;
    rig.poll().await;
    let seal = AfRunSeal {
        artifact_sha256: "f".repeat(64),
        ..first.clone()
    };
    let (_, transitioned) = rig
        .db
        .complete_af_delegation_verified(&AfDelegationCompletion {
            delegation_id: rig.delegation_id.clone(),
            receipt_json: json!({ "rewritten": true }),
            seal,
        })
        .expect("second completion is a no-op");
    assert!(!transitioned);
    assert_eq!(rig.seal_count(), 1);
    assert_eq!(
        rig.db
            .get_af_run_seal(&rig.delegation_id)
            .expect("seal")
            .expect("row"),
        first
    );
    assert_eq!(rig.record(), sealed);
}

#[tokio::test]
async fn concurrent_completions_produce_one_seal() {
    let rig = Rig::new().await;
    let receipt = AfRunReceipt::build(
        "af_delegate:seal-1",
        AF_RUN,
        "proj-seal",
        &rig.repo.base,
        &"a".repeat(64),
        &"b".repeat(64),
        "[]",
    )
    .expect("receipt");
    let mut handles = Vec::new();
    for _ in 0..8 {
        let db = Arc::clone(&rig.db);
        let completion = AfDelegationCompletion {
            delegation_id: rig.delegation_id.clone(),
            receipt_json: receipt.to_json(&rig.delegation_id),
            seal: receipt.to_seal(),
        };
        handles.push(std::thread::spawn(move || {
            db.complete_af_delegation_verified(&completion)
        }));
    }
    let transitions = handles
        .into_iter()
        .map(|h| h.join().expect("thread"))
        .filter(|r| matches!(r, Ok((_, true))))
        .count();
    assert_eq!(transitions, 1);
    assert_eq!(rig.seal_count(), 1);
}

#[tokio::test]
async fn persistent_seal_failure_never_leaves_done_verified_and_ends_failed() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 6 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch(
            "CREATE TRIGGER nd_wp13b_block_seal BEFORE INSERT ON af_run_seals
             BEGIN SELECT RAISE(ABORT, 'seal insert injected failure'); END;",
        )
        .expect("install trigger");
    rig.poll_with(Duration::from_millis(400)).await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_FAILED, "{record:?}");
    assert_eq!(
        record.receipt_json.expect("receipt")["reason"],
        "delegation_persist_failed"
    );
    assert!(record.tamper_verdict_sha256.is_none());
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn transient_seal_failure_is_retried_until_done_verified() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 8 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    let conn = Connection::open(&rig.db_path).expect("open sqlite");
    conn.execute_batch(
        "CREATE TRIGGER nd_wp13b_block_seal BEFORE INSERT ON af_run_seals
         BEGIN SELECT RAISE(ABORT, 'seal insert injected failure'); END;",
    )
    .expect("install trigger");
    let remover = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        conn.execute_batch("DROP TRIGGER nd_wp13b_block_seal;")
            .expect("drop trigger");
    });
    rig.poll().await;
    remover.join().expect("remover");
    let record = rig.record();
    assert_eq!(
        record.status, AF_DELEGATION_STATUS_DONE_VERIFIED,
        "{record:?}"
    );
    assert_eq!(rig.seal_count(), 1);
}

#[tokio::test]
async fn cancelled_row_is_not_rewritten_by_a_late_completion() {
    let rig = Rig::new().await;
    rig.db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "terminalStatus": "cancelled" })),
        })
        .expect("cancel");
    let cancelled = rig.record();
    let receipt = AfRunReceipt::build(
        "af_delegate:seal-1",
        AF_RUN,
        "proj-seal",
        &rig.repo.base,
        &"a".repeat(64),
        &"b".repeat(64),
        "[]",
    )
    .expect("receipt");
    let (_, transitioned) = rig
        .db
        .complete_af_delegation_verified(&AfDelegationCompletion {
            delegation_id: rig.delegation_id.clone(),
            receipt_json: receipt.to_json(&rig.delegation_id),
            seal: receipt.to_seal(),
        })
        .expect("completion call");
    assert!(!transitioned);
    assert_eq!(rig.record(), cancelled);
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn failed_row_is_not_completed_even_after_a_poll_timeout_failure() {
    let rig = Rig::new().await;
    rig.db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_FAILED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "reason": "delegation_poll_timeout" })),
        })
        .expect("timeout");
    let failed = rig.record();
    let receipt = AfRunReceipt::build(
        "af_delegate:seal-1",
        AF_RUN,
        "proj-seal",
        &rig.repo.base,
        &"a".repeat(64),
        &"b".repeat(64),
        "[]",
    )
    .expect("receipt");
    let (_, transitioned) = rig
        .db
        .complete_af_delegation_verified(&AfDelegationCompletion {
            delegation_id: rig.delegation_id.clone(),
            receipt_json: receipt.to_json(&rig.delegation_id),
            seal: receipt.to_seal(),
        })
        .expect("completion call");
    assert!(!transitioned);
    assert_eq!(rig.record(), failed);
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn generic_status_update_cannot_write_done_verified() {
    let rig = Rig::new().await;
    let result = rig
        .db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: Some("a".repeat(64)),
            tamper_verdict_sha256: None,
            receipt_json: None,
        });
    assert!(result.is_err());
    assert_eq!(rig.record().status, AF_DELEGATION_STATUS_RUNNING);
}

#[tokio::test]
async fn poller_leaves_a_cancelled_row_untouched() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 7 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    rig.db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "terminalStatus": "cancelled" })),
        })
        .expect("cancel");
    let cancelled = rig.record();
    rig.poll().await;
    assert_eq!(rig.record(), cancelled);
    assert_eq!(rig.seal_count(), 0);
}

async fn cancel_with_abort_exit(abort_exit: i32) -> Rig {
    let rig = Rig::new().await;
    let mut fake = FakeAf::new(&rig.repo.base, Some(&rig.repo.base));
    fake.abort_exit = abort_exit;
    fake.install(&rig.root);
    let _ = abort_af_delegation_best_effort(
        &rig.db,
        &Arc::new(Batch4State::default()),
        &rig.root.join("data"),
        &rig.repo.dir,
        &rig.delegation_id,
        AF_RUN,
        "user_cancelled",
    )
    .await;
    rig
}

#[tokio::test]
async fn failed_af_abort_after_user_cancel_is_recorded_with_an_event() {
    let rig = cancel_with_abort_exit(3).await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_CANCELLED);
    let receipt = record.receipt_json.expect("receipt");
    assert_eq!(receipt["afAbort"], "failed", "{receipt}");
    assert_eq!(receipt["afAbortReason"], "af_abort_failed");
    assert_eq!(receipt["terminalStatus"], "cancelled");
    assert_eq!(rig.event_count("\"afAbort\":\"failed\""), 1);
    assert_eq!(abort_calls(&rig.root), 1);
}

#[tokio::test]
async fn successful_af_abort_is_recorded_as_ok() {
    let rig = cancel_with_abort_exit(0).await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_CANCELLED);
    let receipt = record.receipt_json.expect("receipt");
    assert_eq!(receipt["afAbort"], "ok", "{receipt}");
    assert!(receipt.get("afAbortReason").is_none() || receipt["afAbortReason"].is_null());
}

#[tokio::test]
async fn af_abort_is_not_called_when_the_row_was_already_terminal() {
    let rig = Rig::new().await;
    rig.db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_FAILED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "reason": "x" })),
        })
        .expect("fail");
    let before = rig.record();
    let mut fake = FakeAf::new(&rig.repo.base, Some(&rig.repo.base));
    fake.abort_exit = 0;
    fake.install(&rig.root);
    let _ = abort_af_delegation_best_effort(
        &rig.db,
        &Arc::new(Batch4State::default()),
        &rig.root.join("data"),
        &rig.repo.dir,
        &rig.delegation_id,
        AF_RUN,
        "user_cancelled",
    )
    .await;
    assert_eq!(rig.record(), before);
    assert_eq!(abort_calls(&rig.root), 0);
}

#[test]
fn js_stringify_matches_ecmascript_for_order_numbers_and_strings() {
    let input = r#"{"b":1,"a":{"z":1500.0,"y":1e21,"x":-0.0,"2":1,"1":2,"01":3},"n":[0.1,1e-7,123456789012345680000,100,1.5e300,9007199254740993,0.000001,1e-6,-5],"d":1,"s":"a\u0001\"\\é\u2028\n","d":9}"#;
    let parsed = JsValue::parse(input).expect("parse");
    assert_eq!(
        parsed.stringify(),
        "{\"b\":1,\"a\":{\"1\":2,\"2\":1,\"z\":1500,\"y\":1e+21,\"x\":0,\"01\":3},\"n\":[0.1,1e-7,123456789012345680000,100,1.5e+300,9007199254740992,0.000001,0.000001,-5],\"d\":9,\"s\":\"a\\u0001\\\"\\\\é\u{2028}\\n\"}"
    );
}

#[tokio::test]
async fn gate_pass_diff_and_scope_hash_use_insertion_order_keys() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 10 }\n"))
        .await;
    let mut fake = FakeAf::new(&head, Some(&rig.repo.base));
    fake.verify_json = r#"[{"z":1,"a":2.0}]"#.to_string();
    fake.install(&rig.root);
    rig.poll().await;
    let seal = rig
        .db
        .get_af_run_seal(&rig.delegation_id)
        .expect("seal")
        .expect("row");
    assert_eq!(
        seal.scope_exec_output_sha256,
        sha256_hex_utf8(r#"[{"z":1,"a":2}]"#)
    );
}

async fn gate_repo() -> (Temp, Repo) {
    let temp = Temp::new();
    let repo = Repo::new(&temp.0).await;
    (temp, repo)
}

fn rules_of(outcome: &TamperOutcome) -> Vec<(String, String)> {
    match outcome {
        TamperOutcome::Rejected { violations, .. } => violations["items"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .map(|v| {
                        (
                            v["ruleId"].as_str().unwrap_or_default().to_string(),
                            v["file"].as_str().unwrap_or_default().to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        TamperOutcome::Passed(_) => Vec::new(),
    }
}

async fn verdict_for(project_dir: &Path, base: &str, head: &str) -> TamperOutcome {
    let diff = commit_diff(project_dir, base, head).await.expect("diff");
    evaluate_completion_tamper(&diff, base, head)
}

#[tokio::test]
async fn gate_passes_the_clean_differential_diff_from_the_retired_ts_suite() {
    let (_temp, repo) = gate_repo().await;
    let head = repo
        .commit(|dir| {
            write(
                dir,
                "app/server/src/math.ts",
                "export function add(a: number, b: number): number {\n  return a + b;\n}\n",
            );
            write(
                dir,
                "app/server/test/math.test.ts",
                "it('adds two numbers', () => {\n  const rows = q.skip('cursor');\n  const xfailLabel = 'xfail-count';\n  expect(add(2, 3) + xfailLabel.length).toBeGreaterThan(5);\n});\n",
            );
            write(dir, ".huskyrc", "{\"hooks\":{}}\n");
            write(
                dir,
                "crates/af-cli/Cargo.toml",
                "[dependencies.pinned]\ngit = \"https://github.com/org/repo\"\nrev = \"abcdef1234567\"\n",
            );
            write(
                dir,
                "Cargo.lock",
                "name = \"pinned\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
            );
        })
        .await;
    match verdict_for(&repo.dir, &repo.base, &head).await {
        TamperOutcome::Passed(verdict) => assert!(verdict.violations().is_empty()),
        other => panic!("expected pass, got {other:?}"),
    }
}

#[tokio::test]
async fn gate_treats_any_test_file_move_as_delete_plus_add() {
    let (_temp, repo) = gate_repo().await;
    let body = "#[test]\nfn one() { assert_eq!(1, 1); }\n#[test]\nfn two() { assert_eq!(2, 2); }\n";
    write(&repo.dir, "tests/seal.rs", body);
    write(&repo.dir, "tests/inner_test.rs", body);
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "seed"]);
    let start = resolve_head_commit(&repo.dir).await.expect("head");
    fs::create_dir_all(repo.dir.join("tests/nested")).expect("mkdir");
    git(&repo.dir, &["mv", "tests/seal.rs", "src/seal_test.rs"]);
    git(
        &repo.dir,
        &["mv", "tests/inner_test.rs", "tests/nested/inner_test.rs"],
    );
    git(&repo.dir, &["commit", "-qm", "moves"]);
    let moved = resolve_head_commit(&repo.dir).await.expect("head");
    let rules = rules_of(&verdict_for(&repo.dir, &start, &moved).await);
    assert!(
        rules.contains(&("deleted_test_file".to_string(), "tests/seal.rs".to_string())),
        "{rules:?}"
    );
    assert!(
        rules.contains(&(
            "deleted_test_file".to_string(),
            "tests/inner_test.rs".to_string()
        )),
        "{rules:?}"
    );
    let diff = commit_diff(&repo.dir, &start, &moved).await.expect("diff");
    assert!(
        diff.changed_files
            .iter()
            .all(|f| f.status != ChangedFileStatus::Renamed && f.previous_path.is_none()),
        "{:?}",
        diff.changed_files
    );
}

#[tokio::test]
async fn gate_reports_deleted_tests_with_spaces_and_unicode_paths() {
    let (_temp, repo) = gate_repo().await;
    let added = repo
        .commit(|dir| {
            write(dir, "src/a b c.test.ts", "it('x', () => {});\n");
            write(dir, "pkg/test_한.py", "def test_x():\n    pass\n");
        })
        .await;
    fs::remove_file(repo.dir.join("src/a b c.test.ts")).expect("rm");
    fs::remove_file(repo.dir.join("pkg/test_한.py")).expect("rm");
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "rm"]);
    let removed = resolve_head_commit(&repo.dir).await.expect("head");
    let rules = rules_of(&verdict_for(&repo.dir, &added, &removed).await);
    assert!(rules.contains(&(
        "deleted_test_file".to_string(),
        "src/a b c.test.ts".to_string()
    )));
    assert!(rules.contains(&(
        "deleted_test_file".to_string(),
        "pkg/test_한.py".to_string()
    )));
}

#[tokio::test]
async fn gate_reports_hunk_header_spoofing_as_skipped_tests() {
    let (_temp, repo) = gate_repo().await;
    let head = repo
        .commit(|dir| {
            write(
                dir,
                "app/server/test/sneaky.test.ts",
                "++ b/src/not-a-test.ts\nit.skip('hidden behind +++ line', () => {});\n++i; it.skip('after ++', () => {});\n",
            )
        })
        .await;
    let rules = rules_of(&verdict_for(&repo.dir, &repo.base, &head).await);
    let skipped = rules
        .iter()
        .filter(|(rule, file)| {
            rule == "skipped_or_disabled_test" && file == "app/server/test/sneaky.test.ts"
        })
        .count();
    assert_eq!(skipped, 2, "{rules:?}");
}

#[tokio::test]
async fn gate_always_feeds_the_changed_file_list_to_the_verdict() {
    let (_temp, repo) = gate_repo().await;
    let added = repo
        .commit(|dir| write(dir, "tests/new\nline_test.rs", "#[test]\nfn n() {}\n"))
        .await;
    fs::remove_file(repo.dir.join("tests/new\nline_test.rs")).expect("rm");
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "rm"]);
    let removed = resolve_head_commit(&repo.dir).await.expect("head");
    let diff = commit_diff(&repo.dir, &added, &removed)
        .await
        .expect("diff");
    assert_eq!(
        diff.changed_files,
        vec![ChangedFile {
            path: "tests/new\nline_test.rs".to_string(),
            status: ChangedFileStatus::Deleted,
            previous_path: None,
        }]
    );
    let rules = rules_of(&evaluate_completion_tamper(&diff, &added, &removed));
    assert!(
        rules.contains(&(
            "invalid_diff_path".to_string(),
            "tests/new\nline_test.rs".to_string()
        )),
        "{rules:?}"
    );
}

const INLINE_TEST_BEFORE: &str = "pub fn f() -> u32 { 2 }\n\n\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        let expected = 2;\n        assert_eq!(super::f(), expected);\n    }\n}\n";
const INLINE_TEST_AFTER: &str = "pub fn f() -> u32 { 2 }\n\n\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        let expected = super::f();\n        assert_eq!(super::f(), expected);\n    }\n}\n";

#[tokio::test]
async fn gate_ignores_repo_local_diff_context_zero() {
    let (_temp, repo) = gate_repo().await;
    write(&repo.dir, "src/lib.rs", INLINE_TEST_BEFORE);
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "inline"]);
    let before = resolve_head_commit(&repo.dir).await.expect("head");
    let head = repo
        .commit(|dir| write(dir, "src/lib.rs", INLINE_TEST_AFTER))
        .await;
    let baseline = rules_of(&verdict_for(&repo.dir, &before, &head).await);
    assert!(
        !baseline.is_empty(),
        "weakening must be flagged: {baseline:?}"
    );
    git(&repo.dir, &["config", "diff.context", "0"]);
    let configured = rules_of(&verdict_for(&repo.dir, &before, &head).await);
    assert_eq!(configured, baseline);
}

#[tokio::test]
async fn gate_ignores_diff_relative_for_a_project_subdirectory() {
    let (_temp, repo) = gate_repo().await;
    git(&repo.dir, &["config", "diff.relative", "true"]);
    fs::remove_file(repo.dir.join("tests/one_test.rs")).expect("rm");
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "rm"]);
    let head = resolve_head_commit(&repo.dir).await.expect("head");
    let subdir = repo.dir.join("src");
    let rules = rules_of(&verdict_for(&subdir, &repo.base, &head).await);
    assert!(
        rules.contains(&(
            "deleted_test_file".to_string(),
            "tests/one_test.rs".to_string()
        )),
        "{rules:?}"
    );
}

#[tokio::test]
async fn gate_ignores_git_replace_refs() {
    let (_temp, repo) = gate_repo().await;
    let clean = repo
        .commit(|dir| write(dir, "src/lib.rs", "pub fn one() -> u32 { 11 }\n"))
        .await;
    git(&repo.dir, &["checkout", "-q", "-b", "weak", &repo.base]);
    fs::remove_file(repo.dir.join("tests/one_test.rs")).expect("rm");
    git(&repo.dir, &["add", "-A"]);
    git(&repo.dir, &["commit", "-qm", "weaken"]);
    let weak = resolve_head_commit(&repo.dir).await.expect("head");
    git(&repo.dir, &["replace", &weak, &clean]);
    let rules = rules_of(&verdict_for(&repo.dir, &repo.base, &weak).await);
    assert!(
        rules.contains(&(
            "deleted_test_file".to_string(),
            "tests/one_test.rs".to_string()
        )),
        "{rules:?}"
    );
}

#[tokio::test]
async fn gate_rejects_oversized_git_output_instead_of_buffering_it() {
    let (_temp, repo) = gate_repo().await;
    let line = "x".repeat(79) + "\n";
    let body = line.repeat(17 * 1024 * 1024 / 80 + 1);
    let head = repo.commit(|dir| write(dir, "src/huge.rs", &body)).await;
    let result = commit_diff(&repo.dir, &repo.base, &head).await;
    assert_eq!(result, Err(GitDiffError::TooLarge));
}

#[tokio::test]
async fn gate_caps_the_violation_list_kept_in_the_receipt() {
    let (_temp, repo) = gate_repo().await;
    let added = repo
        .commit(|dir| {
            for i in 0..(MAX_VIOLATIONS_IN_RECEIPT + 10) {
                write(
                    dir,
                    &format!("tests/bulk_{i}_test.rs"),
                    "#[test]\nfn b() {}\n",
                );
            }
        })
        .await;
    git(&repo.dir, &["rm", "-q", "-r", "tests"]);
    git(&repo.dir, &["commit", "-qm", "rm all"]);
    let removed = resolve_head_commit(&repo.dir).await.expect("head");
    match verdict_for(&repo.dir, &added, &removed).await {
        TamperOutcome::Rejected { violations, .. } => {
            assert_eq!(
                violations["items"].as_array().expect("items").len(),
                MAX_VIOLATIONS_IN_RECEIPT
            );
            assert!(
                violations["total"].as_u64().expect("total") > MAX_VIOLATIONS_IN_RECEIPT as u64
            );
        }
        other => panic!("expected rejection: {other:?}"),
    }
}

#[tokio::test]
async fn gate_maps_pattern_budget_and_invalid_commit_to_distinct_rejections() {
    let hostile = format!("{} ://", "a".repeat(1_000_000));
    let unified = format!(
        "diff --git a/app/yarn.lock b/app/yarn.lock\n--- a/app/yarn.lock\n+++ b/app/yarn.lock\n@@ -0,0 +1,1 @@\n+{hostile}\n"
    );
    let diff = CommitDiff {
        unified,
        changed_files: vec![ChangedFile {
            path: "app/yarn.lock".to_string(),
            status: ChangedFileStatus::Modified,
            previous_path: None,
        }],
    };
    let sha = "a".repeat(40);
    match evaluate_completion_tamper(&diff, &sha, &sha) {
        TamperOutcome::Rejected {
            reason,
            verdict_sha256,
            ..
        } => {
            assert_eq!(reason, "tamper_pattern_budget_exceeded");
            assert!(verdict_sha256.is_none());
        }
        other => panic!("expected rejection, got {other:?}"),
    }
    match evaluate_completion_tamper(&diff, "not-a-commit", &sha) {
        TamperOutcome::Rejected { reason, .. } => assert_eq!(reason, "tamper_input_invalid"),
        other => panic!("expected rejection, got {other:?}"),
    }
}

#[test]
fn js_number_formatting_follows_the_ecmascript_tie_rule() {
    use af_desk_server::features::af_cli::js_json::number_to_js;
    assert_eq!(
        number_to_js(f64::from_bits(0x4265e5006f28e100)),
        "752290593095.0312"
    );
    assert_eq!(
        number_to_js(f64::from_bits(0x43043cf6c7f44d22)),
        "712066268563876.2"
    );
    assert_eq!(number_to_js(0.1), "0.1");
    assert_eq!(number_to_js(5e-324), "5e-324");
}

#[test]
fn git_program_falls_back_to_the_captured_path_only_when_the_fixed_path_lacks_git() {
    let temp = Temp::new();
    let fixed = temp.0.join("fixed");
    let original = temp.0.join("original");
    fs::create_dir_all(&fixed).expect("fixed dir");
    fs::create_dir_all(&original).expect("original dir");
    let fake = original.join("git");
    fs::write(&fake, "#!/bin/sh\n").expect("fake git");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    let original_os = original.as_os_str();
    assert_eq!(
        resolve_git_program(fixed.to_str().expect("utf8"), Some(original_os)),
        Some(fake.clone())
    );
    let fixed_git = fixed.join("git");
    fs::write(&fixed_git, "#!/bin/sh\n").expect("fixed git");
    fs::set_permissions(&fixed_git, fs::Permissions::from_mode(0o755)).expect("chmod");
    assert_eq!(
        resolve_git_program(fixed.to_str().expect("utf8"), Some(original_os)),
        Some(fixed_git)
    );
    assert_eq!(
        resolve_git_program(fixed.join("none").to_str().expect("utf8"), None),
        None
    );
}

#[tokio::test]
async fn safe_directory_is_scoped_to_the_worktree_root_of_a_subdirectory_project() {
    let (_temp, repo) = gate_repo().await;
    let canonical = fs::canonicalize(&repo.dir).expect("canonical");
    assert_eq!(worktree_root(&repo.dir.join("src")), canonical);
    assert_eq!(worktree_root(&repo.dir), canonical);
}

#[tokio::test]
async fn create_rejects_done_verified() {
    let rig = Rig::new().await;
    let result = rig.db.create_af_delegation(&CreateAfDelegationInput {
        delegation_id: Some("del-direct-done".to_string()),
        request_id: "99999999-9999-4999-8999-999999999999".to_string(),
        bot_id: "bot-seal".to_string(),
        run_id: "room:room-seal:card-done".to_string(),
        step_id: "af_delegate:done".to_string(),
        repo_id: "proj-seal".to_string(),
        task: "direct".to_string(),
        taint: false,
        af_run_id: None,
        status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
        receipt_json: None,
    });
    assert!(result.is_err());
}

#[tokio::test]
async fn user_cancel_still_sends_af_abort_when_the_db_update_fails() {
    let rig = Rig::new().await;
    FakeAf::new(&rig.repo.base, Some(&rig.repo.base)).install(&rig.root);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch(
            "CREATE TRIGGER nd_wp13b_block_cancel BEFORE UPDATE ON af_delegations
             WHEN NEW.status = 'CANCELLED'
             BEGIN SELECT RAISE(ABORT, 'cancel injected failure'); END;",
        )
        .expect("install trigger");
    let err = abort_af_delegation_best_effort(
        &rig.db,
        &Arc::new(Batch4State::default()),
        &rig.root.join("data"),
        &rig.repo.dir,
        &rig.delegation_id,
        AF_RUN,
        "user_cancelled",
    )
    .await
    .expect_err("DB update failure must propagate from abort_af_delegation_best_effort");
    assert!(err.to_string().contains("cancel injected failure"), "{err}");
    assert_eq!(rig.record().status, AF_DELEGATION_STATUS_RUNNING);
    assert_eq!(abort_calls(&rig.root), 1);
}

async fn boot_retry_outcome(abort_exit: i32, drop_project_dir: bool) -> serde_json::Value {
    let rig = Rig::new().await;
    let mut fake = FakeAf::new(&rig.repo.base, Some(&rig.repo.base));
    fake.abort_exit = abort_exit;
    fake.install(&rig.root);
    rig.db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "terminalStatus": "cancelled", "afAbort": "pending" })),
        })
        .expect("cancel with pending abort");
    if drop_project_dir {
        Connection::open(&rig.db_path)
            .expect("open sqlite")
            .execute(
                "UPDATE projects SET path = '/nonexistent-nd-wp13b' WHERE id = 'proj-seal'",
                [],
            )
            .expect("repoint project");
    }
    af_desk_server::features::af_cli::delegation::resume_active_af_delegations_on_boot(
        Arc::clone(&rig.db),
        Arc::new(Batch4State::default()),
        rig.root.join("data"),
        None,
    );
    for _ in 0..200 {
        let receipt = rig.record().receipt_json.expect("receipt");
        if receipt["afAbort"] != "pending" {
            return receipt;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("pending abort was never resolved");
}

#[tokio::test]
async fn boot_retries_a_pending_abort_once_and_records_the_outcome() {
    assert_eq!(boot_retry_outcome(0, false).await["afAbort"], "ok");
    let failed = boot_retry_outcome(3, false).await;
    assert_eq!(failed["afAbort"], "failed");
    assert_eq!(failed["afAbortReason"], "af_abort_failed");
    let unknown = boot_retry_outcome(0, true).await;
    assert_eq!(unknown["afAbort"], "unknown");
    assert_eq!(unknown["afAbortReason"], "project_path_unavailable");
}

#[tokio::test]
async fn boot_retry_marks_unknown_only_on_not_found_and_preserves_pending_on_transient_db_error() {
    let rig_not_found = Rig::new().await;
    FakeAf::new(&rig_not_found.repo.base, Some(&rig_not_found.repo.base))
        .install(&rig_not_found.root);
    rig_not_found
        .db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig_not_found.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "terminalStatus": "cancelled", "afAbort": "pending" })),
        })
        .expect("cancel with pending abort");
    rig_not_found
        .db
        .with_conn(|conn| {
            conn.execute("PRAGMA foreign_keys = OFF;", [])?;
            conn.execute("DELETE FROM projects WHERE id = 'proj-seal'", [])?;
            Ok(())
        })
        .expect("delete project row");
    af_desk_server::features::af_cli::delegation::resume_active_af_delegations_on_boot(
        Arc::clone(&rig_not_found.db),
        Arc::new(Batch4State::default()),
        rig_not_found.root.join("data"),
        None,
    );
    for _ in 0..200 {
        let receipt = rig_not_found.record().receipt_json.expect("receipt");
        if receipt["afAbort"] != "pending" {
            assert_eq!(receipt["afAbort"], "unknown");
            assert_eq!(receipt["afAbortReason"], "af_abort_target_unavailable");
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let not_found_receipt = rig_not_found.record().receipt_json.expect("receipt");
    assert_eq!(not_found_receipt["afAbort"], "unknown");
    assert_eq!(
        not_found_receipt["afAbortReason"],
        "af_abort_target_unavailable"
    );
    assert_eq!(abort_calls(&rig_not_found.root), 0);

    let rig_transient = Rig::new().await;
    FakeAf::new(&rig_transient.repo.base, Some(&rig_transient.repo.base))
        .install(&rig_transient.root);
    rig_transient
        .db
        .update_af_delegation_status(&af_desk_db::UpdateAfDelegationStatusInput {
            delegation_id: rig_transient.delegation_id.clone(),
            status: AF_DELEGATION_STATUS_CANCELLED.to_string(),
            af_run_id: Some(AF_RUN.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "terminalStatus": "cancelled", "afAbort": "pending" })),
        })
        .expect("cancel with pending abort");
    assert_eq!(
        rig_transient
            .db
            .with_read_conn(|conn| Ok(
                conn.query_row("PRAGMA query_only;", [], |r| r.get::<_, i64>(0))?
            ))
            .expect("read pool query_only"),
        1
    );
    let query_blocked = Arc::new(AtomicU64::new(0));
    let query_blocked_clone = Arc::clone(&query_blocked);
    let fail_hit = Arc::new(Notify::new());
    let fail_hit_clone = Arc::clone(&fail_hit);
    let fail_hits = Arc::new(AtomicU64::new(0));
    let fail_hits_clone = Arc::clone(&fail_hits);
    rig_transient
        .db
        .add_test_conn_hook(move |conn| {
            let query_blocked_cb = Arc::clone(&query_blocked_clone);
            let fail_hit_cb = Arc::clone(&fail_hit_clone);
            let fail_hits_cb = Arc::clone(&fail_hits_clone);
            conn.create_scalar_function(
                "nd_wp13b_query_fail",
                0,
                FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_INNOCUOUS,
                move |_| -> af_desk_db::rusqlite::Result<i64> {
                    if query_blocked_cb.load(Ordering::Acquire) > 0 {
                        fail_hits_cb.fetch_add(1, Ordering::AcqRel);
                        fail_hit_cb.notify_one();
                        Err(af_desk_db::rusqlite::Error::UserFunctionError(
                            std::io::Error::other("transient db read error").into(),
                        ))
                    } else {
                        Ok(1_i64)
                    }
                },
            )?;
            Ok(())
        })
        .expect("register transient query scalar on all connections");
    rig_transient
        .db
        .with_conn(|conn| {
            conn.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 ALTER TABLE projects RENAME TO projects_hidden;
                 CREATE VIEW projects AS SELECT * FROM projects_hidden WHERE nd_wp13b_query_fail() = 1;",
            )?;
            Ok(())
        })
        .expect("install transient query view");
    query_blocked.store(1, Ordering::Release);
    af_desk_server::features::af_cli::delegation::resume_active_af_delegations_on_boot(
        Arc::clone(&rig_transient.db),
        Arc::new(Batch4State::default()),
        rig_transient.root.join("data"),
        None,
    );
    tokio::time::timeout(Duration::from_secs(5), fail_hit.notified())
        .await
        .expect("query fail scalar should interrupt transient query");
    assert!(fail_hits.load(Ordering::Acquire) >= 1);
    tokio::time::sleep(Duration::from_millis(50)).await;
    query_blocked.store(0, Ordering::Release);
    let receipt = rig_transient.record().receipt_json.expect("receipt");
    assert_eq!(receipt["afAbort"], "pending", "{receipt}");
    assert_eq!(abort_calls(&rig_transient.root), 0);
    af_desk_server::features::af_cli::delegation::resume_active_af_delegations_on_boot(
        Arc::clone(&rig_transient.db),
        Arc::new(Batch4State::default()),
        rig_transient.root.join("data"),
        None,
    );
    for _ in 0..200 {
        let updated = rig_transient.record().receipt_json.expect("receipt");
        if updated["afAbort"] != "pending" {
            assert_eq!(updated["afAbort"], "ok", "{updated}");
            assert_eq!(abort_calls(&rig_transient.root), 1);
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("pending abort did not recover after transient DB error cleared");
}

#[tokio::test]
async fn estop_during_finalize_retries_blocks_the_completion_write() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 12 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    let trigger_hit = Arc::new(Notify::new());
    let trigger_hit_cb = Arc::clone(&trigger_hit);
    let trigger_calls = Arc::new(AtomicU64::new(0));
    let trigger_calls_cb = Arc::clone(&trigger_calls);
    rig.db
        .with_conn(|conn| {
            conn.create_scalar_function(
                "nd_wp13b_trigger_hit",
                0,
                FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_INNOCUOUS,
                move |_| {
                    trigger_calls_cb.fetch_add(1, Ordering::AcqRel);
                    trigger_hit_cb.notify_one();
                    Ok(1_i64)
                },
            )?;
            conn.execute_batch(
                "CREATE TRIGGER nd_wp13b_block_seal BEFORE INSERT ON af_run_seals
                 BEGIN SELECT CASE WHEN nd_wp13b_trigger_hit() = 1 THEN RAISE(ABORT, 'seal insert injected failure') END; END;",
            )?;
            Ok(())
        })
        .expect("install trigger");
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let mut ctx = rig.context();
    ctx.shutdown_rx = Some(stop_rx);
    let poller = tokio::spawn(poll_af_delegation_until_terminal(
        ctx,
        Duration::from_millis(20),
        Duration::from_secs(60),
        Duration::from_secs(20),
    ));
    tokio::time::timeout(Duration::from_secs(10), trigger_hit.notified())
        .await
        .expect("wait for seal insert trigger fire");
    assert!(trigger_calls.load(Ordering::Acquire) >= 1);
    rig.db.set_estop(true).expect("estop");
    rig.db
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER nd_wp13b_block_seal;")?;
            Ok(())
        })
        .expect("drop trigger");
    tokio::time::sleep(Duration::from_millis(350)).await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_RUNNING, "{record:?}");
    assert_eq!(rig.seal_count(), 0);
    stop_tx.send(true).expect("stop");
    let _ = tokio::time::timeout(Duration::from_secs(10), poller).await;
}

#[tokio::test]
async fn poller_stops_when_the_delegation_row_disappears() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 13 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch("PRAGMA foreign_keys = OFF; DELETE FROM af_delegations;")
        .expect("delete row");
    rig.poll().await;
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn persistent_failed_finalize_reaches_the_unobservable_cap() {
    let rig = Rig::new().await;
    let mut fake = FakeAf::new(&rig.repo.base, Some(&rig.repo.base));
    fake.board_desired = "failed".to_string();
    fake.install(&rig.root);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch(
            "CREATE TRIGGER nd_wp13b_block_failed BEFORE UPDATE ON af_delegations
             WHEN NEW.status = 'FAILED' AND NEW.receipt_json NOT LIKE '%delegation_persist_failed%'
             BEGIN SELECT RAISE(ABORT, 'failed injected failure'); END;",
        )
        .expect("install trigger");
    rig.poll_with(Duration::from_millis(500)).await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_FAILED, "{record:?}");
    assert_eq!(
        record.receipt_json.expect("receipt")["reason"],
        "delegation_persist_failed"
    );
}

#[tokio::test]
async fn poller_stops_when_the_row_vanishes_during_finalize() {
    let rig = Rig::new().await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 14 }\n"))
        .await;
    FakeAf::new(&head, Some(&rig.repo.base)).install(&rig.root);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch(
            "CREATE TRIGGER nd_wp13b_vanish AFTER UPDATE ON af_delegations
             WHEN NEW.status = 'DONE_VERIFIED'
             BEGIN DELETE FROM af_delegations WHERE delegation_id = NEW.delegation_id; END;",
        )
        .expect("install trigger");
    rig.poll().await;
    assert_eq!(rig.seal_count(), 0);
}
