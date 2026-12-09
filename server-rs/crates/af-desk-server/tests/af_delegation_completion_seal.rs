#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_desk_db::rusqlite::Connection;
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
use af_desk_server::features::af_cli::tamper_verdict_gate::{
    CommitDiff, TamperOutcome, commit_diff, evaluate_completion_tamper, resolve_head_commit,
};
use af_tamper_verdict::{ChangedFile, ChangedFileStatus};
use serde_json::{Value, json};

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
    let status = Command::new("git")
        .args(["-c", "commit.gpgsign=false"])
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

fn fake_af(root: &Path, head: &str, abort_exit: i32) -> PathBuf {
    let path = root.join("fake-af.sh");
    let script = format!(
        r#"#!/bin/sh
set -u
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
  exit {abort_exit}
fi
if [ "$mode" = summary ]; then
  printf '%s\n' '{{"summary":{{"sha":"{head}","verify":[{{"cmd":"cargo test","ok":true}}]}}}}'
  exit 0
fi
if [ "$mode" = watch ]; then
  printf '%s\n' '{RUN_DONE_LINE}'
  exit 0
fi
printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"{AF_RUN}","desired":"done","branch":"af/seal","worktree":"/tmp/wt-seal"}}]}}\n' "$proj"
"#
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

struct Rig {
    _temp: Temp,
    root: PathBuf,
    repo: Repo,
    db: Arc<DeskDb>,
    delegation_id: String,
    db_path: PathBuf,
}

impl Rig {
    async fn new(base_in_receipt: Option<&str>) -> Self {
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
        let receipt = base_in_receipt
            .map(|base| json!({ "baseCommit": base }))
            .unwrap_or_else(|| json!({}));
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
                receipt_json: Some(receipt),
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

    fn seed_base(&mut self) {
        let base = self.repo.base.clone();
        self.set_receipt(json!({ "baseCommit": base }));
    }

    fn set_receipt(&self, receipt: Value) {
        let conn = Connection::open(&self.db_path).expect("open sqlite");
        conn.execute(
            "UPDATE af_delegations SET receipt_json = ?1 WHERE delegation_id = ?2",
            (receipt.to_string(), &self.delegation_id),
        )
        .expect("set receipt");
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

    async fn poll(&self) {
        tokio::time::timeout(
            Duration::from_secs(30),
            poll_af_delegation_until_terminal(
                self.context(),
                Duration::from_millis(20),
                Duration::from_secs(60),
                Duration::from_secs(20),
            ),
        )
        .await
        .expect("poller must settle");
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
}

async fn settled(edit: impl FnOnce(&Path)) -> Rig {
    let mut rig = Rig::new(None).await;
    rig.seed_base();
    let head = rig.repo.commit(edit).await;
    fake_af(&rig.root, &head, 0);
    rig.poll().await;
    rig
}

fn violation_rules(record: &AfDelegationRecord) -> Vec<String> {
    record
        .receipt_json
        .as_ref()
        .and_then(|r| r.get("violations"))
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
    let rig = settled(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 2 }\n")).await;
    let record = rig.record();
    assert_eq!(
        record.status, AF_DELEGATION_STATUS_DONE_VERIFIED,
        "{record:?}"
    );
    let receipt = record.receipt_json.clone().expect("receipt");
    let head = receipt["headCommitSha"].as_str().expect("head").to_string();
    let run_done = sha256_hex_utf8(RUN_DONE_LINE);
    let scope = sha256_hex_utf8(r#"[{"cmd":"cargo test","ok":true}]"#);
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
    assert_ne!(
        record.receipt_json.expect("receipt")["runDoneVerified"],
        false
    );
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

#[tokio::test]
async fn missing_base_commit_is_failed_not_passed() {
    let rig = Rig::new(None).await;
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 3 }\n"))
        .await;
    fake_af(&rig.root, &head, 0);
    rig.poll().await;
    assert_failed_without_seal(&rig, "tamper_base_unavailable");
}

#[tokio::test]
async fn unreadable_diff_is_failed_not_passed() {
    let mut rig = Rig::new(None).await;
    rig.seed_base();
    rig.repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 4 }\n"))
        .await;
    fake_af(&rig.root, &"1".repeat(40), 0);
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
async fn failed_seal_insert_rolls_back_done_verified() {
    let mut rig = Rig::new(None).await;
    rig.seed_base();
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 6 }\n"))
        .await;
    fake_af(&rig.root, &head, 0);
    Connection::open(&rig.db_path)
        .expect("open sqlite")
        .execute_batch(
            "CREATE TRIGGER nd_wp13b_block_seal BEFORE INSERT ON af_run_seals
             BEGIN SELECT RAISE(ABORT, 'seal insert injected failure'); END;",
        )
        .expect("install trigger");
    rig.poll().await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_RUNNING, "{record:?}");
    assert!(record.tamper_verdict_sha256.is_none());
    assert!(record.run_done_event_sha256.is_none());
    assert_eq!(rig.seal_count(), 0);
}

#[tokio::test]
async fn cancelled_row_is_not_rewritten_by_a_late_completion() {
    let rig = Rig::new(None).await;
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
async fn poller_leaves_a_cancelled_row_untouched() {
    let mut rig = Rig::new(None).await;
    rig.seed_base();
    let head = rig
        .repo
        .commit(|repo| write(repo, "src/lib.rs", "pub fn one() -> u32 { 7 }\n"))
        .await;
    fake_af(&rig.root, &head, 0);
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

#[tokio::test]
async fn failed_af_abort_after_user_cancel_is_recorded() {
    let rig = Rig::new(None).await;
    fake_af(&rig.root, &rig.repo.base, 3);
    abort_af_delegation_best_effort(
        &rig.db,
        &Arc::new(Batch4State::default()),
        &rig.root.join("data"),
        &rig.repo.dir,
        &rig.delegation_id,
        AF_RUN,
        "user_cancelled",
    )
    .await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_CANCELLED);
    let receipt = record.receipt_json.expect("receipt");
    assert_eq!(receipt["afAbort"], "failed", "{receipt}");
    assert_eq!(receipt["afAbortReason"], "af_abort_failed");
    assert_eq!(receipt["terminalStatus"], "cancelled");
}

#[tokio::test]
async fn successful_af_abort_records_no_failure() {
    let rig = Rig::new(None).await;
    fake_af(&rig.root, &rig.repo.base, 0);
    abort_af_delegation_best_effort(
        &rig.db,
        &Arc::new(Batch4State::default()),
        &rig.root.join("data"),
        &rig.repo.dir,
        &rig.delegation_id,
        AF_RUN,
        "user_cancelled",
    )
    .await;
    let record = rig.record();
    assert_eq!(record.status, AF_DELEGATION_STATUS_CANCELLED);
    assert!(
        record
            .receipt_json
            .expect("receipt")
            .get("afAbort")
            .is_none()
    );
}

async fn gate_repo() -> (Temp, Repo) {
    let temp = Temp::new();
    let repo = Repo::new(&temp.0).await;
    (temp, repo)
}

fn rules_of(outcome: &TamperOutcome) -> Vec<(String, String)> {
    match outcome {
        TamperOutcome::Rejected { violations, .. } => violations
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
    let diff = commit_diff(&repo.dir, &repo.base, &head)
        .await
        .expect("diff");
    match evaluate_completion_tamper(&diff, &repo.base, &head) {
        TamperOutcome::Passed(verdict) => assert!(verdict.violations().is_empty()),
        other => panic!("expected pass, got {other:?}"),
    }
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
    let removed = {
        let dir = repo.dir.clone();
        fs::remove_file(dir.join("src/a b c.test.ts")).expect("rm");
        fs::remove_file(dir.join("pkg/test_한.py")).expect("rm");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-qm", "rm"]);
        resolve_head_commit(&dir).await.expect("head")
    };
    let diff = commit_diff(&repo.dir, &added, &removed)
        .await
        .expect("diff");
    let rules = rules_of(&evaluate_completion_tamper(&diff, &added, &removed));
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
    let diff = commit_diff(&repo.dir, &repo.base, &head)
        .await
        .expect("diff");
    let rules = rules_of(&evaluate_completion_tamper(&diff, &repo.base, &head));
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
