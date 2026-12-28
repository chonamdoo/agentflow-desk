use std::path::PathBuf;
use std::process::{Command, Output};

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/run_outcomes")
}

fn run(args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_af-desk-tools"))
        .arg("run-outcomes")
        .args(args)
        .output()
        .expect("spawn af-desk-tools")
}

fn path(relative: &str) -> String {
    fixtures().join(relative).display().to_string()
}

fn flag(name: &str, value: String) -> [String; 2] {
    [name.to_string(), value]
}

const RUNS: [&str; 25] = [
    "p1/done-ok",
    "p1/user-abort",
    "p1/abort-pending",
    "p1/blocked-takeover",
    "p1/host-run",
    "p1/paged",
    "p1/seq-gap",
    "p1/no-events",
    "p1/merged-unreviewed",
    "p1/blocked-live",
    "p1/live-working",
    "p1/rule-violation",
    "p1/fail-unreviewed",
    "p1/merged-aborted",
    "p1/first-seq-4",
    "p1/empty-events",
    "p1/page-gap",
    "p1/no-run-done",
    "p1/mispaired-events",
    "p1/mispaired-cost",
    "p1/mispaired-summary",
    "p1/cost-empty",
    "p1/bad-cost-call",
    "p1/mispaired-cost-single",
    "p2/no-abort-record",
];

fn key(name: &str) -> String {
    let index = RUNS.iter().position(|r| *r == name).expect("known run");
    let (project, _) = name.split_once('/').expect("project/run");
    format!("{project}/0192f3a4-5b6c-7000-8000-{:012}", index + 1)
}

fn file_name(name: &str) -> String {
    name.replace('/', "_")
}

fn runs_args() -> Vec<String> {
    let mut args = Vec::new();
    args.extend(flag("--board", path("runs/board.json")));
    let single = [
        "p1/done-ok",
        "p1/user-abort",
        "p1/blocked-takeover",
        "p1/host-run",
        "p1/seq-gap",
        "p1/merged-unreviewed",
        "p1/rule-violation",
        "p1/fail-unreviewed",
        "p1/merged-aborted",
        "p1/first-seq-4",
        "p1/empty-events",
        "p1/no-run-done",
        "p1/mispaired-events",
        "p1/mispaired-cost",
        "p1/mispaired-summary",
        "p1/cost-empty",
        "p1/bad-cost-call",
        "p1/mispaired-cost-single",
        "p2/no-abort-record",
    ];
    for name in single {
        args.extend(flag(
            "--events",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/events/{}.jsonl", file_name(name)))
            ),
        ));
    }
    for (name, file) in [
        ("p1/paged", "p1_paged.1"),
        ("p1/paged", "p1_paged.2"),
        ("p1/page-gap", "p1_page-gap.1"),
        ("p1/page-gap", "p1_page-gap.2"),
    ] {
        args.extend(flag(
            "--events",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/events/{file}.jsonl"))
            ),
        ));
    }
    for name in [
        "p1/done-ok",
        "p1/rule-violation",
        "p1/fail-unreviewed",
        "p1/mispaired-summary",
    ] {
        args.extend(flag(
            "--summary",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/summary_{}.json", &name[3..]))
            ),
        ));
    }
    for name in [
        "p1/done-ok",
        "p1/blocked-takeover",
        "p1/user-abort",
        "p1/cost-empty",
        "p1/bad-cost-call",
        "p1/mispaired-cost-single",
    ] {
        args.extend(flag(
            "--cost",
            format!(
                "{}={}",
                key(name),
                path(&format!("runs/cost/{}.json", file_name(name)))
            ),
        ));
    }
    for name in ["p1/host-run", "p1/mispaired-cost"] {
        args.extend(flag(
            "--cost",
            format!("{}={}", key(name), path("runs/cost/since_multi.json")),
        ));
    }
    args
}

const GATE_LIVE: &str = "p1/0192f3a4-5b6c-7000-8000-000000000901";
const GATE_ABORTED: &str = "p1/0192f3a4-5b6c-7000-8000-000000000902";

fn expected(name: &str) -> String {
    std::fs::read_to_string(path(&format!("expected/{name}"))).expect("expected report")
}

fn stdout(out: &Output) -> String {
    String::from_utf8(out.stdout.clone()).expect("utf8 stdout")
}

#[test]
fn run_classification_report_matches_expected_bytes() {
    let out = run(&runs_args());
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), expected("runs.txt"));
}

#[test]
fn all_observe_gates_pass_but_desired_not_done_is_not_completed() {
    let mut args = Vec::new();
    args.extend(flag("--board", path("gate_pass/board.json")));
    args.extend(flag(
        "--summary",
        format!("{GATE_ABORTED}={}", path("gate_pass/summary_aborted.json")),
    ));
    args.extend(flag(
        "--events",
        format!("{GATE_ABORTED}={}", path("gate_pass/events_aborted.jsonl")),
    ));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    let report = stdout(&out);
    assert!(report.contains(&format!("| {GATE_ABORTED} | 3 중단 |")));
    assert!(report.contains(&format!("| {GATE_LIVE} | 1 진행 중 |")));
    assert_eq!(report, expected("gate_pass.txt"));
}

#[test]
fn context_efficiency_table_matches_expected_bytes() {
    let out = run(&flag("--usage", path("context/usage.csv")));
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(stdout(&out), expected("context.txt"));
}

#[test]
fn mismatched_usage_header_reports_input_incomplete_and_fails() {
    let mut args = runs_args();
    args.extend(flag("--usage", path("context/usage_bad_header.csv")));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), expected("bad_header.txt"));
    assert!(String::from_utf8_lossy(&out.stderr).contains("입력 불완전"));
}

#[test]
fn after_seq_accepts_a_continuation_page_that_starts_late() {
    let mut args = runs_args();
    args.extend(flag("--after-seq", format!("{}=3", key("p1/first-seq-4"))));
    let out = run(&args);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains(&format!("| {} | 6 완료 | - | - |", key("p1/first-seq-4"))));
}

#[test]
fn bad_arguments_and_inputs_exit_two() {
    assert_eq!(run(&[]).status.code(), Some(2));
    assert_eq!(
        run(&flag("--events", "p1/x=missing".to_string()))
            .status
            .code(),
        Some(2)
    );
    let usage = path("context/usage.csv");
    for orphan in [
        flag("--events", format!("p1/x={usage}")),
        flag("--summary", format!("p1/x={usage}")),
        flag("--cost", format!("p1/x={usage}")),
    ] {
        let mut args: Vec<String> = flag("--usage", usage.clone()).to_vec();
        args.extend(orphan);
        assert_eq!(run(&args).status.code(), Some(2), "{args:?}");
    }
    let board = path("gate_pass/board.json");
    let live = path("gate_pass/summary_aborted.json");
    let with_board = |extra: Vec<String>| {
        let mut args: Vec<String> = flag("--board", board.clone()).to_vec();
        args.extend(extra);
        run(&args).status.code()
    };
    assert_eq!(
        with_board(flag("--summary", format!("p1/unknown={live}")).to_vec()),
        Some(2)
    );
    let duplicate = [
        flag("--summary", format!("{GATE_ABORTED}={live}")),
        flag("--summary", format!("{GATE_ABORTED}={live}")),
    ]
    .concat();
    assert_eq!(with_board(duplicate), Some(2));
    assert_eq!(
        with_board(flag("--cost", format!("{GATE_ABORTED}={live}")).to_vec()),
        Some(2)
    );
    assert_eq!(
        with_board(flag("--summary", format!("{GATE_ABORTED}={board}")).to_vec()),
        Some(2)
    );
    let events = path("gate_pass/events_aborted.jsonl");
    let overflow = [
        flag("--events", format!("{GATE_ABORTED}={events}")),
        flag("--after-seq", format!("{GATE_ABORTED}={}", u64::MAX)),
    ]
    .concat();
    assert_eq!(with_board(overflow), Some(2));
}

#[test]
fn seq_overflow_in_an_event_line_is_input_incomplete_not_a_panic() {
    let dir = std::env::temp_dir().join(format!("af-run-outcomes-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let events = dir.join("overflow.jsonl");
    let run_id = "0192f3a4-5b6c-7000-8000-000000000902";
    let line = format!(
        "{{\"schema\":\"af-events/1\",\"name\":\"run.created\",\"attributes\":{{\"agent_flow.run_id\":\"{run_id}\",\"agent_flow.seq\":{}}}}}\n",
        u64::MAX
    );
    std::fs::write(&events, line).expect("write events");
    let mut args = Vec::new();
    args.extend(flag("--board", path("gate_pass/board.json")));
    args.extend(flag(
        "--events",
        format!("{GATE_ABORTED}={}", events.display()),
    ));
    args.extend(flag(
        "--after-seq",
        format!("{GATE_ABORTED}={}", u64::MAX - 1),
    ));
    let out = run(&args);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("seq 범위 초과"));
}

struct TempJsonDir(PathBuf);

impl TempJsonDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("af-improvement-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn write(&self, name: &str, content: &str) -> String {
        let file = self.0.join(name);
        std::fs::write(&file, content).expect("write fixture");
        file.display().to_string()
    }
}

impl Drop for TempJsonDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn utc_ms(iso: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(iso)
        .expect("parse rfc3339")
        .timestamp_millis()
}

fn improvement_input_json(as_of_ms: i64, sources: serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": as_of_ms,
        "environment": "lab-a",
        "inputDigest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "checks": ["history"],
        "sources": sources,
        "samples": []
    })
}

fn run_improvement_json(dir: &TempJsonDir, name: &str, content: &str) -> Output {
    let file = dir.write(name, content);
    run(&flag("--improvement", file))
}

#[test]
fn improvement_history() {
    let fixture_out = run(&flag("--improvement", path("improvement/before.json")));
    assert_eq!(fixture_out.status.code(), Some(1));
    assert!(fixture_out.stderr.is_empty());
    let line = stdout(&fixture_out);
    assert!(line.ends_with('\n'));
    assert_eq!(line.lines().count(), 1);
    assert_eq!(
        line,
        "{\"schema\":\"improvement-report/1\",\"projectId\":\"agentflow-desk\",\"commit\":null,\"asOfMs\":1798416000000,\"coverage\":[{\"deviceId\":\"dev-a\",\"sourceId\":\"log-a\",\"retention\":\"short\",\"missing\":[{\"fromMs\":1782604800000,\"untilMs\":1795824000000}]}],\"measurements\":[],\"findings\":[],\"gaps\":[{\"check\":\"history\",\"target\":\"dev-a:log-a\",\"reasonCode\":\"coverage_missing\"},{\"check\":\"history\",\"target\":\"dev-a:log-a\",\"reasonCode\":\"retention_short\"}]}\n"
    );

    let dir = TempJsonDir::new("history");

    let aug_non_leap = utc_ms("2026-08-31T12:34:56.789Z");
    let feb_non_leap = utc_ms("2026-02-28T12:34:56.789Z");
    let out = run_improvement_json(
        &dir,
        "non_leap.json",
        &improvement_input_json(
            aug_non_leap,
            serde_json::json!([{
                "deviceId": "dev-a",
                "sourceId": "log-a",
                "installed": true,
                "retentionFromMs": feb_non_leap,
                "lastSyncMs": aug_non_leap,
                "covered": [],
                "cursor": null
            }]),
        )
        .to_string(),
    );
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse json");
    assert_eq!(report["coverage"][0]["retention"], "sufficient");
    assert_eq!(
        report["coverage"][0]["missing"],
        serde_json::json!([{"fromMs": feb_non_leap, "untilMs": aug_non_leap}])
    );
    assert_eq!(
        report["gaps"],
        serde_json::json!([{
            "check": "history",
            "target": "dev-a:log-a",
            "reasonCode": "coverage_missing"
        }])
    );

    let aug_leap = utc_ms("2024-08-31T12:34:56.789Z");
    let feb_leap = utc_ms("2024-02-29T12:34:56.789Z");
    let out = run_improvement_json(
        &dir,
        "leap.json",
        &improvement_input_json(
            aug_leap,
            serde_json::json!([{
                "deviceId": "dev-a",
                "sourceId": "log-a",
                "installed": true,
                "retentionFromMs": feb_leap,
                "lastSyncMs": aug_leap,
                "covered": [],
                "cursor": null
            }]),
        )
        .to_string(),
    );
    assert_eq!(out.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse json");
    assert_eq!(report["coverage"][0]["retention"], "sufficient");
    assert_eq!(report["coverage"][0]["missing"][0]["fromMs"], feb_leap);

    let mar_31 = utc_ms("2026-03-31T00:00:00.000Z");
    let sep_30 = utc_ms("2025-09-30T00:00:00.000Z");
    let mid = utc_ms("2025-12-15T00:00:00.000Z");
    let overlap_end = utc_ms("2026-01-10T00:00:00.000Z");
    let out = run_improvement_json(
        &dir,
        "overlap.json",
        &improvement_input_json(
            mar_31,
            serde_json::json!([{
                "deviceId": "dev-a",
                "sourceId": "log-a",
                "installed": true,
                "retentionFromMs": sep_30 - 86_400_000,
                "lastSyncMs": mar_31,
                "covered": [
                    {"fromMs": mid, "untilMs": mar_31 + 3_600_000},
                    {"fromMs": sep_30 - 3_600_000, "untilMs": overlap_end}
                ],
                "cursor": null
            }]),
        )
        .to_string(),
    );
    assert_eq!(out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse json");
    assert_eq!(report["coverage"][0]["retention"], "sufficient");
    assert_eq!(report["coverage"][0]["missing"], serde_json::json!([]));
    assert_eq!(report["gaps"], serde_json::json!([]));

    let as_of = 1_798_416_000_000_i64;
    let target_from = 1_782_604_800_000_i64;
    let offline_sync = as_of - 5 * 86_400_000;
    let multi_payload = improvement_input_json(
        as_of,
        serde_json::json!([
            {
                "deviceId": "dev-b",
                "sourceId": "log-1",
                "installed": false,
                "retentionFromMs": null,
                "lastSyncMs": null,
                "covered": [],
                "cursor": null
            },
            {
                "deviceId": "dev-a",
                "sourceId": "log-2",
                "installed": null,
                "retentionFromMs": null,
                "lastSyncMs": offline_sync,
                "covered": [{"fromMs": target_from, "untilMs": offline_sync}],
                "cursor": "cur-1"
            },
            {
                "deviceId": "dev-a",
                "sourceId": "log-1",
                "installed": true,
                "retentionFromMs": target_from + 86_400_000,
                "lastSyncMs": as_of,
                "covered": [{"fromMs": target_from, "untilMs": as_of}],
                "cursor": null
            }
        ]),
    )
    .to_string();
    let out1 = run_improvement_json(&dir, "multi.json", &multi_payload);
    let out2 = run_improvement_json(&dir, "multi.json", &multi_payload);
    assert_eq!(out1.status.code(), Some(1));
    assert_eq!(out1.stdout, out2.stdout);
    let report: serde_json::Value = serde_json::from_str(&stdout(&out1)).expect("parse json");
    assert_eq!(report["coverage"][0]["deviceId"], "dev-a");
    assert_eq!(report["coverage"][0]["sourceId"], "log-1");
    assert_eq!(report["coverage"][0]["retention"], "short");
    assert_eq!(report["coverage"][0]["missing"], serde_json::json!([]));
    assert_eq!(report["coverage"][1]["deviceId"], "dev-a");
    assert_eq!(report["coverage"][1]["sourceId"], "log-2");
    assert_eq!(report["coverage"][1]["retention"], "unknown");
    assert_eq!(
        report["coverage"][1]["missing"],
        serde_json::json!([{"fromMs": offline_sync, "untilMs": as_of}])
    );
    assert_eq!(report["coverage"][2]["deviceId"], "dev-b");
    assert_eq!(report["coverage"][2]["sourceId"], "log-1");
    assert_eq!(report["coverage"][2]["retention"], "not_installed");
    assert_eq!(
        report["gaps"],
        serde_json::json!([
            {"check": "history", "target": "dev-a:log-1", "reasonCode": "retention_short"},
            {"check": "history", "target": "dev-a:log-2", "reasonCode": "coverage_missing"},
            {"check": "history", "target": "dev-a:log-2", "reasonCode": "retention_unknown"},
            {"check": "history", "target": "dev-b:log-1", "reasonCode": "coverage_missing"},
            {"check": "history", "target": "dev-b:log-1", "reasonCode": "not_installed"}
        ])
    );

    let no_sources = run_improvement_json(
        &dir,
        "empty_sources.json",
        &improvement_input_json(as_of, serde_json::json!([])).to_string(),
    );
    assert_eq!(no_sources.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_str(&stdout(&no_sources)).expect("parse json");
    assert_eq!(
        report["gaps"],
        serde_json::json!([{"check": "history", "target": "*", "reasonCode": "no_sources"}])
    );
}

#[test]
fn improvement_invalid_input() {
    let dir = TempJsonDir::new("invalid");
    let before = path("improvement/before.json");
    let board = path("gate_pass/board.json");
    let usage = path("context/usage.csv");

    let assert_exit_2 = |args: Vec<String>, expected_err: &str| {
        let out = run(&args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "stdout must be empty for {args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains(expected_err),
            "expected stderr containing {expected_err:?}, got {err:?}"
        );
    };

    let mut bad_schema = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    bad_schema["schema"] = serde_json::json!("improvement-input/2");
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("bad_schema.json", &bad_schema.to_string()),
        )
        .to_vec(),
        "unsupported_schema",
    );

    let inverted = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": 1_795_824_000_000_i64,
            "lastSyncMs": 1_798_416_000_000_i64,
            "covered": [{"fromMs": 100, "untilMs": 100}],
            "cursor": null
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("inverted.json", &inverted.to_string()),
        )
        .to_vec(),
        "invalid_span",
    );

    let mut unknown = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unknown["extra"] = serde_json::json!(1);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("unknown.json", &unknown.to_string()),
        )
        .to_vec(),
        "unknown_field",
    );

    let dup_key = r#"{"schema":"improvement-input/1","schema":"improvement-input/1","projectId":"p","commit":null,"asOfMs":1798416000000,"environment":"lab-a","inputDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","checks":["history"],"sources":[],"samples":[]}"#;
    assert_exit_2(
        flag("--improvement", dir.write("dup_key.json", dup_key)).to_vec(),
        "duplicate_key",
    );

    let mut unimpl = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unimpl["checks"] = serde_json::json!(["tests"]);
    unimpl["commit"] = serde_json::json!("B".repeat(40));
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("upper_commit.json", &unimpl.to_string()),
        )
        .to_vec(),
        "commit: invalid_commit",
    );

    let mut len64_ci = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    len64_ci["checks"] = serde_json::json!(["ci"]);
    len64_ci["commit"] = serde_json::json!("b".repeat(64));
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("len64_ci.json", &len64_ci.to_string()),
        )
        .to_vec(),
        "commit: invalid_commit",
    );

    let mut compute_unexpected_commit =
        improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    compute_unexpected_commit["checks"] = serde_json::json!(["compute"]);
    compute_unexpected_commit["commit"] = serde_json::json!("b".repeat(40));
    assert_exit_2(
        flag(
            "--improvement",
            dir.write(
                "compute_commit.json",
                &compute_unexpected_commit.to_string(),
            ),
        )
        .to_vec(),
        "commit: unexpected_commit",
    );

    let mut empty_checks = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    empty_checks["checks"] = serde_json::json!([]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("empty_checks.json", &empty_checks.to_string()),
        )
        .to_vec(),
        "empty_checks",
    );

    let mut dup_checks = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    dup_checks["checks"] = serde_json::json!(["history", "history"]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("dup_checks.json", &dup_checks.to_string()),
        )
        .to_vec(),
        "duplicate_check",
    );

    let mut bad_digest = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    bad_digest["inputDigest"] = serde_json::json!("short");
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("bad_digest.json", &bad_digest.to_string()),
        )
        .to_vec(),
        "invalid_digest",
    );

    let dup_source = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([
            {
                "deviceId": "dev-a",
                "sourceId": "log-a",
                "installed": true,
                "retentionFromMs": null,
                "lastSyncMs": null,
                "covered": [],
                "cursor": null
            },
            {
                "deviceId": "dev-a",
                "sourceId": "log-a",
                "installed": true,
                "retentionFromMs": null,
                "lastSyncMs": null,
                "covered": [],
                "cursor": null
            }
        ]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("dup_source.json", &dup_source.to_string()),
        )
        .to_vec(),
        "duplicate_source",
    );

    assert_exit_2(
        [
            flag("--board", board),
            flag("--improvement", before.clone()),
        ]
        .concat(),
        "conflicting_flag",
    );
    assert_exit_2(
        [
            flag("--usage", usage),
            flag("--improvement", before.clone()),
        ]
        .concat(),
        "conflicting_flag",
    );
    assert_exit_2(
        flag("--compare", before.clone()).to_vec(),
        "missing_improvement",
    );
    assert_exit_2(
        [
            flag("--improvement", before.clone()),
            flag("--compare", before.clone()),
            flag("--compare", before.clone()),
        ]
        .concat(),
        "duplicate_flag",
    );
    assert_exit_2(
        [
            flag("--improvement", before.clone()),
            flag(
                "--compare",
                dir.0.join("missing.json").display().to_string(),
            ),
        ]
        .concat(),
        "file_read_error",
    );
    assert_exit_2(
        [
            flag("--improvement", before.clone()),
            flag("--improvement", before),
        ]
        .concat(),
        "duplicate_flag",
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.0.join("missing.json").display().to_string(),
        )
        .to_vec(),
        "file_read_error",
    );

    let help = run(&["--help".to_string()]);
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("--compare <after.json>"));

    let mut unexpected_commit = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unexpected_commit["commit"] = serde_json::json!("b".repeat(40));
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("unexpected_commit.json", &unexpected_commit.to_string()),
        )
        .to_vec(),
        "commit: unexpected_commit",
    );

    let mut non_empty_samples = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    non_empty_samples["samples"] = serde_json::json!([{"secret": "sk-canary-samples-123"}]);
    let samples_out = run(&flag(
        "--improvement",
        dir.write("samples.json", &non_empty_samples.to_string()),
    ));
    assert_eq!(samples_out.status.code(), Some(2));
    assert!(samples_out.stdout.is_empty());
    let samples_err = String::from_utf8_lossy(&samples_out.stderr);
    assert!(samples_err.contains("samples[0].kind: missing_field"));
    assert!(!samples_err.contains("sk-canary-samples-123"));

    let mut missing_cursor = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": null,
            "lastSyncMs": null,
            "covered": []
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("missing_cursor.json", &missing_cursor.to_string()),
        )
        .to_vec(),
        "sources[0].cursor: missing_field",
    );
    missing_cursor["sources"][0]["cursor"] = serde_json::Value::Null;
    missing_cursor
        .as_object_mut()
        .expect("root object")
        .remove("commit");
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("missing_commit_key.json", &missing_cursor.to_string()),
        )
        .to_vec(),
        "commit: missing_field",
    );

    let tuple_span = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": null,
            "lastSyncMs": null,
            "covered": [[100, 200]],
            "cursor": null
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("tuple_span.json", &tuple_span.to_string()),
        )
        .to_vec(),
        "sources[0].covered[0]: expected_object",
    );

    let canary = "SECRET_CANARY_KEY_987654";
    let mut unknown_canary = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unknown_canary[canary] = serde_json::json!(true);
    let unknown_out = run(&flag(
        "--improvement",
        dir.write("unknown_canary.json", &unknown_canary.to_string()),
    ));
    assert_eq!(unknown_out.status.code(), Some(2));
    assert!(unknown_out.stdout.is_empty());
    let unknown_err = String::from_utf8_lossy(&unknown_out.stderr);
    assert!(unknown_err.contains("root: unknown_field"));
    assert!(!unknown_err.contains(canary));

    let nested_unknown_canary = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": null,
            "lastSyncMs": null,
            "covered": [{"fromMs": 100, "untilMs": 200, canary: 1}],
            "cursor": null
        }]),
    );
    let nested_unknown_out = run(&flag(
        "--improvement",
        dir.write(
            "nested_unknown_canary.json",
            &nested_unknown_canary.to_string(),
        ),
    ));
    assert_eq!(nested_unknown_out.status.code(), Some(2));
    let nested_unknown_err = String::from_utf8_lossy(&nested_unknown_out.stderr);
    assert!(nested_unknown_err.contains("sources[0].covered[0]: unknown_field"));
    assert!(!nested_unknown_err.contains(canary));

    let dup_canary = format!(
        r#"{{"schema":"improvement-input/1","projectId":"p","commit":null,"asOfMs":1798416000000,"environment":"lab-a","inputDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","checks":["history"],"sources":[{{"deviceId":"dev-a","sourceId":"log-a","installed":true,"retentionFromMs":null,"lastSyncMs":null,"covered":[],"cursor":null,"{canary}":1,"{canary}":2}}],"samples":[]}}"#
    );
    let dup_canary_out = run(&flag(
        "--improvement",
        dir.write("dup_canary.json", &dup_canary),
    ));
    assert_eq!(dup_canary_out.status.code(), Some(2));
    assert!(dup_canary_out.stdout.is_empty());
    let dup_canary_err = String::from_utf8_lossy(&dup_canary_out.stderr);
    assert!(dup_canary_err.contains("sources[0]: duplicate_key"));
    assert!(!dup_canary_err.contains(canary));

    let deep_nested = format!(r#"{{"{canary}":{}{}}}"#, "[".repeat(70), "]".repeat(70));
    let depth_out = run(&flag(
        "--improvement",
        dir.write("max_depth.json", &deep_nested),
    ));
    assert_eq!(depth_out.status.code(), Some(2));
    assert!(depth_out.stdout.is_empty());
    let depth_err = String::from_utf8_lossy(&depth_out.stderr);
    assert!(depth_err.contains("root: max_depth_exceeded"));
    assert!(!depth_err.contains(canary));

    assert_exit_2(
        flag(
            "--improvement",
            dir.write(
                "as_of_oor.json",
                &improvement_input_json(i64::MAX, serde_json::json!([])).to_string(),
            ),
        )
        .to_vec(),
        "asOfMs: invalid_timestamp",
    );

    let retention_future = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": 1_798_416_000_001_i64,
            "lastSyncMs": null,
            "covered": [],
            "cursor": null
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("retention_future.json", &retention_future.to_string()),
        )
        .to_vec(),
        "sources[0].retentionFromMs: invalid_range",
    );

    let last_sync_oor = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": null,
            "lastSyncMs": i64::MAX,
            "covered": [],
            "cursor": null
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("last_sync_oor.json", &last_sync_oor.to_string()),
        )
        .to_vec(),
        "sources[0].lastSyncMs: invalid_timestamp",
    );

    let span_oor = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([{
            "deviceId": "dev-a",
            "sourceId": "log-a",
            "installed": true,
            "retentionFromMs": null,
            "lastSyncMs": null,
            "covered": [{"fromMs": i64::MIN, "untilMs": i64::MAX}],
            "cursor": null
        }]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("span_oor.json", &span_oor.to_string()),
        )
        .to_vec(),
        "sources[0].covered[0].fromMs: invalid_timestamp",
    );

    let colon_collision = improvement_input_json(
        1_798_416_000_000,
        serde_json::json!([
            {
                "deviceId": "a:b",
                "sourceId": "c",
                "installed": true,
                "retentionFromMs": null,
                "lastSyncMs": null,
                "covered": [],
                "cursor": null
            },
            {
                "deviceId": "a",
                "sourceId": "b:c",
                "installed": true,
                "retentionFromMs": null,
                "lastSyncMs": null,
                "covered": [],
                "cursor": null
            }
        ]),
    );
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("colon_collision.json", &colon_collision.to_string()),
        )
        .to_vec(),
        "sources[0].deviceId: invalid_identifier",
    );

    let mut check_priority = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    check_priority["checks"] = serde_json::json!(["compute", "magic"]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("check_priority.json", &check_priority.to_string()),
        )
        .to_vec(),
        "checks[1]: unknown_check",
    );

    let mut tests_missing_commit = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    tests_missing_commit["checks"] = serde_json::json!(["tests"]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write(
                "tests_missing_commit.json",
                &tests_missing_commit.to_string(),
            ),
        )
        .to_vec(),
        "commit: missing_commit",
    );

    let nested_source_dup = format!(
        r#"{{"schema":"improvement-input/1","projectId":"p","commit":null,"asOfMs":1798416000000,"environment":"lab-a","inputDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","checks":["history"],"sources":[[{{"{canary}":1,"{canary}":2}}]],"samples":[]}}"#
    );
    let nested_source_out = run(&flag(
        "--improvement",
        dir.write("nested_source_dup.json", &nested_source_dup),
    ));
    assert_eq!(nested_source_out.status.code(), Some(2));
    assert!(nested_source_out.stdout.is_empty());
    let nested_source_err = String::from_utf8_lossy(&nested_source_out.stderr);
    assert!(nested_source_err.contains("sources[0]: duplicate_key"));
    assert!(!nested_source_err.contains("[0][0]"));
    assert!(!nested_source_err.contains(canary));

    let sample_dup_key = format!(
        r#"{{"schema":"improvement-input/1","projectId":"p","commit":null,"asOfMs":1798416000000,"environment":"lab-a","inputDigest":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","checks":["compute"],"sources":[],"samples":[{{"kind":"compute","id":"c1","atMs":1798415900000,"target":"dev-a","evidenceRef":"ev-1","deviceId":"dev-a","cpuBusyRatio":0.5,"memoryUsedBytes":8,"memoryTotalBytes":10,"waitingTasksCount":1,"{canary}":1,"{canary}":2}}]}}"#
    );
    let sample_dup_out = run(&flag(
        "--improvement",
        dir.write("sample_dup_key.json", &sample_dup_key),
    ));
    assert_eq!(sample_dup_out.status.code(), Some(2));
    assert!(sample_dup_out.stdout.is_empty());
    let sample_dup_err = String::from_utf8_lossy(&sample_dup_out.stderr);
    assert!(sample_dup_err.contains("samples[0]: duplicate_key"));
    assert!(!sample_dup_err.contains(canary));

    let mut unrequested_kind = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unrequested_kind["checks"] = serde_json::json!(["tools"]);
    unrequested_kind["samples"] = serde_json::json!([compute_sample(
        "c1",
        "dev-a",
        1_798_415_900_000,
        Some(0.5),
        Some(8),
        Some(10),
        1
    )]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("unrequested_kind.json", &unrequested_kind.to_string()),
        )
        .to_vec(),
        "samples[0].kind: unrequested_sample_kind",
    );

    let mut unknown_kind = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unknown_kind["checks"] = serde_json::json!(["compute"]);
    unknown_kind["samples"] = serde_json::json!([{"kind": "other"}]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("unknown_kind.json", &unknown_kind.to_string()),
        )
        .to_vec(),
        "samples[0].kind: unknown_sample_kind",
    );

    let mut missing_cpu_key = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    missing_cpu_key["checks"] = serde_json::json!(["compute"]);
    let mut partial = compute_sample(
        "c1",
        "dev-a",
        1_798_415_900_000,
        Some(0.5),
        Some(8),
        Some(10),
        1,
    );
    partial
        .as_object_mut()
        .expect("object")
        .remove("cpuBusyRatio");
    missing_cpu_key["samples"] = serde_json::json!([partial]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("missing_cpu_key.json", &missing_cpu_key.to_string()),
        )
        .to_vec(),
        "samples[0].cpuBusyRatio: missing_field",
    );

    let mut bad_sample_ts = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    bad_sample_ts["checks"] = serde_json::json!(["compute"]);
    bad_sample_ts["samples"] = serde_json::json!([compute_sample(
        "c1",
        "dev-a",
        i64::MAX,
        Some(0.5),
        Some(8),
        Some(10),
        1
    )]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("bad_sample_ts.json", &bad_sample_ts.to_string()),
        )
        .to_vec(),
        "samples[0].atMs: invalid_timestamp",
    );

    let mut bad_cpu = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    bad_cpu["checks"] = serde_json::json!(["compute"]);
    bad_cpu["samples"] = serde_json::json!([compute_sample(
        "c1",
        "dev-a",
        1_798_415_900_000,
        Some(1.5),
        Some(8),
        Some(10),
        1
    )]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("bad_cpu.json", &bad_cpu.to_string()),
        )
        .to_vec(),
        "samples[0].cpuBusyRatio: invalid_ratio",
    );

    let mut bad_mem = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    bad_mem["checks"] = serde_json::json!(["compute"]);
    bad_mem["samples"] = serde_json::json!([compute_sample(
        "c1",
        "dev-a",
        1_798_415_900_000,
        Some(0.5),
        Some(11),
        Some(10),
        1
    )]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("bad_mem.json", &bad_mem.to_string()),
        )
        .to_vec(),
        "samples[0].memoryUsedBytes: invalid_memory_range",
    );

    let mut unknown_sample_field = improvement_input_json(1_798_416_000_000, serde_json::json!([]));
    unknown_sample_field["checks"] = serde_json::json!(["compute"]);
    let mut with_canary = compute_sample(
        "c1",
        "dev-a",
        1_798_415_900_000,
        Some(0.5),
        Some(8),
        Some(10),
        1,
    );
    with_canary[canary] = serde_json::json!(true);
    unknown_sample_field["samples"] = serde_json::json!([with_canary]);
    let unknown_sample_out = run(&flag(
        "--improvement",
        dir.write(
            "unknown_sample_field.json",
            &unknown_sample_field.to_string(),
        ),
    ));
    assert_eq!(unknown_sample_out.status.code(), Some(2));
    assert!(unknown_sample_out.stdout.is_empty());
    let unknown_sample_err = String::from_utf8_lossy(&unknown_sample_out.stderr);
    assert!(unknown_sample_err.contains("samples[0]: unknown_field"));
    assert!(!unknown_sample_err.contains(canary));
}

fn improvement_with_samples(
    checks: serde_json::Value,
    samples: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": 1_798_416_000_000_i64,
        "environment": "lab-a",
        "inputDigest": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "checks": checks,
        "sources": [],
        "samples": samples
    })
}

fn compute_sample(
    id: &str,
    device_id: &str,
    at_ms: i64,
    cpu_busy_ratio: Option<f64>,
    memory_used_bytes: Option<u64>,
    memory_total_bytes: Option<u64>,
    waiting_tasks_count: u32,
) -> serde_json::Value {
    serde_json::json!({
        "kind": "compute",
        "id": id,
        "atMs": at_ms,
        "target": device_id,
        "evidenceRef": format!("ev-{id}"),
        "deviceId": device_id,
        "cpuBusyRatio": cpu_busy_ratio,
        "memoryUsedBytes": memory_used_bytes,
        "memoryTotalBytes": memory_total_bytes,
        "waitingTasksCount": waiting_tasks_count
    })
}

fn tools_sample(
    id: &str,
    turn_id: &str,
    call_id: &str,
    tool: &str,
    at_ms: i64,
    duration_ms: Option<u64>,
    retry_of: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "kind": "tools",
        "id": id,
        "atMs": at_ms,
        "target": tool,
        "evidenceRef": format!("ev-{id}"),
        "turnId": turn_id,
        "callId": call_id,
        "tool": tool,
        "durationMs": duration_ms,
        "retryOf": retry_of
    })
}

fn find_measurement<'a>(
    report: &'a serde_json::Value,
    check: &str,
    target: &str,
    metric: &str,
) -> &'a serde_json::Value {
    report["measurements"]
        .as_array()
        .expect("measurements array")
        .iter()
        .find(|m| m["check"] == check && m["target"] == target && m["metric"] == metric)
        .unwrap_or_else(|| panic!("missing measurement {check}/{target}/{metric}: {report}"))
}

#[test]
fn improvement_compute() {
    let dir = TempJsonDir::new("compute");

    let fixture_out = run(&flag(
        "--improvement",
        path("improvement/compute_tools.json"),
    ));
    assert_eq!(fixture_out.status.code(), Some(0));
    assert!(fixture_out.stderr.is_empty());
    let fixture_report: serde_json::Value =
        serde_json::from_str(&stdout(&fixture_out)).expect("parse fixture report");
    assert_eq!(
        find_measurement(&fixture_report, "compute", "dev-a", "ram_peak")["before"]["value"],
        0.8
    );
    assert_eq!(
        find_measurement(&fixture_report, "compute", "dev-a", "waiting_peak")["before"]["samples"],
        1
    );
    assert_eq!(
        find_measurement(&fixture_report, "tools", "read_file", "calls")["before"]["value"],
        2.0
    );
    assert_eq!(
        find_measurement(&fixture_report, "tools", "read_file", "retries")["before"]["value"],
        1.0
    );

    let dedup_payload = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([
            compute_sample(
                "c1",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                2
            ),
            compute_sample(
                "c1",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                2
            ),
            compute_sample(
                "c2",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                2
            )
        ]),
    );
    let out = run_improvement_json(&dir, "dedup.json", &dedup_payload.to_string());
    assert_eq!(out.status.code(), Some(0));
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse report");
    let cpu = find_measurement(&report, "compute", "dev-a", "cpu_peak");
    let ram = find_measurement(&report, "compute", "dev-a", "ram_peak");
    let waiting = find_measurement(&report, "compute", "dev-a", "waiting_peak");
    assert_eq!(cpu["unit"], "ratio");
    assert_eq!(cpu["before"]["value"], 0.5);
    assert_eq!(cpu["before"]["samples"], 1);
    assert_eq!(ram["unit"], "ratio");
    assert_eq!(ram["before"]["value"], 0.8);
    assert_eq!(ram["before"]["samples"], 1);
    assert_eq!(waiting["unit"], "count");
    assert_eq!(waiting["before"]["value"], 2.0);
    assert_eq!(waiting["before"]["samples"], 1);
    assert_eq!(report["gaps"], serde_json::json!([]));

    let same_id_conflict = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([
            compute_sample(
                "c1",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                2
            ),
            compute_sample(
                "c1",
                "dev-a",
                1_798_415_900_000,
                Some(0.6),
                Some(8),
                Some(10),
                2
            )
        ]),
    );
    let conflict_out =
        run_improvement_json(&dir, "same_id_conflict.json", &same_id_conflict.to_string());
    assert_eq!(conflict_out.status.code(), Some(2));
    assert!(conflict_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&conflict_out.stderr).contains("duplicate_sample_conflict"));

    let same_key_conflict = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([
            compute_sample(
                "c1",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                2
            ),
            compute_sample(
                "c2",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(9),
                Some(10),
                2
            )
        ]),
    );
    let key_conflict_out = run_improvement_json(
        &dir,
        "same_key_conflict.json",
        &same_key_conflict.to_string(),
    );
    assert_eq!(key_conflict_out.status.code(), Some(2));
    assert!(key_conflict_out.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&key_conflict_out.stderr).contains("duplicate_sample_conflict")
    );

    let zero_total = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([compute_sample(
            "c1",
            "dev-a",
            1_798_415_900_000,
            Some(0.5),
            Some(0),
            Some(0),
            3
        )]),
    );
    let zero_out = run_improvement_json(&dir, "zero_total.json", &zero_total.to_string());
    assert_eq!(zero_out.status.code(), Some(1));
    let zero_report: serde_json::Value =
        serde_json::from_str(&stdout(&zero_out)).expect("parse report");
    assert!(
        zero_report["measurements"]
            .as_array()
            .expect("measurements")
            .iter()
            .all(|m| m["metric"] != "ram_peak")
    );
    assert_eq!(
        zero_report["gaps"],
        serde_json::json!([{
            "check": "compute",
            "target": "dev-a",
            "reasonCode": "memory_total_zero"
        }])
    );

    let zero_total_nonzero_used = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([compute_sample(
            "c1",
            "dev-a",
            1_798_415_900_000,
            Some(0.5),
            Some(5),
            Some(0),
            3
        )]),
    );
    let zero_nonzero_out = run_improvement_json(
        &dir,
        "zero_total_nonzero_used.json",
        &zero_total_nonzero_used.to_string(),
    );
    assert_eq!(zero_nonzero_out.status.code(), Some(2));
    assert!(zero_nonzero_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&zero_nonzero_out.stderr).contains("invalid_memory_range"));

    let neg_zero_dedup = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([
            compute_sample(
                "cz1",
                "dev-a",
                1_798_415_900_000,
                Some(0.0),
                Some(8),
                Some(10),
                1
            ),
            compute_sample(
                "cz2",
                "dev-a",
                1_798_415_900_000,
                Some(-0.0),
                Some(8),
                Some(10),
                1
            )
        ]),
    );
    let neg_zero_out =
        run_improvement_json(&dir, "neg_zero_dedup.json", &neg_zero_dedup.to_string());
    assert_eq!(neg_zero_out.status.code(), Some(0));
    let neg_zero_stdout = stdout(&neg_zero_out);
    assert!(!neg_zero_stdout.contains("-0.0"));
    let neg_zero_report: serde_json::Value =
        serde_json::from_str(&neg_zero_stdout).expect("parse report");
    let neg_zero_cpu = find_measurement(&neg_zero_report, "compute", "dev-a", "cpu_peak");
    assert_eq!(neg_zero_cpu["before"]["samples"], 1);
    assert_eq!(neg_zero_cpu["before"]["value"], 0.0);

    let mut compute_target_b = compute_sample(
        "ct2",
        "dev-a",
        1_798_415_900_000,
        Some(0.5),
        Some(8),
        Some(10),
        1,
    );
    compute_target_b["target"] = serde_json::json!("other-target");
    let compute_target_conflict = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([
            compute_sample(
                "ct1",
                "dev-a",
                1_798_415_900_000,
                Some(0.5),
                Some(8),
                Some(10),
                1
            ),
            compute_target_b
        ]),
    );
    let compute_target_out = run_improvement_json(
        &dir,
        "compute_target_conflict.json",
        &compute_target_conflict.to_string(),
    );
    assert_eq!(compute_target_out.status.code(), Some(2));
    assert!(compute_target_out.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&compute_target_out.stderr).contains("duplicate_sample_conflict")
    );

    let missing_fields = improvement_with_samples(
        serde_json::json!(["compute"]),
        serde_json::json!([compute_sample(
            "c1",
            "dev-a",
            1_798_415_900_000,
            None,
            None,
            Some(10),
            4
        )]),
    );
    let missing_out =
        run_improvement_json(&dir, "missing_fields.json", &missing_fields.to_string());
    assert_eq!(missing_out.status.code(), Some(1));
    let missing_report: serde_json::Value =
        serde_json::from_str(&stdout(&missing_out)).expect("parse report");
    assert_eq!(
        missing_report["measurements"]
            .as_array()
            .expect("measurements")
            .len(),
        1
    );
    assert_eq!(missing_report["measurements"][0]["metric"], "waiting_peak");
    assert_eq!(
        missing_report["gaps"],
        serde_json::json!([
            {"check": "compute", "target": "dev-a", "reasonCode": "missing_cpu"},
            {"check": "compute", "target": "dev-a", "reasonCode": "missing_memory"}
        ])
    );

    let empty_compute =
        improvement_with_samples(serde_json::json!(["compute"]), serde_json::json!([]));
    let empty_out = run_improvement_json(&dir, "empty_compute.json", &empty_compute.to_string());
    assert_eq!(empty_out.status.code(), Some(1));
    let empty_report: serde_json::Value =
        serde_json::from_str(&stdout(&empty_out)).expect("parse report");
    assert_eq!(
        empty_report["gaps"],
        serde_json::json!([{"check": "compute", "target": "*", "reasonCode": "no_samples"}])
    );
}

#[test]
fn improvement_tools() {
    let dir = TempJsonDir::new("tools");

    let mut samples = Vec::new();
    for d in 1_u64..=20 {
        let retry_of = if d == 20 { Some("call-1") } else { None };
        samples.push(tools_sample(
            &format!("t-{d}"),
            "turn-1",
            &format!("call-{d}"),
            "read_file",
            1_798_415_900_000 + d as i64,
            Some(d),
            retry_of,
        ));
    }
    samples.push(tools_sample(
        "t-dup",
        "turn-1",
        "call-1",
        "read_file",
        1_798_415_900_001,
        Some(1),
        None,
    ));

    let payload = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::Value::Array(samples.clone()),
    );
    let out = run_improvement_json(&dir, "tools_ok.json", &payload.to_string());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse report");
    let calls = find_measurement(&report, "tools", "read_file", "calls");
    let sum = find_measurement(&report, "tools", "read_file", "duration_sum");
    let p95 = find_measurement(&report, "tools", "read_file", "duration_p95");
    let retries = find_measurement(&report, "tools", "read_file", "retries");
    assert_eq!(calls["unit"], "count");
    assert_eq!(calls["before"]["value"], 20.0);
    assert_eq!(sum["unit"], "ms");
    assert_eq!(sum["before"]["value"], 210.0);
    assert_eq!(sum["before"]["samples"], 20);
    assert_eq!(p95["unit"], "ms");
    assert_eq!(p95["before"]["value"], 19.0);
    assert_eq!(p95["before"]["samples"], 20);
    assert_eq!(retries["unit"], "count");
    assert_eq!(retries["before"]["value"], 1.0);
    assert_eq!(report["gaps"], serde_json::json!([]));

    let mut with_missing = samples.clone();
    with_missing.push(tools_sample(
        "t-null",
        "turn-1",
        "call-21",
        "read_file",
        1_798_415_900_021,
        None,
        None,
    ));
    let missing_payload = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::Value::Array(with_missing),
    );
    let missing_out =
        run_improvement_json(&dir, "tools_missing.json", &missing_payload.to_string());
    assert_eq!(missing_out.status.code(), Some(1));
    let missing_report: serde_json::Value =
        serde_json::from_str(&stdout(&missing_out)).expect("parse report");
    assert_eq!(
        find_measurement(&missing_report, "tools", "read_file", "calls")["before"]["value"],
        21.0
    );
    assert_eq!(
        find_measurement(&missing_report, "tools", "read_file", "duration_sum")["before"]["value"],
        210.0
    );
    assert_eq!(
        find_measurement(&missing_report, "tools", "read_file", "duration_sum")["before"]["samples"],
        20
    );
    assert_eq!(
        find_measurement(&missing_report, "tools", "read_file", "duration_p95")["before"]["value"],
        19.0
    );
    assert_eq!(
        missing_report["gaps"],
        serde_json::json!([{
            "check": "tools",
            "target": "read_file",
            "reasonCode": "missing_duration:count=1"
        }])
    );

    let mut two_missing = samples.clone();
    two_missing.push(tools_sample(
        "t-null-1",
        "turn-1",
        "call-21",
        "read_file",
        1_798_415_900_021,
        None,
        None,
    ));
    two_missing.push(tools_sample(
        "t-null-2",
        "turn-1",
        "call-22",
        "read_file",
        1_798_415_900_022,
        None,
        None,
    ));
    let two_missing_payload = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::Value::Array(two_missing),
    );
    let two_missing_out = run_improvement_json(
        &dir,
        "tools_two_missing.json",
        &two_missing_payload.to_string(),
    );
    assert_eq!(two_missing_out.status.code(), Some(1));
    let two_missing_report: serde_json::Value =
        serde_json::from_str(&stdout(&two_missing_out)).expect("parse report");
    assert_eq!(
        two_missing_report["gaps"],
        serde_json::json!([{
            "check": "tools",
            "target": "read_file",
            "reasonCode": "missing_duration:count=2"
        }])
    );
    assert_eq!(
        find_measurement(&two_missing_report, "tools", "read_file", "duration_sum")["unverifiedScope"],
        serde_json::json!(["missing_duration:count=2"])
    );

    let bad_retries = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::json!([
            tools_sample(
                "r1",
                "turn-1",
                "call-1",
                "read_file",
                1_798_415_900_000,
                Some(10),
                Some("missing-call")
            ),
            tools_sample(
                "r2",
                "turn-1",
                "call-2",
                "read_file",
                1_798_415_900_001,
                Some(10),
                Some("call-2")
            ),
            tools_sample(
                "r3",
                "turn-2",
                "call-3",
                "read_file",
                1_798_415_900_002,
                Some(10),
                Some("call-1")
            )
        ]),
    );
    let bad_retries_out =
        run_improvement_json(&dir, "tools_bad_retries.json", &bad_retries.to_string());
    assert_eq!(bad_retries_out.status.code(), Some(0));
    let bad_retries_report: serde_json::Value =
        serde_json::from_str(&stdout(&bad_retries_out)).expect("parse report");
    assert_eq!(
        find_measurement(&bad_retries_report, "tools", "read_file", "retries")["before"]["value"],
        0.0
    );

    let mut conflicting = samples;
    conflicting.push(tools_sample(
        "t-conflict",
        "turn-1",
        "call-1",
        "read_file",
        1_798_415_900_001,
        Some(99),
        None,
    ));
    let conflict_payload = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::Value::Array(conflicting),
    );
    let conflict_out =
        run_improvement_json(&dir, "tools_conflict.json", &conflict_payload.to_string());
    assert_eq!(conflict_out.status.code(), Some(2));
    assert!(conflict_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&conflict_out.stderr).contains("duplicate_sample_conflict"));

    let only_null = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::json!([tools_sample(
            "n1",
            "turn-1",
            "call-1",
            "write_file",
            1_798_415_900_000,
            None,
            None
        )]),
    );
    let only_null_out = run_improvement_json(&dir, "tools_only_null.json", &only_null.to_string());
    assert_eq!(only_null_out.status.code(), Some(1));
    let only_null_report: serde_json::Value =
        serde_json::from_str(&stdout(&only_null_out)).expect("parse report");
    assert!(
        only_null_report["measurements"]
            .as_array()
            .expect("measurements")
            .iter()
            .all(|m| m["metric"] != "duration_sum" && m["metric"] != "duration_p95")
    );
    assert_eq!(only_null_report["findings"], serde_json::json!([]));

    let mut tools_target_b = tools_sample(
        "tt2",
        "turn-1",
        "call-1",
        "read_file",
        1_798_415_900_000,
        Some(10),
        None,
    );
    tools_target_b["target"] = serde_json::json!("other-target");
    let tools_target_conflict = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::json!([
            tools_sample(
                "tt1",
                "turn-1",
                "call-1",
                "read_file",
                1_798_415_900_000,
                Some(10),
                None
            ),
            tools_target_b
        ]),
    );
    let tools_target_out = run_improvement_json(
        &dir,
        "tools_target_conflict.json",
        &tools_target_conflict.to_string(),
    );
    assert_eq!(tools_target_out.status.code(), Some(2));
    assert!(tools_target_out.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&tools_target_out.stderr).contains("duplicate_sample_conflict")
    );

    let u64_max_sum = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::json!([
            tools_sample(
                "m1",
                "turn-1",
                "call-1",
                "read_file",
                1_798_415_900_000,
                Some(u64::MAX),
                None
            ),
            tools_sample(
                "m2",
                "turn-1",
                "call-2",
                "read_file",
                1_798_415_900_001,
                Some(u64::MAX),
                None
            )
        ]),
    );
    let u64_max_out = run_improvement_json(&dir, "tools_u64_max.json", &u64_max_sum.to_string());
    assert_eq!(u64_max_out.status.code(), Some(0));
    let u64_max_report: serde_json::Value =
        serde_json::from_str(&stdout(&u64_max_out)).expect("parse report");
    let max_sum_value =
        find_measurement(&u64_max_report, "tools", "read_file", "duration_sum")["before"]["value"]
            .as_f64()
            .expect("finite sum");
    assert!(max_sum_value.is_finite());
    assert_eq!(max_sum_value, (u128::from(u64::MAX) * 2) as f64);
}

#[test]
fn improvement_findings_round_robin_and_tie_break() {
    let dir = TempJsonDir::new("findings");
    let samples = serde_json::json!([
        compute_sample(
            "c1",
            "dev-b",
            1_798_415_900_000,
            Some(0.5),
            Some(5),
            Some(10),
            10
        ),
        compute_sample(
            "c2",
            "dev-a",
            1_798_415_900_000,
            Some(0.4),
            Some(5),
            Some(10),
            10
        ),
        compute_sample(
            "c3",
            "dev-c",
            1_798_415_900_000,
            Some(0.3),
            Some(5),
            Some(10),
            2
        ),
        tools_sample(
            "t1",
            "turn-1",
            "c1",
            "tool-b",
            1_798_415_900_000,
            Some(500),
            None
        ),
        tools_sample(
            "t2",
            "turn-1",
            "c2",
            "tool-a",
            1_798_415_900_001,
            Some(500),
            None
        ),
        tools_sample(
            "t3",
            "turn-1",
            "c3",
            "tool-c",
            1_798_415_900_002,
            Some(100),
            None
        )
    ]);

    let tools_first =
        improvement_with_samples(serde_json::json!(["tools", "compute"]), samples.clone());
    let out1 = run_improvement_json(&dir, "tools_first.json", &tools_first.to_string());
    let out2 = run_improvement_json(&dir, "tools_first.json", &tools_first.to_string());
    assert_eq!(out1.status.code(), Some(0));
    assert_eq!(out1.stdout, out2.stdout);
    let report1: serde_json::Value = serde_json::from_str(&stdout(&out1)).expect("parse report");
    let pairs1: Vec<(&str, &str)> = report1["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| {
            (
                f["check"].as_str().expect("check"),
                f["target"].as_str().expect("target"),
            )
        })
        .collect();
    assert_eq!(
        pairs1,
        vec![
            ("tools", "tool-a"),
            ("compute", "dev-a"),
            ("tools", "tool-b")
        ]
    );

    let compute_first = improvement_with_samples(serde_json::json!(["compute", "tools"]), samples);
    let out3 = run_improvement_json(&dir, "compute_first.json", &compute_first.to_string());
    assert_eq!(out3.status.code(), Some(0));
    let report3: serde_json::Value = serde_json::from_str(&stdout(&out3)).expect("parse report");
    let pairs3: Vec<(&str, &str)> = report3["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| {
            (
                f["check"].as_str().expect("check"),
                f["target"].as_str().expect("target"),
            )
        })
        .collect();
    assert_eq!(
        pairs3,
        vec![
            ("compute", "dev-a"),
            ("tools", "tool-a"),
            ("compute", "dev-b")
        ]
    );

    let precision_rank = improvement_with_samples(
        serde_json::json!(["tools"]),
        serde_json::json!([
            tools_sample(
                "p1",
                "turn-1",
                "c1",
                "tool-a",
                1_798_415_900_000,
                Some(9_007_199_254_740_992),
                None
            ),
            tools_sample(
                "p2",
                "turn-1",
                "c2",
                "tool-b",
                1_798_415_900_001,
                Some(9_007_199_254_740_993),
                None
            )
        ]),
    );
    let precision_out =
        run_improvement_json(&dir, "precision_rank.json", &precision_rank.to_string());
    assert_eq!(precision_out.status.code(), Some(0));
    let precision_report: serde_json::Value =
        serde_json::from_str(&stdout(&precision_out)).expect("parse report");
    let precision_targets: Vec<&str> = precision_report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["target"].as_str().expect("target"))
        .collect();
    assert_eq!(precision_targets, vec!["tool-b", "tool-a"]);
}

const COMMIT_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const COMMIT_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn improvement_code_json(
    project_id: &str,
    commit: &str,
    as_of_ms: i64,
    environment: &str,
    input_digest: &str,
    checks: serde_json::Value,
    samples: serde_json::Value,
) -> serde_json::Value {
    serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": project_id,
        "commit": commit,
        "asOfMs": as_of_ms,
        "environment": environment,
        "inputDigest": input_digest,
        "checks": checks,
        "sources": [],
        "samples": samples
    })
}

fn tests_sample(
    id: &str,
    target: &str,
    run_id: &str,
    at_ms: i64,
    seconds: f64,
    counts: (u32, u32, u32, i32),
) -> serde_json::Value {
    let (passed, failed, ignored, exit_code) = counts;
    serde_json::json!({
        "kind": "tests",
        "id": id,
        "atMs": at_ms,
        "target": target,
        "evidenceRef": format!("ev-{id}"),
        "runId": run_id,
        "seconds": seconds,
        "passed": passed,
        "failed": failed,
        "ignored": ignored,
        "exitCode": exit_code
    })
}

fn ci_sample(
    id: &str,
    target: &str,
    run_id: &str,
    job_id: &str,
    at_ms: i64,
    spec: (&[&str], u64, bool),
) -> serde_json::Value {
    let (needs, duration_ms, success) = spec;
    serde_json::json!({
        "kind": "ci",
        "id": id,
        "atMs": at_ms,
        "target": target,
        "evidenceRef": format!("ev-{id}"),
        "runId": run_id,
        "jobId": job_id,
        "needs": needs,
        "durationMs": duration_ms,
        "success": success
    })
}

fn run_compare_json(
    dir: &TempJsonDir,
    before_name: &str,
    before_content: &str,
    after_name: &str,
    after_content: &str,
) -> Output {
    let before = dir.write(before_name, before_content);
    let after = dir.write(after_name, after_content);
    run(&[flag("--improvement", before), flag("--compare", after)].concat())
}

#[test]
fn improvement_timing() {
    let dir = TempJsonDir::new("timing");
    let digest = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let at = 1_798_415_900_000_i64;

    let parallel_ci = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("j1", "ci-main", "r1", "job-a", at, (&[], 10_000, true)),
            ci_sample("j2", "ci-main", "r1", "job-b", at, (&[], 20_000, true)),
            ci_sample(
                "j3",
                "ci-main",
                "r1",
                "job-c",
                at,
                (&["job-a", "job-b"], 5_000, true),
            ),
            ci_sample(
                "j3-dup",
                "ci-main",
                "r1",
                "job-c",
                at,
                (&["job-a", "job-b"], 5_000, true),
            )
        ]),
    );
    let out = run_improvement_json(&dir, "ci_parallel.json", &parallel_ci.to_string());
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_str(&stdout(&out)).expect("parse report");
    let cp = find_measurement(&report, "ci", "ci-main", "critical_path");
    assert_eq!(cp["unit"], "ms");
    assert_eq!(cp["before"]["value"], 25_000.0);
    assert_eq!(cp["before"]["samples"], 1);
    assert_eq!(cp["before"]["commit"], COMMIT_A);
    assert_eq!(cp["after"], serde_json::Value::Null);
    assert_eq!(cp["improvement"], serde_json::Value::Null);
    assert_eq!(cp["improvementPct"], serde_json::Value::Null);
    assert_eq!(report["gaps"], serde_json::json!([]));

    let cyclic = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("c1", "ci-main", "r1", "a", at, (&["b"], 1_000, true)),
            ci_sample("c2", "ci-main", "r1", "b", at, (&["a"], 1_000, true))
        ]),
    );
    let cyclic_out = run_improvement_json(&dir, "ci_cycle.json", &cyclic.to_string());
    assert_eq!(cyclic_out.status.code(), Some(2));
    assert!(cyclic_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&cyclic_out.stderr).contains("cyclic_dependency"));

    let self_cycle = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([ci_sample(
            "s1",
            "ci-main",
            "r1",
            "a",
            at,
            (&["a"], 1_000, true),
        )]),
    );
    let self_cycle_out = run_improvement_json(&dir, "ci_self_cycle.json", &self_cycle.to_string());
    assert_eq!(self_cycle_out.status.code(), Some(2));
    assert!(self_cycle_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&self_cycle_out.stderr).contains("cyclic_dependency"));

    let missing_dep = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("m1", "ci-main", "r1", "a", at, (&["ghost"], 5_000, true)),
            ci_sample("m2", "ci-main", "r2", "a", at, (&[], 20_000, true))
        ]),
    );
    let missing_dep_out =
        run_improvement_json(&dir, "ci_missing_dep.json", &missing_dep.to_string());
    assert_eq!(missing_dep_out.status.code(), Some(1));
    let missing_dep_report: serde_json::Value =
        serde_json::from_str(&stdout(&missing_dep_out)).expect("parse report");
    let missing_cp = find_measurement(&missing_dep_report, "ci", "ci-main", "critical_path");
    assert_eq!(missing_cp["before"]["value"], 20_000.0);
    assert_eq!(missing_cp["before"]["samples"], 1);
    assert_eq!(
        missing_dep_report["gaps"],
        serde_json::json!([{
            "check": "ci",
            "target": "ci-main",
            "reasonCode": "missing_dependency"
        }])
    );

    let ci_failed_and_even = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("f1", "ci-main", "r-fail", "a", at, (&[], 1_000, false)),
            ci_sample("e1", "ci-main", "r-ok-1", "a", at, (&[], 20_001, true)),
            ci_sample("e2", "ci-main", "r-ok-2", "a", at, (&[], 20_002, true))
        ]),
    );
    let ci_even_out = run_improvement_json(&dir, "ci_even.json", &ci_failed_and_even.to_string());
    assert_eq!(ci_even_out.status.code(), Some(1));
    let ci_even_report: serde_json::Value =
        serde_json::from_str(&stdout(&ci_even_out)).expect("parse report");
    let ci_even_cp = find_measurement(&ci_even_report, "ci", "ci-main", "critical_path");
    assert_eq!(ci_even_cp["before"]["value"], 20_001.5);
    assert_eq!(ci_even_cp["before"]["samples"], 2);
    assert_eq!(
        ci_even_report["gaps"],
        serde_json::json!([{
            "check": "ci",
            "target": "ci-main",
            "reasonCode": "failed_runs:count=1"
        }])
    );

    let ci_overflow = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("o1", "ci-main", "r1", "a", at, (&[], u64::MAX, true)),
            ci_sample("o2", "ci-main", "r1", "b", at, (&["a"], u64::MAX, true))
        ]),
    );
    let ci_overflow_out = run_improvement_json(&dir, "ci_overflow.json", &ci_overflow.to_string());
    assert_eq!(ci_overflow_out.status.code(), Some(0));
    let ci_overflow_report: serde_json::Value =
        serde_json::from_str(&stdout(&ci_overflow_out)).expect("parse report");
    let overflow_val =
        find_measurement(&ci_overflow_report, "ci", "ci-main", "critical_path")["before"]["value"]
            .as_f64()
            .expect("finite");
    assert!(overflow_val.is_finite());
    assert_eq!(overflow_val, (u128::from(u64::MAX) * 2) as f64);

    let tests_even_and_failed = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("t1", "srv", "r1", at, 10.001, (50, 0, 2, 0)),
            tests_sample("t1-dup", "srv", "r1", at, 10.001, (50, 0, 2, 0)),
            tests_sample("t2", "srv", "r2", at, 10.002, (50, 0, 2, 0)),
            tests_sample("t3", "srv", "r3", at, 1.0, (49, 1, 2, 0)),
            tests_sample("t4", "srv", "r4", at, 2.0, (50, 0, 2, 101))
        ]),
    );
    let tests_out =
        run_improvement_json(&dir, "tests_even.json", &tests_even_and_failed.to_string());
    assert_eq!(tests_out.status.code(), Some(1));
    let tests_report: serde_json::Value =
        serde_json::from_str(&stdout(&tests_out)).expect("parse report");
    let test_total = find_measurement(&tests_report, "tests", "srv", "test_total");
    assert_eq!(test_total["unit"], "ms");
    assert_eq!(test_total["before"]["value"], 10_001.5);
    assert_eq!(test_total["before"]["samples"], 2);
    assert_eq!(
        tests_report["gaps"],
        serde_json::json!([{
            "check": "tests",
            "target": "srv",
            "reasonCode": "failed_runs:count=2"
        }])
    );

    let tests_count_mismatch = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("t1", "srv", "r1", at, 10.0, (50, 0, 2, 0)),
            tests_sample("t2", "srv", "r2", at, 12.0, (49, 0, 3, 0))
        ]),
    );
    let mismatch_out = run_improvement_json(
        &dir,
        "tests_count_mismatch.json",
        &tests_count_mismatch.to_string(),
    );
    assert_eq!(mismatch_out.status.code(), Some(1));
    let mismatch_report: serde_json::Value =
        serde_json::from_str(&stdout(&mismatch_out)).expect("parse report");
    let mismatch_m = find_measurement(&mismatch_report, "tests", "srv", "test_total");
    assert_eq!(
        mismatch_m["unverifiedScope"],
        serde_json::json!(["passed_count_mismatch", "ignored_count_mismatch"])
    );
    assert_eq!(
        mismatch_report["gaps"],
        serde_json::json!([
            {"check": "tests", "target": "srv", "reasonCode": "ignored_count_mismatch"},
            {"check": "tests", "target": "srv", "reasonCode": "passed_count_mismatch"}
        ])
    );

    let tests_target_conflict = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("t1", "srv-a", "r1", at, 10.0, (50, 0, 2, 0)),
            tests_sample("t2", "srv-b", "r1", at, 10.0, (50, 0, 2, 0))
        ]),
    );
    let tests_conflict_out = run_improvement_json(
        &dir,
        "tests_conflict.json",
        &tests_target_conflict.to_string(),
    );
    assert_eq!(tests_conflict_out.status.code(), Some(2));
    assert!(tests_conflict_out.stdout.is_empty());
    assert!(
        String::from_utf8_lossy(&tests_conflict_out.stderr).contains("duplicate_sample_conflict")
    );

    let ci_target_conflict = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample("c1", "ci-a", "r1", "job-1", at, (&[], 1_000, true)),
            ci_sample("c2", "ci-b", "r1", "job-1", at, (&[], 1_000, true))
        ]),
    );
    let ci_conflict_out =
        run_improvement_json(&dir, "ci_conflict.json", &ci_target_conflict.to_string());
    assert_eq!(ci_conflict_out.status.code(), Some(2));
    assert!(ci_conflict_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&ci_conflict_out.stderr).contains("duplicate_sample_conflict"));

    let mixed_findings = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["tests", "ci"]),
        serde_json::json!([
            tests_sample("t1", "srv-a", "tr1", at, 10.0, (10, 0, 0, 0)),
            tests_sample("t2", "srv-b", "tr2", at, 20.0, (10, 0, 0, 0)),
            ci_sample("c1", "ci-a", "cr1", "j1", at, (&[], 5_000, true)),
            ci_sample("c2", "ci-b", "cr2", "j1", at, (&[], 15_000, true))
        ]),
    );
    let mixed_out = run_improvement_json(&dir, "mixed_findings.json", &mixed_findings.to_string());
    assert_eq!(mixed_out.status.code(), Some(0));
    let mixed_report: serde_json::Value =
        serde_json::from_str(&stdout(&mixed_out)).expect("parse report");
    let mixed_pairs: Vec<(&str, &str)> = mixed_report["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| {
            (
                f["check"].as_str().expect("check"),
                f["target"].as_str().expect("target"),
            )
        })
        .collect();
    assert_eq!(
        mixed_pairs,
        vec![("tests", "srv-b"), ("ci", "ci-b"), ("tests", "srv-a")]
    );

    let tests_huge_median = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("h1", "srv-huge", "r1", at, 1e305, (1, 0, 0, 0)),
            tests_sample("h2", "srv-huge", "r2", at, 1e305, (1, 0, 0, 0))
        ]),
    );
    let huge_out =
        run_improvement_json(&dir, "tests_huge_median.json", &tests_huge_median.to_string());
    assert_eq!(huge_out.status.code(), Some(0));
    let huge_report: serde_json::Value =
        serde_json::from_str(&stdout(&huge_out)).expect("parse huge median report");
    let huge_val = find_measurement(&huge_report, "tests", "srv-huge", "test_total")["before"]
        ["value"]
        .as_f64()
        .expect("finite huge median");
    assert!(huge_val.is_finite());
    assert_eq!(huge_val, 1e308);
}

#[test]
fn improvement_compare() {
    let dir = TempJsonDir::new("compare");
    let digest_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let digest_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let at_before = 1_798_415_900_000_i64;
    let at_after = 1_798_502_300_000_i64;

    let fixture_cmp = run(&[
        flag("--improvement", path("improvement/before.json")),
        flag("--compare", path("improvement/after.json")),
    ]
    .concat());
    assert_eq!(fixture_cmp.status.code(), Some(0));
    assert!(fixture_cmp.stderr.is_empty());
    let fixture_report: serde_json::Value =
        serde_json::from_str(&stdout(&fixture_cmp)).expect("parse fixture compare");
    assert_eq!(fixture_report["asOfMs"], 1_798_502_400_000_i64);
    assert_eq!(fixture_report["coverage"][0]["retention"], "sufficient");
    assert_eq!(
        fixture_report["coverage"][0]["missing"],
        serde_json::json!([])
    );
    assert_eq!(fixture_report["gaps"], serde_json::json!([]));

    let before_30 = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests", "ci"]),
        serde_json::json!([
            tests_sample("bt1", "srv", "r1", at_before, 30.0, (100, 0, 2, 0)),
            tests_sample("bt2", "reg", "r2", at_before, 20.0, (50, 0, 0, 0)),
            tests_sample("bt3", "zero", "r3", at_before, 0.0, (1, 0, 0, 0)),
            ci_sample("bc1", "ci-main", "cr1", "a", at_before, (&[], 10_000, true)),
            ci_sample("bc2", "ci-main", "cr1", "b", at_before, (&[], 20_000, true)),
            ci_sample(
                "bc3",
                "ci-main",
                "cr1",
                "c",
                at_before,
                (&["a", "b"], 5_000, true),
            )
        ]),
    );
    let after_24 = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci", "tests"]),
        serde_json::json!([
            tests_sample("at1", "srv", "r1", at_after, 24.0, (100, 0, 2, 0)),
            tests_sample("at2", "reg", "r2", at_after, 25.0, (50, 0, 0, 0)),
            tests_sample("at3", "zero", "r3", at_after, 5.0, (1, 0, 0, 0)),
            ci_sample("ac1", "ci-main", "cr1", "a", at_after, (&[], 10_000, true)),
            ci_sample("ac2", "ci-main", "cr1", "b", at_after, (&[], 15_000, true)),
            ci_sample(
                "ac3",
                "ci-main",
                "cr1",
                "c",
                at_after,
                (&["a", "b"], 5_000, true),
            )
        ]),
    );
    let cmp_out = run_compare_json(
        &dir,
        "before_ok.json",
        &before_30.to_string(),
        "after_ok.json",
        &after_24.to_string(),
    );
    assert_eq!(cmp_out.status.code(), Some(0));
    assert!(cmp_out.stderr.is_empty());
    let cmp_report: serde_json::Value =
        serde_json::from_str(&stdout(&cmp_out)).expect("parse compare report");
    assert_eq!(cmp_report["commit"], COMMIT_B);
    assert_eq!(cmp_report["asOfMs"], 1_798_502_400_000_i64);
    assert_eq!(cmp_report["gaps"], serde_json::json!([]));

    let srv = find_measurement(&cmp_report, "tests", "srv", "test_total");
    assert_eq!(srv["before"]["value"], 30_000.0);
    assert_eq!(srv["before"]["commit"], COMMIT_A);
    assert_eq!(srv["after"]["value"], 24_000.0);
    assert_eq!(srv["after"]["commit"], COMMIT_B);
    assert_eq!(srv["improvement"], 6_000.0);
    assert_eq!(srv["improvementPct"], 20.0);
    assert_eq!(
        srv["reproduce"],
        serde_json::json!(["run-outcomes --improvement before.json --compare after.json"])
    );
    assert_eq!(srv["rollback"], "revert_to_before_commit");

    let reg = find_measurement(&cmp_report, "tests", "reg", "test_total");
    assert_eq!(reg["improvement"], -5_000.0);
    assert_eq!(reg["improvementPct"], -25.0);

    let zero = find_measurement(&cmp_report, "tests", "zero", "test_total");
    assert_eq!(zero["improvement"], -5_000.0);
    assert_eq!(zero["improvementPct"], serde_json::Value::Null);

    let ci_cmp = find_measurement(&cmp_report, "ci", "ci-main", "critical_path");
    assert_eq!(ci_cmp["before"]["value"], 25_000.0);
    assert_eq!(ci_cmp["after"]["value"], 20_000.0);
    assert_eq!(ci_cmp["improvement"], 5_000.0);
    assert_eq!(ci_cmp["improvementPct"], 20.0);

    let before_zero_zero = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "z1",
            "srv",
            "r1",
            at_before,
            0.0,
            (1, 0, 0, 0),
        )]),
    );
    let after_zero_zero = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample("z2", "srv", "r1", at_after, 0.0, (1, 0, 0, 0),)]),
    );
    let zz_out = run_compare_json(
        &dir,
        "zz_before.json",
        &before_zero_zero.to_string(),
        "zz_after.json",
        &after_zero_zero.to_string(),
    );
    assert_eq!(zz_out.status.code(), Some(0));
    let zz_report: serde_json::Value =
        serde_json::from_str(&stdout(&zz_out)).expect("parse zz report");
    let zz_m = find_measurement(&zz_report, "tests", "srv", "test_total");
    assert_eq!(zz_m["improvement"], 0.0);
    assert_eq!(zz_m["improvementPct"], serde_json::Value::Null);

    let base_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "b1",
            "srv",
            "r1",
            at_before,
            30.0,
            (100, 0, 2, 0),
        )]),
    );
    let diff_digest = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_b,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "a1",
            "srv",
            "r1",
            at_after,
            24.0,
            (100, 0, 2, 0),
        )]),
    );
    let dd_out = run_compare_json(
        &dir,
        "dd_before.json",
        &base_before.to_string(),
        "dd_after.json",
        &diff_digest.to_string(),
    );
    assert_eq!(dd_out.status.code(), Some(1));
    let dd_report: serde_json::Value =
        serde_json::from_str(&stdout(&dd_out)).expect("parse dd report");
    let dd_m = find_measurement(&dd_report, "tests", "srv", "test_total");
    assert_eq!(dd_m["improvement"], serde_json::Value::Null);
    assert_eq!(dd_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        dd_m["unverifiedScope"],
        serde_json::json!(["input_digest_mismatch"])
    );

    let diff_env = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-b",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "a1",
            "srv",
            "r1",
            at_after,
            24.0,
            (100, 0, 2, 0),
        )]),
    );
    let de_out = run_compare_json(
        &dir,
        "de_before.json",
        &base_before.to_string(),
        "de_after.json",
        &diff_env.to_string(),
    );
    assert_eq!(de_out.status.code(), Some(1));
    let de_report: serde_json::Value =
        serde_json::from_str(&stdout(&de_out)).expect("parse de report");
    let de_m = find_measurement(&de_report, "tests", "srv", "test_total");
    assert_eq!(de_m["improvement"], serde_json::Value::Null);
    assert_eq!(de_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        de_m["unverifiedScope"],
        serde_json::json!(["environment_mismatch"])
    );

    let diff_passed = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "a1",
            "srv",
            "r1",
            at_after,
            24.0,
            (99, 0, 2, 0),
        )]),
    );
    let dp_out = run_compare_json(
        &dir,
        "dp_before.json",
        &base_before.to_string(),
        "dp_after.json",
        &diff_passed.to_string(),
    );
    assert_eq!(dp_out.status.code(), Some(1));
    let dp_report: serde_json::Value =
        serde_json::from_str(&stdout(&dp_out)).expect("parse dp report");
    let dp_m = find_measurement(&dp_report, "tests", "srv", "test_total");
    assert_eq!(dp_m["improvement"], serde_json::Value::Null);
    assert_eq!(dp_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        dp_m["unverifiedScope"],
        serde_json::json!(["passed_count_mismatch"])
    );

    let diff_ignored = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "a1",
            "srv",
            "r1",
            at_after,
            24.0,
            (100, 0, 3, 0),
        )]),
    );
    let di_out = run_compare_json(
        &dir,
        "di_before.json",
        &base_before.to_string(),
        "di_after.json",
        &diff_ignored.to_string(),
    );
    assert_eq!(di_out.status.code(), Some(1));
    let di_report: serde_json::Value =
        serde_json::from_str(&stdout(&di_out)).expect("parse di report");
    let di_m = find_measurement(&di_report, "tests", "srv", "test_total");
    assert_eq!(di_m["improvement"], serde_json::Value::Null);
    assert_eq!(di_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        di_m["unverifiedScope"],
        serde_json::json!(["ignored_count_mismatch"])
    );

    let after_with_failed = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("a1", "srv", "r1", at_after, 24.0, (100, 0, 2, 0)),
            tests_sample("af", "srv", "r2", at_after, 10.0, (99, 1, 2, 1))
        ]),
    );
    let af_out = run_compare_json(
        &dir,
        "af_before.json",
        &base_before.to_string(),
        "af_after.json",
        &after_with_failed.to_string(),
    );
    assert_eq!(af_out.status.code(), Some(1));
    let af_report: serde_json::Value =
        serde_json::from_str(&stdout(&af_out)).expect("parse af report");
    let af_m = find_measurement(&af_report, "tests", "srv", "test_total");
    assert_eq!(af_m["improvement"], serde_json::Value::Null);
    assert_eq!(af_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        af_m["unverifiedScope"],
        serde_json::json!(["failed_runs:count=1"])
    );

    let after_only_failed = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "af",
            "srv",
            "r1",
            at_after,
            10.0,
            (99, 1, 2, 1),
        )]),
    );
    let only_fail_out = run_compare_json(
        &dir,
        "of_before.json",
        &base_before.to_string(),
        "of_after.json",
        &after_only_failed.to_string(),
    );
    assert_eq!(only_fail_out.status.code(), Some(1));
    let only_fail_report: serde_json::Value =
        serde_json::from_str(&stdout(&only_fail_out)).expect("parse only fail report");
    let only_fail_m = find_measurement(&only_fail_report, "tests", "srv", "test_total");
    assert_eq!(only_fail_m["after"], serde_json::Value::Null);
    assert_eq!(only_fail_m["improvement"], serde_json::Value::Null);
    assert_eq!(only_fail_m["improvementPct"], serde_json::Value::Null);
    assert!(
        only_fail_report["gaps"]
            .as_array()
            .expect("gaps")
            .iter()
            .any(|g| g["reasonCode"] == "after_missing")
    );

    let diff_samples = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([
            tests_sample("a1", "srv", "r1", at_after, 24.0, (100, 0, 2, 0)),
            tests_sample("a2", "srv", "r2", at_after, 24.0, (100, 0, 2, 0))
        ]),
    );
    let ds_out = run_compare_json(
        &dir,
        "ds_before.json",
        &base_before.to_string(),
        "ds_after.json",
        &diff_samples.to_string(),
    );
    assert_eq!(ds_out.status.code(), Some(1));
    let ds_report: serde_json::Value =
        serde_json::from_str(&stdout(&ds_out)).expect("parse ds report");
    let ds_m = find_measurement(&ds_report, "tests", "srv", "test_total");
    assert_eq!(ds_m["improvement"], serde_json::Value::Null);
    assert_eq!(ds_m["improvementPct"], serde_json::Value::Null);
    assert_eq!(
        ds_m["unverifiedScope"],
        serde_json::json!(["sample_count_mismatch"])
    );

    let wrong_project = improvement_code_json(
        "other-project",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([]),
    );
    let wp_out = run_compare_json(
        &dir,
        "wp_before.json",
        &base_before.to_string(),
        "wp_after.json",
        &wrong_project.to_string(),
    );
    assert_eq!(wp_out.status.code(), Some(2));
    assert!(wp_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&wp_out.stderr).contains("project_mismatch"));

    let wrong_checks = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci"]),
        serde_json::json!([]),
    );
    let wc_out = run_compare_json(
        &dir,
        "wc_before.json",
        &base_before.to_string(),
        "wc_after.json",
        &wrong_checks.to_string(),
    );
    assert_eq!(wc_out.status.code(), Some(2));
    assert!(wc_out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&wc_out.stderr).contains("checks_mismatch"));

    let dangling_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests", "ci"]),
        serde_json::json!([
            tests_sample("df1", "srv-fail", "rf1", at_before, 50.0, (9, 1, 0, 1)),
            tests_sample("dk1", "srv-ok", "rk1", at_before, 10.0, (10, 0, 0, 0))
        ]),
    );
    let dangling_after = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests", "ci"]),
        serde_json::json!([
            tests_sample("df2", "srv-fail", "rf2", at_after, 99.0, (10, 0, 0, 0)),
            tests_sample("dk2", "srv-ok", "rk2", at_after, 8.0, (10, 0, 0, 0)),
            ci_sample("dc1", "ci-new", "rc1", "j1", at_after, (&[], 5_000, true))
        ]),
    );
    let dangling_out = run_compare_json(
        &dir,
        "dangling_before.json",
        &dangling_before.to_string(),
        "dangling_after.json",
        &dangling_after.to_string(),
    );
    assert_eq!(dangling_out.status.code(), Some(1));
    let dangling_report: serde_json::Value =
        serde_json::from_str(&stdout(&dangling_out)).expect("parse dangling report");
    let emitted_ids: std::collections::BTreeSet<&str> = dangling_report["measurements"]
        .as_array()
        .expect("measurements")
        .iter()
        .map(|m| m["id"].as_str().expect("id"))
        .collect();
    let dangling_findings = dangling_report["findings"].as_array().expect("findings");
    for finding in dangling_findings {
        for mid in finding["measurementIds"]
            .as_array()
            .expect("measurementIds")
        {
            assert!(emitted_ids.contains(mid.as_str().expect("mid")));
        }
    }
    let dangling_pairs: Vec<(&str, &str)> = dangling_findings
        .iter()
        .map(|f| {
            (
                f["check"].as_str().expect("check"),
                f["target"].as_str().expect("target"),
            )
        })
        .collect();
    assert_eq!(dangling_pairs, vec![("tests", "srv-ok")]);

    let tools_null_before = serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": 1_798_416_000_000_i64,
        "environment": "lab-a",
        "inputDigest": digest_a,
        "checks": ["tools"],
        "sources": [],
        "samples": [tools_sample("tn1", "turn-1", "c1", "tool-null", at_before, None, None)]
    });
    let tools_null_after = serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": 1_798_502_400_000_i64,
        "environment": "lab-a",
        "inputDigest": digest_a,
        "checks": ["tools"],
        "sources": [],
        "samples": [tools_sample("tn2", "turn-1", "c1", "tool-null", at_after, Some(500), None)]
    });
    let tools_null_out = run_compare_json(
        &dir,
        "tools_null_before.json",
        &tools_null_before.to_string(),
        "tools_null_after.json",
        &tools_null_after.to_string(),
    );
    assert_eq!(tools_null_out.status.code(), Some(1));
    let tools_null_report: serde_json::Value =
        serde_json::from_str(&stdout(&tools_null_out)).expect("parse tools null report");
    assert_eq!(tools_null_report["findings"], serde_json::json!([]));

    let ci_exact_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci"]),
        serde_json::json!([ci_sample(
            "ex1",
            "ci-main",
            "r1",
            "j1",
            at_before,
            (&[], 9_007_199_254_740_992, true),
        )]),
    );
    let ci_exact_after = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci"]),
        serde_json::json!([ci_sample(
            "ex2",
            "ci-main",
            "r1",
            "j1",
            at_after,
            (&[], 9_007_199_254_740_993, true),
        )]),
    );
    let ci_exact_out = run_compare_json(
        &dir,
        "ci_exact_before.json",
        &ci_exact_before.to_string(),
        "ci_exact_after.json",
        &ci_exact_after.to_string(),
    );
    assert_eq!(ci_exact_out.status.code(), Some(0));
    let ci_exact_report: serde_json::Value =
        serde_json::from_str(&stdout(&ci_exact_out)).expect("parse ci exact report");
    let ci_exact_m = find_measurement(&ci_exact_report, "ci", "ci-main", "critical_path");
    assert_eq!(ci_exact_m["improvement"], -1.0);
    let ci_exact_pct = ci_exact_m["improvementPct"].as_f64().expect("finite pct");
    assert!(ci_exact_pct.is_finite() && ci_exact_pct < 0.0);

    let ci_half_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample(
                "hb1",
                "ci-main",
                "r1",
                "j1",
                at_before,
                (&[], 9_007_199_254_740_992, true),
            ),
            ci_sample(
                "hb2",
                "ci-main",
                "r2",
                "j1",
                at_before,
                (&[], 9_007_199_254_740_993, true),
            )
        ]),
    );
    let ci_half_after = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["ci"]),
        serde_json::json!([
            ci_sample(
                "ha1",
                "ci-main",
                "r1",
                "j1",
                at_after,
                (&[], 9_007_199_254_740_992, true),
            ),
            ci_sample(
                "ha2",
                "ci-main",
                "r2",
                "j1",
                at_after,
                (&[], 9_007_199_254_740_992, true),
            )
        ]),
    );
    let ci_half_out = run_compare_json(
        &dir,
        "ci_half_before.json",
        &ci_half_before.to_string(),
        "ci_half_after.json",
        &ci_half_after.to_string(),
    );
    assert_eq!(ci_half_out.status.code(), Some(0));
    let ci_half_report: serde_json::Value =
        serde_json::from_str(&stdout(&ci_half_out)).expect("parse ci half report");
    let ci_half_m = find_measurement(&ci_half_report, "ci", "ci-main", "critical_path");
    assert_eq!(ci_half_m["improvement"], 0.5);

    let tools_exact_before = serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": 1_798_416_000_000_i64,
        "environment": "lab-a",
        "inputDigest": digest_a,
        "checks": ["tools"],
        "sources": [],
        "samples": [tools_sample(
            "te1",
            "turn-1",
            "c1",
            "tool-a",
            at_before,
            Some(9_007_199_254_740_992),
            None
        )]
    });
    let tools_exact_after = serde_json::json!({
        "schema": "improvement-input/1",
        "projectId": "agentflow-desk",
        "commit": null,
        "asOfMs": 1_798_502_400_000_i64,
        "environment": "lab-a",
        "inputDigest": digest_a,
        "checks": ["tools"],
        "sources": [],
        "samples": [tools_sample(
            "te2",
            "turn-1",
            "c1",
            "tool-a",
            at_after,
            Some(9_007_199_254_740_993),
            None
        )]
    });
    let tools_exact_out = run_compare_json(
        &dir,
        "tools_exact_before.json",
        &tools_exact_before.to_string(),
        "tools_exact_after.json",
        &tools_exact_after.to_string(),
    );
    assert_eq!(tools_exact_out.status.code(), Some(0));
    let tools_exact_report: serde_json::Value =
        serde_json::from_str(&stdout(&tools_exact_out)).expect("parse tools exact report");
    assert_eq!(
        find_measurement(&tools_exact_report, "tools", "tool-a", "duration_sum")["improvement"],
        -1.0
    );
    assert_eq!(
        find_measurement(&tools_exact_report, "tools", "tool-a", "duration_p95")["improvement"],
        -1.0
    );

    let pct_huge_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "ph1",
            "srv",
            "r1",
            at_before,
            1e304,
            (1, 0, 0, 0),
        )]),
    );
    let pct_huge_after = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "ph2",
            "srv",
            "r1",
            at_after,
            0.0,
            (1, 0, 0, 0),
        )]),
    );
    let pct_huge_out = run_compare_json(
        &dir,
        "pct_huge_before.json",
        &pct_huge_before.to_string(),
        "pct_huge_after.json",
        &pct_huge_after.to_string(),
    );
    assert_eq!(pct_huge_out.status.code(), Some(0));
    let pct_huge_report: serde_json::Value =
        serde_json::from_str(&stdout(&pct_huge_out)).expect("parse pct huge report");
    let pct_huge_m = find_measurement(&pct_huge_report, "tests", "srv", "test_total");
    assert_eq!(pct_huge_m["improvement"], 1e307);
    assert_eq!(pct_huge_m["improvementPct"], 100.0);

    let pct_overflow_before = improvement_code_json(
        "agentflow-desk",
        COMMIT_A,
        1_798_416_000_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "po1",
            "srv",
            "r1",
            at_before,
            1e-308,
            (1, 0, 0, 0),
        )]),
    );
    let pct_overflow_after = improvement_code_json(
        "agentflow-desk",
        COMMIT_B,
        1_798_502_400_000,
        "lab-a",
        digest_a,
        serde_json::json!(["tests"]),
        serde_json::json!([tests_sample(
            "po2",
            "srv",
            "r1",
            at_after,
            1e304,
            (1, 0, 0, 0),
        )]),
    );
    let pct_overflow_out = run_compare_json(
        &dir,
        "pct_overflow_before.json",
        &pct_overflow_before.to_string(),
        "pct_overflow_after.json",
        &pct_overflow_after.to_string(),
    );
    assert_eq!(pct_overflow_out.status.code(), Some(0));
    let pct_overflow_report: serde_json::Value =
        serde_json::from_str(&stdout(&pct_overflow_out)).expect("parse pct overflow report");
    let pct_overflow_m = find_measurement(&pct_overflow_report, "tests", "srv", "test_total");
    assert_eq!(pct_overflow_m["improvementPct"], serde_json::Value::Null);
}
