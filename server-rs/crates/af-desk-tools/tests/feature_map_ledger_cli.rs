use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};

static FIXTURE_SEQ: AtomicU64 = AtomicU64::new(1);

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

struct TempRepo {
    path: PathBuf,
}

impl TempRepo {
    fn new(label: &str) -> Self {
        let seq = FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "af-pr12-ledger-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp repo");
        Self { path: dir }
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let full = self.path.join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).expect("create parent dirs");
        }
        fs::write(&full, content).expect("write fixture file");
        full
    }
}

impl Drop for TempRepo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn seed_minimal_repo(tmp: &TempRepo, capability_state: &str) {
    tmp.write(
        "app/apps/web/src/components/sample.tsx",
        r#"export function Sample() { return <div data-testid="sample-btn" data-testid2="hidden-panel" />; }"#,
    );
    tmp.write(
        "app/apps/web/src/components/hidden.tsx",
        r#"export function Hidden() { return <div data-testid="hidden-panel" />; }"#,
    );
    tmp.write(
        "experiments/desk-gpui/crates/desk-gpui/src/sample.rs",
        r#"fn sample() { let _ = div().id("gpui-sample"); }"#,
    );
    tmp.write(
        "mobile/ios/Sources/Sample.swift",
        r#"let a = accessibilityIdentifier("ios-sample")"#,
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/routes_wave0.rs",
        r#"fn routes(path: &str) -> bool { path == "/api/sample" }"#,
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/auth.rs",
        "pub fn is_cds_denied_path(path: &str) -> bool { path.starts_with(\"/api/mcp-marketplace\") }\n",
    );
    tmp.write(
        "server-rs/crates/af-desk-server/src/capability/misc.rs",
        &format!(
            "pub const ROWS: &[Row] = &[Row {{ capability: Capability::AfParallelReview, routes: &[], state: {capability_state}, }}];\n"
        ),
    );
    tmp.write(
        "tests/journeys/regression/x01-sample.journey.json",
        r#"{"id":"X01-sample","steps":[]}"#,
    );
    tmp.write(
        "tests/journeys-redlist/x99-red.journey.json",
        r#"{"id":"X99-red","steps":[]}"#,
    );
}

fn write_completion_report(
    tmp: &TempRepo,
    rel: &str,
    commands: Vec<Value>,
    redlist: Vec<Value>,
) -> PathBuf {
    let body = json!({
        "schemaVersion": 2,
        "commitSha": "0000000000000000000000000000000000000000",
        "treeSha": "0000000000000000000000000000000000000000",
        "baseRef": "origin/main",
        "baseSha": "0000000000000000000000000000000000000000",
        "environment": {
            "os": "macos",
            "arch": "aarch64",
            "rustcVersion": "rustc 1.90.0",
            "runnerBin": "af-journey-runner",
            "serverBin": "af-desk-server",
            "runnerBinSha256": null,
            "serverBinSha256": null
        },
        "runnerBinOverride": null,
        "serverBinOverride": null,
        "ciUnrunTestsPendingLines": 0,
        "policyModelOutputSha256": "0000000000000000000000000000000000000000000000000000000000000000",
        "redlistCount": redlist.len(),
        "normalizationRules": [],
        "commands": commands,
        "redlist": redlist,
        "summary": {
            "commandsTotal": commands.len(),
            "commandsPassed": commands.iter().filter(|c| c["exitCode"] == 0).count(),
            "commandsFailed": commands.iter().filter(|c| c["exitCode"] != 0 && c["status"] == "executed").count(),
            "commandsNotRun": commands.iter().filter(|c| c["status"] != "executed").count(),
            "journeysTotal": commands.len(),
            "journeysPassed": commands.iter().filter(|c| c["exitCode"] == 0).count(),
            "journeysFailed": commands.iter().filter(|c| c["exitCode"] != 0 && c["status"] == "executed").count(),
            "journeysNotRun": commands.iter().filter(|c| c["status"] != "executed").count(),
            "redlistCount": redlist.len(),
            "redlistStillRed": redlist.iter().filter(|r| r["outcome"] == "still_red").count(),
            "redlistUnexpectedPass": redlist.iter().filter(|r| r["outcome"] == "unexpected_pass").count(),
            "redlistHarnessError": redlist.iter().filter(|r| r["outcome"] == "harness_error").count(),
            "redlistNotRun": redlist.iter().filter(|r| r["outcome"] == "not_run").count()
        }
    });
    tmp.write(
        rel,
        &serde_json::to_string_pretty(&body).expect("serialize report"),
    )
}

fn run_check(args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_af-feature-map-check");
    Command::new(bin)
        .args(args)
        .output()
        .expect("run af-feature-map-check")
}

fn violation_codes(output: &Output) -> Vec<String> {
    let parsed: Value = serde_json::from_slice(&output.stdout).expect("valid json output");
    parsed["ledger"]["violations"]
        .as_array()
        .expect("ledger.violations array")
        .iter()
        .filter_map(|v| v["code"].as_str().map(ToString::to_string))
        .collect()
}

fn base_map_header() -> &'static str {
    concat!(
        "# Sample Feature Map\n\n",
        "## 1. Core\n\n",
        "| Platform | Selector |\n",
        "|---|---|\n",
        "| Web | `testid:sample-btn` |\n",
        "| GPUI | `gpui-id:gpui-sample` |\n",
        "| iOS | `ios-id:ios-sample` |\n",
        "| Server API | `api:/api/sample` |\n\n",
    )
}

fn init_clean_git_repo(repo: &Path) -> (String, String) {
    run_git(repo, &["init", "-q"]);
    run_git(repo, &["config", "user.email", "test@example.com"]);
    run_git(repo, &["config", "user.name", "Test"]);
    run_git(repo, &["add", "."]);
    run_git(
        repo,
        &[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--no-verify",
            "-q",
            "-m",
            "fixture commit",
        ],
    );
    let head = run_git(repo, &["rev-parse", "HEAD"]);
    let tree = run_git(repo, &["rev-parse", "HEAD^{tree}"]);
    (head, tree)
}

#[test]
fn block_mode_passes_clean_ledger_with_passing_report_redlist_and_hidden() {
    let tmp = TempRepo::new("clean-block");
    let report_holder = TempRepo::new("clean-block-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 2. Review\n\n",
            "| Platform | Selector |\n",
            "|---|---|\n",
            "| Web | `testid:hidden-panel` (hidden: `af.parallel_review`) |\n\n",
            "## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
            "| X99 빨간목록 | 단언 | `api:/api/sample` | `redlist` | `X99-red` |\n\n",
            "### 10.1 숨김 표면\n\n",
            "| 기능 | 능력 표지 ID | 숨긴 선택자 | 근거 | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 리뷰 패널 | `af.parallel_review` | `testid:hidden-panel` (hidden: `af.parallel_review`) | ADR | `hidden` |\n\n",
            "### 10.3 모바일 숨김\n\n",
            "| 항목 | 플랫폼 | 처리·근거 | ADR | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 봇별 MCP 토글 | Android · iOS | `server-rs/crates/af-desk-server/src/auth.rs:1` 모바일 쓰기 403 차단 | ADR | `hidden` (서버 모바일 쓰기 403) |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![json!({
            "path": "tests/journeys-redlist/x99-red.journey.json",
            "command": "af-journey-runner run --expect-fail",
            "exitCode": 0,
            "outcome": "still_red",
            "logSha256": "def"
        })],
    );

    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert!(
        out.status.success(),
        "clean block mode must pass: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(parsed["ok"], Value::Bool(true));
    assert_eq!(parsed["ledger"]["effectRowsChecked"], json!(2));
    assert_eq!(parsed["ledger"]["hiddenRowsChecked"], json!(2));
    assert_eq!(
        parsed["ledger"]["completionReportLoaded"],
        Value::Bool(true)
    );
    assert!(violation_codes(&out).is_empty());
}

#[test]
fn effect_column_violations_warn_exit_0_and_block_exit_1() {
    let tmp = TempRepo::new("effect-violations");
    let report_holder = TempRepo::new("effect-violations-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| E1 없음 | 단언 | `api:/api/sample` | `pass` | `-` |\n",
            "| E2 파일없음 | 단언 | `api:/api/sample` | `pass` | `X404-missing` |\n",
            "| E3 실패여정 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
            "| E4 레드리스트통과 | 단언 | `api:/api/sample` | `redlist` | `X99-red` |\n",
            "| E5 낡은레드리스트 | 단언 | `api:/api/sample` | `redlist` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 1,
            "logSha256": "abc"
        })],
        vec![json!({
            "path": "tests/journeys-redlist/x99-red.journey.json",
            "command": "af-journey-runner run --expect-fail",
            "exitCode": 1,
            "outcome": "unexpected_pass",
            "logSha256": "def"
        })],
    );

    let warn_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert!(
        warn_out.status.success(),
        "warn mode must exit 0 even with ledger violations: {}",
        String::from_utf8_lossy(&warn_out.stderr)
    );
    let warn_codes = violation_codes(&warn_out);
    for expected in [
        "missing_effect_journey",
        "missing_journey_file",
        "journey_failed",
        "redlist_unexpected_pass",
        "stale_redlist_status",
    ] {
        assert!(
            warn_codes.iter().any(|c| c == expected),
            "warn mode missing {expected}: {warn_codes:?}"
        );
    }

    let block_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(block_out.status.code(), Some(1));
    let parsed: Value = serde_json::from_slice(&block_out.stdout).expect("json");
    assert_eq!(parsed["ok"], Value::Bool(false));
    assert_eq!(violation_codes(&block_out), warn_codes);
}

#[test]
fn missing_completion_report_warns_in_warn_mode_and_fails_in_block_mode() {
    let tmp = TempRepo::new("no-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);

    let warn_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
    ]);
    assert!(warn_out.status.success());
    assert!(
        violation_codes(&warn_out)
            .iter()
            .any(|c| c == "missing_completion_report")
    );

    let block_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
    ]);
    assert_eq!(block_out.status.code(), Some(1));
    assert!(
        violation_codes(&block_out)
            .iter()
            .any(|c| c == "missing_completion_report")
    );
}

#[test]
fn hidden_marker_violations_are_detected_across_map_and_server_registry() {
    let tmp = TempRepo::new("hidden-violations");
    let report_holder = TempRepo::new("hidden-violations-report");
    seed_minimal_repo(&tmp, "available");
    let map = format!(
        concat!(
            "{}## 2. Review\n\n",
            "| Platform | Selector |\n",
            "|---|---|\n",
            "| Web | `testid:hidden-panel` (hidden: `af.effort_max`) |\n\n",
            "## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n\n",
            "### 10.1 숨김 표면\n\n",
            "| 기능 | 능력 표지 ID | 숨긴 선택자 | 근거 | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 리뷰 패널 | `af.parallel_review` | `testid:hidden-panel` | ADR | `hidden` |\n",
            "| 미등록 표지 | `unknown.fake_cap` | `testid:hidden-panel` (hidden: `unknown.fake_cap`) | ADR | `hidden` |\n\n",
            "### 10.3 모바일 숨김\n\n",
            "| 항목 | 플랫폼 | 처리·근거 | ADR | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 근거없는 숨김 | Android | 파일 근거 없음 | ADR | `hidden` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );

    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let codes = violation_codes(&out);
    for expected in [
        "hidden_capability_not_disabled",
        "hidden_missing_annotation",
        "hidden_unknown_capability",
        "hidden_not_in_ledger",
        "hidden_missing_capability",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "expected {expected} in {codes:?}"
        );
    }
}

#[test]
fn real_repo_warn_mode_verifies_ledger_and_hidden_surfaces() {
    let root = repo_root();
    let out = run_check(&[
        "--repo-root",
        &root.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
    ]);
    assert!(
        out.status.success(),
        "real repo warn mode must exit 0: stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let parsed: Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(parsed["ok"], Value::Bool(true));
    assert_eq!(parsed["ledger"]["ledgerTableFound"], Value::Bool(true));
    assert!(
        parsed["ledger"]["effectRowsChecked"].as_u64().unwrap_or(0) >= 8,
        "expected >= 8 §10 promise rows: {}",
        parsed["ledger"]
    );
    let feature_map = fs::read_to_string(root.join("docs/qa/desk-feature-map.md"))
        .expect("read docs/qa/desk-feature-map.md");
    let mut section = "";
    let mut listed_hidden_rows = Vec::new();
    for line in feature_map.lines() {
        if line.starts_with("## ") || line.starts_with("### ") {
            section = line.split_whitespace().nth(1).unwrap_or("");
            continue;
        }
        if !section.starts_with("10.") {
            continue;
        }
        let Some(row) = line
            .trim()
            .strip_prefix('|')
            .and_then(|rest| rest.strip_suffix('|'))
        else {
            continue;
        };
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        if cells.iter().any(|cell| cell.starts_with("`hidden`")) {
            let name = cells
                .get(1)
                .filter(|cell| cell.starts_with('`'))
                .unwrap_or(&cells[0]);
            listed_hidden_rows.push(format!("{section} {name}"));
        }
    }
    listed_hidden_rows.sort();
    let expected_hidden_rows = [
        "10.1 `af.parallel_review`",
        "10.1 `af.unverified_start_models`",
        "10.2 `af.parallel_review`",
        "10.2 `af.unverified_start_models`",
        "10.3 봇별 MCP 연결 토글",
    ];
    assert_eq!(
        listed_hidden_rows, expected_hidden_rows,
        "§10의 숨김 줄이 달라졌어요. 연결을 끝냈으면 이 목록에서도 빼세요. 새로 숨겼으면 이 목록에 더하세요."
    );
    assert_eq!(
        parsed["ledger"]["hiddenRowsChecked"].as_u64(),
        Some(expected_hidden_rows.len() as u64),
        "every hidden row listed in §10 must be checked: {}",
        parsed["ledger"]
    );
    let hidden_violations: Vec<&Value> = parsed["ledger"]["violations"]
        .as_array()
        .expect("violations")
        .iter()
        .filter(|v| v["code"].as_str().is_some_and(|c| c.starts_with("hidden_")))
        .collect();
    assert!(
        hidden_violations.is_empty(),
        "real repo §10 hidden surfaces must have 0 hidden_* violations: {hidden_violations:?}"
    );
}

fn run_git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write_bound_completion_report(
    tmp: &TempRepo,
    rel: &str,
    commit_sha: &str,
    tree_sha: &str,
    commands: Vec<Value>,
    redlist: Vec<Value>,
) -> PathBuf {
    let body = json!({
        "schemaVersion": 2,
        "commitSha": commit_sha,
        "treeSha": tree_sha,
        "baseRef": "origin/main",
        "baseSha": commit_sha,
        "environment": {
            "os": "macos",
            "arch": "aarch64",
            "rustcVersion": "rustc 1.90.0",
            "runnerBin": "af-journey-runner",
            "serverBin": "af-desk-server",
            "runnerBinSha256": null,
            "serverBinSha256": null
        },
        "runnerBinOverride": null,
        "serverBinOverride": null,
        "ciUnrunTestsPendingLines": 0,
        "policyModelOutputSha256": "0000000000000000000000000000000000000000000000000000000000000000",
        "redlistCount": redlist.len(),
        "normalizationRules": [],
        "commands": commands,
        "redlist": redlist,
        "summary": {
            "commandsTotal": commands.len(),
            "commandsPassed": commands.iter().filter(|c| c["exitCode"] == 0).count(),
            "commandsFailed": commands.iter().filter(|c| c["exitCode"] != 0 && c["status"] == "executed").count(),
            "commandsNotRun": commands.iter().filter(|c| c["status"] != "executed").count(),
            "journeysTotal": commands.len(),
            "journeysPassed": commands.iter().filter(|c| c["exitCode"] == 0).count(),
            "journeysFailed": commands.iter().filter(|c| c["exitCode"] != 0 && c["status"] == "executed").count(),
            "journeysNotRun": commands.iter().filter(|c| c["status"] != "executed").count(),
            "redlistCount": redlist.len(),
            "redlistStillRed": redlist.iter().filter(|r| r["outcome"] == "still_red").count(),
            "redlistUnexpectedPass": redlist.iter().filter(|r| r["outcome"] == "unexpected_pass").count(),
            "redlistHarnessError": redlist.iter().filter(|r| r["outcome"] == "harness_error").count(),
            "redlistNotRun": redlist.iter().filter(|r| r["outcome"] == "not_run").count()
        }
    });
    tmp.write(
        rel,
        &serde_json::to_string_pretty(&body).expect("serialize bound report"),
    )
}

#[test]
fn r1_stale_completion_report_in_git_repo_is_rejected_and_matching_head_passes() {
    let tmp = TempRepo::new("git-stale-report");
    let report_holder = TempRepo::new("git-stale-report-out");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);

    let (commit_a, tree_a) = init_clean_git_repo(&tmp.path);

    let cmds = vec![json!({
        "id": "journey:tests/journeys/regression/x01-sample.journey.json",
        "command": "af-journey-runner run",
        "status": "executed",
        "exitCode": 0,
        "logSha256": "abc"
    })];
    let rep_a = write_bound_completion_report(
        &report_holder,
        "report-a.json",
        &commit_a,
        &tree_a,
        cmds.clone(),
        vec![],
    );

    tmp.write("notes.txt", "commit B change\n");
    run_git(&tmp.path, &["add", "notes.txt"]);
    run_git(&tmp.path, &["commit", "-q", "-m", "commit B"]);
    let commit_b = run_git(&tmp.path, &["rev-parse", "HEAD"]);
    let tree_b = run_git(&tmp.path, &["rev-parse", "HEAD^{tree}"]);
    let rep_b = write_bound_completion_report(
        &report_holder,
        "report-b.json",
        &commit_b,
        &tree_b,
        cmds,
        vec![],
    );

    let stale_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep_a.display().to_string(),
    ]);
    assert_eq!(stale_out.status.code(), Some(1));
    assert!(
        violation_codes(&stale_out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "expected stale_completion_report, got {:?}",
        violation_codes(&stale_out)
    );

    let fresh_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep_b.display().to_string(),
    ]);
    assert!(
        fresh_out.status.success(),
        "matching HEAD completion report must pass: {}",
        String::from_utf8_lossy(&fresh_out.stdout)
    );
    assert!(violation_codes(&fresh_out).is_empty());
}

#[test]
fn r1_redlist_incomplete_outcomes_and_redlist_only_missing_report_fail_block() {
    let tmp = TempRepo::new("redlist-strict");
    seed_minimal_repo(&tmp, "disabled");
    tmp.write(
        "tests/journeys-redlist/x98-notrun.journey.json",
        r#"{"id":"X98-notrun","steps":[]}"#,
    );
    tmp.write(
        "tests/journeys-redlist/x97-harness.journey.json",
        r#"{"id":"X97-harness","steps":[]}"#,
    );
    tmp.write(
        "tests/journeys-redlist/x96-absent.journey.json",
        r#"{"id":"X96-absent","steps":[]}"#,
    );
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| R1 미실행 | 단언 | `api:/api/sample` | `redlist` | `X98-notrun` |\n",
            "| R2 하네스오류 | 단언 | `api:/api/sample` | `redlist` | `X97-harness` |\n",
            "| R3 보고서누락 | 단언 | `api:/api/sample` | `redlist` | `X96-absent` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);

    let no_rep = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
    ]);
    assert_eq!(no_rep.status.code(), Some(1));
    assert!(
        violation_codes(&no_rep)
            .iter()
            .any(|c| c == "missing_completion_report"),
        "redlist-only ledger without report must emit missing_completion_report: {:?}",
        violation_codes(&no_rep)
    );

    let report_holder = TempRepo::new("redlist-strict-report");
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![],
        vec![
            json!({
                "path": "tests/journeys-redlist/x98-notrun.journey.json",
                "command": "af-journey-runner run --expect-fail",
                "exitCode": null,
                "outcome": "not_run",
                "logSha256": "a"
            }),
            json!({
                "path": "tests/journeys-redlist/x97-harness.journey.json",
                "command": "af-journey-runner run --expect-fail",
                "exitCode": 2,
                "outcome": "harness_error",
                "logSha256": "b"
            }),
        ],
    );
    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let codes = violation_codes(&out);
    for expected in [
        "redlist_not_run",
        "redlist_harness_error",
        "redlist_not_in_report",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "expected {expected} in {codes:?}"
        );
    }
}

#[test]
fn r1_hidden_tables_fail_closed_on_invalid_status_loose_evidence_and_missing_cap_dir() {
    let tmp = TempRepo::new("hidden-fail-closed");
    seed_minimal_repo(&tmp, "disabled");
    tmp.write("docs/adr/0035-sample.md", "# ADR\n");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n\n",
            "### 10.1 숨김 표면\n\n",
            "| 기능 | 능력 표지 ID | 숨긴 선택자 | 근거 | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 오타상태 | `af.parallel_review` | `testid:hidden-panel` (hidden: `af.parallel_review`) | ADR | `hiden` |\n",
            "| 불일치표지 | `af.parallel_review` | `testid:hidden-panel` (hidden: `af.effort_max`) | ADR | `hidden` |\n\n",
            "### 10.3 모바일 숨김\n\n",
            "| 항목 | 플랫폼 | 처리·근거 | ADR | 상태 |\n",
            "|---|---|---|---|---|\n",
            "| 임의상태 | Android | 설명 | ADR | `pass` |\n",
            "| 문서근거오용 | Android | `docs/adr/0035-sample.md:1` | ADR | `hidden` (대체) |\n",
            "| 범위초과줄 | Android | `server-rs/crates/af-desk-server/src/auth.rs:999` | ADR | `hidden` (대체) |\n",
            "| 숫자없음줄 | Android | `server-rs/crates/af-desk-server/src/auth.rs:---` | ADR | `hidden` (대체) |\n",
            "| 비대상 | Android | 화면 없음 | ADR | `해당 없음` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let report_holder = TempRepo::new("hidden-fail-closed-report");
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );

    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let codes = violation_codes(&out);
    assert_eq!(
        codes
            .iter()
            .filter(|c| c.as_str() == "hidden_invalid_status")
            .count(),
        2,
        "both §10.1 and §10.3 invalid statuses must fail closed: {codes:?}"
    );
    assert!(
        codes.iter().any(|c| c == "hidden_capability_mismatch"),
        "expected hidden_capability_mismatch: {codes:?}"
    );
    assert_eq!(
        codes
            .iter()
            .filter(|c| c.as_str() == "hidden_missing_capability")
            .count(),
        3,
        "docs path, EOF line, and non-digit line must all fail evidence check: {codes:?}"
    );

    fs::remove_dir_all(
        tmp.path
            .join("server-rs/crates/af-desk-server/src/capability"),
    )
    .expect("remove capability dir");
    let no_cap_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(no_cap_out.status.code(), Some(1));
    assert!(
        violation_codes(&no_cap_out)
            .iter()
            .any(|c| c == "server_capability_registry_missing"),
        "missing server capability dir must fail closed: {:?}",
        violation_codes(&no_cap_out)
    );
}

#[test]
fn r1_warn_reports_missing_ledger_table_and_covers_remaining_report_violations() {
    let tmp = TempRepo::new("warn-missing-table");
    seed_minimal_repo(&tmp, "disabled");
    tmp.write("docs/qa/desk-feature-map.md", base_map_header());

    let warn_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
    ]);
    assert!(warn_out.status.success());
    assert!(
        violation_codes(&warn_out)
            .iter()
            .any(|c| c == "missing_ledger_table"),
        "warn mode must preview missing_ledger_table: {:?}",
        violation_codes(&warn_out)
    );

    tmp.write(
        "tests/journeys/regression/x02-absent.journey.json",
        r#"{"id":"X02-absent","steps":[]}"#,
    );
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| J1 미실행 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
            "| J2 보고서없음 | 단언 | `api:/api/sample` | `pass` | `X02-absent` |\n",
            "| J3 레드리스트가리킴 | 단언 | `api:/api/sample` | `pass` | `X99-red` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let report_holder = TempRepo::new("warn-missing-table-report");
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "not_run",
            "exitCode": null,
            "logSha256": "abc"
        })],
        vec![],
    );
    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    let codes = violation_codes(&out);
    for expected in [
        "journey_not_run",
        "journey_not_in_report",
        "usable_row_points_to_redlist",
    ] {
        assert!(
            codes.iter().any(|c| c == expected),
            "expected {expected} in {codes:?}"
        );
    }

    let bad_rep = report_holder.write("bad-report.json", "{not json");
    let bad_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &bad_rep.display().to_string(),
    ]);
    assert_eq!(bad_out.status.code(), Some(1));
    assert!(
        violation_codes(&bad_out)
            .iter()
            .any(|c| c == "invalid_completion_report"),
        "expected invalid_completion_report in {:?}",
        violation_codes(&bad_out)
    );
}

#[test]
fn c2_missing_git_with_completion_report_fails_closed() {
    let tmp = TempRepo::new("no-git-fail-closed");
    let report_holder = TempRepo::new("no-git-report-out");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let rep = write_completion_report(
        &report_holder,
        "report.json",
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );

    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(
        out.status.code(),
        Some(1),
        "non-git repo with --completion-report must fail closed: stdout={}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(
        violation_codes(&out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "expected stale_completion_report for missing git, got {:?}",
        violation_codes(&out)
    );
}

#[test]
fn c2_dirty_working_tree_rejects_matching_head_completion_report() {
    let tmp = TempRepo::new("dirty-tree-reject");
    let report_holder = TempRepo::new("dirty-tree-report-out");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);

    run_git(&tmp.path, &["init", "-q"]);
    run_git(&tmp.path, &["config", "user.email", "test@example.com"]);
    run_git(&tmp.path, &["config", "user.name", "Test"]);
    run_git(&tmp.path, &["add", "."]);
    run_git(&tmp.path, &["commit", "-q", "-m", "initial clean"]);
    let head = run_git(&tmp.path, &["rev-parse", "HEAD"]);
    let tree = run_git(&tmp.path, &["rev-parse", "HEAD^{tree}"]);

    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );

    let clean_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert!(
        clean_out.status.success(),
        "clean git repo with matching HEAD report must pass: stdout={}",
        String::from_utf8_lossy(&clean_out.stdout)
    );

    let untracked = tmp.write("untracked-drift.txt", "dirty\n");
    let dirty_untracked_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(dirty_untracked_out.status.code(), Some(1));
    assert!(
        violation_codes(&dirty_untracked_out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "expected stale_completion_report for untracked file, got {:?}",
        violation_codes(&dirty_untracked_out)
    );
    fs::remove_file(&untracked).expect("remove untracked file");

    tmp.write("docs/qa/desk-feature-map.md", &format!("{map}\n"));
    let dirty_modified_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(dirty_modified_out.status.code(), Some(1));
    assert!(
        violation_codes(&dirty_modified_out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "expected stale_completion_report for modified tracked file, got {:?}",
        violation_codes(&dirty_modified_out)
    );

    run_git(&tmp.path, &["add", "docs/qa/desk-feature-map.md"]);
    let dirty_staged_out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(dirty_staged_out.status.code(), Some(1));
    assert!(
        violation_codes(&dirty_staged_out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "expected stale_completion_report for staged change, got {:?}",
        violation_codes(&dirty_staged_out)
    );
}

#[test]
fn c2_binding_violations_fail_even_in_warn_mode_while_other_violations_stay_warn() {
    let tmp = TempRepo::new("warn-binding");
    let report_holder = TempRepo::new("warn-binding-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
            "| X02 없음 | 단언 | `api:/api/sample` | `pass` | `X404-missing` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let cmds = vec![json!({
        "id": "journey:tests/journeys/regression/x01-sample.journey.json",
        "command": "af-journey-runner run",
        "status": "executed",
        "exitCode": 0,
        "logSha256": "abc"
    })];
    let bound = write_bound_completion_report(
        &report_holder,
        "bound.json",
        &head,
        &tree,
        cmds.clone(),
        vec![],
    );
    let warn_other = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
        "--completion-report",
        &bound.display().to_string(),
    ]);
    assert!(
        warn_other.status.success(),
        "non-binding ledger violations must stay warn-only: {}",
        String::from_utf8_lossy(&warn_other.stdout)
    );
    assert!(
        violation_codes(&warn_other)
            .iter()
            .any(|c| c == "missing_journey_file")
    );

    let stale = write_bound_completion_report(
        &report_holder,
        "stale.json",
        "1111111111111111111111111111111111111111",
        "2222222222222222222222222222222222222222",
        cmds,
        vec![],
    );
    let warn_stale = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
        "--completion-report",
        &stale.display().to_string(),
    ]);
    assert_eq!(
        warn_stale.status.code(),
        Some(1),
        "stale completion report must fail even in warn mode: {}",
        String::from_utf8_lossy(&warn_stale.stdout)
    );
    assert!(
        violation_codes(&warn_stale)
            .iter()
            .any(|c| c == "stale_completion_report")
    );

    let invalid = report_holder.write("invalid.json", "{not json");
    let warn_invalid = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "warn",
        "--completion-report",
        &invalid.display().to_string(),
    ]);
    assert_eq!(warn_invalid.status.code(), Some(1));
    assert!(
        violation_codes(&warn_invalid)
            .iter()
            .any(|c| c == "invalid_completion_report")
    );
}

#[test]
fn c2_repo_root_must_be_the_git_toplevel() {
    let tmp = TempRepo::new("subdir-root");
    let report_holder = TempRepo::new("subdir-root-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );
    let nested = tmp.path.join("nested");
    fs::create_dir_all(&nested).expect("nested dir");
    let nested_map = tmp.path.join("docs/qa/desk-feature-map.md");
    let out = run_check(&[
        "--repo-root",
        &nested.display().to_string(),
        "--feature-map",
        &nested_map.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert!(
        violation_codes(&out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "sub-directory repo root must not be accepted as the git checkout: {:?}",
        violation_codes(&out)
    );
}

#[test]
fn c2_untracked_files_hidden_by_git_config_still_count_as_dirty() {
    let tmp = TempRepo::new("hidden-untracked");
    let report_holder = TempRepo::new("hidden-untracked-report");
    seed_minimal_repo(&tmp, "disabled");
    let map = format!(
        concat!(
            "{}## 10. 정책·안전 약속 원장\n\n",
            "| 기능 | 약속 | 검증 경로 | 상태 | effect |\n",
            "|---|---|---|---|---|\n",
            "| X01 샘플 | 단언 | `api:/api/sample` | `pass` | `X01-sample` |\n",
        ),
        base_map_header()
    );
    tmp.write("docs/qa/desk-feature-map.md", &map);
    let (head, tree) = init_clean_git_repo(&tmp.path);
    run_git(&tmp.path, &["config", "status.showUntrackedFiles", "no"]);
    let rep = write_bound_completion_report(
        &report_holder,
        "report.json",
        &head,
        &tree,
        vec![json!({
            "id": "journey:tests/journeys/regression/x01-sample.journey.json",
            "command": "af-journey-runner run",
            "status": "executed",
            "exitCode": 0,
            "logSha256": "abc"
        })],
        vec![],
    );
    tmp.write("sneaky-untracked/new-journey.txt", "x\n");
    let out = run_check(&[
        "--repo-root",
        &tmp.path.display().to_string(),
        "--format",
        "json",
        "--ledger-mode",
        "block",
        "--completion-report",
        &rep.display().to_string(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        violation_codes(&out)
            .iter()
            .any(|c| c == "stale_completion_report"),
        "status.showUntrackedFiles=no must not hide untracked files: {:?}",
        violation_codes(&out)
    );
}

#[cfg(unix)]
fn write_failing_hook(dir: &Path, name: &str) {
    use std::os::unix::fs::PermissionsExt;
    let hook = dir.join(name);
    fs::write(&hook, "#!/bin/sh\nexit 1\n").expect("write hook");
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).expect("chmod hook");
}

#[cfg(unix)]
#[test]
fn c2_ledger_self_test_ignores_hostile_global_git_config() {
    let hostile = TempRepo::new("hostile-git-config");
    let hooks = hostile.path.join("hooks");
    fs::create_dir_all(&hooks).expect("hooks dir");
    for name in ["pre-commit", "prepare-commit-msg", "commit-msg"] {
        write_failing_hook(&hooks, name);
    }
    let global = hostile.write(
        "hostile.gitconfig",
        &format!(
            "[commit]\n\tgpgsign = true\n[gpg]\n\tprogram = /usr/bin/false\n[core]\n\thooksPath = {}\n",
            hooks.display()
        ),
    );

    let control = TempRepo::new("hostile-git-control");
    control.write("a.txt", "a\n");
    let control_git = |args: &[&str]| {
        Command::new("git")
            .env("GIT_CONFIG_GLOBAL", &global)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .arg("-C")
            .arg(&control.path)
            .args(args)
            .output()
            .expect("run control git")
    };
    assert!(control_git(&["init", "-q"]).status.success());
    assert!(
        control_git(&["config", "user.email", "c@example.com"])
            .status
            .success()
    );
    assert!(control_git(&["config", "user.name", "C"]).status.success());
    assert!(control_git(&["add", "."]).status.success());
    assert!(
        !control_git(&["commit", "-q", "-m", "control"])
            .status
            .success(),
        "hostile global git config must break a plain commit for this test to be meaningful"
    );
    assert!(
        !control_git(&[
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--no-verify",
            "-q",
            "-m",
            "control"
        ])
        .status
        .success(),
        "prepare-commit-msg must still break a commit that only disables signing and verify hooks"
    );

    let out = Command::new(env!("CARGO_BIN_EXE_af-feature-map-check"))
        .env("GIT_CONFIG_GLOBAL", &global)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args([
            "--repo-root",
            &repo_root().display().to_string(),
            "--self-test",
        ])
        .output()
        .expect("run self-test");
    assert!(
        out.status.success(),
        "self-test must not inherit global commit signing or hooks: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("ledger probes"));
}
