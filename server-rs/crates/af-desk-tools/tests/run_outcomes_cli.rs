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
    unimpl["checks"] = serde_json::json!(["compute"]);
    assert_exit_2(
        flag(
            "--improvement",
            dir.write("unimpl.json", &unimpl.to_string()),
        )
        .to_vec(),
        "unimplemented_check",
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
        ]
        .concat(),
        "unsupported_flag",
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
}
