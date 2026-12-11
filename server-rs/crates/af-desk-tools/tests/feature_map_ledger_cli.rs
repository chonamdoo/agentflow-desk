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

#[test]
fn block_mode_passes_clean_ledger_with_passing_report_redlist_and_hidden() {
    let tmp = TempRepo::new("clean-block");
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
    let rep = write_completion_report(
        &tmp,
        "report.json",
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
    let rep = write_completion_report(
        &tmp,
        "report.json",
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
    let rep = write_completion_report(
        &tmp,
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
    assert!(
        parsed["ledger"]["hiddenRowsChecked"].as_u64().unwrap_or(0) >= 20,
        "expected >= 20 hidden rows (11 web + 8 mac + 1 mobile): {}",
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
